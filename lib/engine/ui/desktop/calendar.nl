//! A planner: a week of hours or a month of days, with the program's events in them. A press on a day or an hour asks
//! for a new event, and an event moves by dragging it or by control and an arrow. The program keeps the events and
//! carries out what comes back.
//!
//! ```nya
//! if let .some(edit) := interface.calendar("planner", &mut planner, events) {
//!     switch edit {
//!         case .create(start): { event_add(start)!; };
//!         case .move(.{ id, start }): { event_move(id, start)!; };
//!         case .open(id): { event_show(id); };
//!     }
//! }
//! ```
//!
//! A week puts an event in the hour it starts in, or in the first or last hour shown when it starts outside of them. The
//! arrows move the focused event by a day or an hour, in a month by a day or a week.
scope calendar;

const arena := scope "std/arena";
const convert := scope "std/convert";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const slice := scope "std/slice";
const drag := scope "engine/ui/drag";
const time := scope "std/time";
const ui := scope "engine/ui";
const .{ Rect } := scope "std/rect";

const Interface := ui.Interface;

/// The events a day of a month shows before it says how many more there are.
pub const DAY_EVENTS_MAX: u64 = 3;

/// Enough for every month from every first weekday, so the height never jumps.
pub const WEEKS: u64 = 6;

const WEEKDAYS: s64 = convert.exact(s64, meta.values(time.Weekday).count);
const HOURS: u8 = 24;
const SECONDS_PER_HOUR: s64 = 3600;
const SECONDS_PER_DAY: s64 = 86400;

/// Monday first, as `time.Weekday` counts.
const WEEKDAY_NAMES: String[meta.values(time.Weekday).count] = .{ "Mo", "Tu", "We", "Th", "Fr", "Sa", "Su" };
const VIEW_NAMES: String[meta.values(View).count] = .{ "Week", "Month" };
/// The label of each row of a week, made once.
const HOUR_LABELS: String[24] = .{
    "00:00",
    "01:00",
    "02:00",
    "03:00",
    "04:00",
    "05:00",
    "06:00",
    "07:00",
    "08:00",
    "09:00",
    "10:00",
    "11:00",
    "12:00",
    "13:00",
    "14:00",
    "15:00",
    "16:00",
    "17:00",
    "18:00",
    "19:00",
    "20:00",
    "21:00",
    "22:00",
    "23:00",
};
/// What follows the words of an event in its id.
const EVENT_SUFFIX := "##event";

/// At scale 1, the height enough for the number of a day and one event.
const CELL_PADDING: f32 = 4.0;
const CELL_HEIGHT: f32 = 56.0;

/// Of the days of another month, told apart and still read.
const OUTSIDE_OPACITY: f32 = 0.6;
/// Of an event while its ghost follows the pointer.
const DRAGGED_OPACITY: f32 = 0.35;
/// Of the drawn events, in the key they are sorted by.
const COLUMN_BITS: u64 = 8;

pub const View := enum u8 {
    week;
    month;
};

pub const Event := struct {
    /// The program's own key, which an edit names and a drag carries.
    id: u64;
    start: time.Civil;
    title: String = "";
};

/// What is shown and how. The program keeps it from pass to pass; the row above the grid changes `view` and `shown`.
pub const Calendar := struct {
    view: View = .week;
    /// Any day of the week or the month that is shown.
    shown: time.Date;
    /// `time.first_weekday` gives the one of a locale.
    week_start: time.Weekday = .monday;
    /// The rows of a week, up to and without the last.
    hours: Range(u8) = 0 .. HOURS;
    /// Where an event made in a month starts, whose days have no hour to press.
    month_start: time.TimeOfDay = .{ hour = 9 };
    today: ?time.Date = .none;
    /// The kind of payload its events are, so that a target of the program can take one as well.
    drag_kind: u32 = 0;
    /// Where given, as long as the events: filled with where each one stands, of no size when it is not shown, for a
    /// popover beside it.
    bounds: Slice(*mut Rect) = .{};
    /// The event that had the focus last and its widget, which `shown` follows for as long as the focus is there.
    focused: ?Focused = .none;
};

const Focused := struct {
    event: u64;
    widget: u64;
    /// Where the event was, which the view follows it from.
    date: time.Date;
};

/// What the person asks for.
pub const Edit := union {
    create: time.Civil;
    move: struct { id: u64; start: time.Civil; };
    open: u64;
};

