//! What hangs over the rest of a surface: a popover under what opened it, a menu of actions under a button, a sheet
//! along an edge, a question with two answers and a card about the widget under the pointer. The program owns the flag
//! that says each one is open, as a dialog's.
//!
//! ```nya
//! if interface.button("Filters") {
//!     is_filtering = not is_filtering;
//! }
//! interface.popover("filters", interface.last_bounds(), &mut is_filtering, fn[mut only_mine](interface) {
//!     interface.checkbox("Only mine", &mut only_mine);
//! });
//! if let .some(picked) := interface.dropdown_menu("Actions", &.{ "Rename", "Duplicate", "", "Delete" }) {
//!     act(picked);
//! }
//! ```
scope overlay;

const core := scope "engine/ui/core";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const ui := scope "engine/ui";
const .{ Rect } := scope "std/rect";

const Interface := ui.Interface;

/// The width of a form, a third of a laptop's screen.
pub const SHEET_SIZE: f32 = 380.0;
/// For a question and a sentence or two under it.
pub const ALERT_WIDTH: f32 = 420.0;
/// For a name, a line of words and a few facts under them.
pub const HOVER_CARD_WIDTH: f32 = 280.0;

/// Between a trigger and what hangs from it.
const GAP: f32 = 6.0;

/// How deep popovers hang from each other: a form in one has a date, whose month is the next.
const POPOVERS_MAX: u64 = 4;

/// The popovers of an interface that are open, each from inside the one before it.
pub const Popovers := struct {
    levels: Popover[POPOVERS_MAX] = .{};
    /// How many are being filled.
    depth: u64 = 0;
};

const Popover := struct {
    key: u64 = 0;
    /// The last pass that declared it.
    pass: u64 = 0;
    /// What had the focus as it opened, which gets it back.
    opener: u64 = 0;
    trigger: Rect = .{};
    /// The first widget declared in it.
    first: u64 = 0;
    /// It opened in this pass.
    is_entered: b8 = false;
};

/// A panel under `trigger`, as wide, or over it where there is more room. Escape and a press beside both close it, and
/// the program's own trigger toggles it. The keys stay in it, and what had the focus gets it back.
pub const Interface.popover := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    trigger: Rect,
    is_open: *mut b8,
    $children: fn(interface: *mut Interface(State, presenter)),
    site: meta.Location = meta.caller(),
) {
    if interface.popover_begin(id, trigger, is_open, site) {
        children(interface);
        interface.popover_end(is_open);
    }
};

/// One stands inside another where it is declared among its children, and beside it only one is open. `width_minimum` is in pixels. `popover_end` only where this is
/// true.
pub const Interface.popover_begin := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    trigger: Rect,
    is_open: *mut b8,
    site: meta.Location = meta.caller(),
    width_minimum: f32 = 0.0,
) -> b8 {
    let level := interface.popovers.depth;
    if level == POPOVERS_MAX {
        if interface.state.is_first_report(u64.(site.line)) {
            log.warn("popovers hang deeper than there is room for", .{ id, popovers_max = POPOVERS_MAX });
        }
        return false;
    }
    let state := &mut interface.state;
    let popover := &mut interface.popovers.levels[level];
    let key := interface.id(id, site);
    let is_input := interface.is_input();
    let is_wanted := *is_open;
    if not is_wanted {
        if is_input and popover.key == key {
            interface.popover_forget(level, true);
        }
        return false;
    }
    if let .some(returning) := &state.returning and popover.key != key {
        popover.opener = returning.opener;
        popover.key = key;
    }
    let is_entered := popover.key != key;
    if is_input and is_entered {
        popover.opener = interface.focus();
        popover.key = key;
    }
    popover.pass = state.pass_serial;
    // One that hangs from this one closes first, and under a dialog neither does.
    let is_innermost := if level + 1 < POPOVERS_MAX {
        let inner := &interface.popovers.levels[level + 1];
        inner.key == 0 or inner.pass + 2 < state.pass_serial
    } else {
        true
    };
    // Taken, so the screen around does not read it as its own way back.
    if is_input and is_innermost and not state.top().is_inert and interface.press_take(.cancel) {
        *is_open = false;
        interface.popover_forget(level, true);
        state.cue_set(.close);
        return false;
    }
    let gap := interface.pixels(GAP);
    let width := math.max(trigger.width, width_minimum);
    let under: Rect = .{ x = trigger.x, y = trigger.far().y + gap, width };
    if not interface.float_begin(id, .{}, under, site, trigger.y - gap) {
        return false;
    }
    popover.trigger = trigger;
    popover.first = state.widgets.count;
    popover.is_entered = is_entered;
    interface.popovers.depth += 1;
    return true;
};

pub const Interface.popover_end := fn(interface: *mut Interface($State, $presenter), is_open: *mut b8)
requires interface.popovers.depth > 0
{
    interface.panel_end();
    let state := &mut interface.state;
    interface.popovers.depth -= 1;
    let level := interface.popovers.depth;
    let opened := interface.popovers.levels[level];
    state.last = opened.trigger;
    if not state.is_input() {
        return;
    }
    if opened.is_entered and state.widgets.count > opened.first {
        state.focus_to(opened.first);
    }
    // The focus goes where the press went, and not back to the trigger.
    let point := state.pointer.or(.{ -1.0, -1.0 });
    let is_beside := not state.is_claimed(point) and not opened.trigger.contains(point);
    if state.given.is_pointer_pressed and is_beside {
        *is_open = false;
        interface.popover_forget(level, false);
    }
};

