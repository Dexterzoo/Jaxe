//! Immediate SSE4a fields on hosts that lack them. Each site gets an
//! immutable leaf sequence. Legacy SSE encodings preserve flags, the stack,
//! other registers and the upper halves of YMM registers.
use super::*;
use std::sync::atomic::Ordering::{Acquire, Release};

struct Site {
    ip: AtomicU64,
    target: AtomicU64,
}

// near_block can be part of a shared reservation. Bound even failed
// protection/publication attempts, whose pages cannot be freed separately.
#[cfg(windows)]
static PAGES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

static SITES: [Site; 128] = [const {
    Site {
        ip: AtomicU64::new(0),
        target: AtomicU64::new(0),
    }
}; 128];

pub(super) fn installed(ip: u64, target: u64) -> bool {
    SITES
        .iter()
        .take_while(|s| s.ip.load(Acquire) != 0)
        .any(|s| s.ip.load(Acquire) == ip && s.target.load(Relaxed) == target)
}

#[cfg(windows)]
pub(super) fn supported() -> bool {
    !std::is_x86_feature_detected!("sse4a")
        && std::is_x86_feature_detected!("ssse3")
        && std::is_x86_feature_detected!("cmpxchg16b")
}

#[cfg(windows)]
fn encode(op: Op, start: u64, back: u64) -> Option<[u8; 48]> {
    let mut image = [0xcc; 48];
    let mut at = 0;
    let mut put = |bytes: &[u8]| {
        image[at..at + bytes.len()].copy_from_slice(bytes);
        at += bytes.len();
        at
    };
    let mut mask = [0; 16];
    let dst = match op {
        Op::Extrq {
            dst,
            field: Field::Immediate { len, index },
        } => {
            // psrlq dst, index. The subsequent AND clears the high qword.
            put(&[0x66]);
            if dst >= 8 {
                put(&[0x41]);
            }
            put(&[0x0f, 0x73, 0xd0 | (dst as u8 & 7), index & 63]);
            mask[..8].copy_from_slice(&field_mask(len).to_le_bytes());
            dst
        }
        Op::Insertq {
            dst,
            src,
            field: Field::Immediate { len, index },
        } if len & 7 == 0 && index & 7 == 0 => {
            // punpcklqdq dst,src gathers both original low halves, even
            // when the operands alias. pshufb selects each result byte.
            put(&[0x66]);
            if dst >= 8 || src >= 8 {
                put(&[0x40 | ((dst >> 3) as u8) << 2 | (src >> 3) as u8]);
            }
            put(&[0x0f, 0x6c, 0xc0 | ((dst as u8 & 7) << 3) | (src as u8 & 7)]);
            mask.fill(0x80);
            let first = (index & 63) / 8;
            let end = first + field_mask(len).count_ones() as u8 / 8;
            for i in 0..8 {
                mask[i as usize] = if (first..end).contains(&i) {
                    8 + i - first
                } else {
                    i
                };
            }
            dst
        }
        _ => return None,
    };
    put(&[0x66]);
    if dst >= 8 {
        put(&[0x44]);
    }
    if matches!(op, Op::Insertq { .. }) {
        put(&[0x0f, 0x38, 0x00]);
    } else {
        put(&[0x0f, 0xdb]);
    }
    let next = put(&[0x05 | ((dst as u8 & 7) << 3)]) + 4;
    put(&(32i32 - next as i32).to_le_bytes());
    let after = put(&[0xe9]) + 4;
    let rel = i32::try_from(back as i64 - (start + after as u64) as i64).ok()?;
    put(&rel.to_le_bytes());
    image[32..].copy_from_slice(&mask);
    Some(image)
}

