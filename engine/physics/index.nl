//! Physics: bodies that fall, collide, float and are joined, over Box2D in the plane and Box3D in space. The two worlds
//! are one file, `engine/physics/world`, so their names and their order are the same and only the shapes differ.
//!
//! ```nya
//! const Layer := enum u8 { ground; ball; };
//!
//! let table := physics.planar.World(Layer, void).create(memory)!;
//! _ = table.add(.{ shape = .box(.{ 640, 20 }), position = .{ 320, 470 }, kind = .static })!;
//! let ball := table.add(.{ shape = .ball(.{ radius = 12 }), position = .{ 320, 40 }, layers = .{ .ball } })!;
//!
//! #app.System.{ phase = .tick }
//! const table_tick := fn(tick: app.Tick) {
//!     for hit in table.step(tick.seconds) { ... }
//! };
//! ```
//!
//! A tick is `follow` for what the program moves, `walk` and `float` for what it pushes, `step`, then the hits and
//! `trigger_update`. `Bodies` does the first and the last of it for the entities of a world.
//!
//! Both solvers are C archives for Linux, Windows and Android, R-403, so a program for the web or for bare metal has
//! `water`, `cloth` and `character` of this and no world.
//!
//! A save holds no body, no joint and no `Trigger`, `Hitboxes` or `cloth_rig.Attached`: they mean something in one run
//! only, and an entity that held one would not compile. It holds the entities and a `Motion` for each body. `Bodies`
//! says how it comes back.
scope physics;

pub const planar := scope "engine/physics/world"(.{ solver = scope "engine/physics/planar" });
pub const spatial := scope "engine/physics/world"(.{ solver = scope "engine/physics/spatial" });

pub const character := scope "engine/physics/character";
pub const cloth := scope "engine/physics/cloth";
pub const cloth_rig := scope "engine/physics/cloth_rig";
pub const hitbox := scope "engine/physics/hitbox";
pub const water := scope "engine/physics/water";

pub const .{
    Counters,
    Drawn,
    HitKind,
    JointKind,
    Kind,
    Name,
    Picture,
    Profile,
    Refusal,
    Saving,
    Surface,
} := scope "engine/physics/terms";
