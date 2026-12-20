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
// Exact per-adapter decisions take precedence over the family default.
struct Profile {
    adapter: &'static str,
    mask: u32,
    passes: Passes,
}

const VERIFIED: &[Profile] = &[];

// Only the launcher's stable RX 6000 mask. A custom optimizer or a host
// capability fallback must not silently opt into the family trial.
const RX6000_MASK: u32 = 196_863;

fn automatic(profiles: &[Profile], adapter: &str, mask: u32, rx6000: bool) -> Passes {
    let default = if rx6000 && mask == RX6000_MASK {
        PLACE
    } else {
        BASE
    };
    profiles
        .iter()
        .find(|p| p.adapter.eq_ignore_ascii_case(adapter.trim()) && p.mask == mask)
        .map_or(default, |p| p.passes)
}

static HOST: OnceLock<Passes> = OnceLock::new();

/// Called with the actual DXGI adapter after setting vendor, RDNA and
/// native-half support and before opening the shader cache.
pub fn set_probe_adapter(name: &str, rdna: bool, rx6000: bool) {
    let _ = HOST.get_or_init(|| {
        if rdna {
            automatic(
                VERIFIED,
                name.trim_end_matches('\0'),
                super::shader_opt(),
                rx6000,
            )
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
    fn exact_profiles_override_the_family_only_for_the_matching_mask() {
        let profiles = [Profile {
            adapter: "Test Radeon",
            mask: RX6000_MASK,
            passes: BASE,
        }];
        assert_eq!(
            automatic(&profiles, "test radeon ", RX6000_MASK, true),
            BASE
        );
        assert_eq!(
            automatic(&profiles, "Other Radeon", RX6000_MASK, true),
            PLACE
        );
        assert_eq!(automatic(&profiles, "Test Radeon", 16711935, true), BASE);
    }

    #[test]
    fn auto_uses_only_place_on_rx6000_with_the_stable_mask() {
        let adapter = "AMD Radeon RX 6600";
        let auto = automatic(VERIFIED, adapter, RX6000_MASK, true);
        assert_eq!(auto, PLACE);
        assert_eq!(requested(Some("auto"), auto), PLACE);
        assert_eq!(requested(Some("base"), auto), BASE);
        assert_eq!(automatic(VERIFIED, "RX 7600", RX6000_MASK, false), BASE);
        assert_eq!(automatic(VERIFIED, "", RX6000_MASK, false), BASE);
        for mask in [0, RX6000_MASK & !super::super::OPT_NATIVE_F16, 16_716_031] {
            assert_eq!(automatic(VERIFIED, adapter, mask, true), BASE);
        }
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
