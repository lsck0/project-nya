//! SQLite's syntax, read without a database: its tokens, and whether a text is one statement. It knows no table and no
//! column; what a name stands for is the business of a checker with models, R-174.
scope syntax;

const text := scope "std/text";

pub const Problem := struct {
    /// The byte it is about.
    offset: u64;
    message: String;
};

pub const Error := union {
    malformed: Problem;
};

pub const TokenKind := enum u8 {
    /// A keyword or a name; SQL tells them apart only by where they stand.
    word;
    /// `"name"`, `[name]` or `` `name` ``.
    quoted_name;
    string;
    blob;
    number;
    /// `?`, `?1`, `:name`, `@name` or `$name`.
    parameter;
    symbol;
    end;
};

pub const Token := struct {
    kind: TokenKind;
    start: u64;
    end: u64;
};

/// How deep brackets and subqueries nest, SQLite's own bound being 1000 for the whole expression.
const DEPTH_MAX: u32 = 200;

/// Longer ones first, so that the longest fits.
const SYMBOLS: Slice(*String) = .{
    "->>",
    "||",
    "->",
    "<<",
    ">>",
    "<=",
    ">=",
    "==",
    "<>",
    "!=",
    "(",
    ")",
    ",",
    ".",
    ";",
    "+",
    "-",
    "*",
    "/",
    "%",
    "&",
    "|",
    "~",
    "<",
    ">",
    "=",
};

const BINARY: Slice(*String) = .{
    "->>",
    "||",
    "->",
    "<<",
    ">>",
    "<=",
    ">=",
    "==",
    "<>",
    "!=",
    "+",
    "-",
    "*",
    "/",
    "%",
    "&",
    "|",
    "<",
    ">",
    "=",
};

/// The keywords SQLite does not read as a name wherever one stands. Every checker of SQL in `std` asks this one list.
pub const RESERVED: Slice(*String) = .{
    "add",
    "all",
    "alter",
    "and",
    "as",
    "autoincrement",
    "between",
    "case",
    "cast",
    "check",
    "collate",
    "commit",
    "constraint",
    "create",
    "default",
    "deferrable",
    "delete",
    "distinct",
    "drop",
    "else",
    "escape",
    "except",
    "exists",
    "foreign",
    "from",
    "group",
    "having",
    "in",
    "index",
    "insert",
    "intersect",
    "into",
    "is",
    "isnull",
    "join",
    "limit",
    "not",
    "nothing",
    "notnull",
    "null",
    "on",
    "or",
    "order",
    "primary",
    "raise",
    "references",
    "returning",
    "select",
    "set",
    "table",
    "then",
    "to",
    "transaction",
    "union",
    "unique",
    "update",
    "using",
    "values",
    "when",
    "where",
    "with",
};

/// Names everywhere but as an alias without `as`, where they begin the next clause.
const NO_ALIAS: Slice(*String) = .{
    "cross",
    "full",
    "indexed",
    "inner",
    "left",
    "natural",
    "outer",
    "right",
    "window",
};

/// Statements checked for their first word, literals and brackets alone.
const OTHERS: Slice(*String) = .{
    "alter",
    "analyze",
    "attach",
    "begin",
    "commit",
    "create",
    "detach",
    "drop",
    "end",
    "pragma",
    "reindex",
    "release",
    "rollback",
    "savepoint",
    "vacuum",
};

const malformed := fn(offset: u64, message: String) -> Error {
    return .malformed(.{ offset, message });
};

const is_name_byte := fn(byte: u8) -> b8 {
    // Every byte past ASCII belongs to a name, as in SQLite.
    return text.is_letter_or_digit(byte) or byte == '_' or byte == '$' or byte >= 0x80;
};

/// The offset of the next byte that is neither space nor comment.
const blank_end := fn(source: Slice(*u8), offset: u64) -> Result(u64, Error) {
    let mut at := offset;
    while at < source.count limit iterations source.count {
        let rest := source[at..];
        if text.is_space(rest[0]) {
            at += 1;
        } else if text.starts_with(rest, "--".bytes()) {
            at += text.find(rest, "\n".bytes()).or(rest.count);
        } else if text.starts_with(rest, "/*".bytes()) {
            // The star that opens it does not close it, as in `/*/`.
            let .some(length) := text.find(rest[2..], "*/".bytes()) else {
                return .error(malformed(at, "this comment has no end"));
            };
            at += length + 4;
        } else {
            return at;
        }
    }
    return at;
};

