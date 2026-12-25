//! Fields for one kind of value each: a number that is typed, stepped and dragged, a text that is completed from a
//! list, and a date with its calendar.
//!
//! ```nya
//! interface.number_input("Seats", &mut seats, .{ minimum = 1.0, maximum = 12.0, is_ranged = true });
//! if interface.combobox("City", CITIES, &mut city, &mut query) {
//!     map.show(CITIES[city]);
//! }
//! interface.date_picker("Arrival", &mut arrival);
//! ```
scope entry;

const convert := scope "std/convert";
const core := scope "engine/ui/core";
const edit := scope "engine/ui/edit";
const hash := scope "std/hash";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const present := scope "engine/ui/present";
const text := scope "std/text";
const time := scope "std/time";
const ui := scope "engine/ui";

const Interface := ui.Interface;

/// The longest number of nine decimals fits.
pub const NUMBER_BYTES_MAX: u64 = 336;
/// What a list under a field shows at once.
pub const COMBOBOX_ROWS: u64 = 8;

/// How far a press travels, in units, before it drags the number instead of starting the typing.
const DRAG_SLOP: f32 = 3.0;
/// Shift drags a tenth as fast.
const DRAG_FINE: f64 = 0.1;
/// A pixel changes a number without a range by this share of what it was, and never by less than this share of a step.
const DRAG_SHARE: f64 = 0.01;
const DRAG_STEP_SHARE: f64 = 0.1;

const DAYS_A_WEEK: u64 = 7;
const WEEKDAYS: String[DAYS_A_WEEK] = .{ "Mo", "Tu", "We", "Th", "Fr", "Sa", "Su" };
const DATE_FIRST: time.Date = .{ year = 1970, month = 1, day = 1 };
const DATE_NONE := "No date";

// Numbers.

pub const NumberInput := struct {
    minimum: f64 = -f64.infinity;
    maximum: f64 = f64.infinity;
    /// Of an arrow, and what a drag with control held snaps to.
    step: f64 = 1.0;
    /// 0 keeps it whole.
    decimals: u64 = 0;
    /// The box fills with the share of the range, and a drag across the box is a drag across the range.
    is_ranged: b8 = false;
    /// Behind the number while it is not typed, "kg".
    unit: String = "";
} requires minimum <= maximum and step > 0.0 and decimals <= edit.DECIMALS_MAX
    and (not is_ranged or math.is_finite(maximum - minimum));

/// The one number of an interface that is typed or dragged.
pub const Number := struct {
    typed: Typed = .{};
    /// The field that is pressed, how wide it is in pixels and what it held before.
    held: u64 = 0;
    held_width: f32 = 0.0;
    held_value: f64 = 0.0;
    is_dragging: b8 = false;
    /// The rows of the one combobox whose list is open.
    choices: Choices = .{};
};

/// The options that hold what a combobox has typed in it, found again when what they were found for changed and not in
/// every pass. An options table that changes in any place is read again at the next key, since the bytes of every
/// option are in `options_hash`.
const Choices := struct {
    has_rows: b8 = false;
    id: u64 = 0;
    query_hash: u64 = 0;
    options_count: u64 = 0;
    options_hash: u64 = 0;
    /// The number of each in the options, the first `COMBOBOX_ROWS` that hold the query.
    count: u64 = 0;
    rows: u64[COMBOBOX_ROWS] = .{};
};

/// What is written in the field `id` and not yet its value.
const Typed := struct {
    id: u64 = 0;
    words: text.Fixed(NUMBER_BYTES_MAX) = .{};
    /// In this input pass.
    is_declared: b8 = false;
};

/// After the turn of the field `id`, whose text is `words`: the one place that says when something typed becomes a
/// value. It is kept while the field has the keyboard and answered once the field has it no more, whatever took it.
/// Only escape leaves nothing.
const Interface.typed_take := fn(
    interface: *mut Interface($State, $presenter),
    id: u64,
    words: String,
    was_typing: b8,
) -> ?text.Fixed(NUMBER_BYTES_MAX) {
    let kept := &mut interface.number.typed;
    if interface.state.editor.owner == id {
        if kept.id != id and kept.id != 0 {
            log.warn("a field starts before the last one had its turn, and what was typed there is dropped", .{});
        }
        *kept = .{ id, is_declared = true };
        kept.words.set(words);
        return .none;
    }
    if kept.id != id {
        return .none;
    }
    let mut written := kept.words;
    if was_typing {
        written.set(words);
    }
    *kept = .{};
    return if was_typing and interface.is_escaped() { .none } else { .some(written) };
};

