//! Free algorithms over `Slice`, so over every array and list: order, search, comparison and splitting. None allocates,
//! but the stable sort that is given a scratch arena, which it gives back.
//! A comparator `less` answers whether `left` stands before `right`, so equal elements answer `false` both ways.
scope slice;

const arena := scope "std/arena";
const math := scope "std/math";
const meta := scope "std/meta";
const storage := scope "std/memory";

/// Runs this short are sorted by insertion.
const INSERTION_COUNT: u64 = 20;

/// The most halvings a `u64` count allows, so the bound of every recursion on the smaller half.
const HALVINGS_MAX: u64 = 64;

/// A slice of count 1 over one value.
pub const of_one := fn(value: *$T) -> Slice(*T) {
    return .{ start = value, count = 1 };
};

pub const of_one := fn(value: *mut $T) -> Slice(*mut T) {
    return .{ start = value, count = 1 };
};

/// Stable. With a `scratch` arena it merges through room for half the values, which it takes under a mark of its own
/// and gives back: O(n log n) moves, where an arena that is not given, or one that refuses, leaves the merge in place,
/// O(n log² n) moves at worst.
pub const sort := fn(values: Slice(*mut $T), scratch: ?*mut arena.Arena = .none)
requires T: Ordered
{
    sort_by(values, (_ < _), scratch);
};

pub const sort_by := fn(
    values: Slice(*mut $T),
    $less: fn(left: *T, right: *T) -> b8,
    scratch: ?*mut arena.Arena = .none,
) {
    let .some(memory) := scratch else {
        sort_in_place(values, less);
        return;
    };
    if values.count <= INSERTION_COUNT {
        sort_insertion(values, less);
        return;
    }
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    let .value(buffer) := memory.push_uninitialized(T, (values.count >> 1) + 1) else {
        sort_in_place(values, less);
        return;
    };
    sort_buffered(values, buffer, less);
};

/// Sorts by the key `key` makes of each value, stably, the key of each made once. A sort by `sort_by` over a derived
/// key makes it twice for each comparison; this one keeps the keys and sorts the positions by them, in `scratch`, which
/// it gives back. Fails with `.out_of_memory` where `scratch` cannot hold a key, a position and a copy of each value.
pub const sort_by_key := fn(
    values: Slice(*mut $T),
    $key: fn(value: *T) -> $K,
    scratch: *mut arena.Arena,
) -> Result(void, arena.OutOfMemory)
requires K: Ordered
{
    let count := values.count;
    if count < 2 {
        return;
    }
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    let keys := scratch.push_uninitialized(K, count)!;
    let order := scratch.push_uninitialized(u64, count)!;
    for position in 0 .. count {
        keys[position] = key(&values[position]);
        order[position] = position;
    }
    sort_by(order, fn[keys](left, right) keys[*left] < keys[*right], .some(scratch));
    let held := scratch.push_uninitialized(T, count)!;
    storage.copy(held, values);
    for position in 0 .. count {
        values[position] = held[order[position]];
    }
};

/// In place and faster than `sort`, equal elements in any order. O(n log n) at worst.
pub const sort_unstable := fn(values: Slice(*mut $T))
requires T: Ordered
{
    sort_unstable_by(values, (_ < _));
};

pub const sort_unstable_by := fn(values: Slice(*mut $T), $less: fn(left: *T, right: *T) -> b8) {
    let mut splits_left: u64 = 0;
    let mut halved := values.count;
    while halved > 0 limit iterations HALVINGS_MAX {
        halved >>= 1;
        splits_left += 2;
    }
    sort_quick(values, splits_left, less);
};

pub const is_sorted := fn(values: Slice(*$T)) -> b8
requires T: Ordered
{
    return is_sorted_by(values, (_ < _));
};

pub const is_sorted_by := fn(values: Slice(*$T), $less: fn(left: *T, right: *T) -> b8) -> b8 {
    for position in 1 .. values.count {
        if less(&values[position], &values[position - 1]) {
            return false;
        }
    }
    return true;
};

