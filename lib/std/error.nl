//! Errors as values, R-242, R-253: the reporting type every error union converts to, the trace each `!` extends, and
//! how a failure prints. `Result` and `Option` themselves are the prelude's.
scope error;

const build := scope "std/build";
const convert := scope "std/convert";
const io := scope "std/io";
const math := scope "std/math";
const meta := scope "std/meta";
const raw := scope "std/os/raw";
const storage := scope "std/memory";
const text := scope "std/text";
const thread := scope "std/os/linux/thread";

/// How many sites and notes a thread remembers. The oldest are overwritten.
pub const SITES_MAX: u64 = 4096;

/// The bytes a thread keeps of its errors' messages and notes. The oldest are overwritten.
pub const TEXT_BYTES: u64 = 65536;

/// The longest message or note; the rest of a longer one is cut at a character.
pub const NOTE_BYTES_MAX: u64 = 1024;

/// The frames kept of a stack, the innermost ones.
pub const STACK_FRAMES_MAX: u64 = 16;

/// Whether an error keeps the stack that made it. A capture takes about as long as a small file read, so the builds
/// that are timed or shipped do without.
pub const HAS_STACKS: b8 = switch build.mode {
    case .debug, .dev, .test, .fuzz: { build.target.os == .linux };
    case .release, .bench, .profile, .coverage: { false };
};

/// How many errors of a thread keep their stack. The oldest are overwritten.
const STACKS_MAX: u64 = 64;

/// How many traces of a thread have the place of their newest step remembered, each by its index.
const HEADS_MAX: u64 = 64;

/// How much of a line `Located` shows before its mark and from it on, since one may be a whole file long.
const SHOWN_BEFORE_MAX: u64 = 80;
const SHOWN_AFTER_MAX: u64 = 120;

/// No place in any file, for a field that holds none yet.
pub const NOWHERE: meta.Location = .{ file = "", line = 0, column = 0 };

const LINE_FEED: u8 = 10;
const CARRIAGE_RETURN: u8 = 13;
const TAB: u8 = 9;

/// Any error, for code that only reports it. `message` views the thread's text ring, so it holds until `TEXT_BYTES`
/// more were written there, and for another thread only while the one that made the error neither runs on nor ends.
@lang(.error)
pub const Error := struct {
    name: String;
    message: String;
    trace: Trace;
    exit_code: u8;
};

/// The first site of an error in its thread's ring. The default is the empty trace.
@lang(.trace)
pub const Trace := struct {
    /// Its place in the ring, above that the thread's index, so that a trace from another thread is known as one.
    /// Threads that C started share the index of the main one, and between those a trace may show the steps of another
    /// error.
    index: u32 = 0;
    /// How often the ring had been filled, from 1; 0 only in the empty trace.
    generation: u32 = 0;
};

/// What a trace remembers: where the error was made, each `!` it passed, and each note.
pub const Step := struct {
    kind: StepKind = .created;
    site: meta.Location = NOWHERE;
    /// A note's words, empty for the other kinds and for a note whose words were overwritten.
    note: String = "";
};

pub const StepKind := enum {
    created;
    passed;
    noted;
};

/// The errors `!` takes: each is told every `!` it passes, R-036.
pub const Propagating := struct {};
pub const Propagating.propagated: fn(failure: *mut Self, site: meta.Location);

/// Every error union: an anonymous one carries its trace beside its payload, and a `const`-bound one has none, R-213.
pub const Propagating.induced := fn(failure: *mut $U, site: meta.Location)
requires meta.kind(U) is .union
{
    if meta.is_structural(U) {
        meta.trace_set(failure, record(meta.trace(failure), .passed, site, .{}));
    }
};

pub const Error.propagated := fn(failure: *mut Error, site: meta.Location) {
    failure.trace = record(failure.trace, .passed, site, .{});
};

pub const noreturn.propagated := fn(failure: *mut noreturn, site: meta.Location) {};

