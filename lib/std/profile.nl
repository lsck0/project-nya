//! Where a program's time and memory go. The compiler opens a span around every function it does not inline and every
//! `@trace("name")` block, R-134, and the profiler counts for each how often it ran, how long in all and by itself, and
//! what it allocated. Nothing has to be set up in a measuring build; `context.profiler` can be read at any time.
//!
//! ```nya
//! context.profiler.print();
//!
//! const PHYSICS := profile.feature("physics", "physics");
//! with context.tracing.feature = PHYSICS {
//!     world_step();
//! }
//! profile.frame_end();
//! ```
//!
//! A build that does not measure, `release` among them, has no spans around functions. A `@trace` block still keeps its
//! name on the stack of open spans, which a crash report prints, and is timed only while a capture of `std/trace` runs.
scope profile;

const allocation := scope "std/allocation";
const arena := scope "std/arena";
const atomic := scope "std/atomic";
const build := scope "std/build";
const convert := scope "std/convert";
const error := scope "std/error";
const file := scope "std/file";
const io := scope "std/io";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const storage := scope "std/memory";
const text := scope "std/text";
const thread := scope "std/thread";
const time := scope "std/time";
const trace := scope "std/trace";

/// How many threads are told apart. Any more work as ever and are counted in `threads_dropped_count`.
pub const THREADS_MAX: u64 = 256;

/// How many places the program's own profiler counts. The rest share one row, `untracked`.
pub const SITES_MAX: u64 = 4096;

pub const FEATURES_MAX: u64 = 48;

/// How deep open spans are told apart; a deeper one is charged to the last that is.
pub const DEPTH_MAX: u64 = 1024;

/// How many spans that opened or closed last each thread keeps for a crash report.
pub const RECENT_MAX: u64 = 4096;

/// How many frames the averages of a frame go over.
pub const FRAMES_MAX: u64 = 64;

const NAME_BYTES_MAX: u64 = 48;

/// One place that opens spans. The compiler makes a constant of each and numbers them from 0.
pub const Site := struct {
    index: u32;
    name: String;
    location: meta.Location;
    /// It stands in a function that may neither wait nor allocate, so its thread takes no track here: without the one
    /// `track_adopt` gave it, the span is dropped and counted.
    is_real_time: b8 = false;
};

/// What the profiler's ticks count.
pub const Source := enum u8 {
    /// The processor's own counter, a few nanoseconds to read.
    processor;
    /// `context.clock`, so that a simulation measures its own time and a seed gives the same numbers.
    clock;
};

pub const Options := struct {
    source: Source = .clock;
    sites_max: u64 = SITES_MAX;
};

/// The numbers of one place on one thread. Only that thread writes them, so a store is enough.
@align(64)
const Row := struct {
    site: atomic.Atomic(?*Site) = .{};
    calls: atomic.Atomic(u64) = .{};
    total: atomic.Atomic(u64) = .{};
    own: atomic.Atomic(u64) = .{};
    own_most: atomic.Atomic(u64) = .{};
    allocated: atomic.Atomic(u64) = .{};
    allocated_own: atomic.Atomic(u64) = .{};
    /// The site the last call came from, one more than its index, 0 for none.
    parent: u32 = 0;
    /// How many calls are open, so that a recursive one is not counted twice in `total`.
    open_count: u32 = 0;
};

const Frame := struct {
    site: ?*Site = .none;
    feature: u32 = 0;
    is_timed: b8 = false;
    started: u64 = 0;
    /// The ticks and bytes of the spans inside it.
    nested: u64 = 0;
    allocated: u64 = 0;
    allocated_nested: u64 = 0;
};

/// What one thread did.
@synchronizes
const Track := struct {
    is_used: atomic.Atomic(b8) = .{};
    /// True from the first thread on.
    was_used: atomic.Atomic(b8) = .{};
    name_bytes: u8[NAME_BYTES_MAX] = .{};
    name_count: u64 = 0;
    thread: u32 = 0;
    memory: ?arena.Arena = .none;
    /// The features first, then the sites, then the one they share that have no row.
    rows: Slice(*mut Row) = .{};
    frames: Slice(*mut Frame) = .{};
    depth: atomic.Atomic(u64) = .{};
    recent: Slice(*mut trace.Event) = .{};
    recent_count: atomic.Atomic(u64) = .{};
    /// 1 while the thread puts an event into the running capture, which `trace.capture_stop` waits for. Only that
    /// thread writes it, so the capture's own counter is not shared by every thread.
    appending: atomic.Atomic(u32) = .{};
    /// One more than the highest row this thread has used, so that a reader of all rows stops there.
    rows_used: atomic.Atomic(u64) = .{};
};

const Feature := struct {
    name: Name = .{};
    /// Arenas whose name starts so are the feature's memory.
    arena_prefix: Name = .{};
};

const Name := struct {
    bytes: u8[NAME_BYTES_MAX] = .{};
    count: u64 = 0;
};

const Name.of := fn(words: String) -> Name {
    let kept := text.truncate(words, NAME_BYTES_MAX).bytes();
    let mut name: Name = .{ count = kept.count };
    for index in 0 .. kept.count {
        name.bytes[index] = kept[index];
    }
    return name;
};

const Name.view := fn(name: *Name) -> String {
    return .{ start = &name.bytes[0], count = name.count };
};

/// The last frames of every row, summed over the threads.
const History := struct {
    memory: arena.Arena;
    rows_count: u64;
    /// `FRAMES_MAX` frames, the rows of one frame together: row `index` in frame `at` is `own[at * rows_count + index]`.
    own: Slice(*mut u64);
    calls: Slice(*mut u64);
    /// What the rows stood at when the last frame ended.
    own_before: Slice(*mut u64);
    calls_before: Slice(*mut u64);
    /// What the rows stand at now, summed over the threads while a frame ends.
    own_now: Slice(*mut u64);
    calls_now: Slice(*mut u64);
    frames_count: u64 = 0;
};

const THREADS: u64 = 0;
const SITES: u64 = 1;
const UNTRACKED: u64 = 2;
const SPANS_DROPPED: u64 = 3;

const PROFILER: live.Kind = .{
    name = "profiler",
    numbers = .{
        .{ name = "threads" },
        .{ name = "sites" },
        .{ name = "threads dropped" },
        .{ name = "spans dropped" },
    },
};

