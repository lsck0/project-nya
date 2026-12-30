//! What a struct says about its table: the columns, the key, the indexes and the references, read off its fields while
//! compiling. `Table` is plain data, so the checker, the statements and the migrations all read the same description,
//! and so does a program that prints one.
scope model;

const .{ arena, convert, error, io, list, math, meta, slice, text, time } := scope "std";

const queries := scope "std/sql";

/// SQLite numbers no more than this many values in one statement by default, and no table of a program comes near it.
pub const COLUMNS_MAX := 64;

/// The most bytes of a table's or a column's name.
pub const NAME_BYTES_MAX := 63;

/// The key of a row of `M`, given out by the database and never given out twice. A field of this type in another model
/// refers to `M`, and an `Id(Todo)` never passes for an `Id(Person)`. Zero is a row not yet inserted.
pub const Id := distinct(M: type) s64;
pub const Id.Model := M;

/// The id the database just gave out. `std/orm`'s insert alone calls it.
pub const id_given := fn(M: type, number: s64) -> Id(M) {
    return Id(M).(number);
};

/// So an id stands in `std/sql`'s own literal too.
pub const Id.to_sql := fn(id: *Id($M)) -> queries.Value {
    return .integer(s64.(*id));
};

pub const Id.from_sql := fn(value: queries.Value) -> Result(Id($M), queries.Mismatch) {
    return switch value {
        case .integer(number): { .value(Id(M).(number)) };
        case _: { .error(.mismatch) };
    };
};

/// Names what a type's name does not say. A struct without the tag is a model too, its table named as the type in
/// lower case, `LineItem` in `line_item`.
pub const Model := struct {
    table: String = "";
};

/// The field that tells the rows apart, where it is no `id: orm.Id(Self)`: an integer or a text the program gives out.
pub const Key := struct {};

/// No two rows hold the same value. Fields of one `group` are unique together.
pub const Unique := struct {
    group: String = "";
};

/// Rows are found by this field without reading them all. Fields of one `group` make one index, in their order. A key, a
/// unique field and a reference have one already. A field may carry the tag more than once: one tag for each group it
/// is in, and one without a `group`, which is an index of the field alone.
pub const Index := struct {
    group: String = "";
};

/// The field refers to a row of `model`, which an `orm.Id` says by itself; then the tag only states `on_delete`.
pub const References := struct {
    model: type = noreturn;
    on_delete: OnDelete = .refuse;
};

/// What happens to this row when the one it refers to is deleted.
pub const OnDelete := enum u8 {
    /// The delete fails.
    refuse;
    /// This row is deleted too.
    cascade;
    /// The field becomes `.none`, so it is a `?T`.
    clear;
};

/// A `time.Instant` that `insert` sets to the clock's time and nothing changes after.
pub const CreatedAt := struct {};

/// A `time.Instant` that `insert` and `update` set to the clock's time.
pub const UpdatedAt := struct {};

/// An `s64` that every write of the row raises by one, so a writer that read an older row is told, `.stale`, and undoes
/// nothing: `#orm.Version version: s64 = 0;`.
pub const Version := struct {};

/// The field was called `from`, so a migration renames the column and keeps what is in it.
pub const Renamed := struct {
    from: String;
};

/// The field is no column. A row read from the database holds its default.
pub const Skip := struct {};

/// Goes on a type that is stored as another one, `#orm.Stored.{ column = s64 } const Color := ...;`, and that attaches
/// `to_sql` and `from_sql`, `queries.Bindable`.
pub const Stored := struct {
    column: type;
};

/// How SQLite stores a column.
pub const Class := enum u8 {
    integer;
    real;
    text;
    blob;
};

/// `text`, as a `create table` writes it.
pub const Class.name := fn(class: Class) -> String {
    return switch class {
        case .integer: { "integer" };
        case .real: { "real" };
        case .text: { "text" };
        case .blob: { "blob" };
    };
};

