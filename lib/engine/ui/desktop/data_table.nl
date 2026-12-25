//! A table over the program's rows that a person sorts, filters, pages through and picks from. The rows stay the
//! program's: a function gives the text of one cell when it is asked for, and only the order they are shown in is kept.
//!
//! ```nya
//! let mut view := data_table.State.create(memory)!;
//! defer view.destroy();
//!
//! let columns: data_table.Table = .{ headers = .{ "City", "People" }, widths = .{ 0.0, 120.0 }, rows = cities.count };
//! if interface.data_table("cities", columns, &mut view, fn[cities](row) cities[row].id, fn[cities](row, column) {
//!     return if column == 0 { cities[row].name } else { f"{cities[row].people}" };
//! }) {
//!     city_open(view.selected);
//! }
//! ```
//!
//! The first function gives the key of a row, a number that stays with its record as others come and go. The focus and
//! the picked row follow it.
//!
//! For what a person pages through. A log of millions is a list, which asks for the rows in view alone.
scope data_table;

const arena := scope "std/arena";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const slice := scope "std/slice";
const text := scope "std/text";
const ui := scope "engine/ui";

const Interface := ui.Interface;

/// The rows that are ordered. Past them the filter still reads every row, and the table shows the first that match and
/// says how many there are.
pub const ROWS_MAX: u64 = 4096;

pub const FILTER_BYTES_MAX: u64 = 63;

pub const PAGE_ROWS: u64 = 10;

const TABLE: live.Kind = .{
    name = "data table",
    numbers = .{
        .{ name = "rows" },
        .{ name = "matched" },
        .{ name = "shown", bound = .refuses },
        .{ name = "orderings" },
    },
};
const NUMBER_ROWS: u64 = 0;
const NUMBER_MATCHED: u64 = 1;
const NUMBER_SHOWN: u64 = 2;
const NUMBER_ORDERINGS: u64 = 3;

pub const Table := struct {
    /// One for each column.
    headers: Slice(*String);
    /// One for each column, at scale 1. 0 takes what the others leave.
    widths: Slice(*f32);
    rows: u64;
    /// True while the rows that were there stay as they were and only rows come at the end, as of a log. A table with
    /// no sort then reads the new rows alone and not every row again.
    is_append_only: b8 = false;
    page_rows: u64 = PAGE_ROWS;
    /// Shown in the filter while it is empty.
    filter_hint: String = "";
};

pub const Sort := struct {
    column: u64;
    is_descending: b8 = false;
};

/// What the person did to a table. The program keeps it from pass to pass.
pub const State := struct {
    filter: text.Buffer;
    /// `.none` for the order of the program.
    sort: ?Sort = .none;
    page: u64 = 0;
    /// The key of the picked row, so that it survives a sort, a filter and rows that come and go.
    selected: ?u64 = .none;
    /// Where that row was when the order was made.
    selected_row: u64 = 0;

    /// The rows in the order they are shown.
    order: Slice(*mut u64);
    shown: u64 = 0;
    matched: u64 = 0;
    /// How many rows there were when the order was made.
    rows: u64 = 0;
    is_ordered: b8 = false;
    /// The last order ran out of memory, so the rows stand as the program has them.
    is_unsorted: b8 = false;
    object: live.Object;
};

pub const State.create := fn(
    memory: *mut arena.Arena,
    site: meta.Location = meta.caller(),
) -> Result(State, arena.OutOfMemory) {
    let order := memory.push_uninitialized(u64, ROWS_MAX, site)!;
    let object := context.live.open(&TABLE, "", site);
    context.live.capacity_set(object, NUMBER_SHOWN, ROWS_MAX);
    return .{ filter = text.Buffer.create(memory, site), order, object };
};

#resource.Release
pub const State.destroy := fn(state: *mut State, site: meta.Location = meta.caller()) {
    context.live.close(state.object, site);
};

/// To be called when rows changed and their number did not, or when the program itself changed the filter or the sort.
pub const State.refresh := fn(state: *mut State) {
    state.is_ordered = false;
};

const State.pages := fn(state: *State, page_rows: u64) -> u64 {
    return math.max(math.div_ceil(state.shown, page_rows), 1);
};

// The order.

/// What a row is sorted by. Its text lies in `context.temporary`.
const Key := struct {
    row: u64;
    number: ?f64;
    /// The cell without regard to case.
    folded: String;
};