/// Binary search in sorted `values`: the position of the first element equal to `key`, or as the error where `key`
/// would be inserted.
pub const search := fn(values: Slice(*$T), key: T) -> Result(u64, u64)
requires T: Ordered
{
    let position := partition_point(values, fn[key](value) *value < key);
    if position < values.count and not (key < values[position]) {
        return .value(position);
    }
    return .error(position);
};

/// The count of leading elements `belongs` accepts, in values where it accepts none after the first it rejects.
pub const partition_point := fn(values: Slice(*$T), $belongs: fn(value: *T) -> b8) -> u64 {
    let mut start: u64 = 0;
    let mut end := values.count;
    while start < end limit iterations HALVINGS_MAX {
        let middle := start + ((end - start) >> 1);
        if belongs(&values[middle]) {
            start = middle + 1;
        } else {
            end = middle;
        }
    }
    return start;
};

pub const equal := fn(left: Slice(*$T), right: Slice(*T)) -> b8
requires T: Equatable
{
    if left.count != right.count {
        return false;
    }
    for position in 0 .. left.count {
        if left[position] != right[position] {
            return false;
        }
    }
    return true;
};

pub const swap := fn(values: Slice(*mut $T), first: u64, second: u64) {
    let held := values[first];
    values[first] = values[second];
    values[second] = held;
};

pub const reverse := fn(values: Slice(*mut $T)) {
    for position in 0 .. values.count >> 1 {
        swap(values, position, values.count - 1 - position);
    }
};

/// Moves the element at `middle` to the front, those before it behind the rest, each part keeping its order.
pub const rotate := fn(values: Slice(*mut $T), middle: u64) {
    reverse(values[0 .. middle]);
    reverse(values[middle .. values.count]);
    reverse(values);
};

pub const split_first := fn(items: Slice(*$T)) -> ?(*T, Slice(*T)) {
    if items.count == 0 {
        return .none;
    }
    return .some((&items[0], items[1 .. items.count]));
};

pub const split_last := fn(items: Slice(*$T)) -> ?(*T, Slice(*T)) {
    if items.count == 0 {
        return .none;
    }
    let last := items.count - 1;
    return .some((&items[last], items[0 .. last]));
};

/// Two disjoint writing slices, `middle` starting the second. Traps with kind `bounds` past the count.
pub const split_at_mut := fn(items: Slice(*mut $T), middle: u64) -> (Slice(*mut T), Slice(*mut T)) {
    if middle > items.count {
        meta.trap(.bounds, f"split at {middle} past count {items.count}");
    }
    let second: Slice(*mut T) = .{ start = meta.element(items.start, middle), count = items.count - middle };
    return (.{ start = items.start, count = middle }, second);
};

/// Walks disjoint writing slices of `size` elements, the last shorter.
pub const chunks_mut := fn(items: Slice(*mut $T), size: u64) -> ChunksMut(T)
requires size > 0
{
    return .{ rest = items, size };
};

pub const ChunksMut := struct(T: type) {
    rest: Slice(*mut T);
    size: u64;
};

pub const ChunksMut.Item := Slice(*mut T);

pub const ChunksMut.next := fn(chunks: *mut ChunksMut($T)) -> ?Slice(*mut T) {
    if chunks.rest.count == 0 {
        return .none;
    }
    let (chunk, rest) := split_at_mut(chunks.rest, math.min(chunks.size, chunks.rest.count));
    chunks.rest = rest;
    return .some(chunk);
};

pub const ChunksMut.walk := fn(chunks: ChunksMut($T)) -> ChunksMut(T) {
    return chunks;
};

