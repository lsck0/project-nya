//! Holds a statement against the models while compiling: every table, column and alias is one that exists, every value
//! has the type of the column it meets, and the answer's rows get a type of their own. What it finds wrong is a compile
//! error at the byte of the literal, R-195, with the nearest name for a misspelt one.
//!
//! It accepts what it can prove and refuses the rest, so some of what SQLite runs has to be written another way: a word
//! SQL uses stands in quotes, and a column beside an aggregate stands in `group by`. It also refuses what SQLite would
//! run and get wrong: `= null`, which holds for no row, an `Id(Person)` compared with an `Id(Todo)`, an enum's text that
//! names no variant, an enum's names compared as if they were its order.
//!
//! Arithmetic is done in `s64` and `f64`. Its result goes back into a narrower column only through a `cast`, and what
//! does not fit then fails on the table's `check`. One proof is left to the run: an `s64` that overflows is a real to
//! SQLite, which a column refuses and a row reports as `.unreadable`, but a comparison takes it as it is and a `cast`
//! makes it the nearest `s64`.
scope checker;

const .{ convert, iter, list, meta, text, time } := scope "std";

const model := scope "std/orm/model";
const parser := scope "std/orm/parser";
const queries := scope "std/sql";

const Expression := parser.Expression;
const Failure := parser.Failure;
const Name := parser.Name;
const fault := parser.fault;
const push := parser.push;

/// A model and its description.
pub const Known := struct {
    type: type;
    table: model.Table;
    fields: Slice(*Field);
};

/// A column of a table, of a query in `from`, or of the answer.
pub const Field := struct {
    name: String;
    /// Without its `?`.
    type: type;
    is_nullable: b8;
    is_secret: b8 = false;
    /// An insert may leave it out: the database gives the key, and the model the default.
    is_filled: b8 = false;
    is_version: b8 = false;
    /// Its value is a `cast`.
    is_cast: b8 = false;
    /// The holes whose values its own is made of.
    flows: Slice(*u64) = .{};
};

/// What the value of a hole must be.
pub const Wanted := struct {
    type: type;
    is_secret: b8;
};

/// Text to put in place of `start .. end` of the statement.
pub const Edit := struct {
    start: u64;
    end: u64;
    text: String;
};

pub const Answer := struct {
    /// Empty for a statement that gives no rows.
    fields: Slice(*Field);
    /// The model whose whole row each row is, `noreturn` where the rows have a type of their own.
    whole: type;
    /// One for each hole, in order.
    wanted: Slice(*Wanted);
    /// Each `*` becomes the model's columns, so a column the table has and the model does not never shifts a row, and an
    /// insert gets the defaults it leaves out.
    edits: Slice(*Edit);
    /// It changes rows, so a caller that wants only its first one still runs it to its end.
    is_write: b8;
};

pub const known := fn(M: type) -> Known {
    let table := model.describe(M);
    let mut fields := list.DynamicArray(Field).create(meta.arena());
    let mut index: u64 = 0;
    for field in meta.fields(M) {
        if meta.tag_find(field, model.Skip) is .some(_) {
            continue;
        }
        let column := &table.columns[index];
        push(
            &mut fields,
            Field.{
                name = column.name,
                type = model.inner_type(field.type),
                is_nullable = column.is_nullable,
                is_secret = column.is_secret,
                is_filled = column.default is .some(_) or (table.is_key_given and index == table.key),
                is_version = column.is_version,
            },
        );
        index += 1;
    }
    return .{ type = M, table, fields = fields.items };
};

/// `holes` are the bytes of the statement at which its `?` stand.
pub const check := fn(
    models: Slice(*Known),
    statement: parser.Statement,
    holes: Slice(*u64),
) -> Result(Answer, Failure) {
    let mut checker: Checker = .{
        models,
        wanted = list.DynamicArray(Wanted).create(meta.arena()),
        edits = list.DynamicArray(Edit).create(meta.arena()),
    };
    for _ in holes {
        push(&mut checker.wanted, .{ type = noreturn, is_secret = false });
    }
    let shape := switch statement {
        case .select(query): { checker.select(query, .none, true)! };
        case .insert(insert): { checker.insert(insert)! };
        case .update(update): { checker.update(update)! };
        case .delete(delete): { checker.delete(delete)! };
    };
    for index in 0 .. holes.count {
        if checker.wanted.items[index].type == noreturn {
            let message := "nothing here tells this value's type; write `cast({value} as integer)`, `real`, `text` or `blob`";
            return .error(fault(holes[index], message));
        }
    }
    return .value(
        .{
            fields = shape.fields,
            whole = shape.whole,
            wanted = checker.wanted.items,
            edits = checker.edits.items,
            is_write = not (statement is .select(_)),
        },
    );
};

const Checker := struct {
    models: Slice(*Known);
    wanted: Wanted[];
    edits: Edit[];
};

/// The rows of a query.
const Shape := struct {
    fields: Slice(*Field) = .{};
    whole: type = noreturn;
};

/// One table in `from`, under the name the statement gives it.
const Relation := struct {
    alias: String;
    fields: Slice(*Field);
    whole: type = noreturn;
    /// An outer join may leave its row out.
    is_outer: b8 = false;
    /// The table a recursive query is making, read by that query itself.
    is_recursive: b8 = false;
    /// Columns `using` made one with an earlier table's.
    merged: Slice(*Name) = .{};
};

/// A column of the answer, which `group by`, `having` and `order by` may name.
const Output := struct {
    field: Field;
    /// `.none` for one a `*` stands for.
    value: ?*Expression = .none;
    has_aggregate: b8 = false;
};

/// What names mean at one place. A query inside another sees the outer one's tables too.
const Scope := struct {
    relations: Relation[];
    outer: ?*mut Scope;
    common: Relation[];
    outputs: Slice(*Output) = .{};
    /// Each column of the answer needs a name, since a field or another query's column is called so.
    is_named: b8 = true;
    /// What `group by` lists, with the expression in place of an alias.
    groups: Slice(**Expression) = .{};
    is_in_aggregate: b8 = false;
    /// Inside an expression `group by` lists, which has one value for the whole group.
    is_in_group: b8 = false;
    /// Where an aggregate first stood.
    aggregate: ?u64 = .none;
    /// Where a column first stood that is neither in an aggregate nor in `group by`.
    bare: ?u64 = .none;
    /// How many columns of this query and of those around it the aggregate being read has named.
    reads_own: u64 = 0;
    reads_outer: u64 = 0;
};

const scope_create := fn(outer: ?*mut Scope) -> Scope {
    return .{
        relations = list.DynamicArray(Relation).create(meta.arena()),
        outer,
        common = list.DynamicArray(Relation).create(meta.arena()),
    };
};

/// A column by its table and its place there.
const Place := struct {
    relation: u64;
    field: u64;
};

const Literal := enum {
    none;
    null;
    number;
    real;
    text;
};

/// What an expression is.
const Meaning := struct {
    /// `noreturn` while it is unknown, as a hole's or `null`'s.
    type: type;
    is_nullable: b8 = false;
    is_secret: b8 = false;
    hole: ?u64 = .none;
    literal: Literal = .none;
    /// A text literal's text, or a column's name.
    text: String = "";
    /// An integer literal's value.
    number: ?s64 = .none;
    /// A literal that is not zero, so dividing by it always gives a number.
    is_nonzero: b8 = false;
    /// Never an infinity, two of which may make a NaN, and that is null to SQLite. An integer never is one.
    is_finite: b8 = false;
    /// The program says it means this class, whatever is lost.
    is_cast: b8 = false;
    /// The holes whose values it is made of, which are as secret as whatever it meets.
    flows: Slice(*u64) = .{};
};

/// An expression's meaning and where it stands.
const Placed := struct {
    meaning: Meaning;
    start: u64;
};

/// Types a hole. One that meets several values, as in `{x} in (t.small, t.big)`, or that a recursive query reads again,
/// has the type that all of them go together with.
const Checker.want := fn(checker: *mut Checker, hole: u64, T: type, start: u64) -> Result(void, Failure) {
    let wanted := &mut checker.wanted.items[hole];
    let held := model.inner_type(wanted.type);
    let met := model.inner_type(T);
    let .some(joined) := type_joined(held, met) else {
        let message := f"the value that meets this one is {named(held)} beside another, and this is {named(met)}; a literal among them stands after the column whose type it takes";
        return .error(fault(start, message));
    };
    let may_be_none := meta.generic(wanted.type) == Option or meta.generic(T) == Option;
    wanted.type = if may_be_none { Option(joined) } else { joined };
};

/// Values meet, and one of them is secret: whoever sees what the others were learns of it.
const Checker.met := fn(checker: *mut Checker, is_secret: b8, flows: Slice(*u64)) {
    if is_secret {
        for hole in flows {
            checker.wanted.items[*hole].is_secret = true;
        }
    }
};

const flows_joined := fn(left: Slice(*u64), right: Slice(*u64)) -> Slice(*u64) {
    if right.count == 0 {
        return left;
    }
    let mut joined := list.DynamicArray(u64).create(meta.arena());
    for flows in (left, right) {
        for hole in flows {
            let mut is_there: b8 = false;
            for before in joined.items {
                is_there = is_there or *before == *hole;
            }
            if not is_there {
                push(&mut joined, *hole);
            }
        }
    }
    return joined.items;
};

// Queries.

const Checker.select := fn(
    checker: *mut Checker,
    query: *parser.Select,
    outer: ?*mut Scope,
    is_named: b8,
) -> Result(Shape, Failure)
limit depth parser.DEPTH_MAX
{
    let mut shared := scope_create(outer);
    for common in query.common_tables {
        checker.common_check(common, &shared)!;
        let relation := if query.is_recursive and sources_named(common.query, common.name.text) > 0 {
            checker.recursive(common, &mut shared)!
        } else {
            common_relation(common, checker.select(common.query, .some(&mut shared), common.columns.count == 0)!)!
        };
        push(&mut shared.common, relation);
    }

    let is_compound := query.cores.count > 1;
    let mut shape: Shape = .{};
    let mut last := scope_create(.some(&mut shared));
    for index in 0 .. query.cores.count {
        last = scope_create(.some(&mut shared));
        // A union's columns are called as those of its first select.
        last.is_named = is_named and index == 0;
        let core := checker.core(&query.cores[index], &mut last)!;
        shape = if index == 0 { core } else { checker.shapes_joined(shape, core, query.cores[index].start)! };
    }

    if is_compound {
        last = scope_create(.some(&mut shared));
        let mut outputs := list.DynamicArray(Output).create(meta.arena());
        for field in shape.fields {
            push(&mut outputs, .{ field = *field });
        }
        last.outputs = outputs.items;
    }
    for order in query.orders {
        checker.order(order.value, is_compound or query.cores[0].is_distinct, &mut last)!;
    }
    bare_check(&last)!;
    for bound in (query.row_limit, query.row_offset) {
        if let .some(count) := bound {
            let mut empty := scope_create(.none);
            let meaning := checker.expression(count, &mut empty)!;
            aggregate_refuse(&empty)!;
            checker.count_check(meaning, count.start)!;
        }
    }
    return shape;
};

