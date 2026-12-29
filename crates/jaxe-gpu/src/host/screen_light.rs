//! Opt-in SDR screen-space approximation. Direct owns both textures.
//! Only private, decaying buffers cross queues. Reuse follows completion
//! of the matching presentation slot, including its final copy.
use super::{Host, fail};
use crate::{hostmem::Pool, rt};
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicU64, Ordering},
};
use windows::{
    Win32::Graphics::{Direct3D12::*, Dxgi::Common::*},
    core::Interface,
};

const SOURCE: &str = r#"
cbuffer Shape : register(b0) { uint width, height, pitch, tier; };
ByteAddressBuffer src : register(t0);
RWByteAddressBuffer dst : register(u0);
uint at(int2 p) {
    p=clamp(p,int2(0,0),int2(width-1,height-1));
    return src.Load(p.y*pitch+p.x*4);
}
float3 light(int2 p) {
    uint c=at(p);
    float3 rgb=float3(c&255,(c>>8)&255,(c>>16)&255)/255.0;
    return rgb*rgb;
}
[numthreads(8,8,1)]
void main(uint3 id:SV_DispatchThreadID) {
    if(id.x>=width||id.y>=height) return;
    int2 p=int2(id.xy);
    float3 c=light(p);
    // Gather sparse local radiance probes. Reduce bleeding across edges.
    float3 bounce=0;
    float weights=0;
    float3 haze=0;
    uint steps=1u<<tier;
    [loop] for(uint j=1;j<=steps;j++) {
        int d=int(j*3);
        float3 a=light(p+int2(d,0)), b=light(p-int2(d,0));
        float3 up=light(p-int2(0,d));
        float3 down=light(p+int2(0,d));
        float3 probe=(a+b+up+down)*0.25;
        float w=saturate(1.0-2.0*length(probe-c));
        bounce+=probe*w;
        weights+=w;
        haze+=light(p+int2(0,-d*3));
    }
    float3 result=c+0.07*bounce/max(weights,1.0)*(1.0-c);
    float y=(p.y+0.5)/height;
    if(tier>=2 && y>0.55) {
        float3 mirror=light(int2(p.x,int(1.1*height)-p.y));
        float mask=saturate(1.0-6.0*length(light(p+int2(1,0))-c));
        result+=0.04*mask*saturate((y-0.55)*5.0)*mirror*(1.0-c);
    }
    if(tier>=3) {
        float density=0.025*saturate(1.0-abs(y-0.5)*3.0);
        result=lerp(result,haze/steps,density);
    }
    uint3 col=uint3(sqrt(saturate(result))*255.0+0.5);
    dst.Store(id.y*pitch+id.x*4,(at(p)&0xff000000)|col.x|(col.y<<8)|(col.z<<16));
}
"#;
struct Device {
    pass: rt::Pass,
    queue: ID3D12CommandQueue,
}
impl Device {
    fn new(h: &Host) -> Option<Self> {
        let pass = rt::pass(&h.device, "screen lighting", SOURCE, &rt::DECODE_ROOT)?;
        // SAFETY: dedicated native compute queue on the present device.
        let queue = unsafe {
            h.device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: D3D12_COMMAND_LIST_TYPE_COMPUTE,
                    ..Default::default()
                })
                .ok()?
        };
        Some(Self { pass, queue })
    }
}
pub(super) struct Work {
    device: Arc<Device>,
    shape: [u32; 4],
    format: DXGI_FORMAT,
    _alloc: ID3D12CommandAllocator,
    list: ID3D12CommandList,
    fence: ID3D12Fence,
    tick: AtomicU64,
    src: ID3D12Resource,
    dst: ID3D12Resource,
}
impl Work {
    fn new(h: &Host, device: Arc<Device>, format: DXGI_FORMAT, shape: [u32; 4]) -> Option<Self> {
        let [w, height, pitch, _] = shape;
        let size = pitch as u64 * height as u64;
        let src = h.uav_buffer(Pool::Copies, size)?;
        let dst = h.uav_buffer(Pool::Copies, size)?;
        let kind = D3D12_COMMAND_LIST_TYPE_COMPUTE;
        // SAFETY: immutable list, both buffers retained through the final direct fence.
        unsafe {
            let alloc = h.device.CreateCommandAllocator(kind).ok()?;
            let cmd: ID3D12GraphicsCommandList = h
                .device
                .CreateCommandList(0, kind, &alloc, &device.pass.pso)
                .ok()?;
            cmd.SetComputeRootSignature(&device.pass.root);
            cmd.SetComputeRoot32BitConstants(0, 4, shape.as_ptr().cast(), 0);
            cmd.SetComputeRootShaderResourceView(1, src.GetGPUVirtualAddress());
            cmd.SetComputeRootUnorderedAccessView(2, dst.GetGPUVirtualAddress());
            cmd.Dispatch(w.div_ceil(8), height.div_ceil(8), 1);
            cmd.Close().ok()?;
            Some(Self {
                device,
                shape,
                format,
                _alloc: alloc,
                list: cmd.cast().ok()?,
                fence: h.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).ok()?,
                tick: AtomicU64::new(0),
                src,
                dst,
            })
        }
    }
    fn texture(texture: &ID3D12Resource) -> D3D12_TEXTURE_COPY_LOCATION {
        D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: borrowed reference for one CopyTextureRegion call.
            pResource: unsafe { std::mem::transmute_copy(texture) },
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                SubresourceIndex: 0,
            },
        }
    }
    fn buffer(&self, buffer: &ID3D12Resource) -> D3D12_TEXTURE_COPY_LOCATION {
        let [w, h, pitch, _] = self.shape;
        D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: borrowed reference retained by the slot.
            pResource: unsafe { std::mem::transmute_copy(buffer) },
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                    Offset: 0,
                    Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                        Format: self.format,
                        Width: w,
                        Height: h,
                        Depth: 1,
                        RowPitch: pitch,
                    },
                },
            },
        }
    }
    pub(super) fn input(&self, list: &ID3D12GraphicsCommandList, texture: &ID3D12Resource) {
        // SAFETY: same size and format family as the ordinary whole copy, source bracket active.
        unsafe {
            list.CopyTextureRegion(
                &self.buffer(&self.src),
                0,
                0,
                0,
                &Self::texture(texture),
                None,
            )
        }
    }
    pub(super) fn output(&self, list: &ID3D12GraphicsCommandList, back: &ID3D12Resource) {
        // SAFETY: graphics waits for compute, back buffer is in COPY_DEST.
        unsafe {
            list.CopyTextureRegion(&Self::texture(back), 0, 0, 0, &self.buffer(&self.dst), None)
        }
    }
    pub(super) fn send(&self, h: &Host) {
        let gfx = &h.queues[crate::queues::GRAPHICS];
        let q = &self.device.queue;
        let next = self.tick.fetch_add(2, Ordering::Relaxed) + 1;
        // SAFETY: signal before each wait. No CPU wait and no title resources on compute.
        unsafe {
            gfx.Signal(&self.fence, next)
                .and_then(|_| q.Wait(&self.fence, next))
                .unwrap_or_else(|e| fail(format_args!("lighting input fence {e}")));
            crate::paging::execute(q, &[Some(self.list.clone())]);
            q.Signal(&self.fence, next + 1)
                .and_then(|_| gfx.Wait(&self.fence, next + 1))
                .unwrap_or_else(|e| fail(format_args!("lighting output fence {e}")));
        }
    }
}
fn shape(format: DXGI_FORMAT, w: u32, h: u32, quality: &str) -> Option<[u32; 4]> {
    if !matches!(
        format,
        DXGI_FORMAT_R8G8B8A8_UNORM | DXGI_FORMAT_B8G8R8A8_UNORM
    ) || w == 0
        || h == 0
        || w > 4096
        || h > 2160
    {
        return None;
    }
    let tier = match quality {
        "low" => 1,
        "medium" => 2,
        "high" => 3,
        _ => return None,
    };
    Some([w, h, (w * 4).next_multiple_of(256), tier])
}
pub(super) fn prepare(
    h: &Host,
    slot: &mut Option<Arc<Work>>,
    format: DXGI_FORMAT,
    w: u32,
    height: u32,
) -> Option<Arc<Work>> {
    static ON: OnceLock<bool> = OnceLock::new();
    if !*ON.get_or_init(|| {
        std::env::var("JAXE_SCREEN_LIGHT").as_deref() == Ok("1")
            && std::env::var("JAXE_RT").is_ok_and(|s| s.eq_ignore_ascii_case("off"))
            && !crate::queues::one()
            && crate::queues::hw_compute()
    }) {
        return None;
    }
    let dims = shape(format, w, height, crate::shader_replace::contact_quality()?)?;
    static DEVICE: OnceLock<Option<Arc<Device>>> = OnceLock::new();
    let device = DEVICE
        .get_or_init(|| Device::new(h).map(Arc::new))
        .as_ref()?;
    if let Some(work) = slot.as_ref() {
        if work.format == format && work.shape == dims {
            return Some(work.clone());
        }
    }
    let work = Arc::new(Work::new(h, device.clone(), format, dims)?);
    *slot = Some(work.clone());
    tracing::info!(
        width = w,
        height,
        tier = dims[3],
        "screen lighting compute slot"
    );
    Some(work)
}
#[test]
fn restrict_to_supported_sdr_and_align_odd_rows() {
    assert_eq!(
        shape(DXGI_FORMAT_R8G8B8A8_UNORM, 65, 91, "high"),
        Some([65, 91, 512, 3])
    );
    assert!(shape(DXGI_FORMAT_R10G10B10A2_UNORM, 65, 91, "high").is_none());
    assert!(shape(DXGI_FORMAT_B8G8R8A8_UNORM, 4097, 91, "high").is_none());
}

