//! `JAXE_D3D_BG_IDLE` (off by default; `1`, or any value but `0` or `off`,
//! turns it on): the host D3D12 runtime's "D3D Background Thread"s, where
//! the card driver goes on compiling shaders for minutes after pipelines
//! were made or loaded, are put at idle priority. They then run on
//! processors nothing else asks for. With the switch off they are left as
//! the runtime made them, as `host.rs` always did.
//!
//! The reason to try it is one run noted in `host.rs`, where the device is
//! made: 1,000-1,200 ms a frame on one shot while those threads ran,
//! 830-950 ms once they stopped. What it costs is not known: the driver may
//! keep its better shaders later, and a wait of the runtime on such a
//! thread lasts until Windows' starvation boost runs it (a few seconds).
//! Hence off.
//!
//! A thread is taken only by the description the runtime gives it (the
//! name profilers and the performance panel show, read with
//! `crate::overlay::threads`): one holding "d3d" and "background", and
//! never one of ours (`jaxe...`). Unnamed threads are never
//! touched, no thread is chosen by start address, and only the priority is
//! changed, never the affinity.
//!
//! The runtime starts the threads when it first needs them and the driver
//! may add more, so the process's threads are looked through when the
//! device is made, a few more times in the first minute, then once a
//! minute until ten minutes ([`looks`]).
//!
//! By DexterZoo.

use std::collections::{BTreeMap, HashSet};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::overlay::threads::{name_of, threads};

/// The first minute's looks, in seconds after the device was made; after it
/// one a minute until [`LAST_LOOK_S`].
const EARLY_LOOKS_S: &[u64] = &[0, 2, 5, 10, 20, 30, 45];
/// The last look, ten minutes in.
const LAST_LOOK_S: u64 = 600;

fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("JAXE_D3D_BG_IDLE").is_ok_and(|v| asks(&v));
        tracing::info!(
            on,
            "perf: D3D12 runtime background threads at idle priority (JAXE_D3D_BG_IDLE)"
        );
        on
    })
}

/// Whether the switch's value turns it on: anything but nothing, `0` and `off`.
fn asks(value: &str) -> bool {
    let value = value.trim();
    !(value.is_empty() || value == "0" || value.eq_ignore_ascii_case("off"))
}

/// When to look, in seconds after the device was made.
fn looks() -> impl Iterator<Item = u64> {
    let minutes = (60..=LAST_LOOK_S).step_by(60);
    EARLY_LOOKS_S.iter().copied().chain(minutes)
}

/// Whether a thread described as `name` is one of the runtime's
/// background threads, and not one of ours.
fn runtime_background(name: &str) -> bool {
    let lower = name.trim().to_lowercase();
    let ours = lower.starts_with("jaxe");
    !ours && lower.contains("d3d") && lower.contains("background")
}

/// Called once the host device is made: starts the looks when the switch
/// is on.
pub(crate) fn start() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        if !on() {
            return;
        }
        let spawned = std::thread::Builder::new()
            .name("jaxe-d3d-bg-idle".to_owned())
            .spawn(watch);
        if let Err(error) = spawned {
            tracing::warn!(%error, "D3D background threads: no thread to watch them");
        }
    });
}

/// What became of one runtime thread at a look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    Lowered,
    AlreadyIdle,
    Refused,
}

/// Puts thread `id` at idle priority unless it is there already.
fn to_idle(id: u32) -> Outcome {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        GetThreadPriority, OpenThread, SetThreadPriority, THREAD_PRIORITY_IDLE,
        THREAD_QUERY_LIMITED_INFORMATION, THREAD_SET_LIMITED_INFORMATION,
    };
    // SAFETY: a handle opened and closed here, with the rights both calls need.
    unsafe {
        let handle = OpenThread(
            THREAD_QUERY_LIMITED_INFORMATION | THREAD_SET_LIMITED_INFORMATION,
            0,
            id,
        );
        if handle.is_null() {
            return Outcome::Refused;
        }
        let outcome = if GetThreadPriority(handle) == THREAD_PRIORITY_IDLE {
            Outcome::AlreadyIdle
        } else if SetThreadPriority(handle, THREAD_PRIORITY_IDLE) != 0 {
            Outcome::Lowered
        } else {
            Outcome::Refused
        };
        CloseHandle(handle);
        outcome
    }
}

