//! SQL as a type, R-172. A `sql.Query` is one statement and the values bound beside it, and only this module makes one:
//! from the literal `sql"..."`, whose holes are bound and never spliced, or from a `Builder`, which takes text known
//! while compiling, checked names and values. So nothing a user sent becomes SQL. It imports no database.
//!
//! The scope and its literal share a name, so a file that writes literals imports the scope under another:
//!
//! ```nya
//! const queries := scope "std/sql";
//! const sql := queries.sql;
//!
//! let query := sql"select name from users where team = {team} order by name";
//! ```
scope sql;

const arena := scope "std/arena";
const convert := scope "std/convert";
const error := scope "std/error";
const hashes := scope "std/hash";
const io := scope "std/io";
const list := scope "std/list";
const math := scope "std/math";
const meta := scope "std/meta";
const storage := scope "std/memory";
const text := scope "std/text";
const .{ secret } := scope "std/text";
pub const syntax := scope "std/sql/syntax";
const time := scope "std/time";

/// How many values one statement binds, SQLite's own bound.
pub const PARAMETERS_MAX: u64 = 32766;

/// The longest name, as in PostgreSQL.
pub const NAME_BYTES_MAX: u64 = 63;

// Values.

/// What SQLite stores. Text and blobs are views.
pub const Value := union {
    null;
    integer: s64;
    real: f64;
    text: String;
    blob: Slice(*u8);
    /// An unsigned number past `s64.maximum`, which SQLite cannot hold. A query that binds one is refused, not cut.
    too_large: u64;
};

pub const Value.is_null := fn(value: Value) -> b8 {
    return value is .null;
};

/// Why SQLite cannot hold the value, to be read after its place in the statement, `.none` where it can. `std/db` refuses
/// a query that binds such a value, since SQLite would store a NaN as null and say nothing.
pub const Value.refusal := fn(value: Value) -> ?String {
    return switch value {
        case .too_large(_): { .some("is larger than SQLite's 64-bit signed integer") };
        case .real(number): if math.is_nan(number) { .some("is a NaN, which SQLite stores as null") } else { .none };
        case .null, .integer(_), .text(_), .blob(_): { .none };
    };
};

/// The value as SQL writes it, a long text or blob cut.
pub const Value.format := fn(value: *Value, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    const SHOWN_BYTES_MAX: u64 = 64;
    switch *value {
        case .null: { out.write("null")!; };
        case .integer(number): { out.write(f"{number}")!; };
        case .real(number): { out.write(f"{number}")!; };
        case .text(words): {
            let shown := text.truncate(words, SHOWN_BYTES_MAX);
            out.write(f"'{shown}'")!;
            if shown.count < words.count {
                out.write(f" of {words.count} bytes")!;
            }
        };
        case .blob(bytes): { out.write(f"a blob of {bytes.count} bytes")!; };
        case .too_large(number): { out.write(f"{number}, too large")!; };
    }
};

/// A value bound to a query. A secret one reaches the database and prints as `<redacted>` everywhere else.
pub const Parameter := struct {
    value: Value = .null;
    is_secret: b8 = false;
};

pub const Parameter.format := fn(
    parameter: *Parameter,
    out: *mut io.Writer,
    options: text.Options,
) -> Result(void, error.Error) {
    if parameter.is_secret {
        out.write("<redacted>")!;
    } else {
        parameter.value.format(out, options)!;
    }
};

/// The column held something that is no value of the type asked for.
pub const Mismatch := union {
    mismatch;
};

/// A type a hole takes and a column gives back. A type with a column form of its own, an id or an enum stored by name,
/// attaches the two in its own scope. The query outlives the value `to_sql` is called on, so text or a blob it gives must
/// not lie inside that value; a type that holds its bytes in place copies them into `context.temporary`.
pub const Bindable := struct {};
pub const Bindable.to_sql: fn(value: *Self) -> Value;
/// Text and blobs stay views into the row. A number that does not fit is a mismatch, never cut.
pub const Bindable.from_sql: fn(value: Value) -> Result(Self, Mismatch);

pub const Value.to_sql := fn(value: *Value) -> Value {
    return *value;
};

pub const Value.from_sql := fn(value: Value) -> Result(Value, Mismatch) {
    return value;
};

