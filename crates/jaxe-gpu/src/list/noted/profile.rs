//! Diagnostic only. Worker traffic spans all streams. Times cover the
//! submitting thread alone, including work it picks up during the final drain.
use super::{AtomicU64, OnceLock, Relaxed};
use std::time::{Duration, Instant};

fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    crate::perf_flags::trial(&ON, "JAXE_NOTED_PROFILE")
}

static TRAFFIC: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
static TIMES: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

#[cfg(test)]
pub(super) fn traffic() -> [u64; 6] {
    std::array::from_fn(|i| TRAFFIC[i].load(Relaxed))
}

pub(super) fn indexed(bytes: u64) {
    if enabled() {
        TRAFFIC[0].fetch_add(1, Relaxed);
        TRAFFIC[1].fetch_add(bytes, Relaxed);
    }
}

pub(super) fn dispatch(bytes: u64) {
    if enabled() {
        TRAFFIC[2].fetch_add(1, Relaxed);
        TRAFFIC[3].fetch_add(bytes, Relaxed);
    }
}

pub(super) fn chunk(words: usize) {
    if enabled() {
        TRAFFIC[4].fetch_add(1, Relaxed);
        TRAFFIC[5].fetch_add(words as u64 * 8, Relaxed);
    }
}

#[derive(Default)]
pub(super) struct Submission {
    active: bool,
    replay: Duration,
    waiting: Duration,
}

impl Submission {
    pub(super) fn begin() -> Self {
        Self {
            active: enabled(),
            ..Self::default()
        }
    }

    pub(super) fn run(&mut self, work: impl FnOnce() -> bool) -> bool {
        if !self.active {
            return work();
        }
        let start = Instant::now();
        let ran = work();
        if ran {
            self.replay += start.elapsed();
        }
        ran
    }

    pub(super) fn wait(&mut self, wait: impl FnOnce()) {
        if !self.active {
            return wait();
        }
        let start = Instant::now();
        wait();
        self.waiting += start.elapsed();
    }

    fn split(self, elapsed: Duration) -> [Duration; 3] {
        [
            self.replay,
            self.waiting,
            elapsed.saturating_sub(self.replay + self.waiting),
        ]
    }

    pub(super) fn finish(self, elapsed: Duration) {
        if self.active {
            for (counter, value) in TIMES.iter().zip(self.split(elapsed)) {
                counter.fetch_add(value.as_nanos() as u64, Relaxed);
            }
        }
    }
}

pub(super) fn report(frames: f64) {
    if enabled() {
        let [
            indexed,
            indexed_bytes,
            dispatch,
            dispatch_bytes,
            chunks,
            bytes,
        ] = std::array::from_fn(|i| TRAFFIC[i].swap(0, Relaxed) as f64 / frames);
        let [replay_ms, condvar_ms, other_ms] =
            std::array::from_fn(|i| TIMES[i].swap(0, Relaxed) as f64 / (frames * 1e6));
        tracing::info!(
            indexed,
            indexed_bytes,
            dispatch,
            dispatch_bytes,
            chunks,
            bytes,
            replay_ms,
            condvar_ms,
            other_ms,
            "noted lists per frame, all traffic and submitter time"
        );
    }
}

#[test]
fn submitter_times_exclude_failed_claims_and_reconcile_with_elapsed() {
    let ms = Duration::from_millis;
    let mut sample = Submission {
        active: true,
        replay: ms(2),
        waiting: ms(3),
    };
    assert!(!sample.run(|| false));
    assert_eq!(sample.split(ms(9)), [ms(2), ms(3), ms(4)]);
    let mut disabled = Submission::default();
    assert!(disabled.run(|| true));
    let mut called = false;
    disabled.wait(|| called = true);
    assert!(called);
    assert_eq!(disabled.split(ms(1)), [ms(0), ms(0), ms(1)]);
}
