//! `Handle(T)`, the form of a reference that may outlive its target, and the `Pool(T)` that hands it out: reading
//! through a handle whose value was freed traps, where a pointer would read whatever came after.
//!
//! A pool stands in `context.live` from its first value, or from `create`, until `destroy`. In the builds that measure,
//! R-259, each slot also remembers who inserted its value and who last freed one from it, so a stale handle's trap
//! names both beside the place that used it.
scope handle;

const arena := scope "std/arena";
const convert := scope "std/convert";
const error := scope "std/error";
const hash := scope "std/hash";
const io := scope "std/io";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const text := scope "std/text";

const SLOT_NONE: u32 = u32.maximum;

/// No handle has it, since the first generation is at least 1.
const GENERATION_RETIRED: u32 = 0;

const VALUES: u64 = 0;
const SLOTS: u64 = 1;
const RETIRED: u64 = 2;
const STALE: u64 = 3;
const HELD: u64 = 4;
/// Only in the builds that measure, so it comes last and the others cut it off.
const INSERTED: u64 = 5;

const POOL_NUMBERS: live.Number[6] = .{
    .{ name = "values", measured_only = true },
    .{ name = "slots" },
    .{ name = "retired slots" },
    .{ name = "stale handles met" },
    .{ name = "freed slots under a walk" },
    .{ name = "inserted" },
};
const POOL_NUMBERS_COUNT: u64 = if live.IS_MEASURING { 6 } else { 5 };
const POOL: live.Kind = .{ name = "pool", numbers = POOL_NUMBERS[0 .. POOL_NUMBERS_COUNT] };

@niche(0)
pub const Handle := struct(T: type) {
    generation: u32;
    slot: u32;
};

/// `slot 4 of generation 2`
pub const Handle.format := fn(handle: *Handle($T), out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(f"slot {handle.slot} of generation {handle.generation}")!;
};

/// Values in slots that are freed and reused. A pointer into the pool lives until the next insertion or its value's
/// free; keep the handle.
pub const Pool := struct(T: type) {
    slots: list.DynamicArray(Slot(T)) = .{};
    count: u64 = 0;
    first_generation: u32 = 1;
    /// The head of the list the free slots form.
    free_slot: u32 = SLOT_NONE;
    /// Freed slots a walk still stands on. They join the free ones once it has moved on.
    held_count: u64 = 0;
    generation_highest: u32 = 0;
    /// The last generation there is was given out before `destroy`, so no new slot can have one that is unused.
    is_spent: b8 = false;
    /// Whether `context.live` is to show the pool.
    is_listed: b8 = true;
    /// Set until the pool is used again. A second `destroy` before that is a double release, R-318.
    is_destroyed: b8 = false;
    /// The pool's entry in `context.live`.
    listed: live.Listed = .{};
    retired_count: u64 = 0;
    /// One past the highest slot that holds a value, or more where values were freed since: a walk reads no slot from
    /// here on, so a pool that peaked and drained does not walk its peak. `walk` lowers it.
    live_end: u64 = 0;
    /// How many walks stand on a value, the sum of the slots' `walks`, so that no copy or digest looks at every slot.
    walks_count: u64 = 0;
} requires first_generation > 0;

pub const PoolOptions := struct {
    memory: ?*mut arena.Arena = .none;
    /// Where every slot's counter starts, so a test reaches a slot's retirement in a few calls.
    first_generation: u32 = 1;
    /// What `context.live` and every message call the pool.
    name: String = "";
    /// False for one of many copies of another pool, as a history keeps them. It stands in no list, so nothing reports
    /// what is left in it or a second `destroy`. Its memory is counted as any other.
    is_listed: b8 = true;
};

/// Who inserted the value of a slot, and who freed the last one that stood there.
const Sites := struct {
    inserted: ?meta.Location = .none;
    freed: ?meta.Location = .none;
};

/// `generation` is that of the value held, or once freed of the next one.
const Slot := struct(T: type) {
    value: T;
    generation: u32;
    live: b8;
    free_next: u32;
    /// How many walks stand here.
    walks: u32 = 0;
    sites: list.Measured(Sites) = .{};
};

