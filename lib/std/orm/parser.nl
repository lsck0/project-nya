//! Reads a statement of SQLite's dialect that selects, inserts, updates or deletes rows into a tree. It knows no table;
//! `std/orm/checker` holds the tree against the models. Both run only while compiling, R-070, so the tree lives in
//! `meta.arena()` and nothing here is in the executable.
scope parser;

const .{ list, meta, slice, text } := scope "std";

const .{ syntax } := scope "std/sql";

/// How deep expressions and selects nest.
pub const DEPTH_MAX := 64;

/// What is wrong with a statement, at its byte in the literal.
pub const Fault := struct {
    offset: u64;
    message: String;
};

pub const Failure := union {
    fault: Fault;
};

// The tree. Every node keeps the bytes it was read from, `start .. end`.

pub const Name := struct {
    /// The table or alias before the dot, empty without one.
    qualifier: String = "";
    text: String;
    start: u64;
    end: u64;
};

pub const Expression := struct {
    form: Form;
    start: u64;
    end: u64;
};

pub const Form := union {
    null;
    boolean: b8;
    /// The digits as written.
    integer: String;
    real: String;
    /// The text between the quotes, a doubled quote still doubled.
    text: String;
    blob;
    column: Name;
    /// The hole's index.
    hole: u64;
    unary: struct { operator: Unary; operand: *Expression; };
    binary: struct { operator: Binary; left: *Expression; right: *Expression; };
    /// `is null` and `is not null`.
    null_test: struct { operand: *Expression; negated: b8; };
    between: struct { operand: *Expression; low: *Expression; high: *Expression; };
    /// `x in (1, 2)`.
    listed: struct { operand: *Expression; values: Slice(**Expression); };
    /// `x in (select ...)`.
    selected: struct { operand: *Expression; query: *Select; };
    call: Call;
    cast: struct { operand: *Expression; class_name: String; };
    choice: Choice;
    exists: *Select;
    subquery: *Select;
};

pub const Unary := enum {
    negate;
    plus;
    complement;
    logical_not;
};

pub const Binary := enum {
    logical_or;
    logical_and;
    equal;
    not_equal;
    /// `is`, where null equals null.
    same;
    not_same;
    less;
    less_equal;
    greater;
    greater_equal;
    like;
    glob;
    bit_and;
    bit_or;
    shift_left;
    shift_right;
    add;
    subtract;
    multiply;
    divide;
    remainder;
    join_text;
};

pub const Call := struct {
    name: String;
    arguments: Slice(**Expression);
    /// `count(*)`.
    is_star: b8;
    is_distinct: b8;
    filter: ?*Expression;
};

pub const Choice := struct {
    subject: ?*Expression;
    arms: Slice(*Arm);
    otherwise: ?*Expression;
};

pub const Arm := struct {
    condition: *Expression;
    value: *Expression;
};

pub const Item := struct {
    what: union {
        /// `*`.
        everything;
        /// `t.*`, of the alias.
        all_of: String;
        value: *Expression;
    };
    alias: String;
    start: u64;
    end: u64;
};

pub const Join := enum {
    inner;
    left;
    right;
    full;
};

pub const Source := struct {
    what: union {
        table: String;
        query: *Select;
    };
    /// The table's own name where no alias is written.
    alias: String;
    join: Join;
    condition: ?*Expression;
    using_columns: Slice(*Name);
    start: u64;
};

/// What joins a select to the one before it.
pub const Compound := enum {
    first;
    union_distinct;
    union_all;
    intersect;
    except;
};

pub const Core := struct {
    compound: Compound;
    is_distinct: b8;
    /// Where `select`, `select distinct` or `select all` ends.
    head_end: u64;
    items: Slice(*Item);
    sources: Slice(*Source);
    condition: ?*Expression;
    groups: Slice(**Expression);
    having: ?*Expression;
    start: u64;
};

pub const Sorting := struct {
    value: *Expression;
};

pub const CommonTable := struct {
    name: Name;
    columns: Slice(*Name);
    query: *Select;
};

pub const Select := struct {
    common_tables: Slice(*CommonTable);
    is_recursive: b8;
    /// More than one where `union`, `intersect` or `except` joins them.
    cores: Slice(*Core);
    orders: Slice(*Sorting);
    row_limit: ?*Expression;
    row_offset: ?*Expression;
    start: u64;
};

pub const Assignment := struct {
    column: Name;
    value: *Expression;
};

