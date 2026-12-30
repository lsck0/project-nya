//! What the tables of a database lack against the models, told step by step before anything runs. A difference is one of
//! three: a step that loses nothing and runs, a refusal, which stops the whole plan and says why, or a note. A column
//! the program does not know is a note, since another version of it may still write there, and it is dropped only where
//! the program names it, `StoreOptions.drops`. So is an index.
//!
//! Tables are `strict`, and each column whose field holds less than its class does, a `u8`, a `b8` or an enum, has a
//! `check` called as the column. So no writer, this program's arithmetic among them, leaves a value its field cannot
//! read. Such a rule is replaced where the model changed it, which fails and undoes the whole migration when a row
//! breaks the new one.
//!
//! No step deletes a row, in its own table or through `on delete cascade` in another: they create a table or an index,
//! add, rename or drop a column, a rule or an index, and none of these is a delete to SQLite. Dropping a table is one,
//! foreign keys and all, so what needs a table rebuilt is refused here. A program that rebuilds one itself does it
//! through `Connection.migrate`, which runs with foreign keys off and commits only when every row still finds the one it
//! refers to; `Connection.execute` would empty the tables that refer to it.
scope migration;

const .{ arena, error, io, list, log, text } := scope "std";

const db := scope "std/db";
const model := scope "std/orm/model";
const queries := scope "std/sql";

pub const ChangeKind := enum u8 {
    create_table;
    add_column;
    rename_column;
    drop_column;
    create_index;
    drop_index;
    /// A column's `check`.
    add_rule;
    drop_rule;
    /// The table takes values of any type.
    strict;
    /// The column holds another class of values.
    column_type;
    /// The column may be null and its field may not, or the other way.
    column_null;
    /// The table was made with another default. A note, as the program's inserts name every column.
    column_default;
    /// The key is another column, is several, or gives out deleted keys again.
    key;
    /// The column refers to another table, or to none.
    reference;
    /// No model has the table.
    unknown_table;
    /// The table has a column, an index or a `check` no model knows.
    unknown_column;
    unknown_index;
    unknown_rule;
};

pub const Change := struct {
    kind: ChangeKind;
    table: String;
    /// The column or the index, empty for a whole table.
    name: String = "";
    /// What the database has, empty for nothing.
    found: String = "";
    /// What the model says.
    expected: String = "";
    /// The change in a sentence, and for a refusal what to do about it.
    reason: String;
    /// `.none` for what does not run.
    query: ?queries.Query = .none;
    /// Its values are gone afterwards. Only a drop the program named has it.
    loses_data: b8 = false;
};

/// `todos.due: add the column, null in the rows there`
pub const Change.sentence := fn(change: *Change, memory: *mut arena.Arena) -> Result(String, arena.OutOfMemory) {
    let dot := if change.name.count > 0 { "." } else { "" };
    return f"{change.table}{dot}{change.name}: {change.reason}".copy(memory);
};

/// `todos.due: add the column, integer: alter table "todos" add column "due" integer`
pub const Change.format := fn(
    change: *Change,
    out: *mut io.Writer,
    options: text.Options,
) -> Result(void, error.Error) {
    _ = options;
    out.write(change.table)!;
    if change.name.count > 0 {
        out.write(f".{change.name}")!;
    }
    out.write(f": {change.reason}")!;
    if change.found.count > 0 or change.expected.count > 0 {
        out.write(f" (found {or_nothing(change.found)}, expected {or_nothing(change.expected)})")!;
    }
    if change.loses_data {
        out.write(", its values are lost")!;
    }
    if let .some(query) := &change.query {
        out.write(f": {query.source()}")!;
    }
};

const or_nothing := fn(described: String) -> String {
    return if described.count > 0 { described } else { "nothing" };
};

pub const Migration := struct {
    /// In the order they run.
    steps: Slice(*Change) = .{};
    refusals: Slice(*Change) = .{};
    notes: Slice(*Change) = .{};
};

/// The whole plan as a person reads it before it runs.
pub const Migration.format := fn(
    migration: *Migration,
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    if migration.steps.count + migration.refusals.count + migration.notes.count == 0 {
        return out.write("the tables are as the models say\n");
    }
    for refusal in migration.refusals {
        out.write(f"refused  {*refusal}\n")!;
    }
    for step in migration.steps {
        out.write(f"step     {*step}\n")!;
    }
    for note in migration.notes {
        out.write(f"note     {*note}\n")!;
    }
    if migration.refusals.count > 0 {
        out.write("nothing runs while one is refused\n")!;
    }
};

pub const Migration.log := fn(migration: *Migration) {
    for refusal in migration.refusals {
        log.warn(
            "a table differs from its model",
            .{
                table = refusal.table,
                name = refusal.name,
                found = refusal.found,
                expected = refusal.expected,
                reason = refusal.reason,
            },
        );
    }
    for step in migration.steps {
        let statement := if let .some(query) := &step.query { query.source() } else { "" };
        log.info("a migration step", .{ table = step.table, name = step.name, reason = step.reason, statement });
    }
    let mut differing_count: u64 = 0;
    let mut first_differing: ?*Change = .none;
    for note in migration.notes {
        // It may be that of another store in the same file.
        if note.kind == .unknown_table {
            log.info("a table no model here has", .{ table = note.table, reason = note.reason });
            continue;
        }
        if note.kind == .column_default {
            let differing := .{
                table = note.table,
                column = note.name,
                found = note.found,
                expected = note.expected,
                reason = note.reason,
            };
            log.warn("a table's default is not its model's", differing);
            differing_count += 1;
            if first_differing is .none {
                first_differing = .some(note);
            }
            continue;
        }
        log.warn("a table has more than its model", .{ table = note.table, name = note.name, reason = note.reason });
    }
    // For a crash report, whose reader may wonder at a row. It keeps few notes, so this is one, with the first of them.
    if let .some(first) := first_differing {
        context.live.note_set(
            f"defaults of {first.table}",
            f"{differing_count} differ from the models when opened, {*first}",
        );
    }
};

