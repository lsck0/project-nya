//! Work over any walk, R-217: adapters that give another walk, and consumers that end one. Nothing runs until a
//! consumer or a `for` pulls, nothing but `collect`, `counts`, `group`, `memoize` and the parallel forms allocates, and
//! a pipeline pulls what the loop written out by hand would.
//!
//! An adapter hands `end` on to the walks it holds, R-194, so a pool walked through one hears that the loop was left.
//!
//! ```nya
//! let weakest := party
//!     |> iter.filter(fn[threshold](entity) entity.health < threshold)
//!     |> iter.min_by(fn(entity) entity.health);
//! ```
scope iter;

const arena := scope "std/arena";
const atomic := scope "std/atomic";
const check := scope "std/check";
const contexts := scope "std/context";
const cpu := scope "std/cpu";
const error := scope "std/error";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const map_module := scope "std/map";
const math := scope "std/math";
const meta := scope "std/meta";
const thread := scope "std/thread";
const types := scope "std/types";

/// The iterator a `for` over a `T` pulls, R-194, for what hands it or an entry on. A container passed by value is
/// refused: its walk points into the parameter, which is gone once the call returns.
pub const WalkOf := fn(T: type) -> type
requires meta.require(
    not is_walked_in_place(T),
    "the walk would point into a copy that is gone once this returns; pass `&value` or the slice `value[..]`",
)
{
    return meta.result(T.walk);
};

/// Whether `walk` takes the value by its address.
const is_walked_in_place := fn(T: type) -> b8 {
    if meta.pointer(T) is .some(_) {
        return false;
    }
    for declared in meta.declaration(T.walk) {
        if let .function(walk) := *declared and meta.pointer(walk.signature.parameters[0].type) is .some(_) {
            return true;
        }
    }
    return false;
};

/// What the walk gives, for a consumer that is done with it when it returns.
pub const ItemOf := fn(T: type) -> type {
    return meta.result(T.walk).Item;
};

/// The same for one that returns an entry.
pub const KeptOf := fn(T: type) -> type {
    return WalkOf(T).Item;
};

/// Ends a walk whose type attaches `end`, R-194, and does nothing to another.
@trace(false)
const walk_end := fn(walk: *mut $W) {
    if meta.is_attached(W, "end") {
        attached_end(walk);
    }
};

/// Apart, so that no instance exists for a walk without `end`.
@trace(false)
const attached_end := fn(walk: *mut $W) {
    walk.end();
};

/// How many entries a walk has left, where its type attaches `size_hint`, exactly and without pulling one, and `.none`
/// for another.
@trace(false)
const walk_size_hint := fn(walk: *$W) -> ?u64 {
    if meta.is_attached(W, "size_hint") {
        return attached_size_hint(walk);
    }
    return .none;
};

/// Apart, so that no instance exists for a walk without `size_hint`.
@trace(false)
const attached_size_hint := fn(walk: *$W) -> ?u64 {
    return walk.size_hint();
};

/// Skips up to `skip_count` entries and returns how many it skipped, fewer where the walk ends first. A walk whose type
/// attaches `advance` does it in one step, and another pulls one entry at a time.
@trace(false)
const walk_advance := fn(walk: *mut $W, skip_count: u64) -> u64 {
    if meta.is_attached(W, "advance") {
        return attached_advance(walk, skip_count);
    }
    let mut skipped: u64 = 0;
    while skipped < skip_count limit iterations skip_count {
        if walk.next() is .none {
            break;
        }
        skipped += 1;
    }
    return skipped;
};

/// Apart, so that no instance exists for a walk without `advance`.
@trace(false)
const attached_advance := fn(walk: *mut $W, skip_count: u64) -> u64 {
    return walk.advance(skip_count);
};

// Adapters.

pub const Map := struct(W: type, U: type, each: fn(item: W.Item) -> U) {
    source: W;
};

pub const Map.Item := U;

/// The source's count: `each` is not run.
pub const Map.size_hint := fn(walk: *Map($W, $U, $each)) -> ?u64 {
    return walk_size_hint(&walk.source);
};

pub const Map.next := fn(walk: *mut Map($W, $U, $each)) -> ?U {
    return .some(each(walk.source.next()?));
};

pub const Map.end := fn(walk: *mut Map($W, $U, $each)) {
    walk_end(&mut walk.source);
};

pub const Map.walk := fn(walk: Map($W, $U, $each)) -> Map(W, U, each) {
    return walk;
};

pub const map := fn(walked: $T, $each: fn(item: ItemOf(T)) -> $U) -> Map(WalkOf(T), U, each) {
    return .{ source = walked.walk() };
};

pub const Filter := struct(W: type, keeps: fn(item: W.Item) -> b8) {
    source: W;
};

pub const Filter.Item := W.Item;

pub const Filter.next := fn(walk: *mut Filter($W, $keeps)) -> ?W.Item {
    while let .some(item) := walk.source.next() limit none {
        if keeps(item) {
            return .some(item);
        }
    }
    return .none;
};

pub const Filter.end := fn(walk: *mut Filter($W, $keeps)) {
    walk_end(&mut walk.source);
};

pub const Filter.walk := fn(walk: Filter($W, $keeps)) -> Filter(W, keeps) {
    return walk;
};

