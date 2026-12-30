//! Shared by the files of `std/serde`, and nothing of it is a program's to import: `std/serde` names what is.
//!
//! An `.nc` file as declarations and expressions, R-410, before anything is evaluated.
scope nc_parser;

const .{ convert, iter, list, map, meta, text } := scope "std";
const exact := scope "std/serde/exact";

const .{ Input, Names, Stopped, is_whitespace, is_word, CALLS_MAX, NAMES_FEW } := scope "std/serde/input";
const .{ Held } := scope "std/serde/nc_value";
const .{ name_find, scopes_drop } := scope "std/serde/type";
const .{ Member } := scope "std/serde/walk";

pub const ExpressionKind := enum {
    number;
    text;
    character;
    boolean;
    /// `f"..."`: its members are the text before each hole and the hole.
    interpolation;
    name;
    /// `left.name`.
    member;
    /// `left[right]`.
    index;
    /// `.{ name = value }`.
    record;
    /// `.{ value, value }`.
    items;
    tuple;
    /// `.name`, `.name(left)`.
    variant;
    negate;
    inverse;
    /// `left + a + b`, the operators of one group with what stands behind each.
    chain;
    /// `if left { right } else { other }`.
    choose;
    /// `name.(left)`.
    convert;
};

pub const Operator := enum {
    add;
    subtract;
    multiply;
    divide;
    remainder;
    equal;
    not_equal;
    less;
    less_equal;
    greater;
    greater_equal;
    both;
    either;
};

pub const Expression := struct {
    kind: ExpressionKind;
    /// The operator's place, or the first byte again.
    offset: u64;
    start: u64;
    end: u64 = 0;
    left: u32 = NOTHING;
    right: u32 = NOTHING;
    other: u32 = NOTHING;
    links: Slice(*Link) = .{};
    is_true: b8 = false;
    character: char = '\0';
    /// The name, the text, or the token of a number.
    name: String = "";
    members: Slice(*Member) = .{};
};

/// An operator and its right operand.
pub const Link := struct {
    operator: Operator;
    offset: u64;
    value: u32;
};

/// In place of an expression's number.
pub const NOTHING: u32 = 0xFFFFFFFF;

const State := enum {
    waiting;
    running;
    done;
    /// Its error is in the findings, or on its way there.
    failed;
};

pub const Declaration := struct {
    name: String;
    offset: u64;
    is_let: b8;
    /// The type as stated, without spaces, and empty without one.
    stated: String = "";
    stated_offset: u64 = 0;
    value: u32 = NOTHING;
    /// Where it ends, below which a `let` is seen.
    end: u64 = 0;
    state: State = .waiting;
    held: Held = .unknown(.none);
    /// Of a `let` without a value yet, what a branch not taken knows of it, `let_outline`.
    outline: ?Held = .none;
};

// Parsing

const RESERVED: String[_] = .{
    "if",
    "else",
    "and",
    "or",
    "not",
    "true",
    "false",
    "const",
    "let",
    "is",
    "in",
    "switch",
};

pub const NcParser := struct {
    input: *mut Input;
    expressions: list.DynamicArray(Expression);
    declarations: list.DynamicArray(Declaration);
    /// The position of each declaration, by its name.
    names: map.Map(String, u32);
    /// The room for the names of each object open at once, which `Names` compares: taken the first time a depth is
    /// reached and used again by every object after it, so no object takes room of its own.
    name_rooms: list.DynamicArray(Slice(*mut String));
    names_open: u64 = 0;
};

/// The room for the names of the object being read, which `names_open` counts until it is read.
const NcParser.name_room := fn(parser: *mut NcParser) -> Result(Slice(*mut String), Stopped) {
    let level := parser.names_open;
    if level == parser.name_rooms.items.count {
        let room := parser.input.scratch().push_uninitialized(String, NAMES_FEW)!;
        _ = parser.name_rooms.push(room)!;
    }
    parser.names_open += 1;
    return .value(parser.name_rooms.items[level]);
};

const NcParser.space := fn(parser: *mut NcParser) -> Result(void, Stopped) {
    parser.input.space_skip(true)!;
};

