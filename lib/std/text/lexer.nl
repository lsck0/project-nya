//! A lexer for text in the C family: identifiers, numbers, quoted text, comments and symbols, each a view into the
//! source. It allocates nothing; `lexer.tokens(source) |> iter.collect(memory)` keeps the tokens.
//!
//! A token prints as `3:7 string "abc"`, and a `Fault` as a message at its place with the line and carets below it.
scope lexer;

const .{ error, io, text } := scope "std";

pub const Options := struct {
    /// Whether characters past ASCII start and continue an identifier.
    unicode_identifiers: b8 = false;
    /// Whether `'...'` is a character literal and a `'` between two digits separates them, `0x8000'0000`.
    character_literals: b8 = false;
};

pub const Kind := union {
    identifier;
    integer;
    float;
    string: Quoted;
    character: Quoted;
    comment: struct {
        single_line: b8;
        terminated: b8;
    };
    /// One printable ASCII character that starts nothing else, a minus sign included.
    symbol: u8;
    /// One character that starts no token.
    invalid;
};

pub const Quoted := struct {
    /// False where the source ends before the closing quote.
    terminated: b8;
};

pub const Token := struct {
    kind: Kind;
    /// The token as written, without the quotes of a literal or the delimiters of a comment. Escapes stay as they are.
    text: String;
    /// The byte offset of `text` in the source.
    offset: u64;
    /// The line of the token's first character, an opening quote or delimiter included, counted from 1.
    line: u64;
    /// The byte column of the same character, counted from 1.
    column: u64;
};

/// `3:7 string "abc"`, with `, unterminated` behind a literal or comment the source ends in.
pub const Token.format := fn(token: *Token, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(f"{token.line}:{token.column} {token.kind_name()} {token.text:?}")!;
    if not token.is_terminated() {
        out.write(", unterminated")!;
    }
};

pub const Token.kind_name := fn(token: *Token) -> String {
    return switch token.kind {
        case .identifier: { "identifier" };
        case .integer: { "integer" };
        case .float: { "float" };
        case .string(_): { "string" };
        case .character(_): { "character" };
        case .comment(_): { "comment" };
        case .symbol(_): { "symbol" };
        case .invalid: { "invalid" };
    };
};

pub const Token.is_terminated := fn(token: *Token) -> b8 {
    return switch token.kind {
        case .string(quoted), .character(quoted): { quoted.terminated };
        case .comment(comment): { comment.terminated };
        case _: { true };
    };
};

/// What is wrong with a token whatever the grammar: an `invalid` one, or one without its end.
pub const Token.fault := fn(token: *Token, source: String, path: String = "") -> ?Fault {
    let message := switch token.kind {
        case .invalid: { "this character starts no token" };
        case .string(quoted) if not quoted.terminated: { "this string has no closing quote" };
        case .character(quoted) if not quoted.terminated: { "this character literal has no closing quote" };
        case .comment(comment) if not comment.terminated: { "this comment has no closing `*/`" };
        case _: {
            return .none;
        };
    };
    return .some(.{ source, path, token = *token, message });
};

/// An error at a token, a parser's own among them: `.{ source, path, token, message = "expected a number" }`.
pub const Fault := struct {
    source: String;
    /// The file the source came from, empty for none.
    path: String = "";
    token: Token;
    message: String;
};

pub const Fault.exit_code: u8 = 65;

/// `scene.txt:3:8: this string has no closing quote`, then the line and carets under the token.
pub const Fault.format := fn(fault: *Fault, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    let token := &fault.token;
    let opening_count: u64 = switch token.kind {
        case .string(_), .character(_): { 1 };
        case .comment(_): { 2 };
        case _: { 0 };
    };
    let closing_count := if token.is_terminated() { opening_count } else { 0 };
    let token_start := token.offset - opening_count;
    let line_start := token_start - (token.column - 1);
    let end := line_end(fault.source, line_start);
    let token_end := token.offset + token.text.count + closing_count;

    if fault.path.count > 0 {
        out.write(f"{fault.path}:")!;
    }
    out.write(f"{token.line}:{token.column}: {fault.message}\n  {fault.source[line_start .. end]}\n  ")!;
    // A tab stays a tab, so the carets stand below the token at any tab width.
    for character in fault.source[line_start .. token_start] {
        out.write(if character == '\t' { "\t" } else { " " })!;
    }
    out.write("^")!;
    let marked_end := if token_end < end { token_end } else { end };
    let mut is_first := true;
    for _ in fault.source[token_start .. marked_end] {
        out.write(if is_first { "" } else { "^" })!;
        is_first = false;
    }
};