/// The offset past the closing `mark` of the literal at `start`; a doubled mark stands for itself.
const quoted_end := fn(source: Slice(*u8), start: u64, mark: u8) -> Result(u64, Error) {
    let mut at := start + 1;
    while at < source.count limit iterations source.count {
        if source[at] != mark {
            at += 1;
        } else if mark != ']' and at + 1 < source.count and source[at + 1] == mark {
            at += 2;
        } else {
            return at + 1;
        }
    }
    return .error(malformed(start, "this quote has no end"));
};

const names_end := fn(source: Slice(*u8), start: u64) -> u64 {
    let mut at := start;
    while at < source.count and is_name_byte(source[at]) limit iterations source.count {
        at += 1;
    }
    return at;
};

const digits_end := fn(source: Slice(*u8), start: u64) -> u64 {
    let mut at := start;
    while at < source.count and (text.is_digit(source[at]) or source[at] == '_') limit iterations source.count {
        at += 1;
    }
    return at;
};

const number_end := fn(source: Slice(*u8), start: u64) -> Result(u64, Error) {
    let mut at := start;
    let mut is_whole := true;
    if text.starts_with(source[start..], "0x".bytes()) or text.starts_with(source[start..], "0X".bytes()) {
        at = start + 2;
        while at < source.count and text.hex_digit_value(source[at]) is .some(_) limit iterations source.count {
            at += 1;
        }
        is_whole = at > start + 2;
    } else {
        at = digits_end(source, start);
        if at < source.count and source[at] == '.' {
            at = digits_end(source, at + 1);
        }
        if at < source.count and text.to_ascii_lower(source[at]) == 'e' {
            let is_signed := at + 1 < source.count and (source[at + 1] == '+' or source[at + 1] == '-');
            let digits := if is_signed { at + 2 } else { at + 1 };
            at = digits_end(source, digits);
            is_whole = at > digits;
        }
    }
    if not is_whole or (at < source.count and is_name_byte(source[at])) {
        return .error(malformed(start, "this number is malformed"));
    }
    return at;
};

/// The next token at or after `offset`, spaces and comments skipped; `.end` past the last.
pub const token_next := fn(source: String, offset: u64) -> Result(Token, Error) {
    let bytes := source.bytes();
    let start := blank_end(bytes, offset)!;
    if start >= bytes.count {
        return .{ kind = .end, start = bytes.count, end = bytes.count };
    }
    let byte := bytes[start];
    let next: u8 = if start + 1 < bytes.count { bytes[start + 1] } else { 0 };
    if byte == '\'' {
        return .{ kind = .string, start, end = quoted_end(bytes, start, '\'')! };
    }
    if byte == '"' or byte == '`' {
        return .{ kind = .quoted_name, start, end = quoted_end(bytes, start, byte)! };
    }
    if byte == '[' {
        return .{ kind = .quoted_name, start, end = quoted_end(bytes, start, ']')! };
    }
    if (byte == 'x' or byte == 'X') and next == '\'' {
        let end := quoted_end(bytes, start + 1, '\'')!;
        let digits := bytes[start + 2 .. end - 1];
        for digit in digits {
            if text.hex_digit_value(*digit) is .none {
                return .error(malformed(start, "a blob holds hexadecimal digits only"));
            }
        }
        if digits.count % 2 != 0 {
            return .error(malformed(start, "a blob holds two hexadecimal digits a byte"));
        }
        return .{ kind = .blob, start, end };
    }
    if text.is_digit(byte) or (byte == '.' and text.is_digit(next)) {
        return .{ kind = .number, start, end = number_end(bytes, start)! };
    }
    if byte == '?' {
        return .{ kind = .parameter, start, end = digits_end(bytes, start + 1) };
    }
    if byte == ':' or byte == '@' or byte == '$' {
        let end := names_end(bytes, start + 1);
        if end == start + 1 {
            return .error(malformed(start, "a parameter needs a name"));
        }
        return .{ kind = .parameter, start, end };
    }
    if is_name_byte(byte) {
        return .{ kind = .word, start, end = names_end(bytes, start) };
    }
    for symbol in SYMBOLS {
        if text.starts_with(bytes[start..], symbol.bytes()) {
            return .{ kind = .symbol, start, end = start + symbol.count };
        }
    }
    return .error(malformed(start, "SQL has no such character"));
};