/// One slot as it was when it was read.
pub const SlotState := struct {
    /// The generation of the value held, or once freed of the next one.
    generation: u32;
    use: SlotUse;
    /// `.none` in a build that does not measure, and where nothing was freed yet.
    inserted: ?meta.Location;
    freed: ?meta.Location;
};

pub const SlotUse := enum {
    live;
    /// Freed, and not reused before the walk that stands on it has moved on.
    held;
    free;
    /// Its counter ran out, so it is never used again.
    retired;
};

pub const Pool.create := fn(options: PoolOptions, site: meta.Location = meta.caller()) -> Pool($T) {
    let mut pool: Pool(T) = .{ first_generation = options.first_generation, is_listed = options.is_listed };
    pool.slots.allocator = options.memory;
    list.growth_create(&mut pool.slots.measured, site);
    if pool.is_listed {
        pool.listed = .open(&POOL, options.name, site);
    }
    return pool;
};

pub const Pool.create := fn(memory: *mut arena.Arena, site: meta.Location = meta.caller()) -> Pool($T) {
    return Pool(T).create(.{ memory = .some(memory) }, site);
};

/// Takes the pool off `context.live`. A value still in it is one nobody freed, and a walk still in it one nobody ended:
/// the builds that measure log each with the place that inserted the value. The slots go with their arena. Used again,
/// the pool gives its slots generations above every one it gave out, so a handle from before never reaches a value from
/// after. That holds for this pool only: one that `create` puts in its place starts over. Nor does it hold for a handle
/// given out before `copy_from` went back to an earlier copy. `context.live` lists a pool used again without the name
/// `create` gave it.
#resource.Release
pub const Pool.destroy := fn(pool: *mut Pool($T), site: meta.Location = meta.caller()) {
    if live.IS_MEASURING and pool.is_listed {
        for position in 0 .. pool.slots.items.count {
            let state := pool.slot_read(position);
            if state.use is .live {
                log.warn(
                    "a pool was destroyed with a value in it",
                    .{ slot = position, inserted = site_text(state.inserted) },
                );
            }
            if pool.slots.items[position].walks > 0 {
                log.warn(
                    "a pool was destroyed with a walk in it that never ended",
                    .{ slot = position, inserted = site_text(state.inserted) },
                );
            }
        }
    }
    pool.listed.close(site);
    let is_spent := pool.is_spent or pool.generation_highest == u32.maximum;
    let unused := if is_spent { u32.maximum } else { pool.generation_highest + 1 };
    let emptied: Pool(T) = .{
        slots = .{ allocator = pool.slots.allocator },
        first_generation = math.max(pool.first_generation, unused),
        generation_highest = pool.generation_highest,
        is_spent,
        is_listed = pool.is_listed,
        is_destroyed = true,
        listed = pool.listed,
    };
    *pool = emptied;
};

/// Fails with `.out_of_memory` also in a pool that `destroy` left without an unused generation, and in a full one whose
/// only free slots have a walk on them.
pub const Pool.insert := fn(
    pool: *mut Pool($T),
    value: T,
    site: meta.Location = meta.caller(),
) -> Result(Handle(T), arena.OutOfMemory) {
    if pool.free_slot == SLOT_NONE {
        pool.slot_add(value, site)!;
    }
    let slot := pool.free_slot;
    let entry := &mut pool.slots.items[slot];
    pool.free_slot = entry.free_next;
    entry.value = value;
    entry.live = true;
    pool.count += 1;
    pool.live_end = math.max(pool.live_end, u64.(slot) + 1);
    pool.generation_highest = math.max(pool.generation_highest, entry.generation);
    inserted_at(&mut entry.sites, site);
    pool.values_list();
    if live.IS_MEASURING {
        pool.listed.add(INSERTED);
    }
    return .value(.{ generation = entry.generation, slot });
};

