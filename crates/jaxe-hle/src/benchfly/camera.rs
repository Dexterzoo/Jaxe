//! Detached benchmark view. Only installed for a drive on the supported build.
//! Camera frame and streaming focus layouts documented by ReVIctory (4c40792,
//! GPL-3.0-or-later). Use Jaxe's existing camera reader for independent validation.
use super::{CALL_WAIT, Image, Route, distance, dot, in_world, pack, titlecalls, yaw_rows};
use jaxe_loader::callhook::{self, Regs};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

const FOV: f32 = 60.0;
const PITCH: f32 = -8.0;
const PRIORITY: i32 = 3;
const VIEW: usize = 0x4a2_47e0;
const ACTIVE: usize = 0xa02_cf40;
const DELTA: usize = 0x98c_1460;
const VELOCITY: usize = 0x9e5_8200;
const FOCUS: usize = 0x275_ff60;
const POPULATION: usize = 0x275_ff90;
const CLEAR_POPULATION: usize = 0x275_ffc0;
const CLEAR_FOCUS: usize = 0x588_5500;
const BUILD: &str = "b99f876b74d4a77f";
const HISTORY: usize = 24;
type Point = [f32; 3];

#[derive(Clone, Copy, Default)]
struct Pose {
    position: Point,
    right: Point,
    forward: Point,
    up: Point,
}

impl Pose {
    fn at(route: &Route, along: f64, lift: f32) -> Self {
        // The chord through a turn starts rotating before the corner and
        // ends after it. Distance, not FPS or the last input, determines yaw.
        let span = (route.length / 16.0).min(12.0);
        let point = |at: f64| route.at(at.rem_euclid(route.length)).0;
        let a = point(along - span);
        let b = point(along + span);
        let (mut position, fallback) = route.at(along.rem_euclid(route.length));
        position[2] += lift;
        let (x, y) = (b[0] - a[0], b[1] - a[1]);
        let yaw = if x.hypot(y) > 0.01 {
            (-x).atan2(y).to_degrees()
        } else {
            fallback
        };
        let stop = route.stops.iter().find(|p| (p.along - along).abs() < 1e-6);
        let [right, horizontal, _] = yaw_rows(stop.map_or(yaw, |p| p.yaw));
        let (sin, cos) = stop.map_or(PITCH, |p| p.pitch).to_radians().sin_cos();
        Self {
            position,
            right,
            forward: [horizontal[0] * cos, horizontal[1] * cos, sin],
            up: [-horizontal[0] * sin, -horizontal[1] * sin, cos],
        }
    }