/// `limit` and `offset` take a whole number and no null.
const Checker.count_check := fn(checker: *mut Checker, meaning: Meaning, start: u64) -> Result(void, Failure) {
    if let .some(hole) := meaning.hole {
        return checker.want(hole, u64, start);
    }
    let is_negative := meaning.number.or(0) < 0;
    if meaning.is_nullable or is_negative or not (meta.kind(meaning.type) is .integer) {
        return .error(fault(start, "a number of rows stands here, whole, never null and not below zero"));
    }
};

/// The rows of a union or of `distinct` have only the answer's own columns left to be ordered by. A number is a column's
/// place to SQLite, and any other literal orders nothing.
const Checker.order := fn(
    checker: *mut Checker,
    value: *Expression,
    is_answer_alone: b8,
    here: *mut Scope,
) -> Result(void, Failure) {
    if let .column(name) := value.form and name.qualifier.count == 0 and output_find(here, name.text) is .some(_) {
        return .value;
    }
    if is_answer_alone {
        for output in here.outputs {
            if let .some(written) := output.value and same_expression(value, written, here) {
                return .value;
            }
        }
        return .error(
            fault(value.start, "after `distinct` or `union` rows are ordered by the columns of the answer, by name"),
        );
    }
    let is_aggregated := here.aggregate is .some(_) or here.groups.count > 0;
    let meaning := checker.expression(value, here)!;
    if meaning.literal != .none {
        return .error(
            fault(value.start, "a number here is a column's place and any other literal nothing; name the column"),
        );
    }
    if not is_aggregated {
        aggregate_refuse(here)!;
    }
};

const output_find := fn(here: *Scope, name: String) -> ?*Output {
    for output in here.outputs {
        if text.equal_ignore_ascii_case(output.field.name, name) {
            return .some(output);
        }
    }
    return .none;
};

const aggregate_refuse := fn(here: *Scope) -> Result(void, Failure) {
    if let .some(offset) := here.aggregate {
        let message := "no rows are gathered here for an aggregate; it stands in what a `select` gives, or in `having`";
        return .error(fault(offset, message));
    }
};

const bare_check := fn(here: *Scope) -> Result(void, Failure) {
    if let .some(offset) := here.bare and (here.aggregate is .some(_) or here.groups.count > 0) {
        let message := "beside an aggregate this comes from no particular row; add it to `group by`, or take its `min` or `max`";
        return .error(fault(offset, message));
    }
};

const Checker.common_check := fn(
    checker: *Checker,
    common: *parser.CommonTable,
    shared: *Scope,
) -> Result(void, Failure) {
    let name := common.name.text;
    for of_model in checker.models {
        if text.equal_ignore_ascii_case(of_model.table.name, name) {
            return .error(fault(common.name.start, f"`{name}` is a model's table; call this one otherwise"));
        }
    }
    for before in shared.common.items {
        if text.equal_ignore_ascii_case(before.alias, name) {
            return .error(fault(common.name.start, f"`with` names `{name}` twice"));
        }
    }
    for index in 0 .. common.columns.count {
        for earlier in 0 .. index {
            if text.equal_ignore_ascii_case(common.columns[earlier].text, common.columns[index].text) {
                return .error(fault(common.columns[index].start, f"`{common.columns[index].text}` is named twice"));
            }
        }
    }
};

/// How many tables called `name` the selects of `query` read, those of queries inside them left out.
const sources_named := fn(query: *parser.Select, name: String) -> u64 {
    let mut count: u64 = 0;
    for core in query.cores {
        for source in core.sources {
            if let .table(table) := source.what and text.equal_ignore_ascii_case(*table, name) {
                count += 1;
            }
        }
    }
    return count;
};

/// A table made of itself: its first select says what the rows are, and the second adds to them until they no longer
/// change, as `1` and then `level + 1` are an `s64` and no literal.
const Checker.recursive := fn(
    checker: *mut Checker,
    common: *parser.CommonTable,
    shared: *mut Scope,
) -> Result(Relation, Failure)
limit depth parser.DEPTH_MAX
{
    let query := common.query;
    let start := common.name.start;
    let is_plain := query.cores.count == 2 and sources_named(query, common.name.text) == 1;
    if not is_plain or (query.cores[1].compound != .union_distinct and query.cores[1].compound != .union_all) {
        let message := "a table made of itself is `select ... union all select ...`, whose second select reads it once";
        return .error(fault(start, message));
    }
    let is_named := common.columns.count == 0;
    // Each time the whole query is read, it makes the same edits.
    let seen := checker.edits.items.count;
    let first := parser.Select.{
        common_tables = query.common_tables,
        is_recursive = query.is_recursive,
        cores = query.cores[0 .. 1],
        orders = .{},
        row_limit = .none,
        row_offset = .none,
        start = query.start,
    };
    let mut relation := common_relation(common, checker.select(&first, .some(shared), is_named)!)!;
    // A type only widens, a column only becomes nullable or secret, so this ends.
    loop limit none {
        checker.edits.truncate(seen);
        relation.is_recursive = true;
        push(&mut shared.common, relation);
        let shape := checker.select(query, .some(shared), is_named)!;
        shared.common.truncate(shared.common.items.count - 1);
        let next := common_relation(common, shape)!;
        if fields_same(relation.fields, next.fields) {
            return .value(next);
        }
        relation = next;
    }
};

const fields_same := fn(left: Slice(*Field), right: Slice(*Field)) -> b8 {
    for index in 0 .. left.count {
        let one := &left[index];
        let other := &right[index];
        if one.type != other.type or one.is_nullable != other.is_nullable or one.is_secret != other.is_secret or
            one.flows.count != other.flows.count {
                return false;
            }
    }
    return true;
};

const common_relation := fn(common: *parser.CommonTable, shape: Shape) -> Result(Relation, Failure) {
    if common.columns.count == 0 {
        return .value(.{ alias = common.name.text, fields = shape.fields });
    }
    if common.columns.count != shape.fields.count {
        let message := f"`{common.name.text}` names {common.columns.count} columns and its query gives {shape.fields.count}";
        return .error(fault(common.name.start, message));
    }
    let mut fields := list.DynamicArray(Field).create(meta.arena());
    for index in 0 .. shape.fields.count {
        let mut field := shape.fields[index];
        field.name = common.columns[index].text;
        push(&mut fields, field);
    }
    return .value(.{ alias = common.name.text, fields = fields.items });
};

/// The rows of two selects as one. `intersect` and `union` compare them, so the holes of a column learn what it holds.
const Checker.shapes_joined := fn(
    checker: *mut Checker,
    left: Shape,
    right: Shape,
    start: u64,
) -> Result(Shape, Failure) {
    if left.fields.count != right.fields.count {
        let message := f"this select gives {right.fields.count} columns and the one before it {left.fields.count}";
        return .error(fault(start, message));
    }
    let mut fields := list.DynamicArray(Field).create(meta.arena());
    for index in 0 .. left.fields.count {
        let mut field := left.fields[index];
        let other := &right.fields[index];
        let .some(joined) := type_joined(field.type, other.type) else {
            let message := f"`{field.name}` is {named(other.type)} here and {named(field.type)} in the select before it";
            return .error(fault(start, message));
        };
        real_check(joined, field.type, start)!;
        real_check(joined, other.type, start)!;
        field.type = joined;
        field.is_nullable = field.is_nullable or other.is_nullable;
        field.is_secret = field.is_secret or other.is_secret;
        field.is_cast = field.is_cast and other.is_cast;
        field.flows = flows_joined(field.flows, other.flows);
        checker.met(field.is_secret, field.flows);
        push(&mut fields, field);
    }
    let whole := if left.whole == right.whole { left.whole } else { noreturn };
    return .value(.{ fields = fields.items, whole });
};

const Checker.core := fn(checker: *mut Checker, core: *parser.Core, here: *mut Scope) -> Result(Shape, Failure)
limit depth parser.DEPTH_MAX
{
    checker.sources(core.sources, here)!;
    if let .some(condition) := core.condition {
        _ = checker.condition(condition, here)!;
    }
    aggregate_refuse(here)!;
    // What the conditions name stands beside no aggregate.
    here.bare = .none;

    here.groups = groups_read(core, here);
    for group in here.groups {
        let meaning := checker.expression(*group, here)!;
        if meaning.literal != .none {
            return .error(fault(group.start, "a literal groups nothing; name the column"));
        }
    }
    if let .some(offset) := here.aggregate {
        return .error(fault(offset, "rows are grouped before an aggregate reads them, so none stands in `group by`"));
    }

    let shape := checker.items(core.items, here)!;
    if let .some(having) := core.having {
        _ = checker.condition(having, here)!;
    }
    bare_check(here)!;
    for relation in here.relations.items {
        if relation.is_recursive and (here.aggregate is .some(_) or here.groups.count > 0) {
            return .error(fault(core.start, "SQLite gathers no rows of a table that is still being made"));
        }
    }
    return shape;
};

/// A name in `group by` is a column of a table before it is one of the answer.
const groups_read := fn(core: *parser.Core, here: *Scope) -> Slice(**Expression) {
    let mut groups := list.DynamicArray(*Expression).create(meta.arena());
    for group in core.groups {
        let mut value := *group;
        if let .column(name) := group.form and name.qualifier.count == 0 {
            let mut is_column: b8 = false;
            for relation in here.relations.items {
                is_column = is_column or field_find(relation.fields, name.text) is .some(_);
            }
            for item in core.items {
                if let .value(written) := item.what and not is_column and text.equal_ignore_ascii_case(
                    item.alias,
                    name.text,
                ) {
                    value = *written;
                }
            }
        }
        push(&mut groups, value);
    }
    return groups.items;
};

