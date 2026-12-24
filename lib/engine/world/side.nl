//! What another module keeps about some entities of a world: `physics` its bodies, `audio` its voices. The entity's
//! struct stays the program's own, and an entity without a body costs its slot here and nothing in any pass.
scope side;

const arena := scope "std/arena";
const bits := scope "std/bits";
const error := scope "std/error";
const handle := scope "std/handle";
const hash := scope "std/hash";
const live := scope "std/live";
const meta := scope "std/meta";
const value := scope "engine/world/value";

const ENTRIES: u64 = 0;
const SIDE: live.Kind = .{ name = "world side", numbers = .{ .{ name = "entries" } } };

/// By slot, so finding an entry is one read, and checked by generation, so the entry of an entity that is gone never
/// answers for the one that took its slot.
pub const Side := struct(E: type, T: type) {
    entries: Slice(*mut Entry(E, T));
    /// One bit a slot that holds an entry, so a walk skips the empty ones 64 at a time.
    held: Slice(*mut u64);
    count: u32 = 0;
    object: live.Object = .{};
};

const Entry := struct(E: type, T: type) {
    entity: handle.Handle(E);
    item: T;
};

/// `capacity` is the world's. Room is address space until an entity of the slot has an entry.
pub const Side.create := fn(
    memory: *mut arena.Arena,
    capacity: u32,
    name: String = "",
    site: meta.Location = meta.caller(),
) -> Result(Side($E, $T), arena.OutOfMemory) {
    let entries := memory.push_uninitialized(Entry(E, T), u64.(capacity), site)!;
    let held := memory.push_slice(u64, (u64.(capacity) + 63) >> 6, site)!;
    let object := context.live.open(&SIDE, name, site);
    context.live.capacity_set(object, ENTRIES, u64.(capacity));
    return .value(.{ entries, held, object });
};

/// Takes it off `context.live`; the memory goes with its arena.
#resource.Release
pub const Side.destroy := fn(side: *mut Side($E, $T)) {
    context.live.close(side.object);
    side.object = .{};
};

/// Gives the entity its entry and returns the item that stood there, for whoever has to free what it names: the
/// entity's own, or one left behind by an entity that is gone from the slot.
@must_use
pub const Side.put := fn(side: *mut Side($E, $T), entity: handle.Handle(E), item: T) -> ?T {
    let slot := u64.(entity.slot);
    let replaced := if side.is_held(slot) { .some(side.entries[slot].item) } else { .none };
    if replaced is .none {
        side.held[slot >> 6] |= 1 << (slot & 63);
        side.count += 1;
        context.live.set(side.object, ENTRIES, u64.(side.count));
    }
    side.entries[slot] = .{ entity, item };
    return replaced;
};

/// `.none` for an entity that has no entry or is not the one it was made for.
pub const Side.get := fn(side: *Side($E, $T), entity: handle.Handle(E)) -> ?*T {
    if not side.contains(entity) {
        return .none;
    }
    return .some(&side.entries[entity.slot].item);
};

pub const Side.get := fn(side: *mut Side($E, $T), entity: handle.Handle(E)) -> ?*mut T {
    if not side.contains(entity) {
        return .none;
    }
    return .some(&mut side.entries[entity.slot].item);
};

pub const Side.contains := fn(side: *Side($E, $T), entity: handle.Handle(E)) -> b8 {
    let slot := u64.(entity.slot);
    return slot < side.entries.count and side.is_held(slot) and side.entries[slot].entity == entity;
};

pub const Side.remove := fn(side: *mut Side($E, $T), entity: handle.Handle(E)) -> ?T {
    if not side.contains(entity) {
        return .none;
    }
    let slot := u64.(entity.slot);
    side.held[slot >> 6] &= ~(1 << (slot & 63));
    side.count -= 1;
    context.live.set(side.object, ENTRIES, u64.(side.count));
    return .some(side.entries[slot].item);
};

const Side.is_held := fn(side: *Side($E, $T), slot: u64) -> b8 {
    return ((side.held[slot >> 6] >> (slot & 63)) & 1) == 1;
};

/// The entries in slot order, `for (entity, body) in bodies`. The body of the loop may remove any of them.
pub const Side.walk := fn(side: *mut Side($E, $T)) -> Walk(E, T) {
    return .{ side };
};