/// Counts spans. A program has one from the start, and a test gets its own.
@synchronizes
pub const Profiler := struct {
    source: Source;
    sites_max: u64;
    tracks: Slice(*mut Track);
    /// Each site that ran on any thread, at its index, so that its name is one load away. Written with a release store
    /// by the thread that first ran it, and the same site is always the one in a place.
    sites: Slice(*mut atomic.Atomic(?*Site));
    threads_dropped_count: atomic.Atomic(u64) = .{};
    /// Of threads that may not take a track, and those deeper than `DEPTH_MAX`.
    spans_dropped_count: atomic.Atomic(u64) = .{};
    /// One more than the highest index of a site that ran.
    sites_count: atomic.Atomic(u64) = .{};
    lock: thread.SpinLock = .{};
    features: Feature[FEATURES_MAX] = .{};
    features_count: atomic.Atomic(u64) = .{ value = 1 };
    history: ?History = .none;
    capture: trace.Capture = .{};
    /// When it began, by both counters, by which ticks become nanoseconds.
    ticks_start: u64 = 0;
    elapsed_start: time.Duration = .{};
    object: live.Object = .{};
};

/// The thread's place in the profiler, in `context.profiling`.
#context.Field.{ name = "profiling" }
pub const Thread := struct {
    owner: ?*Profiler = .none;
    track: ?*mut Track = .none;
    track_index: u32 = 0;
    /// The track was handed to it, or `.none` was, and it takes none by itself.
    is_adopted: b8 = false;
    /// How many of the open spans were dropped, which are the innermost.
    dropped_open_count: u32 = 0;
    /// Set while the profiler works, since what it calls opens spans, too.
    is_inside: b8 = false;
};

/// A thread takes about 400 KiB of its own at its first span.
@trace(false)
pub const Profiler.create := fn(
    memory: *mut arena.Arena,
    options: Options = .{},
    site: meta.Location = meta.caller(),
) -> Result(Profiler, arena.OutOfMemory)
requires options.sites_max > 0
{
    let mut profiler: Profiler = .{
        source = options.source,
        sites_max = options.sites_max,
        tracks = memory.push_slice(Track, THREADS_MAX)!,
        sites = memory.push_slice(atomic.Atomic(?*Site), options.sites_max + 1)!,
        elapsed_start = context.clock.elapsed(),
        object = context.live.open(&PROFILER, "profiler", site),
    };
    context.live.capacity_set(profiler.object, THREADS, THREADS_MAX);
    context.live.capacity_set(profiler.object, SITES, options.sites_max);
    profiler.features[0].name = Name.of("other");
    profiler.ticks_start = profiler.now();
    return profiler;
};

/// Gives back what the threads took. None may have a span open in it.
#resource.Release
@trace(false)
pub const Profiler.destroy := fn(profiler: *mut Profiler, site: meta.Location = meta.caller()) {
    if not context.live.close(profiler.object, site) {
        return;
    }
    for track in &mut profiler.tracks {
        if let .some(memory) := &mut track.memory {
            memory.destroy();
        }
        track.memory = .none;
    }
    if let .some(history) := &mut profiler.history {
        history.memory.destroy();
    }
    profiler.history = .none;
    context.profiling = .{};
};

/// Counts anew, as a profiler just made does: every row, open span and recent span of every thread, the sites and the
/// frames. The threads keep their tracks and the memory of them, and the features keep their names, so that a test that
/// runs many cases, each from nothing, does not take a thread's 400 KiB again for each.
@trace(false)
pub const Profiler.reset := fn(profiler: *mut Profiler) {
    profiler.lock.acquire();
    defer profiler.lock.release();
    for track in &mut profiler.tracks {
        if track.rows.count == 0 {
            continue;
        }
        storage.fill(track.rows[..math.max(FEATURES_MAX, track.rows_used.load(.relaxed))], .{});
        track.depth.store(0, .relaxed);
        track.recent_count.store(0, .relaxed);
        track.rows_used.store(0, .relaxed);
    }
    for site in 0 .. profiler.sites_count.load(.relaxed) {
        profiler.sites[site].store(.none, .relaxed);
    }
    profiler.sites_count.store(0, .relaxed);
    profiler.threads_dropped_count.store(0, .relaxed);
    profiler.spans_dropped_count.store(0, .relaxed);
    if let .some(history) := &mut profiler.history {
        history.memory.destroy();
    }
    profiler.history = .none;
    profiler.ticks_start = profiler.now();
    profiler.elapsed_start = context.clock.elapsed();
    context.live.set(profiler.object, SITES, 0);
    context.live.set(profiler.object, UNTRACKED, 0);
    context.live.set(profiler.object, SPANS_DROPPED, 0);
};

/// The ticks now. They mean something only against each other, and become time through `scale`.
@trace(false)
pub const Profiler.now := fn(profiler: *Profiler) -> u64 {
    if profiler.source == .processor {
        switch build.target.arch {
            case .x86_64: {
                let (low, high) := asm(.x86_64)[out low: u32 = eax, out high: u32 = edx] { "rdtsc" };
                let high_wide: u64 = high;
                return (high_wide << 32) | low;
            };
            case .aarch64: { return asm(.aarch64)[out ticks: u64 = x0] { "mrs x0, cntvct_el0" }; };
            case _: {};
        }
    }
    return convert.exact(u64, context.clock.elapsed().nanoseconds());
};

/// How ticks become nanoseconds.
pub const Scale := struct {
    ticks_start: u64;
    elapsed_start: u64;
    nanoseconds_per_tick: f64;
};

/// Measured against the clock over all the time the profiler has run, so it gets better the longer that is.
@trace(false)
pub const Profiler.scale := fn(profiler: *Profiler) -> Scale {
    let ticks := profiler.now() -% profiler.ticks_start;
    let elapsed := (context.clock.elapsed() - profiler.elapsed_start).nanoseconds();
    let is_measured := profiler.source == .processor and ticks > 0 and elapsed > 0;
    return .{
        ticks_start = profiler.ticks_start,
        elapsed_start = convert.exact(u64, profiler.elapsed_start.nanoseconds()),
        nanoseconds_per_tick = if is_measured {
            convert.round_nearest(f64, elapsed) / convert.round_nearest(f64, ticks)
        } else {
            1.0
        },
    };
};

/// The length of a span.
pub const Scale.length := fn(scale: *Scale, ticks: u64) -> u64 {
    return convert.saturate(u64, convert.round_nearest(f64, ticks) * scale.nanoseconds_per_tick);
};

/// A moment, on the scale of `context.clock.elapsed()`.
pub const Scale.nanoseconds := fn(scale: *Scale, ticks: u64) -> u64 {
    return scale.elapsed_start + scale.length(math.subtract_saturate(ticks, scale.ticks_start));
};

// What the compiler calls.

