//! Reads `.nc` configuration, R-410, R-411: evaluates its expressions as the walk over the type asks for them.
//!
//! Both branches of an `if` are checked and one is evaluated. In the other nothing traps: what would have is a value
//! that is missing and has a type, `Held.unknown`, and the check goes on behind it.
scope nc_evaluator;

const .{ arena, convert, iter, list, log, map, math, meta, text, types } := scope "std";
const exact := scope "std/serde/exact";

const .{
    Error,
    Input,
    Mark,
    Step,
    Stopped,
    path_text,
    read_finish,
    CALLS_MAX,
    DEPTH_MAX,
    FOUND_BYTES_MAX,
    REDACTED,
} := scope "std/serde/input";
const .{ Declaration, Expression, ExpressionKind, Link, NcParser, NOTHING } := scope "std/serde/nc_parser";
const .{
    Held,
    Operand,
    Reached,
    are_alike,
    both_words,
    count_of,
    exact_of,
    has_count,
    held_equal,
    held_index,
    held_order,
    held_types,
    held_words,
    is_character_held,
    is_comparison,
    is_equality,
    is_equatable,
    is_held,
    is_known,
    is_literal_held,
    is_stated,
    is_text_held,
    number_get,
    number_under,
    number_wrap,
    order_fits,
    reached_make,
    root_type,
    text_bytes,
    unknown_of,
    value_in,
} := scope "std/serde/nc_value";
const .{ raw_check } := scope "std/serde/json";
const .{
    Secrecy,
    Serializable,
    base_get,
    element_of,
    field_names,
    is_keyed,
    name_find,
    part_secrecy,
    secrecy_of,
    shape_of,
    stored,
    type_words,
    INTEGERS,
    NUMBERS,
    SCALARS,
} := scope "std/serde/type";
const .{
    Container,
    Expressed,
    Found,
    Member,
    Presence,
    Variant,
    base_make,
    child_read,
    document_read,
    list_items,
    rational_convert,
    resolved_read,
    text_make,
} := scope "std/serde/walk";

pub const NcOptions := struct(T: type) {
    source: String = "";
    /// The value of a lower file, whose fields this one may leave out and name.
    base: ?*T = .none;
    /// The expressions evaluated at most.
    steps_max: u64 = 1048576;
    /// The bytes of the result at most.
    bytes_max: u64 = 16777216;
    /// Takes the place of each field the file gives.
    sites: ?*mut list.DynamicArray(Site) = .none;
    /// Takes every error the file has, as `check` lists them, and the call then fails with the first.
    findings: ?*mut list.DynamicArray(Error) = .none;
};

/// Where a file gives a field its value.
pub const Site := struct {
    path: String;
    line: u64;
    column: u64;
};

/// Reads a configuration file and evaluates its expressions, R-410. It is the one evaluator, the same at compile time.
pub const nc_parse := fn(
    T: type,
    bytes: Slice(*u8),
    memory: *mut arena.Arena,
    options: NcOptions(T) = .{},
) -> Result(T, Error)
requires T: Serializable
{
    let input: Input = .{
        memory,
        bytes,
        source = options.source,
        is_text = true,
        // Until the steps of the walk say it better.
        is_hidden = secrecy_of(T) != .open,
        findings = options.findings,
    };
    let mut reader: NcReader(root_type(T)) = .{
        input,
        steps_max = options.steps_max,
        bytes_max = options.bytes_max,
        sites = options.sites,
        names = map.Map(String, u32).create(input.scratch()),
        literals = map.Map(u32, LiteralHeld).create(input.scratch()),
        running = list.DynamicArray(u32).create(input.scratch()),
        is_secret = secrecy_of(T) == .secret,
    };
    let read := nc_read(T, &mut reader, options.base);
    log.count("serde.nc.steps", reader.steps);
    return read_finish(T, "nc", &mut reader.input, read);
};

// Evaluating

/// What stands in a literal without a type: its value, once a name asked for it, and what a branch not taken knows of it.
const LiteralHeld := struct {
    held: ?Held = .none;
    outline: ?Held = .none;
};

/// The reader of `.nc` for the walk over a type, and the evaluator behind it.
const NcReader := struct(Root: type) {
    input: Input;
    expressions: Slice(*mut Expression) = .{};
    declarations: Slice(*mut Declaration) = .{};
    /// The position of each declaration, by its name.
    names: map.Map(String, u32);
    /// What stands in each literal without a type that a name asked for, by the expression's number: kept apart from
    /// the expressions, which most of are no such literal, so that an expression stays small.
    literals: map.Map(u32, LiteralHeld);
    lower: ?*Root = .none;
    /// The declarations being evaluated, for the path of a cycle.
    running: list.DynamicArray(u32);
    /// The declaration whose value comes next.
    pending: ?u32 = .none;
    /// Until the root's struct is opened.
    is_at_root: b8 = true;
    steps: u64 = 0;
    steps_max: u64;
    bytes_held: u64 = 0;
    bytes_max: u64;
    sites: ?*mut list.DynamicArray(Site) = .none;
    /// The whole file is one secret. Then no part of it can reach a place that shows, and the rules about its secrets
    /// have nothing to keep.
    is_secret: b8;
};

pub const NcReader.HAS_EXPRESSIONS: b8 = true;

pub const NcReader.MAPS_ARE_OBJECTS: b8 = false;

const nc_read := fn(T: type, reader: *mut NcReader($Root), base: ?*T) -> Result(?T, Stopped) {
    // The caller's list may hold the errors of another file.
    let start := if let .some(findings) := reader.input.findings { findings.items.count } else { 0 };
    if let .some(lower) := base {
        reader.lower = .some(root_find(Root, lower, reader.input.scratch())!);
    }
    let read := document_read(T, reader);
    let .some(findings) := reader.input.findings else {
        return read;
    };
    if let .error(stopped) := read {
        _ = findings.push(reader.input.error(stopped))!;
    }
    if findings.items.count > start {
        return .error(reader.input.stop(findings.items[start]));
    }
    return read;
};

const root_find := fn(Root: type, value: *$T, lower_scratch: *mut arena.Arena) -> Result(*Root, arena.OutOfMemory)
limit depth CALLS_MAX
{
    if T == Root {
        return .value(value);
    } else if shape_of(T) == .pointer {
        return root_find(Root, *value, lower_scratch);
    } else {
        let room := lower_scratch.push_uninitialized(element_of(T), 1)!;
        room[0] = base_get(value);
        return root_find(Root, &room[0], lower_scratch);
    }
};

pub const NcReader.lower := fn(reader: *NcReader($Root), T: type) -> ?*T {
    if T == Root {
        return reader.lower;
    } else {
        return .none;
    }
};

pub const NcReader.begin := fn(reader: *mut NcReader($Root), _: type) -> Result(void, Stopped) {
    if reader.input.bytes.count >= NOTHING {
        // An expression has a number of 32 bits, and each takes a byte at least.
        let failure := reader.input.failure_at(0, f"a file below {NOTHING} bytes", "a larger one");
        return .error(reader.input.stop(.limit_exceeded(failure)));
    }
    let mut parser: NcParser = .{
        input = &mut reader.input,
        expressions = list.DynamicArray(Expression).create(reader.input.scratch()),
        declarations = list.DynamicArray(Declaration).create(reader.input.scratch()),
        names = map.Map(String, u32).create(reader.input.scratch()),
        name_rooms = list.DynamicArray(Slice(*mut String)).create(reader.input.scratch()),
    };
    parser.declarations_read()!;
    reader.names = parser.names;
    reader.expressions = parser.expressions.items;
    reader.declarations = parser.declarations.items;
    if shape_of(Root) == .structure {
        for declaration in reader.declarations {
            if declaration.is_let and name_find(field_names(Root), declaration.name) is .some(_) {
                reader.input.position = declaration.offset;
                return .error(reader.input.stop_syntax("a name that no field has", declaration.name));
            }
        }
        return .{};
    }
    reader.is_at_root = false;
    for (index, declaration) in reader.declarations |> iter.enumerate() {
        if not declaration.is_let {
            if reader.pending is .some(_) {
                reader.input.position = declaration.offset;
                return .error(reader.input.stop_syntax(f"one const, a {type_words(Root)}", "another"));
            }
            reader.pending = .some(convert.exact(u32, index));
        }
    }
    if reader.pending is .none {
        let failure := reader.input.failure_at(reader.input.bytes.count, f"a const, a {type_words(Root)}", "none");
        return .error(reader.input.stop(.missing_field(failure)));
    }
};