/// The plan as `Connection.migrate` runs it.
pub const Migration.steps_make := fn(migration: *Migration, memory: *mut arena.Arena) -> Result(db.Plan, db.Error) {
    let mut steps := list.DynamicArray(db.Step).create(memory);
    let mut blocked := list.DynamicArray(String).create(memory);
    for step in migration.steps {
        if let .some(query) := step.query {
            steps.push(.{ name = step.sentence(memory)!, query })!;
        }
    }
    for refusal in migration.refusals {
        blocked.push(refusal.sentence(memory)!)!;
    }
    return .value(.{ steps = steps.items, blocked = blocked.items });
};

// What a database has.

const FoundColumn := struct {
    name: String;
    /// The type as `create table` wrote it.
    declared: String;
    is_nullable: b8;
    /// As `create table` wrote it, `'open'`, empty for none.
    default: String;
    /// Its place in the key, from 1, 0 for none.
    key_place: s64;
};

const FoundIndex := struct {
    name: String;
    columns: Slice(*String);
    is_unique: b8;
    /// It covers all rows, each column in its own order, as every index of a model does.
    is_plain: b8;
};

const FoundReference := struct {
    column: String;
    table: String;
    /// `CASCADE`, `SET NULL`, `NO ACTION`.
    on_delete: String;
};

/// A `constraint "name" check (...)`, its name empty where it has none.
const FoundRule := struct {
    name: String;
    /// What stands between its brackets, as it was written.
    condition: String;
};

const Found := struct {
    columns: Slice(*FoundColumn);
    indexes: Slice(*FoundIndex);
    references: Slice(*FoundReference);
    rules: Slice(*FoundRule);
    is_strict: b8;
    /// The statement that made it holds `autoincrement`, so a deleted row's key is never given out again.
    is_key_kept: b8;
    has_rows: b8;
};

/// The table as it stands, `.none` where there is none. The pragmas are SQLite's own account of it, all its columns.
/// `wanted` is the model's table, which says whether the rows are looked at: only a column to add that no row could have a
/// value for needs to know if there are any.
const found_read := fn(
    connection: db.Connection,
    memory: *mut arena.Arena,
    wanted: *model.Table,
) -> Result(?Found, db.Error) {
    const sql := queries.sql;
    let table := wanted.name;
    let made := connection.query(
        memory,
        sql"select sql from sqlite_schema where type = 'table' and name = {table} collate nocase",
    )!;
    if made.count == 0 {
        return .value(.none);
    }
    let statement := text_of(made.values[0]);

    let mut columns := list.DynamicArray(FoundColumn).create(memory);
    let described := connection.query(
        memory,
        sql"select name, type, \"notnull\", dflt_value, pk from pragma_table_xinfo({table}) order by cid",
    )!;
    for index in 0 .. described.count {
        let row := described.row(index);
        columns.push(
            .{
                name = text_of(row[0]),
                declared = text_of(row[1]),
                is_nullable = number_of(row[2]) == 0,
                default = text_of(row[3]),
                key_place = number_of(row[4]),
            },
        )!;
    }

    let mut references := list.DynamicArray(FoundReference).create(memory);
    let referred := connection.query(
        memory,
        sql"select \"from\", \"table\", on_delete from pragma_foreign_key_list({table}) order by id, seq",
    )!;
    for index in 0 .. referred.count {
        let row := referred.row(index);
        references.push(.{ column = text_of(row[0]), table = text_of(row[1]), on_delete = text_of(row[2]) })!;
    }

    let kept := connection.query(memory, sql"select strict from pragma_table_list({table}) where schema = 'main'")!;
    let mut any_row: b8 = false;
    if rows_are_asked(wanted, columns.items) {
        any_row = row_any(connection, memory, table)!;
    }
    return .value(
        .some(
            .{
                columns = columns.items,
                indexes = indexes_read(connection, memory, table)!,
                references = references.items,
                rules = rules_read(memory, statement)!,
                is_strict = kept.count > 0 and number_of(kept.values[0]) != 0,
                is_key_kept = holds_word(statement, "autoincrement"),
                has_rows = any_row,
            },
        ),
    );
};

/// Only the indexes somebody made; those SQLite makes for `unique` and `primary key` are part of the table.
const indexes_read := fn(
    connection: db.Connection,
    memory: *mut arena.Arena,
    table: String,
) -> Result(Slice(*FoundIndex), db.Error) {
    const sql := queries.sql;
    let mut indexes := list.DynamicArray(FoundIndex).create(memory);
    let made := connection.query(
        memory,
        sql"select name, \"unique\", partial from pragma_index_list({table}) where origin = 'c' order by name",
    )!;
    for index in 0 .. made.count {
        let name := text_of(made.row(index)[0]);
        let mut columns := list.DynamicArray(String).create(memory);
        let mut is_plain := number_of(made.row(index)[2]) == 0;
        let held := connection.query(
            memory,
            sql"select name, \"desc\", coll from pragma_index_xinfo({name}) where key = 1 order by seqno",
        )!;
        for position in 0 .. held.count {
            let column := held.row(position);
            // An expression has no name.
            let is_column := not column[0].is_null() and number_of(column[1]) == 0;
            is_plain = is_plain and is_column and text.equal_ignore_ascii_case(text_of(column[2]), "binary");
            columns.push(text_of(column[0]))!;
        }
        indexes.push(.{ name, columns = columns.items, is_unique = number_of(made.row(index)[1]) != 0, is_plain })!;
    }
    return .value(indexes.items);
};

