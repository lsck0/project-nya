//! What a surface is to the simulation. How it looks and sounds stands beside it in the program's own struct, so one
//! entry of one file is everything about glass:
//!
//! ```nya
//! const Material := struct { feel: world.Surface = .{}; look: render3d.Material = .{}; step: synth.Patch = .{}; };
//! const Materials := struct { stone: Material; glass: Material; ice: Material; };
//! const MATERIALS := serde.nc_parse(Materials, file.embed("materials.nc"), meta.arena())!;
//!
//! const Crate := struct { ...; material: meta.Field(Materials) = .stone; };
//! let feel := world.catalog.entry(&MATERIALS, *crate.at(.material)).feel;
//! ```
//!
//! An entity always names one that is there, so no lookup fails and none falls back.
scope material;

const math := scope "std/math";

/// How a solver treats what meets it. The defaults are a stone floor's.
pub const Surface := struct {
    /// Coulomb's, 0 to 1 as a rule, mixed with the other surface's on contact.
    friction: f32 = 0.6;
    /// 0 stops dead, 1 returns all the energy, above that adds some.
    restitution: f32 = 0.05;
    /// Kilograms a cubic metre; water has 1000.
    density: f32 = 1000.0;
} requires is_measure(friction) and is_measure(restitution) and is_measure(density);

const is_measure := fn(number: f32) -> b8 {
    return math.is_finite(number) and number >= 0.0;
};
