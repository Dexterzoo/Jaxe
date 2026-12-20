//! Apply an opt-in multiplier to the single-use copy read by the main viewport.
//! The camera keeps its own lens, including any transient aim or impact response.
//! Viewport layout reference: skuza-oss/vodka#2541 (bfe5806), build 1.0.2.1.

use jaxe_loader::callhook::{self, Regs};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

const RETAIL: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
const VIEWPORT_CALL: usize = 0x04a2_4896;
const CREATE_VIEWPORT: usize = 0x0087_4e80;
const VERTICAL_DEGREES: usize = 0x50;
static CHOICE: AtomicU32 = AtomicU32::new(f32::NAN.to_bits());
static ACTIVE: OnceLock<Camera> = OnceLock::new();

struct Camera {
    base: usize,
    fallback: f32,
}

fn requested() -> Option<f32> {
    let v = f32::from_bits(CHOICE.load(Ordering::Relaxed));
    v.is_finite().then_some(v)
}

pub(super) fn available() -> bool {
    ACTIVE.get().is_some()
}

pub(super) fn ask(value: Option<f64>) {
    let v = value
        .filter(|v| v.is_finite())
        .map_or(f32::NAN, |v| v.clamp(0.8, 2.0) as f32);
    CHOICE.store(v.to_bits(), Ordering::Relaxed);
}

pub(super) fn status() -> String {
    ACTIVE.get().map_or_else(String::new, |camera| {
        format!("FOV ×{:.2}", requested().unwrap_or(camera.fallback))
    })
}

// Scaling the visible height at unit distance keeps the title's zoom ratios.
// Leave tight scopes alone and blend the multiplier in up to a normal view.
fn vertical(native: f32, scale: f32) -> f32 {
    if scale == 1.0
        || native <= 20.0
        || !(0.0..130.0).contains(&native)
        || !(0.5..=2.0).contains(&scale)
    {
        return native;
    }
    let weight = ((native - 20.0) / 30.0).min(1.0);
    let extent = (native.to_radians() * 0.5).tan() * (1.0 + weight * (scale - 1.0));
    (2.0 * extent.atan()).to_degrees().min(130.0)
}

unsafe extern "C" fn viewport(regs: *mut Regs) {
    let Some(camera) = ACTIVE.get() else { return };
    let scale = requested().unwrap_or(camera.fallback);
    // SAFETY: installation checks the full build and the exact viewport call.
    // The title passes its temporary frame as the second argument. No address
    // into the frame is kept after this callback.
    unsafe {
        let frame = (*regs).rdx as *mut u8;
        if frame.is_null() || scale == 1.0 || !crate::mousehook::gameplay_camera_in(camera.base) {
            return;
        }
        let lens = frame.add(VERTICAL_DEGREES).cast::<f32>();
        let native = lens.read_unaligned();
        let adjusted = vertical(native, scale);
        if native.to_bits() != adjusted.to_bits() {
            lens.write_unaligned(adjusted);
        }
    }
}

/// # Safety
/// The original image identified by hash is mapped at base. No title thread runs yet.
pub unsafe fn install(hash: &str, base: usize, fallback: Option<f64>) -> bool {
    if requested().is_none() {
        return false;
    }
    if !hash.eq_ignore_ascii_case(RETAIL) || base == 0 || available() {
        tracing::warn!("camera multiplier unavailable on this build");
        return false;
    }
    // SAFETY: the verified image above and the caller's startup guarantee.
    // redirect_call also verifies the destination before changing anything.
    if let Err(error) =
        unsafe { callhook::redirect_call(base + VIEWPORT_CALL, base + CREATE_VIEWPORT, viewport) }
    {
        tracing::warn!(%error, "camera multiplier unavailable");
        return false;
    }
    let fallback = fallback.filter(|v| (0.5..=2.0).contains(v)).unwrap_or(1.0) as f32;
    ACTIVE.set(Camera { base, fallback }).is_ok()
}

#[cfg(test)]
pub(crate) fn test_camera(fallback: f32) -> impl Fn(f32) -> f32 {
    // This fixture runs only in the isolated menu test child.
    // SAFETY: an unsupported build must be rejected before using the image.
    assert!(!unsafe { install("unknown", 1, None) });
    assert!(!available());
    let base = crate::mousehook::test_gameplay_image();
    ACTIVE.set(Camera { base, fallback }).ok().unwrap();
    |native| {
        let mut frame = [0u8; VERTICAL_DEGREES + 4];
        frame[VERTICAL_DEGREES..].copy_from_slice(&native.to_ne_bytes());
        // SAFETY: Regs contains only integers. The temporary frame includes the
        // full lens field and the synthetic image stays alive in the child.
        unsafe {
            let mut regs: Regs = std::mem::zeroed();
            regs.rdx = frame.as_mut_ptr() as u64;
            viewport(&mut regs);
        }
        f32::from_ne_bytes(frame[VERTICAL_DEGREES..].try_into().unwrap())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scopes_reset_and_bad_lenses_pass_through() {
        for original in [0.0, 15.0, 20.0, 135.0, f32::INFINITY, f32::NAN] {
            assert_eq!(vertical(original, 1.25).to_bits(), original.to_bits());
        }
        for original in [25.0, 44.0, 50.0, 90.0] {
            assert_eq!(vertical(original, 1.0), original);
            assert!(vertical(original, 1.25) > original);
            assert!(vertical(original, 0.8) < original);
        }
        assert_eq!(vertical(125.0, 2.0), 130.0);
        let half = |f: f32| (f.to_radians() / 2.0).tan();
        assert!((half(vertical(50.0, 1.25)) / half(50.0) - 1.25).abs() < 0.00001);
    }
}
