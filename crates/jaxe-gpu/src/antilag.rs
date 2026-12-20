//! AMD Radeon Anti-Lag 2 (`JAXE_ANTILAG2=1`): the driver holds the game's frame start back so that input is read
//! as late as the card allows, which shortens the time from a key to the frame showing it. Through the driver's
//! own extension (`amdxc64.dll`, `AmdExtD3DCreateInterface`), as AMD's Anti-Lag 2 SDK does it
//! (`ffx_antilag2_dx12.h`, MIT): created on the host device, then one update a frame, at the title's frame start
//! (right before it reads its input). Nothing happens on a card or driver without it (said once in the log).
//! Pause with XeSS frame generation. Stop for the run after three frame-start updates longer
//! than 100 ms in 300 calls unless JAXE_AL2_GUARD=0. A call that never returns cannot be timed.

use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};

use windows::core::{GUID, HRESULT, Interface};

/// `IAmdExtAntiLagApi` (`44085fbe-e839-40c5-bf38-0ebc5ab4d0a6`).
const IID_ANTI_LAG: GUID = GUID::from_u128(0x44085fbe_e839_40c5_bf38_0ebc5ab4d0a6);

/// The SDK's `APIData_v1`: 32 bytes.
#[repr(C)]
struct ApiDataV1 {
    size: u32,
    version: u32,
    /// 1: on, 2: off.
    mode: u32,
    control: *const u8,
    control_len: u32,
    max_fps: u32,
}
const _: () = assert!(size_of::<ApiDataV1>() == 32);

/// `IUnknown` and its one method.
#[repr(C)]
struct Vtbl {
    _query: usize,
    _add_ref: usize,
    _release: usize,
    update: unsafe extern "system" fn(this: *mut c_void, data: *mut c_void) -> HRESULT,
}

struct Api(*mut c_void);
// SAFETY: the driver's interface is called from one thread at a time (the frame start), as the SDK does.
unsafe impl Send for Api {}
// SAFETY: as above.
unsafe impl Sync for Api {}

impl Api {
    fn update(&self, data: *mut c_void) -> HRESULT {
        // SAFETY: a live interface from the driver; its first word is its method table.
        unsafe {
            let vtbl = *(self.0 as *const *const Vtbl);
            ((*vtbl).update)(self.0, data)
        }
    }
}

/// The settings' Anti-Lag 2 line (the F10 menu, or the launcher through the settings file): 0 as `JAXE_ANTILAG2`
/// says, 1 off, 2 on. Taken at the next frame start.
static ASKED: AtomicU8 = AtomicU8::new(0);

/// Asks for Anti-Lag 2 on or off (`None`: as `JAXE_ANTILAG2` says), from any thread.
pub fn ask(on: Option<bool>) {
    ASKED.store(
        match on {
            None => 0,
            Some(false) => 1,
            Some(true) => 2,
        },
        Relaxed,
    );
}

/// Whether Anti-Lag 2 is asked for.
fn wanted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    // Every entry point (including FG signals and the overlay) shares this latch.
    if GAVE_UP.load(Relaxed) {
        return false;
    }
    match ASKED.load(Relaxed) {
        1 => false,
        2 => true,
        _ => *ON.get_or_init(|| std::env::var_os("JAXE_ANTILAG2").is_some_and(|v| v == "1")),
    }
}

/// The driver was told off ([`frame_start`] after the settings turned Anti-Lag 2 off), and is told on again when
/// they turn it back on.
static DRIVER_OFF: AtomicBool = AtomicBool::new(false);

/// The interface, made once on the host device; `None` where the driver has none.
static API: OnceLock<Option<Api>> = OnceLock::new();

/// The interface, made once on the host device; `None` where the driver has none.
fn api() -> Option<&'static Api> {
    API.get_or_init(|| {
        let device = crate::host::host().map(|h| h.device.clone())?;
        let made = create(&device);
        match &made {
            Ok(_) => tracing::info!("Anti-Lag 2 on (settings or JAXE_ANTILAG2=1)"),
            Err(why) => tracing::warn!("Anti-Lag 2 asked for, but not there: {why}"),
        }
        made.ok()
    })
    .as_ref()
}

