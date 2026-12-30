//! The containers beside `std/list`, `std/map`, `std/set` and `std/handle`: `Ring` and `Queue`, open at both ends, the
//! first inline up to a bound and the second growing in an arena; `Heap`, a priority queue; and `Cache`, which holds the
//! entries last used.
//!
//! A cache stands in `context.live` with its entries, its capacity as a ceiling and its evictions, and a ring or a queue
//! does from `list_as` to `unlist`. A number that a lookup or a push would feel, as a cache's hits, is there only in the
//! builds that measure, R-259; in the others the list does not have it. So it is with `growth()` and `filling()`, which
//! tell who made a container, its peak and where it grew or refused, and are `.none` there.
scope container;

const arena := scope "std/arena";
const convert := scope "std/convert";
const error := scope "std/error";
const hash := scope "std/hash";
const io := scope "std/io";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const map := scope "std/map";
const meta := scope "std/meta";
const slice := scope "std/slice";
const storage := scope "std/memory";
const text := scope "std/text";

const CAPACITY_FIRST: u64 = 16;

const NODE_NONE: u32 = u32.maximum;

// In every kind the numbers of the measuring builds come last, so the others cut them off.

const SLOTS: u64 = 0;
const HELD: u64 = 1;
const DROPPED: u64 = 2;

const RING_NUMBERS: live.Number[3] = .{
    .{ name = "slots" },
    .{ name = "values", bound = .overwrites },
    .{ name = "dropped" },
};
const RING_NUMBERS_COUNT: u64 = if live.IS_MEASURING { 3 } else { 1 };
const RING: live.Kind = .{ name = "ring", numbers = RING_NUMBERS[0 .. RING_NUMBERS_COUNT] };

const QUEUE_NUMBERS: live.Number[2] = .{ .{ name = "slots" }, .{ name = "values" } };
const QUEUE_NUMBERS_COUNT: u64 = if live.IS_MEASURING { 2 } else { 1 };
const QUEUE: live.Kind = .{ name = "queue", numbers = QUEUE_NUMBERS[0 .. QUEUE_NUMBERS_COUNT] };

const ENTRIES: u64 = 0;
const EVICTIONS: u64 = 1;
const REPLACED: u64 = 2;
const REFUSALS: u64 = 3;
const HITS: u64 = 4;
const MISSES: u64 = 5;
const STALE: u64 = 6;

const CACHE_NUMBERS_COUNT: u64 = if live.IS_MEASURING { 7 } else { 4 };
const CACHE_EVICTS: live.Kind = .{ name = "cache", numbers = cache_numbers(.evicts)[0 .. CACHE_NUMBERS_COUNT] };
const CACHE_REFUSES: live.Kind = .{ name = "cache", numbers = cache_numbers(.refuses)[0 .. CACHE_NUMBERS_COUNT] };

const cache_numbers := fn(bound: live.Bound) -> live.Number[7] {
    return .{
        .{ name = "entries", bound },
        .{ name = "evictions" },
        .{ name = "replaced" },
        .{ name = "refusals" },
        .{ name = "hits" },
        .{ name = "misses" },
        .{ name = "stale" },
    };
};

/// Up to `capacity` values inline, oldest first. A full one refuses a `push` and lets `push_overwriting` have the
/// oldest value's place.
pub const Ring := struct(T: type, capacity: u64) {
    slots: T[capacity] = .{};
    /// The slot of the oldest value.
    head: u64 = 0;
    count: u64 = 0;
    changes: u32 = 0;
    listed: live.Listed = .{};
    measured: list.Measured(list.Filling) = .{};
} requires capacity > 0 and head < capacity and count <= capacity;

/// Lists the ring in `context.live` under `name` until `unlist`, with its count in the builds that measure.
pub const Ring.list_as := fn(ring: *mut Ring($T, $capacity), name: String, site: meta.Location = meta.caller()) {
    ring.listed.close(site);
    ring.listed = .open(&RING, name, site);
    ring.listed.set(SLOTS, capacity);
    if live.IS_MEASURING {
        ring.listed.capacity_set(HELD, capacity);
        ring.listed.set(HELD, ring.count);
    }
};

pub const Ring.unlist := fn(ring: *mut Ring($T, $capacity)) {
    ring.listed.close();
    ring.listed = .{};
};

