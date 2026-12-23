//! The models of one database, and what is checked against them: `sql"..."` and the `Store`.
//!
//! ```nya
//! const .{ sql, Store } := scope "std/orm/schema"(.{ models = .{ Person, Todo } });
//! ```
//!
//! The models are named here and not gathered from the program, since a type may not depend on what else the program
//! declares, R-175. Two databases are two schemas, and a query of one does not run on the other's `Store`.
scope schema(models: Slice(*type));

const .{ arena, iter, list, live, meta, text } := scope "std";

const checker := scope "std/orm/checker";
const db := scope "std/db";
const migration := scope "std/orm/migration";
const model := scope "std/orm/model";
const orm := scope "std/orm";
const parser := scope "std/orm/parser";
const queries := scope "std/sql";
const .{ secret } := scope "std/text";

const push := parser.push;

/// Every model with its columns, once for the whole program.
const KNOWN: Slice(*checker.Known) = known_all();

/// The tables as the models say, plain data: `for table in TABLES { io.println(f"{table}"); }`.
pub const TABLES: Slice(*model.Table) = tables_all();

/// Fields of a `Store` that are no table.
const RESERVED: Slice(*String) = .{ "connection", "object" };

const known_all := fn() -> Slice(*checker.Known) {
    let mut known := list.DynamicArray(checker.Known).create(meta.arena());
    unroll for M in models {
        let next := checker.known(M);
        let name := next.table.name;
        for before in known.items {
            if text.equal_ignore_ascii_case(before.table.name, name) {
                let message := f"`{before.table.type_name}` and `{next.table.type_name}` are both the table `{name}`";
                meta.fail_at_value(name, message);
            }
        }
        for reserved in RESERVED {
            if *reserved == name {
                meta.fail_at_value(name, f"a `Store` has a field `{name}` of its own; name the table otherwise");
            }
        }
        push(&mut known, next);
    }
    names_check(known.items);
    for of_model in known.items {
        for column in of_model.table.columns {
            if let .some(reference) := column.reference {
                if not (known.items |> iter.any(fn[reference](one) one.table.name == reference.table)) {
                    let place := f"`{of_model.table.type_name}.{column.name}`";
                    meta.fail_at_value(column.name, f"{place} refers to `{reference.table}`, which is not in `models`");
                }
            }
        }
    }
    return known.items;
};

/// SQLite has one name for one table or index of a database, so `a` with a field `b_c` and `a_b` with a field `c` collide.
const names_check := fn(known: Slice(*checker.Known)) {
    let mut taken := list.DynamicArray(struct { name: String; of: String; }).create(meta.arena());
    for of_model in known {
        push(&mut taken, .{ name = of_model.table.name, of = of_model.table.type_name });
    }
    for of_model in known {
        for index in of_model.table.indexes {
            for other in taken.items {
                if text.equal_ignore_ascii_case(other.name, index.name) {
                    let help := "name the table, the field or the group otherwise";
                    let both := f"`{of_model.table.type_name}` and `{other.of}`";
                    meta.fail_at_value(index.name, f"{both} both make `{index.name}` in the database; {help}");
                }
            }
            push(&mut taken, .{ name = index.name, of = of_model.table.type_name });
        }
    }
};

const tables_all := fn() -> Slice(*model.Table) {
    let mut tables := list.DynamicArray(model.Table).create(meta.arena());
    for of_model in KNOWN {
        push(&mut tables, of_model.table);
    }
    return tables.items;
};

// The literal.

