//! Checkpoints: which one was reached last, what a respawn does with everything in the world, and when it is time to
//! save again. The program says it with rules over its world's own queries.
//!
//! ```nya
//! const RULES: Slice(*checkpoint.Rule(Monster)) = .{
//!     .{ query = .{ kind = .some(.player) }, policy = .move_here },
//!     .{ query = .{ kind = .some(.arrow) }, policy = .remove },
//!     .{ query = .{ kind = .some(.goblin) }, policy = .reset },
//! };
//! let back := starts.respawn(&mut monsters, &reached, RULES, context.temporary)!;
//! ```
scope checkpoint;

const arena := scope "std/arena";
const .{ convert, handle, hash, list, live, log, math, meta, slice, time } := scope "std";
const error := scope "std/error";
const values := scope "engine/world/value";
const world := scope "engine/world";

/// What a respawn does with an entity. One that was recorded is judged by its record and not by what it is now: it is
/// `.reset`, whatever it has become, unless its rule is `.move_here`. What hangs under one that goes, removed or reset,
/// goes with it, unless its own rule is `.move_here` or it hangs under such a one. What is `.lasting` is let go by
/// itself, with all under it, as `World.despawn` does.
pub const Policy := enum {
    /// Stays as it is, what no rule names does too.
    stay;
    /// Made again as it was recorded, in place of the one there. One that was never recorded stays.
    reset;
    remove;
    /// Comes to the checkpoint, off whatever carried it, and stands still.
    move_here;
};

pub const Rule := struct(E: type) {
    query: world.Query(E);
    policy: Policy;
};

/// The first rule that matches.
pub const policy_of := fn(place: *world.World($E), slot: u32, rules: Slice(*Rule(E))) -> Policy {
    for rule in rules {
        if place.matches(slot, &rule.query) {
            return rule.policy;
        }
    }
    return .stay;
};

/// The last checkpoint, a plain value that a save holds. `Id` is the program's enum of them, or a `String`.
pub const Reached := struct(Id: type) {
    last: ?struct { id: Id; position: f32x3; } = .none;
    /// How many were new when they were reached.
    count: u32 = 0;
} requires Id: Equatable;

/// Whether the place is one, for a checkpoint read from a save.
pub const Reached.verify := fn(reached: *Reached($Id)) -> Result(void, union { not_a_place; }) {
    if let .some(last) := reached.last and not math.is_finite(last.position) {
        return .error(.not_a_place);
    }
};

/// Says whether it is a new one. Standing on a flag for a hundred ticks reaches it once.
pub const Reached.reach := fn(reached: *mut Reached($Id), id: Id, position: f32x3) -> b8
requires math.is_finite(position)
{
    if reached.is_at(id) {
        return false;
    }
    reached.last = .some(.{ id, position });
    reached.count = math.add_saturate(reached.count, 1);
    return true;
};

pub const Reached.is_at := fn(reached: *Reached($Id), id: Id) -> b8 {
    return if let .some(last) := reached.last { last.id == id } else { false };
};

const REACHED_COUNT: u64 = 0;
/// What `context.live` shows of it, see `show`.
pub const Reached.KIND: live.Kind = .{
    name = "checkpoints reached",
    numbers = .{ .{ name = "reached" } },
    states = .{ "none yet", "reached" },
};

/// Writes the count into `object` for `context.live`. Whoever holds the state opens the object with `Reached.KIND` and
/// keeps it beside the state, never inside it, calls this on its own thread after the last change of a frame and after
/// a load, and closes the object where the state ends.
pub const Reached.show := fn(reached: *Reached($Id), object: live.Object) {
    context.live.set(object, REACHED_COUNT, reached.count);
    context.live.state_set(object, if reached.last is .some(_) { 1 } else { 0 });
};

const Record := struct(E: type) {
    entity: handle.Handle(E);
    start: E;
};

/// How entities were when their level began, for those a respawn puts back. They are known by their handles, so once a
/// scene is loaded or the world is cleared, `record_all` or `clear` comes before the next respawn, which refuses with
/// `.recorded_before_a_load` until then: every entity recorded before would look like one that was killed, and be made
/// again beside the one that was loaded.
///
/// It goes back in time with the world, so a program puts it into the struct that `engine/rewind` keeps. One that puts
/// the world back alone calls `record_all` or `clear` too: `World.generation` goes back with the world and may come to
/// a number it had before, so the records can then pass for those of a content they were not taken from.
pub const Starts := struct(E: type) {
    /// By slot and generation, so one is found without a look at all of them.
    records: list.DynamicArray(Record(E));
    /// The `World.generation` they were recorded in.
    generation: u32 = 0;
    /// Counts up with every change of the records, and never goes back, so a copy that holds this number holds these
    /// records.
    revision: u64 = 0;
};