/// What a column holds beyond its class. `strict` keeps the class and a `check` this, whoever writes the row, so a field
/// reads back whatever stands in its column.
pub const Rule := union {
    any;
    /// Both ends are in it.
    range: struct { low: s64; high: s64; };
    /// A `char`: every scalar value, and so no surrogate.
    character;
    /// The names of an enum.
    choices: Slice(*String);
};

pub const Reference := struct {
    table: String;
    column: String;
    on_delete: OnDelete;
};

pub const Column := struct {
    name: String;
    class: Class;
    /// The field's type as the program names it.
    type_name: String;
    is_nullable: b8;
    /// Marked `#secret`, so its value is in no log line and no error.
    is_secret: b8 = false;
    is_created: b8 = false;
    is_updated: b8 = false;
    is_version: b8 = false;
    rule: Rule = .any;
    /// The field's default as the column holds it. An insert of the program writes it where it leaves the column out, so
    /// a new default counts from the next start on. The table keeps the one it was made with, since SQLite does not
    /// change it: other SQL that leaves the column out gets that one, and each start warns of it, until the program
    /// rebuilds the table. A column that is added gives the rows there the default of that moment.
    default: ?queries.Value = .none;
    renamed_from: String = "";
    reference: ?Reference = .none;
};

pub const TableIndex := struct {
    name: String;
    columns: Slice(*String);
    is_unique: b8;
};

pub const Table := struct {
    name: String;
    /// The model's name.
    type_name: String;
    columns: Slice(*Column);
    /// Indexes the key in `columns`.
    key: u64;
    /// The database gives out the keys, each once, a deleted row's never again.
    is_key_given: b8;
    indexes: Slice(*TableIndex);
};

/// SQL's names do not tell cases apart.
pub const Table.column_find := fn(table: *Table, name: String) -> ?u64 {
    for index in 0 .. table.columns.count {
        if text.equal_ignore_ascii_case(table.columns[index].name, name) {
            return index;
        }
    }
    return .none;
};

/// The table in words, a line for each column.
pub const Table.format := fn(table: *Table, out: *mut io.Writer, options: text.Options) -> Result(void, error.Error) {
    _ = options;
    out.write(f"{table.name}, {table.type_name}")!;
    for index in 0 .. table.columns.count {
        let column := &table.columns[index];
        out.write(f"\n    {column.name}: {column.type_name} as {column.class.name()}")!;
        if index == table.key {
            out.write(if table.is_key_given { ", key given out by the database" } else { ", key" })!;
        }
        if column.is_nullable {
            out.write(", may be null")!;
        }
        if column.is_secret {
            out.write(", secret")!;
        }
        if let .some(reference) := column.reference {
            out.write(f", refers to {reference.table}.{reference.column}")!;
        }
    }
    for index in table.indexes {
        let kind := if index.is_unique { "unique" } else { "index" };
        out.write(f"\n    {kind} {index.name} on ")!;
        for position in 0 .. index.columns.count {
            if position > 0 {
                out.write(", ")!;
            }
            out.write(index.columns[position])!;
        }
    }
};

/// The description of `M`, made once while compiling. A struct that makes no table is a compile error naming the field
/// and the rule.
pub const describe := fn(M: type) -> Table {
    const DESCRIBED := describe_made(M);
    return DESCRIBED;
};

