//! Two break-in steps (build 1.0.2.1), found from the title's own controls, so that the
//! mouse steers a stick with no key held and the prompts show the mouse:
//!
//! - the door snap gun: the left stick ([`active`]);
//! - the garage door, a safe or a truck trunk: the right stick, where the title's prompt
//!   says to hold Alt ([`garage_active`]).
//!
//! In a step `native_mouse` feeds the mouse to its stick (the second as if the right-stick
//! modifier were held) and the prompts' icons for that stick show a mouse.
//!
//! A step is found by two controls the title adds for it, one on each axis of its stick
//! ([`STICK_X`], [`STICK_Y`], [`GARAGE_X`], [`GARAGE_Y`]); each was logged with the same
//! hashes in every run of its break-in, and nowhere else. The drill detector
//! (`crate::drillhook`) cannot see these steps: it needs a script control on both
//! triggers. This module reads the same control tables, but from its own thread, because
//! the title's input update has one hook and `drillhook` holds it.
//!
//! Every [`POLL_MS`], under the title's control-system lock, the enabled and active
//! mappings on the pad sources are read (nothing is written). The lock is held for about
//! 40 us a poll, measured; nothing is read while the player is paused or in a vehicle.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const KNOWN_BLAKE3: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

// The same title image as `drillhook`; the layout is read the way it reads it.
const LOCK_FN: usize = 0x0000_4b40;
const LOCK_FN_PROLOGUE: [u8; 6] = [0x41, 0x57, 0x41, 0x56, 0x56, 0x57];
const UNLOCK_FN: usize = 0x04d9_dab0;
const UNLOCK_FN_PROLOGUE: [u8; 6] = [0x48, 0x8b, 0x01, 0xff, 0x49, 0x10];
const SYSTEM_LOCK: usize = 0x0ab7_7b98;
const CONTROLS_COUNT: usize = 0x0ab7_7bd4;
const SOURCES_CAP: usize = 0x0ab7_7e80;
const CONTROL_SIZE: usize = 0x160;
const CONTROL_HASH_OFFSET: u64 = 0x128;
const CONTROL_FLAGS_OFFSET: u64 = 0x158;
const CONTROL_ENABLED_BIT: u8 = 0x02;

const POLL_MS: u64 = 50;
/// Pad sources (sticks, triggers, buttons) in the title's input table.
const PAD_SOURCES: std::ops::RangeInclusive<u32> = 0x3000..=0x3013;

/// The controls the snap gun step adds: left stick X and Y (`3010`, `3011`), by hash.
const STICK_X: Seen = (0x3010, 0x91b5_2a34);
const STICK_Y: Seen = (0x3011, 0x2732_ade4);

/// The controls the garage door's step adds: right stick X and Y (`3012`, `3013`), by hash.
const GARAGE_X: Seen = (0x3012, 0x8ca2_e22a);
const GARAGE_Y: Seen = (0x3013, 0xbba2_a415);

static BASE: AtomicUsize = AtomicUsize::new(0);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static GARAGE_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Whether the garage door's step is running now.
pub fn garage_active() -> bool {
    GARAGE_ACTIVE.load(Ordering::Relaxed)
}

fn set_garage_active(on: bool) {
    if GARAGE_ACTIVE.swap(on, Ordering::Relaxed) != on {
        tracing::info!(
            on,
            "garage door: step {}",
            if on { "started" } else { "ended" }
        );
    }
}

/// Whether `controls` hold both of the garage door step's.
fn is_garage(controls: &[Seen]) -> bool {
    controls.contains(&GARAGE_X) && controls.contains(&GARAGE_Y)
}

/// Whether the snap gun step is running now.
pub fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

/// How long the mouse prompt stays after a step's controls are gone (the snap gun's, the garage door's): the
/// title takes them away the moment the step ends, unlocks or is left, while its prompt is still fading out,
/// which would show the keys again.
const PROMPT_LINGER: Duration = Duration::from_millis(1500);

/// Whether the prompt shows the step: while it runs, and for [`PROMPT_LINGER`] after.
#[derive(Debug, Default)]
struct Linger {
    until: Option<Instant>,
}

