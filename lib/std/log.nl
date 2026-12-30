//! Log records and metrics, R-265. A record is a message and typed fields, with the place, the thread, the time and the
//! trace it belongs to. It goes into its thread's ring, which a crash report prints, R-208, and to `context.logger`,
//! where exporters wrap one another as effect tables do, R-224. A program starts with one that writes every line to
//! standard error, so standard output stays the program's own.
//!
//! ```nya
//! log.info(f"todo {id} is still open");
//! log.warn("read failed", .{ path, code, waited });
//! log.count("todo.closed", 1);
//! with context.logger = history.logger() {
//!     serve();
//! }
//! ```
//!
//! Which records are made is decided while the program runs: `NYA_LOG=info,net=debug,std/file=trace` at the start, or
//! `context.logger.levels.set(...)` at any time. The operands of a record nobody wants are not evaluated.
//!
//! The `with` holds for its own thread. One that starts takes the program's logger, which
//! `context.defaults.logger = history.logger();` replaces for every thread started from then on.
scope log;

const arena := scope "std/arena";
const atomic := scope "std/atomic";
const convert := scope "std/convert";
const crash := scope "std/crash";
const errors := scope "std/error";
const file := scope "std/file";
const hash := scope "std/hash";
const io := scope "std/io";
const live := scope "std/live";
const math := scope "std/math";
const meta := scope "std/meta";
const storage := scope "std/memory";
const terminal := scope "std/terminal";
const text := scope "std/text";
const text_value := scope "std/text/value";
const thread := scope "std/thread";
const time := scope "std/time";
const tracing := scope "std/trace";
const zones := scope "std/time/zone";

/// How many fields one record has.
pub const FIELDS_MAX: u64 = 16;

/// How many records a thread keeps for the crash report, and how many bytes of each.
pub const RING_RECORDS: u64 = 64;
pub const RING_BYTES_MAX: u64 = 256;

/// How many modules have a level of their own, and how long the name of one is.
pub const FILTERS_MAX: u64 = 16;
pub const FILTER_BYTES_MAX: u64 = 64;

pub const TAG_BYTES_MAX: u64 = 32;

pub const Level := enum u8 {
    trace;
    debug;
    info;
    warn;
    error;
};

/// Reads a level's name in any case.
pub const Level.parse := fn(source: String) -> Result(Level, union { unknown_level; }) {
    unroll for variant in meta.variants(Level) {
        if text.equal_ignore_ascii_case(source, variant.name) {
            return variant.value;
        }
    }
    return .error(.unknown_level);
};

pub const Level.format := fn(level: *Level, out: *mut io.Writer, options: text.Options) -> Result(void, errors.Error) {
    _ = options;
    out.write(meta.type_info(Level).variants[meta.enum_value(*level)].name)!;
};

/// A field's value with the type it keeps in JSON and OTLP. Every other type is the text `{x}` prints for it.
pub const Value := union {
    text: String;
    signed: s64;
    unsigned: u64;
    float: f64;
    boolean: b8;
};

pub const Field := struct {
    name: String = "";
    value: Value = .boolean(false);
};

/// One thing that was logged. What it points at holds until the call that logged it returns.
pub const Record := struct {
    level: Level;
    message: String;
    fields: Slice(*Field) = .{};
    site: meta.Location;
    /// The function that logged it.
    function: String;
    /// The time of day and the time since the start.
    at: time.Instant;
    elapsed: time.Duration;
    thread: u32;
    thread_name: String;
    /// What the thread said it works on, `tag_set`.
    tag: String;
    /// The request or job it belongs to, here or on another machine.
    parent: ?tracing.Parent;
    /// The fields as text, each with a space before it, rendered once by `record_write` for every exporter that shows
    /// text. Empty where nobody did, as in a record made by hand: `Record.fields_view` then renders them.
    fields_text: String = "";
};

/// The fields as ` name=value` each. The rendering that `record_write` made, else a new one in `context.temporary`.
const Record.fields_view := fn(record: *Record) -> String {
    if record.fields_text.count > 0 or record.fields.count == 0 {
        return record.fields_text;
    }
    return fields_render(record.fields);
};

/// What there is no memory for is missing from the text.
const fields_render := fn(fields: Slice(*Field)) -> String {
    let mut rendered := text.Buffer.create(context.temporary);
    for field in fields {
        _ = rendered.write(f" {*field}");
    }
    return rendered.view();
};

// The calls. Each is a macro, so what the level drops costs one load and one comparison. A library that logs what its
// caller did passes the caller's place as `site`.

pub const trace := fn(
    $message: meta.Code,
    $fields: meta.Code = quote { .{} },
    $site: meta.Code = quote { meta.caller() },
) -> meta.Code {
    return quote { at(.trace, $message, $fields, $site) };
};

pub const debug := fn(
    $message: meta.Code,
    $fields: meta.Code = quote { .{} },
    $site: meta.Code = quote { meta.caller() },
) -> meta.Code {
    return quote { at(.debug, $message, $fields, $site) };
};

pub const info := fn(
    $message: meta.Code,
    $fields: meta.Code = quote { .{} },
    $site: meta.Code = quote { meta.caller() },
) -> meta.Code {
    return quote { at(.info, $message, $fields, $site) };
};

pub const warn := fn(
    $message: meta.Code,
    $fields: meta.Code = quote { .{} },
    $site: meta.Code = quote { meta.caller() },
) -> meta.Code {
    return quote { at(.warn, $message, $fields, $site) };
};

pub const error := fn(
    $message: meta.Code,
    $fields: meta.Code = quote { .{} },
    $site: meta.Code = quote { meta.caller() },
) -> meta.Code {
    return quote { at(.error, $message, $fields, $site) };
};

/// Logs at a level known only at run time.
pub const at := fn(
    $level: meta.Code,
    $message: meta.Code,
    $fields: meta.Code = quote { .{} },
    $site: meta.Code = quote { meta.caller() },
) -> meta.Code {
    return quote {
        if is_enabled($level) {
            record_write($level, $message, $fields, meta.function().name, $site);
        }
    };
};

/// Whether a record of this level made here would go anywhere: `if log.is_enabled(.debug) { ... }` around the work a
/// record needs.
pub const is_enabled := fn(level: Level, site: meta.Location = meta.caller()) -> b8 {
    let levels := context.logger.levels;
    if meta.enum_value(level) < levels.lowest.load(.relaxed) {
        return false;
    }
    return thread.looking(
        fn[levels, level, site]() meta.enum_value(level) >= levels.highest.load(.relaxed)
            or meta.enum_value(level) >= meta.enum_value(levels.level_of(site.file)),
    );
};

pub const record_write := fn(
    level: Level,
    message: String,
    fields: $F,
    function: String,
    site: meta.Location = meta.caller(),
)
requires meta.fields(F).count <= FIELDS_MAX
{
    // The clock, a field's `format` and the exporters too, so that a simulated run is the same at every level. What the
    // caller's own message and fields call is not in it: that may wait for a lock, whose holder needs its turn.
    with context.thread.is_looking = true {
        let mark := context.temporary.scope_begin();
        defer context.temporary.scope_end(mark);
        let mut list: Field[FIELDS_MAX] = .{};
        let mut used: u64 = 0;
        unroll for field in meta.fields(F) {
            list[used] = .{ name = field.name, value = value_of(&meta.field_get(fields, field)) };
            used += 1;
        }
        let mut record: Record = .{
            level,
            message,
            fields = list[..used],
            site,
            function,
            at = context.clock.now(),
            elapsed = context.clock.elapsed(),
            thread = context.thread.index,
            thread_name = context.thread.name,
            tag = context.log.tag(),
            parent = context.tracing.parent,
        };
        // Once for the ring, the trace and every exporter.
        record.fields_text = fields_render(record.fields);
        context.log.keep(&record);
        if tracing.is_capturing() {
            let mut line := text.Buffer.create(context.temporary);
            // What there is no memory for is missing from the trace alone.
            _ = line.write(message);
            _ = line.write(record.fields_text);
            tracing.log_add(meta.enum_value(level), line.view(), message.count);
        }
        // What an exporter does may log in turn, and would do so for ever.
        if not context.log.is_exporting {
            let made := &record;
            exporting(fn[made]() context.logger.write(made));
        }
    }
};

/// Runs what writes records out. What it logs itself stays in the thread's ring, since it may hold an exporter's lock.
const exporting := fn($body: fn()) {
    with context.thread.is_looking = true {
        with context.log.is_exporting = true {
            body();
        }
    }
};

