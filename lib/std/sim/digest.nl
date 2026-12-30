//! One number for all a value holds and reaches, R-264: field by field and never by raw bytes, so no padding enters it.
//! A pointer is followed the first time and counts as its number in that order from then on, so no address does, R-332.
//! A container counts as what it holds, whatever room it has, however often it changed and whatever it held before. Only of a
//! pool the free places and their generations count too, since the next handles hang on them.
//! What pointers lead to waits in a queue, so a list of a million nodes takes no deeper stack than one of two.
//! The same walk checks every type's own clause, R-240.
//!
//! `arguments_of` takes what a table is asked the same way, for a recording, and `unrecorded` is the answer to what none
//! holds.
scope digest;

const arena := scope "std/arena";
const clocks := scope "std/clock";
const code := scope "std/os/code";
const container := scope "std/container";
const convert := scope "std/convert";
const entropies := scope "std/entropy";
const file := scope "std/file";
const handles := scope "std/handle";
const hash := scope "std/hash";
const interprocess := scope "std/platform/interprocess";
const iter := scope "std/iter";
const list := scope "std/list";
const live := scope "std/live";
const map := scope "std/map";
const meta := scope "std/meta";
const net := scope "std/net";
const platforms := scope "std/platform";
const processes := scope "std/process";
const terminals := scope "std/terminal";
const text := scope "std/text";
const thread := scope "std/thread";
const worlds := scope "std/sim/world";

pub const Broken := struct {
    type_name: String;
    clause: String;
};

/// One place read as one type. A pointer to a struct and one to its first field have the same address.
const Place := struct {
    address: u64;
    /// Of the type's description, of which there is one.
    described: u64;
};

const Place.hash := fn(place: *Place, hasher: *mut hash.Hasher) {
    hasher.write_word(place.address);
    hasher.write_word(place.described);
};

/// What a pointer led to, still to be read.
const Pending := struct {
    target: meta.Any;
    walk: fn(walker: *mut Walker, target: meta.Any) -> Result(void, arena.OutOfMemory);
};

pub const Walker := struct {
    hasher: hash.Hasher;
    /// Which visit each place was first met at.
    visited: map.Map(Place, u64);
    /// Those before `next` are read. Empty between two calls of `walk`.
    pending: Pending[];
    next: u64 = 0;
    /// The first clause that does not hold.
    broken: ?Broken = .none;
};

pub const Walker.create := fn(memory: *mut arena.Arena) -> Walker {
    return .{ hasher = hash.Hasher.create(0), visited = .create(memory), pending = .create(memory) };
};

/// Of one value alone.
pub const of := fn(value: *$T, memory: *mut arena.Arena) -> Result(u64, arena.OutOfMemory) {
    let mut walker := Walker.create(memory);
    walker.walk(value)!;
    return walker.hasher.finish();
};

/// What stands for a thing of the run and not for a value: memory, a place in a registry, code.
const is_opaque := fn(T: type) -> b8 {
    return T == arena.Arena or T == live.Object or T == meta.Any or meta.kind(T) is .function;
};

/// Reads the value and all it reaches.
pub const Walker.walk := fn(walker: *mut Walker, value: *$T) -> Result(void, arena.OutOfMemory) {
    walker.enter(value)!;
    while walker.next < walker.pending.items.count limit none {
        let pending := walker.pending[walker.next];
        walker.next += 1;
        pending.walk(walker, pending.target)!;
    }
    walker.pending.clear();
    walker.next = 0;
};