pub const filter := fn(walked: $T, $keeps: fn(item: ItemOf(T)) -> b8) -> Filter(WalkOf(T), keeps) {
    return .{ source = walked.walk() };
};

pub const FilterMap := struct(W: type, U: type, each: fn(item: W.Item) -> ?U) {
    source: W;
};

pub const FilterMap.Item := U;

pub const FilterMap.next := fn(walk: *mut FilterMap($W, $U, $each)) -> ?U {
    while let .some(item) := walk.source.next() limit none {
        if let .some(kept) := each(item) {
            return .some(kept);
        }
    }
    return .none;
};

pub const FilterMap.end := fn(walk: *mut FilterMap($W, $U, $each)) {
    walk_end(&mut walk.source);
};

pub const FilterMap.walk := fn(walk: FilterMap($W, $U, $each)) -> FilterMap(W, U, each) {
    return walk;
};

/// Keeps the payloads of what `each` answers.
pub const filter_map := fn(walked: $T, $each: fn(item: ItemOf(T)) -> ?$U) -> FilterMap(WalkOf(T), U, each) {
    return .{ source = walked.walk() };
};

pub const FlatMap := struct(W: type, U: type, each: fn(item: W.Item) -> U) {
    source: W;
    current: ?WalkOf(U) = .none;
};

pub const FlatMap.Item := ItemOf(U);

pub const FlatMap.next := fn(walk: *mut FlatMap($W, $U, $each)) -> ?ItemOf(U) {
    loop limit none {
        if let .some(current) := &mut walk.current {
            if let .some(item) := current.next() {
                return .some(item);
            }
            walk_end(current);
            walk.current = .none;
        }
        walk.current = .some(each(walk.source.next()?).walk());
    }
};

pub const FlatMap.end := fn(walk: *mut FlatMap($W, $U, $each)) {
    if let .some(current) := &mut walk.current {
        walk_end(current);
    }
    walk.current = .none;
    walk_end(&mut walk.source);
};

pub const FlatMap.walk := fn(walk: FlatMap($W, $U, $each)) -> FlatMap(W, U, each) {
    return walk;
};

/// The entries of every walk `each` answers, one after the other.
pub const flat_map := fn(walked: $T, $each: fn(item: ItemOf(T)) -> $U) -> FlatMap(WalkOf(T), U, each) {
    return .{ source = walked.walk() };
};

pub const Enumerate := struct(W: type) {
    source: W;
    position: u64 = 0;
};

pub const Enumerate.Item := (u64, W.Item);

pub const Enumerate.next := fn(walk: *mut Enumerate($W)) -> ?(u64, W.Item) {
    let item := walk.source.next()?;
    let index := walk.position;
    walk.position += 1;
    return .some((index, item));
};

pub const Enumerate.size_hint := fn(walk: *Enumerate($W)) -> ?u64 {
    return walk_size_hint(&walk.source);
};

pub const Enumerate.advance := fn(walk: *mut Enumerate($W), skip_count: u64) -> u64 {
    let skipped := walk_advance(&mut walk.source, skip_count);
    walk.position += skipped;
    return skipped;
};

pub const Enumerate.end := fn(walk: *mut Enumerate($W)) {
    walk_end(&mut walk.source);
};

pub const Enumerate.walk := fn(walk: Enumerate($W)) -> Enumerate(W) {
    return walk;
};

/// Each entry behind its position, counted from 0.
pub const enumerate := fn(walked: $T) -> Enumerate(WalkOf(T)) {
    return .{ source = walked.walk() };
};

pub const Zip := struct(A: type, B: type) {
    first: A;
    second: B;
};

pub const Zip.Item := (A.Item, B.Item);

pub const Zip.next := fn(walk: *mut Zip($A, $B)) -> ?(A.Item, B.Item) {
    let left := walk.first.next()?;
    let right := walk.second.next()?;
    return .some((left, right));
};

pub const Zip.size_hint := fn(walk: *Zip($A, $B)) -> ?u64 {
    let first := walk_size_hint(&walk.first)?;
    let second := walk_size_hint(&walk.second)?;
    return .some(math.min(first, second));
};

pub const Zip.end := fn(walk: *mut Zip($A, $B)) {
    walk_end(&mut walk.second);
    walk_end(&mut walk.first);
};

pub const Zip.walk := fn(walk: Zip($A, $B)) -> Zip(A, B) {
    return walk;
};

/// Stops at the shorter.
pub const zip := fn(walked: $T, other: $U) -> Zip(WalkOf(T), WalkOf(U)) {
    return .{ first = walked.walk(), second = other.walk() };
};

pub const Chain := struct(A: type, B: type) {
    first: A;
    second: B;
    is_first_done: b8 = false;
};

pub const Chain.Item := A.Item;

pub const Chain.next := fn(walk: *mut Chain($A, $B)) -> ?A.Item {
    if not walk.is_first_done {
        if let .some(item) := walk.first.next() {
            return .some(item);
        }
        walk.is_first_done = true;
    }
    return walk.second.next();
};

pub const Chain.size_hint := fn(walk: *Chain($A, $B)) -> ?u64 {
    let first := if walk.is_first_done { 0 } else { walk_size_hint(&walk.first)? };
    let second := walk_size_hint(&walk.second)?;
    return .some(first + second);
};

