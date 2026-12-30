//! Everything the program holds open: each arena, file, socket, process, thread, timer, cache or pool with its name,
//! the place that made it and its numbers. The module that makes a resource registers it here, so one walk lists them
//! all, in the program, in `std/log`'s control socket and in a crash report, R-208.
//!
//! ```nya
//! const READ: u64 = 0;
//! const WRITTEN: u64 = 1;
//! const FILE: live.Kind = .{
//!     name = "file",
//!     numbers = .{ .{ name = "read", unit = .bytes }, .{ name = "written", unit = .bytes } },
//!     states = .{ "open", "locked" },
//! };
//!
//! let object := context.live.open(&FILE, path, site);
//! context.live.add(object, READ, count);
//! context.live.close(object);
//!
//! for resource in context.live.walk() {
//!     io.println(f"{resource}");
//! }
//! ```
//!
//! Every build lists, `release` included: opening and closing an object costs a clock read, a short lock and a copy of
//! its name, and nothing allocates. The registry is all zeros until it is used, so it takes memory only for as many
//! objects as were open at once. What moves on a hot path goes behind `IS_MEASURING`.
//!
//! The order and the handles come from the calls alone, never from an address or a real clock, so two runs of a seed
//! list the same. A simulation gives its program a registry of its own, `with context.live = &mut registry`.
scope live;

const arena := scope "std/arena";
const atomic := scope "std/atomic";
const build := scope "std/build";
const convert := scope "std/convert";
const crash := scope "std/crash";
const error := scope "std/error";
const io := scope "std/io";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const text := scope "std/text";
const thread := scope "std/thread";
const time := scope "std/time";

/// How many objects the program's own registry lists at once, more than the descriptors a server is allowed. One more
/// is counted in `dropped_count` and otherwise works as any other.
pub const OBJECTS_MAX: u64 = 65536;

/// How many numbers one object has.
pub const NUMBERS_MAX: u64 = 16;

/// How many metrics the program's own registry holds.
pub const METRICS_MAX: u64 = 256;

/// How many links to other objects one object has.
pub const LINKS_MAX: u64 = 2;

/// How many texts one object has, and the bytes kept of each. A longer one keeps its end.
pub const TEXTS_MAX: u64 = 2;
pub const TEXT_BYTES_MAX: u64 = 56;

/// The bytes kept of a name, two IPv6 addresses among them. A longer one keeps its end, which is the part that tells
/// two paths apart.
pub const NAME_BYTES_MAX: u64 = 128;

/// How many notes stand at once, and the bytes kept of each.
pub const NOTES_MAX: u64 = 16;
pub const NOTE_BYTES_MAX: u64 = 1024;

/// The bytes kept of an object's last failure.
pub const FAILURE_BYTES_MAX: u64 = 64;

/// Whether this build measures, R-259. A number that would cost something where it moves, as each push of an arena, is
/// kept behind it, a constant, so a release build holds no trace of it.
pub const IS_MEASURING: b8 = switch build.mode {
    case .debug, .dev, .test, .profile: { true };
    case .release, .bench, .fuzz, .coverage: { false };
};

pub const Unit := enum u8 {
    count;
    bytes;
    nanoseconds;
};

/// What it means that a number reached its capacity.
pub const Bound := enum u8 {
    /// The next one in is refused.
    refuses;
    /// Full by design: a cache that evicts.
    evicts;
    /// Full by design: a ring that overwrites its oldest.
    overwrites;
};

pub const Number := struct {
    name: String;
    unit: Unit = .count;
    bound: Bound = .refuses;
    /// Moved only behind `IS_MEASURING`, so a release build lists it as unknown, never as 0.
    measured_only: b8 = false;
    /// Only the kind's `sample` knows it, so a crash report, which asks nobody, lists it as unknown.
    is_sampled: b8 = false;
    /// False for a number that is no amount, as an id or a hash, of which the most says nothing.
    has_peak: b8 = true;
};

/// What the objects of one sort have in common, a constant of the module that makes them.
pub const Kind := struct {
    name: String;
    numbers: Slice(*Number) = .{};
    /// What an object can be doing, `running` or `waiting`. It starts in the first.
    states: Slice(*String) = .{};
    /// What an object can point at: a lock is `held by` a thread, a thread `waits for` a lock.
    links: Slice(*String) = .{};
    /// What an object says in a word that no constant holds: the name of a clip, a step of a quest.
    texts: Slice(*String) = .{};
    /// Fills in the numbers only the system knows, as a socket's queue or an arena's resident bytes, from the `key` the
    /// object was opened with. `close` waits for it, so `key` may be an address in the object. What `key` points to must
    /// be safe to read from any thread until `close` returns. It runs on the thread that looks, without the registry's
    /// lock, and closes nothing. What the system does not tell it marks with `is_known = false`.
    sample: ?fn(key: u64, readings: Slice(*mut Reading)) = .none;
    /// Its own module says at the end of the program what is left of it, so `Registry.leaks_print` does not.
    is_reported_apart: b8 = false;
};

/// An object's place in the registry. The default stands for one that is not listed, and every call takes it.
pub const Object := struct {
    index: u32 = 0;
    /// From 1; 0 only in the default.
    generation: u32 = 0;
};

/// One number of an object as it was when it was read.
pub const Reading := struct {
    value: u64 = 0;
    /// The most `value` has been since the object was opened or `peak_reset`.
    peak: u64 = 0;
    /// 0 where nothing bounds the number.
    capacity: u64 = 0;
    /// False where nothing knows the value, which then says nothing: it is not measured in this build, or the system
    /// does not tell.
    is_known: b8 = true;
};

/// One text of an object as it was when it was read.
pub const Text := struct {
    bytes: u8[TEXT_BYTES_MAX] = .{};
    count: u64 = 0;
    /// False where it changed too often, or a thread stopped in the middle of a change, for it to be read whole.
    is_known: b8 = true;
};

pub const Text.view := fn(words: *Text) -> String {
    return if words.is_known { .{ start = &words.bytes[0], count = words.count } } else { "unknown" };
};

/// One object as it was when it was read.
pub const Resource := struct {
    object: Object;
    kind: *Kind;
    name_bytes: u8[NAME_BYTES_MAX];
    name_count: u64;
    /// Who made it.
    site: meta.Location;
    /// The index of the thread that made it.
    thread: u32;
    /// `context.clock.elapsed()` when it was made.
    opened: time.Duration;
    /// How many objects were opened before it.
    sequence: u64;
    /// One for each of `kind.numbers`.
    readings: Reading[NUMBERS_MAX];
    /// What `open` was given for `kind.sample`.
    key: u64;
    /// An index into `kind.states`.
    state: u64;
    /// One for each of `kind.links`, the default where it points at nothing.
    links: Object[LINKS_MAX];
    /// One for each of `kind.texts`.
    texts: Text[TEXTS_MAX];
    failure_bytes: u8[FAILURE_BYTES_MAX];
    failure_count: u64;
    /// How often something it did failed.
    failures: u64;
};