/// What no field named is wrong all the same if it is wrong.
pub const NcReader.end := fn(reader: *mut NcReader($Root)) -> Result(void, Stopped) {
    for index in 0 .. reader.declarations.count {
        if reader.declarations[index].is_let and reader.declarations[index].state == .waiting {
            let mark := reader.input.mark();
            if let .error(stopped) := reader.let_read(convert.exact(u32, index)) {
                reader.input.recover(stopped, mark)!;
            }
        }
    }
};

pub const NcReader.value_offset := fn(reader: *NcReader($Root)) -> u64 {
    let index := if let .some(pending) := reader.pending {
        reader.declarations[pending].value
    } else {
        reader.input.current
    };
    return if index < reader.expressions.count { reader.expressions[index].start } else { 0 };
};

pub const NcReader.end_offset := fn(reader: *NcReader($Root)) -> u64 {
    // The root's fields end with the file, another struct at its `}`.
    let is_root := reader.input.path is .none and reader.input.current == NOTHING;
    return if is_root { reader.input.bytes.count } else { reader.expressions[reader.input.current].end - 1 };
};

/// The walk comes back to where a value started, and goes on from there.
pub const NcReader.skip := fn(_: *mut NcReader($Root)) -> Result(void, Stopped) {
    return .{};
};

pub const NcReader.stop_type := fn(
    reader: *mut NcReader($Root),
    offset: u64,
    expected: String,
    found: String,
) -> Stopped {
    return reader.input.stop(.type_differs(reader.input.failure_at(offset, expected, found)));
};

/// What a constant of a program would not compile with, in a branch not taken too.
pub const NcReader.stop_value := fn(
    reader: *mut NcReader($Root),
    offset: u64,
    kind: meta.TrapKind,
    expected: String,
    found: String,
) -> Stopped {
    let mut failure := reader.input.failure_at(offset, expected, found);
    failure.trap = .some(kind);
    return reader.input.stop(.value_refused(failure));
};

/// What a program would trap with is an error, and nothing in a branch it does not take: the caller goes on without a
/// value.
const NcReader.trap_refuse := fn(
    reader: *mut NcReader($Root),
    offset: u64,
    kind: meta.TrapKind,
    expected: String,
    found: String,
) -> Result(void, Stopped) {
    if not reader.input.is_quiet {
        return .error(reader.stop_value(offset, kind, expected, found));
    }
};

/// Goes on from `mark` behind what a program does not evaluate. What is wrong in it is wrong all the same.
const NcReader.quiet_end := fn(
    reader: *mut NcReader($Root),
    mark: Mark,
    checked: Result($V, Stopped),
) -> Result(void, Stopped) {
    if let .error(stopped) := checked {
        reader.input.recover(stopped, mark)!;
    }
    reader.input.restore(mark);
};

const NcReader.charge := fn(
    reader: *mut NcReader($Root),
    offset: u64,
    steps: u64,
    bytes: u64,
) -> Result(void, Stopped) {
    reader.steps = math.add_saturate(reader.steps, steps);
    reader.bytes_held = math.add_saturate(reader.bytes_held, bytes);
    let expected := if reader.steps > reader.steps_max {
        f"at most {reader.steps_max} steps"
    } else if reader.bytes_held > reader.bytes_max {
        f"at most {reader.bytes_max} bytes"
    } else {
        return .{};
    };
    return .error(reader.input.stop(.limit_exceeded(reader.input.failure_at(offset, expected, "more"))));
};

/// Bytes read or compared again, and members of a literal looked through, are steps as well: a short expression may ask
/// for as many as the file holds.
const NcReader.bytes_charge := fn(reader: *mut NcReader($Root), offset: u64, bytes: u64) -> Result(void, Stopped) {
    reader.charge(offset, bytes / BYTES_PER_STEP, 0)!;
};

const BYTES_PER_STEP: u64 = 64;

/// What the rules about secrets make of a value.
const NcReader.guarded := fn(reader: *NcReader($Root), secrecy: Secrecy) -> Secrecy {
    return if reader.is_secret { .open } else { secrecy };
};

/// The value of the expression a field stands at, or `.literal` for one that takes its type from the field, which the
/// walk goes into itself.
pub const NcReader.expression_read := fn(reader: *mut NcReader($Root), T: type) -> Result(Expressed(T), Stopped)
limit depth CALLS_MAX
{
    let is_secret := reader.input.secret is .some(_) and not reader.is_secret;
    if let .some(index) := reader.pending {
        reader.pending = .none;
        // The field may carry the tag that its type does not.
        let read := if is_secret {
            reader.declaration_read(index, T, .secret)!
        } else {
            reader.declaration_read(index, T, secrecy_of(T))!
        };
        return .value(.value(if let .some(value) := read { .some(*value) } else { .none }));
    }
    if reader.is_at_root {
        return .value(.literal);
    }
    let index := reader.input.current;
    let expression := &reader.expressions[index];
    reader.charge(expression.start, 1, meta.type_info(T).size)!;
    switch expression.kind {
        case .record, .items, .tuple, .variant: {
            return .value(.literal);
        };
        case .name, .member, .index: {
            let reached := reader.path_reach(index)!;
            if (reached.secrecy == .secret) != is_secret {
                let expected := if is_secret { "a literal or another #secret field" } else { type_words(T) };
                return .error(reader.stop_type(expression.start, expected, "a value that differs in #secret"));
            }
            if reached.secrecy != .open {
                // Whole, into its own type alone.
                if not is_held(T, &reached.held) {
                    return .error(reader.stop_type(expression.start, type_words(T), held_words(&reached.held)));
                }
                let value := value_in(T, &reached.held);
                return .value(.value(if let .some(found) := value { .some(*found) } else { .none }));
            }
            return .value(.value(reader.held_store(T, &reached.held, expression.start)!));
        };
        case .number: {
            return .value(.value(reader.held_store(T, &reader.number_evaluate(expression)!, expression.start)!));
        };
        case .text, .character, .boolean: {
            return .value(.value(reader.held_store(T, &reader.evaluate(index)!, expression.start)!));
        };
        case _: {
            // A sign before a number is part of how a literal is written.
            let is_literal := expression.kind == .negate and reader.expressions[expression.left].kind == .number;
            if is_secret and not is_literal {
                return .error(
                    reader.stop_type(expression.start, "a literal or another #secret field", "an expression"),
                );
            }
            if expression.kind != .choose {
                return .value(.value(reader.held_store(T, &reader.evaluate(index)!, expression.offset)!));
            }
            let (taken, other) := reader.choice(expression)!;
            let mark := reader.input.mark();
            reader.input.is_quiet = true;
            reader.quiet_end(mark, reader.branch_read(T, other))!;
            return .value(.value(reader.branch_read(T, taken)!));
        };
    }
};

const NcReader.branch_read := fn(reader: *mut NcReader($Root), T: type, index: u32) -> Result(?T, Stopped)
limit depth CALLS_MAX
{
    let input := &mut reader.input;
    input.frame_begin()!;
    defer input.frame_end();
    let mark := input.mark();
    input.current = index;
    input.branch = .some(reader.expressions[index].start);
    input.enter()!;
    let value := resolved_read(T, reader)!;
    input.restore(mark);
    return .value(value);
};

/// The branch an `if` takes and the one it does not.
const NcReader.choice := fn(reader: *mut NcReader($Root), expression: *Expression) -> Result((u32, u32), Stopped)
limit depth CALLS_MAX
{
    let is_first := reader.condition(expression.left)!.or(true);
    return .value(if is_first { (expression.right, expression.other) } else { (expression.other, expression.right) });
};

/// `.none` for one without a value, in a branch not taken.
const NcReader.condition := fn(reader: *mut NcReader($Root), index: u32) -> Result(?b8, Stopped)
limit depth CALLS_MAX
{
    return reader.truth_of(&reader.evaluate(index)!, reader.expressions[index].start);
};

const NcReader.truth_of := fn(reader: *mut NcReader($Root), held: *Held, offset: u64) -> Result(?b8, Stopped) {
    return reader.held_store(b8, held, offset);
};

/// The result of a comparison or a logical operator, which has the type `b8` as in code and is no literal.
const NcReader.truth_make := fn(reader: *mut NcReader($Root), value: ?b8, offset: u64) -> Result(Held, Stopped) {
    return if let .some(truth) := value { reader.place_make(truth, offset) } else { .value(unknown_of(b8)) };
};