const Checker.sources := fn(
    checker: *mut Checker,
    sources: Slice(*parser.Source),
    here: *mut Scope,
) -> Result(void, Failure)
limit depth parser.DEPTH_MAX
{
    for source in sources {
        let mut relation: Relation = switch source.what {
            case .table(name): { checker.relation(*name, source.start, here)! };
            case .query(query): {
                let shape := checker.select(*query, here.outer, true)!;
                .{ alias = source.alias, fields = shape.fields }
            };
        };
        relation.alias = source.alias;
        for other in here.relations.items {
            if text.equal_ignore_ascii_case(other.alias, relation.alias) {
                let message := f"two tables are called `{relation.alias}` here; name one, `{relation.alias} as other`";
                return .error(fault(source.start, message));
            }
        }
        if source.using_columns.count > 0 {
            if source.join == .right or source.join == .full {
                let message := "after a right or full join `using` hides which side is missing; write `on`";
                return .error(fault(source.start, message));
            }
            // `using` sees the tables of this `from` that stand before it, and no query around.
            let mut before_it := scope_create(.none);
            for other in here.relations.items {
                push(&mut before_it.relations, *other);
            }
            for name in source.using_columns {
                let before := checker.column(name, &mut before_it)!;
                let .some(after) := field_find(relation.fields, name.text) else {
                    return .error(unknown_column(name, relation.fields, relation.alias));
                };
                _ = checker.paired(before, field_meaning(after, after.is_nullable), name.start)!;
            }
            relation.merged = source.using_columns;
        }
        push(&mut here.relations, relation);
        if let .some(condition) := source.condition {
            _ = checker.condition(condition, here)!;
        }
        let last := here.relations.items.count - 1;
        if source.join == .left or source.join == .full {
            here.relations.items[last].is_outer = true;
        }
        if source.join == .right or source.join == .full {
            for index in 0 .. last {
                here.relations.items[index].is_outer = true;
            }
        }
    }
};

const Checker.relation := fn(
    checker: *Checker,
    name: String,
    start: u64,
    here: *mut Scope,
) -> Result(Relation, Failure) {
    let mut above: ?*mut Scope = .some(here);
    let mut steps: u64 = 0;
    while let .some(looked) := above limit none {
        for common in looked.common.items {
            if text.equal_ignore_ascii_case(common.alias, name) {
                // The select itself is two steps in, its own `with` between them; a query inside it is further.
                if common.is_recursive and steps != 2 {
                    return .error(
                        fault(start, f"SQLite reads `{name}` in the `from` of its own select and in no query inside"),
                    );
                }
                return .value(*common);
            }
        }
        above = looked.outer;
        steps += 1;
    }
    for candidate in checker.models {
        if text.equal_ignore_ascii_case(candidate.table.name, name) {
            return .value(.{ alias = name, fields = candidate.fields, whole = candidate.type });
        }
    }
    return .error(fault(start, f"no model has the table `{name}`{nearest(name, relation_names(checker, here))}"));
};

/// The names a table may be called here, for the message of one that is none: the `with` queries and the models. Only
/// a statement that has a mistake pays for the list.
const relation_names := fn(checker: *Checker, here: *mut Scope) -> Slice(*String) {
    let mut names := list.DynamicArray(String).create(meta.arena());
    let mut above: ?*mut Scope = .some(here);
    while let .some(looked) := above limit none {
        for common in looked.common.items {
            push(&mut names, common.alias);
        }
        above = looked.outer;
    }
    for candidate in checker.models {
        push(&mut names, candidate.table.name);
    }
    return names.items;
};

const Checker.items := fn(checker: *mut Checker, items: Slice(*parser.Item), here: *mut Scope) -> Result(Shape, Failure)
limit depth parser.DEPTH_MAX
{
    let mut outputs := list.DynamicArray(Output).create(meta.arena());
    let mut whole: type = noreturn;
    for item in items {
        let before := outputs.items.count;
        switch item.what {
            case .value(value): {
                let aggregate := here.aggregate;
                here.aggregate = .none;
                let meaning := checker.expression(*value, here)!;
                let field := output_field(item, *value, meaning, here.is_named)!;
                push(&mut outputs, .{ field, value = .some(*value), has_aggregate = here.aggregate is .some(_) });
                here.aggregate = either(aggregate, here.aggregate);
            };
            case .everything: {
                whole = checker.star(item, "", here, &mut outputs)!;
            };
            case .all_of(alias): {
                whole = checker.star(item, *alias, here, &mut outputs)!;
            };
        }
        for index in before .. outputs.items.count {
            let name := outputs.items[index].field.name;
            for earlier in 0 .. index {
                if here.is_named and text.equal_ignore_ascii_case(outputs.items[earlier].field.name, name) {
                    let message := f"two columns of the answer are called `{name}`; name one, `... as other_{name}`";
                    return .error(fault(item.start, message));
                }
            }
        }
    }
    let mut fields := list.DynamicArray(Field).create(meta.arena());
    for output in outputs.items {
        push(&mut fields, output.field);
    }
    here.outputs = outputs.items;
    return .value(.{ fields = fields.items, whole = if items.count == 1 { whole } else { noreturn } });
};

/// Writes a `*` out as its columns, and gives the model where they are one model's whole row.
const Checker.star := fn(
    checker: *mut Checker,
    item: *parser.Item,
    alias: String,
    here: *mut Scope,
    outputs: *mut Output[],
) -> Result(type, Failure) {
    let mut spelled := text.Buffer.create(meta.arena());
    let mut whole: type = noreturn;
    let mut found: u64 = 0;
    for position in 0 .. here.relations.items.count {
        let relation := here.relations.items[position];
        if alias.count > 0 and not text.equal_ignore_ascii_case(relation.alias, alias) {
            continue;
        }
        found += 1;
        whole = if found == 1 and not relation.is_outer { relation.whole } else { noreturn };
        for index in 0 .. relation.fields.count {
            let mut output := relation.fields[index];
            output.is_nullable = output.is_nullable or relation.is_outer;
            push(outputs, .{ field = output });
            if not is_grouped(here, .{ relation = position, field = index }) {
                here.bare = either(here.bare, .some(item.start));
            }
            let separator := if spelled.view().count > 0 { ", " } else { "" };
            let column := f"{model.name_quoted(relation.alias)}.{model.name_quoted(output.name)}";
            model.written(spelled.write(separator));
            model.written(spelled.write(column));
        }
    }
    if found == 0 {
        return .error(unknown_alias(alias, item.start, here));
    }
    push(&mut checker.edits, .{ start = item.start, end = item.end, text = spelled.view() });
    return .value(whole);
};

const output_field := fn(
    item: *parser.Item,
    value: *Expression,
    meaning: Meaning,
    is_named: b8,
) -> Result(Field, Failure) {
    let name := if item.alias.count > 0 {
        item.alias
    } else if value.form is .column(_) {
        meaning.text
    } else {
        ""
    };
    if is_named and name.count == 0 {
        return .error(fault(item.start, "this column of the answer needs a name, `... as total`"));
    }
    if is_named and not is_field_name(name) {
        let message := f"no field is called `{name}`, which nya keeps for itself or cannot spell; write `... as other_name`";
        return .error(fault(item.start, message));
    }
    if meaning.type == noreturn {
        let message := "nothing tells this column's type; write `cast(... as integer)`, `real`, `text` or `blob`";
        return .error(fault(item.start, message));
    }
    return .value(
        .{
            name,
            type = meaning.type,
            is_nullable = meaning.is_nullable,
            is_secret = meaning.is_secret,
            is_cast = meaning.is_cast,
            flows = meaning.flows,
        },
    );
};

const WORDS_OF_NYA: Slice(*String) = .{
    "scope",
    "const",
    "let",
    "mut",
    "pub",
    "fn",
    "struct",
    "union",
    "distinct",
    "switch",
    "case",
    "loop",
    "limit",
    "break",
    "continue",
    "return",
    "defer",
    "asm",
    "quote",
    "requires",
    "block",
    "if",
    "else",
    "while",
    "for",
    "in",
    "unroll",
    "and",
    "or",
    "not",
    "is",
    "with",
    "tail",
    "true",
    "false",
    "enum",
};

const is_field_name := fn(name: String) -> b8 {
    for word in WORDS_OF_NYA {
        if *word == name {
            return false;
        }
    }
    for byte in name.bytes() {
        if not text.is_letter_or_digit(*byte) and *byte != '_' {
            return false;
        }
    }
    return not text.is_digit(name.bytes()[0]);
};

// Statements that write.

const Checker.target := fn(checker: *Checker, name: Name) -> Result(*Known, Failure) {
    for candidate in checker.models {
        if text.equal_ignore_ascii_case(candidate.table.name, name.text) {
            return .value(candidate);
        }
    }
    let mut names := list.DynamicArray(String).create(meta.arena());
    for candidate in checker.models {
        push(&mut names, candidate.table.name);
    }
    return .error(fault(name.start, f"no model has the table `{name.text}`{nearest(name.text, names.items)}"));
};

const Checker.insert := fn(checker: *mut Checker, insert: parser.Insert) -> Result(Shape, Failure) {
    let target := checker.target(insert.table)!;
    let mut filled := list.DynamicArray(*Field).create(meta.arena());
    for name in insert.columns {
        let .some(field) := field_find(target.fields, name.text) else {
            return .error(unknown_column(name, target.fields, target.table.name));
        };
        for before in filled.items {
            if before.name == field.name {
                return .error(fault(name.start, f"`{field.name}` is filled twice"));
            }
        }
        push(&mut filled, field);
    }
    for field in target.fields {
        let mut is_there := field.is_filled;
        for given in filled.items {
            is_there = is_there or given.name == field.name;
        }
        if not is_there {
            let message := if field.is_secret {
                f"`{field.name}` is a secret, whose default stays out of the SQL, so an insert gives it a value"
            } else {
                f"`{field.name}` has no default, so an insert gives it a value"
            };
            return .error(fault(insert.table.start, message));
        }
    }

    for row in insert.rows {
        if row.values.count != filled.items.count {
            return .error(fault(row.start, f"{row.values.count} values for {filled.items.count} columns"));
        }
        let mut empty := scope_create(.none);
        for index in 0 .. row.values.count {
            checker.assigned(filled.items[index], row.values[index], &mut empty)!;
        }
        aggregate_refuse(&empty)!;
    }
    if let .some(query) := insert.query {
        let shape := checker.select(query, .none, false)!;
        if shape.fields.count != filled.items.count {
            let message := f"the select gives {shape.fields.count} columns for {filled.items.count}";
            return .error(fault(query.start, message));
        }
        for index in 0 .. shape.fields.count {
            let given := &shape.fields[index];
            checker.accepted(filled.items[index], field_meaning(given, given.is_nullable), query.start)!;
        }
    }
    checker.defaults_write(target, insert, filled.items);

    if let .some(conflict) := insert.conflict {
        let written := Relation.{ alias = insert.alias, fields = target.fields, whole = target.type };
        checker.conflict(target, conflict, insert.table.start, written)!;
    }
    return checker.items_returned(insert.returned, target);
};

