//! What ran when, on every thread. A capture records each span as it opens and closes, R-134, each log record and each
//! metric, and writes them as a trace that ui.perfetto.dev and chrome://tracing open. The spans themselves, how often
//! each ran and how long, are counted by `std/profile` whether or not a capture runs.
//!
//! ```nya
//! trace.capture_start("out/startup.json")!;
//! assets_load();
//! trace.capture_stop()!;
//! ```
//!
//! It also carries the W3C trace context, by which the log records of one request are found on every machine it
//! crossed.
scope trace;

const arena := scope "std/arena";
const atomic := scope "std/atomic";
const convert := scope "std/convert";
const error := scope "std/error";
const file := scope "std/file";
const io := scope "std/io";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const memory := scope "std/memory";
const meta := scope "std/meta";
const profile := scope "std/profile";
const text := scope "std/text";
const thread := scope "std/thread";

/// How many events one capture holds, about a minute of a busy program. What comes after is counted and dropped.
pub const EVENTS_MAX: u64 = 1048576;

/// How many bytes of log messages and metric names one capture holds.
pub const WORDS_BYTES_MAX: u64 = 16777216;

/// The bytes kept of one log message.
const EVENT_BYTES_MAX: u64 = 4096;

/// How much of the written trace waits in memory.
const WRITE_BYTES: u64 = 65536;

// Which request a thread works for.

/// The thread's place in a trace, in `context.tracing`.
#context.Field.{ name = "tracing" }
pub const Thread := struct {
    /// What log records are stamped with: `with context.tracing.parent = .some(parent) { ... }` around a request.
    parent: ?Parent = .none;
    /// The feature that spans opened from now on are charged to, `profile.feature`.
    feature: u32 = 0;
};

pub const TraceId := struct {
    bytes: u8[16] = .{};
};

pub const SpanId := struct {
    bytes: u8[8] = .{};
};

pub const TraceId.format := fn(id: *TraceId, out: *mut io.Writer, options: text.Options) -> Result(void, error.Error) {
    _ = options;
    hexadecimal_write(out, id.bytes[..])!;
};

pub const SpanId.format := fn(id: *SpanId, out: *mut io.Writer, options: text.Options) -> Result(void, error.Error) {
    _ = options;
    hexadecimal_write(out, id.bytes[..])!;
};

/// The most bytes `hexadecimal_write` takes, the 16 of a trace id.
const HEXADECIMAL_BYTES_MAX: u64 = 16;

/// Two lowercase digits for each byte, written in one piece.
const hexadecimal_write := fn(out: *mut io.Writer, bytes: Slice(*u8)) -> Result(void, error.Error)
requires bytes.count <= HEXADECIMAL_BYTES_MAX
{
    let mut digits: u8[HEXADECIMAL_BYTES_MAX * 2] = .{};
    for index in 0 .. bytes.count {
        digits[index * 2] = hexadecimal_digit(bytes[index] >> 4);
        digits[index * 2 + 1] = hexadecimal_digit(bytes[index] & 0xF);
    }
    out.write(String.{ start = &digits[0], count = bytes.count * 2 })!;
};

const hexadecimal_digit := fn(value: u8) -> u8 {
    return if value < 10 { '0' + value } else { 'a' - 10 + value };
};

/// One span of a trace that may have begun on another machine, the `traceparent` header of W3C Trace Context.
pub const Parent := struct {
    trace_id: TraceId;
    span_id: SpanId;
    /// Whether whoever began the trace records it.
    is_sampled: b8 = false;
};

pub const ParseError := union {
    /// Not the 55 characters of `00-<32 digits>-<16 digits>-<2 digits>`, or, for a later version, not those first.
    malformed;
    /// Version `ff`, which the standard forbids.
    forbidden_version;
    /// All zeros, which stands for no trace and no span.
    zero_id;
};