/// Opens a span. The compiler puts the call at the start of what it wraps.
@trace(false)
pub const Profiler.begin := fn(profiler: *mut Profiler, site: *Site) {
    let local := &mut context.profiling;
    if local.is_inside {
        return;
    }
    local.is_inside = true;
    defer local.is_inside = false;
    // By hand, since `thread.looking` is a call that would open a span.
    let was_looking := context.thread.is_looking;
    context.thread.is_looking = true;
    defer context.thread.is_looking = was_looking;
    if site.is_real_time and not local.is_adopted {
        local.dropped_open_count += 1;
        profiler.span_drop();
        return;
    }
    let .some(track) := profiler.track_of(local) else {
        if local.is_adopted {
            profiler.span_drop();
        }
        return;
    };
    let depth := track.depth.load(.relaxed);
    if depth < DEPTH_MAX {
        let is_timed := live.IS_MEASURING or trace.is_capturing();
        let frame := &mut track.frames[depth];
        *frame = .{ site = .some(site), feature = context.tracing.feature, is_timed };
        if is_timed {
            let index := profiler.row_index(site.index);
            let row := &mut track.rows[index];
            if row.site.load(.relaxed) is .none {
                row.site.store(.some(site), .release);
                profiler.sites[profiler.site_place(site.index)].store(.some(site), .release);
                track.rows_used.store(math.max(track.rows_used.load(.relaxed), index + 1), .release);
                profiler.sites_grow(site.index);
            }
            row.open_count += 1;
            row.parent = if depth == 0 { 0 } else { parent_of(&track.frames[depth - 1]) };
            frame.allocated = allocated_read();
            // Last, so that the span does not contain its own bookkeeping.
            frame.started = profiler.now();
            let event: trace.Event = .{
                ticks = frame.started,
                arguments = .{ frame.feature, 0 },
                name = site.index,
                kind = .span_begin,
                thread = convert.exact(u8, local.track_index),
            };
            track.recent_add(event);
            profiler.capture.add(event, "", .some(&track.appending));
        }
    } else {
        profiler.span_drop();
    }
    // Last, so that a crash in the middle of it finds only whole frames.
    track.depth.store(depth + 1, .release);
};

/// Closes the span opened last. The compiler puts the call where what it wraps is left, by a return or its end.
@trace(false)
pub const Profiler.end := fn(profiler: *mut Profiler) {
    let local := &mut context.profiling;
    if local.is_inside {
        return;
    }
    if local.dropped_open_count > 0 {
        local.dropped_open_count -= 1;
        return;
    }
    let was_looking := context.thread.is_looking;
    context.thread.is_looking = true;
    defer context.thread.is_looking = was_looking;
    // First what the clock may open spans of, then the time itself.
    local.is_inside = true;
    let stopped: ?u64 = if live.IS_MEASURING or trace.is_capturing() { .some(profiler.now()) } else { .none };
    defer local.is_inside = false;
    let .some(track) := profiler.track_of(local) else {
        return;
    };
    let open := track.depth.load(.relaxed);
    if open == 0 {
        // It was opened before this profiler had the thread.
        return;
    }
    track.depth.store(open - 1, .release);
    if open > DEPTH_MAX {
        return;
    }
    let frame := &track.frames[open - 1];
    let .some(site) := frame.site else {
        return;
    };
    if not frame.is_timed {
        return;
    }
    let row := &mut track.rows[profiler.row_index(site.index)];
    row.open_count = math.subtract_saturate(row.open_count, 1);
    let .some(ended) := stopped else {
        // The capture stopped inside the span, whose length nobody knows.
        return;
    };

    let elapsed := math.subtract_saturate(ended, frame.started);
    let own := math.subtract_saturate(elapsed, frame.nested);
    let allocated := allocated_read() - frame.allocated;
    let allocated_own := math.subtract_saturate(allocated, frame.allocated_nested);
    raise(&row.calls, 1);
    raise(&row.own, own);
    raise(&row.allocated_own, allocated_own);
    if row.open_count == 0 {
        raise(&row.total, elapsed);
        raise(&row.allocated, allocated);
    }
    if own > row.own_most.load(.relaxed) {
        row.own_most.store(own, .relaxed);
    }

    let charged := &mut track.rows[frame.feature];
    raise(&charged.calls, 1);
    raise(&charged.own, own);
    raise(&charged.allocated_own, allocated_own);

    if open > 1 {
        let outer := &mut track.frames[open - 2];
        outer.nested += elapsed;
        outer.allocated_nested += allocated;
    }
    let event: trace.Event = .{
        ticks = ended,
        arguments = .{ allocated, 0 },
        name = site.index,
        kind = .span_end,
        thread = convert.exact(u8, local.track_index),
    };
    track.recent_add(event);
    profiler.capture.add(event, "", .some(&track.appending));
};

const raise := fn(cell: *atomic.Atomic(u64), amount: u64) {
    cell.store(cell.load(.relaxed) +% amount, .relaxed);
};

const parent_of := fn(frame: *Frame) -> u32 {
    return switch frame.site {
        case .some(site): { site.index + 1 };
        case .none: { 0 };
    };
};

const Track.recent_add := fn(track: *mut Track, event: trace.Event) {
    let made := track.recent_count.load(.relaxed);
    track.recent[made % RECENT_MAX] = event;
    track.recent_count.store(made + 1, .release);
};

const allocated_read := fn() -> u64 {
    if allocation.IS_TRACKED {
        return bytes_of(&context.allocated);
    }
    return 0;
};

/// Generic, so that a build without the count never checks that it has none.
const bytes_of := fn(local: *$L) -> u64 {
    return local.bytes;
};

const Profiler.row_index := fn(profiler: *Profiler, site: u32) -> u64 {
    return FEATURES_MAX + profiler.site_place(site);
};

/// The place of a site in `sites`, and the row of it after the features. Sites past `sites_max` share the last.
const Profiler.site_place := fn(profiler: *Profiler, site: u32) -> u64 {
    return math.min(u64.(site), profiler.sites_max);
};

/// Whether a thread is putting an event into the running capture, which `trace.capture_stop` waits to end.
pub const Profiler.is_appending := fn(profiler: *Profiler) -> b8 {
    for track in profiler.tracks {
        if track.appending.load(.sequential) != 0 {
            return true;
        }
    }
    return false;
};

const Profiler.sites_grow := fn(profiler: *Profiler, site: u32) {
    let wanted := math.min(u64.(site), profiler.sites_max) + 1;
    let mut known := profiler.sites_count.load(.relaxed);
    while known < wanted limit none {
        switch profiler.sites_count.compare_exchange_weak(known, wanted, .relaxed) {
            case .value(_): {
                context.live.set(profiler.object, SITES, wanted);
                return;
            };
            case .error(seen): { known = seen; };
        }
    }
};

const Profiler.span_drop := fn(profiler: *Profiler) {
    _ = profiler.spans_dropped_count.add(1, .relaxed);
    context.live.add(profiler.object, SPANS_DROPPED);
};