pub const Conflict := struct {
    /// The unique columns the clause watches, none for any.
    columns: Slice(*Name);
    /// None for `do nothing`.
    assignments: Slice(*Assignment);
    condition: ?*Expression;
};

/// The values of one row, `start` at their bracket.
pub const Row := struct {
    values: Slice(**Expression);
    start: u64;
};

pub const Insert := struct {
    table: Name;
    alias: String;
    columns: Slice(*Name);
    rows: Slice(*Row);
    query: ?*Select;
    conflict: ?Conflict;
    returned: Slice(*Item);
};

pub const Update := struct {
    table: Name;
    alias: String;
    assignments: Slice(*Assignment);
    sources: Slice(*Source);
    condition: ?*Expression;
    returned: Slice(*Item);
};

pub const Delete := struct {
    table: Name;
    alias: String;
    condition: ?*Expression;
    returned: Slice(*Item);
};

pub const Statement := union {
    select: *Select;
    insert: Insert;
    update: Update;
    delete: Delete;
};

/// The one statement `source` holds, a `?` for each hole. `std/sql` has read it before and refused what is no SQL.
pub const parse := fn(source: String) -> Result(Statement, Failure) {
    let mut parser: Parser = .{ source, tokens = tokens_read(source)! };
    let statement := parser.statement()!;
    _ = parser.take_symbol(";");
    let rest := parser.token();
    if rest.kind != .end {
        return .error(fault(rest.start, "a literal holds one statement, and this stands after it"));
    }
    return statement;
};

pub const fault := fn(offset: u64, message: String) -> Failure {
    return .fault(.{ offset, message });
};

/// Copies a compile time value to where the tree can point at it.
const keep := fn(value: $T) -> *T {
    let .value(kept) := meta.arena().copy(slice.of_one(&value)) else {
        unreachable("the memory of compile time code ended");
    };
    return &kept[0];
};

pub const push := fn(values: *mut list.DynamicArray($T), value: T) {
    let .value(_) := values.push(value) else {
        unreachable("the memory of compile time code ended");
    };
};

// Tokens.

const TokenKind := enum {
    word;
    /// `"name"`, `` `name` `` or `[name]`, never a keyword.
    quoted;
    text;
    integer;
    real;
    blob;
    hole;
    symbol;
    end;
};

const Token := struct {
    kind: TokenKind;
    /// Without the quotes of a name or a text.
    text: String;
    /// Of a hole.
    index: u64 = 0;
    start: u64;
    end: u64;
};

const tokens_read := fn(source: String) -> Result(Slice(*Token), Failure) {
    let mut tokens := list.DynamicArray(Token).create(meta.arena());
    let mut holes_seen: u64 = 0;
    let mut at: u64 = 0;
    loop limit none {
        let found := switch syntax.token_next(source, at) {
            case .value(token): { token };
            case .error(.malformed(wrong)): {
                return .error(fault(wrong.offset, wrong.message));
            };
        };
        let start := found.start;
        let mut token: Token = .{ kind = .symbol, text = source[start .. found.end], start, end = found.end };
        switch found.kind {
            case .end: {
                token.kind = .end;
                push(&mut tokens, token);
                return .value(tokens.items);
            };
            case .word: {
                token.kind = .word;
            };
            case .symbol: {};
            case .blob: {
                token.kind = .blob;
            };
            case .number: {
                token.kind = if is_real(token.text) { .real } else { .integer };
            };
            case .string: {
                token.kind = .text;
                token.text = source[start + 1 .. found.end - 1];
            };
            case .quoted_name: {
                if source.bytes()[start] != '"' {
                    return .error(fault(start, "a quoted name stands in `\"`, as standard SQL has it"));
                }
                token.kind = .quoted;
                token.text = source[start + 1 .. found.end - 1];
            };
            case .parameter: {
                token.kind = .hole;
                token.index = holes_seen;
                holes_seen += 1;
            };
        }
        push(&mut tokens, token);
        at = token.end;
    }
};

const is_real := fn(number: String) -> b8 {
    let lower := number.bytes();
    let is_hexadecimal := lower.count > 1 and (lower[1] == 'x' or lower[1] == 'X');
    if is_hexadecimal {
        return false;
    }
    for byte in lower {
        if *byte == '.' or *byte == 'e' or *byte == 'E' {
            return true;
        }
    }
    return false;
};

// The parser.

const Parser := struct {
    source: String;
    /// The last one is `end`.
    tokens: Slice(*Token);
    at: u64 = 0;
};

