//! The arrays that hold a changing number of values: `DynamicArray` grows in an arena, `Fixed` holds up to a bound
//! inline. Both keep their values in one run, so everything in `std/slice` works on them.
//!
//! In the builds that measure, R-259, a list knows who made it, its peak and where it last grew: `growth()` reads that.
//! Elsewhere the fields are `void`, which has no size, and the functions that fill them are empty.
scope list;

const arena := scope "std/arena";
const convert := scope "std/convert";
const error := scope "std/error";
const io := scope "std/io";
const live := scope "std/live";
const storage := scope "std/memory";
const meta := scope "std/meta";
const indices := scope "std/index";
const text := scope "std/text";

/// The first growth's capacity, so a short list grows once.
const CAPACITY_FIRST: u64 = 16;

/// How many of its last growths a container remembers.
pub const GROWTHS_KEPT: u64 = 4;

/// How many values a container prints before it says how many more there are, as `debug.print` does, R-161.
pub const PRINTED_MAX: u64 = 16;

/// `T` in the builds that measure and `void` in the others. A default `.{}` fits both.
pub const Measured := fn(T: type) -> type {
    return if live.IS_MEASURING { T } else { void };
};

/// How a container came to its size.
pub const Growth := struct {
    /// Where it was created, or for one that began as `.{}` where it first grew.
    created: ?meta.Location = .none;
    /// The most values it held at once.
    count_peak: u64 = 0;
    growths: u64 = 0;
    /// The values all growths moved.
    moved: u64 = 0;
    /// How often a map closed its gaps in place instead of growing.
    packs: u64 = 0;
    /// Growths the arena refused, and the last of them.
    refusals: u64 = 0;
    refused: GrowthStep = .{};
    /// The last growths, growth `n` counted from 0 at `n % GROWTHS_KEPT`.
    steps: GrowthStep[GROWTHS_KEPT] = .{};
};

pub const GrowthStep := struct {
    site: ?meta.Location = .none;
    /// The values held then.
    count: u64 = 0;
    /// The capacity asked for.
    capacity: u64 = 0;
};

/// What `verify` found: the rule that does not hold and the value, slot or bucket it broke at.
pub const Broken := struct {
    rule: String;
    position: u64 = 0;
};

/// `T[]`. An element pointer dies with the growth that moves the values; an `Index(T)` survives it.
pub const DynamicArray := struct(T: type) {
    items: Slice(*mut T) = .{};
    capacity: u64 = 0;
    allocator: ?*mut arena.Arena = .none;
    /// Counts the changes of shape, so a walk notices one made under it.
    changes: u32 = 0;
    measured: Measured(Growth) = .{};
};

pub const DynamicArray.create := fn(memory: *mut arena.Arena, site: meta.Location = meta.caller()) -> DynamicArray($T) {
    let mut list: DynamicArray(T) = .{ allocator = memory };
    growth_create(&mut list.measured, site);
    return list;
};

/// Makes room for `capacity` values in all; every push up to there is then without a growth.
pub const DynamicArray.reserve := fn(
    list: *mut DynamicArray($T),
    capacity: u64,
    site: meta.Location = meta.caller(),
) -> Result(void, arena.OutOfMemory) {
    if capacity > list.capacity {
        @trace("std.list.grow") {
            let memory := if let .some(held) := list.allocator { held } else { context.allocator };
            let count := list.items.count;
            let old_run: Slice(*mut T) = .{ start = list.items.start, count = list.capacity };
            let .value(room) := memory.grow(old_run, count, capacity, site) else {
                growth_refuse(&mut list.measured, count, capacity, site);
                return .error(.out_of_memory);
            };
            list.items.start = room.start;
            list.capacity = capacity;
            list.allocator = memory;
            list.changes = list.changes +% 1;
            growth_step(&mut list.measured, count, capacity, site);
        }
    }
};

/// Fails with `.out_of_memory` also past the `u32.maximum` elements an `Index(T)` can name.
pub const DynamicArray.push := fn(
    list: *mut DynamicArray($T),
    item: T,
    site: meta.Location = meta.caller(),
) -> Result(indices.Index(T), arena.OutOfMemory) {
    let position := list.items.count;
    if position >= u32.maximum {
        return .error(.out_of_memory);
    }
    list.extend_by(1, site)!;
    list.items[position] = item;
    return .{ position = convert.truncate(u32, position) };
};