/// A place for the calling thread, or a reserved one for a thread that is still to adopt it.
const Profiler.place_take := fn(profiler: *mut Profiler, is_reserved: b8) -> ?u64 {
    let mut place: ?u64 = .none;
    profiler.lock.acquire();
    // The one it had before, then one nobody had, then one whose thread has ended, whose numbers go on.
    unroll for wish in 0 .. 3 {
        for index in 0 .. profiler.tracks.count {
            let track := &profiler.tracks[index];
            let is_used := track.is_used.load(.relaxed);
            let is_fitting := switch wish {
                case 0: { not is_reserved and is_used and track.thread == context.thread.index };
                case 1: { not track.was_used.load(.relaxed) };
                case _: { not is_used };
            };
            if place is .none and is_fitting {
                place = .some(index);
            }
        }
    }
    if let .some(index) := place {
        profiler.tracks[index].is_used.store(true, .relaxed);
        profiler.tracks[index].thread = if is_reserved { NO_THREAD } else { context.thread.index };
    }
    profiler.lock.release();
    return place;
};

/// No thread has this index.
const NO_THREAD: u32 = 0xFFFFFFFF;

/// Names the track and gives it its room, unless its last thread left it some.
const Profiler.track_ready := fn(profiler: *mut Profiler, track: *mut Track, name: String) -> b8 {
    if track.rows.count == 0 and track.prepare(profiler.sites_max) is .error {
        track.is_used.store(false, .relaxed);
        return false;
    }
    let kept := text.truncate(name, NAME_BYTES_MAX).bytes();
    for at in 0 .. kept.count {
        track.name_bytes[at] = kept[at];
    }
    track.name_count = kept.count;
    if not track.was_used.exchange(true, .release) {
        context.live.add(profiler.object, THREADS);
    }
    return true;
};

/// The calling thread's track, taken at its first span and again after a `with` changed the profiler.
const Profiler.track_of := fn(profiler: *mut Profiler, local: *mut Thread) -> ?*mut Track {
    let is_owner := if let .some(owner) := local.owner {
        meta.address(owner) == meta.address(profiler)
    } else {
        false
    };
    if is_owner {
        return local.track;
    }
    if local.is_adopted {
        return .none;
    }
    local.owner = .some(profiler);
    local.track = .none;
    if let .some(index) := profiler.place_take(false) {
        let track := &mut profiler.tracks[index];
        if profiler.track_ready(track, context.thread.name) {
            local.track = .some(track);
            local.track_index = convert.exact(u32, index);
            return .some(track);
        }
    }
    context.live.set(profiler.object, UNTRACKED, profiler.threads_dropped_count.add(1, .relaxed) + 1);
    return .none;
};

/// A track made beforehand for a thread that may neither wait nor allocate, as the one that fills an audio device:
///
/// ```nya
/// let mut track := profile.ReservedTrack.create("audio")!;
/// defer track.destroy();
/// // First in the callback, each time:
/// profile.track_adopt(.some(&track));
/// ```
pub const ReservedTrack := struct {
    profiler: *mut Profiler;
    index: u32;
};

pub const TrackError := union {
    /// The profiler tells `THREADS_MAX` threads apart already.
    too_many_threads;
    out_of_memory;
};

/// Takes the lock and all memory the track will ever have, so any thread but the one it is for makes it. The profiler
/// keeps the memory, and another thread gets it after `destroy`.
@trace(false)
pub const ReservedTrack.create := fn(name: String) -> Result(ReservedTrack, TrackError) {
    let profiler := context.profiler;
    return thread.looking(
        fn[profiler, name]() -> Result(ReservedTrack, TrackError) {
            let .some(index) := profiler.place_take(true) else {
                return .error(.too_many_threads);
            };
            if not profiler.track_ready(&mut profiler.tracks[index], name) {
                return .error(.out_of_memory);
            }
            return .{ profiler, index = convert.exact(u32, index) };
        },
    );
};

/// The calling thread's spans go into this track from now on, or with `.none` nowhere, and are counted as dropped. It
/// stores a few words, so a callback may call it each time. One thread has a track at a time.
@trace(false)
pub const track_adopt := fn(reserved: ?*ReservedTrack) {
    let local := &mut context.profiling;
    let .some(track) := reserved else {
        *local = .{ is_adopted = true };
        return;
    };
    *local = .{
        owner = .some(track.profiler),
        track = .some(&mut track.profiler.tracks[track.index]),
        track_index = track.index,
        is_adopted = true,
    };
};

/// Gives the place back. The thread that adopted it has ended, or never runs again.
@trace(false)
pub const ReservedTrack.destroy := fn(reserved: *mut ReservedTrack) {
    let track := &reserved.profiler.tracks[reserved.index];
    track.depth.store(0, .relaxed);
    track.is_used.store(false, .release);
};

const Track.prepare := fn(track: *mut Track, sites_max: u64) -> Result(void, arena.OutOfMemory) {
    let rows_count := FEATURES_MAX + sites_max + 1;
    let capacity_bytes := rows_count * meta.size_of(Row)
        + DEPTH_MAX * meta.size_of(Frame)
        + RECENT_MAX * meta.size_of(trace.Event)
        + 4096;
    let mut memory := arena.Arena.create_unlisted(.{ name = "profiler thread", capacity_bytes })!;
    let is_made := track.fill(&mut memory, rows_count);
    if is_made is .error {
        memory.destroy();
        return is_made;
    }
    track.memory = .some(memory);
};

const Track.fill := fn(
    track: *mut Track,
    memory: *mut arena.Arena,
    rows_count: u64,
) -> Result(void, arena.OutOfMemory) {
    track.rows = memory.push_slice(Row, rows_count)!;
    track.frames = memory.push_slice(Frame, DEPTH_MAX)!;
    track.recent = memory.push_slice(trace.Event, RECENT_MAX)!;
};

/// Lets another thread have the calling one's place, which opens no span any more, as nobody would give a second place
/// back. `std/thread` calls it as a thread ends.
@trace(false)
pub const thread_end := fn() {
    let local := &mut context.profiling;
    // One that was handed over goes back by its own `destroy`.
    if let .some(track) := local.track and not local.is_adopted {
        track.depth.store(0, .relaxed);
        track.is_used.store(false, .release);
    }
    *local = .{ is_inside = true };
};

/// The calling thread's place in `tracks`, which is what events carry, `.none` for a thread without one.
@trace(false)
pub const Profiler.track_index := fn(profiler: *mut Profiler) -> ?u8 {
    let local := &mut context.profiling;
    let was_inside := local.is_inside;
    local.is_inside = true;
    defer local.is_inside = was_inside;
    return if profiler.track_of(local) is .some { .some(convert.exact(u8, local.track_index)) } else { .none };
};