const Walker.enter := fn(walker: *mut Walker, value: *$T) -> Result(void, arena.OutOfMemory) {
    if is_opaque(T) {
        return;
    }
    if walker.broken is .none and let .some(clause) := meta.value_broken(T, value) {
        walker.broken = .some(.{ type_name = meta.type_info(T).name, clause = meta.source(clause) });
    }
    if T == String {
        walker.hasher.write(value.bytes());
        return;
    }
    if T == text.Buffer or meta.generic(T) == text.Fixed {
        walker.hasher.write(value.view().bytes());
        return;
    }
    if meta.generic(T) == list.Fixed {
        let held := value.view();
        return walker.enter(&held);
    }
    if meta.generic(T) == list.DynamicArray {
        return walker.enter(&value.items);
    }
    if meta.generic(T) == map.Map {
        walker.hasher.write_word(value.count);
        for (key, item) in value.walk() {
            walker.enter(key)!;
            walker.enter(item)!;
        }
        return;
    }
    if meta.generic(T) == container.Ring or meta.generic(T) == container.Queue {
        walker.hasher.write_word(value.count);
        for item in value.walk() {
            walker.enter(item)!;
        }
        return;
    }
    if meta.generic(T) == container.Cache {
        // From the newest to the oldest, which is the order entries leave in.
        walker.hasher.write_word(value.places.count);
        let mut next := value.newest;
        for _ in 0 .. value.places.count {
            let node := &value.nodes.items[next];
            walker.enter(&node.key)!;
            walker.enter(&node.value)!;
            walker.hasher.write_word(node.tag);
            next = node.older;
        }
        return;
    }
    if meta.generic(T) == handles.Pool {
        // A thread of the program may stand in a walk when a step ends. Which slots are free is open until it moves on.
        if value.slots.items |> iter.all(fn(slot) slot.walks == 0) {
            value.slots_digest(&mut walker.hasher);
        }
        for (slot, index) in value.slots.items |> iter.enumerate() {
            if slot.live {
                walker.hasher.write_word(index);
                walker.hasher.write_word(slot.generation);
                walker.enter(&slot.value)!;
            }
        }
        return;
    }
    if meta.generic(T) == Slice {
        return walker.run(*value);
    }
    switch meta.kind(T) {
        case .struct, .tuple: {
            unroll for field in meta.fields(T) {
                let part := meta.field_get(*value, field);
                walker.enter(&part)!;
            }
        };
        case .union: {
            walker.hasher.write_word(convert.truncate(u64, meta.enum_value(meta.variant(*value))));
            unroll for variant in meta.variants(T) {
                if variant.type != void {
                    if let .some(payload) := meta.variant_get(value, variant) {
                        walker.enter(payload)!;
                    }
                }
            }
        };
        case .array: {
            return walker.run(value[..]);
        };
        case .distinct: {
            let base := meta.part_types(T)[0].(*value);
            walker.enter(&base)!;
        };
        case .pointer: { walker.follow(*value)!; };
        case .enum: { walker.hasher.write_word(convert.truncate(u64, meta.enum_value(*value))); };
        case .boolean: { walker.hasher.write_word(if *value { 1 } else { 0 }); };
        case .float: { walker.hasher.write_word(convert.bits(convert.round_nearest(f64, *value))); };
        case .integer: { walker.integer(*value); };
        case _: { walker.leaf(value); };
    }
};

/// A vector, or whatever else hashes itself.
const Walker.leaf := fn(walker: *mut Walker, value: *$T)
requires T: Hashable
{
    value.hash(&mut walker.hasher);
};

/// The elements of a run, each by its place. A run of bytes has no clause or pointer to look at, so it is hashed as one
/// piece of bytes and not one word for each.
const Walker.run := fn(walker: *mut Walker, elements: Slice(*u8)) -> Result(void, arena.OutOfMemory) {
    walker.hasher.write_word(elements.count);
    walker.hasher.write(elements);
};

const Walker.run := fn(walker: *mut Walker, elements: Slice(*mut u8)) -> Result(void, arena.OutOfMemory) {
    walker.hasher.write_word(elements.count);
    walker.hasher.write(elements);
};

const Walker.run := fn(walker: *mut Walker, elements: Slice($P)) -> Result(void, arena.OutOfMemory) {
    walker.hasher.write_word(elements.count);
    for index in 0 .. elements.count {
        walker.enter(&elements[index])!;
    }
};

/// `void`, which holds nothing.
const Walker.leaf := fn(_: *mut Walker, _: *$T) {};

const Walker.integer := fn(walker: *mut Walker, value: $T) {
    walker.hasher.write_word(convert.truncate(u64, value));
    if meta.size_of(T) > 8 {
        walker.hasher.write_word(convert.truncate(u64, value >> 64));
    }
};

const Walker.follow := fn(walker: *mut Walker, pointer: *$T) -> Result(void, arena.OutOfMemory) {
    let place: Place = .{ address = meta.address(pointer), described = meta.address(meta.type_info(T)) };
    if let .some(index) := walker.visited.get(place) {
        walker.hasher.write_word(index);
        return;
    }
    let index := walker.visited.count;
    walker.visited.put(place, index)!;
    walker.hasher.write_word(index);
    walker.pending.push(.{ target = meta.any(pointer), walk = pending_walk(T) })!;
};

/// The walk over a `T` whose type is known again from here.
const pending_walk := fn(T: type) -> fn(walker: *mut Walker, target: meta.Any) -> Result(void, arena.OutOfMemory) {
    return fn(walker, target) {
        let .some(value) := meta.cast(T, target) else {
            unreachable("the walk was made for the type it is stored with");
        };
        walker.enter(value)!;
    };
};

// What a table is asked.