pub const Starts.create := fn(memory: *mut arena.Arena, site: meta.Location = meta.caller()) -> Starts($E) {
    return .{ records = list.DynamicArray(Record(E)).create(memory, site) };
};

const is_before := fn(left: handle.Handle($E), right: handle.Handle(E)) -> b8 {
    return left.slot < right.slot or (left.slot == right.slot and left.generation < right.generation);
};

/// Where the entity's record is, or as the error where it would stand.
const Starts.position_of := fn(starts: *Starts($E), entity: handle.Handle(E)) -> Result(u64, u64) {
    return records_position_of(starts.records.items, entity);
};

/// `position_of` among records that stand in order.
const records_position_of := fn(records: Slice(*Record($E)), entity: handle.Handle(E)) -> Result(u64, u64) {
    let position := slice.partition_point(records, fn[entity](record) is_before(record.entity, entity));
    if position < records.count and records[position].entity == entity {
        return .value(position);
    }
    return .error(position);
};

/// Whether the records are of the world as it was before it was cleared or loaded.
const Starts.are_outdated := fn(starts: *Starts($E), place: *world.World(E)) -> b8 {
    return starts.records.items.count > 0 and starts.generation != place.generation();
};

/// Records an entity as it is now, in place of what was recorded of it before. From here on a respawn makes it again,
/// at its place in the world and under no other. Many at once are `record_many`.
pub const Starts.record := fn(
    starts: *mut Starts($E),
    place: *world.World(E),
    entity: handle.Handle(E),
) -> Result(void, union { gone; recorded_before_a_load; out_of_memory; }) {
    if starts.are_outdated(place) {
        return .error(.recorded_before_a_load);
    }
    let start := place.find(entity).or_error(.gone)!.read();
    switch starts.position_of(entity) {
        case .value(position): { starts.records[position].start = start; };
        case .error(position): { starts.records.insert(position, .{ entity, start })!; };
    }
    starts.generation = place.generation();
    starts.revision += 1;
};

/// `record` for each of `entities`, with one room made and one sort instead of a shift of the records behind each: the
/// new ones go on behind the others and the whole is put in order once. Every one of them has to be in the world, or
/// nothing is recorded.
pub const Starts.record_many := fn(
    starts: *mut Starts($E),
    place: *world.World(E),
    entities: Slice(*handle.Handle(E)),
) -> Result(void, union { gone; recorded_before_a_load; out_of_memory; }) {
    if starts.are_outdated(place) {
        return .error(.recorded_before_a_load);
    }
    for entity in entities {
        _ = place.find(*entity).or_error(.gone)!;
    }
    starts.records.reserve(starts.records.items.count + entities.count)!;
    let ordered_count := starts.records.items.count;
    for entity in entities {
        let start := place.find(*entity).or_error(.gone)!.read();
        switch records_position_of(starts.records.items[0 .. ordered_count], *entity) {
            case .value(position): { starts.records[position].start = start; };
            case .error(_): { _ = starts.records.push(.{ entity = *entity, start })!; };
        }
    }
    starts.generation = place.generation();
    starts.revision += 1;
    if starts.records.items.count > ordered_count {
        starts.records_order();
    }
};

/// Puts the records in order and leaves one of those that stand for the same entity.
const Starts.records_order := fn(starts: *mut Starts($E)) {
    let records := starts.records.items;
    slice.sort_by(records, fn(left, right) is_before(left.entity, right.entity));
    let mut kept: u64 = 0;
    for position in 0 .. records.count {
        if kept > 0 and records[kept - 1].entity == records[position].entity {
            continue;
        }
        records[kept] = records[position];
        kept += 1;
    }
    starts.records.truncate(kept);
};

/// Records every entity the rules reset, once a level stands or a scene is loaded, in place of all that was recorded
/// before, and says how many. Without the memory for it the old records stay.
@trace("checkpoint.record_all")
pub const Starts.record_all := fn(
    starts: *mut Starts($E),
    place: *world.World(E),
    rules: Slice(*Rule(E)),
) -> Result(u64, arena.OutOfMemory) {
    let mut count: u64 = 0;
    for row in place.query(.{}) {
        count += if policy_of(place, row.slot, rules) == .reset { 1 } else { 0 };
    }
    starts.records.reserve(count)!;
    starts.records.clear();
    starts.generation = place.generation();
    starts.revision += 1;
    // In the order of the slots, which is the one records stand in.
    for row in place.query(.{}) {
        if policy_of(place, row.slot, rules) == .reset {
            _ = starts.records.push(.{ entity = row.handle(), start = row.read() })!;
        }
    }
    return .value(count);
};