    fn accepts(&self, position: Point, forward: Point, fov: f32) -> bool {
        distance(self.position, position) < 0.25
            && (dot(forward, forward) - 1.0).abs() < 0.001
            && dot(self.forward, forward) > 2.0_f32.to_radians().cos()
            && (fov - FOV).abs() < 0.5
    }
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Default)]
struct Vector([f32; 4]);
impl From<Point> for Vector {
    fn from([x, y, z]: Point) -> Self {
        Self([x, y, z, 0.0])
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Transform {
    axes: [Vector; 3],
    packed: [u8; 16],
}
const _: () = assert!(size_of::<Transform>() == 64);

struct Shot {
    transform: Transform,
    pos: Vector,
    delta: Vector,
    velocity: Vector,
}
impl Shot {
    // SAFETY: dst is the aligned, writable active camera or the viewport
    // builder's temporary frame. Preserve the lens parameters and clip planes.
    unsafe fn write(&self, dst: *mut u8) {
        unsafe {
            dst.cast::<Transform>().write_volatile(self.transform);
            dst.add(0x50).cast::<f32>().write_volatile(FOV);
        }
    }
}

struct Camera {
    shot: Option<Shot>,
    poses: [Pose; HISTORY],
    next: usize,
    len: usize,
    written: u64,
}
impl Camera {
    const fn new() -> Self {
        const EMPTY: Pose = Pose {
            position: [0.; 3],
            right: [0.; 3],
            forward: [0.; 3],
            up: [0.; 3],
        };
        Self {
            shot: None,
            poses: [EMPTY; HISTORY],
            next: 0,
            len: 0,
            written: 0,
        }
    }
    fn update(&mut self, pose: Pose, elapsed: Duration) -> Result<(), &'static str> {
        if !in_world(pose.position) {
            return Err("camera outside the world");
        }
        let packed = pack(pose.position).ok_or("camera position cannot be packed")?;
        let mut delta = [0.; 3];
        let mut velocity = [0.; 3];
        if let Some(last) = &self.shot {
            for i in 0..3 {
                delta[i] = pose.position[i] - last.pos.0[i];
                velocity[i] = (delta[i] / elapsed.as_secs_f32().max(0.0001)).clamp(-250., 250.);
            }
        }
        self.shot = Some(Shot {
            transform: Transform {
                axes: [pose.right.into(), pose.forward.into(), pose.up.into()],
                packed,
            },
            pos: pose.position.into(),
            delta: delta.into(),
            velocity: velocity.into(),
        });
        self.poses[self.next] = pose;
        self.next = (self.next + 1) % HISTORY;
        self.len = (self.len + 1).min(HISTORY);
        Ok(())
    }
    fn accepts(&self, pos: Point, forward: Point, fov: f32) -> bool {
        self.written > 0
            && self.poses[..self.len]
                .iter()
                .any(|p| p.accepts(pos, forward, fov))
    }
}
static CAMERA: Mutex<Camera> = Mutex::new(Camera::new());
static BASE: OnceLock<usize> = OnceLock::new();
fn lock() -> std::sync::MutexGuard<'static, Camera> {
    CAMERA.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn at_stop(
    route: &Route,
    stop: super::Checkpoint,
    lift: f32,
    view: &jaxe_gpu::dlssfg::DriveCamera,
) -> bool {
    Pose::at(route, stop.along, lift).accepts(view.position, view.forward, view.fov_degrees)
}

pub(super) fn matches(view: &jaxe_gpu::dlssfg::DriveCamera) -> bool {
    lock().accepts(view.position, view.forward, view.fov_degrees)
}

pub(super) fn publish(
    route: &Route,
    along: f64,
    lift: f32,
    elapsed: Duration,
) -> Result<(), &'static str> {
    lock().update(Pose::at(route, along, lift), elapsed)
}

// SAFETY: called by the existing loader on entry to the build-checked
// viewport builder. RCX is its 16-byte aligned, writable camera frame.
unsafe extern "C" fn viewport(regs: *mut Regs) {
    let Some(&base) = BASE.get() else { return };
    let mut state = lock();
    let Some(shot) = &state.shot else { return };
    // SAFETY: the loader owns the saved registers for this callback.
    let dst = unsafe { (*regs).rcx as *mut u8 };
    if dst.is_null() || (dst as usize) % 16 != 0 {
        return;
    }
    // SAFETY: install validated this title version, writable globals and handlers.
    // These are the game's aligned position/velocity APIs, called during its own
    // viewport update. Keep the streamer's focus on the view, never on a moving ped.
    unsafe {
        shot.write(dst);
        shot.write((base + ACTIVE) as *mut u8);
        ((base + DELTA) as *mut Vector).write_volatile(shot.delta);
        ((base + VELOCITY) as *mut Vector).write_volatile(shot.velocity);
        let focus: unsafe extern "system" fn(&Vector, &Vector) = std::mem::transmute(base + FOCUS);
        let population: unsafe extern "system" fn(&Vector, &Vector, i32) =
            std::mem::transmute(base + POPULATION);
        focus(&shot.pos, &shot.velocity);
        population(&shot.pos, &shot.velocity, PRIORITY);
    }
    state.written = state.written.saturating_add(1);
}

