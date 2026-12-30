//! `Map(K, V)`, a hash table that iterates in insertion order. The entries stand in one run in that order, a removed
//! one as a gap until the run is next packed, and open addressing over 8-byte buckets finds them.
//!
//! `numbers()` measures the table as it stands, in every build, and `growth()` tells who made it and where it grew, in
//! the builds that measure. The order never depends on the hash key, which decides only where a key is filed.
//!
//! Keys may come from anyone: they are hashed by SipHash-1-3 under `context.hash_key`, which nobody outside knows, so
//! none can be chosen to collide. A map whose keys the program makes itself is faster with `hashing = .fast`;
//! `hash.Hashing` has the numbers.
//!
//! ```nya
//! let mut sessions := map.Map(String, Session).create(memory);
//! let mut places := map.Map(u32, Place).create(.{ memory = .some(memory), hashing = .fast });
//! ```
scope map;

const arena := scope "std/arena";
const convert := scope "std/convert";
const error := scope "std/error";
const hash := scope "std/hash";
const io := scope "std/io";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const meta := scope "std/meta";
const storage := scope "std/memory";
const text := scope "std/text";

const CAPACITY_FIRST: u64 = 8;

/// Past it `put` fails with `.out_of_memory`: it keeps a bucket's home, a product with the bucket count, inside a
/// `u64`.
const CAPACITY_MAX: u64 = 1 << 31;

/// A search this long, in a table at most three quarters full, says that the keys' `hash` spreads them badly.
const PROBE_SUSPICIOUS: u64 = 128;

const BUCKET_EMPTY: u32 = u32.maximum;

/// A pointer to a value lives until the next insertion.
pub const Map := struct(K: type, V: type) {
    entries: list.DynamicArray(Entry(K, V)) = .{};
    buckets: Slice(*mut Bucket) = .{};
    count: u64 = 0;
    /// Where the map was created, hashed.
    site: u64 = 0;
    /// Fixed once the map holds an entry.
    hashing: hash.Hashing = .keyed;
    /// `context.hash_key` as the last growth found it, with the creation site mixed in.
    hash_key: (u64, u64) = (0, 0);
} requires K: Hashable + Equatable;

/// A removed entry stands as a gap until the run is packed: its fingerprint is `FINGERPRINT_GAP`, a value no key is given.
const Entry := struct(K: type, V: type) {
    key: K;
    value: V;
    fingerprint: u32;
};

const FINGERPRINT_GAP: u32 = 4294967295;

const entry_is_live := fn(entry: *Entry($K, $V)) -> b8 {
    return entry.fingerprint != FINGERPRINT_GAP;
};

const Bucket := struct {
    entry: u32 = BUCKET_EMPTY;
    fingerprint: u32 = 0;
};

pub const MapOptions := struct {
    memory: ?*mut arena.Arena = .none;
    /// `.fast` is unsafe for keys that a stranger can choose, `hash.Hashing`.
    hashing: hash.Hashing = .keyed;
};

pub const Map.create := fn(options: MapOptions, site: meta.Location = meta.caller()) -> Map($K, $V) {
    let mut map: Map(K, V) = .{ site = hash.of(site), hashing = options.hashing };
    map.entries.allocator = options.memory;
    list.growth_create(&mut map.entries.measured, site);
    return map;
};

pub const Map.create := fn(memory: *mut arena.Arena, site: meta.Location = meta.caller()) -> Map($K, $V) {
    return Map(K, V).create(.{ memory = .some(memory) }, site);
};

/// Makes room for `capacity` entries in all: until one is removed, inserting up to there allocates nothing.
pub const Map.reserve := fn(
    map: *mut Map($K, $V),
    capacity: u64,
    site: meta.Location = meta.caller(),
) -> Result(void, arena.OutOfMemory) {
    if capacity > map.entries.capacity {
        map.grow(capacity, site)!;
    }
};