/// Writes the model's defaults for the columns the insert leaves out, since the table may have been made with others. They
/// stand before the values the statement gives: `insert into t ("done", "title") values (0, ?)`.
const Checker.defaults_write := fn(
    checker: *mut Checker,
    target: *Known,
    insert: parser.Insert,
    filled: Slice(**Field),
) {
    let mut names := text.Buffer.create(meta.arena());
    let mut values := queries.Builder.create(meta.arena());
    for index in 0 .. target.fields.count {
        let field := &target.fields[index];
        let mut is_given := target.table.is_key_given and index == target.table.key;
        for given in filled {
            is_given = is_given or given.name == field.name;
        }
        if not is_given {
            model.written(names.write(f"{model.name_quoted(field.name)}, "));
            model.written(model.literal_write(&mut values, target.table.columns[index].default.or(.null)));
            model.written(values.write(", "));
        }
    }
    if names.view().count == 0 {
        return;
    }
    let first := &insert.columns[0];
    let text_named := f"{names.view()}{model.name_quoted(first.text)}".copy(meta.arena());
    push(&mut checker.edits, .{ start = first.start, end = first.end, text = model.written(text_named) });
    let literals := values.finish().source();
    for row in insert.rows {
        let opened := f"({literals}".copy(meta.arena());
        push(&mut checker.edits, .{ start = row.start, end = row.start + 1, text = model.written(opened) });
    }
    if let .some(query) := insert.query {
        for core in query.cores {
            let kept := if core.is_distinct { "distinct " } else { "" };
            let head := f"select {kept}{literals}".copy(meta.arena());
            push(&mut checker.edits, .{ start = core.start, end = core.head_end, text = model.written(head) });
        }
    }
};

const Checker.conflict := fn(
    checker: *mut Checker,
    target: *Known,
    conflict: parser.Conflict,
    start: u64,
    written: Relation,
) -> Result(void, Failure) {
    for (index, name) in conflict.columns |> iter.enumerate() {
        if field_find(target.fields, name.text) is .none {
            return .error(unknown_column(name, target.fields, target.table.name));
        }
        if is_among(conflict.columns[0 .. index], name.text) {
            return .error(fault(name.start, f"`{name.text}` is named twice"));
        }
    }
    if conflict.columns.count > 0 and not is_unique_set(&target.table, conflict.columns) {
        let message := "no rule makes these columns unique together; tag them `#orm.Unique`";
        return .error(fault(conflict.columns[0].start, message));
    }
    if conflict.assignments.count > 0 and conflict.columns.count == 0 {
        return .error(fault(start, "`do update` names the unique columns it watches, `on conflict (name)`"));
    }
    // Both rows have every column, so a name alone means the one in the table.
    let mut both := scope_create(.none);
    push(&mut both.relations, written);
    push(&mut both.relations, .{ alias = "excluded", fields = target.fields, merged = names_of(&target.table) });
    if conflict.assignments.count > 0 {
        checker.assignments(target, conflict.assignments, start, &mut both)!;
    }
    if let .some(condition) := conflict.condition {
        _ = checker.condition(condition, &mut both)!;
    }
    aggregate_refuse(&both)!;
};

const names_of := fn(table: *model.Table) -> Slice(*Name) {
    let mut names := list.DynamicArray(Name).create(meta.arena());
    for column in table.columns {
        push(&mut names, .{ text = column.name, start = 0, end = 0 });
    }
    return names.items;
};

const is_unique_set := fn(table: *model.Table, names: Slice(*Name)) -> b8 {
    if names.count == 1 and text.equal_ignore_ascii_case(names[0].text, table.columns[table.key].name) {
        return true;
    }
    for index in table.indexes {
        if not index.is_unique or index.columns.count != names.count {
            continue;
        }
        let mut matched: u64 = 0;
        for column in index.columns {
            for name in names {
                if text.equal_ignore_ascii_case(*column, name.text) {
                    matched += 1;
                }
            }
        }
        if matched == names.count {
            return true;
        }
    }
    return false;
};

const Checker.update := fn(checker: *mut Checker, update: parser.Update) -> Result(Shape, Failure) {
    let target := checker.target(update.table)!;
    for (index, source) in update.sources |> iter.enumerate() {
        if source.join == .right or source.join == .full {
            return .error(fault(source.start, "the updated table is always there, so these joins are inner or left"));
        }
        if source.using_columns.count > 0 and index + 1 < update.sources.count {
            let message := "in an `update` SQLite finds a column of `using` twice once another table follows; write `on`";
            return .error(fault(source.start, message));
        }
    }
    // The joins do not see the updated table, only `set` and `where` do.
    let mut joined := scope_create(.none);
    checker.sources(update.sources, &mut joined)!;
    let mut here := scope_create(.none);
    push(&mut here.relations, .{ alias = update.alias, fields = target.fields, whole = target.type });
    for (index, relation) in joined.relations.items |> iter.enumerate() {
        if text.equal_ignore_ascii_case(relation.alias, update.alias) {
            let message := f"the updated table is called `{update.alias}` too; name this one, `{relation.alias} as other`";
            return .error(fault(update.sources[index].start, message));
        }
        push(&mut here.relations, *relation);
    }
    checker.assignments(target, update.assignments, update.table.start, &mut here)!;
    if let .some(condition) := update.condition {
        _ = checker.condition(condition, &mut here)!;
    }
    aggregate_refuse(&here)!;
    return checker.items_returned(update.returned, target);
};

const Checker.delete := fn(checker: *mut Checker, delete: parser.Delete) -> Result(Shape, Failure) {
    let target := checker.target(delete.table)!;
    let mut here := scope_create(.none);
    push(&mut here.relations, .{ alias = delete.alias, fields = target.fields, whole = target.type });
    if let .some(condition) := delete.condition {
        _ = checker.condition(condition, &mut here)!;
    }
    aggregate_refuse(&here)!;
    return checker.items_returned(delete.returned, target);
};

/// `returning` sees the written table alone, and SQLite knows it there by its own name whatever the statement calls it.
const Checker.items_returned := fn(
    checker: *mut Checker,
    items: Slice(*parser.Item),
    target: *Known,
) -> Result(Shape, Failure) {
    if items.count == 0 {
        return .value(.{});
    }
    let mut here := scope_create(.none);
    push(&mut here.relations, .{ alias = target.table.name, fields = target.fields, whole = target.type });
    let shape := checker.items(items, &mut here)!;
    aggregate_refuse(&here)!;
    return shape;
};

const Checker.assignments := fn(
    checker: *mut Checker,
    target: *Known,
    assignments: Slice(*parser.Assignment),
    start: u64,
    here: *mut Scope,
) -> Result(void, Failure) {
    for position in 0 .. assignments.count {
        let assignment := &assignments[position];
        let .some(index) := target.table.column_find(assignment.column.text) else {
            return .error(unknown_column(&assignment.column, target.fields, target.table.name));
        };
        if index == target.table.key {
            return .error(fault(assignment.column.start, "a key never changes, since other rows refer to it"));
        }
        for earlier in 0 .. position {
            if text.equal_ignore_ascii_case(assignments[earlier].column.text, assignment.column.text) {
                return .error(fault(assignment.column.start, f"`{assignment.column.text}` is set twice"));
            }
        }
        checker.assigned(&target.fields[index], assignment.value, here)!;
    }
    for index in 0 .. target.fields.count {
        let name := target.fields[index].name;
        if target.fields[index].is_version and not is_version_raised(assignments, index, here) {
            let message := f"`Table.update` tells a stale row by `{name}`, so each write raises it: add `{name} = {name} + 1`";
            return .error(fault(start, message));
        }
    }
};

/// Whether the field at `index` of the written table, the first of `here`, becomes itself plus one.
const is_version_raised := fn(assignments: Slice(*parser.Assignment), index: u64, here: *Scope) -> b8 {
    for assignment in assignments {
        if let .binary(sum) := assignment.value.form and let .column(name) := sum.left.form and
            let .integer(digits) := sum.right.form and let .value(.some(place)) := place_find(here, name) {
                let is_same := text.equal_ignore_ascii_case(assignment.column.text, name.text);
                if sum.operator == .add and is_same and place == Place.{
                    relation = 0,
                    field = index,
                } and *digits == "1" {
                    return true;
                }
            }
    }
    return false;
};

const Checker.assigned := fn(
    checker: *mut Checker,
    field: *Field,
    value: *Expression,
    here: *mut Scope,
) -> Result(void, Failure) {
    let meaning := checker.expression(value, here)!;
    return checker.accepted(field, meaning, value.start);
};

/// Whether `field` holds what `meaning` gives.
const Checker.accepted := fn(
    checker: *mut Checker,
    field: *Field,
    meaning: Meaning,
    start: u64,
) -> Result(void, Failure) {
    checker.met(field.is_secret, meaning.flows);
    if meaning.literal == .null and not field.is_nullable {
        return .error(fault(start, f"`{field.name}` is never null; its field is no `?T`"));
    }
    if meaning.is_nullable and not field.is_nullable {
        let message := f"this may be null and `{field.name}` may not; write `coalesce(..., ...)` around it";
        return .error(fault(start, message));
    }
    if let .some(hole) := meaning.hole {
        return checker.want(hole, if field.is_nullable { Option(field.type) } else { field.type }, start);
    }
    if meaning.literal != .none {
        return literal_fits(meaning, field.type, start, f"`{field.name}`", true);
    }
    if meaning.type == field.type {
        return .value;
    }
    if not is_plain_number(field.type) or not is_plain_number(meaning.type) {
        return .error(fault(start, f"`{field.name}` is {named(field.type)}, and this is {named(meaning.type)}"));
    }
    return number_kept(field, meaning, start);
};

/// A number of another type goes into a column only where each value of its type fits, or where a `cast` says so.
const number_kept := fn(field: *Field, meaning: Meaning, start: u64) -> Result(void, Failure) {
    let is_whole := meta.kind(field.type) is .integer;
    if is_whole and is_real(meaning.type) {
        let message := f"`{field.name}` holds whole numbers; write `cast(... as integer)`, which cuts the fraction";
        return .error(fault(start, message));
    }
    let is_every_kept := meta.represents(field.type, meaning.type) or
    // A column never holds the upper half of a `u64`.
        (field.type == s64 and not is_real(meaning.type));
    if meaning.is_cast or is_every_kept {
        return .value;
    }
    let types := f"this is {named(meaning.type)}, and `{field.name}`, {named(field.type)}, does not hold every one";
    let help := if is_whole {
        "write `cast(... as integer)`, and one that does not fit fails on the table's `check`"
    } else {
        "write `cast(... as real)`, which rounds to the nearest"
    };
    return .error(fault(start, f"{types}; {help}"));
};

// Expressions.