/// The name of the last thread that had the track, `.none` where none ever did.
pub const Profiler.track_name := fn(profiler: *Profiler, index: u64) -> ?String {
    let track := &profiler.tracks[index];
    if not track.was_used.load(.acquire) {
        return .none;
    }
    return .some(.{ start = &track.name_bytes[0], count = track.name_count });
};

// Reading.

/// What one place, or one feature, did on all threads together. In a feature the times are those of its spans by
/// themselves, so `total_ns` is `own_ns`.
pub const Span := struct {
    name: String = "";
    site: meta.Location = error.NOWHERE;
    calls: u64 = 0;
    /// Without the spans inside it.
    own_ns: u64 = 0;
    /// The longest a single call took by itself.
    own_most_ns: u64 = 0;
    total_ns: u64 = 0;
    /// In calls of itself and those inside it; both 0 in a build that does not count allocations.
    allocated_bytes: u64 = 0;
    allocated_own_bytes: u64 = 0;
    /// Where its last call came from, "" where from no span.
    parent: String = "";
    /// Of itself in one frame, by `frame_end`: the last one, and the mean and the most of the last `FRAMES_MAX`.
    frame_last_ns: u64 = 0;
    frame_mean_ns: u64 = 0;
    frame_most_ns: u64 = 0;
    frame_calls: f64 = 0.0;
};

/// `  12.4%  own 1.2ms  total 3.4ms ...` is `print`'s; a span alone is `name: calls 12, own 1.2ms, total 3.4ms`.
pub const Span.format := fn(span: *Span, out: *mut io.Writer, options: text.Options) -> Result(void, error.Error) {
    _ = options;
    let (own, most) := (length(span.own_ns), length(span.own_most_ns));
    out.write(f"{span.name}: calls {span.calls}, own {own}, most {most}, total {length(span.total_ns)}")!;
    if allocation.IS_TRACKED {
        out.write(f", allocated {span.allocated_own_bytes} of {span.allocated_bytes} bytes")!;
    }
    if span.frame_mean_ns > 0 {
        let (mean, frame_most) := (length(span.frame_mean_ns), length(span.frame_most_ns));
        out.write(f", a frame {mean}, at most {frame_most}, in {span.frame_calls:.1} calls")!;
    }
    if span.parent.count > 0 {
        out.write(f", from {span.parent}")!;
    }
};

const length := fn(nanoseconds: u64) -> time.Duration {
    return time.nanoseconds(convert.saturate(s64, nanoseconds));
};

pub const Spans := struct {
    profiler: *Profiler;
    scale: Scale;
    next_row: u64;
    end_row: u64;
};

pub const Spans.Item := Span;

pub const Spans.next := fn(spans: *mut Spans) -> ?Span {
    while spans.next_row < spans.end_row limit none {
        spans.next_row += 1;
        if let .some(span) := spans.profiler.span_read(spans.next_row - 1, &spans.scale) {
            return .some(span);
        }
    }
    return .none;
};

/// Every span that ran so far, in the order of their sites. What other threads do meanwhile may or may not be in it.
pub const Profiler.spans := fn(profiler: *Profiler) -> Spans {
    let sites := profiler.sites_count.load(.acquire);
    return .{ profiler, scale = profiler.scale(), next_row = FEATURES_MAX, end_row = FEATURES_MAX + sites };
};

/// Every feature that did something.
pub const Profiler.features_read := fn(profiler: *Profiler) -> Spans {
    let end_row := profiler.features_count.load(.acquire);
    return .{ profiler, scale = profiler.scale(), next_row = 0, end_row };
};

const Profiler.span_read := fn(profiler: *Profiler, index: u64, scale: *Scale) -> ?Span {
    let mut span: Span = .{};
    let is_feature := index < FEATURES_MAX;
    let mut parent: u32 = 0;
    for track in profiler.tracks {
        if not track.was_used.load(.acquire) or track.rows.count == 0 {
            continue;
        }
        let row := &track.rows[index];
        if let .some(site) := row.site.load(.acquire) {
            span.name = site.name;
            span.site = site.location;
        }
        let calls := row.calls.load(.relaxed);
        if calls > 0 {
            parent = row.parent;
        }
        span.calls += calls;
        span.own_ns += row.own.load(.relaxed);
        span.total_ns += row.total.load(.relaxed);
        span.own_most_ns = math.max(span.own_most_ns, row.own_most.load(.relaxed));
        span.allocated_bytes += row.allocated.load(.relaxed);
        span.allocated_own_bytes += row.allocated_own.load(.relaxed);
    }
    if span.calls == 0 {
        return .none;
    }
    span.own_ns = scale.length(span.own_ns);
    span.own_most_ns = scale.length(span.own_most_ns);
    span.total_ns = if is_feature { span.own_ns } else { scale.length(span.total_ns) };
    if is_feature {
        span.name = profiler.features[index].name.view();
        span.allocated_bytes = span.allocated_own_bytes;
    } else if index == FEATURES_MAX + profiler.sites_max {
        span.name = "untracked";
        span.site = error.NOWHERE;
    }
    if parent > 0 {
        span.parent = profiler.name_of_site(parent - 1);
    }
    profiler.frames_read(index, scale, &mut span);
    return .some(span);
};

const Profiler.frames_read := fn(profiler: *Profiler, index: u64, scale: *Scale, span: *mut Span) {
    let .some(history) := &profiler.history else {
        return;
    };
    let kept := math.min(history.frames_count, FRAMES_MAX);
    if kept == 0 {
        return;
    }
    let mut sum: u64 = 0;
    let mut most: u64 = 0;
    let mut calls: u64 = 0;
    for at in 0 .. kept {
        let own := history.own[at * history.rows_count + index];
        sum += own;
        most = math.max(most, own);
        calls += history.calls[at * history.rows_count + index];
    }
    let last := (history.frames_count - 1) % FRAMES_MAX;
    span.frame_last_ns = scale.length(history.own[last * history.rows_count + index]);
    span.frame_mean_ns = scale.length(sum / kept);
    span.frame_most_ns = scale.length(most);
    span.frame_calls = convert.round_nearest(f64, calls) / convert.round_nearest(f64, kept);
};

/// "" for a site that never ran.
pub const Profiler.name_of_site := fn(profiler: *Profiler, site: u32) -> String {
    let .some(found) := profiler.sites[profiler.site_place(site)].load(.acquire) else {
        return "";
    };
    return found.name;
};

pub const Profiler.name_of_feature := fn(profiler: *Profiler, feature_index: u32) -> String {
    return if feature_index < FEATURES_MAX { profiler.features[feature_index].name.view() } else { "" };
};