/// Whether a column of the model is missing in the table that no existing row could have a value for, which is the one
/// refusal whose wording depends on there being rows.
const rows_are_asked := fn(wanted: *model.Table, columns: Slice(*FoundColumn)) -> b8 {
    for column in wanted.columns {
        if column.is_nullable or has_value(column) {
            continue;
        }
        let mut is_found: b8 = false;
        for held in columns {
            if text.equal_ignore_ascii_case(held.name, column.name) {
                is_found = true;
                break;
            }
        }
        if not is_found {
            return true;
        }
    }
    return false;
};

const row_any := fn(connection: db.Connection, memory: *mut arena.Arena, table: String) -> Result(b8, db.Error) {
    let mut builder := queries.Builder.create(memory);
    builder.write("select 1 from ")!;
    builder.write_name(name_checked(table))!;
    builder.write(" limit 1")!;
    return .value(connection.query(memory, builder.finish())!.count > 0);
};

const text_of := fn(value: queries.Value) -> String {
    return switch value {
        case .text(content): { content };
        case _: { "" };
    };
};

const number_of := fn(value: queries.Value) -> s64 {
    return switch value {
        case .integer(number): { number };
        case _: { 0 };
    };
};

/// The word stands in `statement` whatever its case, outside every name and text.
const holds_word := fn(statement: String, word: String) -> b8 {
    let mut at: u64 = 0;
    while let .some(token) := token_after(statement, at) limit none {
        if is_word(statement, token, word) {
            return true;
        }
        at = token.end;
    }
    return false;
};

/// The next token of a statement SQLite itself keeps, `.none` at its end.
const token_after := fn(statement: String, at: u64) -> ?queries.syntax.Token {
    return switch queries.syntax.token_next(statement, at) {
        case .value(token): { if token.kind == .end { .none } else { .some(token) } };
        case .error(_): { .none };
    };
};

const is_word := fn(statement: String, token: queries.syntax.Token, word: String) -> b8 {
    return token.kind == .word and text.equal_ignore_ascii_case(statement[token.start .. token.end], word);
};

/// The checks of a `create table`, which no pragma lists.
const rules_read := fn(memory: *mut arena.Arena, statement: String) -> Result(Slice(*FoundRule), arena.OutOfMemory) {
    let mut rules := list.DynamicArray(FoundRule).create(memory);
    let mut at: u64 = 0;
    while let .some(token) := token_after(statement, at) limit none {
        at = token.end;
        let mut kind := token;
        let mut name: String = "";
        if is_word(statement, token, "constraint") {
            let .some(called) := token_after(statement, at) else {
                break;
            };
            let .some(after) := token_after(statement, called.end) else {
                break;
            };
            let quote_bytes: u64 = if called.kind == .word { 0 } else { 1 };
            name = statement[called.start + quote_bytes .. called.end - quote_bytes];
            kind = after;
        }
        if not is_word(statement, kind, "check") {
            continue;
        }
        let .some(open) := token_after(statement, kind.end) else {
            break;
        };
        let mut depth: u64 = 1;
        at = open.end;
        while let .some(inner) := token_after(statement, at) limit none {
            at = inner.end;
            let symbol := statement[inner.start .. inner.end];
            if symbol == "(" {
                depth += 1;
            }
            if symbol == ")" {
                depth -= 1;
            }
            if depth == 0 {
                rules.push(.{ name, condition = statement[open.end .. inner.start] })!;
                break;
            }
        }
    }
    return .value(rules.items);
};

/// A name of a model, whose check it passed while compiling, or of a table SQLite listed under it.
const name_checked := fn(name: String) -> queries.Name {
    let .value(checked) := queries.name_parse(name) else {
        unreachable("a model's names were checked while compiling");
    };
    return checked;
};

// The plan.

const Planner := struct {
    memory: *mut arena.Arena;
    drops: Slice(*String);
    /// Those of the table being compared, before they are put in their order.
    pending: Change[];
    steps: Change[];
    refusals: Change[];
    notes: Change[];
};

/// Holds the database against `tables`. It only reads. Tables come in an order in which each stands after those it
/// refers to where that is possible; SQLite does not ask for it before a row is written.
pub const plan := fn(
    connection: db.Connection,
    memory: *mut arena.Arena,
    tables: Slice(*model.Table),
    drops: Slice(*String) = .{},
) -> Result(Migration, db.Error) {
    let mut planner: Planner = .{
        memory,
        drops,
        pending = list.DynamicArray(Change).create(memory),
        steps = list.DynamicArray(Change).create(memory),
        refusals = list.DynamicArray(Change).create(memory),
        notes = list.DynamicArray(Change).create(memory),
    };
    for table in tables {
        if let .some(found) := found_read(connection, memory, table)! {
            planner.table_compare(table, &found)!;
        } else {
            planner.table_create(table)!;
        }
    }
    const sql := queries.sql;
    let there := connection.query(
        memory,
        sql"select name from pragma_table_list where schema = 'main' and type = 'table' order by name",
    )!;
    for name in there.values {
        // SQLite's own are called `sqlite_` and are no program's.
        if not text.starts_with(text_of(*name), "sqlite_") {
            planner.table_noted(tables, text_of(*name))!;
        }
    }
    return .value(planner.finish());
};

/// Notes a table no model has.
const Planner.table_noted := fn(
    planner: *mut Planner,
    tables: Slice(*model.Table),
    name: String,
) -> Result(void, arena.OutOfMemory) {
    for table in tables {
        if text.equal_ignore_ascii_case(table.name, name) {
            return .value;
        }
    }
    let reason := "no model here has this table, and it stays as it is; a model that was renamed keeps its rows with `#orm.Model.{ table = ... }`";
    planner.notes.push(.{ kind = .unknown_table, table = name, reason })!;
};