/// Whether a literal is a value of `T`. One that is stored must also be in its range; one that is compared need not.
const literal_fits := fn(meaning: Meaning, T: type, start: u64, what: String, is_stored: b8) -> Result(void, Failure) {
    let class := model.class_of(T).or(.blob);
    let fits := switch meaning.literal {
        case .null, .none: { true };
        case .number: { class == .integer or class == .real };
        case .real: { class == .real };
        case .text: { class == .text };
    };
    if not fits {
        return .error(fault(start, f"{what} is {named(T)}, which this never is"));
    }
    if let .some(number) := meaning.number and is_stored and class == .integer {
        if not model.rule_holds(model.rule_of(T), number) {
            return .error(fault(start, f"{what} is {named(T)}, which never is {number}"));
        }
    }
    if meaning.literal == .text and meta.kind(T) is .enum {
        let mut names := list.DynamicArray(String).create(meta.arena());
        for variant in meta.type_info(T).variants {
            if variant.name == meaning.text {
                return .value;
            }
            push(&mut names, variant.name);
        }
        let close := nearest(meaning.text, names.items);
        return .error(fault(start, f"`{model.type_name(T)}` has no `{meaning.text}`{close}"));
    }
};

/// A condition, and whether it may be null, which `where` takes as false.
const Checker.condition := fn(checker: *mut Checker, value: *Expression, here: *mut Scope) -> Result(b8, Failure)
limit depth parser.DEPTH_MAX * 4
{
    let meaning := checker.expression(value, here)!;
    if let .some(hole) := meaning.hole {
        checker.want(hole, b8, value.start)!;
    } else if meaning.type != b8 and meaning.literal != .number and meaning.literal != .null {
        return .error(fault(value.start, f"a condition is true or false, and this is {named(meaning.type)}"));
    }
    return .value(meaning.is_nullable);
};

const answer := fn(T: type, is_nullable: b8) -> Result(Meaning, Failure) {
    return .value(.{ type = T, is_nullable });
};

const Checker.expression := fn(checker: *mut Checker, node: *Expression, here: *mut Scope) -> Result(Meaning, Failure)
limit depth parser.DEPTH_MAX * 4
{
    if here.is_in_group or here.is_in_aggregate {
        return checker.meaning(node, here);
    }
    for group in here.groups {
        here.is_in_group = here.is_in_group or same_expression(node, *group, here);
    }
    let meaning := checker.meaning(node, here)!;
    here.is_in_group = false;
    return .value(meaning);
};

const Checker.meaning := fn(checker: *mut Checker, node: *Expression, here: *mut Scope) -> Result(Meaning, Failure)
limit depth parser.DEPTH_MAX * 4
{
    return switch node.form {
        case .null: { .value(.{ type = noreturn, is_nullable = true, literal = .null }) };
        case .boolean(_): { answer(b8, false) };
        case .integer(digits): {
            let .some(number) := integer_value(*digits) else {
                return .error(fault(node.start, "SQLite holds no integer of this size and would read a real"));
            };
            .value(
                .{ type = s64, literal = .number, number = .some(number), is_nonzero = number != 0, is_finite = true },
            )
        };
        case .real(digits): {
            let is_plain := is_plain_real(*digits);
            .value(.{ type = f64, literal = .real, is_nonzero = is_plain and has_digit(*digits), is_finite = is_plain })
        };
        case .text(content): { .value(.{ type = String, literal = .text, text = *content }) };
        case .blob: { answer(Slice(*u8), false) };
        case .column(name): { checker.column(name, here) };
        case .hole(index): {
            .value(.{ type = noreturn, hole = .some(*index), flows = model.written(meta.arena().copy(.{ *index })) })
        };
        case .unary(unary): { checker.unary(unary.operator, unary.operand, here) };
        case .binary(binary): { checker.binary(binary.operator, binary.left, binary.right, here) };
        case .null_test(tested): {
            let operand := checker.expression(tested.operand, here)!;
            if operand.hole is .some(_) {
                return .error(fault(node.start, "whether a value is null is for the program to ask, before the query"));
            }
            answer(b8, false)
        };
        case .between(between): {
            let operand := checker.expression(between.operand, here)!;
            let low := checker.expression(between.low, here)!;
            let high := checker.expression(between.high, here)!;
            order_check(operand, low, between.low.start)!;
            order_check(operand, high, between.high.start)!;
            _ = checker.paired(operand, low, between.low.start)!;
            _ = checker.paired(operand, high, between.high.start)!;
            answer(b8, operand.is_nullable or low.is_nullable or high.is_nullable)
        };
        case .listed(listed): {
            let operand := checker.expression(listed.operand, here)!;
            for value in listed.values {
                let meaning := checker.expression(*value, here)!;
                if meaning.is_nullable {
                    return .error(fault(value.start, NULL_AMONG));
                }
                _ = checker.paired(operand, meaning, value.start)!;
            }
            answer(b8, operand.is_nullable)
        };
        case .selected(selected): {
            let operand := checker.expression(selected.operand, here)!;
            let field := checker.one_column(selected.query, here)!;
            if field.is_nullable {
                return .error(fault(selected.query.start, NULL_AMONG));
            }
            _ = checker.paired(operand, field_meaning(&field, false), selected.query.start)!;
            answer(b8, operand.is_nullable)
        };
        case .exists(query): {
            _ = checker.select(*query, .some(here), false)!;
            answer(b8, false)
        };
        case .subquery(query): {
            // It may find no row, and then it is null.
            let field := checker.one_column(*query, here)!;
            .value(field_meaning(&field, true))
        };
        case .cast(cast): { checker.cast(cast.operand, cast.class_name, node.start, here) };
        case .choice(choice): { checker.choice(choice, node.start, here) };
        case .call(call): { checker.call(call, node.start, here) };
    };
};

/// The number an integer literal stands for, `.none` past `s64.maximum`.
const integer_value := fn(digits: String) -> ?s64 {
    let bytes := digits.bytes();
    let is_hexadecimal := bytes.count > 1 and (bytes[1] == 'x' or bytes[1] == 'X');
    let mut number: u128 = 0;
    for index in (if is_hexadecimal { 2 } else { 0 }) .. bytes.count {
        if bytes[index] == '_' {
            continue;
        }
        number = number * (if is_hexadecimal { 16 } else { 10 }) + text.hex_digit_value(bytes[index]).or(0);
        if number > convert.exact(u128, s64.maximum) {
            return .none;
        }
    }
    return convert.checked(s64, number);
};

/// Written without an exponent and not at length, so it is neither an infinity nor rounded to zero.
const is_plain_real := fn(digits: String) -> b8 {
    return digits.count < 100 and text.find(digits, "e") is .none and text.find(digits, "E") is .none;
};

const has_digit := fn(digits: String) -> b8 {
    for byte in digits.bytes() {
        if *byte >= '1' and *byte <= '9' {
            return true;
        }
    }
    return false;
};

/// Whether two expressions of one query are the same text for SQLite, as `t.owner` and `owner` are.
const same_expression := fn(left: *Expression, right: *Expression, here: *Scope) -> b8
limit depth parser.DEPTH_MAX * 4
{
    return switch left.form {
        case .column(name): {
            if let .column(other) := right.form and let .value(.some(place)) := place_find(here, name) and
                let .value(.some(other_place)) := place_find(here, other) { place == other_place } else { false }
        };
        case .null: { right.form is .null };
        case .boolean(value): { if let .boolean(other) := right.form { *value == *other } else { false } };
        case .integer(digits): { if let .integer(other) := right.form { *digits == *other } else { false } };
        case .real(digits): { if let .real(other) := right.form { *digits == *other } else { false } };
        case .text(content): { if let .text(other) := right.form { *content == *other } else { false } };
        case .unary(unary): {
            if let .unary(other) := right.form {
                unary.operator == other.operator and same_expression(unary.operand, other.operand, here)
            } else {
                false
            }
        };
        case .binary(binary): {
            if let .binary(other) := right.form {
                binary.operator == other.operator and same_expression(binary.left, other.left, here) and
                    same_expression(binary.right, other.right, here)
            } else {
                false
            }
        };
        case .cast(cast): {
            if let .cast(other) := right.form {
                text.equal_ignore_ascii_case(cast.class_name, other.class_name) and
                    same_expression(cast.operand, other.operand, here)
            } else {
                false
            }
        };
        case .call(call): { if let .call(other) := right.form { same_call(call, other, here) } else { false } };
        // Two holes are two values. The rest is named by an alias.
        case _: { false };
    };
};

const same_call := fn(left: *parser.Call, right: *parser.Call, here: *Scope) -> b8
limit depth parser.DEPTH_MAX * 4
{
    let is_plain := left.filter is .none and right.filter is .none and not left.is_distinct and not right.is_distinct;
    let is_alike := text.equal_ignore_ascii_case(left.name, right.name) and left.is_star == right.is_star;
    if not is_plain or not is_alike or left.arguments.count != right.arguments.count {
        return false;
    }
    for index in 0 .. left.arguments.count {
        if not same_expression(left.arguments[index], right.arguments[index], here) {
            return false;
        }
    }
    return true;
};

const NULL_AMONG := "one null among these makes `not in` hold for no row; keep it out, `coalesce` or `is not null`";

const Checker.one_column := fn(checker: *mut Checker, query: *parser.Select, here: *mut Scope) -> Result(Field, Failure)
limit depth parser.DEPTH_MAX
{
    let shape := checker.select(query, .some(here), false)!;
    if shape.fields.count != 1 {
        return .error(fault(query.start, f"one value stands here, and this gives {shape.fields.count} columns"));
    }
    return shape.fields[0];
};

/// Where `name` stands among the tables of this query alone.
const place_find := fn(here: *Scope, name: *Name) -> Result(?Place, Failure) {
    let mut found: ?Place = .none;
    for index in 0 .. here.relations.items.count {
        let relation := &here.relations.items[index];
        if name.qualifier.count > 0 and not text.equal_ignore_ascii_case(relation.alias, name.qualifier) {
            continue;
        }
        if name.qualifier.count == 0 and is_among(relation.merged, name.text) {
            continue;
        }
        for position in 0 .. relation.fields.count {
            if not text.equal_ignore_ascii_case(relation.fields[position].name, name.text) {
                continue;
            }
            if found is .some(_) {
                let message := f"more than one table has `{name.text}`; say which, `{relation.alias}.{name.text}`";
                return .error(fault(name.start, message));
            }
            found = .some(.{ relation = index, field = position });
        }
    }
    return .value(found);
};

/// Whether `group by` lists the column itself.
const is_grouped := fn(here: *Scope, place: Place) -> b8 {
    for group in here.groups {
        if let .column(name) := group.form and let .value(.some(listed)) := place_find(here, name) and listed == place {
            return true;
        }
    }
    return false;
};