const describe_made := fn(M: type) -> Table {
    if let .some(problem) := problem_find(M) {
        meta.fail_at_value(meta.type_info(M).name, f"`{type_name(M)}` makes no table: {problem.message}");
    }

    let mut columns := list.DynamicArray(Column).create(meta.arena());
    let mut indexes := list.DynamicArray(TableIndex).create(meta.arena());
    let mut key: u64 = 0;
    let mut is_key_given: b8 = false;
    unroll for field in meta.fields(M) {
        if meta.tag_find(field, Skip) is .some(_) {
            continue;
        }
        const INNER := inner_type(field.type);
        if is_key(M, field) {
            key = columns.items.count;
            is_key_given = is_own_id(M, field.type);
        }
        let mut column: Column = .{
            name = field.name,
            class = class_of(INNER).or(.blob),
            type_name = type_name(field.type),
            is_nullable = INNER != field.type,
            is_secret = is_secret(M, field),
            is_created = meta.tag_find(field, CreatedAt) is .some(_),
            is_updated = meta.tag_find(field, UpdatedAt) is .some(_),
            is_version = meta.tag_find(field, Version) is .some(_),
            rule = rule_of(INNER),
            renamed_from = meta.tag_find(field, Renamed).or(.{ from = "" }).from,
        };
        if let .some(value) := meta.field_default(field) {
            let held := default_of(&value);
            // A secret's default would stand in the schema for all to read, so the database has none and an insert names
            // the column. That it is null tells nothing.
            if not column.is_secret or held.or(.integer(0)).is_null() {
                column.default = held;
            }
        } else if column.is_nullable {
            column.default = .some(.null);
        }
        column.reference = reference_of(M, field);
        push(&mut columns, column);
    }
    let table := table_name(M);
    indexes_describe(M, table, &mut indexes);
    return .{
        name = table,
        type_name = type_name(M),
        columns = kept(columns.items),
        key,
        is_key_given,
        indexes = kept(indexes.items),
    };
};

/// The table's name alone, which asks nothing about the fields, so two models may refer to each other. Made once.
pub const table_name := fn(M: type) -> String {
    const NAME := table_name_made(M);
    return NAME;
};

const table_name_made := fn(M: type) -> String {
    let named := meta.tag_find(M, Model).or(.{}).table;
    if named.count > 0 {
        return named;
    }
    let mut name := text.Buffer.create(meta.arena());
    let mut was_small: b8 = false;
    for character in type_name(M) {
        let scalar := character.value();
        let is_capital := scalar >= 'A' and scalar <= 'Z';
        if is_capital and was_small {
            written(name.write('_'));
        }
        written(name.write(character));
        was_small = not is_capital;
    }
    return written(text.to_ascii_lower(meta.arena(), name.view()));
};

/// The two as constants, for the code that runs.
pub const table_name_of := fn(M: type) -> String {
    const NAME := table_name(M);
    return NAME;
};

pub const type_name_of := fn(M: type) -> String {
    const NAME := type_name(M);
    return NAME;
};

/// A type's name without the scopes before it. Made once.
pub const type_name := fn(T: type) -> String {
    const NAME := type_name_made(T);
    return NAME;
};

const type_name_made := fn(T: type) -> String {
    let mut name := text.Buffer.create(meta.arena());
    written(text_value.type_name_write(&mut name, T));
    return name.view();
};

const text_value := scope "std/text/value";
const .{ secret } := scope "std/text";

/// `T` of a `?T`, and any other type itself.
pub const inner_type := fn(F: type) -> type {
    return if meta.generic(F) == Option { meta.argument_types(F)[0] } else { F };
};

/// The type `F` is stored as, where `F` is tagged `#orm.Stored`.
pub const stored_type := fn(F: type) -> type {
    return if let .some(stored) := meta.tag_find(F, Stored) { stored.column } else { noreturn };
};

/// The class a field of type `F` is stored in, `.none` where it is no column.
pub const class_of := fn(F: type) -> ?Class
limit depth 8
{
    if stored_type(F) != noreturn {
        return class_of(stored_type(F));
    }
    if F == b8 or F == char or F == time.Instant or F == time.Duration {
        return .some(.integer);
    }
    if F == String {
        return .some(.text);
    }
    if F == Slice(*u8) {
        return .some(.blob);
    }
    return switch meta.kind(F) {
        case .integer: { if F.size <= 8 { .some(.integer) } else { .none } };
        case .float: { if F.size == 4 or F.size == 8 { .some(.real) } else { .none } };
        case .enum: { .some(.text) };
        case .distinct: { class_of(meta.part_types(F)[0]) };
        case _: { .none };
    };
};