pub const NcParser.has := fn(parser: *NcParser, prefix: String) -> b8 {
    return text.starts_with(parser.input.bytes[parser.input.position..], prefix.bytes());
};

const NcParser.has_word := fn(parser: *NcParser, word: String) -> b8 {
    let behind := parser.input.position + word.count;
    return parser.has(word) and not (behind < parser.input.bytes.count and is_word(parser.input.bytes[behind]));
};

pub const NcParser.push := fn(parser: *mut NcParser, expression: Expression) -> Result(u32, Stopped) {
    let mut made := expression;
    made.end = parser.input.position;
    let index := parser.expressions.items.count;
    _ = parser.expressions.push(made)!;
    return .value(convert.exact(u32, index));
};

pub const NcParser.start := fn(parser: *NcParser, index: u32) -> u64 {
    return parser.expressions.items[index].start;
};

pub const NcParser.name := fn(parser: *mut NcParser, expected: String) -> Result(String, Stopped) {
    let start := parser.input.position;
    let name := parser.input.word_read();
    if name.count == 0 or text.is_digit(name.bytes()[0]) or name_find(RESERVED[..], name) is .some(_) {
        parser.input.position = start;
        return .error(
            parser.input.stop_syntax(expected, if name.count > 0 { name } else { parser.input.front_words() }),
        );
    }
    return .value(name);
};

pub const NcParser.declarations_read := fn(parser: *mut NcParser) -> Result(void, Stopped) {
    let input := parser.input;
    loop limit none {
        parser.space()!;
        if input.position >= input.bytes.count {
            return .{};
        }
        let is_let := parser.has_word("let");
        if not is_let and not parser.has_word("const") {
            return .error(input.stop_syntax("`const` or `let`", input.front_words()));
        }
        _ = input.word_read();
        parser.space()!;
        let mut declaration: Declaration = .{ is_let, offset = input.position, name = parser.name("a name")! };
        if parser.names.contains(declaration.name) {
            input.position = declaration.offset;
            return .error(input.stop_syntax("each name once", f"{declaration.name} again"));
        }
        parser.names.put(declaration.name, convert.exact(u32, parser.declarations.items.count))!;
        parser.space()!;
        input.byte_expect(':')!;
        parser.space()!;
        if input.front() != '=' {
            declaration.stated_offset = input.position;
            declaration.stated = parser.type_read()!;
        }
        input.byte_expect('=')!;
        declaration.value = parser.value()!;
        parser.space()!;
        input.byte_expect(';')!;
        declaration.end = input.position;
        _ = parser.declarations.push(declaration)!;
    }
};

/// A stated type up to the `=` after it, as text: it only has to be the one the reader's type gives.
const NcParser.type_read := fn(parser: *mut NcParser) -> Result(String, Stopped) {
    let input := parser.input;
    let start := input.position;
    while input.front() != '=' limit none {
        let byte := input.front();
        let is_type := is_word(byte) or is_whitespace(byte) or
            "?*[](),.".bytes()
            |> iter.any(fn[byte](known) *known == byte);
        if not is_type {
            return .error(input.stop_syntax("a type and `=`", input.front_words()));
        }
        input.position += 1;
    }
    return .value(scopes_drop(text.from_utf8(input.bytes[start .. input.position]).or(""), input.scratch())!);
};

/// The counted calls a level of nesting stands for: `value`, `expression`, `operand` and `parenthesized`, or `chosen` and
/// `block` in place of the last three.
const LEVEL_FRAMES: u32 = 2;

/// An `if` or an expression, with the space before it.
pub const NcParser.value := fn(parser: *mut NcParser) -> Result(u32, Stopped)
limit depth CALLS_MAX
{
    let input := parser.input;
    parser.space()!;
    input.enter()!;
    input.frame_begin(LEVEL_FRAMES)!;
    defer input.frame_end(LEVEL_FRAMES);
    let made := if parser.has_word("if") { parser.chosen()! } else { parser.expression()! };
    input.leave();
    return .value(made);
};