pub const Resource.name := fn(resource: *Resource) -> String {
    return .{ start = &resource.name_bytes[0], count = resource.name_count };
};

/// Empty where the kind names no states.
pub const Resource.state_name := fn(resource: *Resource) -> String {
    let states := resource.kind.states;
    return if resource.state < states.count { states[resource.state] } else { "" };
};

/// The last failure, empty where there was none.
pub const Resource.failure := fn(resource: *Resource) -> String {
    return .{ start = &resource.failure_bytes[0], count = resource.failure_count };
};

/// `file notes.txt #7 locked from src/main.nl:12:20 on thread 0, open 1.5s: read 4096 bytes, written 0 bytes; failed 2
/// times, last: no space left`. The number after `#` is `sequence`, by which a link names its object.
pub const Resource.format := fn(
    resource: *Resource,
    out: *mut io.Writer,
    options: text.Options,
) -> Result(void, error.Error) {
    _ = options;
    out.write(resource.kind.name)!;
    if resource.name_count > 0 {
        out.write(" ")!;
        out.write(resource.name())!;
    }
    out.write(f" #{resource.sequence}")!;
    if resource.kind.states.count > 0 {
        out.write(" ")!;
        out.write(resource.state_name())!;
    }
    out.write(f" from {resource.site.file}:{resource.site.line}:{resource.site.column}")!;
    out.write(f" on thread {resource.thread}, open {context.clock.elapsed() - resource.opened}")!;
    let numbers := resource.kind.numbers;
    for index in 0 .. numbers.count {
        let reading := &resource.readings[index];
        out.write(if index == 0 { ": " } else { ", " })!;
        if not reading.is_known {
            out.write(f"{numbers[index].name} unknown")!;
            if reading.capacity > 0 {
                out.write(f", capacity {reading.capacity}")!;
            }
            continue;
        }
        out.write(f"{numbers[index].name} {reading.value}")!;
        if reading.capacity > 0 {
            out.write(f" of {reading.capacity}")!;
        }
        out.write(
            switch numbers[index].unit {
                case .count: { "" };
                case .bytes: { " bytes" };
                case .nanoseconds: { " ns" };
            },
        )!;
        if reading.peak > reading.value {
            out.write(f", peak {reading.peak}")!;
        }
    }
    for index in 0 .. resource.kind.texts.count {
        let words := resource.texts[index].view();
        if words.count > 0 {
            out.write(f"; {resource.kind.texts[index]} = {words}")!;
        }
    }
    if resource.failures > 0 {
        out.write(f"; failed {resource.failures} times, last: ")!;
        out.write(resource.failure())!;
    }
};

/// What `std/log`'s metrics have added up to, as it was when it was read.
pub const Metric := struct {
    name: String;
    kind: MetricKind;
    /// How often it was recorded.
    records: u64 = 0;
    /// A count's total.
    total: u64 = 0;
    /// The rest only of a gauge or a histogram. `last` is the value recorded last.
    sum: f64 = 0.0;
    last: f64 = 0.0;
    least: f64 = 0.0;
    most: f64 = 0.0;
    /// How many values lie in each power of two, the first holding all below 2 to the -16 and the last all above.
    buckets: u64[BUCKETS] = .{};
    /// How many values were infinite or no number, which count for nothing above.
    unusable: u64 = 0;
};

pub const MetricKind := enum u8 {
    count;
    gauge;
    histogram;
};

const BUCKETS: u64 = 64;

/// The exponent field of an `f64` that is 2 to the -16.
const BUCKET_FIRST: u64 = 1023 - 16;

const bucket_of := fn(value: f64) -> u64 {
    // A NaN counts as nothing, too.
    if not (value > 0.0) {
        return 0;
    }
    let exponent := convert.bits(value) >> 52;
    return math.min(math.max(exponent, BUCKET_FIRST) - BUCKET_FIRST, BUCKETS - 1);
};

/// A value that `fraction` of the records do not pass, exact to a power of two: `metric.quantile(0.99)`.
pub const Metric.quantile := fn(metric: *Metric, fraction: f64) -> f64
requires fraction >= 0.0 and fraction <= 1.0
{
    let wanted := fraction * convert.round_nearest(f64, metric.records);
    let mut seen: u64 = 0;
    let mut upper: f64 = 1.0 / 32768.0;
    for bucket in 0 .. BUCKETS {
        seen += metric.buckets[bucket];
        if convert.round_nearest(f64, seen) >= wanted {
            return math.max(math.min(upper, metric.most), metric.least);
        }
        upper *= 2.0;
    }
    return metric.most;
};

/// Threads add to a metric in as many places, picked by their index, so that they rarely share a cache line.
const SHARDS: u64 = 16;

/// A metric's place, found by its name's hash. It is taken once and never given back.
@synchronizes
pub const MetricSlot := struct {
    /// The hash, 0 while free.
    hash: atomic.Atomic(u64) = .{};
    /// Whether `name` and `kind` stand.
    is_named: atomic.Atomic(b8) = .{};
    name: String = "";
    kind: MetricKind = .count;
    unusable: atomic.Atomic(u64) = .{};
    /// The bits of the `f64` recorded last. Written only when they differ, so that a gauge that repeats its value
    /// moves no cache line between threads.
    last: atomic.Atomic(u64) = .{};
    shards: Shard[SHARDS] = .{};
};

@align(64)
const Shard := struct {
    records: atomic.Atomic(u64) = .{};
    total: atomic.Atomic(u64) = .{};
    // The bits of an `f64` each.
    sum: atomic.Atomic(u64) = .{};
    least: atomic.Atomic(u64) = .{};
    most: atomic.Atomic(u64) = .{};
    buckets: atomic.Atomic(u32)[BUCKETS] = .{};
};

/// A line the crash report prints, under its name.
pub const Note := struct {
    name_bytes: u8[NAME_BYTES_MAX] = .{};
    name_count: u64 = 0;
    text_bytes: u8[NOTE_BYTES_MAX] = .{};
    text_count: u64 = 0;
};

pub const Note.name := fn(note: *Note) -> String {
    return .{ start = &note.name_bytes[0], count = note.name_count };
};

pub const Note.text := fn(note: *Note) -> String {
    return .{ start = &note.text_bytes[0], count = note.text_count };
};

