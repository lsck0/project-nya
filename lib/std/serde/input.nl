//! Shared by the files of `std/serde`, and nothing of it is a program's to import: `std/serde` names what is.
//!
//! What every reader and writer holds: the bytes, the place in them, the path to it from the root, and the one error
//! that ends a walk or the list of errors that does not.
scope input;

const .{ arena, error, io, list, log, math, meta, set, text } := scope "std";
const .{ copy } := scope "std/memory";

const .{ Secrecy, type_words } := scope "std/serde/type";

/// How deep values and expressions nest in any form, read or written.
pub const DEPTH_MAX: u32 = 128;

/// What a report shows for a value tagged `#secret` and for one that holds it.
pub const REDACTED := "<redacted>";

/// The longest spelling of a number a text form takes, far past the longest one written.
const NUMBER_BYTES_MAX: u64 = 1024;

/// The bytes of a refused value an error quotes, and of each name in its path.
pub const FOUND_BYTES_MAX: u64 = 64;

/// The errors one read lists at most, those of what it stepped over among them: each has a path of its own, which in a
/// deep document is many times the bytes it is about.
pub const FINDINGS_MAX: u64 = 1000;

/// The recursive calls of a walk, of a value stepped over or of the evaluator of `.nc` that may be live at once,
/// counted by `Input.frame_begin`, past which a document is `limit_exceeded`. They stand for the stack: the least one a
/// thread gets is the 131,072 bytes of `STACK_BYTES_MIN` in `std/os/linux/thread`. A counted call and the uncounted
/// ones up to the next take 384 bytes together, reckoned from their parameters, locals and saved registers, since
/// nothing has measured them yet: at worst `let_read`, `let_value`, `evaluate`, `chain`, `evaluate`, `path_reach` and
/// `name_reach`, four of them counted, with a `Mark` of 144 bytes, a `Step` of 56 and four `Held` of 32, 1,480 bytes
/// for a name in a sum. A struct in a struct comes to 750, two of its calls counted, beside the fields read so far. So
/// 256 of them are 98,304 bytes, and 32,768 stay for the caller, for the 10,000 of an exact division on top and for
/// what a value of the reader's own type takes besides, which its size tells. `DEPTH_MAX` levels of a list of structs
/// or of nodes behind pointers are 256 calls, and a chain of names that each stand in a sum ends at 64.
const FRAMES_MAX: u32 = 256;

/// The live calls of any one function, a bound no document reaches: between two counted calls stand two of it at most.
pub const CALLS_MAX := 1024;

/// How far apart the places are that `Input` remembers the line of.
const CURSOR_STEP: u64 = 256;

/// Where in a document something is wrong, and what.
pub const Failure := struct {
    /// The file or peer the bytes came from, as the caller named it.
    source: String = "";
    offset: u64 = 0;
    /// From 1, and 0 in a binary document and in an error of writing.
    line: u64 = 0;
    column: u64 = 0;
    /// The field, or the nearest one around an element. Empty at the root.
    name: String = "";
    /// From the root, `inventory[1].count`.
    path: String = "";
    expected: String = "";
    found: String = "";
    /// What the expression of an `.nc` file would have trapped with.
    trap: ?meta.TrapKind = .none;
};

/// `settings.nc:3:20: window.width: expected u16, found 70000`
pub const Failure.format := fn(failure: *Failure, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    if failure.source.count > 0 {
        out.write(f"{failure.source}:")!;
    }
    if failure.line > 0 {
        out.write(f"{failure.line}:{failure.column}: ")!;
    } else {
        out.write(f"byte {failure.offset}: ")!;
    }
    if failure.path.count > 0 {
        out.write(f"{failure.path}: ")!;
    }
    out.write(f"expected {failure.expected}, found {failure.found}")!;
};

pub const Error := union {
    missing_field: Failure;
    unknown_field: Failure;
    type_differs: Failure;
    /// A name in an `.nc` expression that nothing declares.
    unknown_name: Failure;
    /// A name given twice among it.
    syntax: Failure;
    /// Outside its type's range, no name of its enum, refused by a predicate, or an expression that would trap.
    value_refused: Failure;
    /// A declaration of an `.nc` file that reaches itself.
    cycle: Failure;
    /// A `#secret` value of a document that was written with `.redact`, so without it.
    redacted: Failure;
    /// A file newer than its reader.
    version_differs: Failure;
    /// A checksum that does not fit: the file was changed after it was written.
    corrupt: Failure;
    /// `DEPTH_MAX`, or a bound of `NcOptions`.
    limit_exceeded: Failure;
    out_of_memory: Failure;
};

/// What the walk returns in place of an `Error`, which waits in `Input.failure`, so that the result of every call that
/// did not fail is as small as a flag.
pub const Stopped := union {
    stopped;
    out_of_memory;
};

/// One step from the root to a value. The steps live in the frames of the walk.
pub const Step := struct {
    above: ?*Step = .none;
    name: String = "";
    index: ?u64 = .none;
    offset: u64 = 0;
};

