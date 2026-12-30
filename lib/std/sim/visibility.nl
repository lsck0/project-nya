//! Which older values a load may still see, R-333. Each thread carries a vector clock, each atomic its last stores with
//! what they released, and a load takes any store that C++20's rules leave it:
//!
//! - none before a store that happens before the load,
//! - none before a store that a load read which happens before this one, its own thread's loads among them,
//! - for `.sequential`, only the newest. An exchange or a sum always changes the newest.
//!
//! So a missing `.release` shows on every host, and so does the store buffer every real processor has. Two outcomes the
//! rules allow are never shown, since a store takes its place in the order of its atomic when it runs: a load that sees a
//! store of its own future, load buffering, and two stores of two threads in another order than they ran in, 2+2W.
//!
//! What goes through the system, a file, a socket or a wake, orders memory too, as the locks in every real kernel do.
scope visibility;

const arena := scope "std/arena";
const atomic := scope "std/atomic";
const map := scope "std/map";
const math := scope "std/math";
const random := scope "std/random";
const storage := scope "std/memory";
const thread := scope "std/thread";

/// Threads a clock covers at one time. What a later one stores is seen at once, and it sees only the newest values.
pub const THREADS_MAX: u64 = 64;

/// How many stores of one atomic are kept.
pub const STORES_MAX: u64 = 8;

/// The widest atomic.
const VALUE_BYTES_MAX: u64 = 16;

/// How far each thread had come.
pub const Clock := struct {
    steps: u32[THREADS_MAX] = .{};
};

const Clock.join := fn(clock: *mut Clock, other: *Clock) {
    for index in 0 .. THREADS_MAX {
        clock.steps[index] = math.max(clock.steps[index], other.steps[index]);
    }
};

/// What one thread has synchronized with.
pub const View := struct {
    seen: Clock = .{};
    /// What the stores its relaxed loads read had released, which its next acquiring fence takes over.
    loaded: Clock = .{};
    /// What its last releasing fence gave, which its relaxed stores carry on.
    fenced: Clock = .{};
};

pub const View.join := fn(view: *mut View, other: *View) {
    view.seen.join(&other.seen);
};

const Store := struct {
    /// Known once another store took its place; that of the newest stands in memory.
    value: u8[VALUE_BYTES_MAX] = .{};
    /// The thread's place and its step then. 0 stands for what was there before the first store.
    slot: u64 = 0;
    step: u32 = 0;
    released: Clock = .{};
    /// At which step each thread first read it, 0 for never.
    readers: Clock = .{};
};

const Location := struct {
    /// Of the value, 0 for a pointer, which shows none.
    bytes_count: u64;
    /// A ring, the oldest at `first`. A push past `STORES_MAX` drops the oldest and moves no store.
    stores: Store[STORES_MAX] = .{};
    first: u64 = 0;
    count: u64 = 0;
};

/// The store `index` places after the oldest.
const Location.store_read := fn(location: *Location, index: u64) -> *Store {
    return &location.stores[(location.first + index) % STORES_MAX];
};

const Location.store_write := fn(location: *mut Location, index: u64) -> *mut Store {
    return &mut location.stores[(location.first + index) % STORES_MAX];
};

pub const Visibility := struct {
    memory: *mut arena.Arena;
    /// By address.
    locations: map.Map(u64, *mut Location);
    /// The last step of the thread at each place, whoever has it now.
    last: Clock = .{};
    slots_count: u64 = 0;
    /// Of all sequential fences and stores.
    sequential: Clock = .{};
    /// Of all that went through the system.
    system: Clock = .{};
};

pub const Visibility.create := fn(memory: *mut arena.Arena) -> Visibility {
    return .{ memory, locations = map.Map(u64, *mut Location).create(memory) };
};

/// A place no thread had before.
pub const Visibility.slot_next := fn(visibility: *mut Visibility) -> u64 {
    visibility.slots_count += 1;
    return visibility.slots_count - 1;
};

/// A new step of the thread at `slot`, and its number.
const Visibility.advance := fn(visibility: *mut Visibility, view: *mut View, slot: u64) -> u32 {
    visibility.last.steps[slot] += 1;
    view.seen.steps[slot] = visibility.last.steps[slot];
    return visibility.last.steps[slot];
};

/// A new thread has seen all that the one starting it has, and all that did who had its place before.
pub const Visibility.thread_start := fn(visibility: *mut Visibility, parent: *View, view: *mut View, slot: u64) {
    view.seen = parent.seen;
    if slot < THREADS_MAX {
        view.seen.steps[slot] = visibility.last.steps[slot];
    }
};

pub const Visibility.system_pass := fn(visibility: *mut Visibility, view: *mut View) {
    view.seen.join(&visibility.system);
    visibility.system.join(&view.seen);
};

const acquires := fn(ordering: atomic.Ordering) -> b8 {
    return ordering == .acquire or ordering == .acquire_release or ordering == .sequential;
};

const releases := fn(ordering: atomic.Ordering) -> b8 {
    return ordering == .release or ordering == .acquire_release or ordering == .sequential;
};