/// Names to SQLite in some places and keywords in others, or the clock's time, `current_date`. Here they are keywords, so
/// a name spelled like one stands in quotes, beside those `syntax.RESERVED` lists.
const KEYWORDS: Slice(*String) = .{
    "asc",
    "by",
    "conflict",
    "cross",
    "current_date",
    "current_time",
    "current_timestamp",
    "desc",
    "do",
    "end",
    "false",
    "filter",
    "full",
    "glob",
    "indexed",
    "inner",
    "left",
    "like",
    "match",
    "natural",
    "nulls",
    "offset",
    "outer",
    "over",
    "recursive",
    "regexp",
    "right",
    "true",
    "window",
};

const Parser.token := fn(parser: *Parser) -> *Token {
    return &parser.tokens[parser.at];
};

const Parser.previous_end := fn(parser: *Parser) -> u64 {
    return if parser.at == 0 { 0 } else { parser.tokens[parser.at - 1].end };
};

const Parser.advance := fn(parser: *mut Parser) {
    if parser.at + 1 < parser.tokens.count {
        parser.at += 1;
    }
};

/// Whether the word `ahead` tokens on is `word`.
const Parser.is_at := fn(parser: *Parser, word: String, ahead: u64 = 0) -> b8 {
    if parser.at + ahead >= parser.tokens.count {
        return false;
    }
    let token := &parser.tokens[parser.at + ahead];
    return token.kind == .word and text.equal_ignore_ascii_case(token.text, word);
};

const Parser.take_word := fn(parser: *mut Parser, word: String) -> b8 {
    let is_there := parser.is_at(word);
    if is_there {
        parser.advance();
    }
    return is_there;
};

const Parser.is_at_symbol := fn(parser: *Parser, symbol: String, ahead: u64 = 0) -> b8 {
    if parser.at + ahead >= parser.tokens.count {
        return false;
    }
    let token := &parser.tokens[parser.at + ahead];
    return token.kind == .symbol and token.text == symbol;
};

const Parser.take_symbol := fn(parser: *mut Parser, symbol: String) -> b8 {
    let is_there := parser.is_at_symbol(symbol);
    if is_there {
        parser.advance();
    }
    return is_there;
};

const Parser.expected := fn(parser: *Parser, what: String) -> Failure {
    let token := parser.token();
    let found := if token.kind == .end { "the statement ends" } else { f"`{parser.source[token.start .. token.end]}`" };
    return fault(token.start, f"expected {what}, found {found}");
};

const Parser.expect_word := fn(parser: *mut Parser, word: String) -> Result(void, Failure) {
    if not parser.take_word(word) {
        return .error(parser.expected(f"`{word}`"));
    }
};

const Parser.expect_symbol := fn(parser: *mut Parser, symbol: String) -> Result(void, Failure) {
    if not parser.take_symbol(symbol) {
        return .error(parser.expected(f"`{symbol}`"));
    }
};

const is_reserved := fn(word: String) -> b8 {
    for list_of_words in (syntax.RESERVED, KEYWORDS) {
        for reserved in list_of_words {
            if reserved.count == word.count and text.equal_ignore_ascii_case(word, *reserved) {
                return true;
            }
        }
    }
    return false;
};

const Parser.is_at_name := fn(parser: *Parser) -> b8 {
    let token := parser.token();
    return token.kind == .quoted or (token.kind == .word and not is_reserved(token.text));
};

const Parser.name := fn(parser: *mut Parser, what: String) -> Result(Name, Failure) {
    if not parser.is_at_name() {
        return .error(parser.expected(what));
    }
    let token := parser.token();
    parser.advance();
    return .value(.{ text = token.text, start = token.start, end = token.end });
};

const Parser.alias := fn(parser: *mut Parser, fallback: String) -> Result(String, Failure) {
    if parser.take_word("as") {
        return parser.name("a name after `as`")!.text;
    }
    if parser.is_at_name() {
        return parser.name("a name")!.text;
    }
    return fallback;
};

/// The other name of a table that is written, which SQLite takes only after `as`.
const Parser.alias_written := fn(parser: *mut Parser, fallback: String) -> Result(String, Failure) {
    return if parser.is_at("as") { parser.alias(fallback) } else { .value(fallback) };
};

const Parser.names := fn(parser: *mut Parser) -> Result(Slice(*Name), Failure) {
    let mut names := list.DynamicArray(Name).create(meta.arena());
    parser.expect_symbol("(")!;
    loop limit none {
        push(&mut names, parser.name("a column")!);
        if not parser.take_symbol(",") {
            break;
        }
    }
    parser.expect_symbol(")")!;
    return .value(names.items);
};