/// The path, each name cut to `name_bytes_max`, or none of it where memory is full: the error it is for matters more.
pub const path_text := fn(path: ?*Step, to: *mut arena.Arena, name_bytes_max: u64 = u64.maximum) -> String {
    let mut out := text.Buffer.create(to);
    return if path_write(&mut out, path, name_bytes_max, arena.scratch(to)) is .error(_) { "" } else { out.view() };
};

const path_write := fn(
    out: *mut text.Buffer,
    path: ?*Step,
    name_bytes_max: u64,
    scratch: *mut arena.Arena,
) -> Result(void, arena.OutOfMemory) {
    let mut steps := list.DynamicArray(*Step).create(scratch);
    let mut place := path;
    while let .some(step) := place limit iterations CALLS_MAX {
        _ = steps.push(step)!;
        place = step.above;
    }
    let count := steps.items.count;
    for index in 0 .. count {
        let step := steps.items[count - 1 - index];
        if let .some(position) := step.index {
            out.write(f"[{position}]")!;
        } else {
            out.write(if out.count > 0 { "." } else { "" })!;
            out.write(text.truncate(step.name, name_bytes_max))!;
        }
    }
};

const path_name := fn(path: ?*Step) -> String {
    let mut place := path;
    while let .some(step) := place limit iterations CALLS_MAX {
        if step.index is .none {
            return text.truncate(step.name, FOUND_BYTES_MAX);
        }
        place = step.above;
    }
    return "";
};

/// The outermost `#secret` value around a place, which is all an error inside it tells.
const Secret := struct {
    path: ?*Step;
    offset: u64;
    /// Its type.
    words: String;
};

/// Where a walk stood before a step.
const Place := struct {
    path: ?*Step;
    secret: ?Secret;
    is_hidden: b8;
};

/// What every reader and writer holds. A writer has no bytes.
pub const Input := struct {
    memory: *mut arena.Arena;
    bytes: Slice(*u8) = .{};
    source: String = "";
    /// Whether lines count, which a binary document has none of.
    is_text: b8 = false;
    position: u64 = 0;
    /// The expression of an `.nc` file being read.
    current: u32 = 0;
    /// The first byte of the root's value.
    start: u64 = 0;
    /// Where the value stands that an `if` of an `.nc` file chose.
    branch: ?u64 = .none;
    /// In the branch an `if` does not take, which is checked and does not trap.
    is_quiet: b8 = false;
    /// In a literal of an `.nc` file that is no field's own value, so that its members are no fields either.
    is_helper: b8 = false;
    /// The names of an `.nc` file being followed, each found in the value of the one before.
    references: u32 = 0;
    /// The counted calls that are live, `FRAMES_MAX`.
    frames: u32 = 0;
    path: ?*Step = .none;
    depth: u32 = 0;
    /// Members and elements so far.
    values: u64 = 0;
    /// Set by `step_begin` alone, as `is_hidden` is but for the parser of `.nc`, which has no steps.
    secret: ?Secret = .none;
    /// Inside a secret, or at a value that holds one.
    is_hidden: b8 = false;
    /// The version of the data in an `.ns` file.
    data_version: ?u32 = .none;
    failure: ?Error = .none;
    /// The failure that waits is a name its enum or union does not have, which `skipped` may take.
    is_unknown: b8 = false;
    /// Steps over the fields the type does not have.
    skips_fields: b8 = false;
    /// A binary document written without its secrets, each of which is one byte, 0.
    is_redacted: b8 = false;
    /// Set by `mend`, which goes past a checksum that does not fit and a newer version.
    mends: b8 = false;
    /// Takes the errors of those two, which the next one would otherwise stand in the place of.
    overlooked: ?*mut Error[] = .none;
    /// The document is of a newer version than its reader.
    is_from_newer: b8 = false;
    /// A document with a secret that is not well formed: any of its bytes may be the secret's, so none shows.
    is_spilled: b8 = false;
    /// Gives a field that is left out its default, and an option `.none`.
    fills_absent: b8 = false;
    /// Takes the errors of what was stepped over, and lets the walk step over unknown names of enums and unions.
    skipped: ?*mut Error[] = .none;
    /// Counts those that `skipped` has no room for.
    skipped_more: ?*mut u64 = .none;
    /// The failure that waits is an unknown name that `skipped` has no room for.
    unlisted: ?Unlisted = .none;
    /// What `Keyed` type lost which key, each pair once, of those that `skipped` has.
    lost_keys: ?set.Set((String, String)) = .none;
    /// Set by `check`: takes a field's error, and the walk goes on behind the field.
    findings: ?*mut Error[] = .none;
    /// The line and column of every `CURSOR_STEP`-th byte, made for the first error, since a list of errors would
    /// otherwise count its lines from the start for each.
    cursors: Slice(*Cursor) = .{};
};

/// The arenas before the texts of an error that no list takes.
pub const Unlisted := struct {
    memory: arena.Mark;
    /// `.none` where the document is read into that arena.
    temporary: ?arena.Mark;
};

/// The arena for working data that the result does not keep: the thread's scratch, which is never the arena `memory`
/// that the result goes into, R-189.
pub const Input.scratch := fn(input: *Input) -> *mut arena.Arena {
    return arena.scratch(input.memory);
};