/// Reads a `traceparent` header.
pub const Parent.parse := fn(header: String) -> Result(Parent, ParseError) {
    let bytes := header.bytes();
    if bytes.count < 55 or bytes[2] != '-' or bytes[35] != '-' or bytes[52] != '-' {
        return .error(.malformed);
    }
    let mut version: u8[1] = .{};
    let mut parent: Parent = .{ trace_id = .{}, span_id = .{} };
    let mut flags: u8[1] = .{};
    let is_read := hexadecimal_read(bytes[0 .. 2], version[..])
        and hexadecimal_read(bytes[3 .. 35], parent.trace_id.bytes[..])
        and hexadecimal_read(bytes[36 .. 52], parent.span_id.bytes[..])
        and hexadecimal_read(bytes[53 .. 55], flags[..]);
    if not is_read {
        return .error(.malformed);
    }
    if version[0] == 0xFF {
        return .error(.forbidden_version);
    }
    // A later version may say more after another `-`; this one is exactly this long.
    if bytes.count > 55 and (version[0] == 0 or bytes[55] != '-') {
        return .error(.malformed);
    }
    if parent.trace_id == TraceId.{} or parent.span_id == SpanId.{} {
        return .error(.zero_id);
    }
    parent.is_sampled = (flags[0] & 1) == 1;
    return parent;
};

/// The standard has lowercase digits only.
const hexadecimal_read := fn(digits: Slice(*u8), into: Slice(*mut u8)) -> b8 {
    for index in 0 .. digits.count {
        let digit := digits[index];
        let value: u8 = switch digit {
            case '0' ..= '9': { digit - '0' };
            case 'a' ..= 'f': { digit - 'a' + 10 };
            case _: { return false; };
        };
        into[index / 2] = (into[index / 2] << 4) | value;
    }
    return true;
};

/// The header for a request this span makes.
pub const Parent.format := fn(
    parent: *Parent,
    out: *mut io.Writer,
    options: text.Options,
) -> Result(void, error.Error) {
    _ = options;
    let flags: u8 = if parent.is_sampled { 1 } else { 0 };
    out.write(f"00-{parent.trace_id}-{parent.span_id}-{flags:0>2x}")!;
};

/// Begins a trace here. The ids come from `context.random`, so a seed gives the same ones.
pub const Parent.create := fn(is_sampled: b8 = true) -> Parent {
    let mut parent: Parent = .{ trace_id = .{}, span_id = .{}, is_sampled };
    context.random.fill(parent.trace_id.bytes[..]);
    // The last bit makes sure that neither is all zeros.
    parent.trace_id.bytes[15] |= 1;
    return parent.child();
};

/// A new span of the same trace, for the work done on behalf of `parent`.
pub const Parent.child := fn(parent: *Parent) -> Parent {
    let mut child := *parent;
    context.random.fill(child.span_id.bytes[..]);
    child.span_id.bytes[7] |= 1;
    return child;
};

// Events.

pub const EventKind := enum u8 {
    span_begin;
    span_end;
    log;
    counter;
    /// Work handed on: from the span open here to the one open at the `flow_end` of the same number, on any thread.
    flow_begin;
    flow_end;
};

/// The 32 bytes the compiler's own trace is made of, too.
pub const Event := struct {
    /// Of `context.profiler.now()`.
    ticks: u64 = 0;
    /// A span's begin: its feature. Its end: the bytes it allocated. A counter: its value's bits. A flow: its number. A
    /// log record: how much of its text is the message, before its fields. A counter, a flow and a log record have their
    /// text's offset second.
    arguments: u64[2] = .{};
    /// A span's `profile.Site.index`, otherwise the length of the text.
    name: u32 = 0;
    kind: EventKind = .span_begin;
    level: u8 = 0;
    /// False for a thread past the last track, whose spans nobody counts but whose log records stand here.
    has_track: b8 = true;
    /// The place in the profiler's `tracks`.
    thread: u8 = 0;
};

pub const CaptureOptions := struct {
    /// Ends the capture after this many calls of `profile.frame_end`.
    frames: ?u64 = .none;
    events_max: u64 = EVENTS_MAX;
};

pub const CaptureError := union {
    /// Another one is recording or being written.
    already_running;
    not_running;
    out_of_memory;
    file: file.Error;
};

const IDLE: u32 = 0;
const RECORDING: u32 = 1;
const WRITING: u32 = 2;

const CAPTURE_EVENTS: u64 = 0;
const CAPTURE_DROPPED: u64 = 1;

/// How often, in events, the list in `context.live` hears of the count: one event in this many says it, and
/// `capture_stop` says the last.
const EVENTS_PUBLISHED_EACH: u64 = 256;

const CAPTURE: live.Kind = .{
    name = "trace capture",
    numbers = .{ .{ name = "events" }, .{ name = "dropped" } },
    states = .{ "recording", "writing" },
};

