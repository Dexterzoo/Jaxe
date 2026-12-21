//! Cumulative evidence of executed work. A requested switch is not proof of use.
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

pub(crate) static TEXTURES: AtomicU64 = AtomicU64::new(0);
pub(crate) static WARM: AtomicU64 = AtomicU64::new(0);
pub(crate) static IDLE: AtomicU64 = AtomicU64::new(0);
static THROTTLED: AtomicU64 = AtomicU64::new(0);
pub fn deferred_decode() {
    THROTTLED.fetch_add(1, Relaxed);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Miss {
    Unset,
    Skipped,
    Pending,
    Translation,
    Refused,
    Kind,
    Bind,
    Input,
    Rectangle,
    Reflection,
    Builder,
    Mesh,
    Indirect,
}
static REASONS: [AtomicU64; 13] = [const { AtomicU64::new(0) }; 13];
pub(crate) fn miss(reason: Miss) {
    REASONS[reason as usize].fetch_add(1, Relaxed);
}
pub(crate) fn report() {
    static N: AtomicU64 = AtomicU64::new(0);
    if N.fetch_add(1, Relaxed) % 5 != 0 {
        return;
    }
    let r = REASONS.each_ref().map(|v| v.load(Relaxed));
    tracing::info!(
        texture_allocations = TEXTURES.load(Relaxed),
        decode_deferrals = THROTTLED.load(Relaxed),
        strip_bytes = jaxe_formats::texture::strip_bytes(),
        idle_ready = IDLE.load(Relaxed),
        shader_retries = jaxe_shader::emit::reused_inputs(),
        manifest_queued = WARM.load(Relaxed),
        classified_drops = r.iter().sum::<u64>(),
        "optimization work"
    );
    tracing::info!(
        unset = r[0],
        skipped = r[1],
        pending = r[2],
        translation = r[3],
        refused = r[4],
        pipeline_kind = r[5],
        binding = r[6],
        input_buffers = r[7],
        rectangle = r[8],
        reflection = r[9],
        builder = r[10],
        mesh = r[11],
        indirect = r[12],
        "dropped work totals"
    );
}

// Trace deltas belong to the interval in which the operation was recorded.
// Outstanding bytes are a gauge, so they are sampled separately.
pub(crate) static INLINE_COPIES: AtomicU64 = AtomicU64::new(0);
pub(crate) static INLINE_TEXTURES: AtomicU64 = AtomicU64::new(0);
pub(crate) static INLINE_BYTES: AtomicU64 = AtomicU64::new(0);
pub(crate) static BARRIERS: AtomicU64 = AtomicU64::new(0);
pub(crate) static REFUNDS: AtomicU64 = AtomicU64::new(0);
pub(crate) static DRAIN: AtomicU64 = AtomicU64::new(0);
pub(crate) static HELD_US: AtomicU64 = AtomicU64::new(0);
pub(crate) static WINDOWS: AtomicU64 = AtomicU64::new(0);

pub(crate) fn inline_copy(bytes: u64, calls: u64) {
    INLINE_COPIES.fetch_add(calls, Relaxed);
    INLINE_BYTES.fetch_add(bytes * calls, Relaxed);
}

pub(crate) fn inline_texture() {
    INLINE_TEXTURES.fetch_add(1, Relaxed);
}

pub(crate) fn refunded(bytes: u64) {
    if bytes != 0 {
        REFUNDS.fetch_add(bytes, Relaxed);
    }
}

pub(crate) fn drain_read(bytes: u64) {
    DRAIN.fetch_add(bytes, Relaxed);
}
