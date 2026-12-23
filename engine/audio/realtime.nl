//! What the sound device's own thread may run. A pause there of a few milliseconds is a click everybody hears, so code
//! on it allocates nothing, takes no lock, waits for nothing and reaches no part of the context.
//!
//! ```nya
//! #realtime.RealTime
//! const device_fill := fn(...) { ... };
//! ```
//!
//! The tag is a promise the build checks: every function the tagged one reaches is walked, and the finding names the
//! calls from it down to the first step that could stop, "`device_fill` calls `Mixer.render` calls `Arena.push`, which
//! allocates". What the walk cannot see, a call through a stored function among it, meets a second guard while the
//! program runs: the thread's context holds arenas without room, `engine/sealed`, so an allocation there fails with
//! `out_of_memory` in every build.
//!
//! `Queue` is how the two sides talk: one thread pushes, one pops, and neither ever waits for the other.
scope realtime;

const arena := scope "std/arena";
const atomic := scope "std/atomic";
const math := scope "std/math";
const meta := scope "std/meta";
const text := scope "std/text";

/// Tags a function that runs where nothing may wait.
pub const RealTime := struct {
    /// States it for what the check cannot see into. `reason` says why it holds.
    trusted: b8 = false;
    reason: String = "";
};

/// The C functions such a thread may call, each looked at by hand.
const C_ALLOWED: String[_] = .{
    // This thread holds the stream's lock already, and SDL's queue takes memory only until it has chunks enough.
    "SDL_PutAudioStreamData",
    // It reads the machine's monotonic clock, which no thread holds.
    "SDL_GetTicksNS",
};

/// What a module does to a thread that may not stop.
const BLOCKING: (String, String)[_] = .{
    ("std/arena", "allocates"),
    ("std/heap", "allocates"),
    ("std/list", "may grow an array"),
    ("std/map", "may grow a table"),
    ("std/thread", "locks or waits"),
    ("std/live", "takes the registry's lock"),
    ("std/log", "writes a log line"),
    ("std/io", "writes to a stream"),
    ("std/file", "waits for a disk"),
    ("std/net", "waits for a network"),
    ("std/process", "waits for a process"),
    ("std/clock", "asks the system for the time"),
    ("std/entropy", "asks the system for entropy"),
};

/// The findings name the calls from the tagged function to the step that may stop it.
@check
const real_time_functions := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut findings: meta.Diagnostic[] = .create(meta.arena());
    for entry in meta.tagged(RealTime) {
        if entry.tag.trusted {
            continue;
        }
        let function := checked.function(entry.target);
        let mut path: (*meta.Function)[] = .create(meta.arena());
        let mut seen: (*meta.Function)[] = .create(meta.arena());
        if let .some(reason) := blocker_find(checked, function, &mut path, &mut seen) {
            let mut route := text.Buffer.create(meta.arena());
            for step in path {
                route.write(f"`{step.name}` calls ").or({});
            }
            let message := f"`{function.name}` runs in real time: {route.view()}{reason}";
            let finding := meta.Diagnostic.error(function.name_span, message);
            if findings.push(finding) is .error(_) {
                meta.trap(.out_of_memory, "no memory is left for the findings of a check");
            }
        }
    }
    return findings.items;
};

/// Why `function` may stop, `path` then holding the calls that lead there. One already seen is judged where it was
/// first met, so recursion ends.
const blocker_find := fn(
    checked: *meta.Program,
    function: *meta.Function,
    path: *mut (*meta.Function)[],
    seen: *mut (*meta.Function)[],
) -> ?String {
    for known in seen {
        if meta.same(*known, function) {
            return .none;
        }
    }
    if seen.push(function) is .error(_) {
        meta.trap(.out_of_memory, "no memory is left for the call graph");
    }
    if let .some(vouched) := meta.tag_find(function, RealTime) and vouched.trusted {
        return .none;
    }
    if function.is_c_import {
        for allowed in C_ALLOWED {
            if function.name == allowed {
                return .none;
            }
        }
        return .some(f"`{function.name}`, a C function nobody vouched for");
    }
    // In `test` and `fuzz` an atomic crosses `context.threads`, which is how a simulated schedule steps in. It is no wait
    // in a program that runs.
    if function.module == "std/atomic" {
        return .none;
    }
    for blocking in BLOCKING {
        if function.module == blocking.0 {
            return .some(f"`{function.name}`, which {blocking.1}");
        }
    }
    for expression in meta.body(function).expressions {
        if let .some(field) := expression.context_field {
            return .some(f"`{function.name}` reads `context.{field}`");
        }
        let .some(callee) := expression.callee else {
            continue;
        };
        if path.push(function) is .error(_) {
            meta.trap(.out_of_memory, "no memory is left for the call graph");
        }
        if let .some(reason) := blocker_find(checked, checked.function(callee), path, seen) {
            return .some(reason);
        }
        _ = path.pop();
    }
    return .none;
};