/// All of `values` or, when the arena is full, none of them.
pub const DynamicArray.append := fn(
    list: *mut DynamicArray($T),
    values: Slice(*T),
    site: meta.Location = meta.caller(),
) -> Result(void, arena.OutOfMemory) {
    let position := list.items.count;
    list.extend_by(values.count, site)!;
    elements_move(meta.element(list.items.start, position), values.start, values.count);
};

/// `position` may be the count, which pushes. Traps with kind `bounds` past it.
pub const DynamicArray.insert := fn(
    list: *mut DynamicArray($T),
    position: u64,
    item: T,
    site: meta.Location = meta.caller(),
) -> Result(void, arena.OutOfMemory) {
    let count := list.items.count;
    insert_check(position, count);
    list.extend_by(1, site)!;
    gap_open(list.items, position, count);
    list.items[position] = item;
};

pub const DynamicArray.pop := fn(list: *mut DynamicArray($T)) -> ?T {
    let count := list.items.count;
    if count == 0 {
        return .none;
    }
    let item := list.items[count - 1];
    list.truncate(count - 1);
    return .some(item);
};

/// Keeps the order of the rest; `remove_swap` is the O(1) form that does not.
pub const DynamicArray.remove := fn(list: *mut DynamicArray($T), position: u64) -> T {
    let item := list.items[position];
    list.remove_range(position .. position + 1);
    return item;
};

pub const DynamicArray.remove_range := fn(list: *mut DynamicArray($T), range: Range(u64)) {
    gap_close(list.items, range);
    list.truncate(list.items.count - (range.end - range.start));
};

/// Fills the hole with the last value.
pub const DynamicArray.remove_swap := fn(list: *mut DynamicArray($T), position: u64) -> T {
    let item := list.items[position];
    let last := list.items.count - 1;
    list.items[position] = list.items[last];
    list.truncate(last);
    return item;
};

/// Drops the values from `count` on; one at or past the held count changes nothing.
pub const DynamicArray.truncate := fn(list: *mut DynamicArray($T), count: u64) {
    if count < list.items.count {
        list.items.count = count;
        list.changes = list.changes +% 1;
    }
};

/// Keeps the capacity.
pub const DynamicArray.clear := fn(list: *mut DynamicArray($T)) {
    list.truncate(0);
};

pub const DynamicArray.retain := fn(list: *mut DynamicArray($T), $keep: fn(item: *T) -> b8) {
    list.truncate(elements_retain(list.items, keep));
};

pub const DynamicArray.copy := fn(
    list: *DynamicArray($T),
    memory: *mut arena.Arena,
    site: meta.Location = meta.caller(),
) -> Result(DynamicArray(T), arena.OutOfMemory) {
    let mut copied := DynamicArray(T).create(memory, site);
    copied.append(list.items, site)!;
    return copied;
};

/// Who made the list, its peak and its last growths, in the builds that measure.
pub const DynamicArray.growth := fn(list: *DynamicArray($T)) -> ?Growth {
    return growth_read(&list.measured);
};

/// Whether the list's own fields agree. A walk or an index never needs it; a test or an `#invariant` asks.
pub const DynamicArray.verify := fn(list: *DynamicArray($T)) -> Result(void, union { broken: Broken; }) {
    if list.items.count > list.capacity {
        return .error(.broken(.{ rule = "a list holds more than its capacity", position = list.items.count }));
    }
    if list.capacity > 0 and list.allocator is .none {
        return .error(.broken(.{ rule = "a list with storage has no allocator" }));
    }
};

/// `.{ 5, 3, 9 }`, the first `PRINTED_MAX` values.
pub const DynamicArray.format := fn(
    list: *DynamicArray($T),
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error)
requires T: Formattable
{
    items_write(out, list.walk(), list.items.count)!;
};

pub const DynamicArray.(_[_]) := fn(list: *DynamicArray($T), position: $I) -> *T
requires I: Integer
{
    return &list.items[position];
};

pub const DynamicArray.(_[_]) := fn(list: *mut DynamicArray($T), position: $I) -> *mut T
requires I: Integer
{
    return &mut list.items[position];
};

pub const DynamicArray.(_[_]) := fn(list: *DynamicArray($T), range: $R) -> Slice(*T)
requires R: Slicing
{
    return list.items[range];
};

pub const DynamicArray.(_[_]) := fn(list: *mut DynamicArray($T), range: $R) -> Slice(*mut T)
requires R: Slicing
{
    return list.items[range];
};

pub const DynamicArray.walk := fn(list: *DynamicArray($T)) -> Walk(*T) {
    return .{ items = list.items, changes = &list.changes, changes_expected = list.changes };
};

