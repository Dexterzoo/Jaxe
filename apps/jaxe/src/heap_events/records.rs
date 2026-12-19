//! Adapted from sanleesam's VODKA #3802 (15449c1f, GPL-3.0-or-later).
//! The head check in record_rebuilt leaves a dirty set alone when the
//! pool is empty. A different worker can still win the last allocation
//! between that check and the allocator's final, locked check.

use jaxe_game::hooks::RecordPool;
use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicU64, Ordering};

const ORIGINAL: usize = 20_000;
// The title returns records through a fixed-size list once per frame.
const MAX_RECORDS: usize = 40_000;

#[repr(align(64))]
struct Scratch(UnsafeCell<[u8; 64]>);

thread_local! {
    // The title releases its lock before writing the 48-byte record. Each
    // worker completes that write before it asks for another allocation.
    static SCRATCH: Scratch = const { Scratch(UnsafeCell::new([0; 64])) };
}

extern "system" fn full() -> *mut u8 {
    static REFUSED: AtomicU64 = AtomicU64::new(0);
    let count = REFUSED.fetch_add(1, Ordering::Relaxed) + 1;
    if count.is_power_of_two() {
        tracing::warn!(
            count,
            "record48: allocation lost, draw may temporarily lack textures"
        );
    }
    SCRATCH.with(|slot| slot.0.get().cast())
}

// At the allocator's exit, rsi points at the output index, eax holds
// that index and rdi is the record address. On failure publish only the
// title's own permanent "none" index. The scratch address stays local.
fn allocation_result(none: usize) -> Vec<u8> {
    let mut code = vec![0x48, 0x85, 0xff, 0x75, 0]; // test rdi,rdi; jnz store
    code.extend([0x48, 0x83, 0xec, 0x28, 0x48, 0xb8]); // sub rsp,40; mov rax,full
    code.extend((full as *const () as usize).to_le_bytes());
    code.extend([0xff, 0xd0, 0x48, 0x83, 0xc4, 0x28]); // call rax; add rsp,40
    code.extend([0x48, 0x89, 0xc7, 0x48, 0xb9]); // mov rdi,rax; mov rcx,none
    code.extend(none.to_le_bytes());
    code.extend([0x8b, 0x01]); // mov eax,[rcx]
    code[4] = (code.len() - 5) as u8;
    code.extend([0x89, 0x06, 0x48, 0x89, 0xf8, 0xc3]); // store index; return rdi
    code
}

// Grow only in the known Series S/X layout. The pool is the last
// allocation in an already committed region.
fn expanded_bytes(
    r: &RecordPool,
    records: usize,
    pool: (usize, usize),
    region: (usize, usize),
) -> Option<u32> {
    if region.0 == 0
        || region.1 != 49_283_072
        || pool.0 != region.0.checked_add(37_748_736)?
        || pool.1 != ORIGINAL.checked_mul(r.record)?
    {
        return None;
    }
    let bytes = records.min(MAX_RECORDS).checked_mul(r.record)?;
    let end = region.0.checked_add(region.1)?;
    if bytes <= pool.1 || pool.0.checked_add(bytes)? > end {
        return None;
    }
    bytes.try_into().ok()
}

fn after_layout(_: usize, records: usize) {
    let Some((table, base)) = super::TABLE.get() else {
        return;
    };
    let r = &table.record_pool;
    // SAFETY: this build's layout has just been published on this thread.
    // The title will initialize its free list and GPU view from the size.
    unsafe {
        let read = |rva: usize| super::global::<usize>(base + rva);
        let size = (base + r.bytes) as *mut u32;
        let pool = (read(r.records), size.read_volatile() as usize);
        let region = (read(r.region), read(r.region_size));
        if let Some(bytes) = expanded_bytes(r, records, pool, region) {
            size.write_volatile(bytes);
            tracing::info!(
                records = bytes as usize / r.record,
                "record48: pool expanded"
            );
        } else {
            tracing::warn!("record48: unexpected layout, keeping the original capacity");
        }
    }
}

fn requested(value: Option<&str>) -> usize {
    match value.map(str::trim).filter(|s| !s.is_empty()) {
        None => MAX_RECORDS,
        Some(text) => match text.parse::<usize>() {
            Ok(0) => 0,
            Ok(n) => n.clamp(ORIGINAL, MAX_RECORDS),
            Err(_) => {
                tracing::warn!("record48: invalid JAXE_RECORD_POOL, using {MAX_RECORDS} records");
                MAX_RECORDS
            }
        },
    }
}