/// The plan from one version of the models to the next with no database at hand, as a test or a review wants it. It
/// takes the table to hold rows.
pub const between := fn(
    memory: *mut arena.Arena,
    old: Slice(*model.Table),
    new: Slice(*model.Table),
    drops: Slice(*String) = .{},
) -> Result(Migration, arena.OutOfMemory) {
    let mut planner: Planner = .{
        memory,
        drops,
        pending = list.DynamicArray(Change).create(memory),
        steps = list.DynamicArray(Change).create(memory),
        refusals = list.DynamicArray(Change).create(memory),
        notes = list.DynamicArray(Change).create(memory),
    };
    for table in new {
        let mut is_there: b8 = false;
        for before in old {
            if text.equal_ignore_ascii_case(before.name, table.name) {
                is_there = true;
                planner.table_compare(table, &found_of(memory, before)!)!;
            }
        }
        if not is_there {
            planner.table_create(table)!;
        }
    }
    for before in old {
        planner.table_noted(new, before.name)!;
    }
    return .value(planner.finish());
};

/// What a database made from `table` has.
const found_of := fn(memory: *mut arena.Arena, table: *model.Table) -> Result(Found, arena.OutOfMemory) {
    let mut columns := list.DynamicArray(FoundColumn).create(memory);
    let mut references := list.DynamicArray(FoundReference).create(memory);
    let mut indexes := list.DynamicArray(FoundIndex).create(memory);
    let mut rules := list.DynamicArray(FoundRule).create(memory);
    for index in 0 .. table.columns.count {
        let column := &table.columns[index];
        if let .some(condition) := rule_written(memory, column)! {
            rules.push(.{ name = column.name, condition = condition.source() })!;
        }
        columns.push(
            .{
                name = column.name,
                declared = column.class.name(),
                is_nullable = column.is_nullable,
                default = default_written(memory, column)!,
                key_place = if index == table.key { 1 } else { 0 },
            },
        )!;
        if let .some(reference) := column.reference {
            references.push(
                .{ column = column.name, table = reference.table, on_delete = action_name(reference.on_delete) },
            )!;
        }
    }
    for index in table.indexes {
        indexes.push(.{ name = index.name, columns = index.columns, is_unique = index.is_unique, is_plain = true })!;
    }
    return .value(
        .{
            columns = columns.items,
            indexes = indexes.items,
            references = references.items,
            rules = rules.items,
            is_strict = true,
            is_key_kept = table.is_key_given,
            has_rows = true,
        },
    );
};

const Planner.finish := fn(planner: *Planner) -> Migration {
    return .{ steps = planner.steps.items, refusals = planner.refusals.items, notes = planner.notes.items };
};

const Planner.refuse := fn(
    planner: *mut Planner,
    kind: ChangeKind,
    table: *model.Table,
    name: String,
    found: String,
    expected: String,
    reason: String,
) -> Result(void, arena.OutOfMemory) {
    planner.refusals.push(.{ kind, table = table.name, name, found, expected, reason = reason.copy(planner.memory)! })!;
};

/// The rule that turns off a dangerous kind of change is in one place: nothing but a step runs, and a step that loses
/// data is made only for a name in `drops`.
const Planner.step := fn(
    planner: *mut Planner,
    kind: ChangeKind,
    table: *model.Table,
    name: String,
    reason: String,
    query: queries.Query,
) -> Result(void, arena.OutOfMemory) {
    planner.pending.push(
        .{
            kind,
            table = table.name,
            name,
            reason = reason.copy(planner.memory)!,
            query = .some(query),
            loses_data = kind == .drop_column,
        },
    )!;
};

/// The order one table's steps run in. SQLite drops no column that an index or a rule still names, a rule holds for the
/// rows as the other steps left them, and an index is made over columns that are there.
const STEP_ORDER: Slice(*ChangeKind) = .{
    .create_table,
    .drop_index,
    .drop_rule,
    .rename_column,
    .add_column,
    .drop_column,
    .add_rule,
    .create_index,
};

const Planner.table_end := fn(planner: *mut Planner) -> Result(void, arena.OutOfMemory) {
    for kind in STEP_ORDER {
        for step in planner.pending.items {
            if step.kind == *kind {
                planner.steps.push(*step)!;
            }
        }
    }
    planner.pending.truncate(0);
};

const action_name := fn(on_delete: model.OnDelete) -> String {
    return switch on_delete {
        case .refuse: { "NO ACTION" };
        case .cascade: { "CASCADE" };
        case .clear: { "SET NULL" };
    };
};

/// Whether the rows there get a value of an added column, and no null.
const has_value := fn(column: *model.Column) -> b8 {
    return switch column.default {
        case .some(default): { not default.is_null() };
        case .none: { false };
    };
};

/// The default as SQLite gives it back, which leaves out the brackets around it, empty for none.
const default_written := fn(memory: *mut arena.Arena, column: *model.Column) -> Result(String, arena.OutOfMemory) {
    if not has_value(column) {
        return .value("");
    }
    let mut builder := queries.Builder.create(memory);
    model.literal_write(&mut builder, column.default.or(.null))!;
    let written := builder.finish().source();
    if text.starts_with(written, "(") and text.ends_with(written, ")") {
        return .value(written[1 .. written.count - 1]);
    }
    return .value(written);
};