/// The merge sort that needs no room: runs sorted by insertion, then merged in place.
const sort_in_place := fn(values: Slice(*mut $T), $less: fn(left: *T, right: *T) -> b8) {
    let count := values.count;
    sort_runs(values, less);
    let mut width := INSERTION_COUNT;
    while width < count limit iterations HALVINGS_MAX {
        let mut left: u64 = 0;
        while count - left > width limit none {
            let middle := left + width;
            let end := middle + math.min(width, count - middle);
            merge(values[left .. end], width, less);
            left = end;
        }
        width = if width > count - width { count } else { width * 2 };
    }
};

/// The merge sort that merges through `buffer`, which holds at least half the values.
const sort_buffered := fn(values: Slice(*mut $T), buffer: Slice(*mut T), $less: fn(left: *T, right: *T) -> b8) {
    let count := values.count;
    sort_runs(values, less);
    let mut width := INSERTION_COUNT;
    while width < count limit iterations HALVINGS_MAX {
        let mut left: u64 = 0;
        while count - left > width limit none {
            let middle := left + width;
            let end := middle + math.min(width, count - middle);
            merge_buffered(values[left .. end], width, buffer, less);
            left = end;
        }
        width = if width > count - width { count } else { width * 2 };
    }
};

/// Sorts each run of `INSERTION_COUNT` values by insertion.
const sort_runs := fn(values: Slice(*mut $T), $less: fn(left: *T, right: *T) -> b8) {
    let mut start: u64 = 0;
    while start < values.count limit none {
        let end := start + math.min(INSERTION_COUNT, values.count - start);
        sort_insertion(values[start .. end], less);
        start = end;
    }
};

/// Merges the sorted halves before and from `middle`, equal values keeping their order. The shorter half goes to
/// `buffer`, and the merge fills `values` from the end that leaves the other half where it stands.
const merge_buffered := fn(
    values: Slice(*mut $T),
    middle: u64,
    buffer: Slice(*mut T),
    $less: fn(left: *T, right: *T) -> b8,
) {
    let count := values.count;
    if middle == 0 or middle == count or not less(&values[middle], &values[middle - 1]) {
        return;
    }
    let right_count := count - middle;
    if middle <= right_count {
        storage.copy(buffer[0 .. middle], values[0 .. middle]);
        let mut left: u64 = 0;
        let mut right := middle;
        let mut out: u64 = 0;
        while left < middle and right < count limit iterations count {
            if less(&values[right], &buffer[left]) {
                values[out] = values[right];
                right += 1;
            } else {
                values[out] = buffer[left];
                left += 1;
            }
            out += 1;
        }
        storage.copy(values[out .. out + (middle - left)], buffer[left .. middle]);
        return;
    }
    storage.copy(buffer[0 .. right_count], values[middle .. count]);
    let mut left := middle;
    let mut right := right_count;
    let mut out := count;
    while left > 0 and right > 0 limit iterations count {
        if less(&buffer[right - 1], &values[left - 1]) {
            values[out - 1] = values[left - 1];
            left -= 1;
        } else {
            values[out - 1] = buffer[right - 1];
            right -= 1;
        }
        out -= 1;
    }
    storage.copy(values[0 .. right], buffer[0 .. right]);
};

const sort_insertion := fn(values: Slice(*mut $T), $less: fn(left: *T, right: *T) -> b8) {
    for position in 1 .. values.count {
        let item := values[position];
        let mut slot := position;
        while slot > 0 and less(&item, &values[slot - 1]) limit iterations INSERTION_COUNT {
            values[slot] = values[slot - 1];
            slot -= 1;
        }
        values[slot] = item;
    }
};