/// The list itself, one for the whole program: every thread's `context.live` points to it. Moving a number claims the
/// object's slot, two atomic additions around the store, and `set_all` moves many for the same two. Opening, closing
/// and walking take the lock, which nothing keeps across a call out of this module.
@synchronizes
pub const Registry := struct {
    lock: atomic.Atomic(u32) = .{};
    slots: Slice(*mut Slot) = .{};
    /// One for each slot in a build that keeps stacks, otherwise none.
    stacks: Slice(*mut Stacks) = .{};
    /// One more than the index of the first slot closed again, 0 for none.
    free_first: u32 = 0;
    /// Written under the lock, with a release store after the slot it counts is set; a capture reads it without the lock.
    used_count: atomic.Atomic(u32) = .{};
    live_count: u32 = 0;
    opened_count: u64 = 0;
    /// What `opened_count` was when `main` began. What is older belongs to the program as a whole.
    opened_before_main: u64 = 0;
    dropped_count: u64 = 0;
    is_full_told: atomic.Atomic(b8) = .{};
    metrics: Slice(*mut MetricSlot) = .{};
    metrics_dropped_count: atomic.Atomic(u64) = .{};
    double_releases: DoubleRelease[DOUBLE_RELEASES_MAX] = .{};
    double_release_count: u64 = 0;
    notes: Note[NOTES_MAX] = .{};
    notes_count: u64 = 0;
    notes_dropped_count: u64 = 0;
};

/// A registry of its own size, as a simulation or a test has one. The program's stands in `std/context`.
pub const Registry.create := fn(
    memory: *mut arena.Arena,
    objects_max: u64,
    metrics_max: u64 = METRICS_MAX,
) -> Result(Registry, arena.OutOfMemory)
requires objects_max <= OBJECTS_MAX
{
    // A slot is set to its defaults when `slot_take` first hands it out, so that opening a registry does not write the
    // memory of every slot it may ever hold. A stack is written whole before anything reads it.
    return .{
        slots = memory.push_uninitialized(Slot, objects_max)!,
        stacks = memory.push_uninitialized(Stacks, if HAS_STACKS { objects_max } else { 0 })!,
        metrics = memory.push_slice(MetricSlot, metrics_max)!,
    };
};

/// The place of one object. What threads move while the object stands, `claims` to `peaks`, comes first and the rest
/// is written at `open` and by the owner only, and each slot starts on a cache line of its own, so two objects that
/// different threads move share none.
@align(64)
pub const Slot := struct {
    /// The generation in the upper half, and in the lower how many threads are writing here: one word, so that a thread
    /// claims the slot and learns whose it is at once. The generation is odd while an object stands here, so a handle
    /// kept past `close` matches nothing, and a slot somebody still writes to is given to no other object.
    claims: atomic.Atomic(u64) = .{};
    /// How many threads are in the kind's `sample` for what stands here.
    samplers: atomic.Atomic(u32) = .{};
    free_next: u32 = 0;
    state: atomic.Atomic(u64) = .{};
    values: atomic.Atomic(u64)[NUMBERS_MAX] = .{};
    peaks: atomic.Atomic(u64)[NUMBERS_MAX] = .{};
    kind: ?*Kind = .none;
    name_bytes: u8[NAME_BYTES_MAX] = .{};
    name_count: u64 = 0;
    site: meta.Location = error.NOWHERE;
    thread: u32 = 0;
    opened: time.Duration = .{};
    sequence: u64 = 0;
    capacities: atomic.Atomic(u64)[NUMBERS_MAX] = .{};
    key: u64 = 0;
    /// An `Object` in one word, 0 for none.
    links: atomic.Atomic(u64)[LINKS_MAX] = .{};
    texts: TextSlot[TEXTS_MAX] = .{};
    failure_bytes: u8[FAILURE_BYTES_MAX] = .{};
    failure_count: u64 = 0;
    failures: u64 = 0;
    /// Who closed the last object that stood here.
    closed_site: meta.Location = error.NOWHERE;
};

/// One more generation, and one more writer, in `Slot.claims`.
const GENERATION: u64 = 1 << 32;
const WRITER: u64 = 1;

const Slot.generation := fn(slot: *Slot) -> u32 {
    return convert.truncate(u32, slot.claims.load(.acquire) >> 32);
};

const Slot.is_written := fn(slot: *Slot) -> b8 {
    return convert.truncate(u32, slot.claims.load(.acquire)) != 0;
};

const TEXT_WORDS: u64 = TEXT_BYTES_MAX / 8;

/// A text a reader never sees half of. The version is odd while it is written, and a reader that finds it odd or
/// changed reads again.
const TextSlot := struct {
    version: atomic.Atomic(u32) = .{};
    count: atomic.Atomic(u32) = .{};
    words: atomic.Atomic(u64)[TEXT_WORDS] = .{};
};

/// How often a text that changes meanwhile is read again.
const TEXT_READS_MAX: u64 = 64;

const TextSlot.store := fn(slot: *TextSlot, value: String) {
    let version := slot.version.load(.relaxed);
    if version % 2 == 1 or slot.version.compare_exchange(version, version +% 1, .acquire) is .error(_) {
        // Another thread sets it at this moment, and either of the two could have been the last.
        return;
    }
    let mut bytes: u8[TEXT_BYTES_MAX] = .{};
    let count := tail_copy(bytes[..], value);
    // Each store releases, so whoever reads a new word finds the version odd or later.
    slot.count.store(convert.truncate(u32, count), .release);
    for index in 0 .. TEXT_WORDS {
        let mut word: u64 = 0;
        for byte in u64.(0) .. 8 {
            word |= u64.(bytes[index * 8 + byte]) << (8 * byte);
        }
        slot.words[index].store(word, .release);
    }
    slot.version.store(version +% 2, .release);
};

const TextSlot.load := fn(slot: *TextSlot) -> Text {
    for _ in 0 .. TEXT_READS_MAX {
        let version := slot.version.load(.acquire);
        let mut words: Text = .{ count = slot.count.load(.acquire) };
        for index in 0 .. TEXT_WORDS {
            let word := slot.words[index].load(.acquire);
            for byte in u64.(0) .. 8 {
                words.bytes[index * 8 + byte] = convert.truncate(u8, word >> (8 * byte));
            }
        }
        if version % 2 == 0 and slot.version.load(.relaxed) == version {
            return words;
        }
    }
    return .{ is_known = false };
};

/// How often a thread that crashed tries for the lock. Its holder stands still for good, so the list is read and
/// changed as it was left.
const CRASHED_TRIES_MAX: u32 = 1024;

/// How many double releases are kept to read, the last ones.
pub const DOUBLE_RELEASES_MAX: u64 = 32;

/// Whether each object keeps the stacks that made and released it, which a leak and a double release are reported with,
/// R-318.
pub const HAS_STACKS: b8 = switch build.mode {
    case .debug, .dev, .test, .fuzz: { true };
    case .release, .bench, .profile, .coverage: { false };
};

const Stacks := struct {
    made: error.Stack = .{};
    released: error.Stack = .{};
};

const stack_capture := fn() -> error.Stack {
    return if HAS_STACKS { error.Stack.capture() } else { .{} };
};