/// As an input pass ends. What belongs to a field that left the interface goes with it, or the next one of its name
/// would take it for its own. A row of a list stays declared while it is typed into, also out of sight, unless that list
/// stands in a row of another one, which scrolls away with all that is in it.
pub const Number.settle := fn(number: *mut Number) {
    if number.typed.is_declared {
        number.typed.is_declared = false;
    } else if number.typed.id != 0 {
        log.warn("a field left the interface while it was typed into, and what was typed went with it", .{});
        number.typed = .{};
    }
};

/// A number of any type. A click types it, a drag across it changes it, and the arrows step it while it is typed.
/// Shift makes a drag fine, control snaps it to steps and escape takes it back. It never leaves the bounds or the type.
/// True in the pass that changed `value`.
pub const Interface.number_input := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    value: *mut $T,
    options: NumberInput = .{},
    site: meta.Location = meta.caller(),
) -> b8
requires (meta.kind(T) is .integer or meta.kind(T) is .float)
{
    let mut number := convert.round_nearest(f64, *value);
    // A 64 bit integer past 2^53 that nobody touched keeps the digits an `f64` has no room for.
    if not interface.number_place(label, &mut number, options, site) {
        return false;
    }
    *value = convert.saturate(T, number);
    return true;
};

const Interface.number_place := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    value: *mut f64,
    options: NumberInput,
    site: meta.Location,
) -> b8 {
    let state := &mut interface.state;
    let is_input := interface.is_input();
    let before := *value;
    let id := state.id_unique(interface.id(label, site), label, site);
    if is_input {
        interface.number_drag(id, value, options);
    }

    let was_typing := state.editor.owner == id and interface.number.typed.id == id;
    // It may get the keyboard in this very turn, and the letters with it.
    let was_waiting := is_input and state.typing_waited(id) is .some(_);
    if is_input and was_typing {
        let steps := (if state.given.has_key(.up) { 1.0 } else { 0.0 })
            - (if state.given.has_key(.down) { 1.0 } else { 0.0 });
        if steps != 0.0 and let .some(typed) := number_read(interface.number.typed.words.view(), options) {
            let stepped := number_fit(typed + steps * options.step, options);
            interface.number.typed.words.set(edit.decimals_text(stepped, options.decimals));
            state.editor.caret_set(interface.number.typed.words.count, false);
        }
    }

    let shown := edit.decimals_text(*value, options.decimals);
    let mut words: text.Fixed(NUMBER_BYTES_MAX) = .{};
    if was_typing {
        words = interface.number.typed.words;
    } else {
        // The unit is no part of what is typed.
        words.set(shown);
        if options.unit != "" and not was_waiting {
            words_append_cut(&mut words, " ");
            words_append_cut(&mut words, options.unit);
        }
    }
    let width := options.maximum - options.minimum;
    let fill: ?f32 = if options.is_ranged and width > 0.0 {
        .some(convert.saturate(f32, math.clamp((*value - options.minimum) / width, 0.0 ..= 1.0)))
    } else {
        .none
    };
    let first := state.widgets.count;
    let mut target := edit.target_of(&mut words, NUMBER_BYTES_MAX);
    let _ := interface.text_input_place(label, &mut target, .{ fill }, site);
    if not is_input {
        return false;
    }

    let is_typing := state.editor.owner == id;
    if is_typing and not was_typing and not was_waiting {
        words.set(shown);
        state.editor.clamp(shown);
    }
    if let .some(typed) := interface.typed_take(id, words.view(), was_typing)
        and let .some(written) := number_read(typed.view(), options) {
            *value = written;
        }
    if state.widgets.count == first {
        return *value != before;
    }
    if not is_typing and state.active == id and state.given.is_pointer_pressed {
        interface.number.held = id;
        interface.number.held_width = interface.last_bounds().width;
        interface.number.held_value = *value;
        interface.number.is_dragging = false;
    }
    *value = number_fit(*value, options);
    return *value != before;
};

