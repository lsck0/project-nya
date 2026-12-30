//! Database models as plain structs, R-174. A struct is the model, its fields are the columns, and everything else is
//! derived from it while compiling: the table, the statements, the checks on `sql"..."` and the migrations.
//!
//! ```nya
//! #orm.Model.{ table = "people" }
//! const Person := struct {
//!     id: orm.Id(Person) = 0;
//!     name: String;
//! };
//!
//! #orm.Model.{ table = "todos" }
//! const Todo := struct {
//!     id: orm.Id(Todo) = 0;
//!     owner: orm.Id(Person);
//!     title: String;
//! };
//!
//! const .{ sql, Store } := scope "std/orm/schema"(.{ models = .{ Person, Todo } });
//!
//! let store := Store.open(connection)!;
//! let mut todo := Todo.{ owner = person.id, title = "water the plants" };
//! store.todos.insert(&mut todo)!;
//! let rows := store.all(memory, sql"select t.id, p.name from todos t join people p on p.id = t.owner")!;
//! ```
//!
//! What can be seen of it: each table of an open store stands in `context.live` with the rows it read and wrote and its
//! last failure, each call is a span, R-134, the statement below it another with its text, plan and time in
//! `Database.records`, `f"{orm.describe(Todo)}"` prints a table, and a migration is a value printed before it runs.
//! No bound value is in any of them where its field or type is `#secret`.
scope orm;

const .{ arena, convert, iter, list, live, log, map, math, meta, time } := scope "std";

const db := scope "std/db";
const migration := scope "std/orm/migration";
const model := scope "std/orm/model";
const queries := scope "std/sql";

pub const Id := model.Id;
pub const Model := model.Model;
pub const Key := model.Key;
pub const Unique := model.Unique;
pub const Index := model.Index;
pub const References := model.References;
pub const OnDelete := model.OnDelete;
pub const CreatedAt := model.CreatedAt;
pub const UpdatedAt := model.UpdatedAt;
pub const Renamed := model.Renamed;
pub const Skip := model.Skip;
pub const Version := model.Version;
pub const Stored := model.Stored;
pub const KeyOf := model.KeyOf;
pub const describe := model.describe;

pub const Migration := migration.Migration;
pub const Change := migration.Change;

/// A row and its type do not fit: a stored value that the type of its field refuses, an enum's number without a name, or
/// fields that the type's `requires` refuses together.
pub const Unreadable := struct {
    /// The table, or the row's type for a query of its own.
    table: String;
    /// Empty where each field fits and all of them together do not.
    column: String;
    /// Its place in the answer, from 0.
    row: u64 = 0;
    /// The row's key, `.none` for a query of its own. A text of it lives in the memory the rows were read into.
    key: ?queries.Parameter = .none;
};

pub const Error := union {
    // Those of `db.Error` by the same names, so a transaction's body returns either.
    not_found: db.Failure;
    refused: db.Failure;
    busy: db.Failure;
    wrong_key: db.Failure;
    corrupt: db.Failure;
    disk_full: db.Failure;
    failed_io: db.Failure;
    constraint: db.Constraint;
    stopped: db.Failure;
    invalid: db.Failure;
    out_of_memory;
    /// No row has that key.
    missing;
    /// Another writer changed the row since it was loaded, and nothing was written. Load it again.
    stale;
    unreadable: Unreadable;
    /// The key is empty, or 0 where the program gives it out.
    key_missing;
    /// More rows than `ROWS_MAX`, or a filter of more parts than it holds. Never a cut answer.
    too_many;
    /// `delete_where` with a filter that holds for every row.
    refused_every;
    /// The tables differ from the models in a way no migration runs by itself: the first reason. The log has them all.
    drifted: String;
    /// After a migration this row would refer to one that is not there, so all of it was undone. The log has more.
    orphaned: db.Orphaned;
};

/// The most rows one call gives. A page of them is `take` and a `where` past the last key.
pub const ROWS_MAX: u64 = 100000;

/// The rows a list has room for before the first one arrives, and the most a `take` reserves up front.
const ROWS_FIRST: u64 = 64;
const ROWS_RESERVE_MAX: u64 = 1024;

const READ: u64 = 0;
const WRITTEN: u64 = 1;
const STATEMENTS: u64 = 2;
const TABLE: live.Kind = .{
    name = "table",
    numbers = .{ .{ name = "rows read" }, .{ name = "rows written" }, .{ name = "statements" } },
};

/// The rows of one model over a connection, a copyable handle for its thread.
pub const Table := struct(M: type) {
    connection: db.Connection;
    /// The default, which is not listed, but for a store's.
    object: live.Object = .{};
};

/// One model's table without a store: nothing is migrated and nothing needs closing.
pub const Table.bind := fn(M: type, connection: db.Connection) -> Table(M) {
    return .{ connection };
};

/// The table as `Store.open` makes it, listed until `close`.
pub const Table.open := fn(M: type, connection: db.Connection, site: meta.Location) -> Table(M) {
    return .{ connection, object = context.live.open(&TABLE, model.table_name_of(M), site) };
};

#resource.Release
pub const Table.close := fn(table: Table($M)) {
    context.live.close(table.object);
};

/// Gives `result` back and keeps its failure beside the table.
const Table.watched := fn(table: Table($M), result: Result($T, Error)) -> Result(T, Error) {
    if let .error(failure) := result {
        context.live.failed(table.object, f"{failure}");
    }
    return result;
};


const parameter := fn(M: type, $field: meta.FieldInfo, value: *$F) -> Result(queries.Parameter, Error) {
    let .value(stored) := model.value_write(value) else {
        log.warn("a value has no column form", .{ table = model.table_name_of(M), column = field.name });
        return .error(.unreadable(.{ table = model.table_name_of(M), column = field.name }));
    };
    return .value(.{ value = stored, is_secret = model.is_secret(M, field) });
};

/// A value as a column of its type holds it, an enum by its name, for a statement a program builds itself:
/// `builder.bind_parameter(orm.bound(State.pending)!)!`. An enum's number without a name is a mismatch.
pub const bound := fn(value: $T) -> Result(queries.Parameter, queries.Mismatch) {
    return .value(.{ value = model.value_write(&value)!, is_secret = queries.is_secret(T) });
};

const is_column := fn(M: type, $field: meta.FieldInfo) -> b8 {
    return meta.tag_find(field, Skip) is .none;
};

/// The field `field` names.
const field_at := fn(M: type, $field: meta.Field(M)) -> meta.FieldInfo {
    return meta.fields(M)[meta.enum_value(field)];
};

/// What a condition on `field` is given, `T` for a `?T`.
pub const ValueOf := fn(M: type, $field: meta.Field(M)) -> type {
    return model.inner_type(field_at(M, field).type);
};

const key_field := fn(M: type) -> meta.FieldInfo {
    const DESCRIBED := describe(M);
    for field in meta.fields(M) {
        if field.name == DESCRIBED.columns[DESCRIBED.key].name {
            return *field;
        }
    }
    unreachable("a described model has its key");
};

const key_name := fn(M: type) -> queries.Name {
    return queries.name(key_field(M).name);
};

