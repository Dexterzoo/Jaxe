//! Hand closed lists and their signals to one ordered worker. The caller
//! keeps the submission and queue guards until the CPU acknowledges Signal.
//! Never retry accepted work, even if the worker disconnects.
use super::*;
#[cfg(test)]
use std::sync::atomic::AtomicU64;
use std::sync::mpsc::{self, SyncSender};

type ResultRow = ([u64; 2], windows::core::Result<(Vec<u64>, u64)>);
type Work = Box<dyn FnOnce() + Send>;
fn start() -> Option<SyncSender<Work>> {
    let (tx, rx) = mpsc::sync_channel::<Work>(1);
    std::thread::Builder::new()
        .name("jaxe ordered send".into())
        .spawn(move || {
            for work in rx {
                work();
            }
        })
        .ok()?;
    Some(tx)
}

pub(super) fn dispatch(
    h: &Host,
    mut counters: [u64; 2],
    queue: usize,
    lists: &[Option<ID3D12CommandList>],
    ends: &[usize],
) -> Option<ResultRow> {
    static WORKER: OnceLock<Option<SyncSender<Work>>> = OnceLock::new();
    let tx = WORKER
        .get_or_init(|| {
            if std::env::var("JAXE_ORDERED_SEND").as_deref() == Ok("1") {
                start()
            } else {
                None
            }
        })
        .as_ref()?;
    let owner = host()?;
    if !std::ptr::eq(h, owner) || lists.is_empty() {
        return None;
    }
    let lists = lists.to_vec();
    let ends = ends.to_vec();
    let (done, ready) = mpsc::sync_channel(1);
    let first = crate::cardzones::sent_at();
    if tx
        .send(Box::new(move || {
            crate::cardzones::resume_send(first);
            let sent = owner.send_groups(&mut counters, queue, &lists, &ends);
            let _ = done.send((counters, sent, crate::cardzones::sent_at()));
        }))
        .is_err()
    {
        crate::cardzones::resume_send(first);
        return None;
    }
    let (counters, result, at) = ready
        .recv()
        .unwrap_or_else(|_| fail(format_args!("ordered queue worker lost after dispatch")));
    crate::cardzones::resume_send(at);
    #[cfg(test)]
    HANDOFFS.fetch_add(1, Ordering::Relaxed);
    Some((counters, result))
}

#[cfg(test)]
static HANDOFFS: AtomicU64 = AtomicU64::new(0);

#[test]
#[ignore = "isolated D3D12 adapter with JAXE_ORDERED_SEND=1"]
fn device_sends_two_lists_and_returns_the_last_write() {
    let h = host().unwrap();
    let (src, ptr) = h.upload_buffer(crate::hostmem::Pool::Upload, 8).unwrap();
    let dst = h
        .read_back_buffer(crate::hostmem::Pool::ReadBack, 4)
        .unwrap();
    // SAFETY: two disjoint upload regions and two ordered writes. The
    // synchronous list drains previous host submissions before mapping.
    unsafe {
        ptr.cast::<u32>().write(123);
        ptr.cast::<u32>().add(1).write(456);
        let mut keep = Vec::new();
        for offset in [0, 4] {
            let item = h.new_list().unwrap();
            item.list.CopyBufferRegion(&dst, 0, &src, offset, 4);
            item.close();
            assert_ne!(h.execute_own(&item), 0);
            keep.push(item);
        }
        let wait = h.new_list().unwrap();
        wait.close();
        h.execute(&[&wait]);
        assert_eq!(HANDOFFS.load(Ordering::Relaxed), 2);
        let mut p = std::ptr::null_mut();
        dst.Map(0, None, Some(&mut p)).unwrap();
        assert_eq!(p.cast::<u32>().read(), 456);
        dst.Unmap(0, Some(&D3D12_RANGE::default()));
        src.Unmap(0, None);
    }
}

#[test]
fn ordered_sender_preserves_handoffs() {
    let tx = start().unwrap();
    let (out, rx) = mpsc::channel();
    for i in 0..5 {
        let out = out.clone();
        tx.send(Box::new(move || {
            out.send((i, std::thread::current().id())).unwrap()
        }))
        .unwrap();
    }
    drop(out);
    let replies: Vec<_> = rx.into_iter().collect();
    assert_eq!(
        replies.iter().map(|r| r.0).collect::<Vec<_>>(),
        [0, 1, 2, 3, 4]
    );
    assert!(
        replies
            .iter()
            .all(|r| r.1 == replies[0].1 && r.1 != std::thread::current().id())
    );
}
