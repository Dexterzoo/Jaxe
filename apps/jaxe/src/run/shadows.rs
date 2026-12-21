//! Optional independent overrides. Unset means the title keeps its own values.
struct Change {
    rva: usize,
    before: &'static [u8],
    after: Vec<u8>,
}
fn changes(distance: &str, cascades: &str) -> Vec<Change> {
    let mut list = Vec::new();
    if let Ok(n @ 1..=3) = cascades.parse::<u8>() {
        let before = &[0xc7, 0x05, 0xcb, 0x72, 0xdd, 0x02, 4, 0, 0, 0];
        let mut after = before.to_vec();
        after[6] = n;
        list.push(Change {
            rva: 0x5705b63,
            before,
            after,
        });
    }
    if distance.eq_ignore_ascii_case("low") {
        // Zero the distance returned by each scalar load (vxorps xmm0,xmm0,xmm0).
        for (rva, before) in [
            (0x5ad09fd, &[0xc5, 0xfa, 0x10, 0x86, 0xc4, 1, 0, 0]),
            (0x5ad0a66, &[0xc5, 0xfa, 0x10, 0x86, 0xbc, 0, 0, 0]),
        ] {
            list.push(Change {
                rva,
                before,
                after: vec![0xc5, 0xf8, 0x57, 0xc0, 0x90, 0x90, 0x90, 0x90],
            });
        }
    }
    list
}
pub(super) unsafe fn apply(base: usize, size: usize) {
    let edits = changes(
        &std::env::var("JAXE_SHADOW_DISTANCE").unwrap_or_default(),
        &std::env::var("JAXE_SHADOW_CASCADES").unwrap_or_default(),
    );
    if !edits.iter().all(|c| {
        c.rva+c.before.len()<=size &&
        // SAFETY: the caller checked the executable and these are code RVAs inside the image.
        unsafe{std::slice::from_raw_parts((base+c.rva) as *const u8,c.before.len())==c.before}
    }) {
        tracing::warn!("shadow controls: unexpected instructions, keeping title settings");
        return;
    }
    for (i, c) in edits.iter().enumerate() {
        // SAFETY: all sites were verified before changing any of them.
        if let Err(e) =
            unsafe { jaxe_loader::callhook::patch_bytes(base + c.rva, c.before, &c.after) }
        {
            tracing::warn!("shadow controls: {e}");
            for prev in edits[..i].iter().rev() {
                // SAFETY: undo only an exact match of our own writes.
                if let Err(e) = unsafe {
                    jaxe_loader::callhook::patch_bytes(base + prev.rva, &prev.after, prev.before)
                } {
                    tracing::error!("shadow rollback: {e}");
                }
            }
            return;
        }
    }
    if !edits.is_empty() {
        tracing::info!(sites = edits.len(), "shadow overrides applied");
    }
}
#[test]
fn distance_and_cascades_are_independent() {
    assert!(changes("auto", "4").is_empty());
    assert_eq!(changes("low", "auto").len(), 2);
    assert_eq!(changes("auto", "2")[0].after[6], 2);
    let both = changes("low", "3");
    assert_eq!(both.len(), 3);
    assert!(both.iter().all(|e| e.before.len() == e.after.len()));
}
