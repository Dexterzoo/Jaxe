//! Optional positive-only feedback. Count executed SampleLevel requests
//! for the top view mip. No CPU reset races and no eviction on a zero.
//! Each heap has its own UAV. A new slot owner starts at the current value.
use crate::{descriptor::host::HostHeap, hostmem::Pool};
use std::collections::BTreeMap;
use std::sync::{
    Arc, Mutex, OnceLock, Weak,
    atomic::{AtomicU64, Ordering::Relaxed},
};
use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

// Heap view, loop report, lighting report, then private mesh UAVs.
pub(crate) const OFFSET: u32 = 3 + crate::mesh_report::PROBES.len() as u32;

fn target() -> Option<&'static str> {
    static HASH: OnceLock<Option<String>> = OnceLock::new();
    HASH.get_or_init(|| {
        let hash = std::env::var("JAXE_MIP_SAMPLE_SHADER").ok()?;
        (hash.len() == 16 && hash.bytes().all(|c| c.is_ascii_hexdigit())).then_some(hash)
    })
    .as_deref()
}
pub(crate) fn requested() -> bool {
    target().is_some()
}
pub(crate) fn selected(hash: &str) -> bool {
    target().is_some_and(|s| s.eq_ignore_ascii_case(hash))
        && jaxe_shader::emit::view_title_limit() != 0
}

struct Watch {
    last: u32,
    stamp: Arc<AtomicU64>,
}
impl Watch {
    fn observe(&mut self, value: u32, now: u64) -> bool {
        if self.last == value {
            return false;
        }
        self.last = value;
        self.stamp.fetch_max(now, Relaxed);
        true
    }
}

static HEAPS: Mutex<Vec<Weak<Counters>>> = Mutex::new(Vec::new());
pub(crate) struct Counters {
    resource: ID3D12Resource,
    mapped: usize,
    count: u32,
    slots: Mutex<BTreeMap<u32, Watch>>,
}

impl Counters {
    pub(crate) fn new(count: u32) -> Option<Arc<Self>> {
        if count == 0 {
            return None;
        }
        let size = u64::from(count) * 4;
        let (resource, ptr) = crate::host::host()?.shared_buffer(Pool::Diagnostics, size)?;
        // SAFETY: zero one aligned u32 per descriptor before publishing.
        unsafe {
            ptr.write_bytes(0, size as usize);
        }
        let counters = Arc::new(Self {
            resource,
            mapped: ptr as usize,
            count,
            slots: Mutex::default(),
        });
        let mut heaps = HEAPS.lock().unwrap_or_else(|e| e.into_inner());
        heaps.retain(|w| w.strong_count() != 0);
        heaps.push(Arc::downgrade(&counters));
        Some(counters)
    }
    pub(crate) fn show(&self, heap: &HostHeap, slot: u32) {
        heap.raw_uav_at(slot, &self.resource, 0, u64::from(self.count) * 4);
    }
    fn value(&self, index: u32) -> u32 {
        assert!(index < self.count);
        // SAFETY: the retained, persistently mapped diagnostic buffer is
        // written only by 32-bit GPU atomics. Delayed observations are
        // advisory and never authorize releasing a live resource.
        unsafe {
            (self.mapped as *const u32)
                .add(index as usize)
                .read_volatile()
        }
    }
    pub(crate) fn bind(&self, index: u32, stamp: Arc<AtomicU64>) {
        if index < self.count {
            self.slots.lock().unwrap_or_else(|e| e.into_inner()).insert(
                index,
                Watch {
                    last: self.value(index),
                    stamp,
                },
            );
        }
    }
    pub(crate) fn unbind(&self, index: u32) {
        if index < self.count
            && let Some(mut old) = self
                .slots
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&index)
        {
            old.observe(self.value(index), crate::frame::current());
        }
    }
    #[cfg(test)]
    pub(crate) fn gpu_address(&self) -> u64 {
        // SAFETY: the test retains the buffer through the queue fence.
        unsafe { self.resource.GetGPUVirtualAddress() }
    }
    pub(crate) fn sample(&self, now: u64) -> usize {
        let mut slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        slots
            .iter_mut()
            .map(|(&i, w)| usize::from(w.observe(self.value(i), now)))
            .sum()
    }
}

pub(crate) fn poll() {
    if !requested() {
        return;
    }
    let now = crate::frame::current();
    let mut heaps = HEAPS.lock().unwrap_or_else(|e| e.into_inner());
    let mut changed = 0;
    heaps.retain(|heap| {
        let Some(c) = heap.upgrade() else {
            return false;
        };
        changed += c.sample(now);
        true
    });
    if changed > 0 {
        tracing::debug!(now, changed, "sampled fine mip slots");
    }
}

#[test]
fn bound_only_and_rebound_slots_do_not_inherit_gpu_hits() {
    let a = Arc::new(AtomicU64::default());
    let mut watch = Watch {
        last: u32::MAX,
        stamp: a.clone(),
    };
    assert!(!watch.observe(u32::MAX, 11));
    assert_eq!(a.load(Relaxed), 0);
    assert!(watch.observe(0, 12));
    assert_eq!(a.load(Relaxed), 12);
    let mut next = Watch {
        last: 0,
        stamp: Arc::default(),
    };
    assert!(!next.observe(0, 13));
    assert_eq!(next.stamp.load(Relaxed), 0);
    assert!(next.observe(3, 14));
    assert_eq!(a.load(Relaxed), 12);
}
