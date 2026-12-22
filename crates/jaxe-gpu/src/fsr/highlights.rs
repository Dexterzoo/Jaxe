//! Optional compression of extreme scene-linear peaks on the FSR 4 output.
//! A bright subpixel emitter can swing by orders of magnitude with jitter
//! and sharpening. Keep the low end linear, then approach a finite ceiling
//! without clipping the channels independently. This is before tone mapping.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R9G9B9E5_SHAREDEXP;
use windows::core::s;

use crate::host::HostList;

const HDR: u32 = 1;
const FORMAT: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT = DXGI_FORMAT_R9G9B9E5_SHAREDEXP;

// The knee and ceiling are in the title's linear RGB units, not display
// nits. At 16 the slope is still 1. In the 1440p night capture, a ceiling
// of 96 kept the lamp pair's total near the FSR 3 reference. Each thread
// owns one texel. No neighbouring samples or previous frames are needed.
const SOURCE: &str = r#"
RWTexture2D<float3> picture : register(u0);

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    uint w, h;
    picture.GetDimensions(w, h);
    if (id.x >= w || id.y >= h) return;
    float3 rgb = picture[id.xy];
    float peak = max(rgb.r, max(rgb.g, rgb.b));
    if (peak > 16.0) {
        float excess = peak - 16.0;
        float limited = 16.0 + 80.0 * excess / (80.0 + excess);
        picture[id.xy] = rgb * (limited / peak);
    }
}
"#;

fn requested(value: Option<&str>, provider: Option<&str>, flags: u32) -> bool {
    value == Some("1") && flags & HDR != 0 && provider.is_some_and(|v| v.starts_with("4."))
}

// A command list may still reference its descriptor long after recording.
// A slot is free again only when that list lets go of its holds.
struct Slot {
    free: Arc<AtomicU64>,
    index: u32,
}

impl Slot {
    fn take(free: &Arc<AtomicU64>) -> Option<Self> {
        let mask = free
            .fetch_update(Ordering::Acquire, Ordering::Relaxed, |m| {
                m.checked_sub(1).map(|lower| m & lower)
            })
            .ok()?;
        Some(Self {
            free: free.clone(),
            index: mask.trailing_zeros(),
        })
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.free.fetch_or(1 << self.index, Ordering::Release);
    }
}

pub(super) struct Pass {
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
    views: ID3D12DescriptorHeap,
    free: Arc<AtomicU64>,
    recorded: AtomicBool,
}

impl Pass {
    pub(super) fn for_provider(provider: Option<&str>, flags: u32) -> Option<Self> {
        if !requested(
            std::env::var("JAXE_FSR_HIGHLIGHTS").ok().as_deref(),
            provider,
            flags,
        ) {
            return None;
        }
        let device = &crate::host::host()?.device;
        Self::new(device)
            .map_err(|error| tracing::warn!(%error, "FSR highlights unavailable, leaving output unchanged"))
            .ok()
    }

