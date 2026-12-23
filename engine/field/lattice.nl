//! Seeded values at whole numbers, which `math.smoothstep` joins: what wind, water, weather and terrain are cut from.
//! The same bits on every machine and in every shader that does the same integer steps.
scope lattice;

const convert := scope "std/convert";
const math := scope "std/math";

/// A value from -1 to 1 for a whole point and a seed.
pub const value := fn(x: s32, y: s32, seed: u32) -> f32 {
    let mixed := math.bits(x) +% math.bits(y) *% 57 +% seed;
    let folded := (mixed << 13) ^ mixed;
    let scattered := folded *% (folded *% folded *% 15731 +% 789221) +% 1376312589;
    return 1.0 - convert.round_nearest(f32, scattered & 0x7FFF_FFFF) / 1073741824.0;
};