/// What the column of a field of type `F` holds beyond its class. The condition of a distinct type is no SQL, so what
/// breaks it is found when the row is read.
pub const rule_of := fn(F: type) -> Rule
limit depth 8
{
    if stored_type(F) != noreturn {
        return rule_of(stored_type(F));
    }
    if F == b8 {
        return .range(.{ low = 0, high = 1 });
    }
    if F == char {
        return .character;
    }
    if F == time.Instant or F == time.Duration {
        return .any;
    }
    return switch meta.kind(F) {
        case .integer: { integer_rule(F) };
        case .enum: { .choices(names_of(F)) };
        case .distinct: { rule_of(meta.part_types(F)[0]) };
        case _: { .any };
    };
};

/// SQLite holds an `s64`, so the upper half of a `u64` is refused when it is bound.
const integer_rule := fn(F: type) -> Rule {
    let low := convert.checked(s64, F.minimum).or(s64.minimum);
    let high := convert.checked(s64, F.maximum).or(s64.maximum);
    return if low == s64.minimum and high == s64.maximum { .any } else { .range(.{ low, high }) };
};

const names_of := fn(F: type) -> Slice(*String) {
    let mut names := list.DynamicArray(String).create(meta.arena());
    for variant in meta.type_info(F).variants {
        push(&mut names, variant.name);
    }
    return kept(names.items);
};

/// Whether `F` is `Id(M)`, the key only the database gives out.
const is_own_id := fn(M: type, F: type) -> b8 {
    return meta.generic(F) == Id and meta.argument_types(F)[0] == M;
};

/// The tagged field, or `id` where its type says so and no field is tagged.
const is_key := fn(M: type, $field: meta.FieldInfo) -> b8 {
    return meta.tag_find(field, Key) is .some(_) or (is_own_id(M, field.type) and field.name == "id");
};

/// The type of `M`'s key.
pub const KeyOf := fn(M: type) -> type {
    unroll for field in meta.fields(M) {
        if is_key(M, field) {
            return field.type;
        }
    }
    meta.fail_at_value(meta.type_info(M).name, f"`{type_name(M)}` has no key: add `id: orm.Id({type_name(M)}) = 0;`");
};

/// The fields with the tag `Tag` and the type `F`, so that `unroll for` over them sets one without an `if` that would be
/// checked for every other field too, R-197.
pub const fields_tagged := fn(M: type, Tag: type, F: type) -> Slice(*meta.Field(M)) {
    let mut found := list.DynamicArray(meta.Field(M)).create(meta.arena());
    let all := meta.fields(M);
    for index in 0 .. all.count {
        if all[index].type == F and meta.tag_find(all[index], Tag) is .some(_) {
            push(&mut found, meta.values(meta.Field(M))[index]);
        }
    }
    return found.items;
};

/// The key where it is an `Id(M)`, as a list of one or none.
pub const own_id_fields := fn(M: type) -> Slice(*meta.Field(M)) {
    let mut found := list.DynamicArray(meta.Field(M)).create(meta.arena());
    let mut index: u64 = 0;
    unroll for field in meta.fields(M) {
        if is_key(M, field) and is_own_id(M, field.type) {
            push(&mut found, meta.values(meta.Field(M))[index]);
        }
        index += 1;
    }
    return found.items;
};

/// Whether the key is a secret, `false` for the row of a query, which has none.
pub const is_key_secret := fn(Row: type) -> b8 {
    unroll for field in meta.fields(Row) {
        if is_key(Row, field) {
            return is_secret(Row, field);
        }
    }
    return false;
};