pub(super) fn install(base: usize, r: &RecordPool) {
    let records = requested(std::env::var("JAXE_RECORD_POOL").ok().as_deref());
    if records == 0 {
        return;
    }
    let code = allocation_result(base + r.none);
    // SAFETY: table chosen by image hash before the title runs. These are
    // two whole instructions with one entry. The allocator has released
    // its lock, rsp is aligned and no volatile inputs survive this point.
    if let Err(e) = unsafe { jaxe_loader::call_stub(base + r.taken.rva, r.taken.entry, &code) } {
        tracing::warn!("record48: allocation guard unavailable, original capacity retained: {e}");
        return;
    }
    tracing::info!("record48: allocation guard installed");
    if records > ORIGINAL {
        let site = &r.laid_out;
        // SAFETY: checked, returning layout call in that same image.
        if let Err(e) =
            unsafe { jaxe_loader::call_after(base + site.rva, &site.bytes, after_layout, records) }
        {
            tracing::warn!("record48: pool expansion unavailable: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Barrier;

    static NONE: u32 = 77;

    fn pool() -> super::RecordPool {
        jaxe_game::hooks::hooks("b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93")
            .unwrap()
            .heap_events
            .unwrap()
            .record_pool
    }

    #[test]
    fn default_expands_to_40000_only_for_the_known_layout() {
        use super::{expanded_bytes, requested};
        let r = pool();
        let region = (0x4ebd_0000, 49_283_072);
        let extent = (0x50fd_0000, 960_000);
        let count = requested(None);
        assert_eq!(count, 40_000);
        assert_eq!(expanded_bytes(&r, count, extent, region), Some(1_920_000));
        assert_eq!(
            expanded_bytes(&r, usize::MAX, extent, region),
            Some(1_920_000)
        );
        for other in [
            (0, extent.1),
            (extent.0 + 48, extent.1),
            (extent.0, 960_048),
        ] {
            assert_eq!(expanded_bytes(&r, count, other, region), None);
        }
        for other in [
            (0, region.1),
            (region.0, region.1 - 1),
            (usize::MAX, region.1),
        ] {
            assert_eq!(expanded_bytes(&r, count, extent, other), None);
        }
    }

    #[test]
    fn overrides_keep_the_original_size_or_select_a_bounded_capacity() {
        use super::{expanded_bytes, requested};
        let r = pool();
        let region = (0x4ebd_0000, 49_283_072);
        let extent = (0x50fd_0000, 960_000);
        for value in ["", " ", "bad", "40000", "40001"] {
            assert_eq!(requested(Some(value)), 40_000);
        }
        assert_eq!(requested(Some("0")), 0);
        for value in ["1", "20000"] {
            assert_eq!(requested(Some(value)), 20_000);
            assert_eq!(
                expanded_bytes(&r, requested(Some(value)), extent, region),
                None
            );
        }
        let count = requested(Some(" 30000 "));
        assert_eq!(expanded_bytes(&r, count, extent, region), Some(1_440_000));
    }

    // Model the allocator after its final check, with the exact two instructions
    // from the title. Return the destination without writing through it.
    #[unsafe(naked)]
    unsafe extern "system" fn allocate(out: &mut u32, record: *mut u8, index: u32) -> *mut u8 {
        core::arch::naked_asm!(
            "push rsi",
            "push rdi",
            "sub rsp, 40",
            "mov rsi, rcx",
            "mov rdi, rdx",
            "mov eax, r8d",
            ".byte 0x89, 0x06, 0x48, 0x89, 0xf8",
            "add rsp, 40",
            "pop rdi",
            "pop rsi",
            "ret",
        )
    }

    #[test]
    fn losing_the_last_record_returns_none_and_distinct_worker_storage() {
        let code = super::allocation_result(&raw const NONE as usize);
        // SAFETY: private fixture, before starting the workers. call_stub
        // checks the exact two instructions following the 15-byte setup.
        let site = allocate as *const () as usize + 15;
        unsafe { jaxe_loader::call_stub(site, pool().taken.entry, &code) }.unwrap();
        let mut record = [0u8; 48];
        let mut index = 0;
        // SAFETY: the fixture stores through out and returns the supplied pointer.
        let ptr = unsafe { allocate(&mut index, record.as_mut_ptr(), 42) };
        assert_eq!(ptr, record.as_mut_ptr());
        assert_eq!(index, 42);

        // A nonempty snapshot does not reserve anything. One worker succeeds
        // above. Others receive null at the allocator's final check.
        assert!(!super::super::record_head_empty(42));
        const WORKERS: usize = 8;
        let ready = Barrier::new(WORKERS);
        std::thread::scope(|scope| {
            let workers: Vec<_> = (1..=WORKERS as u8)
                .map(|pattern| {
                    let ready = &ready;
                    scope.spawn(move || {
                        let mut index = 0;
                        // SAFETY: allocate never dereferences its record argument.
                        let ptr = unsafe { allocate(&mut index, std::ptr::null_mut(), 999) };
                        ready.wait();
                        assert!(!ptr.is_null(), "null destination after a nonempty snapshot");
                        assert_eq!(index, NONE);
                        assert_eq!(ptr.addr() % 64, 0);
                        assert_eq!(ptr, super::SCRATCH.with(|slot| slot.0.get().cast()));
                        // SAFETY: each thread has its own aligned scratch record.
                        unsafe {
                            ptr.write_bytes(pattern, 48);
                            assert_eq!(ptr.cast::<[u8; 48]>().read(), [pattern; 48]);
                        }
                        ptr.addr()
                    })
                })
                .collect();
            let addresses: std::collections::HashSet<_> =
                workers.into_iter().map(|w| w.join().unwrap()).collect();
            assert_eq!(addresses.len(), WORKERS);
        });
    }
}