/// Makes room for `capacity` values in all. Up to there an insertion allocates nothing, unless a slot was retired since
/// or is freed and still has a walk on it.
pub const Pool.reserve := fn(
    pool: *mut Pool($T),
    capacity: u64,
    site: meta.Location = meta.caller(),
) -> Result(void, arena.OutOfMemory) {
    if capacity > SLOT_NONE - pool.retired_count {
        return .error(.out_of_memory);
    }
    pool.slots_reserve(capacity + pool.retired_count, site)!;
};

/// Makes `target` answer as `source` does: each handle reaches the same value in both or is stale in both, and the next
/// insertions into either give the same handles, so a simulation that goes on from the copy repeats. Values are copied
/// as they stand, and what a pointer in one reaches is shared; the value of a free slot is dead and is not copied, so a
/// pool that peaked and drained copies its slots' state and no value. Allocates only where `target` has room for fewer
/// slots; where that fails, `target` is as it was.
///
/// What `target` held is gone without a warning, and its generations are those of `source` from here on. So after going
/// back to an earlier copy, a handle given out since may reach another value: whoever goes back drops those handles.
///
/// Traps with kind `assert` while a walk stands on a value of either. `arena.Snapshot` is for everything in an arena.
pub const Pool.copy_from := fn(
    target: *mut Pool($T),
    source: *Pool(T),
    site: meta.Location = meta.caller(),
) -> Result(void, arena.OutOfMemory) {
    if target.has_walks() or source.has_walks() {
        meta.trap(.assert, "a pool was copied while a walk stood on a value of it");
    }
    // Read before `clear`, so that copying a pool from itself changes nothing.
    let slots := source.slots.items;
    target.slots_reserve(slots.count, site)!;
    target.slots.clear();
    let room := target.slots.extend_uninitialized(slots.count, site)!;
    for position in 0 .. slots.count {
        slot_copy(&mut room[position], &slots[position]);
    }
    target.count = source.count;
    target.first_generation = source.first_generation;
    target.free_slot = source.free_slot;
    target.generation_highest = source.generation_highest;
    target.is_spent = source.is_spent;
    target.retired_count = source.retired_count;
    target.live_end = source.live_end;
    target.values_list();
    target.listed.set(RETIRED, target.retired_count);
};

/// Writes `source` into `target`, its value only where it is live: a free slot's value is dead.
const slot_copy := fn(target: *mut Slot($T), source: *Slot(T)) {
    if source.live {
        *target = *source;
        return;
    }
    target.generation = source.generation;
    target.live = false;
    target.free_next = source.free_next;
    target.walks = source.walks;
    target.sites = source.sites;
};

/// Writes all that the handles of later insertions depend on, and no value: two pools that write the same give the same
/// handles from here on. For the state hash of a simulation, whose program hashes the values itself.
///
/// Traps with kind `assert` while a walk stands on a value: when its slot is free again depends on the walk.
pub const Pool.slots_digest := fn(pool: *Pool($T), hasher: *mut hash.Hasher) {
    if pool.has_walks() {
        meta.trap(.assert, "a pool was digested while a walk stood on a value of it");
    }
    hasher.write_word(pool.slots.items.count);
    hasher.write_word(pool.first_generation);
    hasher.write_word(pool.generation_highest);
    hasher.write_word(if pool.is_spent { 1 } else { 0 });
    for slot in pool.slots.items {
        let use: u64 = if slot.live { 1 } else { 0 };
        hasher.write_word((use << 32) | slot.generation);
    }
    let mut free := pool.free_slot;
    while free != SLOT_NONE limit none {
        hasher.write_word(free);
        free = pool.slots.items[free].free_next;
    }
};