const Checker.column := fn(_: *Checker, name: *Name, here: *mut Scope) -> Result(Meaning, Failure) {
    let mut above: ?*mut Scope = .some(here);
    let mut steps: u64 = 0;
    while let .some(looked) := above limit none {
        if let .some(place) := place_find(looked, name)! {
            if not looked.is_in_aggregate and not looked.is_in_group and not is_grouped(looked, place) {
                looked.bare = either(looked.bare, .some(name.start));
            }
            read_count(here, steps);
            let relation := &looked.relations.items[place.relation];
            let field := &relation.fields[place.field];
            return .value(field_meaning(field, field.is_nullable or relation.is_outer));
        }
        if name.qualifier.count == 0 and steps == 0 {
            if let .some(output) := output_find(looked, name.text) {
                if output.has_aggregate and here.is_in_aggregate {
                    return .error(fault(name.start, AGGREGATE_TWICE));
                }
                return .value(field_meaning(&output.field, output.field.is_nullable));
            }
        }
        above = looked.outer;
        steps += 1;
    }
    return column_refused(name, here);
};

/// The name is in no scope. The columns it could have been are listed for the message here, where only a statement that
/// has a mistake pays for them.
const column_refused := fn(name: *Name, here: *mut Scope) -> Result(Meaning, Failure) {
    let mut above: ?*mut Scope = .some(here);
    let mut everything := list.DynamicArray(Field).create(meta.arena());
    let mut has_alias: b8 = false;
    while let .some(looked) := above limit none {
        for relation in looked.relations.items {
            if name.qualifier.count > 0 and not text.equal_ignore_ascii_case(relation.alias, name.qualifier) {
                continue;
            }
            has_alias = true;
            for field in relation.fields {
                push(&mut everything, *field);
            }
        }
        above = looked.outer;
    }
    if name.qualifier.count > 0 and not has_alias {
        return .error(unknown_alias(name.qualifier, name.start, here));
    }
    return .error(unknown_column(name, everything.items, name.qualifier));
};

/// A column `steps` queries out is read by each query on the way, so an aggregate knows it however deep in its argument
/// the name stands.
const read_count := fn(here: *mut Scope, steps: u64) {
    let mut above: ?*mut Scope = .some(here);
    let mut left := steps;
    while let .some(passed) := above limit none {
        if left == 0 {
            passed.reads_own += 1;
            return;
        }
        passed.reads_outer += 1;
        left -= 1;
        above = passed.outer;
    }
};

const AGGREGATE_TWICE := "an aggregate of an aggregate needs a query of its own in `from`";

const field_meaning := fn(field: *Field, is_nullable: b8) -> Meaning {
    return .{
        type = field.type,
        is_nullable,
        is_secret = field.is_secret,
        text = field.name,
        is_cast = field.is_cast,
        flows = field.flows,
    };
};

const is_among := fn(names: Slice(*Name), name: String) -> b8 {
    for candidate in names {
        if text.equal_ignore_ascii_case(candidate.text, name) {
            return true;
        }
    }
    return false;
};

const field_find := fn(fields: Slice(*Field), name: String) -> ?*Field {
    for field in fields {
        if text.equal_ignore_ascii_case(field.name, name) {
            return .some(field);
        }
    }
    return .none;
};

const unknown_column := fn(name: *Name, fields: Slice(*Field), owner: String) -> Failure {
    let mut names := list.DynamicArray(String).create(meta.arena());
    for field in fields {
        push(&mut names, field.name);
    }
    let place := if owner.count > 0 { f"`{owner}` has no column" } else { "no table here has a column" };
    let close := nearest(name.text, names.items);
    let hint := if owner.count == 0 and close.count == 0 { "; a text stands in single quotes" } else { close };
    return fault(name.end - name.text.count, f"{place} `{name.text}`{hint}");
};

const unknown_alias := fn(alias: String, start: u64, here: *mut Scope) -> Failure {
    let mut names := list.DynamicArray(String).create(meta.arena());
    let mut above: ?*mut Scope = .some(here);
    while let .some(looked) := above limit none {
        for relation in looked.relations.items {
            push(&mut names, relation.alias);
        }
        above = looked.outer;
    }
    return fault(start, f"no table here is called `{alias}`{nearest(alias, names.items)}");
};

/// `; did you mean ...`, or nothing where no name is near.
const nearest := fn(typed: String, names: Slice(*String)) -> String {
    let mut best: String = "";
    let mut distance: u64 = if typed.count < 6 { 2 } else { 3 };
    for name in names {
        if let .some(found) := text.edit_distance(typed, *name, distance) {
            if best.count == 0 or found < distance {
                best = *name;
                distance = found;
            }
        }
    }
    return if best.count > 0 { f"; did you mean `{best}`?" } else { "" };
};

const named := fn(T: type) -> String {
    return if T == noreturn { "of no known type" } else { f"a `{model.type_name(T)}`" };
};

/// A number with no meaning of its own, so it mixes with others.
const is_plain_number := fn(T: type) -> b8 {
    return meta.kind(T) is .integer or meta.kind(T) is .float;
};

/// The type of a place that holds both, `.none` where they do not go together.
const type_joined := fn(left: type, right: type) -> ?type {
    if left == right or right == noreturn {
        return .some(left);
    }
    if left == noreturn {
        return .some(right);
    }
    if not is_plain_number(left) or not is_plain_number(right) {
        return .none;
    }
    return .some(if meta.kind(left) is .float or meta.kind(right) is .float { f64 } else { s64 });
};

const is_real := fn(T: type) -> b8 {
    return meta.kind(T) is .float;
};

/// Two values that meet in a comparison. A hole takes the other's type.
const Checker.paired := fn(checker: *mut Checker, left: Meaning, right: Meaning, start: u64) -> Result(type, Failure) {
    checker.met(left.is_secret or right.is_secret, flows_joined(left.flows, right.flows));
    if left.literal == .null or right.literal == .null {
        return .value(if left.literal == .null { right.type } else { left.type });
    }
    if left.hole is .some(_) and right.hole is .some(_) {
        return .value(noreturn);
    }
    for (one, other) in ((left, right), (right, left)) {
        if let .some(hole) := one.hole {
            let wanted := model.inner_type(checker.wanted.items[hole].type);
            if other.literal != .none and wanted != noreturn {
                literal_fits(other, wanted, start, "the value it meets", false)!;
                return .value(wanted);
            }
            checker.want(hole, other.type, start)!;
            return .value(other.type);
        }
        if one.literal != .none and other.literal == .none {
            literal_fits(one, other.type, start, "the other side", false)!;
            return .value(other.type);
        }
    }
    let .some(joined) := type_joined(left.type, right.type) else {
        return .error(fault(start, f"this is {named(right.type)}, and the other side {named(left.type)}"));
    };
    return .value(joined);
};

/// An enum is stored by its name, so SQLite would order its values by their letters.
const order_check := fn(left: Meaning, right: Meaning, start: u64) -> Result(void, Failure) {
    if meta.kind(left.type) is .enum or meta.kind(right.type) is .enum {
        return .error(
            fault(start, "an enum is stored by its name, which has no order; list the values, `in ('low', 'high')`"),
        );
    }
};

/// Values one of which is taken, as those of `coalesce` or of a `case`, and their one type, which the holes among them
/// have too. The first `optional` of them may be `.none`.
const Checker.merged := fn(
    checker: *mut Checker,
    values: Slice(*Placed),
    optional: u64,
    start: u64,
) -> Result(Meaning, Failure) {
    let mut result: Meaning = .{ type = noreturn, is_finite = true };
    // A literal takes the type of the columns beside it, wherever it stands.
    for reads_literals in (false, true) {
        for value in values {
            let meaning := &value.meaning;
            if meaning.hole is .none and meaning.literal != .null and (meaning.literal != .none) == reads_literals {
                result.type = type_with(result.type, *meaning, value.start)!;
            }
        }
    }
    if result.type == noreturn {
        return .error(fault(start, "nothing tells this value's type; write `cast(... as integer)` around one of them"));
    }
    for index in 0 .. values.count {
        let meaning := &values[index].meaning;
        if meaning.hole is .none and meaning.literal != .null {
            real_check(result.type, meaning.type, values[index].start)!;
        }
        result.is_nullable = result.is_nullable or meaning.is_nullable;
        result.is_secret = result.is_secret or meaning.is_secret;
        result.is_finite = result.is_finite and meaning.is_finite;
        result.flows = flows_joined(result.flows, meaning.flows);
        if let .some(hole) := meaning.hole {
            checker.want(hole, if index < optional { Option(result.type) } else { result.type }, values[index].start)!;
        }
    }
    checker.met(result.is_secret, result.flows);
    return .value(result);
};

/// SQLite takes a value as it is, and an integer among reals then divides as one, `7 / 2` as 3.
const real_check := fn(T: type, Held: type, start: u64) -> Result(void, Failure) {
    if is_real(T) and not is_real(Held) {
        let message := "this is whole where a real stands beside it, and would divide as a whole number; write `cast(... as real)`, or `7.0` for `7`";
        return .error(fault(start, message));
    }
};

/// The type of a place that holds a `T` or this value.
const type_with := fn(T: type, meaning: Meaning, start: u64) -> Result(type, Failure) {
    let is_literal_number := meaning.literal == .number or meaning.literal == .real;
    if T == noreturn {
        return .value(meaning.type);
    }
    if is_literal_number and is_plain_number(T) {
        if is_real(T) or meaning.literal == .real {
            return .value(f64);
        }
        return .value(if model.rule_holds(model.rule_of(T), meaning.number.or(0)) { T } else { s64 });
    }
    if meaning.literal != .none {
        literal_fits(meaning, T, start, "the value beside it", true)!;
        return .value(T);
    }
    let .some(joined) := type_joined(T, meaning.type) else {
        return .error(fault(start, f"this is {named(meaning.type)}, and the value beside it {named(T)}"));
    };
    return .value(joined);
};

const Checker.unary := fn(
    checker: *mut Checker,
    operator: parser.Unary,
    operand: *Expression,
    here: *mut Scope,
) -> Result(Meaning, Failure)
limit depth parser.DEPTH_MAX * 4
{
    if operator == .logical_not {
        return answer(b8, checker.condition(operand, here)!);
    }
    let mut meaning := checker.expression(operand, here)!;
    if meaning.hole is .some(_) {
        return .error(fault(operand.start, "change the value's sign in the program, before the query"));
    }
    number_check(meaning, operand.start)!;
    meaning.type = number_wide(meaning.type);
    meaning.is_cast = false;
    if operator == .negate {
        if let .some(number) := meaning.number {
            meaning.number = .some(-number);
        }
    }
    if operator == .complement {
        if is_real(meaning.type) {
            return .error(fault(operand.start, "only a whole number has bits; write `cast(... as integer)`"));
        }
        return .value(
            .{ type = s64, is_nullable = meaning.is_nullable, is_secret = meaning.is_secret, flows = meaning.flows },
        );
    }
    return .value(meaning);
};