/// Overwrites the value of a key the map holds, which keeps its place in the order. The key is hashed once, and a new
/// one has its value written once.
pub const Map.put := fn(
    map: *mut Map($K, $V),
    key: K,
    value: V,
    site: meta.Location = meta.caller(),
) -> Result(void, arena.OutOfMemory) {
    let ensured := map.ensure(key, value, site)!;
    if not ensured.is_new {
        *ensured.value = value;
    }
};

pub const Map.get := fn(map: *Map($K, $V), key: K) -> ?V {
    let .some(bucket) := map.bucket_find(&key) else {
        return .none;
    };
    return .some(map.entries.items[map.buckets[bucket].entry].value);
};

/// Where the value of `key` stands, `.none` where the map holds none: one hash and one search, and no copy of the value,
/// so it is the lookup for a value that is read in place or updated. The pointer lives until the next insertion.
pub const Map.get_pointer := fn(map: *Map($K, $V), key: K) -> ?*V {
    let .some(bucket) := map.bucket_find(&key) else {
        return .none;
    };
    let entry: *Entry(K, V) = &map.entries.items[map.buckets[bucket].entry];
    return .some(&entry.value);
};

pub const Map.get_pointer := fn(map: *mut Map($K, $V), key: K) -> ?*mut V {
    let .some(bucket) := map.bucket_find(&key) else {
        return .none;
    };
    return .some(&mut map.entries.items[map.buckets[bucket].entry].value);
};

/// The value of `key`, inserted as `default` first where the map holds none. Traps with kind `out_of_memory` when the
/// insertion fails; `ensure` is the form that returns the failure.
@allocates
pub const Map.get_or_put := fn(
    map: *mut Map($K, $V),
    key: K,
    default: V,
    site: meta.Location = meta.caller(),
) -> *mut V {
    return map.ensure_or_trap(key, default, site).value;
};

/// What `ensure` found or made: where the value stands, and whether the key was new, so that a caller writes the value
/// of a key that was there and leaves the one it has just made.
pub const Ensured := struct(V: type) {
    value: *mut V;
    is_new: b8;
};

/// The value of `key`, inserted as `default` first where the map holds none, and whether it was inserted. The key is
/// hashed once. The pointer lives until the next insertion. Fails with `.out_of_memory` where the map cannot grow.
pub const Map.ensure := fn(
    map: *mut Map($K, $V),
    key: K,
    default: V,
    site: meta.Location = meta.caller(),
) -> Result(Ensured(V), arena.OutOfMemory) {
    let hash_key := map.hash_key;
    let mut fingerprint: u32 = 0;
    if map.count > 0 {
        fingerprint = map.fingerprint(&key);
        if let .some(bucket) := map.bucket_find_hashed(&key, fingerprint) {
            return .value(.{ value = &mut map.entries.items[map.buckets[bucket].entry].value, is_new = false });
        }
    }
    let held := map.entries.items.count;
    if held == map.entries.capacity {
        // A quarter of gaps is room enough: packing then costs less than the insertions that filled it.
        if held > 0 and held - map.count >= (held + 3) >> 2 {
            map.pack();
            list.growth_pack(&mut map.entries.measured);
        } else {
            map.grow(if held == 0 { CAPACITY_FIRST } else { held * 2 }, site)!;
        }
    }
    // An empty map has not hashed the key yet, and a growth files the keys again under the context's key where it
    // differs from the map's, so the hash made above holds only if neither happened.
    if map.count == 0 or map.hash_key != hash_key {
        fingerprint = map.fingerprint(&key);
    }
    let position := convert.truncate(u32, map.entries.items.count);
    _ = map.entries.push(.{ key, value = default, fingerprint }, site)!;
    bucket_insert(map.buckets, .{ entry = position, fingerprint });
    map.count += 1;
    return .value(.{ value = &mut map.entries.items[position].value, is_new = true });
};

pub const Map.contains := fn(map: *Map($K, $V), key: K) -> b8 {
    return map.bucket_find(&key) is .some(_);
};

