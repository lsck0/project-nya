//! Prefabs and levels as data. A prefab is an entry of a catalog of entities; a level is a list of which one stands
//! where and what differs about it.
//!
//! ```nya
//! const Monsters := struct { goblin: Monster; ogre: Monster; };
//! const MONSTERS := serde.nc_parse(Monsters, file.embed("monsters.nc"), meta.arena())!;
//! const CAVE := serde.nc_parse(world.Level(Monsters), file.embed("cave.nc"), meta.arena())!;
//!
//! let mut prefabs := world.Prefabs(Monsters).create(&MONSTERS);
//! let ogre := prefabs.spawn(&mut monsters, .{ prefab = .ogre, position = den, overrides = &.{ .{ .health(90) } } })!;
//! let made := prefabs.level_load(&mut monsters, &CAVE);
//! // after `hot.safe_point`: an edited file reaches the entities that stand
//! _ = prefabs.refresh(&mut monsters);
//! ```
scope prefab;

const arena := scope "std/arena";
const catalog := scope "engine/world/catalog";
const handle := scope "std/handle";
const hash := scope "std/hash";
const iter := scope "std/iter";
const list := scope "std/list";
const log := scope "std/log";
const meta := scope "std/meta";
const storage := scope "std/memory";
const value := scope "engine/world/value";
const world := scope "engine/world";

/// The entity's own note of what it was made from, 0 for none. A field `prefab: world.PrefabMark = .{}`, so it is
/// saved, rewound and replicated with the rest.
pub const PrefabMark := struct {
    name_hash: u32 = 0;
};

/// One field of an entity with a value: `.health(90)`.
pub const Override := fn(E: type) -> type {
    return meta.union_make(meta.fields(E));
};

pub const Spawn := struct(P: type) {
    prefab: meta.Field(P);
    position: f32x3 = .{ 0.0, 0.0, 0.0 };
    /// What differs from the prefab. Of two for one field the later holds.
    overrides: Slice(*Override(catalog.EntryOf(P))) = .{};
};

pub const Level := struct(P: type) {
    spawns: Slice(*Spawn(P)) = .{};
};

pub const Prefabs := struct(P: type) {
    watch: catalog.Watch(P);
} requires is_prefab(catalog.EntryOf(P));

const is_prefab := fn(E: type) -> b8 {
    return meta.require(
        meta.fields_named(E, "prefab", PrefabMark).count == 1,
        "an entity made from a prefab has a field `prefab: world.PrefabMark = .{}`",
    );
};

pub const Prefabs.create := fn(entries: *$P) -> Prefabs(P) {
    return .{ watch = catalog.Watch(P).create(entries) };
};

/// The entity a spawn stands for, before it is in a world.
pub const Prefabs.entity := fn(prefabs: *Prefabs($P), spawn: *Spawn(P)) -> catalog.EntryOf(P) {
    const E := catalog.EntryOf(P);
    let mut entity := *catalog.entry(prefabs.watch.entries, spawn.prefab);
    for override in spawn.overrides {
        unroll for (field, variant) in meta.fields(E) |> iter.zip(meta.variants(Override(E))) {
            if let .some(changed) := meta.variant_get(override, variant) {
                meta.field_set(&mut entity, field, *changed);
            }
        }
    }
    entity.position = spawn.position;
    entity.prefab = .{ name_hash = catalog.name_hash(spawn.prefab) };
    return entity;
};

pub const Prefabs.spawn := fn(
    prefabs: *Prefabs($P),
    entities: *mut world.World(catalog.EntryOf(P)),
    spawn: Spawn(P),
    site: meta.Location = meta.caller(),
) -> Result(handle.Handle(catalog.EntryOf(P)), world.SpawnError) {
    return entities.spawn(prefabs.entity(&spawn), site);
};

/// Carries what an edited file changed onto the entities made from it, and returns how many places it wrote. A field
/// the game has changed since keeps the game's value, one flag at a time, and so does every position. Nothing changes
/// in a program that is not hot, nor by a file that does not read: the constant is then what it was.
pub const Prefabs.refresh := fn(prefabs: *mut Prefabs($P), entities: *mut world.World(catalog.EntryOf(P))) -> u32 {
    let mut written: u32 = 0;
    while let .some(edit) := prefabs.watch.next() limit none {
        let mark: PrefabMark = .{ name_hash = catalog.name_hash(edit.name) };
        let written_before := written;
        for row in entities.query() {
            if row.at(.prefab).name_hash != mark.name_hash {
                continue;
            }
            let mut entity := row.read();
            let position := entity.position;
            let count := value.edit_carry(&mut entity, &edit.before, &edit.after);
            if count == 0 {
                continue;
            }
            entity.position = position;
            entity.prefab = mark;
            row.write(entity);
            // What hangs under it follows a new turn or scale. One a body drives is the body's to place.
            _ = entities.place(row.handle(), row.transform());
            written += count;
        }
        log.info("a prefab was edited", .{ prefab = edit.name, places_written = written - written_before });
    }
    return written;
};