pub const Ranking := enum u8 {
    own;
    total;
    own_most;
    calls;
    allocated;
    frame;
    name;
};

const Ranking.is_before := fn(order: Ranking, left: *Span, right: *Span) -> b8 {
    return switch order {
        case .own: { left.own_ns > right.own_ns };
        case .total: { left.total_ns > right.total_ns };
        case .own_most: { left.own_most_ns > right.own_most_ns };
        case .calls: { left.calls > right.calls };
        case .allocated: { left.allocated_own_bytes > right.allocated_own_bytes };
        case .frame: { left.frame_mean_ns > right.frame_mean_ns };
        case .name: { left.name < right.name };
    };
};

/// Fills `out` with the first spans in that order, the largest first but for names, and returns the part it filled.
pub const Spans.top := fn(spans: Spans, out: Slice(*mut Span), order: Ranking = .own) -> Slice(*mut Span) {
    let mut walk := spans;
    let mut kept: u64 = 0;
    for span in &mut walk {
        // Behind those that are equal, so that the order of the sites holds among them.
        let mut place := kept;
        while place > 0 and order.is_before(&span, &out[place - 1]) limit iterations out.count + 1 {
            place -= 1;
        }
        if place >= out.count {
            continue;
        }
        let mut at := math.min(kept, out.count - 1);
        while at > place limit iterations out.count {
            out[at] = out[at - 1];
            at -= 1;
        }
        out[place] = span;
        kept = math.min(kept + 1, out.count);
    }
    return out[..kept];
};

/// How many spans `print` shows.
const PRINTED_MAX: u64 = 32;

/// Prints the features and the spans that took the most, as a table.
pub const Profiler.print := fn(profiler: *Profiler, order: Ranking = .own) {
    // Standard error that is closed has nobody left to tell.
    _ = profiler.write(io.error_output(), order);
};

pub const Profiler.write := fn(
    profiler: *Profiler,
    out: *mut io.Writer,
    order: Ranking = .own,
) -> Result(void, error.Error) {
    let mut room: Span[PRINTED_MAX] = .{};
    let mut own_all: u64 = 0;
    for span in profiler.spans() {
        own_all += span.own_ns;
    }
    unroll for part in .{ "features", "spans" } {
        let walk := if part == "spans" { profiler.spans() } else { profiler.features_read() };
        let shown := walk.top(room[..], order);
        out.write(f"{part}\n   share        own       most      total      calls  allocated  name\n")!;
        for span in shown {
            let share := if own_all == 0 {
                0.0
            } else {
                100.0 * convert.round_nearest(f64, span.own_ns) / convert.round_nearest(f64, own_all)
            };
            let own := f"{length(span.own_ns)}";
            let most := f"{length(span.own_most_ns)}";
            let total := f"{length(span.total_ns)}";
            out.write(f"  {share:>5.1}% {own:>10} {most:>10} {total:>10} {span.calls:>10}")!;
            out.write(f" {span.allocated_own_bytes:>10}  {span.name}\n")!;
        }
    }
    let dropped_count := profiler.threads_dropped_count.load(.relaxed);
    if dropped_count > 0 {
        out.write(f"  {dropped_count} threads had no room and are not counted\n")!;
    }
    let spans_dropped_count := profiler.spans_dropped_count.load(.relaxed);
    if spans_dropped_count > 0 {
        out.write(f"  {spans_dropped_count} spans were too deep or on a thread that may take no track\n")!;
    }
};

// Open spans, for a crash report.

/// Prints the spans each thread stands in, the innermost first, with how long they have been open and what they
/// allocated. `is_captured` is for a crash report alone, whose other threads are stopped; without it only the calling
/// thread's can be read.
@trace(false)
pub const Profiler.open_write := fn(
    profiler: *Profiler,
    out: *mut io.Writer,
    is_captured: b8 = false,
) -> Result(void, error.Error) {
    let scale := profiler.scale();
    let now := profiler.now();
    for track in profiler.tracks {
        let is_own := track.thread == context.thread.index;
        let depth := math.min(track.depth.load(.acquire), track.frames.count);
        if depth == 0 or not track.is_used.load(.relaxed) or not (is_own or is_captured) {
            continue;
        }
        let name: String = .{ start = &track.name_bytes[0], count = track.name_count };
        out.write(f"  thread {name}\n")!;
        for back in 1 ..= depth {
            let frame := &track.frames[depth - back];
            let .some(site) := frame.site else {
                continue;
            };
            out.write(f"    {site.location.file}:{site.location.line}:{site.location.column} {site.name}")!;
            if frame.is_timed {
                let open := length(scale.length(math.subtract_saturate(now, frame.started)));
                out.write(f", open {open}, allocated {frame.allocated_nested} bytes in what it called")!;
            }
            out.write("\n")!;
        }
    }
};

/// Prints the last `count` spans that opened or closed on the calling thread, or on all of them in a crash report.
@trace(false)
pub const Profiler.recent_write := fn(
    profiler: *Profiler,
    out: *mut io.Writer,
    count: u64,
    is_captured: b8 = false,
) -> Result(void, error.Error) {
    let scale := profiler.scale();
    for track in profiler.tracks {
        let is_own := track.thread == context.thread.index;
        let made := track.recent_count.load(.acquire);
        if made == 0 or not (is_own or is_captured) {
            continue;
        }
        let shown := math.min(math.min(count, made), RECENT_MAX);
        out.write(f"  thread {track.thread}, {made - shown} before\n")!;
        for index in made - shown .. made {
            let event := &track.recent[index % RECENT_MAX];
            let word := if event.kind == .span_begin { "begin" } else { "end" };
            let at := length(scale.nanoseconds(event.ticks));
            out.write(f"    {at} {word:<5} {profiler.name_of_site(event.name)}\n")!;
        }
    }
};

// Features and frames.

/// Names a part of the program that time and memory are charged to: every span opened while `context.tracing.feature`
/// is what this returns, and the arenas whose name starts with `arena_prefix`. The same name gives the same feature,
/// and once `FEATURES_MAX` are named the answer is 0, `other`.
pub const feature := fn(name: String, arena_prefix: String = "") -> u32 {
    return thread.looking(fn[name, arena_prefix]() context.profiler.feature_named(name, arena_prefix));
};

const Profiler.feature_named := fn(profiler: *mut Profiler, name: String, arena_prefix: String) -> u32 {
    profiler.lock.acquire();
    defer profiler.lock.release();
    let named := Name.of(name);
    let made := profiler.features_count.load(.relaxed);
    for index in 0 .. made {
        if profiler.features[index].name == named {
            return convert.exact(u32, index);
        }
    }
    if made == FEATURES_MAX {
        return 0;
    }
    profiler.features[made] = .{ name = named, arena_prefix = Name.of(arena_prefix) };
    profiler.features_count.store(made + 1, .release);
    return convert.exact(u32, made);
};