/// Forgets the one at `level` and all that hung from it.
const Interface.popover_forget := fn(interface: *mut Interface($State, $presenter), level: u64, is_refocusing: b8) {
    if is_refocusing {
        interface.state.focus_give(interface.popovers.levels[level].opener);
    }
    for index in level .. POPOVERS_MAX {
        interface.popovers.levels[index] = .{};
    }
};

/// A button that opens a list of actions, of which an empty one is a line. It gives the number of the one that was
/// picked.
pub const Interface.dropdown_menu := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    labels: Slice(*String),
    site: meta.Location = meta.caller(),
) -> ?u64
requires labels.count > 0
{
    let state := &mut interface.state;
    let key := ui.id_ordinal(interface.id(label, site), 1);
    let is_pressed := interface.button(label, site);
    let bounds := interface.last_bounds();
    let is_opened := is_pressed and state.open != key;
    if is_pressed {
        state.open_set(if is_opened { key } else { 0 }, state.widget_last);
    }
    if state.open != key {
        return .none;
    }
    // Under the button wherever that is now, so a panel that scrolls or moves takes its menu along.
    let picked := interface.action_list(label, labels, .{ at = bounds, is_opened, is_entered = is_opened }, site);
    state.last = bounds;
    return picked;
};

pub const Sheet := struct {
    title: String;
    side: Side = .right;
    /// In units, across the edge it lies along.
    size: f32 = SHEET_SIZE;
    is_closed_outside: b8 = false;
} requires size > 0.0;

pub const Side := enum u8 {
    left;
    right;
    top;
    bottom;
};

/// A dialog along an edge of the surface and as long.
pub const Interface.sheet := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    options: Sheet,
    is_open: *mut b8,
    $children: fn(interface: *mut Interface(State, presenter)),
    site: meta.Location = meta.caller(),
) {
    let state := &interface.state;
    // Anchored and not docked: a docked panel takes room from the others, and this one covers them.
    let anchor: ui.Anchor = switch options.side {
        case .left: { .left };
        case .right: { .right };
        case .top: { .top };
        case .bottom: { .bottom };
    };
    let is_upright := options.side == .left or options.side == .right;
    let width := if is_upright { options.size } else { state.safe.width / state.scale };
    let height := if is_upright { state.safe.height / state.scale } else { options.size };
    let panel: ui.Panel = .{ anchor, width = ui.fixed(width), height = ui.fixed(height), title = options.title };
    if interface.modal_begin(id, panel, options.is_closed_outside, is_open, site) {
        children(interface);
        interface.panel_end();
    }
};

pub const AlertDialog := struct {
    title: String;
    /// What happens on `confirm`.
    words: String = "";
    confirm: String;
    cancel: String = "Cancel";
    /// It cannot be undone, which the button says in its colour.
    is_danger: b8 = false;
};

/// A question that waits for one of two answers. True in the pass that confirmed it. Escape is the other answer, and a
/// press beside it is none.
pub const Interface.alert_dialog := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    question: AlertDialog,
    is_open: *mut b8,
    site: meta.Location = meta.caller(),
) -> b8 {
    let was_shown := if let .some(index) := interface.state.panel_find(ui.id_named(core.ROOT_KEY, id)) {
        interface.state.panels[index].is_dialog_open
    } else {
        false
    };
    // Of a set width: words that wrap in a panel that fits them would each wait for the other, and the buttons would
    // not stand where the last pass drew them.
    let width := math.min(ALERT_WIDTH, interface.state.safe.width / interface.scale());
    let panel: ui.Panel = .{ anchor = .center, width = ui.fixed(width), title = question.title };
    if not interface.modal_begin(id, panel, false, is_open, site) {
        return false;
    }
    if question.words != "" {
        interface.panel(
            "words",
            .{ is_frameless = true, overflow = .wrap },
            fn[question](interface) {
                interface.label(question.words, interface.look().style.text_dim);
            },
        );
    }
    let mut is_confirmed: b8 = false;
    if interface.panel_begin("answers", .{ direction = .row, is_frameless = true, align = .center }) {
        interface.size_next(ui.grow());
        interface.space(0.0, 0.0);
        // The answer that loses nothing comes first and has the focus.
        let first := interface.state.widgets.count;
        if interface.button(question.cancel) {
            *is_open = false;
        }
        if interface.is_input() and not was_shown and interface.state.widgets.count > first {
            interface.state.focus_to(first);
        }
        if question.is_danger {
            interface.style_push("danger");
        }
        if interface.button(question.confirm) {
            *is_open = false;
            is_confirmed = true;
        }
        if question.is_danger {
            interface.style_pop();
        }
        interface.panel_end();
    }
    interface.panel_end();
    return is_confirmed;
};

/// `children` under the last widget while the pointer rests on it or the keys gave it the focus. It is there to read
/// and takes no input, so it never gets the click that was meant for the widget.
pub const Interface.hover_card := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    $children: fn(interface: *mut Interface(State, presenter)),
    site: meta.Location = meta.caller(),
) {
    let state := &interface.state;
    if state.is_input() or state.top().is_covered {
        return;
    }
    let trigger := state.last;
    let is_focused := state.is_focus_keyed and state.widget_last != 0 and state.widget_last == state.focus;
    let is_hovered := if let .some(point) := interface.pointer() { trigger.contains(point) } else { false };
    if not is_focused and not is_hovered {
        return;
    }
    let gap := interface.pixels(GAP);
    let width := interface.pixels(HOVER_CARD_WIDTH);
    let under: Rect = .{ x = trigger.x, y = trigger.far().y + gap, width };
    if interface.float_begin(id, .{ overflow = .wrap }, under, site, trigger.y - gap) {
        children(interface);
        interface.panel_end();
    }
    interface.state.last = trigger;
};