const key_value := fn(row: *$M) -> KeyOf(M) {
    return meta.field_get(*row, key_field(M));
};

/// Whether the program left the key out, 0 or the empty text.
const is_key_empty := fn(key: *$K) -> b8 {
    return switch model.value_write(key) {
        case .value(.integer(number)): { number == 0 };
        case .value(.text(name)): { name.count == 0 };
        case _: { false };
    };
};

// Rows.

/// `select "id", "title" from "todos"`, every column by name, so one the model does not have never shifts a row.
const select_write := fn(M: type, builder: *mut queries.Builder) -> Result(void, Error) {
    builder.write("select ")!;
    let mut is_first: b8 = true;
    unroll for field in meta.fields(M) {
        if not is_column(M, field) {
            continue;
        }
        if not is_first {
            builder.write(", ")!;
        }
        is_first = false;
        builder.write_name(queries.name(field.name))!;
    }
    builder.write(" from ")!;
    builder.write_name(queries.name(model.table_name(M)))!;
};

/// The parts are read before there is a row, since a type's `requires` holds for all of them together.
const row_read := fn(Row: type, row: db.Row, place: u64, memory: *mut arena.Arena) -> Result(Row, Error) {
    const PARTS := convert.Parts(Row);
    let mut parts := meta.unwritten(PARTS);
    let mut position: u64 = 0;
    unroll for (index, field) in meta.fields(Row) |> iter.enumerate() {
        if not is_column(Row, field) {
            // The model's check saw to it that there is one.
            if let .some(value) := meta.field_default(field) {
                meta.field_set(&mut parts, meta.fields(PARTS)[index], value);
            }
            continue;
        }
        switch model.value_read(field.type, row.value(position), memory) {
            case .value(value): {
                meta.field_set(&mut parts, meta.fields(PARTS)[index], value);
            };
            case .error(.out_of_memory): {
                return .error(.out_of_memory);
            };
            case .error(.mismatch): {
                return row_refused(Row, row, place, field.name, memory);
            };
        }
        position += 1;
    }
    let .some(made) := convert.checked(Row, parts) else {
        return row_refused(Row, row, place, "", memory);
    };
    return .value(made);
};

/// The value itself may be a secret or a megabyte, so only its place is told.
const row_refused := fn(
    Row: type,
    row: db.Row,
    place: u64,
    column: String,
    memory: *mut arena.Arena,
) -> Result(noreturn, Error) {
    const KEY := model.key_position(Row);
    let mut refused: Unreadable = .{ table = model.type_name_of(Row), column, row = place };
    if let .some(position) := KEY {
        refused.table = model.table_name_of(Row);
        let value := switch row.value(position) {
            case .text(name): { queries.Value.text(name.copy(memory)!) };
            case other: { other };
        };
        refused.key = .some(.{ value, is_secret = model.is_key_secret(Row) });
    }
    log.warn(
        "a stored row does not fit its type",
        .{ table = refused.table, column, row = place, key = f"{refused.key.or(.{})}" },
    );
    return .error(.unreadable(refused));
};

/// Every row of `query`, `too_many` past `ROWS_MAX`. What a statement wrote is written, so its rows have no such bound.
/// A statement that gives more rows than `ROWS_MAX` has had that many decoded into `memory` when `too_many` is told.
pub const rows_read := fn(
    Row: type,
    connection: db.Connection,
    object: live.Object,
    memory: *mut arena.Arena,
    query: queries.Query,
    is_write: b8 = false,
    rows_expected: u64 = ROWS_FIRST,
) -> Result(Slice(*Row), Error) {
    return rows_read_listed(Row, connection, object, memory, memory, query, is_write, rows_expected);
};

/// The rows go into a list that lives in `list_memory`, the text they hold into `memory`.
const rows_read_listed := fn(
    Row: type,
    connection: db.Connection,
    object: live.Object,
    memory: *mut arena.Arena,
    list_memory: *mut arena.Arena,
    query: queries.Query,
    is_write: b8,
    rows_expected: u64,
) -> Result(Slice(*Row), Error) {
    let mut rows := list.DynamicArray(Row).create(list_memory);
    rows.reserve(math.min(rows_expected, ROWS_RESERVE_MAX))!;
    rows_each(
        connection,
        object,
        query,
        is_write,
        fn[mut rows, memory](row: db.Row, place: u64) -> Result(void, Error) {
            rows.push(row_read(Row, row, place, memory)!)!;
        },
    )!;
    return .value(rows.items);
};

const rows_each := fn(
    connection: db.Connection,
    object: live.Object,
    query: queries.Query,
    is_write: b8,
    $body: fn(row: db.Row, place: u64) -> Result(void, Error),
) -> Result(void, Error) {
    let mut statement := connection.statement(query)!;
    defer statement.close();
    context.live.add(object, STATEMENTS, 1);
    let mut place: u64 = 0;
    // One count for the rows read, however the loop ends: every `add` is an atomic step on a slot all threads share.
    defer context.live.add(object, READ, place);
    let mut unread: ?Error = .none;
    while let .some(row) := statement.next()! limit none {
        if unread is .some(_) {
            continue;
        }
        if place == ROWS_MAX and not is_write {
            log.warn("a query gave too many rows", .{ rows_max = ROWS_MAX, statement = query.source() });
            return .error(.too_many);
        }
        if let .error(failure) := body(row, place) {
            if not is_write {
                return .error(failure);
            }
            // The statement goes on to its end, where SQLite commits it.
            unread = .some(failure);
            continue;
        }
        place += 1;
    }
    if let .some(failure) := unread {
        return written_unread(query, failure);
    }
};

/// The caller gets an error, so only this says that a second try would write a second time.
const written_unread := fn(query: queries.Query, failure: Error) -> Result(noreturn, Error) {
    log.warn(
        "a statement wrote, and the rows it gave were not read",
        .{ statement = query.source(), reason = f"{failure}" },
    );
    return .error(failure);
};

/// The first row. A statement that writes goes on to its end, where SQLite commits it, since a commit that fails, on a
/// full disk or a deferred foreign key, is told there and not beside the row.
pub const row_first := fn(
    Row: type,
    connection: db.Connection,
    object: live.Object,
    memory: *mut arena.Arena,
    query: queries.Query,
    is_write: b8 = false,
) -> Result(?Row, Error) {
    let mut statement := connection.statement(query)!;
    defer statement.close();
    context.live.add(object, STATEMENTS, 1);
    let .some(row) := statement.next()! else {
        return .value(.none);
    };
    context.live.add(object, READ, 1);
    // Read before the next row ends this one, and answered only once the write stands.
    let first := row_read(Row, row, 0, memory);
    if is_write {
        while statement.next()! is .some(_) limit none {}
        if let .error(failure) := first {
            return written_unread(query, failure);
        }
    }
    return .value(.some(first!));
};

pub const write_run := fn(
    connection: db.Connection,
    object: live.Object,
    query: queries.Query,
) -> Result(db.Changed, Error) {
    let changed := connection.execute(query)!;
    context.live.add(object, STATEMENTS, 1);
    context.live.add(object, WRITTEN, changed.rows);
    return .value(changed);
};

