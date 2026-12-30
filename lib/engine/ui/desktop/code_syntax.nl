//! Splits a line of C, Lua or nyangine's `.nya` object format into coloured spans. What is still open at the line's end,
//! a block comment or a Lua long string, goes on to the next line in a `State`. It allocates nothing and builds no tree,
//! so an editor colours only the lines it draws and finds the state of the first by running over those above it.
//!
//! ```nya
//! let mut state: code_syntax.State = .closed;
//! let mut room: code_syntax.Spans = .{};
//! for line in text.lines(source) {
//!     for span in code_syntax.highlight(.lua, line, &mut state, room[..]) {
//!         draw(line[span.start .. span.end], span.token);
//!     }
//! }
//! ```
//!
//! It is a scanner and no parser: words are sorted by small tables and, in C, by how they are spelled.
scope code_syntax;

const text := scope "std/text";

/// The rest of a line past so many spans is plain text.
pub const SPANS_MAX: u64 = 128;

pub const Language := enum u8 {
    plain;
    c;
    lua;
    /// Its keys stay plain; types, literals and comments are coloured.
    nya;
};

pub const Token := enum u8 {
    text;
    keyword;
    type;
    /// `true`, `nil`, `nullptr`, and in C a name all in capitals, which is a macro's.
    constant;
    number;
    string;
    comment;
    /// The `#` of C and the word after it.
    directive;
};

/// Bytes of a line. One never ends inside a character, so each can be drawn as a label of its own.
pub const Span := struct {
    start: u64 = 0;
    end: u64 = 0;
    token: Token = .text;
};

pub const Spans := Span[SPANS_MAX];

/// What a line leaves open for the next.
pub const State := union {
    closed;
    /// Up to `*/`.
    comment;
    /// Lua's long brackets, by their count of `=`, which only the same count closes.
    long_comment: u64;
    long_string: u64;
};

const C_KEYWORDS: Slice(*String) = .{
    "alignas",
    "alignof",
    "auto",
    "break",
    "case",
    "const",
    "constexpr",
    "continue",
    "default",
    "defer",
    "do",
    "else",
    "enum",
    "extern",
    "for",
    "goto",
    "if",
    "inline",
    "register",
    "restrict",
    "return",
    "sizeof",
    "static",
    "static_assert",
    "struct",
    "switch",
    "thread_local",
    "typedef",
    "typeof",
    "union",
    "volatile",
    "while",
};

const C_TYPES: Slice(*String) = .{
    "void",
    "char",
    "short",
    "int",
    "long",
    "float",
    "double",
    "signed",
    "unsigned",
    "bool",
    "_Bool",
    "b8",
    "b16",
    "b32",
    "b64",
    "u8",
    "u16",
    "u32",
    "u64",
    "s8",
    "s16",
    "s32",
    "s64",
    "f32",
    "f64",
    "f32x2",
    "f32x3",
    "f32x4",
};

const C_CONSTANTS: Slice(*String) = .{ "true", "false", "nullptr" };

const LUA_KEYWORDS: Slice(*String) = .{
    "and",
    "break",
    "do",
    "else",
    "elseif",
    "end",
    "for",
    "function",
    "goto",
    "if",
    "in",
    "local",
    "not",
    "or",
    "repeat",
    "return",
    "then",
    "until",
    "while",
};

const LUA_CONSTANTS: Slice(*String) = .{ "nil", "true", "false" };

const NYA_KEYWORDS: Slice(*String) = .{ "nya" };

/// The value types of the format's grammar, and `object` and `any`, which head its arrays.
const NYA_TYPES: Slice(*String) = .{
    "void",
    "b8",
    "b16",
    "b32",
    "b64",
    "b128",
    "u8",
    "u16",
    "u32",
    "u64",
    "u128",
    "s8",
    "s16",
    "s32",
    "s64",
    "s128",
    "f16",
    "f32",
    "f64",
    "f128",
    "char",
    "wchar",
    "string",
    "wstring",
    "array",
    "object",
    "any",
};

const NYA_CONSTANTS: Slice(*String) = .{ "true", "false", "null" };

/// Where spans go: into the last one when it is of the same kind, and into one plain run once the room is used up.
const Output := struct {
    room: Slice(*mut Span);
    count: u64 = 0;
};

const Output.add := fn(output: *mut Output, start: u64, end: u64, token: Token) {
    if end <= start or output.room.count == 0 {
        return;
    }
    if output.count > 0 {
        let last := &mut output.room[output.count - 1];
        let is_full := output.count == output.room.count;
        if last.token == token or is_full {
            if last.token != token {
                last.token = .text;
            }
            last.end = end;
            return;
        }
    }
    output.room[output.count] = .{ start, end, token };
    output.count += 1;
};

