//! Live FOV scale for ultrawide, without temporary firing or impact overrides.

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

static AT: AtomicUsize = AtomicUsize::new(0);
static FRAME: AtomicU32 = AtomicU32::new(0);
static START: AtomicU32 = AtomicU32::new(1.0_f32.to_bits());
static WANTED: AtomicU32 = AtomicU32::new(f32::NAN.to_bits());

pub fn installed(at: usize, start: f32) {
    START.store(start.clamp(0.5, 2.0).to_bits(), Ordering::Relaxed);
    AT.store(at, Ordering::Release);
    apply();
}

pub fn ask(value: Option<f64>) {
    let scale = value
        .filter(|v| v.is_finite())
        .map_or(f32::NAN, |v| v.clamp(0.5, 2.0) as f32);
    WANTED.store(scale.to_bits(), Ordering::Relaxed);
    apply();
}

fn wanted() -> f32 {
    let v = f32::from_bits(WANTED.load(Ordering::Relaxed));
    if v.is_nan() {
        f32::from_bits(START.load(Ordering::Relaxed))
    } else {
        v
    }
}

pub fn reapplied() {
    FRAME.fetch_add(1, Ordering::Relaxed);
    apply();
}

fn apply() {
    let at = AT.load(Ordering::Acquire);
    if at == 0 {
        return;
    }
    let scale = wanted();
    unsafe {
        use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
        let mut old = 0u32;
        if VirtualProtect(at as *mut core::ffi::c_void, 4, PAGE_EXECUTE_READWRITE, &mut old) != 0 {
            (at as *mut u32).write_unaligned(scale.to_bits());
            let mut back = 0u32;
            let _ = VirtualProtect(at as *mut core::ffi::c_void, 4, old, &mut back);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_fov_is_clamped_and_held() {
        START.store(1.0_f32.to_bits(), Ordering::Relaxed);
        WANTED.store(f32::NAN.to_bits(), Ordering::Relaxed);
        assert!((wanted() - 1.0).abs() < 0.001);

        ask(Some(1.25));
        assert!((wanted() - 1.25).abs() < 0.001);

        ask(Some(9.0));
        assert!((wanted() - 2.0).abs() < 0.001);

        ask(Some(0.1));
        assert!((wanted() - 0.5).abs() < 0.001);
    }
}

pub fn status() -> String {
    if AT.load(Ordering::Acquire) == 0 {
        "FOV hook unavailable".to_owned()
    } else {
        format!("FOV x{:.2}", wanted())
    }
}