const NcParser.chosen := fn(parser: *mut NcParser) -> Result(u32, Stopped)
limit depth CALLS_MAX
{
    let input := parser.input;
    let start := input.position;
    _ = input.word_read();
    let left := parser.value()!;
    parser.space()!;
    let right := parser.block()!;
    parser.space()!;
    input.word_expect("else")!;
    parser.space()!;
    let other := if parser.has_word("if") { parser.value()! } else { parser.block()! };
    return parser.push(.{ kind = .choose, offset = start, start, left, right, other });
};

const NcParser.block := fn(parser: *mut NcParser) -> Result(u32, Stopped)
limit depth CALLS_MAX
{
    parser.input.byte_expect('{')!;
    let value := parser.value()!;
    parser.space()!;
    parser.input.byte_expect('}')!;
    return .value(value);
};

/// The infix operators between two comparisons, a longer symbol before the one it starts with.
const Symbol := struct {
    text: String;
    operator: Operator;
};

const SYMBOLS: Slice(*Symbol) = .{
    .{ text = "==", operator = .equal },
    .{ text = "!=", operator = .not_equal },
    .{ text = "<=", operator = .less_equal },
    .{ text = ">=", operator = .greater_equal },
    .{ text = "<", operator = .less },
    .{ text = ">", operator = .greater },
    .{ text = "+", operator = .add },
    .{ text = "-", operator = .subtract },
    .{ text = "*", operator = .multiply },
    .{ text = "/", operator = .divide },
    .{ text = "%", operator = .remainder },
};

/// The groups of R-269 a file may use, tightest first.
const Group := enum u8 {
    multiply;
    add;
    /// From here on none chains.
    compare;
    equal;
};

const group_of := fn(operator: Operator) -> Group {
    return switch operator {
        case .multiply, .divide, .remainder: { .multiply };
        case .add, .subtract: { .add };
        case .less, .less_equal, .greater, .greater_equal: { .compare };
        case _: { .equal };
    };
};

/// Operands with the operators between them, read in a loop and grouped after, so that a level of parentheses costs the
/// stack a few calls and not one per group.
const NcParser.expression := fn(parser: *mut NcParser) -> Result(u32, Stopped)
limit depth CALLS_MAX
{
    let input := parser.input;
    let mut sides := list.DynamicArray(Link).create(input.scratch());
    // Most expressions are one operand, so room for that one first: a list's own first room is 16 links, 384 bytes of a
    // memory that is kept for the whole read.
    sides.reserve(1)!;
    // The first operand has no operator, and nothing reads the one it says.
    let mut joint: Operator = .both;
    let mut joint_offset := input.position;
    loop limit none {
        let mut inversions := list.DynamicArray(u64).create(input.scratch());
        while parser.has_word("not") limit none {
            _ = inversions.push(input.position)!;
            _ = input.word_read();
            parser.space()!;
        }
        let mut terms := list.DynamicArray(Link).create(input.scratch());
        terms.reserve(1)!;
        let mut operator: Operator = .add;
        let mut offset := input.position;
        loop limit none {
            _ = terms.push(.{ operator, offset, value = parser.operand()! })!;
            parser.space()!;
            let .some(symbol) := SYMBOLS |> iter.find(fn[parser](known) parser.has(known.text)) else {
                break;
            };
            operator = symbol.operator;
            offset = input.position;
            input.position += symbol.text.count;
            parser.space()!;
        }
        let mut value := parser.terms_group(terms.items)!;
        for start in inversions.items |> iter.reverse() {
            value = parser.push(.{ kind = .inverse, offset = *start, start = *start, left = value })!;
        }
        _ = sides.push(.{ operator = joint, offset = joint_offset, value })!;
        let before := joint;
        if parser.has_word("and") {
            joint = .both;
        } else if parser.has_word("or") {
            joint = .either;
        } else {
            return parser.chain_push(sides.items[0].value, sides.items[1..]);
        }
        if sides.items.count > 1 and joint != before {
            return .error(input.stop_syntax("parentheses between `and` and `or`", "both in a row"));
        }
        joint_offset = input.position;
        _ = input.word_read();
        parser.space()!;
    }
};