/// The place of the key among the columns of a row, `.none` for the row of a query, which has none.
pub const key_position := fn(Row: type) -> ?u64 {
    let mut position: u64 = 0;
    unroll for field in meta.fields(Row) {
        if meta.tag_find(field, Skip) is .some(_) {
            continue;
        }
        if is_key(Row, field) {
            return .some(position);
        }
        position += 1;
    }
    return .none;
};

/// The model the field refers to, `noreturn` for none.
pub const target_of := fn(M: type, $field: meta.FieldInfo) -> type {
    const INNER := inner_type(field.type);
    if meta.generic(INNER) == Id and not is_key(M, field) {
        return meta.argument_types(INNER)[0];
    }
    return meta.tag_find(field, References).or(.{}).model;
};

const reference_of := fn(M: type, $field: meta.FieldInfo) -> ?Reference {
    const TARGET := target_of(M, field);
    if TARGET == noreturn {
        return .none;
    }
    let mut column: String = "";
    unroll for candidate in meta.fields(TARGET) {
        if is_key(TARGET, candidate) {
            column = candidate.name;
        }
    }
    let on_delete := meta.tag_find(field, References).or(.{}).on_delete;
    return .some(.{ table = table_name(TARGET), column, on_delete });
};

/// `.none` for a default SQL cannot write, so such a column is added only where no row waits for it.
const default_of := fn(value: *$F) -> ?queries.Value {
    let .value(stored) := value_write(value) else {
        return .none;
    };
    let is_written := switch stored {
        case .real(number): { math.is_finite(number) };
        case .text(content): { text.find(content, "\0") is .none };
        case .too_large(_): { false };
        case _: { true };
    };
    return if is_written { .some(stored) } else { .none };
};

/// Writes a default or a bound of a rule as SQL has it.
pub const literal_write := fn(builder: *mut queries.Builder, value: queries.Value) -> Result(void, arena.OutOfMemory) {
    switch builder.write_literal(value) {
        case .value(_): {};
        case .error(.out_of_memory): {
            return .error(.out_of_memory);
        };
        case .error(.not_a_literal): {
            unreachable("the model's description keeps such a value out");
        };
    }
};

/// Whether the column takes `number`, where it holds integers.
pub const rule_holds := fn(rule: Rule, number: s64) -> b8 {
    return switch rule {
        case .range(range): { number >= range.low and number <= range.high };
        case .character: { number >= 0 and number <= 0x10FFFF and (number < 0xD800 or number > 0xDFFF) };
        case .any, .choices(_): { true };
    };
};

/// A name as `"order"`, which SQL then never reads as a word of its own.
pub const name_quoted := fn(name: String) -> String {
    return written(f"\"{name}\"".copy(meta.arena()));
};

const indexes_describe := fn(M: type, table: String, indexes: *mut TableIndex[]) {
    unroll for field in meta.fields(M) {
        if let .some(unique) := meta.tag_find(field, Unique) {
            index_add(indexes, table, field.name, unique.group, true);
        }
        let mut is_indexed: b8 = false;
        for held in field.tags {
            if let .some(index) := meta.cast(Index, *held) {
                index_add(indexes, table, field.name, index.group, false);
                is_indexed = true;
            }
        }
        // Without one, deleting the row referred to reads this whole table.
        if not is_indexed and target_of(M, field) != noreturn and meta.tag_find(field, Unique) is .none {
            index_add(indexes, table, field.name, "", false);
        }
    }
};

/// `last` is the column or the group.
pub const index_name := fn(table: String, last: String, is_unique: b8) -> String {
    let kind := if is_unique { "unique" } else { "index" };
    return f"{table}_{last}_{kind}";
};

