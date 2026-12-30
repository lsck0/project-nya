//! What is carried from one place to another: a source, a target, a list that is sorted by hand, by the pointer, a
//! finger or the keys, and files let go over the window.
//!
//! ```nya
//! interface.icon(card.picture);
//! _ = interface.drag_source(.{ kind = CARD, value = card.id, label = card.name });
//!
//! interface.badge("bin");
//! if let .some(card) := interface.drop_target(1 << CARD) {
//!     cards.remove(card.value);
//! }
//! ```
//!
//! Source and target are the last widget or container that was placed. A mouse lifts what it moves, and a finger what
//! it rests on for a moment, since one that moves is scrolling. Escape puts it back.
scope drag;

const app_event := scope "engine/event";
const core := scope "engine/ui/core";
const input := scope "engine/input";
const list := scope "std/list";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const text := scope "std/text";
const ui := scope "engine/ui";
const .{ Interface } := scope "engine/ui";
const .{ Color } := scope "std/color";
const .{ Rect } := scope "std/rect";

/// Each kind is one bit of what a target takes.
pub const DRAG_KINDS_MAX: u32 = 32;
pub const LABEL_BYTES_MAX: u64 = 64;
/// Lists in one pass that the keys move items between.
pub const SORTABLES_MAX: u64 = 16;
/// Items of one list; those past it are shown and stay where they are.
pub const ITEMS_MAX: u64 = 128;

const HOLD_SECONDS: f64 = 0.4;
const SOURCE_OPACITY: f32 = 0.35;

// In units.
const SLOP: f32 = 6.0;
const MARK: f32 = 3.0;

/// What is carried: the program's own kinds and values, and the words shown at the pointer.
pub const Payload := struct {
    kind: u32 = 0;
    value: u64;
    label: String = "";
} requires kind < DRAG_KINDS_MAX;

const Phase := enum u8 {
    none;
    pressed;
    lifted;
};

/// Where an item of a sorted list stands.
pub const Position := struct {
    list: u32;
    index: u64;
};

/// The one thing that is carried in an interface.
pub const Carrying := struct {
    phase: Phase = .none;
    kind: u32 = 0;
    value: u64 = 0;
    label: text.Fixed(LABEL_BYTES_MAX) = .{};
    /// Of an item of a sorted list, where it is now.
    sorted: ?Position = .none;
    origin: f32x2 = .{ 0.0, 0.0 };
    /// Where in the source it was taken.
    grip: f32x2 = .{ 0.0, 0.0 };
    width: f32 = 0.0;
    pressed_seconds: f64 = 0.0;
    /// Declared in this pass.
    is_seen: b8 = false;
    /// A target took it in this pass.
    is_dropped: b8 = false;

    lists: Lists = .{};
    lists_next: Lists = .{};
    /// By the keys to a list that is declared later, which reports it: a program that applies a move at once would
    /// otherwise declare the item twice.
    pending: ?Move = .none;
};

const Lists := list.Fixed(struct { list: u32; kind: u32; count: u64; }, SORTABLES_MAX);

const Carrying.payload := fn(carried: *Carrying) -> Payload {
    return .{ kind = carried.kind, value = carried.value, label = carried.label.view() };
};

const Carrying.is_of := fn(carried: *Carrying, payload: *Payload) -> b8 {
    return carried.phase != .none and carried.kind == payload.kind and carried.value == payload.value;
};

/// As a pass opens: escape puts back what is lifted and is no cancel to the dialog around it.
pub const Interface.carry_begin := fn(interface: *mut Interface($State, $presenter)) {
    let carried := &mut interface.carried;
    carried.is_seen = false;
    carried.is_dropped = false;
    if interface.is_input() {
        carried.lists_next.clear();
        carried.pending = .none;
        if carried.phase == .lifted and interface.press_take(.cancel) {
            interface.carry_stop();
        }
    }
};

const Interface.carry_stop := fn(interface: *mut Interface($State, $presenter)) {
    interface.carried.phase = .none;
    interface.state.is_carrying = false;
};