/// Forgets an entity, which then stays gone.
pub const Starts.forget := fn(starts: *mut Starts($E), entity: handle.Handle(E)) {
    if let .value(position) := starts.position_of(entity) {
        _ = starts.records.remove(position);
        starts.revision += 1;
    }
};

pub const Starts.clear := fn(starts: *mut Starts($E)) {
    starts.records.clear();
    starts.revision += 1;
};

const CopyError := union {
    /// It was never taken, or taking it failed.
    nothing_kept;
};

/// The records of one moment.
pub const Copy := struct(E: type) {
    records: list.DynamicArray(Record(E));
    generation: u32 = 0;
    /// The `Starts.revision` it was taken at.
    revision: u64 = 0;
    is_whole: b8 = false;
};

pub const Starts.Copy := Copy(E);

/// Room for as many records as there are now. A copy of more makes room when it is taken.
pub const Starts.copy_create := fn(starts: *Starts($E), memory: *mut arena.Arena) -> Result(Copy(E), error.Error) {
    let mut records := list.DynamicArray(Record(E)).create(memory);
    records.reserve(starts.records.items.count)!;
    return .value(.{ records });
};

/// Its records go with their arena.
pub const Starts.copy_destroy := fn(copy: *mut Copy($E)) {
    copy.is_whole = false;
};

pub const Starts.copy_take := fn(starts: *mut Starts($E), copy: *mut Copy(E)) -> Result(void, error.Error) {
    // The records change at a level load and at a checkpoint, and not while a game plays, so a copy that holds this
    // revision already is this moment.
    if copy.is_whole and copy.revision == starts.revision {
        return .value;
    }
    copy.is_whole = false;
    copy.records.clear();
    copy.records.append(starts.records.items)!;
    copy.generation = starts.generation;
    copy.revision = starts.revision;
    copy.is_whole = true;
};

pub const Starts.copy_ready := fn(starts: *mut Starts($E), copy: *Copy(E)) -> Result(void, error.Error) {
    if not copy.is_whole {
        return .error(error.create(CopyError.nothing_kept, "the copy holds no moment of the starts"));
    }
    starts.records.reserve(copy.records.items.count)!;
};

pub const Starts.copy_restore := fn(starts: *mut Starts($E), copy: *Copy(E)) {
    starts.records.clear();
    if starts.records.append(copy.records.items) is .error(_) {
        meta.trap(.unreachable, "`copy_ready` made room for every record");
    }
    starts.generation = copy.generation;
    // A number of its own, since the records are those of the copy and no revision of this `starts` stands for them.
    starts.revision += 1;
};

/// Without the generation, as `World.digest` is: whoever joined by loading a scene has another one.
pub const Starts.digest := fn(starts: *Starts($E)) -> u64 {
    let mut hasher := hash.Hasher.create(0);
    hasher.write_word(starts.records.items.count);
    for record in starts.records {
        values.digest(&mut hasher, record);
    }
    return hasher.finish();
};

const RECORDED: u64 = 0;
/// What `context.live` shows of it, see `show`.
pub const Starts.KIND: live.Kind = .{ name = "checkpoint starts", numbers = .{ .{ name = "entities recorded" } } };

/// Writes the count into `object` for `context.live`. Whoever holds the starts opens the object with `Starts.KIND` and
/// keeps it beside the starts, never inside them, calls this on its own thread after the last change of a frame and
/// after a load, and closes the object where the starts end.
pub const Starts.show := fn(starts: *Starts($E), object: live.Object) {
    context.live.set(object, RECORDED, starts.records.items.count);
};

pub const Respawn := struct(E: type) {
    stayed: u32 = 0;
    /// Those a rule removed and those that went with what they hung under.
    removed: u32 = 0;
    moved: u32 = 0;
    /// The handles that are stale now, for the modules that keep something for them, as `World.flush` returns them.
    /// Those that were leaving before the respawn are among them.
    gone: Slice(*handle.Handle(E)) = .{};
    /// The new entities, each in the place of one that was recorded.
    reset: Slice(*handle.Handle(E)) = .{};
    /// Those of `reset` that had a body when they were recorded and wait for the program to give them one.
    without_body: Slice(*handle.Handle(E)) = .{};
    /// Those that belong at the checkpoint but have a body, which only `engine/physics` moves.
    driven: Slice(*handle.Handle(E)) = .{};
    /// The world had no room for them. They stay recorded and come with the next respawn.
    left_out: u32 = 0;
};