/// The walk over a source's tokens. A copy of it is a place to come back to.
pub const Tokens := struct {
    source: String;
    options: Options = .{};
    offset: u64 = 0;
    line: u64 = 1;
    column: u64 = 1;
};

pub const tokens := fn(source: String, options: Options = .{}) -> Tokens {
    return .{ source, options };
};

pub const Tokens.Item := Token;

pub const Tokens.walk := fn(walk: Tokens) -> Tokens {
    return walk;
};

/// The next token, `.none` at the end of the source and at every call after it.
pub const Tokens.next := fn(walk: *mut Tokens) -> ?Token {
    let source := walk.source;
    walk.advance_to(space_end(source, walk.offset));
    if walk.offset >= source.count {
        return .none;
    }

    let scan := token_scan(source, walk.offset, walk.options);
    let token: Token = .{
        kind = scan.kind,
        text = source[scan.start .. scan.end],
        offset = scan.start,
        line = walk.line,
        column = walk.column,
    };
    walk.advance_to(scan.next);
    return token;
};

/// Moves to `offset`, the one place that counts lines, so a line break inside a token counts as any other.
const Tokens.advance_to := fn(walk: *mut Tokens, offset: u64) {
    while walk.offset < offset limit none {
        if byte_at(walk.source, walk.offset) == '\n' {
            walk.line += 1;
            walk.column = 1;
        } else {
            walk.column += 1;
        }
        walk.offset += 1;
    }
};

/// One token found in the source: its text is `start..end`, and the source goes on at `next`.
const Scan := struct {
    kind: Kind;
    start: u64;
    end: u64;
    next: u64;
};

const token_scan := fn(source: String, start: u64, options: Options) -> Scan {
    let following := byte_at(source, start + 1);
    switch byte_at(source, start) {
        case 'a' ..= 'z', 'A' ..= 'Z', '_': {
            return whole(.identifier, start, identifier_end(source, start, options));
        };
        case 0x80 ..= 0xFF if options.unicode_identifiers: {
            return whole(.identifier, start, identifier_end(source, start, options));
        };
        case '0' ..= '9': {
            return number_scan(source, start, options);
        };
        case '"': {
            let (end, terminated) := quoted_end(source, start + 1, '"');
            return delimited(.string(.{ terminated }), start + 1, end, terminated, 1);
        };
        case '\'' if options.character_literals: {
            let (end, terminated) := quoted_end(source, start + 1, '\'');
            return delimited(.character(.{ terminated }), start + 1, end, terminated, 1);
        };
        case '/' if following == '/': {
            let end := line_end(source, start + 2);
            return whole(.comment(.{ single_line = true, terminated = true }), start + 2, end);
        };
        case '/' if following == '*': {
            let (end, terminated) := block_comment_end(source, start + 2);
            return delimited(.comment(.{ single_line = false, terminated }), start + 2, end, terminated, 2);
        };
        case ' ' ..= '~': {
            return whole(.symbol(byte_at(source, start)), start, start + 1);
        };
        case _: {
            return whole(.invalid, start, character_end(source, start));
        };
    }
};

const whole := fn(kind: Kind, start: u64, end: u64) -> Scan {
    return .{ kind, start, end, next = end };
};

const delimited := fn(kind: Kind, start: u64, end: u64, terminated: b8, closing_count: u64) -> Scan {
    return .{ kind, start, end, next = if terminated { end + closing_count } else { end } };
};

