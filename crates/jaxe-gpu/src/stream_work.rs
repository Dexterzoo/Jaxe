//! Startup controls for the streaming experiments.
macro_rules! feature {
    ($name:ident, $key:literal) => {
        pub(crate) fn $name() -> bool {
            static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
            *ENABLED.get_or_init(|| jaxe_core::config::stream_option($key))
        }
    };
}

feature!(descriptor_ranges, "JAXE_DESCRIPTOR_RANGES");
feature!(barrier_batches, "JAXE_BARRIER_BATCHES");
feature!(reclaim, "JAXE_RECLAIM_TEXTURES");
feature!(copy_waits, "JAXE_COPY_FIRST_USE");
feature!(budget, "JAXE_UPLOAD_BUDGET");
feature!(frame_gate, "JAXE_FRAME_GATE");
feature!(overlay, "JAXE_OVERLAP_OVERLAY");
feature!(wc, "JAXE_WC_AVX2");

pub(crate) fn split_present() -> bool {
    static ASKED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    crate::frame_lab::policy(
        "present",
        *ASKED.get_or_init(|| std::env::var("JAXE_SPLIT_PRESENT").as_deref() == Ok("1")),
    )
}
