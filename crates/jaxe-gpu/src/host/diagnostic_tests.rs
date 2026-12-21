use super::*;
use crate::queues::GRAPHICS;

pub(super) fn sub(resource: &ID3D12Resource, index: u32) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: the location borrows the resource until CopyTextureRegion returns.
        pResource: unsafe { std::mem::transmute_copy(resource) },
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
            SubresourceIndex: index,
        },
    }
}
pub(super) fn placed(
    resource: &ID3D12Resource,
    f: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: borrowed as in sub.
        pResource: unsafe { std::mem::transmute_copy(resource) },
        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: f },
    }
}

pub(super) fn submit(h: &Host, list: &ID3D12GraphicsCommandList) {
    // SAFETY: test resources and allocator are kept through this fence.
    unsafe {
        list.Close().unwrap();
        let n = h
            .send_lists(
                &mut h.submitted.lock().unwrap(),
                GRAPHICS,
                &[Some(list.cast().unwrap())],
            )
            .unwrap();
        let event = Latency(CreateEventW(None, false, false, None).unwrap());
        h.fences[GRAPHICS].SetEventOnCompletion(n, event.0).unwrap();
        assert_eq!(
            WaitForSingleObject(event.0, 10000),
            windows::Win32::Foundation::WAIT_OBJECT_0
        );
        h.device.GetDeviceRemovedReason().unwrap();
    }
}

pub(super) fn image() -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: 1024,
        Height: 1024,
        DepthOrArraySize: 1,
        MipLevels: 11,
        Format: DXGI_FORMAT_BC7_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        ..Default::default()
    }
}
fn props() -> D3D12_HEAP_PROPERTIES {
    D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    }
}

#[test]
#[ignore = "isolated D3D12 host with JAXE_FLICKER_DIR set to a temporary directory"]
fn rolling_capture_keeps_the_trigger_and_surrounding_frames() {
    let dir = std::path::PathBuf::from(std::env::var_os("JAXE_FLICKER_DIR").unwrap())
        .join(format!("event-{}-2", std::process::id()));
    assert!(!dir.exists());
    let h = host().unwrap();
    let mut res: Option<ID3D12Resource> = None;
    let desc = D3D12_RESOURCE_DESC {
        Width: 64,
        Height: 64,
        MipLevels: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        ..image()
    };
    // SAFETY: the test submits each frame synchronously on the host's queue.
    unsafe {
        h.device
            .CreateCommittedResource(
                &props(),
                D3D12_HEAP_FLAG_NONE,
                &desc,
                D3D12_RESOURCE_STATE_COPY_DEST,
                None,
                &mut res,
            )
            .unwrap();
    }
    let tex = res.unwrap();
    let mut footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
    let mut size = 0;
    // SAFETY: one subresource and one output footprint.
    unsafe {
        h.device.GetCopyableFootprints(
            &desc,
            0,
            1,
            0,
            Some(&mut footprint),
            None,
            None,
            Some(&mut size),
        )
    };
    for frame in 1..=4 {
        let (lease, list) = h.small_list().unwrap();
        let (upload, ptr) = h.upload_buffer(Pool::Upload, size).unwrap();
        let dest = D3D12_RESOURCE_STATE_COPY_DEST;
        let src = D3D12_RESOURCE_STATE_COPY_SOURCE;
        // SAFETY: the whole upload is mapped, and both resources live through submit.
        unsafe {
            ptr.write_bytes(if frame == 2 { 0 } else { 190 }, size as usize);
            upload.Unmap(0, None);
            if frame > 1 {
                list.ResourceBarrier(&[transition(&tex, src, dest)]);
            }
            list.CopyTextureRegion(&sub(&tex, 0), 0, 0, 0, &placed(&upload, footprint), None);
            list.ResourceBarrier(&[transition(&tex, dest, src)]);
        }
        let picture = crate::screenshot::record(true, &h.device, &list, &tex)
            .unwrap()
            .rolling(frame);
        submit(h, &list);
        lease.closed();
        if frame == 3 {
            crate::screenshot::flash_at(2);
        }
        picture.finish();
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let path = |id| dir.join(format!("frame-{id:09}.png"));
    for _ in 0..100 {
        if path(4).exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let files = [1, 2, 3, 4].map(|i| std::fs::read(path(i)).unwrap());
    assert_eq!(&files[0][..8], b"\x89PNG\r\n\x1a\n");
    assert_ne!(files[0], files[1]);
    assert_eq!(files[0], files[2]);
    assert_eq!(files[2], files[3]);
}