pub const Map.remove := fn(map: *mut Map($K, $V), key: K) -> ?V {
    let .some(bucket) := map.bucket_find(&key) else {
        return .none;
    };
    let entry := &mut map.entries.items[map.buckets[bucket].entry];
    let value := entry.value;
    entry.fingerprint = FINGERPRINT_GAP;
    bucket_remove(map.buckets, bucket);
    map.count -= 1;
    map.entries.changes = map.entries.changes +% 1;
    map.trim_gaps();
    return .some(value);
};

/// Drops the entries `keep` rejects. An entry is what a walk yields, the key and the value. A map that rejects nothing
/// is only read; one that rejects a few unfiles each of them; one that rejects more than an eighth of its entries is
/// packed once at the end, which files all of them anew.
pub const Map.retain := fn(map: *mut Map($K, $V), $keep: fn(entry: (*K, *V)) -> b8) {
    let unfile_max := (map.entries.items.count >> 3) + 1;
    let mut rejected_count: u64 = 0;
    for position in 0 .. map.entries.items.count {
        let entry := &mut map.entries.items[position];
        if not entry_is_live(entry) or keep((&entry.key, &entry.value)) {
            continue;
        }
        if rejected_count < unfile_max {
            bucket_remove(map.buckets, bucket_find_entry(map.buckets, entry.fingerprint, position));
        }
        entry.fingerprint = FINGERPRINT_GAP;
        map.count -= 1;
        rejected_count += 1;
    }
    if rejected_count == 0 {
        return;
    }
    if rejected_count > unfile_max {
        map.pack();
        return;
    }
    map.entries.changes = map.entries.changes +% 1;
    map.trim_gaps();
};

/// Keeps the capacity. A map that holds few entries unfiles each of them, one that holds many fills the buckets once,
/// so a map cleared every frame costs what it holds and not what it once held.
pub const Map.clear := fn(map: *mut Map($K, $V)) {
    if map.count > 0 and map.count <= map.buckets.count >> 4 {
        for position in 0 .. map.entries.items.count {
            let entry := &map.entries.items[position];
            if entry_is_live(entry) {
                bucket_remove(map.buckets, bucket_find_entry(map.buckets, entry.fingerprint, position));
            }
        }
    } else if map.count > 0 {
        let empty: Bucket = .{};
        storage.fill(map.buckets, empty);
    }
    map.entries.clear();
    map.count = 0;
};

pub const Map.copy := fn(
    map: *Map($K, $V),
    memory: *mut arena.Arena,
    site: meta.Location = meta.caller(),
) -> Result(Map(K, V), arena.OutOfMemory) {
    let mut copied := Map(K, V).create(.{ memory = .some(memory), hashing = map.hashing }, site);
    copied.reserve(map.count, site)!;
    if map.count == map.entries.items.count {
        copied.entries.append(map.entries.items, site)!;
    } else {
        for entry in map.entries.items {
            if entry_is_live(entry) {
                _ = copied.entries.push(*entry, site)!;
            }
        }
    }
    copied.count = map.count;
    // The keys keep their fingerprints, and no key is hashed, unless the context's key has changed since the original
    // was last grown.
    let is_rekeyed := copied.hash_key != map.hash_key;
    for position in 0 .. copied.entries.items.count {
        let entry := &mut copied.entries.items[position];
        if is_rekeyed {
            entry.fingerprint = copied.fingerprint(&entry.key);
        }
        bucket_insert(copied.buckets, .{ entry = convert.truncate(u32, position), fingerprint = entry.fingerprint });
    }
    return copied;
};

/// The table as it stands. Counting a step for every bucket a search reads, one that finds its key at home takes 1.
pub const Numbers := struct {
    count: u64 = 0;
    /// The entries there is room for, gaps included.
    capacity: u64 = 0;
    /// Removed entries not yet packed away.
    gaps: u64 = 0;
    buckets: u64 = 0;
    /// The share of the buckets in use, at most three quarters.
    load: f64 = 0.0;
    probe_longest: u64 = 0;
    probe_average: f64 = 0.0;
};