/// A release of something released before, through a handle that was copied, R-318.
pub const DoubleRelease := struct {
    /// What it was and who released it first, `.none` when another object has taken its place since.
    kind: ?*Kind = .none;
    first: ?meta.Location = .none;
    second: meta.Location = error.NOWHERE;
    /// Both empty in a build without `HAS_STACKS`.
    first_stack: error.Stack = .{};
    second_stack: error.Stack = .{};
    name_bytes: u8[NAME_BYTES_MAX] = .{};
    name_count: u64 = 0;
};

pub const DoubleRelease.name := fn(release: *DoubleRelease) -> String {
    return .{ start = &release.name_bytes[0], count = release.name_count };
};

const Registry.enter := fn(registry: *Registry) {
    let mut tries: u32 = 0;
    while registry.lock.exchange(1, .acquire) != 0 limit none {
        tries += if crash.is_crashing() { 1 } else { 0 };
        if tries > CRASHED_TRIES_MAX {
            return;
        }
        context.threads.yield();
    }
};

const Registry.leave := fn(registry: *Registry) {
    registry.lock.store(0, .release);
};

/// Runs `body` with the lock. Whoever takes it only looks at the program, so no thread of a simulation is switched away
/// with it.
const Registry.locked := fn(registry: *Registry, $body: fn() -> $R) -> R {
    with context.thread.is_looking = true {
        registry.enter();
        defer registry.leave();
        return body();
    }
};

/// Lists an object until `close`. `site` is the place that asked for it: a constructor passes its own caller's. The
/// name stands in crash reports and wherever else the list is shown, so it holds no secret.
pub const Registry.open := fn(
    registry: *Registry,
    kind: *Kind,
    name: String,
    site: meta.Location = meta.caller(),
    key: u64 = 0,
) -> Object
requires kind.numbers.count <= NUMBERS_MAX and kind.links.count <= LINKS_MAX and kind.texts.count <= TEXTS_MAX
{
    let opened := thread.looking(fn() context.clock.elapsed());
    let stack := stack_capture();
    let made := &stack;
    let object := registry.locked(
        fn[registry, kind, name, site, key, opened, made]() registry.open_at(kind, name, site, key, opened, made),
    );
    // Once, and past the lock, since the log opens objects itself. The list says how many it lacks.
    if object == Object.{} and not registry.is_full_told.exchange(true, .relaxed) {
        log.warn(
            "the list of open objects is full, so this one and later ones are not shown",
            .{ kind = kind.name, name, capacity = registry.slots.count },
            site,
        );
    }
    return object;
};

/// The lock is held.
const Registry.open_at := fn(
    registry: *Registry,
    kind: *Kind,
    name: String,
    site: meta.Location,
    key: u64,
    opened: time.Duration,
    made: *error.Stack,
) -> Object {
    let sequence := registry.opened_count;
    registry.opened_count += 1;
    let .some(place) := registry.slot_take() else {
        registry.dropped_count += 1;
        return .{};
    };
    registry.live_count += 1;

    let slot := &mut registry.slots[place];
    slot.kind = .some(kind);
    slot.name_count = tail_copy(slot.name_bytes[..], name);
    slot.site = site;
    slot.thread = context.thread.index;
    slot.opened = opened;
    slot.sequence = sequence;
    // Only what the kind has is ever read, so only that is cleared.
    for number in 0 .. kind.numbers.count {
        slot.values[number].store(0, .relaxed);
        slot.peaks[number].store(0, .relaxed);
        slot.capacities[number].store(0, .relaxed);
    }
    slot.key = key;
    if place < registry.stacks.count {
        registry.stacks[place].made = *made;
    }
    slot.state.store(0, .relaxed);
    for link in 0 .. kind.links.count {
        slot.links[link].store(0, .relaxed);
    }
    for index in 0 .. kind.texts.count {
        slot.texts[index].store("");
    }
    slot.failure_count = 0;
    slot.failures = 0;
    let before := slot.claims.add(GENERATION, .acquire_release);
    return .{ index = place, generation = convert.truncate(u32, before >> 32) +% 1 };
};

/// A slot nothing stands in and nobody writes to any more: one closed before, else a new one. The lock is held.
const Registry.slot_take := fn(registry: *Registry) -> ?u32 {
    let mut before: u32 = 0;
    let mut place := registry.free_first;
    while place != 0 limit iterations OBJECTS_MAX {
        let slot := &registry.slots[place - 1];
        if not slot.is_written() {
            if before == 0 {
                registry.free_first = slot.free_next;
            } else {
                registry.slots[before - 1].free_next = slot.free_next;
            }
            return .some(place - 1);
        }
        before = place;
        place = slot.free_next;
    }
    let used := registry.used_count.load(.relaxed);
    if used < registry.slots.count {
        registry.slots[used] = .{};
        registry.used_count.store(used + 1, .release);
        return .some(used);
    }
    return .none;
};

/// Takes the object off the list and says whether it was open; the default does nothing and is true. One closed before
/// is a double release, which `double_releases` keeps and a `debug` build traps on. What the system knew by the same
/// number may be another's by then, so the caller leaves it alone.
pub const Registry.close := fn(registry: *Registry, object: Object, site: meta.Location = meta.caller()) -> b8 {
    if object == Object.{} {
        return true;
    }
    let is_open := registry.close_at(object, site);
    if build.mode == .debug {
        meta.check(is_open, .memory, "released twice");
    }
    return is_open;
};

const Registry.close_at := fn(registry: *Registry, object: Object, site: meta.Location) -> b8 {
    let stack := stack_capture();
    let released := &stack;
    let is_open := registry.locked(fn[registry, object, site, released]() registry.slot_free(object, site, released));
    // Who samples it may be reading what its key points to, which the caller gives back next.
    let slot := &registry.slots[object.index];
    while is_open and slot.samplers.load(.acquire) != 0 limit none {
        context.threads.yield();
    }
    return is_open;
};

/// The lock is held.
const Registry.slot_free := fn(registry: *Registry, object: Object, site: meta.Location, released: *error.Stack) -> b8 {
    let slot := &mut registry.slots[object.index];
    let generation := slot.generation();
    if generation != object.generation {
        let place := registry.double_release_count % DOUBLE_RELEASES_MAX;
        // The slot still tells of the first release while it is empty.
        registry.double_releases[place] = if generation == object.generation +% 1 {
            .{
                kind = slot.kind,
                first = .some(slot.closed_site),
                second = site,
                first_stack = registry.stacks_of(object).released,
                second_stack = *released,
                name_bytes = slot.name_bytes,
                name_count = slot.name_count,
            }
        } else {
            .{ second = site, second_stack = *released }
        };
        registry.double_release_count += 1;
        return false;
    }
    _ = slot.claims.add(GENERATION, .acquire_release);
    slot.closed_site = site;
    if object.index < registry.stacks.count {
        registry.stacks[object.index].released = *released;
    }
    slot.free_next = registry.free_first;
    registry.free_first = object.index + 1;
    registry.live_count -= 1;
    return true;
};

