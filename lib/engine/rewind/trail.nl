//! The last ticks of a few entities, whole, every field included that no network carries: a cooldown, a step's phase.
//! A client keeps the ones it steers, and when the host says it guessed wrong it puts them back and runs its commands
//! again from there.
scope trail;

const arena := scope "std/arena";
const handle := scope "std/handle";
const log := scope "std/log";
const math := scope "std/math";
const world := scope "engine/world";

/// Entities one trail follows. A player steers one, with what it drives or carries a few.
pub const ENTITIES_MAX: u64 = 8;

const Entry := struct(E: type) {
    entity: handle.Handle(E);
    row: E;
};

/// The entries of a step stand in `Trail.entries`, in the room of the step's own number.
const Step := struct {
    tick: u64 = 0;
    count: u64 = 0;
};

pub const Trail := struct(E: type) {
    steps: Slice(*mut Step);
    /// `entities` for each step, whether it keeps so many or fewer.
    entries: Slice(*mut Entry(E));
    entities: u64;
    newest: u64 = 0;
    count: u64 = 0;
};

/// `entities` is how many the trail follows at most, up to `ENTITIES_MAX`, and what a step costs follows it.
pub const Trail.create := fn(
    memory: *mut arena.Arena,
    ticks: u32,
    entities: u64 = ENTITIES_MAX,
) -> Result(Trail($E), arena.OutOfMemory)
requires ticks > 0 and entities > 0 and entities <= ENTITIES_MAX
{
    let steps := memory.push_slice(Step, ticks)!;
    let entries := memory.push_uninitialized(Entry(E), u64.(ticks) * entities)!;
    return .{ steps, entries, entities };
};

pub const Trail.clear := fn(trail: *mut Trail($E)) {
    trail.count = 0;
};

/// Keeps the entities as they are after `tick`. Of more than the trail follows the first ones are kept.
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
    let place := tick % trail.steps.count;
    let step := &mut trail.steps[place];
    step.tick = tick;
    step.count = 0;
    for entity in entities {
        let .some(row) := kept.find(*entity) else {
            continue;
        };
        if step.count == trail.entities {
            log.debug("a trail follows no more entities", .{ most = trail.entities });
            break;
        }
        trail.entries[place * trail.entities + step.count] = .{ entity = *entity, row = row.read() };
        step.count += 1;
    }
    trail.newest = tick;
    trail.count = math.min(trail.count + 1, trail.steps.count);
};

/// What was kept after `tick`, `.none` where it is forgotten.
const Trail.entries_at := fn(trail: *Trail($E), tick: u64) -> ?Slice(*Entry(E)) {
    if tick > trail.newest or trail.newest - tick >= trail.count {
        return .none;
    }
    let place := tick % trail.steps.count;
    return .some(trail.entries[place * trail.entities .. place * trail.entities + trail.steps[place].count]);
};

/// An entity as it was after `tick`.
pub const Trail.row := fn(trail: *Trail($E), tick: u64, entity: handle.Handle(E)) -> ?*E {
    let .some(entries) := trail.entries_at(tick) else {
        return .none;
    };
    for entry in entries {
        if entry.entity == entity {
            return .some(&entry.row);
        }
    }
    return .none;
};

/// Puts every entity kept at `tick` back as it was, but the ones that are gone since. `false` when that tick is
/// forgotten, and then nothing changes. The ticks after it are to be captured again.
pub const Trail.restore := fn(trail: *mut Trail($E), kept: *mut world.World(E), tick: u64) -> b8 {
    let .some(entries) := trail.entries_at(tick) else {
        return false;
    };
    for entry in entries {
        if let .some(row) := kept.find(entry.entity) {
            row.write(entry.row);
        }
    }
    trail.count -= trail.newest - tick;
    trail.newest = tick;
    return true;
};