/// Whether `byte` stands in a name. No byte of a character beyond ASCII does here.
const is_name_byte := fn(byte: u8) -> b8 {
    return text.is_letter_or_digit(byte) or byte == '_';
};

/// The longest word any table holds, `static_assert`; a longer name is in none of them.
const TABLE_WORD_MAX: u64 = 13;

/// Entries of another length or another first byte are passed over without comparing their text.
const is_one_of := fn(word: String, table: Slice(*String)) -> b8 {
    let first := word.bytes()[0];
    for entry in table {
        if entry.count == word.count and entry.bytes()[0] == first and *entry == word {
            return true;
        }
    }
    return false;
};

const table_token := fn(
    word: String,
    keywords: Slice(*String),
    types: Slice(*String),
    constants: Slice(*String),
) -> Token {
    if word.count > TABLE_WORD_MAX {
        return .text;
    }
    if is_one_of(word, keywords) {
        return .keyword;
    }
    if is_one_of(word, types) {
        return .type;
    }
    return if is_one_of(word, constants) { .constant } else { .text };
};

/// A C name no table holds, by its spelling: two or more capitals and no small letter are a macro's, `_t` at the end or
/// a capital in front of small letters a type's.
const c_name_token := fn(word: String) -> Token {
    let bytes := word.bytes();
    let mut upper: u64 = 0;
    let mut lower: u64 = 0;
    for byte in bytes {
        upper += if text.is_upper(*byte) { 1 } else { 0 };
        lower += if text.is_lower(*byte) { 1 } else { 0 };
    }
    if upper >= 2 and lower == 0 {
        return .constant;
    }
    let is_type := (bytes.count > 2 and text.ends_with(word, "_t")) or (text.is_upper(bytes[0]) and lower > 0);
    return if is_type { .type } else { .text };
};

const word_token := fn(language: Language, word: String) -> Token {
    return switch language {
        case .plain: { .text };
        case .c: {
            let token := table_token(word, C_KEYWORDS, C_TYPES, C_CONSTANTS);
            if token == .text { c_name_token(word) } else { token }
        };
        case .lua: { table_token(word, LUA_KEYWORDS, .{}, LUA_CONSTANTS) };
        case .nya: { table_token(word, NYA_KEYWORDS, NYA_TYPES, NYA_CONSTANTS) };
    };
};

/// The count of `=` in the long bracket that opens at `at`, `[[` or `[==[`.
const long_bracket_level := fn(bytes: Slice(*u8), at: u64) -> ?u64 {
    if at >= bytes.count or bytes[at] != '[' {
        return .none;
    }
    let mut end := at + 1;
    while end < bytes.count and bytes[end] == '=' limit iterations bytes.count {
        end += 1;
    }
    if end >= bytes.count or bytes[end] != '[' {
        return .none;
    }
    return .some(end - at - 1);
};

const long_bracket_end := fn(bytes: Slice(*u8), from: u64, level: u64) -> ?u64 {
    for at in from .. bytes.count {
        if bytes[at] != ']' {
            continue;
        }
        let mut end := at + 1;
        while end < bytes.count and bytes[end] == '=' limit iterations bytes.count {
            end += 1;
        }
        if end < bytes.count and bytes[end] == ']' and end - at - 1 == level {
            return .some(end + 1);
        }
    }
    return .none;
};

const comment_end := fn(bytes: Slice(*u8), from: u64) -> ?u64 {
    for at in from .. bytes.count {
        if bytes[at] == '*' and at + 1 < bytes.count and bytes[at + 1] == '/' {
            return .some(at + 2);
        }
    }
    return .none;
};

/// Where what is open closes, looking from `from` on: past its closer with nothing open any more, else the line's end.
const State.close := fn(state: *mut State, bytes: Slice(*u8), from: u64) -> u64 {
    let end := switch *state {
        case .closed: { .some(from) };
        case .comment: { comment_end(bytes, from) };
        case .long_comment(level), .long_string(level): { long_bracket_end(bytes, from, level) };
    };
    if end is .some(_) {
        *state = .closed;
    }
    return end.or(bytes.count);
};

const State.token := fn(state: State) -> Token {
    return switch state {
        case .closed: { .text };
        case .comment, .long_comment(_): { .comment };
        case .long_string(_): { .string };
    };
};

/// Past the literal whose quote stands at `from`: its closing quote or the line's end, what follows a `\` skipped.
const quoted_end := fn(bytes: Slice(*u8), from: u64) -> u64 {
    let mut at := from + 1;
    while at < bytes.count limit iterations bytes.count {
        if bytes[at] == bytes[from] {
            return at + 1;
        }
        at += if bytes[at] == '\\' { 2 } else { 1 };
    }
    return bytes.count;
};