/// As a pass closes: a release ends it, taken or not, and the words at the pointer lie over everything.
pub const Interface.carry_end := fn(
    interface: *mut Interface($State, $presenter),
    site: meta.Location = meta.caller(),
) {
    let carried := &mut interface.carried;
    let given := &interface.state.given;
    if interface.is_input() {
        carried.lists = carried.lists_next;
        let is_let_go := given.is_pointer_released or not given.is_pointer_down;
        let is_lost := carried.phase == .pressed and not carried.is_seen;
        if carried.phase != .none and (is_let_go or is_lost) {
            interface.carry_stop();
        }
        return;
    }
    if carried.phase != .lifted {
        return;
    }
    // In the draw pass alone, or it would take the pointer from the target under it.
    let point := interface.state.pointer.or(.{ 0.0, 0.0 }) - carried.grip;
    let at: Rect = .{ x = point.x, y = point.y, width = carried.width };
    let words := carried.label;
    if interface.float_begin("carried", .{ align = .center }, at, site, at.y) {
        interface.label(words.view());
        interface.panel_end();
    }
};

/// The last widget or container can be carried away. True while it is.
pub const Interface.drag_source := fn(interface: *mut Interface($State, $presenter), payload: Payload) -> b8 {
    return interface.source_at(interface.last_bounds(), payload, .none);
};

const Interface.source_at := fn(
    interface: *mut Interface($State, $presenter),
    bounds: Rect,
    payload: Payload,
    sorted: ?Position,
) -> b8 {
    let state := &mut interface.state;
    let carried := &mut interface.carried;
    let given := &state.given;
    let is_usable := interface.is_input() and not interface.is_disabled() and not state.top().is_inert;
    if is_usable and carried.phase == .none and given.is_pointer_pressed {
        if let .some(point) := interface.pointer() and bounds.contains(point) {
            carried.phase = .pressed;
            carried.kind = payload.kind;
            carried.value = payload.value;
            carried.label.set(payload.label);
            carried.origin = point;
            carried.grip = .{ point.x - bounds.x, point.y - bounds.y };
            carried.width = bounds.width;
            carried.pressed_seconds = given.now_seconds;
        }
    } else if is_usable and carried.phase == .pressed and carried.is_of(&payload) {
        let travel := math.abs(state.pointer.or(carried.origin) - carried.origin);
        let distance := math.max(travel.x, travel.y);
        // A finger that moves before it has rested is scrolling, and a mouse that moves far enough is carrying.
        let is_scrolling := given.is_touch
            and (distance > interface.pixels(core.TOUCH_SLOP) or state.touch_scroller != 0);
        let is_far := if given.is_touch {
            given.now_seconds - carried.pressed_seconds >= HOLD_SECONDS
        } else {
            distance > interface.pixels(SLOP)
        };
        if not given.is_pointer_down or is_scrolling {
            interface.carry_stop();
        } else if is_far {
            // The press that lifted it activates nothing, and the finger no longer scrolls the list under it.
            carried.phase = .lifted;
            state.is_carrying = true;
            state.active = 0;
            state.touch_scroller = 0;
            interface.is_dragging = false;
            state.cue_set(.press);
        }
    }
    if not carried.is_of(&payload) {
        return false;
    }
    // Where it stands now, which the program or a key may have changed since the lift.
    carried.is_seen = true;
    carried.sorted = sorted;
    return carried.phase == .lifted;
};

/// The last widget or container takes what is of one of `kinds`, a bit each. It gives what was let go over it.
pub const Interface.drop_target := fn(interface: *mut Interface($State, $presenter), kinds: u32) -> ?Payload {
    let bounds := interface.last_bounds();
    if interface.carried.phase != .lifted or not bounds.contains(interface.pointer()?) {
        return .none;
    }
    let is_taken := (kinds & (u32.(1) << interface.carried.kind)) != 0;
    if interface.is_drawn(bounds) {
        let style := &interface.look().style;
        interface.outline_draw(bounds, if is_taken { style.accent } else { style.danger });
    }
    if not is_taken or not interface.is_let_go() {
        return .none;
    }
    interface.carried.is_dropped = true;
    interface.state.cue_set(.activate);
    return .some(interface.carried.payload());
};

const Interface.is_let_go := fn(interface: *Interface($State, $presenter)) -> b8 {
    return interface.is_input() and interface.state.given.is_pointer_released and not interface.carried.is_dropped;
};

const Interface.outline_draw := fn(interface: *mut Interface($State, $presenter), bounds: Rect, color: Color) {
    let thickness := math.max(interface.pixels(MARK), 1.0);
    let edges: Rect[4] = .{
        .{ x = bounds.x, y = bounds.y, width = bounds.width, height = thickness },
        .{ x = bounds.x, y = bounds.far().y - thickness, width = bounds.width, height = thickness },
        .{ x = bounds.x, y = bounds.y, width = thickness, height = bounds.height },
        .{ x = bounds.far().x - thickness, y = bounds.y, width = thickness, height = bounds.height },
    };
    for edge in &edges {
        interface.draw(.{ content = .rule, bounds = *edge, color });
    }
};

