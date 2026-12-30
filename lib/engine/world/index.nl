//! The world: what the simulation is about, as rows of the program's own struct.
//!
//! ```nya
//! const Kind := enum u8 { goblin; arrow; };
//! const Monster := struct {
//!     position: f32x3 = .{ 0, 0, 0 };
//!     status: world.StatusSet = .{};
//!     velocity: f32x3 = .{ 0, 0, 0 };
//!     kind: Kind = .goblin;
//!     health: s32 = 10;
//!     target: ?handle.Handle(Monster) = .none;
//! };
//!
//! let mut monsters := world.World(Monster).create(memory)!;
//! let grik := monsters.spawn(.{ health = 16 })!;
//! *monsters[grik].at(.health) -= 3;
//! for goblin in monsters.query(.{ kind = .some(.goblin) }) {
//!     *goblin.at(.velocity) = toward(*goblin.at(.position), den);
//! }
//! ```
//!
//! Each field lies in an array of its own, so a pass reads the fields it names and no others. A tick is `begin`, the
//! game's passes, `step`, `flush`; the same calls from the same state give the same world, to the bit, on every
//! machine. Drawing takes a `*World` and cannot write it.
//!
//! The world knows some fields by name and type, `meta.fields_named`: `position` and `status`, which every entity has,
//! and `rotation`, `scale`, `velocity`, `angular_velocity`, `kind`, `flags`, `name` and `prefab`, which a struct leaves
//! out when its entities have none, together with the work they cause.
scope world;

const arena := scope "std/arena";
const bits := scope "std/bits";
const convert := scope "std/convert";
const error := scope "std/error";
const flags := scope "std/flags";
const handle := scope "std/handle";
const hash := scope "std/hash";
const io := scope "std/io";
const iter := scope "std/iter";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const map := scope "std/map";
const math := scope "std/math";
const meta := scope "std/meta";
const slice := scope "std/slice";
const storage := scope "std/memory";
const text := scope "std/text";
const time := scope "std/time";
const tween := scope "engine/tween";

pub const catalog := scope "engine/world/catalog";
pub const column := scope "engine/world/column";
pub const grid := scope "engine/world/grid";
pub const value := scope "engine/world/value";
pub const .{ Side } := scope "engine/world/side";
pub const .{ Events, Stamped } := scope "engine/world/event";
pub const .{ Surface } := scope "engine/world/material";
pub const .{ Prefabs, PrefabMark, Level, LevelLoaded, Spawn, Override, level_unload } := scope "engine/world/prefab";
pub const .{ Stream, StreamCell, StreamChange, StreamOptions } := scope "engine/world/stream";
pub const .{ SkyClock } := scope "engine/world/sky";
pub const .{ Atmosphere, Precipitation } := scope "engine/world/atmosphere";
pub const .{
    Caster,
    Ground,
    GroundOptions,
    GroundPool,
    GroundRay,
    GroundSample,
    OpenGround,
} := scope "engine/world/ground";

// WHAT AN ENTITY IS

pub const Status := enum u8 {
    /// Taken out of `step`: neither velocity nor a move acts on it.
    paused;
    /// Not drawn. Everything that draws asks for it.
    hidden;
    /// Never moves by itself: ground, walls.
    fixed;
    /// Something else writes its place, a physics body or the network. `step` keeps off and `place` is refused. Whoever
    /// writes the place sets the mark, and no scene and no level keeps it.
    driven;
    /// A `restore` leaves it as it is now, its fields, its move and its parent: a camera, the player who rewinds.
    lasting;
    /// A level or an editor made it, so `Prefabs.level_of` writes it.
    authored;
    /// `despawn` was called and the next `flush` removes it. The world alone sets it.
    dying;
};

pub const StatusSet := flags.flags(Status);

const field_type := fn(T: type, name: String) -> ?type {
    unroll for field in meta.fields(T) {
        if field.name == name {
            return .some(field.type);
        }
    }
    return .none;
};

/// The enum of a struct's `kind` field, or `void` without one.
pub const KindOf := fn(E: type) -> type {
    return field_type(E, "kind").or(void);
};

/// No struct's flags: the one value stands for none.
const Unflagged := enum u8 {
    unflagged;
};

/// The set of a struct's `flags` field, or one of no meaning without it.
pub const FlagsOf := fn(E: type) -> type {
    return field_type(E, "flags").or(flags.flags(Unflagged));
};

/// Tells a program what its struct lacks, at the `World(E)` it wrote.
const is_entity := fn(E: type) -> b8 {
    let mut is_whole := meta.require(
        meta.fields_named(E, "position", f32x3).count == 1,
        "an entity has a field `position: f32x3`",
    ) and meta.require(
        meta.fields_named(E, "status", StatusSet).count == 1,
        "an entity has a field `status: world.StatusSet = .{}`",
    );
    unroll for field in meta.fields(E) {
        is_whole = is_whole and meta.require(
            value.is_plain(field.type),
            f"`{field.name}` holds {value.NOT_PLAIN}: keep it in a `world.Side`",
        );
    }
    return is_whole;
};

// THE STATE

/// No slot: the end of a list of slots, or no parent.
const NONE: u32 = u32.maximum;

/// What a slot's counter rests at once it ran out, so the slot never serves again. No handle has it.
const GENERATION_RETIRED: u32 = 0;

/// What the world notes about a slot beside the program's fields.
const Core := struct {
    /// Of the entity there, or once it is gone of the next one.
    generation: u32 = 1;
    /// The next free slot while this one is.
    free_next: u32 = NONE;
    parent: u32 = NONE;
    child_first: u32 = NONE;
    sibling_next: u32 = NONE;
    /// The one whose `sibling_next` this is.
    sibling_before: u32 = NONE;
    /// Its place in `moves`.
    move: u32 = NONE;
    /// In its parent's space, while it has one.
    local: math.Transform = .{};
    /// Where it stood when the tick began.
    position_before: f32x3 = .{ 0, 0, 0 };
    rotation_before: math.Quaternion = math.Quaternion.identity;
};

const Moving := struct {
    slot: u32;
    from: f32x3;
    to: f32x3;
    elapsed: f32;
    seconds: f32;
    ease: tween.Ease;
};

/// All a later tick depends on, and so all a snapshot copies.
const State := struct(E: type) {
    fields: column.Table(E);
    core: column.Table(Core);
    /// One bit a slot with an entity in it.
    members: Slice(*mut u64);
    moves: Slice(*mut Moving);
    /// Slots `despawn` named, a parent before what hangs under it.
    dying: Slice(*mut u32);
    moves_count: u32 = 0;
    dying_count: u32 = 0;
    count: u32 = 0;
    retired_count: u32 = 0;
    /// The head of the free slots' list, the last one freed.
    free_slot: u32 = NONE;
    ticks: u64 = 0;
    /// How often `clear` emptied it.
    generation: u32 = 0;
    /// Where things stood at the first question since `begin` or `step`, while `is_indexed`. The digest leaves it out:
    /// `begin` drops it, so a question between two ticks changes nothing in the next.
    index: grid.Grid;
    is_indexed: b8 = false;
};

const State.create := fn(
    memory: *mut arena.Arena,
    capacity: u32,
    cell: f32,
    axes: grid.Axes,
    site: meta.Location,
) -> Result(State($E), arena.OutOfMemory) {
    let rows := u64.(capacity);
    return .value(
        .{
            fields = column.Table(E).create(memory, capacity, site)!,
            core = column.Table(Core).create(memory, capacity, site)!,
            members = memory.push_slice(u64, (rows + 63) >> 6, site)!,
            moves = memory.push_uninitialized(Moving, rows, site)!,
            dying = memory.push_uninitialized(u32, rows, site)!,
            index = grid.Grid.create(memory, capacity, cell, axes)!,
        },
    );
};

const State.copy_from := fn(state: *mut State($E), source: *State(E)) {
    state.fields.copy_from(&source.fields);
    state.notes_copy_from(source);
};

/// All but the program's fields.
const State.notes_copy_from := fn(state: *mut State($E), source: *State(E)) {
    state.core.copy_from(&source.core);
    storage.copy(state.members[0 .. source.members.count], source.members[0 .. source.members.count]);
    storage.copy(state.moves[0 .. u64.(source.moves_count)], source.moves[0 .. u64.(source.moves_count)]);
    storage.copy(state.dying[0 .. u64.(source.dying_count)], source.dying[0 .. u64.(source.dying_count)]);
    state.moves_count = source.moves_count;
    state.dying_count = source.dying_count;
    state.count = source.count;
    state.retired_count = source.retired_count;
    state.free_slot = source.free_slot;
    state.ticks = source.ticks;
    state.generation = source.generation;
    state.is_indexed = source.is_indexed;
    if source.is_indexed {
        state.index.copy_from(&source.index);
    }
};

const State.is_live := fn(state: *State($E), slot: u32) -> b8 {
    return slot < state.fields.count and ((state.members[slot >> 6] >> (slot & 63)) & 1) == 1;
};

const State.handle_of := fn(state: *State($E), slot: u32) -> handle.Handle(E) {
    return .{ generation = state.core.column(.generation)[slot], slot };
};

const State.contains := fn(state: *State($E), entity: handle.Handle(E)) -> b8 {
    return state.is_live(entity.slot) and state.core.column(.generation)[entity.slot] == entity.generation;
};

const State.is_lasting := fn(state: *State($E), slot: u32) -> b8 {
    return .lasting in state.fields.column(.status)[slot];
};

/// Asked once before `is_carried` of each slot, whose walks up a world without one is spared.
const State.has_lasting := fn(state: *State($E)) -> b8 {
    for slot in 0 .. state.fields.count {
        if state.is_live(slot) and state.is_lasting(slot) {
            return true;
        }
    }
    return false;
};

/// Whether a `.lasting` entity carries it: one above it, with nothing `.driven` from here up to there. `step` then
/// takes its place from that entity's and its `local`.
const State.is_carried := fn(state: *State($E), slot: u32) -> b8 {
    let statuses := state.fields.column(.status);
    let parents := state.core.column(.parent);
    let mut at := slot;
    while parents[at] != NONE and not (.driven in statuses[at]) limit none {
        at = parents[at];
        if .lasting in statuses[at] {
            return true;
        }
    }
    return false;
};

/// Whether a field of the program's counts in a digest. Where something stands that a `.lasting` entity carries follows
/// from that entity, which a `restore` leaves where it is.
const is_counted := fn(E: type, $field: meta.Field(E), is_carried: b8) -> b8 {
    const IS_PLACE := field.name == "position"
        or (field.name == "rotation" and field.type == math.Quaternion)
        or (field.name == "scale" and field.type == f32x3);
    return not (IS_PLACE and is_carried);
};

/// What counts of an entity beside its fields. `digest` and `compare` both go through this list and `Whole`, so
/// neither sees a thing the other does not.
const Part := enum u8 {
    parent;
    /// Which of its siblings comes next.
    order;
    local;
    move;
};

/// What counts of the world beside its entities.
const Whole := enum u8 {
    ticks;
    /// The order the dying leave in, which is the order their slots come free in.
    dying;
    /// Which slot the next entity gets, and the one after it.
    free;
};