    fn new(device: &ID3D12Device) -> windows::core::Result<Self> {
        let mut support = D3D12_FEATURE_DATA_FORMAT_SUPPORT {
            Format: FORMAT,
            ..Default::default()
        };
        // SAFETY: the query fills the matching fixed-size structure.
        unsafe {
            device.CheckFeatureSupport(
                D3D12_FEATURE_FORMAT_SUPPORT,
                (&raw mut support).cast(),
                size_of_val(&support) as u32,
            )?;
        }
        let needed = D3D12_FORMAT_SUPPORT2_UAV_TYPED_LOAD | D3D12_FORMAT_SUPPORT2_UAV_TYPED_STORE;
        if !support.Support2.contains(needed) {
            return Err(windows::Win32::Foundation::E_NOTIMPL.into());
        }
        let range = D3D12_DESCRIPTOR_RANGE {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_UAV,
            NumDescriptors: 1,
            ..Default::default()
        };
        let table = D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                    NumDescriptorRanges: 1,
                    pDescriptorRanges: &range,
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        };
        let root = crate::host::root_signature_from_params(device, &[table])?;
        let code = crate::host::compile(SOURCE, s!("main"), s!("cs_5_1"))?;
        let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        // SAFETY: the root signature and bytecode live through pipeline creation.
        unsafe {
            let pipeline =
                device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    CS: D3D12_SHADER_BYTECODE {
                        pShaderBytecode: code.as_ptr().cast(),
                        BytecodeLength: code.len(),
                    },
                    ..Default::default()
                })?;
            let views = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: kind,
                NumDescriptors: u64::BITS,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })?;
            Ok(Self {
                root,
                pipeline,
                views,
                free: Arc::new(AtomicU64::new(u64::MAX)),
                recorded: AtomicBool::new(false),
            })
        }
    }

    /// The caller holds the runtime on this list and invalidates the title's
    /// command state after all upscaler work. The output stays in UAV layout.
    pub(super) fn record(&self, list: &HostList, output: &ID3D12Resource, size: [u32; 2]) {
        let Some(host) = crate::host::host() else {
            return;
        };
        // SAFETY: the dispatch holds the output live.
        let desc = unsafe { output.GetDesc() };
        if desc.Format != FORMAT
            || desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D
            || desc.DepthOrArraySize != 1
            || desc.MipLevels != 1
            || desc.SampleDesc.Count != 1
            || !desc
                .Flags
                .contains(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)
            || (desc.Width, desc.Height) != (u64::from(size[0]), size[1])
        {
            return;
        }
        let Some(slot) = Slot::take(&self.free) else {
            return;
        };
        let cmd = &list.list;
        crate::barriers::compute_uav_wait(list);
        // SAFETY: a single-mip texture uses its default typed UAV. The held
        // slot remains exclusive through retirement and the runtime owns
        // the heap, root signature and pipeline for the same lifetime.
        unsafe {
            let step = host
                .device
                .GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
            let mut cpu = self.views.GetCPUDescriptorHandleForHeapStart();
            let mut gpu = self.views.GetGPUDescriptorHandleForHeapStart();
            cpu.ptr += (slot.index * step) as usize;
            gpu.ptr += u64::from(slot.index * step);
            host.device
                .CreateUnorderedAccessView(output, None::<&ID3D12Resource>, None, cpu);
            cmd.SetDescriptorHeaps(&[Some(self.views.clone())]);
            cmd.SetComputeRootSignature(&self.root);
            cmd.SetPipelineState(&self.pipeline);
            cmd.SetComputeRootDescriptorTable(0, gpu);
            cmd.Dispatch(size[0].div_ceil(8), size[1].div_ceil(8), 1);
        }
        list.hold(Box::new(slot));
        crate::barriers::compute_uav_wait(list);
        if !self.recorded.swap(true, Ordering::Relaxed) {
            tracing::info!(
                ?size,
                "FSR 4 HDR highlight compression recorded (JAXE_FSR_HIGHLIGHTS)"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_opted_in_hdr_fsr4_uses_highlight_compression() {
        for v in [None, Some("2.3.4"), Some("3.1.6"), Some("14.0")] {
            assert!(!requested(Some("1"), v, HDR));
        }
        for switch in [None, Some("0"), Some("invalid")] {
            assert!(!requested(switch, Some("4.1.2"), HDR));
        }
        assert!(!requested(Some("1"), Some("4.1.2"), 0x28));
        assert!(requested(Some("1"), Some("4.1.2"), 0x29));
    }

    #[test]
    fn in_flight_highlight_descriptors_are_not_reused() {
        let free = Arc::new(AtomicU64::new(u64::MAX));
        let mut slots: Vec<_> = (0..64).map(|_| Slot::take(&free).unwrap()).collect();
        assert!(Slot::take(&free).is_none());
        let index = slots.swap_remove(13).index;
        let next = Slot::take(&free).unwrap();
        assert_eq!(next.index, index);
        assert!(Slot::take(&free).is_none());
    }

    #[test]
    #[ignore = "requires D3D12 with typed RGB9E5 UAV loads and stores"]
    fn highlight_pass_preserves_linear_pixels_and_compresses_peak_on_device() {
        use crate::host::transition;
        use crate::hostmem::Pool;
        use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;

        let host = crate::host::host().unwrap();
        let pass = Pass::new(&host.device).unwrap();
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: 9,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: FORMAT,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..Default::default()
        };
        let heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            ..Default::default()
        };
        let mut texture: Option<ID3D12Resource> = None;
        let (upload, ptr) = host.upload_buffer(Pool::Upload, 256).unwrap();
        let back = host.read_back_buffer(Pool::ReadBack, 256).unwrap();
        // RGB9E5 with a shared exponent. The last pixel is in a partial group.
        let pack = |e: u32, r: u32| e << 27 | (r / 4) << 18 | (r / 2) << 9 | r;
        let mut pixels = [pack(16, 256); 9];
        pixels[1] = pack(20, 256); // (16, 8, 4)
        pixels[8] = pack(24, 256); // (256, 128, 64)
        let list = host.new_list().unwrap();
        list.note_gpu_work();
        // SAFETY: single-subresource texture, aligned one-row footprints in
        // live buffers, no CPU reads until synchronous execution completes.
        unsafe {
            host.device
                .CreateCommittedResource(
                    &heap,
                    D3D12_HEAP_FLAG_NONE,
                    &desc,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    None,
                    &mut texture,
                )
                .unwrap();
            let texture = texture.unwrap();
            ptr.cast::<[u32; 9]>().write_unaligned(pixels);
            upload.Unmap(0, None);
            let location = |buffer: &ID3D12Resource| D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(buffer),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                        Offset: 0,
                        Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                            Format: FORMAT,
                            Width: 9,
                            Height: 1,
                            Depth: 1,
                            RowPitch: 256,
                        },
                    },
                },
            };
            let at = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&texture),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    SubresourceIndex: 0,
                },
            };
            let uav = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
            list.list
                .CopyTextureRegion(&at, 0, 0, 0, &location(&upload), None);
            list.list
                .ResourceBarrier(&[transition(&texture, D3D12_RESOURCE_STATE_COPY_DEST, uav)]);
            pass.record(&list, &texture, [8, 1]);
            assert!(!pass.recorded.load(Ordering::Relaxed));
            pass.record(&list, &texture, [9, 1]);
            assert!(pass.recorded.load(Ordering::Relaxed));
            list.list.ResourceBarrier(&[transition(
                &texture,
                uav,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            )]);
            list.list
                .CopyTextureRegion(&location(&back), 0, 0, 0, &at, None);
            list.close();
            host.execute(&[&list]);
            let mut data = std::ptr::null_mut();
            back.Map(0, None, Some(&mut data)).unwrap();
            let actual = data.cast::<[u32; 9]>().read_unaligned();
            back.Unmap(0, None);
            pixels[8] = pack(22, 304); // (76, 38, 19)
            assert_eq!(actual, pixels);
            assert_eq!(host.log_messages(), None);
            host.device.GetDeviceRemovedReason().unwrap();
        }
    }
}