pub const b8.to_sql := fn(value: *b8) -> Value {
    return .integer(if *value { 1 } else { 0 });
};

pub const b8.from_sql := fn(value: Value) -> Result(b8, Mismatch) {
    return switch value {
        case .integer(0): { false };
        case .integer(1): { true };
        case _: { .error(.mismatch) };
    };
};

const integer_from := fn(T: type, value: Value) -> Result(T, Mismatch) {
    let .integer(number) := value else {
        return .error(.mismatch);
    };
    return convert.checked(T, number).or_error(.mismatch);
};

pub const s8.to_sql := fn(value: *s8) -> Value {
    return .integer(*value);
};

pub const s8.from_sql := fn(value: Value) -> Result(s8, Mismatch) {
    return integer_from(s8, value);
};

pub const s16.to_sql := fn(value: *s16) -> Value {
    return .integer(*value);
};

pub const s16.from_sql := fn(value: Value) -> Result(s16, Mismatch) {
    return integer_from(s16, value);
};

pub const s32.to_sql := fn(value: *s32) -> Value {
    return .integer(*value);
};

pub const s32.from_sql := fn(value: Value) -> Result(s32, Mismatch) {
    return integer_from(s32, value);
};

pub const s64.to_sql := fn(value: *s64) -> Value {
    return .integer(*value);
};

pub const s64.from_sql := fn(value: Value) -> Result(s64, Mismatch) {
    return integer_from(s64, value);
};

pub const u8.to_sql := fn(value: *u8) -> Value {
    return .integer(*value);
};

pub const u8.from_sql := fn(value: Value) -> Result(u8, Mismatch) {
    return integer_from(u8, value);
};

pub const u16.to_sql := fn(value: *u16) -> Value {
    return .integer(*value);
};

pub const u16.from_sql := fn(value: Value) -> Result(u16, Mismatch) {
    return integer_from(u16, value);
};

pub const u32.to_sql := fn(value: *u32) -> Value {
    return .integer(*value);
};

pub const u32.from_sql := fn(value: Value) -> Result(u32, Mismatch) {
    return integer_from(u32, value);
};

pub const u64.to_sql := fn(value: *u64) -> Value {
    return switch convert.checked(s64, *value) {
        case .some(number): { .integer(number) };
        case .none: { .too_large(*value) };
    };
};

pub const u64.from_sql := fn(value: Value) -> Result(u64, Mismatch) {
    return integer_from(u64, value);
};

pub const f32.to_sql := fn(value: *f32) -> Value {
    return .real(*value);
};

/// To the nearest one, since a column holds only `f64`.
pub const f32.from_sql := fn(value: Value) -> Result(f32, Mismatch) {
    return convert.round_nearest(f32, f64.from_sql(value)!);
};

pub const f64.to_sql := fn(value: *f64) -> Value {
    return .real(*value);
};

/// A column without a type stores `2.0` as the integer it equals, so both are read.
pub const f64.from_sql := fn(value: Value) -> Result(f64, Mismatch) {
    return switch value {
        case .real(number): { number };
        case .integer(number): { convert.round_nearest(f64, number) };
        case _: { .error(.mismatch) };
    };
};

pub const String.to_sql := fn(value: *String) -> Value {
    return .text(*value);
};

pub const String.from_sql := fn(value: Value) -> Result(String, Mismatch) {
    return switch value {
        case .text(words): { words };
        case _: { .error(.mismatch) };
    };
};

pub const Slice.to_sql := fn(value: *Slice(*u8)) -> Value {
    return .blob(*value);
};

pub const Slice.from_sql := fn(value: Value) -> Result(Slice(*u8), Mismatch) {
    return switch value {
        case .blob(bytes): { bytes };
        case _: { .error(.mismatch) };
    };
};

/// Nanoseconds since the epoch, which sort as the instants do.
pub const time.Instant.to_sql := fn(value: *time.Instant) -> Value {
    return .integer((*value - time.EPOCH).nanoseconds());
};

pub const time.Instant.from_sql := fn(value: Value) -> Result(time.Instant, Mismatch) {
    return time.EPOCH + time.nanoseconds(s64.from_sql(value)!);
};

pub const Option.to_sql := fn(value: *?$T) -> Value
requires T: Bindable
{
    return switch value {
        case .some(inner): { inner.to_sql() };
        case .none: { .null };
    };
};