const Parser.statement := fn(parser: *mut Parser) -> Result(Statement, Failure) {
    if parser.is_at("select") or parser.is_at("with") {
        return .value(.select(parser.select()!));
    }
    if parser.is_at("insert") {
        return .value(.insert(parser.insert()!));
    }
    if parser.is_at("update") {
        return .value(.update(parser.update()!));
    }
    if parser.is_at("delete") {
        return .value(.delete(parser.delete()!));
    }
    if parser.is_at("replace") {
        return .error(
            fault(
                parser.token().start,
                "`replace` deletes the row it meets; write `insert ... on conflict (...) do update`",
            ),
        );
    }
    let offset := parser.token().start;
    for word in ("create", "alter", "drop", "pragma", "attach", "detach", "vacuum", "reindex", "begin", "commit") {
        if parser.is_at(word) {
            return .error(fault(offset, f"a checked query reads and writes rows, and `{word}` does neither"));
        }
    }
    return .error(parser.expected("`select`, `insert`, `update` or `delete`"));
};

const Parser.select := fn(parser: *mut Parser) -> Result(*Select, Failure)
limit depth DEPTH_MAX
{
    let start := parser.token().start;
    let mut common_tables := list.DynamicArray(CommonTable).create(meta.arena());
    let mut is_recursive: b8 = false;
    if parser.take_word("with") {
        is_recursive = parser.take_word("recursive");
        loop limit none {
            let name := parser.name("a name for the table")!;
            let columns: Slice(*Name) = if parser.is_at_symbol("(") { parser.names()! } else { .{} };
            parser.expect_word("as")!;
            parser.expect_symbol("(")!;
            let query := parser.select()!;
            parser.expect_symbol(")")!;
            push(&mut common_tables, .{ name, columns, query });
            if not parser.take_symbol(",") {
                break;
            }
        }
    }

    let mut cores := list.DynamicArray(Core).create(meta.arena());
    let mut compound: Compound = .first;
    loop limit none {
        push(&mut cores, parser.core(compound)!);
        if parser.take_word("union") {
            compound = if parser.take_word("all") { .union_all } else { .union_distinct };
        } else if parser.take_word("intersect") {
            compound = .intersect;
        } else if parser.take_word("except") {
            compound = .except;
        } else {
            break;
        }
    }

    let mut orders := list.DynamicArray(Sorting).create(meta.arena());
    if parser.take_word("order") {
        parser.expect_word("by")!;
        loop limit none {
            push(&mut orders, .{ value = parser.expression()! });
            if not parser.take_word("asc") {
                _ = parser.take_word("desc");
            }
            if parser.take_word("nulls") {
                let is_first := parser.is_at("first");
                if not is_first and not parser.is_at("last") {
                    return .error(parser.expected("`first` or `last`"));
                }
                parser.advance();
            }
            if not parser.take_symbol(",") {
                break;
            }
        }
    }

    let mut row_limit: ?*Expression = .none;
    let mut row_offset: ?*Expression = .none;
    if parser.take_word("limit") {
        row_limit = parser.expression()!;
        if parser.take_word("offset") {
            row_offset = parser.expression()!;
        }
    }
    return .value(
        keep(
            Select.{
                common_tables = common_tables.items,
                is_recursive,
                cores = cores.items,
                orders = orders.items,
                row_limit,
                row_offset,
                start,
            },
        ),
    );
};

const Parser.core := fn(parser: *mut Parser, compound: Compound) -> Result(Core, Failure)
limit depth DEPTH_MAX
{
    let start := parser.token().start;
    parser.expect_word("select")!;
    let is_distinct := parser.take_word("distinct");
    if not is_distinct {
        _ = parser.take_word("all");
    }
    let head_end := parser.previous_end();
    let items := parser.items()!;
    let sources: Slice(*Source) = if parser.take_word("from") { parser.sources()! } else { .{} };
    let condition := parser.clause("where")!;

    let mut groups := list.DynamicArray(*Expression).create(meta.arena());
    let mut having: ?*Expression = .none;
    if parser.take_word("group") {
        parser.expect_word("by")!;
        loop limit none {
            push(&mut groups, parser.expression()!);
            if not parser.take_symbol(",") {
                break;
            }
        }
        having = parser.clause("having")!;
    }
    return .value(
        .{ compound, is_distinct, head_end, items, sources, condition, groups = groups.items, having, start },
    );
};

