//! What fills the space between things: the wind, the waves of water and what the weather left on the ground. Plain
//! values and pure functions over them, below everything that reads them: particles, cloth, foliage, bodies that float,
//! shaders.
//!
//! ```nya
//! let mut wind := field.Wind.create(.{ direction = .{ 1, 0, 0 }, strength = 4.0, gustiness = 0.5 });
//! wind.advance(tick.seconds);                               // once a tick
//! let air: field.Air := .{ wind = &wind, shelter = .some(&ground.grid) };
//! let push := air.sample(plant.position);                   // a velocity
//! let lift := field.Waves.{}.height(.{ boat.x, boat.z }, seconds);
//! ```
scope field;

pub const lattice := scope "engine/field/lattice";
pub const water := scope "engine/field/water";
pub const .{ Air, SWAY_TRAVEL, Sway, Wind, WindGrid, WindOptions, sway_share } := scope "engine/field/wind";
pub const .{ WaveSample, Waves } := scope "engine/field/water";
pub const .{ GroundCell, GroundGrid, GroundLee } := scope "engine/field/ground";