/// Evaluates a declaration as its field's type the first time and keeps the value, `.none` where it has none for an
/// error that `check` noted.
const NcReader.declaration_read := fn(
    reader: *mut NcReader($Root),
    index: u32,
    T: type,
    $secrecy: Secrecy,
) -> Result(?*T, Stopped)
limit depth CALLS_MAX
{
    let declaration := &mut reader.declarations[index];
    if declaration.state == .done and let .place(any) := declaration.held {
        return .value(meta.cast(T, any));
    }
    if declaration.state == .failed {
        return .value(.none);
    }
    if declaration.stated.count > 0 and not is_stated(T, declaration.stated) {
        declaration.state = .failed;
        return .error(reader.stop_type(declaration.stated_offset, type_words(T), declaration.stated));
    }
    let mark := reader.declaration_begin(index)!;
    let step: Step = .{ name = declaration.name, offset = reader.value_offset() };
    let is_field := shape_of(Root) == .structure;
    let read := child_read(T, reader, if is_field { .some(&step) } else { .none }, secrecy);
    reader.declaration_end(index, mark, read is .value(.some(_)));
    let .some(value) := read! else {
        return .value(.none);
    };
    let room := reader.input.scratch().push_uninitialized(T, 1)!;
    room[0] = value;
    declaration.held = .place(meta.any(&room[0]));
    return .value(.some(&room[0]));
};

const NcReader.declaration_begin := fn(reader: *mut NcReader($Root), index: u32) -> Result(Mark, Stopped) {
    let declaration := &mut reader.declarations[index];
    let mark := reader.reference_begin(declaration.offset)!;
    _ = reader.running.push(index)!;
    declaration.state = .running;
    reader.input.current = declaration.value;
    reader.input.is_quiet = false;
    reader.input.is_helper = false;
    return .value(mark);
};

/// Follows a name to a value that is still to be evaluated, and leaves what asked for it behind, a secret around it
/// too. The levels start anew there, and `frames` counts them all.
const NcReader.reference_begin := fn(reader: *mut NcReader($Root), offset: u64) -> Result(Mark, Stopped) {
    let input := &mut reader.input;
    let mark := input.mark();
    input.path = .none;
    input.secret = .none;
    _ = input.step_begin(.none, if reader.is_secret { .secret } else { .open }, type_words(Root));
    input.branch = .none;
    input.references += 1;
    input.depth = 0;
    if input.references > DEPTH_MAX {
        let failure := input.failure_at(offset, f"a chain of at most {DEPTH_MAX} names", "one more");
        return .error(input.stop(.limit_exceeded(failure)));
    }
    return .value(mark);
};

const NcReader.declaration_end := fn(reader: *mut NcReader($Root), index: u32, mark: Mark, is_done: b8) {
    reader.declarations[index].state = if is_done { .done } else { .failed };
    _ = reader.running.pop();
    reader.input.restore(mark);
};

/// The value of a helper: a number, a text and a character keep no type unless one is stated.
const NcReader.let_read := fn(reader: *mut NcReader($Root), index: u32) -> Result(Held, Stopped)
limit depth CALLS_MAX
{
    let declaration := &mut reader.declarations[index];
    if declaration.state == .done {
        return .value(declaration.held);
    }
    if declaration.state == .failed {
        // Its type is not known either, so whatever asks for it has no value and no error of its own.
        return .value(.unknown(.none));
    }
    reader.input.frame_begin()!;
    defer reader.input.frame_end();
    let mark := reader.declaration_begin(index)!;
    let step: Step = .{ name = declaration.name, offset = reader.value_offset() };
    _ = reader.input.step_begin(.some(&step), .open, "");
    let read := reader.let_value(declaration);
    if let .error(stopped) := read {
        reader.input.memory_note(stopped);
    }
    // Without a value only behind an error that `check` noted.
    let is_whole := if let .value(held) := read { is_known(&held) } else { false };
    reader.declaration_end(index, mark, is_whole);
    declaration.held = read!;
    return .value(declaration.held);
};

/// What a branch not taken knows of a `let` without a value: what its expression gives where it is not evaluated
/// either. An error in it is not told here, since every `let` is evaluated for itself in the end.
const NcReader.let_outline := fn(reader: *mut NcReader($Root), index: u32) -> Result(Held, Stopped)
limit depth CALLS_MAX
{
    let declaration := &mut reader.declarations[index];
    if let .some(held) := declaration.outline {
        return .value(held);
    }
    let mut outline: Held = .unknown(.none);
    if declaration.stated.count > 0 {
        unroll for Named in held_types(Root) {
            if is_stated(*Named, declaration.stated) and reader.guarded(secrecy_of(*Named)) == .open {
                outline = unknown_of(*Named);
            }
        }
    } else {
        reader.input.frame_begin()!;
        defer reader.input.frame_end();
        let mark := reader.reference_begin(declaration.offset)!;
        let findings := reader.input.findings;
        reader.input.findings = .none;
        reader.input.current = declaration.value;
        let step: Step = .{ name = declaration.name, offset = reader.value_offset() };
        _ = reader.input.step_begin(.some(&step), .open, "");
        let read := reader.let_value(declaration);
        reader.input.findings = findings;
        if let .error(stopped) := read {
            reader.input.memory_note(stopped);
        }
        reader.input.restore(mark);
        if let .error(stopped) := read {
            if stopped is .out_of_memory or reader.input.failure is .some(.limit_exceeded(_)) {
                return .error(stopped);
            }
            reader.input.failure = .none;
            reader.input.is_unknown = false;
        }
        outline = read.or(outline);
    }
    declaration.outline = .some(outline);
    return .value(outline);
};

const NcReader.let_value := fn(reader: *mut NcReader($Root), declaration: *Declaration) -> Result(Held, Stopped)
limit depth CALLS_MAX
{
    if declaration.stated.count > 0 {
        return reader.stated_read(declaration);
    }
    let start := reader.value_offset();
    return switch reader.expressions[declaration.value].kind {
        case .record: {
            reader.literal_check(declaration.value)!;
            .value(.record(declaration.value))
        };
        case .items, .tuple, .variant: {
            .error(reader.stop_type(start, "a value of its own type, or a stated one", "a literal without"))
        };
        case _: { reader.evaluate(declaration.value) };
    };
};

/// Evaluates what stands in a literal without a type, whether or not a path ever goes there.
const NcReader.literal_check := fn(reader: *mut NcReader($Root), index: u32) -> Result(void, Stopped)
limit depth CALLS_MAX
{
    reader.input.frame_begin()!;
    defer reader.input.frame_end();
    let expression := &reader.expressions[index];
    let above := reader.input.path;
    switch expression.kind {
        case .record, .items, .tuple: {
            for (position, member) in expression.members |> iter.enumerate() {
                let start := reader.expressions[member.value].start;
                let step: Step = if expression.kind == .record {
                    .{ above, name = member.name, offset = start }
                } else {
                    .{ above, index = .some(position), offset = start }
                };
                let before := reader.input.step_begin(.some(&step), .open, "");
                defer reader.input.step_end(before);
                let checked := reader.literal_check(member.value);
                if let .error(stopped) := checked {
                    reader.input.memory_note(stopped);
                }
                checked!;
            }
        };
        case .variant: {
            if expression.left != NOTHING {
                reader.literal_check(expression.left)!;
            }
        };
        case _: {
            _ = reader.member_evaluate(index)!;
        };
    }
};

/// What stands in a literal without a type, evaluated once however many names lead there.
const NcReader.member_evaluate := fn(reader: *mut NcReader($Root), index: u32) -> Result(Held, Stopped)
limit depth CALLS_MAX
{
    let expression := &reader.expressions[index];
    let cached := reader.literals.get(index).or(.{});
    if let .some(held) := cached.held {
        return .value(held);
    }
    let is_quiet := reader.input.is_quiet;
    if let .some(held) := cached.outline and is_quiet {
        return .value(held);
    }
    let held := reader.defaulted(&reader.evaluate(index)!, expression.start)!;
    // The evaluation may have cached other literals, so the entry is read again.
    let mut kept := reader.literals.get(index).or(.{});
    if is_quiet {
        kept.outline = .some(held);
    } else {
        kept.held = .some(held);
    }
    reader.literals.put(index, kept)!;
    return .value(held);
};

const NcReader.stated_read := fn(reader: *mut NcReader($Root), declaration: *Declaration) -> Result(Held, Stopped)
limit depth CALLS_MAX
{
    unroll for Named in held_types(Root) {
        if is_stated(*Named, declaration.stated) {
            if reader.guarded(secrecy_of(*Named)) != .open {
                return .error(
                    reader.stop_type(declaration.stated_offset, "a type without #secret", declaration.stated),
                );
            }
            return reader.typed_read(*Named, declaration.value);
        }
    }
    let failure := reader.input.failure_at(declaration.stated_offset, "a type the root reaches", declaration.stated);
    return .error(reader.input.stop(.unknown_name(failure)));
};