const Parser := struct {
    source: String;
    token: Token;
    depth: u32 = 0;
};

const Parser.create := fn(source: String) -> Result(Parser, Error) {
    return .{ source, token = token_next(source, 0)! };
};

const Parser.advance := fn(parser: *mut Parser) -> Result(void, Error) {
    parser.token = token_next(parser.source, parser.token.end)!;
};

const Parser.refuse := fn(parser: *Parser, message: String) -> Error {
    return malformed(parser.token.start, message);
};

const Parser.words := fn(parser: *Parser) -> String {
    return parser.source[parser.token.start .. parser.token.end];
};

/// Whether the token is this keyword or symbol, in any case.
const Parser.at := fn(parser: *Parser, word: String) -> b8 {
    let is_plain := parser.token.kind == .word or parser.token.kind == .symbol;
    return is_plain and text.equal_ignore_ascii_case(parser.words(), word);
};

const Parser.at_any := fn(parser: *Parser, words: Slice(*String)) -> b8 {
    for word in words {
        if parser.at(*word) {
            return true;
        }
    }
    return false;
};

const Parser.take := fn(parser: *mut Parser, word: String) -> Result(b8, Error) {
    if not parser.at(word) {
        return false;
    }
    parser.advance()!;
    return true;
};

const Parser.expect := fn(parser: *mut Parser, word: String, message: String) -> Result(void, Error) {
    if not parser.take(word)! {
        return .error(parser.refuse(message));
    }
};

const Parser.close := fn(parser: *mut Parser) -> Result(void, Error) {
    parser.expect(")", "expected `)`")!;
};

/// One level deeper, to be given back with `parser.depth -= 1`.
const Parser.deepen := fn(parser: *mut Parser) -> Result(void, Error) {
    if parser.depth == DEPTH_MAX {
        return .error(parser.refuse("this nests too deep"));
    }
    parser.depth += 1;
};

const Parser.at_name := fn(parser: *Parser) -> b8 {
    return switch parser.token.kind {
        case .quoted_name: { true };
        case .word: { not parser.at_any(RESERVED) };
        case .string, .blob, .number, .parameter, .symbol, .end: { false };
    };
};

const Parser.name := fn(parser: *mut Parser, message: String) -> Result(void, Error) {
    if not parser.at_name() {
        return .error(parser.refuse(message));
    }
    parser.advance()!;
};

/// `name` or `schema.name`.
const Parser.qualified_name := fn(parser: *mut Parser) -> Result(void, Error) {
    parser.name("expected a table's name")!;
    if parser.take(".")! {
        parser.name("expected a table's name")!;
    }
};

/// `(name, name)`, the first `(` still ahead.
const Parser.names := fn(parser: *mut Parser) -> Result(void, Error) {
    parser.expect("(", "expected `(`")!;
    loop limit iterations parser.source.count {
        parser.name("expected a column's name")!;
        if not parser.take(",")! {
            break;
        }
    }
    parser.close()!;
};

const Parser.alias := fn(parser: *mut Parser) -> Result(void, Error) {
    if parser.take("as")! {
        if parser.token.kind == .string {
            parser.advance()!;
        } else {
            parser.name("expected a name after `as`")!;
        }
    } else if parser.at_name() and not parser.at_any(NO_ALIAS) {
        parser.advance()!;
    }
};

/// The alias of a table that a statement writes to, which SQLite takes only after `as`.
const Parser.alias_written := fn(parser: *mut Parser) -> Result(void, Error) {
    if parser.take("as")! {
        parser.name("expected a name after `as`")!;
    } else if parser.at_name() and not parser.at("indexed") {
        return .error(parser.refuse("a table that is written takes its other name after `as`"));
    }
};