pub const Option.from_sql := fn(value: Value) -> Result(?$T, Mismatch)
requires T: Bindable
{
    if value is .null {
        return .value(.none);
    }
    return .value(.some(T.from_sql(value)!));
};

/// Whether a value of `T` is a secret or holds one.
pub const is_secret := fn(T: type) -> b8 {
    return meta.holds_secret(T);
};

/// A secret whose type does not say so, as a field tagged `#secret`: `sql"... where token = {queries.hidden(token)}"`.
#secret
pub const Secret := struct(T: type) {
    value: T;
};

pub const hidden := fn(value: $T) -> Secret(T) {
    return .{ value };
};

pub const Secret.to_sql := fn(held: *Secret($T)) -> Value
requires T: Bindable
{
    return held.value.to_sql();
};

pub const Secret.from_sql := fn(value: Value) -> Result(Secret($T), Mismatch)
requires T: Bindable
{
    return .value(.{ value = T.from_sql(value)! });
};

/// `value` as a query binds it, secret where its type is.
pub const parameter_of := fn(value: $T) -> Parameter
requires T: Bindable
{
    return .{ value = value.to_sql(), is_secret = is_secret(T) };
};

// Queries.

/// One SQL statement with its values beside it.
@opaque
pub const Query := struct {
    text: String;
    /// The text's `hashes.wyhash`, made while compiling for a literal, so a connection finds its prepared statement by it
    /// and never reads the text to do so.
    hash: u64;
    parameters: Slice(*Parameter);
};

/// The statement, `?` where a value is bound.
pub const Query.source := fn(query: *Query) -> String {
    return query.text;
};

/// The hash of `source()` that `hash_of_text` gives.
pub const Query.text_hash := fn(query: *Query) -> u64 {
    return query.hash;
};

/// What a `Query`'s hash is: the text's `wyhash`, eight bytes at a time.
pub const hash_of_text := fn(source: String) -> u64 {
    return hashes.wyhash(source.bytes());
};

pub const Query.bound := fn(query: *Query) -> Slice(*Parameter) {
    return query.parameters;
};

pub const Query.format := fn(query: *Query, out: *mut io.Writer, options: text.Options) -> Result(void, error.Error) {
    out.write(query.text)!;
    for index in 0 .. query.parameters.count {
        out.write(if index == 0 { " [" } else { ", " })!;
        query.parameters[index].format(out, options)!;
    }
    if query.parameters.count > 0 {
        out.write("]")!;
    }
};

/// A copy whose text and values live in `memory`. A literal's values stand in `context.temporary` and what a hole's
/// text points at is the caller's, so a query that outlives its statement is copied.
pub const Query.copy := fn(query: *Query, memory: *mut arena.Arena) -> Result(Query, arena.OutOfMemory) {
    let parameters := memory.push_uninitialized(Parameter, query.parameters.count)!;
    for index in 0 .. parameters.count {
        let parameter := query.parameters[index];
        parameters[index] = .{
            value = switch parameter.value {
                case .text(words): { .text(words.copy(memory)!) };
                case .blob(bytes): { .blob(memory.copy(bytes)!) };
                case .null, .integer(_), .real(_), .too_large(_): { parameter.value };
            },
            is_secret = parameter.is_secret,
        };
    }
    return .{ text = query.text.copy(memory)!, hash = query.hash, parameters };
};

/// The same into room of a fixed size; `.none` when it does not fit.
pub const Query.copy_into := fn(query: *Query, bytes: Slice(*mut u8), parameters: Slice(*mut Parameter)) -> ?Query {
    if query.parameters.count > parameters.count {
        return .none;
    }
    let mut used: u64 = 0;
    let source := bytes_put(bytes, &mut used, query.text.bytes())?;
    for index in 0 .. query.parameters.count {
        let parameter := query.parameters[index];
        parameters[index] = .{
            value = switch parameter.value {
                case .text(words): {
                    let kept := bytes_put(bytes, &mut used, words.bytes())?;
                    .text(.{ start = kept.start, count = kept.count })
                };
                case .blob(held): { .blob(bytes_put(bytes, &mut used, held)?) };
                case .null, .integer(_), .real(_), .too_large(_): { parameter.value };
            },
            is_secret = parameter.is_secret,
        };
    }
    return .some(
        .{
            text = .{ start = source.start, count = source.count },
            hash = query.hash,
            parameters = parameters[..query.parameters.count],
        },
    );
};