/// One statement held against the models while compiling. Each `{hole}` is bound as a value of the type its column has,
/// secret where the column is or `queries.hidden(value)` says so, and the result is a `Query(Row)`, `Row` the model itself
/// for a `t.*` alone and otherwise a struct with a field for each column of the answer, a `?T` where the column or an
/// outer join leaves it out. What the checker does not read, a window function or a virtual table's own syntax, is
/// `std/sql`'s literal, whose rows a program reads itself.
pub const sql := fn(source_literal: meta.Literal) -> meta.Code {
    let written := source_literal.text;
    let template := queries.template_read(written);
    if let .some((offset, message)) := template.problem(written) {
        meta.fail_at(written, offset, message);
    }
    let answer := switch checked(&template) {
        case .value(answer) { answer }
        case .error(.fault(wrong)) {
            meta.fail_at(written, template.literal_offset(wrong.offset, written), wrong.message)
        }
    };
    // SQLite gets the edited text, so that is what must be SQL.
    if let .error(.malformed(wrong)) := queries.syntax.check(
        text_edited(template.source, 0, template.source.count, answer.edits),
    ) {
        meta.fail_at(written, 0, f"SQLite would not read this statement written out: {wrong.message}");
    }

    let mut draft := quote { queries.Builder.create(context.temporary) };
    let mut at: u64 = 0;
    for index in 0 .. template.holes.count {
        let hole := &template.holes[index];
        let part := text_edited(template.source, at, template.marks[index], answer.edits);
        let Wanted := answer.wanted[index].type;
        let is_secret := answer.wanted[index].is_secret;
        let value := meta.parse_expression(source_literal, hole.offset + 1, hole.end() - 1);
        draft = quote { hole_bound($draft, $part, $Wanted, $value, $is_secret) };
        at = template.marks[index] + 1;
    }
    let last := text_edited(template.source, at, template.source.count, answer.edits);
    let Row := row_type(&answer);
    let is_write := answer.is_write;
    return quote { query_checked($Row, text_written($draft, $last), $is_write) };
};

const checked := fn(template: *queries.Template) -> Result(checker.Answer, parser.Failure) {
    return checker.check(KNOWN, parser.parse(template.source)!, template.marks);
};

/// One statement held against these models, whose rows are `Row`, `void` for one that gives none. Another schema has a
/// `Query` of its own, so none runs on the wrong database.
@opaque
pub const Query := struct(Row: type) {
    held: queries.Query;
    is_write: b8;
};

/// The text with its values, secrets as `<redacted>`: `f"{query.statement()}"`.
pub const Query.statement := fn(query: *Query($Row)) -> queries.Query {
    return query.held;
};

const query_checked := fn(Row: type, draft: queries.Builder, $is_write: b8) -> Query(Row) {
    return .{ held = draft.finish(), is_write };
};

const row_type := fn(answer: *checker.Answer) -> type {
    if answer.fields.count == 0 {
        return void;
    }
    if answer.whole != noreturn {
        return answer.whole;
    }
    let mut fields := list.DynamicArray(meta.FieldInfo).create(meta.arena());
    for field in answer.fields {
        let T: type = if field.is_nullable { Option(field.type) } else { field.type };
        // A secret column stays one in the row, so a printed row shows `<redacted>`.
        push(
            &mut fields,
            if field.is_secret { meta.field_make(field.name, T, .{ secret.{} }) } else { meta.field_make(
                field.name,
                T,
            ) },
        );
    }
    return meta.struct_make(fields.items);
};

/// `source[start .. end]` with each edit in its place.
const text_edited := fn(source: String, start: u64, end: u64, edits: Slice(*checker.Edit)) -> String {
    let mut out := text.Buffer.create(meta.arena());
    let mut at := start;
    while at < end limit none {
        let mut next: ?*checker.Edit = .none;
        for edit in edits {
            if edit.start >= at and edit.start < end and (next is .none or edit.start < next.or(edit).start) {
                next = .some(edit);
            }
        }
        let .some(edit) := next else {
            break;
        };
        model.written(out.write(source[at .. edit.start]));
        model.written(out.write(edit.text));
        at = edit.end;
    }
    if at < end {
        model.written(out.write(source[at .. end]));
    }
    return out.view();
};

/// The literal's values stand in `context.temporary`, as those of `std/sql`'s do. When that is full the program has lost
/// its scratch memory, which no query answers.
const kept := fn(result: Result(void, arena.OutOfMemory)) {
    if let .error(.out_of_memory) := result {
        meta.trap(.out_of_memory, "the values of a query did not fit in `context.temporary`");
    }
};

const text_written := fn(draft: queries.Builder, $part: String) -> queries.Builder {
    let mut next := draft;
    kept(next.write(part));
    return next;
};