/// The peak and the refusals, in the builds that measure.
pub const Ring.filling := fn(ring: *Ring($T, $capacity)) -> ?list.Filling {
    return list.filling_read(&ring.measured);
};

const Ring.moved := fn(ring: *mut Ring($T, $capacity)) {
    ring.changes = ring.changes +% 1;
    list.filling_peak(&mut ring.measured, ring.count);
    if live.IS_MEASURING and ring.listed.is_open() {
        ring.listed.set(HELD, ring.count);
    }
};

pub const Ring.push := fn(
    ring: *mut Ring($T, $capacity),
    item: T,
    site: meta.Location = meta.caller(),
) -> Result(void, union { full; }) {
    if ring.count == capacity {
        list.filling_refuse(&mut ring.measured, site);
        return .error(.full);
    }
    ring.slots[slot_at(ring.head, ring.count, capacity)] = item;
    ring.count += 1;
    ring.moved();
};

/// Returns the value it dropped for `item`, if the ring was full.
pub const Ring.push_overwriting := fn(ring: *mut Ring($T, $capacity), item: T) -> ?T {
    let dropped: ?T = if ring.count == capacity { ring.pop() } else { .none };
    if live.IS_MEASURING and dropped is .some(_) and ring.listed.is_open() {
        ring.listed.add(DROPPED);
    }
    ring.slots[slot_at(ring.head, ring.count, capacity)] = item;
    ring.count += 1;
    ring.moved();
    return dropped;
};

/// The oldest value.
pub const Ring.pop := fn(ring: *mut Ring($T, $capacity)) -> ?T {
    if ring.count == 0 {
        return .none;
    }
    let item := ring.slots[ring.head];
    ring.head = slot_at(ring.head, 1, capacity);
    ring.count -= 1;
    ring.moved();
    return .some(item);
};

pub const Ring.pop_newest := fn(ring: *mut Ring($T, $capacity)) -> ?T {
    if ring.count == 0 {
        return .none;
    }
    ring.count -= 1;
    ring.moved();
    return .some(ring.slots[slot_at(ring.head, ring.count, capacity)]);
};

pub const Ring.clear := fn(ring: *mut Ring($T, $capacity)) {
    ring.head = 0;
    ring.count = 0;
    ring.moved();
};

/// Counts from the oldest value.
pub const Ring.(_[_]) := fn(ring: *Ring($T, $capacity), position: $I) -> *T
requires I: Integer
{
    return &ring.slots[slot_checked(position, ring.head, ring.count, capacity)];
};

pub const Ring.(_[_]) := fn(ring: *mut Ring($T, $capacity), position: $I) -> *mut T
requires I: Integer
{
    return &mut ring.slots[slot_checked(position, ring.head, ring.count, capacity)];
};

pub const Ring.walk := fn(ring: *Ring($T, $capacity)) -> SlotWalk(*T) {
    let slots: Slice(*T) = ring.slots[..];
    return .{ slots, head = ring.head, count = ring.count, changes = &ring.changes, changes_expected = ring.changes };
};

pub const Ring.walk := fn(ring: *mut Ring($T, $capacity)) -> SlotWalk(*mut T) {
    let slots: Slice(*mut T) = ring.slots[..];
    return .{ slots, head = ring.head, count = ring.count, changes = &ring.changes, changes_expected = ring.changes };
};

/// `.{ 5, 3, 9 }`, oldest first, the first `list.PRINTED_MAX` values.
pub const Ring.format := fn(
    ring: *Ring($T, $capacity),
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error)
requires T: Formattable
{
    list.items_write(out, ring.walk(), ring.count)!;
};

/// A queue open at both ends that grows. A pointer to a value lives until the next push.
pub const Queue := struct(T: type) {
    slots: Slice(*mut T) = .{};
    /// The slot of the oldest value.
    head: u64 = 0;
    count: u64 = 0;
    allocator: ?*mut arena.Arena = .none;
    changes: u32 = 0;
    listed: live.Listed = .{};
    measured: list.Measured(list.Growth) = .{};
};

pub const Queue.create := fn(memory: *mut arena.Arena, site: meta.Location = meta.caller()) -> Queue($T) {
    let mut queue: Queue(T) = .{ allocator = memory };
    list.growth_create(&mut queue.measured, site);
    return queue;
};