fn create(device: &windows::Win32::Graphics::Direct3D12::ID3D12Device) -> Result<Api, String> {
    use windows::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
    use windows::core::s;
    type Create = unsafe extern "system" fn(
        outer: *mut c_void,
        riid: *const GUID,
        out: *mut *mut c_void,
    ) -> HRESULT;
    // SAFETY: plain lookups of a module the AMD driver loads with the device.
    let module = unsafe { GetModuleHandleA(s!("amdxc64.dll")) }
        .map_err(|_| "no amdxc64.dll (not an AMD driver)".to_owned())?;
    // SAFETY: as above.
    let proc = unsafe { GetProcAddress(module, s!("AmdExtD3DCreateInterface")) }
        .ok_or("the driver has no AmdExtD3DCreateInterface")?;
    // SAFETY: the driver's export, with the signature AMD's SDK gives it.
    let create: Create = unsafe { std::mem::transmute(proc) };
    let mut out = std::ptr::null_mut();
    // SAFETY: the host device as the outer object, as the SDK passes it; out is local.
    let hr = unsafe { create(device.as_raw(), &IID_ANTI_LAG, &mut out) };
    if hr.is_err() || out.is_null() {
        return Err(format!("the driver gave no Anti-Lag 2 interface ({hr:?})"));
    }
    let api = Api(out);
    // On, at no frame cap, as the SDK's Update does on a change.
    let mut data = ApiDataV1 {
        size: 32,
        version: 1,
        mode: 1,
        control: std::ptr::null(),
        control_len: 0,
        max_fps: 0,
    };
    let hr = api.update((&raw mut data).cast());
    if hr.is_err() {
        return Err(format!("the driver refused Anti-Lag 2 ({hr:?})"));
    }
    Ok(api)
}

/// Whether frame generation Anti-Lag 2 cannot follow is active right now: XeSS's (Intel's own swap chain paces
/// it, and sends the driver no frame types). Ours (`dlssfg`, FSR or DLSS through our pacer) tells the driver each
/// picture's kind ([`frame_type`]) and where a frame's rendering ends ([`end_of_rendering`]), as AMD's SDK asks.
fn fg_active() -> bool {
    crate::xefg::on()
}

/// The SDK's `APIData_v2`: 176 bytes, the frame generation signals.
#[repr(C)]
struct ApiDataV2 {
    size: u32,
    version: u32,
    flags: u32,
    frame_index: u64,
    reserved: [u64; 19],
}
const _: () = assert!(size_of::<ApiDataV2>() == 176);

/// `APIData_v2::Flags` bits: signalFgFrameType, isInterpolatedFrame, signalEndOfFrameIdx.
const FG_FRAME_TYPE: u32 = 1 << 2;
const INTERPOLATED: u32 = 1 << 3;
const END_OF_FRAME: u32 = 1 << 5;

/// Which frame generation signals are sent (`JAXE_AL2_FG`: `end`, the default, `type`, `both`, `none`). The frame
/// type signal from our pacer held every present for 100-200 ms on an RX 9070 XT (driver 26.11): the driver seems to
/// want it from a swap chain of its own; the end-of-frame mark alone keeps 30 rendered, 60 shown, steady.
fn signals() -> u32 {
    static WHICH: OnceLock<u32> = OnceLock::new();
    *WHICH.get_or_init(
        || match std::env::var("JAXE_AL2_FG").unwrap_or_default().trim() {
            "type" => FG_FRAME_TYPE | INTERPOLATED,
            "both" => FG_FRAME_TYPE | INTERPOLATED | END_OF_FRAME,
            "none" => 0,
            _ => END_OF_FRAME,
        },
    )
}

fn signal(flags: u32) {
    if !wanted() || fg_active() || flags & signals() == 0 {
        return;
    }
    if let Some(api) = api() {
        let mut data = ApiDataV2 {
            size: 176,
            version: 2,
            flags,
            frame_index: 0,
            reserved: [0; 19],
        };
        let _ = api.update((&raw mut data).cast());
    }
}

/// Frame generation of ours: the title's frame has been rendered (the SDK's `MarkEndOfFrameRendering`).
pub(crate) fn end_of_rendering() {
    signal(END_OF_FRAME);
}

/// Frame generation of ours: the picture presented next is a generated one or the title's own (the SDK's
/// `SetFrameGenFrameType`), before its present.
pub(crate) fn frame_type(interpolated: bool) {
    signal(FG_FRAME_TYPE | if interpolated { INTERPOLATED } else { 0 });
}

/// For the settings menu: [`status`].
pub fn state() -> (bool, bool, u64) {
    status()
}

/// For the overlay: asked for, and whether the driver took it.
pub(crate) fn status() -> (bool, bool, u64) {
    let want = wanted() && !fg_active();
    (
        want,
        want && api().is_some(),
        UPDATES.load(std::sync::atomic::Ordering::Relaxed),
    )
}

