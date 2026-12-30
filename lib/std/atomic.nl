//! Values that threads share without a lock, R-202, under C++20's memory model without `consume`, R-333. In `test` and
//! `fuzz` builds every operation crosses `context.threads`, R-224, so a simulated schedule may run another thread
//! there, hand a load an older store its ordering permits, or fail a weak exchange.
//!
//! ```nya
//! let before := counter.add(1, .relaxed);
//! ```
scope atomic;

const build := scope "std/build";
const meta := scope "std/meta";
const thread := scope "std/thread";

pub const Ordering := enum u8 {
    relaxed;
    acquire;
    release;
    acquire_release;
    sequential;
};

/// What an operation that reads and writes in one step does to the value.
const Change := enum u8 {
    exchange;
    add;
    subtract;
    bit_and;
    bit_or;
    bit_xor;
};

/// The widest value every target of R-012 compares and exchanges without a lock.
const WIDTH_BYTES_MAX: u64 = switch build.target.arch {
    case .x86_64, .aarch64: { 16 };
    case _: { 8 };
};

const CROSSES: b8 = switch build.mode {
    case .test, .fuzz: { true };
    case _: { false };
};

@intrinsic("atomic.load", .{ effect = true })
const atomic_load: fn(place: *$T, ordering: Ordering) -> T;

@intrinsic("atomic.store", .{ effect = true })
const atomic_store: fn(place: *mut $T, value: T, ordering: Ordering);

@intrinsic("atomic.rmw", .{ effect = true })
const atomic_change: fn(place: *mut $T, change: Change, value: T, ordering: Ordering) -> T;

/// The value it found, and whether that was `expected`.
@intrinsic("atomic.compare_exchange", .{ effect = true })
const atomic_compare_exchange: fn(
    place: *mut $T,
    expected: T,
    desired: T,
    success: Ordering,
    failure: Ordering,
) -> (T, b1);

@intrinsic("atomic.compare_exchange_weak", .{ effect = true })
const atomic_compare_exchange_weak: fn(
    place: *mut $T,
    expected: T,
    desired: T,
    success: Ordering,
    failure: Ordering,
) -> (T, b1);

@intrinsic("atomic.fence", .{ effect = true })
const atomic_fence: fn(ordering: Ordering);

/// An integer or a pointer that any thread may read and write. Its layout is `T`'s. Its operations have no span, since
/// the profiler itself uses them, and code that runs where the context is another thread's.
@synchronizes
pub const Atomic := struct(T: type) {
    value: T = meta.default(T);
} requires meta.size_of(T) <= WIDTH_BYTES_MAX;

@trace(false)
pub const Atomic.load := fn(cell: *Atomic($T), $ordering: Ordering) -> T
requires (ordering == .relaxed or ordering == .acquire or ordering == .sequential)
{
    if CROSSES {
        let mut older := atomic_load(&cell.value, .relaxed);
        if crossed(cell, .load, ordering, bytes_of(&mut older)) is .older {
            return older;
        }
    }
    return atomic_load(&cell.value, ordering);
};

@trace(false)
pub const Atomic.store := fn(cell: *Atomic($T), value: T, $ordering: Ordering)
requires (ordering == .relaxed or ordering == .release or ordering == .sequential)
{
    if CROSSES {
        _ = crossed(cell, .store, ordering);
    }
    atomic_store(&mut cell.value, value, ordering);
};

/// Every operation from here to `xor` returns the value it replaced.
@trace(false)
pub const Atomic.exchange := fn(cell: *Atomic($T), value: T, $ordering: Ordering) -> T {
    return cell.changed(.exchange, value, ordering);
};

/// Wraps on overflow.
@trace(false)
pub const Atomic.add := fn(cell: *Atomic($T), value: T, $ordering: Ordering) -> T
requires T: Integer
{
    return cell.changed(.add, value, ordering);
};