/// Lists the queue in `context.live` under `name` until `unlist`, with its count in the builds that measure.
pub const Queue.list_as := fn(queue: *mut Queue($T), name: String, site: meta.Location = meta.caller()) {
    queue.listed.close(site);
    queue.listed = .open(&QUEUE, name, site);
    queue.listed.set(SLOTS, queue.slots.count);
    if live.IS_MEASURING {
        queue.listed.set(HELD, queue.count);
    }
};

pub const Queue.unlist := fn(queue: *mut Queue($T)) {
    queue.listed.close();
    queue.listed = .{};
};

/// Who made the queue, its peak and its last growths, in the builds that measure.
pub const Queue.growth := fn(queue: *Queue($T)) -> ?list.Growth {
    return list.growth_read(&queue.measured);
};

pub const Queue.verify := fn(queue: *Queue($T)) -> Result(void, union { broken: list.Broken; }) {
    if queue.count > queue.slots.count {
        return .error(.broken(.{ rule = "a queue holds more than its slots", position = queue.count }));
    }
    if queue.head > 0 and queue.head >= queue.slots.count {
        return .error(.broken(.{ rule = "a queue begins past its slots", position = queue.head }));
    }
    if queue.slots.count > 0 and queue.allocator is .none {
        return .error(.broken(.{ rule = "a queue with slots has no allocator" }));
    }
};

const Queue.moved := fn(queue: *mut Queue($T)) {
    queue.changes = queue.changes +% 1;
    list.growth_peak(&mut queue.measured, queue.count);
    if live.IS_MEASURING and queue.listed.is_open() {
        queue.listed.set(HELD, queue.count);
    }
};

/// Makes room for `capacity` values in all.
pub const Queue.reserve := fn(
    queue: *mut Queue($T),
    capacity: u64,
    site: meta.Location = meta.caller(),
) -> Result(void, arena.OutOfMemory) {
    if capacity > queue.slots.count {
        @trace("std.queue.grow") {
            let memory := if let .some(held) := queue.allocator { held } else { context.allocator };
            let old_slots := queue.slots;
            let .value(room) := memory.grow(old_slots, old_slots.count, capacity, site) else {
                list.growth_refuse(&mut queue.measured, queue.count, capacity, site);
                return .error(.out_of_memory);
            };
            queue.slots = room;
            queue.slots_unwrap(old_slots.count);
            queue.allocator = memory;
            queue.changes = queue.changes +% 1;
            list.growth_step(&mut queue.measured, queue.count, capacity, site);
        }
        if queue.listed.is_open() {
            queue.listed.set(SLOTS, capacity);
        }
    }
};

/// Makes the values that stood in the first `old_count` slots, which `grow` kept where they were, a run again in the
/// slots that there are now: the part that wrapped round to the first slots goes behind the old last one where it fits,
/// and otherwise the part from `head` on goes to the end of the new slots. Each is one `memcpy` or `memmove`.
const Queue.slots_unwrap := fn(queue: *mut Queue($T), old_count: u64) {
    if queue.head + queue.count <= old_count {
        return;
    }
    let wrapped_count := queue.head + queue.count - old_count;
    if wrapped_count <= queue.slots.count - old_count {
        storage.copy(queue.slots[old_count .. old_count + wrapped_count], queue.slots[0 .. wrapped_count]);
        return;
    }
    let head_count := old_count - queue.head;
    let head := queue.slots.count - head_count;
    storage.move(queue.slots, queue.head .. old_count, head);
    queue.head = head;
};

pub const Queue.push := fn(
    queue: *mut Queue($T),
    item: T,
    site: meta.Location = meta.caller(),
) -> Result(void, arena.OutOfMemory) {
    queue.reserve_one(site)!;
    queue.slots[slot_at(queue.head, queue.count, queue.slots.count)] = item;
    queue.count += 1;
    queue.moved();
};

/// Puts `item` before the oldest value, so the next `pop` returns it.
pub const Queue.push_oldest := fn(
    queue: *mut Queue($T),
    item: T,
    site: meta.Location = meta.caller(),
) -> Result(void, arena.OutOfMemory) {
    queue.reserve_one(site)!;
    queue.head = if queue.head == 0 { queue.slots.count - 1 } else { queue.head - 1 };
    queue.slots[queue.head] = item;
    queue.count += 1;
    queue.moved();
};