const bytes_put := fn(room: Slice(*mut u8), used: *mut u64, bytes: Slice(*u8)) -> ?Slice(*u8) {
    if bytes.count > room.count - *used {
        return .none;
    }
    let place := room[*used .. *used + bytes.count];
    storage.copy(place, bytes);
    *used += bytes.count;
    return .some(place);
};

/// The statement `source`, a constant, with `parameters` copied into `memory`: its values are the only part a run builds.
pub const Query.create := fn(
    source: String,
    parameters: Slice(*Parameter),
    memory: *mut arena.Arena,
) -> Result(Query, arena.OutOfMemory) {
    let kept := memory.copy(parameters)!;
    return .{ text = source, hash = hash_of_text(source), parameters = kept };
};

/// What a literal expands to. Its values move into `context.temporary`, where an f-string's text lives as well.
/// `text_hash` is `hash_of_text(source)`, which the literal made while compiling.
pub const query_bound := fn(source: String, text_hash: u64, parameters: Slice(*Parameter)) -> Query {
    return switch context.temporary.copy(parameters) {
        case .value(kept): { .{ text = source, hash = text_hash, parameters = kept } };
        case .error(.out_of_memory): { meta.trap(
            .out_of_memory,
            "`context.temporary` has no room for a query's values",
        ) };
    };
};

/// A literal read: its SQL with a `?` for each hole, its escapes and each `{{` as the character they stand for.
pub const Template := struct {
    source: String;
    /// Where they stand in the literal.
    holes: Slice(*text.Hole);
    /// Where each hole's `?` stands in `source`.
    marks: Slice(*u64);
};

pub const template_read := fn(written: String) -> Template {
    let mut source := text.Buffer.create(meta.arena());
    let mut holes: list.DynamicArray(text.Hole) = list.DynamicArray.create(meta.arena());
    let mut marks: list.DynamicArray(u64) = list.DynamicArray.create(meta.arena());
    let mut start: u64 = 0;
    for hole in text.holes(written) {
        must(source.write(text.unescaped(written, start, hole.offset)));
        must(marks.push(source.view().count));
        must(holes.push(hole));
        must(source.write("?"));
        start = hole.end();
    }
    must(source.write(text.unescaped(written, start, written.count)));
    return .{ source = source.view(), holes = holes.items, marks = marks.items };
};

const must := fn(result: Result($T, $E)) {
    if result is .error(_) {
        meta.trap(.out_of_memory, "the compiler's memory is full");
    }
};

/// `sql"select name from users where id = {id}"`: one statement, its syntax checked while compiling. Each `{hole}` is
/// bound as a parameter, so it stands only where SQL takes a value, and `{{` is a brace.
pub const sql := fn(source_literal: meta.Literal) -> meta.Code {
    return query_code(source_literal, false);
};

/// `condition"is_read = 1"`: what may stand after a `where`, for a statement another module puts together, as
/// `db.Retention` does. Its holes are bound as those of `sql"..."`.
pub const condition := fn(source_literal: meta.Literal) -> meta.Code {
    return query_code(source_literal, true);
};

const query_code := fn(source_literal: meta.Literal, is_condition: b8) -> meta.Code {
    let template := template_read(source_literal.text);
    if let .some((offset, message)) := template.problem(source_literal.text, is_condition) {
        meta.fail_at(source_literal.text, offset, message);
    }

    let source := template.source;
    let text_hash := hash_of_text(source);
    let count := template.holes.count;
    if count == 0 {
        return quote { Query.{ text = $source, hash = $text_hash, parameters = .{} } };
    }
    let mut binds := meta.Code.empty(.statements);
    for index in 0 .. count {
        let value := meta.parse_expression(
            source_literal,
            template.holes[index].offset + 1,
            template.holes[index].end() - 1,
        );
        binds.append(quote { values[$index] = parameter_of($value); });
    }
    return quote {
        let mut values: Parameter[$count] = .{};
        $binds;
        query_bound($source, $text_hash, values[..])
    };
};