/// What is lifted now. Its label stands until the pass ends.
pub const Interface.dragged := fn(interface: *Interface($State, $presenter)) -> ?Payload {
    return if interface.carried.phase == .lifted { .some(interface.carried.payload()) } else { .none };
};

/// Control and an arrow, which moves what has the focus: right and down are positive, and it is never both.
pub const Interface.move_keys := fn(interface: *Interface($State, $presenter)) -> ?s32x2 {
    let given := &interface.state.given;
    let state := &interface.state;
    let is_free := interface.is_input() and not interface.is_typing() and state.open == 0
        and not state.is_focus_inherited;
    if not is_free or not given.is_commanding() or given.is_shifted() or given.is_alternating() {
        return .none;
    }
    let along := steps_of(given, .down, .up);
    let rightward := if along == 0 { steps_of(given, .right, .left) } else { 0 };
    // In a mirrored window what comes next stands on the left.
    let across := if interface.is_mirrored() { -rightward } else { rightward };
    return if along != 0 or across != 0 { .some(.{ across, along }) } else { .none };
};

const steps_of := fn(given: *ui.Input, forward: input.Key, back: input.Key) -> s32 {
    return (if given.has_key(forward) { 1 } else { 0 }) - (if given.has_key(back) { 1 } else { 0 });
};

// Sorting by hand.

pub const Sortable := struct {
    /// Lists of one kind pass items to each other.
    kind: u32 = 0;
    /// The program's number for this list, which a move names.
    list: u32 = 0;
    panel: ui.Panel = .{};
    item: ui.Panel = .{};
} requires kind < DRAG_KINDS_MAX;

/// An item from one place to another. `to.index` counts the target list without the item itself.
pub const Move := struct {
    payload: Payload;
    from: Position;
    to: Position;
};

const Shift := struct {
    index: u64;
    value: u64;
    steps: s32x2;
};

/// A list whose items the person puts in order. It changes nothing: it gives the move that was asked for, and the
/// program makes it. `payload_of` names each item, and `children` fills it.
pub const Interface.sortable := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    options: Sortable,
    count: u64,
    $payload_of: fn(index: u64) -> Payload,
    $children: fn(interface: *mut Interface(State, presenter), index: u64),
    site: meta.Location = meta.caller(),
) -> ?Move {
    let around := interface.identity();
    if not interface.panel_begin(id, options.panel, site) {
        return .none;
    }
    let own := interface.identity();
    let mut places: list.Fixed(Rect, ITEMS_MAX) = .{};
    let mut shifted: ?Shift = .none;
    for index in 0 .. count {
        let payload := payload_of(index);
        assert payload.kind == options.kind;
        // Named under what holds the lists and not under the list, so an item that moved is the same container,
        // measured and drawn in the pass it lands, and its widgets keep their focus.
        // The item is named by its kind and value as ordinals, which allocates no text to hash.
        interface.identity_set(ui.id_ordinal(ui.id_ordinal(around, payload.kind), payload.value));
        let is_open := interface.panel_begin("item", options.item);
        interface.state.containers[interface.state.containers.count - (if is_open { 2 } else { 1 })].scope_key = own;
        if not is_open {
            continue;
        }
        let first := interface.state.widgets.count;
        let is_lifted := interface.carried.phase == .lifted and interface.carried.is_of(&payload);
        interface.opacity_begin(if is_lifted { SOURCE_OPACITY } else { 1.0 });
        children(interface, index);
        interface.opacity_end();
        interface.panel_end();
        if places.push(interface.last_bounds()) is .error {
            continue;
        }
        let position: Position = .{ list = options.list, index };
        _ = interface.source_at(interface.last_bounds(), payload, .some(position));
        if let .some(found) := interface.state.focus_found and found >= first {
            if let .some(steps) := interface.move_keys() {
                shifted = .some(.{ index, value = payload.value, steps });
            }
        }
    }
    let move := interface.sortable_move(&options, count, &places, shifted);
    interface.panel_end();
    return move;
};