/// Frees the slot. Under a walk that stands on it the value stays readable through the walk's pointer, and the slot is
/// not reused before the walk moves on. Traps with kind `handle` when it was freed before.
pub const Pool.free := fn(pool: *mut Pool($T), handle: Handle(T), site: meta.Location = meta.caller()) {
    pool.handle_check(handle);
    let freed := &mut pool.slots.items[handle.slot];
    freed_at(&mut freed.sites, site);
    freed.live = false;
    pool.count -= 1;
    pool.values_list();
    if freed.generation == u32.maximum {
        // For good, instead of letting the counter wrap to a handle once given out.
        freed.generation = GENERATION_RETIRED;
        pool.retired_count += 1;
        pool.listed.set(RETIRED, pool.retired_count);
        return;
    }
    freed.generation += 1;
    if freed.walks == 0 {
        pool.slot_reuse(handle.slot);
        return;
    }
    pool.held_count += 1;
    pool.listed.set(HELD, pool.held_count);
};

/// Whether `handle` still reaches its value, for a holder that expects it may not.
pub const Pool.contains := fn(pool: *Pool($T), handle: Handle(T)) -> b8 {
    if u64.(handle.slot) >= pool.slots.items.count {
        return false;
    }
    let slot := &pool.slots.items[handle.slot];
    return slot.live and slot.generation == handle.generation;
};

/// Traps with kind `handle` when the value was freed.
pub const Pool.get := fn(pool: *Pool($T), handle: Handle(T)) -> *T {
    pool.handle_check(handle);
    return &pool.slots.items[handle.slot].value;
};

pub const Pool.get := fn(pool: *mut Pool($T), handle: Handle(T)) -> *mut T {
    pool.handle_check(handle);
    return &mut pool.slots.items[handle.slot].value;
};

pub const Pool.(_[_]) := fn(pool: *Pool($T), handle: Handle(T)) -> *T {
    return pool.get(handle);
};

pub const Pool.(_[_]) := fn(pool: *mut Pool($T), handle: Handle(T)) -> *mut T {
    return pool.get(handle);
};

/// The slot at `position`, below `slots.items.count`, whether or not a value stands in it.
pub const Pool.slot_read := fn(pool: *Pool($T), position: u64) -> SlotState {
    let slot := &pool.slots.items[position];
    let sites := sites_read(&slot.sites);
    let use: SlotUse = if slot.live {
        .live
    } else if slot.generation == GENERATION_RETIRED {
        .retired
    } else if slot.walks > 0 {
        .held
    } else {
        .free
    };
    return .{ generation = slot.generation, use, inserted = sites.inserted, freed = sites.freed };
};

/// Who made the pool, the most slots it had and its last growths, in the builds that measure.
pub const Pool.growth := fn(pool: *Pool($T)) -> ?list.Growth {
    return pool.slots.growth();
};

/// Whether every slot is live, retired, held or in the list of free ones, once.
pub const Pool.verify := fn(pool: *Pool($T)) -> Result(void, union { broken: list.Broken; }) {
    pool.slots.verify()!;
    let mut live_count: u64 = 0;
    let mut retired_count: u64 = 0;
    let mut held_count: u64 = 0;
    for position in 0 .. pool.slots.items.count {
        let state := pool.slot_read(position);
        if state.generation < pool.first_generation and not (state.use is .retired) {
            return .error(.broken(.{ rule = "a slot's generation is below the first", position }));
        }
        switch state.use {
            case .live: {
                if position >= pool.live_end {
                    return .error(.broken(.{ rule = "a pool's live end is below a value", position }));
                }
                live_count += 1;
            };
            case .held: { held_count += 1; };
            case .retired: { retired_count += 1; };
            case .free: {};
        }
    }
    if live_count != pool.count or retired_count != pool.retired_count {
        return .error(.broken(.{ rule = "a pool counts other than the slots in use", position = live_count }));
    }
    if held_count != pool.held_count {
        return .error(
            .broken(.{ rule = "a pool counts other than the freed slots under a walk", position = held_count }),
        );
    }
    let free_count := pool.slots.items.count - live_count - retired_count - held_count;
    let mut listed_count: u64 = 0;
    let mut slot := pool.free_slot;
    while slot != SLOT_NONE and listed_count <= free_count limit none {
        if u64.(slot) >= pool.slots.items.count or not (pool.slot_read(u64.(slot)).use is .free) {
            return .error(.broken(.{ rule = "the list of free slots names one that is not", position = u64.(slot) }));
        }
        listed_count += 1;
        slot = pool.slots.items[slot].free_next;
    }
    if listed_count != free_count {
        return .error(.broken(.{ rule = "the list of free slots is not all of them", position = listed_count }));
    }
};