const index_add := fn(indexes: *mut TableIndex[], table: String, column: String, group: String, is_unique: b8) {
    let last := if group.count > 0 { group } else { column };
    let name := written(index_name(table, last, is_unique).copy(meta.arena()));
    for index in 0 .. indexes.items.count {
        let known := &mut indexes.items[index];
        if group.count > 0 and known.name == name {
            let mut columns := list.DynamicArray(String).create(meta.arena());
            for before in known.columns {
                push(&mut columns, *before);
            }
            push(&mut columns, column);
            known.columns = kept(columns.items);
            return;
        }
    }
    push(indexes, .{ name, columns = kept(slice.of_one(&column)), is_unique });
};

// The rules, checked where the tag stands and again where a model is used without one.

const Problem := struct {
    span: meta.Span;
    message: String;
};

pub const Model.check := fn(_: *Model, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    let .some(problem) := problem_find(meta.value(type, target)) else {
        return .{};
    };
    return meta.refused(problem.span, problem.message);
};

const problem_find := fn(M: type) -> ?Problem {
    let whole := meta.type_span(M);
    if not (meta.kind(M) is .struct) {
        return .some(.{ span = whole, message = "a model is a struct" });
    }
    if not convert.has_parts(M) {
        let message := "a row is made from its fields, which only the module of an `@opaque` struct may do, and no field is a `b1`";
        return .some(.{ span = whole, message });
    }
    if let .some(problem) := name_problem(table_name(M)) {
        return .some(.{ span = whole, message = f"`{table_name(M)}` is no name for a table: {problem}" });
    }
    let mut names := list.DynamicArray(String).create(meta.arena());
    let mut keys: u64 = 0;
    unroll for field in meta.fields(M) {
        if meta.tag_find(field, Skip) is .some(_) {
            if meta.field_default(field) is .none {
                return .some(.{ span = field.span, message = "a field that is no column needs a default" });
            }
            continue;
        }
        if is_key(M, field) {
            keys += 1;
        }
        if let .some(message) := field_problem(M, field) {
            return .some(.{ span = field.span, message });
        }
        for name in names.items {
            if text.equal_ignore_ascii_case(*name, field.name) {
                return .some(
                    .{ span = field.span, message = f"SQL takes `{field.name}` and `{*name}` for one column" },
                );
            }
        }
        push(&mut names, field.name);
    }
    if keys != 1 {
        let message := if keys == 0 {
            f"no field tells the rows apart: add `id: orm.Id({type_name(M)}) = 0;`, or tag one `#orm.Key`"
        } else {
            "more than one field is the key; tag one `#orm.Key`, and the others `#orm.Unique` with one group"
        };
        return .some(.{ span = whole, message });
    }
    if names.items.count == 1 {
        return .some(.{ span = whole, message = "a key alone holds nothing to update; add a field" });
    }
    if names.items.count > COLUMNS_MAX {
        return .some(
            .{ span = whole, message = f"{names.items.count} columns are more than the {COLUMNS_MAX} a table has" },
        );
    }
    return names_problem(M, names.items);
};

/// What the names derived from the fields break: an index is called after its table and field, and SQLite has one
/// name for one index.
const names_problem := fn(M: type, columns: Slice(*String)) -> ?Problem {
    let whole := meta.type_span(M);
    let mut versions: u64 = 0;
    let mut before := list.DynamicArray(String).create(meta.arena());
    unroll for field in meta.fields(M) {
        if meta.tag_find(field, Skip) is .some(_) {
            continue;
        }
        if meta.tag_find(field, Version) is .some(_) {
            versions += 1;
            if versions > 1 {
                return .some(.{ span = field.span, message = "one field counts the writes of a row" });
            }
        }
        if let .some(message) := group_problem(columns, meta.tag_find(field, Unique).or(.{}).group) {
            return .some(.{ span = field.span, message });
        }
        for held in field.tags {
            if let .some(index) := meta.cast(Index, *held) {
                if let .some(message) := group_problem(columns, index.group) {
                    return .some(.{ span = field.span, message });
                }
            }
        }
        if let .some(renamed) := meta.tag_find(field, Renamed) {
            if let .some(problem) := name_problem(renamed.from) {
                return .some(.{ span = field.span, message = f"no column was called `{renamed.from}`: {problem}" });
            }
            if is_name_among(columns, renamed.from) {
                let message := f"`{renamed.from}` is a field of its own, so this one was never called that";
                return .some(.{ span = field.span, message });
            }
            if is_name_among(before.items, renamed.from) {
                let message := f"another field was called `{renamed.from}` already, and one column becomes one field";
                return .some(.{ span = field.span, message });
            }
            push(&mut before, renamed.from);
        }
    }

    let mut indexes := list.DynamicArray(TableIndex).create(meta.arena());
    indexes_describe(M, table_name(M), &mut indexes);
    for index in indexes.items {
        if let .some(problem) := name_problem(index.name) {
            let message := f"an index would be called `{index.name}`: {problem}; shorten the table's, the field's or the group's name";
            return .some(.{ span = whole, message });
        }
    }
    return .none;
};