/// A profiler's capture. It stands empty in every profiler and takes memory only while one runs.
@synchronizes
pub const Capture := struct {
    state: atomic.Atomic(u32) = .{};
    /// How many threads without a track of their own are putting in an event right now. A thread with one says so in
    /// the track, `profile.Profiler.is_appending`.
    appending: atomic.Atomic(u64) = .{};
    memory: ?arena.Arena = .none;
    events: Slice(*mut Event) = .{};
    /// Counts on past the room there is, so what is over was dropped. Every thread adds to it, so it has a line to
    /// itself, and `words_count` another.
    @align(64)
    events_count: atomic.Atomic(u64) = .{};
    words: Slice(*mut u8) = .{};
    @align(64)
    words_count: atomic.Atomic(u64) = .{};
    @align(64)
    words_dropped_count: atomic.Atomic(u64) = .{};
    opened: ?file.File = .none;
    /// 0 where only `capture_stop` ends it.
    frames_left: atomic.Atomic(u64) = .{};
    object: live.Object = .{};
};

/// What a capture came to.
pub const Captured := struct {
    events_count: u64;
    dropped_count: u64;
};

/// Records every span, log record and metric of all threads until `capture_stop`, or until the program ends, which
/// stops it too. The file is opened now, so a path that does not work fails here. Its owner alone can read it, since
/// what the program logs is in it: one that is there already has to be this user's, and is left as it is otherwise.
pub const capture_start := fn(
    path: String,
    options: CaptureOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(void, CaptureError) {
    return thread.looking(fn[path, options, site]() started(path, options, site));
};

const started := fn(path: String, options: CaptureOptions, site: meta.Location) -> Result(void, CaptureError) {
    let capture := &context.profiler.capture;
    if capture.state.compare_exchange(IDLE, WRITING, .acquire_release) is .error {
        return .error(.already_running);
    }
    if let .error(failure) := capture.prepare(path, options, site) {
        capture.finish();
        return .error(failure);
    }
    capture.object = context.live.open(&CAPTURE, path, site);
    context.live.capacity_set(capture.object, CAPTURE_EVENTS, options.events_max);
    capture.state.store(RECORDING, .sequential);
};

const Capture.prepare := fn(
    capture: *Capture,
    path: String,
    options: CaptureOptions,
    site: meta.Location,
) -> Result(void, CaptureError) {
    assert meta.size_of(Event) == 32;
    // Room for the events, the words and what is written from them.
    let capacity_bytes := options.events_max * meta.size_of(Event) + WORDS_BYTES_MAX + 16 * WRITE_BYTES;
    capture.memory = .some(arena.Arena.create(.{ name = "trace capture", capacity_bytes }, site)!);
    let .some(room) := &mut capture.memory else {
        unreachable();
    };
    capture.events = room.push_uninitialized(Event, options.events_max)!;
    capture.words = room.push_uninitialized(u8, WORDS_BYTES_MAX)!;
    capture.events_count.store(0, .relaxed);
    capture.words_count.store(0, .relaxed);
    capture.words_dropped_count.store(0, .relaxed);
    capture.frames_left.store(options.frames.or(0), .relaxed);
    let opening: file.OpenOptions = .{ access = .write, creates = true, permissions = PERMISSIONS };
    switch file.File.open(path, opening, site) {
        case .value(opened): { capture.opened = .some(opened); };
        case .error(failure): { return .error(.file(failure)); };
    }
    if let .some(opened) := &mut capture.opened {
        if let .error(failure) := own_make(opened) {
            return .error(.file(failure));
        }
    }
};

/// Empties the file and keeps it to its owner, as one that was there already has its old permissions. A device or a pipe
/// stays as it is.
const own_make := fn(opened: *mut file.File) -> Result(void, file.Error) {
    if opened.information()!.kind != .file {
        return;
    }
    // First, so that a file of somebody else loses nothing.
    opened.permissions_set(PERMISSIONS)!;
    opened.truncate(0)!;
};

/// The file's owner reads and writes it.
const PERMISSIONS: u16 = 0o600;

/// Gives back all that `prepare` took.
const Capture.finish := fn(capture: *Capture) {
    if let .some(opened) := &mut capture.opened {
        opened.close();
    }
    capture.opened = .none;
    capture.events = .{};
    capture.words = .{};
    if let .some(room) := &mut capture.memory {
        room.destroy();
    }
    capture.memory = .none;
    capture.state.store(IDLE, .release);
};

/// Ends the capture and writes its file.
pub const capture_stop := fn() -> Result(Captured, CaptureError) {
    return thread.looking(fn() stopped());
};

const stopped := fn() -> Result(Captured, CaptureError) {
    let profiler := context.profiler;
    let capture := &profiler.capture;
    if capture.state.compare_exchange(RECORDING, WRITING, .sequential) is .error {
        return .error(.not_running);
    }
    context.live.state_set(capture.object, 1);
    // Whoever saw it recording is done after a few stores.
    while capture.appending.load(.sequential) > 0 or profiler.is_appending() limit none {
        thread.yield();
    }
    let made := capture.events_count.load(.relaxed);
    let kept := math.min(made, capture.events.count);
    let dropped := made - kept + capture.words_dropped_count.load(.relaxed);
    context.live.set(capture.object, CAPTURE_EVENTS, kept);
    context.live.set(capture.object, CAPTURE_DROPPED, dropped);
    let written := capture.write(profiler, kept, dropped);
    if let .error(failure) := written {
        log.error("the trace cannot be written", .{ failure });
    } else if dropped > 0 {
        log.warn("the trace has no room for every event", .{ events = kept, dropped });
    }
    context.live.close(capture.object);
    capture.finish();
    if let .error(failure) := written {
        return .error(.file(failure));
    }
    return .{ events_count = kept, dropped_count = dropped };
};

pub const is_capturing := fn() -> b8 {
    return context.profiler.capture.state.load(.relaxed) == RECORDING;
};

/// Counts a frame, and ends a capture that was to last only so many. `profile.frame_end` calls it.
pub const Capture.frame_end := fn(capture: *Capture) {
    if capture.state.load(.relaxed) != RECORDING or capture.frames_left.load(.relaxed) == 0 {
        return;
    }
    if capture.frames_left.subtract(1, .relaxed) == 1 {
        // What failed is in the log already.
        _ = capture_stop();
    }
};

/// Puts in one event. `std/profile` calls it for each span of each thread, with the flag of the thread's track as
/// `appending`, which no other thread writes. A thread without a track has none, and counts in the capture's.
@trace(false)
pub const Capture.add := fn(
    capture: *Capture,
    event: Event,
    words: String = "",
    appending: ?*atomic.Atomic(u32) = .none,
) {
    if capture.state.load(.relaxed) != RECORDING {
        return;
    }
    // Said before the second look, so that `capture_stop` either is seen here or waits for this event.
    capture.append_begin(appending);
    defer capture.append_end(appending);
    if capture.state.load(.sequential) != RECORDING {
        return;
    }
    let mut made := event;
    let kept := text.truncate(words, EVENT_BYTES_MAX);
    if kept.count > 0 {
        let offset := capture.words_count.add(kept.count, .relaxed);
        if offset + kept.count > capture.words.count {
            capture.words_dropped_count.add(1, .relaxed);
            return;
        }
        memory.copy(capture.words[offset .. offset + kept.count], kept.bytes());
        made.arguments[1] = offset;
        made.name = convert.exact(u32, kept.count);
        if event.kind == .log {
            made.arguments[0] = math.min(event.arguments[0], kept.count);
        }
    }
    let index := capture.events_count.add(1, .relaxed);
    if index < capture.events.count {
        capture.events[index] = made;
        if index % EVENTS_PUBLISHED_EACH == 0 {
            context.live.set(capture.object, CAPTURE_EVENTS, index + 1);
        }
    }
};

const Capture.append_begin := fn(capture: *Capture, appending: ?*atomic.Atomic(u32)) {
    if let .some(own) := appending {
        own.store(1, .sequential);
    } else {
        capture.appending.add(1, .sequential);
    }
};

const Capture.append_end := fn(capture: *Capture, appending: ?*atomic.Atomic(u32)) {
    if let .some(own) := appending {
        own.store(0, .release);
    } else {
        capture.appending.subtract(1, .release);
    }
};

/// Puts a log record into the running capture: its message, then its fields from `message_count` on. `std/log` calls
/// it.
@trace(false)
pub const log_add := fn(level: u8, line: String, message_count: u64) {
    if is_capturing() {
        let profiler := context.profiler;
        let track := profiler.track_index();
        let event: Event = .{
            ticks = profiler.now(),
            arguments = .{ message_count, 0 },
            kind = .log,
            level,
            has_track = track is .some,
            thread = track.or(0),
        };
        profiler.capture.add(event, line);
    }
};

/// Puts a metric's value into the running capture, for a count what it has added up to. `std/log` calls it.
@trace(false)
pub const counter_add := fn(name: String, value: f64) {
    if is_capturing() {
        let profiler := context.profiler;
        let track := profiler.track_index();
        let event: Event = .{
            ticks = profiler.now(),
            arguments = .{ convert.bits(value), 0 },
            kind = .counter,
            has_track = track is .some,
            thread = track.or(0),
        };
        profiler.capture.add(event, name);
    }
};

/// Puts an arrow into the running capture, from the span that hands work on, a `flow_begin`, to the one that does it, a
/// `flow_end` with the same name and number.
@trace(false)
pub const flow_add := fn(kind: EventKind, name: String, number: u64)
requires (kind == .flow_begin or kind == .flow_end)
{
    if is_capturing() {
        let profiler := context.profiler;
        let event: Event = .{
            ticks = profiler.now(),
            arguments = .{ number, 0 },
            kind,
            thread = profiler.track_index(),
        };
        profiler.capture.add(event, name);
    }
};

/// The events recorded so far, for whoever draws them itself. While other threads still open spans the last few may be
/// half written, so `std/profile` makes its flame graph of them at the end of the program.
pub const Capture.recorded := fn(capture: *Capture) -> Slice(*Event) {
    return capture.events[..math.min(capture.events_count.load(.acquire), capture.events.count)];
};

// The file.

/// Collects what is written and hands it to the file in large parts.
const Output := struct {
    opened: *mut file.File;
    buffer: text.Buffer;
};

const Output.write := fn(output: *mut Output, words: String) -> Result(void, file.Error) {
    if output.buffer.view().count + words.count > WRITE_BYTES {
        output.flush()!;
    }
    if output.buffer.write(words) is .error {
        // It holds at most `WRITE_BYTES` and one line, and the capture's arena has room for that.
        unreachable();
    }
};

const Output.flush := fn(output: *mut Output) -> Result(void, file.Error) {
    output.opened.write(output.buffer.view().bytes())!;
    output.buffer.reset();
};

const Capture.write := fn(
    capture: *Capture,
    profiler: *profile.Profiler,
    kept: u64,
    dropped: u64,
) -> Result(void, file.Error) {
    let .some(room) := &mut capture.memory else {
        unreachable();
    };
    let .some(opened) := &mut capture.opened else {
        unreachable();
    };
    let mut output: Output = .{ opened, buffer = text.Buffer.create(room) };
    let process := context.environment.process_id;
    let scale := profiler.scale();
    let mut names := Names.create(room, profiler);

    output.write(f"{{\"displayTimeUnit\":\"ns\",\"otherData\":{{\"dropped_events\":{dropped}}},\"traceEvents\":[\n")!;
    let program := log.JsonText.{ words = context.environment.program };
    let named := "{\"ph\":\"M\",\"name\":";
    output.write(f"{named}\"process_name\",\"pid\":{process},\"args\":{{\"name\":{program}}}}}")!;
    for index in 0 .. profiler.tracks.count {
        let .some(name) := profiler.track_name(index) else {
            continue;
        };
        let shown := log.JsonText.{ words = name };
        output.write(f",\n{named}\"thread_name\",\"pid\":{process},\"tid\":{index},\"args\":{{\"name\":{shown}}}}}")!;
    }
    output.write(
        f",\n{named}\"thread_name\",\"pid\":{process},\"tid\":{TRACKLESS},\"args\":{{\"name\":\"other threads\"}}}}",
    )!;
    for event in capture.events[..kept] {
        let mark := context.temporary.scope_begin();
        defer context.temporary.scope_end(mark);
        output.write(f",\n{Shown.{ event, capture, profiler, names = &mut names, scale, process }}")!;
    }
    output.write("\n]}\n")!;
    output.flush()!;
};

/// What stands for all threads past the last track.
const TRACKLESS: u64 = profile.THREADS_MAX;

/// The names of sites and features as JSON text, each made once while a trace is written, so that no event escapes a
/// name again. Where the arena has no room for them they are made again at every event.
const Names := struct {
    memory: *mut arena.Arena;
    sites: Slice(*mut String);
    features: Slice(*mut String);
};

const Names.create := fn(memory: *mut arena.Arena, profiler: *profile.Profiler) -> Names {
    return .{
        memory,
        sites = memory.push_slice(String, profiler.sites_max + 1).or(.{}),
        features = memory.push_slice(String, profile.FEATURES_MAX).or(.{}),
    };
};

const Names.site := fn(names: *Names, profiler: *profile.Profiler, site: u32) -> String {
    let place := math.min(u64.(site), profiler.sites_max);
    if place < names.sites.count and names.sites[place].count > 0 {
        return names.sites[place];
    }
    return names.keep(names.sites, place, profiler.name_of_site(site));
};

const Names.feature := fn(names: *Names, profiler: *profile.Profiler, feature: u32) -> String {
    let place: u64 = feature;
    if place < names.features.count and names.features[place].count > 0 {
        return names.features[place];
    }
    return names.keep(names.features, place, profiler.name_of_feature(feature));
};

/// The name as JSON text, which stays in the arena at `place` of `kept` when there is room.
const Names.keep := fn(names: *Names, kept: Slice(*mut String), place: u64, words: String) -> String {
    let json := f"{log.JsonText.{ words }}";
    if place >= kept.count {
        return json;
    }
    let .value(stored) := arena.print(names.memory, json) else {
        return json;
    };
    kept[place] = stored;
    return stored;
};

/// An event as the line of Chrome's trace format that says it.
const Shown := struct {
    event: *Event;
    capture: *Capture;
    profiler: *profile.Profiler;
    names: *Names;
    scale: profile.Scale;
    process: u32;
};

const Shown.words := fn(shown: *Shown) -> String {
    let event := shown.event;
    let count: u64 = event.name;
    // An empty text has no place.
    return if count == 0 { "" } else { .{ start = &shown.capture.words[event.arguments[1]], count } };
};

const Shown.format := fn(shown: *Shown, out: *mut io.Writer, options: text.Options) -> Result(void, error.Error) {
    _ = options;
    let event := shown.event;
    let at := shown.scale.nanoseconds(event.ticks);
    let track := if event.has_track { u64.(event.thread) } else { TRACKLESS };
    out.write(f"{{\"pid\":{shown.process},\"tid\":{track},\"ts\":{at / 1000}.{at % 1000:0>3},")!;
    switch event.kind {
        case .span_begin: {
            let feature := shown.names.feature(shown.profiler, convert.truncate(u32, event.arguments[0]));
            let name := shown.names.site(shown.profiler, event.name);
            out.write(f"\"ph\":\"B\",\"name\":{name},\"cat\":{feature}}}")!;
        };
        case .span_end: { out.write(f"\"ph\":\"E\",\"args\":{{\"allocated_bytes\":{event.arguments[0]}}}}}")!; };
        case .log: {
            let level := log.Level.from_value(event.level).or(.info);
            let (words, message_count) := (shown.words(), event.arguments[0]);
            let message := log.JsonText.{ words = text.truncate(words, message_count) };
            let fields := log.JsonText.{ words = text.trim(words[message.words.count .. words.count]) };
            out.write(f"\"ph\":\"i\",\"s\":\"t\",\"cat\":\"log.{level}\",\"name\":{message}")!;
            out.write(if fields.words.count > 0 { f",\"args\":{{\"fields\":{fields}}}}}" } else { "}" })!;
        };
        case .counter: {
            let value := convert.from_bits(f64, event.arguments[0]);
            // JSON has no word for infinity or for what is no number.
            let number := if value - value == 0.0 { value } else { 0.0 };
            let name := log.JsonText.{ words = shown.words() };
            out.write(f"\"ph\":\"C\",\"name\":{name},\"args\":{{\"value\":{number}}}}}")!;
        };
        case .flow_begin: {
            let name := log.JsonText.{ words = shown.words() };
            // As text, since a reader keeps no more than 53 bits of a number.
            out.write(f"\"ph\":\"s\",\"cat\":\"flow\",\"id\":\"{event.arguments[0]}\",\"name\":{name}}}")!;
        };
        case .flow_end: {
            let name := log.JsonText.{ words = shown.words() };
            // Bound to the span around it, not to the next one that begins.
            let number := event.arguments[0];
            out.write(f"\"ph\":\"f\",\"bp\":\"e\",\"cat\":\"flow\",\"id\":\"{number}\",\"name\":{name}}}")!;
        };
    }
};

/// A capture nobody stopped is written when the program ends.
#program.Shutdown
const shutdown_stop := fn() {
    if is_capturing() {
        // What failed is in the log already.
        _ = capture_stop();
    }
};