/// ` where "id" = ?`
const key_write := fn(M: type, builder: *mut queries.Builder) -> Result(void, Error) {
    builder.write(" where ")!;
    builder.write_name(key_name(M))!;
    builder.write(" = ?")!;
};

/// The statements that depend on the model alone are written once while compiling, as an `sql"..."` is, so a run binds
/// its values and nothing else. The compiler's memory holds the text for as long as the program runs.
const text_compiled := fn(builder: *queries.Builder) -> String {
    let query := builder.finish();
    return query.source();
};

const find_text := fn(M: type) -> String {
    let mut builder := queries.Builder.create(meta.arena());
    model.written(select_write(M, &mut builder));
    model.written(key_write(M, &mut builder));
    return text_compiled(&builder);
};

/// The row with the key `id`, its text copied into `memory`.
pub const Table.find := fn(table: Table($M), memory: *mut arena.Arena, id: KeyOf(M)) -> Result(?M, Error) {
    const TEXT := find_text(M);
    let mut values := queries.Parameter[1].{};
    values[0] = parameter(M, key_field(M), &id)!;
    let query := queries.Query.create(TEXT, values[..], context.temporary)!;
    return table.watched(row_first(M, table.connection, table.object, memory, query));
};

/// The row as it stands once it is written: the times the clock fills, and with an update the next version. All at once,
/// since the type's `requires` may ask that one time is not before the other.
const row_stamped := fn(row: *$M, now: time.Instant, $is_insert: b8) -> Result(M, Error) {
    let mut parts := parts_of(row);
    unroll for field in model.fields_tagged(M, UpdatedAt, time.Instant) {
        part_set(M, &mut parts, field, now);
    }
    if is_insert {
        unroll for field in model.fields_tagged(M, CreatedAt, time.Instant) {
            part_set(M, &mut parts, field, now);
        }
    } else {
        unroll for field in model.fields_tagged(M, Version, s64) {
            part_set(M, &mut parts, field, meta.field_get(*row, field_at(M, field)) + 1);
        }
    }
    return row_made(M, parts);
};

const parts_of := fn(row: *$M) -> convert.Parts(M) {
    let mut parts := meta.unwritten(convert.Parts(M));
    unroll for field in meta.values(meta.Field(M)) {
        part_set(M, &mut parts, field, meta.field_get(*row, field_at(M, field)));
    }
    return parts;
};

const part_set := fn(M: type, parts: *mut convert.Parts(M), $field: meta.Field(M), value: field_at(M, field).type) {
    meta.field_set(parts, meta.fields(convert.Parts(M))[meta.enum_value(field)], value);
};

const row_made := fn(M: type, parts: convert.Parts(M)) -> Result(M, Error) {
    let .some(made) := convert.checked(M, parts) else {
        log.warn("a row breaks the `requires` of its type", .{ table = model.table_name_of(M) });
        return .error(.unreadable(.{ table = model.table_name_of(M), column = "" }));
    };
    return .value(made);
};

/// Writes the row, then puts into it the key and the times it got. An `orm.Id` that is 0 is given out by the database,
/// one that is not is kept.
pub const Table.insert := fn(table: Table($M), row: *mut M) -> Result(void, Error) {
    let key := key_value(row);
    const DESCRIBED := describe(M);
    let is_given := DESCRIBED.is_key_given and is_key_empty(&key);
    if is_key_empty(&key) and not is_given {
        return table.watched(.error(.key_missing));
    }
    let next := table.watched(row_stamped(row, context.clock.now(), true))!;
    const WITH_KEY := insert_text(M, false);
    const WITHOUT_KEY := insert_text(M, true);
    let mut values := queries.Parameter[DESCRIBED.columns.count].{};
    let count := insert_bound(&next, is_given, values[..])!;
    let query := queries.Query.create(
        if is_given { WITHOUT_KEY } else { WITH_KEY },
        values[0 .. count],
        context.temporary,
    )!;
    let changed := table.watched(write_run(table.connection, table.object, query))!;
    if not is_given {
        // The key and the times are as they were written, which the type's `requires` has already held for.
        *row = next;
        return;
    }
    // Only now, so a row that failed is as it was.
    let mut parts := parts_of(&next);
    unroll for field in model.own_id_fields(M) {
        part_set(M, &mut parts, field, model.id_given(M, changed.last_insert_id));
    }
    *row = table.watched(row_made(M, parts))!;
};

const insert_text := fn(M: type, without_key: b8) -> String {
    let mut builder := queries.Builder.create(meta.arena());
    model.written(insert_write(M, &mut builder, without_key));
    return text_compiled(&builder);
};

/// `insert into "todos" ("id", "title") values (?, ?)`
const insert_write := fn(M: type, builder: *mut queries.Builder, without_key: b8) -> Result(void, Error) {
    builder.write("insert into ")!;
    builder.write_name(queries.name(model.table_name(M)))!;
    let mut separator: b8 = false;
    unroll for field in meta.fields(M) {
        if not is_column(M, field) or (without_key and field.name == key_field(M).name) {
            continue;
        }
        if separator {
            builder.write(", ")!;
        } else {
            builder.write(" (")!;
        }
        separator = true;
        builder.write_name(queries.name(field.name))!;
    }
    builder.write(") values (")!;
    separator = false;
    unroll for field in meta.fields(M) {
        if not is_column(M, field) or (without_key and field.name == key_field(M).name) {
            continue;
        }
        if separator {
            builder.write(", ")!;
        }
        separator = true;
        builder.write("?")!;
    }
    builder.write(")")!;
};

/// The values `insert_write` has a `?` for, in its order; how many there are.
const insert_bound := fn(row: *$M, without_key: b8, values: Slice(*mut queries.Parameter)) -> Result(u64, Error) {
    let mut count: u64 = 0;
    unroll for field in meta.fields(M) {
        if not is_column(M, field) or (without_key and field.name == key_field(M).name) {
            continue;
        }
        let value := meta.field_get(*row, field);
        values[count] = parameter(M, field, &value)!;
        count += 1;
    }
    return .value(count);
};

/// Without an `#orm.Version` field the last writer wins: what another one wrote into the named fields since this row was
/// loaded is overwritten, and nobody is told. With one, such a write is `.stale` and changes nothing.
///
/// `store.todos.update(&mut todo, .{ .title, .due })!` writes these fields and the `UpdatedAt` one. A row is a plain
/// struct that does not know what changed in it, so the caller names the fields, and all others stay as they are in the
/// database. The row gets its new time and version once they are written.
pub const Table.update := fn(table: Table($M), row: *mut M, $fields: Slice(*meta.Field(M))) -> Result(void, Error) {
    const WRITTEN_FIELDS := fields_written(M, fields);
    const VERSIONS := model.fields_tagged(M, Version, s64);
    const TEXT := update_text(M, WRITTEN_FIELDS);
    let next := table.watched(row_stamped(row, context.clock.now(), false))!;
    let mut values := queries.Parameter[WRITTEN_FIELDS.count + 1 + VERSIONS.count].{};
    let mut count: u64 = 0;
    unroll for field in WRITTEN_FIELDS {
        let value := meta.field_get(next, field_at(M, field));
        values[count] = parameter(M, field_at(M, field), &value)!;
        count += 1;
    }
    let key := key_value(row);
    values[count] = parameter(M, key_field(M), &key)!;
    count += 1;
    unroll for field in VERSIONS {
        values[count] = queries.parameter_of(meta.field_get(*row, field_at(M, field)));
        count += 1;
    }
    let query := queries.Query.create(TEXT, values[..], context.temporary)!;
    let changed := table.watched(write_run(table.connection, table.object, query))!;
    if changed.rows == 0 {
        let is_there := VERSIONS.count > 0 and table.watched(table.holds(key))!;
        return table.watched(.error(if is_there { .stale } else { .missing }));
    }
    *row = next;
};