// Expressions. Only whether one stands there matters, so operators need no precedence, but for the `and` of `between`.

const Parser.expression := fn(parser: *mut Parser) -> Result(void, Error)
limit depth DEPTH_MAX
{
    parser.operators(true)!;
};

const Parser.expressions := fn(parser: *mut Parser) -> Result(void, Error)
limit depth DEPTH_MAX
{
    loop limit iterations parser.source.count {
        parser.expression()!;
        if not parser.take(",")! {
            break;
        }
    }
};

const Parser.operators := fn(parser: *mut Parser, takes_and: b8) -> Result(void, Error)
limit depth DEPTH_MAX
{
    parser.deepen()!;
    parser.operand()!;
    loop limit iterations parser.source.count {
        if parser.at_any(BINARY) or parser.at("or") or (takes_and and parser.at("and")) {
            parser.advance()!;
            parser.operand()!;
        } else if parser.take("is")! {
            _ = parser.take("not")!;
            if parser.take("distinct")! {
                parser.expect("from", "expected `from` after `is distinct`")!;
            }
            parser.operand()!;
        } else if parser.take("collate")! {
            parser.name("expected a collation's name")!;
        } else if parser.at("isnull") or parser.at("notnull") {
            parser.advance()!;
        } else if parser.at("not") {
            parser.advance()!;
            if parser.take("null")! {
                continue;
            }
            if not parser.comparison()! {
                return .error(parser.refuse("expected `like`, `in`, `between` or `null` after `not`"));
            }
        } else if not parser.comparison()! {
            break;
        }
    }
    parser.depth -= 1;
};

/// What may follow an operand with or without `not`; false when none of it does.
const Parser.comparison := fn(parser: *mut Parser) -> Result(b8, Error)
limit depth DEPTH_MAX
{
    if parser.at_any(.{ "like", "glob", "regexp", "match" }) {
        parser.advance()!;
        parser.operand()!;
        if parser.take("escape")! {
            parser.operand()!;
        }
        return true;
    }
    if parser.take("between")! {
        parser.operators(false)!;
        parser.expect("and", "expected `and` in `between`")!;
        parser.operand()!;
        return true;
    }
    if not parser.take("in")! {
        return false;
    }
    if parser.take("(")! {
        if parser.at_select() {
            parser.select()!;
        } else if not parser.at(")") {
            parser.expressions()!;
        }
        parser.close()!;
        return true;
    }
    parser.qualified_name()!;
    if parser.take("(")! {
        if not parser.at(")") {
            parser.expressions()!;
        }
        parser.close()!;
    }
    return true;
};

const Parser.operand := fn(parser: *mut Parser) -> Result(void, Error)
limit depth DEPTH_MAX
{
    while parser.at_any(.{ "-", "+", "~", "not" }) limit iterations parser.source.count {
        parser.advance()!;
    }
    switch parser.token.kind {
        case .number, .string, .blob, .parameter: {
            parser.advance()!;
            return .value(.{});
        };
        case .end: { return .error(parser.refuse("expected a value")); };
        case .word, .quoted_name, .symbol: {};
    }
    if parser.take("null")! {
        return .value(.{});
    }
    if parser.take("(")! {
        if parser.at_select() {
            parser.select()!;
        } else {
            parser.expressions()!;
        }
        parser.close()!;
        return .value(.{});
    }
    if parser.take("exists")! {
        parser.expect("(", "expected `(` after `exists`")!;
        parser.select()!;
        parser.close()!;
        return .value(.{});
    }
    if parser.take("case")! {
        parser.case_rest()!;
        return .value(.{});
    }
    if parser.at("cast") {
        parser.advance()!;
        parser.expect("(", "expected `(` after `cast`")!;
        parser.expression()!;
        parser.expect("as", "expected `as` in `cast`")!;
        parser.type_name()!;
        parser.close()!;
        return .value(.{});
    }
    parser.name("expected a value")!;
    if parser.take("(")! {
        parser.call_rest()!;
        return .value(.{});
    }
    for _ in 0 .. 2 {
        if parser.take(".")! {
            parser.name("expected a column's name")!;
        }
    }
};