/// The oldest value.
pub const Queue.pop := fn(queue: *mut Queue($T)) -> ?T {
    if queue.count == 0 {
        return .none;
    }
    let item := queue.slots[queue.head];
    queue.head = slot_at(queue.head, 1, queue.slots.count);
    queue.count -= 1;
    queue.moved();
    return .some(item);
};

pub const Queue.pop_newest := fn(queue: *mut Queue($T)) -> ?T {
    if queue.count == 0 {
        return .none;
    }
    queue.count -= 1;
    queue.moved();
    return .some(queue.slots[slot_at(queue.head, queue.count, queue.slots.count)]);
};

/// Keeps the capacity.
pub const Queue.clear := fn(queue: *mut Queue($T)) {
    queue.head = 0;
    queue.count = 0;
    queue.moved();
};

/// Counts from the oldest value.
pub const Queue.(_[_]) := fn(queue: *Queue($T), position: $I) -> *T
requires I: Integer
{
    return &queue.slots[slot_checked(position, queue.head, queue.count, queue.slots.count)];
};

pub const Queue.(_[_]) := fn(queue: *mut Queue($T), position: $I) -> *mut T
requires I: Integer
{
    return &mut queue.slots[slot_checked(position, queue.head, queue.count, queue.slots.count)];
};

pub const Queue.walk := fn(queue: *Queue($T)) -> SlotWalk(*T) {
    return .{
        slots = queue.slots,
        head = queue.head,
        count = queue.count,
        changes = &queue.changes,
        changes_expected = queue.changes,
    };
};

pub const Queue.walk := fn(queue: *mut Queue($T)) -> SlotWalk(*mut T) {
    return .{
        slots = queue.slots,
        head = queue.head,
        count = queue.count,
        changes = &queue.changes,
        changes_expected = queue.changes,
    };
};

/// `.{ 5, 3, 9 }`, oldest first, the first `list.PRINTED_MAX` values.
pub const Queue.format := fn(queue: *Queue($T), out: *mut io.Writer, _: text.Options) -> Result(void, error.Error)
requires T: Formattable
{
    list.items_write(out, queue.walk(), queue.count)!;
};

const Queue.reserve_one := fn(queue: *mut Queue($T), site: meta.Location) -> Result(void, arena.OutOfMemory) {
    if queue.count == queue.slots.count {
        queue.reserve(if queue.count == 0 { CAPACITY_FIRST } else { queue.count * 2 }, site)!;
    }
};

/// The values of a `Ring` or `Queue`, oldest first. One that changes shape under the walk traps.
pub const SlotWalk := struct(P: type) {
    slots: Slice(P);
    head: u64;
    count: u64;
    position: u64 = 0;
    changes: *u32;
    changes_expected: u32;
} requires meta.kind(P) is .pointer;

pub const SlotWalk.Item := P;

pub const SlotWalk.next := fn(walk: *mut SlotWalk($P)) -> ?P {
    assert *walk.changes == walk.changes_expected;
    if walk.position == walk.count {
        return .none;
    }
    let slot := slot_at(walk.head, walk.position, walk.slots.count);
    walk.position += 1;
    return .some(meta.element(walk.slots.start, slot));
};

pub const SlotWalk.walk := fn(walk: SlotWalk($P)) -> SlotWalk(P) {
    return walk;
};

/// The slot `position` places after `head`, both at most `capacity`.
const slot_at := fn(head: u64, position: u64, capacity: u64) -> u64 {
    let room := capacity - head;
    return if position < room { head + position } else { position - room };
};

const slot_checked := fn(position: $I, head: u64, count: u64, capacity: u64) -> u64
requires I: Integer
{
    let at := convert.checked(u64, position).or(count);
    if at >= count {
        meta.trap(.bounds, f"index {position} past count {count}");
    }
    return slot_at(head, at, capacity);
};

/// A priority queue: `pop` returns the least value by the order `T` attaches, equal ones in any order. For another
/// order, hold a type of your own that attaches it.
pub const Heap := struct(T: type) {
    /// In heap order: the least first, the rest unsorted.
    values: list.DynamicArray(T) = .{};
} requires T: Ordered;

pub const Heap.create := fn(memory: *mut arena.Arena, site: meta.Location = meta.caller()) -> Heap($T) {
    return .{ values = list.DynamicArray(T).create(memory, site) };
};

