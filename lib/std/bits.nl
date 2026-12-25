//! The bits of unsigned integers, and runs of bits packed into words. A signed value reaches the first through
//! `math.bits`, R-116.
scope bits;

const arena := scope "std/arena";
const meta := scope "std/meta";

const WORD_BITS: u64 = 64;

/// How many bits are set, as a value of the operand's type.
pub const count_ones := fn(value: $T) -> T
requires T: Unsigned
{
    // Each step adds neighbours: bits to pairs, pairs to nibbles, nibbles to bytes. The product then gathers every byte
    // in the highest one.
    let pairs := value - ((value >> 1) & (T.maximum / 3));
    let nibbles := (pairs & (T.maximum / 5)) + ((pairs >> 2) & (T.maximum / 5));
    let bytes := (nibbles + (nibbles >> 4)) & (T.maximum / 17);
    return (bytes *% (T.maximum / 255)) >> (T.bits - 8);
};

/// Lane by lane.
pub const count_ones := fn(value: $V) -> V
requires V: Vector and V.Lane: Unsigned
{
    return lanes_mapped(value, fn(lane) count_ones(lane));
};

/// How many zeros stand above the highest set bit, the width for 0.
pub const leading_zeros := fn(value: $T) -> T
requires T: Unsigned
{
    let mut smeared := value;
    let mut distance: u32 = 1;
    while distance < T.bits limit iterations 7 {
        smeared = smeared | (smeared >> distance);
        distance *= 2;
    }
    return count_ones(~smeared);
};

pub const leading_zeros := fn(value: $V) -> V
requires V: Vector and V.Lane: Unsigned
{
    return lanes_mapped(value, fn(lane) leading_zeros(lane));
};

/// How many zeros stand below the lowest set bit, the width for 0.
pub const trailing_zeros := fn(value: $T) -> T
requires T: Unsigned
{
    return count_ones(~value & (value -% 1));
};

pub const trailing_zeros := fn(value: $V) -> V
requires V: Vector and V.Lane: Unsigned
{
    return lanes_mapped(value, fn(lane) trailing_zeros(lane));
};

/// The bytes in the opposite order: the two halves swap, then the two halves of each half, down to single bytes, so a
/// word takes as many steps as it has doublings of bytes, not bytes.
pub const swap_bytes := fn(value: $T) -> T
requires T: Unsigned
{
    let mut swapped := value;
    let mut half: u32 = T.bits / 2;
    while half >= 8 limit iterations 6 {
        let low_halves := T.maximum / ((T.(1) << half) + 1);
        swapped = ((swapped >> half) & low_halves) | ((swapped & low_halves) << half);
        half /= 2;
    }
    return swapped;
};

pub const swap_bytes := fn(value: $V) -> V
requires V: Vector and V.Lane: Unsigned
{
    return lanes_mapped(value, fn(lane) swap_bytes(lane));
};

const lanes_mapped := fn(vector: $V, $function: fn(lane: V.Lane) -> V.Lane) -> V {
    let lanes: V.Lane[_] = .{ vector };
    let mut result := vector;
    for index in 0 .. lanes.count {
        result[index] = function(vector[index]);
    }
    return result;
};

/// A view of `count` bits, R-239, the first of them bit `first` of the first word. `P` says whether it writes, `*u64`
/// or `*mut u64`, as a `Slice`'s does.
@opaque
pub const BitSlice := struct(P: type) {
    words: Slice(P) = .{};
    first: u64 = 0;
    count: u64 = 0;
};

/// The first `count` bits of `words`.
pub const over := fn(words: Slice($P), count: u64) -> BitSlice(P)
requires count <= words.count * WORD_BITS
{
    return .{ words, count };
};

pub const BitSlice.(_[_]) := fn(view: BitSlice($P), index: $I) -> b1
requires I: Integer
{
    let at := view.place(index.offset());
    return b1.(((view.words[at / WORD_BITS] >> (at % WORD_BITS)) & 1) != 0);
};

pub const BitSlice.(_[_] = _) := fn(view: BitSlice(*mut u64), index: $I, value: b1)
requires I: Integer
{
    let at := view.place(index.offset());
    let word := &mut view.words[at / WORD_BITS];
    let mask: u64 = 1 << (at % WORD_BITS);
    *word = if value { *word | mask } else { *word & ~mask };
};

pub const BitSlice.(_[_]) := fn(view: BitSlice($P), range: $R) -> BitSlice(P)
requires R: Slicing
{
    let taken := range.within(view.count);
    return .{ words = view.words, first = view.first + taken.start, count = taken.end - taken.start };
};