pub const DynamicArray.walk := fn(list: *mut DynamicArray($T)) -> Walk(*mut T) {
    return .{ items = list.items, changes = &list.changes, changes_expected = list.changes };
};

/// Grows to hold `added` more values and counts them in, unwritten: the caller writes every one before it reads it. The
/// result is the new slots; a pointer into the list from before is dead where the list grew. The read of a file or a
/// pipe straight into the list is the use: `truncate` takes back what the read did not fill.
pub const DynamicArray.extend_uninitialized := fn(
    list: *mut DynamicArray($T),
    added: u64,
    site: meta.Location = meta.caller(),
) -> Result(Slice(*mut T), arena.OutOfMemory) {
    let position := list.items.count;
    list.extend_by(added, site)!;
    return .value(list.items[position..]);
};

/// Grows to hold `added` more values and counts them in, unwritten: every caller writes them before it returns.
const DynamicArray.extend_by := fn(
    list: *mut DynamicArray($T),
    added: u64,
    site: meta.Location,
) -> Result(void, arena.OutOfMemory) {
    let needed := list.items.count + added;
    if needed > list.capacity {
        let doubled := if list.capacity == 0 { CAPACITY_FIRST } else { list.capacity * 2 };
        list.reserve(if needed > doubled { needed } else { doubled }, site)!;
    }
    list.items.count = needed;
    list.changes = list.changes +% 1;
    growth_peak(&mut list.measured, needed);
};

/// Up to `capacity` values inline, without an allocator. Copying one copies its values.
pub const Fixed := struct(T: type, capacity: u64) {
    /// The slots past `count` hold nothing, so a `T` needs no default.
    items: meta.storage(T, capacity) = meta.unwritten(meta.storage(T, capacity));
    count: u64 = 0;
    changes: u32 = 0;
    measured: Measured(Filling) = .{};
} requires count <= capacity;

/// How full an inline container came, in the builds that measure.
pub const Filling := struct {
    count_peak: u64 = 0;
    /// How often a value found no room, and where last.
    refusals: u64 = 0;
    refused: ?meta.Location = .none;
};

pub const Fixed.push := fn(
    list: *mut Fixed($T, $capacity),
    item: T,
    site: meta.Location = meta.caller(),
) -> Result(void, union { full; }) {
    if list.count == capacity {
        filling_refuse(&mut list.measured, site);
        return .error(.full);
    }
    list.slots()[list.count] = item;
    list.count_set(list.count + 1);
};

/// All of `values` or, when they do not fit, none of them.
pub const Fixed.append := fn(
    list: *mut Fixed($T, $capacity),
    values: Slice(*T),
    site: meta.Location = meta.caller(),
) -> Result(void, union { full; }) {
    if values.count > capacity - list.count {
        filling_refuse(&mut list.measured, site);
        return .error(.full);
    }
    let room: Slice(*mut T) = list.slots()[list.count..];
    elements_move(room.start, values.start, values.count);
    list.count_set(list.count + values.count);
};

/// `position` may be the count, which pushes. Traps with kind `bounds` past it.
pub const Fixed.insert := fn(
    list: *mut Fixed($T, $capacity),
    position: u64,
    item: T,
    site: meta.Location = meta.caller(),
) -> Result(void, union { full; }) {
    let count := list.count;
    insert_check(position, count);
    if count == capacity {
        filling_refuse(&mut list.measured, site);
        return .error(.full);
    }
    gap_open(list.slots(), position, count);
    list.slots()[position] = item;
    list.count_set(count + 1);
};

pub const Fixed.pop := fn(list: *mut Fixed($T, $capacity)) -> ?T {
    if list.count == 0 {
        return .none;
    }
    list.count_set(list.count - 1);
    return .some(list.slots()[list.count]);
};

/// Keeps the order of the rest; `remove_swap` is the O(1) form that does not.
pub const Fixed.remove := fn(list: *mut Fixed($T, $capacity), position: u64) -> T {
    let item := list[position];
    list.remove_range(position .. position + 1);
    return item;
};

pub const Fixed.remove_range := fn(list: *mut Fixed($T, $capacity), range: Range(u64)) {
    gap_close(list.view(), range);
    list.count_set(list.count - (range.end - range.start));
};

/// Fills the hole with the last value.
pub const Fixed.remove_swap := fn(list: *mut Fixed($T, $capacity), position: u64) -> T {
    let item := list[position];
    list.slots()[position] = list.slots()[list.count - 1];
    list.count_set(list.count - 1);
    return item;
};

pub const Fixed.truncate := fn(list: *mut Fixed($T, $capacity), count: u64) {
    if count < list.count {
        list.count_set(count);
    }
};