/// An expression as a value of `T`, into memory of its own. No member of it is a field of the file.
const NcReader.typed_read := fn(reader: *mut NcReader($Root), T: type, index: u32) -> Result(Held, Stopped)
limit depth CALLS_MAX
{
    let mark := reader.input.mark();
    reader.input.current = index;
    reader.input.is_helper = true;
    let read := resolved_read(T, reader)!;
    reader.input.restore(mark);
    let .some(value) := read else {
        return .value(unknown_of(T));
    };
    return reader.place_make(value, reader.expressions[index].start);
};

const NcReader.place_make := fn(reader: *mut NcReader($Root), value: $T, offset: u64) -> Result(Held, Stopped) {
    reader.charge(offset, 0, meta.type_info(T).size)!;
    let room := reader.input.scratch().push_uninitialized(T, 1)!;
    room[0] = value;
    return .value(.place(meta.any(&room[0])));
};

const NcReader.evaluate := fn(reader: *mut NcReader($Root), index: u32) -> Result(Held, Stopped)
limit depth CALLS_MAX
{
    let expression := &reader.expressions[index];
    reader.input.frame_begin()!;
    defer reader.input.frame_end();
    reader.charge(expression.start, 1, 0)!;
    let held: Held = switch expression.kind {
        case .number: { reader.number_evaluate(expression)! };
        case .text: { .text(.{ value = expression.name, is_literal = true }) };
        case .character: { .character(expression.character) };
        case .boolean: { .boolean(expression.is_true) };
        case .interpolation: { reader.interpolate(expression)! };
        case .name, .member, .index: {
            let reached := reader.path_reach(index)!;
            if reached.secrecy != .open {
                return .error(reader.stop_type(expression.start, "a value without #secret", REDACTED));
            }
            reached.held
        };
        case .negate: { reader.negate(expression)! };
        case .inverse: {
            let value := reader.condition(expression.left)!;
            reader.truth_make(if let .some(truth) := value { .some(not truth) } else { .none }, expression.offset)!
        };
        case .chain: { reader.chain(expression)! };
        case .choose: { reader.choose(expression)! };
        case .convert: { reader.convert(expression)! };
        case .record, .items, .tuple, .variant: {
            return .error(reader.stop_type(expression.start, "a value with a type", "a literal without one"));
        };
    };
    return .value(held);
};

const NcReader.choose := fn(reader: *mut NcReader($Root), expression: *Expression) -> Result(Held, Stopped)
limit depth CALLS_MAX
{
    let (taken, other) := reader.choice(expression)!;
    let mark := reader.input.mark();
    reader.input.is_quiet = true;
    let checked := reader.evaluate(other);
    reader.quiet_end(mark, checked)!;
    let left := checked.or(.unknown(.none));
    let held := reader.evaluate(taken)!;
    if left is .unknown(.none) or held is .unknown(.none) {
        return .value(held);
    }
    // One type holds both: `if a { 1 } else { count }` has the type of `count` whichever it takes.
    if is_literal_held(&held) and not is_literal_held(&left) {
        unroll for Named in held_types(Root) {
            if is_held(*Named, &left) {
                return reader.typed_read(*Named, taken);
            }
        }
    }
    if is_literal_held(&left) and not is_literal_held(&held) {
        unroll for Named in held_types(Root) {
            if is_held(*Named, &held) {
                reader.input.is_quiet = true;
                reader.quiet_end(mark, reader.typed_read(*Named, other))!;
                return .value(held);
            }
        }
    }
    if let .number(number) := held and let .number(unused) := left {
        // `if a { 1 } else { 0.5 }` is no integer.
        if number.form != .integer or unused.form == .integer {
            return .value(held);
        }
        let room := reader.input.scratch().push_uninitialized(exact.Kept, 1)!;
        room[0] = .{
            form = unused.form,
            is_negative = number.is_negative,
            numerator = number.numerator,
            denominator = number.denominator,
        };
        return .value(.number(&room[0]));
    }
    if not are_alike(Root, &held, &left) {
        return .error(reader.stop_type(expression.offset, "two values of one type", both_words(&held, &left)));
    }
    return .value(held);
};

const NcReader.interpolate := fn(reader: *mut NcReader($Root), expression: *Expression) -> Result(Held, Stopped)
limit depth CALLS_MAX
{
    let mut out := text.Buffer.create(reader.input.scratch());
    let mut is_whole := true;
    for member in expression.members {
        out.write(member.name)!;
        let hole := reader.evaluate(member.value)!;
        is_whole = is_whole and is_known(&hole);
        switch hole {
            case .number(number): {
                // Without a type a hole takes the default one, R-261.
                let held: Held = .number(number);
                if number.form == .integer {
                    if let .some(value) := reader.held_store(s32, &held, member.offset)! {
                        out.write(f"{value}")!;
                    }
                } else if let .some(value) := reader.held_store(f64, &held, member.offset)! {
                    out.write(f"{value}")!;
                }
            };
            case .text(held): {
                out.write(held.value)!;
            };
            case .character(character): {
                out.write(character)!;
            };
            case .boolean(value): {
                out.write(if value { "true" } else { "false" })!;
            };
            case .place(any): {
                unroll for Named in held_types(Root) {
                    if let .some(value) := meta.cast(*Named, any) {
                        out.write(f"{*value}")!;
                    }
                }
            };
            case .record(_): {
                return .error(reader.stop_type(member.offset, "a value with a type", "a literal without one"));
            };
            case .unknown(_): {};
        }
        // Before the next one doubles it.
        reader.charge(member.offset, 0, 0)!;
        if out.count > reader.bytes_max {
            reader.charge(member.offset, 0, out.count)!;
        }
    }
    out.write(expression.name)!;
    reader.charge(expression.start, 0, out.count)!;
    let value := out.view().copy(reader.input.memory)!;
    return .value(.text(.{ value, is_literal = false, is_known = is_whole }));
};

// Names and paths

const NcReader.path_reach := fn(reader: *mut NcReader($Root), index: u32) -> Result(Reached, Stopped)
limit depth CALLS_MAX
{
    reader.input.frame_begin()!;
    defer reader.input.frame_end();
    let expression := &reader.expressions[index];
    if expression.kind == .name {
        return reader.name_reach(expression);
    }
    let left := &reader.expressions[expression.left];
    if expression.kind == .member and left.kind == .name {
        // `u32.maximum`.
        unroll for S in SCALARS[..NUMBERS] {
            if left.name == type_words(*S) {
                return .value(.{ held = reader.constant(*S, expression)! });
            }
        }
    }
    reader.charge(expression.start, 1, 0)!;
    reader.input.enter()!;
    let whole := switch left.kind {
        case .name, .member, .index: { reader.path_reach(expression.left)! };
        case _: { Reached.{ held = reader.evaluate(expression.left)! } };
    };
    if whole.secrecy == .secret {
        return .error(reader.stop_type(expression.offset, "a path through no #secret value", REDACTED));
    }
    let reached := if expression.kind == .member {
        reader.member_reach(expression, &whole.held)!
    } else {
        reader.element_reach(expression, &whole.held)!
    };
    reader.input.leave();
    return .value(reached);
};

const NcReader.name_reach := fn(reader: *mut NcReader($Root), expression: *Expression) -> Result(Reached, Stopped)
limit depth CALLS_MAX
{
    reader.bytes_charge(expression.start, expression.name.count)!;
    // A `let` is seen only below its line, as in code.
    if let .some(index) := reader.names.get(expression.name) and
        (not reader.declarations[index].is_let or reader.declarations[index].end <= expression.start)
        {
            let declaration := &reader.declarations[index];
            // A branch not taken evaluates nothing for its sake, and needs no more than the type.
            let is_outlined := reader.input.is_quiet and declaration.state != .done;
            if declaration.state == .running and not is_outlined {
                return .error(reader.stop_cycle(expression, index));
            }
            if declaration.is_let {
                let held := if is_outlined { reader.let_outline(index)! } else { reader.let_read(index)! };
                return .value(.{ held });
            }
            if shape_of(Root) == .structure {
                unroll for field in meta.fields(Root) {
                    if field.name == expression.name {
                        const F := stored(field.type);
                        const SECRECY := part_secrecy(field);
                        let value: ?*F = if is_outlined { .none } else {
                            reader.declaration_read(index, F, SECRECY)!
                        };
                        return .value(reached_make(F, value, reader.guarded(SECRECY)));
                    }
                }
            }
        }
    if let .some(lower) := reader.lower and shape_of(Root) == .structure {
        unroll for field in meta.fields(Root) {
            if field.name == expression.name {
                const F := stored(field.type);
                reader.charge(expression.start, 0, meta.type_info(F).size)!;
                let room := reader.input.scratch().push_uninitialized(F, 1)!;
                room[0] = meta.field_get(*lower, field);
                return .value(reached_make(F, .some(&room[0]), reader.guarded(part_secrecy(field))));
            }
        }
    }
    let failure := reader.input.failure_at(expression.start, "a const, or a let above", expression.name);
    return .error(reader.input.stop(.unknown_name(failure)));
};