pub const Chain.end := fn(walk: *mut Chain($A, $B)) {
    walk_end(&mut walk.second);
    walk_end(&mut walk.first);
};

pub const Chain.walk := fn(walk: Chain($A, $B)) -> Chain(A, B) {
    return walk;
};

pub const chain := fn(walked: $T, other: $U) -> Chain(WalkOf(T), WalkOf(U))
requires ItemOf(T) == ItemOf(U)
{
    return .{ first = walked.walk(), second = other.walk() };
};

pub const Take := struct(W: type) {
    source: W;
    left: u64;
};

pub const Take.Item := W.Item;

pub const Take.next := fn(walk: *mut Take($W)) -> ?W.Item {
    if walk.left == 0 {
        return .none;
    }
    walk.left -= 1;
    return walk.source.next();
};

pub const Take.size_hint := fn(walk: *Take($W)) -> ?u64 {
    let source := walk_size_hint(&walk.source)?;
    return .some(math.min(source, walk.left));
};

pub const Take.advance := fn(walk: *mut Take($W), skip_count: u64) -> u64 {
    let skipped := walk_advance(&mut walk.source, math.min(skip_count, walk.left));
    walk.left -= skipped;
    return skipped;
};

pub const Take.end := fn(walk: *mut Take($W)) {
    walk_end(&mut walk.source);
};

pub const Take.walk := fn(walk: Take($W)) -> Take(W) {
    return walk;
};

/// Pulls `count` entries and never asks for one more.
pub const take := fn(walked: $T, most: u64) -> Take(WalkOf(T)) {
    return .{ source = walked.walk(), left = most };
};

pub const Skip := struct(W: type) {
    source: W;
    left: u64;
};

pub const Skip.Item := W.Item;

pub const Skip.next := fn(walk: *mut Skip($W)) -> ?W.Item {
    if walk.left > 0 {
        let wanted := walk.left;
        walk.left = 0;
        if walk_advance(&mut walk.source, wanted) < wanted {
            return .none;
        }
    }
    return walk.source.next();
};

pub const Skip.size_hint := fn(walk: *Skip($W)) -> ?u64 {
    let source := walk_size_hint(&walk.source)?;
    return .some(if source > walk.left { source - walk.left } else { 0 });
};

pub const Skip.end := fn(walk: *mut Skip($W)) {
    walk_end(&mut walk.source);
};

pub const Skip.walk := fn(walk: Skip($W)) -> Skip(W) {
    return walk;
};

pub const skip := fn(walked: $T, skipped: u64) -> Skip(WalkOf(T)) {
    return .{ source = walked.walk(), left = skipped };
};

pub const TakeWhile := struct(W: type, keeps: fn(item: W.Item) -> b8) {
    source: W;
    is_done: b8 = false;
};

pub const TakeWhile.Item := W.Item;

pub const TakeWhile.next := fn(walk: *mut TakeWhile($W, $keeps)) -> ?W.Item {
    if walk.is_done {
        return .none;
    }
    let item := walk.source.next()?;
    if not keeps(item) {
        walk.is_done = true;
        return .none;
    }
    return .some(item);
};

pub const TakeWhile.end := fn(walk: *mut TakeWhile($W, $keeps)) {
    walk_end(&mut walk.source);
};

pub const TakeWhile.walk := fn(walk: TakeWhile($W, $keeps)) -> TakeWhile(W, keeps) {
    return walk;
};

/// Pulls one entry past the last it keeps.
pub const take_while := fn(walked: $T, $keeps: fn(item: ItemOf(T)) -> b8) -> TakeWhile(WalkOf(T), keeps) {
    return .{ source = walked.walk() };
};

pub const SkipWhile := struct(W: type, skips: fn(item: W.Item) -> b8) {
    source: W;
    is_done: b8 = false;
};

pub const SkipWhile.Item := W.Item;

pub const SkipWhile.next := fn(walk: *mut SkipWhile($W, $skips)) -> ?W.Item {
    while not walk.is_done limit none {
        let item := walk.source.next()?;
        if not skips(item) {
            walk.is_done = true;
            return .some(item);
        }
    }
    return walk.source.next();
};

pub const SkipWhile.end := fn(walk: *mut SkipWhile($W, $skips)) {
    walk_end(&mut walk.source);
};

pub const SkipWhile.walk := fn(walk: SkipWhile($W, $skips)) -> SkipWhile(W, skips) {
    return walk;
};

pub const skip_while := fn(walked: $T, $skips: fn(item: ItemOf(T)) -> b8) -> SkipWhile(WalkOf(T), skips) {
    return .{ source = walked.walk() };
};

pub const Step := struct(W: type) {
    source: W;
    /// Skipped before each entry but the first.
    between: u64;
    is_begun: b8 = false;
};

pub const Step.Item := W.Item;

pub const Step.next := fn(walk: *mut Step($W)) -> ?W.Item {
    if walk.is_begun and walk_advance(&mut walk.source, walk.between) < walk.between {
        return .none;
    }
    walk.is_begun = true;
    return walk.source.next();
};

pub const Step.end := fn(walk: *mut Step($W)) {
    walk_end(&mut walk.source);
};

pub const Step.walk := fn(walk: Step($W)) -> Step(W) {
    return walk;
};

/// Every `every`th entry from the first on.
pub const step := fn(walked: $T, every: u64) -> Step(WalkOf(T))
requires every > 0
{
    return .{ source = walked.walk(), between = every - 1 };
};