const Parser.case_rest := fn(parser: *mut Parser) -> Result(void, Error)
limit depth DEPTH_MAX
{
    if not parser.at("when") {
        parser.expression()!;
    }
    parser.expect("when", "expected `when` in `case`")!;
    loop limit iterations parser.source.count {
        parser.expression()!;
        parser.expect("then", "expected `then` in `case`")!;
        parser.expression()!;
        if not parser.take("when")! {
            break;
        }
    }
    if parser.take("else")! {
        parser.expression()!;
    }
    parser.expect("end", "expected `end` after `case`")!;
};

/// `integer`, `varchar(20)`, `decimal(10, 2)`.
const Parser.type_name := fn(parser: *mut Parser) -> Result(void, Error) {
    parser.name("expected a type")!;
    while parser.at_name() limit iterations parser.source.count {
        parser.advance()!;
    }
    if parser.take("(")! {
        loop limit iterations 2 {
            _ = parser.take("-")! or parser.take("+")!;
            if parser.token.kind != .number {
                return .error(parser.refuse("expected a number"));
            }
            parser.advance()!;
            if not parser.take(",")! {
                break;
            }
        }
        parser.close()!;
    }
};

/// A call's arguments and what may follow its `)`.
const Parser.call_rest := fn(parser: *mut Parser) -> Result(void, Error)
limit depth DEPTH_MAX
{
    if not parser.take("*")! and not parser.at(")") {
        _ = parser.take("distinct")!;
        parser.expressions()!;
        parser.order()!;
    }
    parser.close()!;
    if parser.take("filter")! {
        parser.expect("(", "expected `(` after `filter`")!;
        parser.expect("where", "expected `where` in `filter`")!;
        parser.expression()!;
        parser.close()!;
    }
    if parser.take("over")! {
        if parser.take("(")! {
            parser.window_rest()!;
        } else {
            parser.name("expected a window")!;
        }
    }
};

/// A window's definition, up to and with its `)`.
const Parser.window_rest := fn(parser: *mut Parser) -> Result(void, Error)
limit depth DEPTH_MAX
{
    if parser.at_name() and not parser.at_any(.{ "partition", "range", "rows", "groups" }) {
        parser.advance()!;
    }
    if parser.take("partition")! {
        parser.expect("by", "expected `by` after `partition`")!;
        parser.expressions()!;
    }
    parser.order()!;
    if parser.at_any(.{ "range", "rows", "groups" }) {
        parser.advance()!;
        if parser.take("between")! {
            parser.window_bound()!;
            parser.expect("and", "expected `and` between a window's bounds")!;
        }
        parser.window_bound()!;
        if parser.take("exclude")! {
            if parser.take("no")! {
                parser.expect("others", "expected `others` after `no`")!;
            } else if parser.take("current")! {
                parser.expect("row", "expected `row` after `current`")!;
            } else if parser.at_any(.{ "group", "ties" }) {
                parser.advance()!;
            } else {
                return .error(parser.refuse("expected what the window excludes"));
            }
        }
    }
    parser.close()!;
};

const Parser.window_bound := fn(parser: *mut Parser) -> Result(void, Error)
limit depth DEPTH_MAX
{
    if parser.take("current")! {
        parser.expect("row", "expected `row` after `current`")!;
        return .value(.{});
    }
    if not parser.take("unbounded")! {
        parser.operators(false)!;
    }
    if not parser.at_any(.{ "preceding", "following" }) {
        return .error(parser.refuse("expected `preceding` or `following`"));
    }
    parser.advance()!;
};

/// `order by`, where it stands.
const Parser.order := fn(parser: *mut Parser) -> Result(void, Error)
limit depth DEPTH_MAX
{
    if not parser.take("order")! {
        return .value(.{});
    }
    parser.expect("by", "expected `by` after `order`")!;
    loop limit iterations parser.source.count {
        parser.expression()!;
        _ = parser.take("asc")! or parser.take("desc")!;
        if parser.take("nulls")! and not parser.take("first")! {
            parser.expect("last", "expected `first` or `last` after `nulls`")!;
        }
        if not parser.take(",")! {
            break;
        }
    }
};