/// The status a process exits with when this type is the payload of the error `main` returns, R-242: 64 usage, 65 data,
/// 66 no input, 74 I/O, 78 configuration. A payload type attaches its own.
pub const Exiting := struct {};
pub const Exiting.exit_code: u8 = 1;

/// An error for code that declares no union of its own: `error.create(.box_missing, "the shelf is empty")`.
pub const create := fn(name: $U, message: String, site: meta.Location = meta.caller()) -> Error
requires U: Propagating
{
    let ring := &mut context.errors;
    return .{
        name = variant_name(&name),
        message = ring.text_read(ring.text_write(message)),
        trace = record(.{}, .created, site, .{}),
        exit_code = 1,
    };
};

/// The error of another thread, whose text and trace stand in that one's ring, told anew on this one. `name` is a
/// variant's and stands for the program. The trace begins at `site`.
pub const carried := fn(name: String, message: String, exit_code: u8, site: meta.Location = meta.caller()) -> Error {
    let ring := &mut context.errors;
    return .{
        name,
        message = ring.text_read(ring.text_write(message)),
        trace = record(.{}, .created, site, .{}),
        exit_code,
    };
};

/// The conversion of an error union into `Error`, which `types.convert` calls at the wrap site. The payload is rendered
/// here, so nothing it points to has to outlive the frame.
pub const Error.from_union := fn(failure: $U, site: meta.Location) -> Error
requires U: Propagating
{
    let ring := &mut context.errors;
    let (message, exit_code) := payload_describe(&failure);
    let trace := trace_of(&failure);
    return .{
        name = variant_name(&failure),
        message = ring.text_read(ring.text_write(message)),
        trace = if trace == Trace.{} { record(trace, .created, site, .{}) } else { trace },
        exit_code,
    };
};

/// The error type of `result.context(...)`: a `const`-bound union has no trace to hold the note, so it becomes `Error`.
pub const Noted := fn(E: type) -> type {
    return if E == Error or meta.is_structural(E) { E } else { Error };
};

/// `failure` with a note on its trace, which `Result.context` calls.
pub const noted := fn(failure: $E, note: String, site: meta.Location) -> Noted(E)
requires E: Propagating
{
    let mut copy: Noted(E) = failure;
    trace_put(&mut copy, record(trace_of(&copy), .noted, site, context.errors.text_write(note)));
    return copy;
};

/// `widened`, the same error as a member of a larger union, with the trace `failure` had or one that begins at `site`,
/// which `types.convert` calls, R-213, R-242.
pub const carried := fn(failure: *$E, widened: $U, site: meta.Location) -> U {
    let mut copy := widened;
    let trace := trace_of(failure);
    trace_put(&mut copy, if trace == Trace.{} { record(trace, .created, site, .{}) } else { trace });
    return copy;
};

/// `next` with the trace of the error it stands for, which `Result.map_error` calls.
pub const continued := fn(failure: *$E, next: $F) -> F {
    let mut copy := next;
    let trace := trace_of(failure);
    if trace != Trace.{} {
        trace_put(&mut copy, trace);
    }
    return copy;
};

/// The steps that are still in the ring, oldest first.
pub const Trace.walk := fn(trace: Trace) -> Steps {
    return .{ trace, sequence = context.errors.first_kept(trace) };
};

/// How many of the oldest steps later errors overwrote. When none is left the count is lost with them, and this is 1.
pub const Trace.lost_count := fn(trace: Trace) -> u64 {
    if trace == Trace.{} {
        return 0;
    }
    let ring := &context.errors;
    for sequence in ring.first_kept(trace) .. ring.count {
        let entry := &ring.entries[sequence % SITES_MAX];
        if entry.trace == trace {
            return entry.position;
        }
    }
    return 1;
};

pub const Steps := struct {
    trace: Trace;
    sequence: u64;
};