/// Merges the sorted halves before and from `middle` in place: finds by binary search the runs around `middle` that a
/// rotation exchanges, then merges the two halves that leaves, the algorithm of Kim and Kutzner's SymMerge.
const merge := fn(values: Slice(*mut $T), middle: u64, $less: fn(left: *T, right: *T) -> b8)
limit depth HALVINGS_MAX
{
    let count := values.count;
    if middle == 0 or middle == count or not less(&values[middle], &values[middle - 1]) {
        return;
    }
    if middle == 1 {
        let slot := partition_point(values[1 .. count], fn[values](value) less(value, &values[0]));
        rotate(values[0 .. slot + 1], 1);
        return;
    }
    if count - middle == 1 {
        let slot := partition_point(values[0 .. middle], fn[values, middle](value) not less(&values[middle], value));
        rotate(values[slot .. count], middle - slot);
        return;
    }
    let half := count >> 1;
    let mirror := half + middle;
    let mut start := if middle > half { mirror - count } else { 0 };
    let mut end := if middle > half { half } else { middle };
    while start < end limit iterations HALVINGS_MAX {
        let probe := start + ((end - start) >> 1);
        if less(&values[mirror - 1 - probe], &values[probe]) {
            end = probe;
        } else {
            start = probe + 1;
        }
    }
    let mirrored := mirror - start;
    if start < middle and middle < mirrored {
        rotate(values[start .. mirrored], middle - start);
    }
    merge(values[0 .. half], start, less);
    merge(values[half .. count], mirrored - half, less);
};

/// Quicksort that recurses into the smaller side and leaves a range split badly `splits_left` times to `sort_heap`.
const sort_quick := fn(values: Slice(*mut $T), splits_left: u64, $less: fn(left: *T, right: *T) -> b8)
limit depth HALVINGS_MAX
{
    let mut rest := values;
    let mut splits := splits_left;
    while rest.count > INSERTION_COUNT limit iterations HALVINGS_MAX * 2 + 1 {
        if splits == 0 {
            sort_heap(rest, less);
            return;
        }
        splits -= 1;
        let middle := partition(rest, less);
        let (low, high) := split_at_mut(rest, middle);
        let above := high[1 .. high.count];
        if low.count < above.count {
            sort_quick(low, splits, less);
            rest = above;
        } else {
            sort_quick(above, splits, less);
            rest = low;
        }
    }
    sort_insertion(rest, less);
};

/// Splits around the median of the first, middle and last element and returns where that median ends up.
const partition := fn(values: Slice(*mut $T), $less: fn(left: *T, right: *T) -> b8) -> u64 {
    let last := values.count - 1;
    let middle := values.count >> 1;
    if less(&values[middle], &values[0]) {
        swap(values, middle, 0);
    }
    if less(&values[last], &values[middle]) {
        swap(values, last, middle);
        if less(&values[middle], &values[0]) {
            swap(values, middle, 0);
        }
    }
    swap(values, middle, 0);
    let pivot := values[0];
    let mut low: u64 = 1;
    let mut high := last;
    loop limit none {
        while low <= high and less(&values[low], &pivot) limit none {
            low += 1;
        }
        while low <= high and less(&pivot, &values[high]) limit none {
            high -= 1;
        }
        if low >= high {
            break;
        }
        swap(values, low, high);
        low += 1;
        high -= 1;
    }
    swap(values, 0, high);
    return high;
};

const sort_heap := fn(values: Slice(*mut $T), $less: fn(left: *T, right: *T) -> b8) {
    let count := values.count;
    for offset in 0 .. count >> 1 {
        heap_sink(values, (count >> 1) - 1 - offset, less);
    }
    for offset in 1 .. count {
        let end := count - offset;
        swap(values, 0, end);
        heap_sink(values[0 .. end], 0, less);
    }
};

/// Sinks the element at `position` below every larger child, the largest standing first.
const heap_sink := fn(values: Slice(*mut $T), position: u64, $less: fn(left: *T, right: *T) -> b8) {
    let mut parent := position;
    loop limit iterations HALVINGS_MAX {
        let mut child := parent * 2 + 1;
        if child >= values.count {
            return;
        }
        if child + 1 < values.count and less(&values[child], &values[child + 1]) {
            child += 1;
        }
        if not less(&values[parent], &values[child]) {
            return;
        }
        swap(values, parent, child);
        parent = child;
    }
};