/// Puts the operands of each group in one node, the tightest group first.
const NcParser.terms_group := fn(parser: *mut NcParser, operands: Slice(*mut Link)) -> Result(u32, Stopped) {
    let mut terms := operands;
    for group in meta.values(Group) {
        let mut count: u64 = 0;
        let mut index: u64 = 0;
        while index < terms.count limit none {
            let mut end := index + 1;
            while end < terms.count and group_of(terms[end].operator) == *group limit none {
                end += 1;
            }
            if end - index > 2 and *group != .multiply and *group != .add {
                parser.input.position = terms[index + 2].offset;
                return .error(parser.input.stop_syntax("one comparison, or parentheses", "another behind it"));
            }
            let mut term := terms[index];
            if end - index > 1 {
                let mut links := list.DynamicArray(Link).create(parser.input.scratch());
                links.reserve(end - index - 1)!;
                links.append(terms[index + 1 .. end])!;
                term.value = parser.chain_push(term.value, links.items)!;
            }
            terms[count] = term;
            count += 1;
            index = end;
        }
        terms = terms[..count];
    }
    return .value(terms[0].value);
};

/// One node however long the chain is, so that nothing recurses along it.
const NcParser.chain_push := fn(parser: *mut NcParser, left: u32, links: Slice(*Link)) -> Result(u32, Stopped) {
    if links.count == 0 {
        return .value(left);
    }
    return parser.push(.{ kind = .chain, offset = links[0].offset, start = parser.start(left), left, links });
};

/// A value with the `-` before it and the path behind it.
const NcParser.operand := fn(parser: *mut NcParser) -> Result(u32, Stopped)
limit depth CALLS_MAX
{
    let input := parser.input;
    let mut signs := list.DynamicArray(u64).create(input.scratch());
    while input.front() == '-' limit none {
        _ = signs.push(input.position)!;
        input.position += 1;
        parser.space()!;
    }
    let start := input.position;
    let mut left := if input.front() == '(' {
        parser.parenthesized()!
    } else if parser.has("f\"") {
        parser.interpolation()!
    } else if parser.has(".{") {
        parser.braces()!
    } else if input.front() == '.' {
        parser.variant()!
    } else {
        parser.scalar()!
    };
    loop limit none {
        let behind := input.position;
        parser.space()!;
        if input.front() == '[' {
            let offset := input.position;
            input.position += 1;
            let right := parser.value()!;
            parser.space()!;
            input.byte_expect(']')!;
            left = parser.push(.{ kind = .index, offset, start, left, right })!;
        } else if input.front() == '.' {
            input.position += 1;
            let offset := input.position;
            if input.front() == '(' {
                let of := parser.expressions.items[left];
                if of.kind != .name {
                    return .error(input.stop_syntax("a type before `.(`", "a value"));
                }
                input.position += 1;
                let held := parser.value()!;
                parser.space()!;
                input.byte_expect(')')!;
                left = parser.push(.{ kind = .convert, offset = start, start, left = held, name = of.name })!;
                continue;
            }
            // A tuple's field is a number.
            let name := if text.is_digit(input.front()) { input.word_read() } else { parser.name("a field's name")! };
            left = parser.push(.{ kind = .member, offset, start, left, name })!;
        } else {
            input.position = behind;
            break;
        }
    }
    for sign in signs.items |> iter.reverse() {
        left = parser.push(.{ kind = .negate, offset = *sign, start = *sign, left })!;
    }
    return .value(left);
};

const NcParser.variant := fn(parser: *mut NcParser) -> Result(u32, Stopped)
limit depth CALLS_MAX
{
    let input := parser.input;
    let start := input.position;
    input.position += 1;
    let offset := input.position;
    let name := parser.name("a name")!;
    let mut left := NOTHING;
    if input.front() == '(' {
        input.position += 1;
        left = parser.value()!;
        parser.space()!;
        input.byte_expect(')')!;
    }
    return parser.push(.{ kind = .variant, offset, start, left, name });
};