const Registry.stacks_of := fn(registry: *Registry, object: Object) -> Stacks {
    return if object.index < registry.stacks.count { registry.stacks[object.index] } else { .{} };
};

/// The stack that made an open object, which the report of a leak prints. Empty in a build without `HAS_STACKS`.
pub const Registry.stack_read := fn(registry: *Registry, object: Object) -> error.Stack {
    return registry.locked(
        fn[registry, object]() -> error.Stack {
            return if registry.slot_of(object) is .some { registry.stacks_of(object).made } else { .{} };
        },
    );
};

/// The double release at `index` of `double_release_count`, or `.none` once later ones overwrote it.
pub const Registry.double_release_read := fn(registry: *Registry, index: u64) -> ?DoubleRelease {
    return registry.locked(
        fn[registry, index]() -> ?DoubleRelease {
            let count := registry.double_release_count;
            if index >= count or count - index > DOUBLE_RELEASES_MAX {
                return .none;
            }
            return .some(registry.double_releases[index % DOUBLE_RELEASES_MAX]);
        },
    );
};

const Registry.slot_of := fn(registry: *Registry, object: Object) -> ?*Slot {
    if object == Object.{} {
        return .none;
    }
    let slot := &registry.slots[object.index];
    return if slot.generation() == object.generation { .some(slot) } else { .none };
};

/// The object's slot, which no other object can take until `unclaim`, `.none` once this one is closed. It takes no
/// lock.
const Registry.slot_claim := fn(registry: *Registry, object: Object) -> ?*Slot {
    if object == Object.{} {
        return .none;
    }
    let slot := &registry.slots[object.index];
    let found := slot.claims.add(WRITER, .acquire);
    if convert.truncate(u32, found >> 32) == object.generation {
        return .some(slot);
    }
    slot.unclaim();
    return .none;
};

const Slot.unclaim := fn(slot: *Slot) {
    _ = slot.claims.subtract(WRITER, .release);
};

/// A name the object goes by from now on, as a socket's once its peer is known.
pub const Registry.rename := fn(registry: *Registry, object: Object, name: String) {
    registry.locked(
        fn[registry, object, name]() {
            if registry.slot_of(object) is .some {
                let slot := &mut registry.slots[object.index];
                slot.name_count = tail_copy(slot.name_bytes[..], name);
            }
        },
    );
};

/// What the object does now, an index into its kind's `states`.
pub const Registry.state_set := fn(registry: *Registry, object: Object, state: u64) {
    if let .some(slot) := registry.slot_claim(object) {
        slot.state.store(state, .relaxed);
        slot.unclaim();
    }
};

/// Points `link` of the object at another, or at nothing with `.{}`. A link to an object closed since reads as nothing.
pub const Registry.link_set := fn(registry: *Registry, object: Object, link: u64, other: Object) {
    if let .some(slot) := registry.slot_claim(object) {
        slot.links[link].store((u64.(other.index) << 32) | other.generation, .relaxed);
        slot.unclaim();
    }
};

/// Says `value` in the kind's text at `place`: `context.live.text_set(object, CLIP, clip.name)`. It copies the end of
/// `value` and takes no lock, and nobody reads half of it. Of two threads that set one text at once, one wins.
pub const Registry.text_set := fn(registry: *Registry, object: Object, place: u64, value: String) {
    if let .some(slot) := registry.slot_claim(object) {
        slot.texts[place].store(value);
        slot.unclaim();
    }
};

/// Notes that something the object did failed, which it shows until it closes: `failed(object, "peer reset")`.
pub const Registry.failed := fn(registry: *Registry, object: Object, reason: String) {
    registry.locked(
        fn[registry, object, reason]() {
            if registry.slot_of(object) is .some {
                let slot := &mut registry.slots[object.index];
                slot.failures += 1;
                slot.failure_count = tail_copy(slot.failure_bytes[..], reason);
            }
        },
    );
};

/// Any thread may move a number, and two that move one at once lose nothing with `add` and `subtract`.
pub const Registry.set := fn(registry: *Registry, object: Object, number: u64, value: u64) {
    if let .some(slot) := registry.slot_claim(object) {
        slot.values[number].store(value, .relaxed);
        slot.peak_raise(number, value);
        slot.unclaim();
    }
};

/// Sets the kind's first numbers for the price of one, as an owner does that shows its values once a frame:
/// `let values: u64[3] = .{ bodies, contacts, islands };` and then `context.live.set_all(object, values[..])`.
pub const Registry.set_all := fn(registry: *Registry, object: Object, values: Slice(*u64)) {
    if let .some(slot) := registry.slot_claim(object) {
        for number in 0 .. values.count {
            slot.values[number].store(values[number], .relaxed);
            slot.peak_raise(number, values[number]);
        }
        slot.unclaim();
    }
};

pub const Registry.add := fn(registry: *Registry, object: Object, number: u64, count: u64 = 1) {
    if let .some(slot) := registry.slot_claim(object) {
        let before := slot.values[number].add(count, .relaxed);
        slot.peak_raise(number, before +% count);
        slot.unclaim();
    }
};

pub const Registry.subtract := fn(registry: *Registry, object: Object, number: u64, count: u64 = 1) {
    if let .some(slot) := registry.slot_claim(object) {
        _ = slot.values[number].subtract(count, .relaxed);
        slot.unclaim();
    }
};

/// The most the number can reach, which makes it a ceiling: `use` then says how near it is.
pub const Registry.capacity_set := fn(registry: *Registry, object: Object, number: u64, capacity: u64) {
    if let .some(slot) := registry.slot_claim(object) {
        slot.capacities[number].store(capacity, .relaxed);
        slot.unclaim();
    }
};

/// An entry with the registry it was opened in, since `context.live` may be another one by the time it moves or closes, as
/// inside a simulated world. The registry must outlive the entry: what is made inside such a world is closed there. The
/// default is not listed, and every call takes it.
pub const Listed := struct {
    registry: ?*Registry = .none;
    object: Object = .{};
};

/// Lists an object in `context.live` until `close`.
pub const Listed.open := fn(kind: *Kind, name: String, site: meta.Location = meta.caller(), key: u64 = 0) -> Listed {
    let registry := context.live;
    return .{ registry = .some(registry), object = registry.open(kind, name, site, key) };
};

pub const Listed.close := fn(listed: *Listed, site: meta.Location = meta.caller()) {
    if let .some(registry) := listed.registry {
        registry.close(listed.object, site);
    }
};

/// Whether it was opened, also in a registry that was full.
pub const Listed.is_open := fn(listed: *Listed) -> b8 {
    return listed.registry is .some(_);
};

pub const Listed.read := fn(listed: *Listed) -> ?Resource {
    let .some(registry) := listed.registry else {
        return .none;
    };
    return registry.read(listed.object);
};