/// `a, b, a`.
const NcReader.stop_cycle := fn(reader: *mut NcReader($Root), expression: *Expression, index: u32) -> Stopped {
    let mut path := text.Buffer.create(reader.input.scratch());
    let mut is_inside := false;
    for running in reader.running.items {
        is_inside = is_inside or *running == index;
        if is_inside {
            _ = path.write(text.truncate(reader.declarations[*running].name, FOUND_BYTES_MAX));
            _ = path.write(", ");
        }
    }
    _ = path.write(text.truncate(expression.name, FOUND_BYTES_MAX));
    let mut failure := reader.input.failure_at(expression.start, "a value not built from itself", expression.name);
    if not reader.input.is_hidden {
        // Whole, `DEPTH_MAX` names at most.
        failure.found = path.view().copy(reader.input.memory).or(failure.found);
    }
    return reader.input.stop(.cycle(failure));
};

const NcReader.constant := fn(reader: *mut NcReader($Root), S: type, expression: *Expression) -> Result(Held, Stopped) {
    let value: ?S = if shape_of(S) == .float {
        if expression.name == "infinity" {
            .some(S.infinity)
        } else if expression.name == "nan" {
            .some(S.nan)
        } else if expression.name == "maximum" {
            .some(S.maximum)
        } else if expression.name == "minimum" {
            .some(S.minimum)
        } else {
            .none
        }
    } else if expression.name == "maximum" {
        .some(S.maximum)
    } else if expression.name == "minimum" {
        .some(S.minimum)
    } else {
        .none
    };
    if let .some(held) := value {
        return reader.place_make(held, expression.start);
    }
    let failure := reader.input.failure_at(expression.offset, f"a constant of {type_words(S)}", expression.name);
    return .error(reader.input.stop(.unknown_name(failure)));
};

const NcReader.stop_member := fn(reader: *mut NcReader($Root), expression: *Expression, words: String) -> Stopped {
    let failure := reader.input.failure_at(expression.offset, f"a field of {words}", expression.name);
    return reader.input.stop(.unknown_name(failure));
};

const NcReader.member_reach := fn(
    reader: *mut NcReader($Root),
    expression: *Expression,
    whole: *Held,
) -> Result(Reached, Stopped)
limit depth CALLS_MAX
{
    switch *whole {
        case .unknown(.none): {
            return .value(.{ held = .unknown(.none) });
        };
        case .record(index): {
            let members := reader.expressions[index].members;
            reader.bytes_charge(expression.offset, members.count + expression.name.count)!;
            for member in members {
                if member.name == expression.name {
                    if reader.expressions[member.value].kind == .record {
                        return .value(.{ held = .record(member.value) });
                    }
                    let mark := reader.reference_begin(member.offset)!;
                    let step: Step = .{ name = member.name, offset = reader.expressions[member.value].start };
                    _ = reader.input.step_begin(.some(&step), .open, "");
                    let read := reader.member_evaluate(member.value);
                    if let .error(stopped) := read {
                        reader.input.memory_note(stopped);
                    }
                    reader.input.restore(mark);
                    let held := read!;
                    return .value(.{ held });
                }
            }
            return .error(reader.stop_member(expression, "the literal"));
        };
        case .place(_), .unknown(.some(_)): {
            unroll for Named in held_types(Root) {
                if is_held(*Named, whole) {
                    return reader.field_reach(expression, *Named, value_in(*Named, whole));
                }
            }
        };
        case .text(held): {
            if expression.name == "count" {
                let count := reader.place_make(held.value.count, expression.start)!;
                return .value(.{ held = if held.is_known { count } else { unknown_of(u64) } });
            }
        };
        case _: {};
    }
    return .error(reader.stop_member(expression, held_words(whole)));
};

const NcReader.field_reach := fn(
    reader: *mut NcReader($Root),
    expression: *Expression,
    T: type,
    value: ?*T,
) -> Result(Reached, Stopped)
limit depth CALLS_MAX
{
    const SHAPE := shape_of(T);
    if SHAPE == .structure or SHAPE == .tuple {
        unroll for field in meta.fields(T) {
            if field.name == expression.name {
                const F := stored(field.type);
                let .some(whole) := value else {
                    return .value(reached_make(F, .none, reader.guarded(part_secrecy(field))));
                };
                reader.charge(expression.start, 0, meta.type_info(F).size)!;
                let room := reader.input.scratch().push_uninitialized(F, 1)!;
                room[0] = meta.field_get(*whole, field);
                return .value(reached_make(F, .some(&room[0]), reader.guarded(part_secrecy(field))));
            }
        }
    } else if SHAPE == .pointer {
        let target: ?*element_of(T) = if let .some(whole) := value { .some(*whole) } else { .none };
        return reader.field_reach(expression, element_of(T), target);
    } else if SHAPE == .distinct_value or is_keyed(T) {
        let .some(whole) := value else {
            return reader.field_reach(expression, element_of(T), .none);
        };
        let base := base_get(whole);
        return reader.field_reach(expression, element_of(T), .some(&base));
    } else if has_count(SHAPE) {
        if expression.name == "count" {
            let .some(whole) := value else {
                return .value(.{ held = unknown_of(u64) });
            };
            return .value(.{ held = reader.place_make(count_of(whole), expression.start)! });
        }
    }
    return .error(reader.stop_member(expression, type_words(T)));
};

const NcReader.element_reach := fn(
    reader: *mut NcReader($Root),
    expression: *Expression,
    whole: *Held,
) -> Result(Reached, Stopped)
limit depth CALLS_MAX
{
    let index := reader.evaluate(expression.right)!;
    let position := reader.integer_of(&index, reader.expressions[expression.right].start)!;
    if *whole is .unknown(.none) {
        return .value(.{ held = .unknown(.none) });
    }
    unroll for Named in held_types(Root) {
        const SHAPE := shape_of(*Named);
        if SHAPE == .list or SHAPE == .array {
            if is_held(*Named, whole) {
                const E := stored(element_of(*Named));
                if let .some(value) := value_in(*Named, whole) and let .some(wanted) := position {
                    let count := count_of(value);
                    if 0 <= wanted and wanted < count {
                        let at := convert.exact(u64, wanted);
                        reader.charge(expression.start, 0, meta.type_info(E).size)!;
                        let room := reader.input.scratch().push_uninitialized(E, 1)!;
                        room[0] = if SHAPE == .array { (*value)[at] } else { list_items(value)[at] };
                        return .value(reached_make(E, .some(&room[0]), reader.guarded(secrecy_of(E))));
                    }
                    reader.trap_refuse(expression.offset, .bounds, f"an index below {count}", f"{wanted}")!;
                }
                return .value(reached_make(E, .none, reader.guarded(secrecy_of(E))));
            }
        }
    }
    return .error(reader.stop_type(expression.offset, "a list", held_words(whole)));
};

/// `.none` for an integer without a value.
const NcReader.integer_of := fn(reader: *mut NcReader($Root), held: *Held, offset: u64) -> Result(?s128, Stopped) {
    if *held is .unknown(.none) {
        return .value(.none);
    }
    if let .number(number) := *held {
        let whole := number.number();
        let .some(value) := whole.integer(s128) else {
            return .error(reader.stop_value(offset, .overflow, "an integer", whole.words()));
        };
        return .value(.some(value));
    }
    unroll for N in SCALARS[..INTEGERS] {
        if is_held(*N, held) {
            let value := value_in(*N, held);
            return .value(if let .some(found) := value { .some(convert.saturate(s128, *found)) } else { .none });
        }
    }
    return .error(reader.stop_type(offset, "an integer", held_words(held)));
};

/// A number that no place gave a type, in a field of a literal that has none: `s32` or `f64`, R-261.
const NcReader.defaulted := fn(reader: *mut NcReader($Root), held: *Held, offset: u64) -> Result(Held, Stopped) {
    let .number(number) := *held else {
        return .value(*held);
    };
    if number.form == .integer {
        let .some(value) := reader.held_store(s32, held, offset)! else {
            return .value(unknown_of(s32));
        };
        return reader.place_make(value, offset);
    }
    let .some(value) := reader.held_store(f64, held, offset)! else {
        return .value(unknown_of(f64));
    };
    return reader.place_make(value, offset);
};

// Storing a result in a field