/// `"owner" integer not null references "people" ("id") on delete cascade`, for `create table` and `add column`.
const column_write := fn(
    builder: *mut queries.Builder,
    table: *model.Table,
    index: u64,
) -> Result(void, arena.OutOfMemory) {
    let column := &table.columns[index];
    builder.write_name(name_checked(column.name))!;
    switch column.class {
        case .integer: {
            builder.write(" integer")!;
        };
        case .real: {
            builder.write(" real")!;
        };
        case .text: {
            builder.write(" text")!;
        };
        case .blob: {
            builder.write(" blob")!;
        };
    }
    if index == table.key {
        // Without `autoincrement` the key of the last row, once deleted, goes to the next one, and whoever still holds
        // it reads a stranger's row.
        if table.is_key_given {
            builder.write(" primary key autoincrement")!;
        } else {
            builder.write(" primary key not null")!;
        }
        return rule_write(builder, column);
    }
    if not column.is_nullable {
        builder.write(" not null")!;
    }
    if has_value(column) {
        builder.write(" default ")!;
        model.literal_write(builder, column.default.or(.null))!;
    }
    if let .some(reference) := column.reference {
        builder.write(" references ")!;
        builder.write_name(name_checked(reference.table))!;
        builder.write(" (")!;
        builder.write_name(name_checked(reference.column))!;
        builder.write(")")!;
        switch reference.on_delete {
            case .refuse: {};
            case .cascade: {
                builder.write(" on delete cascade")!;
            };
            case .clear: {
                builder.write(" on delete set null")!;
            };
        }
    }
    return rule_write(builder, column);
};

/// ` constraint "stock" check ("stock" between 0 and 255)`
const rule_write := fn(builder: *mut queries.Builder, column: *model.Column) -> Result(void, arena.OutOfMemory) {
    if let .some(condition) := rule_written(builder.memory, column)! {
        builder.write(" constraint ")!;
        builder.write_name(name_checked(column.name))!;
        builder.write(" check (")!;
        builder.append(&condition)!;
        builder.write(")")!;
    }
};

/// What a value of the column must be beyond its class, `.none` for anything. A null is no breach of a `check`.
const rule_written := fn(memory: *mut arena.Arena, column: *model.Column) -> Result(?queries.Query, arena.OutOfMemory) {
    let mut builder := queries.Builder.create(memory);
    let name := name_checked(column.name);
    switch column.rule {
        case .any: {
            return .value(.none);
        };
        case .range(range): {
            range_write(&mut builder, name, range.low, range.high)!;
        };
        case .character: {
            // Between the two lie the surrogates.
            range_write(&mut builder, name, 0, 0xD7FF)!;
            builder.write(" or ")!;
            range_write(&mut builder, name, 0xE000, 0x10FFFF)!;
        };
        case .choices(choices): {
            builder.write_name(name)!;
            builder.write(" in (")!;
            for index in 0 .. choices.count {
                if index > 0 {
                    builder.write(", ")!;
                }
                model.literal_write(&mut builder, .text(choices[index]))!;
            }
            builder.write(")")!;
        };
    }
    return .value(.some(builder.finish()));
};

const range_write := fn(
    builder: *mut queries.Builder,
    name: queries.Name,
    low: s64,
    high: s64,
) -> Result(void, arena.OutOfMemory) {
    builder.write_name(name)!;
    builder.write(" between ")!;
    model.literal_write(builder, .integer(low))!;
    builder.write(" and ")!;
    model.literal_write(builder, .integer(high))!;
};

const Planner.table_create := fn(planner: *mut Planner, table: *model.Table) -> Result(void, arena.OutOfMemory) {
    let mut builder := queries.Builder.create(planner.memory);
    builder.write("create table ")!;
    builder.write_name(name_checked(table.name))!;
    builder.write(" (")!;
    for index in 0 .. table.columns.count {
        if index > 0 {
            builder.write(", ")!;
        }
        column_write(&mut builder, table, index)!;
    }
    builder.write(") strict")!;
    planner.step(.create_table, table, "", "create the table", builder.finish())!;
    for index in table.indexes {
        planner.index_create(table, index)!;
    }
    planner.table_end()!;
};

const Planner.index_create := fn(
    planner: *mut Planner,
    table: *model.Table,
    index: *model.TableIndex,
) -> Result(void, arena.OutOfMemory) {
    let mut builder := queries.Builder.create(planner.memory);
    if index.is_unique {
        builder.write("create unique index ")!;
    } else {
        builder.write("create index ")!;
    }
    builder.write_name(name_checked(index.name))!;
    builder.write(" on ")!;
    builder.write_name(name_checked(table.name))!;
    builder.write(" (")!;
    for position in 0 .. index.columns.count {
        if position > 0 {
            builder.write(", ")!;
        }
        builder.write_name(name_checked(index.columns[position]))!;
    }
    builder.write(")")!;
    let reason := if index.is_unique { "add the rule, which fails where two rows break it" } else { "add the index" };
    planner.step(.create_index, table, index.name, reason, builder.finish())!;
};

const found_column := fn(found: *Found, name: String) -> ?*FoundColumn {
    for column in found.columns {
        if text.equal_ignore_ascii_case(column.name, name) {
            return .some(column);
        }
    }
    return .none;
};

/// A column of the database and the field that has it now.
const Kept := struct {
    held: String;
    name: String;
};

const Planner.table_compare := fn(
    planner: *mut Planner,
    table: *model.Table,
    found: *Found,
) -> Result(void, arena.OutOfMemory) {
    if not found.is_strict {
        let reason := "it takes a value of any type into any column; rebuild the table as `strict` in a `Connection.migrate` of your own";
        planner.refuse(.strict, table, "", "any type", "strict", reason)!;
    }
    planner.key_compare(table, found)!;
    let mut kept := list.DynamicArray(Kept).create(planner.memory);
    for index in 0 .. table.columns.count {
        let column := &table.columns[index];
        if let .some(held) := found_column(found, column.name) {
            planner.column_compare(table, column, held, found)!;
            planner.rule_compare(table, column, held, found)!;
            kept.push(.{ held = held.name, name = column.name })!;
            continue;
        }
        if index == table.key {
            continue;
        }
        if column.renamed_from.count > 0 {
            if let .some(held) := found_column(found, column.renamed_from) {
                planner.column_rename(table, column, held)!;
                planner.column_compare(table, column, held, found)!;
                planner.rule_compare(table, column, held, found)!;
                kept.push(.{ held = held.name, name = column.name })!;
                continue;
            }
        }
        planner.column_add(table, index, found)!;
    }
    for held in found.columns {
        if name_kept(kept.items, held.name) is .none {
            planner.column_unknown(table, held, found)!;
        }
    }
    for rule in found.rules {
        if found_column(found, rule.name) is .none {
            planner.notes.push(
                .{
                    kind = .unknown_rule,
                    table = table.name,
                    name = rule.name,
                    found = rule.condition,
                    reason = "no model knows this `check`, and it goes on refusing rows",
                },
            )!;
        }
    }
    planner.indexes_compare(table, found, kept.items)!;
    planner.table_end()!;
};