pub const Scan := struct(W: type, S: type, U: type, each: fn(state: *mut S, item: W.Item) -> ?U) {
    source: W;
    state: S;
    is_done: b8 = false;
};

pub const Scan.Item := U;

pub const Scan.next := fn(walk: *mut Scan($W, $S, $U, $each)) -> ?U {
    if walk.is_done {
        return .none;
    }
    let answer := each(&mut walk.state, walk.source.next()?);
    walk.is_done = answer is .none;
    return answer;
};

pub const Scan.end := fn(walk: *mut Scan($W, $S, $U, $each)) {
    walk_end(&mut walk.source);
};

pub const Scan.walk := fn(walk: Scan($W, $S, $U, $each)) -> Scan(W, S, U, each) {
    return walk;
};

/// What `each` answers with a state that lasts between the entries, until it answers `.none`.
pub const scan := fn(
    walked: $T,
    start: $S,
    $each: fn(state: *mut S, item: ItemOf(T)) -> ?$U,
) -> Scan(WalkOf(T), S, U, each) {
    return .{ source = walked.walk(), state = start };
};

// Over a run in memory, which alone can be read from its end or as parts.

/// `P` is `*T` or `*mut T`, as in `Slice(P)`.
pub const Reverse := struct(P: type) {
    items: Slice(P);
    left: u64;
} requires meta.kind(P) is .pointer;

pub const Reverse.Item := P;

pub const Reverse.next := fn(walk: *mut Reverse($P)) -> ?P {
    if walk.left == 0 {
        return .none;
    }
    walk.left -= 1;
    return .some(meta.element(walk.items.start, walk.left));
};

pub const Reverse.walk := fn(walk: Reverse($P)) -> Reverse(P) {
    return walk;
};

pub const reverse := fn(items: Slice($P)) -> Reverse(P) {
    return .{ items, left = items.count };
};

pub const ReverseRange := struct(T: type) {
    start: T;
    end: T;
};

pub const ReverseRange.Item := T;

pub const ReverseRange.next := fn(walk: *mut ReverseRange($T)) -> ?T {
    if walk.end <= walk.start {
        return .none;
    }
    walk.end -= 1;
    return .some(walk.end);
};

pub const ReverseRange.walk := fn(walk: ReverseRange($T)) -> ReverseRange(T) {
    return walk;
};

pub const reverse := fn(range: Range($T)) -> ReverseRange(T)
requires T: Integer
{
    return .{ start = range.start, end = range.end };
};

pub const Chunks := struct(T: type) {
    left: Slice(*T);
    size: u64;
};

pub const Chunks.Item := Slice(*T);

pub const Chunks.next := fn(walk: *mut Chunks($T)) -> ?Slice(*T) {
    if walk.left.count == 0 {
        return .none;
    }
    let taken := math.min(walk.size, walk.left.count);
    let part := walk.left[0 .. taken];
    walk.left = walk.left[taken..];
    return .some(part);
};

pub const Chunks.walk := fn(walk: Chunks($T)) -> Chunks(T) {
    return walk;
};

/// Runs of `size` that follow one another, the last one shorter where they do not divide evenly.
pub const chunks := fn(items: Slice(*$T), size: u64) -> Chunks(T)
requires size > 0
{
    return .{ left = items, size };
};

pub const Windows := struct(T: type) {
    left: Slice(*T);
    size: u64;
};

pub const Windows.Item := Slice(*T);

pub const Windows.next := fn(walk: *mut Windows($T)) -> ?Slice(*T) {
    if walk.left.count < walk.size {
        return .none;
    }
    let part := walk.left[0 .. walk.size];
    walk.left = walk.left[1..];
    return .some(part);
};

pub const Windows.walk := fn(walk: Windows($T)) -> Windows(T) {
    return walk;
};

/// Every run of `size`, each one entry on from the last.
pub const windows := fn(items: Slice(*$T), size: u64) -> Windows(T)
requires size > 0
{
    return .{ left = items, size };
};

// Consumers.

/// A walk over a slice or a range has its count without a pull; any other is pulled to its end.
pub const count := fn(walked: $T) -> u64 {
    let mut walk := walked.walk();
    defer walk_end(&mut walk);
    return walk_advance(&mut walk, u64.maximum);
};

/// A type's own value where the entries are pointers, as a slice's are.
const ValueOf := fn(I: type) -> type {
    return if let .some(pointer) := meta.pointer(I) { pointer.target } else { I };
};

pub const sum := fn(walked: $T) -> ValueOf(ItemOf(T))
requires ValueOf(ItemOf(T)): Numeric
{
    let mut total := ValueOf(ItemOf(T)).zero;
    for item in walked {
        total += item;
    }
    return total;
};

pub const product := fn(walked: $T) -> ValueOf(ItemOf(T))
requires ValueOf(ItemOf(T)): Numeric
{
    let mut total := ValueOf(ItemOf(T)).one;
    for item in walked {
        total *= item;
    }
    return total;
};

pub const fold := fn(walked: $T, initial: $A, $combine: fn(total: A, item: ItemOf(T)) -> A) -> A {
    let mut total := initial;
    for item in walked {
        total = combine(total, item);
    }
    return total;
};