// Days are counted from 1970, since a week at an end of the calendar reaches past the days a `Date` has.

const date_at := fn(day: s64) -> ?time.Date {
    let first := time.Date.{ year = 0 }.days();
    let last := time.Date.{ year = time.YEAR_MAX, month = 12, day = 31 }.days();
    return if first <= day and day <= last { .some(time.Date.from_days(day)) } else { .none };
};

/// The same time some days on, `.none` past the years a `Date` has.
const date_moved := fn(date: time.Date, days: s64) -> ?time.Date {
    return date_at(date.days() + days);
};

const month_moved := fn(date: time.Date, months: s32) -> ?time.Date {
    let month := s64.(date.year) * 12 + date.month - 1 + months;
    return if month >= 0 and month < (s64.(time.YEAR_MAX) + 1) * 12 { .some(date.add_months(months)) } else { .none };
};

/// The first day of the grid: of the week shown, or of the week the month begins in.
const Calendar.day_first := fn(calendar: *Calendar) -> s64 {
    let shown := calendar.shown;
    let date := switch calendar.view {
        case .week: { shown };
        case .month: { time.Date.{ year = shown.year, month = shown.month, day = 1 } };
    };
    let past := math.rem_floor(s64.(meta.enum_value(date.weekday())) - meta.enum_value(calendar.week_start), WEEKDAYS);
    return date.days() - past;
};

/// The first day that is shown, `.none` where the grid begins before the year 0.
pub const Calendar.first_day := fn(calendar: *Calendar) -> ?time.Date {
    return date_at(calendar.day_first());
};

const Calendar.stepped := fn(calendar: *Calendar, direction: s32) -> ?time.Date {
    return switch calendar.view {
        case .week: { date_moved(calendar.shown, direction * WEEKDAYS) };
        case .month: { month_moved(calendar.shown, direction) };
    };
};

/// The row of a week an event stands in.
const Calendar.row_of := fn(calendar: *Calendar, event: *Event) -> u8 {
    return math.clamp(event.start.time.hour, calendar.hours.start ..= calendar.hours.end - 1);
};

/// One day, or one hour of it in a week.
const Cell := struct {
    date: time.Date;
    hour: ?u8 = .none;
};

const Calendar.is_in := fn(calendar: *Calendar, event: *Event, cell: Cell) -> b8 {
    if event.start.date != cell.date {
        return false;
    }
    return if let .some(hour) := cell.hour { calendar.row_of(event) == hour } else { true };
};

/// One pass over the grid.
const Grid := struct {
    calendar: *mut Calendar;
    events: Slice(*Event);
    /// The ids of the events hang below the calendar and not below a cell, so an event that moved is the same widget
    /// and keeps the focus.
    identity: u64;
    /// The events of the days shown, in the order the cells are drawn and in a cell in the order they start.
    placed: Slice(*Placed);
    next: u64 = 0;
    edit: ?Edit = .none;
};

const Placed := struct {
    cell: u64;
    start: s64;
    index: u64;
};

/// Cells follow each other by the hour and then by the day.
const cell_key := fn(row: u64, column: u64) -> u64 {
    return (row << COLUMN_BITS) | column;
};

const Calendar.days_shown := fn(calendar: *Calendar) -> s64 {
    return if calendar.view == .week { WEEKDAYS } else { convert.exact(s64, WEEKS) * WEEKDAYS };
};

const Calendar.is_shown := fn(calendar: *Calendar, date: time.Date) -> b8 {
    let day := date.days() - calendar.day_first();
    return day >= 0 and day < calendar.days_shown();
};

/// Sorted once, so that a cell takes its own from the front.
const Calendar.placed := fn(calendar: *Calendar, events: Slice(*Event)) -> Result(Slice(*Placed), arena.OutOfMemory) {
    let placed := context.temporary.push_uninitialized(Placed, events.count)!;
    let first := calendar.day_first();
    let days := calendar.days_shown();
    let mut count: u64 = 0;
    for index in 0 .. events.count {
        let event := &events[index];
        let day := event.start.date.days() - first;
        if day < 0 or day >= days {
            continue;
        }
        let row: u64 = if calendar.view == .week { calendar.row_of(event) } else { 0 };
        let column := convert.exact(u64, day);
        placed[count] = .{ cell = cell_key(row, column), start = event.start.seconds_since_epoch(), index };
        count += 1;
    }
    slice.sort_by(
        placed[..count],
        fn(left, right) {
            if left.cell != right.cell {
                return left.cell < right.cell;
            }
            return left.start < right.start or (left.start == right.start and left.index < right.index);
        },
    );
    return placed[..count];
};