/// What the column `held` is called now, `.none` where no field has it.
const name_kept := fn(kept: Slice(*Kept), held: String) -> ?String {
    for pair in kept {
        if text.equal_ignore_ascii_case(pair.held, held) {
            return .some(pair.name);
        }
    }
    return .none;
};

const found_rule := fn(found: *Found, name: String) -> ?*FoundRule {
    for rule in found.rules {
        if text.equal_ignore_ascii_case(rule.name, name) {
            return .some(rule);
        }
    }
    return .none;
};

/// SQLite changes no `check`, so another one takes its place.
const Planner.rule_compare := fn(
    planner: *mut Planner,
    table: *model.Table,
    column: *model.Column,
    held: *FoundColumn,
    found: *Found,
) -> Result(void, arena.OutOfMemory) {
    let wanted := rule_written(planner.memory, column)!;
    let is_renamed := not text.equal_ignore_ascii_case(held.name, column.name);
    if let .some(rule) := found_rule(found, held.name) {
        if let .some(condition) := &wanted and not is_renamed and rule.condition == condition.source() {
            return .value;
        }
        planner.rule_drop(table, held.name)!;
    }
    if wanted is .none {
        return .value;
    }
    let mut builder := queries.Builder.create(planner.memory);
    builder.write("alter table ")!;
    builder.write_name(name_checked(table.name))!;
    builder.write(" add")!;
    rule_write(&mut builder, column)!;
    let reason := "add the rule its field has, which fails where a row breaks it";
    planner.step(.add_rule, table, column.name, reason, builder.finish())!;
};

/// `name` is that of a column of the model or of one that is dropped, so it has a name's letters.
const Planner.rule_drop := fn(
    planner: *mut Planner,
    table: *model.Table,
    name: String,
) -> Result(void, arena.OutOfMemory) {
    let mut builder := queries.Builder.create(planner.memory);
    builder.write("alter table ")!;
    builder.write_name(name_checked(table.name))!;
    builder.write(" drop constraint ")!;
    builder.write_name(name_checked(name))!;
    planner.step(.drop_rule, table, name, "drop the rule of the column", builder.finish())!;
};

const Planner.key_compare := fn(
    planner: *mut Planner,
    table: *model.Table,
    found: *Found,
) -> Result(void, arena.OutOfMemory) {
    let mut key := text.Buffer.create(planner.memory);
    let mut count: u64 = 0;
    for column in found.columns {
        if column.key_place > 0 {
            if count > 0 {
                key.write(", ")!;
            }
            key.write(column.name)!;
            count += 1;
        }
    }
    let name := table.columns[table.key].name;
    if count != 1 or not text.equal_ignore_ascii_case(key.view(), name) {
        let reason := "SQLite does not change a table's key; rebuild the table in a `Connection.migrate` of your own";
        planner.refuse(.key, table, name, key.view(), name, reason)!;
        return .value;
    }
    if table.is_key_given and not found.is_key_kept {
        let reason := "the key of a deleted row would be given out again; rebuild the table in a `Connection.migrate` of your own";
        planner.refuse(.key, table, name, "integer primary key", "integer primary key autoincrement", reason)!;
    }
};

/// SQLite's rule for a declared type, its column affinity. `.none` for `numeric`, which no model declares.
const class_declared := fn(declared: String) -> ?model.Class {
    if holds_part(declared, "int") {
        return .some(.integer);
    }
    if holds_part(declared, "char") or holds_part(declared, "clob") or holds_part(declared, "text") {
        return .some(.text);
    }
    if declared.count == 0 or holds_part(declared, "blob") {
        return .some(.blob);
    }
    if holds_part(declared, "real") or holds_part(declared, "floa") or holds_part(declared, "doub") {
        return .some(.real);
    }
    return .none;
};

const holds_part := fn(content: String, part: String) -> b8 {
    let bytes := content.bytes();
    let wanted := part.bytes();
    let mut start: u64 = 0;
    while start + wanted.count <= bytes.count limit none {
        let mut matched: u64 = 0;
        while matched < wanted.count and text.to_ascii_lower(bytes[start + matched]) == wanted[matched] limit none {
            matched += 1;
        }
        if matched == wanted.count {
            return true;
        }
        start += 1;
    }
    return false;
};