pub const Heap.reserve := fn(
    heap: *mut Heap($T),
    capacity: u64,
    site: meta.Location = meta.caller(),
) -> Result(void, arena.OutOfMemory) {
    heap.values.reserve(capacity, site)!;
};

pub const Heap.push := fn(
    heap: *mut Heap($T),
    item: T,
    site: meta.Location = meta.caller(),
) -> Result(void, arena.OutOfMemory) {
    let values := &mut heap.values;
    values.append(slice.of_one(&item), site)!;
    let mut child := values.items.count - 1;
    while child > 0 limit none {
        let parent := (child - 1) >> 1;
        if not (item < values.items[parent]) {
            break;
        }
        values.items[child] = values.items[parent];
        child = parent;
    }
    values.items[child] = item;
};

/// All of `values` in O(n), or when the arena is full none of them.
pub const Heap.append := fn(
    heap: *mut Heap($T),
    values: Slice(*T),
    site: meta.Location = meta.caller(),
) -> Result(void, arena.OutOfMemory) {
    heap.values.append(values, site)!;
    let half := heap.values.items.count >> 1;
    for offset in 0 .. half {
        heap_sink(heap.values.items, half - 1 - offset);
    }
};

/// The value `pop` would return.
pub const Heap.peek := fn(heap: *Heap($T)) -> ?*T {
    if heap.values.items.count == 0 {
        return .none;
    }
    return .some(&heap.values.items[0]);
};

pub const Heap.pop := fn(heap: *mut Heap($T)) -> ?T {
    if heap.values.items.count == 0 {
        return .none;
    }
    let least := heap.values.remove_swap(0);
    if heap.values.items.count > 0 {
        heap_sink(heap.values.items, 0);
    }
    return .some(least);
};

/// Keeps the capacity.
pub const Heap.clear := fn(heap: *mut Heap($T)) {
    heap.values.clear();
};

/// Who made the heap, its peak and its last growths, in the builds that measure.
pub const Heap.growth := fn(heap: *Heap($T)) -> ?list.Growth {
    return heap.values.growth();
};

/// Whether no value stands before its parent.
pub const Heap.verify := fn(heap: *Heap($T)) -> Result(void, union { broken: list.Broken; }) {
    heap.values.verify()!;
    for position in 1 .. heap.values.items.count {
        if heap.values.items[position] < heap.values.items[(position - 1) >> 1] {
            return .error(.broken(.{ rule = "a heap's value stands before its parent", position }));
        }
    }
};

/// `.{ 1, 4, 2 }`, the least first and the rest in heap order.
pub const Heap.format := fn(heap: *Heap($T), out: *mut io.Writer, _: text.Options) -> Result(void, error.Error)
requires T: Formattable
{
    list.items_write(out, heap.values.walk(), heap.values.items.count)!;
};

/// Moves the value at `position` below every smaller child.
const heap_sink := fn(values: Slice(*mut $T), position: u64) {
    let item := values[position];
    let mut parent := position;
    loop limit none {
        let mut child := parent * 2 + 1;
        if child >= values.count {
            break;
        }
        if child + 1 < values.count and values[child + 1] < values[child] {
            child += 1;
        }
        if not (values[child] < item) {
            break;
        }
        values[parent] = values[child];
        parent = child;
    }
    values[parent] = item;
};

/// What a full cache does with a key it does not hold.
pub const Eviction := enum {
    /// Drops the entry used least recently: for what can be made again.
    least_recent;
    /// Refuses the key: for what its owner expects to find again.
    refuse;
};

/// At most `capacity` entries, each under a key and a tag, what its value was made from: an entry met with another tag is
/// stale. `put` hands back what had to go, so the caller releases what it holds.
///
/// The cache stands in `context.live` from `create` to `destroy`, where one too small for its work shows as churn.
pub const Cache := struct(K: type, V: type) {
    capacity: u64;
    eviction: Eviction = .least_recent;
    places: map.Map(K, u32) = .{};
    nodes: list.DynamicArray(Node(K, V)) = .{};
    newest: u32 = NODE_NONE;
    oldest: u32 = NODE_NONE;
    /// The head of the list the unused nodes form, linked by `older`.
    unused: u32 = NODE_NONE;
    refusals_count: u64 = 0;
    /// The cache's entry in `context.live`.
    listed: live.Listed = .{};
} requires capacity > 0 and capacity < NODE_NONE;