/// A place to come back to.
pub const Mark := struct {
    position: u64;
    current: u32;
    branch: ?u64;
    is_quiet: b8;
    is_helper: b8;
    references: u32;
    depth: u32;
    place: Place;
};

pub const Input.mark := fn(input: *Input) -> Mark {
    return .{
        position = input.position,
        current = input.current,
        branch = input.branch,
        is_quiet = input.is_quiet,
        is_helper = input.is_helper,
        references = input.references,
        depth = input.depth,
        place = .{ path = input.path, secret = input.secret, is_hidden = input.is_hidden },
    };
};

/// Where a binary walk stood before an element. A `Mark` holds more, but nothing else of it moves in such a walk, and
/// the steps of a failed element have ended by the time `mark_from` asks.
pub const Rewind := struct {
    position: u64;
    depth: u32;
};

pub const Input.rewind_mark := fn(input: *Input) -> Rewind {
    return .{ position = input.position, depth = input.depth };
};

/// The mark of the place a `Rewind` was taken at, for an element that failed.
pub const Input.mark_from := fn(input: *Input, rewind: Rewind) -> Mark {
    let mut mark := input.mark();
    mark.position = rewind.position;
    mark.depth = rewind.depth;
    return mark;
};

pub const Input.restore := fn(input: *mut Input, mark: Mark) {
    input.position = mark.position;
    input.current = mark.current;
    input.branch = mark.branch;
    input.is_quiet = mark.is_quiet;
    input.is_helper = mark.is_helper;
    input.references = mark.references;
    input.depth = mark.depth;
    input.step_end(mark.place);
};

/// Every walk takes a step into a field, an element, a payload or the root with it, and leaves it by `step_end`
/// whatever happened, so that no path outlives the frames it stands in. `words` is what the type is called.
pub const Input.step_begin := fn(input: *mut Input, step: ?*Step, secrecy: Secrecy, words: String) -> Place {
    let before: Place = .{ path = input.path, secret = input.secret, is_hidden = input.is_hidden };
    let mut offset := input.start;
    if let .some(taken) := step {
        input.path = step;
        offset = taken.offset;
    }
    if secrecy == .secret and input.secret is .none {
        input.secret = .some(.{ path = input.path, offset, words });
    }
    input.is_hidden = secrecy != .open or input.secret is .some(_);
    return before;
};

pub const Input.step_end := fn(input: *mut Input, before: Place) {
    input.path = before.path;
    input.secret = before.secret;
    input.is_hidden = before.is_hidden;
};

/// Counts a recursive call, or several where one stands for those it makes, which `frame_end` takes back.
pub const Input.frame_begin := fn(input: *mut Input, calls: u32 = 1) -> Result(void, Stopped) {
    if input.frames + calls > FRAMES_MAX {
        let failure := input.failure_here(f"values and names nested in at most {FRAMES_MAX} calls", "one more");
        return .error(input.stop(.limit_exceeded(failure)));
    }
    input.frames += calls;
};

pub const Input.frame_end := fn(input: *mut Input, calls: u32 = 1) {
    input.frames -= calls;
};

/// A byte of a text and its line and column.
pub const Cursor := struct {
    offset: u64 = 0;
    line: u64 = 1;
    column: u64 = 1;
};

const Cursor.advance := fn(place: *mut Cursor, bytes: Slice(*u8), end: u64) {
    for byte in bytes[place.offset .. end] {
        if *byte == '\n' {
            place.line += 1;
            place.column = 1;
        } else if (*byte & 0xC0) != 0x80 {
            place.column += 1;
        }
    }
    place.offset = end;
};

pub const Input.cursor_at := fn(input: *mut Input, offset: u64) -> Cursor {
    if input.cursors.count == 0 {
        input.cursors = cursors_make(input.bytes, input.scratch()).or(.{});
    }
    let end := math.min(offset, input.bytes.count);
    let index := end / CURSOR_STEP;
    // From the start where memory was full.
    let mut place := if index < input.cursors.count { input.cursors[index] } else { Cursor.{} };
    place.advance(input.bytes, end);
    return place;
};

const cursors_make := fn(bytes: Slice(*u8), scratch: *mut arena.Arena) -> Result(Slice(*Cursor), arena.OutOfMemory) {
    let room := scratch.push_uninitialized(Cursor, bytes.count / CURSOR_STEP + 1)!;
    let mut place: Cursor = .{};
    for index in 0 .. room.count {
        place.advance(bytes, index * CURSOR_STEP);
        room[index] = place;
    }
    return .value(room);
};

/// Inside a secret it tells that one's place and type, and nothing of what is wrong in it.
pub const Input.failure_at := fn(input: *mut Input, offset: u64, expected: String, found: String) -> Failure {
    let at: Secret = input.secret.or(.{ path = input.path, offset, words = expected });
    let place := if input.is_text { input.cursor_at(at.offset) } else { Cursor.{ line = 0, column = 0 } };
    let shown := if input.is_hidden or input.is_spilled { REDACTED } else { text.truncate(found, FOUND_BYTES_MAX) };
    return .{
        source = input.source,
        offset = at.offset,
        line = place.line,
        column = place.column,
        name = path_name(at.path).copy(input.memory).or(""),
        path = path_text(at.path, input.memory, FOUND_BYTES_MAX),
        expected = at.words.copy(input.memory).or(""),
        found = shown.copy(input.memory).or(""),
    };
};