/// What SQLite calculates in.
const number_wide := fn(T: type) -> type {
    return if is_real(T) { f64 } else { s64 };
};

/// A number SQL may calculate with. An id, a time or a type of the program's own is none before a `cast`.
const number_check := fn(meaning: Meaning, start: u64) -> Result(void, Failure) {
    if meaning.hole is .none and not is_plain_number(meaning.type) and meaning.type != b8 {
        let help := "`cast(... as integer)` takes the number it is stored as";
        return .error(fault(start, f"a number stands here, and this is {named(meaning.type)}; {help}"));
    }
};

const Checker.text_check := fn(checker: *mut Checker, meaning: Meaning, start: u64) -> Result(void, Failure) {
    if let .some(hole) := meaning.hole {
        checker.want(hole, String, start)!;
    } else if model.class_of(meaning.type).or(.blob) != .text {
        return .error(fault(start, f"a text stands here, and this is {named(meaning.type)}"));
    }
};

const Checker.binary := fn(
    checker: *mut Checker,
    operator: parser.Binary,
    left: *Expression,
    right: *Expression,
    here: *mut Scope,
) -> Result(Meaning, Failure)
limit depth parser.DEPTH_MAX * 4
{
    if operator == .logical_and or operator == .logical_or {
        let is_left_nullable := checker.condition(left, here)!;
        return answer(b8, checker.condition(right, here)! or is_left_nullable);
    }
    let one := checker.expression(left, here)!;
    let other := checker.expression(right, here)!;
    let is_nullable := one.is_nullable or other.is_nullable;
    let is_secret := one.is_secret or other.is_secret;
    let flows := flows_joined(one.flows, other.flows);
    checker.met(is_secret, flows);
    return switch operator {
        case .logical_or, .logical_and: { unreachable("read above") };
        case .equal, .not_equal, .less, .less_equal, .greater, .greater_equal: {
            if one.literal == .null or other.literal == .null {
                let message := "nothing equals null, not even null; write `is null` or `is not null`";
                return .error(fault(left.start, message));
            }
            if operator != .equal and operator != .not_equal {
                order_check(one, other, right.start)!;
            }
            _ = checker.paired(one, other, right.start)!;
            answer(b8, is_nullable)
        };
        case .same, .not_same: {
            let T := checker.paired(one, other, right.start)!;
            // Here null equals null, so a hole may be `.none`.
            for meaning in (one, other) {
                if let .some(hole) := meaning.hole and T != noreturn {
                    checker.want(hole, Option(T), left.start)!;
                }
            }
            answer(b8, false)
        };
        case .like, .glob: {
            checker.text_check(one, left.start)!;
            checker.text_check(other, right.start)!;
            answer(b8, is_nullable)
        };
        case .join_text: {
            checker.text_check(one, left.start)!;
            checker.text_check(other, right.start)!;
            .value(.{ type = String, is_nullable, is_secret, flows })
        };
        case .add, .subtract, .multiply, .divide, .remainder, .bit_and, .bit_or, .shift_left, .shift_right: {
            let mut result := if is_time(one.type) or is_time(other.type) {
                checker.time_calculated(operator, one, other, right.start)!
            } else {
                checker.calculated(
                    operator,
                    .{ meaning = one, start = left.start },
                    .{ meaning = other, start = right.start },
                )!
            };
            result.is_nullable = result.is_nullable or is_nullable;
            result.is_secret = is_secret;
            result.flows = flows;
            .value(result)
        };
    };
};

const is_time := fn(T: type) -> b8 {
    return T == time.Instant or T == time.Duration;
};

/// Two instants are a duration apart, and a duration moves an instant. The nanoseconds SQLite adds are the same.
const Checker.time_calculated := fn(
    checker: *mut Checker,
    operator: parser.Binary,
    one: Meaning,
    other: Meaning,
    start: u64,
) -> Result(Meaning, Failure) {
    let subtracts := operator == .subtract;
    let is_since := subtracts and other.type == time.Instant;
    let left: type = if one.hole is .none { one.type } else if is_since { time.Instant } else { time.Duration };
    let right: type = if other.hole is .none { other.type } else { time.Duration };
    let T: type = if not subtracts and operator != .add {
        noreturn
    } else if left == time.Duration and right == time.Duration {
        time.Duration
    } else if left == time.Instant and right == time.Duration {
        time.Instant
    } else if left == time.Duration and right == time.Instant and not subtracts {
        time.Instant
    } else if left == time.Instant and right == time.Instant and subtracts {
        time.Duration
    } else {
        noreturn
    };
    if T == noreturn {
        let message := "times add and subtract durations and nothing else; `cast(... as integer)` takes the nanoseconds";
        return .error(fault(start, message));
    }
    for (meaning, Held) in ((one, left), (other, right)) {
        if let .some(hole) := meaning.hole {
            checker.want(hole, Held, start)!;
        }
    }
    return .value(.{ type = T });
};

const Checker.calculated := fn(
    checker: *mut Checker,
    operator: parser.Binary,
    left: Placed,
    right: Placed,
) -> Result(Meaning, Failure) {
    let one := left.meaning;
    let other := right.meaning;
    number_check(one, left.start)!;
    number_check(other, right.start)!;
    if one.hole is .some(_) and other.hole is .some(_) {
        return .error(fault(left.start, "both values are the program's, so it calculates this before the query"));
    }
    let T := if is_real(one.type) or is_real(other.type) { f64 } else { s64 };
    let is_of_bits := operator == .bit_and or operator == .bit_or or operator == .shift_left or operator == .shift_right;
    if is_of_bits and T == f64 {
        return .error(fault(left.start, "only a whole number has bits; write `cast(... as integer)`"));
    }
    for (meaning, start) in ((one, left.start), (other, right.start)) {
        if let .some(hole) := meaning.hole {
            checker.want(hole, T, start)!;
        }
    }
    // An infinity less another one, or times zero, is no number, and SQLite gives null for it as for a zero divisor.
    let is_one_infinite := may_be_infinite(one, T);
    let is_other_infinite := may_be_infinite(other, T);
    let is_nullable := switch operator {
        case .add, .subtract: { is_one_infinite and is_other_infinite };
        case .multiply: { (is_one_infinite and not other.is_nonzero) or (is_other_infinite and not one.is_nonzero) };
        case .divide: { not other.is_nonzero or (is_one_infinite and is_other_infinite) };
        // It takes the whole part of both, and that of `0.5` is zero.
        case .remainder: { other.number.or(0) == 0 };
        case _: { false };
    };
    return .value(.{ type = T, is_nullable });
};

const may_be_infinite := fn(meaning: Meaning, T: type) -> b8 {
    return T == f64 and not meaning.is_finite and (meaning.hole is .some(_) or is_real(meaning.type));
};

const Checker.cast := fn(
    checker: *mut Checker,
    operand: *Expression,
    class_name: String,
    start: u64,
    here: *mut Scope,
) -> Result(Meaning, Failure)
limit depth parser.DEPTH_MAX
{
    let T: type = switch model.written(text.to_ascii_lower(meta.arena(), class_name)) {
        case "integer": { s64 };
        case "real": { f64 };
        case "text": { String };
        case "blob": { Slice(*u8) };
        case _: {
            return .error(fault(start, "a cast makes an `integer`, a `real`, a `text` or a `blob`"));
        };
    };
    // Around a function the program registered itself, the cast is what tells its type.
    if let .call(called) := operand.form and function_find(called.name) is .none {
        builtin_refuse(called.name, operand.start)!;
        if called.is_star or called.is_distinct or called.filter is .some(_) {
            let message := f"whether `{called.name}` gathers rows is not known here, so it takes no `*`, `distinct` or `filter`";
            return .error(fault(operand.start, message));
        }
        let mut result: Meaning = .{ type = T, is_nullable = true, is_cast = true };
        for argument in called.arguments {
            let meaning := checker.expression(*argument, here)!;
            if meaning.hole is .some(_) {
                let message := "this function's types are not known; write `cast({value} as text)`";
                return .error(fault(argument.start, message));
            }
            result.is_secret = result.is_secret or meaning.is_secret;
            result.flows = flows_joined(result.flows, meaning.flows);
        }
        checker.met(result.is_secret, result.flows);
        return .value(result);
    }
    let meaning := checker.expression(operand, here)!;
    if let .some(hole) := meaning.hole {
        checker.want(hole, T, start)!;
        return .value(.{ type = T, is_cast = true, flows = meaning.flows });
    }
    if T == String and model.class_of(meaning.type).or(.text) == .blob {
        return .error(fault(start, "not every blob is UTF-8, which a text is; `hex` writes any of them"));
    }
    return .value(
        .{
            type = T,
            is_nullable = meaning.is_nullable,
            is_secret = meaning.is_secret,
            is_cast = true,
            is_finite = meaning.is_finite or model.class_of(meaning.type).or(.text) == .integer,
            flows = meaning.flows,
        },
    );
};

const Checker.choice := fn(
    checker: *mut Checker,
    choice: *parser.Choice,
    start: u64,
    here: *mut Scope,
) -> Result(Meaning, Failure)
limit depth parser.DEPTH_MAX
{
    let mut values := list.DynamicArray(Placed).create(meta.arena());
    for arm in choice.arms {
        if let .some(subject) := choice.subject {
            let one := checker.expression(subject, here)!;
            let other := checker.expression(arm.condition, here)!;
            _ = checker.paired(one, other, arm.condition.start)!;
        } else {
            _ = checker.condition(arm.condition, here)!;
        }
        push(&mut values, .{ meaning = checker.expression(arm.value, here)!, start = arm.value.start });
    }
    if let .some(otherwise) := choice.otherwise {
        push(&mut values, .{ meaning = checker.expression(otherwise, here)!, start = otherwise.start });
    }
    let mut result := checker.merged(values.items, 0, start)!;
    result.is_nullable = result.is_nullable or choice.otherwise is .none;
    return .value(result);
};

// Functions.

const Takes := enum {
    number;
    text;
    /// Values of one type.
    alike;
    anything;
};

/// What a function gives: a type of its own, or its arguments'.
const Gives := union {
    own: type;
    argument;
};

const Nulls := enum {
    /// Null where an argument is.
    passes;
    never;
    /// Null though no argument is, as the sum of no rows.
    always;
};

