//! What games are made of beside their world: health, statuses, abilities, things carried, worn, traded and used,
//! shots, checkpoints and saves. Each is a module of its own over the program's own enums, structs and handles, and
//! takes the others as arguments, so a program uses one alone and writes the rest itself.
//!
//! Nothing here draws, sounds or reads a clock: every step is a number passed in, and what happened is the value a call
//! returns, for the program to show and to send on. So all of it runs headless and replays with its world.
scope gameplay;

pub const book := scope "engine/gameplay/book";
pub const health := scope "engine/gameplay/health";
pub const status := scope "engine/gameplay/status";
pub const ability := scope "engine/gameplay/ability";
pub const inventory := scope "engine/gameplay/inventory";
pub const equipment := scope "engine/gameplay/equipment";
pub const shop := scope "engine/gameplay/shop";
pub const projectile := scope "engine/gameplay/projectile";
pub const interact := scope "engine/gameplay/interact";
pub const checkpoint := scope "engine/gameplay/checkpoint";
pub const save_slot := scope "engine/gameplay/save_slot";