const State.part_digest := fn(state: *State($E), slot: u32, part: Part, hasher: *mut hash.Hasher) {
    let core := &state.core;
    let parent := core.column(.parent)[slot];
    switch part {
        case .parent: { hasher.write_word(u64.(parent)); };
        case .order: {
            // The order children were hung in is the order they are walked in. A `.lasting` one is not the tick's.
            let mut sibling := core.column(.sibling_next)[slot];
            while sibling != NONE and state.is_lasting(sibling) limit none {
                sibling = core.column(.sibling_next)[sibling];
            }
            hasher.write_word(u64.(sibling));
        };
        case .local: {
            if parent != NONE {
                value.digest(hasher, &core.column(.local)[slot]);
            }
        };
        case .move: {
            // By slot, since no move looks at another and a `restore` may change their order.
            let move := core.column(.move)[slot];
            hasher.write_word(if move == NONE { 0 } else { 1 });
            if move != NONE {
                value.digest(hasher, &state.moves[move]);
            }
        };
    }
};

const State.whole_digest := fn(state: *State($E), whole: Whole, hasher: *mut hash.Hasher) {
    switch whole {
        case .ticks: { hasher.write_word(state.ticks); };
        case .dying: {
            hasher.write_word(u64.(state.dying_count));
            for at in 0 .. state.dying_count {
                hasher.write_word(u64.(state.dying[at]));
            }
        };
        case .free: {
            let mut free := state.free_slot;
            while free != NONE limit iterations u32.maximum {
                hasher.write_word((u64.(free) << 32) | u64.(state.core.column(.generation)[free]));
                free = state.core.column(.free_next)[free];
            }
        };
    }
};

const State.digest := fn(state: *State($E)) -> u64 {
    let mut hasher := hash.Hasher.create(u64.(state.count));
    let has_lasting := state.has_lasting();
    for slot in 0 .. state.fields.count {
        if not state.is_live(slot) {
            continue;
        }
        hasher.write_word((u64.(slot) << 32) | u64.(state.core.column(.generation)[slot]));
        if state.is_lasting(slot) {
            continue;
        }
        let is_carried := has_lasting and state.is_carried(slot);
        unroll for field in meta.fields(E) {
            if is_counted(E, field, is_carried) {
                value.digest(&mut hasher, &state.fields.column(field)[slot]);
            }
        }
        for part in meta.values(Part) {
            state.part_digest(slot, *part, &mut hasher);
        }
    }
    for whole in meta.values(Whole) {
        state.whole_digest(*whole, &mut hasher);
    }
    return hasher.finish();
};

// THE WORLD

/// Entities of one struct. Fields are read and written through a row, `world[entity].at(.health)`.
pub const World := struct(E: type) {
    state: State(E);
    /// The handles the last `flush` returned.
    dead: Slice(*mut handle.Handle(E));
    dead_count: u32 = 0;
    /// Room for the `restore` under way.
    stayed: Slice(*mut Stayed(E));
    /// Who spawned and who removed, per slot, only in the builds that measure.
    sites: Slice(*mut Sites);
    capacity: u32;
    name: String;
    object: live.Object = .{};
    counters: Counters = .{};
} requires is_entity(E);

const Sites := struct {
    spawned: ?meta.Location = .none;
    removed: ?meta.Location = .none;
};

const Counters := struct {
    spawned: u64 = 0;
    despawned: u64 = 0;
    refused: u64 = 0;
    questions: u64 = 0;
    candidates: u64 = 0;
    found: u64 = 0;
    begin: time.Duration = .{};
    step: time.Duration = .{};
    index: time.Duration = .{};
};

pub const Options := struct {
    /// What `context.live` and the logs call the world.
    name: String = "world";
    /// The most entities at once. Address space is reserved for all of them, memory is used up to the most there were.
    capacity: u32 = 16384;
    /// The side of a cell of the index that `near`, `in_box` and `nearest` read; about the reach most of them ask for.
    cell: f32 = 16.0;
    axes: grid.Axes = .three;
} requires capacity > 0 and capacity < u32.maximum and cell > 0.0;

const ENTITIES: u64 = 0;
const SLOTS: u64 = 1;
const RETIRED: u64 = 2;
const REFUSED: u64 = 3;
const MOVING: u64 = 4;
const NOT_INDEXED: u64 = 5;
const STALE: u64 = 6;
const BYTES: u64 = 7;

const WORLD: live.Kind = .{
    name = "world",
    numbers = .{
        .{ name = "entities" },
        .{ name = "slots" },
        .{ name = "retired slots" },
        .{ name = "refused spawns" },
        .{ name = "moves" },
        .{ name = "not indexed" },
        .{ name = "stale handles met" },
        .{ name = "columns", unit = .bytes },
    },
};

/// The columns lie in `memory` and never move, so a pointer from `at` holds as long as its entity.
pub const World.create := fn(
    memory: *mut arena.Arena,
    options: Options = .{},
    site: meta.Location = meta.caller(),
) -> Result(World($E), arena.OutOfMemory) {
    let capacity := options.capacity;
    let mut world: World(E) = .{
        state = State(E).create(memory, capacity, options.cell, options.axes, site)!,
        dead = memory.push_uninitialized(handle.Handle(E), u64.(capacity), site)!,
        stayed = memory.push_uninitialized(Stayed(E), u64.(capacity), site)!,
        sites = memory.push_slice(Sites, if live.IS_MEASURING { u64.(capacity) } else { 0 }, site)!,
        capacity,
        name = options.name,
    };
    world.object = context.live.open(&WORLD, options.name, site);
    context.live.capacity_set(world.object, ENTITIES, u64.(capacity));
    context.live.capacity_set(world.object, SLOTS, u64.(capacity));
    log.info(
        "a world was made",
        .{ world = options.name, capacity, entity_bytes = column.row_bytes(E) + column.row_bytes(Core) },
    );
    return .value(world);
};

/// Takes the world off `context.live`; its memory goes with the arena.
#resource.Release
pub const World.destroy := fn(world: *mut World($E)) {
    context.live.close(world.object);
    world.object = .{};
};

// ENTITIES

pub const SpawnError := union {
    /// All `capacity` entities are in use.
    full;
    /// The position, rotation or scale is no finite number, or the rotation or a side of the scale is zero.
    not_placeable;
};

/// Stands from now on, so a walk under way may meet it. It is drawn at its place at once.
pub const World.spawn := fn(
    world: *mut World($E),
    entity: E,
    site: meta.Location = meta.caller(),
) -> Result(handle.Handle(E), SpawnError) {
    let state := &mut world.state;
    let place := transform_in(&entity);
    if not is_placeable(place) {
        log.warn("an entity was refused: its place is no place", .{ world = world.name, place = f"{place:?}" });
        return world.spawn_refuse(.not_placeable);
    }
    let mut slot := state.free_slot;
    if slot == NONE and state.fields.count == world.capacity {
        log.error("an entity was refused: the world is full", .{ world = world.name, capacity = world.capacity });
        return world.spawn_refuse(.full);
    }
    let mut row := entity;
    row.status = entity.status.without(.dying);
    let mut notes: Core = .{ position_before = place.position, rotation_before = place.rotation };
    if slot != NONE {
        notes.generation = state.core.column(.generation)[slot];
        state.free_slot = state.core.column(.free_next)[slot];
        state.fields.write(slot, row);
        state.core.write(slot, notes);
    } else {
        slot = state.fields.push(row);
        _ = state.core.push(notes);
        context.live.set(world.object, SLOTS, u64.(state.fields.count));
        context.live.set(world.object, BYTES, world.bytes());
    }
    if live.IS_MEASURING {
        world.sites[slot].spawned = .some(site);
    }
    state.members[slot >> 6] |= 1 << (slot & 63);
    state.count += 1;
    world.counters.spawned += 1;
    context.live.set(world.object, ENTITIES, u64.(state.count));
    return .value(.{ generation = notes.generation, slot });
};

const World.spawn_refuse := fn(world: *mut World($E), why: SpawnError) -> Result(handle.Handle(E), SpawnError) {
    world.counters.refused += 1;
    context.live.add(world.object, REFUSED);
    return .error(why);
};

/// It and all that hangs under it leave at the next `flush`. Queries skip them from now on; their handles hold until
/// then. To keep a child, set it free first. One that is `.lasting` is let go by itself, with all under it, and stays
/// where it stands: a camera a frame hung somewhere never decides which slots a tick frees. Once more on an entity that
/// is leaving changes nothing.
pub const World.despawn := fn(world: *mut World($E), entity: handle.Handle(E), site: meta.Location = meta.caller()) {
    world.handle_check(entity);
    world.dying_mark(entity.slot, site);
    let state := &mut world.state;
    let mut below := state.below(entity.slot);
    let mut next := below.next();
    while let .some(slot) := next limit none {
        if state.is_lasting(slot) {
            next = below.past();
            state.unhang(slot);
            log.info(
                "a lasting entity was let go by one that leaves",
                .{ world = world.name, slot, above = entity.slot },
            );
        } else {
            world.dying_mark(slot, site);
            next = below.next();
        }
    }
};

const World.dying_mark := fn(world: *mut World($E), slot: u32, site: meta.Location) {
    let state := &mut world.state;
    let status := &mut state.fields.column(.status)[slot];
    if .dying in *status {
        return;
    }
    *status = status.with(.dying);
    state.dying[state.dying_count] = slot;
    state.dying_count += 1;
    if live.IS_MEASURING {
        world.sites[slot].removed = .some(site);
    }
};

/// Removes what `despawn` named and returns the handles, stale from here on, for the modules that keep something for
/// them. The slice stands until the next `flush` or `clear`.
@trace("world.flush")
pub const World.flush := fn(world: *mut World($E)) -> Slice(*handle.Handle(E)) {
    let state := &mut world.state;
    world.dead_count = 0;
    for at in 0 .. state.dying_count {
        let slot := state.dying[at];
        world.dead[at] = state.handle_of(slot);
        // Under a parent that leaves as well there is nobody left to walk the list it stands in.
        let parent := state.core.column(.parent)[slot];
        if parent != NONE and state.is_live(parent) {
            state.unhang(slot);
        }
        world.slot_free(slot);
    }
    world.dead_count = state.dying_count;
    state.dying_count = 0;
    if world.dead_count > 0 {
        context.live.set(world.object, ENTITIES, u64.(state.count));
    }
    return world.dead[0 .. world.dead_count];
};

/// Removes every entity at once and returns their handles, as `flush` does. The slots are handed out from the first
/// again.
pub const World.clear := fn(world: *mut World($E), site: meta.Location = meta.caller()) -> Slice(*handle.Handle(E)) {
    let state := &mut world.state;
    for slot in 0 .. state.fields.count {
        if state.is_live(slot) {
            world.dying_mark(slot, site);
        }
    }
    let dead := world.flush();
    state.generation = state.generation +% 1;
    state.is_indexed = false;
    state.free_slot = NONE;
    let mut slot := state.fields.count;
    while slot > 0 limit iterations u32.maximum {
        slot -= 1;
        if state.core.column(.generation)[slot] != GENERATION_RETIRED {
            state.core.column(.free_next)[slot] = state.free_slot;
            state.free_slot = slot;
        }
    }
    return dead;
};