/// Converts as a place of type `T` does in code: an untyped literal takes the type, a typed value widens, and nothing
/// else fits. `.none` for a result without a value, whose type fits.
const NcReader.held_store := fn(reader: *mut NcReader($Root), T: type, held: *Held, offset: u64) -> Result(?T, Stopped)
limit depth CALLS_MAX
{
    if *held is .unknown(_) {
        reader.unknown_fit(T, held, offset)!;
        return .value(.none);
    }
    if let .place(any) := *held {
        if let .some(value) := meta.cast(T, any) {
            return .value(.some(*value));
        }
        unroll for Named in held_types(Root) {
            if types.converts(*Named, T) {
                if let .some(value) := meta.cast(*Named, any) {
                    return .value(.some(types.convert(T, *value, meta.caller())));
                }
            }
        }
        return .error(reader.stop_type(offset, type_words(T), held_words(held)));
    }
    const SHAPE := shape_of(T);
    if SHAPE == .optional {
        let .some(value) := reader.held_store(element_of(T), held, offset)! else {
            return .value(.none);
        };
        return .value(.some(.some(value)));
    } else if SHAPE == .pointer {
        let .some(value) := reader.held_store(element_of(T), held, offset)! else {
            return .value(.none);
        };
        let room := reader.input.memory.push_uninitialized(element_of(T), 1)!;
        room[0] = value;
        return .value(.some(&room[0]));
    } else if SHAPE == .distinct_value or SHAPE == .written {
        // Only a literal takes a distinct type, R-261, and a computed text has the type `String`.
        let is_computed := if let .text(given) := *held { not given.is_literal } else { false };
        if not is_computed {
            let .some(base) := reader.held_store(element_of(T), held, offset)! else {
                return .value(.none);
            };
            return .value(.some(base_make(T, base, &mut reader.input)!));
        }
    } else if SHAPE == .integer or SHAPE == .float {
        if let .number(number) := *held {
            let whole := number.number();
            let .some(value) := rational_convert(T, &whole) else {
                return .error(reader.stop_value(offset, .overflow, type_words(T), whole.words()));
            };
            return .value(.some(value));
        }
    } else if SHAPE == .boolean {
        if let .boolean(value) := *held {
            return .value(.some(value));
        }
    } else if SHAPE == .character {
        if let .character(value) := *held {
            return .value(.some(value));
        }
    } else if SHAPE == .string or SHAPE == .text or SHAPE == .raw {
        if let .text(given) := *held {
            if not given.is_known {
                return .value(.none);
            }
            reader.charge(offset, 0, given.value.count)!;
            if SHAPE == .text {
                return .value(.some(text_make(T, given.value, &mut reader.input)!));
            }
            if SHAPE == .raw {
                raw_check(given.value, &mut reader.input)!;
            }
            let kept_text := given.value.copy(reader.input.memory)!;
            return .value(.some(if SHAPE == .raw { .{ text = kept_text } } else { kept_text }));
        }
    }
    return .error(reader.stop_type(offset, type_words(T), held_words(held)));
};

/// Refuses a result without a value where one of its type would not fit.
const NcReader.unknown_fit := fn(
    reader: *mut NcReader($Root),
    T: type,
    held: *Held,
    offset: u64,
) -> Result(void, Stopped) {
    if *held is .unknown(.none) or is_held(T, held) {
        return .{};
    }
    unroll for Named in held_types(Root) {
        if types.converts(*Named, T) {
            if is_held(*Named, held) {
                return .{};
            }
        }
    }
    return .error(reader.stop_type(offset, type_words(T), held_words(held)));
};

// Operators

pub const NcReader.negate := fn(reader: *mut NcReader($Root), expression: *Expression) -> Result(Held, Stopped)
limit depth CALLS_MAX
{
    let held := reader.evaluate(expression.left)!;
    if held is .unknown(.none) {
        return .value(held);
    }
    if let .number(number) := held {
        return reader.number_make(expression.offset, .some(number.number().negate()));
    }
    unroll for Named in held_types(Root) {
        if number_under(*Named) != void {
            if is_held(*Named, &held) {
                return reader.number_negate(expression.offset, *Named, value_in(*Named, &held));
            }
        }
    }
    return .error(reader.stop_type(expression.offset, "a signed number", held_words(&held)));
};

const NcReader.result_make := fn(
    reader: *mut NcReader($Root),
    offset: u64,
    T: type,
    number: $N,
) -> Result(Held, Stopped) {
    let .some(value) := number_wrap(T, number) else {
        reader.trap_refuse(offset, .predicate, f"a value {type_words(T)} takes", f"{number}")!;
        return .value(unknown_of(T));
    };
    return reader.place_make(value, offset);
};

const NcReader.number_negate := fn(
    reader: *mut NcReader($Root),
    offset: u64,
    T: type,
    value: ?*T,
) -> Result(Held, Stopped) {
    const N := number_under(T);
    if N == f16 or (shape_of(N) == .integer and N.minimum == 0) {
        return .error(reader.stop_type(offset, "a signed number", type_words(T)));
    } else {
        let .some(found) := value else {
            return .value(unknown_of(T));
        };
        let number := number_get(*found);
        if shape_of(N) == .integer {
            if number == N.minimum {
                reader.trap_refuse(offset, .overflow, type_words(T), exact_of(number).negate().words())!;
                return .value(unknown_of(T));
            }
        }
        return reader.result_make(offset, T, -number);
    }
};

/// Applies the operators of one group from the left, in a loop however many there are.
const NcReader.chain := fn(reader: *mut NcReader($Root), expression: *Expression) -> Result(Held, Stopped)
limit depth CALLS_MAX
{
    let start := reader.expressions[expression.left].start;
    let first := &expression.links[0];
    // `theme == .dark`: a literal has the type of the other side.
    let left_is_literal := reader.expressions[expression.left].kind == .variant;
    let right_is_literal := reader.expressions[first.value].kind == .variant;
    if is_equality(first.operator) and left_is_literal != right_is_literal {
        // Nothing follows, since comparisons do not chain.
        let typed := reader.evaluate(if left_is_literal { first.value } else { expression.left })!;
        return reader.literal_compare(first, &typed, if left_is_literal { expression.left } else { first.value });
    }
    let mut held := reader.evaluate(expression.left)!;
    for (index, link) in expression.links |> iter.enumerate() {
        reader.charge(link.offset, 1, 0)!;
        if link.operator == .both or link.operator == .either {
            held = reader.logical_operate(link, &held, if index == 0 { start } else { link.offset })!;
        } else {
            // What stands before a later operator is a result, and no expression of its own.
            held = reader.operate(link, &held, if index == 0 { .some(expression.left) } else { .none })!;
        }
    }
    return .value(held);
};

/// `and` and `or`, whose right side is not evaluated where the left one decides.
const NcReader.logical_operate := fn(
    reader: *mut NcReader($Root),
    link: *Link,
    left: *Held,
    left_offset: u64,
) -> Result(Held, Stopped)
limit depth CALLS_MAX
{
    let value := reader.truth_of(left, left_offset)!;
    if value == .some(link.operator == .either) {
        let mark := reader.input.mark();
        reader.input.is_quiet = true;
        reader.quiet_end(mark, reader.condition(link.value))!;
        return reader.truth_make(value, link.offset);
    }
    let right := reader.condition(link.value)!;
    return reader.truth_make(if value is .some(_) { right } else { .none }, link.offset);
};

/// `left_index` is the left operand's expression, where it is one.
const NcReader.operate := fn(
    reader: *mut NcReader($Root),
    link: *Link,
    left: *Held,
    left_index: ?u32,
) -> Result(Held, Stopped)
limit depth CALLS_MAX
{
    let operator := link.operator;
    let right := reader.evaluate(link.value)!;
    if *left is .unknown(.none) or right is .unknown(.none) {
        return .value(if is_comparison(operator) { unknown_of(b8) } else { .unknown(.none) });
    }
    if let .number(ours) := *left and let .number(theirs) := right {
        return reader.fold(link, ours, theirs);
    }
    if let .some(held) := reader.numbers_operate(link, left, left_index, &right)! {
        return .value(held);
    }
    if is_comparison(operator) {
        reader.bytes_charge(link.offset, math.min(text_bytes(left, Root), text_bytes(&right, Root)))!;
    }
    let are_characters := is_character_held(left) and is_character_held(&right);
    if is_comparison(operator) and (are_characters or (is_text_held(left) and is_text_held(&right))) {
        let order := held_order(left, &right);
        let truth := if let .some(found) := order { order_fits(operator, found) } else { .none };
        return reader.truth_make(truth, link.offset);
    }
    if is_equality(operator) {
        if let .some(compared) := held_equal(Root, left, &right) {
            return reader.equality_make(link, compared);
        }
    }
    return .error(reader.stop_type(link.offset, "two operands the operator takes", both_words(left, &right)));
};