/// Takes an exporter's lock, for a thread that crashed only when it is free, since its holder stands still for good.
/// Says what is not written then.
const lock_taken := fn(lock: *thread.Lock, what: String) -> b8 {
    if not crash.is_crashing() {
        lock.acquire();
        return true;
    }
    if lock.acquire_now() {
        return true;
    }
    crash.left_out(what);
    return false;
};

/// `body` with a lock that is held for a few instructions.
const locked := fn(lock: *thread.SpinLock, $body: fn() -> $R) -> R {
    with context.thread.is_looking = true {
        lock.acquire();
        defer lock.release();
        return body();
    }
};

const value_of := fn(item: *$T) -> Value {
    if meta.holds_secret(T) {
        return .text(text_value.REDACTED);
    } else if T == String {
        return .text(*item);
    } else if T == b8 {
        return .boolean(*item);
    } else if T == f64 or T == f32 {
        return .float(convert.round_nearest(f64, *item));
    } else if meta.kind(T) is .integer {
        if let .some(unsigned) := convert.checked(u64, *item) {
            return .unsigned(unsigned);
        }
        if let .some(signed) := convert.checked(s64, *item) {
            return .signed(signed);
        }
    }
    return .text(f"{*item}");
};

/// Adds to a total: requests served, bytes sent.
pub const count := fn($name: String, amount: u64) {
    if not context.log.is_exporting {
        with context.thread.is_looking = true {
            context.live.metric_record(name, .count, amount, 0.0);
            if tracing.is_capturing() {
                tracing.counter_add(name, convert.round_nearest(f64, context.live.metric_total(name)));
            }
        }
    }
};

/// Sets a number that goes up and down: a queue's length, a temperature.
pub const gauge := fn($name: String, value: $T)
requires T: Numeric
{
    if not context.log.is_exporting {
        with context.thread.is_looking = true {
            context.live.metric_record(name, .gauge, 0, convert.round_nearest(f64, value));
            tracing.counter_add(name, convert.round_nearest(f64, value));
        }
    }
};

/// Records one of many values whose spread matters: how long a request took.
pub const histogram := fn($name: String, value: $T)
requires T: Numeric
{
    if not context.log.is_exporting {
        with context.thread.is_looking = true {
            context.live.metric_record(name, .histogram, 0, convert.round_nearest(f64, value));
        }
    }
};

// What each thread keeps.

/// The thread's last records, which a crash report prints. A record is kept whether or not an exporter took it.
#context.Field.{ name = "log" }
pub const Thread := struct {
    lines: Line[RING_RECORDS] = .{};
    /// How many were ever kept.
    lines_count: atomic.Atomic(u64) = .{};
    /// One more while a line is being written, over the oldest.
    lines_begun: atomic.Atomic(u64) = .{};
    tag_bytes: u8[TAG_BYTES_MAX] = .{};
    tag_count: u64 = 0;
    is_exporting: b8 = false;
};

/// A record as the ring keeps it: its text, cut where it does not fit.
pub const Line := struct {
    level: Level = .trace;
    site: meta.Location = errors.NOWHERE;
    elapsed: time.Duration = .{};
    bytes: u8[RING_BYTES_MAX] = .{};
    count: u64 = 0;
    is_cut: b8 = false;
};

pub const Line.words := fn(line: *Line) -> String {
    return .{ start = &line.bytes[0], count = line.count };
};

/// `1.5s warn read failed path=notes.txt code=5 (src/main.nl:12)`
pub const Line.format := fn(line: *Line, out: *mut io.Writer, options: text.Options) -> Result(void, errors.Error) {
    _ = options;
    out.write(f"{line.elapsed} {line.level} ")!;
    text.plain_write(out, line.words(), false)!;
    if line.is_cut {
        out.write(" ...")!;
    }
    out.write(f" ({line.site.file}:{line.site.line})")!;
};

const Thread.keep := fn(kept: *mut Thread, record: *Record) {
    let made := kept.lines_count.load(.relaxed);
    // Before the first byte, so that a crash in the middle of it knows which line is half written.
    _ = kept.lines_begun.exchange(made + 1, .acquire);
    kept.lines[made % RING_RECORDS].fill(record);
    kept.lines_count.store(made + 1, .release);
};

const Line.fill := fn(line: *mut Line, record: *Record) {
    line.level = record.level;
    line.site = record.site;
    line.elapsed = record.elapsed;
    line.count = 0;
    line.is_cut = false;
    line.append(record.message);
    line.append(record.fields_view());
};

const Line.append := fn(line: *mut Line, part: String) {
    let kept := text.truncate(part, RING_BYTES_MAX - line.count).bytes();
    line.is_cut = line.is_cut or kept.count < part.count;
    storage.copy(line.bytes[line.count .. line.count + kept.count], kept);
    line.count += kept.count;
};

/// The thread's last records, the oldest first. Those of another thread only while it stands still.
pub const Thread.recent := fn(kept: *Thread) -> Recent {
    let begun := kept.lines_begun.load(.acquire);
    let first := if begun > RING_RECORDS { begun - RING_RECORDS } else { 0 };
    return .{ kept, next_index = first };
};

pub const Recent := struct {
    kept: *Thread;
    next_index: u64;
};

pub const Recent.Item := *Line;

pub const Recent.next := fn(recent: *mut Recent) -> ?*Line {
    if recent.next_index >= recent.kept.lines_count.load(.acquire) {
        return .none;
    }
    recent.next_index += 1;
    return .some(&recent.kept.lines[(recent.next_index - 1) % RING_RECORDS]);
};

pub const Thread.tag := fn(kept: *Thread) -> String {
    return .{ start = &kept.tag_bytes[0], count = kept.tag_count };
};

/// Names what the thread works on, on every record it makes from now on; `""` takes it away.
pub const tag_set := fn(name: String) {
    let kept := text.truncate(name, TAG_BYTES_MAX).bytes();
    for index in 0 .. kept.count {
        context.log.tag_bytes[index] = kept[index];
    }
    context.log.tag_count = kept.count;
};

// Levels.

/// What is logged, one for the program unless a `with` gives another. Any thread may change it.
@synchronizes
pub const Levels := struct {
    /// The least of all levels below, so most records are dropped after one load.
    lowest: atomic.Atomic(u8) = .{ value = meta.enum_value(Level.info) };
    /// The highest of them, from which on every record is wanted, so only what lies between is looked up.
    highest: atomic.Atomic(u8) = .{ value = meta.enum_value(Level.error) };
    lock: thread.SpinLock = .{};
    level: Level = .info;
    filters: Filter[FILTERS_MAX] = .{};
    filters_count: u64 = 0;
    /// One more at every `set`, so that a level kept in `cells` is known to be old. From 1, since an empty cell holds 0.
    epoch: atomic.Atomic(u32) = .{ value = 1 };
    /// What `level_of` found for the paths it was asked, by the hash of the path.
    cells: LevelCell[LEVEL_CELLS] = .{};
};

/// How many paths `level_of` remembers the level of, which are the source files that log between `lowest` and `highest`.
const LEVEL_CELLS: u64 = 128;

/// One path's level as of one epoch, read without a lock. The version is odd while a writer, which holds
/// `Levels.lock`, changes the cell, and a reader that finds it odd or changed asks again under the lock.
const LevelCell := struct {
    version: atomic.Atomic(u32) = .{};
    /// `hash.of` of the path, which a path of another name does not share in any run that matters.
    hash: atomic.Atomic(u64) = .{};
    /// The epoch in the upper bits and the level's number in the lowest eight.
    found: atomic.Atomic(u64) = .{};
};

const Filter := struct {
    bytes: u8[FILTER_BYTES_MAX] = .{};
    count: u64 = 0;
    level: Level = .info;
};

const Filter.module := fn(filter: *Filter) -> String {
    return .{ start = &filter.bytes[0], count = filter.count };
};

/// What `Levels.set` could not read, each at its byte.
pub const LevelsError := union {
    unknown_level: u64;
    /// Empty or longer than `FILTER_BYTES_MAX`.
    invalid_module: u64;
    /// The level for all other modules stands twice.
    repeated_level: u64;
    too_many_filters;
};