/// The bytes the feature's arenas hold now. It walks `context.live`, so it is for a readout and not for every frame.
pub const Profiler.feature_bytes := fn(profiler: *Profiler, feature_index: u32) -> u64 {
    let prefix := profiler.features[feature_index].arena_prefix.view();
    if prefix.count == 0 {
        return 0;
    }
    let mut bytes: u64 = 0;
    for arena_open in context.live.walk(.{ kind = .some("arena") }) {
        if not text.starts_with(arena_open.name(), prefix) {
            continue;
        }
        // Used where the build counts it, else committed.
        let used := arena_open.readings[0];
        bytes += if used.is_known { used.value } else { arena_open.readings[1].value };
    }
    return bytes;
};

/// Ends a frame, or whatever a program repeats. The first call begins the first one, from which on every span has its
/// mean and its most in a frame, and a capture that was to last some frames counts them. One thread calls it.
@trace(false)
pub const frame_end := fn() {
    let profiler := context.profiler;
    let local := &mut context.profiling;
    let was_inside := local.is_inside;
    local.is_inside = true;
    let is_first := profiler.history is .none;
    if is_first {
        profiler.history_begin();
    }
    if let .some(history) := &mut profiler.history {
        history.frame_add(profiler);
        // What ran since the start of the program is no frame. The next one takes its place.
        history.frames_count = if is_first { 0 } else { history.frames_count };
    }
    local.is_inside = was_inside;
    // A capture that began before the first frame counts none for it either. Without a history no call is the first.
    if not is_first or profiler.history is .none {
        profiler.capture.frame_end();
    }
};

const Profiler.history_begin := fn(profiler: *mut Profiler) {
    let rows_count := FEATURES_MAX + profiler.sites_max + 1;
    switch History.create(rows_count) {
        case .value(history): { profiler.history = .some(history); };
        case .error(_): { log.warn("the profiler has no memory for frames", .{ rows_count }); };
    }
};

const History.create := fn(rows_count: u64) -> Result(History, arena.OutOfMemory) {
    let capacity_bytes := rows_count * 8 * (2 * FRAMES_MAX + 4) + 4096;
    let mut memory := arena.Arena.create(.{ name = "profiler frames", capacity_bytes })!;
    // The arena was made for exactly this, so none of these fails.
    let own := memory.push_slice(u64, rows_count * FRAMES_MAX)!;
    let calls := memory.push_slice(u64, rows_count * FRAMES_MAX)!;
    let own_before := memory.push_slice(u64, rows_count)!;
    let calls_before := memory.push_slice(u64, rows_count)!;
    let own_now := memory.push_slice(u64, rows_count)!;
    let calls_now := memory.push_slice(u64, rows_count)!;
    return .{ memory, rows_count, own, calls, own_before, calls_before, own_now, calls_now };
};

/// 1. `rows_sum` adds up every row over the threads, one thread's rows after the other.
/// 2. The frame's numbers are what the sums gained since the last frame, kept together in the frame's place.
const History.frame_add := fn(history: *mut History, profiler: *Profiler) {
    let at := history.frames_count % FRAMES_MAX;
    let sites_end := FEATURES_MAX + profiler.sites_count.load(.acquire);
    history.rows_sum(profiler, sites_end);
    let frame_start := at * history.rows_count;
    for index in 0 .. sites_end {
        history.own[frame_start + index] = history.own_now[index] - history.own_before[index];
        history.calls[frame_start + index] = history.calls_now[index] - history.calls_before[index];
        history.own_before[index] = history.own_now[index];
        history.calls_before[index] = history.calls_now[index];
    }
    history.frames_count += 1;
};

/// Each thread's rows are read in order and only as far as that thread has used them, a row being a cache line.
const History.rows_sum := fn(history: *mut History, profiler: *Profiler, sites_end: u64) {
    storage.fill(history.own_now[..sites_end], 0);
    storage.fill(history.calls_now[..sites_end], 0);
    for track in profiler.tracks {
        if not track.was_used.load(.acquire) or track.rows.count == 0 {
            continue;
        }
        let rows_end := math.min(sites_end, math.max(FEATURES_MAX, track.rows_used.load(.acquire)));
        for index in 0 .. rows_end {
            history.own_now[index] += track.rows[index].own.load(.relaxed);
            history.calls_now[index] += track.rows[index].calls.load(.relaxed);
        }
    }
};

// The files of `nya run profile`.

/// One call path: a site under the path that called it.
const Node := struct {
    site: u32 = 0;
    /// The node of the call it was made from, 0 for the first.
    parent: u32 = 0;
    child: u32 = 0;
    sibling: u32 = 0;
    total: u64 = 0;
};

const Placed := struct {
    node: u32;
    x: f64;
    depth: u64;
};

/// A span that is open while the events are replayed, and the path it was opened from.
const Replayed := struct {
    started: u64 = 0;
    outer: u32 = 0;
};

const FLAME_NODES_MAX: u64 = 65536;
const FLAME_WIDTH: f64 = 1200.0;
const FLAME_ROW: u64 = 18;

/// Writes the running capture's spans as a flame graph: one box for each call path, as wide as the time it took on all
/// threads together, inside the box of its caller. The boxes show their numbers under the pointer in any browser.
@trace(false)
pub const flame_graph_write := fn(path: String) -> Result(void, error.Error) {
    let profiler := context.profiler;
    let events := profiler.capture.recorded();
    let capacity_bytes := FLAME_NODES_MAX * (meta.size_of(Node) + meta.size_of(Placed)) + 67108864;
    let mut memory := arena.Arena.create(.{ name = "flame graph", capacity_bytes })!;
    defer memory.destroy();

    let nodes := memory.push_slice(Node, FLAME_NODES_MAX)!;
    let nodes_count := paths_build(events, profiler.tracks.count, nodes, &mut memory)!;
    let scale := profiler.scale();
    let mut deepest: u64 = 0;
    let mut waiting: Placed[] = .create(&mut memory);
    let mut boxes := text.Buffer.create(&mut memory);
    waiting.push(.{ node = 0, x = 0.0, depth = 0 })!;
    let whole := convert.round_nearest(f64, math.max(nodes[0].total, 1));
    while let .some(placed) := waiting.pop() limit iterations FLAME_NODES_MAX {
        let mut x := placed.x;
        let mut next := nodes[placed.node].child;
        while next != 0 limit iterations nodes_count {
            let node := &nodes[next];
            let width := FLAME_WIDTH * convert.round_nearest(f64, node.total) / whole;
            // Narrower than a tenth of a pixel is nothing anyone sees.
            if width >= 0.1 {
                waiting.push(.{ node = next, x, depth = placed.depth + 1 })!;
                deepest = math.max(deepest, placed.depth + 1);
                let name := profiler.name_of_site(node.site);
                box_write(&mut boxes, name, scale.length(node.total), x, width, placed.depth, node.site)!;
            }
            x += width;
            next = node.sibling;
        }
    }
    let height := (deepest + 1) * FLAME_ROW;
    let mut page := text.Buffer.create(&mut memory);
    page.write("<svg xmlns=\"http://www.w3.org/2000/svg\" ")!;
    page.write(f"viewBox=\"0 0 {FLAME_WIDTH} {height}\" font-family=\"monospace\" font-size=\"11\">\n")!;
    page.write(boxes.view())!;
    page.write("</svg>\n")!;
    file.write(path, page.view())!;
};