const Interface.sortable_move := fn(
    interface: *mut Interface($State, $presenter),
    options: *Sortable,
    count: u64,
    places: *list.Fixed(Rect, ITEMS_MAX),
    shifted: ?Shift,
) -> ?Move {
    let carried := &mut interface.carried;
    let is_left_out := interface.is_input()
        and carried.lists_next.push(.{ list = options.list, kind = options.kind, count }) is .error;
    if is_left_out and interface.state.is_first_report(SORTABLES_MAX) {
        log.warn("more sorted lists in one pass than the keys move items between", .{ lists_max = SORTABLES_MAX });
    }
    if let .some(shift) := shifted {
        if let .some(move) := carried.shift_move(options, count, &shift) {
            interface.state.is_reveal_due = true;
            if shift.steps.x <= 0 {
                return .some(move);
            }
            carried.pending = .some(move);
        }
    }
    if let .some(move) := carried.pending and move.to.list == options.list and move.payload.kind == options.kind {
        carried.pending = .none;
        return .some(move);
    }

    let .some(from) := carried.sorted else {
        return .none;
    };
    let is_over := interface.panel_bounds().contains(interface.pointer()?);
    if carried.phase != .lifted or carried.kind != options.kind or not is_over {
        return .none;
    }
    let (index, mark) := interface.gap_find(places, if from.list == options.list { .some(from.index) } else { .none });
    if interface.is_drawn(mark) {
        interface.draw(.{ content = .rule, bounds = mark, color = interface.look().style.accent });
    }
    if not interface.is_let_go() {
        return .none;
    }
    interface.carried.is_dropped = true;
    interface.state.cue_set(.activate);
    let to: Position = .{ list = options.list, index };
    return if from == to { .none } else { .some(.{ payload = interface.carried.payload(), from, to }) };
};

/// Where the keys move an item to, `.none` past an end.
const Carrying.shift_move := fn(carried: *Carrying, options: *Sortable, count: u64, shift: *Shift) -> ?Move {
    let from: Position = .{ list = options.list, index = shift.index };
    let payload: Payload = .{ kind = options.kind, value = shift.value };
    if shift.steps.y != 0 {
        let is_back := shift.steps.y < 0;
        let is_at_end := if is_back { shift.index == 0 } else { shift.index + 1 >= count };
        if is_at_end {
            return .none;
        }
        let index := if is_back { shift.index - 1 } else { shift.index + 1 };
        return .some(.{ payload, from, to = .{ list = options.list, index } });
    }
    // The list beside it of the same kind, in the order they were declared.
    let is_back := shift.steps.x < 0;
    let mut previous: ?Position = .none;
    let mut has_passed: b8 = false;
    for beside in carried.lists.view() {
        if beside.kind != options.kind {
            continue;
        }
        let place: Position = .{ list = beside.list, index = math.min(shift.index, beside.count) };
        if has_passed {
            return .some(.{ payload, from, to = place });
        }
        if beside.list == options.list {
            if is_back {
                return .some(.{ payload, from, to = previous? });
            }
            has_passed = true;
        }
        previous = .some(place);
    }
    return .none;
};

/// Which gap of the open list the pointer is at, without the item `own`, and the line that marks it.
const Interface.gap_find := fn(
    interface: *Interface($State, $presenter),
    places: *list.Fixed(Rect, ITEMS_MAX),
    own: ?u64,
) -> (u64, Rect) {
    let top := interface.state.top();
    let is_down := top.main == 1;
    let point := interface.state.pointer.or(.{ 0.0, 0.0 });
    let thickness := math.max(interface.pixels(MARK), 1.0);
    let mut index: u64 = 0;
    let mut before: ?Rect = .none;
    let mut after: ?Rect = .none;
    for place in 0 .. places.count {
        if own == .some(place) {
            continue;
        }
        let item := places[place];
        let is_past := if is_down { point.y > item.center().y } else { point.x > item.center().x };
        if is_past {
            index += 1;
            before = .some(item);
        } else if after is .none {
            after = .some(item);
        }
    }
    // Half a gap before the item it lands ahead of, after the last one, or at the start of an empty list.
    let whole: Rect = .{ x = top.origin.x, y = top.origin.y, width = top.extent.x, height = top.extent.y };
    let beside := after.or(before.or(whole));
    let half := top.gap * 0.5;
    let edge := if after is .some(_) {
        (if is_down { beside.y } else { beside.x }) - half
    } else if before is .some(_) {
        (if is_down { beside.far().y } else { beside.far().x }) + half
    } else if is_down {
        beside.y
    } else {
        beside.x
    };
    let near := edge - thickness * 0.5;
    let mark: Rect = if is_down {
        .{ x = beside.x, y = near, width = beside.width, height = thickness }
    } else {
        .{ x = near, y = beside.y, width = thickness, height = beside.height }
    };
    return (index, mark);
};