pub const Listed.set := fn(listed: *Listed, number: u64, value: u64) {
    if let .some(registry) := listed.registry {
        registry.set(listed.object, number, value);
    }
};

pub const Listed.set_all := fn(listed: *Listed, values: Slice(*u64)) {
    if let .some(registry) := listed.registry {
        registry.set_all(listed.object, values);
    }
};

pub const Listed.add := fn(listed: *Listed, number: u64, count: u64 = 1) {
    if let .some(registry) := listed.registry {
        registry.add(listed.object, number, count);
    }
};

pub const Listed.subtract := fn(listed: *Listed, number: u64, count: u64 = 1) {
    if let .some(registry) := listed.registry {
        registry.subtract(listed.object, number, count);
    }
};

pub const Listed.state_set := fn(listed: *Listed, state: u64) {
    if let .some(registry) := listed.registry {
        registry.state_set(listed.object, state);
    }
};

pub const Listed.text_set := fn(listed: *Listed, place: u64, value: String) {
    if let .some(registry) := listed.registry {
        registry.text_set(listed.object, place, value);
    }
};

pub const Listed.rename := fn(listed: *Listed, name: String) {
    if let .some(registry) := listed.registry {
        registry.rename(listed.object, name);
    }
};

pub const Listed.failed := fn(listed: *Listed, reason: String) {
    if let .some(registry) := listed.registry {
        registry.failed(listed.object, reason);
    }
};

/// Links to nothing where the other one stands in another registry, in which its number means something else.
pub const Listed.link_set := fn(listed: *Listed, link: u64, other: *Listed) {
    let .some(registry) := listed.registry else {
        return;
    };
    let is_beside := if let .some(others) := other.registry { meta.same(registry, others) } else { false };
    registry.link_set(listed.object, link, if is_beside { other.object } else { .{} });
};

pub const Listed.capacity_set := fn(listed: *Listed, number: u64, capacity: u64) {
    if let .some(registry) := listed.registry {
        registry.capacity_set(listed.object, number, capacity);
    }
};

const Slot.peak_raise := fn(slot: *Slot, number: u64, value: u64) {
    let mut peak := slot.peaks[number].load(.relaxed);
    while value > peak limit none {
        switch slot.peaks[number].compare_exchange_weak(peak, value, .relaxed) {
            case .value(_): { return; };
            case .error(actual): { peak = actual; };
        }
    }
};

/// Lowers every peak to what its number holds now, so a run that starts here reports its own.
pub const Registry.peak_reset := fn(registry: *Registry) {
    registry.locked(
        fn[registry]() {
            for index in 0 .. registry.used_count.load(.acquire) {
                let slot := &registry.slots[index];
                for number in 0 .. NUMBERS_MAX {
                    slot.peaks[number].store(slot.values[number].load(.relaxed), .relaxed);
                }
            }
        },
    );
};

/// How much of its capacity a number holds, 0 to 1, by its peak; 0 where nothing bounds it.
pub const Reading.use := fn(reading: *Reading) -> f64 {
    if reading.capacity == 0 {
        return 0.0;
    }
    return convert.round_nearest(f64, reading.peak) / convert.round_nearest(f64, reading.capacity);
};

/// One object, or `.none` once it is closed. `is_captured` as in `WalkOptions`.
pub const Registry.read := fn(registry: *Registry, object: Object, is_captured: b8 = false) -> ?Resource {
    let look := fn[registry, object, is_captured]() -> ?Resource {
        return if registry.slot_of(object) is .some {
            registry.slot_read(object.index, is_captured)
        } else {
            .none
        };
    };
    if is_captured {
        return look();
    }
    // As a whole, see `sampled`.
    with context.thread.is_looking = true {
        return registry.sampled(registry.locked(look));
    }
};

/// Asks the kind for the numbers only the system knows, past the lock, since that may take a while or a lock of its
/// own. `.none` where the object closed meanwhile. The caller looks from before `slot_read` until this returns, as a
/// thread of a simulation that closes the object while it looks itself waits for this without giving a turn.
const Registry.sampled := fn(registry: *Registry, found: ?Resource) -> ?Resource {
    let .some(resource) := found else {
        return .none;
    };
    let .some(sample) := resource.kind.sample else {
        return .some(resource);
    };
    let mut whole := resource;
    let (key, readings) := (whole.key, whole.readings[..whole.kind.numbers.count]);
    sample(key, readings);
    // `slot_read` counted this one in.
    _ = registry.slots[whole.object.index].samplers.subtract(1, .release);
    return if registry.slot_of(whole.object) is .some { .some(whole) } else { .none };
};


/// Under the lock, or in a capture without. Where the kind samples, `close` waits from here to the end of `sampled`.
const Registry.slot_read := fn(registry: *Registry, index: u32, is_captured: b8) -> ?Resource {
    let slot := &registry.slots[index];
    let generation := slot.generation();
    // Even while nothing stands here, and while a thread the capture stopped was still filling it.
    if generation % 2 == 0 {
        return .none;
    }
    let .some(kind) := slot.kind else {
        return .none;
    };
    let mut readings: Reading[NUMBERS_MAX] = .{};
    for number in 0 .. kind.numbers.count {
        let value := slot.values[number].load(.relaxed);
        readings[number] = .{
            value,
            peak = if kind.numbers[number].has_peak { slot.peaks[number].load(.relaxed) } else { value },
            capacity = slot.capacities[number].load(.relaxed),
            is_known = (IS_MEASURING or not kind.numbers[number].measured_only)
                and not (is_captured and kind.numbers[number].is_sampled),
        };
    }
    if kind.sample is .some and not is_captured {
        _ = slot.samplers.add(1, .acquire_release);
    }
    let mut texts: Text[TEXTS_MAX] = .{};
    for place in 0 .. kind.texts.count {
        texts[place] = slot.texts[place].load();
    }
    let mut links: Object[LINKS_MAX] = .{};
    for link in 0 .. kind.links.count {
        let packed := slot.links[link].load(.relaxed);
        let other: Object = .{
            index = convert.truncate(u32, packed >> 32),
            generation = convert.truncate(u32, packed),
        };
        if registry.slot_of(other) is .some {
            links[link] = other;
        }
    }
    return .some(
        .{
            object = .{ index, generation },
            kind,
            name_bytes = slot.name_bytes,
            name_count = slot.name_count,
            site = slot.site,
            thread = slot.thread,
            opened = slot.opened,
            sequence = slot.sequence,
            readings,
            key = slot.key,
            state = slot.state.load(.relaxed),
            links,
            texts,
            failure_bytes = slot.failure_bytes,
            failure_count = slot.failure_count,
            failures = slot.failures,
        },
    );
};