/// A name or a literal that nothing stands in.
const NcParser.scalar := fn(parser: *mut NcParser) -> Result(u32, Stopped) {
    let input := parser.input;
    let start := input.position;
    if text.is_digit(input.front()) {
        let token := input.number_read()!;
        if let .error(.invalid(at)) := exact.scan(token) {
            input.position = start + at;
            return .error(input.stop_syntax("a number", input.front_words()));
        }
        // What it costs to compute is charged where it is evaluated.
        return parser.push(.{ kind = .number, offset = start, start, name = token });
    }
    if input.front() == '"' {
        input.position += 1;
        let name := input.quoted_read(.nya)!;
        return parser.push(.{ kind = .text, offset = start, start, name });
    }
    if input.front() == '\'' {
        let character := input.character_literal_read()!;
        return parser.push(.{ kind = .character, offset = start, start, character });
    }
    if parser.has_word("true") or parser.has_word("false") {
        return parser.push(.{ kind = .boolean, offset = start, start, is_true = input.word_read() == "true" });
    }
    let name := parser.name("a value")!;
    return parser.push(.{ kind = .name, offset = start, start, name });
};

/// `(a)` is `a`, and `(a, b)` and `(a,)` are tuples.
const NcParser.parenthesized := fn(parser: *mut NcParser) -> Result(u32, Stopped)
limit depth CALLS_MAX
{
    let input := parser.input;
    let start := input.position;
    let mut members := list.DynamicArray(Member).create(input.scratch());
    let mut has_comma := false;
    input.position += 1;
    loop limit none {
        parser.space()!;
        if members.items.count > 0 and input.front() == ')' {
            break;
        }
        let offset := input.position;
        let value := parser.value()!;
        _ = members.push(.{ offset, value })!;
        parser.space()!;
        if input.front() != ',' {
            break;
        }
        has_comma = true;
        input.position += 1;
    }
    input.byte_expect(')')!;
    if not has_comma {
        return .value(members.items[0].value);
    }
    return parser.push(.{ kind = .tuple, offset = start, start, members = members.items });
};

const NcParser.braces := fn(parser: *mut NcParser) -> Result(u32, Stopped)
limit depth CALLS_MAX
{
    let input := parser.input;
    let start := input.position;
    let mut members := list.DynamicArray(Member).create(input.scratch());
    let mut names: Names = .{ few = parser.name_room()! };
    defer parser.names_open -= 1;
    let mut has_names := false;
    input.position += 2;
    loop limit none {
        parser.space()!;
        if input.front() == '}' {
            break;
        }
        let offset := input.position;
        // `name = value`, where `name == value` is an element that compares.
        let word := input.word_read();
        parser.space()!;
        let is_named := word.count > 0 and input.front() == '=' and not parser.has("==");
        input.position = offset;
        if members.items.count > 0 and is_named != has_names {
            return .error(input.stop_syntax("only fields or only elements", "both"));
        }
        has_names = is_named;
        let mut name := "";
        if is_named {
            name = parser.name("a field's name")!;
            if not names.add(name, input.scratch())! {
                input.position = offset;
                return .error(input.stop_syntax("each field once", f"{name} again"));
            }
            parser.space()!;
            input.position += 1;
        }
        _ = members.push(.{ name, offset, value = parser.value()! })!;
        parser.space()!;
        if input.front() != ',' {
            break;
        }
        input.position += 1;
    }
    input.byte_expect('}')!;
    let kind: ExpressionKind = if has_names { .record } else { .items };
    return parser.push(.{ kind, offset = start, start, members = members.items });
};

const NcParser.interpolation := fn(parser: *mut NcParser) -> Result(u32, Stopped)
limit depth CALLS_MAX
{
    let input := parser.input;
    let start := input.position;
    let mut members := list.DynamicArray(Member).create(input.scratch());
    input.position += 2;
    loop limit none {
        let name := input.quoted_read(.interpolated)!;
        if input.front() == '"' {
            input.position += 1;
            // What stands behind the last hole.
            return parser.push(.{ kind = .interpolation, offset = start, start, name, members = members.items });
        }
        input.position += 1;
        let offset := input.position;
        let value := parser.value()!;
        parser.space()!;
        input.byte_expect('}')!;
        _ = members.push(.{ name, offset, value })!;
    }
};