/// Reads `info,net=debug,std/file=trace`: a level for all, and one for each module named, both optional. A module is
/// any whole part of the path of a source file, `net` or `src/net` for `src/net/server.nl`; the longest one that fits
/// counts. Nothing changes when any of it cannot be read.
pub const Levels.set := fn(levels: *Levels, source: String) -> Result(void, LevelsError) {
    let mut level: ?Level = .none;
    let mut filters: Filter[FILTERS_MAX] = .{};
    let mut filters_count: u64 = 0;
    let mut start: u64 = 0;
    for part in text.split(source, ',') {
        let place := start;
        start += part.count + 1;
        let entry := text.trim(part);
        if entry.count == 0 {
            continue;
        }
        let .some((name, level_name)) := text.cut(entry, '=') else {
            if level is .some {
                return .error(.repeated_level(place));
            }
            let .value(parsed) := Level.parse(entry) else {
                return .error(.unknown_level(place));
            };
            level = .some(parsed);
            continue;
        };
        let module := text.trim(name);
        if module.count == 0 or module.count > FILTER_BYTES_MAX {
            return .error(.invalid_module(place));
        }
        let .value(parsed) := Level.parse(text.trim(level_name)) else {
            return .error(.unknown_level(place + name.count + 1));
        };
        if filters_count == FILTERS_MAX {
            return .error(.too_many_filters);
        }
        filters[filters_count] = .{ count = module.count, level = parsed };
        for index in 0 .. module.count {
            filters[filters_count].bytes[index] = module.bytes()[index];
        }
        filters_count += 1;
    }

    let general := level.or(.info);
    let mut lowest := meta.enum_value(general);
    let mut highest := lowest;
    for index in 0 .. filters_count {
        lowest = math.min(lowest, meta.enum_value(filters[index].level));
        highest = math.max(highest, meta.enum_value(filters[index].level));
    }
    let wanted := &filters;
    locked(
        &levels.lock,
        fn[levels, general, wanted, filters_count, lowest, highest]() {
            levels.level = general;
            levels.filters = *wanted;
            levels.filters_count = filters_count;
            levels.lowest.store(lowest, .relaxed);
            levels.highest.store(highest, .relaxed);
            _ = levels.epoch.add(1, .release);
        },
    );
};

/// The levels as `set` reads them.
pub const Levels.format := fn(
    levels: *Levels,
    out: *mut io.Writer,
    options: text.Options,
) -> Result(void, errors.Error) {
    _ = options;
    // A copy, so that nothing is written while the lock is held.
    let (level, filters, filters_count) := locked(
        &levels.lock,
        fn[levels]() (levels.level, levels.filters, levels.filters_count),
    );
    out.write(f"{level}")!;
    for index in 0 .. filters_count {
        out.write(f",{filters[index].module()}={filters[index].level}")!;
    }
};

/// The level a source file logs from. What `set` last said is kept for each path, so that asking again takes no lock and
/// matches no filter.
pub const Levels.level_of := fn(levels: *Levels, path: String) -> Level {
    let epoch := levels.epoch.load(.acquire);
    if let .some(kept) := levels.cell_read(path, epoch) {
        return kept;
    }
    return locked(&levels.lock, fn[levels, path]() levels.level_remember(path));
};

const Levels.cell_read := fn(levels: *Levels, path: String, epoch: u32) -> ?Level {
    let hash := hash.of(path);
    let cell := &levels.cells[hash % LEVEL_CELLS];
    let before := cell.version.load(.acquire);
    let kept_hash := cell.hash.load(.acquire);
    let found := cell.found.load(.acquire);
    let after := cell.version.load(.acquire);
    if before % 2 == 1 or before != after {
        return .none;
    }
    if kept_hash != hash or (found >> 8) != u64.(epoch) {
        return .none;
    }
    return .some(level_numbered(found & 0xFF));
};

/// The lock is held: finds the level and keeps it in the path's cell.
const Levels.level_remember := fn(levels: *Levels, path: String) -> Level {
    let level := levels.level_find(path);
    let hash := hash.of(path);
    let cell := &levels.cells[hash % LEVEL_CELLS];
    _ = cell.version.add(1, .acquire_release);
    cell.hash.store(hash, .relaxed);
    cell.found.store((u64.(levels.epoch.load(.relaxed)) << 8) | meta.enum_value(level), .relaxed);
    _ = cell.version.add(1, .release);
    return level;
};

const level_numbered := fn(number: u64) -> Level {
    unroll for variant in meta.variants(Level) {
        if meta.enum_value(variant.value) == number {
            return variant.value;
        }
    }
    return .error;
};

/// The lock is held.
const Levels.level_find := fn(levels: *Levels, path: String) -> Level {
    let mut level := levels.level;
    let mut longest: u64 = 0;
    for index in 0 .. levels.filters_count {
        let filter := &levels.filters[index];
        if filter.count > longest and module_contains(filter.module(), path) {
            level = filter.level;
            longest = filter.count;
        }
    }
    return level;
};

/// Whether `module` is a run of whole parts of `path`, whose last part counts without its extension.
const module_contains := fn(module: String, path: String) -> b8 {
    let whole := text.strip_suffix(path, ".nl").or(path).bytes();
    let wanted := module.bytes();
    if wanted.count > whole.count {
        return false;
    }
    for start in 0 ..= whole.count - wanted.count {
        let end := start + wanted.count;
        let is_bounded := (start == 0 or whole[start - 1] == '/') and (end == whole.count or whole[end] == '/');
        if is_bounded and text.equal_ignore_ascii_case(whole[start .. end], wanted) {
            return true;
        }
    }
    return false;
};

// Exporters.

/// Where records go, `context.logger`. An exporter makes one that knows its own state and the logger it wraps.
@synchronizes
pub const Logger := struct {
    write: fn(logger: *mut Logger, record: *Record);
    /// Writes out what an exporter still holds.
    flush: fn(logger: *mut Logger);
    levels: *Levels;
    /// The exporter this belongs to.
    state: meta.Any;
    /// The logger this one wraps, which gets every record too.
    inner: ?*mut Logger = .none;
};

const pass_on := fn(logger: *mut Logger, record: *Record) {
    if let .some(inner) := logger.inner {
        inner.write(record);
    }
};

const flush_on := fn(logger: *mut Logger) {
    if let .some(inner) := logger.inner {
        inner.flush();
    }
};

/// The exporter whose logger is running, which is of that type since it made the logger itself.
const owner := fn(E: type, logger: *mut Logger) -> *E {
    let .some(exporter) := meta.cast(E, logger.state) else {
        unreachable();
    };
    return exporter;
};

/// Writes out what every exporter still holds. An exit and a crash do so too.
pub const flush := fn() {
    exporting(fn() context.logger.flush());
};

const RECORDS: u64 = 0;
const BYTES: u64 = 1;
const DROPPED: u64 = 2;

const EXPORTER: live.Kind = .{
    name = "log exporter",
    numbers = .{ .{ name = "records" }, .{ name = "written", unit = .bytes }, .{ name = "dropped" } },
};

pub const Shape := enum u8 {
    text;
    /// One object a line.
    json;
};

// The terminal.

pub const ConsoleOptions := struct {
    shape: Shape = .text;
    stream: terminal.Stream = .error_output;
    /// `.none` asks `terminal.color`, which knows `NO_COLOR` and `FORCE_COLOR`.
    has_color: ?b8 = .none;
    /// Shows the function a record comes from and its trace, too.
    is_verbose: b8 = false;
    /// The zone of the times it shows, UTC by itself.
    zone: zones.Zone = .{};
};

/// How much a console holds back while something else draws on the terminal.
const HELD_BYTES_MAX: u64 = 16384;

/// The exporter every program starts with.
@synchronizes
pub const Console := struct {
    options: ConsoleOptions;
    own_logger: Logger;
    object: live.Object = .{};
    lock: thread.SpinLock = .{};
    has_color: b8 = false;
    is_silent: b8 = false;
    is_holding: b8 = false;
    held: u8[HELD_BYTES_MAX] = .{};
    held_count: u64 = 0;
    held_dropped_count: u64 = 0;
};

/// Sets up a console in place, since its logger points to it. It wraps nothing.
pub const Console.open := fn(
    console: *mut Console,
    levels: *Levels,
    options: ConsoleOptions = .{},
    site: meta.Location = meta.caller(),
) {
    let has_color := switch options.has_color {
        case .some(chosen): { chosen };
        case .none: { terminal.color(options.stream) };
    };
    *console = .{
        options,
        own_logger = .{ write = console_write, flush = flush_on, levels, state = meta.any(console) },
        object = context.live.open(&EXPORTER, "console", site),
        has_color = has_color and options.shape == .text,
    };
};