/// Numbers by their value, so 9 comes before 10, and before everything that is no number.
const Key.is_before := fn(key: *Key, other: *Key) -> b8 {
    let .some(number) := key.number else {
        return other.number is .none and key.folded < other.folded;
    };
    let .some(other_number) := other.number else {
        return true;
    };
    return number < other_number;
};

const number_read := fn(words: String) -> ?f64 {
    let .value(number) := f64.parse(words) else {
        return .none;
    };
    return if math.is_nan(number) { .none } else { .some(number) };
};

const row_matches := fn(row: u64, columns: u64, filter: String, $cell: fn(row: u64, column: u64) -> String) -> b8 {
    if filter == "" {
        return true;
    }
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    for column in 0 .. columns {
        if text.find_ignore_case(cell(row, column), filter) is .some(_) {
            return true;
        }
    }
    return false;
};

/// Filters and sorts all rows, which happens only when what they depend on changed.
@trace("ui.data_table.order")
const State.order_rows := fn(
    state: *mut State,
    table: *Table,
    $key: fn(row: u64) -> u64,
    $cell: fn(row: u64, column: u64) -> String,
) {
    state.shown = 0;
    state.matched = 0;
    let filter := state.filter.view();
    let mut is_selected_here := false;
    for row in 0 .. table.rows {
        if state.selected == .some(key(row)) {
            is_selected_here = true;
            state.selected_row = row;
        }
        if not row_matches(row, table.headers.count, filter, cell) {
            continue;
        }
        if state.shown < ROWS_MAX {
            state.order[state.shown] = row;
            state.shown += 1;
        }
        state.matched += 1;
    }
    if not is_selected_here {
        // A row that is gone can no longer be the picked one.
        state.selected = .none;
    }
    state.rows = table.rows;
    state.is_ordered = true;
    state.is_unsorted = false;
    context.live.set(state.object, NUMBER_ROWS, state.rows);
    context.live.set(state.object, NUMBER_MATCHED, state.matched);
    context.live.set(state.object, NUMBER_SHOWN, state.shown);
    context.live.add(state.object, NUMBER_ORDERINGS);

    let .some(sort) := state.sort else {
        return;
    };
    if sort.column >= table.headers.count {
        return;
    }
    if state.sort_rows(sort, cell) is .error(_) {
        // The next pass would fail the same way, so it is not tried again until something changes.
        state.is_unsorted = true;
        context.live.failed(state.object, "no memory to sort");
        log.warn("a table is not sorted for lack of memory", .{ rows = state.shown, column = sort.column });
    }
};

/// Reads the rows that came after the last order and adds those that match, for a table with no sort whose earlier rows
/// are as they were.
@trace("ui.data_table.order")
const State.order_appended := fn(state: *mut State, table: *Table, $cell: fn(row: u64, column: u64) -> String) {
    let filter := state.filter.view();
    for row in state.rows .. table.rows {
        if not row_matches(row, table.headers.count, filter, cell) {
            continue;
        }
        if state.shown < ROWS_MAX {
            state.order[state.shown] = row;
            state.shown += 1;
        }
        state.matched += 1;
    }
    state.rows = table.rows;
    context.live.set(state.object, NUMBER_ROWS, state.rows);
    context.live.set(state.object, NUMBER_MATCHED, state.matched);
    context.live.set(state.object, NUMBER_SHOWN, state.shown);
    context.live.add(state.object, NUMBER_ORDERINGS);
};

/// Reads each cell of the column once. Rows that are equal keep the program's order, whichever way it goes.
const State.sort_rows := fn(
    state: *mut State,
    sort: Sort,
    $cell: fn(row: u64, column: u64) -> String,
) -> Result(void, arena.OutOfMemory) {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let keys := context.temporary.push_uninitialized(Key, state.shown)!;
    for index in 0 .. state.shown {
        let row := state.order[index];
        let words := cell(row, sort.column);
        let number := number_read(words);
        // The text is compared only between rows that are no numbers.
        let folded := if number is .some(_) { "" } else { text.to_folded(context.temporary, words)! };
        keys[index] = .{ row, number, folded };
    }
    if sort.is_descending {
        slice.sort_by(keys, fn(left, right) right.is_before(left));
    } else {
        slice.sort_by(keys, fn(left, right) left.is_before(right));
    }
    for index in 0 .. state.shown {
        state.order[index] = keys[index].row;
    }
};

// The widget.