const Node := struct(K: type, V: type) {
    key: K;
    value: V;
    tag: u64;
    newer: u32 = NODE_NONE;
    older: u32 = NODE_NONE;
};

pub const CacheOptions := struct {
    capacity: u64;
    eviction: Eviction = .least_recent;
    memory: ?*mut arena.Arena = .none;
    hashing: hash.Hashing = .keyed;
    /// What `context.live` and every message call the cache.
    name: String = "";
};

pub const Lookup := union(V: type) {
    miss;
    /// Another tag stands there. The next `put` replaces it.
    stale: *V;
    hit: *mut V;
};

/// Allocates room for `capacity` entries, and nothing after.
pub const Cache.create := fn(
    options: CacheOptions,
    site: meta.Location = meta.caller(),
) -> Result(Cache($K, $V), arena.OutOfMemory) {
    let memory := if let .some(given) := options.memory { given } else { context.allocator };
    let mut cache: Cache(K, V) = .{
        capacity = options.capacity,
        eviction = options.eviction,
        places = .create(.{ memory = .some(memory), hashing = options.hashing }, site),
        nodes = list.DynamicArray(Node(K, V)).create(memory, site),
    };
    // Half as much again: at full use a map packs the gaps evictions leave, instead of growing.
    cache.places.reserve(options.capacity + (options.capacity >> 1) + 1, site)!;
    cache.nodes.reserve(options.capacity, site)!;
    let kind := if options.eviction == .refuse { &CACHE_REFUSES } else { &CACHE_EVICTS };
    cache.listed = .open(kind, options.name, site);
    cache.listed.capacity_set(ENTRIES, options.capacity);
    return cache;
};

/// Takes the cache off `context.live`. Values that need a release are popped first; the storage goes with its arena.
#resource.Release
pub const Cache.destroy := fn(cache: *mut Cache($K, $V), site: meta.Location = meta.caller()) {
    cache.clear();
    // The closed entry stays, so a second `destroy` is reported as a double release, R-318.
    cache.listed.close(site);
};

/// What a `put` dropped.
pub const Dropped := union(K: type, V: type) {
    /// The value the key had. The cache keeps the key it has, and the one given to `put` stays the caller's.
    replaced: V;
    /// The entry a full cache used least recently.
    evicted: (K, V);
};

/// Makes the entry the newest. Only a cache that refuses fails.
pub const Cache.put := fn(
    cache: *mut Cache($K, $V),
    key: K,
    value: V,
    tag: u64 = 0,
    site: meta.Location = meta.caller(),
) -> Result(?Dropped(K, V), union { full; }) {
    let is_full := cache.places.count == cache.capacity;
    if is_full and cache.eviction == .refuse {
        let .some(node) := cache.places.get(key) else {
            cache.refuse(site);
            return .error(.full);
        };
        return .value(.some(.replaced(cache.replace(node, value, tag))));
    }
    // Within the room `create` reserved, so it cannot fail. A full cache that evicts holds one more entry until then.
    let .value(ensured) := cache.places.ensure(key, NODE_NONE, site) else {
        meta.trap(.out_of_memory, "a cache's map had no room for an entry");
    };
    if not ensured.is_new {
        return .value(.some(.replaced(cache.replace(*ensured.value, value, tag))));
    }
    let mut dropped: ?(K, V) = .none;
    if is_full {
        dropped = cache.take_oldest();
        cache.listed.add(EVICTIONS);
    }
    let mut node := cache.unused;
    if node == NODE_NONE {
        node = convert.truncate(u32, cache.nodes.items.count);
        // Within the room `create` reserved, so neither call can fail.
        _ = cache.nodes.push(.{ key, value, tag }, site);
    } else {
        cache.unused = cache.nodes.items[node].older;
        cache.nodes.items[node] = .{ key, value, tag };
    }
    *ensured.value = node;
    cache.link_newest(node);
    if dropped is .none {
        cache.counted();
    }
    return .value(
        switch dropped {
            case .some(entry): { .some(.evicted(entry)) };
            case .none: { .none };
        },
    );
};