/// `update "todos" set "title" = ?, "version" = ? where "id" = ? and "version" = ?`
const update_text := fn(M: type, $written: Slice(*meta.Field(M))) -> String {
    let mut builder := queries.Builder.create(meta.arena());
    model.written(builder.write("update "));
    model.written(builder.write_name(queries.name(model.table_name(M))));
    let mut separator: b8 = false;
    unroll for field in written {
        if separator {
            model.written(builder.write(", "));
        } else {
            model.written(builder.write(" set "));
        }
        separator = true;
        model.written(builder.write_name(queries.name(field_at(M, field).name)));
        model.written(builder.write(" = ?"));
    }
    model.written(key_write(M, &mut builder));
    unroll for field in model.fields_tagged(M, Version, s64) {
        model.written(builder.write(" and "));
        model.written(builder.write_name(queries.name(field_at(M, field).name)));
        model.written(builder.write(" = ?"));
    }
    return text_compiled(&builder);
};

const holds_text := fn(M: type) -> String {
    let mut builder := queries.Builder.create(meta.arena());
    model.written(builder.write("select count(*) from "));
    model.written(builder.write_name(queries.name(model.table_name(M))));
    model.written(key_write(M, &mut builder));
    return text_compiled(&builder);
};

const Table.holds := fn(table: Table($M), key: KeyOf(M)) -> Result(b8, Error) {
    const TEXT := holds_text(M);
    let mut values := queries.Parameter[1].{};
    values[0] = parameter(M, key_field(M), &key)!;
    let query := queries.Query.create(TEXT, values[..], context.temporary)!;
    let counted := row_first(Counted, table.connection, table.object, context.temporary, query)!;
    return .value(counted.or(.{ count = 0 }).count > 0);
};

/// What `update` writes: the fields the caller names and those it fills itself.
const fields_written := fn(M: type, $fields: Slice(*meta.Field(M))) -> Slice(*meta.Field(M)) {
    let mut written := list.DynamicArray(meta.Field(M)).create(meta.arena());
    unroll for field in fields {
        const NAMED := field_at(M, field);
        if NAMED.name == key_field(M).name {
            meta.fail_at_value(NAMED.name, "a key never changes, since other rows refer to it");
        }
        if not is_column(M, NAMED) {
            meta.fail_at_value(NAMED.name, f"`{NAMED.name}` is no column");
        }
        let is_stamped := meta.tag_find(NAMED, UpdatedAt) is .some(_) or meta.tag_find(NAMED, Version) is .some(_);
        if is_stamped or meta.tag_find(NAMED, CreatedAt) is .some(_) {
            meta.fail_at_value(NAMED.name, f"`{NAMED.name}` is filled by the table; leave it out");
        }
        for before in written.items {
            if *before == field {
                meta.fail_at_value(NAMED.name, f"`{NAMED.name}` is named twice");
            }
        }
        model.written(written.push(field));
    }
    if fields.count == 0 {
        meta.fail_at_value(model.type_name(M), "name the fields to write: `.{ .title }`");
    }
    for filled in (model.fields_tagged(M, UpdatedAt, time.Instant), model.fields_tagged(M, Version, s64)) {
        model.written(written.append(filled));
    }
    return written.items;
};

const delete_text := fn(M: type) -> String {
    let mut builder := queries.Builder.create(meta.arena());
    model.written(delete_write(M, &mut builder));
    model.written(key_write(M, &mut builder));
    return text_compiled(&builder);
};

pub const Table.delete := fn(table: Table($M), id: KeyOf(M)) -> Result(void, Error) {
    const TEXT := delete_text(M);
    let mut values := queries.Parameter[1].{};
    values[0] = parameter(M, key_field(M), &id)!;
    let query := queries.Query.create(TEXT, values[..], context.temporary)!;
    let changed := table.watched(write_run(table.connection, table.object, query))!;
    if changed.rows == 0 {
        return table.watched(.error(.missing));
    }
};

const delete_write := fn(M: type, builder: *mut queries.Builder) -> Result(void, Error) {
    builder.write("delete from ")!;
    builder.write_name(queries.name(model.table_name(M)))!;
};

/// Deletes the rows `filter` holds for and gives how many. Emptying a table takes an `sql"delete ... where true"`.
pub const Table.delete_where := fn(table: Table($M), filter: Filter(M)) -> Result(u64, Error) {
    if let .some(failure) := filter.failure {
        return table.watched(.error(failure));
    }
    if not filter.is_narrow() or filter.rows_max is .some(_) or filter.rows_skipped > 0 {
        return table.watched(.error(.refused_every));
    }
    let mut builder := queries.Builder.create(context.temporary);
    builder.reserve(STATEMENT_BYTES, filter.conditions.count)!;
    delete_write(M, &mut builder)!;
    filter.conditions_write(&mut builder)!;
    return .value(table.watched(write_run(table.connection, table.object, builder.finish()))!.rows);
};

/// Whether a condition keeps a row out. The empty text is in every text and no bytes are in all bytes, so an empty search
/// field keeps none.
const Filter.is_narrow := fn(filter: *Filter($M)) -> b8 {
    for condition in filter.conditions {
        let is_open := switch condition.demand {
            case .test(tested): { tested.test == .contains and is_part_empty(tested.value.value) };
            case .is_none(_), .among(_): { false };
        };
        if not is_open {
            return true;
        }
    }
    return false;
};

const is_part_empty := fn(value: queries.Value) -> b8 {
    return switch value {
        case .text(part): { part.count == 0 };
        case .blob(part): { part.count == 0 };
        case _: { false };
    };
};

/// The text of a statement a filter completes, in bytes, so that its writes grow nothing in the usual case.
const STATEMENT_BYTES: u64 = 512;