/// A number has at most one point and one exponent, each only where a digit follows, so `1.x` is `1`, `.` and `x`, and
/// `1e` is `1` and `e`. A prefix with no digit after it is the integer `0` and an identifier.
const number_scan := fn(source: String, start: u64, options: Options) -> Scan {
    let marker := byte_at(source, start + 1);
    let prefixed := byte_at(source, start) == '0';
    if prefixed and (marker == 'b' or marker == 'B') and is_digit(byte_at(source, start + 2), 2) {
        return whole(.integer, start, digits_end(source, start + 2, 2, options));
    }

    let hexadecimal := prefixed and (marker == 'x' or marker == 'X') and is_digit(byte_at(source, start + 2), 16);
    let radix: u8 = if hexadecimal { 16 } else { 10 };
    let mut end := digits_end(source, if hexadecimal { start + 2 } else { start }, radix, options);
    let mut kind: Kind = .integer;

    if byte_at(source, end) == '.' and is_digit(byte_at(source, end + 1), radix) {
        kind = .float;
        end = digits_end(source, end + 1, radix, options);
    }

    let exponent := byte_at(source, end);
    let has_exponent := if hexadecimal {
        exponent == 'p' or exponent == 'P'
    } else {
        exponent == 'e' or exponent == 'E'
    };
    if has_exponent {
        let sign := byte_at(source, end + 1);
        let digits := if sign == '+' or sign == '-' { end + 2 } else { end + 1 };
        if is_digit(byte_at(source, digits), 10) {
            kind = .float;
            end = digits_end(source, digits, 10, options);
        }
    }
    return whole(kind, start, end);
};

const digits_end := fn(source: String, start: u64, radix: u8, options: Options) -> u64 {
    let mut end := start;
    loop limit none {
        let separated := options.character_literals and end > start and byte_at(source, end) == '\'';
        let digit := if separated { end + 1 } else { end };
        if not is_digit(byte_at(source, digit), radix) {
            return end;
        }
        end = digit + 1;
    }
};

/// The offset of the closing quote and whether there is one. A backslash takes the next byte with it.
const quoted_end := fn(source: String, start: u64, quote_mark: u8) -> (u64, b8) {
    let mut end := start;
    while end < source.count limit none {
        let byte := byte_at(source, end);
        if byte == quote_mark {
            return (end, true);
        }
        end += if byte == '\\' and end + 1 < source.count { 2 } else { 1 };
    }
    return (source.count, false);
};

const block_comment_end := fn(source: String, start: u64) -> (u64, b8) {
    let mut end := start;
    while end < source.count limit none {
        if byte_at(source, end) == '*' and byte_at(source, end + 1) == '/' {
            return (end, true);
        }
        end += 1;
    }
    return (source.count, false);
};

const line_end := fn(source: String, start: u64) -> u64 {
    let mut end := start;
    while end < source.count and byte_at(source, end) != '\n' limit none {
        end += 1;
    }
    return end;
};

const space_end := fn(source: String, start: u64) -> u64 {
    let mut end := start;
    loop limit none {
        switch byte_at(source, end) {
            case ' ', '\t', '\r', '\n': {
                end += 1;
            };
            case _: {
                return end;
            };
        }
    }
};

const identifier_end := fn(source: String, start: u64, options: Options) -> u64 {
    let mut end := start;
    loop limit none {
        switch byte_at(source, end) {
            case 'a' ..= 'z', 'A' ..= 'Z', '0' ..= '9', '_': {
                end += 1;
            };
            case 0x80 ..= 0xFF if options.unicode_identifiers: {
                end += 1;
            };
            case _: {
                return end;
            };
        }
    }
};

/// Past the whole character at `start`, so a token never splits one.
const character_end := fn(source: String, start: u64) -> u64 {
    let mut end := start + 1;
    while byte_at(source, end) >= 0x80 and byte_at(source, end) < 0xC0 limit none {
        end += 1;
    }
    return end;
};

const is_digit := fn(byte: u8, radix: u8) -> b8 {
    return switch byte {
        case '0' ..= '9': { byte - '0' < radix };
        case 'a' ..= 'f', 'A' ..= 'F': { radix == 16 };
        case _: { false };
    };
};

/// The byte at `offset`, zero past the end. A zero byte starts no token, so a scan ends at both alike.
const byte_at := fn(source: String, offset: u64) -> u8 {
    return if offset < source.count { source.bytes()[offset] } else { 0 };
};