/// Past the number at `from`: its digits, the letters of a base, a suffix or an exponent, that exponent's sign, dots,
/// and in C the `'` between two digits.
const number_end := fn(language: Language, bytes: Slice(*u8), from: u64) -> u64 {
    for at in from + 1 .. bytes.count {
        let byte := bytes[at];
        let before := bytes[at - 1];
        let is_sign := (byte == '+' or byte == '-')
            and (before == 'e' or before == 'E' or before == 'p' or before == 'P');
        let is_separator := language == .c
            and byte == '\''
            and text.hex_digit_value(before) is .some(_)
            and at + 1 < bytes.count
            and text.hex_digit_value(bytes[at + 1]) is .some(_);
        if not (is_name_byte(byte) or byte == '.' or is_sign or is_separator) {
            return at;
        }
    }
    return bytes.count;
};

const name_end := fn(bytes: Slice(*u8), from: u64) -> u64 {
    for at in from .. bytes.count {
        if not is_name_byte(bytes[at]) {
            return at;
        }
    }
    return bytes.count;
};

/// Past the `#` at `from`, the blanks after it and the directive's name.
const directive_end := fn(bytes: Slice(*u8), from: u64) -> u64 {
    let mut at := from + 1;
    while at < bytes.count and (bytes[at] == ' ' or bytes[at] == '\t') limit iterations bytes.count {
        at += 1;
    }
    return name_end(bytes, at);
};

/// Past the punctuation at `from`: one mark, a run of dots, or one whole character beyond ASCII.
const mark_end := fn(bytes: Slice(*u8), from: u64) -> u64 {
    let first := bytes[from];
    for at in from + 1 .. bytes.count {
        let is_same_character := first >= 0x80 and (bytes[at] & 0xC0) == 0x80;
        // Of `a..1` in Lua and `...` in C, which begin no number.
        let is_same_run := first == '.' and bytes[at] == '.';
        if not (is_same_character or is_same_run) {
            return at;
        }
    }
    return bytes.count;
};

const space_end := fn(bytes: Slice(*u8), from: u64) -> u64 {
    for at in from .. bytes.count {
        if not text.is_space(bytes[at]) {
            return at;
        }
    }
    return bytes.count;
};

/// The spans of `line`, which holds no newline, in order and without a gap, two neighbours never of one kind. They lie
/// in `room`; without any only `state` is carried on.
pub const highlight := fn(
    language: Language,
    line: String,
    state: *mut State,
    room: Slice(*mut Span) = .{},
) -> Slice(*Span) {
    let bytes := line.bytes();
    let mut output: Output = .{ room };
    if language == .plain {
        output.add(0, bytes.count, .text);
        return room[..output.count];
    }

    let open := state.token();
    let mut at := state.close(bytes, 0);
    output.add(0, at, open);

    // A directive stands first on its line, behind nothing but spaces and comments.
    let mut has_code := false;
    while at < bytes.count limit iterations bytes.count {
        let start := at;
        let byte := bytes[start];
        let next: u8 = if start + 1 < bytes.count { bytes[start + 1] } else { 0 };
        let mut token: Token = .text;

        if text.is_space(byte) {
            at = space_end(bytes, start);
        } else if language == .lua and byte == '-' and next == '-' {
            token = .comment;
            at = bytes.count;
            if let .some(level) := long_bracket_level(bytes, start + 2) {
                *state = .long_comment(level);
                at = state.close(bytes, start + 4 + level);
            }
        } else if language != .lua and byte == '/' and next == '/' {
            token = .comment;
            at = bytes.count;
        } else if language != .lua and byte == '/' and next == '*' {
            token = .comment;
            *state = .comment;
            at = state.close(bytes, start + 2);
        } else if byte == '"' or (byte == '\'' and language != .nya) {
            token = .string;
            at = quoted_end(bytes, start);
        } else if text.is_digit(byte)
            or (byte == '.' and text.is_digit(next))
            or (byte == '-' and language == .nya and text.is_digit(next)) {
                token = .number;
                at = number_end(language, bytes, start);
            } else if is_name_byte(byte) {
                at = name_end(bytes, start);
                token = word_token(language, line[start .. at]);
            } else if byte == '#' and language == .c and not has_code {
                token = .directive;
                at = directive_end(bytes, start);
            } else {
                at = mark_end(bytes, start);
                if language == .lua {
                    if let .some(level) := long_bracket_level(bytes, start) {
                        token = .string;
                        *state = .long_string(level);
                        at = state.close(bytes, start + 2 + level);
                    }
                }
            }

        has_code = has_code or not (text.is_space(byte) or token == .comment);
        output.add(start, at, token);
    }
    return room[..output.count];
};