/// How often the world was emptied, by `clear` or by a `scene_load`. Whoever keeps handles beside the world sees by it
/// that they are from before, if it asks whether the number is the same and also looks after each `restore`: that
/// brings back the snapshot's, and the next `clear` then gives a number that another content had. It is not in
/// `digest`: a world that began with a scene goes on as the one the scene was taken of.
pub const World.generation := fn(world: *World($E)) -> u32 {
    return world.state.generation;
};

/// Raises the counter, and retires the slot for good instead of letting it wrap to a handle once given out.
const World.slot_free := fn(world: *mut World($E), slot: u32) {
    let state := &mut world.state;
    state.move_remove(slot);
    state.members[slot >> 6] &= ~(1 << (slot & 63));
    state.count -= 1;
    world.counters.despawned += 1;
    let generation := &mut state.core.column(.generation)[slot];
    if *generation == u32.maximum {
        *generation = GENERATION_RETIRED;
        state.retired_count += 1;
        context.live.set(world.object, RETIRED, u64.(state.retired_count));
        return;
    }
    *generation += 1;
    state.core.column(.free_next)[slot] = state.free_slot;
    state.free_slot = slot;
};

pub const World.contains := fn(world: *World($E), entity: handle.Handle(E)) -> b8 {
    return world.state.contains(entity);
};

/// `.none` for an entity that is gone, for a holder that expects it: a target, a leader.
pub const World.find := fn(world: *World($E), entity: handle.Handle(E)) -> ?Row(*World(E)) {
    return if world.contains(entity) { .some(.{ world, slot = entity.slot }) } else { .none };
};

pub const World.find := fn(world: *mut World($E), entity: handle.Handle(E)) -> ?Row(*mut World(E)) {
    return if world.contains(entity) { .some(.{ world, slot = entity.slot }) } else { .none };
};

/// Traps with kind `handle` when the entity is gone, naming who spawned and who removed it in the builds that measure.
pub const World.(_[_]) := fn(world: *World($E), entity: handle.Handle(E)) -> Row(*World(E)) {
    world.handle_check(entity);
    return .{ world, slot = entity.slot };
};

pub const World.(_[_]) := fn(world: *mut World($E), entity: handle.Handle(E)) -> Row(*mut World(E)) {
    world.handle_check(entity);
    return .{ world, slot = entity.slot };
};

const World.handle_check := fn(world: *World($E), entity: handle.Handle(E)) {
    if world.contains(entity) {
        return;
    }
    context.live.add(world.object, STALE);
    let state := &world.state;
    if entity.slot >= state.fields.count {
        meta.trap(.handle, f"{entity} is of another world: `{world.name}` has {state.fields.count} slots");
    }
    let sites := if live.IS_MEASURING { world.sites[entity.slot] } else { .{} };
    let now := if state.is_live(entity.slot) {
        f"holds generation {state.core.column(.generation)[entity.slot]}, spawned at {site_text(sites.spawned)}"
    } else {
        "is empty"
    };
    let emptied := site_text(sites.removed);
    meta.trap(.handle, f"stale handle into `{world.name}`, {entity}: the slot {now}, last emptied at {emptied}");
};

const site_text := fn(site: ?meta.Location) -> String {
    return switch site {
        case .some(known): { f"{known.file}:{known.line}:{known.column}" };
        case .none: { "a place this build did not record" };
    };
};

// ROWS

/// One entity where it lies, good until the next `flush`; keep the handle. `P` is a `*World(E)`, which reads, or a
/// `*mut World(E)`, which writes, as a `Slice`'s pointer says.
pub const Row := struct(P: type) {
    world: P;
    slot: u32;
} requires meta.kind(P) is .pointer;

/// One field, `row.at(.health)`. The pointer holds as long as the entity.
pub const Row.at := fn(row: Row(*World($E)), $field: meta.Field(E)) -> *field.type {
    return &row.world.state.fields.column(field)[row.slot];
};

pub const Row.at := fn(row: Row(*mut World($E)), $field: meta.Field(E)) -> *mut field.type {
    return &mut row.world.state.fields.column(field)[row.slot];
};

/// The same row, for reading.
pub const Row.view := fn(row: Row(*mut World($E))) -> Row(*World(E)) {
    return .{ world = row.world, slot = row.slot };
};

pub const Row.handle := fn(row: Row(*World($E))) -> handle.Handle(E) {
    return row.world.state.handle_of(row.slot);
};

pub const Row.handle := fn(row: Row(*mut World($E))) -> handle.Handle(E) {
    return row.view().handle();
};

/// All its fields gathered, for a copy or an inspector; a pass wants `at`.
pub const Row.read := fn(row: Row(*World($E))) -> E {
    return row.world.state.fields.read(row.slot);
};

pub const Row.read := fn(row: Row(*mut World($E))) -> E {
    return row.view().read();
};

/// All its fields at once. Whether it is leaving stays as it is.
pub const Row.write := fn(row: Row(*mut World($E)), entity: E) {
    let mut written := entity;
    let is_dying := .dying in *row.at(.status);
    written.status = if is_dying { entity.status.with(.dying) } else { entity.status.without(.dying) };
    row.world.state.fields.write(row.slot, written);
};

/// Where it stands in the world.
pub const Row.transform := fn(row: Row(*World($E))) -> math.Transform {
    return row.world.state.transform(row.slot);
};

pub const Row.transform := fn(row: Row(*mut World($E))) -> math.Transform {
    return row.view().transform();
};

/// Where to draw it: `alpha` of the way from the last tick to this one, `app.Frame.alpha`.
pub const Row.transform_at := fn(row: Row(*World($E)), alpha: f32) -> math.Transform
requires alpha >= 0.0 and alpha <= 1.0
{
    let core := &row.world.state.core;
    let now := row.transform();
    return .{
        position = math.lerp(core.column(.position_before)[row.slot], now.position, alpha),
        rotation = core.column(.rotation_before)[row.slot].nlerp(now.rotation, alpha),
        scale = now.scale,
    };
};

pub const Row.transform_at := fn(row: Row(*mut World($E)), alpha: f32) -> math.Transform {
    return row.view().transform_at(alpha);
};

/// `grik, slot 4 of generation 2, at .{ 1.0, 0.0, 3.0 }, .{ .hidden }`
pub const Row.format := fn(row: *Row(*World($E)), out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    unroll for name in meta.fields_named(E, "name", String) {
        out.write(f"{*row.at(name)}, ")!;
    }
    out.write(f"{row.handle()}, at {*row.at(.position):?}, {*row.at(.status)}")!;
};

/// The whole array of one field, for a pass that wants no more. A slot `is_live` denies holds what the last entity
/// there left.
pub const World.column := fn(world: *World($E), $field: meta.Field(E)) -> Slice(*field.type) {
    return world.state.fields.column(field);
};

pub const World.column := fn(world: *mut World($E), $field: meta.Field(E)) -> Slice(*mut field.type) {
    return world.state.fields.column(field);
};

pub const World.is_live := fn(world: *World($E), slot: u32) -> b8 {
    return world.state.is_live(slot);
};

// QUERIES

/// Which entities, as a plain value, so a `.nc` file may hold one. What a query names, a struct must have: `kind` and
/// the sets take the types of its own fields.
pub const Query := struct(E: type) {
    kind: ?KindOf(E) = .none;
    /// Every one of these, at least one of these where there are any, none of these.
    all: FlagsOf(E) = .{};
    any: FlagsOf(E) = .{};
    none: FlagsOf(E) = .{};
    status: StatusSet = .{};
    without_status: StatusSet = .{ .dying };
};

pub const World.matches := fn(world: *World($E), slot: u32, query: *Query(E)) -> b8 {
    let fields := &world.state.fields;
    let status := fields.column(.status)[slot];
    if (status & query.status) != query.status or (status & query.without_status) != StatusSet.{} {
        return false;
    }
    unroll for kind in meta.fields_named(E, "kind", KindOf(E)) {
        if let .some(wanted) := query.kind and fields.column(kind)[slot] != wanted {
            return false;
        }
    }
    unroll for flag in meta.fields_named(E, "flags", FlagsOf(E)) {
        let raised := fields.column(flag)[slot];
        let none: FlagsOf(E) = .{};
        if (raised & query.all) != query.all or (raised & query.none) != none {
            return false;
        }
        if query.any != none and (raised & query.any) == none {
            return false;
        }
    }
    return true;
};

/// The entities a query names, in slot order. The loop's body may spawn and despawn.
pub const World.query := fn(world: *World($E), query: Query(E) = .{}) -> Walk(*World(E), E) {
    return .{ world, query };
};

pub const World.query := fn(world: *mut World($E), query: Query(E) = .{}) -> Walk(*mut World(E), E) {
    return .{ world, query };
};

pub const Walk := struct(P: type, E: type) {
    world: P;
    query: Query(E);
    /// The slots of the word under way that are still to come, and the word after it.
    word: u64 = 0;
    word_next: u64 = 0;
};

pub const Walk.Item := Row(P);

pub const Walk.next := fn(walk: *mut Walk($P, $E)) -> ?Row(P) {
    let world := walk.world;
    loop limit none {
        while walk.word != 0 limit iterations 64 {
            let bit := bits.trailing_zeros(walk.word);
            let slot := convert.truncate(u32, (walk.word_next - 1) * 64 + bit);
            walk.word &= walk.word - 1;
            // Asked again, since the body may have flushed it away meanwhile.
            if world.is_live(slot) and world.matches(slot, &walk.query) {
                return .some(.{ world, slot });
            }
        }
        if walk.word_next * 64 >= u64.(world.state.fields.count) {
            return .none;
        }
        walk.word = world.state.members[walk.word_next];
        walk.word_next += 1;
    }
};

pub const Walk.walk := fn(walk: Walk($P, $E)) -> Walk(P, E) {
    return walk;
};

pub const World.count := fn(world: *World($E), query: Query(E) = .{}) -> u32 {
    let mut count: u32 = 0;
    for _ in world.query(query) {
        count += 1;
    }
    return count;
};

pub const World.first := fn(world: *World($E), query: Query(E) = .{}) -> ?handle.Handle(E) {
    let mut walk := world.query(query);
    let .some(row) := walk.next() else {
        return .none;
    };
    return .some(row.handle());
};

// PLACES

const transform_in := fn(entity: *$E) -> math.Transform {
    let mut place: math.Transform = .{ position = entity.position };
    unroll for rotation in meta.fields_named(E, "rotation", math.Quaternion) {
        place.rotation = meta.field_get(*entity, rotation);
    }
    unroll for scale in meta.fields_named(E, "scale", f32x3) {
        place.scale = meta.field_get(*entity, scale);
    }
    return place;
};

const is_placeable := fn(place: math.Transform) -> b8 {
    let turn := place.rotation.length();
    let scale := place.scale;
    return math.is_finite(place.position) and math.is_finite(turn) and turn > 0.0 and math.is_finite(scale)
        and scale.x != 0.0 and scale.y != 0.0 and scale.z != 0.0;
};