/// `2 values in 16 slots: .{ slot 0 of generation 1 = 5, slot 7 of generation 3 = 9 }`
pub const Pool.format := fn(pool: *Pool($T), out: *mut io.Writer, _: text.Options) -> Result(void, error.Error)
requires T: Formattable
{
    out.write(f"{pool.count} values in {pool.slots.items.count} slots: ")!;
    let mut printed: u64 = 0;
    for slot in 0 .. pool.slots.items.count {
        let entry := &pool.slots.items[slot];
        if entry.live and printed < list.PRINTED_MAX {
            out.write(if printed == 0 { ".{ " } else { ", " })!;
            out.write(f"slot {slot} of generation {entry.generation} = ")!;
            list.item_write(out, entry.value)!;
            printed += 1;
        }
    }
    if pool.count > printed {
        out.write(f", ... {pool.count - printed} more")!;
    }
    out.write(if printed == 0 { ".{}" } else { " }" })!;
};

/// Walks the live values in slot order. The body may free any of them, also through a walk of its own. A freed value
/// stays readable through the pointer of a walk that stands on it, and its slot is not reused, until that walk moves on
/// or ends. A `for` ends the walk however it is left; whoever calls `next` by hand writes `defer walk.end();`, or the
/// slot it stood on is lost. Not both: a walk that has begun and is then given to a `for` is the `for`'s to end.
pub const Pool.walk := fn(pool: *mut Pool($T)) -> Walk(T) {
    pool.live_end_lower();
    return .{ pool };
};

/// A copy taken while it stands on a value takes its place: only one of the two may move on or end.
pub const Walk := struct(T: type) {
    pool: *mut Pool(T);
    position: u64 = 0;
    /// The handle of the value it stands on.
    on: ?Handle(T) = .none;
};

pub const Walk.Item := (Handle(T), *mut T);

pub const Walk.next := fn(walk: *mut Walk($T)) -> ?(Handle(T), *mut T) {
    let pool := walk.pool;
    walk.end();
    while walk.position < pool.live_end limit none {
        let slot := convert.truncate(u32, walk.position);
        walk.position += 1;
        let entry := &mut pool.slots.items[slot];
        if entry.live {
            entry.walks += 1;
            pool.walks_count += 1;
            let handle: Handle(T) = .{ generation = entry.generation, slot };
            walk.on = .some(handle);
            return .some((handle, &mut entry.value));
        }
    }
    return .none;
};

pub const Walk.walk := fn(walk: Walk($T)) -> Walk(T) {
    return walk;
};

/// Leaves the value it stands on, whose slot is reused if it was freed meanwhile. `next` calls it too, and ending twice
/// does nothing, so it is no `#resource.Release`: `Pool.destroy` reports a walk that never ended.
pub const Walk.end := fn(walk: *mut Walk($T)) {
    let .some(handle) := walk.on else {
        return;
    };
    walk.on = .none;
    let pool := walk.pool;
    // Past the slots after a `destroy` in the body.
    if u64.(handle.slot) >= pool.slots.items.count {
        return;
    }
    let entry := &mut pool.slots.items[handle.slot];
    let freed_generation := if handle.generation == u32.maximum { GENERATION_RETIRED } else { handle.generation + 1 };
    let expected := if entry.live { handle.generation } else { freed_generation };
    if entry.walks == 0 or entry.generation != expected {
        meta.trap(.assert, f"a walk stood on {handle}, and a copy of it moved on or its pool was destroyed");
    }
    entry.walks -= 1;
    pool.walks_count -= 1;
    if entry.walks == 0 and not entry.live and entry.generation != GENERATION_RETIRED {
        pool.held_count -= 1;
        pool.listed.set(HELD, pool.held_count);
        pool.slot_reuse(handle.slot);
    }
};