// Files from outside.

pub const DROP_FILES_MAX: u64 = 16;
pub const DROP_BYTES_MAX: u64 = 8192;

/// What was dropped on a window, one for each. A handler of the program feeds it, and every event still goes on:
///
/// ```nya
/// #event.On.{ kind = .drop_file }
/// const drop_file := fn(happened: *mut event.Event) {
///     drops.watch(happened);
/// };
/// ```
pub const Drops := struct {
    /// Something is held over the window, in the pointer's own coordinates.
    is_over: b8 = false;
    point: f32x2 = .{ 0.0, 0.0 };
    has_landed: b8 = false;
    /// The end of each path in `bytes`.
    ends: list.Fixed(u64, DROP_FILES_MAX) = .{};
    bytes: list.Fixed(u8, DROP_BYTES_MAX) = .{};
    skipped: u64 = 0;
    /// The zone it is held over.
    lit: u64 = 0;
};

/// Takes the drop events and passes over every other.
pub const Drops.watch := fn(drops: *mut Drops, happened: *app_event.Event) {
    switch happened.kind {
        case .drop_began: {
            drops.forget();
            drops.is_over = true;
        };
        case .drop_moved(point): {
            drops.is_over = true;
            drops.point = point;
        };
        case .drop_file(file): {
            if not drops.has_landed {
                drops.forget();
            }
            drops.point = file.position;
            drops.has_landed = true;
            let has_room := drops.ends.count < DROP_FILES_MAX
                and drops.bytes.count + file.value.count <= DROP_BYTES_MAX;
            if not has_room {
                drops.skipped += 1;
                return;
            }
            let is_kept := drops.bytes.append(file.value.bytes()) is .value(_) and drops.ends.push(
                drops.bytes.count,
            ) is .value(_);
            assert is_kept;
        };
        case .drop_ended: {
            drops.is_over = false;
            drops.lit = 0;
            if drops.skipped > 0 {
                log.warn("dropped files are left out", .{ files = drops.skipped, files_max = DROP_FILES_MAX });
            }
        };
        case .tick_ended: {
            // No zone took it in the tick it arrived in, and one declared later is not what it was let go over.
            drops.forget();
        };
        case _: {};
    }
};

const Drops.forget := fn(drops: *mut Drops) {
    drops.has_landed = false;
    drops.ends.clear();
    drops.bytes.clear();
    drops.skipped = 0;
};

pub const Drops.count := fn(drops: *Drops) -> u64 {
    return drops.ends.count;
};

/// The path of a file, whole until the next drop.
pub const Drops.path := fn(drops: *Drops, index: u64) -> String
requires index < drops.ends.count
{
    let start := if index > 0 { drops.ends[index - 1] } else { 0 };
    return text.from_utf8(drops.bytes.view()[start .. drops.ends[index]]).or("");
};

pub const Dropped := enum u8 {
    nothing;
    /// `Drops.count` and `Drops.path` have the files, and `Drops.skipped` how many were too much.
    files;
    /// The button was pressed: the program opens its file picker.
    browse;
};

/// Where files are let go, with a button for a person who drags nothing.
pub const Interface.drop_zone := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    label: String,
    browse: String,
    drops: *mut Drops,
    site: meta.Location = meta.caller(),
) -> Dropped {
    let key := core.id_named(interface.identity(), id);
    let mut panel: ui.Panel = .{ width = ui.grow(), align = .center };
    if drops.is_over and drops.lit == key {
        panel.fill = .some(interface.look().style.track);
    }
    let mut result: Dropped = .nothing;
    let mut bounds: Rect = .{};
    if interface.panel_begin(id, panel, site) {
        interface.label(label, interface.look().style.text_dim);
        if interface.button(browse) {
            result = .browse;
        }
        interface.panel_end();
        bounds = interface.last_bounds();
    }
    let point := interface.state.unmirrored(drops.point);
    let is_inside := bounds.contains(point) and interface.state.is_reachable(point);
    if drops.is_over and is_inside {
        drops.lit = key;
    } else if drops.lit == key {
        drops.lit = 0;
    }
    if interface.is_input() and drops.has_landed and is_inside {
        drops.has_landed = false;
        return .files;
    }
    return result;
};