const Function := struct {
    name: String;
    takes: Takes;
    gives: Gives;
    count_min: u64;
    count_max: u64;
    nulls: Nulls;
    is_aggregate: b8;
};

const ARGUMENTS_MAX := 127;

const described := fn(
    name: String,
    takes: Takes,
    gives: Gives,
    count_min: u64,
    count_max: u64,
    nulls: Nulls = .passes,
    is_aggregate: b8 = false,
) -> Function {
    return .{ name, takes, gives, count_min, count_max, nulls, is_aggregate };
};

/// The functions of SQLite whose answer depends on their arguments alone. `random()` and `datetime('now')` are not among
/// them: a program draws from `context.random` and reads `context.clock`, so a run replays, and binds what it got.
const FUNCTIONS: Slice(*Function) = .{
    described("count", .anything, .own(s64), 0, 1, .never, true),
    described("sum", .number, .argument, 1, 1, .always, true),
    described("total", .number, .own(f64), 1, 1, .passes, true),
    described("avg", .number, .own(f64), 1, 1, .always, true),
    described("group_concat", .text, .own(String), 1, 2, .always, true),
    described("abs", .number, .argument, 1, 1),
    described("round", .number, .own(f64), 1, 2),
    described("sign", .number, .own(s64), 1, 1),
    described("lower", .text, .own(String), 1, 1),
    described("upper", .text, .own(String), 1, 1),
    described("trim", .text, .own(String), 1, 2),
    described("ltrim", .text, .own(String), 1, 2),
    described("rtrim", .text, .own(String), 1, 2),
    described("replace", .text, .own(String), 3, 3),
    described("instr", .text, .own(s64), 2, 2),
    described("substr", .text, .own(String), 2, 3),
    described("length", .anything, .own(s64), 1, 1),
    described("octet_length", .anything, .own(s64), 1, 1),
    described("hex", .anything, .own(String), 1, 1, .never),
    described("coalesce", .alike, .argument, 2, ARGUMENTS_MAX),
    described("ifnull", .alike, .argument, 2, 2),
    described("nullif", .alike, .argument, 2, 2, .always),
    described("min", .alike, .argument, 1, ARGUMENTS_MAX),
    described("max", .alike, .argument, 1, ARGUMENTS_MAX),
};

/// The other functions of SQLite. A `cast` around one tells its class, and not that it gathers rows, gives null, or
/// answers otherwise each time.
const FUNCTIONS_UNREAD: Slice(*String) = .{
    "acos",
    "acosh",
    "asin",
    "asinh",
    "atan",
    "atan2",
    "atanh",
    "ceil",
    "ceiling",
    "changes",
    "char",
    "concat",
    "concat_ws",
    "cos",
    "cosh",
    "cume_dist",
    "current_date",
    "current_time",
    "current_timestamp",
    "date",
    "datetime",
    "degrees",
    "dense_rank",
    "exp",
    "first_value",
    "floor",
    "format",
    "glob",
    "if",
    "iif",
    "json",
    "json_array",
    "json_array_insert",
    "json_array_length",
    "json_error_position",
    "json_extract",
    "json_group_array",
    "json_group_object",
    "json_insert",
    "json_object",
    "json_patch",
    "json_pretty",
    "json_quote",
    "json_remove",
    "json_replace",
    "json_set",
    "json_type",
    "json_valid",
    "jsonb",
    "jsonb_array",
    "jsonb_array_insert",
    "jsonb_extract",
    "jsonb_group_array",
    "jsonb_group_object",
    "jsonb_insert",
    "jsonb_object",
    "jsonb_patch",
    "jsonb_remove",
    "jsonb_replace",
    "jsonb_set",
    "julianday",
    "lag",
    "last_insert_rowid",
    "last_value",
    "lead",
    "like",
    "likelihood",
    "likely",
    "ln",
    "load_extension",
    "log",
    "log10",
    "log2",
    "median",
    "mod",
    "nth_value",
    "ntile",
    "percent_rank",
    "percentile",
    "percentile_cont",
    "percentile_disc",
    "pi",
    "pow",
    "power",
    "printf",
    "quote",
    "radians",
    "random",
    "randomblob",
    "rank",
    "row_number",
    "sin",
    "sinh",
    "soundex",
    "sqlite_compileoption_get",
    "sqlite_compileoption_used",
    "sqlite_log",
    "sqlite_offset",
    "sqlite_source_id",
    "sqlite_version",
    "sqrt",
    "strftime",
    "string_agg",
    "substring",
    "subtype",
    "tan",
    "tanh",
    "time",
    "timediff",
    "total_changes",
    "trunc",
    "typeof",
    "unhex",
    "unicode",
    "unistr",
    "unistr_quote",
    "unixepoch",
    "unlikely",
    "zeroblob",
};

const builtin_refuse := fn(name: String, start: u64) -> Result(void, Failure) {
    for unread in FUNCTIONS_UNREAD {
        if text.equal_ignore_ascii_case(*unread, name) {
            let message := f"the checker does not read SQLite's `{name}`; do it in the program, or write `std/sql`'s literal";
            return .error(fault(start, message));
        }
    }
};

const function_find := fn(name: String) -> ?*Function {
    for function in FUNCTIONS {
        if text.equal_ignore_ascii_case(function.name, name) {
            return .some(function);
        }
    }
    return .none;
};

const Checker.call := fn(
    checker: *mut Checker,
    call: *parser.Call,
    start: u64,
    here: *mut Scope,
) -> Result(Meaning, Failure)
limit depth parser.DEPTH_MAX
{
    let .some(function) := function_find(call.name) else {
        builtin_refuse(call.name, start)!;
        let mut names := list.DynamicArray(String).create(meta.arena());
        for candidate in FUNCTIONS {
            push(&mut names, candidate.name);
        }
        let close := nearest(call.name, names.items);
        let help := "; around one the program registered write `cast(... as integer)`";
        let hint := if close.count > 0 { close } else { help };
        return .error(fault(start, f"the checker knows no function `{call.name}`{hint}"));
    };
    let is_count := function.name == "count";
    if call.is_star and (not is_count or call.is_distinct) {
        return .error(fault(start, "only a plain `count` takes a `*`"));
    }
    let count := call.arguments.count;
    let is_empty_count := is_count and count == 0 and not call.is_star;
    if count < function.count_min or count > function.count_max or is_empty_count {
        return .error(fault(start, f"`{function.name}` does not take {count} arguments"));
    }

    let is_least_or_most := function.name == "min" or function.name == "max";
    let is_extreme := is_least_or_most and count == 1;
    let is_aggregate := function.is_aggregate or is_extreme;
    if not is_aggregate and (call.filter is .some(_) or call.is_distinct) {
        return .error(fault(start, f"`{function.name}` reads one row, so it takes no `filter` and no `distinct`"));
    }
    if call.is_distinct and count > 1 {
        return .error(
            fault(start, f"SQLite takes one argument after `distinct`, so `{function.name}` joins with its comma"),
        );
    }
    if is_aggregate {
        if here.is_in_aggregate {
            return .error(fault(start, AGGREGATE_TWICE));
        }
        here.aggregate = either(here.aggregate, .some(start));
        here.is_in_aggregate = true;
        here.reads_own = 0;
        here.reads_outer = 0;
    }

    let mut values := list.DynamicArray(Placed).create(meta.arena());
    let mut nulls: u64 = 0;
    let mut is_secret: b8 = false;
    let mut flows: Slice(*u64) = .{};
    for argument in call.arguments {
        let meaning := checker.expression(*argument, here)!;
        nulls += if meaning.is_nullable { 1 } else { 0 };
        is_secret = is_secret or meaning.is_secret;
        flows = flows_joined(flows, meaning.flows);
        push(&mut values, .{ meaning, start = argument.start });
    }
    checker.met(is_secret, flows);
    if let .some(filter) := call.filter {
        _ = checker.condition(filter, here)!;
    }
    if is_aggregate and here.reads_own == 0 and here.reads_outer > 0 {
        let message := "SQLite gathers this in the query around it, whose columns alone it names; write it there";
        return .error(fault(start, message));
    }
    if is_aggregate {
        here.is_in_aggregate = false;
    }

    let picks_first := function.name == "coalesce" or function.name == "ifnull";
    let mut result: Meaning = .{ type = noreturn };
    if function.takes == .alike {
        // The last one is what stands where all before it were null.
        result = checker.merged(values.items, if picks_first { count - 1 } else { 0 }, start)!;
        if is_least_or_most {
            order_check(result, result, start)!;
        }
        for index in 0 .. count - 1 {
            nulls += if picks_first and values.items[index].meaning.hole is .some(_) { 1 } else { 0 };
        }
    } else {
        for index in 0 .. count {
            checker.taken(function, index, &values.items[index])!;
        }
    }

    let is_of_reals := count > 0 and is_real(values.items[0].meaning.type);
    let T: type = switch function.gives {
        case .own(given): { *given };
        case .argument: {
            let first := if count > 0 { values.items[0].meaning.type } else { noreturn };
            if function.takes == .alike { result.type } else if first == time.Duration { first } else { number_wide(
                first,
            ) }
        };
    };
    // The least of no rows is null, and a group has a row unless a filter keeps it out.
    let may_be_empty := is_extreme and (here.groups.count == 0 or call.filter is .some(_));
    let is_nullable := switch function.nulls {
        case .never: { false };
        case .always: { true };
        case .passes: {
            if picks_first {
                nulls == count
            } else if function.name == "total" {
                // It is zero for no rows, and null for two infinities of either sign.
                is_of_reals
            } else {
                nulls > 0 or may_be_empty
            }
        };
    };
    return .value(.{ type = T, is_nullable, is_secret = is_secret and not is_count, flows });
};

/// Whether the function takes this argument, which types a hole.
const Checker.taken := fn(
    checker: *mut Checker,
    function: *Function,
    index: u64,
    value: *Placed,
) -> Result(void, Failure) {
    let meaning := value.meaning;
    // The places in a text and the digits of `round` are whole numbers.
    let is_place := index > 0 and (function.name == "substr" or function.name == "round");
    if is_place and is_real(meaning.type) {
        return .error(fault(value.start, "a whole number stands here"));
    }
    if is_place or function.takes == .number {
        // Durations add up to one.
        if function.name != "sum" or meaning.type != time.Duration {
            number_check(meaning, value.start)!;
        }
        if let .some(hole) := meaning.hole {
            checker.want(hole, s64, value.start)!;
        }
    } else if function.takes == .text {
        checker.text_check(meaning, value.start)!;
    }
};

const either := fn(first: ?u64, second: ?u64) -> ?u64 {
    return if first is .some(_) { first } else { second };
};