/// A value that is typed as text and not to be seen: stars while it is written and nothing of it afterwards, so
/// `placeholder` says that there is one. `read` makes the value of what was typed, `.none` where it is none. True in the
/// pass that changed `value`.
pub const Interface.secret_input := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    value: *mut $T,
    placeholder: String,
    $read: fn(words: String) -> ?T,
    site: meta.Location = meta.caller(),
) -> b8 {
    let state := &mut interface.state;
    let id := state.id_unique(interface.id(label, site), label, site);
    let was_typing := state.editor.owner == id and interface.number.typed.id == id;
    let mut words: text.Fixed(NUMBER_BYTES_MAX) = .{};
    if was_typing {
        words = interface.number.typed.words;
    }
    let mut target := edit.target_of(&mut words, NUMBER_BYTES_MAX);
    let _ := interface.text_input_place(label, &mut target, .{ placeholder, is_masked = true }, site);
    if not interface.is_input() {
        return false;
    }
    let .some(written) := interface.typed_take(id, words.view(), was_typing) else {
        return false;
    };
    if text.trim(written.view()) == "" {
        return false;
    }
    let .some(typed) := read(text.trim(written.view())) else {
        state.cue_set(.refuse);
        return false;
    };
    *value = typed;
    return true;
};

const Interface.number_drag := fn(
    interface: *mut Interface($State, $presenter),
    id: u64,
    value: *mut f64,
    options: NumberInput,
) {
    let state := &mut interface.state;
    let number := &mut interface.number;
    let given := &state.given;
    if number.held != id {
        return;
    }
    if state.active != id {
        number.held = 0;
        number.is_dragging = false;
        return;
    }
    let point := state.pointer.or(state.touch_origin);
    let travel := point - state.touch_origin;
    let slop := interface.pixels(if given.is_touch { core.TOUCH_SLOP } else { DRAG_SLOP });
    if math.abs(travel.x) > slop and math.abs(travel.x) > math.abs(travel.y) {
        number.is_dragging = true;
    }
    if not number.is_dragging {
        return;
    }
    if interface.press_take(.cancel) {
        *value = number.held_value;
        number.held = 0;
        number.is_dragging = false;
        state.active = 0;
        return;
    }
    let range := options.maximum - options.minimum;
    let speed := if options.is_ranged {
        range / f64.(math.max(number.held_width, 1.0))
    } else {
        math.max(math.abs(number.held_value) * DRAG_SHARE, options.step * DRAG_STEP_SHARE)
    };
    let sideways := if interface.is_mirrored() { -travel.x } else { travel.x };
    let mut moved := f64.(sideways) * speed * (if given.is_shifted() { DRAG_FINE } else { 1.0 });
    if given.is_commanding() {
        moved = math.round(moved / options.step) * options.step;
    }
    *value = number_fit(number.held_value + moved, options);
    if given.is_pointer_released {
        // The release ends the drag, and does not type.
        number.held = 0;
        number.is_dragging = false;
        state.active = 0;
    }
};

const number_fit := fn(value: f64, options: NumberInput) -> f64 {
    let whole := if options.decimals == 0 { math.round(value) } else { value };
    return math.clamp(whole, options.minimum ..= options.maximum);
};

/// What of `piece` fits behind `words`, cut at a whole character as `set` cuts.
const words_append_cut := fn(words: *mut text.Fixed(NUMBER_BYTES_MAX), piece: String) {
    let _ := words.append(text.truncate(piece, NUMBER_BYTES_MAX - words.count));
};

const number_read := fn(words: String, options: NumberInput) -> ?f64 {
    let .value(number) := f64.parse(text.trim(words)) else {
        return .none;
    };
    return if math.is_finite(number) { .some(number_fit(number, options)) } else { .none };
};

// Texts from a list.