/// What a table is asked, in one number: numbers, texts, bytes to be written and what a pointer shows. Bytes that the
/// call fills count by their room alone.
pub const arguments_of := fn(arguments: *$A) -> u64 {
    let scratch := arena.scratch(context.allocator);
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    let mut walker := Walker.create(scratch);
    unroll for field in meta.fields(A) {
        ask(&mut walker, meta.field_get(*arguments, field));
    }
    return walker.hasher.finish();
};

const ask := fn(walker: *mut Walker, argument: $T) {
    worlds.kept(walker.walk(&argument));
};

const ask := fn(walker: *mut Walker, filled: Slice(*mut $T)) {
    walker.hasher.write_word(filled.count);
};

/// What is watched for. The answers stand in the same places.
const ask := fn(walker: *mut Walker, watches: Slice(*mut net.Watch)) {
    walker.hasher.write_word(watches.count);
    for watch in watches {
        worlds.kept(walker.walk(&watch.socket));
        worlds.kept(walker.walk(&watch.interest));
    }
};

const ask := fn(walker: *mut Walker, name: interprocess.Name) {
    walker.hasher.write(name.text().bytes());
};

/// What the caller opened the process with is no part of the call.
const ask := fn(walker: *mut Walker, process: *mut processes.Process) {
    walker.hasher.write_word(process.id);
};

// Each of these stands at another place and may hold something else in another run.
const ask := fn(_: *mut Walker, _: *mut arena.Arena) {};
const ask := fn(_: *mut Walker, _: *mut thread.Start) {};
const ask := fn(_: *mut Walker, _: *mut processes.GpuMonitor) {};

/// A start's memory is a place too.
const ask := fn(walker: *mut Walker, options: processes.StartOptions) {
    let mut placeless := options;
    placeless.memory = .none;
    worlds.kept(walker.walk(&placeless));
};

// What is known of a call by its type.

pub const memory_of := fn(arguments: *$A) -> *mut arena.Arena {
    unroll for field in meta.fields(A) {
        if field.type == *mut arena.Arena {
            return meta.field_get(*arguments, field);
        }
        if field.type == processes.StartOptions {
            return meta.field_get(*arguments, field).memory.or(context.allocator);
        }
    }
    return context.allocator;
};

/// How much of a slice the call says it filled, `.none` where its result says nothing of it.
pub const said_count := fn(result: *$R) -> ?u64 {
    return if R == u64 { .some(*result) } else if meta.generic(R) == Option {
        if let .some(value) := result { said_count(value) } else { .some(0) }
    } else if meta.generic(R) == Result {
        if let .value(value) := result { said_count(value) } else { .some(0) }
    } else if meta.kind(R) is .tuple {
        said_count(&result.0)
    } else {
        .none
    };
};

/// Whether a call hands over what no file may hold: neither it nor a number made of it is kept.
pub const is_secret := fn(T: type, name: String) -> b8 {
    return T == platforms.Table and (name == "secret_add" or name == "secret_read");
};

pub const is_clock_read := fn(T: type, name: String) -> b8 {
    return T == clocks.Table and (name == "now" or name == "now_coarse" or name == "monotonic");
};

// What a table answers in its place.

/// What a replay answers where the recording holds nothing: that there is nothing, or an error.
pub const unrecorded := fn(R: type) -> R {
    if R == void {
        return .{};
    }
    if meta.generic(R) == Option {
        return .none;
    }
    if meta.generic(R) == Result {
        return .error(refusal(meta.argument_types(R)[1]));
    }
    if R == interprocess.Accepted {
        return .nobody;
    }
    if R == net.WatcherCondition {
        return .{ backend = .simulated, watched = 0, capacity = 0 };
    }
    return meta.default(R);
};

const REFUSED := "a replay does not reach the system";

/// The error by which each table says that the system does not do this.
const refusal := fn(E: type) -> E {
    const NUMBER := code.NOT_SUPPORTED;
    if E == file.Error {
        return .failed(.{ path = "", operation = .open, code = NUMBER, cause = REFUSED });
    }
    if E == net.Error {
        return .unsupported;
    }
    if E == processes.Error {
        return .failed(.{ process = "", operation = .start, code = NUMBER });
    }
    if E == code.Refused {
        return .refused(NUMBER);
    }
    if E == platforms.Failure {
        return .{ operation = .secret_read, code = NUMBER };
    }
    if E == interprocess.Error {
        return .failed(.{ operation = .connect, code = NUMBER });
    }
    if E == terminals.Failure {
        return .{ operation = .write, code = NUMBER };
    }
    if E == entropies.Error {
        return .failed(.{ code = NUMBER });
    }
    meta.fail_at_value(meta.type_info(E).name, "a table answers with an error that a replay cannot give");
};