const NcReader.equality_make := fn(
    reader: *mut NcReader($Root),
    link: *Link,
    compared: Operand(b8),
) -> Result(Held, Stopped) {
    let truth: ?b8 = switch compared {
        case .value(is_equal): { .some(is_equal == (link.operator == .equal)) };
        case .unknown: { .none };
    };
    return reader.truth_make(truth, link.offset);
};

/// Compares a typed value with a `.name` or `.name(value)`, which takes its type.
const NcReader.literal_compare := fn(
    reader: *mut NcReader($Root),
    link: *Link,
    typed: *Held,
    written: u32,
) -> Result(Held, Stopped)
limit depth CALLS_MAX
{
    if *typed is .unknown(.none) {
        return .value(unknown_of(b8));
    }
    unroll for Named in held_types(Root) {
        if is_equatable(*Named) {
            if is_held(*Named, typed) {
                let other := reader.typed_read(*Named, written)!;
                reader.bytes_charge(link.offset, text_bytes(typed, Root))!;
                return reader.equality_make(link, held_equal(Root, typed, &other).or(.unknown));
            }
        }
    }
    return .error(reader.stop_type(link.offset, "a value `==` compares", held_words(typed)));
};

/// Two untyped numbers, exactly, R-261.
const NcReader.fold := fn(
    reader: *mut NcReader($Root),
    link: *Link,
    ours: *exact.Kept,
    theirs: *exact.Kept,
) -> Result(Held, Stopped) {
    let offset := link.offset;
    let left := ours.number();
    let right := theirs.number();
    // The greatest common divisor takes a division for about every two bits, each of as many steps as there are limbs.
    reader.charge(offset, (left.cost() + right.cost()) / NUMBER_COST_STEP, 0)!;
    if let .some(value) := order_fits(link.operator, left.compare(&right)) {
        return reader.truth_make(.some(value), offset);
    }
    let is_division := link.operator == .divide or link.operator == .remainder;
    if is_division and right.is_zero() {
        return .error(reader.stop_value(offset, .division, "a divisor other than 0", "0"));
    }
    let made := switch link.operator {
        case .add: { left.add(&right) };
        case .subtract: {
            // `-0.0 - 0` is `-0.0`, so the sign of a float's zero counts from either side.
            let mut term := right;
            term.form = if left.form == .integer { right.form } else { .decimal };
            left.add(&term.negate())
        };
        case .multiply: { left.multiply(&right) };
        case .divide: { left.divide(&right) };
        case _: {
            if left.form != .integer or right.form != .integer {
                return .error(reader.stop_value(offset, .division, "two integers for `%`", "a float"));
            }
            left.remainder(&right)
        };
    };
    return reader.number_make(offset, made);
};

/// The limbs squared of a number that count as a step.
const NUMBER_COST_STEP: u64 = 8;

/// Keeps an untyped number, `.none` being one with too many bits.
const NcReader.number_make := fn(
    reader: *mut NcReader($Root),
    offset: u64,
    made: ?exact.Rational,
) -> Result(Held, Stopped) {
    let .some(number) := made else {
        let failure := reader.input.failure_at(offset, f"a number of at most {exact.BITS_MAX} bits", "a longer one");
        return .error(reader.input.stop(.limit_exceeded(failure)));
    };
    let room := reader.input.scratch().push_uninitialized(exact.Kept, 1)!;
    room[0] = number.keep(reader.input.scratch())!;
    reader.charge(offset, 0, room[0].bytes())!;
    return .value(.number(&room[0]));
};

const NcReader.number_evaluate := fn(reader: *mut NcReader($Root), expression: *Expression) -> Result(Held, Stopped) {
    // The parser has found the token sound.
    let .value(scanned) := exact.scan(expression.name) else {
        return .error(reader.input.stop_syntax("a number", expression.name));
    };
    let made := scanned.number();
    let cost := if let .some(number) := made { number.cost() } else { 0 };
    reader.charge(expression.start, (cost + expression.name.count) / NUMBER_COST_STEP, 0)!;
    return reader.number_make(expression.start, made);
};

/// Two numbers of which one at least has a type, `.none` where they are not two numbers one type holds.
const NcReader.numbers_operate := fn(
    reader: *mut NcReader($Root),
    link: *Link,
    left: *Held,
    left_index: ?u32,
    right: *Held,
) -> Result(?Held, Stopped)
limit depth CALLS_MAX
{
    unroll for Named in held_types(Root) {
        if number_under(*Named) != void {
            if is_held(*Named, left) or is_held(*Named, right) {
                let ours := reader.operand_as(*Named, left, left_index, link.offset)!;
                let theirs := reader.operand_as(*Named, right, .some(link.value), link.offset)!;
                if let .some(first) := ours and let .some(second) := theirs {
                    return .value(.some(reader.apply(link, *Named, first, second)!));
                }
            }
        }
    }
    return .value(.none);
};

/// The operand in the type of the other: a literal takes it and a narrower value widens, R-031.
const NcReader.operand_as := fn(
    reader: *mut NcReader($Root),
    T: type,
    held: *Held,
    index: ?u32,
    offset: u64,
) -> Result(?Operand(T), Stopped)
limit depth CALLS_MAX
{
    if let .number(number) := *held {
        let start := if let .some(place) := index { reader.expressions[place].start } else { offset };
        if let .some(place) := index and reader.expressions[place].kind == .choose {
            // Both branches take the type, and not only the one whose number this is.
            let made := reader.typed_read(T, place)!;
            return .value(.some(if let .some(value) := value_in(T, &made) { .value(*value) } else { .unknown }));
        }
        let whole := number.number();
        if let .some(value) := rational_convert(number_under(T), &whole) and let .some(made) := number_wrap(T, value) {
            return .value(.some(.value(made)));
        }
        return .error(reader.stop_value(start, .overflow, type_words(T), whole.words()));
    }
    unroll for Named in held_types(Root) {
        if number_under(*Named) != void and types.converts(*Named, T) {
            if is_held(*Named, held) {
                let .some(value) := value_in(*Named, held) else {
                    return .value(.some(.unknown));
                };
                return .value(.some(.value(types.convert(T, *value, meta.caller()))));
            }
        }
    }
    return .value(.none);
};

/// Checks that the type has the operator, whatever the operands are, and applies it where they have values.
const NcReader.apply := fn(
    reader: *mut NcReader($Root),
    link: *Link,
    T: type,
    left: Operand(T),
    right: Operand(T),
) -> Result(Held, Stopped) {
    const N := number_under(T);
    if N == f16 {
        return .error(reader.stop_type(link.offset, "a type with arithmetic", type_words(T)));
    } else {
        if shape_of(N) == .float and link.operator == .remainder {
            return .error(reader.stop_value(link.offset, .division, "two integers for `%`", type_words(T)));
        }
        let is_division := link.operator == .divide or link.operator == .remainder;
        if shape_of(N) == .integer and N.minimum != 0 and is_division {
            let expected := "an unsigned integer or a float, since a signed division has to name its rounding";
            return .error(reader.stop_value(link.offset, .division, expected, type_words(T)));
        }
        if let .value(ours) := left and let .value(theirs) := right {
            return if shape_of(N) == .float {
                reader.floats_apply(link, T, number_get(ours), number_get(theirs))
            } else {
                reader.integers_apply(link, T, number_get(ours), number_get(theirs))
            };
        }
        return .value(if is_comparison(link.operator) { unknown_of(b8) } else { unknown_of(T) });
    }
};

/// Compares not by an `Order`, since a NaN has none.
const NcReader.floats_apply := fn(
    reader: *mut NcReader($Root),
    link: *Link,
    T: type,
    ours: $N,
    theirs: N,
) -> Result(Held, Stopped) {
    let offset := link.offset;
    return switch link.operator {
        case .equal: { reader.truth_make(.some(ours == theirs), offset) };
        case .not_equal: { reader.truth_make(.some(ours != theirs), offset) };
        case .less: { reader.truth_make(.some(ours < theirs), offset) };
        case .less_equal: { reader.truth_make(.some(ours <= theirs), offset) };
        case .greater: { reader.truth_make(.some(ours > theirs), offset) };
        case .greater_equal: { reader.truth_make(.some(ours >= theirs), offset) };
        case .add: { reader.result_make(offset, T, ours + theirs) };
        case .subtract: { reader.result_make(offset, T, ours - theirs) };
        case .multiply: { reader.result_make(offset, T, ours * theirs) };
        case _: { reader.result_make(offset, T, ours / theirs) };
    };
};