const Planner.column_compare := fn(
    planner: *mut Planner,
    table: *model.Table,
    column: *model.Column,
    held: *FoundColumn,
    found: *Found,
) -> Result(void, arena.OutOfMemory) {
    let is_class := if let .some(class) := class_declared(held.declared) { class == column.class } else { false };
    if not is_class {
        let reason := "a value may not survive the change of its type; add a field beside it and convert in a `Connection.migrate` of your own";
        planner.refuse(.column_type, table, column.name, held.declared, column.class.name(), reason)!;
    }
    if held.key_place > 0 {
        return .value;
    }
    if held.is_nullable != column.is_nullable {
        let reason := if column.is_nullable {
            "the column refuses the `.none` its field may hold; make the field no `?T`, or rebuild the table in a `Connection.migrate`"
        } else {
            "rows may hold null here and the field may not; make it a `?T`, or rebuild the table in a `Connection.migrate`"
        };
        let of_found := if held.is_nullable { "may be null" } else { "never null" };
        let of_field := if column.is_nullable { "may be null" } else { "never null" };
        planner.refuse(.column_null, table, column.name, of_found, of_field, reason)!;
    }

    let wanted_default := default_written(planner.memory, column)!;
    let held_default := if text.equal_ignore_ascii_case(held.default, "null") { "" } else { held.default };
    if held_default != wanted_default {
        let reason := if column.is_secret {
            "the field became a secret, and the table still shows the default it was made with; only a table the program rebuilds loses it"
        } else {
            "the table keeps the default it was made with; inserts of this program write the model's, and other SQL that leaves the column out gets the table's until the program rebuilds it"
        };
        planner.notes.push(
            .{
                kind = .column_default,
                table = table.name,
                name = column.name,
                // What was no secret when the table was made may be one now.
                found = if column.is_secret { "a default" } else { held_default },
                expected = wanted_default,
                reason,
            },
        )!;
    }

    let mut refers: String = "";
    for reference in found.references {
        if text.equal_ignore_ascii_case(reference.column, held.name) {
            refers = f"{reference.table} on delete {reference.on_delete}".copy(planner.memory)!;
        }
    }
    let mut wanted: String = "";
    if let .some(reference) := column.reference {
        wanted = f"{reference.table} on delete {action_name(reference.on_delete)}".copy(planner.memory)!;
    }
    // `restrict` refuses as `no action` does, only sooner.
    let is_same := text.equal_ignore_ascii_case(refers, wanted)
        or (text.ends_with(refers, "RESTRICT") and text.ends_with(wanted, "NO ACTION"));
    if not is_same {
        let reason := "SQLite does not change what a column refers to; rebuild the table in a `Connection.migrate` of your own";
        planner.refuse(.reference, table, column.name, refers, wanted, reason)!;
    }
};

const Planner.column_rename := fn(
    planner: *mut Planner,
    table: *model.Table,
    column: *model.Column,
    held: *FoundColumn,
) -> Result(void, arena.OutOfMemory) {
    let mut builder := queries.Builder.create(planner.memory);
    builder.write("alter table ")!;
    builder.write_name(name_checked(table.name))!;
    builder.write(" rename column ")!;
    builder.write_name(name_checked(column.renamed_from))!;
    builder.write(" to ")!;
    builder.write_name(name_checked(column.name))!;
    planner.step(.rename_column, table, column.name, f"rename it from `{held.name}`", builder.finish())!;
};

const Planner.column_add := fn(
    planner: *mut Planner,
    table: *model.Table,
    index: u64,
    found: *Found,
) -> Result(void, arena.OutOfMemory) {
    let column := &table.columns[index];
    if not column.is_nullable and not has_value(column) {
        let reason := if column.is_secret {
            "a secret's default is kept out of the database, so the rows there have no value for it; make the field a `?T`"
        } else if found.has_rows {
            "the rows there have no value for it; give the field a default or make it a `?T`"
        } else {
            "SQLite adds no column without a default that is never null; give the field one, or drop the empty table"
        };
        planner.refuse(.add_column, table, column.name, "", column.class.name(), reason)!;
        return .value;
    }
    // SQLite refuses to add a reference with a default, since the rows there would refer to a row nobody chose.
    if column.reference is .some(_) and has_value(column) {
        let reason := "the rows there would all refer to one row nobody chose; let its default be `.none`";
        planner.refuse(.add_column, table, column.name, "", column.class.name(), reason)!;
        return .value;
    }
    let mut builder := queries.Builder.create(planner.memory);
    builder.write("alter table ")!;
    builder.write_name(name_checked(table.name))!;
    builder.write(" add column ")!;
    column_write(&mut builder, table, index)!;
    planner.step(
        .add_column,
        table,
        column.name,
        if has_value(
            column,
        ) { "add the column, its default in the rows there" } else { "add the column, null in the rows there" },
        builder.finish(),
    )!;
};

/// Whether the program agrees to lose this column or index, `"table.name"` in `drops`. The parts are compared where they
/// stand, so nothing is formatted to ask.
const Planner.is_dropped := fn(planner: *Planner, table: *model.Table, name: String) -> b8 {
    let dot := table.name.count;
    let total := dot + 1 + name.count;
    for drop in planner.drops {
        if drop.count != total {
            continue;
        }
        let key := *drop;
        let is_table := text.equal_ignore_ascii_case(key[0 .. dot], table.name);
        if is_table and key[dot .. dot + 1] == "." and text.equal_ignore_ascii_case(key[dot + 1 .. total], name) {
            return true;
        }
    }
    return false;
};

const Planner.column_unknown := fn(
    planner: *mut Planner,
    table: *model.Table,
    held: *FoundColumn,
    found: *Found,
) -> Result(void, arena.OutOfMemory) {
    if planner.is_dropped(table, held.name) {
        let mut builder := queries.Builder.create(planner.memory);
        builder.write("alter table ")!;
        builder.write_name(name_checked(table.name))!;
        builder.write(" drop column ")!;
        // A name SQLite listed may hold anything, so it is held to a name's letters like every other.
        let .value(name) := queries.name_parse(held.name) else {
            let reason := "its name holds more than letters, digits and `_`, so it is dropped by hand";
            planner.refuse(.drop_column, table, held.name, held.declared, "", reason)!;
            return .value;
        };
        builder.write_name(name)!;
        if found_rule(found, held.name) is .some(_) {
            planner.rule_drop(table, held.name)!;
        }
        planner.step(.drop_column, table, held.name, "drop the column, as `drops` says", builder.finish())!;
        return .value;
    }
    if not held.is_nullable and held.default.count == 0 and held.key_place == 0 {
        let reason := "the program does not know this column and it takes no null, so every insert would fail";
        planner.refuse(.unknown_column, table, held.name, held.declared, "", reason)!;
        return .value;
    }
    planner.notes.push(
        .{
            kind = .unknown_column,
            table = table.name,
            name = held.name,
            found = held.declared,
            reason = "the program does not know this column and leaves it alone; `drops` removes it",
        },
    )!;
};