/// Only the drive thread owns this guard. Restore ordinary streaming on every exit.
pub(super) struct Flight;
impl Flight {
    pub(super) fn begin(route: &Route, lift: f32) -> Result<Self, String> {
        if BASE.get().is_none() {
            return Err("STOP: detached camera unavailable on this build".into());
        }
        publish(route, 0., lift, Duration::ZERO)?;
        Ok(Self)
    }
    pub(super) fn release(&mut self) -> Result<(), String> {
        let Some(&base) = BASE.get() else {
            return Ok(());
        };
        let count = {
            let mut state = lock();
            if state.shot.is_none() {
                return Ok(());
            }
            let count = state.written;
            *state = Camera::new();
            count
        };
        if count == 0 {
            return Err("STOP: viewport builder never applied the camera".into());
        }
        titlecalls::run_on_main("release benchmark camera", CALL_WAIT, move || {
            // SAFETY: same supported image as viewport(), now on the update thread.
            // Active camera pose is recomputed by the game during this update.
            unsafe {
                let clear: unsafe extern "system" fn(i32) =
                    std::mem::transmute(base + CLEAR_POPULATION);
                let resume: unsafe extern "system" fn() = std::mem::transmute(base + CLEAR_FOCUS);
                clear(PRIORITY);
                resume();
                ((base + DELTA) as *mut Vector).write_volatile(Vector::default());
                ((base + VELOCITY) as *mut Vector).write_volatile(Vector::default());
            }
        })?;
        tracing::info!(count, "drive camera released and streaming focus restored");
        Ok(())
    }
}
impl Drop for Flight {
    fn drop(&mut self) {
        if let Err(why) = self.release() {
            tracing::warn!(%why,"drive camera cleanup failed");
        }
    }
}

