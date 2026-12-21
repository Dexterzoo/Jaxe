//! Live allocations, not requests. A tag is released when Direct3D drops its last reference.
use super::*;
use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Shape {
    dimension: i32,
    width: u64,
    height: u32,
    layers: u16,
    levels: u16,
    format: i32,
    flags: i32,
    samples: u32,
}

impl From<D3D12_RESOURCE_DESC> for Shape {
    fn from(d: D3D12_RESOURCE_DESC) -> Self {
        Self {
            dimension: d.Dimension.0,
            width: d.Width,
            height: d.Height,
            layers: d.DepthOrArraySize,
            levels: d.MipLevels,
            format: d.Format.0,
            flags: d.Flags.0,
            samples: d.SampleDesc.Count,
        }
    }
}

#[derive(Default)]
struct Ledger(HashMap<Shape, (u64, u64)>);

impl Ledger {
    fn change(&mut self, shape: Shape, bytes: u64, add: bool) {
        if add {
            let item = self.0.entry(shape).or_default();
            item.0 += bytes;
            item.1 += 1;
        } else if let Some(item) = self.0.get_mut(&shape) {
            item.0 -= bytes;
            item.1 -= 1;
            if item.1 == 0 {
                self.0.remove(&shape);
            }
        }
    }
}

static LEDGER: OnceLock<Mutex<Ledger>> = OnceLock::new();
pub(super) fn change(shape: Shape, bytes: u64, add: bool) {
    LEDGER
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .change(shape, bytes, add);
    if add {
        crate::work::TEXTURES.fetch_add(1, Ordering::Relaxed);
    }
}

pub(super) fn report() {
    let Some(ledger) = LEDGER.get() else { return };
    let mut groups: Vec<_> = ledger
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .0
        .iter()
        .map(|(k, v)| (v.0, *k, v.1))
        .collect();
    groups.sort_unstable_by(|a, b| b.cmp(a));
    let total = groups.iter().map(|x| x.0).sum::<u64>();
    // Format only after dropping the ledger lock. Include the tail in the total.
    let mut top = String::new();
    use std::fmt::Write;
    for (bytes, k, count) in groups.iter().take(12) {
        let _ = write!(
            top,
            " {}KiB x{} dim{} {}x{}x{} mip{} fmt{} flags{:x} msaa{} |",
            bytes >> 10,
            count,
            k.dimension,
            k.width,
            k.height,
            k.layers,
            k.levels,
            k.format,
            k.flags,
            k.samples
        );
    }
    tracing::info!(live_kib=total>>10, shapes=groups.len(), %top,"texture allocations");
}

#[test]
fn different_formats_and_last_release_are_counted_separately() {
    let mut ledger = Ledger::default();
    let a = Shape::from(D3D12_RESOURCE_DESC::default());
    let b = Shape { format: 28, ..a };
    ledger.change(a, 64, true);
    ledger.change(a, 64, true);
    ledger.change(b, 128, true);
    ledger.change(a, 64, false);
    assert_eq!(ledger.0[&a], (64, 1));
    ledger.change(a, 64, false);
    assert!(!ledger.0.contains_key(&a));
    assert_eq!(ledger.0[&b], (128, 1));
}