/// About a member by its name, of which the walk has not made a step.
pub const Input.failure_named := fn(input: *mut Input, name: String, offset: u64, expected: String, found: String)
    -> Failure
    {
        let step: Step = .{ above = input.path, name, offset };
        let before := input.path;
        input.path = .some(&step);
        defer input.path = before;
        return input.failure_at(offset, expected, found);
    };

/// About a member by a name of the document's own, which no path shows where it may be a secret's.
pub const Input.failure_member := fn(input: *mut Input, name: String, offset: u64, expected: String, found: String)
    -> Failure
    {
        return if input.is_spilled {
            input.failure_at(offset, expected, found)
        } else {
            input.failure_named(name, offset, expected, found)
        };
    };

/// At the value being read.
pub const Input.failure_here := fn(input: *mut Input, expected: String, found: String) -> Failure {
    let start := if let .some(step) := input.path { step.offset } else { input.start };
    let offset := input.branch.or(start);
    return input.failure_at(offset, expected, found);
};

pub const Input.stop := fn(input: *mut Input, failure: Error) -> Stopped {
    input.failure = .some(failure);
    return .stopped;
};

/// Goes on past the error that waits, under `mend`.
pub const Input.overlook := fn(input: *mut Input, stopped: Stopped) -> Result(void, Stopped) {
    if not input.mends {
        return .error(stopped);
    }
    if let .some(overlooked) := input.overlooked and let .some(failure) := input.failure {
        _ = overlooked.push(failure)!;
    }
    input.failure = .none;
};

pub const Input.stop_type := fn(input: *mut Input, expected: String, found: String) -> Stopped {
    return input.stop(.type_differs(input.failure_here(expected, found)));
};

pub const Input.stop_value := fn(input: *mut Input, expected: String, found: String) -> Stopped {
    return input.stop(.value_refused(input.failure_here(expected, found)));
};

/// Where a secret belongs and the document says that it was written without.
pub const Input.stop_redacted := fn(input: *mut Input) -> Stopped {
    let mut failure := input.failure_here("a value", REDACTED);
    failure.found = "none, as the document was written without its secrets".copy(input.memory).or("");
    return input.stop(.redacted(failure));
};

/// At the byte the reader stands on.
pub const Input.stop_syntax := fn(input: *mut Input, expected: String, found: String) -> Stopped {
    return input.stop(.syntax(input.failure_at(input.position, expected, found)));
};

/// Ends the walk with the error, or under `check` notes it and lets the walk go on without the value.
pub const Input.refuse := fn(input: *mut Input, failure: Error) -> Result(void, Stopped) {
    if let .some(findings) := input.findings and findings.items.count < FINDINGS_MAX {
        _ = findings.push(failure)!;
        return .{};
    }
    return .error(input.stop(failure));
};

/// Makes the error of a full arena while the steps to where it filled are there. A walk calls it before it leaves a
/// step, and only the innermost one finds none waiting.
pub const Input.memory_note := fn(input: *mut Input, stopped: Stopped) {
    if stopped is .out_of_memory and input.failure is .none {
        input.failure = .some(input.memory_failure());
    }
};

const Input.memory_failure := fn(input: *mut Input) -> Error {
    return .out_of_memory(input.failure_here("memory for the value", "an arena at its budget"));
};

/// `skipped` where it has room for one more. Past that a name is stepped over as before and counted alone, so that no
/// number of them costs memory.
pub const Input.skipped_room := fn(input: *Input) -> ?*mut Error[] {
    let skipped := input.skipped?;
    return if skipped.items.count < FINDINGS_MAX { .some(skipped) } else { .none };
};

/// Counts what was stepped over and has no room in `skipped`.
pub const Input.skipped_count := fn(input: *mut Input) {
    if let .some(more) := input.skipped_more {
        *more += 1;
    }
};

/// `skipped`, for a key that the enum of the `Keyed` called `words` no longer has, and `.none` from the second time on:
/// a save has the table once for every character, whose lost key would otherwise take all the room. Past the room each
/// one that is not listed counts wherever it stands, since to remember it would take memory too.
pub const Input.lost_key_room := fn(
    input: *mut Input,
    words: String,
    name: String,
) -> Result(?*mut Error[], arena.OutOfMemory) {
    if input.skipped is .none {
        return .value(.none);
    }
    let .some(skipped) := input.skipped_room() else {
        let is_listed := if let .some(listed) := input.lost_keys { listed.contains((words, name)) } else { false };
        if not is_listed {
            input.skipped_count();
            log.count("serde.read.skipped", 1);
        }
        return .value(.none);
    };
    let mut known := input.lost_keys.or(set.Set((String, String)).create(input.scratch()));
    let is_new := known.insert((words, name))!;
    input.lost_keys = .some(known);
    log.count("serde.read.skipped", if is_new { 1 } else { 0 });
    return .value(if is_new { .some(skipped) } else { .none });
};