const State.transform := fn(state: *State($E), slot: u32) -> math.Transform {
    let mut place: math.Transform = .{ position = state.fields.column(.position)[slot] };
    unroll for rotation in meta.fields_named(E, "rotation", math.Quaternion) {
        place.rotation = state.fields.column(rotation)[slot].normalize();
    }
    unroll for scale in meta.fields_named(E, "scale", f32x3) {
        place.scale = state.fields.column(scale)[slot];
    }
    return place;
};

const State.transform_set := fn(state: *mut State($E), slot: u32, place: math.Transform) {
    state.fields.column(.position)[slot] = place.position;
    unroll for rotation in meta.fields_named(E, "rotation", math.Quaternion) {
        state.fields.column(rotation)[slot] = place.rotation.normalize();
    }
    unroll for scale in meta.fields_named(E, "scale", f32x3) {
        state.fields.column(scale)[slot] = place.scale;
    }
};

pub const PlaceError := union {
    /// As `SpawnError.not_placeable`.
    not_placeable;
    /// `.driven`: its place belongs to a body.
    driven;
    /// `.fixed`, for a move.
    fixed;
    /// For a move over a time: its parent carries it. `local_set` puts it elsewhere under it.
    hanging;
};

pub const Placing := enum u8 {
    /// Drawn on its way from where it stood.
    glide;
    /// A teleport: it is drawn there at once, and so is all under it.
    jump;
};

/// Puts an entity somewhere in the world and takes along what hangs under it. Under a parent it hangs from there on.
pub const World.place := fn(
    world: *mut World($E),
    entity: handle.Handle(E),
    transform: math.Transform,
    how: Placing = .glide,
) -> Result(void, PlaceError) {
    world.handle_check(entity);
    if not is_placeable(transform) {
        return .error(.not_placeable);
    }
    let state := &mut world.state;
    if .driven in state.fields.column(.status)[entity.slot] {
        return .error(.driven);
    }
    state.transform_set(entity.slot, transform);
    state.local_capture(entity.slot);
    state.below_place(entity.slot);
    if how is .jump {
        state.before_set(entity.slot);
        let mut below := state.below(entity.slot);
        while let .some(slot) := below.next() limit none {
            state.before_set(slot);
        }
    }
};

const State.before_set := fn(state: *mut State($E), slot: u32) {
    let place := state.transform(slot);
    state.core.column(.position_before)[slot] = place.position;
    state.core.column(.rotation_before)[slot] = place.rotation;
};

pub const Move := struct {
    to: f32x3;
    seconds: f32;
    ease: tween.Ease = .linear;
};

/// Takes an entity somewhere over a time, in place of its velocity until it is there. No time at all is a jump. One
/// under way is replaced.
pub const World.move := fn(world: *mut World($E), entity: handle.Handle(E), move: Move) -> Result(void, PlaceError) {
    world.handle_check(entity);
    let state := &mut world.state;
    let status := state.fields.column(.status)[entity.slot];
    if .driven in status {
        return .error(.driven);
    }
    if .fixed in status {
        return .error(.fixed);
    }
    if not math.is_finite(move.to) or not math.is_finite(move.seconds) {
        return .error(.not_placeable);
    }
    state.move_remove(entity.slot);
    if move.seconds <= 0.0 {
        let mut there := state.transform(entity.slot);
        there.position = move.to;
        return world.place(entity, there, .jump);
    }
    if state.core.column(.parent)[entity.slot] != NONE {
        return .error(.hanging);
    }
    state.move_put(
        .{
            slot = entity.slot,
            from = state.fields.column(.position)[entity.slot],
            to = move.to,
            elapsed = 0.0,
            seconds = move.seconds,
            ease = move.ease,
        },
    );
    context.live.set(world.object, MOVING, u64.(state.moves_count));
};

/// `move` at so many units a second, even all the way. A speed of 0 or less is a jump.
pub const World.move_at := fn(
    world: *mut World($E),
    entity: handle.Handle(E),
    to: f32x3,
    speed: f32,
) -> Result(void, PlaceError) {
    let from := *world[entity].at(.position);
    let seconds := if speed > 0.0 { math.distance(from, to) / speed } else { 0.0 };
    return world.move(entity, .{ to, seconds });
};

/// Leaves it where it is.
pub const World.move_stop := fn(world: *mut World($E), entity: handle.Handle(E)) {
    world.handle_check(entity);
    world.state.move_remove(entity.slot);
    context.live.set(world.object, MOVING, u64.(world.state.moves_count));
};

/// 0 to 1, and 1 where nothing moves.
pub const World.move_progress := fn(world: *World($E), entity: handle.Handle(E)) -> f32 {
    world.handle_check(entity);
    let at := world.state.core.column(.move)[entity.slot];
    if at == NONE {
        return 1.0;
    }
    let move := &world.state.moves[at];
    return math.min(move.elapsed / move.seconds, 1.0);
};

/// For an entity that has none.
const State.move_put := fn(state: *mut State($E), moving: Moving) {
    state.core.column(.move)[moving.slot] = state.moves_count;
    state.moves[state.moves_count] = moving;
    state.moves_count += 1;
};

/// The last move takes the place of the one that ends.
const State.move_remove := fn(state: *mut State($E), slot: u32) {
    let at := state.core.column(.move)[slot];
    if at == NONE {
        return;
    }
    state.core.column(.move)[slot] = NONE;
    state.moves_count -= 1;
    if at != state.moves_count {
        state.moves[at] = state.moves[state.moves_count];
        state.core.column(.move)[state.moves[at].slot] = at;
    }
};

// THE TICK

/// Opens a tick, before anything else in it: keeps where everything stands, which `transform_at` blends from. The index
/// is built anew at the next question.
@trace("world.begin")
pub const World.begin := fn(world: *mut World($E)) {
    let started := now_measured();
    let state := &mut world.state;
    state.ticks += 1;
    state.is_indexed = false;
    let positions := state.fields.column(.position);
    let positions_before := state.core.column(.position_before);
    storage.copy(positions_before[0 .. positions.count], positions);
    unroll for rotation in meta.fields_named(E, "rotation", math.Quaternion) {
        let rotations := state.fields.column(rotation);
        let rotations_before := state.core.column(.rotation_before);
        storage.copy(rotations_before[0 .. rotations.count], rotations);
    }
    world.counters.begin = now_measured() - started;
};

/// How many ticks `begin` opened.
pub const World.tick := fn(world: *World($E)) -> u64 {
    return world.state.ticks;
};

/// Velocities, then moves, then what hangs under something. The index is built anew at the next question.
@trace("world.step")
pub const World.step := fn(world: *mut World($E), seconds: f32)
requires math.is_finite(seconds) and seconds >= 0.0
{
    let started := now_measured();
    world.state.velocities_step(seconds);
    world.state.moves_step(seconds);
    world.state.hanging_place();
    world.state.is_indexed = false;
    context.live.set(world.object, MOVING, u64.(world.state.moves_count));
    world.counters.step = now_measured() - started;
};

const now_measured := fn() -> time.Duration {
    return if live.IS_MEASURING { context.clock.elapsed() } else { .{} };
};

/// What `step` leaves alone.
const STILL: StatusSet = .{ .paused, .fixed, .driven };

const State.velocities_step := fn(state: *mut State($E), seconds: f32) {
    let statuses := state.fields.column(.status);
    unroll for velocity in meta.fields_named(E, "velocity", f32x3) {
        let velocities := state.fields.column(velocity);
        let positions := state.fields.column(.position);
        for slot in 0 .. state.fields.count {
            if (statuses[slot] & STILL) == StatusSet.{} and state.is_live(slot) {
                positions[slot] += velocities[slot] * seconds;
            }
        }
    }
    unroll for (angular, rotation) in meta.fields_named(E, "angular_velocity", f32x3)
        |> iter.zip(meta.fields_named(E, "rotation", math.Quaternion))
        {
            let spins := state.fields.column(angular);
            let rotations := state.fields.column(rotation);
            for slot in 0 .. state.fields.count {
                let spin := spins[slot] * seconds;
                let is_turning := spin.x != 0.0 or spin.y != 0.0 or spin.z != 0.0;
                if is_turning and (statuses[slot] & STILL) == StatusSet.{} and state.is_live(slot) {
                    let turn := math.Quaternion.from_euler(.{ pitch = spin.x, yaw = spin.y, roll = spin.z });
                    rotations[slot] = (turn * rotations[slot]).normalize();
                }
            }
        }
};

const State.moves_step := fn(state: *mut State($E), seconds: f32) {
    // From the last, since one that ends is replaced by the last, which had its turn.
    let mut at := state.moves_count;
    while at > 0 limit iterations u32.maximum {
        at -= 1;
        let move := &mut state.moves[at];
        if (state.fields.column(.status)[move.slot] & STILL) != StatusSet.{} {
            continue;
        }
        move.elapsed += seconds;
        let share := math.min(move.elapsed / move.seconds, 1.0);
        let position := &mut state.fields.column(.position)[move.slot];
        if share < 1.0 {
            *position = math.lerp(move.from, move.to, move.ease.at(share));
        } else {
            *position = move.to;
            state.move_remove(move.slot);
        }
    }
};

// WHAT HANGS UNDER WHAT

/// Every slot under one, a parent before its children.
const Below := struct(E: type) {
    state: *State(E);
    root: u32;
    at: u32;
};

const State.below := fn(state: *State($E), root: u32) -> Below(E) {
    return .{ state, root, at = root };
};

const Below.next := fn(below: *mut Below($E)) -> ?u32 {
    let core := &below.state.core;
    let child := core.column(.child_first)[below.at];
    if child != NONE {
        below.at = child;
        return .some(child);
    }
    return below.past();
};

/// The next one that does not hang under the last.
const Below.past := fn(below: *mut Below($E)) -> ?u32 {
    let core := &below.state.core;
    while below.at != below.root and core.column(.sibling_next)[below.at] == NONE limit none {
        below.at = core.column(.parent)[below.at];
    }
    if below.at == below.root {
        return .none;
    }
    below.at = core.column(.sibling_next)[below.at];
    return .some(below.at);
};

/// Puts everything under `root` where its place in its parent's space says.
const State.below_place := fn(state: *mut State($E), root: u32) {
    let mut below := state.below(root);
    // Siblings share their parent, whose place is worked out once for all of them.
    let mut parent_slot := NONE;
    let mut parent_place: math.Transform = .{};
    while let .some(slot) := below.next() limit none {
        if .driven in state.fields.column(.status)[slot] {
            continue;
        }
        let parent := state.core.column(.parent)[slot];
        if parent != parent_slot {
            parent_place = state.transform(parent);
            parent_slot = parent;
        }
        state.transform_set(slot, parent_place * state.core.column(.local)[slot]);
    }
};

const State.hanging_place := fn(state: *mut State($E)) {
    let parents := state.core.column(.parent);
    let children := state.core.column(.child_first);
    for slot in 0 .. state.fields.count {
        if children[slot] != NONE and parents[slot] == NONE and state.is_live(slot) {
            state.below_place(slot);
        }
    }
};