/// Measures by going over every bucket, which costs what a walk does.
pub const Map.numbers := fn(map: *Map($K, $V)) -> Numbers {
    let mut numbers: Numbers = .{
        count = map.count,
        capacity = map.entries.capacity,
        gaps = map.entries.items.count - map.count,
        buckets = map.buckets.count,
    };
    if map.count == 0 {
        return numbers;
    }
    let mut steps: u64 = 0;
    for position in 0 .. map.buckets.count {
        let bucket := map.buckets[position];
        if bucket.entry != BUCKET_EMPTY {
            let home := bucket_home(bucket.fingerprint, map.buckets.count);
            let probe := bucket_distance(home, position, map.buckets.count) + 1;
            steps += probe;
            if probe > numbers.probe_longest {
                numbers.probe_longest = probe;
            }
        }
    }
    let count := convert.round_nearest(f64, map.count);
    numbers.load = count / convert.round_nearest(f64, map.buckets.count);
    numbers.probe_average = convert.round_nearest(f64, steps) / count;
    return numbers;
};

/// `900 of 1024 entries, 12 gaps, load 0.66, probes 1.9 on average and 11 at most`
pub const Numbers.format := fn(numbers: *Numbers, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(f"{numbers.count} of {numbers.capacity} entries, {numbers.gaps} gaps, load {numbers.load:.2}, ")!;
    out.write(f"probes {numbers.probe_average:.1} on average and {numbers.probe_longest} at most")!;
};

/// Who made the map, the most entries it stored, gaps included, and its last growths, in the builds that measure.
pub const Map.growth := fn(map: *Map($K, $V)) -> ?list.Growth {
    return map.entries.growth();
};

/// Whether every entry is found by its key, once, and nothing else is.
pub const Map.verify := fn(map: *Map($K, $V)) -> Result(void, union { broken: list.Broken; }) {
    map.entries.verify()!;
    let mut filed_count: u64 = 0;
    for bucket in map.buckets {
        if bucket.entry != BUCKET_EMPTY {
            filed_count += 1;
            if u64.(bucket.entry) >= map.entries.items.count {
                return .error(.broken(.{ rule = "a bucket names no entry of its map", position = u64.(bucket.entry) }));
            }
        }
    }
    if filed_count != map.count {
        return .error(.broken(.{ rule = "a map has not one bucket for each entry", position = filed_count }));
    }
    if map.count > 0 and filed_count >= map.buckets.count {
        return .error(.broken(.{ rule = "a map has no empty bucket to end a search at", position = filed_count }));
    }
    let mut live_count: u64 = 0;
    for position in 0 .. map.entries.items.count {
        let entry := &map.entries.items[position];
        if entry_is_live(entry) {
            live_count += 1;
            if entry.fingerprint != map.fingerprint(&entry.key) {
                return .error(.broken(.{ rule = "a key no longer hashes as when it was inserted", position }));
            }
            let .some(bucket) := map.bucket_find(&entry.key) else {
                return .error(.broken(.{ rule = "an entry is not found by its key", position }));
            };
            if u64.(map.buckets[bucket].entry) != position {
                return .error(.broken(.{ rule = "a key stands in a map twice", position }));
            }
        }
    }
    if live_count != map.count {
        return .error(.broken(.{ rule = "a map counts other than the entries it holds", position = live_count }));
    }
};

/// `.{ "the" = 3, "cat" = 1 }`, the first `list.PRINTED_MAX` entries in order.
pub const Map.format := fn(map: *Map($K, $V), out: *mut io.Writer, _: text.Options) -> Result(void, error.Error)
requires K: Formattable and V: Formattable
{
    if map.count == 0 {
        out.write(".{}")!;
    } else {
        let mut printed: u64 = 0;
        for:entries (key, value) in map {
            if printed == list.PRINTED_MAX {
                break entries;
            }
            out.write(if printed == 0 { ".{ " } else { ", " })!;
            list.item_write(out, *key)!;
            if V != void {
                out.write(" = ")!;
                list.item_write(out, *value)!;
            }
            printed += 1;
        }
        if map.count > printed {
            out.write(f", ... {map.count - printed} more")!;
        }
        out.write(" }")!;
    }
};

pub const Map.(_[_]) := fn(map: *Map($K, $V), key: K) -> ?V {
    return map.get(key);
};