#resource.Release
pub const Console.close := fn(console: *mut Console, site: meta.Location = meta.caller()) {
    console.release();
    context.live.close(console.object, site);
};

pub const Console.logger := fn(console: *mut Console) -> *mut Logger {
    return &mut console.own_logger;
};

/// Stops writing to the terminal, or starts again. The records still go to the other exporters.
pub const Console.silence := fn(console: *Console, is_silent: b8) {
    locked(&console.lock, fn[console, is_silent]() { console.is_silent = is_silent; });
};

/// Keeps lines back until `release`, while a program draws on the terminal itself.
pub const Console.hold := fn(console: *Console) {
    locked(&console.lock, fn[console]() { console.is_holding = true; });
};

/// Writes what was held back, and how many lines there was no room for.
pub const Console.release := fn(console: *Console) {
    let (held, held_count, dropped_count) := locked(
        &console.lock,
        fn[console]() {
            let taken := (console.held, console.held_count, console.held_dropped_count);
            console.is_holding = false;
            console.held_count = 0;
            console.held_dropped_count = 0;
            return taken;
        },
    );
    if held_count > 0 {
        console.stream_write(.{ start = &held[0], count = held_count });
    }
    if dropped_count > 0 {
        console.stream_write(f"{dropped_count} log lines were dropped while the terminal was in use\n");
    }
};

const Console.stream_write := fn(console: *Console, line: String) {
    if io.line_send(console.options.stream, line) is .error {
        // A terminal that is gone has nobody left to tell, but the list still says so.
        context.live.failed(console.object, "the stream takes no more");
        context.live.add(console.object, DROPPED);
        return;
    }
    context.live.add(console.object, BYTES, line.count);
};

const console_write := fn(logger: *mut Logger, record: *Record) {
    let console := owner(Console, logger);
    defer pass_on(logger, record);
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    context.live.add(console.object, RECORDS);
    let line := switch console.options.shape {
        case .json: { f"{record.json()}\n" };
        case .text: { f"{Shown.{ console, record }}\n" };
    };

    console.lock.acquire();
    let is_held := console.is_holding;
    let is_silent := console.is_silent;
    if is_held and not is_silent {
        if console.held_count + line.count > HELD_BYTES_MAX {
            console.held_dropped_count += 1;
            context.live.add(console.object, DROPPED);
        } else {
            storage.copy(console.held[console.held_count .. console.held_count + line.count], line.bytes());
            console.held_count += line.count;
        }
    }
    console.lock.release();
    if not is_held and not is_silent {
        console.stream_write(line);
    }
};

const Shown := struct {
    console: *Console;
    record: *Record;
};

const DIM := "\x1b[2m";
const RESET := "\x1b[0m";

const Level.color := fn(level: Level) -> String {
    return switch level {
        case .trace: { DIM };
        case .debug: { "\x1b[36m" };
        case .info: { "\x1b[32m" };
        case .warn: { "\x1b[33m" };
        case .error: { "\x1b[31m" };
    };
};

/// `14:03:11 warn  net/server   [job 7] read failed path=notes.txt code=5  src/net/server.nl:12`
const Shown.format := fn(shown: *Shown, out: *mut io.Writer, options: text.Options) -> Result(void, errors.Error) {
    _ = options;
    let record := shown.record;
    let settings := &shown.console.options;
    let has_color := shown.console.has_color;
    let (dim, reset) := if has_color { (DIM, RESET) } else { ("", "") };
    let color := if has_color { record.level.color() } else { "" };
    let clock := settings.zone.local(record.at).civil.time.to_second();
    let level_name := f"{record.level}";
    out.write(f"{dim}{clock}{reset} {color}{level_name:<5}{reset} {module_of(record.site.file):<12} ")!;
    if record.tag.count > 0 {
        out.write("[")!;
        text.plain_write(out, record.tag, false)!;
        out.write("] ")!;
    }
    text.plain_write(out, record.message, false)!;
    out.write(record.fields_view())!;
    out.write(f"  {dim}{record.site.file}:{record.site.line}")!;
    if settings.is_verbose {
        out.write(f" {record.function}")!;
        if let .some(parent) := record.parent {
            out.write(f" trace {parent.trace_id}")!;
        }
    }
    out.write(reset)!;
};

/// `net/server` for `src/net/server.nl`.
const module_of := fn(path: String) -> String {
    let stem := text.strip_suffix(path, ".nl").or(path);
    return text.strip_prefix(stem, "src/").or(stem);
};

/// The plain line, without time or colour: `warn read failed path=notes.txt code=5 (src/net/server.nl:12)`.
pub const Record.format := fn(
    record: *Record,
    out: *mut io.Writer,
    options: text.Options,
) -> Result(void, errors.Error) {
    _ = options;
    out.write(f"{record.level} ")!;
    text.plain_write(out, record.message, false)!;
    out.write(record.fields_view())!;
    out.write(f" ({record.site.file}:{record.site.line})")!;
};

/// `key=value`, a text in quotes when it is empty or holds a space, `=`, `"` or what a terminal would obey, as
/// `io.print_fields` writes it, R-209.
pub const Field.format := fn(field: *Field, out: *mut io.Writer, options: text.Options) -> Result(void, errors.Error) {
    _ = options;
    out.write(field.name)!;
    out.write("=")!;
    switch field.value {
        case .text(words): {
            let mut is_plain := words.count > 0;
            for character in words {
                let is_marked := character == ' ' or character == '=' or character == '"';
                is_plain = is_plain and not is_marked and not text.is_unprintable(character.value());
            }
            text.plain_write(out, words, not is_plain)!;
        };
        case .signed(number): { out.write(f"{number}")!; };
        case .unsigned(number): { out.write(f"{number}")!; };
        case .float(number): { out.write(f"{number}")!; };
        case .boolean(is_set): { out.write(f"{is_set}")!; };
    }
};

// JSON.

/// A record that prints as one JSON object.
pub const Json := struct {
    record: *Record;
};

pub const Record.json := fn(record: *Record) -> Json {
    return .{ record };
};

/// `{"time":"2026-09-20T14:03:11Z","level":"warn",...,"message":"read failed","fields":{"code":5}}`
pub const Json.format := fn(json: *Json, out: *mut io.Writer, options: text.Options) -> Result(void, errors.Error) {
    _ = options;
    let record := json.record;
    out.write(f"{{\"time\":\"{record.at}\",\"elapsed_ns\":{record.elapsed.nanoseconds()}")!;
    out.write(f",\"level\":\"{record.level}\",\"function\":")!;
    json_text_write(out, record.function)!;
    out.write(",\"file\":")!;
    json_text_write(out, record.site.file)!;
    out.write(f",\"line\":{record.site.line},\"column\":{record.site.column},\"thread\":{record.thread}")!;
    out.write(",\"thread_name\":")!;
    json_text_write(out, record.thread_name)!;
    if record.tag.count > 0 {
        out.write(",\"tag\":")!;
        json_text_write(out, record.tag)!;
    }
    if let .some(parent) := record.parent {
        out.write(f",\"trace_id\":\"{parent.trace_id}\",\"span_id\":\"{parent.span_id}\"")!;
    }
    out.write(",\"message\":")!;
    json_text_write(out, record.message)!;
    if record.fields.count > 0 {
        out.write(",\"fields\":{")!;
        for index in 0 .. record.fields.count {
            if index > 0 {
                out.write(",")!;
            }
            json_text_write(out, record.fields[index].name)!;
            out.write(":")!;
            json_value_write(out, &record.fields[index].value)!;
        }
        out.write("}")!;
    }
    out.write("}")!;
};

const json_value_write := fn(out: *mut io.Writer, item: *Value) -> Result(void, errors.Error) {
    switch *item {
        case .text(words): { json_text_write(out, words)!; };
        case .signed(number): { out.write(f"{number}")!; };
        case .unsigned(number): { out.write(f"{number}")!; };
        // JSON has no word for infinity or for what is no number.
        case .float(number): { out.write(if number - number == 0.0 { f"{number}" } else { "null" })!; };
        case .boolean(is_set): { out.write(f"{is_set}")!; };
    }
};

/// A text that prints as JSON writes it, in quotes. `std/trace` writes its names so, too.
pub const JsonText := struct {
    words: String;
};

pub const JsonText.format := fn(
    shown: *JsonText,
    out: *mut io.Writer,
    options: text.Options,
) -> Result(void, errors.Error) {
    _ = options;
    json_text_write(out, shown.words)!;
};