pub const WalkOptions := struct {
    /// Only the objects whose kind has this name.
    kind: ?String = .none;
    /// Only what was opened since `Registry.opened_count` read this, which is what a leak check asks.
    since: u64 = 0;
    /// Only in a crash report's capture, R-208: the other threads are stopped, and one of them may hold the lock.
    is_captured: b8 = false;
};

/// Walks the open objects without allocating. Each is read whole, and one opened or closed meanwhile may be missed.
pub const Registry.walk := fn(registry: *Registry, options: WalkOptions = .{}) -> Walk {
    return .{ registry, options };
};

pub const Walk := struct {
    registry: *Registry;
    options: WalkOptions;
    index: u32 = 0;
};

pub const Walk.Item := Resource;

pub const Walk.next := fn(walk: *mut Walk) -> ?Resource {
    let registry := walk.registry;
    if walk.options.is_captured {
        return walk.slot_next();
    }
    // As a whole, see `sampled`.
    with context.thread.is_looking = true {
        // Each turn moves on by a slot at least, and the last one finds none.
        loop limit iterations OBJECTS_MAX + 1 {
            let found := registry.locked(fn[walk]() walk.slot_next());
            if found is .none {
                return .none;
            }
            if let .some(resource) := registry.sampled(found) {
                return .some(resource);
            }
        }
    }
};

/// The first open object of `options.kind` for which `is_wanted` holds, given the object and the name of its state. It
/// reads no whole `Resource` and takes the lock once for all slots, so a caller that only looks for one object, as a
/// swap does while every thread stands still, pays for no copy. `is_wanted` runs under the lock: it may call neither
/// this module nor anything that takes a lock. `options.is_captured` takes no lock.
pub const Registry.find := fn(
    registry: *Registry,
    options: WalkOptions,
    $is_wanted: fn(object: Object, state_name: String) -> b8,
) -> ?Object {
    if options.is_captured {
        return registry.slot_find(options, is_wanted);
    }
    with context.thread.is_looking = true {
        registry.enter();
        defer registry.leave();
        return registry.slot_find(options, is_wanted);
    }
};

/// The lock is held, or this is a capture.
const Registry.slot_find := fn(
    registry: *Registry,
    options: WalkOptions,
    $is_wanted: fn(object: Object, state_name: String) -> b8,
) -> ?Object {
    for index in 0 .. registry.used_count.load(.acquire) {
        let slot := &registry.slots[index];
        let .some(kind) := slot.kind else {
            continue;
        };
        let generation := slot.generation();
        if generation % 2 == 0 {
            continue;
        }
        if slot.sequence < options.since or options.kind.or(kind.name) != kind.name {
            continue;
        }
        let state := slot.state.load(.relaxed);
        let state_name := if state < kind.states.count { kind.states[state] } else { "" };
        let object: Object = .{ index, generation };
        if is_wanted(object, state_name) {
            return .some(object);
        }
    }
    return .none;
};

/// Under the lock, or in a capture without.
const Walk.slot_next := fn(walk: *mut Walk) -> ?Resource {
    let options := walk.options;
    let registry := walk.registry;
    while walk.index < registry.used_count.load(.acquire) {
        let index := walk.index;
        walk.index += 1;
        let slot := &registry.slots[index];
        let .some(kind) := slot.kind else {
            continue;
        };
        if slot.generation() % 2 == 0 {
            continue;
        }
        if slot.sequence < options.since or options.kind.or(kind.name) != kind.name {
            continue;
        }
        if let .some(resource) := registry.slot_read(index, options.is_captured) {
            return .some(resource);
        }
    }
    return .none;
};

/// Records a metric, which `log.count`, `log.gauge` and `log.histogram` call. It takes no lock: each thread adds in its
/// own shard, and reading adds the shards up.
pub const Registry.metric_record := fn(registry: *Registry, $name: String, $kind: MetricKind, amount: u64, value: f64) {
    const HASH := name_hash(name, kind);
    let .some(slot) := registry.metric_slot(HASH, name, kind) else {
        _ = registry.metrics_dropped_count.add(1, .relaxed);
        return;
    };
    if kind != .count and value - value != 0.0 {
        // One infinity, or one that is no number, would stay in the sum for good.
        _ = slot.unusable.add(1, .relaxed);
        return;
    }
    let shard := &slot.shards[context.thread.index % SHARDS];
    if kind == .count {
        _ = shard.total.add(amount, .relaxed);
    } else {
        let bits := convert.bits(value);
        if slot.last.load(.relaxed) != bits {
            slot.last.store(bits, .relaxed);
        }
        let bucket := &shard.buckets[bucket_of(value)];
        _ = bucket.add(1, .relaxed);
        float_change(&shard.sum, value, .add);
        float_change(&shard.least, value, .lower);
        float_change(&shard.most, value, .raise);
    }
    _ = shard.records.add(1, .release);
};

/// What a count has added up to on all threads.
pub const Registry.metric_total := fn(registry: *Registry, $name: String) -> u64 {
    const HASH := name_hash(name, .count);
    let .some(slot) := registry.metric_slot(HASH, name, .count) else {
        return 0;
    };
    let mut total: u64 = 0;
    for shard in slot.shards {
        total +%= shard.total.load(.relaxed);
    }
    return total;
};

const FloatChange := enum {
    add;
    lower;
    raise;
};

/// A cell of 0 has never been written, so a zero goes in as the negative one, which equals it.
const float_change := fn(cell: *atomic.Atomic(u64), value: f64, change: FloatChange) {
    let mut found := cell.load(.relaxed);
    loop limit none {
        let before := convert.from_bits(f64, found);
        let after := switch change {
            case .add: { before + value };
            case .lower: { if found == 0 { value } else { math.min(before, value) } };
            case .raise: { if found == 0 { value } else { math.max(before, value) } };
        };
        // A minimum or maximum that does not move writes nothing, so the line stays shared with the other readers.
        if change != .add and found != 0 and after == before {
            return;
        }
        let stored := if after == 0.0 { -0.0 } else { after };
        switch cell.compare_exchange_weak(found, convert.bits(stored), .relaxed) {
            case .value(_): { return; };
            case .error(actual): { found = actual; };
        }
    }
};

/// FNV-1a over the name and the kind, never 0.
const name_hash := fn(name: String, kind: MetricKind) -> u64 {
    let mut hash: u64 = 0xCBF29CE484222325;
    for byte in name.bytes() {
        hash = (hash ^ *byte) *% 0x100000001B3;
    }
    hash = (hash ^ meta.enum_value(kind)) *% 0x100000001B3;
    return math.max(hash, 1);
};

const Registry.metric_slot := fn(registry: *Registry, hash: u64, name: String, kind: MetricKind) -> ?*MetricSlot {
    let count := registry.metrics.count;
    for step in 0 .. count {
        let slot := &registry.metrics[(hash % count + step) % count];
        let mut found := slot.hash.load(.acquire);
        if found == 0 {
            switch slot.hash.compare_exchange(0, hash, .acquire_release) {
                case .value(_): {
                    slot.name_set(name, kind);
                    return .some(slot);
                };
                case .error(actual): { found = actual; };
            }
        }
        if found == hash {
            return .some(slot);
        }
    }
    return .none;
};