/// Puts `value` and `tag` in the entry at `node`, which becomes the newest, and returns the value it held.
const Cache.replace := fn(cache: *mut Cache($K, $V), node: u32, value: V, tag: u64) -> V {
    let held := &mut cache.nodes.items[node];
    let replaced := held.value;
    held.value = value;
    held.tag = tag;
    cache.touch(node);
    cache.listed.add(REPLACED);
    return replaced;
};

/// The value of `key` made from `tag`, which becomes the newest entry. The pointer lives until the entry is dropped.
pub const Cache.get := fn(cache: *mut Cache($K, $V), key: K, tag: u64 = 0) -> ?*mut V {
    return switch cache.lookup(key, tag) {
        case .hit(value): { .some(value) };
        case .stale(_): { .none };
        case .miss: { .none };
    };
};

/// `get`, telling a key the cache does not hold from one made from something else.
pub const Cache.lookup := fn(cache: *mut Cache($K, $V), key: K, tag: u64 = 0) -> Lookup(V) {
    let .some(node) := cache.places.get(key) else {
        cache.looked_up(MISSES);
        return .miss;
    };
    let held := &mut cache.nodes.items[node];
    if held.tag != tag {
        cache.looked_up(STALE);
        return .stale(&held.value);
    }
    cache.looked_up(HITS);
    cache.touch(node);
    return .hit(&mut held.value);
};

/// Reads without counting as a use.
pub const Cache.peek := fn(cache: *Cache($K, $V), key: K) -> ?*V {
    let .some(node) := cache.places.get(key) else {
        return .none;
    };
    return .some(&cache.nodes.items[node].value);
};

pub const Cache.remove := fn(cache: *mut Cache($K, $V), key: K) -> ?V {
    let removed := cache.take(key);
    if removed is .some(_) {
        cache.counted();
    }
    return removed;
};

/// The entry used least recently, removed. Called until `.none`, it empties a cache whose values need a release.
pub const Cache.pop_oldest := fn(cache: *mut Cache($K, $V)) -> ?(K, V) {
    let removed := cache.take_oldest();
    if removed is .some(_) {
        cache.counted();
    }
    return removed;
};

const Cache.take := fn(cache: *mut Cache($K, $V), key: K) -> ?V {
    let .some(node) := cache.places.remove(key) else {
        return .none;
    };
    cache.unlink(node);
    let removed := &mut cache.nodes.items[node];
    removed.older = cache.unused;
    cache.unused = node;
    return .some(removed.value);
};

const Cache.take_oldest := fn(cache: *mut Cache($K, $V)) -> ?(K, V) {
    if cache.oldest == NODE_NONE {
        return .none;
    }
    let key := cache.nodes.items[cache.oldest].key;
    let .some(value) := cache.take(key) else {
        meta.trap(.unreachable, "a cache lost the place of its oldest entry");
    };
    return .some((key, value));
};

pub const Cache.clear := fn(cache: *mut Cache($K, $V)) {
    cache.places.clear();
    cache.nodes.clear();
    cache.newest = NODE_NONE;
    cache.oldest = NODE_NONE;
    cache.unused = NODE_NONE;
    cache.counted();
};

/// How well a cache fits its work.
pub const CacheNumbers := struct {
    entries: u64;
    entries_peak: u64;
    evictions: u64;
    replaced: u64;
    refusals: u64;
    /// `.none` in a build that does not measure, as the two after it.
    hits: ?u64;
    misses: ?u64;
    stale: ?u64;
};

/// `.none` after `destroy`, or where `context.live` was full. Who made the cache is in `cache.listed.read()`.
pub const Cache.numbers := fn(cache: *Cache($K, $V)) -> ?CacheNumbers {
    let .some(resource) := cache.listed.read() else {
        return .none;
    };
    let readings := &resource.readings;
    return .some(
        .{
            entries = readings[ENTRIES].value,
            entries_peak = readings[ENTRIES].peak,
            evictions = readings[EVICTIONS].value,
            replaced = readings[REPLACED].value,
            refusals = readings[REFUSALS].value,
            hits = if live.IS_MEASURING { .some(readings[HITS].value) } else { .none },
            misses = if live.IS_MEASURING { .some(readings[MISSES].value) } else { .none },
            stale = if live.IS_MEASURING { .some(readings[STALE].value) } else { .none },
        },
    );
};

