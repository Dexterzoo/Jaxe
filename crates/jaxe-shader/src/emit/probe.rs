//! Selection for CS_ScreenProbes_ActivateRays. The launcher still owns the
//! optimizer mask. In particular, never put RX 6000 on the new optimizer
//! to enable a pass. The program rule keys the cache on the resolved pair.

use std::sync::OnceLock;

pub(super) const ACTIVATE_RAYS: u64 = 0x39f0_e9ae_b156_a61c;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Passes {
    pub place: bool,
    pub split: bool,
}

const BASE: Passes = Passes {
    place: false,
    split: false,
};
const SPLIT: Passes = Passes {
    place: false,
    split: true,
};
const PLACE: Passes = Passes {
    place: true,
    split: false,
};
const BOTH: Passes = Passes {
    place: true,
    split: true,
};

// Entries require a matched drive, frame tails, stability and separate
// lighting and motion checks on this adapter with this effective mask.
// Unknown adapters, changed masks and unqualified combinations stay on BASE.
struct Profile {
    adapter: &'static str,
    mask: u32,
    passes: Passes,
}

const VERIFIED: &[Profile] = &[];

fn automatic(profiles: &[Profile], adapter: &str, mask: u32) -> Passes {
    profiles
        .iter()
        .find(|p| p.adapter.eq_ignore_ascii_case(adapter.trim()) && p.mask == mask)
        .map_or(BASE, |p| p.passes)
}

static HOST: OnceLock<Passes> = OnceLock::new();

/// Called with the actual DXGI adapter after setting vendor, RDNA and
/// native-half support and before opening the shader cache.
pub fn set_probe_adapter(name: &str, rdna: bool) {
    let _ = HOST.get_or_init(|| {
        if rdna {
            automatic(VERIFIED, name.trim_end_matches('\0'), super::shader_opt())
        } else {
            BASE
        }
    });
}

fn requested(word: Option<&str>, auto: Passes) -> Passes {
    match word.map(str::trim) {
        None | Some("" | "auto") => auto,
        Some("split") => SPLIT,
        Some("place") => PLACE,
        Some("both") => BOTH,
        _ => BASE,
    }
}

fn selected() -> Passes {
    static ASKED: OnceLock<Option<String>> = OnceLock::new();
    let word = ASKED.get_or_init(|| std::env::var("JAXE_PROBE_OPT").ok());
    requested(word.as_deref(), HOST.get().copied().unwrap_or(BASE))
}

/// Only this program takes a split request from the profile. Explicit
/// JAXE_SPLIT_JOINS still controls split and loop folding together.
pub(super) fn split(hash: u64, manual: Option<u8>) -> u8 {
    manual.unwrap_or_else(|| u8::from(hash == ACTIVATE_RAYS && selected().split))
}

pub(super) fn place(hash: u64) -> bool {
    hash == ACTIVATE_RAYS && selected().place
}

pub(super) fn feed(hash: u64, f: &mut super::by_hash::Feed) -> bool {
    if hash != ACTIVATE_RAYS {
        return false;
    }
    let place = place(hash);
    let split = super::split_asked_for(hash) != 0;
    if !(place || split) {
        return false;
    }
    f.u64(11);
    f.bool(place);
    f.bool(split);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_requires_the_measured_adapter_and_mask() {
        let profiles = [Profile {
            adapter: "Test Radeon",
            mask: 16711935,
            passes: BOTH,
        }];
        assert_eq!(automatic(&profiles, "test radeon ", 16711935), BOTH);
        assert_eq!(automatic(&profiles, "Test Radeon", 196863), BASE);
        assert_eq!(automatic(&profiles, "Other Radeon", 16711935), BASE);
        assert_eq!(automatic(&[], "Test Radeon", 16711935), BASE);
    }

    #[test]
    fn trials_can_disable_either_pass_without_changing_the_optimizer() {
        for (word, expected) in [
            ("auto", BOTH),
            ("base", BASE),
            ("0", BASE),
            ("split", SPLIT),
            ("place", PLACE),
            ("both", BOTH),
            ("bad", BASE),
        ] {
            assert_eq!(requested(Some(word), BOTH), expected);
        }
        assert_eq!(requested(None, PLACE), PLACE);
        assert_eq!(split(ACTIVATE_RAYS, Some(0)), 0);
        assert_eq!(split(ACTIVATE_RAYS, Some(2)), 2);
        assert_eq!(split(ACTIVATE_RAYS + 1, None), 0);
        assert!(!place(ACTIVATE_RAYS + 1));
    }
}