/// Puts the world back to the last checkpoint. A handle from one recorded entity to another, a door's to its button, is
/// carried over to the new ones. It flushes the world, so between two ticks is its time, and what the
/// program does with the handles of a `flush` it does with those in `gone`.
@trace("checkpoint.respawn")
pub const Starts.respawn := fn(
    starts: *mut Starts($E),
    place: *mut world.World(E),
    reached: *Reached($Id),
    rules: Slice(*Rule(E)),
    memory: *mut arena.Arena,
) -> Result(Respawn(E), union { nothing_reached; recorded_before_a_load; out_of_memory; }) {
    let last := reached.last.or_error(.nothing_reached)!;
    if starts.are_outdated(place) {
        return .error(.recorded_before_a_load);
    }
    let records := starts.records.items;
    // All the memory first, so that running out leaves the world as it was.
    let policies := memory.push_slice(Policy, u64.(place.capacity))!;
    let is_made_again := memory.push_slice(b8, records.count)!;
    let made := memory.push_slice(?handle.Handle(E), records.count)!;
    let gone := memory.push_uninitialized(handle.Handle(E), place.count(.{ without_status = .{} }))!;
    let mut driven := list.DynamicArray(handle.Handle(E)).create(memory);
    let mut reset := list.DynamicArray(handle.Handle(E)).create(memory);
    let mut without_body := list.DynamicArray(handle.Handle(E)).create(memory);
    driven.reserve(place.count(.{}))!;
    reset.reserve(records.count)!;
    without_body.reserve(records.count)!;

    // Then every policy, before the first entity goes: what hangs under one that goes is leaving too from then on, and
    // no rule matches it any more.
    for row in place.query(.{}) {
        let policy := policy_of(place, row.slot, rules);
        let is_recorded := starts.position_of(row.handle()) is .value(_);
        policies[row.slot] = if policy == .move_here {
            .move_here
        } else if is_recorded {
            .reset
        } else if policy == .reset {
            .stay
        } else {
            policy
        };
    }
    for position in 0 .. records.count {
        // One that is gone or was leaving already was recorded to come back.
        is_made_again[position] = if let .some(row) := place.find(records[position].entity) {
            .dying in *row.at(.status) or policies[row.slot] == .reset
        } else {
            true
        };
    }

    let mut back: Respawn(E) = .{};
    // Counted before the next loop sets anything free, so the order of the slots changes nothing.
    for row in place.query(.{}) {
        let policy := policies[row.slot];
        if policy == .remove or (policy == .stay and goes_along(place, row.handle(), policies)) {
            back.removed += 1;
        } else if policy == .stay {
            back.stayed += 1;
        }
    }
    for row in place.query(.{}) {
        let entity := row.handle();
        switch policies[row.slot] {
            case .remove, .reset, .stay: {};
            case .move_here: {
                // Off whatever carried it, which may come to the checkpoint too and would take it on from there.
                _ = place.parent_set(entity, .none);
                place.move_stop(entity);
                let mut transform := row.transform();
                transform.position = last.position;
                switch place.place(entity, transform, .jump) {
                    case .value(_): {
                        velocities_clear(row);
                        back.moved += 1;
                    };
                    case .error(.driven): { _ = driven.push(entity)!; };
                    case .error(failure): {
                        log.warn("an entity could not come to the checkpoint and stays", .{ failure, transform });
                        back.stayed += 1;
                    };
                }
            };
        }
    }
    for row in place.query(.{}) {
        let policy := policies[row.slot];
        if policy == .remove or policy == .reset {
            place.despawn(row.handle());
        }
    }
    // Their slots are free from here on, so a full world has room for the new ones.
    let flushed := place.flush();
    for position in 0 .. flushed.count {
        gone[position] = flushed[position];
    }

    for position in 0 .. records.count {
        if not is_made_again[position] {
            continue;
        }
        let mut start := records[position].start;
        let had_body := .driven in start.status;
        // Its body went with the old one, and whoever makes it another takes it over anew, as after `scene_load`.
        start.status = start.status.without(.driven);
        switch place.spawn(start) {
            case .value(entity): {
                made[position] = .some(entity);
                _ = reset.push(entity)!;
                if had_body {
                    _ = without_body.push(entity)!;
                }
            };
            case .error(failure): {
                log.warn("a respawn could not bring an entity back", .{ failure });
                back.left_out += 1;
            };
        }
    }
    // Once all stand, so a handle may name one further on. The records keep the handles in step, for the next respawn.
    if values.holds_handle(E, E) {
        let renewal: Renewal(E) = .{ starts, made };
        for position in 0 .. records.count {
            let start := records[position].start;
            records[position].start = values.handles_replace(start, E, &renewal, renewed, start_lost(E));
            if let .some(entity) := made[position] {
                let row := place[entity];
                row.write(values.handles_replace(row.read(), E, &renewal, renewed, start_lost(E)));
            }
        }
    }
    for position in 0 .. records.count {
        if let .some(entity) := made[position] {
            records[position].entity = entity;
        }
    }
    slice.sort_by(records, fn(left, right) is_before(left.entity, right.entity));
    starts.revision += 1;
    back.gone = gone[0 .. flushed.count];
    back.driven = driven.items;
    back.reset = reset.items;
    back.without_body = without_body.items;
    if back.without_body.count > 0 {
        log.debug("entities came back without their bodies", .{ count = back.without_body.count });
    }
    return .value(back);
};