pub const Walk := struct(E: type, T: type) {
    side: *mut Side(E, T);
    word: u64 = 0;
    /// The word after the one under way.
    word_next: u64 = 0;
};

pub const Walk.Item := (handle.Handle(E), *mut T);

pub const Walk.next := fn(walk: *mut Walk($E, $T)) -> ?(handle.Handle(E), *mut T) {
    let side := walk.side;
    loop limit none {
        while walk.word != 0 limit iterations 64 {
            let slot := (walk.word_next - 1) * 64 + bits.trailing_zeros(walk.word);
            walk.word &= walk.word - 1;
            if side.is_held(slot) {
                let entry := &mut side.entries[slot];
                return .some((entry.entity, &mut entry.item));
            }
        }
        if walk.word_next == side.held.count {
            return .none;
        }
        walk.word = side.held[walk.word_next];
        walk.word_next += 1;
    }
};

pub const Walk.walk := fn(walk: Walk($E, $T)) -> Walk(E, T) {
    return walk;
};

// GOING BACK

/// A side at one moment, for a `rewind.History` that keeps it.
pub const SideCopy := struct(E: type, T: type) {
    entries: Slice(*mut Entry(E, T));
    held: Slice(*mut u64);
    count: u32 = 0;
    is_taken: b8 = false;
};

pub const Side.Copy := SideCopy(E, T);

/// Takes address space for every entry; memory is used up to the highest slot that has one.
pub const Side.copy_create := fn(side: *Side($E, $T), memory: *mut arena.Arena) -> Result(SideCopy(E, T), error.Error)
requires value.is_plain_in_run(T)
{
    let entries := memory.push_uninitialized(Entry(E, T), side.entries.count)!;
    return .value(.{ entries, held = memory.push_uninitialized(u64, side.held.count)! });
};

/// Its memory goes with the arena.
pub const Side.copy_destroy := fn(copy: *mut SideCopy($E, $T)) {
    copy.is_taken = false;
};

pub const Side.copy_take := fn(side: *mut Side($E, $T), copy: *mut SideCopy(E, T)) -> Result(void, error.Error)
requires value.is_plain_in_run(T)
{
    copy.is_taken = false;
    if copy.held.count != side.held.count or copy.entries.count != side.entries.count {
        return .error(value.CopyError.other_capacity);
    }
    entries_copy(side.entries, side.held, copy.entries, copy.held);
    copy.count = side.count;
    copy.is_taken = true;
};

pub const Side.copy_ready := fn(side: *mut Side($E, $T), copy: *SideCopy(E, T)) -> Result(void, error.Error) {
    if not copy.is_taken {
        return .error(value.CopyError.empty);
    }
    if copy.held.count != side.held.count or copy.entries.count != side.entries.count {
        return .error(value.CopyError.other_capacity);
    }
};

/// Brings back every entry whole, those of `.lasting` entities too. The items since then are dropped as they are, so
/// what they name goes back beside this, a body with its physics.
pub const Side.copy_restore := fn(side: *mut Side($E, $T), copy: *SideCopy(E, T)) {
    entries_copy(copy.entries, copy.held, side.entries, side.held);
    side.count = copy.count;
    context.live.set(side.object, ENTRIES, u64.(side.count));
};

const entries_copy := fn(
    from: Slice(*Entry($E, $T)),
    from_held: Slice(*u64),
    into: Slice(*mut Entry(E, T)),
    into_held: Slice(*mut u64),
) {
    for index in 0 .. from_held.count {
        let mut word := from_held[index];
        into_held[index] = word;
        while word != 0 limit iterations 64 {
            let slot := index * 64 + bits.trailing_zeros(word);
            word &= word - 1;
            into[slot] = from[slot];
        }
    }
};

/// Of every entry and whose it is. One of an entity that is gone counts too, since `put` hands it out.
pub const Side.digest := fn(side: *Side($E, $T)) -> u64
requires value.is_plain_in_run(T)
{
    let mut hasher := hash.Hasher.create(u64.(side.count));
    for index in 0 .. side.held.count {
        let mut word := side.held[index];
        while word != 0 limit iterations 64 {
            let entry := &side.entries[index * 64 + bits.trailing_zeros(word)];
            word &= word - 1;
            value.digest(&mut hasher, &entry.entity);
            value.digest(&mut hasher, &entry.item);
        }
    }
    return hasher.finish();
};