const Parser.clause := fn(parser: *mut Parser, word: String) -> Result(?*Expression, Failure) {
    if not parser.take_word(word) {
        return .value(.none);
    }
    return .value(.some(parser.expression()!));
};

const Parser.items := fn(parser: *mut Parser) -> Result(Slice(*Item), Failure)
limit depth DEPTH_MAX
{
    let mut items := list.DynamicArray(Item).create(meta.arena());
    loop limit none {
        let start := parser.token().start;
        if parser.take_symbol("*") {
            push(&mut items, .{ what = .everything, alias = "", start, end = parser.previous_end() });
        } else {
            if parser.is_at_name() and parser.is_at_symbol(".", 1) and parser.is_at_symbol("*", 2) {
                let qualifier := parser.name("a table")!.text;
                parser.advance();
                parser.advance();
                push(&mut items, .{ what = .all_of(qualifier), alias = "", start, end = parser.previous_end() });
            } else {
                let value := parser.expression()!;
                let alias := parser.alias("")!;
                push(&mut items, .{ what = .value(value), alias, start, end = parser.previous_end() });
            }
        }
        if not parser.take_symbol(",") {
            break;
        }
    }
    return .value(items.items);
};

const Parser.sources := fn(parser: *mut Parser) -> Result(Slice(*Source), Failure)
limit depth DEPTH_MAX
{
    let mut sources := list.DynamicArray(Source).create(meta.arena());
    push(&mut sources, parser.source_read(.inner)!);
    loop limit none {
        if parser.take_symbol(",") {
            push(&mut sources, parser.source_read(.inner)!);
            continue;
        }
        if parser.is_at("natural") {
            return .error(
                fault(
                    parser.token().start,
                    "a natural join changes its meaning with every column added; name them, `using (id)`",
                ),
            );
        }
        let mut join: Join = .inner;
        let mut is_named: b8 = true;
        if parser.take_word("left") {
            join = .left;
        } else {
            if parser.take_word("right") {
                join = .right;
            } else {
                if parser.take_word("full") {
                    join = .full;
                } else {
                    is_named = parser.take_word("inner") or parser.take_word("cross");
                }
            }
        }
        if join != .inner {
            _ = parser.take_word("outer");
        }
        if not parser.is_at("join") {
            if is_named {
                return .error(parser.expected("`join`"));
            }
            break;
        }
        parser.advance();

        let mut source := parser.source_read(join)!;
        if parser.take_word("on") {
            source.condition = parser.expression()!;
        } else {
            if parser.take_word("using") {
                source.using_columns = parser.names()!;
            } else {
                if join != .inner {
                    return .error(parser.expected("`on` or `using`"));
                }
            }
        }
        push(&mut sources, source);
    }
    return .value(sources.items);
};

const Parser.source_read := fn(parser: *mut Parser, join: Join) -> Result(Source, Failure)
limit depth DEPTH_MAX
{
    let start := parser.token().start;
    if parser.take_symbol("(") {
        let query := parser.select()!;
        parser.expect_symbol(")")!;
        let alias := parser.alias("")!;
        if alias.count == 0 {
            return .error(parser.expected("a name for the query before it, `(select ...) as recent`"));
        }
        return .value(.{ what = .query(query), alias, join, condition = .none, using_columns = .{}, start });
    }
    let table := parser.name("a table")!.text;
    let alias := parser.alias(table)!;
    return .value(.{ what = .table(table), alias, join, condition = .none, using_columns = .{}, start });
};

const Parser.insert := fn(parser: *mut Parser) -> Result(Insert, Failure) {
    parser.advance();
    if parser.take_word("or") {
        return .error(
            fault(parser.previous_end(), "`insert or ...` hides which rule failed; write `on conflict (...) do ...`"),
        );
    }
    parser.expect_word("into")!;
    let table := parser.name("a table")!;
    let alias := parser.alias_written(table.text)!;
    if not parser.is_at_symbol("(") {
        return .error(parser.expected("the columns to fill, `(title, owner)`"));
    }
    let columns := parser.names()!;

    let mut rows := list.DynamicArray(Row).create(meta.arena());
    let mut query: ?*Select = .none;
    if parser.take_word("values") {
        loop limit none {
            let start := parser.token().start;
            parser.expect_symbol("(")!;
            push(&mut rows, .{ values = parser.expressions()!, start });
            parser.expect_symbol(")")!;
            if not parser.take_symbol(",") {
                break;
            }
        }
    } else {
        query = parser.select()!;
    }

    let mut conflict: ?Conflict = .none;
    if parser.take_word("on") {
        parser.expect_word("conflict")!;
        let watched: Slice(*Name) = if parser.is_at_symbol("(") { parser.names()! } else { .{} };
        parser.expect_word("do")!;
        if parser.is_at("nothing") {
            parser.advance();
            conflict = Conflict.{ columns = watched, assignments = .{}, condition = .none };
        } else {
            parser.expect_word("update")!;
            let assignments := parser.assignments()!;
            conflict = Conflict.{ columns = watched, assignments, condition = parser.clause("where")! };
        }
    }
    let returned := parser.returned()!;
    return .value(.{ table, alias, columns, rows = rows.items, query, conflict, returned });
};