/// `.none` for an empty walk.
pub const reduce := fn(
    walked: $T,
    $combine: fn(total: ValueOf(ItemOf(T)), item: ItemOf(T)) -> ValueOf(ItemOf(T)),
) -> ?ValueOf(ItemOf(T)) {
    let mut walk := walked.walk();
    defer walk_end(&mut walk);
    let mut total: ValueOf(ItemOf(T)) = walk.next()?;
    while let .some(item) := walk.next() limit none {
        total = combine(total, item);
    }
    return .some(total);
};

/// Stops at the first that holds, as `find`, `position` and `first` do.
pub const any := fn(walked: $T, $holds: fn(item: ItemOf(T)) -> b8) -> b8 {
    for item in walked {
        if holds(item) {
            return true;
        }
    }
    return false;
};

/// Stops at the first that does not hold.
pub const all := fn(walked: $T, $holds: fn(item: ItemOf(T)) -> b8) -> b8 {
    for item in walked {
        if not holds(item) {
            return false;
        }
    }
    return true;
};

pub const find := fn(walked: $T, $holds: fn(item: ItemOf(T)) -> b8) -> ?KeptOf(T) {
    for item in walked {
        if holds(item) {
            return .some(item);
        }
    }
    return .none;
};

pub const position := fn(walked: $T, $holds: fn(item: ItemOf(T)) -> b8) -> ?u64 {
    let mut index: u64 = 0;
    for item in walked {
        if holds(item) {
            return .some(index);
        }
        index += 1;
    }
    return .none;
};

pub const first := fn(walked: $T) -> ?KeptOf(T) {
    let mut walk := walked.walk();
    defer walk_end(&mut walk);
    return walk.next();
};

/// A walk that knows how many entries are left skips to the last in one `advance` where its type attaches it.
pub const last := fn(walked: $T) -> ?KeptOf(T) {
    let mut walk := walked.walk();
    defer walk_end(&mut walk);
    if let .some(left) := walk_size_hint(&walk) {
        if left == 0 {
            return .none;
        }
        _ = walk_advance(&mut walk, left - 1);
        return walk.next();
    }
    let mut found: ?KeptOf(T) = .none;
    while let .some(item) := walk.next() limit none {
        found = .some(item);
    }
    return found;
};

/// The first of equals, as `max`, `min_by` and `max_by` give it.
pub const min := fn(walked: $T) -> ?KeptOf(T)
requires ValueOf(ItemOf(T)): Ordered
{
    return best_by(walked, .less, fn(item) item);
};

pub const max := fn(walked: $T) -> ?KeptOf(T)
requires ValueOf(ItemOf(T)): Ordered
{
    return best_by(walked, .greater, fn(item) item);
};

pub const min_by := fn(walked: $T, $key: fn(item: ItemOf(T)) -> $K) -> ?KeptOf(T)
requires K: Ordered
{
    return best_by(walked, .less, key);
};

pub const max_by := fn(walked: $T, $key: fn(item: ItemOf(T)) -> $K) -> ?KeptOf(T)
requires K: Ordered
{
    return best_by(walked, .greater, key);
};

/// `wanted` is how a better key compares with the best so far.
const best_by := fn(walked: $T, wanted: Order, $key: fn(item: ItemOf(T)) -> $K) -> ?KeptOf(T) {
    let mut walk := walked.walk();
    defer walk_end(&mut walk);
    let mut best := walk.next()?;
    let mut best_key: ValueOf(K) = key(best);
    while let .some(item) := walk.next() limit none {
        let item_key: ValueOf(K) = key(item);
        if item_key.compare(&best_key) == wanted {
            best = item;
            best_key = item_key;
        }
    }
    return .some(best);
};

pub const for_each := fn(walked: $T, $each: fn(item: ItemOf(T))) {
    for item in walked {
        each(item);
    }
};

/// The entries in `memory`, the values themselves where the walk gives pointers to them. A walk that knows its count,
/// a slice, a range or an adapter over one, is given room for all of it at once.
pub const collect := fn(
    walked: $T,
    memory: *mut arena.Arena,
    site: meta.Location = meta.caller(),
) -> Result(Slice(*mut ValueOf(ItemOf(T))), arena.OutOfMemory) {
    let mut kept := list.DynamicArray(ValueOf(ItemOf(T))).create(memory, site);
    let mut walk := walked.walk();
    defer walk_end(&mut walk);
    if let .some(expected) := walk_size_hint(&walk) {
        kept.reserve(expected, site)!;
    }
    while let .some(item) := walk.next() limit none {
        kept.push(item, site)!;
    }
    return .value(kept.items);
};

/// How often each entry came.
pub const counts := fn(
    walked: $T,
    memory: *mut arena.Arena,
    site: meta.Location = meta.caller(),
) -> Result(map_module.Map(ValueOf(ItemOf(T)), u64), arena.OutOfMemory)
requires ValueOf(ItemOf(T)): Hashable + Equatable
{
    let mut totals := map_module.Map(ValueOf(ItemOf(T)), u64).create(memory, site);
    for item in walked {
        let ensured := totals.ensure(item, 0, site)!;
        *ensured.value += 1;
    }
    return .value(totals);
};