/// The rows of a data file, `serde.nc_parse(Slice(*Kind), ...)`, each inserted or written over the one with its key, all
/// or none. Every row brings its key, so a file read twice changes nothing but the times and versions.
pub const Table.seed := fn(table: Table($M), rows: Slice(*M)) -> Result(void, Error) {
    for (index, row) in rows |> iter.enumerate() {
        let key := key_value(row);
        if is_key_empty(&key) {
            log.warn("a row of a seed has no key", .{ table = model.table_name_of(M), index });
            return table.watched(.error(.key_missing));
        }
    }
    let now := context.clock.now();
    return table.connection.transaction(
        fn[table, rows, now]() -> Result(void, Error) {
            const TEXT := seed_text(M);
            for row in rows {
                let mark := context.temporary.scope_begin();
                defer context.temporary.scope_end(mark);
                let next := table.watched(row_stamped(row, now, true))!;
                let mut values := queries.Parameter[describe(M).columns.count].{};
                let count := insert_bound(&next, false, values[..])!;
                let query := queries.Query.create(TEXT, values[0 .. count], context.temporary)!;
                _ = table.watched(write_run(table.connection, table.object, query))!;
            }
        },
    );
};

/// One text for every row, so SQLite prepares it once.
const seed_text := fn(M: type) -> String {
    let mut builder := queries.Builder.create(meta.arena());
    model.written(insert_write(M, &mut builder, false));
    model.written(conflict_write(M, &mut builder));
    return text_compiled(&builder);
};

/// ` on conflict ("id") do update set "name" = excluded."name"`
const conflict_write := fn(M: type, builder: *mut queries.Builder) -> Result(void, Error) {
    builder.write(" on conflict (")!;
    builder.write_name(key_name(M))!;
    builder.write(") do ")!;
    let mut separator: b8 = false;
    unroll for field in meta.fields(M) {
        let is_fixed := field.name == key_field(M).name or meta.tag_find(field, CreatedAt) is .some(_);
        if not is_column(M, field) or is_fixed {
            continue;
        }
        if separator {
            builder.write(", ")!;
        } else {
            builder.write("update set ")!;
        }
        separator = true;
        builder.write_name(queries.name(field.name))!;
        builder.write(" = ")!;
        if meta.tag_find(field, Version) is .some(_) {
            // The row there has been written once more, whatever version the file gives it.
            builder.write_name(queries.name(model.table_name(M)))!;
            builder.write(".")!;
            builder.write_name(queries.name(field.name))!;
            builder.write(" + 1")!;
        } else {
            builder.write("excluded.")!;
            builder.write_name(queries.name(field.name))!;
        }
    }
    if not separator {
        // A key and the time it was made never change.
        builder.write("nothing")!;
    }
};

// Filters: what a program puts together at run time, as a search form's fields. What is known while writing is an
// `sql"..."`.

pub const CONDITIONS_MAX := 16;
pub const ORDERS_MAX := 4;

/// How a field stands to a value.
pub const Test := enum u8 {
    equal;
    not_equal;
    less;
    less_equal;
    greater;
    greater_equal;
    /// The text is somewhere in it, letter for letter. `%` and `_` are characters like any other.
    contains;
};

pub const Direction := enum u8 {
    ascending;
    descending;
};

const Condition := struct {
    column: queries.Name;
    demand: Demand;
};

const Demand := union {
    test: struct { test: Test; value: queries.Parameter; };
    is_none: b8;
    among: Slice(*queries.Parameter);
};

const Sorting := struct {
    column: queries.Name;
    direction: Direction;
};

/// Conditions that all hold, an order and a bound. Rows of equal order come by key, so pages never overlap.
pub const Filter := struct(M: type) {
    conditions: list.Fixed(Condition, CONDITIONS_MAX) = .{};
    orders: list.Fixed(Sorting, ORDERS_MAX) = .{};
    rows_max: ?u64 = .none;
    rows_skipped: u64 = 0;
    /// The first part that did not fit. The call that is given the filter returns it.
    failure: ?Error = .none;
};

/// Every row.
pub const every := fn(M: type) -> Filter(M) {
    return .{};
};

/// `orm.where(Todo, .owner, .equal, person.id)`
pub const where := fn(M: type, $field: meta.Field(M), $how: Test, value: ValueOf(M, field)) -> Filter(M) {
    return every(M).where(field, how, value);
};

/// A program that picks the test while it runs calls this once for each, `switch how { case .less: { ... }; ... }`.
pub const Filter.where := fn(
    filter: Filter($M),
    $field: meta.Field(M),
    $how: Test,
    value: ValueOf(M, field),
) -> Filter(M)
requires meta.require(
    is_test_of(ValueOf(M, field), how),
    "an enum is stored by its name, which has no order, and only a text or bytes contain something",
)
{
    let given := parameter(M, field_at(M, field), &value);
    return filter.condition_add(
        field,
        switch given {
            case .value(held): { .value(.test(.{ test = how, value = held })) };
            case .error(failure): { .error(failure) };
        },
    );
};

const is_test_of := fn(F: type, how: Test) -> b8 {
    let is_enum := meta.kind(F) is .enum;
    return switch how {
        case .equal, .not_equal: { true };
        case .less, .less_equal, .greater, .greater_equal: { not is_enum };
        case .contains: {
            let class := model.class_of(F).or(.integer);
            not is_enum and (class == .text or class == .blob)
        };
    };
};

/// The field is `.none`, or with `false` it is not.
pub const Filter.where_none := fn(filter: Filter($M), $field: meta.Field(M), is_none: b8 = true) -> Filter(M)
requires meta.require(
    meta.generic(field_at(M, field).type) == Option,
    "this field is never `.none`, so the condition holds for every row or for none",
)
{
    return filter.condition_add(field, .value(.is_none(is_none)));
};

/// The field is one of `values`. Of no values that is no row. The values are copied into `memory`, which the filter must
/// not outlive; every other condition views the caller's own memory.
pub const Filter.where_in := fn(
    filter: Filter($M),
    memory: *mut arena.Arena,
    $field: meta.Field(M),
    values: Slice(*ValueOf(M, field)),
) -> Filter(M) {
    return filter.condition_add(field, among(M, memory, field, values));
};

const among := fn(
    M: type,
    memory: *mut arena.Arena,
    $field: meta.Field(M),
    values: Slice(*ValueOf(M, field)),
) -> Result(Demand, Error) {
    if values.count > AMONG_MAX {
        return .error(.too_many);
    }
    let mut held := list.DynamicArray(queries.Parameter).create(memory);
    held.reserve(values.count)!;
    for value in values {
        held.push(parameter(M, field_at(M, field), value)!)!;
    }
    return .value(.among(held.items));
};

/// How many values one `where_in` takes. SQLite compiles each into the statement.
pub const AMONG_MAX := 1024;

const Filter.condition_add := fn(
    filter: Filter($M),
    $field: meta.Field(M),
    demand: Result(Demand, Error),
) -> Filter(M) {
    let mut next := filter;
    if next.failure is .some(_) {
        return next;
    }
    switch demand {
        case .value(held): {
            if let .error(_) := next.conditions.push(
                .{ column = queries.name(field_at(M, field).name), demand = held },
            ) {
                next.failure = .some(.too_many);
            }
        };
        case .error(failure): {
            next.failure = .some(failure);
        };
    }
    return next;
};

pub const Filter.order_by := fn(
    filter: Filter($M),
    $field: meta.Field(M),
    direction: Direction = .ascending,
) -> Filter(M) {
    let mut next := filter;
    if let .error(_) := next.orders.push(.{ column = queries.name(field_at(M, field).name), direction }) {
        next.failure = .some(.too_many);
    }
    return next;
};