const Renewal := struct(E: type) {
    /// Still by the old handles.
    starts: *Starts(E);
    /// By the place of the record.
    made: Slice(*?handle.Handle(E));
};

/// The new handle of an entity that was made again. Every other handle stays what it is, one that is stale too.
const renewed := fn(renewal: *Renewal($E), old: handle.Handle(E)) -> ?handle.Handle(E) {
    return switch renewal.starts.position_of(old) {
        case .value(position): { .some(renewal.made[position].or(old)) };
        case .error(_): { .some(old) };
    };
};

/// What `handles_replace` asks for a handle without an answer, which `renewed` never leaves.
const start_lost := fn(E: type) -> handle.Handle(E) {
    return .{ generation = u32.maximum, slot = u32.maximum };
};

/// Whether it goes with something it hangs under, looked for up to one that stays with all under it: one that comes to
/// the checkpoint, or a `.lasting` one.
const goes_along := fn(place: *world.World($E), entity: handle.Handle(E), policies: Slice(*Policy)) -> b8 {
    let mut at := entity;
    while let .some(parent) := place.parent(at) limit iterations u32.maximum {
        if .lasting in *place[at].at(.status) {
            return false;
        }
        switch policies[parent.slot] {
            case .remove, .reset: { return true; };
            case .move_here: { return false; };
            case .stay: {};
        }
        at = parent;
    }
    return false;
};

/// Whatever of the two the entities have.
const velocities_clear := fn(row: world.Row(*mut world.World($E))) {
    let mut entity := row.read();
    unroll for field in meta.fields(E) {
        if field.name == "velocity" or field.name == "angular_velocity" {
            meta.field_set(&mut entity, field, meta.zero(field.type));
        }
    }
    row.write(entity);
};

/// Keeps saves apart. The program writes one when it is due and says so once it is on disk, so a save that failed is
/// tried again at the next checkpoint.
pub const Autosave := struct {
    interval: time.Duration = time.minutes(1);
    last: ?time.Instant = .none;
};

pub const Autosave.is_due := fn(autosave: *Autosave, now: time.Instant) -> b8 {
    let .some(last) := autosave.last else {
        return true;
    };
    // A clock that went back is a new run's, and saving is the safe side.
    return now < last or now - last >= autosave.interval;
};

pub const Autosave.written := fn(autosave: *mut Autosave, now: time.Instant) {
    autosave.last = .some(now);
};

const SINCE_SAVED: u64 = 0;
/// What `context.live` shows of it, see `show`.
pub const AUTOSAVE: live.Kind = .{
    name = "autosave",
    numbers = .{ .{ name = "since the last save", unit = .nanoseconds, bound = .overwrites } },
    states = .{ "never saved", "waiting", "due" },
};

/// Writes the time into `object` for `context.live`. Whoever holds the autosave opens the object with `AUTOSAVE` and
/// keeps it beside the autosave, never inside it, calls this on its own thread after the last change of a frame and
/// after a load, and closes the object where the autosave ends.
pub const Autosave.show := fn(autosave: *Autosave, now: time.Instant, object: live.Object) {
    context.live.capacity_set(object, SINCE_SAVED, convert.saturate(u64, autosave.interval.count));
    let since := if let .some(last) := autosave.last { now - last } else { time.Duration.{} };
    context.live.set(object, SINCE_SAVED, convert.saturate(u64, since.count));
    context.live.state_set(object, if autosave.last is .none { 0 } else if autosave.is_due(now) { 2 } else { 1 });
};