/// The events of the cell `key`. The cells are asked for in their order.
const Grid.take := fn(grid: *mut Grid, key: u64) -> Slice(*Placed) {
    while grid.next < grid.placed.count and grid.placed[grid.next].cell < key limit iterations grid.placed.count {
        grid.next += 1;
    }
    let first := grid.next;
    while grid.next < grid.placed.count and grid.placed[grid.next].cell == key limit iterations grid.placed.count {
        grid.next += 1;
    }
    return grid.placed[first .. grid.next];
};

const Grid.is_focused := fn(grid: *Grid, placed: *Placed) -> b8 {
    return if let .some(focused) := grid.calendar.focused {
        focused.event == grid.events[placed.index].id
    } else {
        false
    };
};

/// An event as a button. A press opens it, a drag or the keys move it.
const Grid.event_draw := fn(grid: *mut Grid, interface: *mut Interface($State, $presenter), index: u64) {
    let calendar := grid.calendar;
    let event := &grid.events[index];
    let clock := event.start.time;
    // The words change as the event moves, and what follows `##` does not, so it keeps the focus.
    let label := f"{clock.hour:0>2}:{clock.minute:0>2} {event.title}{EVENT_SUFFIX}";
    let words := label[0 .. label.count - EVENT_SUFFIX.count];

    let carried := interface.dragged();
    let is_dragged := if let .some(payload) := carried {
        payload.kind == calendar.drag_kind and payload.value == event.id
    } else {
        false
    };
    if is_dragged {
        interface.opacity_begin(DRAGGED_OPACITY);
    }
    let around := interface.identity();
    interface.identity_set(ui.id_ordinal(grid.identity, event.id));
    let first := interface.state.widgets.count;
    let is_pressed := interface.button(label);
    let is_focused := if let .some(found) := interface.state.focus_found { found >= first } else { false };
    interface.identity_set(around);
    if is_dragged {
        interface.opacity_end();
    }
    if calendar.bounds.count > 0 {
        calendar.bounds[index] = interface.last_bounds();
    }
    interface.drag_source(.{ kind = calendar.drag_kind, value = event.id, label = words });

    if is_pressed {
        grid.edit = .some(.open(event.id));
    }
    if not is_focused {
        return;
    }
    calendar.focused = .some(.{ event = event.id, widget = interface.state.focus, date = event.start.date });
    let .some(steps) := interface.move_keys() else {
        return;
    };
    if let .some(start) := calendar.keyed(event.start, steps) {
        grid.edit = .some(.move(.{ id = event.id, start }));
    }
};

/// Where the arrows take an event, `x` steps across and `y` down. `.none` where it would leave its day by the hour or the
/// years of a `Date`.
const Calendar.keyed := fn(calendar: *Calendar, start: time.Civil, steps: s32x2) -> ?time.Civil {
    if steps.y != 0 and calendar.view == .week {
        let hour := s32.(start.time.hour) + steps.y;
        if hour < 0 or hour >= HOURS {
            return .none;
        }
        let mut moved := start;
        moved.time.hour = convert.exact(u8, hour);
        return .some(moved);
    }
    let days := if steps.y != 0 { steps.y * WEEKDAYS } else { s64.(steps.x) };
    return .some(.{ date = date_moved(start.date, days)?, time = start.time });
};

/// A cell is named by its place in the grid, as a number, so no text is made and hashed for each of them.
const cell_begin := fn(interface: *mut Interface($State, $presenter), key: u64) -> b8 {
    let around := interface.identity();
    interface.identity_set(ui.id_ordinal(around, key));
    let is_open := interface.panel_begin(
        "cell",
        .{
            height = .{ kind = .fit, minimum = CELL_HEIGHT },
            padding = .some(CELL_PADDING),
            gap = .some(CELL_PADDING),
            role = .small,
        },
    );
    // The grid goes on under its own identity, whether the cell is open or not.
    interface.state.containers[interface.state.containers.count - (if is_open { 2 } else { 1 })].scope_key = around;
    return is_open;
};