/// The entries of each key, in the order the keys first came.
pub const group := fn(
    walked: $T,
    memory: *mut arena.Arena,
    $key: fn(item: ItemOf(T)) -> $K,
    site: meta.Location = meta.caller(),
) -> Result(map_module.Map(ValueOf(K), Slice(*ValueOf(ItemOf(T)))), arena.OutOfMemory)
requires ValueOf(K): Hashable + Equatable
{
    const V := ValueOf(ItemOf(T));
    let mut growing := map_module.Map(ValueOf(K), list.DynamicArray(V)).create(memory, site);
    let members_none := list.DynamicArray(V).create(memory, site);
    for item in walked {
        let item_key: ValueOf(K) = key(item);
        let ensured := growing.ensure(item_key, members_none, site)!;
        ensured.value.push(item, site)!;
    }
    let mut groups := map_module.Map(ValueOf(K), Slice(*V)).create(memory, site);
    groups.reserve(growing.count, site)!;
    for (member_key, members) in growing {
        groups.put(*member_key, members.items, site)!;
    }
    return .value(groups);
};

// Answers kept, R-391.

const MEMO := live.Kind.{
    name = "memoized function",
    numbers = .{
        .{ name = "entries" },
        .{ name = "bytes", unit = .bytes },
        .{ name = "misses" },
        .{ name = "not kept" },
        .{ name = "hits", measured_only = true },
    },
};
const MEMO_ENTRIES: u64 = 0;
const MEMO_BYTES: u64 = 1;
const MEMO_MISSES: u64 = 2;
const MEMO_REFUSED: u64 = 3;
const MEMO_HITS: u64 = 4;

/// How many answers a memo keeps unless its options say otherwise.
const MEMO_ENTRIES_DEFAULT: u64 = 1 << 16;

/// What a memoized function did so far.
pub const MemoStatistics := struct {
    hits: u64 = 0;
    misses: u64 = 0;
    entries: u64 = 0;
    /// Taken of the memo's arena.
    bytes: u64 = 0;
    /// Answers there was no room for, which are worked out again each time.
    refused: u64 = 0;
};

pub const MemoOptions := struct {
    /// Past it, as with a full arena, an answer is given and not kept. A function over an open set of arguments, a
    /// position or a string, would otherwise fill the arena and then work out every answer again at the cost of the
    /// copy that fails.
    entries_max: u64 = MEMO_ENTRIES_DEFAULT;
};

/// Belongs to one thread.
@opaque
pub const Memo := struct(A: type, B: type, function: fn(item: A) -> B) {
    answers: map_module.Map(A, B);
    memory: *mut arena.Arena;
    entries_max: u64;
    numbers: MemoStatistics = .{};
    listed: live.Listed;
};

/// Keeps what `function` answered to each argument, `let mut widths := iter.memoize(width_of, memory);` then
/// `widths.get(word)`. Only a `#pure` function has one answer to an argument. One of several values takes a tuple. The
/// arguments and answers are copied into `memory` with all they point to, so an answer lives as long as that.
pub const memoize := fn(
    $function: fn(item: $A) -> $B,
    memory: *mut arena.Arena,
    options: MemoOptions = .{},
    site: meta.Location = meta.caller(),
) -> Memo(A, B, function)
requires meta.require(is_pure(function), PURE_HELP) and A: Hashable + Equatable
{
    return .{
        answers = .create(memory, site),
        memory,
        entries_max = options.entries_max,
        listed = live.Listed.open(&MEMO, meta.declaration(function)[0].name, site),
    };
};

pub const Memo.get := fn(memo: *mut Memo($A, $B, $function), item: A, site: meta.Location = meta.caller()) -> B {
    if let .some(answer) := memo.answers.get_pointer(item) {
        memo.numbers.hits += 1;
        if live.IS_MEASURING {
            memo.listed.add(MEMO_HITS);
        }
        return *answer;
    }
    memo.numbers.misses += 1;
    memo.listed.add(MEMO_MISSES);
    let answer := @trace("std.iter.memoize.miss") { function(item) };
    return switch memo.keep(item, answer, site) {
        case .value(kept): { kept };
        case .error(_): {
            memo.numbers.refused += 1;
            memo.listed.add(MEMO_REFUSED);
            answer
        };
    };
};

const Memo.keep := fn(
    memo: *mut Memo($A, $B, $function),
    item: A,
    answer: B,
    site: meta.Location,
) -> Result(B, arena.OutOfMemory) {
    if memo.numbers.entries >= memo.entries_max {
        return .error(.out_of_memory);
    }
    let before := memo.memory.used_bytes;
    // What a refused copy took stays in the arena, so it counts too.
    defer {
        memo.numbers.bytes += memo.memory.used_bytes - before;
        memo.listed.set(MEMO_BYTES, memo.numbers.bytes);
    }
    let kept := meta.clone_deep(&answer, memo.memory)!;
    memo.answers.put(meta.clone_deep(&item, memo.memory)!, kept, site)!;
    memo.numbers.entries += 1;
    memo.listed.set(MEMO_ENTRIES, memo.numbers.entries);
    return .value(kept);
};

pub const Memo.statistics := fn(memo: *Memo($A, $B, $function)) -> MemoStatistics {
    return memo.numbers;
};

/// Ends the listing. The answers go back with the arena.
#resource.Release
pub const Memo.destroy := fn(memo: *mut Memo($A, $B, $function), site: meta.Location = meta.caller()) {
    log.debug("memoized function ended", memo.numbers, site);
    memo.listed.close(site);
};

