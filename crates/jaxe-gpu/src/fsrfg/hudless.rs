//! An opt-in copy of the pre-UI scene for AMD's swap-chain presenter.
//! Four rotating copies follow VGLALALA/vodka-rdna 20b03d55. Jaxe also
//! waits for outstanding presents before a slot can be reused.

use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_RESOURCE_DESC, D3D12_RESOURCE_STATE_COPY_DEST as DEST,
    D3D12_RESOURCE_STATE_COPY_SOURCE as SOURCE,
    D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE as READ, ID3D12GraphicsCommandList,
    ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::DXGI_SWAP_CHAIN_DESC1;

use crate::host::transition;

pub(crate) fn requested() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("JAXE_FSR_FG_PROXY_HUDLESS").is_ok_and(|s| s.trim() == "1"))
}

fn matches_chain(desc: &D3D12_RESOURCE_DESC, chain: &DXGI_SWAP_CHAIN_DESC1) -> bool {
    !super::hdr(chain.Format)
        && desc.Width == u64::from(chain.Width)
        && desc.Height == chain.Height
        && desc.Format == chain.Format
        && desc.SampleDesc.Count == 1
        && chain.SampleDesc.Count == 1
        && desc.DepthOrArraySize == 1
        && desc.MipLevels == 1
}

const SLOTS: usize = 4;

struct Ring<T> {
    textures: [T; SLOTS],
    next: Mutex<usize>,
}

impl<T> Ring<T> {
    fn new(mut make: impl FnMut() -> Option<T>) -> Option<Self> {
        let textures = [make()?, make()?, make()?, make()?];
        Some(Self {
            textures,
            next: Mutex::new(0),
        })
    }

    // Only the presenting thread records copies. A failed drain must leave
    // all four slots unavailable, even if the next frame has no capture.
    fn take(&self, drain: impl FnOnce() -> bool) -> Option<&T> {
        let mut next = self.next.lock().unwrap_or_else(|e| e.into_inner());
        if *next == SLOTS {
            if !drain() {
                return None;
            }
            *next = 0;
        }
        let slot = &self.textures[*next];
        *next += 1;
        Some(slot)
    }
}

// One context has one display size and format. Keep its copies alive until
// Context::drop waits for the proxy and detaches the effect.
#[derive(Default)]
pub(super) struct Scenes(OnceLock<Option<Ring<ID3D12Resource>>>);

impl Scenes {
    pub(super) fn prepare(
        &self,
        list: &ID3D12GraphicsCommandList,
        source: &ID3D12Resource,
        chain: &DXGI_SWAP_CHAIN_DESC1,
        drain: impl FnOnce() -> bool,
    ) -> Option<&ID3D12Resource> {
        // SAFETY: this is the live, single-plane capture from hudless::presented.
        let desc = unsafe { source.GetDesc() };
        if !matches_chain(&desc, chain) {
            return None;
        }
        let ring = self
            .0
            .get_or_init(|| {
                let ring = Ring::new(|| crate::dlssfg::texture(&desc, READ))?;
                tracing::info!(
                    width = desc.Width,
                    height = desc.Height,
                    format = desc.Format.0,
                    "FSR frame generation: pre-UI copies ready for AMD's presenter"
                );
                Some(ring)
            })
            .as_ref()?;
        let copy = ring.take(drain)?;
        record_copy(list, source, copy);
        Some(copy)
    }
}

fn record_copy(list: &ID3D12GraphicsCommandList, source: &ID3D12Resource, copy: &ID3D12Resource) {
    // SAFETY: dlssfg already transitioned the capture for compute reads.
    // The destination is an independent, idle texture with the same desc.
    // Restore both so the caller can return the capture to COPY_DEST.
    unsafe {
        list.ResourceBarrier(&[
            transition(source, READ, SOURCE),
            transition(copy, READ, DEST),
        ]);
        list.CopyResource(copy, source);
        list.ResourceBarrier(&[
            transition(source, SOURCE, READ),
            transition(copy, DEST, READ),
        ]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_SAMPLE_DESC,
    };

    #[test]
    fn only_a_matching_capture_can_be_sent_to_the_proxy() {
        let chain = DXGI_SWAP_CHAIN_DESC1 {
            Width: 3440,
            Height: 1440,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            ..Default::default()
        };
        let capture = D3D12_RESOURCE_DESC {
            Width: 3440,
            Height: 1440,
            Format: chain.Format,
            SampleDesc: chain.SampleDesc,
            MipLevels: 1,
            DepthOrArraySize: 1,
            ..Default::default()
        };
        assert!(matches_chain(&capture, &chain));
        let scrgb = super::super::DXGI_FORMAT_R16G16B16A16_FLOAT;
        assert!(!matches_chain(
            &D3D12_RESOURCE_DESC {
                Format: scrgb,
                ..capture
            },
            &DXGI_SWAP_CHAIN_DESC1 {
                Format: scrgb,
                ..chain
            },
        ));
        for other in [
            D3D12_RESOURCE_DESC {
                Width: 2560,
                ..capture
            },
            D3D12_RESOURCE_DESC {
                Height: 1080,
                ..capture
            },
            D3D12_RESOURCE_DESC {
                Format: DXGI_FORMAT_R10G10B10A2_UNORM,
                ..capture
            },
            D3D12_RESOURCE_DESC {
                MipLevels: 2,
                ..capture
            },
        ] {
            assert!(!matches_chain(&other, &chain));
        }
    }

    #[test]
    fn a_failed_present_wait_cannot_reuse_an_in_flight_copy() {
        let mut ids = 0..SLOTS;
        let ring = Ring::new(|| ids.next()).unwrap();
        for slot in 0..SLOTS {
            assert_eq!(ring.take(|| panic!("unused slot")), Some(&slot));
        }
        assert_eq!(ring.take(|| false), None);
        assert_eq!(ring.take(|| false), None);
        assert_eq!(ring.take(|| true), Some(&0));
        assert_eq!(ring.take(|| panic!("already drained")), Some(&1));
    }

    #[test]
    fn incomplete_allocation_disables_the_ring() {
        let mut ids = 0..SLOTS - 1;
        assert!(Ring::new(|| ids.next()).is_none());
    }
}