/// Closes a cell, which takes the events dropped on it. An hour gives an event its hour and leaves the minutes, a day
/// leaves the time. One let go where it already stands stays as it is.
const Grid.cell_end := fn(grid: *mut Grid, interface: *mut Interface($State, $presenter), cell: Cell) {
    interface.panel_end();
    let calendar := grid.calendar;
    let .some(dropped) := interface.drop_target(u32.(1) << calendar.drag_kind) else {
        return;
    };
    for event in grid.events {
        if event.id != dropped.value {
            continue;
        }
        if not calendar.is_in(event, cell) {
            let mut start: time.Civil = .{ date = cell.date, time = event.start.time };
            start.time.hour = cell.hour.or(start.time.hour);
            grid.edit = .some(.move(.{ id = event.id, start }));
        }
        return;
    }
    log.warn("an event was dropped that the calendar does not have", .{ event = dropped.value });
};

/// Back, what is shown, forth, and the choice between the two views.
const header_draw := fn(interface: *mut Interface($State, $presenter), calendar: *mut Calendar) {
    let mut view := u64.(meta.enum_value(calendar.view));
    if interface.tabs("view", &VIEW_NAMES, &mut view) {
        calendar.view = if view == 0 { .week } else { .month };
    }
    if not interface.panel_begin("steps", .{ direction = .row, is_frameless = true, align = .center }) {
        return;
    }
    defer interface.panel_end();
    step_draw(interface, calendar, "<", -1);

    let heading := switch calendar.view {
        case .month: { f"{calendar.shown.year:0>4}-{calendar.shown.month:0>2}" };
        case .week: {
            // A week cut off by an end of the calendar is named by the day that is shown.
            let first := calendar.first_day().or(calendar.shown);
            let last := date_at(calendar.day_first() + WEEKDAYS - 1).or(calendar.shown);
            f"{first} to {last.month:0>2}-{last.day:0>2}"
        };
    };
    interface.size_next(ui.grow(1.0));
    if interface.panel_begin("heading", .{ is_frameless = true, align = .center }) {
        interface.label(heading);
        interface.panel_end();
    }
    step_draw(interface, calendar, ">", 1);
};

const step_draw := fn(
    interface: *mut Interface($State, $presenter),
    calendar: *mut Calendar,
    label: String,
    direction: s32,
) {
    let next := calendar.stepped(direction);
    if next is .none {
        interface.disabled_begin();
    }
    if interface.button(label) {
        calendar.shown = next.or(calendar.shown);
    }
    if next is .none {
        interface.disabled_end();
    }
};

/// The names of the seven columns, in a week with their dates.
const names_draw := fn(interface: *mut Interface($State, $presenter), calendar: *Calendar, first: s64) {
    let color := interface.look().style.text_dim;
    for column in 0 .. WEEKDAYS {
        let weekday := math.rem_floor(meta.enum_value(calendar.week_start) + column, WEEKDAYS);
        let name := WEEKDAY_NAMES[weekday];
        let date := if calendar.view == .week { date_at(first + column) } else { .none };
        interface.label(if let .some(day) := date { f"{name} {day.day}" } else { name }, color);
    }
};

const Grid.month_draw := fn(grid: *mut Grid, interface: *mut Interface($State, $presenter)) {
    let calendar := grid.calendar;
    let options: ui.Panel = .{ direction = .grid, columns = WEEKDAY_NAMES.count, is_frameless = true };
    if not interface.panel_begin("month", options) {
        return;
    }
    defer interface.panel_end();
    let first := calendar.day_first();
    names_draw(interface, calendar, first);

    for place in 0 .. WEEKS * WEEKDAY_NAMES.count {
        let .some(date) := date_at(first + convert.exact(s64, place)) else {
            interface.space(0.0, 0.0);
            continue;
        };
        if not cell_begin(interface, place) {
            continue;
        }
        let is_outside := date.month != calendar.shown.month;
        if is_outside {
            interface.opacity_begin(OUTSIDE_OPACITY);
        }
        let is_today := if let .some(today) := calendar.today { today == date } else { false };
        if interface.selectable(f"{date.day}", is_today, true) {
            grid.edit = .some(.create(.{ date, time = calendar.month_start }));
        }
        if is_outside {
            interface.opacity_end();
        }

        let cell: Cell = .{ date };
        let own := grid.take(cell_key(0, place));
        // The one with the focus is always among those that are drawn, or the keys would go on with another.
        let mut kept: ?u64 = .none;
        for rank in DAY_EVENTS_MAX .. math.max(own.count, DAY_EVENTS_MAX) {
            if grid.is_focused(&own[rank]) {
                kept = .some(rank);
            }
        }
        let whole := math.min(own.count, if kept is .some(_) { DAY_EVENTS_MAX - 1 } else { DAY_EVENTS_MAX });
        for placed in own[..whole] {
            grid.event_draw(interface, placed.index);
        }
        if let .some(rank) := kept {
            grid.event_draw(interface, own[rank].index);
        }
        // Its week has room for all of them.
        if own.count > DAY_EVENTS_MAX and interface.button(f"+{own.count - DAY_EVENTS_MAX} more##more") {
            calendar.view = .week;
            calendar.shown = date;
        }
        grid.cell_end(interface, cell);
    }
};