/// Notes a hanging entity's place in its parent's space, from where both stand in the world.
const State.local_capture := fn(state: *mut State($E), slot: u32) {
    let parent := state.core.column(.parent)[slot];
    if parent == NONE {
        return;
    }
    let above := state.transform(parent);
    let place := state.transform(slot);
    let back := above.rotation.conjugate();
    state.core.column(.local)[slot] = .{
        position = unscaled(back.rotate(place.position - above.position), above.scale, 0.0),
        rotation = (back * place.rotation).normalize(),
        scale = unscaled(place.scale, above.scale, 1.0),
    };
};

/// `size / scale`, and `flat` along an axis whose scale is 0 or too small to divide by.
const unscaled := fn(size: f32x3, scale: f32x3, flat: f32) -> f32x3 {
    let whole := size / scale;
    return .{
        if math.is_finite(whole.x) { whole.x } else { flat },
        if math.is_finite(whole.y) { whole.y } else { flat },
        if math.is_finite(whole.z) { whole.z } else { flat },
    };
};

/// Puts a slot that hangs under nothing first in a parent's list.
const State.hang := fn(state: *mut State($E), slot: u32, parent: u32) {
    let core := &mut state.core;
    let first := core.column(.child_first)[parent];
    core.column(.parent)[slot] = parent;
    core.column(.sibling_next)[slot] = first;
    if first != NONE {
        core.column(.sibling_before)[first] = slot;
    }
    core.column(.child_first)[parent] = slot;
};

/// Takes a slot out of its parent's list.
const State.unhang := fn(state: *mut State($E), slot: u32) {
    let core := &mut state.core;
    let before := core.column(.sibling_before)[slot];
    let next := core.column(.sibling_next)[slot];
    if before == NONE {
        core.column(.child_first)[core.column(.parent)[slot]] = next;
    } else {
        core.column(.sibling_next)[before] = next;
    }
    if next != NONE {
        core.column(.sibling_before)[next] = before;
    }
    core.column(.sibling_next)[slot] = NONE;
    core.column(.sibling_before)[slot] = NONE;
    core.column(.parent)[slot] = NONE;
};

/// Whether a slot is `root` or hangs under it, however deep.
const State.is_within := fn(state: *State($E), slot: u32, root: u32) -> b8 {
    let mut at := slot;
    while at != NONE and at != root limit none {
        at = state.core.column(.parent)[at];
    }
    return at == root;
};

pub const ParentError := union {
    /// The parent is the child itself or hangs under it.
    cycle;
    /// The parent is leaving.
    dying;
    /// The child is `.driven`.
    driven;
};

/// Hangs an entity under another: it stays where it stands and moves along from here on. `.none` sets it free. While it
/// hangs its parent alone carries it: a move under way ends here, and its velocities do nothing.
pub const World.parent_set := fn(
    world: *mut World($E),
    child: handle.Handle(E),
    parent: ?handle.Handle(E),
) -> Result(void, ParentError) {
    world.handle_check(child);
    let state := &mut world.state;
    let parent_old := state.core.column(.parent)[child.slot];
    let .some(above) := parent else {
        if parent_old != NONE {
            state.unhang(child.slot);
        }
        return;
    };
    world.handle_check(above);
    if parent_old == above.slot {
        return;
    }
    let statuses := state.fields.column(.status);
    if .driven in statuses[child.slot] {
        return .error(.driven);
    }
    if .dying in statuses[above.slot] {
        return .error(.dying);
    }
    if state.is_within(above.slot, child.slot) {
        return .error(.cycle);
    }
    if parent_old != NONE {
        state.unhang(child.slot);
    }
    state.move_remove(child.slot);
    state.hang(child.slot, above.slot);
    state.local_capture(child.slot);
};

pub const World.parent := fn(world: *World($E), child: handle.Handle(E)) -> ?handle.Handle(E) {
    world.handle_check(child);
    let parent := world.state.core.column(.parent)[child.slot];
    return if parent == NONE { .none } else { .some(world.state.handle_of(parent)) };
};

pub const Children := struct(E: type) {
    state: *State(E);
    at: u32;
};

pub const Children.Item := handle.Handle(E);

/// The entities right under one, the last hung first.
pub const World.children := fn(world: *World($E), parent: handle.Handle(E)) -> Children(E) {
    world.handle_check(parent);
    return .{ state = &world.state, at = world.state.core.column(.child_first)[parent.slot] };
};

pub const Children.next := fn(children: *mut Children($E)) -> ?handle.Handle(E) {
    if children.at == NONE {
        return .none;
    }
    let child := children.state.handle_of(children.at);
    children.at = children.state.core.column(.sibling_next)[children.at];
    return .some(child);
};

pub const Children.walk := fn(children: Children($E)) -> Children(E) {
    return children;
};

/// Its place in its parent's space, or in the world's where it hangs under nothing.
pub const World.local := fn(world: *World($E), child: handle.Handle(E)) -> math.Transform {
    world.handle_check(child);
    let core := &world.state.core;
    let is_free := core.column(.parent)[child.slot] == NONE;
    return if is_free { world.state.transform(child.slot) } else { core.column(.local)[child.slot] };
};

/// Moves a hanging entity within its parent's space, a turret on its tank. `at(.position)` would last until the next
/// `step` alone.
pub const World.local_set := fn(
    world: *mut World($E),
    child: handle.Handle(E),
    local: math.Transform,
) -> Result(void, PlaceError) {
    world.handle_check(child);
    let state := &world.state;
    let parent := state.core.column(.parent)[child.slot];
    let place := if parent == NONE { local } else { state.transform(parent) * local };
    if not is_placeable(local) {
        return .error(.not_placeable);
    }
    return world.place(child, place);
};

// WHERE THINGS ARE

pub const Box := struct {
    low: f32x3;
    high: f32x3;
};

const Region := union {
    ball: struct { centre: f32x3; radius: f32; };
    box: Box;
};

const Region.holds := fn(region: *Region, place: f32x3, axes: grid.Axes) -> b8 {
    return switch *region {
        case .ball(ball): {
            let mut offset := place - ball.centre;
            if axes is .two {
                offset.z = 0.0;
            }
            math.dot(offset, offset) <= ball.radius * ball.radius
        };
        case .box(box): {
            place.x >= box.low.x and place.x <= box.high.x and place.y >= box.low.y and place.y <= box.high.y
                and (axes is .two or (place.z >= box.low.z and place.z <= box.high.z))
        };
    };
};

/// The entities a question about places found, in no order but always the same one.
pub const Near := struct(E: type) {
    world: *mut World(E);
    candidates: grid.Candidates;
    region: Region;
    query: Query(E);
};

pub const Near.Item := Row(*mut World(E));

/// Entities whose position lies within `radius`; 0 or less finds nothing. The index holds the places at the first
/// question since the last `begin` or `step`, so an entity spawned after that question, or carried off further than its
/// cell, is found from the next `begin` or `step` on.
pub const World.near := fn(world: *mut World($E), centre: f32x3, radius: f32, query: Query(E) = .{}) -> Near(E) {
    let reach: f32x3 = if radius > 0.0 { .{ radius, radius, radius } } else { .{ f32.nan, f32.nan, f32.nan } };
    return world.question(.ball(.{ centre, radius }), .{ low = centre - reach, high = centre + reach }, query);
};

/// Entities whose position lies in the box, its sides included.
pub const World.in_box := fn(world: *mut World($E), box: Box, query: Query(E) = .{}) -> Near(E) {
    return world.question(.box(box), box, query);
};

const World.question := fn(world: *mut World($E), region: Region, box: Box, query: Query(E)) -> Near(E) {
    if not world.state.is_indexed {
        world.index_build();
    }
    if live.IS_MEASURING {
        world.counters.questions += 1;
    }
    return .{ world, candidates = world.state.index.candidates(box.low, box.high), region, query };
};

const World.index_build := fn(world: *mut World($E)) {
    let started := now_measured();
    let state := &mut world.state;
    let left_out_before := state.index.left_out;
    state.index.build(state.fields.column(.position), state.members);
    state.is_indexed = true;
    world.counters.index = now_measured() - started;
    if state.index.left_out > left_out_before {
        log.warn(
            "entities are too far out or at no place, so no question finds them",
            .{ world = world.name, entities = state.index.left_out, reach = state.index.reach() },
        );
    }
    context.live.set(world.object, NOT_INDEXED, u64.(state.index.left_out));
};

pub const Near.next := fn(near: *mut Near($E)) -> ?Row(*mut World(E)) {
    let world := near.world;
    while let .some(slot) := near.candidates.next() limit none {
        if live.IS_MEASURING {
            world.counters.candidates += 1;
        }
        let is_inside := world.is_live(slot) and near.region.holds(
            world.column(.position)[slot],
            world.state.index.axes,
        );
        if is_inside and world.matches(slot, &near.query) {
            if live.IS_MEASURING {
                world.counters.found += 1;
            }
            return .some(.{ world, slot });
        }
    }
    return .none;
};

pub const Near.walk := fn(near: Near($E)) -> Near(E) {
    return near;
};

/// The nearest within `radius`, the lowest slot of two as near.
pub const World.nearest := fn(
    world: *mut World($E),
    centre: f32x3,
    radius: f32,
    query: Query(E) = .{},
) -> ?handle.Handle(E) {
    let mut nearest: u32 = NONE;
    let mut distance_least := f32.infinity;
    for row in world.near(centre, radius, query) {
        let mut offset := *row.at(.position) - centre;
        if world.state.index.axes is .two {
            offset.z = 0.0;
        }
        let distance := math.dot(offset, offset);
        if distance < distance_least or (distance == distance_least and row.slot < nearest) {
            distance_least = distance;
            nearest = row.slot;
        }
    }
    return if nearest == NONE { .none } else { .some(world.state.handle_of(nearest)) };
};

pub const Ray := struct {
    origin: f32x3;
    /// Of any length but zero.
    direction: f32x3;
    length: f32 = f32.infinity;
};

pub const Hit := struct(E: type) {
    entity: handle.Handle(E);
    /// Along the ray, to where it passes the entity's position.
    distance: f32;
    point: f32x3;
};

/// The first entity along a ray, each taken as a ball of `radius` about its position: picking without bodies. The
/// bodies' own shapes are `physics`'. A ray has no box to index by, so every entity is asked.
@trace("world.cast")
pub const World.cast := fn(world: *World($E), ray: Ray, radius: f32, query: Query(E) = .{}) -> ?Hit(E) {
    let length := math.length(ray.direction);
    if not (length > 0.0) or not (radius > 0.0) {
        return .none;
    }
    let along := ray.direction / length;
    let mut nearest: ?Hit(E) = .none;
    let mut distance_least := ray.length;
    for row in world.query(query) {
        let offset := *row.at(.position) - ray.origin;
        let distance := math.dot(offset, along);
        let aside := offset - along * distance;
        if distance >= 0.0 and distance < distance_least and math.dot(aside, aside) <= radius * radius {
            distance_least = distance;
            nearest = .some(.{ entity = row.handle(), distance, point = ray.origin + along * distance });
        }
    }
    return nearest;
};

// THE WHOLE WORLD AS A VALUE