impl Linger {
    fn shows(&mut self, active: bool, now: Instant) -> bool {
        if active {
            self.until = Some(now + PROMPT_LINGER);
            return true;
        }
        match self.until {
            Some(until) if now < until => true,
            _ => {
                self.until = None;
                false
            }
        }
    }

    /// Paused, driving or no tables: nothing lingers.
    fn clear(&mut self) {
        self.until = None;
    }
}

fn set_active(on: bool) {
    if ACTIVE.swap(on, Ordering::Relaxed) != on {
        tracing::info!(
            on,
            "snap gun: step {}",
            if on { "started" } else { "ended" }
        );
    }
}

/// Whether `controls` hold both of the step's.
fn is_snap_gun(controls: &[Seen]) -> bool {
    controls.contains(&STICK_X) && controls.contains(&STICK_Y)
}

/// One active control: the pad source it is read from and the control's hash.
type Seen = (u32, u32);

fn ptr_ok(at: u64) -> bool {
    at >= 0x1_0000 && (at >> 47) == 0 && (at & 3) == 0
}

/// # Safety
/// `at` is readable for a `T`.
unsafe fn read<T: Copy>(at: u64) -> T {
    // SAFETY: the caller's promise.
    unsafe { (at as *const T).read_unaligned() }
}

/// Whether the title's control table is set up yet: a lock taken before that would be
/// taken on memory the title has not initialised.
///
/// # Safety
/// `base` is the mapped image of the known build.
unsafe fn tables_ready(base: u64) -> bool {
    // SAFETY: the caller's promise; the count and the pointers are checked.
    unsafe {
        let count = read::<u32>(base + CONTROLS_COUNT as u64) as usize;
        let controls = read::<u64>(base + CONTROLS_COUNT as u64 + 4);
        let groups = (read::<u32>(base + SOURCES_CAP as u64) & 0x0fff_ffff) as usize;
        let first = read::<u64>(base + SOURCES_CAP as u64 + 8);
        count != 0
            && count < 100_000
            && ptr_ok(controls)
            && groups != 0
            && groups < 4096
            && ptr_ok(first)
    }
}

/// The enabled, active controls on the pad sources, sorted and without repeats.
///
/// # Safety
/// As [`tables_ready`], it returned true, and the control system is not changing
/// under the read (the title's lock is held).
unsafe fn scan(base: u64) -> Vec<Seen> {
    let mut seen = Vec::new();
    // SAFETY: the caller's promise; counts and pointers are checked before use.
    unsafe {
        let count = read::<u32>(base + CONTROLS_COUNT as u64) as usize;
        let controls = read::<u64>(base + CONTROLS_COUNT as u64 + 4);
        let groups = (read::<u32>(base + SOURCES_CAP as u64) & 0x0fff_ffff) as usize;
        let first = read::<u64>(base + SOURCES_CAP as u64 + 8);
        for g in 0..groups {
            let block = first + (g * 0x790) as u64;
            for j in 0..16u64 {
                if read::<u8>(block + j) >= 0x80 {
                    continue;
                }
                let record = block + 0x10 + j * 0x78;
                let key = read::<u32>(record);
                if !PAD_SOURCES.contains(&key) {
                    continue;
                }
                for (count_at, list_at) in [(0x0c, 0x10), (0x1c, 0x20)] {
                    let n = read::<u32>(record + count_at) as usize;
                    let list = read::<u64>(record + list_at);
                    if n == 0 || n > 256 || !ptr_ok(list) {
                        continue;
                    }
                    for q in 0..n {
                        let mapping = read::<u64>(list + (q * 8) as u64);
                        if !ptr_ok(mapping) || read::<u8>(mapping + 0x41) != 1 {
                            continue;
                        }
                        let index = usize::from(read::<u16>(mapping + 0x18));
                        if index >= count {
                            continue;
                        }
                        let control = controls + (index * CONTROL_SIZE) as u64;
                        if read::<u8>(control + CONTROL_FLAGS_OFFSET) & CONTROL_ENABLED_BIT == 0 {
                            continue;
                        }
                        seen.push((key, read::<u32>(control + CONTROL_HASH_OFFSET)));
                    }
                }
            }
        }
    }
    seen.sort_unstable();
    seen.dedup();
    seen
}