const json_text_write := fn(out: *mut io.Writer, words: String) -> Result(void, errors.Error) {
    out.write("\"")!;
    let bytes := words.bytes();
    let mut start: u64 = 0;
    for index in 0 .. bytes.count {
        let byte := bytes[index];
        if byte >= 0x20 and byte != '"' and byte != '\\' {
            continue;
        }
        out.write(bytes[start .. index])!;
        start = index + 1;
        let escaped := switch byte {
            case '"': { "\\\"" };
            case '\\': { "\\\\" };
            case '\n': { "\\n" };
            case '\r': { "\\r" };
            case '\t': { "\\t" };
            case _: { f"\\u{byte:0>4x}" };
        };
        out.write(escaped)!;
    }
    out.write(bytes[start .. bytes.count])!;
    out.write("\"")!;
};

// Files.

pub const FilesOptions := struct {
    /// One file for each day, `2026-09-20.log` by the date in UTC, in a directory made when it is missing.
    directory: String;
    shape: Shape = .text;
    /// How many files are kept, today's among them, and how much they may hold together. Whenever a day begins, the
    /// oldest ones past either go.
    files_kept: u32 = 14;
    bytes_kept: u64 = 1073741824;
    /// Records from here on are written at once, the others when the buffer is full or at a `flush`.
    flushed_from: Level = .warn;
    /// Or with the first record that comes this long after the oldest one that waits.
    held_most: time.Duration = time.seconds(5);
};

const FILE_BUFFER_BYTES: u64 = 8192;

/// How long a day's file that could not be opened is left alone, its records being dropped meanwhile.
const FILE_RETRY_WAIT: time.Duration = time.seconds(1);

/// Writes records into a directory, readable by the user alone.
@synchronizes
pub const Files := struct {
    options: FilesOptions;
    own_logger: Logger;
    object: live.Object = .{};
    /// Guards the buffer and the day. A record is written to the buffer under it, and the buffer is written to the file
    /// without it: whoever flushes takes `write_lock` before it lets go of this one, so the file keeps the order.
    lock: thread.Lock = .{};
    /// Guards `opened` and `writing`, and is taken only after `lock`, never before.
    write_lock: thread.Lock = .{};
    /// `.none` while the day's file could not be opened; the next record after `retry_after` tries again.
    opened: ?file.File = .none;
    day: time.Date = .{};
    buffer: u8[FILE_BUFFER_BYTES] = .{};
    buffer_count: u64 = 0;
    /// When the oldest record in the buffer was made, by the time since the start.
    buffer_since: time.Duration = .{};
    /// What is on its way to the file: a full buffer, and the record that came with it.
    writing: u8[FILE_BUFFER_BYTES * 2] = .{};
    /// The time since the start before which a file that could not be opened is not tried again.
    retry_after: time.Duration = .{};
};

/// Sets up the exporter in place and opens today's file. It wraps `context.logger`.
pub const Files.open := fn(
    files: *mut Files,
    options: FilesOptions,
    site: meta.Location = meta.caller(),
) -> Result(void, file.Error) {
    let wrapped := context.logger;
    file.Directory.create(options.directory, .{ is_private = true })!;
    *files = .{
        options,
        own_logger = .{
            write = files_write,
            flush = files_flush,
            levels = wrapped.levels,
            state = meta.any(files),
            inner = .some(wrapped),
        },
        lock = thread.Lock.create("log files"),
        write_lock = thread.Lock.create("log files write"),
        object = context.live.open(&EXPORTER, options.directory, site),
    };
    if let .error(failure) := files.day_open(context.clock.now().utc().date) {
        files.write_lock.destroy();
        files.lock.destroy();
        context.live.close(files.object, site);
        return .error(failure);
    }
};

#resource.Release
pub const Files.close := fn(files: *mut Files, site: meta.Location = meta.caller()) {
    if not context.live.close(files.object, site) {
        return;
    }
    // What a write that fails logs must not come back here, where the lock is held.
    exporting(
        fn[files]() {
            files.lock.acquire();
            files.write_lock.acquire();
            files.write_out();
            if let .some(opened) := &mut files.opened {
                opened.close();
            }
            files.opened = .none;
            files.write_lock.release();
            files.lock.release();
        },
    );
    files.write_lock.destroy();
    files.lock.destroy();
};

pub const Files.logger := fn(files: *mut Files) -> *mut Logger {
    return &mut files.own_logger;
};

const Files.day_open := fn(files: *Files, day: time.Date) -> Result(void, file.Error) {
    if let .some(opened) := &mut files.opened {
        opened.close();
    }
    files.opened = .none;
    let path := f"{files.options.directory}/{day}.log";
    let options: file.OpenOptions = .{ access = .write, creates = true, appends = true, permissions = 0o600 };
    files.opened = .some(file.File.open(path, options)!);
    files.day = day;
    files.old_remove(day);
};

/// A day's file, for `old_remove`.
const DayFile := struct {
    name: String;
    day: s64;
    size_bytes: u64;
    is_left: b8 = true;
};

/// Removes the files of the oldest days while there are more than the options keep, but never that of `today`, and
/// touches nothing whose name is no day's. No age counts, since a clock that is wrong for a moment would then remove
/// them all.
const Files.old_remove := fn(files: *Files, today: time.Date) {
    let directory := files.options.directory;
    let .value(listed) := file.Directory.open(directory, context.temporary) else {
        return;
    };
    let .value(room) := context.temporary.push_uninitialized(DayFile, listed.names.count) else {
        return;
    };
    let mut found: u64 = 0;
    let mut bytes: u64 = 0;
    for entry in listed.entries() {
        let .value(name) := entry else {
            continue;
        };
        let .some(stem) := text.strip_suffix(name, ".log") else {
            continue;
        };
        let .value(day) := time.Date.parse(stem) else {
            continue;
        };
        let path := f"{directory}/{name}";
        let size_bytes := if let .value(known) := file.information(path) { known.size_bytes } else { 0 };
        room[found] = .{ name, day = day.days(), size_bytes };
        found += 1;
        bytes += size_bytes;
    }

    let days := room[..found];
    let mut left := found;
    while left > files.options.files_kept or bytes > files.options.bytes_kept limit iterations found {
        let mut oldest: ?u64 = .none;
        for index in 0 .. found {
            if not days[index].is_left or days[index].day == today.days() {
                continue;
            }
            let is_older := if let .some(best) := oldest { days[index].day < days[best].day } else { true };
            oldest = if is_older { .some(index) } else { oldest };
        }
        let .some(index) := oldest else {
            return;
        };
        let old := &mut days[index];
        if file.remove(f"{directory}/{old.name}") is .error {
            context.live.failed(files.object, f"cannot remove the old {old.name}");
        }
        // Also one that stays, or a newer file would go in its place.
        old.is_left = false;
        left -= 1;
        bytes -= old.size_bytes;
    }
};

const files_write := fn(logger: *mut Logger, record: *Record) {
    let files := owner(Files, logger);
    defer pass_on(logger, record);
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let line := switch files.options.shape {
        case .json: { f"{record.json()}\n" };
        case .text: { f"{record.at} {*record}\n" };
    };
    if not lock_taken(&files.lock, "a record to the log files") {
        return;
    }
    let sent_count := files.line_keep(record, line);
    files.lock.release();
    if sent_count > 0 {
        files.bytes_write(files.writing[..sent_count]);
        files.write_lock.release();
    }
};

