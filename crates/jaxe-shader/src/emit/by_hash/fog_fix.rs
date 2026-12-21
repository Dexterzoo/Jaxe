//! Reconstruction for moving light in fog. History weights from
//! sanleesam, skuza-oss/vodka#4018 (125e9ae2). Coordinate handling adapted from
//! whiledos, skuza-oss/vodka#1910 (a0435c2f). Both GPL-3.0-or-later.
use super::{Code, Feed};
use crate::{ResourceType, RootType, UsedResource};
use std::sync::OnceLock;

#[derive(Clone, Copy)]
struct Options {
    history: bool,
    coords: bool,
}

fn parse_options(value: Option<&str>) -> Options {
    let value = value.unwrap_or("1").trim();
    Options {
        history: matches!(value, "1" | "history"),
        coords: matches!(value, "1" | "coords"),
    }
}

fn options() -> Options {
    static OPTIONS: OnceLock<Options> = OnceLock::new();
    *OPTIONS.get_or_init(|| parse_options(std::env::var("JAXE_FOG_FIX").ok().as_deref()))
}

// One of four pixels is traced per frame. Tighten the history interval from
// two deviations to one in all six channels. Give an untraced pixel half the
// history weight so a beam moving off it leaves less of the old light.
const NO_ALPHA: (usize, u64) = (16640, 0xf0be_87b0_bd37_d69e);
const FULL: (usize, u64) = (18368, 0xdff4_546b_752d_2394);

const fn edit((len, fnv): (usize, u64), from: usize, words: &'static [u32; 1]) -> Code {
    Code {
        len,
        fnv,
        from,
        to: from + 4,
        words,
        every_host: true,
    }
}

const NO_ALPHA_EDITS: &[Code] = &[
    edit(NO_ALPHA, 0x25c4, &[0x065C_3680]),
    edit(NO_ALPHA, 0x25c8, &[0x563C_36F2]),
    edit(NO_ALPHA, 0x25dc, &[0x5650_34F2]),
    edit(NO_ALPHA, 0x25f8, &[0x0652_3880]),
    edit(NO_ALPHA, 0x25fc, &[0x564C_38F2]),
    edit(NO_ALPHA, 0x261c, &[0x0652_3480]),
    edit(NO_ALPHA, 0x269c, &[0x0638_2A80]),
    edit(NO_ALPHA, 0x26a4, &[0x564E_2AF2]),
    edit(NO_ALPHA, 0x26ac, &[0x063A_2880]),
    edit(NO_ALPHA, 0x26bc, &[0x5654_28F2]),
    edit(NO_ALPHA, 0x26c8, &[0x0644_2C80]),
    edit(NO_ALPHA, 0x26d4, &[0x5656_2CF2]),
    edit(NO_ALPHA, 0x26f0, &[0x0002_34F0]),
];
const FULL_EDITS: [Code; 13] = [
    edit(FULL, 0x2a24, &[0x0692_4480]),
    edit(FULL, 0x2a28, &[0x568C_44F2]),
    edit(FULL, 0x2a54, &[0x0692_4680]),
    edit(FULL, 0x2a60, &[0x568E_46F2]),
    edit(FULL, 0x2a74, &[0x0692_3C80]),
    edit(FULL, 0x2a90, &[0x5690_3CF2]),
    edit(FULL, 0x2af4, &[0x0686_3880]),
    edit(FULL, 0x2b00, &[0x5696_38F2]),
    edit(FULL, 0x2b04, &[0x0646_3480]),
    edit(FULL, 0x2b1c, &[0x0684_3680]),
    edit(FULL, 0x2b20, &[0x5694_36F2]),
    edit(FULL, 0x2b24, &[0x568A_34F2]),
    edit(FULL, 0x2b44, &[0x0002_3CF0]),
];

// ReconstructRaymarch_High (e1a4af1d3785a7ab) and _Low (db967f7b25eba39a)
// use the same registers and instructions as ClassifiedFull, 16 bytes later.
// Neither reads the packed list. Only the history edits apply here.
const HIGH: (usize, u64) = (FULL.0, 0x0bda_bdf7_e0bd_d6c6);
const LOW: (usize, u64) = (FULL.0, 0x3bd6_7a16_c32e_dd22);

const fn unclassified(fnv: u64) -> [Code; 13] {
    let mut edits = FULL_EDITS;
    let mut i = 0;
    while i < edits.len() {
        edits[i].fnv = fnv;
        edits[i].from += 16;
        edits[i].to += 16;
        i += 1;
    }
    edits
}

const HIGH_EDITS: &[Code] = &unclassified(HIGH.1);
const LOW_EDITS: &[Code] = &unclassified(LOW.1);

pub(super) fn history(len: usize, fnv: u64) -> &'static [Code] {
    match (len, fnv) {
        NO_ALPHA if options().history => NO_ALPHA_EDITS,
        FULL if options().history => &FULL_EDITS,
        HIGH if options().history => HIGH_EDITS,
        LOW if options().history => LOW_EDITS,
        _ => &[],
    }
}

