//! A bad network on purpose, for what one endpoint sends: a developer plays over it, and a test draws the same losses
//! from the same seed. A simulation's own network, `std/sim`, breaks things below this one and for every socket; this one
//! also works between two real machines.
scope conditions;

const arena := scope "std/arena";
const container := scope "std/container";
const convert := scope "std/convert";
const math := scope "std/math";
const net := scope "std/net";
const random := scope "std/random";
const time := scope "std/time";

/// Datagrams held back at once. Past it they are lost, as in a router's full queue.
pub const HELD_MAX: u64 = 1024;

/// The longest latency and the widest jitter.
pub const DELAY_MAX: time.Duration = time.minutes(10);

/// The default is a clean wire. A share is 0 to 1.
pub const Conditions := struct {
    /// Added to every datagram, on the way out alone, so a round trip through two such endpoints takes twice as long.
    latency: time.Duration = .{};
    /// A datagram's delay varies by up to this much either way. By itself it keeps their order.
    jitter: time.Duration = .{};
    loss: f64 = 0.0;
    duplicates: f64 = 0.0;
    /// The share held back past the ones sent after them.
    reordered: f64 = 0.0;
};

pub const Conditions.is_clean := fn(conditions: *Conditions) -> b8 {
    let has_delay := conditions.latency != time.Duration.{} or conditions.jitter != time.Duration.{};
    return not has_delay and conditions.loss == 0.0 and conditions.duplicates == 0.0 and conditions.reordered == 0.0;
};

pub const Conditions.is_valid := fn(conditions: *Conditions) -> b8 {
    let has_shares := is_share(conditions.loss) and is_share(conditions.duplicates) and is_share(conditions.reordered);
    return has_shares and is_delay(conditions.latency) and is_delay(conditions.jitter);
};

const is_delay := fn(delay: time.Duration) -> b8 {
    return delay >= time.Duration.{} and delay <= DELAY_MAX;
};

const is_share := fn(share: f64) -> b8 {
    return share >= 0.0 and share <= 1.0;
};

/// A datagram on its way, first by when it is due and then by when it was sent.
const Due := struct {
    at: time.Duration;
    sequence: u64;
    slot: u32;
};

const Due.compare := fn(left: *Due, right: *Due) -> Order {
    let order := left.at.compare(&right.at);
    return if order == .equal { left.sequence.compare(&right.sequence) } else { order };
};

const Held := struct(BYTES: u64) {
    to: net.Address = .{ host = net.Host.any_v4, port = 0 };
    count: u64 = 0;
    bytes: u8[BYTES] = .{};
};

/// What stands between an endpoint and its socket, for datagrams of at most `BYTES`.
pub const Conditioner := struct(BYTES: u64) {
    conditions: Conditions;
    random: random.Generator;
    held: Slice(*mut Held(BYTES));
    free: u32[];
    due: container.Heap(Due);
    sequence: u64 = 0;
    /// No datagram that keeps its place is due before the one ahead of it.
    due_last: time.Duration = .{};
    lost_count: u64 = 0;
    duplicated_count: u64 = 0;
    reordered_count: u64 = 0;
    /// Lost because `HELD_MAX` others were under way.
    overflowed_count: u64 = 0;
};

/// Draws from a stream of its own, so conditions never shift another draw of the program.
pub const Conditioner.create := fn(
    memory: *mut arena.Arena,
    conditions: Conditions,
) -> Result(Conditioner($BYTES), arena.OutOfMemory)
requires conditions.is_valid()
{
    let mut conditioner: Conditioner(BYTES) = .{
        conditions,
        random = context.random.child("network conditions"),
        held = memory.push_slice(Held(BYTES), HELD_MAX)!,
        free = .create(memory),
        due = .create(memory),
    };
    conditioner.free.reserve(HELD_MAX)!;
    conditioner.due.reserve(HELD_MAX)!;
    for slot in 0 .. HELD_MAX {
        conditioner.free.push(convert.exact(u32, slot))!;
    }
    return conditioner;
};

/// Takes a datagram to deliver later, once, twice or never.
pub const Conditioner.send := fn(
    conditioner: *mut Conditioner($BYTES),
    to: net.Address,
    bytes: Slice(*u8),
    now: time.Duration,
)
requires bytes.count <= BYTES
{
    let conditions := conditioner.conditions;
    if conditioner.random.chance(conditions.loss) {
        conditioner.lost_count += 1;
        return;
    }
    let is_doubled := conditioner.random.chance(conditions.duplicates);
    for copy in u64.(0) .. (if is_doubled { 2 } else { 1 }) {
        let .some(slot) := conditioner.free.pop() else {
            conditioner.overflowed_count += 1;
            return;
        };
        let at := conditioner.due_draw(now);
        let held := &mut conditioner.held[slot];
        held.to = to;
        held.count = bytes.count;
        for index in 0 .. bytes.count {
            held.bytes[index] = bytes[index];
        }
        // Both lists reserved room for every slot, so neither push can fail.
        _ = conditioner.due.push(.{ at, sequence = conditioner.sequence, slot });
        conditioner.sequence += 1;
        conditioner.duplicated_count += copy;
    }
};

const Conditioner.due_draw := fn(conditioner: *mut Conditioner($BYTES), now: time.Duration) -> time.Duration {
    let conditions := conditioner.conditions;
    let swing := conditioner.random.unit(f64) * 2.0 - 1.0;
    let shift := convert.round_nearest(f64, conditions.jitter.nanoseconds()) * swing;
    let wanted := now + conditions.latency + time.nanoseconds(convert.truncate(s64, shift));
    let at := if wanted < now { now } else { wanted };
    if conditioner.random.chance(conditions.reordered) {
        conditioner.reordered_count += 1;
        let half := time.nanoseconds(math.div_truncate(conditions.latency.nanoseconds(), 2));
        return at + conditions.jitter + half + time.milliseconds(20);
    }
    if at > conditioner.due_last {
        conditioner.due_last = at;
    }
    return conditioner.due_last;
};

/// The next datagram that is due, or with `is_final` the next of all. Its bytes stand until the next `send`.
pub const Conditioner.next := fn(
    conditioner: *mut Conditioner($BYTES),
    now: time.Duration,
    is_final: b8 = false,
) -> ?struct {
    to: net.Address;
    bytes: Slice(*u8);
} {
    let .some(first) := conditioner.due.peek() else {
        return .none;
    };
    if first.at > now and not is_final {
        return .none;
    }
    let slot := first.slot;
    _ = conditioner.due.pop();
    _ = conditioner.free.push(slot);
    let held := &conditioner.held[slot];
    return .some(.{ to = held.to, bytes = held.bytes[0 .. held.count] });
};