/// At most `count` rows, the first in the order.
pub const Filter.take := fn(filter: Filter($M), count: u64) -> Filter(M) {
    let mut next := filter;
    next.rows_max = .some(count);
    return next;
};

/// Leaves out the first `count`. The database still walks them, so deep pages take a `where` past the last key instead.
pub const Filter.skip := fn(filter: Filter($M), count: u64) -> Filter(M) {
    let mut next := filter;
    next.rows_skipped = count;
    return next;
};

const Filter.conditions_write := fn(filter: *Filter($M), builder: *mut queries.Builder) -> Result(void, Error) {
    if let .some(failure) := filter.failure {
        return .error(failure);
    }
    for index in 0 .. filter.conditions.count {
        let condition := &filter.conditions.view()[index];
        if index == 0 {
            builder.write(" where ")!;
        } else {
            builder.write(" and ")!;
        }
        switch condition.demand {
            case .test(tested): {
                if tested.test == .contains {
                    builder.write("instr(")!;
                    builder.write_name(condition.column)!;
                    builder.write(", ")!;
                    builder.bind_parameter(tested.value)!;
                    builder.write(") > 0")!;
                    continue;
                }
                builder.write_name(condition.column)!;
                switch tested.test {
                    case .equal, .contains: {
                        builder.write(" = ")!;
                    };
                    case .not_equal: {
                        builder.write(" <> ")!;
                    };
                    case .less: {
                        builder.write(" < ")!;
                    };
                    case .less_equal: {
                        builder.write(" <= ")!;
                    };
                    case .greater: {
                        builder.write(" > ")!;
                    };
                    case .greater_equal: {
                        builder.write(" >= ")!;
                    };
                }
                builder.bind_parameter(tested.value)!;
            };
            case .is_none(is_none): {
                builder.write_name(condition.column)!;
                if *is_none {
                    builder.write(" is null")!;
                } else {
                    builder.write(" is not null")!;
                }
            };
            case .among(values): {
                builder.write_name(condition.column)!;
                builder.write(" in (")!;
                for (position, value) in *values |> iter.enumerate() {
                    if position > 0 {
                        builder.write(", ")!;
                    }
                    builder.bind_parameter(*value)!;
                }
                builder.write(")")!;
            };
        }
    }
};

const Filter.tail_write := fn(filter: *Filter($M), builder: *mut queries.Builder) -> Result(void, Error) {
    builder.write(" order by ")!;
    let orders := filter.orders.view();
    for index in 0 .. orders.count {
        if index > 0 {
            builder.write(", ")!;
        }
        builder.write_name(orders[index].column)!;
        if orders[index].direction == .descending {
            builder.write(" desc")!;
        }
    }
    // Rows of equal order come by key, unless the caller's last order is the key itself.
    let is_keyed := orders.count > 0 and orders[orders.count - 1].column.view() == key_name(M).view();
    if not is_keyed {
        if orders.count > 0 {
            builder.write(", ")!;
        }
        builder.write_name(key_name(M))!;
    }
    if filter.rows_max is .some(_) or filter.rows_skipped > 0 {
        builder.write(" limit ")!;
        builder.bind(filter.rows_max.or(ROWS_MAX + 1))!;
        builder.write(" offset ")!;
        builder.bind(filter.rows_skipped)!;
    }
};

/// The rows `filter` holds for, in its order. Past `ROWS_MAX` rows is `too_many`, and by then that many are in `memory`.
pub const Table.select := fn(
    table: Table($M),
    memory: *mut arena.Arena,
    filter: Filter(M),
) -> Result(Slice(*M), Error) {
    return table.select_listed(memory, memory, filter);
};

/// `select` with the list of rows in `list_memory` and the text they hold in `memory`.
const Table.select_listed := fn(
    table: Table($M),
    memory: *mut arena.Arena,
    list_memory: *mut arena.Arena,
    filter: Filter(M),
) -> Result(Slice(*M), Error) {
    let query := table.watched(select_query(M, &filter))!;
    let rows_expected := filter.rows_max.or(ROWS_FIRST);
    return table.watched(
        rows_read_listed(M, table.connection, table.object, memory, list_memory, query, false, rows_expected),
    );
};

const select_query := fn(M: type, filter: *Filter(M)) -> Result(queries.Query, Error) {
    let mut builder := queries.Builder.create(context.temporary);
    builder.reserve(STATEMENT_BYTES, filter.conditions.count + 2)!;
    select_write(M, &mut builder)!;
    filter.conditions_write(&mut builder)!;
    filter.tail_write(&mut builder)!;
    return .value(builder.finish());
};

/// Calls `body` with each row that `filter` holds for, in its order, and gives the text of a row back to `memory` once
/// `body` returns: a row is valid inside `body` alone, so a walk over a large table holds one row's text at a time.
/// `memory` is no arena that the connection, or anything else that lives on, keeps its state in, and `body` keeps
/// nothing in it.
pub const Table.each := fn(
    table: Table($M),
    memory: *mut arena.Arena,
    filter: Filter(M),
    $body: fn(row: *M) -> Result(void, Error),
) -> Result(void, Error) {
    let query := table.watched(select_query(M, &filter))!;
    let read := rows_each(
        table.connection,
        table.object,
        query,
        false,
        fn[memory, body](row: db.Row, place: u64) -> Result(void, Error) {
            let mark := memory.scope_begin();
            defer memory.scope_end(mark);
            let made := row_read(M, row, place, memory)!;
            return body(&made);
        },
    );
    return table.watched(read);
};

/// The rows that could be read, and where the others are.
pub const Readable := struct(M: type) {
    rows: Slice(*M);
    refused: Slice(*Unreadable);
};

/// `select` for a listing a person looks at: a row that does not fit its type hides no other one.
pub const Table.select_readable := fn(
    table: Table($M),
    memory: *mut arena.Arena,
    filter: Filter(M),
) -> Result(Readable(M), Error) {
    let query := table.watched(select_query(M, &filter))!;
    let mut rows := list.DynamicArray(M).create(memory);
    let mut refused := list.DynamicArray(Unreadable).create(memory);
    let read := rows_each(
        table.connection,
        table.object,
        query,
        false,
        fn[mut rows, mut refused, memory](row: db.Row, place: u64) -> Result(void, Error) {
            switch row_read(M, row, place, memory) {
                case .value(made): {
                    rows.push(made)!;
                };
                case .error(.unreadable(at)): {
                    refused.push(at)!;
                };
                case .error(failure): {
                    return .error(failure);
                };
            }
        },
    );
    table.watched(read)!;
    return .value(.{ rows = rows.items, refused = refused.items });
};

pub const Table.first := fn(table: Table($M), memory: *mut arena.Arena, filter: Filter(M)) -> Result(?M, Error) {
    let rows := table.select(memory, filter.take(1))!;
    return .value(if rows.count > 0 { .some(rows[0]) } else { .none });
};

const Counted := struct {
    count: u64;
};