fn poll(base: usize) {
    type LockFn = extern "win64" fn(usize);
    let mut snap_prompt = Linger::default();
    let mut garage_prompt = Linger::default();
    loop {
        std::thread::sleep(Duration::from_millis(POLL_MS));
        // SAFETY: the image is the known build with both functions' bytes checked.
        if !unsafe { tables_ready(base as u64) } {
            end_steps(&mut snap_prompt, &mut garage_prompt);
            continue;
        }
        let cause = crate::mousehook::menu_or_paused_cause();
        let on_foot = match cause {
            Some("no_local_player") => false,
            Some(_) => true,
            None => {
                crate::mousehook::vehicle_seat_with_menu(false)
                    == crate::mousehook::VehicleSeat::None
            }
        };
        if cause.is_some() || !on_foot {
            // Paused or driving: not a step of these. Nothing lingers.
            end_steps(&mut snap_prompt, &mut garage_prompt);
            continue;
        }
        // SAFETY: both functions' prologues were compared at install; they are the
        // ones the title's input update takes its tables' lock with.
        let now = unsafe {
            let lock: LockFn = std::mem::transmute(base + LOCK_FN);
            let unlock: LockFn = std::mem::transmute(base + UNLOCK_FN);
            lock(base + SYSTEM_LOCK);
            let now = scan(base as u64);
            unlock(base + SYSTEM_LOCK);
            now
        };
        // The stick and the camera follow a step at once; its prompt lingers.
        let snap = is_snap_gun(&now);
        set_active(snap);
        jaxe_game::prompts::set_snap_gun(snap_prompt.shows(snap, Instant::now()));
        let garage = is_garage(&now);
        set_garage_active(garage);
        jaxe_game::prompts::set_garage(garage_prompt.shows(garage, Instant::now()));
    }
}

/// Both steps over at once, prompts included.
fn end_steps(snap_prompt: &mut Linger, garage_prompt: &mut Linger) {
    set_active(false);
    snap_prompt.clear();
    jaxe_game::prompts::set_snap_gun(false);
    set_garage_active(false);
    garage_prompt.clear();
    jaxe_game::prompts::set_garage(false);
}