/// A field that lists those of `options` that hold what is typed, whatever its case. A pick writes its words into `query`; until then
/// `query` is whatever was typed, which may be none of them. Typing, a click, the down arrow and return open the list,
/// and tab only passes by. In the open list return takes the first and the down arrow steps in. True in the pass that
/// picked one, whose number then is in `selected`.
pub const Interface.combobox := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    options: Slice(*String),
    selected: *mut u64,
    query: *mut text.Fixed($capacity),
    site: meta.Location = meta.caller(),
) -> b8 {
    let state := &mut interface.state;
    let is_input := interface.is_input();
    let id := state.id_unique(interface.id(label, site), label, site);
    let key := ui.id_ordinal(id, 1);
    let was_typing := is_input and state.editor.owner == id;
    let was_open := state.open == key;
    let is_tabbed := state.focus_tabbed == id;
    // The key itself, since a field that is typed into takes the directions away from the widgets.
    let is_down := was_typing and state.given.has_key(.down);
    // Taken before the field reads it, for which it is the end of the typing.
    let is_returned := was_typing and enter_take(&mut state.given);
    if is_returned {
        state.is_confirming = false;
    }

    let first := state.widgets.count;
    let is_typed := interface.text_input(label, query, .{}, site);
    let field := interface.last_bounds();
    if state.widgets.count == first {
        return false;
    }
    let is_typing := state.editor.owner == id;
    if is_input {
        let is_started := is_typing and not was_typing and not is_tabbed;
        if is_typed or is_started or is_down or is_returned {
            state.open_set(key, id);
        }
        let is_ended := interface.is_escaped() or (was_typing and not is_typing and state.has_press(.tab));
        // A row that is typed into is declared out of view as well, where a list under it would take presses unseen.
        let is_away := not field.overlaps(state.top().clip);
        if state.open == key and (is_ended or is_away) {
            state.open_close(false);
        }
    }
    if state.open != key {
        return false;
    }
    state.is_open_seen = true;

    let choices := &mut interface.number.choices;
    choices_find(choices, id, options, query.view());
    let count := choices.count;
    let mut labels: String[COMBOBOX_ROWS] = .{};
    // One that names no row, for a choice the list does not show.
    let mut picked := COMBOBOX_ROWS;
    for row in 0 .. count {
        labels[row] = options[choices.rows[row]];
        picked = if choices.rows[row] == *selected { row } else { picked };
    }
    let mut is_taken := is_returned and was_open and count > 0;
    if is_taken {
        picked = 0;
    } else if count > 0 {
        let is_entered := is_down and was_open;
        if is_entered {
            state.typing_stop();
            picked = 0;
        }
        is_taken = interface.choice_list(
            label,
            labels[..count],
            &mut picked,
            .{ trigger = field, is_entered, width_minimum = field.width },
        );
    }
    if is_input {
        interface.open_dismiss(field);
    }
    state.last = field;
    if not is_taken {
        return false;
    }
    *selected = choices.rows[picked];
    query.set(labels[picked]);
    if state.editor.owner == id {
        state.typing_stop();
    }
    state.open_close(false);
    state.focus_to(first);
    return true;
};

/// The first `COMBOBOX_ROWS` of `options` that hold `query`, whatever its case, in `choices`. They are looked for again
/// only where the field, the query or the options are not those they were found for.
const choices_find := fn(choices: *mut Choices, id: u64, options: Slice(*String), query: String) {
    let query_hash := hash.fnv1a(query.bytes());
    let mut options_hash := options.count;
    for option in options {
        options_hash = hash.fnv1a(option.bytes(), options_hash);
        options_hash = ui.id_ordinal(options_hash, option.count);
    }
    let is_found := choices.has_rows
        and choices.id == id
        and choices.query_hash == query_hash
        and choices.options_count == options.count
        and choices.options_hash == options_hash;
    if is_found {
        return;
    }
    choices.has_rows = true;
    choices.id = id;
    choices.query_hash = query_hash;
    choices.options_count = options.count;
    choices.options_hash = options_hash;
    choices.count = 0;
    for index in 0 .. options.count {
        if choices.count == COMBOBOX_ROWS {
            break;
        }
        if text.find_ignore_case(options[index], query) is .some(_) {
            choices.rows[choices.count] = index;
            choices.count += 1;
        }
    }
};

const enter_take := fn(given: *mut core.Input) -> b8 {
    let is_pressed := given.has_key(.enter) or given.has_key(.keypad_enter);
    given.keys.retain(fn(key) *key != .enter and *key != .keypad_enter);
    return is_pressed;
};

// Dates.

