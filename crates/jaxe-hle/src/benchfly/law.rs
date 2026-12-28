//! Keep the stationary player out of police trouble during a detached drive.
//! Use the ped-taking implementations behind the script natives at the main
//! update boundary. Script handlers themselves need a running script and a
//! two-cell reference, neither of which belongs on the drive thread.

use super::{GHIDRA_BASE, Image, Look, matrix_setter, read_array, read_u64, region_allows};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows_sys::Win32::System::Memory::{
    PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY,
};

struct Calls {
    wanted: unsafe extern "system" fn(usize) -> i32,
    score: unsafe extern "system" fn(usize) -> i32,
    witnesses: unsafe extern "system" fn(usize) -> u8,
    absolve: unsafe extern "system" fn(usize, u32, u8),
    discard: unsafe extern "system" fn(usize),
    end_response: unsafe extern "system" fn(usize),
    clear: unsafe extern "system" fn(usize),
}

fn entry<const N: usize>(
    image: &Image,
    offset: usize,
    signature: [u8; N],
) -> Result<usize, String> {
    let executable = PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY;
    image
        .at(GHIDRA_BASE + offset as u64, N)
        .filter(|&p| region_allows(p, N, executable) && read_array(p) == Some(signature))
        .ok_or_else(|| format!("unsupported drive law function at {offset:x}"))
}

impl Calls {
    // SAFETY: the same supported image checked by camera::install.
    unsafe fn resolve(image: &Image) -> Result<Self, String> {
        // SAFETY: check each entry before use. Signatures and argument layouts
        // follow GET_PLAYER_WANTED_LEVEL, GET_WANTED_SCORE, ARE_WITNESSES_ACTIVE,
        // _ABSOLVE_PED_FROM_WITNESSES, _DISCARD_CRIMES_OF_PED,
        // _END_LAW_RESPONSE_FOR_PED and CLEAR_PLAYER_WANTED_LEVEL respectively.
        unsafe {
            Ok(Self {
                wanted: std::mem::transmute(entry(
                    image,
                    0x053_c100,
                    [0x56, 0x57, 0x48, 0x83, 0xec, 0x28, 0xe8, 0x45, 0, 0, 0],
                )?),
                score: std::mem::transmute(entry(
                    image,
                    0x3ea_f350,
                    [0x48, 0x83, 0xec, 0x28, 0xe8, 0xf7, 0xcd, 0x68, 0xfc],
                )?),
                witnesses: std::mem::transmute(entry(
                    image,
                    0x0fc_5fb0,
                    [
                        0x56, 0x48, 0x83, 0xec, 0x20, 0x48, 0x89, 0xce, 0xe8, 0x23, 0, 0, 0,
                    ],
                )?),
                absolve: std::mem::transmute(entry(
                    image,
                    0x2af_4f50,
                    [
                        0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53,
                        0x48, 0x83, 0xec, 0x28,
                    ],
                )?),
                discard: std::mem::transmute(entry(
                    image,
                    0x3eb_62e0,
                    [
                        0x56, 0x48, 0x83, 0xec, 0x20, 0x48, 0x89, 0xce, 0xe8, 0x33, 0xa0, 0x1e,
                        0xfe,
                    ],
                )?),
                end_response: std::mem::transmute(entry(
                    image,
                    0x3eb_9720,
                    [0x48, 0x83, 0xec, 0x28, 0xe8, 0xf7, 0x6b, 0x1e, 0xfe],
                )?),
                clear: std::mem::transmute(entry(
                    image,
                    0x3eb_8530,
                    [
                        0x56, 0x57, 0x48, 0x83, 0xec, 0x28, 0x48, 0x85, 0xc9, 0x74, 0x42, 0x8b,
                        0xb9, 0x9c,
                    ],
                )?),
            })
        }
    }
}

struct Watch {
    calls: Calls,
    global: usize,
    player: usize,
    last: Option<Instant>,
    stats: Stats,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Stats {
    clears: u64,
    peak_level: i32,
    peak_score: i32,
    witnesses: bool,
}

impl std::fmt::Display for Stats {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "clears={} peak_wanted={} peak_score={} witnesses_seen={}",
            self.clears, self.peak_level, self.peak_score, self.witnesses
        )
    }
}

static WATCH: Mutex<Option<Watch>> = Mutex::new(None);

/// Dropping the guard on success, error or unwind stops all further calls.
/// No persistent ignore flags or global wanted limits need restoring.
pub(super) struct Guard;

impl Guard {
    pub(super) fn begin(seen: &Look) -> Result<Self, String> {
        let (player, _) = seen.checked()?;
        matrix_setter(&seen.image, player)?;
        // SAFETY: only started after the detached camera installed successfully.
        let calls = unsafe { Calls::resolve(&seen.image)? };
        Ok(Self::arm(Watch {
            calls,
            global: seen.global,
            player,
            last: None,
            stats: Stats::default(),
        }))
    }

    fn arm(watch: Watch) -> Self {
        *WATCH.lock().unwrap_or_else(|e| e.into_inner()) = Some(watch);
        Self
    }