/// What is wrong with the SQL, and at which byte of its literal.
pub const Template.problem := fn(template: *Template, written: String, is_condition: b8 = false) -> ?(u64, String) {
    let holes := template.holes;
    let marks := template.marks;
    if holes.count > PARAMETERS_MAX {
        return (holes[PARAMETERS_MAX].offset, "SQLite binds no more values than this in one statement");
    }
    let mut offset: u64 = 0;
    let mut found: u64 = 0;
    loop limit iterations template.source.count + 1 {
        let token := switch syntax.token_next(template.source, offset) {
            case .value(read): { read };
            case .error(.malformed(wrong)): { return (template.literal_offset(wrong.offset, written), wrong.message); };
        };
        if found < marks.count and token.start > marks[found] {
            return (holes[found].offset, "a value cannot stand inside a quote or a comment; write the hole alone");
        }
        if token.kind == .end {
            break;
        }
        if token.kind == .parameter {
            if found == marks.count or token.start != marks[found] or token.end != token.start + 1 {
                return (template.literal_offset(token.start, written), "write the value in its place, `{value}`");
            }
            found += 1;
        }
        offset = token.end;
    }
    let checked := if is_condition {
        syntax.expression_check(template.source)
    } else {
        syntax.check(template.source)
    };
    if let .error(.malformed(wrong)) := checked {
        return (template.literal_offset(wrong.offset, written), wrong.message);
    }
    return .none;
};

/// The byte of the literal that byte `offset` of the SQL came from.
pub const Template.literal_offset := fn(template: *Template, offset: u64, written: String) -> u64 {
    // Text runs on from the last hole before it.
    let mut at: u64 = 0;
    let mut left := offset;
    for index in 0 .. template.marks.count {
        let mark := template.marks[index];
        if mark == offset {
            return template.holes[index].offset;
        }
        if mark < offset {
            at = template.holes[index].end();
            left = offset - mark - 1;
        }
    }
    while left > 0 and at < written.count limit iterations written.count {
        let end := at + spelled_bytes(written, at);
        let bytes := text.unescaped(written, at, end).count;
        if bytes > left {
            break;
        }
        left -= bytes;
        at = end;
    }
    return at;
};

/// How many bytes of a literal stand for the character at `at`.
const spelled_bytes := fn(written: String, at: u64) -> u64 {
    let rest := written.bytes()[at..];
    if text.starts_with(rest, "\\u{".bytes()) {
        return text.find(rest, "}".bytes()).or(rest.count - 1) + 1;
    }
    if rest[0] == '\\' or text.starts_with(rest, "{{".bytes()) {
        return 2;
    }
    return text.encode(written[at..].first().or(' ')).count;
};

// Names.

/// A table's or a column's name: ASCII letters, digits and `_`, not beginning with a digit, at most `NAME_BYTES_MAX`
/// bytes. SQL gets it in quotes, so a keyword is a name too.
@opaque
pub const Name := struct {
    text: String;
};

pub const NameError := union {
    malformed_name;
};

const is_name := fn(source: String) -> b8 {
    let bytes := source.bytes();
    if bytes.count == 0 or bytes.count > NAME_BYTES_MAX or text.is_digit(bytes[0]) {
        return false;
    }
    for byte in bytes {
        if not text.is_letter_or_digit(*byte) and *byte != '_' {
            return false;
        }
    }
    return true;
};

/// A name known only at run time; the result is a view of it.
pub const name_parse := fn(source: String) -> Result(Name, NameError) {
    if not is_name(source) {
        return .error(.malformed_name);
    }
    return .value(.{ text = source });
};

/// A name the program itself writes, checked while compiling: `queries.name("users")`.
pub const name := fn($source: String) -> Name
requires is_name(source)
{
    return .{ text = source };
};

pub const Name.view := fn(held: Name) -> String {
    return held.text;
};

// Building.

/// Puts one statement together where a literal cannot: for a table the program derives, or a condition a caller adds.
///
/// ```nya
/// let mut builder := queries.Builder.create(memory);
/// builder.write("delete from ")!;
/// builder.write_name(table)!;
/// builder.write(" where id = ")!;
/// builder.bind(id)!;
/// connection.execute(builder.finish())!;
/// ```
@opaque
pub const Builder := struct {
    memory: *mut arena.Arena;
    source: text.Buffer;
    parameters: list.DynamicArray(Parameter);
};