/// The one calendar of an interface that is open.
pub const DateShown := struct {
    key: u64 = 0;
    /// Any day of the month it shows.
    month: time.Date = DATE_FIRST;
};

/// A row with a date, a click on which opens a month of days to pick from. `week_start` is the first column,
/// `time.first_weekday` of the player's language where that is known. True in the pass that changed `value`.
pub const Interface.date_picker := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    value: *mut time.Date,
    week_start: time.Weekday = .monday,
    site: meta.Location = meta.caller(),
) -> b8 {
    let state := &mut interface.state;
    if not interface.panel_begin(label, .{ direction = .row, is_frameless = true, align = .center }, site) {
        return false;
    }
    let key := interface.id("calendar", site);
    interface.size_next(ui.grow());
    interface.label(present.label_shown(label));
    let opener := state.widgets.count;
    let words := if value.is_valid() { f"{*value}" } else { DATE_NONE };
    // The words change with the date, and what follows `##` does not, so it keeps the focus.
    if interface.button(f"{words}##date") {
        let is_opening := interface.date.key != key;
        interface.date.key = if is_opening { key } else { 0 };
        interface.date.month = if value.is_valid() { *value } else { DATE_FIRST };
    }
    let button := interface.last_bounds();
    let has_opener := state.widgets.count > opener;

    let mut has_changed: b8 = false;
    let mut is_open := interface.date.key == key;
    let was_open := is_open;
    // Seven cells of the widest day.
    let cell := math.ceil(interface.text_width(interface.role(), "30")) + interface.selectable_chrome(true);
    let insets := state.insets(&.{});
    let grid := cell * 7.0 + interface.look().spacing * 6.0 + insets.before.x + insets.after.x;
    if interface.popover_begin("calendar", button, &mut is_open, site, grid) {
        if let .some(day) := interface.calendar_month(value, week_start) {
            has_changed = day != *value;
            *value = day;
            is_open = false;
        }
        interface.popover_end(&mut is_open);
        if not is_open and has_opener and (has_changed or not state.given.is_pointer_pressed) {
            state.focus_to(opener);
        }
    }
    if was_open and not is_open {
        interface.date.key = 0;
    }
    interface.panel_end();
    return has_changed;
};

/// The month that is shown, and the day that was picked.
const Interface.calendar_month := fn(
    interface: *mut Interface($State, $presenter),
    value: *time.Date,
    week_start: time.Weekday,
) -> ?time.Date {
    if interface.panel_begin("month", .{ direction = .row, is_frameless = true, align = .center }) {
        let shown := interface.date.month;
        let is_first := shown.year == 0 and shown.month == 1;
        let is_last := shown.year == time.YEAR_MAX and shown.month == 12;
        let mut step: s32 = 0;
        interface.disabled(
            is_first,
            fn[mut step](interface) {
                if interface.button("<") {
                    step = -1;
                }
            },
        );
        if interface.panel_begin("name", .{ width = ui.grow(), is_frameless = true, align = .center }) {
            interface.label(f"{shown.year:0>4}-{shown.month:0>2}");
            interface.panel_end();
        }
        interface.disabled(
            is_last,
            fn[mut step](interface) {
                if interface.button(">") {
                    step = 1;
                }
            },
        );
        if step != 0 {
            interface.date.month = shown.add_months(step);
        }
        interface.panel_end();
    }

    let mut picked: ?time.Date = .none;
    if interface.panel_begin("days", .{ direction = .grid, columns = DAYS_A_WEEK, is_frameless = true }) {
        let month := interface.date.month;
        let first: time.Date = .{ year = month.year, month = month.month, day = 1 };
        let start := u64.(meta.enum_value(week_start));
        for column in 0 .. DAYS_A_WEEK {
            interface.label(WEEKDAYS[(start + column) % DAYS_A_WEEK], interface.look().style.text_dim);
        }
        for _ in 0 .. (u64.(meta.enum_value(first.weekday())) + DAYS_A_WEEK - start) % DAYS_A_WEEK {
            interface.label("");
        }
        for day in 1 ..= time.days_in_month(month.year, month.month) {
            let date: time.Date = .{ year = month.year, month = month.month, day };
            if interface.selectable(f"{day}", date == *value, true) {
                picked = .some(date);
            }
        }
        interface.panel_end();
    }
    return picked;
};