pub const Fixed.clear := fn(list: *mut Fixed($T, $capacity)) {
    list.truncate(0);
};

pub const Fixed.retain := fn(list: *mut Fixed($T, $capacity), $keep: fn(item: *T) -> b8) {
    list.truncate(elements_retain(list.view(), keep));
};

const Fixed.slots := fn(list: *Fixed($T, $capacity)) -> Slice(*T) {
    return .{ start = meta.storage_start(&list.items), count = capacity };
};

const Fixed.slots := fn(list: *mut Fixed($T, $capacity)) -> Slice(*mut T) {
    return .{ start = meta.storage_start(&mut list.items), count = capacity };
};

/// The held values, without the unused slots.
pub const Fixed.view := fn(list: *Fixed($T, $capacity)) -> Slice(*T) {
    return list.slots()[0 .. list.count];
};

pub const Fixed.view := fn(list: *mut Fixed($T, $capacity)) -> Slice(*mut T) {
    return list.slots()[0 .. list.count];
};

pub const Fixed.(_[_]) := fn(list: *Fixed($T, $capacity), position: $I) -> *T
requires I: Integer
{
    return &list.view()[position];
};

pub const Fixed.(_[_]) := fn(list: *mut Fixed($T, $capacity), position: $I) -> *mut T
requires I: Integer
{
    return &mut list.view()[position];
};

pub const Fixed.walk := fn(list: *Fixed($T, $capacity)) -> Walk(*T) {
    return .{ items = list.view(), changes = &list.changes, changes_expected = list.changes };
};

pub const Fixed.walk := fn(list: *mut Fixed($T, $capacity)) -> Walk(*mut T) {
    return .{ items = list.view(), changes = &list.changes, changes_expected = list.changes };
};

/// The peak and the refusals, in the builds that measure.
pub const Fixed.filling := fn(list: *Fixed($T, $capacity)) -> ?Filling {
    return filling_read(&list.measured);
};

/// `.{ 5, 3, 9 }`, the first `PRINTED_MAX` values.
pub const Fixed.format := fn(
    list: *Fixed($T, $capacity),
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error)
requires T: Formattable
{
    items_write(out, list.walk(), list.count)!;
};

const Fixed.count_set := fn(list: *mut Fixed($T, $capacity), count: u64) {
    list.count = count;
    list.changes = list.changes +% 1;
    filling_peak(&mut list.measured, count);
};

/// A walk over the values of a list, `P` being `*T` or `*mut T`. A list that changes shape under it traps.
pub const Walk := struct(P: type) {
    items: Slice(P);
    position: u64 = 0;
    changes: *u32;
    changes_expected: u32;
} requires meta.kind(P) is .pointer;

pub const Walk.Item := P;

pub const Walk.next := fn(walk: *mut Walk($P)) -> ?P {
    assert *walk.changes == walk.changes_expected;
    if walk.position == walk.items.count {
        return .none;
    }
    let item := meta.element(walk.items.start, walk.position);
    walk.position += 1;
    return .some(item);
};

pub const Walk.walk := fn(walk: Walk($P)) -> Walk(P) {
    return walk;
};

/// Copies `count` elements between two runs that do not overlap, with one `memcpy`, `std/memory`.
const elements_move := fn(target: *mut $T, source: *T, count: u64) {
    storage.copy(Slice(*mut T).{ start = target, count }, Slice(*T).{ start = source, count });
};

const insert_check := fn(position: u64, count: u64) {
    if position > count {
        meta.trap(.bounds, f"insertion at {position} past count {count}");
    }
};

/// Moves the values from `position` to `count` up by one, leaving the slot at `position` free to write.
const gap_open := fn(items: Slice(*mut $T), position: u64, count: u64) {
    storage.move(items, position .. count, position + 1);
};

/// Moves the values behind `range` down over it.
const gap_close := fn(items: Slice(*mut $T), range: Range(u64)) {
    if range.start > range.end or range.end > items.count {
        meta.trap(.bounds, f"range {range.start}..{range.end} past count {items.count}");
    }
    storage.move(items, range.end .. items.count, range.start);
};

/// Moves the values `keep` accepts to the front, in order, and returns how many there are.
const elements_retain := fn(items: Slice(*mut $T), $keep: fn(item: *T) -> b8) -> u64 {
    let mut kept: u64 = 0;
    for position in 0 .. items.count {
        if keep(&items[position]) {
            if kept != position {
                items[kept] = items[position];
            }
            kept += 1;
        }
    }
    return kept;
};