const BitSlice.place := fn(view: BitSlice($P), index: u64) -> u64 {
    if index >= view.count {
        meta.trap(.bounds, "bit index out of bounds");
    }
    return view.first + index;
};

/// The 64 bits from `index` on, bit 0 the one at `index` and zeros past the end.
const BitSlice.word := fn(view: BitSlice($P), index: u64) -> u64 {
    let at := view.first + index;
    let shift := at % WORD_BITS;
    let mut word: u64 = view.words[at / WORD_BITS] >> shift;
    if shift > 0 and at / WORD_BITS + 1 < view.words.count {
        word |= view.words[at / WORD_BITS + 1] << (WORD_BITS - shift);
    }
    let left := view.count - index;
    return if left < WORD_BITS { word & ((u64.(1) << left) - 1) } else { word };
};

/// How many of its bits are set.
pub const BitSlice.count_ones := fn(view: BitSlice($P)) -> u64 {
    let mut total: u64 = 0;
    let mut index: u64 = 0;
    while index < view.count limit none {
        total += count_ones(view.word(index));
        index += WORD_BITS;
    }
    return total;
};

/// The walk of `ones`.
@opaque
pub const Ones := struct(P: type) {
    view: BitSlice(P);
    /// Where the next word is read, and the bits of the last one that are still to come.
    next_at: u64 = 0;
    pending: u64 = 0;
};

pub const Ones.Item := u64;

/// The index of every set bit in order. A word without one is passed in a single step.
pub const ones := fn(view: BitSlice($P)) -> Ones(P) {
    return .{ view };
};

pub const Ones.walk := fn(set: Ones($P)) -> Ones(P) {
    return set;
};

pub const Ones.next := fn(set: *mut Ones($P)) -> ?u64 {
    while set.pending == 0 limit none {
        if set.next_at >= set.view.count {
            return .none;
        }
        set.pending = set.view.word(set.next_at);
        set.next_at += WORD_BITS;
    }
    let found := set.next_at - WORD_BITS + trailing_zeros(set.pending);
    set.pending &= set.pending - 1;
    return found;
};

/// A set of the numbers below `capacity`, one bit each.
@opaque
pub const BitSet := struct {
    words: Slice(*mut u64) = .{};
    capacity: u64 = 0;
};

pub const BitSet.create := fn(
    memory: *mut arena.Arena,
    capacity: u64,
    site: meta.Location = meta.caller(),
) -> Result(BitSet, arena.OutOfMemory) {
    let words := memory.push_uninitialized(u64, words_count(capacity), site)!;
    let mut created := BitSet.{ words, capacity };
    created.clear();
    return created;
};

/// As many as hold `capacity` bits, so two sets of one capacity have the same words, an empty one none.
const words_count := fn(capacity: u64) -> u64 {
    return capacity / WORD_BITS + (if capacity % WORD_BITS > 0 { 1 } else { 0 });
};

pub const BitSet.clear := fn(set: *mut BitSet) {
    for word in set.words {
        *word = 0;
    }
};

/// Every member as a bit.
pub const BitSet.view := fn(set: *BitSet) -> BitSlice(*u64) {
    return over(set.words, set.capacity);
};

/// False for a number at or past the capacity, which is never a member.
pub const BitSet.has := fn(set: *BitSet, member: u64) -> b8 {
    return member < set.capacity and set.view()[member];
};

pub const BitSet.insert := fn(set: *mut BitSet, member: u64) {
    over(set.words, set.capacity)[member] = true;
};

pub const BitSet.remove := fn(set: *mut BitSet, member: u64) {
    over(set.words, set.capacity)[member] = false;
};

pub const BitSet.count := fn(set: *BitSet) -> u64 {
    return set.view().count_ones();
};

/// The members in order.
pub const BitSet.walk := fn(set: *BitSet) -> Ones(*u64) {
    return ones(set.view());
};

pub const BitSet.unite := fn(set: *mut BitSet, other: *BitSet)
requires set.capacity == other.capacity
{
    for index in 0 .. set.words.count {
        set.words[index] |= other.words[index];
    }
};

pub const BitSet.intersect := fn(set: *mut BitSet, other: *BitSet)
requires set.capacity == other.capacity
{
    for index in 0 .. set.words.count {
        set.words[index] &= other.words[index];
    }
};

pub const BitSet.subtract := fn(set: *mut BitSet, other: *BitSet)
requires set.capacity == other.capacity
{
    for index in 0 .. set.words.count {
        set.words[index] &= ~other.words[index];
    }
};
