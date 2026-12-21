//! Refill only on a miss. One outstanding request per class and no wait on the producer.
use super::*;
use std::sync::atomic::AtomicBool;
const MEMORY: usize = 3;
static WANTED: [AtomicBool; 4] = [const { AtomicBool::new(false) }; 4];

pub(super) fn scratch() {
    request(MEMORY);
}
pub(crate) fn lists(kind: usize) {
    request(kind);
}

fn request(kind: usize) {
    static WORKER: OnceLock<Option<std::sync::mpsc::SyncSender<usize>>> = OnceLock::new();
    let Some(tx) = WORKER.get_or_init(|| {
        if std::env::var("JAXE_POOL_REFILL").as_deref() != Ok("1") {
            return None;
        }
        let (tx, rx) = std::sync::mpsc::sync_channel::<usize>(4);
        std::thread::Builder::new()
            .name("list-pool".into())
            .spawn(move || {
                while let Ok(kind) = rx.recv() {
                    if let Some(h) = host() {
                        if kind == MEMORY {
                            for _ in 0..2 {
                                let needed = {
                                    let pool = SPARE.lock().unwrap_or_else(|e| e.into_inner());
                                    pool.bytes < 16 << 20
                                        && pool
                                            .kept
                                            .iter()
                                            .filter(|(_, n)| *n == SCRATCH_CHUNK)
                                            .count()
                                            < 2
                                };
                                if !needed {
                                    break;
                                }
                                let Some(chunk) = make_chunk(h, SCRATCH_CHUNK) else {
                                    break;
                                };
                                if chunk.card {
                                    crate::frame_work::note(crate::frame_work::Rebar);
                                }
                                give_chunks(vec![(chunk, SCRATCH_CHUNK)]);
                                static FIRST: std::sync::Once = std::sync::Once::new();
                                FIRST.call_once(|| {
                                    tracing::info!("scratch pool refilled in background")
                                });
                            }
                        } else {
                            crate::list::replenish(h, kind);
                        }
                    }
                    WANTED[kind].store(false, Ordering::Release);
                }
            })
            .ok()?;
        Some(tx)
    }) else {
        return;
    };
    if !WANTED[kind].swap(true, Ordering::AcqRel) && tx.try_send(kind).is_err() {
        WANTED[kind].store(false, Ordering::Release);
    }
}
