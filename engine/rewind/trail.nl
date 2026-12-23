//! The last ticks of a few entities, whole, every field included that no network carries: a cooldown, a step's phase.
//! A client keeps the ones it steers, and when the host says it guessed wrong it puts them back and runs its commands
//! again from there.
scope trail;

const arena := scope "std/arena";
const handle := scope "std/handle";
const list := scope "std/list";
const log := scope "std/log";
const math := scope "std/math";
const world := scope "engine/world";

/// Entities one trail follows. A player steers one, with what it drives or carries a few.
pub const ENTITIES_MAX: u64 = 8;

const Entry := struct(E: type) {
    entity: handle.Handle(E);
    row: E;
};

const Step := struct(E: type) {
    tick: u64 = 0;
    entries: list.Fixed(Entry(E), ENTITIES_MAX) = .{};
};

pub const Trail := struct(E: type) {
    steps: Slice(*mut Step(E));
    newest: u64 = 0;
    count: u64 = 0;
};

pub const Trail.create := fn(memory: *mut arena.Arena, ticks: u32) -> Result(Trail($E), arena.OutOfMemory)
requires ticks > 0
{
    return .{ steps = memory.push_slice(Step(E), ticks)! };
};

pub const Trail.clear := fn(trail: *mut Trail($E)) {
    trail.count = 0;
};

/// Keeps the entities as they are after `tick`. Of more than `ENTITIES_MAX` the first ones are kept.
pub const Trail.capture := fn(
    trail: *mut Trail($E),
    kept: *world.World(E),
    tick: u64,
    entities: Slice(*handle.Handle(E)),
) {
    // Asked this way round, since the highest tick there is has none after it.
    if trail.count > 0 and (tick == 0 or tick - 1 != trail.newest) {
        trail.count = 0;
    }
    let step := &mut trail.steps[tick % trail.steps.count];
    step.tick = tick;
    step.entries.clear();
    for entity in entities {
        if let .some(row) := kept.find(*entity) and step.entries.push(
            .{ entity = *entity, row = row.read() },
        ) is .error(_) {
            log.debug("a trail follows no more entities", .{ most = ENTITIES_MAX });
            break;
        }
    }
    trail.newest = tick;
    trail.count = math.min(trail.count + 1, trail.steps.count);
};

const Trail.step_at := fn(trail: *Trail($E), tick: u64) -> ?*Step(E) {
    if tick > trail.newest or trail.newest - tick >= trail.count {
        return .none;
    }
    return .some(&trail.steps[tick % trail.steps.count]);
};

/// An entity as it was after `tick`.
pub const Trail.row := fn(trail: *Trail($E), tick: u64, entity: handle.Handle(E)) -> ?*E {
    let .some(step) := trail.step_at(tick) else {
        return .none;
    };
    for entry in step.entries.view() {
        if entry.entity == entity {
            return .some(&entry.row);
        }
    }
    return .none;
};

/// Puts every entity kept at `tick` back as it was, but the ones that are gone since. `false` when that tick is
/// forgotten, and then nothing changes. The ticks after it are to be captured again.
pub const Trail.restore := fn(trail: *mut Trail($E), kept: *mut world.World(E), tick: u64) -> b8 {
    let .some(step) := trail.step_at(tick) else {
        return false;
    };
    for entry in step.entries.view() {
        if let .some(row) := kept.find(entry.entity) {
            row.write(entry.row);
        }
    }
    trail.count -= trail.newest - tick;
    trail.newest = tick;
    return true;
};