const Parser.update := fn(parser: *mut Parser) -> Result(Update, Failure) {
    parser.advance();
    let table := parser.name("a table")!;
    let alias := parser.alias_written(table.text)!;
    let assignments := parser.assignments()!;
    let sources: Slice(*Source) = if parser.take_word("from") { parser.sources()! } else { .{} };
    let condition := parser.clause("where")!;
    if condition is .none {
        return .error(fault(table.start, "this changes every row; say so with `where true`, or name the rows"));
    }
    return .value(.{ table, alias, assignments, sources, condition, returned = parser.returned()! });
};

const Parser.delete := fn(parser: *mut Parser) -> Result(Delete, Failure) {
    parser.advance();
    parser.expect_word("from")!;
    let table := parser.name("a table")!;
    let alias := parser.alias_written(table.text)!;
    let condition := parser.clause("where")!;
    if condition is .none {
        return .error(fault(table.start, "this deletes every row; say so with `where true`, or name the rows"));
    }
    return .value(.{ table, alias, condition, returned = parser.returned()! });
};

const Parser.returned := fn(parser: *mut Parser) -> Result(Slice(*Item), Failure) {
    if not parser.take_word("returning") {
        return .value(.{});
    }
    return parser.items();
};

const Parser.assignments := fn(parser: *mut Parser) -> Result(Slice(*Assignment), Failure) {
    let mut assignments := list.DynamicArray(Assignment).create(meta.arena());
    parser.expect_word("set")!;
    loop limit none {
        let column := parser.name("a column")!;
        parser.expect_symbol("=")!;
        push(&mut assignments, .{ column, value = parser.expression()! });
        if not parser.take_symbol(",") {
            break;
        }
    }
    return .value(assignments.items);
};

const Parser.expressions := fn(parser: *mut Parser) -> Result(Slice(**Expression), Failure)
limit depth DEPTH_MAX
{
    let mut values := list.DynamicArray(*Expression).create(meta.arena());
    loop limit none {
        push(&mut values, parser.expression()!);
        if not parser.take_symbol(",") {
            break;
        }
    }
    return .value(values.items);
};

// Expressions, by precedence climbing over SQLite's own levels, the loosest 1.

const LEVEL_NOT := 3;
const LEVEL_EQUALITY := 4;
const LEVEL_COMPARISON := 5;
const LEVEL_UNARY := 11;

const Parser.expression := fn(parser: *mut Parser) -> Result(*Expression, Failure)
limit depth DEPTH_MAX
{
    return parser.climb(1);
};

const Parser.node := fn(parser: *Parser, form: Form, start: u64) -> *Expression {
    return keep(Expression.{ form, start, end = parser.previous_end() });
};

const Parser.climb := fn(parser: *mut Parser, level_min: u8) -> Result(*Expression, Failure)
limit depth DEPTH_MAX * 4
{
    let start := parser.token().start;
    let mut left := parser.prefix(level_min)!;
    loop limit none {
        if level_min <= LEVEL_EQUALITY {
            if let .some(tested) := parser.predicate(left, start)! {
                left = tested;
                continue;
            }
        }
        let .some((operator, level)) := parser.binary_at() else {
            return left;
        };
        if level < level_min {
            return left;
        }
        parser.advance();
        // `is not` and `is not distinct from` are no operators of this grammar beyond the first two words.
        let is_negated := operator == .same and parser.take_word("not");
        let right := parser.climb(level + 1)!;
        left = parser.node(.binary(.{ operator = if is_negated { .not_same } else { operator }, left, right }), start);
    }
};