@allocates
pub const Map.(_[_] = _) := fn(map: *mut Map($K, $V), key: K, value: V, site: meta.Location = meta.caller()) {
    let ensured := map.ensure_or_trap(key, value, site);
    if not ensured.is_new {
        *ensured.value = value;
    }
};

pub const Map.walk := fn(map: *Map($K, $V)) -> Walk(K, V) {
    return .{ entries = map.entries.walk() };
};

pub const Map.walk := fn(map: *mut Map($K, $V)) -> WalkMut(K, V) {
    return .{ entries = map.entries.walk() };
};

/// The entries in insertion order. Inserting or removing during the walk traps; writing a value does not.
pub const Walk := struct(K: type, V: type) {
    entries: list.Walk(*Entry(K, V));
};

pub const Walk.Item := (*K, *V);

pub const Walk.next := fn(walk: *mut Walk($K, $V)) -> ?(*K, *V) {
    while let .some(entry) := walk.entries.next() limit none {
        if entry_is_live(entry) {
            return .some((&entry.key, &entry.value));
        }
    }
    return .none;
};

pub const Walk.walk := fn(walk: Walk($K, $V)) -> Walk(K, V) {
    return walk;
};

pub const WalkMut := struct(K: type, V: type) {
    entries: list.Walk(*mut Entry(K, V));
};

pub const WalkMut.Item := (*K, *mut V);

pub const WalkMut.next := fn(walk: *mut WalkMut($K, $V)) -> ?(*K, *mut V) {
    while let .some(entry) := walk.entries.next() limit none {
        if entry_is_live(entry) {
            return .some((&entry.key, &mut entry.value));
        }
    }
    return .none;
};

pub const WalkMut.walk := fn(walk: WalkMut($K, $V)) -> WalkMut(K, V) {
    return walk;
};

/// `ensure`, trapping with kind `out_of_memory` where it fails.
const Map.ensure_or_trap := fn(map: *mut Map($K, $V), key: K, default: V, site: meta.Location) -> Ensured(V) {
    return switch map.ensure(key, default, site) {
        case .value(ensured): { ensured };
        case .error(.out_of_memory): { meta.trap(.out_of_memory, f"a map of {map.count} entries could not grow") };
    };
};

/// Moves the map into room for `capacity` entries and drops the gaps. A failure leaves the map as it was.
const Map.grow := fn(map: *mut Map($K, $V), capacity: u64, site: meta.Location) -> Result(void, arena.OutOfMemory) {
    let held := map.entries.items.count;
    if capacity > CAPACITY_MAX {
        list.growth_refuse(&mut map.entries.measured, held, capacity, site);
        return .error(.out_of_memory);
    }
    @trace("std.map.grow") {
        let memory := if let .some(given) := map.entries.allocator { given } else { context.allocator };
        // At most three quarters full, so every search meets an empty bucket.
        // `pack` below files every bucket, so none needs the fill of `push_slice`.
        let .value(buckets) := memory.push_uninitialized(Bucket, capacity + capacity / 3 + 1, site) else {
            list.growth_refuse(&mut map.entries.measured, held, capacity, site);
            return .error(.out_of_memory);
        };
        map.entries.reserve(capacity, site)!;
        map.buckets = buckets;
        // Another one than before for a new map, and for one built at compile time, whose key anyone can read.
        let hash_key := (context.hash_key.0 ^ map.site, context.hash_key.1);
        if map.hash_key != hash_key {
            map.hash_key = hash_key;
            for entry in map.entries.items {
                // A removed key may point to what is gone.
                if entry_is_live(entry) {
                    entry.fingerprint = map.fingerprint(&entry.key);
                }
            }
        }
        map.pack();
    }
    if live.IS_MEASURING {
        let numbers := map.numbers();
        if numbers.probe_longest > PROBE_SUSPICIOUS {
            log.warn("a map hashes its keys badly", .{ numbers, file = site.file, line = site.line });
        }
    }
};

