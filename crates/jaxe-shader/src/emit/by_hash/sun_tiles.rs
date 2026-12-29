//! CS_DepthProcessingHBO writes one flag byte per 16 x 16 tile for the
//! shadow classifier. Use an equivalent mask and shift-add on Radeon
//! to avoid blocks of missing sunlight. JAXE_SUN_TILE_PACK=0 opts out.
use super::Code;

const DEPTH: (usize, u64) = (7424, 0x7c6d_ae8c_1b0c_607b);

// Save the high nibble before s20 is overwritten. s8 at 0x1354 comes
// from a choice between 2 and (s21 & 15), so addition cannot carry into
// the upper nibble. Neither instruction's SCC result is consumed.
const PACK: &[Code] = &[
    Code {
        len: DEPTH.0,
        fnv: DEPTH.1,
        from: 0x1330,
        to: 0x1334,
        words: &[0x8709_148f], // s_and_b32 s9, 15, s20
        every_host: true,
    },
    Code {
        len: DEPTH.0,
        fnv: DEPTH.1,
        from: 0x1354,
        to: 0x1358,
        words: &[0x98ae_0809], // s_lshl4_add_u32 s46, s9, s8
        every_host: true,
    },
];

pub(super) fn rules(len: usize, fnv: u64) -> &'static [Code] {
    if (len, fnv) == DEPTH && crate::native::sun_tile_pack_enabled() {
        PACK
    } else {
        &[]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_pack_reads_high_before_reload_and_low_after_readfirstlane() {
        let bytes: Vec<_> = PACK
            .iter()
            .flat_map(|edit| {
                assert_eq!(edit.to - edit.from, 4);
                assert_eq!(edit.words.len(), 1);
                edit.words[0].to_le_bytes()
            })
            .chain(0xbf81_0000u32.to_le_bytes())
            .collect();
        let insts = crate::gfx10::decode(&bytes).unwrap();
        assert_eq!(PACK[0].from, 0x1330);
        assert_eq!(insts[0].text(true), "s_and_b32 s9, 15, s20");
        assert_eq!(PACK[1].from, 0x1354);
        assert_eq!(insts[1].text(true), "s_lshl4_add_u32 s46, s9, s8");
    }

    #[test]
    fn tile_pack_preserves_the_flag_byte_and_drops_upper_bits() {
        for high in 0..=255u32 {
            for low in 0..=15u32 {
                let original = ((high << 4) | low) & 255;
                assert_eq!(((high & 15) << 4) + low, original);
            }
        }
        assert!(rules(DEPTH.0 + 4, DEPTH.1).is_empty());
        assert!(rules(DEPTH.0, DEPTH.1 ^ 1).is_empty());
    }
}
