use super::*;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R32_TYPELESS, DXGI_SAMPLE_DESC};
use windows::core::Interface;

const SHADER_BIN_OFFSETS: &str = "8dd8d739047fe557";

#[test]
fn shader_bin_offsets_stay_out_of_the_work_pack() {
    assert!(!work_compute(SHADER_BIN_OFFSETS));
    assert_eq!(WORK_KERNELS.len(), 8);
}

#[test]
#[ignore = "requires JAXE_TEST_SHADER_CACHE, compiled replacement pack and a wave64 D3D12 device"]
fn shader_work_creates_nine_compute_pipelines_and_rejects_mismatches() {
    use jaxe_shader::emit::{self, host::Host, validator::Validator};
    // Run this ignored test alone. Adapter state and the pack are process-wide.
    let cache = std::fs::read(std::env::var_os("JAXE_TEST_SHADER_CACHE").unwrap()).unwrap();
    let mut records = cache.strip_prefix(b"VICPSHD1").unwrap();
    emit::set_host_amd(true);
    emit::set_host_rdna(true);
    emit::set_host_max_wave(64);
    emit::set_host_native_16bit(true);
    emit::set_view_heap_limit(999_999);
    emit::set_view_title_limit(606_782);
    let device = Host::new().unwrap();
    let mut validator = Validator::load(Validator::default_path().as_deref()).unwrap();
    open().unwrap();
    // Include the retired shader even when an older pack still contains its DXIL.
    let mut remaining = vec![
        "1ea7e2dbf731c8dc", "27eda70a9b51b1b7", "2809db6c31de483d",
        "4115dd63f99a09d7", "488b12f581b37bfc", "4a05640ec16718ad",
        "889d32cc4e668148", SHADER_BIN_OFFSETS, "fd46520032208bed",
    ];
    while let Some((size, rest)) = records.split_first_chunk::<4>() {
        let (input, next) = rest.split_at(u32::from_le_bytes(*size) as usize);
        records = next;
        let hash = blake3::hash(input).to_hex();
        let hash = &hash[..16];
        let Some(index) = remaining.iter().position(|&id| id == hash) else {
            continue;
        };
        let mut host = emit::translate(input).unwrap();
        let original = host.dxil.clone();
        let mut mismatch = host.clone();
        mismatch.user_data[0].index += 1;
        assert!(apply(hash, "compute", &mut mismatch).is_none());
        assert_eq!(mismatch.dxil, original);
        emit::set_host_max_wave(32);
        assert!(apply(hash, "compute", &mut host).is_none());
        emit::set_host_max_wave(64);
        emit::set_view_title_limit(511_000);
        assert!(apply(hash, "compute", &mut host).is_none());
        emit::set_view_title_limit(606_782);
        assert_eq!(host.dxil, original);
        let path = apply(hash, "compute", &mut host);
        assert_eq!(
            packed_solver(hash, path),
            emit::shader_work() && hash == STRAND_SOLVER
        );
        if emit::shader_work() && hash != SHADER_BIN_OFFSETS {
            assert!(path.is_some(), "no replacement for {hash}");
            assert_ne!(host.dxil, original);
        } else {
            assert!(path.is_none(), "unexpected replacement for {hash}");
            assert!(file(hash, "compute").is_none());
            assert_eq!(host.dxil, original);
        }
        validator
            .validate(&mut host.dxil)
            .unwrap_or_else(|e| panic!("{hash}: {e}"));
        let pipeline = device
            .compute_pipeline(&host)
            .unwrap_or_else(|e| panic!("{hash}: {e}"));
        if hash == "4115dd63f99a09d7" {
            check_previous_positions(&device.device, &pipeline.0, &pipeline.1);
        }
        println!("validated {hash}, replacement={}", path.is_some());
        remaining.swap_remove(index);
    }
    assert!(remaining.is_empty(), "missing inputs {remaining:?}");
    assert!(!packed_solver(STRAND_SOLVER, None));
    assert!(!packed_solver(
        STRAND_SOLVER,
        Some(Path::new("custom/shader.dxil"))
    ));
}