/// # Safety
/// ip is the exception's instruction, executable in the live image.
/// The caller has checked SSSE3 and CMPXCHG16B.
#[cfg(windows)]
pub(super) unsafe fn install(ip: u64, original: &[u8], op: Op) {
    let offset = (ip & 15) as usize;
    if original.len() < 5 || offset + original.len() > 16 || encode(op, 0, 0).is_none() {
        return;
    }
    if REPLACING.swap(true, Acquire) {
        return;
    }
    struct Unlock;
    impl Drop for Unlock {
        fn drop(&mut self) {
            REPLACING.store(false, Release);
        }
    }
    let _unlock = Unlock;
    let Some(slot) = SITES.iter().find(|s| s.ip.load(Relaxed) == 0) else {
        return;
    };
    let base = (ip & !15) as *mut u128;
    // SAFETY: this aligned word lies on the faulting instruction's page.
    let before = unsafe { base.read() }.to_le_bytes();
    if &before[offset..offset + original.len()] != original {
        return;
    }
    if PAGES.load(Relaxed) >= SITES.len() {
        return;
    }
    let Ok(page) = crate::tls::near_block(ip as usize, 0, PAGE as usize) else {
        return;
    };
    PAGES.fetch_add(1, Relaxed);
    let target = page as u64;
    let Some(code) = encode(op, target, ip + original.len() as u64) else {
        return;
    };
    let Ok(rel) = i32::try_from(target as i64 - (ip + 5) as i64) else {
        return;
    };
    let mut after = before;
    after[offset] = 0xe9;
    after[offset + 1..offset + 5].copy_from_slice(&rel.to_le_bytes());
    let mut old = 0;
    // SAFETY: page is a private allocation kept for the life of the image.
    // Publish the complete jump in a single aligned transaction. A stale
    // fault can already identify this site's exact target before publication.
    unsafe {
        page.copy_from_nonoverlapping(code.as_ptr(), code.len());
        if VirtualProtect(page.cast(), PAGE as usize, PAGE_EXECUTE_READ, &mut old) == 0
            || FlushInstructionCache(GetCurrentProcess(), page.cast(), code.len()) == 0
            || VirtualProtect(base.cast(), 16, PAGE_EXECUTE_READWRITE, &mut old) == 0
        {
            return;
        }
        slot.target.store(target, Relaxed);
        slot.ip.store(ip, Release);
        let expected = u128::from_le_bytes(before);
        let seen = std::arch::x86_64::cmpxchg16b(
            base,
            expected,
            u128::from_le_bytes(after),
            std::sync::atomic::Ordering::SeqCst,
            Acquire,
        );
        VirtualProtect(base.cast(), 16, old, &mut old);
        FlushInstructionCache(GetCurrentProcess(), base.cast(), 16);
        if seen != expected {
            slot.ip.store(0, Release);
        } else {
            tracing::debug!(?op, "console instruction: accelerated immediate field");
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{MEM_RELEASE, MEM_RESERVE, VirtualAlloc, VirtualFree};

    #[test]
    fn native_fields_match_emulation_and_stale_fault_retries() {
        assert!(
            std::is_x86_feature_detected!("ssse3") && std::is_x86_feature_detected!("cmpxchg16b")
        );
        let d = 0x1234_5678_aabb_ccdd;
        let s = 0x0011_2233_4455_6677;
        for (original, expect) in [
            ([0xf2, 0x0f, 0x78, 0xc1, 8, 24], insertq(d, s, 8, 24)),
            ([0xf2, 0x0f, 0x78, 0xc0, 16, 48], insertq(d, d, 16, 48)),
            ([0x66, 0x0f, 0x78, 0xc0, 11, 17], extrq(d, 11, 17)),
            ([0x66, 0x0f, 0x78, 0xc0, 0, 0], d),
        ] {
            // SAFETY: private code page, two volatile XMM inputs and a ret.
            unsafe {
                let p = VirtualAlloc(
                    std::ptr::null(),
                    4096,
                    MEM_RESERVE | MEM_COMMIT,
                    PAGE_EXECUTE_READWRITE,
                ) as *mut u8;
                assert!(!p.is_null());
                p.copy_from_nonoverlapping(original.as_ptr(), 6);
                p.add(6).write(0xc3);
                let ip = p as u64;
                let op = classify(&original, ip).op.unwrap();
                install(ip, &original, op);
                assert_eq!(
                    classify(std::slice::from_raw_parts(p, 6), ip).op,
                    Some(Op::Replaced)
                );
                let mut out = [d, u64::MAX];
                std::arch::asm!(
                    "movdqu xmm0, [{data}]",
                    "movq xmm1, {source}",
                    "call {entry}",
                    "movdqu [{data}], xmm0",
                    data = in(reg) out.as_mut_ptr(), source = in(reg) s, entry = in(reg) p,
                    out("xmm0") _, out("xmm1") _,
                );
                assert_eq!(out, [expect, 0]);
                VirtualFree(p.cast(), 0, MEM_RELEASE);
            }
        }
        assert!(
            encode(
                Op::Insertq {
                    dst: 1,
                    src: 2,
                    field: Field::Register(2)
                },
                0,
                0
            )
            .is_none()
        );
        assert!(
            encode(
                Op::Insertq {
                    dst: 1,
                    src: 2,
                    field: Field::Immediate { len: 5, index: 3 }
                },
                0,
                0
            )
            .is_none()
        );
    }
}