/// The headers as buttons: a press sorts by the column, and another turns the order round.
const headers_draw := fn(interface: *mut Interface($State, $presenter), table: *Table, state: *mut State) {
    if not interface.table_row_begin() {
        return;
    }
    defer interface.table_row_end();
    for column in 0 .. table.headers.count {
        let mut mark := "";
        let mut is_descending := false;
        if let .some(sort) := state.sort and sort.column == column {
            mark = if sort.is_descending { " v" } else { " ^" };
            is_descending = not sort.is_descending;
        }
        // Named by its number, or it would lose the focus as its mark changes.
        if interface.button(f"{table.headers[column]}{mark}##{column}") {
            state.sort = .some(.{ column, is_descending });
            state.is_ordered = false;
        }
    }
};

/// The rows of the page, of which only those in view are declared.
const page_draw := fn(
    interface: *mut Interface($State, $presenter),
    table: *Table,
    state: *mut State,
    $key: fn(row: u64) -> u64,
    $cell: fn(row: u64, column: u64) -> String,
) {
    state.page = math.min(state.page, state.pages(table.page_rows) - 1);
    let first := state.page * table.page_rows;
    let rows := state.order[first .. math.min(first + table.page_rows, state.shown)];
    let height := math.max(interface.item_height(), 1.0) / interface.scale();
    interface.list(
        "page",
        .{ count = rows.count, row_height = height },
        fn[rows](index) key(rows[index]),
        fn[rows, table, state](interface, index) {
            if not interface.table_row_begin() {
                return;
            }
            defer interface.table_row_end();
            let row := rows[index];
            if interface.table_row_select(state.selected == .some(key(row))) {
                state.selected = .some(key(row));
                state.selected_row = row;
            }
            for column in 0 .. table.headers.count {
                interface.label(cell(row, column));
            }
        },
    );
};

const pager_draw := fn(interface: *mut Interface($State, $presenter), table: *Table, state: *mut State) {
    if not interface.panel_begin("pager", .{ direction = .row, is_frameless = true, align = .center }) {
        return;
    }
    defer interface.panel_end();
    let pages := state.pages(table.page_rows);
    if interface.button("<") and state.page > 0 {
        state.page -= 1;
    }
    let count := if state.matched > state.shown {
        f"the first {state.shown} of {state.matched} rows"
    } else {
        f"{state.shown} rows"
    };
    interface.size_next(ui.grow(1.0));
    if interface.panel_begin("page", .{ is_frameless = true, align = .center }) {
        interface.label(f"{state.page + 1} / {pages}, {count}");
        interface.panel_end();
    }
    if interface.button(">") and state.page + 1 < pages {
        state.page += 1;
    }
};

/// A filter, a row of headers that sort, a page of rows to pick from and the pager. `cell` gives the text of one cell,
/// which has to stand until the pass ends, and `key` the number of its record. True in the pass in which `state.selected`
/// changed.
@trace("ui.data_table")
pub const Interface.data_table := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    table: Table,
    state: *mut State,
    $key: fn(row: u64) -> u64,
    $cell: fn(row: u64, column: u64) -> String,
    site: meta.Location = meta.caller(),
) -> b8
requires table.headers.count > 0 and table.widths.count == table.headers.count and table.page_rows > 0
{
    let selected := state.selected;
    let is_appended := table.is_append_only and table.rows > state.rows and state.sort is .none;
    if state.rows != table.rows and not (is_appended and state.is_ordered) {
        state.is_ordered = false;
    }
    if let .some(picked) := selected and (state.selected_row >= table.rows or key(state.selected_row) != picked) {
        // One row may have gone and another come, which leaves their number as it was.
        state.is_ordered = false;
    }
    if not interface.panel_begin(id, .{ is_frameless = true }, site) {
        return false;
    }
    defer interface.panel_end();

    let field: ui.TextInput = .{ placeholder = table.filter_hint, bytes_max = FILTER_BYTES_MAX };
    if interface.text_input("filter", &mut state.filter, field) {
        state.page = 0;
        state.is_ordered = false;
    }
    if interface.table_begin("rows", .{ widths = table.widths, is_striped = true }) {
        defer interface.table_end();
        headers_draw(interface, &table, state);
        if not state.is_ordered {
            state.order_rows(&table, key, cell);
        } else if state.rows != table.rows {
            state.order_appended(&table, cell);
        }
        page_draw(interface, &table, state, key, cell);
    }
    if state.is_unsorted {
        interface.label("Not sorted: out of memory.", interface.look().style.text_dim);
    }
    pager_draw(interface, &table, state);
    return state.selected != selected;
};