// A split dispatch starting at group one has three active vertices. Compare
// the whole buffer, including the inactive lanes, prefix, padding and source.
fn check_previous_positions(
    device: &ID3D12Device,
    root: &ID3D12RootSignature,
    pso: &ID3D12PipelineState,
) {
    use crate::host::transition;
    const SIZE: usize = 8192;
    let buffer = |kind, state, flags| {
        let mut resource: Option<ID3D12Resource> = None;
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: SIZE as u64,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: flags,
            ..Default::default()
        };
        // SAFETY: the resource owns its heap and is retained through the fence.
        unsafe {
            device
                .CreateCommittedResource(
                    &D3D12_HEAP_PROPERTIES {
                        Type: kind,
                        ..Default::default()
                    },
                    D3D12_HEAP_FLAG_NONE,
                    &desc,
                    state,
                    None,
                    &mut resource,
                )
                .unwrap();
        }
        resource.unwrap()
    };
    let upload = |words: &[u32]| {
        assert!(std::mem::size_of_val(words) <= SIZE);
        let b = buffer(
            D3D12_HEAP_TYPE_UPLOAD,
            D3D12_RESOURCE_STATE_GENERIC_READ,
            D3D12_RESOURCE_FLAG_NONE,
        );
        // SAFETY: the upload buffer holds SIZE bytes and is not in flight.
        unsafe {
            let mut dst = std::ptr::null_mut();
            b.Map(0, None, Some(&mut dst)).unwrap();
            std::ptr::write_bytes(dst.cast::<u8>(), 0, SIZE);
            std::ptr::copy_nonoverlapping(words.as_ptr(), dst.cast(), words.len());
            b.Unmap(0, None);
        }
        b
    };
    let mut entries = [0; 36];
    entries[2 + 672 / 32] = 1;
    entries[2 + 1056 / 32] = 3;
    let tables = upload(&entries);
    let shifts = upload(&[0, 4, 12, 8]);
    let strides = upload(&[0, 4, 4, 4]);
    let mut instance = [0; 90];
    instance[1 + 288 / 4] = 2;
    instance[1 + 240 / 4] = 72;
    instance[1 + 244 / 4] = 1;
    let instances = upload(&instance);
    let mut asset = [0; 25];
    asset[3 + 84 / 4] = 67 << 8;
    let assets = upload(&asset);
    let mut words = [0xcccccccc; SIZE / 4];
    for i in 0..67 {
        let src = 2 + (1 + i) * 9;
        words[src..src + 3].copy_from_slice(&[i as u32, 127 + i as u32, 255 - i as u32]);
    }
    let initial = upload(&words);
    for i in 64..67 {
        let src = 2 + (1 + i) * 9;
        let dst = 2 + (72 + i) * 9 + 3;
        words.copy_within(src..src + 3, dst);
    }
    let copy = D3D12_RESOURCE_STATE_COPY_DEST;
    let uav = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
    let result = buffer(
        D3D12_HEAP_TYPE_DEFAULT,
        copy,
        D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
    );
    let back = buffer(D3D12_HEAP_TYPE_READBACK, copy, D3D12_RESOURCE_FLAG_NONE);
    // SAFETY: descriptor indices, offsets and raw view lengths are bounded by
    // these allocations. All resources stay alive until the queue signals.
    unsafe {
        let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        let heap: ID3D12DescriptorHeap = device
            .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: kind,
                NumDescriptors: 4,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })
            .unwrap();
        let slot = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE {
            ptr: heap.GetCPUDescriptorHandleForHeapStart().ptr
                + i * device.GetDescriptorHandleIncrementSize(kind) as usize,
        };
        let srv = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_R32_TYPELESS,
            ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Buffer: D3D12_BUFFER_SRV {
                    NumElements: (SIZE / 4) as u32,
                    Flags: D3D12_BUFFER_SRV_FLAG_RAW,
                    ..Default::default()
                },
            },
        };
        device.CreateShaderResourceView(&instances, Some(&srv), slot(1));
        device.CreateShaderResourceView(&assets, Some(&srv), slot(2));
        let out = D3D12_UNORDERED_ACCESS_VIEW_DESC {
            Format: DXGI_FORMAT_R32_TYPELESS,
            ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
            Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                Buffer: D3D12_BUFFER_UAV {
                    NumElements: (SIZE / 4) as u32,
                    Flags: D3D12_BUFFER_UAV_FLAG_RAW,
                    ..Default::default()
                },
            },
        };
        device.CreateUnorderedAccessView(&result, None, Some(&out), slot(3));
        let queue: ID3D12CommandQueue = device
            .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default())
            .unwrap();
        let kind = D3D12_COMMAND_LIST_TYPE_DIRECT;
        let alloc: ID3D12CommandAllocator = device.CreateCommandAllocator(kind).unwrap();
        let list: ID3D12GraphicsCommandList =
            device.CreateCommandList(0, kind, &alloc, pso).unwrap();
        list.CopyBufferRegion(&result, 0, &initial, 0, SIZE as u64);
        list.ResourceBarrier(&[transition(&result, copy, uav)]);
        list.SetDescriptorHeaps(&[Some(heap.clone())]);
        list.SetComputeRootSignature(root);
        let mut constants = [0u32; 12];
        constants[4] = 64;
        constants[10] = 1;
        list.SetComputeRoot32BitConstants(0, 12, constants.as_ptr().cast(), 0);
        list.SetComputeRootShaderResourceView(1, tables.GetGPUVirtualAddress());
        list.SetComputeRootShaderResourceView(2, shifts.GetGPUVirtualAddress());
        list.SetComputeRootShaderResourceView(3, strides.GetGPUVirtualAddress());
        list.Dispatch(1, 1, 1);
        list.ResourceBarrier(&[transition(&result, uav, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
        list.CopyBufferRegion(&back, 0, &result, 0, SIZE as u64);
        list.Close().unwrap();
        let cmd: ID3D12CommandList = list.cast().unwrap();
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
        queue.ExecuteCommandLists(&[Some(cmd)]);
        queue.Signal(&fence, 1).unwrap();
        let start = std::time::Instant::now();
        while fence.GetCompletedValue() < 1 {
            device.GetDeviceRemovedReason().unwrap();
            assert!(start.elapsed().as_secs() < 15);
            std::thread::yield_now();
        }
        device.GetDeviceRemovedReason().unwrap();
        let mut mapped = std::ptr::null_mut();
        back.Map(0, None, Some(&mut mapped)).unwrap();
        let actual = std::slice::from_raw_parts(mapped.cast::<u32>(), SIZE / 4);
        for (i, (a, b)) in actual.iter().zip(words).enumerate() {
            assert_eq!(*a, b, "previous position buffer word {i}");
        }
        back.Unmap(0, None);
    }
}