/// Whether the order of use and the map name the same entries, once each.
pub const Cache.verify := fn(cache: *Cache($K, $V)) -> Result(void, union { broken: list.Broken; }) {
    cache.places.verify()!;
    cache.nodes.verify()!;
    let nodes := cache.nodes.items;
    let mut newer := NODE_NONE;
    let mut node := cache.newest;
    let mut used_count: u64 = 0;
    while node != NODE_NONE and used_count <= nodes.count limit none {
        let position := u64.(node);
        if position >= nodes.count {
            return .error(.broken(.{ rule = "a cache's order names no node", position }));
        }
        if nodes[node].newer != newer {
            return .error(.broken(.{ rule = "a cache's order differs forwards and backwards", position }));
        }
        if cache.places.get(nodes[node].key).or(NODE_NONE) != node {
            return .error(.broken(.{ rule = "a cache does not find an entry by its key", position }));
        }
        used_count += 1;
        newer = node;
        node = nodes[node].older;
    }
    if cache.oldest != newer or used_count != cache.places.count {
        return .error(.broken(.{ rule = "a cache's order is not all of its entries", position = used_count }));
    }
    let mut unused_count: u64 = 0;
    let mut unused := cache.unused;
    while unused != NODE_NONE and unused_count <= nodes.count limit none {
        if u64.(unused) >= nodes.count {
            return .error(.broken(.{ rule = "a cache's unused nodes name none", position = u64.(unused) }));
        }
        unused_count += 1;
        unused = nodes[unused].older;
    }
    if used_count + unused_count != nodes.count {
        return .error(.broken(.{ rule = "a cache lost a node", position = unused_count }));
    }
};

/// `2 of 8 entries: .{ "b.png" = 7, "a.png" = 3 }`, the newest first.
pub const Cache.format := fn(cache: *Cache($K, $V), out: *mut io.Writer, _: text.Options) -> Result(void, error.Error)
requires K: Formattable and V: Formattable
{
    out.write(f"{cache.places.count} of {cache.capacity} entries: ")!;
    let mut node := cache.newest;
    let mut printed: u64 = 0;
    while node != NODE_NONE and printed < list.PRINTED_MAX limit iterations list.PRINTED_MAX {
        let held := &cache.nodes.items[node];
        out.write(if printed == 0 { ".{ " } else { ", " })!;
        list.item_write(out, held.key)!;
        out.write(" = ")!;
        list.item_write(out, held.value)!;
        printed += 1;
        node = held.older;
    }
    if cache.places.count > printed {
        out.write(f", ... {cache.places.count - printed} more")!;
    }
    out.write(if printed == 0 { ".{}" } else { " }" })!;
};

const Cache.looked_up := fn(cache: *Cache($K, $V), number: u64) {
    if live.IS_MEASURING {
        cache.listed.add(number);
    }
};

const Cache.counted := fn(cache: *Cache($K, $V)) {
    cache.listed.set(ENTRIES, cache.places.count);
};

/// The first refusal is worth a line; the count says how many followed.
const Cache.refuse := fn(cache: *mut Cache($K, $V), site: meta.Location) {
    cache.refusals_count += 1;
    cache.listed.set(REFUSALS, cache.refusals_count);
    if cache.refusals_count == 1 {
        let name := if let .some(resource) := cache.listed.read() { f"{resource.name()}" } else { "" };
        log.warn(
            "a full cache refused an entry",
            .{ name, capacity = cache.capacity, file = site.file, line = site.line },
        );
    }
};

const Cache.touch := fn(cache: *mut Cache($K, $V), node: u32) {
    if node != cache.newest {
        cache.unlink(node);
        cache.link_newest(node);
    }
};

const Cache.link_newest := fn(cache: *mut Cache($K, $V), node: u32) {
    let nodes := cache.nodes.items;
    nodes[node].newer = NODE_NONE;
    nodes[node].older = cache.newest;
    if cache.newest == NODE_NONE {
        cache.oldest = node;
    } else {
        nodes[cache.newest].newer = node;
    }
    cache.newest = node;
};

const Cache.unlink := fn(cache: *mut Cache($K, $V), node: u32) {
    let nodes := cache.nodes.items;
    let newer := nodes[node].newer;
    let older := nodes[node].older;
    if newer == NODE_NONE {
        cache.newest = older;
    } else {
        nodes[newer].older = older;
    }
    if older == NODE_NONE {
        cache.oldest = newer;
    } else {
        nodes[older].newer = newer;
    }
};
