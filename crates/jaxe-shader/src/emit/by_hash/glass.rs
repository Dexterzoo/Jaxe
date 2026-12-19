// TemporalResolve1_Alpha (34992f2b65a789a5). Adapted from skuza-oss/vodka
// #2259 (soranerai, fa2a0900) and #3449 (sanleesam, 0d9d3a91), GPL-3.0.
// Apply only with the full-size rules, alongside the 4608-byte LDS layout.
// Keep the original depth rejection, coverage mask and empty-tile fallback.
{
    const fn alpha(from: usize, words: &'static [u32]) -> Code {
        Code {
            len: 9728,
            fnv: 0x4a91_3b36_d8c4_f41d,
            from,
            to: from + words.len() * 4,
            words,
            every_host: true,
        }
    }

    // 1/(1+k*d²)². With the original k=5 and no square a single nearby
    // ray dominates each block. Use k=0.5 on dense tiles and 1/(2π) on
    // sparse ones. Inline constants leave room to square the reciprocal.
    const DENSE: &[u32] = &[0xD74B_001E, 0x03C9_E11E, 0x7E3C_A91E, 0x6A3C_3D1E];
    const SPARSE: &[u32] = &[0xD74B_001B, 0x03C9_F11B, 0x7E36_A91B, 0x6A36_371B];
    &[
        // Stride two only for empty tiles. Unsigned count-1 <= 7 routes
        // all 1..=8 occupied blocks through the wider neighbourhood.
        alpha(0x180, &[0xD4C4_0034, 0x0002_1A81]),
        alpha(0x904, &[0x4A1A_1AC1]),
        alpha(0x928, &[0xD4C1_0008, 0x0002_1A87]),
        alpha(0xadc, DENSE),
        alpha(0xbfc, DENSE),
        alpha(0xd2c, DENSE),
        alpha(0x104c, SPARSE),
        alpha(0x12fc, SPARSE),
        // Keep 0.99 of accepted history on frames without a ray at this pixel.
        alpha(0x2288, &[0x3F7D_70A4]),
    ]
}