const PURE_HELP: String = "tag the function `#pure`: its answers are kept or worked out on other threads";

const is_pure := fn($function: meta.Declaration) -> b8 {
    return meta.tag_find(function, check.Pure) is .some(_);
};

// On several threads, R-375, R-391.

/// Pieces for each worker, so that one with slow items leaves the rest to the others.
const PIECES_PER_WORKER: u64 = 8;

pub const ParallelOptions := struct {
    /// What `context.live`, the log and the debugger call the run, its workers with a number behind it.
    name: String = "parallel";
    /// As many as the processor runs at once without it, and never more than there are items.
    workers: ?u64 = .none;
    /// The fewest items a worker is started for: there are never more workers than the items hold of it, so that a run
    /// of cheap items stays on the calling thread, which thread creation would outweigh. 1 starts a worker for every
    /// item, as the slow items of a few pieces want.
    grain: u64 = 1;
    /// What the steps find in `context`, `context.for_thread(.{})` without it. It names no `allocator`: each worker has
    /// an arena of its own, which the caller takes over.
    context: ?contexts.Context = .none;
};

const RUN := live.Kind.{
    name = "parallel run",
    numbers = .{ .{ name = "items done" }, .{ name = "pieces" }, .{ name = "workers" } },
};
const RUN_DONE: u64 = 0;
const RUN_PIECES: u64 = 1;
const RUN_WORKERS: u64 = 2;

const WORKER := live.Kind.{
    name = "parallel worker",
    numbers = .{ .{ name = "items" }, .{ name = "pieces" } },
    links = .{ "of" },
};
const WORKER_ITEMS: u64 = 0;
const WORKER_PIECES: u64 = 1;
const WORKER_OF: u64 = 0;

/// One run, which all its workers point at.
const Run := struct {
    items_count: u64;
    pieces_count: u64;
    listed: live.Listed;
    /// The next piece that nobody has.
    next: atomic.Atomic(u64) = .{};
    is_stopped: atomic.Atomic(b8) = .{};
    /// A push into a worker's arena was refused, so its results are not whole.
    is_full: atomic.Atomic(b8) = .{};
    /// How many items each worker did, which it writes as it ends.
    items_done: Slice(*mut u64);
};

const Piece := struct {
    worker: u64;
    index: u64;
    items: Range(u64);
};

const workers_count_of := fn(items_count: u64, options: *ParallelOptions) -> u64 {
    let workers_by_grain := items_count / math.max(1, options.grain);
    return math.max(1, math.min(options.workers.or(cpu.logical_count()), workers_by_grain));
};

/// Runs `work` over every piece, the pieces in order and each one a run of the items in order. A single worker is the
/// calling thread, unless the steps get a context of their own.
const spread := fn(
    items_count: u64,
    pieces_count: u64,
    workers_count: u64,
    options: *ParallelOptions,
    site: meta.Location,
    $work: fn(piece: Piece),
) -> Result(void, error.Error) {
    let items_done := context.temporary.push_slice(u64, workers_count)!;
    let listed := live.Listed.open(&RUN, options.name, site);
    let mut begun := Run.{ items_count, pieces_count, listed, items_done };
    let run := &mut begun;
    defer run.listed.close(site);
    run.listed.capacity_set(RUN_DONE, items_count);
    run.listed.set(RUN_PIECES, pieces_count);
    run.listed.set(RUN_WORKERS, workers_count);
    @trace("std.iter.parallel") {
        if workers_count == 1 and options.context is .none {
            run.work(0, options.name, site, work);
        } else {
            thread.group(
                fn[run, options, workers_count, site](workers) {
                    // Those that run already leave the pieces they have not begun.
                    defer(.error) run.is_stopped.store(true, .relaxed);
                    for worker in 0 .. workers_count {
                        let name := f"{options.name} {worker}";
                        workers.spawn(
                            .{ name, context = options.context.or(context.for_thread(.{})) },
                            fn[run, worker, site]() run.work(worker, context.thread.name, site, work),
                            site,
                        )!;
                    }
                },
            )!;
        }
    }
    let least := (run.items_done |> min()).map(fn(items) *items).or(0);
    let most := (run.items_done |> max()).map(fn(items) *items).or(0);
    log.debug(
        "parallel run ended",
        .{ name = options.name, items = items_count, pieces = pieces_count, workers = workers_count, least, most },
        site,
    );
    if run.is_full.load(.relaxed) {
        return .error(error.create(.out_of_memory, f"no memory is left for a worker of {options.name}", site));
    }
};

const Run.work := fn(run: *mut Run, worker: u64, name: String, site: meta.Location, $work: fn(piece: Piece)) {
    let mut listed := live.Listed.open(&WORKER, name, site);
    defer listed.close(site);
    listed.link_set(WORKER_OF, &run.listed);
    let refused := pushes_refused();
    let mut items: u64 = 0;
    @trace("std.iter.parallel.worker") {
        while not run.is_stopped.load(.relaxed) limit none {
            let index := run.next.add(1, .relaxed);
            if index >= run.pieces_count {
                break;
            }
            let range := piece_of(run.items_count, run.pieces_count, index);
            @trace("std.iter.parallel.piece") {
                work(.{ worker, index, items = range });
            }
            let done := range.end - range.start;
            items += done;
            listed.add(WORKER_ITEMS, done);
            listed.add(WORKER_PIECES);
            run.listed.add(RUN_DONE, done);
            if pushes_refused() > refused {
                run.is_full.store(true, .relaxed);
                run.is_stopped.store(true, .relaxed);
            }
        }
    }
    run.items_done[worker] = items;
    log.count("std.iter.parallel.items", items);
    log.histogram("std.iter.parallel.items_per_worker", items);
};