pub const Builder.create := fn(memory: *mut arena.Arena) -> Builder {
    return .{ memory, source = text.Buffer.create(memory), parameters = list.DynamicArray.create(memory) };
};

/// Makes room for `source_bytes` of text and `parameter_count` values, so a statement of that size grows nothing.
pub const Builder.reserve := fn(
    builder: *mut Builder,
    source_bytes: u64,
    parameter_count: u64,
) -> Result(void, arena.OutOfMemory) {
    builder.source.reserve(source_bytes)!;
    builder.parameters.reserve(parameter_count)!;
};

/// SQL the program itself writes, which is why it is known while compiling.
pub const Builder.write := fn(builder: *mut Builder, $source: String) -> Result(void, arena.OutOfMemory) {
    builder.source.write(source)!;
};

pub const Builder.write_name := fn(builder: *mut Builder, held: Name) -> Result(void, arena.OutOfMemory) {
    builder.source.write("\"")!;
    builder.source.write(held.text)!;
    builder.source.write("\"")!;
};

/// Writes `?` and binds `value` to it.
pub const Builder.bind := fn(builder: *mut Builder, value: $T) -> Result(void, arena.OutOfMemory)
requires T: Bindable
{
    builder.bind_parameter(parameter_of(value))!;
};

pub const Builder.bind_parameter := fn(builder: *mut Builder, parameter: Parameter) -> Result(void, arena.OutOfMemory) {
    builder.source.write("?")!;
    _ = builder.parameters.push(parameter)!;
};

pub const LiteralError := union {
    /// Text with a zero byte, a real that is no finite number, or `too_large`.
    not_a_literal;
    out_of_memory;
};

/// Writes `value` itself, for the places SQL takes no `?`, as `default` in `create table`. Everywhere else `bind` it:
/// what is written here stands in the statement's text, in logs and in the schema, so it must never be a secret.
pub const Builder.write_literal := fn(builder: *mut Builder, value: Value) -> Result(void, LiteralError) {
    switch value {
        case .null: { builder.source.write("null")!; };
        case .integer(number): {
            // SQLite reads the digits of the smallest one as a real, since the sign is an operator.
            if number == s64.minimum {
                builder.source.write("(-9223372036854775807 - 1)")!;
            } else {
                builder.source.write(f"{number}")!;
            }
        };
        case .real(number): {
            // Infinity and NaN alone differ from themselves here.
            if number - number != 0.0 {
                return .error(.not_a_literal);
            }
            builder.source.write(f"{number}")!;
        };
        case .text(words): {
            if text.find(words, "\0") is .some(_) {
                return .error(.not_a_literal);
            }
            builder.source.write("'")!;
            builder.write_quoted(words)!;
            builder.source.write("'")!;
        };
        case .blob(bytes): {
            builder.source.reserve(bytes.count * 2 + 3)!;
            builder.source.write("x'")!;
            let digits := HEX_DIGITS;
            for byte in bytes {
                let high := u64.(*byte >> 4);
                let low := u64.(*byte & 0x0F);
                builder.source.write(digits[high .. high + 1])!;
                builder.source.write(digits[low .. low + 1])!;
            }
            builder.source.write("'")!;
        };
        case .too_large(_): { return .error(.not_a_literal); };
    }
};

const HEX_DIGITS := "0123456789abcdef";

/// `words` with each `'` doubled, written as the runs between the quotes, so nothing is copied to be scanned.
const Builder.write_quoted := fn(builder: *mut Builder, words: String) -> Result(void, arena.OutOfMemory) {
    let mut rest := words;
    loop limit iterations words.count + 1 {
        let .some(position) := text.find(rest, "'") else {
            break;
        };
        builder.source.write(rest[0 .. position + 1])!;
        builder.source.write("'")!;
        rest = rest[position + 1 .. rest.count];
    }
    builder.source.write(rest)!;
};

/// The text and the values of another query.
pub const Builder.append := fn(builder: *mut Builder, query: *Query) -> Result(void, arena.OutOfMemory) {
    builder.source.write(query.text)!;
    builder.parameters.append(query.parameters)!;
};

/// The query so far, a view into the builder's memory. SQLite checks its syntax when it runs.
pub const Builder.finish := fn(builder: *Builder) -> Query {
    let source := builder.source.view();
    return .{ text = source, hash = hash_of_text(source), parameters = builder.parameters.items };
};
