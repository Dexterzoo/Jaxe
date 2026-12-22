//! Frame diagnostics shared by presentation, the watchdog and pipeline workers.
use std::sync::{
    OnceLock,
    atomic::{AtomicU32, AtomicU64, Ordering::Relaxed},
};
use std::time::Instant;

static LAST: AtomicU64 = AtomicU64::new(0);
#[repr(u32)]
#[derive(Clone, Copy)]
pub(crate) enum Op {
    Draw = 1,
    Dispatch,
    Indirect,
    Barrier,
    RayBuild,
    Present,
    Close,
    Reset,
}

const OPS: [&str; 9] = [
    "none",
    "draw",
    "dispatch",
    "indirect",
    "barrier",
    "ray-build",
    "present",
    "close",
    "reset",
];

#[inline]
pub(crate) fn note(op: Op) {
    thread_local! {
        // SAFETY: the calling thread exists, and its ID stays fixed.
        static THREAD: u64 = u64::from(unsafe {
            windows_sys::Win32::System::Threading::GetCurrentThreadId()
        }) << 32;
    }
    let entry = THREAD.with(|thread| *thread | u64::from(op as u32));
    if LAST.load(Relaxed) != entry {
        LAST.store(entry, Relaxed);
    }
}

static WORK: [AtomicU32; 3] = [const { AtomicU32::new(0) }; 3];
pub(crate) struct Worker(usize);
impl Worker {
    pub fn new() -> Self {
        WORK[0].fetch_add(1, Relaxed);
        Self(0)
    }
    pub fn set(&mut self, phase: usize) {
        if self.0 == phase {
            return;
        }
        WORK[self.0].fetch_sub(1, Relaxed);
        self.0 = phase;
        WORK[phase].fetch_add(1, Relaxed);
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        WORK[self.0].fetch_sub(1, Relaxed);
    }
}
pub(crate) fn snapshot() -> String {
    let op = LAST.load(Relaxed);
    let [waiting, translation, creation] = std::array::from_fn(|i| WORK[i].load(Relaxed));
    format!(
        "last graphics operation {} thread {}. Compiler workers waiting {waiting}, translating {translation}, creating {creation}",
        OPS[(op as u32) as usize],
        op >> 32
    )
}

#[derive(Default)]
struct Scale {
    sum: u64,
    n: u32,
    previous: i32,
    streak: u8,
    last: Option<Instant>,
}
impl Scale {
    fn push(&mut self, us: u32, target: f64, base: f64) -> Option<f64> {
        if !(1_000..100_000).contains(&us) {
            return None;
        }
        self.n += 1;
        self.sum += u64::from(us);
        if self.n < 300 {
            return None;
        }
        let ratio = self.sum as f64 * target / (self.n as f64 * 1e6);
        self.n = 0;
        self.sum = 0;
        let dir = if ratio > 1.10 {
            -1
        } else if ratio < 0.86 {
            1
        } else {
            0
        };
        if self.previous != dir {
            self.previous = dir;
            self.streak = 0
        }
        self.streak = self.streak.saturating_add(1);
        if dir == 0 || self.streak < 3 || self.last.is_some_and(|t| t.elapsed().as_secs() < 120) {
            return None;
        }
        self.last = Some(Instant::now());
        let next = (base + 0.05 * f64::from(dir)).clamp(0.33, 1.);
        (next != base).then_some(next)
    }
}