/// Starts the thread, when the image is the known build.
///
/// # Safety
/// `base` is the mapped title image.
pub unsafe fn install(blake3_hex: &str, base: usize) {
    if !blake3_hex.eq_ignore_ascii_case(KNOWN_BLAKE3) {
        tracing::info!("mouse break-in steps off: not the known build");
        return;
    }
    let checks: [(usize, &[u8]); 2] = [
        (LOCK_FN, &LOCK_FN_PROLOGUE),
        (UNLOCK_FN, &UNLOCK_FN_PROLOGUE),
    ];
    for (at, want) in checks {
        // SAFETY: inside the mapped image (the caller's promise).
        let found = unsafe { std::slice::from_raw_parts((base + at) as *const u8, want.len()) };
        if found != want {
            tracing::warn!("mouse break-in steps off: bytes at title+{at:#x} are {found:02x?}");
            return;
        }
    }
    if BASE.swap(base, Ordering::AcqRel) != 0 {
        return;
    }
    match std::thread::Builder::new()
        .name("mouse-steps".into())
        .spawn(move || poll(base))
    {
        Ok(_) => tracing::info!("mouse break-in steps on (snap gun, garage door)"),
        Err(e) => tracing::warn!(error = %e, "mouse break-in steps off: thread not started"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_prompt_lingers_after_the_step_and_not_longer() {
        let mut linger = Linger::default();
        let t0 = Instant::now();
        assert!(!linger.shows(false, t0));
        assert!(linger.shows(true, t0));
        // The step is gone: the prompt stays for the linger, then goes.
        assert!(linger.shows(false, t0 + PROMPT_LINGER / 2));
        assert!(linger.shows(false, t0 + PROMPT_LINGER - Duration::from_millis(1)));
        assert!(!linger.shows(false, t0 + PROMPT_LINGER));
        assert!(!linger.shows(false, t0 + PROMPT_LINGER * 2));
        // A new step after it shows again, and starts a new linger.
        assert!(linger.shows(true, t0 + PROMPT_LINGER * 3));
        assert!(linger.shows(false, t0 + PROMPT_LINGER * 3 + PROMPT_LINGER / 2));
        // Pausing or driving clears it at once.
        linger.clear();
        assert!(!linger.shows(false, t0 + PROMPT_LINGER * 3 + PROMPT_LINGER / 2));
    }

    /// A set of the on-foot controls, as the log of the first run had it.
    const ON_FOOT: [Seen; 4] = [
        (0x3009, 0x2b31_4a1e),
        (0x300c, 0x26e9_cd17),
        (0x3010, 0x1f8e_ef84),
        (0x3011, 0x5418_d8ab),
    ];

    #[test]
    fn the_step_is_found_by_both_stick_controls_and_by_neither_alone() {
        let mut with_both = ON_FOOT.to_vec();
        with_both.extend([STICK_X, STICK_Y]);
        assert!(is_snap_gun(&with_both));
        assert!(!is_snap_gun(&ON_FOOT));
        for one in [STICK_X, STICK_Y] {
            let mut set = ON_FOOT.to_vec();
            set.push(one);
            assert!(!is_snap_gun(&set), "{one:x?} alone");
        }
        assert!(!is_snap_gun(&[]));
    }

    #[test]
    fn the_same_hashes_on_other_sources_are_not_the_step() {
        let mut set = ON_FOOT.to_vec();
        set.extend([(0x3011, STICK_X.1), (0x3010, STICK_Y.1)]);
        assert!(!is_snap_gun(&set));
    }

    #[test]
    fn the_garage_door_is_found_by_both_right_stick_controls_and_not_by_the_snap_guns() {
        let mut garage = ON_FOOT.to_vec();
        garage.extend([GARAGE_X, GARAGE_Y]);
        assert!(is_garage(&garage));
        assert!(!is_snap_gun(&garage));
        for one in [GARAGE_X, GARAGE_Y] {
            let mut set = ON_FOOT.to_vec();
            set.push(one);
            assert!(!is_garage(&set), "{one:x?} alone");
        }
        let mut snap = ON_FOOT.to_vec();
        snap.extend([STICK_X, STICK_Y]);
        assert!(!is_garage(&snap));
        // The same hashes on the other stick's sources are not the step.
        let swapped = [(0x3013, GARAGE_X.1), (0x3012, GARAGE_Y.1)];
        assert!(!is_garage(&swapped));
    }

    #[test]
    fn the_garage_flag_follows_the_detector_and_the_prompt_frame() {
        use jaxe_game::prompts::{Device, GARAGE_FRAME, select_device, visible_frame};
        select_device(Device::Keyboard);
        set_garage_active(true);
        jaxe_game::prompts::set_garage(true);
        assert!(garage_active());
        assert!(!active());
        assert_eq!(visible_frame(), GARAGE_FRAME);
        set_garage_active(false);
        jaxe_game::prompts::set_garage(false);
        assert!(!garage_active());
        assert_eq!(visible_frame(), Device::Keyboard as u32);
    }

    #[test]
    fn the_step_flag_follows_the_detector_and_the_prompt_frame() {
        use jaxe_game::prompts::{Device, SNAP_GUN_FRAME, select_device, visible_frame};
        select_device(Device::Keyboard);
        use crate::modules::gameinput::right_stick_mouse_active;
        assert!(!right_stick_mouse_active());
        set_active(true);
        jaxe_game::prompts::set_snap_gun(true);
        assert!(active());
        assert_eq!(visible_frame(), SNAP_GUN_FRAME);
        // The camera takes no mouse movement while the mouse is the stick.
        assert!(right_stick_mouse_active());
        set_active(false);
        jaxe_game::prompts::set_snap_gun(false);
        assert!(!active());
        assert_eq!(visible_frame(), Device::Keyboard as u32);
        assert!(!right_stick_mouse_active());
    }
}