/// A digest of what a later tick depends on: two worlds of one digest go on alike under the same calls, from their next
/// `begin`. Of a `.lasting` entity only that it is there counts, since a `restore` leaves the rest of it alone, and of
/// what it carries all but the place, which follows from it. So a frame may move a camera with a lantern on it. A tick
/// that reads the lantern's place, takes it off, or hangs or places something under the camera or below what hangs
/// there, still makes the game depend on frames, and the digests then differ.
@trace("world.digest")
pub const World.digest := fn(world: *World($E)) -> u64 {
    return world.state.digest();
};

/// A copy of a world to go back to: rewind, a replay's checkpoints, the editor's play button.
pub const Snapshot := struct(E: type) {
    state: State(E);
    is_taken: b8 = false;
};

/// `capacity` is the world's.
pub const Snapshot.create := fn(
    memory: *mut arena.Arena,
    capacity: u32,
    site: meta.Location = meta.caller(),
) -> Result(Snapshot($E), arena.OutOfMemory) {
    // `take` brings the world's own cell and axes.
    return .value(.{ state = State(E).create(memory, capacity, 1.0, .three, site)! });
};

/// Copies each column up to the highest slot used. Allocates nothing.
@trace("world.snapshot")
pub const Snapshot.take := fn(snapshot: *mut Snapshot($E), world: *World(E)) {
    snapshot.state.copy_from(&world.state);
    snapshot.is_taken = true;
};

pub const Snapshot.tick := fn(snapshot: *Snapshot($E)) -> u64 {
    return snapshot.state.ticks;
};

pub const Snapshot.digest := fn(snapshot: *Snapshot($E)) -> u64 {
    return snapshot.state.digest();
};

/// What it holds, for a budget of how far back a rewind goes.
pub const Snapshot.bytes := fn(snapshot: *Snapshot($E)) -> u64 {
    let state := &snapshot.state;
    let index_bytes := if state.is_indexed { state.index.bytes() } else { 0 };
    return u64.(state.fields.count) * (column.row_bytes(E) + column.row_bytes(Core)) + index_bytes;
};

/// What a `.lasting` entity keeps beside its fields through a `restore`.
const Stayed := struct(E: type) {
    entity: handle.Handle(E);
    parent: ?handle.Handle(E);
    local: math.Transform;
    move: ?Moving;
    position_before: f32x3;
    rotation_before: math.Quaternion;
};

const State.stayed := fn(state: *State($E), slot: u32) -> Stayed(E) {
    let core := &state.core;
    let parent := core.column(.parent)[slot];
    let move := core.column(.move)[slot];
    return .{
        entity = state.handle_of(slot),
        parent = if parent == NONE { .none } else { .some(state.handle_of(parent)) },
        local = core.column(.local)[slot],
        move = if move == NONE { .none } else { .some(state.moves[move]) },
        position_before = core.column(.position_before)[slot],
        rotation_before = core.column(.rotation_before)[slot],
    };
};

/// Gives those that stayed their own notes again, over the snapshot's.
const State.stayed_put := fn(state: *mut State($E), stayed: Slice(*Stayed(E))) {
    let core := &mut state.core;
    // All leave the snapshot's parents before any goes under its own, so no circle is seen that is none in the end.
    for kept in stayed {
        let slot := kept.entity.slot;
        let parent := core.column(.parent)[slot];
        if parent != NONE and kept.parent != .some(state.handle_of(parent)) {
            state.unhang(slot);
        }
        core.column(.position_before)[slot] = kept.position_before;
        core.column(.rotation_before)[slot] = kept.rotation_before;
        state.move_remove(slot);
        if let .some(moving) := kept.move {
            state.move_put(moving);
        }
    }
    for kept in stayed {
        let slot := kept.entity.slot;
        let .some(parent) := kept.parent else {
            continue;
        };
        if core.column(.parent)[slot] == NONE {
            let is_there := state.contains(parent) and not (.dying in state.fields.column(.status)[parent.slot]);
            if not is_there or state.is_within(parent.slot, slot) {
                continue;
            }
            state.hang(slot, parent.slot);
        }
        core.column(.local)[slot] = kept.local;
    }
    // What they carry came back at the snapshot's place, and is drawn before the next `step`.
    for kept in stayed {
        state.below_place(kept.entity.slot);
        let mut below := state.below(kept.entity.slot);
        while let .some(slot) := below.next() limit none {
            if not state.is_lasting(slot) and state.is_carried(slot) {
                state.before_set(slot);
            }
        }
    }
    if stayed.count > 0 {
        state.is_indexed = false;
    }
};

/// Makes the world what it was when the snapshot was taken, but a `.lasting` entity that lives in both stays as it is
/// now: its fields, its move and its parent. It hangs under nothing where that parent is not in the snapshot, is
/// leaving there or hangs under it there. What it carries comes back and stands where it is now. Drop the handles given
/// out since: no `flush` names them, and a run that goes on gives the same ones out again, to other entities where it
/// goes another way.
@trace("world.restore")
pub const World.restore := fn(world: *mut World($E), snapshot: *Snapshot(E))
requires snapshot.state.fields.count <= world.capacity
{
    let state := &mut world.state;
    let source := &snapshot.state;
    let rows := math.min(state.fields.count, source.fields.count);
    let mut stayed_count: u32 = 0;
    // The rows before this one are the snapshot's already, taken a run for each column at a time.
    let mut taken: u32 = 0;
    for slot in 0 .. rows {
        let status := state.fields.column(.status)[slot];
        if .lasting in status and state.is_live(slot) and source.contains(state.handle_of(slot)) {
            state.fields.rows_copy_from(&source.fields, taken, slot);
            taken = slot + 1;
            // Whether it is leaving is the snapshot's to say, whose list of the dying comes with it.
            let is_dying := .dying in source.fields.column(.status)[slot];
            state.fields.column(.status)[slot] = if is_dying { status.with(.dying) } else { status.without(.dying) };
            world.stayed[stayed_count] = state.stayed(slot);
            stayed_count += 1;
        }
    }
    state.fields.rows_copy_from(&source.fields, taken, rows);
    state.fields.truncate(rows);
    state.fields.rows_append_from(&source.fields, rows);
    state.notes_copy_from(source);
    state.stayed_put(world.stayed[0 .. stayed_count]);
    context.live.set(world.object, ENTITIES, u64.(state.count));
    context.live.set(world.object, RETIRED, u64.(state.retired_count));
    context.live.set(world.object, MOVING, u64.(state.moves_count));
    context.live.set(world.object, SLOTS, u64.(state.fields.count));
    context.live.set(world.object, BYTES, world.bytes());
    context.live.set(world.object, NOT_INDEXED, if state.is_indexed { u64.(state.index.left_out) } else { 0 });
};

// A `rewind.Kept`, for a second world beside the one a history is made with.
pub const World.Copy := Snapshot(E);

pub const World.copy_create := fn(world: *World($E), memory: *mut arena.Arena) -> Result(Snapshot(E), error.Error) {
    return .value(Snapshot(E).create(memory, world.capacity)!);
};

/// Its memory goes with the arena.
pub const World.copy_destroy := fn(copy: *mut Snapshot($E)) {
    copy.is_taken = false;
};

pub const World.copy_take := fn(world: *mut World($E), copy: *mut Snapshot(E)) -> Result(void, error.Error) {
    copy.is_taken = false;
    if copy.state.fields.capacity != world.capacity {
        return .error(value.CopyError.other_capacity);
    }
    copy.take(world);
};

pub const World.copy_ready := fn(world: *mut World($E), copy: *Snapshot(E)) -> Result(void, error.Error) {
    if not copy.is_taken {
        return .error(value.CopyError.empty);
    }
    if copy.state.fields.capacity != world.capacity {
        return .error(value.CopyError.other_capacity);
    }
};

pub const World.copy_restore := fn(world: *mut World($E), copy: *Snapshot(E)) {
    world.restore(copy);
};

/// One thing two worlds do not share: an entity, something about one, or something about the whole.
pub const Difference := struct(E: type) {
    /// 0 for what is about the whole world: `ticks`, `dying` and `free`.
    slot: u32;
    what: union {
        only_left;
        only_right;
        /// Another entity stands in the slot.
        generation;
        field: meta.Field(E);
        parent;
        /// The sibling that comes after it.
        order;
        /// Its place under its parent.
        local;
        /// The move under way.
        move;
        /// How many ticks the world has lived.
        ticks;
        /// Who is leaving, or in which order.
        dying;
        /// Which slots come next.
        free;
    };
};

/// Fills `out`, first with what is about the whole world, then in slot order, and returns how many there are, which may
/// be more. The oracle's first answer to two digests that differ, and an editor's list of what a run changed. It goes
/// by what `digest` goes by, so it has nothing to say of two worlds of one digest.
pub const World.compare := fn(world: *World($E), other: *Snapshot(E), out: Slice(*mut Difference(E))) -> u64 {
    let left := &world.state;
    let right := &other.state;
    let mut count: u64 = 0;
    for whole in meta.values(Whole) {
        let mut hasher_left := hash.Hasher.create(0);
        let mut hasher_right := hash.Hasher.create(0);
        left.whole_digest(*whole, &mut hasher_left);
        right.whole_digest(*whole, &mut hasher_right);
        if hasher_left.finish() != hasher_right.finish() {
            let difference: Difference(E) = switch *whole {
                case .ticks: { .{ slot = 0, what = .ticks } };
                case .dying: { .{ slot = 0, what = .dying } };
                case .free: { .{ slot = 0, what = .free } };
            };
            difference_put(out, &mut count, difference);
        }
    }
    let has_lasting := left.has_lasting() and right.has_lasting();
    for slot in 0 .. math.max(left.fields.count, right.fields.count) {
        let is_left := left.is_live(slot);
        let is_right := right.is_live(slot);
        if not is_left and not is_right {
            continue;
        }
        if not is_right {
            difference_put(out, &mut count, .{ slot, what = .only_left });
        } else if not is_left {
            difference_put(out, &mut count, .{ slot, what = .only_right });
        } else {
            if left.handle_of(slot) != right.handle_of(slot) {
                difference_put(out, &mut count, .{ slot, what = .generation });
            }
            if not (left.is_lasting(slot) and right.is_lasting(slot)) {
                let is_carried := has_lasting and left.is_carried(slot) and right.is_carried(slot);
                left.entity_compare(right, slot, is_carried, out, &mut count);
            }
        }
    }
    return count;
};

const State.entity_compare := fn(
    left: *State($E),
    right: *State(E),
    slot: u32,
    is_carried: b8,
    out: Slice(*mut Difference(E)),
    count: *mut u64,
) {
    unroll for field in meta.fields(E) {
        let is_same := value.is_same(&left.fields.column(field)[slot], &right.fields.column(field)[slot]);
        if is_counted(E, field, is_carried) and not is_same {
            difference_put(out, count, .{ slot, what = .field(field) });
        }
    }
    for part in meta.values(Part) {
        let mut hasher_left := hash.Hasher.create(0);
        let mut hasher_right := hash.Hasher.create(0);
        left.part_digest(slot, *part, &mut hasher_left);
        right.part_digest(slot, *part, &mut hasher_right);
        if hasher_left.finish() != hasher_right.finish() {
            let difference: Difference(E) = switch *part {
                case .parent: { .{ slot, what = .parent } };
                case .order: { .{ slot, what = .order } };
                case .local: { .{ slot, what = .local } };
                case .move: { .{ slot, what = .move } };
            };
            difference_put(out, count, difference);
        }
    }
};