const Parser.limit := fn(parser: *mut Parser) -> Result(void, Error)
limit depth DEPTH_MAX
{
    if parser.take("limit")! {
        parser.expression()!;
        if parser.take("offset")! or parser.take(",")! {
            parser.expression()!;
        }
    }
};

const Parser.where := fn(parser: *mut Parser) -> Result(void, Error)
limit depth DEPTH_MAX
{
    if parser.take("where")! {
        parser.expression()!;
    }
};

// Statements.

const Parser.at_select := fn(parser: *Parser) -> b8 {
    return parser.at_any(.{ "select", "values", "with" });
};

/// `with name(columns) as (query), ...`, the `with` taken.
const Parser.with_rest := fn(parser: *mut Parser) -> Result(void, Error)
limit depth DEPTH_MAX
{
    _ = parser.take("recursive")!;
    loop limit iterations parser.source.count {
        parser.name("expected a query's name after `with`")!;
        if parser.at("(") {
            parser.names()!;
        }
        parser.expect("as", "expected `as` after a query's name")!;
        if parser.take("not")! {
            parser.expect("materialized", "expected `materialized` after `not`")!;
        } else {
            _ = parser.take("materialized")!;
        }
        parser.expect("(", "expected `(` before a named query")!;
        parser.select()!;
        parser.close()!;
        if not parser.take(",")! {
            break;
        }
    }
};

/// A whole query, `with` and all.
const Parser.select := fn(parser: *mut Parser) -> Result(void, Error)
limit depth DEPTH_MAX
{
    parser.deepen()!;
    if parser.take("with")! {
        parser.with_rest()!;
    }
    loop limit iterations parser.source.count {
        parser.select_core()!;
        if parser.take("union")! {
            _ = parser.take("all")!;
        } else if not parser.take("intersect")! and not parser.take("except")! {
            break;
        }
    }
    parser.order()!;
    parser.limit()!;
    parser.depth -= 1;
};

const Parser.values_rest := fn(parser: *mut Parser) -> Result(void, Error)
limit depth DEPTH_MAX
{
    loop limit iterations parser.source.count {
        parser.expect("(", "expected `(` after `values`")!;
        parser.expressions()!;
        parser.close()!;
        if not parser.take(",")! {
            break;
        }
    }
};

const Parser.select_core := fn(parser: *mut Parser) -> Result(void, Error)
limit depth DEPTH_MAX
{
    if parser.take("values")! {
        parser.values_rest()!;
        return .value(.{});
    }
    parser.expect("select", "expected `select` or `values`")!;
    _ = parser.take("distinct")! or parser.take("all")!;
    parser.columns()!;
    if parser.take("from")! {
        parser.tables()!;
    }
    parser.where()!;
    if parser.take("group")! {
        parser.expect("by", "expected `by` after `group`")!;
        parser.expressions()!;
    }
    if parser.take("having")! {
        parser.expression()!;
    }
    if parser.take("window")! {
        loop limit iterations parser.source.count {
            parser.name("expected a window's name")!;
            parser.expect("as", "expected `as` after a window's name")!;
            parser.expect("(", "expected `(` before a window")!;
            parser.window_rest()!;
            if not parser.take(",")! {
                break;
            }
        }
    }
};

/// What `select` and `returning` give: `*`, `t.*`, or expressions with their names.
const Parser.columns := fn(parser: *mut Parser) -> Result(void, Error)
limit depth DEPTH_MAX
{
    loop limit iterations parser.source.count {
        if not parser.take("*")! {
            let start := parser.token;
            let mut is_whole_table := false;
            if parser.at_name() {
                parser.advance()!;
                is_whole_table = parser.take(".")! and parser.take("*")!;
            }
            if not is_whole_table {
                parser.token = start;
                parser.expression()!;
                parser.alias()!;
            }
        }
        if not parser.take(",")! {
            break;
        }
    }
};