/// Closes the gaps in the entries and files every one of them anew.
const Map.pack := fn(map: *mut Map($K, $V)) {
    if map.entries.items.count != map.count {
        map.entries.retain(fn(entry) entry_is_live(entry));
    }
    let empty: Bucket = .{};
    storage.fill(map.buckets, empty);
    for position in 0 .. map.entries.items.count {
        let fingerprint := map.entries.items[position].fingerprint;
        bucket_insert(map.buckets, .{ entry = convert.truncate(u32, position), fingerprint });
    }
};

/// Gives back the room of the removed entries that end the run, as `remove` does.
const Map.trim_gaps := fn(map: *mut Map($K, $V)) {
    let mut held := map.entries.items.count;
    while held > 0 and not entry_is_live(&map.entries.items[held - 1]) limit none {
        held -= 1;
    }
    map.entries.truncate(held);
};

/// Never `FINGERPRINT_GAP`: a key that hashes to it is filed as the value before it, which only costs a key comparison.
const Map.fingerprint := fn(map: *Map($K, $V), key: *K) -> u32 {
    let fingerprint := convert.truncate(
        u32,
        switch map.hashing {
            case .keyed: { hash.of_keyed(key, map.hash_key) };
            case .fast: { hash.of_seeded(key, map.hash_key.0) };
        },
    );
    return if fingerprint == FINGERPRINT_GAP { FINGERPRINT_GAP - 1 } else { fingerprint };
};

const Map.bucket_find := fn(map: *Map($K, $V), key: *K) -> ?u64 {
    if map.count == 0 {
        return .none;
    }
    return map.bucket_find_hashed(key, map.fingerprint(key));
};

/// `bucket_find` for a key whose fingerprint is known, in a map that holds an entry, so that it has buckets.
const Map.bucket_find_hashed := fn(map: *Map($K, $V), key: *K, fingerprint: u32) -> ?u64 {
    let mut position := bucket_home(fingerprint, map.buckets.count);
    while map.buckets[position].entry != BUCKET_EMPTY limit none {
        let bucket := map.buckets[position];
        if bucket.fingerprint == fingerprint and map.entries.items[bucket.entry].key == *key {
            return .some(position);
        }
        position = bucket_after(position, map.buckets.count);
    }
    return .none;
};

const bucket_insert := fn(buckets: Slice(*mut Bucket), bucket: Bucket) {
    let mut position := bucket_home(bucket.fingerprint, buckets.count);
    while buckets[position].entry != BUCKET_EMPTY limit none {
        position = bucket_after(position, buckets.count);
    }
    buckets[position] = bucket;
};

/// Where the bucket of the entry at `position` stands, which files it under `fingerprint`: no key is compared. The
/// entry must be filed.
const bucket_find_entry := fn(buckets: Slice(*Bucket), fingerprint: u32, position: u64) -> u64 {
    let mut found := bucket_home(fingerprint, buckets.count);
    while u64.(buckets[found].entry) != position limit none {
        found = bucket_after(found, buckets.count);
    }
    return found;
};

/// Empties the bucket at `removed` and shifts back those a search would no longer reach over the hole.
const bucket_remove := fn(buckets: Slice(*mut Bucket), removed: u64) {
    let mut hole := removed;
    let mut position := bucket_after(removed, buckets.count);
    while buckets[position].entry != BUCKET_EMPTY limit none {
        let home := bucket_home(buckets[position].fingerprint, buckets.count);
        let to_hole := bucket_distance(hole, position, buckets.count);
        if bucket_distance(home, position, buckets.count) >= to_hole {
            buckets[hole] = buckets[position];
            hole = position;
        }
        position = bucket_after(position, buckets.count);
    }
    buckets[hole] = .{};
};

/// Spreads the fingerprint over any count of buckets by its high bits, without a division.
const bucket_home := fn(fingerprint: u32, count: u64) -> u64 {
    return (u64.(fingerprint) * count) >> 32;
};

const bucket_after := fn(position: u64, count: u64) -> u64 {
    return if position + 1 == count { 0 } else { position + 1 };
};

const bucket_distance := fn(from: u64, to: u64, count: u64) -> u64 {
    return if to >= from { to - from } else { to + count - from };
};