const difference_put := fn(out: Slice(*mut Difference($E)), count: *mut u64, difference: Difference(E)) {
    if *count < out.count {
        out[*count] = difference;
    }
    *count += 1;
};

// SCENES

pub const SCENE_VERSION: u32 = 1;

/// Past the age of any world, and far from where counting on would overflow.
const TICKS_MOST: u64 = 1 << 62;

/// The world as data, which `std/serde` writes as `.ns` or JSON: loaded, it goes on as the saved one would. Entities
/// are numbered from 0 in slot order, so one world gives one scene, to the byte. A handle among their fields holds the
/// number its entity carries, never a place in the list: one that a reader leaves out, since the program no longer has
/// its `kind`, takes only the handles to itself along. The free slots are not in it, so an entity spawned after a load
/// may come elsewhere in the order of a query.
pub const Scene := struct(E: type) {
    version: u32 = SCENE_VERSION;
    /// How many ticks the world had lived.
    ticks: u64 = 0;
    entities: Slice(*SceneEntity(E)) = .{};
    /// Of one parent's children, the last one hung comes last.
    hanging: Slice(*SceneHanging) = .{};
    moves: Slice(*SceneMove) = .{};
} requires is_scene(E) and ticks <= TICKS_MOST;

pub const SceneEntity := struct(E: type) {
    /// What handles, `hanging` and `moves` know it by. No two have the same.
    number: u32;
    entity: E;
    /// Where it stood when the tick began, unless it stood where it does now.
    before: ?SceneBefore = .none;
};

pub const SceneBefore := struct {
    position: f32x3;
    rotation: math.Quaternion;
};

/// Two entities by number, one under the other.
pub const SceneHanging := struct {
    child: u32;
    parent: u32;
    /// Its place in its parent's space. `.none` is taken from where both stand.
    local: ?math.Transform = .none;
};

pub const SceneMove := struct {
    /// Its number.
    entity: u32;
    from: f32x3;
    to: f32x3;
    elapsed: f32;
    seconds: f32;
    ease: tween.Ease;
};

/// What to do about a handle that would name nothing after a load.
const KEEP_INSTEAD: String = "keep a name or a number of the program's own and look the entity up by it after a load";

/// Tells a program so at the `Scene(E)` it wrote.
const is_scene := fn(E: type) -> b8 {
    let mut is_whole := true;
    unroll for field in meta.fields(E) {
        is_whole = is_whole and meta.require(
            not value.holds_handle_of_other(field.type, E),
            f"`{field.name}` holds a handle of another world, which no scene can save: {KEEP_INSTEAD}",
        );
    }
    return is_whole;
};

/// A handle to nothing, for a field that has no `.none`. No world has the slot.
const lost := fn(E: type) -> handle.Handle(E) {
    return .{ generation = u32.maximum, slot = u32.maximum };
};

const Numbering := struct(E: type) {
    state: *State(E);
    numbers: Slice(*mut u32);
};

const number_of := fn(numbering: *Numbering($E), old: handle.Handle(E)) -> ?handle.Handle(E) {
    if not numbering.state.contains(old) or numbering.numbers[old.slot] == NONE {
        return .none;
    }
    return .some(.{ generation = 1, slot = numbering.numbers[old.slot] });
};

/// The world as it stands, without what is leaving and with nothing marked `.driven`: whoever drives an entity takes it
/// up again after the load. Text stays where the entities have it.
@trace("world.scene")
pub const World.scene := fn(world: *World($E), memory: *mut arena.Arena) -> Result(Scene(E), arena.OutOfMemory) {
    let scratch := arena.scratch(memory);
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);

    let state := &world.state;
    let core := &state.core;
    let statuses := state.fields.column(.status);
    let numbers := scratch.push_uninitialized(u32, u64.(state.fields.count))!;
    let mut count: u32 = 0;
    for slot in 0 .. state.fields.count {
        let stays := state.is_live(slot) and not (.dying in statuses[slot]);
        numbers[slot] = if stays { count } else { NONE };
        count += if stays { 1 } else { 0 };
    }
    // Room for the ones that hang under one that stays, which is all the loop below names.
    let parents := core.column(.parent);
    let mut hanging_total: u64 = 0;
    for slot in 0 .. state.fields.count {
        if numbers[slot] != NONE and parents[slot] != NONE and numbers[parents[slot]] != NONE {
            hanging_total += 1;
        }
    }
    let numbering: Numbering(E) = .{ state, numbers };
    let entities := memory.push_uninitialized(SceneEntity(E), u64.(count))!;
    let hanging := memory.push_uninitialized(SceneHanging, hanging_total)!;
    let moves := memory.push_uninitialized(SceneMove, u64.(state.moves_count))!;
    let mut hanging_count: u64 = 0;
    for slot in 0 .. state.fields.count {
        if numbers[slot] == NONE {
            continue;
        }
        let mut entity := value.handles_replace(state.fields.read(slot), E, &numbering, number_of, lost(E));
        entity.status = entity.status.without(.driven);
        entities[numbers[slot]] = .{ number = numbers[slot], entity, before = state.before(slot) };

        let first := hanging_count;
        let mut child := core.column(.child_first)[slot];
        while child != NONE limit none {
            if numbers[child] != NONE {
                // The body of one that is driven has carried it off from its place under its parent.
                let local := if .driven in statuses[child] { .none } else { .some(core.column(.local)[child]) };
                hanging[hanging_count] = .{ child = numbers[child], parent = numbers[slot], local };
                hanging_count += 1;
            }
            child = core.column(.sibling_next)[child];
        }
        // The world's list has the last one hung first.
        slice.reverse(hanging[first .. hanging_count]);
    }
    let mut moves_count: u64 = 0;
    for at in 0 .. state.moves_count {
        let move := &state.moves[at];
        if numbers[move.slot] == NONE or .driven in statuses[move.slot] {
            continue;
        }
        moves[moves_count] = .{
            entity = numbers[move.slot],
            from = move.from,
            to = move.to,
            elapsed = move.elapsed,
            seconds = move.seconds,
            ease = move.ease,
        };
        moves_count += 1;
    }
    return .value(
        .{ ticks = state.ticks, entities, hanging = hanging[0 .. hanging_count], moves = moves[0 .. moves_count] },
    );
};

const State.before := fn(state: *State($E), slot: u32) -> ?SceneBefore {
    let place := state.transform(slot);
    let now: SceneBefore = .{ position = place.position, rotation = place.rotation };
    let before: SceneBefore = .{
        position = state.core.column(.position_before)[slot],
        rotation = state.core.column(.rotation_before)[slot],
    };
    return if value.is_same(&before, &now) { .none } else { .some(before) };
};

pub const SceneError := union {
    /// Written by a later version of this module than the one that reads.
    newer: u32;
    /// How many entities the scene has, more than the world's capacity.
    full: u64;
    out_of_memory: arena.OutOfMemory;
};

pub const SceneLoaded := struct(E: type) {
    entities: u32 = 0;
    /// Entities at no place.
    left_out: u32 = 0;
    /// Entities with a number that one before them has. They are there, and what names that number names none of them.
    numbers_shared: u32 = 0;
    /// Handles to an entity the scene does not have or that was left out, now `.none` or stale.
    handles_dropped: u32 = 0;
    /// Parents that are none, a second one of one entity, or one under the entity itself. The entity is free.
    parents_dropped: u32 = 0;
    /// Moves of no entity, of one that hangs or has another move, or through no place.
    moves_dropped: u32 = 0;
    /// What the world held before, as `clear` returns it.
    removed: Slice(*handle.Handle(E)) = .{};
};

/// How many of the handles, parents and moves a load drops are logged each with its number. All are counted.
const DROPPED_LOGGED_MOST: u32 = 16;

/// The entities of a scene under way into the world.
const Numbers := struct(E: type) {
    /// Where in the scene's list the entity of a number is, `NONE` for a number that two have.
    places: map.Map(u32, u32);
    /// By that place, `.none` for one left out.
    made: Slice(*mut ?handle.Handle(E));
    dropped: u32 = 0;
};

const Numbers.place := fn(numbers: *Numbers($E), number: u32) -> ?u32 {
    let place := numbers.places.get(number)?;
    return if place != NONE and numbers.made[place] is .some(_) { .some(place) } else { .none };
};

const Numbers.find := fn(numbers: *Numbers($E), number: u32) -> ?handle.Handle(E) {
    return numbers.made[numbers.place(number)?];
};

const Numbers.drop := fn(numbers: *mut Numbers($E), what: String, number: u32) {
    numbers.dropped += 1;
    if numbers.dropped <= DROPPED_LOGGED_MOST {
        log.warn("a scene names an entity it does not have", .{ what, number });
    }
};

const Loading := struct(E: type) {
    numbers: *mut Numbers(E);
    dropped: *mut u32;
};

const made_of := fn(loading: *Loading($E), old: handle.Handle(E)) -> ?handle.Handle(E) {
    // It named nothing when the scene was taken.
    if old == lost(E) {
        return .none;
    }
    let known := loading.numbers.find(old.slot);
    if known is .none {
        *loading.dropped += 1;
        loading.numbers.drop("a handle", old.slot);
    }
    return known;
};

/// Empties the world and fills it from a scene, everything drawn at its place at once. The world is untouched when the
/// scene cannot be taken. What a scene has wrong in one entity costs that entity or that handle, counted and logged.
/// The scene's text is not copied, so its memory outlives the entities.
@trace("world.scene_load")
pub const World.scene_load := fn(
    world: *mut World($E),
    scene: *Scene(E),
    site: meta.Location = meta.caller(),
) -> Result(SceneLoaded(E), SceneError) {
    if scene.version > SCENE_VERSION {
        return .error(.newer(scene.version));
    }
    let room := u64.(world.capacity - world.state.retired_count);
    if scene.entities.count > room {
        return .error(.full(scene.entities.count));
    }
    let scratch := context.temporary;
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    let mut numbers: Numbers(E) = .{
        places = map.Map(u32, u32).create(scratch),
        made = scratch.push_slice(?handle.Handle(E), scene.entities.count)!,
    };
    numbers.places.reserve(scene.entities.count)!;
    let mut numbers_shared: u32 = 0;
    for place in 0 .. convert.exact(u32, scene.entities.count) {
        let number := scene.entities[place].number;
        let is_shared := numbers.places.contains(number);
        numbers.places.put(number, if is_shared { NONE } else { place })!;
        numbers_shared += if is_shared { 1 } else { 0 };
    }
    let parents := scratch.push_uninitialized(u32, scene.entities.count)!;
    let seen := scratch.push_slice(u32, scene.entities.count)!;

    let mut loaded: SceneLoaded(E) = .{ removed = world.clear(site), numbers_shared };
    for place in 0 .. numbers.made.count {
        let saved := &scene.entities[place];
        let mut row := saved.entity;
        row.status = row.status.without(.driven);
        switch world.spawn(row, site) {
            case .value(entity): {
                numbers.made[place] = .some(entity);
                loaded.entities += 1;
                if let .some(before) := saved.before {
                    world.state.before_load(entity.slot, before);
                }
            };
            case .error(_): { loaded.left_out += 1; };
        }
    }
    world.state.ticks = scene.ticks;
    // Once all stand, so a handle or a parent may name an entity further on.
    let loading: Loading(E) = .{ numbers = &mut numbers, dropped = &mut loaded.handles_dropped };
    for place in 0 .. numbers.made.count {
        let .some(entity) := numbers.made[place] else {
            continue;
        };
        if value.holds_handle(E, E) {
            let row := world[entity];
            row.write(value.handles_replace(row.read(), E, &loading, made_of, lost(E)));
        }
    }
    loaded.parents_dropped = numbers.parents_find(scene.hanging, parents, seen);
    world.state.hanging_load(scene.hanging, &numbers, parents);
    loaded.moves_dropped = world.state.moves_load(scene.moves, &mut numbers);
    context.live.set(world.object, MOVING, u64.(world.state.moves_count));
    let dropped := loaded.left_out + loaded.numbers_shared + loaded.handles_dropped + loaded.parents_dropped
        + loaded.moves_dropped;
    if dropped > 0 {
        log.warn(
            "a scene was not whole",
            .{
                world = world.name,
                entities_left_out = loaded.left_out,
                numbers_shared = loaded.numbers_shared,
                handles_dropped = loaded.handles_dropped,
                parents_dropped = loaded.parents_dropped,
                moves_dropped = loaded.moves_dropped,
            },
        );
    }
    log.info("a scene was loaded", .{ world = world.name, entities = loaded.entities });
    return .value(loaded);
};