pub const LevelLoaded := struct {
    spawned: u32 = 0;
    /// The world was full or the place is none. The world has logged each.
    refused: u32 = 0;
};

/// Spawns all of a level, each marked `.authored`. To change levels, `level_unload` and `flush` first.
@trace("world.level_load")
pub const Prefabs.level_load := fn(
    prefabs: *Prefabs($P),
    entities: *mut world.World(catalog.EntryOf(P)),
    level: *Level(P),
    site: meta.Location = meta.caller(),
) -> LevelLoaded {
    let mut loaded: LevelLoaded = .{};
    for spawn in level.spawns {
        let mut entity := prefabs.entity(spawn);
        entity.status = entity.status.with(.authored);
        if entities.spawn(entity, site) is .value(_) {
            loaded.spawned += 1;
        } else {
            loaded.refused += 1;
        }
    }
    log.info("a level was loaded", .{ spawned = loaded.spawned, refused = loaded.refused });
    return loaded;
};

/// Despawns every entity a level or an editor made, and what hangs under them.
pub const level_unload := fn(entities: *mut world.World($E), site: meta.Location = meta.caller()) {
    for row in entities.query(.{ status = .{ .authored } }) {
        entities.despawn(row.handle(), site);
    }
};

/// Changes when the level does, so a program that is hot knows to load an edited one again.
pub const Level.digest := fn(level: *Level($P)) -> u64 {
    let mut hasher := hash.Hasher.create(level.spawns.count);
    for spawn in level.spawns {
        hasher.write_word(u64.(catalog.name_hash(spawn.prefab)));
        value.digest(&mut hasher, &spawn.position);
        hasher.write_word(spawn.overrides.count);
        for override in spawn.overrides {
            value.digest(&mut hasher, override);
        }
    }
    return hasher.finish();
};

/// The `.authored` entities as a level, which `serde.ns_write` puts into its file: each as its prefab and what differs
/// from it. An entity's speed and the handles it holds, into any world, are the moment's and stay out, and so does an
/// entity made from no prefab, which is logged.
pub const Prefabs.level_of := fn(
    prefabs: *Prefabs($P),
    entities: *world.World(catalog.EntryOf(P)),
    memory: *mut arena.Arena,
) -> Result(Level(P), arena.OutOfMemory) {
    const E := catalog.EntryOf(P);
    // None of an entity's fields is differing twice, and the status once besides: so many at the most.
    const OVERRIDES_MOST := meta.fields(E).count + 1;
    let mut spawns := list.DynamicArray(Spawn(P)).create(memory);
    spawns.reserve(u64.(entities.count(.{ status = .{ .authored } })))!;
    let mut left_out: u32 = 0;
    for row in entities.query(.{ status = .{ .authored } }) {
        let entity := row.read();
        let .some(name) := catalog.name_of(P, entity.prefab.name_hash) else {
            left_out += 1;
            continue;
        };
        let prototype := catalog.entry(prefabs.watch.entries, name);
        let mut found: list.Fixed(Override(E), OVERRIDES_MOST) = .{};
        // A status is part of the difference, but for what the level sets itself. Whether a body drives it stays as the
        // prefab says, since a level brings no body.
        let made_status := prototype.status;
        let body_status := made_status & .{ .driven };
        let status := entity.status.without(.authored).without(.driven) | body_status;
        if status != made_status {
            _ = found.push(.{ .status(status) });
        }
        unroll for (field, variant) in meta.fields(E) |> iter.zip(meta.variants(Override(E))) {
            const HOLDS_HANDLE := value.holds_handle(field.type, E) or value.holds_handle_of_other(field.type, E);
            const IS_KEPT := not (is_own(field.name) or HOLDS_HANDLE);
            let now := meta.field_get(entity, field);
            // The status was weighed above, against the prefab's own.
            let made := if field.name == "status" { now } else { meta.field_get(*prototype, field) };
            if IS_KEPT and not value.is_same(&now, &made) {
                _ = found.push(meta.variant_make(Override(E), variant, now));
            }
        }
        // Exactly as many as differ, in one run.
        let overrides := memory.push_uninitialized(Override(E), found.view().count)!;
        storage.copy(overrides, found.view());
        _ = spawns.push(.{ prefab = name, position = entity.position, overrides })!;
    }
    if left_out > 0 {
        log.warn("entities made from no prefab are not in the level", .{ entities = left_out });
    }
    return .value(.{ spawns = spawns.items });
};

/// Fields that stand elsewhere in a spawn, or change by themselves from tick to tick.
const is_own := fn(name: String) -> b8 {
    return name == "position" or name == "prefab" or name == "velocity" or name == "angular_velocity";
};