/// The driver's per-frame updates so far (the overlay shows them growing while Anti-Lag 2 works).
static UPDATES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static PAUSED_FOR_FG: AtomicBool = AtomicBool::new(false);

static GAVE_UP: AtomicBool = AtomicBool::new(false);
static DISABLE_FAILED: AtomicBool = AtomicBool::new(false);

/// A tripped guard stops further calls even when the driver rejects the last setting.
pub fn driver_disable_failed() -> bool {
    DISABLE_FAILED.load(Relaxed)
}

pub fn guard_tripped() -> bool {
    GAVE_UP.load(Relaxed)
}

#[derive(Default)]
struct Guard {
    calls: u64,
    slow: [u64; 2],
}

impl Guard {
    fn note(&mut self, ms: f64) -> bool {
        self.calls += 1;
        if ms <= 100.0 {
            return false;
        }
        let [first, second] = self.slow;
        self.slow = [second, self.calls];
        first != 0 && self.calls - first < 300
    }
}

static GUARD: std::sync::Mutex<Guard> = std::sync::Mutex::new(Guard {
    calls: 0,
    slow: [0; 2],
});

fn guard_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("JAXE_AL2_GUARD").map_or(true, |v| v.trim() != "0"))
}

/// At frame start, before input sampling. Time only the driver's per-frame wait.
pub fn frame_start() {
    if !wanted() {
        // Turned off while the game runs: the driver is told once (the mode the pause for frame generation uses),
        // where its interface was made.
        if let Some(api) = API.get().and_then(Option::as_ref)
            && !DRIVER_OFF.swap(true, Relaxed)
        {
            let mut data = ApiDataV1 {
                size: 32,
                version: 1,
                mode: 2,
                control: std::ptr::null(),
                control_len: 0,
                max_fps: 0,
            };
            let _ = api.update((&raw mut data).cast());
            tracing::info!("Anti-Lag 2 off (settings)");
        }
        return;
    }
    if let Some(api) = api() {
        // Turned back on: on again in the driver.
        if DRIVER_OFF.swap(false, Relaxed) {
            PAUSED_FOR_FG.store(false, Relaxed);
            let mut data = ApiDataV1 {
                size: 32,
                version: 1,
                mode: 1,
                control: std::ptr::null(),
                control_len: 0,
                max_fps: 0,
            };
            let _ = api.update((&raw mut data).cast());
            tracing::info!("Anti-Lag 2 on again (settings)");
        }
        if fg_active() {
            if !PAUSED_FOR_FG.swap(true, Relaxed) {
                let mut data = ApiDataV1 {
                    size: 32,
                    version: 1,
                    mode: 2,
                    control: std::ptr::null(),
                    control_len: 0,
                    max_fps: 0,
                };
                let _ = api.update((&raw mut data).cast());
            }
            return;
        }
        if PAUSED_FOR_FG.swap(false, Relaxed) {
            let mut data = ApiDataV1 {
                size: 32,
                version: 1,
                mode: 1,
                control: std::ptr::null(),
                control_len: 0,
                max_fps: 0,
            };
            let _ = api.update((&raw mut data).cast());
        }
        let began = guard_on().then(std::time::Instant::now);
        let result = api.update(std::ptr::null_mut());
        let elapsed = began.map(|start| start.elapsed());
        if result.is_ok() {
            UPDATES.fetch_add(1, Relaxed);
        }
        let Some(elapsed) = elapsed else { return };
        let ms = elapsed.as_secs_f64() * 1000.0;
        if GUARD.lock().unwrap_or_else(|e| e.into_inner()).note(ms) {
            GAVE_UP.store(true, Relaxed);
            DRIVER_OFF.store(true, Relaxed);
            let mut data = ApiDataV1 {
                size: 32,
                version: 1,
                mode: 2,
                control: std::ptr::null(),
                control_len: 0,
                max_fps: 0,
            };
            let result = api.update((&raw mut data).cast());
            if result.is_err() {
                DISABLE_FAILED.store(true, Relaxed);
                tracing::warn!(?result, last_ms = ms, "Anti-Lag 2 guard stopped updates, driver rejected disable");
            } else {
                tracing::warn!(last_ms = ms, "Anti-Lag 2 off for this run after repeated frame-start delays");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_long_frame_starts_trigger_give_up() {
        let mut g = Guard::default();
        assert!(!g.note(150.0));
        assert!(!g.note(170.0));
        assert!(g.note(120.0));
    }

    #[test]
    fn three_stalls_must_fit_in_exactly_300_updates() {
        for last in [300, 301] {
            let mut g = Guard::default();
            for call in 1..=last {
                let ms = if call == 1 || call == 2 || call == last { 110.0 } else { 100.0 };
                assert_eq!(g.note(ms), call == 300 && last == 300);
            }
        }
    }

    #[test]
    fn long_starts_far_apart_do_not_trigger() {
        let mut g = Guard::default();
        for i in 0..500 {
            assert!(!g.note(if i % 200 == 0 { 170.0 } else { 4.0 }));
        }
    }

    #[test]
    fn stalls_count_across_window_boundaries() {
        let mut g = Guard::default();
        for _ in 0..299 {
            assert!(!g.note(100.0));
        }
        assert!(!g.note(101.0));
        assert!(!g.note(101.0));
        assert!(g.note(101.0));
    }

    #[test]
    #[ignore = "run alone on a supported AMD device with --exact --ignored"]
    fn amd_frame_start_respects_live_settings() {
        // SAFETY: this test process owns the device through the last call.
        let (device, _) = unsafe { crate::host::create_host_device() }.unwrap();
        let driver = create(&device).unwrap();
        assert!(API.set(Some(driver)).is_ok());
        ask(Some(true));
        frame_start();
        assert_eq!(state(), (true, true, 1));
        ask(Some(false));
        frame_start();
        assert_eq!(state(), (false, false, 1));
        ask(Some(true));
        frame_start();
        assert_eq!(state(), (true, true, 2));
        ask(Some(false));
        frame_start();
    }

    // Run in a child so neither the mock nor any settings escape through the global API.
    #[test]
    fn frame_start_stays_off_after_stalls_unless_guard_disabled() {
        const CHILD: &str = "JAXE_TEST_ANTILAG_CHILD";
        if std::env::var_os(CHILD).is_none() {
            for mode in ["1", "0", "refused"] {
                let status = std::process::Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "antilag::tests::frame_start_stays_off_after_stalls_unless_guard_disabled",
                    ])
                    .env(CHILD, mode)
                    .env("JAXE_AL2_FG", "both")
                    .env("JAXE_ANTILAG2", "1")
                    .env_remove("JAXE_ANTILAG2_ALLOW")
                    .env("JAXE_AL2_GUARD", if mode == "0" { "0" } else { "1" })
                    .status()
                    .unwrap();
                assert!(status.success(), "guard {mode}");
            }
            return;
        }
        static DISABLES: AtomicU8 = AtomicU8::new(0);
        static CALLS: AtomicU8 = AtomicU8::new(0);
        unsafe extern "system" fn update(_: *mut c_void, data: *mut c_void) -> HRESULT {
            if data.is_null() {
                std::thread::sleep(std::time::Duration::from_millis(110));
            }
            CALLS.fetch_add(1, Relaxed);
            // SAFETY: this mock receives only the two API structs with a common version field.
            if !data.is_null() && unsafe { *data.cast::<u32>().add(1) } == 1
                && unsafe { (*data.cast::<ApiDataV1>()).mode } == 2
            {
                DISABLES.fetch_add(1, Relaxed);
                if std::env::var(CHILD).as_deref() == Ok("refused") {
                    return HRESULT(0x80004005u32 as i32);
                }
            }
            HRESULT(0)
        }
        static TABLE: Vtbl = Vtbl {
            _query: 0,
            _add_ref: 0,
            _release: 0,
            update,
        };
        static INTERFACE: &Vtbl = &TABLE;
        assert!(
            API.set(Some(Api(std::ptr::from_ref(&INTERFACE).cast_mut().cast())))
                .is_ok()
        );
        assert!(wanted(), "preserve JAXE_ANTILAG2=1");
        ask(Some(true));
        for _ in 0..3 {
            frame_start();
        }
        assert_eq!(state().2, 3);
        let calls = CALLS.load(Relaxed);
        if guard_on() {
            assert_eq!(DISABLES.load(Relaxed), 1);
            assert_eq!(driver_disable_failed(), std::env::var(CHILD).as_deref() == Ok("refused"));
        }
        ask(Some(false));
        frame_start();
        ask(Some(true));
        frame_start();
        end_of_rendering();
        frame_type(false);
        frame_type(true);
        assert_eq!(state().1, !guard_on());
        if guard_on() {
            assert_eq!(CALLS.load(Relaxed), calls, "the driver was contacted again");
        } else {
            assert!(CALLS.load(Relaxed) > calls);
        }
        ask(None);
        assert_eq!(
            wanted(),
            !guard_on(),
            "the original environment opt-in still works"
        );
    }
}
