//! An opt-in camera multiplier. The verified native camera path reads the same
//! data word at every evaluation. No frame polling or writes to executable memory.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

static REQUEST: AtomicU32 = AtomicU32::new(f32::NAN.to_bits());
static CONTROL: OnceLock<Control> = OnceLock::new();

struct Control {
    scale: &'static AtomicU32,
    default: f32,
}

impl Control {
    fn apply(&self, value: Option<f32>) {
        self.scale.store(value.unwrap_or(self.default).to_bits(), Ordering::Relaxed);
    }
}

pub fn requested() -> Option<f64> {
    let v = f32::from_bits(REQUEST.load(Ordering::Relaxed));
    v.is_finite().then_some(f64::from(v))
}

pub fn installed(scale: &'static AtomicU32, default: Option<f64>) {
    let control = CONTROL.get_or_init(|| Control {
        scale,
        default: default.unwrap_or(1.0) as f32,
    });
    control.apply(requested().map(|v| v as f32));
}

pub(super) fn available() -> bool {
    CONTROL.get().is_some()
}

pub(super) fn ask(value: Option<f64>) {
    let scale = value.filter(|v| v.is_finite()).map(|v| v.clamp(0.8, 2.0) as f32);
    REQUEST.store(scale.unwrap_or(f32::NAN).to_bits(), Ordering::Relaxed);
    if let Some(control) = CONTROL.get() {
        control.apply(scale);
    }
}

pub(super) fn status() -> String {
    CONTROL.get().map_or_else(String::new, |c| {
        format!("FOV ×{:.2}", f32::from_bits(c.scale.load(Ordering::Relaxed)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_value_and_reset_reach_the_camera_input() {
        static INPUT: AtomicU32 = AtomicU32::new(0);
        let control = Control { scale: &INPUT, default: 1.15 };
        for (request, expected) in [(Some(1.25), 1.25), (Some(1.0), 1.0), (None, 1.15)] {
            control.apply(request);
            assert_eq!(f32::from_bits(INPUT.load(Ordering::Relaxed)), expected);
        }
    }
}