/// How many rows the conditions hold for, whatever `take` says.
pub const Table.count := fn(table: Table($M), filter: Filter(M)) -> Result(u64, Error) {
    let mut builder := queries.Builder.create(context.temporary);
    builder.reserve(STATEMENT_BYTES, filter.conditions.count)!;
    builder.write("select count(*) from ")!;
    builder.write_name(queries.name(model.table_name(M)))!;
    table.watched(filter.conditions_write(&mut builder))!;
    let counted := row_first(Counted, table.connection, table.object, context.temporary, builder.finish());
    let .some(row) := table.watched(counted)! else {
        return .value(0);
    };
    return .value(row.count);
};

// Relations. Nothing loads one behind the program's back: a load names those it wants, each is one more query however
// many rows there are, and the rows it gives have a field for each and for no other.

/// The row that `field` refers to.
pub const One := struct(M: type, field: meta.Field(M)) {};
pub const One.Holds := one_held(M, field);

/// The rows of `Child` whose `field` refers to this one.
pub const Many := struct(Child: type, field: meta.Field(Child)) {};
pub const Many.Holds := Slice(*Child);

/// The rows on the far side of `Link`, a model of pairs.
pub const Through := struct(Link: type, near: meta.Field(Link), far: meta.Field(Link)) {};
pub const Through.Holds := Slice(*target_at(Link, far));

pub const one := fn(M: type, $field: meta.Field(M)) -> One(M, field) {
    return .{};
};

pub const many := fn(Child: type, $field: meta.Field(Child)) -> Many(Child, field) {
    return .{};
};

pub const through := fn(Link: type, $near: meta.Field(Link), $far: meta.Field(Link)) -> Through(Link, near, far) {
    return .{};
};

const target_at := fn(M: type, $field: meta.Field(M)) -> type {
    const TARGET := model.target_of(M, field_at(M, field));
    if TARGET == noreturn {
        let message := f"`{model.type_name(M)}.{field_at(M, field).name}` refers to no model";
        meta.fail_at_value(field_at(M, field).name, message);
    }
    return TARGET;
};

const one_held := fn(M: type, $field: meta.Field(M)) -> type {
    const TARGET := target_at(M, field);
    return if meta.generic(field_at(M, field).type) == Option { Option(TARGET) } else { TARGET };
};

/// `row` and a field for each relation, by the name the load gave it.
pub const Loaded := fn(M: type, R: type) -> type {
    let mut fields := list.DynamicArray(meta.FieldInfo).create(meta.arena());
    model.written(fields.push(meta.field_make("row", M)));
    for relation in meta.fields(R) {
        model.written(fields.push(meta.field_make(relation.name, relation.type.Holds)));
    }
    return meta.struct_make(fields.items);
};

/// `store.todos.load(memory, orm.every(Todo), .{ owner = orm.one(Todo, .owner) })!` gives rows with `row` and `owner`. A
/// relation it does not name is no field of them, so reading one never loaded does not compile. All of it is one state of
/// the database, whoever writes meanwhile.
pub const Table.load := fn(
    table: Table($M),
    memory: *mut arena.Arena,
    filter: Filter(M),
    relations: $R,
) -> Result(Slice(*Loaded(M, R)), Error) {
    return table.connection.snapshot(
        fn[table, memory, filter, relations]() -> Result(Slice(*Loaded(M, R)), Error) {
            // The list of parent rows is scaffolding for the relations and the copy below: it stands in the scratch
            // arena, and only the text the rows hold is in `memory`.
            let rows := table.select_listed(memory, context.temporary, filter)!;
            let loaded := memory.push_uninitialized(Loaded(M, R), rows.count)!;
            for index in 0 .. rows.count {
                meta.field_set(&mut loaded[index], meta.fields(Loaded(M, R))[0], rows[index]);
            }
            unroll for (position, relation) in meta.fields(R) |> iter.enumerate() {
                let held := table.watched(meta.field_get(relations, relation).held(table, memory, rows))!;
                for index in 0 .. rows.count {
                    meta.field_set(&mut loaded[index], meta.fields(Loaded(M, R))[position + 1], held[index]);
                }
            }
            return .value(loaded);
        },
    );
};

/// The rows of `T` whose `field` is one of `keys`, those of one key beside each other.
const rows_among := fn(
    T: type,
    $field: meta.Field(T),
    connection: db.Connection,
    object: live.Object,
    memory: *mut arena.Arena,
    keys: Slice(*ValueOf(T, field)),
) -> Result(Slice(*T), Error) {
    let table := Table(T).{ connection, object };
    // Every batch is read straight into one list, so no row stands twice.
    let mut found := list.DynamicArray(T).create(memory);
    found.reserve(math.min(keys.count, ROWS_RESERVE_MAX))!;
    let mut at: u64 = 0;
    while at < keys.count limit none {
        let end := if keys.count - at > AMONG_MAX { at + AMONG_MAX } else { keys.count };
        let filter := every(T).where_in(context.temporary, field, keys[at .. end]).order_by(field);
        let query := table.watched(select_query(T, &filter))!;
        table.watched(
            rows_each(
                connection,
                object,
                query,
                false,
                fn[mut found, memory](row: db.Row, place: u64) -> Result(void, Error) {
                    found.push(row_read(T, row, place, memory)!)!;
                },
            ),
        )!;
        at = end;
    }
    return .value(found.items);
};

/// Each key once, in the order it first came.
const Keys := struct(K: type) {
    seen: map.Map(K, u64);
    keys: K[];
};

const Keys.create := fn(K: type) -> Keys(K) {
    return .{ seen = map.Map(K, u64).create(context.temporary), keys = list.DynamicArray(K).create(context.temporary) };
};

const Keys.add := fn(keys: *mut Keys($K), key: K) -> Result(void, Error) {
    let ensured := keys.seen.ensure(key, keys.keys.items.count)!;
    if ensured.is_new {
        keys.keys.push(key)!;
    }
};

const key_enum := fn(M: type) -> meta.Field(M) {
    for (index, field) in meta.fields(M) |> iter.enumerate() {
        if field.name == key_field(M).name {
            return meta.values(meta.Field(M))[index];
        }
    }
    unreachable("a described model has its key");
};

/// The rows of `T` with these keys, and where each stands among them.
const Targets := struct(T: type) {
    rows: Slice(*T);
    places: map.Map(KeyOf(T), u64);
};

const targets_read := fn(
    T: type,
    connection: db.Connection,
    object: live.Object,
    memory: *mut arena.Arena,
    keys: Slice(*KeyOf(T)),
) -> Result(Targets(T), Error) {
    let rows := rows_among(T, key_enum(T), connection, object, memory, keys)!;
    let mut places := map.Map(KeyOf(T), u64).create(context.temporary);
    for (index, row) in rows |> iter.enumerate() {
        places.put(key_value(row), index)!;
    }
    return .value(.{ rows, places });
};