static SCALE: AtomicU32 = AtomicU32::new(0);
pub(crate) fn fsr(render: u32, output: u32) {
    if output > 0 && render > 0 {
        SCALE.store(
            ((render as f64 / output as f64) * 10000.0).round() as u32,
            Relaxed,
        );
    }
}
pub(crate) fn frame(us: u32) {
    static SET: OnceLock<Option<f64>> = OnceLock::new();
    let Some(&target) = SET
        .get_or_init(|| {
            if std::env::var("JAXE_DRIVE_BENCH").as_deref() == Ok("1") {
                return None;
            }
            let target = std::env::var("JAXE_FSR_TARGET_FPS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(60.);
            (24.0..=360.0).contains(&target).then_some(target)
        })
        .as_ref()
    else {
        return;
    };
    let base = f64::from(SCALE.swap(0, Relaxed)) / 10000.;
    if !(0.33..=1.).contains(&base) {
        return;
    }
    static STATE: std::sync::Mutex<Scale> = std::sync::Mutex::new(Scale {
        sum: 0,
        n: 0,
        previous: 0,
        streak: 0,
        last: None,
    });
    if let Ok(mut s) = STATE.try_lock()
        && let Some(scale) = s.push(us, target, base)
    {
        tracing::info!(
            scale,
            base,
            target,
            "FSR scale recommendation for next launch"
        );
        if let Some(dir) = std::env::var_os("JAXE_LAUNCHER_DIR") {
            let _ = std::fs::write(
                std::path::Path::new(&dir).join("fsr-recommendation.txt"),
                format!(
                    "Recommended FSR scale {scale:.2} (current {base:.2}, target {target} FPS)"
                ),
            );
        }
    }
}
#[test]
fn isolated_hitch_does_not_change_fsr_advice() {
    let mut s = Scale::default();
    assert_eq!(s.push(500000, 60., 0.7), None);
    for _ in 0..899 {
        assert_eq!(s.push(25000, 60., 0.7), None);
    }
    assert!((s.push(25000, 60., 0.7).unwrap() - 0.65).abs() < 0.001);
    assert_eq!(s.push(25000, 60., 0.7), None);
}

#[test]
fn recommendations_require_sustained_fsr_frames_and_do_not_rewrite_settings() {
    // The target and benchmark mode are latched for the lifetime of a process.
    if std::env::var_os("JAXE_TEST_FSR_ADVICE_CHILD").is_none() {
        for mode in [None, Some("0"), Some("1")] {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child
                .args(["--exact", "frame_lab::recommendations_require_sustained_fsr_frames_and_do_not_rewrite_settings"])
                .env("JAXE_TEST_FSR_ADVICE_CHILD", "1")
                .env_remove("JAXE_DRIVE_BENCH")
                .env_remove("JAXE_FSR_TARGET_FPS");
            if let Some(mode) = mode {
                child.env("JAXE_DRIVE_BENCH", mode);
            }
            let dir = std::env::temp_dir().join(format!("jaxe-fsr-advice-{}", std::process::id()));
            std::fs::create_dir(&dir).unwrap();
            let status = child.env("JAXE_LAUNCHER_DIR", &dir).status().unwrap();
            std::fs::remove_dir_all(dir).unwrap();
            assert!(status.success(), "drive benchmark mode {mode:?}");
        }
        return;
    }
    let dir = std::path::PathBuf::from(std::env::var_os("JAXE_LAUNCHER_DIR").unwrap());
    let path = dir.join("fsr-recommendation.txt");
    assert!(!path.exists());
    for _ in 0..900 {
        frame(25_000);
    }
    assert!(!path.exists());
    for _ in 0..900 {
        fsr(700, 1000);
        frame(25_000);
    }
    if std::env::var("JAXE_DRIVE_BENCH").as_deref() == Ok("1") {
        assert!(!path.exists());
        return;
    }
    assert!(std::fs::read_to_string(path).unwrap().contains("0.65"));
    assert_eq!(std::fs::read_dir(dir).unwrap().count(), 1);
}

#[test]
#[ignore = "isolated process without pipeline workers"]
fn watchdog_reports_operation_and_worker_transitions() {
    let mut worker = Worker::new();
    note(Op::Draw);
    assert!(snapshot().contains("draw thread"));
    worker.set(1);
    assert!(snapshot().contains("waiting 0, translating 1, creating 0"));
    note(Op::Present);
    worker.set(2);
    assert!(snapshot().contains("present thread"));
    assert!(snapshot().contains("waiting 0, translating 0, creating 1"));
    drop(worker);
    assert!(snapshot().contains("waiting 0, translating 0, creating 0"));
}