/// Wraps on overflow.
@trace(false)
pub const Atomic.subtract := fn(cell: *Atomic($T), value: T, $ordering: Ordering) -> T
requires T: Integer
{
    return cell.changed(.subtract, value, ordering);
};

@trace(false)
pub const Atomic.and := fn(cell: *Atomic($T), value: T, $ordering: Ordering) -> T
requires T: Integer
{
    return cell.changed(.bit_and, value, ordering);
};

@trace(false)
pub const Atomic.or := fn(cell: *Atomic($T), value: T, $ordering: Ordering) -> T
requires T: Integer
{
    return cell.changed(.bit_or, value, ordering);
};

@trace(false)
pub const Atomic.xor := fn(cell: *Atomic($T), value: T, $ordering: Ordering) -> T
requires T: Integer
{
    return cell.changed(.bit_xor, value, ordering);
};

/// Stores `desired` where it finds `expected`. `.value` is the value replaced and `.error` the one found instead.
@trace(false)
pub const Atomic.compare_exchange := fn(
    cell: *Atomic($T),
    expected: T,
    desired: T,
    $success: Ordering,
    $failure: Ordering = strongest_failure(success),
) -> Result(T, T)
requires (failure == .relaxed or failure == .acquire or failure == .sequential)
{
    if CROSSES {
        _ = crossed(cell, .compare_exchange, success);
    }
    let (found, is_stored) := atomic_compare_exchange(&mut cell.value, expected, desired, success, failure);
    return if is_stored { .value(found) } else { .error(found) };
};

/// May fail although it found `expected`, so it stands in a loop, where it is the cheaper of the two on some targets.
@trace(false)
pub const Atomic.compare_exchange_weak := fn(
    cell: *Atomic($T),
    expected: T,
    desired: T,
    $success: Ordering,
    $failure: Ordering = strongest_failure(success),
) -> Result(T, T)
requires (failure == .relaxed or failure == .acquire or failure == .sequential)
{
    if CROSSES and crossed(cell, .compare_exchange_weak, success) is .fails {
        return .error(atomic_load(&cell.value, failure));
    }
    let (found, is_stored) := atomic_compare_exchange_weak(&mut cell.value, expected, desired, success, failure);
    return if is_stored { .value(found) } else { .error(found) };
};

/// `.relaxed` is legal and orders nothing.
@trace(false)
pub const fence := fn($ordering: Ordering) {
    if CROSSES {
        _ = context.threads.cross(.{ kind = .fence, ordering });
    }
    atomic_fence(ordering);
};

/// The strongest ordering a failed exchange, which only reads, can have beside `success`.
const strongest_failure := fn(success: Ordering) -> Ordering {
    return switch success {
        case .relaxed, .release: { .relaxed };
        case .acquire, .acquire_release: { .acquire };
        case .sequential: { .sequential };
    };
};

@trace(false)
const Atomic.changed := fn(cell: *Atomic($T), change: Change, value: T, $ordering: Ordering) -> T {
    if CROSSES {
        _ = crossed(cell, .change, ordering);
    }
    return atomic_change(&mut cell.value, change, value, ordering);
};

@trace(false)
const crossed := fn(
    cell: *Atomic($T),
    kind: thread.CrossingKind,
    ordering: Ordering,
    older: Slice(*mut u8) = .{},
) -> thread.Decision {
    let address := meta.address(&cell.value);
    return context.threads.cross(.{ kind, address, ordering, current = bytes_of(&mut cell.value), older });
};

/// The bytes a schedule keeps and hands out as older values. A pointer has none to show, so a load of one always reads
/// the newest.
@trace(false)
const bytes_of := fn(value: *mut $T) -> Slice(*mut u8)
requires T: Integer
{
    return meta.bytes_mut(value);
};

@trace(false)
const bytes_of := fn(_: *mut $P) -> Slice(*mut u8)
requires meta.kind(P) is .pointer
{
    return .{};
};

@trace(false)
const bytes_of := fn(_: *mut ?$P) -> Slice(*mut u8)
requires meta.kind(P) is .pointer
{
    return .{};
};