pub const Steps.Item := Step;

pub const Steps.next := fn(steps: *mut Steps) -> ?Step {
    let ring := &context.errors;
    while steps.sequence < ring.count {
        let entry := &ring.entries[steps.sequence % SITES_MAX];
        steps.sequence += 1;
        if entry.trace == steps.trace {
            return .some(.{ kind = entry.kind, site = entry.site, note = ring.text_read(entry.note) });
        }
    }
    return .none;
};

/// Where a thread stood, as return addresses. They are read into names only when it prints.
pub const Stack := struct {
    frames: u64[STACK_FRAMES_MAX] = .{};
    count: u64 = 0;
};

/// The calling thread's stack, empty where `std/os` cannot walk one.
pub const Stack.capture := fn() -> Stack {
    let mut stack: Stack = .{};
    if build.target.os == .linux {
        stack.count = thread.stack_read(stack.frames[..]);
    }
    return stack;
};

/// Prints a line for each frame, `path:line:column function`, R-242, from the first one outside `std`. A build without
/// AddressSanitizer, whose runtime reads the debug info, prints the addresses.
pub const Stack.print := fn(stack: *Stack) {
    let mut line: u8[NOTE_BYTES_MAX] = .{};
    let mut is_outside: b8 = false;
    for frame in stack.frames[0 .. stack.count] {
        if not raw.IS_SANITIZED {
            io.eprintln(f"0x{*frame:x}");
            continue;
        }
        // A return address stands behind its call, which may be the last code of its line.
        raw.frame_describe(math.subtract_saturate(*frame, 1), line[..]);
        let mut start: u64 = 0;
        // One text for each function inlined there, each ended by a zero byte, and an empty one at the end.
        while start < line.count and line[start] != 0 limit iterations NOTE_BYTES_MAX {
            let mut end := start;
            while end < line.count and line[end] != 0 limit iterations NOTE_BYTES_MAX {
                end += 1;
            }
            let described: String = .{ start = &line[start], count = end - start };
            is_outside = is_outside or not (text.starts_with(described, "std/") or text.contains(described, "/std/"));
            if is_outside {
                io.eprintln(described);
            }
            start = end + 1;
        }
    }
};

/// The stack that made the error, `.none` in a build that keeps none and once `STACKS_MAX` later errors were made.
pub const Trace.stack := fn(trace: Trace) -> ?*Stack {
    if HAS_STACKS and trace != Trace.{} {
        let made := &context.errors.stacks[trace.index % STACKS_MAX];
        if made.trace == trace {
            return .some(&made.stack);
        }
    }
    return .none;
};

/// Writes a failure to standard error as `main`'s does, R-242: the head, the notes with the innermost last, then a line
/// for each `!`. Without `is_whole`, the default in a release build, one line names the innermost site instead.
pub const print := fn(failure: *Error, is_whole: b8 = build.mode != .release) {
    let lost_count := failure.trace.lost_count();
    let mut origin: ?meta.Location = .none;
    if lost_count == 0 {
        for step in failure.trace {
            origin = step.site;
            break;
        }
    }
    if let .some(site) := origin {
        io.eprintln(f"error: {failure.name} at {site.file}:{site.line}:{site.column}");
    } else {
        io.eprintln(f"error: {failure.name}");
    }

    let ring := &context.errors;
    let first := ring.first_kept(failure.trace);
    for back in 1 ..= ring.count - first {
        let entry := &ring.entries[(ring.count - back) % SITES_MAX];
        if entry.trace == failure.trace and entry.kind == .noted {
            let note: text.Plain = .{ words = ring.text_read(entry.note) };
            io.eprintln(f"note: {note}");
        }
    }
    if failure.message.count > 0 {
        let message: text.Plain = .{ words = failure.message };
        io.eprintln(f"note: {message}");
    }

    if not is_whole {
        if let .some(site) := origin {
            io.eprintln(f"from {site.file}:{site.line}:{site.column}, NYA_TRACE=1 prints the whole trace");
        }
        return;
    }
    if failure.trace.is_foreign() {
        io.eprintln("it was made on another thread, which has its first sites");
    } else if lost_count > 0 {
        io.eprintln(f"the oldest {lost_count} sites were overwritten by later errors");
    }
    for step in failure.trace {
        if step.kind == .passed {
            io.eprintln(f"{step.site.file}:{step.site.line}:{step.site.column}");
        }
    }
    if let .some(stack) := failure.trace.stack() {
        io.eprintln("made at");
        stack.print();
    }
};