/// What the error of a lost key expected, where the caller gave no `skipped`. Its path and `found` name the key.
pub const lost_key_help := fn(words: String) -> String {
    return f"a key of {words}, or a `skipped` list in the options, which lets the rest be read and lists what was left out";
};

/// The error of a name that an enum or a union does not have, which expected a `kind` of the type called `words`.
pub const Input.stop_unknown := fn(input: *mut Input, kind: String, words: String, found: String) -> Stopped {
    input.is_unknown = true;
    if input.skipped is .some(_) and input.skipped_room() is .none {
        if input.is_text {
            // Makes the cursors, which stay, before the mark.
            _ = input.cursor_at(0);
        }
        let is_one := meta.same(input.memory, context.temporary);
        input.unlisted = .some(
            .{
                memory = input.memory.scope_begin(),
                temporary = if is_one { .none } else { .some(context.temporary.scope_begin()) },
            },
        );
    }
    return input.stop_value(f"{kind} of {words}", found);
};

/// Gives an unknown name to `skipped`, where the caller asked for it, or counts it where that is full, and goes back to
/// the start of what it stood in, for the reader to step over. Any other error stays one.
pub const Input.unknown_skip := fn(input: *mut Input, stopped: Stopped, mark: Mark) -> Result(void, Stopped) {
    if not input.is_unknown or stopped is .out_of_memory {
        return .error(stopped);
    }
    if let .some(failure) := input.failure and let .some(skipped) := input.skipped {
        if let .some(before) := input.unlisted {
            input.skipped_count();
            input.memory.scope_end(before.memory);
            if let .some(temporary) := before.temporary {
                context.temporary.scope_end(temporary);
            }
            input.unlisted = .none;
        } else {
            _ = skipped.push(failure)!;
        }
        log.count("serde.read.skipped", 1);
        input.is_unknown = false;
        input.failure = .none;
        input.restore(mark);
        return .{};
    }
    return .error(stopped);
};

/// Under `check`, notes the error of a value and goes back to its start, for the reader to skip it. The value is then
/// missing from what it stands in, and nothing looks into that.
pub const Input.recover := fn(input: *mut Input, stopped: Stopped, mark: Mark) -> Result(void, Stopped) {
    if input.findings is .none or stopped is .out_of_memory {
        return .error(stopped);
    }
    // A declaration of an `.nc` file that failed before leaves no failure: it is in the list already.
    if let .some(failure) := input.failure {
        switch failure {
            case .type_differs(_), .value_refused(_), .redacted(_), .cycle(_), .unknown_name(_): {
                input.refuse(failure)!;
            };
            case _: {
                return .error(stopped);
            };
        }
    }
    input.failure = .none;
    input.is_unknown = false;
    input.restore(mark);
};

pub const Input.enter := fn(input: *mut Input) -> Result(void, Stopped) {
    if input.depth >= DEPTH_MAX {
        let failure := input.failure_here(f"at most {DEPTH_MAX} levels", "one more");
        return .error(input.stop(.limit_exceeded(failure)));
    }
    input.depth += 1;
};

pub const Input.leave := fn(input: *mut Input) {
    input.depth -= 1;
};

/// The error a caller sees.
pub const Input.error := fn(input: *mut Input, stopped: Stopped) -> Error {
    if stopped is .out_of_memory and not (input.failure is .some(.out_of_memory(_))) {
        // Full outside every step, at the root.
        return input.memory_failure();
    }
    return input.failure.or(.limit_exceeded(input.failure_here(f"at most {FINDINGS_MAX} errors", "more")));
};

/// Names met in one object, each once. A handful are compared, and past them they are hashed, so that no name costs
/// more the more there are. The room of the handful is the parser's, one for each object that is open at once, since
/// every struct being read has one of these on the stack, `FRAMES_MAX`; the hash set lies in the scratch arena.
pub const Names := struct {
    few: Slice(*mut String) = .{};
    count: u64 = 0;
    many: ?*mut set.Set(String) = .none;
};

/// The names that `Names.few` compares before it hashes.
pub const NAMES_FEW: u64 = 8;

/// Whether the name is new. A `Names` without room takes its handful from the scratch arena at the first name.
pub const Names.add := fn(names: *mut Names, name: String, scratch: *mut arena.Arena) -> Result(b8, arena.OutOfMemory) {
    if let .some(many) := names.many {
        return many.insert(name);
    }
    if names.few.count == 0 {
        names.few = scratch.push_uninitialized(String, NAMES_FEW)!;
    }
    for known in names.few[..names.count] {
        if *known == name {
            return .value(false);
        }
    }
    if names.count < NAMES_FEW {
        names.few[names.count] = name;
        names.count += 1;
        return .value(true);
    }
    let room := scratch.push_uninitialized(set.Set(String), 1)!;
    room[0] = .create(scratch);
    names.many = .some(&mut room[0]);
    for known in names.few {
        _ = room[0].insert(*known)!;
    }
    return room[0].insert(name);
};

/// A buffer as it was before a write that failed. Where a cap refused, the buffer still says so.
pub const output_restore := fn(out: *mut text.Buffer, before: text.Buffer) {
    let refused := out.refused_bytes();
    *out = before;
    if let .some(bytes) := refused {
        _ = out.reserve(bytes);
    }
};