/// Puts the record's line into the buffer, with `lock` held. Returns how many bytes of `writing` are to go to the file
/// now, 0 for none: then the caller writes them without `lock`, and lets go of `write_lock` after them.
const Files.line_keep := fn(files: *Files, record: *Record, line: String) -> u64 {
    let mut day := record.at.utc().date;
    // Two threads around midnight would change files at every record. More than a day back is a clock that was wrong.
    if files.day.days() - day.days() == 1 {
        day = files.day;
    }
    context.live.add(files.object, RECORDS);
    if files.opened is .none and record.elapsed < files.retry_after {
        // The last try failed a moment ago, and trying at every record would only fail again.
        context.live.add(files.object, DROPPED);
        return 0;
    }
    if files.opened is .none or day != files.day {
        if not files.day_change(day, record.elapsed) {
            context.live.add(files.object, DROPPED);
            return 0;
        }
    }
    let is_full := files.buffer_count + line.count > FILE_BUFFER_BYTES;
    if line.count > FILE_BUFFER_BYTES {
        files.long_line_write(line);
        return 0;
    }
    let is_level_due := meta.enum_value(record.level) >= meta.enum_value(files.options.flushed_from);
    // A full buffer starts again, so it is not overdue.
    let is_overdue := not is_full and files.buffer_count > 0
        and record.elapsed - files.buffer_since >= files.options.held_most;
    if not (is_full or is_overdue or is_level_due) {
        files.buffer_append(record, line);
        return 0;
    }
    if not lock_taken(&files.write_lock, "a record to the log files") {
        // The file cannot be written, so the line waits for the next flush, and is lost where the buffer is full.
        if is_full {
            context.live.add(files.object, DROPPED);
        } else {
            files.buffer_append(record, line);
        }
        return 0;
    }
    let mut sent_count: u64 = 0;
    if is_full {
        storage.copy(files.writing[0 .. files.buffer_count], files.buffer[..files.buffer_count]);
        sent_count = files.buffer_count;
        files.buffer_count = 0;
    }
    files.buffer_append(record, line);
    if is_overdue or is_level_due {
        storage.copy(files.writing[sent_count .. sent_count + files.buffer_count], files.buffer[..files.buffer_count]);
        sent_count += files.buffer_count;
        files.buffer_count = 0;
    }
    if sent_count == 0 {
        files.write_lock.release();
    }
    return sent_count;
};

const Files.buffer_append := fn(files: *Files, record: *Record, line: String) {
    if files.buffer_count == 0 {
        files.buffer_since = record.elapsed;
    }
    storage.copy(files.buffer[files.buffer_count .. files.buffer_count + line.count], line.bytes());
    files.buffer_count += line.count;
};

/// With `lock` held: a line too long for the buffer goes to the file after what the buffer holds.
const Files.long_line_write := fn(files: *Files, line: String) {
    if not lock_taken(&files.write_lock, "a record to the log files") {
        context.live.add(files.object, DROPPED);
        return;
    }
    files.write_out();
    files.bytes_write(line.bytes());
    files.write_lock.release();
};

/// With `lock` held: writes what the buffer holds into the file of the day before, and opens the new one. Says whether
/// a file is open.
const Files.day_change := fn(files: *Files, day: time.Date, elapsed: time.Duration) -> b8 {
    if not lock_taken(&files.write_lock, "a record to the log files") {
        return false;
    }
    defer files.write_lock.release();
    files.write_out();
    if let .error(failure) := files.day_open(day) {
        context.live.failed(files.object, f"{failure}");
        files.retry_after = elapsed.add_saturate(FILE_RETRY_WAIT);
        return false;
    }
    return true;
};

const files_flush := fn(logger: *mut Logger) {
    let files := owner(Files, logger);
    defer flush_on(logger);
    if lock_taken(&files.lock, "the last lines of the log files") {
        if lock_taken(&files.write_lock, "the last lines of the log files") {
            // `flush` said so too, but anyone may call this.
            exporting(fn[files]() files.write_out());
            files.write_lock.release();
        }
        files.lock.release();
    }
};

/// Writes the buffer to the file, with both locks held.
const Files.write_out := fn(files: *Files) {
    let buffer_count := files.buffer_count;
    files.buffer_count = 0;
    if buffer_count > 0 {
        files.bytes_write(files.buffer[..buffer_count]);
    }
};

/// What cannot be written is lost, counted by its lines.
const Files.bytes_write := fn(files: *Files, bytes: Slice(*u8)) {
    let mut failure := "the day's file is not open";
    if let .some(opened) := &mut files.opened {
        switch opened.write(bytes) {
            case .value(_): {
                context.live.add(files.object, BYTES, bytes.count);
                return;
            };
            case .error(reason): { failure = f"{reason}"; };
        }
    }
    context.live.failed(files.object, failure);
    let mut lines: u64 = 0;
    for byte in bytes {
        lines += if *byte == '\n' { 1 } else { 0 };
    }
    context.live.add(files.object, DROPPED, lines);
};

// In memory.

/// The last records of all threads, for whoever looks into the running program: its control socket, R-353, or a console
/// drawn in its window.
@synchronizes
pub const History := struct {
    own_logger: Logger;
    object: live.Object = .{};
    lock: thread.SpinLock = .{};
    entries: Slice(*mut HistoryEntry);
    /// How many were ever kept. An entry's number in that order is its `sequence`.
    entries_count: u64 = 0;
};

pub const HistoryEntry := struct {
    sequence: u64 = 0;
    at: time.Instant = .{};
    thread: u32 = 0;
    line: Line = .{};
};

/// Wraps `context.logger`.
pub const History.create := fn(
    memory: *mut arena.Arena,
    entries_max: u64 = 1024,
    site: meta.Location = meta.caller(),
) -> Result(*mut History, arena.OutOfMemory)
requires entries_max > 0
{
    let history := memory.push(History)!;
    let entries := memory.push_slice(HistoryEntry, entries_max)!;
    let wrapped := context.logger;
    *history = .{
        entries,
        own_logger = .{
            write = history_write,
            flush = flush_on,
            levels = wrapped.levels,
            state = meta.any(history),
            inner = .some(wrapped),
        },
        object = context.live.open(&EXPORTER, "history", site),
    };
    return history;
};

#resource.Release
pub const History.close := fn(history: *mut History, site: meta.Location = meta.caller()) {
    context.live.close(history.object, site);
};

pub const History.logger := fn(history: *mut History) -> *mut Logger {
    return &mut history.own_logger;
};

const history_write := fn(logger: *mut Logger, record: *Record) {
    let history := owner(History, logger);
    defer pass_on(logger, record);
    context.live.add(history.object, RECORDS);
    // From the record, since an exporter that logged meanwhile left another line last in the thread's ring.
    let mut line: Line = .{};
    line.fill(record);
    let filled := &line;
    locked(
        &history.lock,
        fn[history, record, filled]() {
            let sequence := history.entries_count;
            history.entries[sequence % history.entries.count] = .{
                sequence,
                at = record.at,
                thread = record.thread,
                line = *filled,
            };
            history.entries_count = sequence + 1;
        },
    );
};

/// The first entry from `sequence` on that is still kept, or `.none` when there is none yet. Reading goes on from its
/// `sequence + 1`; a gap says how many were overwritten.
pub const History.read := fn(history: *History, sequence: u64) -> ?HistoryEntry {
    return locked(
        &history.lock,
        fn[history, sequence]() -> ?HistoryEntry {
            let made := history.entries_count;
            let wanted := math.max(sequence, math.subtract_saturate(made, history.entries.count));
            return if wanted < made { .some(history.entries[wanted % history.entries.count]) } else { .none };
        },
    );
};

/// How many records a `Capture` keeps. Later ones are counted in `dropped_count`.
pub const CAPTURE_RECORDS_MAX: u64 = 65536;

/// Keeps every record whole, for a test to look at, the first `CAPTURE_RECORDS_MAX` of them. It wraps nothing, so
/// nothing is printed.
@synchronizes
pub const Capture := struct {
    own_logger: Logger;
    lock: thread.SpinLock = .{};
    /// Its own, since any thread may log while the caller pushes into the arena it gave.
    memory: *mut arena.Arena;
    records: Record[];
    /// Records there was no memory or room for.
    dropped_count: u64 = 0;
};

/// What it keeps goes back with what is pushed into `memory` now.
pub const Capture.create := fn(memory: *mut arena.Arena) -> Result(*mut Capture, arena.OutOfMemory) {
    let capture := memory.push(Capture)!;
    let child := memory.child()!;
    memory.adopt(child);
    *capture = .{
        own_logger = .{
            write = capture_write,
            flush = flush_on,
            levels = context.logger.levels,
            state = meta.any(capture),
        },
        memory = &mut child.memory,
        records = .create(&mut child.memory),
    };
    return capture;
};

pub const Capture.logger := fn(capture: *mut Capture) -> *mut Logger {
    return &mut capture.own_logger;
};

/// Drops every record, as in a capture just made, and keeps the memory it has. A test that runs many cases makes one
/// capture and empties it between them. What `captured` gave out before is gone.
pub const Capture.reset := fn(capture: *mut Capture) {
    locked(
        &capture.lock,
        fn[capture]() {
            capture.memory.reset();
            capture.records = .create(capture.memory);
            capture.dropped_count = 0;
        },
    );
};