/// An error at a place in a text, which prints as the compiler's own diagnostics do. The span is `count` bytes from
/// `start`, and only its first line is shown.
pub const Located := struct {
    path: String;
    source: String;
    start: u64;
    count: u64;
    message: String;
};

/// The line and the column of the span's start, both from 1, the column in characters.
pub const Located.position := fn(located: *Located) -> struct { line: u64; column: u64; } {
    let bytes := located.source.bytes();
    let start := math.min(located.start, bytes.count);
    let mut line: u64 = 1;
    for offset in 0 .. start {
        if bytes[offset] == LINE_FEED {
            line += 1;
        }
    }
    return .{ line, column = characters_count(bytes[line_start(bytes, start) .. start]) + 1 };
};

pub const Located.format := fn(located: *Located, out: *mut io.Writer, options: text.Options) -> Result(void, Error) {
    _ = options;
    let bytes := located.source.bytes();
    let start := math.min(located.start, bytes.count);
    let begin := line_start(bytes, start);
    let mut first := math.max(begin, math.subtract_saturate(start, SHOWN_BEFORE_MAX));
    while first < start and not character_starts(bytes[first]) {
        first += 1;
    }
    let mut last := math.min(line_end(bytes, start), start + SHOWN_AFTER_MAX);
    while last > start and last < bytes.count and not character_starts(bytes[last]) {
        last -= 1;
    }
    let .{ line, column } := located.position();
    let margin := f"{line}".count;

    out.write("error: ")!;
    text.plain_write(out, located.message, false, true)!;
    out.write("\n")!;
    padding_write(out, margin)!;
    out.write("--> ")!;
    text.plain_write(out, located.path, false)!;
    out.write(f":{line}:{column}\n")!;
    padding_write(out, margin + 1)!;
    out.write("|\n")!;
    let is_cut := first > begin;
    out.write(f"{line} | ")!;
    out.write(if is_cut { "..." } else { "" })!;
    let shown: String = .{ start = bytes[first .. last].start, count = last - first };
    for character in shown {
        // One column each, or the mark would stand beside its place.
        out.write(if character != '\t' and text.is_unprintable(character.value()) { '\u{FFFD}' } else { character })!;
    }
    out.write("\n")!;
    padding_write(out, margin + 1)!;
    out.write("| ")!;
    out.write(if is_cut { "   " } else { "" })!;
    for offset in first .. start {
        // A tab stays one, so the mark stands under its text at any tab width.
        if bytes[offset] == TAB {
            out.write("\t")!;
        } else if character_starts(bytes[offset]) {
            out.write(" ")!;
        }
    }
    let marked := if located.count < last - start { start + located.count } else { last };
    // A span of nothing, the end of the text among them, still marks its place.
    for _ in 0 .. math.max(characters_count(bytes[start .. marked]), 1) {
        out.write("^")!;
    }
    out.write("\n")!;
};

/// The thread's memory of its errors. It never allocates, so an error costs the same when memory is what ran out.
#context.Field.{ name = "errors" }
pub const Ring := struct {
    entries: Entry[SITES_MAX] = .{};
    /// The steps ever recorded; a step's number in that order is its sequence.
    count: u64 = 0;
    /// The stacks of the newest errors, each at its trace's index.
    stacks: Made[if HAS_STACKS { STACKS_MAX } else { 0 }] = .{};
    /// Where the newest step of a trace stands, at the trace's index, so that a step does not look for it.
    heads: Head[HEADS_MAX] = .{};
    text: u8[TEXT_BYTES] = .{};
    /// The text bytes ever written, the ones skipped at the ring's end included.
    text_count: u64 = 0;
};