const Parser.tables := fn(parser: *mut Parser) -> Result(void, Error)
limit depth DEPTH_MAX
{
    parser.table()!;
    if parser.at("on") {
        return .error(
            parser.refuse("`on` after a table begins a join's condition; before `on conflict` write `where true`"),
        );
    }
    loop limit iterations parser.source.count {
        if not parser.take(",")! {
            let start := parser.token;
            _ = parser.take("natural")!;
            if parser.at_any(.{ "left", "right", "full" }) {
                parser.advance()!;
                _ = parser.take("outer")!;
            } else {
                _ = parser.take("inner")! or parser.take("cross")!;
            }
            if not parser.take("join")! {
                if parser.token.start != start.start {
                    return .error(parser.refuse("expected `join`"));
                }
                break;
            }
        }
        parser.table()!;
        if parser.at("on") {
            // So `insert ... select ... from t on conflict` is refused here, as SQLite does: it needs a `where true`.
            parser.advance()!;
            parser.expression()!;
        } else if parser.take("using")! {
            parser.names()!;
        }
    }
};

const Parser.table := fn(parser: *mut Parser) -> Result(void, Error)
limit depth DEPTH_MAX
{
    if parser.take("(")! {
        parser.deepen()!;
        if parser.at_select() {
            parser.select()!;
        } else {
            parser.tables()!;
        }
        parser.depth -= 1;
        parser.close()!;
        parser.alias()!;
        return .value(.{});
    }
    parser.qualified_name()!;
    if parser.take("(")! {
        if not parser.at(")") {
            parser.expressions()!;
        }
        parser.close()!;
    }
    parser.alias()!;
    parser.index_choice()!;
};

/// `indexed by name` or `not indexed`.
const Parser.index_choice := fn(parser: *mut Parser) -> Result(void, Error) {
    if parser.take("indexed")! {
        parser.expect("by", "expected `by` after `indexed`")!;
        parser.name("expected an index's name")!;
    } else if parser.take("not")! {
        parser.expect("indexed", "expected `indexed` after `not`")!;
    }
};

/// `or replace` and its kin after `insert` or `update`.
const Parser.conflict_choice := fn(parser: *mut Parser) -> Result(void, Error) {
    if parser.take("or")! {
        if not parser.at_any(.{ "abort", "fail", "ignore", "replace", "rollback" }) {
            return .error(parser.refuse("expected what happens on a conflict"));
        }
        parser.advance()!;
    }
};

const Parser.assignments := fn(parser: *mut Parser) -> Result(void, Error) {
    parser.expect("set", "expected `set`")!;
    loop limit iterations parser.source.count {
        if parser.at("(") {
            parser.names()!;
        } else {
            parser.name("expected a column's name")!;
        }
        parser.expect("=", "expected `=` after a column's name")!;
        parser.expression()!;
        if not parser.take(",")! {
            break;
        }
    }
};

const Parser.returning := fn(parser: *mut Parser) -> Result(void, Error) {
    if parser.take("returning")! {
        parser.columns()!;
    }
};

const Parser.insert := fn(parser: *mut Parser) -> Result(void, Error) {
    if not parser.take("replace")! {
        parser.expect("insert", "expected `insert`")!;
        parser.conflict_choice()!;
    }
    parser.expect("into", "expected `into`")!;
    parser.qualified_name()!;
    parser.alias_written()!;
    if parser.at("(") {
        parser.names()!;
    }
    if parser.take("default")! {
        parser.expect("values", "expected `values` after `default`")!;
    } else {
        parser.select()!;
        while parser.take("on")! limit iterations parser.source.count {
            parser.conflict_rest()!;
        }
    }
    parser.returning()!;
};

/// `conflict (columns) do update set ...`, the `on` taken.
const Parser.conflict_rest := fn(parser: *mut Parser) -> Result(void, Error) {
    parser.expect("conflict", "expected `conflict` after `on`")!;
    if parser.take("(")! {
        parser.expressions()!;
        parser.close()!;
        parser.where()!;
    }
    parser.expect("do", "expected `do` after `on conflict`")!;
    if parser.take("nothing")! {
        return .value(.{});
    }
    parser.expect("update", "expected `nothing` or `update` after `do`")!;
    parser.assignments()!;
    parser.where()!;
};