/// The end of every read: counts it, and logs why it failed.
pub const read_finish := fn(T: type, form: String, input: *mut Input, read: Result(?T, Stopped)) -> Result(T, Error) {
    log.count("serde.read.documents", 1);
    log.count("serde.read.bytes", input.bytes.count);
    log.count("serde.read.values", input.values);
    let stopped: Stopped = switch read {
        case .value(.some(value)): {
            return .value(value);
        };
        // Only behind an error that `check` noted, and every caller with a list of those asks it first.
        case .value(.none): { input.stop_value(type_words(T), "a value with an error in it") };
        case .error(met): { met };
    };
    let failure := input.error(stopped);
    log.count("serde.read.refused", 1);
    log.debug("a document was refused", .{ form, type_name = meta.type_info(T).name, failure });
    return .error(failure);
};

pub const write_finish := fn(
    T: type,
    form: String,
    input: *mut Input,
    bytes: u64,
    written: Result(void, Stopped),
) -> Result(void, Error) {
    log.count("serde.write.documents", 1);
    log.count("serde.write.bytes", bytes);
    log.count("serde.write.values", input.values);
    if let .error(stopped) := written {
        let failure := input.error(stopped);
        log.count("serde.write.refused", 1);
        log.debug("a value was not written", .{ form, type_name = meta.type_info(T).name, failure });
        return .error(failure);
    }
};

/// Longest spelling of an integer: the sign and the 39 digits of a 128 bit one.
const INTEGER_BYTES_MAX: u64 = 40;

/// The decimal digits of an integer, written to `out` from a room on the stack, so that no text is made for them.
pub const integer_write := fn(out: *mut text.Buffer, value: $N) -> Result(void, arena.OutOfMemory) {
    let mut room: u8[INTEGER_BYTES_MAX] = .{};
    let mut digits := io.Writer.over(room[..]);
    _ = text.message_write(&mut digits, f"{value}");
    return out.write(digits.written());
};

pub const is_whitespace := fn(byte: u8) -> b8 {
    // No escape spells a carriage return.
    return byte == ' ' or byte == '\n' or byte == '\t' or byte == 0x0D;
};

pub const is_word := fn(byte: u8) -> b8 {
    return text.is_letter_or_digit(byte) or byte == '_';
};

// What the text readers share

/// The byte at the front, 0 at the end, which no text form takes anywhere.
pub const Input.front := fn(input: *Input) -> u8 {
    return if input.position < input.bytes.count { input.bytes[input.position] } else { 0 };
};

pub const Input.front_words := fn(input: *Input) -> String {
    if input.position >= input.bytes.count {
        return "the end";
    }
    let byte := input.bytes[input.position];
    return if 0x20 < byte and byte < 0x7F { f"`{char.from(byte).or('?')}`" } else { f"byte 0x{byte:0>2x}" };
};

/// Skips whitespace, and `//` comments in the nya forms.
pub const Input.space_skip := fn(input: *mut Input, comments: b8) -> Result(void, Stopped) {
    loop limit none {
        while is_whitespace(input.front()) limit none {
            input.position += 1;
        }
        let rest := input.bytes[input.position..];
        if not comments or not text.starts_with(rest, "//".bytes()) {
            return .{};
        }
        let count := text.find(rest, "\n".bytes()).or(rest.count);
        if let .error(.invalid_utf8(at)) := text.from_utf8(rest[..count]) {
            input.position += at;
            return .error(input.stop_syntax("UTF-8", input.front_words()));
        }
        input.position += count;
    }
};

pub const Input.byte_expect := fn(input: *mut Input, byte: u8) -> Result(void, Stopped) {
    if input.front() != byte {
        return .error(input.stop_syntax(f"`{char.from(byte).or('?')}`", input.front_words()));
    }
    input.position += 1;
};

pub const Input.word_expect := fn(input: *mut Input, word: String) -> Result(void, Stopped) {
    let start := input.position;
    if input.word_read() != word {
        input.position = start;
        return .error(input.stop_syntax(f"`{word}`", input.front_words()));
    }
};

/// The letters, digits and `_` at the front, all ASCII.
pub const Input.word_read := fn(input: *mut Input) -> String {
    let start := input.position;
    while is_word(input.front()) limit none {
        input.position += 1;
    }
    return text.from_utf8(input.bytes[start .. input.position]).or("");
};

/// One number token, R-262: a digit and what belongs to it, a `-` before it taken too.
pub const Input.number_read := fn(input: *mut Input) -> Result(String, Stopped) {
    let start := input.position;
    if input.front() == '-' {
        input.position += 1;
    }
    let digits := input.position;
    let is_hexadecimal := text.starts_with(input.bytes[digits..], "0x".bytes());
    let mut has_point := false;
    let mut last: u8 = 0;
    loop limit none {
        let byte := input.front();
        let is_sign := (byte == '+' or byte == '-') and (if is_hexadecimal {
            last == 'p' or last == 'P'
        } else {
            last == 'e' or last == 'E'
        });
        let is_point := byte == '.' and not has_point and (if is_hexadecimal {
            begins_hexadecimal_fraction(input.bytes[input.position + 1..])
        } else {
            text.is_digit(last)
        });
        if is_point {
            has_point = true;
        } else if not is_word(byte) and not is_sign {
            break;
        }
        last = byte;
        input.position += 1;
    }
    let count := input.position - start;
    // Without a first digit there is none to look at.
    if input.position == digits or not text.is_digit(input.bytes[digits]) or count > NUMBER_BYTES_MAX {
        input.position = start;
        return .error(input.stop_syntax(f"a number of at most {NUMBER_BYTES_MAX} bytes", input.front_words()));
    }
    return .value(text.from_utf8(input.bytes[start .. input.position]).or(""));
};