const Entry := struct {
    trace: Trace = .{};
    /// How many steps of the trace came before this one.
    position: u32 = 0;
    kind: StepKind = .created;
    site: meta.Location = NOWHERE;
    note: Words = .{};
};

/// The newest step of `trace`, as `record` wrote it.
const Head := struct {
    trace: Trace = .{};
    sequence: u64 = 0;
    position: u32 = 0;
};

const Made := struct {
    trace: Trace = .{};
    stack: Stack = .{};
};

/// A run of the text ring, `start` counting every byte ever written.
const Words := struct {
    start: u64 = 0;
    count: u64 = 0;
};

/// Adds a step to `trace`, or starts one when it is empty, and returns the trace.
const record := fn(trace: Trace, kind: StepKind, site: meta.Location, note: Words) -> Trace {
    let ring := &mut context.errors;
    let sequence := ring.count;
    let mut own := trace;
    let mut position: u32 = 0;
    if trace == Trace.{} {
        own = .{ index = index_of(sequence % SITES_MAX), generation = convert.truncate(u32, sequence / SITES_MAX + 1) };
        if HAS_STACKS {
            ring.stacks[own.index % STACKS_MAX] = .{ trace = own, stack = Stack.capture() };
        }
    } else {
        position = ring.position_next(trace);
    }
    ring.entries[sequence % SITES_MAX] = .{ trace = own, position, kind, site, note };
    ring.heads[own.index % HEADS_MAX] = .{ trace = own, sequence, position };
    ring.count = sequence + 1;
    return own;
};

/// `Trace.index` of a place in this thread's ring.
const index_of := fn(place: u64) -> u32 {
    return convert.truncate(u32, u64.(context.thread.index) * SITES_MAX + place);
};

/// Whether another thread made the error.
const Trace.is_foreign := fn(trace: Trace) -> b8 {
    return trace != Trace.{} and trace.index != index_of(trace.index % SITES_MAX);
};

/// The sequence of the oldest step of `trace` that can still be in the ring.
const Ring.first_kept := fn(ring: *Ring, trace: Trace) -> u64 {
    if trace == Trace.{} {
        return ring.count;
    }
    let oldest := math.subtract_saturate(ring.count, SITES_MAX);
    let place := trace.index % SITES_MAX;
    if trace.is_foreign() {
        // It began on another thread, so only what this one added can be here.
        return oldest;
    }
    let first := (u64.(trace.generation) - 1) * SITES_MAX + place;
    return math.min(math.max(first, oldest), ring.count);
};

/// The number of the step that follows the newest of `trace`: the head remembers it, and only a trace whose head another
/// one took the place of, or whose newest step was overwritten, is looked for in the ring.
const Ring.position_next := fn(ring: *Ring, trace: Trace) -> u32 {
    let head := &ring.heads[trace.index % HEADS_MAX];
    if head.trace == trace and head.sequence >= math.subtract_saturate(ring.count, SITES_MAX) {
        return head.position + 1;
    }
    let first := ring.first_kept(trace);
    for back in 1 ..= ring.count - first {
        let entry := &ring.entries[(ring.count - back) % SITES_MAX];
        if entry.trace == trace {
            return entry.position + 1;
        }
    }
    // Every step is gone, how many there were with them, and at least the first one is lost.
    return 1;
};