// What the containers of `std` share to be seen by. Each pair is one function over a measured field and the same over
// `void`, which a build that does not measure calls and which does nothing.

pub const growth_create := fn(growth: *mut Growth, site: meta.Location) {
    growth.created = .some(site);
};

pub const growth_create := fn(_: *mut void, _: meta.Location) {};

pub const growth_peak := fn(growth: *mut Growth, count: u64) {
    if count > growth.count_peak {
        growth.count_peak = count;
    }
};

pub const growth_peak := fn(_: *mut void, _: u64) {};

pub const growth_step := fn(growth: *mut Growth, count: u64, capacity: u64, site: meta.Location) {
    if growth.created is .none {
        growth.created = .some(site);
    }
    growth.steps[growth.growths % GROWTHS_KEPT] = .{ site = .some(site), count, capacity };
    growth.growths += 1;
    growth.moved += count;
};

pub const growth_step := fn(_: *mut void, _: u64, _: u64, _: meta.Location) {};

pub const growth_refuse := fn(growth: *mut Growth, count: u64, capacity: u64, site: meta.Location) {
    growth.refusals += 1;
    growth.refused = .{ site = .some(site), count, capacity };
};

pub const growth_refuse := fn(_: *mut void, _: u64, _: u64, _: meta.Location) {};

pub const growth_pack := fn(growth: *mut Growth) {
    growth.packs += 1;
};

pub const growth_pack := fn(_: *mut void) {};

pub const growth_read := fn(growth: *Growth) -> ?Growth {
    return .some(*growth);
};

pub const growth_read := fn(_: *void) -> ?Growth {
    return .none;
};

pub const filling_peak := fn(filling: *mut Filling, count: u64) {
    if count > filling.count_peak {
        filling.count_peak = count;
    }
};

pub const filling_peak := fn(_: *mut void, _: u64) {};

pub const filling_refuse := fn(filling: *mut Filling, site: meta.Location) {
    filling.refusals += 1;
    filling.refused = .some(site);
};

pub const filling_refuse := fn(_: *mut void, _: meta.Location) {};

pub const filling_read := fn(filling: *Filling) -> ?Filling {
    return .some(*filling);
};

pub const filling_read := fn(_: *void) -> ?Filling {
    return .none;
};

/// `created at src/main.nl:4:20, peak 900, 3 growths moved 112: at src/main.nl:9:11 from 512 to 1024`, the last growth.
pub const Growth.format := fn(growth: *Growth, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    if let .some(site) := growth.created {
        out.write("created at ")!;
        site_write(out, site)!;
        out.write(", ")!;
    }
    out.write(f"peak {growth.count_peak}, {growth.growths} growths moved {growth.moved}")!;
    if growth.packs > 0 {
        out.write(f", {growth.packs} packs")!;
    }
    if growth.growths > 0 {
        out.write(": ")!;
        growth.steps[(growth.growths - 1) % GROWTHS_KEPT].write(out)!;
    }
    if growth.refusals > 0 {
        out.write(f", {growth.refusals} refused: ")!;
        growth.refused.write(out)!;
    }
};

const GrowthStep.write := fn(step: *GrowthStep, out: *mut io.Writer) -> Result(void, error.Error) {
    if let .some(site) := step.site {
        out.write("at ")!;
        site_write(out, site)!;
        out.write(" ")!;
    }
    out.write(f"from {step.count} values to room for {step.capacity}")!;
};

pub const site_write := fn(out: *mut io.Writer, site: meta.Location) -> Result(void, error.Error) {
    out.write(f"{site.file}:{site.line}:{site.column}")!;
};

/// Writes the first `PRINTED_MAX` of the `count` values `values` walks, as `.{ a, b, ... 3 more }`.
pub const items_write := fn(out: *mut io.Writer, values: $W, count: u64) -> Result(void, error.Error) {
    if count == 0 {
        out.write(".{}")!;
    } else {
        let mut printed: u64 = 0;
        for:values value in values {
            if printed == PRINTED_MAX {
                break values;
            }
            out.write(if printed == 0 { ".{ " } else { ", " })!;
            item_write(out, value)!;
            printed += 1;
        }
        if count > printed {
            out.write(f", ... {count - printed} more")!;
        }
        out.write(" }")!;
    }
};

/// A text in quotes, so one that holds a comma stays one value, and anything else as a hole prints it.
pub const item_write := fn(out: *mut io.Writer, value: $T) -> Result(void, error.Error)
requires T: Formattable
{
    out.write(if T == String { f"{value:?}" } else { f"{value}" })!;
};