const ROW_NAMES: Slice(*String) = .{ "rowid", "oid", "_rowid_" };

const group_problem := fn(columns: Slice(*String), group: String) -> ?String {
    if not is_name_among(columns, group) {
        return .none;
    }
    return .some(f"the group `{group}` is called like a field, whose own index has that name; call it otherwise");
};

const is_name_among := fn(names: Slice(*String), name: String) -> b8 {
    for candidate in names {
        if text.equal_ignore_ascii_case(*candidate, name) {
            return true;
        }
    }
    return false;
};

const field_problem := fn(M: type, $field: meta.FieldInfo) -> ?String {
    const INNER := inner_type(field.type);
    let is_nullable := INNER != field.type;
    if let .some(problem) := name_problem(field.name) {
        return .some(f"`{field.name}` is no name for a column: {problem}");
    }
    if is_name_among(ROW_NAMES, field.name) {
        return .some(f"`{field.name}` is SQLite's own name for the key of a row, and no migration adds such a column");
    }
    let .some(class) := class_of(INNER) else {
        let help := "give it a model of its own, tag its type `#orm.Stored`, or tag it `#orm.Skip`";
        return .some(f"no column holds a `{type_name(field.type)}`: {help}");
    };
    if is_key(M, field) {
        if is_nullable {
            return .some("a key is never `.none`");
        }
        if class != .text and class != .integer {
            return .some("a key is an integer or a text, since two floats that print alike may differ");
        }
    }
    const TARGET := target_of(M, field);
    if let .some(references) := meta.tag_find(field, References) {
        if TARGET == noreturn {
            return .some("this names no model: `#orm.References.{ model = Person }`");
        }
        if references.on_delete == .clear and not is_nullable {
            return .some(f"`on_delete = .clear` leaves nothing here, so the field is a `?{type_name(INNER)}`");
        }
        if meta.generic(INNER) != Id and INNER != KeyOf(TARGET) {
            return .some(f"the key of `{type_name(TARGET)}` is a `{type_name(KeyOf(TARGET))}`");
        }
    }
    if TARGET != noreturn and meta.generic(INNER) == Id and not is_own_id(TARGET, KeyOf(TARGET)) {
        return .some(f"`{type_name(TARGET)}` has a key of its own, a `{type_name(KeyOf(TARGET))}`, and no `orm.Id`");
    }
    let is_stamped := meta.tag_find(field, CreatedAt) is .some(_) or meta.tag_find(field, UpdatedAt) is .some(_);
    if is_stamped and field.type != time.Instant {
        return .some("the clock's time is a `time.Instant`");
    }
    if meta.tag_find(field, Version) is .some(_) and (field.type != s64 or is_key(M, field)) {
        return .some("a version is an `s64` that is no key");
    }
    return .none;
};