/// The first `items % pieces` are one item longer than the others.
const piece_of := fn(items_count: u64, pieces_count: u64, index: u64) -> Range(u64) {
    let shortest := items_count / pieces_count;
    let longer := items_count % pieces_count;
    let start := index * shortest + math.min(index, longer);
    return start .. start + shortest + (if index < longer { 1 } else { 0 });
};

/// By the calling thread's arena, the one sign of a step that went on without memory. The registry may be too full to
/// list the arena, and then nothing counts.
const pushes_refused := fn() -> u64 {
    return context.allocator.listing.numbers().refused_count.or(0);
};

/// `each` of every item in the items' order, in `memory`, where what the workers allocated goes too. Fails when that is
/// full or a thread does not start.
pub const parallel_map := fn(
    items: Slice(*$A),
    $each: fn(item: *A) -> $B,
    memory: *mut arena.Arena,
    options: ParallelOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(Slice(*mut B), error.Error)
requires meta.require(is_pure(each), PURE_HELP)
{
    let mapped := memory.push_uninitialized(B, items.count, site)!;
    let workers := workers_count_of(items.count, &options);
    with context.allocator = memory {
        spread(
            items.count,
            math.min(items.count, workers * PIECES_PER_WORKER),
            workers,
            &options,
            site,
            fn[items, mapped](piece) {
                for index in piece.items {
                    mapped[index] = each(&items[index]);
                }
            },
        )!;
    }
    return .value(mapped);
};

/// Combines `each` of every item, in the items' order, so the answer is the one of a fold on one thread for every
/// lawful `Monoid`. `empty()` for no items.
pub const parallel_fold := fn(
    items: Slice(*$A),
    $each: fn(item: *A) -> $M,
    options: ParallelOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(M, error.Error)
requires M: types.Monoid and meta.require(is_pure(each), PURE_HELP)
{
    let workers := workers_count_of(items.count, &options);
    let pieces := math.min(items.count, workers * PIECES_PER_WORKER);
    let totals := context.temporary.push_uninitialized(M, pieces, site)!;
    spread(
        items.count,
        pieces,
        workers,
        &options,
        site,
        fn[items, totals](piece) {
            let mut total := M.empty();
            for index in piece.items {
                total = total.combine(each(&items[index]));
            }
            totals[piece.index] = total;
        },
    )!;
    return totals_combined(totals, options.name, site);
};

/// The same in whatever order the workers come to the items, with one total for each of them and not for each piece.
pub const parallel_fold_unordered := fn(
    items: Slice(*$A),
    $each: fn(item: *A) -> $M,
    options: ParallelOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(M, error.Error)
requires M: types.CommutativeMonoid and meta.require(is_pure(each), PURE_HELP)
{
    let workers := workers_count_of(items.count, &options);
    let totals := context.temporary.push_uninitialized(M, workers, site)!;
    for total in totals {
        *total = M.empty();
    }
    spread(
        items.count,
        math.min(items.count, workers * PIECES_PER_WORKER),
        workers,
        &options,
        site,
        fn[items, totals](piece) {
            let mut total := totals[piece.worker];
            for index in piece.items {
                total = total.combine(each(&items[index]));
            }
            totals[piece.worker] = total;
        },
    )!;
    return totals_combined(totals, options.name, site);
};

/// Folds one long piece for each worker into an `M` in place and combines only those, in the items' order, so an `M`
/// that is a container grows in the arena of its worker, never once for each item. All of it goes to `memory`. Fails
/// when that is full or a thread does not start.
pub const parallel_fold_into := fn(
    items: Slice(*$A),
    $each: fn(total: *mut $M, item: *A),
    memory: *mut arena.Arena,
    options: ParallelOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(M, error.Error)
requires M: types.Monoid
{
    let workers := workers_count_of(items.count, &options);
    let pieces := math.min(items.count, workers);
    let totals := context.temporary.push_uninitialized(M, pieces, site)!;
    with context.allocator = memory {
        spread(
            items.count,
            pieces,
            workers,
            &options,
            site,
            fn[items, totals](piece) {
                let total := &mut totals[piece.index];
                *total = M.empty();
                for index in piece.items {
                    each(total, &items[index]);
                }
            },
        )!;
        return totals_combined(totals, options.name, site);
    }
};

/// Fails when `combine` was refused memory of the caller's `context.allocator`.
const totals_combined := fn(totals: Slice(*$M), name: String, site: meta.Location) -> Result(M, error.Error) {
    let refused := pushes_refused();
    let mut total := M.empty();
    @trace("std.iter.parallel.combine") {
        for part in totals {
            total = total.combine(*part);
        }
    }
    if pushes_refused() > refused {
        return .error(error.create(.out_of_memory, f"no memory is left for the total of {name}", site));
    }
    return .value(total);
};