#[test]
#[ignore = "uses an isolated D3D12 adapter"]
fn compute_between_two_direct_submissions_preserves_alpha_and_black() {
    let h = super::host().unwrap();
    let device = Arc::new(Device::new(h).unwrap());
    for quality in ["low", "medium", "high"] {
        let fmt = DXGI_FORMAT_R8G8B8A8_UNORM;
        let dims = shape(fmt, 9, 7, quality).unwrap();
        let size = (dims[2] * dims[1]) as u64;
        let work = Work::new(h, device.clone(), fmt, dims).unwrap();
        let (upload, ptr) = h.upload_buffer(Pool::Upload, size).unwrap();
        let result = h.read_back_buffer(Pool::ReadBack, size).unwrap();
        for input in [0x81000000u32, 0x81808080] {
            // SAFETY: mapped upload spans all padded rows. Both lists
            // complete before the next write or CPU read.
            unsafe {
                std::slice::from_raw_parts_mut(ptr.cast::<u32>(), size as usize / 4).fill(input);
                let before = h.new_list().unwrap();
                before.list.CopyBufferRegion(&work.src, 0, &upload, 0, size);
                before.close();
                h.execute(&[&before]);
                work.send(h);
                let after = h.new_list().unwrap();
                after.list.CopyBufferRegion(&result, 0, &work.dst, 0, size);
                after.close();
                h.execute(&[&after]);
                let mut mapped = std::ptr::null_mut();
                result.Map(0, None, Some(&mut mapped)).unwrap();
                let pixel = mapped.cast::<u32>().add(6 * 64 + 8).read();
                result.Unmap(0, Some(&D3D12_RANGE::default()));
                assert_eq!(pixel >> 24, 0x81);
                if input == 0x81000000 {
                    assert_eq!(pixel, input)
                } else {
                    assert!(pixel & 255 > 128);
                }
            }
        }
        // SAFETY: upload map belongs to this test.
        unsafe { upload.Unmap(0, None) };
    }
}