const Grid.week_draw := fn(grid: *mut Grid, interface: *mut Interface($State, $presenter)) {
    let calendar := grid.calendar;
    let options: ui.Panel = .{ direction = .grid, columns = WEEKDAY_NAMES.count + 1, is_frameless = true };
    if not interface.panel_begin("week", options) {
        return;
    }
    defer interface.panel_end();
    let first := calendar.day_first();
    // Above the hours.
    interface.space(0.0, 0.0);
    names_draw(interface, calendar, first);

    for hour in calendar.hours {
        interface.label(HOUR_LABELS[u64.(hour)], interface.look().style.text_dim);
        for column in 0 .. WEEKDAYS {
            let .some(date) := date_at(first + column) else {
                interface.space(0.0, 0.0);
                continue;
            };
            if not cell_begin(interface, cell_key(u64.(hour), convert.exact(u64, column))) {
                continue;
            }
            let cell: Cell = .{ date, hour = .some(hour) };
            for placed in grid.take(cell_key(hour, convert.exact(u64, column))) {
                grid.event_draw(interface, placed.index);
            }
            if interface.button("+") {
                grid.edit = .some(.create(.{ date, time = .{ hour } }));
            }
            grid.cell_end(interface, cell);
        }
    }
};

/// The calendar over `events`, in any order; those of other days are passed over. It gives what the person asked for in
/// this pass, the last where a pass had more than one.
@trace("ui.calendar")
pub const Interface.calendar := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    calendar: *mut Calendar,
    events: Slice(*Event),
    site: meta.Location = meta.caller(),
) -> ?Edit
requires calendar.shown.is_valid()
    and calendar.month_start.is_valid()
    and calendar.hours.start < calendar.hours.end
    and calendar.hours.end <= HOURS
    and calendar.drag_kind < ui.DRAG_KINDS_MAX
    and (calendar.bounds.count == 0 or calendar.bounds.count == events.count)
{
    for place in calendar.bounds {
        *place = .{};
    }
    if not interface.panel_begin(id, .{ is_frameless = true }, site) {
        return .none;
    }
    defer interface.panel_end();

    // An event the keys took out of sight takes the view along, until the focus goes elsewhere. The program may show
    // another day at any time, so only a move does it.
    if let .some(focused) := calendar.focused {
        if focused.widget != interface.state.focus {
            calendar.focused = .none;
        }
        for event in events {
            let is_moved := event.id == focused.event and event.start.date != focused.date;
            if calendar.focused is .none or not is_moved {
                continue;
            }
            calendar.focused = .some(.{ event = event.id, widget = focused.widget, date = event.start.date });
            if not calendar.is_shown(event.start.date) {
                calendar.shown = event.start.date;
            }
        }
    }

    let identity := interface.identity();
    header_draw(interface, calendar);
    let .value(placed) := calendar.placed(events) else {
        log.warn("a calendar has no memory to sort its events", .{ calendar = id, events = events.count });
        return .none;
    };
    let mut grid: Grid = .{ calendar, events, identity, placed };
    switch calendar.view {
        case .week: {
            grid.week_draw(interface);
        };
        case .month: {
            grid.month_draw(interface);
        };
    }
    if let .some(edit) := grid.edit {
        log.debug("calendar edit", .{ calendar = id, edit = f"{edit:?}" });
    }
    return grid.edit;
};