const name_problem := fn(name: String) -> ?String {
    if name.count == 0 or name.count > NAME_BYTES_MAX {
        return .some(f"it has 1 to {NAME_BYTES_MAX} bytes");
    }
    if text.is_digit(name.bytes()[0]) {
        return .some("it starts with a digit");
    }
    for byte in name.bytes() {
        if not text.is_letter_or_digit(*byte) and *byte != '_' {
            return .some("it holds letters, digits and `_`");
        }
    }
    if text.starts_with(written(text.to_ascii_lower(meta.arena(), name)), "sqlite_") {
        return .some("SQLite keeps `sqlite_` for itself");
    }
    return .none;
};

// Compile time memory does not run out before the step budget does.

const push := fn(values: *mut list.DynamicArray($T), value: T) {
    written(values.push(value));
};

pub const written := fn(result: Result($T, $E)) -> T {
    let .value(value) := result else {
        unreachable("the memory of compile time code ended");
    };
    return value;
};

const kept := fn(values: Slice(*$T)) -> Slice(*T) {
    return written(meta.arena().copy(values));
};

// Fields as columns, at run time.

/// The name of an enum's value, `.none` for a number of an open enum that has none.
const enum_name := fn(value: *$E) -> ?String {
    let values := meta.values(E);
    for index in 0 .. values.count {
        if values[index] == *value {
            return .some(meta.type_info(E).variants[index].name);
        }
    }
    return .none;
};

/// Whether the values of a field are kept out of every log.
pub const is_secret := fn(M: type, $field: meta.FieldInfo) -> b8 {
    return meta.tag_find(field, secret) is .some(_) or queries.is_secret(field.type);
};

/// A field's value as its column holds it. An enum is stored by name, so its variants may move; a value without a name is
/// a mismatch.
pub const value_write := fn(value: *$F) -> Result(queries.Value, queries.Mismatch)
limit depth 8
{
    if meta.generic(F) == Option {
        if let .some(inner) := value {
            return value_write(inner);
        }
        return .value(.null);
    }
    if meta.kind(F) is .enum {
        return .value(.text(enum_name(value).or_error(.mismatch)!));
    }
    if F == char {
        return .value(.integer(value.value()));
    }
    if F == time.Duration {
        return .value(.integer(value.count));
    }
    if meta.kind(F) is .distinct and stored_type(F) == noreturn {
        let base := meta.part_types(F)[0].(*value);
        return value_write(&base);
    }
    return .value(value.to_sql());
};

/// The way back. Text and bytes are copied into `memory`, since the row they stand in goes away.
pub const value_read := fn(
    F: type,
    stored: queries.Value,
    memory: *mut arena.Arena,
) -> Result(F, union { mismatch; out_of_memory; })
limit depth 8
{
    if meta.generic(F) == Option {
        if stored.is_null() {
            return .value(.none);
        }
        return .value(.some(value_read(inner_type(F), stored, memory)!));
    }
    if meta.kind(F) is .enum {
        let written_name := String.from_sql(stored)!;
        // The names and the values stand in the same order, so one pass finds the value, with no scan for each name.
        let values := meta.values(F);
        let variants := meta.type_info(F).variants;
        for index in 0 .. values.count {
            if variants[index].name == written_name {
                return .value(values[index]);
            }
        }
        return .error(.mismatch);
    }
    if F == char {
        return .value(char.from(u32.from_sql(stored)!).or_error(.mismatch)!);
    }
    if F == time.Duration {
        return .value(.{ count = s64.from_sql(stored)! });
    }
    if F == String {
        return .value(String.from_sql(stored)!.copy(memory)!);
    }
    if F == Slice(*u8) {
        return .value(memory.copy(Slice(*u8).from_sql(stored)!)!);
    }
    if meta.kind(F) is .distinct and stored_type(F) == noreturn {
        // A value its predicate refuses is no value of the type, R-154.
        let base := value_read(meta.part_types(F)[0], stored, memory)!;
        return .value(convert.checked(F, base).or_error(.mismatch)!);
    }
    return .value(F.from_sql(stored)!);
};