const capture_write := fn(logger: *mut Logger, record: *Record) {
    let capture := owner(Capture, logger);
    defer pass_on(logger, record);
    locked(
        &capture.lock,
        fn[capture, record]() {
            // A check that fails in a loop logs for ever, and the first records tell all there is to tell.
            if capture.records.items.count >= CAPTURE_RECORDS_MAX or capture.keep(record) is .error {
                capture.dropped_count += 1;
            }
        },
    );
};

const Capture.keep := fn(capture: *Capture, record: *Record) -> Result(void, arena.OutOfMemory) {
    let memory := capture.memory;
    let fields := memory.copy(record.fields)!;
    for field in &mut fields {
        if let .text(words) := field.value {
            field.value = .text(words.copy(memory)!);
        }
    }
    let mut kept := *record;
    kept.message = record.message.copy(memory)!;
    kept.thread_name = record.thread_name.copy(memory)!;
    kept.tag = record.tag.copy(memory)!;
    kept.fields = fields;
    // Its text lives in the logging thread's temporary memory, and `Record.format` renders the fields again.
    kept.fields_text = "";
    capture.records.push(kept)!;
};

/// Hands every record to a function, for a marker in a timeline or a console that shows an error as it comes. It runs
/// on the thread that logged, so what it changes of `state` is the caller's to guard, and it waits for no other thread.
/// What it logs goes to the loggers inside and does not come back to it. Set as `context.defaults.logger` it gets the
/// records of the threads started later, too.
///
/// ```nya
/// let mut watch: log.Watch;
/// watch.open(marker_add, meta.any(&mut timeline));
/// with context.logger = watch.logger() { game_run(); }
/// ```
@synchronizes
pub const Watch := struct {
    own_logger: Logger;
    /// Gets the record as it stands, whose text and fields are gone once it returns.
    action: fn(state: meta.Any, record: *Record);
    state: meta.Any;
};

/// Wraps `context.logger`.
pub const Watch.open := fn(watch: *mut Watch, action: fn(state: meta.Any, record: *Record), state: meta.Any) {
    let wrapped := context.logger;
    *watch = .{
        action,
        state,
        own_logger = .{
            write = watch_write,
            flush = flush_on,
            levels = wrapped.levels,
            state = meta.any(watch),
            inner = .some(wrapped),
        },
    };
};

pub const Watch.logger := fn(watch: *mut Watch) -> *mut Logger {
    return &mut watch.own_logger;
};

const watch_write := fn(logger: *mut Logger, record: *Record) {
    let watch := owner(Watch, logger);
    defer pass_on(logger, record);
    let .some(inner) := logger.inner else {
        return;
    };
    // No exporter around holds its lock while it passes a record on, so what the action logs may be written.
    with context.logger = inner {
        with context.log.is_exporting = false {
            watch.action(watch.state, record);
        }
    }
};

/// The records the nearest `Capture` around the caller holds, none without one. A test runs inside one.
pub const captured := fn() -> Slice(*Record) {
    let mut logger := context.logger;
    loop limit none {
        if let .some(capture) := meta.cast(Capture, logger.state) {
            // One more may come at any time, but those that stand are never moved or changed, even when the list grows.
            return locked(&capture.lock, fn[capture]() capture.records.items);
        }
        let .some(inner) := logger.inner else {
            return .{};
        };
        logger = inner;
    }
};

// OpenTelemetry.

/// How many records go in one request, and how large it may become.
const OTLP_RECORDS_MAX: u64 = 512;
const OTLP_BYTES_MAX: u64 = 1048576;

pub const OtlpOptions := struct {
    /// `service.name`.
    service: String;
    /// Sends one request's body, `application/json` for the collector's `/v1/logs`. It crosses `context.network`, so in
    /// a simulation the requests are part of the run, unlike the records.
    send: fn(state: meta.Any, body: String) -> Result(void, errors.Error);
    state: meta.Any;
};

/// The request as it is sent: the head that `OtlpHead` writes, the records of one request with the commas between them,
/// and the tail. The head stands once at the start of `room` and the tail is written after the last record, so the body
/// is a slice of `room` and is never copied.
const Batch := struct {
    room: Slice(*mut u8);
    /// The bytes of the head, which the records follow.
    head_count: u64 = 0;
    bytes_count: u64 = 0;
    records_count: u64 = 0;
};

const OTLP_TAIL := "]}]}]}";

/// The least time between two requests that an error causes, so that a storm of errors waits for a slow collector once
/// a second instead of once for each error.
const OTLP_ERROR_NANOSECONDS: u64 = 1000000000;

const Batch.fits := fn(batch: *Batch, shown: String) -> b8 {
    let used := batch.head_count + batch.bytes_count + shown.count + 1 + OTLP_TAIL.count;
    return batch.records_count < OTLP_RECORDS_MAX and used <= batch.room.count;
};

const Batch.add := fn(batch: *mut Batch, shown: String) {
    if batch.records_count > 0 {
        batch.room[batch.head_count + batch.bytes_count] = ',';
        batch.bytes_count += 1;
    }
    let start := batch.head_count + batch.bytes_count;
    storage.copy(batch.room[start .. start + shown.count], shown.bytes());
    batch.bytes_count += shown.count;
    batch.records_count += 1;
};

/// The whole request, closed with its tail. The batch is full when `fits` says so, which leaves room for the tail.
const Batch.body := fn(batch: *mut Batch, ending: Slice(*u8)) -> String {
    let start := batch.head_count + batch.bytes_count;
    storage.copy(batch.room[start .. start + ending.count], ending);
    return .{ start = batch.room.start, count = start + ending.count };
};

/// Sends records to an OpenTelemetry collector as OTLP's JSON, many at a time: when a request is full, at an error, at
/// most once a second, and at a `flush`. The thread that fills a request sends it, while the others fill the next.
@synchronizes
pub const Otlp := struct {
    options: OtlpOptions;
    own_logger: Logger;
    object: live.Object = .{};
    lock: thread.Lock = .{};
    batches: Batch[2];
    /// Which of the two is being filled. The other is on its way while there is a `sender`, and otherwise empty.
    filling: u64 = 0;
    /// One more than the system's id of the thread that sends, 0 while none does. Set with the lock held.
    sender: atomic.Atomic(u64) = .{};
    /// One more than the time since the start of the last request an error caused, in nanoseconds, 0 for none.
    error_sent_at: atomic.Atomic(u64) = .{};
};

/// Sets up the exporter in place, with room for two requests, which is all it ever takes. It wraps `context.logger`.
pub const Otlp.open := fn(
    otlp: *mut Otlp,
    room: *mut arena.Arena,
    options: OtlpOptions,
    site: meta.Location = meta.caller(),
) -> Result(void, arena.OutOfMemory) {
    let wrapped := context.logger;
    let first := room.push_uninitialized(u8, OTLP_BYTES_MAX, site)!;
    let second := room.push_uninitialized(u8, OTLP_BYTES_MAX, site)!;
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let head := f"{OtlpHead.{ service = options.service }}";
    if head.count + OTLP_TAIL.count >= OTLP_BYTES_MAX {
        // A service name that leaves no room for a record.
        return .error(.out_of_memory);
    }
    storage.copy(first[..head.count], head.bytes());
    storage.copy(second[..head.count], head.bytes());
    *otlp = .{
        options,
        own_logger = .{
            write = otlp_write,
            flush = otlp_flush,
            levels = wrapped.levels,
            state = meta.any(otlp),
            inner = .some(wrapped),
        },
        lock = thread.Lock.create("log otlp"),
        object = context.live.open(&EXPORTER, "otlp", site),
        batches = .{ .{ room = first, head_count = head.count }, .{ room = second, head_count = head.count } },
    };
};

#resource.Release
pub const Otlp.close := fn(otlp: *mut Otlp, site: meta.Location = meta.caller()) {
    if not context.live.close(otlp.object, site) {
        return;
    }
    exporting(fn[otlp]() otlp.send_all());
    otlp.lock.destroy();
};

pub const Otlp.logger := fn(otlp: *mut Otlp) -> *mut Logger {
    return &mut otlp.own_logger;
};