/// The operators that `std` attaches to the type, with their traps as errors.
const NcReader.integers_apply := fn(
    reader: *mut NcReader($Root),
    link: *Link,
    T: type,
    ours: $N,
    theirs: N,
) -> Result(Held, Stopped) {
    let offset := link.offset;
    if let .some(value) := order_fits(link.operator, ours.compare(&theirs)) {
        return reader.truth_make(.some(value), offset);
    }
    if N.minimum == 0 {
        if link.operator == .divide or link.operator == .remainder {
            if theirs == 0 {
                reader.trap_refuse(offset, .division, "a divisor other than 0", "0")!;
                return .value(unknown_of(T));
            }
            return reader.result_make(offset, T, if link.operator == .divide { ours / theirs } else { ours % theirs });
        }
    }
    let made := switch link.operator {
        case .add: { math.add_checked(ours, theirs) };
        case .subtract: { math.subtract_checked(ours, theirs) };
        case _: { math.multiply_checked(ours, theirs) };
    };
    if let .value(number) := made {
        return reader.result_make(offset, T, number);
    }
    let whole := exact_of(ours);
    let operand := exact_of(theirs);
    let past := switch link.operator {
        case .add: { whole.add(&operand) };
        case .subtract: { whole.add(&operand.negate()) };
        case _: { whole.multiply(&operand) };
    };
    let found := if let .some(number) := past { number.words() } else { "a longer number" };
    reader.trap_refuse(offset, .overflow, type_words(T), found)!;
    return .value(unknown_of(T));
};

/// `f32.(count)`: a literal takes the type, a narrower number widens and a distinct value gives its base, R-044. No
/// other conversion has an operator in code either.
const NcReader.convert := fn(reader: *mut NcReader($Root), expression: *Expression) -> Result(Held, Stopped)
limit depth CALLS_MAX
{
    let held := reader.evaluate(expression.left)!;
    let start := reader.expressions[expression.left].start;
    // Each of the three walks over the types is one pass, so the code grows with the types and not with their squares.
    let mut chosen: ?u64 = .none;
    unroll for (index, Named) in held_types(Root) |> iter.enumerate() {
        if chosen is .none and type_words(*Named) == expression.name {
            chosen = .some(index);
        }
    }
    let .some(found) := chosen else {
        let failure := reader.input.failure_at(expression.start, "a type the root reaches", expression.name);
        return .error(reader.input.stop(.unknown_name(failure)));
    };
    unroll for Wrapped in held_types(Root) {
        if shape_of(*Wrapped) == .distinct_value and held_index(Root, element_of(*Wrapped)) == found {
            if is_held(*Wrapped, &held) {
                let .some(value) := value_in(*Wrapped, &held) else {
                    return .value(unknown_of(element_of(*Wrapped)));
                };
                return reader.place_make(base_get(value), start);
            }
        }
    }
    unroll for (index, Named) in held_types(Root) |> iter.enumerate() {
        if index == found {
            if held is .unknown(_) {
                reader.unknown_fit(*Named, &held, start)!;
                return .value(unknown_of(*Named));
            }
            let .some(value) := reader.held_store(*Named, &held, start)! else {
                return .value(unknown_of(*Named));
            };
            return reader.place_make(value, start);
        }
    }
    unreachable;
};

// The calls of the walk over a type, for the literals it goes into

pub const NcReader.current := fn(reader: *NcReader($Root)) -> *Expression {
    return &reader.expressions[reader.input.current];
};

pub const NcReader.stop_other := fn(reader: *mut NcReader($Root), expected: String) -> Stopped {
    let expression := reader.current();
    let found: String = switch expression.kind {
        case .record: { "a literal of fields" };
        case .items: { if expression.members.count > 0 { "a literal of elements" } else { "an empty literal" } };
        case .tuple: { "a tuple" };
        case .variant: { expression.name };
        case _: { "an expression" };
    };
    return reader.stop_type(expression.start, expected, found);
};

pub const NcReader.boolean_read := fn(reader: *mut NcReader($Root)) -> Result(b8, Stopped) {
    return .error(reader.stop_other("b8"));
};

pub const NcReader.integer_read := fn(reader: *mut NcReader($Root), T: type) -> Result(T, Stopped) {
    return .error(reader.stop_other(type_words(T)));
};

pub const NcReader.float_read := fn(reader: *mut NcReader($Root), T: type) -> Result(T, Stopped) {
    return .error(reader.stop_other(type_words(T)));
};

pub const NcReader.character_read := fn(reader: *mut NcReader($Root)) -> Result(char, Stopped) {
    return .error(reader.stop_other("char"));
};

pub const NcReader.string_read := fn(reader: *mut NcReader($Root), expected: String) -> Result(String, Stopped) {
    return .error(reader.stop_other(expected));
};

pub const NcReader.name_read := fn(reader: *mut NcReader($Root), expected: String) -> Result(String, Stopped) {
    let expression := reader.current();
    if expression.kind != .variant or expression.left != NOTHING {
        return .error(reader.stop_other(expected));
    }
    return .value(expression.name);
};

pub const NcReader.raw_read := fn(reader: *mut NcReader($Root)) -> Result(String, Stopped) {
    return .error(reader.stop_other("a String of JSON"));
};

pub const NcReader.option_read := fn(reader: *mut NcReader($Root)) -> Result(Presence, Stopped) {
    let expression := reader.current();
    if expression.kind != .variant {
        return .value(.bare);
    }
    if expression.name == "none" and expression.left == NOTHING {
        return .value(.none);
    }
    if expression.name == "some" and expression.left != NOTHING {
        reader.input.enter()!;
        reader.input.current = expression.left;
        return .value(.wrapped);
    }
    return .value(.bare);
};

pub const NcReader.variant_open := fn(reader: *mut NcReader($Root), expected: String) -> Result(Variant, Stopped) {
    let expression := reader.current();
    if expression.kind != .variant {
        return .error(reader.stop_other(expected));
    }
    let has_payload := expression.left != NOTHING;
    if has_payload {
        reader.input.enter()!;
        reader.input.current = expression.left;
    }
    return .value(.{ name = expression.name, offset = expression.offset, has_payload });
};

pub const NcReader.payload_close := fn(reader: *mut NcReader($Root)) -> Result(void, Stopped) {
    reader.input.leave();
};

/// The root's fields are the declarations, whose members carry their numbers.
pub const NcReader.record_open := fn(reader: *mut NcReader($Root), expected: String) -> Result(Container, Stopped) {
    reader.input.enter()!;
    if reader.is_at_root {
        reader.is_at_root = false;
        let mut members := list.DynamicArray(Member).create(reader.input.scratch());
        for (index, declaration) in reader.declarations |> iter.enumerate() {
            if not declaration.is_let {
                let value := convert.exact(u32, index);
                _ = members.push(.{ name = declaration.name, offset = declaration.offset, value })!;
            }
        }
        return .value(.{ members = members.items, group = NOTHING });
    }
    let expression := reader.current();
    if expression.kind != .record and (expression.kind != .items or expression.members.count > 0) {
        return .error(reader.stop_other(expected));
    }
    return .value(.{ members = expression.members, group = reader.input.current });
};

pub const NcReader.list_open := fn(
    reader: *mut NcReader($Root),
    is_tuple: b8,
    expected: String,
) -> Result(Container, Stopped) {
    let expression := reader.current();
    let wanted: ExpressionKind = if is_tuple { .tuple } else { .items };
    if expression.kind != wanted {
        return .error(reader.stop_other(expected));
    }
    reader.input.enter()!;
    return .value(.{ members = expression.members, group = reader.input.current });
};

pub const NcReader.element_next := fn(reader: *mut NcReader($Root), container: *mut Container) -> Result(b8, Stopped) {
    if container.count == container.members.count {
        reader.input.current = container.group;
        reader.input.leave();
        return .value(false);
    }
    let member := container.members[container.count];
    container.count += 1;
    if container.group == NOTHING {
        reader.pending = .some(member.value);
    } else {
        reader.input.current = member.value;
    }
    return .value(true);
};

pub const NcReader.member_next := fn(
    reader: *mut NcReader($Root),
    container: *mut Container,
) -> Result(?Found, Stopped) {
    // A field that nobody read, an unknown one, leaves nothing behind.
    reader.pending = .none;
    if not reader.element_next(container)! {
        return .value(.none);
    }
    let member := container.members[container.count - 1];
    let is_shown := not reader.input.is_quiet and not reader.input.is_helper and reader.input.secret is .none;
    if let .some(sites) := reader.sites and is_shown {
        let step: Step = .{ above = reader.input.path, name = member.name };
        let place := reader.input.cursor_at(member.offset);
        let path := path_text(.some(&step), reader.input.memory);
        reader.charge(member.offset, 0, path.count)!;
        _ = sites.push(.{ path, line = place.line, column = place.column })!;
    }
    return .value(.some(.{ name = member.name, offset = member.offset }));
};