/// Notes a crossing of the thread at `slot`, and with `wants_older` gives a load an older value in `crossing.older` where
/// the memory model allows one. Returns whether it did.
pub const Visibility.crossed := fn(
    visibility: *mut Visibility,
    view: *mut View,
    slot: u64,
    crossing: *thread.Crossing,
    wants_older: b8,
    generator: *mut random.Generator,
) -> Result(b8, arena.OutOfMemory) {
    if crossing.kind == .fence {
        visibility.fence(view, crossing.ordering);
        return false;
    }
    // What is taken and given back is so by exchanges that cross on their own.
    let is_memory := switch crossing.kind {
        case .load, .store, .change, .compare_exchange, .compare_exchange_weak: { true };
        case .fence, .lock, .attempt, .locked, .refused, .unlock: { false };
    };
    if crossing.address == 0 or not is_memory {
        return false;
    }
    let location := visibility.location(crossing)!;
    let newest := location.count - 1;
    if crossing.kind == .load {
        let mut chosen := newest;
        let is_wide_enough := location.bytes_count > 0 and crossing.older.count == location.bytes_count;
        if wants_older and is_wide_enough and crossing.ordering != .sequential and slot < THREADS_MAX {
            chosen = generator.range(location.oldest_for(view) ..= newest);
        }
        visibility.read(location, chosen, view, slot, crossing.ordering);
        if chosen == newest {
            return false;
        }
        storage.copy(crossing.older, location.store_read(chosen).value[..location.bytes_count]);
        return true;
    }

    // An exchange reads what it replaces. One that fails stores nothing and is taken for one that puts back what it
    // found, which orders more than it has to and gives no wrong value.
    let is_change := crossing.kind != .store;
    if is_change {
        visibility.read(location, newest, view, slot, crossing.ordering);
    }
    let previous := location.store_write(newest);
    let carried := if is_change { previous.released } else { Clock.{} };
    storage.copy(previous.value[..location.bytes_count], crossing.current);
    let mut step: u32 = 0;
    if slot < THREADS_MAX {
        step = visibility.advance(view, slot);
    } else {
        // Nobody could tell what happens before it, so nothing older is ever read again.
        location.count = 0;
    }
    let store := location.push_place();
    *store = .{ slot, step, released = carried };
    store.released.join(if releases(crossing.ordering) { &view.seen } else { &view.fenced });
    if crossing.ordering == .sequential {
        visibility.sequential.join(&view.seen);
    }
    return false;
};

const Visibility.fence := fn(visibility: *mut Visibility, view: *mut View, ordering: atomic.Ordering) {
    if acquires(ordering) {
        view.seen.join(&view.loaded);
    }
    if ordering == .sequential {
        view.seen.join(&visibility.sequential);
        visibility.sequential.join(&view.seen);
    }
    if releases(ordering) {
        view.fenced = view.seen;
    }
};

/// The atomic at an address, from its first crossing on with what stood there before. One of another size is another
/// atomic, in memory that is used anew.
const Visibility.location := fn(
    visibility: *mut Visibility,
    crossing: *thread.Crossing,
) -> Result(*mut Location, arena.OutOfMemory) {
    if let .some(found) := visibility.locations.get(crossing.address) {
        if found.bytes_count != crossing.current.count {
            *found = .{ bytes_count = crossing.current.count, count = 1 };
        }
        return found;
    }
    let location := visibility.memory.push_uninitialized(Location, 1)!.start;
    *location = .{ bytes_count = crossing.current.count, count = 1 };
    visibility.locations.put(crossing.address, location)!;
    return location;
};

const Location.push_place := fn(location: *mut Location) -> *mut Store {
    if location.count == STORES_MAX {
        location.first = (location.first + 1) % STORES_MAX;
        location.count -= 1;
    }
    let place := location.store_write(location.count);
    location.count += 1;
    return place;
};

/// The first store a load of the thread may still read: the newest of those it knows, found from the newest back.
const Location.oldest_for := fn(location: *Location, view: *View) -> u64 {
    for back in 0 .. location.count {
        let index := location.count - 1 - back;
        let store := location.store_read(index);
        let mut is_known := store.step > 0 and view.seen.steps[store.slot] >= store.step;
        for reader in 0 .. THREADS_MAX {
            let step := store.readers.steps[reader];
            is_known = is_known or (step > 0 and view.seen.steps[reader] >= step);
        }
        if is_known {
            return index;
        }
    }
    return 0;
};

const Visibility.read := fn(
    visibility: *mut Visibility,
    location: *mut Location,
    index: u64,
    view: *mut View,
    slot: u64,
    ordering: atomic.Ordering,
) {
    let store := location.store_write(index);
    if slot < THREADS_MAX and store.readers.steps[slot] == 0 {
        store.readers.steps[slot] = visibility.advance(view, slot);
    }
    if acquires(ordering) {
        view.seen.join(&store.released);
    } else {
        view.loaded.join(&store.released);
    }
};