const Ring.text_write := fn(ring: *mut Ring, words: String) -> Words {
    let bytes := words.bytes();
    let mut count := math.min(bytes.count, NOTE_BYTES_MAX);
    while count < bytes.count and count > 0 and not character_starts(bytes[count]) {
        count -= 1;
    }
    // A run never wraps, so that it reads back as one `String`.
    let left := TEXT_BYTES - ring.text_count % TEXT_BYTES;
    let start := if count > left { ring.text_count + left } else { ring.text_count };
    storage.copy(ring.text[start % TEXT_BYTES .. start % TEXT_BYTES + count], bytes[..count]);
    ring.text_count = start + count;
    return .{ start, count };
};

/// The words, or an empty string once later ones overwrote them.
const Ring.text_read := fn(ring: *Ring, words: Words) -> String {
    if words.count == 0 or ring.text_count - words.start > TEXT_BYTES {
        return "";
    }
    return .{ start = &ring.text[words.start % TEXT_BYTES], count = words.count };
};

const trace_of := fn(failure: *$E) -> Trace {
    if E == Error {
        return failure.trace;
    } else if meta.kind(E) is .union and meta.is_structural(E) {
        return meta.trace(failure);
    } else {
        return .{};
    }
};

const trace_put := fn(failure: *mut $E, trace: Trace) {
    if E == Error {
        failure.trace = trace;
    } else if meta.kind(E) is .union and meta.is_structural(E) {
        meta.trace_set(failure, trace);
    }
};

const variant_name := fn(failure: *$U) -> String {
    return meta.type_info(U).variants[meta.enum_value(meta.variant(*failure))].name;
};

/// The failure in words and the exit code its payload's type attaches, 1 without a payload. The words are what the
/// union's attached `format` writes, else its payload's, else the variant with its payload, `.bad_port(17)`, and none
/// for a bare variant, whose name says it all. A value without an attached `format` prints as its debug form does,
/// R-209.
const payload_describe := fn(failure: *$U) -> (String, u8) {
    unroll for variant in meta.variants(U) {
        if variant.type != void {
            if let .some(payload) := meta.variant_get(failure, variant) {
                return (payload_words(failure, payload), exit_code_of(payload));
            }
        }
    }
    // Whether the union attaches a `format` is known at compile time, so nothing is formatted to find out.
    return (if meta.is_attached(U, "format") { f"{*failure}" } else { "" }, 1);
};

/// The union's own `format`, else its payload's where it has one, else the variant with its payload. Each is known at
/// compile time, so the words are made once, by the one that is meant.
const payload_words := fn(failure: *$U, payload: *$P) -> String {
    if not meta.is_attached(U, "format") and meta.is_attached(P, "format") {
        return f"{*payload}";
    }
    return f"{*failure}";
};

const exit_code_of := fn(payload: *$P) -> u8
requires P: Exiting
{
    return P.exit_code;
};

const padding_write := fn(out: *mut io.Writer, count: u64) -> Result(void, Error) {
    for _ in 0 .. count {
        out.write(" ")!;
    }
};

const line_start := fn(bytes: Slice(*u8), offset: u64) -> u64 {
    let mut start := offset;
    while start > 0 and bytes[start - 1] != LINE_FEED {
        start -= 1;
    }
    return start;
};

/// Where the line of `offset` ends, before its `\n` or `\r\n` but never before `offset`.
const line_end := fn(bytes: Slice(*u8), offset: u64) -> u64 {
    let mut end := offset;
    while end < bytes.count and bytes[end] != LINE_FEED {
        end += 1;
    }
    return if end > offset and bytes[end - 1] == CARRIAGE_RETURN { end - 1 } else { end };
};

const characters_count := fn(bytes: Slice(*u8)) -> u64 {
    let mut count: u64 = 0;
    for byte in bytes {
        if character_starts(*byte) {
            count += 1;
        }
    }
    return count;
};

/// Whether a byte of UTF-8 begins a character, as every byte but `10xxxxxx` does.
const character_starts := fn(byte: u8) -> b8 {
    return (byte & 0xC0) != 0x80;
};