const Parser.update := fn(parser: *mut Parser) -> Result(void, Error) {
    parser.expect("update", "expected `update`")!;
    parser.conflict_choice()!;
    parser.qualified_name()!;
    parser.alias_written()!;
    parser.index_choice()!;
    parser.assignments()!;
    if parser.take("from")! {
        parser.tables()!;
    }
    parser.where()!;
    parser.returning()!;
};

const Parser.delete := fn(parser: *mut Parser) -> Result(void, Error) {
    parser.expect("delete", "expected `delete`")!;
    parser.expect("from", "expected `from` after `delete`")!;
    parser.qualified_name()!;
    parser.alias_written()!;
    parser.index_choice()!;
    parser.where()!;
    parser.returning()!;
};

/// A statement known by its first word alone: every literal is whole, brackets match, and a `;` only ends it, but in a
/// trigger's body.
const Parser.other := fn(parser: *mut Parser) -> Result(void, Error) {
    if not parser.at_any(OTHERS) {
        return .error(parser.refuse("SQL has no statement that begins like this"));
    }
    let is_create := parser.at("create");
    let mut words: u64 = 0;
    let mut is_trigger := false;
    let mut open: u64 = 0;
    while parser.token.kind != .end limit iterations parser.source.count {
        is_trigger = is_trigger or (is_create and words <= 2 and parser.at("trigger"));
        words += 1;
        if parser.at("(") {
            open += 1;
        } else if parser.at(")") {
            if open == 0 {
                return .error(parser.refuse("this `)` closes nothing"));
            }
            open -= 1;
        } else if parser.at(";") and not is_trigger {
            break;
        }
        parser.advance()!;
    }
    if open > 0 {
        return .error(parser.refuse("expected `)`"));
    }
};

/// Whether `source` is one statement. Queries, `insert`, `replace`, `update` and `delete` are parsed whole. Any other
/// statement is checked for its first word, its literals and its brackets, and the rest is SQLite's to refuse.
pub const check := fn(source: String) -> Result(void, Error) {
    let mut parser := Parser.create(source)!;
    if parser.take("explain")! and parser.take("query")! {
        parser.expect("plan", "expected `plan` after `query`")!;
    }
    // The queries `with` names may serve a write as well.
    let start := parser.token;
    if parser.take("with")! {
        parser.with_rest()!;
    }
    if parser.at_any(.{ "insert", "replace" }) {
        parser.insert()!;
    } else if parser.at("update") {
        parser.update()!;
    } else if parser.at("delete") {
        parser.delete()!;
    } else {
        parser.token = start;
        if parser.at_select() {
            parser.select()!;
        } else {
            parser.other()!;
        }
    }
    _ = parser.take(";")!;
    if parser.token.kind != .end {
        return .error(parser.refuse("expected the end of the statement"));
    }
};

/// The first line comment at or after `offset` in what stands between two tokens.
const line_comment_find := fn(source: Slice(*u8), offset: u64) -> ?u64 {
    let mut at := offset;
    while at < source.count limit iterations source.count {
        let rest := source[at..];
        if text.starts_with(rest, "--".bytes()) {
            return .some(at);
        }
        at += if text.starts_with(rest, "/*".bytes()) { text.find(rest[2..], "*/".bytes()).or(
            rest.count,
        ) + 4 } else { 1 };
    }
    return .none;
};

/// Whether `source` is one expression, as the condition of a `where`. It is put between brackets, and a line comment
/// would take the closing one along.
pub const expression_check := fn(source: String) -> Result(void, Error) {
    let mut at: u64 = 0;
    loop limit iterations source.count + 1 {
        let token := token_next(source, at)!;
        if let .some(offset) := line_comment_find(source.bytes()[0 .. token.start], at) {
            return .error(malformed(offset, "a condition has no line comment; write `/* ... */`"));
        }
        if token.kind == .end {
            break;
        }
        at = token.end;
    }
    let mut parser := Parser.create(source)!;
    parser.expression()!;
    if parser.token.kind != .end {
        return .error(parser.refuse("expected the end of the condition"));
    }
};