// (x << 16) | y is a subnormal float for nonzero tiles with x < 128.
// Use a typed integer access at both ends, including the classifier's store.
fn binding(hash: u64) -> Option<(ResourceType, u32, u32)> {
    let view = match hash {
        0x022e_b453_1da1_421b => (ResourceType::Uav, 24, 56),
        0x982f_3ccc_d5c0_4294 | 0xd997_8c76_c746_d809 => (ResourceType::Srv, 8, 345),
        _ => return None,
    };
    (options().coords && crate::emit::host_is_amd_vendor()).then_some(view)
}

/// The fixed table entry that moves a packed tile coordinate. The shader
/// and the stage's private descriptor list must agree on the unsigned view.
pub fn fog_coordinate(hash: u64, u: &UsedResource) -> bool {
    binding(hash) == Some((u.kind, u.table_offset_dwords, u.lower_bound))
        && u.root == RootType::Table
        && u.user_data == 5
        && u.dwords == 4
        && u.stride == 4
}

pub(super) fn feed(hash: u64, f: &mut Feed) -> bool {
    let Some((kind, dword, register)) = binding(hash) else {
        return false;
    };
    f.u64(21);
    f.bool(kind == ResourceType::Uav);
    f.u32(dword);
    f.u32(register);
    true
}

#[test]
fn fog_keys_require_the_right_program_and_coordinates_require_the_right_table() {
    let mode = std::env::var("JAXE_FOG_FIX");
    let mode = mode.as_deref().unwrap_or("1").trim();
    let edits = if matches!(mode, "1" | "history") {
        13
    } else {
        0
    };
    for (len, fnv) in [NO_ALPHA, FULL, HIGH, LOW] {
        assert_eq!(super::code_rules_for(len, fnv).count(), edits);
        assert!(history(len + 4, fnv).is_empty());
        assert!(history(len, fnv ^ 1).is_empty());
    }
    for amd in [false, true] {
        let prior = crate::emit::lower::TEST_HOST_AMD.replace(Some(amd));
        let expected = amd && matches!(mode, "1" | "coords");
        for hash in [0xe1a4_af1d_3785_a7ab, 0xdb96_7f7b_25eb_a39a] {
            assert!(!feed(hash, &mut Feed(blake3::Hasher::new())));
        }
        for (hash, kind, table_offset_dwords, lower_bound) in [
            (0x022e_b453_1da1_421b, ResourceType::Uav, 24, 56),
            (0x982f_3ccc_d5c0_4294, ResourceType::Srv, 8, 345),
            (0xd997_8c76_c746_d809, ResourceType::Srv, 8, 345),
        ] {
            let u = UsedResource {
                kind,
                root: RootType::Table,
                table_offset_dwords,
                lower_bound,
                stride: 4,
                dwords: 4,
                user_data: 5,
                slot: 0,
            };
            assert_eq!(feed(hash, &mut Feed(blake3::Hasher::new())), expected);
            assert_eq!(fog_coordinate(hash, &u), expected);
            assert!(!fog_coordinate(hash ^ 1, &u));
            assert!(!fog_coordinate(hash, &UsedResource { user_data: 6, ..u }));
            assert!(!fog_coordinate(hash, &UsedResource { stride: 8, ..u }));
        }
        crate::emit::lower::TEST_HOST_AMD.set(prior);
    }
}

#[cfg(test)]
mod tests {
    use super::super::feed_code;
    use super::*;

    #[test]
    fn unset_enables_both_fog_changes_and_explicit_modes_override_it() {
        for (value, expected) in [
            (None, (true, true)),
            (Some("1"), (true, true)),
            (Some("0"), (false, false)),
            (Some(" history "), (true, false)),
            (Some("coords"), (false, true)),
            (Some("invalid"), (false, false)),
        ] {
            let mode = parse_options(value);
            assert_eq!((mode.history, mode.coords), expected, "{value:?}");
        }
    }

    #[test]
    fn history_keys_only_four_resolves_and_pairs_all_six_bounds() {
        let enabled = options().history;
        let keyed = |len, fnv| feed_code(&mut Feed(blake3::Hasher::new()), len, fnv);
        for ((len, fnv), edits, at, age) in [
            (NO_ALPHA, NO_ALPHA_EDITS, 0x26f0, 26),
            (FULL, &FULL_EDITS, 0x2b44, 30),
            (HIGH, HIGH_EDITS, 0x2b54, 30),
            (LOW, LOW_EDITS, 0x2b54, 30),
        ] {
            assert_eq!(keyed(len, fnv), enabled);
            assert!(!keyed(len + 4, fnv));
            assert!(!keyed(len, fnv ^ 1));
            let (mut lo, mut hi) = (Vec::new(), Vec::new());
            let mut end = 0;
            for edit in edits {
                assert!(edit.every_host && edit.from >= end && edit.to <= len);
                assert_eq!((edit.len, edit.fnv, edit.to), (len, fnv, edit.from + 4));
                end = edit.to;
                let [w] = *edit.words else {
                    panic!("expected a single operand edit")
                };
                let sigma = (w >> 9) & 255;
                match (w >> 25, w & 511) {
                    (3, 128) => lo.push(sigma),  // add 0 + sigma
                    (43, 242) => hi.push(sigma), // fmac mean + 1 * sigma
                    _ => assert_eq!((edit.from, w), (at, 0x200f0 | age << 9)),
                }
            }
            lo.sort_unstable();
            hi.sort_unstable();
            assert_eq!(lo, hi);
            lo.dedup();
            assert_eq!((lo.len(), edits.len()), (6, 13));
        }
    }
}