/// A ring from one thread to another. `push` belongs to one of them and `pop` to the other; both return at once.
@synchronizes
pub const Queue := struct(T: type) {
    slots: Slice(*mut T);
    /// Ever pushed, written by the pushing thread alone. Each count has a cache line of its own, so the two threads do
    /// not take one from each other.
    @align(64)
    pushed: atomic.Atomic(u64) = .{};
    /// Ever popped, written by the popping thread alone.
    @align(64)
    popped: atomic.Atomic(u64) = .{};
    @align(64)
    refused: atomic.Atomic(u64) = .{};
    peak: atomic.Atomic(u64) = .{};
};

pub const Queue.create := fn(
    memory: *mut arena.Arena,
    T: type,
    capacity: u64,
    site: meta.Location = meta.caller(),
) -> Result(Queue(T), arena.OutOfMemory)
requires capacity > 0
{
    return Queue(T).{ slots = memory.push_uninitialized(T, capacity, site)! };
};

/// What the popping thread reads is the item as it stood here, by the release of `pushed` and its acquire in `pop`.
pub const Queue.push := fn(queue: *Queue($T), item: T) -> Result(void, union { full; }) {
    let pushed := queue.pushed.load(.relaxed);
    let waiting := pushed - queue.popped.load(.acquire);
    if waiting == queue.slots.count {
        _ = queue.refused.add(1, .relaxed);
        return .error(.full);
    }
    queue.slots[pushed % queue.slots.count] = item;
    queue.pushed.store(pushed + 1, .release);
    if waiting + 1 > queue.peak.load(.relaxed) {
        queue.peak.store(waiting + 1, .relaxed);
    }
};

pub const Queue.pop := fn(queue: *Queue($T)) -> ?T {
    let popped := queue.popped.load(.relaxed);
    if queue.pushed.load(.acquire) == popped {
        return .none;
    }
    let item := queue.slots[popped % queue.slots.count];
    queue.popped.store(popped + 1, .release);
    return .some(item);
};

pub const Queue.count := fn(queue: *Queue($T)) -> u64 {
    // The popping side first: read the other way round it could be past the count of pushes read before.
    let popped := queue.popped.load(.acquire);
    return queue.pushed.load(.acquire) - popped;
};

/// Whether the next `push` would be refused. Asked by the pushing thread it stays true to its next push, since the other
/// side only makes room.
pub const Queue.is_full := fn(queue: *Queue($T)) -> b8 {
    return queue.count() == queue.slots.count;
};

pub const QueueStatistics := struct {
    waiting: u64;
    capacity: u64;
    peak: u64;
    pushed: u64;
    /// Pushes that found it full.
    refused: u64;
};

pub const Queue.statistics := fn(queue: *Queue($T)) -> QueueStatistics {
    return .{
        waiting = queue.count(),
        capacity = queue.slots.count,
        peak = queue.peak.load(.relaxed),
        pushed = queue.pushed.load(.relaxed),
        refused = queue.refused.load(.relaxed),
    };
};

/// Samples from the thread that decodes to the one that mixes, in whole frames.
@synchronizes
pub const SampleQueue := struct {
    values: Slice(*mut f32);
    channels: u32;
    @align(64)
    written: atomic.Atomic(u64) = .{};
    @align(64)
    read: atomic.Atomic(u64) = .{};
    /// The frame the source ends at, once the writer knows it.
    end: atomic.Atomic(u64) = .{ value = u64.maximum };
};

pub const SampleQueue.capacity := fn(queue: *SampleQueue) -> u64 {
    return queue.values.count / queue.channels;
};

/// Frames the writer may still write.
pub const SampleQueue.room := fn(queue: *SampleQueue) -> u64 {
    return queue.capacity() - (queue.written.load(.relaxed) - queue.read.load(.acquire));
};

/// The writer's next run without a wrap, at most `frames_max` long. `advance` hands over what was filled of it.
pub const SampleQueue.next := fn(queue: *SampleQueue, frames_max: u64) -> Slice(*mut f32) {
    let start := queue.written.load(.relaxed) % queue.capacity();
    let frames := math.min(math.min(queue.room(), queue.capacity() - start), frames_max);
    return queue.values[start * queue.channels .. (start + frames) * queue.channels];
};

pub const SampleQueue.advance := fn(queue: *SampleQueue, frames: u64)
requires frames <= queue.room()
{
    queue.written.store(queue.written.load(.relaxed) + frames, .release);
};

/// The reader's view of one value. The frame lies between what it released and what was written.
pub const SampleQueue.value := fn(queue: *SampleQueue, frame: u64, channel: u32) -> f32 {
    return queue.values[(frame % queue.capacity()) * queue.channels + channel];
};

/// The reader needs nothing before `frame` any more.
pub const SampleQueue.release_before := fn(queue: *SampleQueue, frame: u64) {
    if frame > queue.read.load(.relaxed) {
        queue.read.store(frame, .release);
    }
};