const MetricSlot.name_set := fn(slot: *MetricSlot, name: String, kind: MetricKind) {
    slot.name = name;
    slot.kind = kind;
    slot.is_named.store(true, .release);
};

/// The metric at `index` of `metrics`, whose order the names alone decide, or `.none` where none stands.
pub const Registry.metric_read := fn(registry: *Registry, index: u64) -> ?Metric {
    let slot := &registry.metrics[index];
    if not slot.is_named.load(.acquire) {
        return .none;
    }
    let mut metric: Metric = .{ name = slot.name, kind = slot.kind, unusable = slot.unusable.load(.relaxed) };
    metric.last = convert.from_bits(f64, slot.last.load(.relaxed));
    for shard in slot.shards {
        let records := shard.records.load(.acquire);
        if records == 0 {
            continue;
        }
        let least := convert.from_bits(f64, shard.least.load(.relaxed));
        let most := convert.from_bits(f64, shard.most.load(.relaxed));
        metric.least = if metric.records == 0 { least } else { math.min(metric.least, least) };
        metric.most = if metric.records == 0 { most } else { math.max(metric.most, most) };
        metric.records += records;
        metric.total +%= shard.total.load(.relaxed);
        metric.sum += convert.from_bits(f64, shard.sum.load(.relaxed));
        for bucket in 0 .. BUCKETS {
            metric.buckets[bucket] += shard.buckets[bucket].load(.relaxed);
        }
    }
    return .some(metric);
};

/// Keeps `words` under `name` for the crash report, in place of what stood there. Empty `words` take
/// it away. `crash.note` calls it.
pub const Registry.note_set := fn(registry: *Registry, name: String, words: String) {
    registry.locked(fn[registry, name, words]() registry.note_keep(name, words));
};

/// The lock is held.
const Registry.note_keep := fn(registry: *Registry, name: String, words: String) {
    let mut place := registry.notes_count;
    let mut is_there := false;
    for index in 0 .. registry.notes_count {
        let kept := &registry.notes[index];
        if kept.text_count > 0 and kept.name() == name {
            place = index;
            is_there = true;
        } else if kept.text_count == 0 and not is_there {
            // One that was taken away leaves its place to the next.
            place = index;
        }
    }
    if words.count == 0 and not is_there {
        return;
    }
    if place == NOTES_MAX {
        registry.notes_dropped_count += 1;
        return;
    }
    let note := &mut registry.notes[place];
    note.name_count = tail_copy(note.name_bytes[..], name);
    note.text_count = tail_copy(note.text_bytes[..], words);
    registry.notes_count = math.max(registry.notes_count, place + 1);
};

/// Prints every open object and every metric to standard error.
pub const Registry.print := fn(registry: *Registry, options: WalkOptions = .{}) {
    // Standard error that cannot be written has nobody left to tell.
    _ = registry.write(io.error_output(), options);
};

/// Prints what was opened since `Registry.opened_count` read `since` and still stands, as at the end of a program that
/// should have closed all of it: files, sockets, processes and what an engine shows of itself. Returns how many.
/// Threads are left to `thread.leaks_report`, and arenas and heaps to `allocation.Ledger.leaks_print`.
pub const Registry.leaks_print := fn(registry: *Registry, since: u64) -> u64 {
    let mut leaks_count: u64 = 0;
    for resource in registry.walk(.{ since }) {
        if resource.kind.is_reported_apart {
            continue;
        }
        leaks_count += 1;
        io.eprintln(f"leak: {resource}, not closed");
        let made := registry.stack_read(resource.object);
        if made.count > 0 {
            made.print();
        }
    }
    return leaks_count;
};

/// The whole list as text, first what is missing from it. With `is_captured` it takes no lock.
pub const Registry.write := fn(
    registry: *Registry,
    out: *mut io.Writer,
    options: WalkOptions = .{},
) -> Result(void, error.Error) {
    let look := fn[registry]() (
        registry.live_count,
        registry.opened_count,
        registry.double_release_count,
        registry.dropped_count,
    );
    let (live_count, opened_count, double_release_count, dropped_count) := if options.is_captured {
        look()
    } else {
        registry.locked(look)
    };
    out.write(f"{live_count} objects open, {opened_count} opened so far\n")!;
    if dropped_count > 0 {
        out.write(f"NOT LISTED: {dropped_count} objects opened while {registry.slots.count} were open\n")!;
    }
    if double_release_count > 0 {
        out.write(f"{double_release_count} double releases\n")!;
    }
    let metrics_dropped_count := registry.metrics_dropped_count.load(.relaxed);
    if metrics_dropped_count > 0 {
        out.write(f"NOT LISTED: {metrics_dropped_count} records of metrics past the first {registry.metrics.count}\n")!;
    }

    for resource in registry.walk(options) {
        out.write(f"{resource}")!;
        for link in 0 .. resource.kind.links.count {
            if let .some(other) := registry.read(resource.links[link], options.is_captured) {
                out.write(f"; {resource.kind.links[link]} {other.kind.name} {other.name()} #{other.sequence}")!;
            }
        }
        out.write("\n")!;
    }

    for index in 0 .. registry.metrics.count {
        if let .some(metric) := registry.metric_read(index) {
            out.write(f"{metric}\n")!;
        }
    }
};

/// `http.latency: last 1.5, 20 records, sum 31.0, from 0.5 to 4.0, half up to 2.0, 99% up to 4.0`
pub const Metric.format := fn(
    metric: *Metric,
    out: *mut io.Writer,
    options: text.Options,
) -> Result(void, error.Error) {
    _ = options;
    out.write(metric.name)!;
    if metric.kind == .count {
        out.write(f": {metric.total} in {metric.records} records")!;
        return;
    }
    out.write(f": last {metric.last}, {metric.records} records, sum {metric.sum}")!;
    out.write(f", from {metric.least} to {metric.most}")!;
    if metric.unusable > 0 {
        out.write(f", and {metric.unusable} were no finite number")!;
    }
    if metric.kind == .histogram {
        out.write(f", half up to {metric.quantile(0.5)}, 99% up to {metric.quantile(0.99)}")!;
    }
};

/// The end of `value` where it does not fit, from the first whole character.
const tail_copy := fn(into: Slice(*mut u8), value: String) -> u64 {
    let bytes := value.bytes();
    let mut start := if bytes.count > into.count { bytes.count - into.count } else { 0 };
    while start > 0 and start < bytes.count and (bytes[start] & 0xC0) == 0x80 limit iterations 4 {
        start += 1;
    }
    for index in start .. bytes.count {
        into[index - start] = bytes[index];
    }
    return bytes.count - start;
};