const State.before_load := fn(state: *mut State($E), slot: u32, before: SceneBefore) {
    if is_placeable(.{ position = before.position, rotation = before.rotation }) {
        state.core.column(.position_before)[slot] = before.position;
        state.core.column(.rotation_before)[slot] = before.rotation;
    }
};

/// Fills in the parent of each entity, both by their places in the scene's list, without any that would close a circle,
/// and returns how many were left out. One pass over the entities however deep they hang: `seen`, all 0, takes in which
/// walk up each was met.
const Numbers.parents_find := fn(
    numbers: *mut Numbers($E),
    hanging: Slice(*SceneHanging),
    parents: Slice(*mut u32),
    seen: Slice(*mut u32),
) -> u32 {
    for parent in parents {
        *parent = NONE;
    }
    let mut dropped: u32 = 0;
    for entry in hanging {
        let (.some(child), .some(parent)) := (numbers.place(entry.child), numbers.place(entry.parent)) else {
            numbers.drop(
                "a parent and its child",
                if numbers.place(entry.child) is .none {
                    entry.child
                } else {
                    entry.parent
                },
            );
            dropped += 1;
            continue;
        };
        if parents[child] == NONE {
            parents[child] = parent;
        } else {
            dropped += 1;
        }
    }
    for place in 0 .. convert.exact(u32, parents.count) {
        let walk := place + 1;
        let mut at := place;
        let mut last := NONE;
        while at != NONE and seen[at] == 0 limit none {
            seen[at] = walk;
            last = at;
            at = parents[at];
        }
        if last != NONE and at != NONE and seen[at] == walk {
            parents[last] = NONE;
            dropped += 1;
        }
    }
    return dropped;
};

/// In the scene's order, so each parent's list comes out as it was.
const State.hanging_load := fn(
    state: *mut State($E),
    hanging: Slice(*SceneHanging),
    numbers: *Numbers(E),
    parents: Slice(*u32),
) {
    for entry in hanging {
        let (.some(place), .some(place_parent)) := (numbers.place(entry.child), numbers.place(entry.parent)) else {
            continue;
        };
        let (.some(child), .some(parent)) := (numbers.made[place], numbers.made[place_parent]) else {
            continue;
        };
        let has_parent := state.core.column(.parent)[child.slot] != NONE;
        if has_parent or parents[place] != place_parent {
            continue;
        }
        state.hang(child.slot, parent.slot);
        if let .some(local) := entry.local and is_placeable(local) {
            state.core.column(.local)[child.slot] = local;
        } else {
            state.local_capture(child.slot);
        }
    }
};

/// Returns how many it left out.
const State.moves_load := fn(state: *mut State($E), moves: Slice(*SceneMove), numbers: *mut Numbers(E)) -> u32 {
    let mut dropped: u32 = 0;
    for move in moves {
        let is_sound := math.is_finite(move.from) and math.is_finite(move.to) and math.is_finite(move.elapsed)
            and move.elapsed >= 0.0 and math.is_finite(move.seconds) and move.seconds > 0.0;
        let .some(entity) := numbers.find(move.entity) else {
            numbers.drop("a move", move.entity);
            dropped += 1;
            continue;
        };
        if is_sound and state.is_free_to_move(entity.slot) {
            state.move_put(
                .{
                    slot = entity.slot,
                    from = move.from,
                    to = move.to,
                    elapsed = move.elapsed,
                    seconds = move.seconds,
                    ease = move.ease,
                },
            );
        } else {
            dropped += 1;
        }
    }
    return dropped;
};

const State.is_free_to_move := fn(state: *State($E), slot: u32) -> b8 {
    return state.core.column(.parent)[slot] == NONE and state.core.column(.move)[slot] == NONE;
};

// LOOKING AT IT

pub const Statistics := struct {
    entities: u32;
    slots_used: u32;
    capacity: u32;
    retired_slots: u32;
    spawned: u64;
    despawned: u64;
    refused: u64;
    moving: u32;
    /// Of all columns up to `slots_used`, and of one entity over all of them.
    bytes: u64;
    entity_bytes: u64;
    /// What the last index holds, and the entities too far out or at no finite place, which no question finds.
    indexed: u32;
    not_indexed: u32;
    /// Of the last tick, and the questions since `create`. All 0 in a build that does not measure.
    begin: time.Duration;
    step: time.Duration;
    index: time.Duration;
    questions: u64;
    candidates: u64;
    found: u64;
};

pub const World.statistics := fn(world: *World($E)) -> Statistics {
    let state := &world.state;
    let counters := &world.counters;
    return .{
        entities = state.count,
        slots_used = state.fields.count,
        capacity = world.capacity,
        retired_slots = state.retired_count,
        spawned = counters.spawned,
        despawned = counters.despawned,
        refused = counters.refused,
        moving = state.moves_count,
        bytes = world.bytes(),
        entity_bytes = column.row_bytes(E) + column.row_bytes(Core),
        indexed = world.state.index.count,
        not_indexed = world.state.index.left_out,
        begin = counters.begin,
        step = counters.step,
        index = counters.index,
        questions = counters.questions,
        candidates = counters.candidates,
        found = counters.found,
    };
};

const World.bytes := fn(world: *World($E)) -> u64 {
    return u64.(world.state.fields.count) * (column.row_bytes(E) + column.row_bytes(Core));
};

pub const ColumnUse := struct {
    name: String;
    type_name: String;
    entity_bytes: u64;
    /// Up to the highest slot used.
    bytes: u64;
};

/// What each field costs, a line for each, the program's first and then the world's own.
pub const World.columns := fn(
    world: *World($E),
    memory: *mut arena.Arena,
) -> Result(Slice(*ColumnUse), arena.OutOfMemory) {
    let mut uses := list.DynamicArray(ColumnUse).create(memory);
    let rows := u64.(world.state.fields.count);
    uses.reserve(meta.fields(E).count + meta.fields(Core).count)!;
    unroll for field in meta.fields(E) {
        _ = uses.push(column_use(field.name, field.type, rows))!;
    }
    unroll for field in meta.fields(Core) {
        _ = uses.push(column_use(field.name, field.type, rows))!;
    }
    return .value(uses.items);
};

const column_use := fn(name: String, F: type, rows: u64) -> ColumnUse {
    let entity_bytes := meta.size_of(F);
    return .{ name, type_name = meta.type_info(F).name, entity_bytes, bytes = rows * entity_bytes };
};

/// Whether counts, free slots and the tree agree. For an `#invariant` of the program, and slow enough for nothing else.
pub const World.verify := fn(world: *World($E)) -> Result(void, union { broken: list.Broken; }) {
    let state := &world.state;
    let core := &state.core;
    if core.count != state.fields.count or state.fields.count > world.capacity {
        return broken("the world's notes are not one a slot", core.count);
    }
    let mut live_count: u32 = 0;
    let mut dying_count: u32 = 0;
    for slot in 0 .. state.fields.count {
        if not state.is_live(slot) {
            continue;
        }
        live_count += 1;
        dying_count += if .dying in state.fields.column(.status)[slot] { 1 } else { 0 };
        if core.column(.generation)[slot] == GENERATION_RETIRED {
            return broken("an entity stands in a retired slot", slot);
        }
        let move := core.column(.move)[slot];
        if move != NONE and (move >= state.moves_count or state.moves[move].slot != slot) {
            return broken("an entity's move is another's", slot);
        }
        // Up to a root, in no more steps than there are slots: a longer way goes round.
        let mut above := core.column(.parent)[slot];
        let mut steps: u32 = 0;
        while above != NONE limit none {
            if not state.is_live(above) {
                return broken("an entity hangs under one that is gone", slot);
            }
            if steps == state.fields.count {
                return broken("an entity hangs under itself", slot);
            }
            steps += 1;
            above = core.column(.parent)[above];
        }
        let mut child := core.column(.child_first)[slot];
        let mut before := NONE;
        while child != NONE limit none {
            if core.column(.parent)[child] != slot {
                return broken("a child hangs under another entity than the one that lists it", child);
            }
            if core.column(.sibling_before)[child] != before {
                return broken("a child names another before it than the list does", child);
            }
            before = child;
            child = core.column(.sibling_next)[child];
        }
    }
    if live_count != state.count or dying_count != state.dying_count {
        return broken("the world counts other than the entities in it", live_count);
    }
    let mut free_count: u32 = 0;
    let mut free := state.free_slot;
    while free != NONE and free_count <= state.fields.count limit none {
        if free >= state.fields.count or state.is_live(free) {
            return broken("the list of free slots names one that is not", free);
        }
        free_count += 1;
        free = core.column(.free_next)[free];
    }
    if free_count + live_count + state.retired_count != state.fields.count {
        return broken("a slot is neither used, free nor retired", free_count);
    }
};

const broken := fn(rule: String, slot: u32) -> Result(void, union { broken: list.Broken; }) {
    return .error(.broken(.{ rule, position = u64.(slot) }));
};

/// `monsters: 3 of 16384 entities, 5 slots, 1 moving` and a line for each of the first entities.
pub const World.format := fn(world: *World($E), out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    let state := &world.state;
    out.write(f"{world.name}: {state.count} of {world.capacity} entities, ")!;
    out.write(f"{state.fields.count} slots, {state.moves_count} moving")!;
    let mut printed: u64 = 0;
    for row in world.query(.{ without_status = .{} }) {
        if printed == list.PRINTED_MAX {
            return out.write(f"\n... {u64.(state.count) - printed} more");
        }
        out.write(f"\n{row}")!;
        printed += 1;
    }
};