/// The tests that are no plain operator: `is null`, `between`, `in` and `not like`.
const Parser.predicate := fn(parser: *mut Parser, operand: *Expression, start: u64) -> Result(?*Expression, Failure)
limit depth DEPTH_MAX
{
    if parser.is_at("is") {
        let negated := parser.is_at("not", 1);
        let null_at: u64 = if negated { 2 } else { 1 };
        if not parser.is_at("null", null_at) {
            return .value(.none);
        }
        parser.at += null_at + 1;
        return .value(.some(parser.node(.null_test(.{ operand, negated }), start)));
    }

    let negated := parser.is_at("not");
    let ahead: u64 = if negated { 1 } else { 0 };
    let is_known := parser.is_at("between", ahead) or parser.is_at("in", ahead);
    let is_pattern := negated and (parser.is_at("like", 1) or parser.is_at("glob", 1));
    if not is_known and not is_pattern {
        return .value(.none);
    }
    parser.at += ahead;

    let mut form: Form = .null;
    if parser.take_word("between") {
        let low := parser.climb(LEVEL_COMPARISON)!;
        parser.expect_word("and")!;
        form = .between(.{ operand, low, high = parser.climb(LEVEL_COMPARISON)! });
    } else {
        if parser.take_word("in") {
            parser.expect_symbol("(")!;
            if parser.is_at("select") or parser.is_at("with") {
                form = .selected(.{ operand, query = parser.select()! });
            } else {
                if parser.is_at_symbol(")") {
                    return .error(parser.expected("a value"));
                }
                form = .listed(.{ operand, values = parser.expressions()! });
            }
            parser.expect_symbol(")")!;
        } else {
            let operator: Binary = if parser.take_word("like") { .like } else { .glob };
            if operator == .glob {
                parser.advance();
            }
            form = .binary(.{ operator, left = operand, right = parser.climb(LEVEL_COMPARISON)! });
        }
    }
    let tested := parser.node(form, start);
    if not negated {
        return .value(.some(tested));
    }
    return .value(.some(parser.node(.unary(.{ operator = .logical_not, operand = tested }), start)));
};

const Parser.binary_at := fn(parser: *Parser) -> ?(Binary, u8) {
    let token := parser.token();
    if token.kind == .word {
        for (word, operator, level) in WORD_OPERATORS {
            if text.equal_ignore_ascii_case(token.text, *word) {
                return .some((*operator, *level));
            }
        }
        return .none;
    }
    if token.kind != .symbol {
        return .none;
    }
    return switch token.text {
        case "=", "==": { .some((.equal, LEVEL_EQUALITY)) };
        case "!=", "<>": { .some((.not_equal, LEVEL_EQUALITY)) };
        case "<": { .some((.less, LEVEL_COMPARISON)) };
        case "<=": { .some((.less_equal, LEVEL_COMPARISON)) };
        case ">": { .some((.greater, LEVEL_COMPARISON)) };
        case ">=": { .some((.greater_equal, LEVEL_COMPARISON)) };
        case "&": { .some((.bit_and, 7)) };
        case "|": { .some((.bit_or, 7)) };
        case "<<": { .some((.shift_left, 7)) };
        case ">>": { .some((.shift_right, 7)) };
        case "+": { .some((.add, 8)) };
        case "-": { .some((.subtract, 8)) };
        case "*": { .some((.multiply, 9)) };
        case "/": { .some((.divide, 9)) };
        case "%": { .some((.remainder, 9)) };
        case "||": { .some((.join_text, 10)) };
        case _: { .none };
    };
};

const WORD_OPERATORS: Slice(*(String, Binary, u8)) = .{
    ("or", .logical_or, 1),
    ("and", .logical_and, 2),
    ("is", .same, LEVEL_EQUALITY),
    ("like", .like, LEVEL_EQUALITY),
    ("glob", .glob, LEVEL_EQUALITY),
};

const Parser.prefix := fn(parser: *mut Parser, level_min: u8) -> Result(*Expression, Failure)
limit depth DEPTH_MAX * 4
{
    let start := parser.token().start;
    if parser.is_at("not") and not parser.is_at("exists", 1) {
        if level_min > LEVEL_NOT {
            return .error(fault(start, "`not` binds looser than what stands before it; write brackets around it"));
        }
        parser.advance();
        let operand := parser.climb(LEVEL_NOT)!;
        return .value(parser.node(.unary(.{ operator = .logical_not, operand }), start));
    }
    let operator: ?Unary = switch parser.token().kind {
        case .symbol: {
            switch parser.token().text {
                case "-": { .some(.negate) };
                case "+": { .some(.plus) };
                case "~": { .some(.complement) };
                case _: { .none };
            }
        };
        case _: { .none };
    };
    if let .some(sign) := operator {
        parser.advance();
        let operand := parser.climb(LEVEL_UNARY)!;
        return .value(parser.node(.unary(.{ operator = sign, operand }), start));
    }
    return parser.primary();
};