    pub(super) fn check(&self, player: usize) -> Result<Stats, String> {
        let held = WATCH.lock().unwrap_or_else(|e| e.into_inner());
        match held.as_ref() {
            Some(watch) if watch.player == player && watch.stats.clears > 0 => Ok(watch.stats),
            _ => Err("STOP: player changed or police cleanup unavailable".into()),
        }
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        *WATCH.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

/// The main thread alone runs this, including while the camera is settling.
pub(super) fn tick() {
    let mut held = WATCH.lock().unwrap_or_else(|e| e.into_inner());
    let Some(watch) = held.as_mut() else { return };
    if watch
        .last
        .is_some_and(|t| t.elapsed() < Duration::from_millis(250))
    {
        return;
    }
    let ped = watch.player;
    if read_u64(watch.global) != Some(ped as u64) {
        *held = None;
        return;
    }
    let calls = &watch.calls;
    // SAFETY: on the update thread with the checked local player still current.
    // A negative score means the player's law component isn't available yet.
    unsafe {
        watch.last = Some(Instant::now());
        let score = (calls.score)(ped);
        if score < 0 {
            return;
        }
        let level = (calls.wanted)(ped);
        let witnesses = (calls.witnesses)(ped) != 0;
        let stats = &mut watch.stats;
        if stats.clears == 0 || score > 0 || level > 0 || witnesses {
            // Zero selects all crimes attributed to this ped. A witness can
            // report a shot even when the wanted level is still zero.
            (calls.absolve)(ped, 0, 0);
            (calls.discard)(ped);
            (calls.end_response)(ped);
            (calls.clear)(ped);
            stats.clears += 1;
            stats.peak_score = stats.peak_score.max(score);
            stats.peak_level = stats.peak_level.max(level);
            stats.witnesses |= witnesses;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

    const PLAYER: usize = 0x8100;
    const WITNESS: u32 = 1;
    const CRIME: u32 = 2;
    const RESPONSE: u32 = 4;
    const WANTED: u32 = 8;
    static STATUS: AtomicU32 = AtomicU32::new(0);

    extern "system" fn wanted(_: usize) -> i32 {
        (STATUS.load(Relaxed) & WANTED) as i32
    }
    extern "system" fn score(_: usize) -> i32 {
        (STATUS.load(Relaxed) & CRIME) as i32
    }
    extern "system" fn witnesses(_: usize) -> u8 {
        (STATUS.load(Relaxed) & WITNESS) as u8
    }
    extern "system" fn absolve(ped: usize, crime: u32, flag: u8) {
        if (ped, crime, flag) == (PLAYER, 0, 0) {
            STATUS.fetch_and(!WITNESS, Relaxed);
        }
    }
    extern "system" fn discard(_: usize) {
        STATUS.fetch_and(!CRIME, Relaxed);
    }
    extern "system" fn end_response(_: usize) {
        STATUS.fetch_and(!RESPONSE, Relaxed);
    }
    extern "system" fn clear(_: usize) {
        STATUS.fetch_and(!WANTED, Relaxed);
    }

    #[test]
    fn boundary_clears_delayed_witnesses_and_pursuit_only_during_the_drive() {
        let mut player = PLAYER;
        let arm = |global| {
            Guard::arm(Watch {
                calls: Calls {
                    wanted,
                    score,
                    witnesses,
                    absolve,
                    discard,
                    end_response,
                    clear,
                },
                global,
                player: PLAYER,
                last: None,
                stats: Stats::default(),
            })
        };
        let frame = || {
            if let Some(watch) = WATCH.lock().unwrap().as_mut() {
                watch.last = watch.last.map(|t| t - Duration::from_secs(1));
            }
            // SAFETY: the boundary doesn't access the saved registers.
            unsafe { super::super::titlecalls::boundary(std::ptr::null_mut()) };
        };
        STATUS.store(WITNESS | RESPONSE, Relaxed);
        frame();
        assert_eq!(STATUS.load(Relaxed), WITNESS | RESPONSE);
        let guard = arm(std::ptr::addr_of!(player) as usize);
        frame();
        assert_eq!(STATUS.load(Relaxed), 0);
        frame();
        assert_eq!(guard.check(PLAYER).unwrap().clears, 1);
        for late in [WITNESS, CRIME, WANTED | RESPONSE] {
            STATUS.store(late, Relaxed);
            frame();
            assert_eq!(STATUS.load(Relaxed), 0);
        }
        let stats = guard.check(PLAYER).unwrap();
        assert_eq!(stats.clears, 4);
        assert!(stats.witnesses && stats.peak_score > 0 && stats.peak_level > 0);
        drop(guard);
        STATUS.store(WANTED, Relaxed);
        frame();
        assert_eq!(STATUS.load(Relaxed), WANTED);
        let guard = arm(std::ptr::addr_of!(player) as usize);
        player += 8;
        frame();
        assert!(guard.check(player).is_err());
        assert_eq!(STATUS.load(Relaxed), WANTED);
    }

    #[test]
    fn mismatched_or_out_of_range_law_entry_is_refused() {
        let base = wanted as *const () as usize;
        let code = read_array::<3>(base).unwrap();
        let image = Image {
            base,
            size: code.len(),
        };
        assert_eq!(entry(&image, 0, code).unwrap(), base);
        assert!(entry(&image, 0, [code[0] ^ 1]).is_err());
        assert!(entry(&image, 1, code).is_err());
        let data = Image {
            base: code.as_ptr() as usize,
            size: code.len(),
        };
        assert!(entry(&data, 0, code).is_err());
    }
}