/// Whether the point of a `0x` token stands before `bytes`, rather than that of a member, as in `0xFF.abs()`.
const begins_hexadecimal_fraction := fn(bytes: Slice(*u8)) -> b8 {
    let mut count: u64 = 0;
    while count < bytes.count and text.hex_digit_value(bytes[count]) is .some(_) limit none {
        count += 1;
    }
    let has_exponent := count > 0 and count < bytes.count and (bytes[count] == 'p' or bytes[count] == 'P');
    return has_exponent or (count > 0 and text.is_digit(bytes[0]));
};

/// How a form escapes a character in a string.
pub const Escapes := enum {
    /// Half a surrogate pair is an error.
    json;
    /// Half a surrogate pair is U+FFFD.
    json_replacing;
    /// R-106.
    nya;
    /// R-106 up to a hole's `{` too, R-281, which stays at the front.
    interpolated;
};

/// The bytes from `start` to the quote that ends the string, or the end of the document. No decoded string is longer:
/// an escape is two bytes or more and stands for one of at most four, and `{{` is two for one.
const quoted_bound := fn(bytes: Slice(*u8), start: u64, escapes: Escapes) -> u64 {
    let mut end := start;
    while end < bytes.count limit none {
        let byte := bytes[end];
        let is_hole := byte == '{' and escapes == .interpolated;
        let is_brace := is_hole and text.starts_with(bytes[end..], "{{".bytes());
        if byte == '"' or (is_hole and not is_brace) {
            break;
        }
        end += if byte == '\\' or is_brace { 2 } else { 1 };
    }
    return math.min(end, bytes.count) - start;
};

/// The text from after the opening quote to the closing one, which it takes: a view of the document where it holds no
/// escape, else decoded into one run of the scratch arena that `quoted_bound` sizes.
pub const Input.quoted_read := fn(input: *mut Input, escapes: Escapes) -> Result(String, Stopped) {
    let mut room: Slice(*mut u8) = .{};
    let mut written: u64 = 0;
    let mut is_built := false;
    let mut start := input.position;
    loop limit none {
        while input.position < input.bytes.count limit none {
            let byte := input.bytes[input.position];
            if byte == '"' or byte == '\\' or byte < 0x20 or (byte == '{' and escapes == .interpolated) {
                break;
            }
            input.position += 1;
        }
        let run_bytes := input.bytes[start .. input.position];
        let run := switch text.from_utf8(run_bytes) {
            case .value(run): { run };
            case .error(.invalid_utf8(at)): {
                input.position = start + at;
                return .error(input.stop_syntax("UTF-8", input.front_words()));
            };
        };
        let byte := input.front();
        let is_brace := byte == '{' and text.starts_with(input.bytes[input.position..], "{{".bytes());
        if byte == '"' or (byte == '{' and not is_brace) {
            // The quote of an `f"..."` stays too, which tells its end from a hole.
            input.position += if byte == '"' and escapes != .interpolated { 1 } else { 0 };
            if not is_built {
                return .value(run);
            }
            written += run_place(room, written, run_bytes);
            return .value(.{ start = room.start, count = written });
        }
        if byte != '\\' and not is_brace {
            return .error(input.stop_syntax("the rest of a string", input.front_words()));
        }
        if not is_built {
            room = input.scratch().push_uninitialized(u8, quoted_bound(input.bytes, start, escapes))!;
            is_built = true;
        }
        written += run_place(room, written, run_bytes);
        if is_brace {
            room[written] = '{';
            written += 1;
            input.position += 2;
        } else {
            let encoded := text.encode(input.escape_read(escapes)!);
            copy(room[written .. written + encoded.count], encoded.bytes[..encoded.count]);
            written += encoded.count;
        }
        start = input.position;
    }
};

/// Copies a run of the document into the decoded string at `at`, and says how many bytes it was.
const run_place := fn(room: Slice(*mut u8), at: u64, run: Slice(*u8)) -> u64 {
    copy(room[at .. at + run.count], run);
    return run.count;
};