const Parser.primary := fn(parser: *mut Parser) -> Result(*Expression, Failure)
limit depth DEPTH_MAX
{
    let token := parser.token();
    let start := token.start;
    let written: ?Form = switch token.kind {
        case .integer: { .some(.integer(token.text)) };
        case .real: { .some(.real(token.text)) };
        case .blob: { .some(.blob) };
        case .text: { .some(.text(token.text)) };
        case .hole: { .some(.hole(token.index)) };
        case _: { .none };
    };
    if let .some(form) := written {
        parser.advance();
        return .value(parser.node(form, start));
    }

    if parser.take_symbol("(") {
        if parser.is_at("select") or parser.is_at("with") {
            let query := parser.select()!;
            parser.expect_symbol(")")!;
            return .value(parser.node(.subquery(query), start));
        }
        let inner := parser.expression()!;
        parser.expect_symbol(")")!;
        return .value(parser.node(inner.form, start));
    }
    if parser.take_word("null") {
        return .value(parser.node(.null, start));
    }
    if parser.is_at("true") or parser.is_at("false") {
        let is_true := parser.is_at("true");
        parser.advance();
        return .value(parser.node(.boolean(is_true), start));
    }
    if parser.is_at("exists") or (parser.is_at("not") and parser.is_at("exists", 1)) {
        let is_negated := parser.take_word("not");
        parser.advance();
        parser.expect_symbol("(")!;
        let query := parser.select()!;
        parser.expect_symbol(")")!;
        let tested := parser.node(.exists(query), start);
        if not is_negated {
            return .value(tested);
        }
        return .value(parser.node(.unary(.{ operator = .logical_not, operand = tested }), start));
    }
    if parser.take_word("cast") {
        parser.expect_symbol("(")!;
        let operand := parser.expression()!;
        parser.expect_word("as")!;
        let class_name := parser.name("`integer`, `real`, `text` or `blob`")!.text;
        parser.expect_symbol(")")!;
        return .value(parser.node(.cast(.{ operand, class_name }), start));
    }
    if parser.take_word("case") {
        return parser.choice(start);
    }
    if parser.is_at_name() and parser.is_at_symbol("(", 1) {
        return parser.call(start);
    }

    let mut name := parser.name("a value")!;
    if parser.take_symbol(".") {
        let column := parser.name("a column")!;
        name = .{ qualifier = name.text, text = column.text, start, end = column.end };
    }
    return .value(parser.node(.column(name), start));
};

const Parser.choice := fn(parser: *mut Parser, start: u64) -> Result(*Expression, Failure)
limit depth DEPTH_MAX
{
    let mut subject: ?*Expression = .none;
    if not parser.is_at("when") {
        subject = parser.expression()!;
    }
    let mut arms := list.DynamicArray(Arm).create(meta.arena());
    while parser.take_word("when") limit none {
        let condition := parser.expression()!;
        parser.expect_word("then")!;
        push(&mut arms, .{ condition, value = parser.expression()! });
    }
    if arms.items.count == 0 {
        return .error(parser.expected("`when`"));
    }
    let otherwise := parser.clause("else")!;
    parser.expect_word("end")!;
    return .value(parser.node(.choice(.{ subject, arms = arms.items, otherwise }), start));
};

const Parser.call := fn(parser: *mut Parser, start: u64) -> Result(*Expression, Failure)
limit depth DEPTH_MAX
{
    let name := parser.name("a function")!.text;
    parser.expect_symbol("(")!;
    let is_distinct := parser.take_word("distinct");
    let is_star := parser.take_symbol("*");
    let mut arguments: Slice(**Expression) = .{};
    if not is_star and not parser.is_at_symbol(")") {
        arguments = parser.expressions()!;
    }
    parser.expect_symbol(")")!;

    let mut filter: ?*Expression = .none;
    if parser.take_word("filter") {
        parser.expect_symbol("(")!;
        parser.expect_word("where")!;
        filter = parser.expression()!;
        parser.expect_symbol(")")!;
    }
    if parser.is_at("over") {
        return .error(
            fault(
                parser.token().start,
                "the checker does not read window functions; use `std/sql`'s own literal for this one",
            ),
        );
    }
    return .value(parser.node(.call(.{ name, arguments, is_star, is_distinct, filter }), start));
};
