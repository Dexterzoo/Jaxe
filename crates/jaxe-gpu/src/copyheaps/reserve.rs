//! A small stock of fresh GPU upload heaps. Only the producer calls D3D12
//! to fill it. A miss takes the usual synchronous path. A consumed heap
//! never returns here, even after its last placed resource has gone.

use super::SLAB;
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use windows::Win32::Graphics::Direct3D12::ID3D12Heap;

const CAPACITY: usize = 64;
const HEADROOM: u64 = 256 << 20;
const _: () = assert!(CAPACITY as u64 * SLAB <= 16 << 20);

struct Reserve<T> {
    items: Arc<Mutex<Vec<T>>>,
    wake: mpsc::SyncSender<()>,
}

impl<T: Send + 'static> Reserve<T> {
    fn new(mut make: impl FnMut() -> Option<T> + Send + 'static) -> Option<Self> {
        let items = Arc::new(Mutex::new(Vec::with_capacity(CAPACITY)));
        let stock = Arc::clone(&items);
        let (wake, requests) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("upload heaps".into())
            .spawn(move || {
                while requests.recv().is_ok() {
                    // One producer. Between the size check and the push only
                    // consumers can change the length. Never lock over make.
                    while stock.lock().unwrap_or_else(|e| e.into_inner()).len() < CAPACITY {
                        let Some(heap) = make() else { break };
                        stock.lock().unwrap_or_else(|e| e.into_inner()).push(heap);
                    }
                }
            })
            .ok()?;
        Some(Self { items, wake })
    }

    fn take(&self) -> Option<T> {
        let item = self.items.lock().unwrap_or_else(|e| e.into_inner()).pop();
        let _ = self.wake.try_send(());
        item
    }
}

fn allowed(budget: u64, used: u64) -> bool {
    budget.saturating_sub(used) >= HEADROOM + SLAB
}

static READY: OnceLock<Option<Reserve<ID3D12Heap>>> = OnceLock::new();
#[cfg(test)]
static HITS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub(super) fn take() -> Option<ID3D12Heap> {
    let stock = READY.get_or_init(|| {
        if !crate::perf_flags::aim_streaming() {
            return None;
        }
        let host = crate::host::host()?;
        if !host.gpu_upload_supported() {
            return None;
        }
        Reserve::new(move || {
            let [budget, used, ..] = host.video_memory()?;
            if !allowed(budget, used) {
                return None;
            }
            host.gpu_upload_buffer_heap(crate::hostmem::Pool::Copies, SLAB)
        })
    });
    let heap = stock.as_ref()?.take()?;
    #[cfg(test)]
    HITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Some(heap)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn upload_heap_reserve_stops_at_headroom_limit() {
        assert!(!allowed(0, 1));
        assert!(!allowed(HEADROOM + SLAB, 1));
        assert!(allowed(HEADROOM + SLAB, 0));
    }

    fn wait_for<T>(stock: &Reserve<T>, count: usize) {
        let start = Instant::now();
        while stock.items.lock().unwrap().len() < count {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn empty_reserve_misses_while_producer_is_busy_and_recovers_after_failure() {
        let (tx, rx) = mpsc::channel();
        let (entered, started) = mpsc::channel();
        let stock = Reserve::new(move || {
            entered.send(()).ok()?;
            rx.recv().ok().flatten()
        })
        .unwrap();
        assert_eq!(stock.take(), None);
        // The producer has consumed the first wake. Requests made before
        // then deliberately coalesce and cannot model a retry.
        started.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(stock.take(), None);
        tx.send(None).unwrap();
        started.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(stock.take(), None);
        tx.send(Some(15)).unwrap();
        wait_for(&stock, 1);
        assert_eq!(stock.take(), Some(15));
        assert_eq!(stock.take(), None);
    }

    #[test]
    fn producer_stops_at_capacity_and_never_issues_the_same_item_twice() {
        let mut next = 0;
        let stock = Reserve::new(move || {
            next += 1;
            Some(next)
        })
        .unwrap();
        assert!(stock.take().is_none());
        wait_for(&stock, CAPACITY);
        assert_eq!(stock.items.lock().unwrap().len(), CAPACITY);
        let mut seen = std::collections::HashSet::new();
        for _ in 0..CAPACITY {
            assert!(seen.insert(stock.take().unwrap()));
        }
        wait_for(&stock, CAPACITY);
        assert_eq!(stock.items.lock().unwrap().len(), CAPACITY);
    }

    #[test]
    #[ignore = "isolated D3D12 host, GPU_UPLOAD support, JAXE_PACK_COPIES=1"]
    fn packed_upload_heaps_keep_live_placements_distinct_with_and_without_reserve() {
        let host = crate::host::host().unwrap();
        let wanted = crate::perf_flags::aim_streaming();
        let mut held = Vec::new();
        let mut addresses = std::collections::HashSet::new();
        for i in 0..12 {
            let (buffer, map) = super::super::gpu_upload_buffer(65536, |heap, offset| {
                assert_eq!(offset, (i % 4) * 65536);
                host.card_mapped_buffer_from(heap, offset, 65536, true)
            })
            .unwrap();
            assert!(!map.is_null());
            // SAFETY: a live buffer, retained until the end of the test.
            let gpu = unsafe { buffer.GetGPUVirtualAddress() };
            assert_ne!(gpu, 0);
            assert!(addresses.insert(gpu));
            held.push(buffer);
            if i == 0 && wanted {
                wait_for(READY.get().unwrap().as_ref().unwrap(), 4);
            }
        }
        assert_eq!(
            HITS.load(std::sync::atomic::Ordering::Relaxed),
            if wanted { 2 } else { 0 }
        );
        assert!(crate::descriptor::host::device_removed().is_none());
    }
}