const Pool.has_walks := fn(pool: *Pool($T)) -> b8 {
    return pool.walks_count > 0;
};

/// Takes `live_end` down to just above the highest value that stands, so the walk that begins reads no dead tail.
const Pool.live_end_lower := fn(pool: *mut Pool($T)) {
    while pool.live_end > 0 and not pool.slots.items[pool.live_end - 1].live limit none {
        pool.live_end -= 1;
    }
};

/// Tells `context.live` how many values stand, in the builds that measure: an insertion or a free on a hot path takes
/// no atomic addition otherwise.
const Pool.values_list := fn(pool: *Pool($T)) {
    if live.IS_MEASURING {
        pool.listed.set(VALUES, pool.count);
    }
};

const Pool.slots_reserve := fn(
    pool: *mut Pool($T),
    capacity: u64,
    site: meta.Location,
) -> Result(void, arena.OutOfMemory) {
    let held := pool.slots.capacity;
    pool.slots.reserve(capacity, site)!;
    if pool.slots.capacity != held {
        pool.grown(site);
    }
};

/// Puts a new slot into the list of free ones.
const Pool.slot_add := fn(pool: *mut Pool($T), value: T, site: meta.Location) -> Result(void, arena.OutOfMemory) {
    if pool.is_spent {
        return .error(.out_of_memory);
    }
    // `push` refuses the position `SLOT_NONE`, so the slot is a true one.
    let slot := convert.truncate(u32, pool.slots.items.count);
    let capacity := pool.slots.capacity;
    let generation := pool.first_generation;
    _ = pool.slots.push(.{ value, generation, live = false, free_next = SLOT_NONE }, site)!;
    if pool.slots.capacity != capacity {
        pool.grown(site);
    }
    pool.slot_reuse(slot);
};

const Pool.slot_reuse := fn(pool: *mut Pool($T), slot: u32) {
    let freed := &mut pool.slots.items[slot];
    freed.free_next = pool.free_slot;
    pool.free_slot = slot;
};

/// Lists a pool that began as `.{}` or is used again after `destroy`, and tells `context.live` its size.
const Pool.grown := fn(pool: *mut Pool($T), site: meta.Location) {
    if pool.is_listed and (pool.is_destroyed or not pool.listed.is_open()) {
        pool.listed = .open(&POOL, "", site);
        pool.is_destroyed = false;
    }
    pool.listed.set(SLOTS, pool.slots.capacity);
};

const Pool.handle_check := fn(pool: *Pool($T), handle: Handle(T)) {
    if pool.contains(handle) {
        return;
    }
    pool.listed.add(STALE);
    if u64.(handle.slot) >= pool.slots.items.count or handle.generation < pool.first_generation {
        meta.trap(.handle, f"{handle} is of another pool, or of this one before it was destroyed");
    }
    let state := pool.slot_read(u64.(handle.slot));
    let now := switch state.use {
        case .live: { f"now in generation {state.generation}, inserted at {site_text(state.inserted)}" };
        case .held, .free: { "now free" };
        case .retired: { "now retired" };
    };
    meta.trap(.handle, f"stale handle, {handle}: the slot is {now}, and was last freed at {site_text(state.freed)}");
};

const site_text := fn(site: ?meta.Location) -> String {
    return switch site {
        case .some(known): { f"{known.file}:{known.line}:{known.column}" };
        case .none: { "a place this build did not record" };
    };
};

const inserted_at := fn(sites: *mut Sites, site: meta.Location) {
    sites.inserted = .some(site);
};

const inserted_at := fn(_: *mut void, _: meta.Location) {};

const freed_at := fn(sites: *mut Sites, site: meta.Location) {
    sites.freed = .some(site);
};

const freed_at := fn(_: *mut void, _: meta.Location) {};

const sites_read := fn(sites: *Sites) -> Sites {
    return *sites;
};

const sites_read := fn(_: *void) -> Sites {
    return .{};
};