const otlp_write := fn(logger: *mut Logger, record: *Record) {
    let otlp := owner(Otlp, logger);
    defer pass_on(logger, record);
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let shown := f"{OtlpRecord.{ record }}";
    if not lock_taken(&otlp.lock, "a record to the OpenTelemetry collector") {
        return;
    }
    context.live.add(otlp.object, RECORDS);
    let full := if otlp.batches[otlp.filling].fits(shown) { .none } else { otlp.batch_take() };
    let batch := &mut otlp.batches[otlp.filling];
    let is_kept := batch.fits(shown);
    if is_kept {
        batch.add(shown);
    }
    otlp.lock.release();
    if not is_kept {
        context.live.failed(otlp.object, "a record is too long, or two requests are full");
        context.live.add(otlp.object, DROPPED);
    }
    if let .some(ready) := full {
        otlp.batch_send(ready);
    }
    if record.level == .error and otlp.is_error_send_due(record.elapsed) {
        otlp.send_now();
    }
};

/// Whether an error may cause a request now, which it may once a second.
const Otlp.is_error_send_due := fn(otlp: *Otlp, elapsed: time.Duration) -> b8 {
    let now := convert.truncate(u64, elapsed.nanoseconds());
    let last := otlp.error_sent_at.load(.relaxed);
    if last != 0 and now < last - 1 + OTLP_ERROR_NANOSECONDS {
        return false;
    }
    otlp.error_sent_at.store(now + 1, .relaxed);
    return true;
};

const otlp_flush := fn(logger: *mut Logger) {
    let otlp := owner(Otlp, logger);
    // What `send` logs must not become a record to send.
    exporting(fn[otlp]() otlp.send_all());
    flush_on(logger);
};

/// The records so far, for the caller to send, and has the others fill the other batch. `.none` where there are none or
/// one is on its way already. The lock is held.
const Otlp.batch_take := fn(otlp: *Otlp) -> ?*mut Batch {
    let batch := &mut otlp.batches[otlp.filling];
    if batch.records_count == 0 or otlp.sender.load(.acquire) != 0 {
        return .none;
    }
    otlp.sender.store(thread.own_id() + 1, .relaxed);
    otlp.filling = 1 - otlp.filling;
    return .some(batch);
};

/// Sends what there is, unless a thread is sending: then it goes with the next request.
const Otlp.send_now := fn(otlp: *Otlp) {
    if lock_taken(&otlp.lock, "the last records to the OpenTelemetry collector") {
        let taken := otlp.batch_take();
        otlp.lock.release();
        if let .some(batch) := taken {
            otlp.batch_send(batch);
        }
    }
};

/// Sends everything, and returns once nothing is on its way either, whoever sends it. Only a flush from inside
/// `OtlpOptions.send` does not wait, as it would for itself: what was logged since goes with the next request.
const Otlp.send_all := fn(otlp: *Otlp) {
    let what := "the last records to the OpenTelemetry collector";
    let own := thread.own_id() + 1;
    loop limit none {
        let sender := otlp.sender.load(.acquire);
        if sender == 0 {
            if not lock_taken(&otlp.lock, what) {
                return;
            }
            let taken := otlp.batch_take();
            // Another thread may have taken the batch just before, and then the wait goes on.
            let is_done := otlp.batches[otlp.filling].records_count == 0 and otlp.sender.load(.acquire) == 0;
            otlp.lock.release();
            if let .some(batch) := taken {
                otlp.batch_send(batch);
                return;
            }
            if is_done {
                return;
            }
        } else if crash.is_crashing() {
            crash.left_out(what);
            return;
        } else if sender == own {
            return;
        }
        // The one that sends is no onlooker, and in a simulation needs its turn.
        with context.thread.is_looking = false {
            thread.yield();
        }
    }
};

/// Without the lock, since it waits for the network. A batch the collector does not take is dropped, so one that is
/// down costs no memory.
const Otlp.batch_send := fn(otlp: *Otlp, batch: *mut Batch) {
    // What `send` and a failure format stays out of the caller's temporary memory.
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let body := batch.body(OTLP_TAIL);
    let mut sent: Result(void, errors.Error) = .value();
    with context.thread.is_looking = false {
        sent = otlp.options.send(otlp.options.state, body);
    }
    if let .error(failure) := sent {
        context.live.failed(otlp.object, f"{failure}");
        context.live.add(otlp.object, DROPPED, batch.records_count);
    } else {
        context.live.add(otlp.object, BYTES, body.count);
    }
    batch.bytes_count = 0;
    batch.records_count = 0;
    // Last, since `close` may give the lock back from here on.
    otlp.sender.store(0, .release);
};

/// The start of a request, up to where its records come.
const OtlpHead := struct {
    service: String;
};

const OtlpHead.format := fn(head: *OtlpHead, out: *mut io.Writer, options: text.Options) -> Result(void, errors.Error) {
    _ = options;
    out.write("{\"resourceLogs\":[{\"resource\":{\"attributes\":[")!;
    otlp_attribute_write(out, "service.name", .text(head.service))!;
    out.write("]},\"scopeLogs\":[{\"scope\":{\"name\":\"std/log\"},\"logRecords\":[")!;
};

const OtlpRecord := struct {
    record: *Record;
};

const OtlpRecord.format := fn(
    shown: *OtlpRecord,
    out: *mut io.Writer,
    options: text.Options,
) -> Result(void, errors.Error) {
    _ = options;
    let record := shown.record;
    // OpenTelemetry's numbers: 1 trace, 5 debug, 9 info, 13 warn, 17 error.
    let severity := u32.(meta.enum_value(record.level)) * 4 + 1;
    let since_epoch := (record.at - time.EPOCH).nanoseconds();
    out.write(f"{{\"timeUnixNano\":\"{since_epoch}\",\"severityNumber\":{severity}")!;
    out.write(f",\"severityText\":\"{record.level}\",\"body\":{{\"stringValue\":")!;
    json_text_write(out, record.message)!;
    out.write("},\"attributes\":[")!;
    otlp_attribute_write(out, "code.file.path", .text(record.site.file))!;
    out.write(",")!;
    otlp_attribute_write(out, "code.line.number", .unsigned(record.site.line))!;
    out.write(",")!;
    otlp_attribute_write(out, "code.function.name", .text(record.function))!;
    out.write(",")!;
    otlp_attribute_write(out, "thread.id", .unsigned(record.thread))!;
    if record.tag.count > 0 {
        out.write(",")!;
        otlp_attribute_write(out, "tag", .text(record.tag))!;
    }
    for field in record.fields {
        out.write(",")!;
        otlp_attribute_write(out, field.name, field.value)!;
    }
    out.write("]")!;
    if let .some(parent) := record.parent {
        out.write(f",\"traceId\":\"{parent.trace_id}\",\"spanId\":\"{parent.span_id}\"")!;
    }
    out.write("}")!;
};

/// OTLP writes a 64 bit integer as a text, since JSON readers keep 53 bits.
const otlp_attribute_write := fn(out: *mut io.Writer, name: String, item: Value) -> Result(void, errors.Error) {
    out.write("{\"key\":")!;
    json_text_write(out, name)!;
    out.write(",\"value\":{")!;
    switch item {
        case .text(words): {
            out.write("\"stringValue\":")!;
            json_text_write(out, words)!;
        };
        case .signed(number): { out.write(f"\"intValue\":\"{number}\"")!; };
        case .unsigned(number): { out.write(f"\"intValue\":\"{number}\"")!; };
        case .float(number): {
            // OTLP has names for what JSON cannot write as a number.
            let is_finite := number - number == 0.0;
            let word := if number > 0.0 { "Infinity" } else if number < 0.0 { "-Infinity" } else { "NaN" };
            out.write(if is_finite { f"\"doubleValue\":{number}" } else { f"\"doubleValue\":\"{word}\"" })!;
        };
        case .boolean(is_set): { out.write(f"\"boolValue\":{is_set}")!; };
    }
    out.write("}}")!;
};

// The start and the end of a program.

/// What a program logs through until a `with` says otherwise. It stands in the process record of `std/context`, which
/// calls `open` before any other startup function runs.
pub const Program := struct {
    levels: Levels = .{};
    console: Console;
};

pub const Program.open := fn(program: *mut Program) -> *mut Logger {
    program.levels = .{ highest = .{ value = meta.enum_value(Level.info) } };
    program.console.open(&program.levels);
    return program.console.logger();
};

#program.Startup
const levels_read := fn() {
    let .some(setting) := context.environment.variable("NYA_LOG") else {
        return;
    };
    if let .error(failure) := context.logger.levels.set(setting) {
        warn("NYA_LOG cannot be read, so the levels stay", .{ setting, failure });
    }
};

#program.Shutdown
const shutdown_flush := fn() {
    flush();
};