const Input.escape_read := fn(input: *mut Input, escapes: Escapes) -> Result(char, Stopped) {
    let is_json := escapes == .json or escapes == .json_replacing;
    input.position += 1;
    let escape := input.front();
    if escape == 'u' {
        input.position += 1;
        return if is_json { input.json_unicode_read(escapes == .json_replacing) } else { input.nya_unicode_read() };
    }
    let read: ?char = if is_json {
        switch escape {
            case '"': { .some('"') };
            case '\\': { .some('\\') };
            case '/': { .some('/') };
            case 'b': { .some('\u{8}') };
            case 'f': { .some('\u{C}') };
            case 'n': { .some('\n') };
            case 'r': { .some('\u{D}') };
            case 't': { .some('\t') };
            case _: { .none };
        }
    } else {
        switch escape {
            case 'n': { .some('\n') };
            case 't': { .some('\t') };
            case '0': { .some('\0') };
            case '\\': { .some('\\') };
            case '"': { .some('"') };
            case '\'': { .some('\'') };
            case _: { .none };
        }
    };
    let .some(character) := read else {
        return .error(input.stop_syntax("an escape", input.front_words()));
    };
    input.position += 1;
    return .value(character);
};

/// The braces after `\u` and what is in them.
const Input.nya_unicode_read := fn(input: *mut Input) -> Result(char, Stopped) {
    input.byte_expect('{')!;
    let start := input.position;
    let mut value: u32 = 0;
    while let .some(digit) := text.hex_digit_value(input.front()) limit iterations 7 {
        if input.position == start + 6 {
            break;
        }
        value = value * 16 + digit;
        input.position += 1;
    }
    let made := if input.position == start { .none } else { char.from(value) };
    let .some(character) := made else {
        input.position = start;
        return .error(input.stop_syntax("a character's number", input.front_words()));
    };
    input.byte_expect('}')!;
    return .value(character);
};

/// The digits after `\u`, with those of the `\u` that completes a surrogate pair. Half a pair is no character, and only
/// replaced where the caller asked for it.
const Input.json_unicode_read := fn(input: *mut Input, is_replacing: b8) -> Result(char, Stopped) {
    let start := input.position - 2;
    let unit := input.hexadecimal_read()!;
    let behind := input.position;
    if 0xD800 <= unit and unit < 0xDC00 and text.starts_with(input.bytes[behind..], "\\u".bytes()) {
        input.position += 2;
        let low := input.hexadecimal_read()!;
        if 0xDC00 <= low and low < 0xE000 {
            let scalar := 0x10000 + ((unit - 0xD800) << 10) + (low - 0xDC00);
            return .value(char.from(scalar).or('\u{FFFD}'));
        }
        input.position = behind;
    }
    if let .some(character) := char.from(unit) {
        return .value(character);
    }
    if is_replacing {
        return .value('\u{FFFD}');
    }
    input.position = start;
    let found := text.from_utf8(input.bytes[start .. behind]).or("half a pair");
    return .error(input.stop_syntax("both halves of a surrogate pair", found));
};

const Input.hexadecimal_read := fn(input: *mut Input) -> Result(u32, Stopped) {
    let mut value: u32 = 0;
    for _ in 0 .. 4 {
        let .some(digit) := text.hex_digit_value(input.front()) else {
            return .error(input.stop_syntax("a hexadecimal digit", input.front_words()));
        };
        value = value * 16 + digit;
        input.position += 1;
    }
    return .value(value);
};

pub const Input.character_literal_read := fn(input: *mut Input) -> Result(char, Stopped) {
    input.byte_expect('\'')!;
    let character := if input.front() == '\\' {
        input.escape_read(.nya)!
    } else {
        let is_character := input.front() >= 0x20 and input.front() != '\'';
        let decoded := text.decode(input.bytes[input.position..]);
        let .character(read) := decoded else {
            return .error(input.stop_syntax("a character", input.front_words()));
        };
        if not is_character {
            return .error(input.stop_syntax("a character", input.front_words()));
        }
        input.position += read.count;
        read.value
    };
    input.byte_expect('\'')!;
    return .value(character);
};

/// The next bytes, whose count nothing has checked yet.
pub const Input.take := fn(input: *mut Input, count: u64, expected: String) -> Result(Slice(*u8), Stopped) {
    if count > input.bytes.count - input.position {
        return .error(input.stop_syntax(expected, f"{input.bytes.count - input.position} bytes to the end"));
    }
    let taken := input.bytes[input.position .. input.position + count];
    input.position += count;
    return .value(taken);
};

pub const Input.number_take := fn(input: *mut Input, N: type) -> Result(N, Stopped) {
    const SIZE := meta.type_info(N).size;
    let mut value: N = 0;
    copy(meta.bytes_mut(&mut value), input.take(SIZE, type_words(N))!);
    return .value(value);
};

/// The count of what takes at least `bytes_min` bytes each, so that no count outgrows the document.
pub const Input.count_take := fn(input: *mut Input, bytes_min: u64 = 1) -> Result(u64, Stopped)
requires bytes_min > 0
{
    let start := input.position;
    let count := input.number_take(u32)!;
    let most := (input.bytes.count - input.position) / bytes_min;
    if count > most {
        input.position = start;
        return .error(input.stop_syntax(f"at most {most} elements", f"{count}"));
    }
    return .value(count);
};

pub const Input.string_take := fn(input: *mut Input) -> Result(String, Stopped) {
    let count := input.count_take()!;
    let start := input.position;
    return switch text.from_utf8(input.take(count, "text")!) {
        case .value(held): { .value(held) };
        case .error(.invalid_utf8(at)): {
            input.position = start + at;
            .error(input.stop_syntax("UTF-8", "another byte"))
        };
    };
};