/// SAFETY: the loader owns the mapped image, before the first title thread.
pub(super) unsafe fn install(image: &Image, hash: &str) -> Result<(), String> {
    if !hash.starts_with(BUILD) {
        return Err("unknown title build for detached camera".into());
    }
    let base = image.base;
    let check = |offset: usize, n: usize| image.at(super::GHIDRA_BASE + offset as u64, n);
    for (offset, n) in [(ACTIVE, 0x54), (DELTA, 16), (VELOCITY, 16)] {
        if !check(offset, n).is_some_and(|p| p % 16 == 0 && super::writable_len(p, n)) {
            return Err("unavailable camera globals".into());
        }
    }
    for (offset, code) in [
        (
            VIEW,
            &[
                0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x48, 0xc5, 0xf8, 0x29, 0x74, 0x24,
                0x30, 0x4c,
            ][..],
        ),
        (FOCUS, &[0xc7, 0x05, 0xb6, 0x6f, 0x3f, 0x08, 0x02, 0, 0, 0]),
        (
            POPULATION,
            &[0x44, 0x39, 0x05, 0xd9, 0x6f, 0x3f, 0x08, 0x7f, 0x1f],
        ),
        (
            CLEAR_POPULATION,
            &[0x39, 0x0d, 0xaa, 0x6f, 0x3f, 0x08, 0x75, 0x0a],
        ),
        (
            CLEAR_FOCUS,
            &[0xc7, 0x05, 0x16, 0x1a, 0x2d, 0x05, 0, 0, 0, 0, 0xc3],
        ),
    ] {
        let mut found = [0u8; 16];
        if !check(offset, code.len()).is_some_and(|p| super::read_into(p, &mut found[..code.len()]))
            || &found[..code.len()] != code
        {
            return Err(format!(
                "unsupported camera or focus function at {offset:x}"
            ));
        }
    }
    // SAFETY: verified whole non-relative pushes at function entry on 1.0.2.1.
    unsafe { callhook::hook_entry(base + VIEW, &[0x41, 0x56, 0x56, 0x57, 0x53], viewport) }
        .map_err(|e| e.to_string())?;
    BASE.set(base)
        .map_err(|_| "drive camera already installed".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::benchfly::{ROUTE, basis_plausible, decode, world};

    #[test]
    fn stop_angles_reach_the_presented_view_check_without_changing_adjacent_poses() {
        let mut route = Route::new(&[[0.,0.,0.], [50.,0.,0.], [50.,50.,0.]],true).unwrap();
        let normal = Pose::at(&route,50.,6.);
        let control = Pose::at(&route,51.,6.);
        route.stops = super::super::checkpoints("2 90 30 500", &route).unwrap();
        let stop = Pose::at(&route,50.,6.);
        assert!((stop.forward[2] - 0.5).abs() < 1e-5);
        assert_eq!(normal.position,stop.position);
        assert!(stop.accepts(stop.position,stop.forward,FOV));
        assert!(!stop.accepts(stop.position,normal.forward,FOV));
        assert_eq!(control.forward,Pose::at(&route,51.,6.).forward);
    }

    #[test]
    fn driven_frame_replaces_idle_orbit_and_preserves_lens_and_clip_fields() {
        #[repr(align(16))]
        struct Frame([u8; 96]);
        let route = Route::new(&ROUTE, true).unwrap();
        let mut camera = Camera::new();
        let pose = Pose::at(&route, 2200., 6.);
        camera.update(pose, Duration::ZERO).unwrap();
        let shot = camera.shot.as_ref().unwrap();
        assert_eq!(shot.velocity.0, [0.; 4]);
        for fill in [0x00, 0x33, 0x55] {
            let mut f = Frame([fill; 96]);
            // SAFETY: local aligned storage covering the camera and adjacent clip fields.
            unsafe { shot.write(f.0.as_mut_ptr()) };
            let t = decode(&f.0[..64]).unwrap();
            assert!(basis_plausible(&t));
            assert!(t.forward[1] < -0.98 && t.forward[2] < 0.);
            let fov = f32::from_le_bytes(f.0[0x50..0x54].try_into().unwrap());
            assert!(pose.accepts(world(t.local, t.cell), t.forward, fov));
            assert_eq!(f.0[0x40..0x50], [fill; 16]);
            assert_eq!(f.0[0x54..], [fill; 12]);
        }
    }

    #[test]
    fn route_orientation_is_continuous_across_turns_and_repeat_laps() {
        let r = Route::new(&ROUTE, true).unwrap();
        for d in &r.along {
            let left = Pose::at(&r, d - 0.01, 6.);
            let right = Pose::at(&r, d + 0.01, 6.);
            assert!(dot(left.forward, right.forward) > 0.99999);
            let repeat = Pose::at(&r, d + 0.01 + r.length, 6.);
            assert!(right.accepts(repeat.position, repeat.forward, FOV));
        }
    }

    #[test]
    fn viewport_rejects_idle_pan_fov_drift_or_expired_pose_but_allows_a_queued_frame() {
        let route = Route::new(&ROUTE, true).unwrap();
        let mut camera = Camera::new();
        let p = Pose::at(&route, 0., 6.);
        camera.update(p, Duration::ZERO).unwrap();
        assert!(!camera.accepts(p.position, p.forward, FOV));
        camera.written = 1;
        for i in 1..=4 {
            camera
                .update(Pose::at(&route, i as f64, 6.), Duration::from_millis(50))
                .unwrap();
        }
        assert!(camera.accepts(p.position, p.forward, FOV));
        assert!(!camera.accepts(p.position, p.right, FOV));
        assert!(!camera.accepts(p.position, p.forward, FOV + 5.));
        assert!(!camera.accepts(p.position, p.forward, f32::NAN));
        for i in 5..=HISTORY {
            camera
                .update(Pose::at(&route, i as f64, 6.), Duration::from_millis(50))
                .unwrap();
        }
        assert!(!camera.accepts(p.position, p.forward, FOV));
    }

    #[test]
    fn unknown_or_truncated_image_fails_before_installing_a_camera() {
        let image = Image { base: 0, size: 0 };
        // SAFETY: neither path has a valid image range or reaches the loader.
        unsafe {
            assert!(install(&image, "other").is_err());
            assert!(install(&image, BUILD).is_err());
        }
    }
}