/// What one look found.
#[derive(Default)]
struct Look {
    ids: Vec<u32>,
    /// How many threads carry each description.
    names: BTreeMap<String, usize>,
    lowered: usize,
    already_idle: usize,
    refused: usize,
}

impl Look {
    fn count(&mut self, id: u32, name: &str, outcome: Outcome) {
        self.ids.push(id);
        *self.names.entry(name.to_owned()).or_default() += 1;
        match outcome {
            Outcome::Lowered => self.lowered += 1,
            Outcome::AlreadyIdle => self.already_idle += 1,
            Outcome::Refused => self.refused += 1,
        }
    }

    /// The descriptions found and how many of each, for the log.
    fn names_text(&self) -> String {
        if self.names.is_empty() {
            return "none".to_owned();
        }
        let parts: Vec<String> = self
            .names
            .iter()
            .map(|(name, n)| format!("{name} x{n}"))
            .collect();
        parts.join(", ")
    }
}

/// One look through the process's threads.
fn look() -> Look {
    // SAFETY: a plain query.
    let me = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
    let mut look = Look::default();
    for (id, _) in threads() {
        if id == me {
            continue;
        }
        let name = name_of(id);
        let name = name.trim();
        if runtime_background(name) {
            look.count(id, name, to_idle(id));
        }
    }
    look
}

/// The watcher thread: every look, a line at the first, at the last and
/// at any look that found a new thread or changed one.
fn watch() {
    let made = Instant::now();
    let mut known: HashSet<u32> = HashSet::new();
    let mut looks = looks().peekable();
    while let Some(at_s) = looks.next() {
        if let Some(wait) = Duration::from_secs(at_s).checked_sub(made.elapsed()) {
            std::thread::sleep(wait);
        }
        let look = look();
        let new = look.ids.iter().filter(|&&id| known.insert(id)).count();
        let changed = new > 0 || look.lowered > 0 || look.refused > 0;
        if at_s == 0 || looks.peek().is_none() || changed {
            tracing::info!(
                after_s = at_s,
                found = look.ids.len(),
                new,
                lowered = look.lowered,
                already_idle = look.already_idle,
                refused = look.refused,
                threads = %look.names_text(),
                "D3D background threads: idle priority"
            );
        }
    }
    tracing::info!(seen = known.len(), "D3D background threads: watch over");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_threads_by_description() {
        for name in [
            "D3D Background Thread",
            " d3d12 background compile 2 ",
            "D3D Background",
        ] {
            assert!(runtime_background(name), "{name:?}");
        }
        for name in [
            "",
            "Background",
            "D3D12 Present",
            "NV Shader Background",
            "jaxe-d3d-bg-idle",
            "jaxe-d3d-background",
        ] {
            assert!(!runtime_background(name), "{name:?}");
        }
    }

    #[test]
    fn looks_cover_ten_minutes() {
        let all: Vec<u64> = looks().collect();
        assert_eq!(all.first(), Some(&0));
        assert_eq!(all.last(), Some(&LAST_LOOK_S));
        assert!(all.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(all.len(), EARLY_LOOKS_S.len() + 10);
    }

    #[test]
    fn a_look_counts_and_groups() {
        let mut look = Look::default();
        assert_eq!(look.names_text(), "none");
        look.count(7, "D3D Background Thread", Outcome::Lowered);
        look.count(8, "D3D Background Thread", Outcome::AlreadyIdle);
        look.count(9, "D3D12 Background", Outcome::Refused);
        assert_eq!(
            look.names_text(),
            "D3D Background Thread x2, D3D12 Background x1"
        );
        assert_eq!((look.lowered, look.already_idle, look.refused), (1, 1, 1));
        assert_eq!(look.ids, [7, 8, 9]);
    }
}