pub const One.held := fn(
    _: One($M, $field),
    table: Table(M),
    memory: *mut arena.Arena,
    rows: Slice(*M),
) -> Result(Slice(*one_held(M, field)), Error) {
    const TARGET := target_at(M, field);
    const IS_OPTIONAL := meta.generic(field_at(M, field).type) == Option;
    let mut keys := Keys.create(KeyOf(TARGET));
    for row in rows {
        if let .some(key) := presented(meta.field_get(*row, field_at(M, field))) {
            keys.add(key)!;
        }
    }
    let targets := targets_read(TARGET, table.connection, table.object, memory, keys.keys.items)!;
    let held := memory.push_uninitialized(one_held(M, field), rows.count)!;
    for (index, row) in rows |> iter.enumerate() {
        if let .some(key) := presented(meta.field_get(*row, field_at(M, field))) {
            held[index] = targets.row(table, key)!;
        } else {
            if IS_OPTIONAL {
                held[index] = .none;
            }
        }
    }
    return .value(held);
};

/// Foreign keys keep a row's target there, so one that is gone was written by a program without them.
const Targets.row := fn(targets: *Targets($T), table: Table($M), key: KeyOf(T)) -> Result(T, Error) {
    let .some(place) := targets.places.get(key) else {
        let named := .{ table = model.table_name_of(M), target = model.table_name_of(T) };
        log.warn("a row refers to one that is not there", named);
        return .error(.missing);
    };
    return .value(targets.rows[place]);
};

pub const Many.held := fn(
    _: Many($Child, $field),
    table: Table($M),
    memory: *mut arena.Arena,
    rows: Slice(*M),
) -> Result(Slice(*Slice(*Child)), Error)
requires meta.require(
    ValueOf(Child, field) == KeyOf(M),
    "the field of `orm.many` refers to the model the rows are loaded from",
)
{
    let mut keys := Keys.create(KeyOf(M));
    for row in rows {
        keys.add(key_value(row))!;
    }
    let children := rows_among(Child, field, table.connection, table.object, memory, keys.keys.items)!;
    let runs := runs_find(Child, field, children)!;
    let held := memory.push_uninitialized(Slice(*Child), rows.count)!;
    for (index, row) in rows |> iter.enumerate() {
        held[index] = if let .some(run) := runs.get(key_value(row)) { children[run.start .. run.end] } else { .{} };
    }
    return .value(held);
};

/// A `?T` as it is, and a `T` as one.
const presented := fn(value: $F) -> ?model.inner_type(F) {
    if meta.generic(F) == Option {
        return value;
    } else {
        return .some(value);
    }
};

const Run := struct {
    start: u64;
    end: u64;
};

/// Where the rows of each value of `field` stand, which are beside each other.
const runs_find := fn(
    T: type,
    $field: meta.Field(T),
    rows: Slice(*T),
) -> Result(map.Map(ValueOf(T, field), Run), Error) {
    let mut runs := map.Map(ValueOf(T, field), Run).create(context.temporary);
    for (index, row) in rows |> iter.enumerate() {
        let value := meta.field_get(*row, field_at(T, field));
        // The rows were asked for by value, so none of them is `.none`.
        let .some(key) := presented(value) else {
            continue;
        };
        let ensured := runs.ensure(key, .{ start = index, end = index })!;
        ensured.value.end = index + 1;
    }
    return .value(runs);
};

pub const Through.held := fn(
    _: Through($Link, $near, $far),
    table: Table($M),
    memory: *mut arena.Arena,
    rows: Slice(*M),
) -> Result(Slice(*Slice(*target_at(Link, far))), Error)
requires meta.require(
    ValueOf(Link, near) == KeyOf(M),
    "the first field of `orm.through` refers to the model the rows are loaded from",
)
{
    const TARGET := target_at(Link, far);
    let links := many(Link, near).held(table, context.temporary, rows)!;
    let mut keys := Keys.create(KeyOf(TARGET));
    for of_row in links {
        for link in *of_row {
            if let .some(key) := presented(meta.field_get(*link, field_at(Link, far))) {
                keys.add(key)!;
            }
        }
    }
    let targets := targets_read(TARGET, table.connection, table.object, memory, keys.keys.items)!;
    // One run of target rows for all parents, each parent's targets a stretch of it.
    let mut reached_count: u64 = 0;
    for of_row in links {
        for link in *of_row {
            if presented(meta.field_get(*link, field_at(Link, far))) is .some(_) {
                reached_count += 1;
            }
        }
    }
    let reached := memory.push_uninitialized(TARGET, reached_count)!;
    let held := memory.push_uninitialized(Slice(*TARGET), rows.count)!;
    let mut used: u64 = 0;
    for (index, of_row) in links |> iter.enumerate() {
        let start := used;
        for link in *of_row {
            if let .some(key) := presented(meta.field_get(*link, field_at(Link, far))) {
                reached[used] = targets.row(table, key)!;
                used += 1;
            }
        }
        held[index] = reached[start .. used];
    }
    return .value(held);
};

pub const Upkeep := enum u8 {
    /// Runs what loses nothing, and refuses the rest.
    migrate;
    /// Changes nothing: a table that differs is `drifted`.
    check;
};

pub const StoreOptions := struct {
    upkeep: Upkeep = .migrate;
    /// The columns and indexes the program agrees to lose, by table and name, `"todos.old_title"`. Nothing else ever drops
    /// one, but an index goes with its column.
    drops: Slice(*String) = .{};
};

/// Brings the tables to the models. The plan is made inside the transaction that runs it, so two programs starting at
/// once do not both add a column, and it is logged whole before its first step.
pub const upkeep_run := fn(
    connection: db.Connection,
    tables: Slice(*model.Table),
    options: StoreOptions,
) -> Result(void, Error) {
    if options.upkeep == .check {
        let plan := migration.plan(connection, context.temporary, tables, options.drops)!;
        plan.log();
        if plan.steps.count + plan.refusals.count == 0 {
            return .value;
        }
        let first := if plan.refusals.count > 0 { plan.refusals[0] } else { plan.steps[0] };
        return .error(.drifted(first.sentence(context.temporary)!));
    }
    // Most starts find the tables as the models say. A read-only snapshot shows that without the writer's lock, which two
    // programs starting at once would otherwise hold in turn; any work, and every refusal, is planned again inside the
    // transaction that runs it.
    let seen := connection.snapshot(
        fn[connection, tables, options]() -> Result(b8, Error) {
            let plan := migration.plan(connection, context.temporary, tables, options.drops)!;
            let is_done := plan.steps.count + plan.refusals.count == 0;
            if is_done {
                plan.log();
            }
            return .value(is_done);
        },
    )!;
    if seen {
        return .value;
    }
    let ran := connection.migrate(
        fn[connection, tables, options]() {
            let plan := migration.plan(connection, context.temporary, tables, options.drops)!;
            plan.log();
            return plan.steps_make(context.temporary);
        },
    );
    switch ran {
        case .value(count): {
            if count > 0 {
                log.info("migrated", .{ steps = count });
            }
        };
        case .error(.blocked(reason)): {
            return .error(.drifted(reason));
        };
        case .error(.orphaned(row)): {
            return .error(.orphaned(row));
        };
        case .error(.failed(failed)): {
            log.warn("a migration failed and was undone", .{ step = failed.step, reason = f"{failed.reason}" });
            return .error(failed.reason);
        };
    }
};