/// `value: T` is where the compiler holds the hole to its column's type, so a mismatch stands at the hole.
const hole_bound := fn(draft: queries.Builder, $part: String, T: type, value: T, $is_secret: b8) -> queries.Builder {
    let mut next := text_written(draft, part);
    let stored := switch model.value_write(&value) {
        case .value(written) { written }
        case .error(.mismatch) { meta.trap(.unreachable, "an enum's number without a name in a query") }
    };
    kept(next.bind_parameter(.{ value = stored, is_secret = is_secret or queries.is_secret(T) }));
    return next;
};

/// The hole is given `queries.hidden(value)`.
const hole_bound := fn(
    draft: queries.Builder,
    $part: String,
    T: type,
    value: queries.Secret($V),
    $is_secret: b8,
) -> queries.Builder {
    _ = is_secret;
    return hole_bound(draft, part, T, value.value, true);
};

// The store.

const STORE: live.Kind = .{
    name = "store",
    numbers = .{ .{ name = "rows read" }, .{ name = "rows written" }, .{ name = "statements" } },
};

const store_make := fn() -> type {
    let mut fields := list.DynamicArray(meta.FieldInfo).create(meta.arena());
    push(&mut fields, meta.field_make("connection", db.Connection));
    push(&mut fields, meta.field_make("object", live.Object));
    for of_model in KNOWN {
        push(&mut fields, meta.field_make(of_model.table.name, orm.Table(of_model.type)));
    }
    return meta.struct_make(fields.items);
};

/// A connection with a field for each model, named as its table: `store.todos.find(memory, id)`. It belongs to the
/// connection's thread.
pub const Store: type = store_make();

/// Brings the tables to the models first, `orm.StoreOptions`. The connection stays the caller's to close.
pub const Store.open := fn(
    connection: db.Connection,
    options: orm.StoreOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(Store, orm.Error) {
    orm.upkeep_run(connection, TABLES, options)!;
    let mut storage: meta.storage(Store, 1);
    let store := meta.storage_start(&mut storage);
    store.connection = connection;
    store.object = context.live.open(&STORE, connection.database().path(), site);
    unroll for (index, of_model) in KNOWN |> iter.enumerate() {
        let table := orm.Table.open(of_model.type, connection, site);
        meta.field_set(store, meta.fields(Store)[index + RESERVED.count], table);
    }
    return .value(*store);
};

#resource.Release
pub const Store.close := fn(store: *Store) {
    unroll for index in 0 .. KNOWN.count {
        meta.field_get(*store, meta.fields(Store)[index + RESERVED.count]).close();
    }
    context.live.close(store.object);
};

/// What `open` would do now: `io.print(f"{Store.plan(connection, memory)!}")`. It changes nothing.
pub const Store.plan := fn(
    connection: db.Connection,
    memory: *mut arena.Arena,
    options: orm.StoreOptions = .{},
) -> Result(orm.Migration, orm.Error) {
    return .value(migration.plan(connection, memory, TABLES, options.drops)!);
};

const Store.watched := fn(store: *Store, result: Result($T, orm.Error)) -> Result(T, orm.Error) {
    if let .error(failure) := result {
        context.live.failed(store.object, f"{failure}");
    }
    return result;
};

/// Every row, its text copied into `memory`, `too_many` past `orm.ROWS_MAX` for a statement that only reads.
pub const Store.all := fn(store: *Store, memory: *mut arena.Arena, query: Query($Row)) -> Result(Slice(*Row), orm.Error)
requires meta.require(Row != void, "this statement gives no rows; run it with `execute`")
{
    return store.watched(orm.rows_read(Row, store.connection, store.object, memory, query.statement(), query.is_write));
};

/// The first row, `.none` where there is none. A statement that writes is run to its end, so a commit that fails is an
/// error and no row.
pub const Store.first := fn(store: *Store, memory: *mut arena.Arena, query: Query($Row)) -> Result(?Row, orm.Error)
requires meta.require(Row != void, "this statement gives no rows; run it with `execute`")
{
    return store.watched(orm.row_first(Row, store.connection, store.object, memory, query.statement(), query.is_write));
};

/// Runs a statement without rows and gives how many it changed.
pub const Store.execute := fn(store: *Store, query: Query(void)) -> Result(u64, orm.Error) {
    return .value(store.watched(orm.write_run(store.connection, store.object, query.statement()))!.rows);
};