const Planner.indexes_compare := fn(
    planner: *mut Planner,
    table: *model.Table,
    found: *Found,
    kept: Slice(*Kept),
) -> Result(void, arena.OutOfMemory) {
    for index in table.indexes {
        let mut is_taken: b8 = false;
        for held in found.indexes {
            if text.equal_ignore_ascii_case(held.name, index.name) {
                let is_going := planner.is_index_ours(table, held) or planner.loses_column(table, held, kept);
                is_taken = index_equals(held, index, kept) or not is_going;
            }
        }
        if not is_taken {
            planner.index_create(table, index)!;
        }
    }
    for held in found.indexes {
        let mut is_named: b8 = false;
        let mut is_same: b8 = false;
        let mut is_rule: b8 = false;
        // A renamed column takes its index along, under the old name.
        let mut is_left_over: b8 = false;
        for index in table.indexes {
            let has_columns := index_equals(held, index, kept);
            if text.equal_ignore_ascii_case(held.name, index.name) {
                is_named = true;
                is_same = has_columns;
                is_rule = index.is_unique;
            } else {
                is_left_over = is_left_over or (has_columns and is_name_old(table, held, index));
            }
        }
        if is_same {
            continue;
        }
        if is_named and planner.is_index_ours(table, held) {
            planner.index_drop(table, held, "make the index anew, over its columns of today")!;
        } else if is_left_over {
            planner.index_drop(table, held, "drop the index, which its renamed column has under a new name")!;
        } else if planner.loses_column(table, held, kept) {
            planner.index_drop(table, held, "drop the index, which covers a dropped column")!;
        } else if planner.is_dropped(table, held.name) {
            planner.index_drop(table, held, "drop the index, as `drops` says")!;
        } else if is_named and is_rule {
            let reason := "an index somebody made has the name of this rule and lets rows through that break it; `drops` removes it, and the rule takes its place";
            planner.refuse(.unknown_index, table, held.name, index_kind(held), "a unique index over all rows", reason)!;
        } else {
            planner.notes.push(
                .{
                    kind = .unknown_index,
                    table = table.name,
                    name = held.name,
                    found = index_kind(held),
                    reason = if is_named {
                        "an index somebody made has the name of the model's, which is not made; `drops` removes it, and the model's takes its place"
                    } else if held.is_unique {
                        "no model has this index, and it goes on refusing rows; `drops` removes it"
                    } else {
                        "no model has this index, and every write keeps it up; `drops` removes it"
                    },
                },
            )!;
        }
    }
};

/// Whether the index covers a column that this plan drops, and so goes with it.
const Planner.loses_column := fn(planner: *Planner, table: *model.Table, held: *FoundIndex, kept: Slice(*Kept)) -> b8 {
    for column in held.columns {
        if name_kept(kept, *column) is .none and planner.is_dropped(table, *column) {
            return true;
        }
    }
    return false;
};

const index_kind := fn(held: *FoundIndex) -> String {
    if held.is_plain {
        return if held.is_unique { "a unique index" } else { "an index" };
    }
    return if held.is_unique {
        "a unique index over some rows, an expression, or in an order of its own"
    } else {
        "an index over some rows, an expression, or in an order of its own"
    };
};

/// Whether the index with the name of a model's may be replaced: a migration made it, or the program gives it up. A
/// migration makes only plain ones.
const Planner.is_index_ours := fn(planner: *Planner, table: *model.Table, held: *FoundIndex) -> b8 {
    return held.is_plain or planner.is_dropped(table, held.name);
};

/// Whether `held` is what a migration called `index` while its one column had its old name.
const is_name_old := fn(table: *model.Table, held: *FoundIndex, index: *model.TableIndex) -> b8 {
    if held.columns.count != 1 or text.equal_ignore_ascii_case(held.columns[0], index.columns[0]) {
        return false;
    }
    return text.equal_ignore_ascii_case(held.name, model.index_name(table.name, held.columns[0], index.is_unique));
};

/// Whether the index covers what `index` says, by the names its columns have now.
const index_equals := fn(held: *FoundIndex, index: *model.TableIndex, kept: Slice(*Kept)) -> b8 {
    if not held.is_plain or held.is_unique != index.is_unique or held.columns.count != index.columns.count {
        return false;
    }
    for position in 0 .. index.columns.count {
        let .some(name) := name_kept(kept, held.columns[position]) else {
            return false;
        };
        if not text.equal_ignore_ascii_case(name, index.columns[position]) {
            return false;
        }
    }
    return true;
};

const Planner.index_drop := fn(
    planner: *mut Planner,
    table: *model.Table,
    held: *FoundIndex,
    reason: String,
) -> Result(void, arena.OutOfMemory) {
    let .value(name) := queries.name_parse(held.name) else {
        let by_hand := "its name holds more than letters, digits and `_`, so it is dropped by hand";
        planner.refuse(.drop_index, table, held.name, held.name, "", by_hand)!;
        return .value;
    };
    let mut builder := queries.Builder.create(planner.memory);
    builder.write("drop index ")!;
    builder.write_name(name)!;
    planner.step(.drop_index, table, held.name, reason, builder.finish())!;
};