const box_write := fn(
    boxes: *mut text.Buffer,
    name: String,
    nanoseconds: u64,
    x: f64,
    width: f64,
    depth: u64,
    site: u32,
) -> Result(void, error.Error) {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let y := depth * FLAME_ROW;
    // The site picks the colour, so a function looks the same everywhere.
    let hue := site % 60;
    let shown := Escaped.{ words = name };
    boxes.write(f"<g><title>{shown} {length(nanoseconds)}</title>")!;
    boxes.write(f"<rect x=\"{x:.2}\" y=\"{y}\" width=\"{width:.2}\" height=\"{FLAME_ROW - 1}\"")!;
    boxes.write(f" fill=\"hsl({hue},80%,65%)\"/>")!;
    // About seven units a character.
    let fitting := convert.truncate(u64, width / 7.0);
    if fitting >= 3 {
        let label := Escaped.{ words = text.truncate(name, fitting) };
        boxes.write(f"<text x=\"{x + 2.0:.2}\" y=\"{y + 13}\">{label}</text>")!;
    }
    boxes.write("</g>\n")!;
};

/// A text inside XML.
const Escaped := struct {
    words: String;
};

const Escaped.format := fn(shown: *Escaped, out: *mut io.Writer, options: text.Options) -> Result(void, error.Error) {
    _ = options;
    // The runs between the characters that change are written whole. Those are ASCII, so a run is whole characters.
    let bytes := shown.words.bytes();
    let mut start: u64 = 0;
    for index in 0 .. bytes.count {
        let escaped := switch bytes[index] {
            case '<': { "&lt;" };
            case '>': { "&gt;" };
            case '&': { "&amp;" };
            case '"': { "&quot;" };
            case _: { continue; };
        };
        out.write(bytes[start .. index])!;
        out.write(escaped)!;
        start = index + 1;
    }
    out.write(bytes[start .. bytes.count])!;
};

/// Replays the events into call paths and returns how many there are. The first is all threads together. A span still
/// open at the end, or whose begin was not recorded, has no length and is left out.
const paths_build := fn(
    events: Slice(*trace.Event),
    threads_count: u64,
    nodes: Slice(*mut Node),
    memory: *mut arena.Arena,
) -> Result(u64, arena.OutOfMemory) {
    let current := memory.push_slice(u32, threads_count)!;
    let open := memory.push_slice(Replayed, threads_count * DEPTH_MAX)!;
    let depths := memory.push_slice(u64, threads_count)!;
    // Half full at most, so that a search ends.
    let places := memory.push_slice(u32, nodes.count * 2)!;
    let mut nodes_count: u64 = 1;
    for event in events {
        let at := u64.(event.thread);
        if event.kind == .span_begin {
            let depth := depths[at];
            depths[at] = depth + 1;
            if depth < DEPTH_MAX {
                open[at * DEPTH_MAX + depth] = .{ started = event.ticks, outer = current[at] };
                current[at] = path_find(nodes, places, &mut nodes_count, current[at], event.name);
            }
        } else if event.kind == .span_end and depths[at] > 0 {
            let depth := depths[at] - 1;
            depths[at] = depth;
            if depth < DEPTH_MAX {
                let ending := open[at * DEPTH_MAX + depth];
                let took := math.subtract_saturate(event.ticks, ending.started);
                nodes[current[at]].total += took;
                if depth == 0 {
                    nodes[0].total += took;
                }
                current[at] = ending.outer;
            }
        }
    }
    return nodes_count;
};

/// The path of `site` under `parent`, made if it is new. `places` holds the node of each path, found by its parent and
/// its site, so that a caller with many callees costs one search and not one for each of them.
const path_find := fn(
    nodes: Slice(*mut Node),
    places: Slice(*mut u32),
    nodes_count: *mut u64,
    parent: u32,
    site: u32,
) -> u32 {
    let mut place := (u64.(parent) *% 0x9E3779B1 +% u64.(site) *% 0x85EBCA6B) % places.count;
    while places[place] != 0 limit iterations places.count {
        let found := places[place];
        if nodes[found].parent == parent and nodes[found].site == site {
            return found;
        }
        place = (place + 1) % places.count;
    }
    // The last node stands for all paths there is no room for, and is drawn nowhere.
    let index := convert.exact(u32, math.min(*nodes_count, nodes.count - 1));
    if *nodes_count < nodes.count - 1 {
        nodes[index] = .{ site, parent, sibling = nodes[parent].child };
        nodes[parent].child = index;
        places[place] = index;
        *nodes_count += 1;
    }
    return index;
};

const PROFILE_DIRECTORY := "out/profile";

#program.Startup
const profile_start := fn() {
    if build.mode != .profile {
        return;
    }
    let path := f"{PROFILE_DIRECTORY}/{executable_name()}.perfetto-trace";
    if file.Directory.create(PROFILE_DIRECTORY) is .error or trace.capture_start(path) is .error {
        log.error("the profile cannot be written", .{ path });
    }
};

#program.Shutdown
const profile_stop := fn() {
    if build.mode != .profile or not trace.is_capturing() {
        return;
    }
    let path := f"{PROFILE_DIRECTORY}/{executable_name()}.svg";
    // Before the capture ends, which gives its events back.
    if flame_graph_write(path) is .error {
        log.error("the flame graph cannot be written", .{ path });
    }
    if trace.capture_stop() is .value {
        io.eprintln(f"profile: {PROFILE_DIRECTORY}/{executable_name()}.perfetto-trace and .svg");
    }
};

const executable_name := fn() -> String {
    let path := context.environment.executable;
    let mut name := path;
    for part in text.split(path, '/') {
        name = part;
    }
    return text.strip_suffix(name, ".exe").or(name);
};
