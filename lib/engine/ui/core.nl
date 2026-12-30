//! The part of the interface that knows no presenter: where everything goes, what has the focus, which widget a press
//! belongs to and what stands over what. `Interface` measures text and draws, and asks this for the rest, so layout and
//! input are compiled once however many presenters a program has.
//!
//! Sizes come from the pass before: a container is laid out with what its children took last time. That is why a panel
//! seen for the first time measures itself for one pass before it shows, and why nothing is laid out twice.
scope core;

const convert := scope "std/convert";
const edit := scope "engine/ui/edit";
const event := scope "engine/event";
const hash := scope "std/hash";
const input := scope "engine/input";
const list := scope "std/list";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const present := scope "engine/ui/present";
const text := scope "std/text";
const window := scope "engine/window";
const .{ Easing, Overflow, Preferences, Style, TextRole } := scope "engine/ui/style";
const .{ Color } := scope "std/color";
const .{ Rect } := scope "std/rect";

const Look := present.Look;
const WidgetState := present.WidgetState;

pub const WIDGETS_MAX: u64 = 512;
pub const PANELS_MAX: u64 = 512;
/// Twice the widgets, so a probe of `widget_slots` ends within a step or two.
const WIDGET_SLOTS: u64 = WIDGETS_MAX * 2;
pub const DEPTH_MAX: u64 = 24;
pub const OPACITY_DEPTH_MAX: u64 = DEPTH_MAX;
pub const FLOATS_MAX: u64 = 32;
pub const KEYS_MAX: u64 = 16;
/// In whole pixels, further than any list is long.
pub const LIST_END: s64 = 1 << 62;
/// The most that is copied at once.
const CLIPBOARD_BYTES_MAX: u64 = 16 << 20;

const CLAIMS_MAX: u64 = WIDGETS_MAX + PANELS_MAX * 2;
const FIELDS_MAX: u64 = 64;
const ANIMATIONS_MAX: u64 = 64;
const LIST_OVERSCAN: u64 = 1;
const REPORTS_KEPT: u64 = 16;

const REPEAT_DELAY: f32 = 0.35;
const REPEAT_INTERVAL: f32 = 0.08;
const APPEAR_GAP: f64 = 0.25;
const POP_SECONDS: f64 = 0.15;
const BOUNCE_SECONDS: f64 = 0.18;

// In units.
const SCROLLBAR: f32 = 4.0;
const THUMB_MIN: f32 = 32.0;
pub const TOUCH_SLOP: f32 = 12.0;
const TAP_TARGET: f32 = 44.0;
/// How long a finger rests to ask for what another button of a mouse does.
const LONG_PRESS_SECONDS: f32 = 0.5;

const SCALE_STEP: f32 = 0.25;
const SCALE_MIN: f32 = 0.5;
/// A scale settling on a spring moves in its last bits, which must not grow a remembered size a pixel each time.
const RESCALE_TOLERANCE: f32 = 1e-4;
/// What a scale of a panel's own is rounded to, so a banner popping in bakes a few sizes of its font and not one a
/// frame.
pub const ZOOM_STEPS: f32 = 16.0;

/// How a child is sized along the direction of its container.
pub const Size := struct {
    kind: SizeKind = .auto;
    value: f32 = 0.0;
    minimum: f32 = 0.0;
    /// 0 for no bound.
    maximum: f32 = 0.0;
};

/// Never shorter than `units`.
pub const Size.at_least := fn(size: Size, units: f32) -> Size {
    let mut bounded := size;
    bounded.minimum = units;
    return bounded;
};

/// Never longer than `units`.
pub const Size.at_most := fn(size: Size, units: f32) -> Size {
    let mut bounded := size;
    bounded.maximum = units;
    return bounded;
};

pub const SizeKind := enum u8 {
    /// What the container says of its children, and to fit without a word from it.
    auto;
    fit;
    fixed;
    /// A share of what is left, by weight. Of a top level panel a share of the surface.
    grow;
};

pub const Align := enum u8 {
    start;
    center;
    end;
};

pub const Direction := enum u8 {
    column;
    row;
    /// A row that starts a new line where it runs out of room.
    flow;
    /// Lines of equal cells.
    grid;
};

pub const Anchor := enum u8 {
    top_left;
    top;
    top_right;
    left;
    center;
    right;
    bottom_left;
    bottom;
    bottom_right;
};

pub const Dock := enum u8 {
    none;
    left;
    right;
    top;
    bottom;
};

/// A container. At the top level it is anchored in the surface, inside another it is placed like any child.
pub const Panel := struct {
    anchor: Anchor = .top_left;
    /// Along an edge instead of at an anchor, over the whole length the panels docked before it left.
    dock: Dock = .none;
    /// In from the anchored edges, not used along an axis the anchor centres.
    offset: f32x2 = .{ 0.0, 0.0 };
    /// More of it, as shares of the surface.
    offset_share: f32x2 = .{ 0.0, 0.0 };

    width: Size = .{};
    height: Size = .{};
    direction: Direction = .column;
    /// How a child is sized that does not say so itself.
    children: Size = .{};
    /// Cells on a line of a grid; 0 for as many of at least `column_minimum` as fit.
    columns: u64 = 0;
    column_minimum: f32 = 0.0;
    /// Where a child sits across the direction. In a column the words of a label follow it too.
    align: Align = .start;
    /// Between children and inside the edge, `.none` for the style's.
    gap: ?f32 = .none;
    padding: ?f32 = .none;

    overflow: Overflow = .inherit;
    role: TextRole = .inherit;

    title: String = "";
    /// What chrome takes of the title bar at its left and right.
    title_room: f32x2 = .{ 0.0, 0.0 };
    fill: ?Color = .none;
    /// No ground, outline or padding: only a place for children.
    is_frameless: b8 = false;
    /// What appears in it is read aloud where it stands, without the focus: a toast, or what is wrong with a field.
    is_announced: b8 = false;

    // Of a top level panel alone.

    /// By its title, or its top edge without one, and never out of the safe area.
    is_draggable: b8 = false;
    /// Over every panel with a lower one, whatever was clicked.
    z: s32 = 0;
    /// Nothing under it takes input while it stands.
    is_modal: b8 = false;
    /// It is only there to be read, and a press goes to what lies under it.
    is_passive: b8 = false;
    /// Of everything in it, about its centre: a banner that pops in.
    scale: f32 = 1.0;
};

/// `input` decides what happened and `draw` shows it. Both run the same calls.
pub const Pass := enum u8 {
    input;
    draw;
};

/// What moves the focus or a caret, once a press and again while it is held.
pub const Press := enum u8 {
    up;
    down;
    left;
    right;
    tab;
    caret_left;
    caret_right;
    caret_up;
    caret_down;
    backspace;
    delete;
};

const Press.is_direction := fn(press: Press) -> b8 {
    return press == .up or press == .down or press == .left or press == .right;
};

pub const Presses := b8[meta.values(Press).count];

/// Everything a pass knows of the world. Nothing else is read, so a pass repeats exactly from the same value, a test
/// writes one by hand and a recording is a list of them. `Input.read` fills it from a window.
pub const Input := struct {
    /// Of the surface, in pixels.
    size: f32x2;
    /// Free of notches and rounded corners; the whole surface at no size.
    safe: Rect = .{};
    /// Pixels to a point of the display.
    density: f32 = 1.0;
    /// The density with the system's own content scale on top.
    display_scale: f32 = 1.0;
    now_seconds: f64 = 0.0;
    elapsed_seconds: f32 = 0.0;

    /// `.none` while it is over another window or none.
    pointer: ?f32x2 = .none;
    has_pointer_moved: b8 = false;
    is_pointer_down: b8 = false;
    is_pointer_pressed: b8 = false;
    is_pointer_released: b8 = false;
    /// Every button that went down, the first among them.
    buttons_pressed: b8[meta.values(input.MouseButton).count] = .{};
    is_touch: b8 = false;
    /// Notches, right and up positive.
    wheel: f32x2 = .{ 0.0, 0.0 };

    is_confirm_pressed: b8 = false;
    is_confirm_down: b8 = false;
    is_cancel_pressed: b8 = false;
    pressed: Presses = .{};
    down: Presses = .{};
    /// Every key that went down, for shortcuts, pages and what a field does with a control key.
    keys: list.Fixed(input.Key, KEYS_MAX) = .{};
    modifiers: input.Modifiers = .{};

    /// Letters and presses of backspace in the order they came. One with control, alt or super is a command and stands
    /// in `keys` and `pressed` alone.
    typed: Slice(*input.TextEdit) = .{};
    /// What an input method has open. The part it would change next is counted in bytes.
    composing: event.Composition = .{ text = "", start = 0, count = 0 };

    preferences: Preferences = .{};
    /// Where the clipboard, the cursor and the on-screen keyboard are asked for. Without one they stay inside.
    view: ?*mut window.Window = .none;
    /// Instead of the machine's, for what is shown elsewhere, as a page of HTML is.
    clipboard: ?Clipboard = .none;
};

pub const Clipboard := struct {
    pasted: String = "";
    /// Takes what is copied. Without one nothing can be.
    copied: ?*mut text.Buffer = .none;
};

/// The text in the clipboard, empty without one.
pub const Input.clipboard_text := fn(given: *Input) -> String {
    if let .some(own) := given.clipboard {
        return own.pasted;
    }
    return if given.view is .some(_) { window.clipboard_text(context.temporary).or("") } else { "" };
};

/// False where it was refused, and then a cut is not to take anything away.
pub const Input.clipboard_text_set := fn(given: *Input, words: String) -> b8 {
    if words.count > CLIPBOARD_BYTES_MAX {
        log.warn("too much to copy at once", .{ bytes = words.count, bytes_max = CLIPBOARD_BYTES_MAX });
        return false;
    }
    if let .some(own) := given.clipboard {
        let .some(copied) := own.copied else {
            return false;
        };
        copied.reset();
        if copied.write(words) is .error(_) {
            copied.reset();
            log.warn("the clipboard has no room for a copy", .{ bytes = words.count });
            return false;
        }
        return true;
    }
    if given.view is .none {
        return false;
    }
    if let .error(problem) := window.clipboard_text_set(words) {
        log.warn("the clipboard took nothing", .{ problem });
        return false;
    }
    return true;
};

pub const Input.read := fn(
    view: *mut window.Window,
    preferences: Preferences,
    now_seconds: f64,
    elapsed_seconds: f32,
) -> Input {
    let pixels: f32x2 = .{ convert.round_nearest(f32, view.pixels.x), convert.round_nearest(f32, view.pixels.y) };
    let is_here := if let .some(over) := input.mouse_window() { over == view.handle } else { true };
    let moved := input.mouse_delta();
    let mut given: Input = .{
        size = pixels,
        safe = .{ x = view.safe_area.x, y = view.safe_area.y, width = view.safe_area.z, height = view.safe_area.w },
        density = view.density,
        display_scale = view.scale,
        now_seconds,
        elapsed_seconds,
        pointer = if is_here { .some(input.mouse_position()) } else { .none },
        has_pointer_moved = is_here and (moved.x != 0.0 or moved.y != 0.0),
        is_pointer_down = is_here and input.mouse_down(.left),
        is_pointer_pressed = is_here and input.mouse_pressed(.left),
        is_pointer_released = is_here and input.mouse_released(.left),
        is_touch = if let .some(source) := input.source_last() { source.device == .touch } else { false },
        wheel = if is_here { input.mouse_wheel() } else { .{ 0.0, 0.0 } },
        is_confirm_pressed = input.pressed(.confirm),
        is_confirm_down = input.down(.confirm),
        is_cancel_pressed = input.pressed(.cancel),
        modifiers = input.modifiers(),
        typed = input.text_edits(),
        composing = input.text_composition(),
        preferences,
        view = .some(view),
    };
    for button in meta.values(input.MouseButton) {
        given.buttons_pressed[meta.enum_value(button)] = is_here and input.mouse_pressed(*button);
    }
    for press in meta.values(Press) {
        given.pressed[meta.enum_value(press)] = press_reads(*press, .pressed);
        given.down[meta.enum_value(press)] = press_reads(*press, .down);
    }
    for key in input.keys_pressed() {
        if given.keys.push(*key) is .error {
            break;
        }
    }
    return given;
};

/// The four directions are actions a person may bind, a pad's among them. A caret takes the keys themselves, or the
/// letters a game walks with would move it.
const press_reads := fn(press: Press, edge: enum u8 { pressed; down; }) -> b8 {
    let is_pressed := edge == .pressed;
    return switch press {
        case .up: { if is_pressed { input.pressed(.up) } else { input.down(.up) } };
        case .down: { if is_pressed { input.pressed(.down) } else { input.down(.down) } };
        case .left: { if is_pressed { input.pressed(.left) } else { input.down(.left) } };
        case .right: { if is_pressed { input.pressed(.right) } else { input.down(.right) } };
        case .tab: { key_reads(.tab, is_pressed) };
        case .caret_left: { key_reads(.left, is_pressed) };
        case .caret_right: { key_reads(.right, is_pressed) };
        case .caret_up: { key_reads(.up, is_pressed) };
        case .caret_down: { key_reads(.down, is_pressed) };
        case .backspace: { key_reads(.backspace, is_pressed) };
        case .delete: { key_reads(.delete, is_pressed) };
    };
};

const key_reads := fn(key: input.Key, is_pressed: b8) -> b8 {
    return if is_pressed { input.key_pressed(key) } else { input.key_down(key) };
};

pub const Input.has_key := fn(given: *Input, key: input.Key) -> b8 {
    for pressed in given.keys.view() {
        if *pressed == key {
            return true;
        }
    }
    return false;
};

pub const Input.is_shifted := fn(given: *Input) -> b8 {
    return input.Modifier.left_shift in given.modifiers or input.Modifier.right_shift in given.modifiers;
};

/// The key shortcuts are made with: control, and on Apple's systems command.
pub const Input.is_commanding := fn(given: *Input) -> b8 {
    return input.Modifier.left_control in given.modifiers
        or input.Modifier.right_control in given.modifiers
        or input.Modifier.left_super in given.modifiers
        or input.Modifier.right_super in given.modifiers;
};

pub const Input.is_alternating := fn(given: *Input) -> b8 {
    return input.Modifier.left_alt in given.modifiers or input.Modifier.right_alt in given.modifiers;
};

/// The sounds of `Style.sounds`, the one that says more later: a pass plays the last of those it cued.
pub const Cue := enum u8 {
    none;
    hover;
    press;
    type;
    erase;
    activate;
    open;
    close;
    submit;
    refuse;
};

/// Which rule gave a widget its length along its container.
pub const SizeSource := enum u8 {
    /// Its content, nothing else having been said.
    content;
    /// `interface.size_next` right before it.
    call;
    /// Its own options.
    options;
    /// `Panel.children` of its container.
    container;
    /// The column of the table it is a cell of.
    column;
    /// The list it is a row of.
    row;
    /// The grid it is a cell of.
    cell;
    /// It is no child: anchored, docked or floating.
    surface;
};

/// Why something stands where it does and is as large as it is.
pub const Placement := struct {
    bounds: Rect = .{};
    /// What its content asked for, before any rule.
    natural: f32x2 = .{ 0.0, 0.0 };
    size: Size = .{};
    source: SizeSource = .content;
    /// Across the container it was stretched to the whole of it.
    is_filling: b8 = false;
    /// The container's key and which of its children this is.
    container: u64 = 0;
    ordinal: u64 = 0;
};

/// What is remembered of a container from one pass to the next.
pub const PanelState := struct {
    id: u64 = 0;
    /// The last pass that declared it.
    pass: u64 = 0;
    /// Of its content with the frame, which is what a fitting panel takes.
    size: f32x2 = .{ 0.0, 0.0 };
    content: f32x2 = .{ 0.0, 0.0 };
    content_room: f32x2 = .{ 0.0, 0.0 };
    scroll: f32x2 = .{ 0.0, 0.0 };
    /// Of a list, down, where an `f32` would skip pixels. What is in `scroll` as well was asked for and not yet done.
    scrolled: s64 = 0;
    /// What the children of a set length took together, the weights of the others and how many there were.
    fixed: f32 = 0.0;
    grow: f32 = 0.0;
    count: u64 = 0;
    is_measured: b8 = false;
    scale: f32 = 0.0;
    /// Its table's rows are in a list with a bar, which the header leaves room for.
    has_scrolling_body: b8 = false;
    /// The person scrolled away from the end the list follows.
    has_left_end: b8 = false;

    // Of a top level panel.
    is_top: b8 = false;
    is_modal: b8 = false;
    is_passive: b8 = false;
    /// Of a dialog: it is open, and what had the focus as it opened, which gets it back.
    is_dialog_open: b8 = false;
    opener: u64 = 0;
    is_raisable: b8 = false;
    z: s32 = 0;
    /// When it was last brought forward. The highest of a `z` is in front.
    order: u64 = 0;
    bounds: Rect = .{};
    drag: f32x2 = .{ 0.0, 0.0 };
    /// What a window was told of `drag`, so an offset the program writes is told from one it only kept.
    drag_reported: f32x2 = .{ 0.0, 0.0 };
    seen_seconds: f64 = -1.0e9;
    shown_seconds: f64 = 0.0;
    is_folded: b8 = false;
    height: f32 = 0.0;
    /// The height before a fold, until the next placement has kept the title bar still.
    folded_from: ?f32 = .none;
};

pub const ListPosition := struct {
    count: u64;
    /// From one row's top to the next, 0 where the rows have heights of their own.
    stride: s64;
    first: u64 = 0;
    end: u64 = 0;
    /// Added to a row's place in the view for the panel that remembers it.
    slot: u64 = 0;
    /// Where each row begins, in units, one more than there are rows; empty for rows of one height.
    tops: Slice(*u64);
    scale: f32;
    is_following: b8;
    /// How far this pass shows it scrolled and how far it can be.
    scrolled: s64 = 0;
    reach: s64 = 0;
    /// What the ids inside are hashed into until a row brings a key.
    scope_key: u64;
};

/// The panel of a row that is declared out of view, past those of any rows in it.
const SLOT_APART: u64 = 1 << 32;

/// A row that holds a widget, so that it is found again when it is scrolled away.
const ListRow := struct {
    /// The key of the list, 0 for none.
    list: u64 = 0;
    row: u64 = 0;
    /// What the ids in that row are hashed into, 0 where it has no key.
    row_key: u64 = 0;
};

/// A field that is to get the keyboard once the one that has it has ended.
pub const Waiting := struct {
    id: u64;
    /// The caret goes to the pointer.
    is_clicked: b8 = false;
    /// All of it is selected.
    is_whole: b8 = false;
};

/// Where a row begins, in whole pixels from the top of the list, and for the number of rows where the last one ends.
const ListPosition.top := fn(rows: *ListPosition, row: u64) -> s64 {
    if rows.tops.count == 0 {
        return convert.exact(s64, row) * rows.stride;
    }
    let units := convert.round_nearest(f64, rows.tops[row]);
    return convert.saturate(s64, math.round(units * f64.(rows.scale)));
};

/// The last row that begins at or above `offset`.
const ListPosition.row_at := fn(rows: *ListPosition, offset: s64) -> u64 {
    if rows.count == 0 {
        return 0;
    }
    if rows.stride > 0 {
        return math.min(convert.saturate(u64, offset) / convert.exact(u64, rows.stride), rows.count - 1);
    }
    let mut low: u64 = 0;
    let mut high := rows.count - 1;
    while low < high limit iterations 64 {
        let middle := low + (high - low + 1) / 2;
        if rows.top(middle) <= offset {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    return low;
};

/// How far it can be scrolled where `view` pixels of it show. To whole rows, so its end too shows a row from its top.
const ListPosition.reach_in := fn(rows: *ListPosition, view: s64) -> s64 {
    let length := rows.top(rows.count);
    if length <= view or view <= 0 {
        return 0;
    }
    return if rows.stride > 0 { math.div_ceil(length - view, rows.stride) * rows.stride } else { length - view };
};

/// A list rests on the top of a row, rounded the way it moved.
const ListPosition.resting := fn(rows: *ListPosition, asked: s64) -> s64 {
    let offset := math.clamp(asked, 0 ..= rows.reach);
    if rows.stride == 0 {
        return offset;
    }
    let row := if offset > rows.scrolled {
        math.div_ceil(offset, rows.stride)
    } else if offset < rows.scrolled {
        offset / rows.stride
    } else {
        (offset + rows.stride / 2) / rows.stride
    };
    return math.min(row * rows.stride, rows.reach);
};

pub const Columns := struct {
    widths: Slice(*f32) = .{};
    aligns: Slice(*Align) = .{};
    is_striped: b8 = false;
};

/// A container that is open.
pub const Container := struct {
    /// Of the first child, scrolled.
    origin: f32x2;
    extent: f32x2;
    /// What a child may take, which is more than `extent` in a panel that fits its content.
    room: f32x2;
    /// The axis children follow each other along.
    main: u64;
    gap: f32 = 0.0;
    options: Panel = .{};
    overflow: Overflow;
    role: TextRole;

    used: f32 = 0.0;
    across: f32 = 0.0;
    across_shown: f32 = 0.0;
    count: u64 = 0;
    fixed: f32 = 0.0;
    grow: f32 = 0.0;
    grow_space: f32 = 0.0;
    grow_total: f32 = 0.0;
    grow_placed: f32 = 0.0;
    /// Of a flow or a grid: where this line starts across, its first child and the longest line so far.
    line_start: f32 = 0.0;
    line_first: u64 = 0;
    line_widest: f32 = 0.0;
    cell_natural: f32 = 0.0;

    key: u64;
    /// What the ids inside are hashed into.
    scope_key: u64;
    /// The line the keys walk as one, by its first widget.
    group: ?u64 = .none;
    grid: u64 = 0;
    panel: ?u64 = .none;
    root_panel: ?u64 = .none;
    widget_first: u64 = 0;
    layer: s32;

    bounds: Rect;
    before: f32x2 = .{ 0.0, 0.0 };
    after: f32x2 = .{ 0.0, 0.0 };
    header: f32 = 0.0;
    title_width: f32 = 0.0;
    scroll: f32x2 = .{ 0.0, 0.0 };
    clip: Rect;
    view: Rect;

    is_floating: b8 = false;
    /// Something lies over it at the pointer.
    is_covered: b8 = false;
    /// A modal panel stands over it.
    is_inert: b8 = false;
    /// It keeps the pointer from the scene behind as a whole.
    is_solid: b8 = false;
    is_hidden: b8 = false;
    is_scrolling: b8[2] = .{ false, false };
    /// Around a panel that has a scale of its own.
    scale_outer: ?f32 = .none;

    columns: ?Columns = .none;
    list: ?ListPosition = .none;
    /// The list around whose row has no key, 0 for none.
    list_unkeyed: u64 = 0;
};

/// One widget of this pass that takes the focus.
const Widget := struct {
    id: u64;
    group: u64;
    grid: u64;
    root_panel: ?u64;
    bounds: Rect;
    /// It keeps left and right for its own value.
    is_sideways: b8;
};

const Animation := struct {
    id: u64 = 0;
    focus: f32 = 0.0;
    press: f32 = 0.0;
    seconds: f64 = 0.0;
};

/// What the platform is to do for the field that is typed into.
pub const Typing := struct {
    id: u64;
    area: Rect;
    kind: input.TextKind;
};

const Hung := struct {
    key: u64;
    bounds: Rect;
};

/// What hung open and which window was in front when the session was taken: in the first pass nothing counts as new, or
/// a dialog would take the focus again with every request of a page.
pub const Returning := struct {
    /// What gets the focus back from the dialog or the popover that is open.
    opener: u64 = 0;
    /// The panels placed so far, all behind the one the session names.
    placed: u64 = 0;
};

pub const State := struct {
    // Between passes.
    panel_ids: u64[PANELS_MAX] = .{};
    panels: PanelState[PANELS_MAX] = .{};
    panel_next: u64 = 0;
    /// How many slots from the first are taken, as they are taken in order: the scans of the panels stop there.
    panels_used: u64 = 0;
    raises: u64 = 0;
    pass_serial: u64 = 0;

    focus: u64 = 0;
    focus_index: u64 = 0;
    focus_changed_seconds: f64 = 0.0;
    /// The panel whose first widget is to have it.
    focus_first: u64 = 0;
    /// Keys moved it last, not the pointer.
    is_focus_keyed: b8 = false;
    /// It came to its widget because another vanished and nobody moved it since, so no key may change what is there.
    is_focus_inherited: b8 = false;
    /// The field tab landed on, which starts typing.
    focus_tabbed: u64 = 0;
    /// The row of the focused widget, so the focus outlives being scrolled away.
    focus_row: ListRow = .{};
    is_reveal_due: b8 = false;

    /// The widget the pointer is pressed on.
    active: u64 = 0;
    active_pass: u64 = 0;
    /// The widget that takes a press where the pointer is, 0 for none.
    pointed: u64 = 0;
    drag_panel: u64 = 0;
    drag_grip: f32x2 = .{ 0.0, 0.0 };
    drag_scroll: u64 = 0;
    drag_scroll_grip: f32 = 0.0;
    resize_panel: u64 = 0;
    resize_grip: f32x2 = .{ 0.0, 0.0 };
    touch_origin: f32x2 = .{ 0.0, 0.0 };
    touch_last: f32x2 = .{ 0.0, 0.0 };
    touch_scroller: u64 = 0;
    /// How long the finger has rested where it came down, infinite once it moved on.
    touch_seconds: f32 = f32.infinity;
    /// It has rested long enough in this very pass.
    is_long_pressed: b8 = false;
    /// Something else than a widget is carried, so a finger does not scroll.
    is_carrying: b8 = false;

    /// The one list that hangs open, by the widget that opened it.
    open: u64 = 0;
    /// The widget that gets the focus back from it, 0 for none.
    open_from: u64 = 0;
    /// This pass declared it, so it is not left open by a widget that is gone.
    is_open_seen: b8 = false;
    editor: edit.Editor = .{};
    typing: ?Typing = .none;
    /// The row of the field that is typed into, which stays declared wherever its list is scrolled.
    typing_row: ListRow = .{};
    typing_waiting: ?Waiting = .none;
    /// The field that has the keyboard gives it back in its next turn and reads no key before: it was disabled, lies
    /// under a dialog, or the program ended the typing.
    is_typing_ended: b8 = false;
    is_keyboard_dismissed: b8 = false;
    /// What hangs open around the field that is typed into. A tap on its blank is one beside the field.
    typing_float: u64 = 0;
    /// Where the last pass had fields, so a finger beside all of them puts the keyboard away.
    fields: list.Fixed(Rect, FIELDS_MAX) = .{};

    presses_repeating: ?Press = .none;
    repeat_seconds: f32 = 0.0;
    animations: Animation[ANIMATIONS_MAX] = .{};
    bounce: u64 = 0;
    bounce_seconds: f64 = -1.0e9;
    /// Where the pointer belongs to the interface and not to the scene behind it, of the last whole input pass.
    world_claims: list.Fixed(Rect, CLAIMS_MAX) = .{};
    /// What hung open in the last whole input pass.
    floats: list.Fixed(Hung, FLOATS_MAX) = .{};
    dock_space: Rect = .{};
    /// Until the end of the first pass for somebody whose session was given back.
    returning: ?Returning = .none;
    cue_hover_seconds: f64 = -1.0e9;
    reports: u64[REPORTS_KEPT] = .{};
    report_next: u64 = 0;

    // Of the pass that is open.
    pass: ?Pass = .none;
    given: Input = .{ size = .{ 0.0, 0.0 } };
    scale: f32 = 1.0;
    looks: Look[present.LOOKS_MAX] = .{};
    look_depth: u64 = 0;
    containers: list.Fixed(Container, DEPTH_MAX) = .{};
    widgets: list.Fixed(Widget, WIDGETS_MAX) = .{};
    /// Where each widget of `widgets` is found by its id: its place plus 1, 0 for a slot nobody took. Cleared by `begin`.
    widget_slots: u16[WIDGET_SLOTS] = .{};
    pointer: ?f32x2 = .none;
    /// What is left of the input: a container that scrolls by it takes it.
    wheel: f32x2 = .{ 0.0, 0.0 };
    /// Pages down, infinite for the end.
    page: f32 = 0.0;
    is_confirming: b8 = false;
    is_cancelling: b8 = false;
    /// The escape of this pass ended the typing in a field.
    is_cancelling_typing: b8 = false;
    /// A tap wants the on-screen keyboard gone. The field that has it ends the typing in its turn, and keeps what is
    /// typed and composed.
    is_typing_dismissed: b8 = false;
    presses: Presses = .{};
    safe: Rect = .{};
    undocked: Rect = .{};
    claims: list.Fixed(Rect, FLOATS_MAX) = .{};
    floats_next: list.Fixed(Hung, FLOATS_MAX) = .{};
    world_claims_next: list.Fixed(Rect, CLAIMS_MAX) = .{};
    fields_next: list.Fixed(Rect, FIELDS_MAX) = .{};
    focus_found: ?u64 = .none;
    /// The focused widget where its row is scrolled away, else 0.
    focus_culled: u64 = 0;
    is_focus_first_seen: b8 = false;
    focus_scroller: u64 = 0;
    trap: Range(u64) = 0 .. 0;
    size_next: ?Size = .none;
    is_row_next: b8 = false;
    disabled_depth: u64 = 0;
    opacities: list.Fixed(f32, OPACITY_DEPTH_MAX) = .{};
    stagger_widget: u64 = 0;
    stagger_opacity: f32 = 1.0;
    panel_raised: u64 = 0;
    is_drag_started: b8 = false;
    is_editing_seen: b8 = false;
    is_waiting_seen: b8 = false;
    was_typing: b8 = false;
    open_before: u64 = 0;
    is_submitted: b8 = false;
    is_escaped: b8 = false;
    cue: Cue = .none;
    layer_top: s32 = 0;
    last: Rect = .{};
    placement: Placement = .{};
    widget_last: u64 = 0;
};

pub const State.look := fn(state: *State) -> *Look {
    return &state.looks[state.look_depth];
};

pub const State.top := fn(state: *State) -> *Container {
    assert state.containers.count > 0;
    return &state.containers[state.containers.count - 1];
};

pub const State.top := fn(state: *mut State) -> *mut Container {
    assert state.containers.count > 0;
    return &mut state.containers[state.containers.count - 1];
};

pub const State.pixels := fn(state: *State, units: f32) -> f32 {
    return math.round(units * state.scale);
};

pub const State.is_input := fn(state: *State) -> b8 {
    return state.pass is .some(.input);
};

pub const State.role := fn(state: *State) -> TextRole {
    return state.top().role;
};

pub const State.item_height := fn(state: *State) -> f32 {
    let look := state.look();
    let height := if look.item_height > 0.0 {
        look.item_height
    } else {
        look.line_height(state.role()) + math.round(look.padding * 1.5)
    };
    // A finger needs a larger target than a pointer.
    return if state.given.is_touch { math.max(height, state.pixels(TAP_TARGET)) } else { height };
};

// Ids.

const id_make := fn(first: u64, second: u64) -> u64 {
    let mixed := hash.of_seeded(second, first);
    // 0 is no widget.
    return if mixed != 0 { mixed } else { 1 };
};

const site_hash := fn(site: meta.Location) -> u64 {
    return hash.fnv1a(site.file.bytes()) ^ (u64.(site.line) << 16) ^ u64.(site.column);
};

/// Of "Music 47%##music" the part from the last separator on names it, so it outlives words that change as it is used.
const label_hash := fn(label: String) -> u64 {
    let start := text.find_last(label, present.ID_SEPARATOR).or(0);
    return hash.fnv1a(label[start..].bytes());
};

pub const id_named := fn(scope_key: u64, name: String) -> u64 {
    return id_make(scope_key, label_hash(name));
};

pub const id_ordinal := fn(key: u64, ordinal: u64) -> u64 {
    return id_make(key, ordinal + 1);
};

/// The key the names of top level panels are hashed into.
pub const ROOT_KEY: u64 = 1;

pub const State.id := fn(state: *State, label: String, site: meta.Location) -> u64 {
    return id_make(state.scope_current(), label_hash(label) ^ site_hash(site));
};

/// The open list if its next row was given no key, so that only its number tells it from the others.
const Container.list_unkeyed_here := fn(container: *Container) -> ?*ListPosition {
    return if let .some(rows) := &container.list and container.scope_key == rows.scope_key {
        .some(rows)
    } else {
        .none
    };
};

/// A widget that is a list's row by itself is scoped by the row, and it was placed already.
pub const State.scope_current := fn(state: *State) -> u64 {
    let top := state.top();
    return if let .some(rows) := top.list_unkeyed_here() {
        id_ordinal(top.key, rows.first + math.max(top.count, 1) - 1)
    } else {
        top.scope_key
    };
};

// The pass.

/// The scale a pass is drawn at. A window's size is left out unless the style asks for it: each scale rasterizes its
/// own letters, and one that followed a window being dragged would make a set a step.
pub const scale_of := fn(style: *Style, given: *Input) -> f32 {
    let personal := math.max(given.preferences.scale, 0.01);
    if style.scale_mode == .window_height {
        let share := given.size.y / style.reference_height;
        return math.max(math.round(share / SCALE_STEP) * SCALE_STEP, SCALE_MIN) * personal;
    }
    let display := if style.follows_display_scale { given.display_scale } else { given.density };
    return math.max(style.scale * math.max(display, 1.0) * personal, SCALE_MIN);
};

/// Opens a pass. The look of depth 0 is already built for `scale_of`.
pub const State.begin := fn(state: *mut State, pass: Pass, given: *Input)
requires (state.pass is .none)
{
    state.pass = .some(pass);
    state.given = *given;
    state.pass_serial += 1;
    state.containers.clear();
    state.widgets.clear();
    state.widget_slots = .{};
    state.claims.clear();
    state.world_claims_next.clear();
    state.floats_next.clear();
    state.fields_next.clear();
    state.opacities.clear();
    state.focus_found = .none;
    state.focus_culled = 0;
    state.is_focus_first_seen = false;
    state.trap = 0 .. 0;
    state.size_next = .none;
    state.is_row_next = false;
    state.disabled_depth = 0;
    state.stagger_widget = 0;
    state.panel_raised = 0;
    state.is_drag_started = false;
    state.is_editing_seen = false;
    state.is_waiting_seen = false;
    state.was_typing = state.editor.owner != 0;
    state.open_before = state.open;
    state.is_open_seen = false;
    state.is_submitted = false;
    state.is_escaped = false;
    if pass == .input {
        state.cue = .none;
        state.pointed = 0;
    }
    state.layer_top = 0;
    state.widget_last = 0;

    let screen: Rect = .{ width = given.size.x, height = given.size.y };
    let mut safe := if given.safe.width > 0.0 and given.safe.height > 0.0 { given.safe } else { screen };
    state.pointer = given.pointer;
    if given.preferences.is_mirrored {
        // Everything is laid out from the left and drawn mirrored, so the notch and the pointer are mirrored back, and
        // so are the arrows. The caret's are not: letters keep their order.
        safe.x = screen.width - safe.far().x;
        state.given.pressed[meta.enum_value(Press.left)] = given.pressed[meta.enum_value(Press.right)];
        state.given.pressed[meta.enum_value(Press.right)] = given.pressed[meta.enum_value(Press.left)];
        state.given.down[meta.enum_value(Press.left)] = given.down[meta.enum_value(Press.right)];
        state.given.down[meta.enum_value(Press.right)] = given.down[meta.enum_value(Press.left)];
        if let .some(point) := given.pointer {
            state.pointer = .some(.{ screen.width - point.x, point.y });
        }
    }
    state.safe = present.inset(safe, state.look().margin);
    state.undocked = state.safe;
    state.input_read();

    // Outside every panel there is no height to stand on, so any modal panel is over it.
    let is_inert := state.is_under_modal(.none);
    push(
        &mut state.containers,
        .{
            origin = .{ 0.0, 0.0 },
            extent = given.size,
            room = given.size,
            main = 1,
            gap = state.look().spacing,
            overflow = state.look().style.overflow,
            role = .body,
            key = ROOT_KEY,
            scope_key = ROOT_KEY,
            layer = 0,
            bounds = screen,
            clip = screen,
            view = screen,
            is_covered = is_inert,
            is_inert,
            // Without a font there is nothing to show yet.
            is_hidden = state.look().line_height(.body) <= 0.0,
        },
    );
};

/// Into an inline list whose bound the caller keeps.
pub const push := fn(items: *mut list.Fixed($T, $capacity), item: T) {
    let is_kept := items.push(item) is .value(_);
    assert is_kept;
};

const State.input_read := fn(state: *mut State) {
    let given := &state.given;
    let is_input := state.is_input();
    state.wheel = if is_input { given.wheel } else { .{ 0.0, 0.0 } };
    state.is_confirming = is_input and given.is_confirm_pressed;
    state.is_cancelling = is_input and given.is_cancel_pressed;
    state.is_cancelling_typing = false;
    state.is_typing_dismissed = false;
    state.is_long_pressed = false;
    state.page = 0.0;
    state.presses = .{};
    if not is_input {
        given.is_pointer_pressed = false;
        given.is_pointer_released = false;
        given.has_pointer_moved = false;
        return;
    }

    if given.has_pointer_moved or given.is_pointer_pressed {
        state.is_focus_keyed = false;
    }
    if given.is_pointer_pressed {
        state.touch_origin = state.pointer.or(.{ 0.0, 0.0 });
        state.touch_scroller = 0;
    }
    if not given.is_pointer_down {
        state.touch_scroller = 0;
    }
    state.long_press_read();

    // A finger beside every field wants the keyboard gone, which covers half of the screen, and nothing else. A mouse
    // click acts as well, as on any desktop.
    if given.is_pointer_pressed and given.is_touch and state.editor.owner != 0 and not state.is_on_field()
        and not state.is_claimed(state.touch_origin, state.typing_float) {
            state.is_typing_dismissed = true;
            state.is_keyboard_dismissed = true;
        }
    if state.is_keyboard_dismissed {
        state.is_keyboard_dismissed = given.is_pointer_down and not given.is_pointer_released;
        given.is_pointer_pressed = false;
        given.is_pointer_released = false;
        given.is_pointer_down = false;
    }

    // One that waits for the keyboard gets it in this pass, and so do the keys.
    let is_typing := state.editor.owner != 0 or state.typing_waiting is .some(_);
    state.is_typing_ended = state.is_typing_ended or state.typing_waiting is .some(_);

    // A field keeps home and end for its caret.
    if not is_typing {
        state.page = if given.has_key(.page_up) {
            -1.0
        } else if given.has_key(.page_down) {
            1.0
        } else if given.has_key(.home) {
            -f32.infinity
        } else if given.has_key(.end) {
            f32.infinity
        } else {
            0.0
        };
    }

    // Escape goes back one step: out of the field, then out of the open list, and only then out of what they are in.
    if state.is_cancelling and state.editor.owner != 0 {
        state.is_cancelling_typing = true;
        state.is_cancelling = false;
    } else if state.is_cancelling and state.open != 0 {
        state.open_close(true);
        state.is_cancelling = false;
    }

    state.presses_read();
    if is_typing {
        if given.composing.text.count > 0 {
            // They choose among what the input method offers, and the field is not to act on them as well.
            given.keys.clear();
            state.presses = .{};
            state.is_confirming = false;
            state.is_cancelling_typing = false;
        }
        for step in given.typed {
            if *step is .erased(_) {
                // It stands among the letters already, where it was pressed. A repeat of it does not.
                state.presses[meta.enum_value(Press.backspace)] = false;
            }
        }
        // The directions are letters a field types. Tab is none and goes on to the next widget.
        for press in &.{ Press.up, Press.down, Press.left, Press.right } {
            state.presses[meta.enum_value(press)] = false;
        }
    }
};

const State.long_press_read := fn(state: *mut State) {
    let given := &state.given;
    let travel := math.abs(state.pointer.or(state.touch_origin) - state.touch_origin);
    let slop := state.pixels(TOUCH_SLOP);
    let is_resting := given.is_touch and given.is_pointer_down and state.touch_scroller == 0 and not state.is_carrying;
    if given.is_pointer_pressed {
        state.touch_seconds = 0.0;
    } else if not is_resting or travel.x > slop or travel.y > slop {
        state.touch_seconds = f32.infinity;
    }
    let before := state.touch_seconds;
    state.touch_seconds += given.elapsed_seconds;
    state.is_long_pressed = is_resting and before < LONG_PRESS_SECONDS and state.touch_seconds >= LONG_PRESS_SECONDS;
};

const State.is_on_field := fn(state: *State) -> b8 {
    let .some(point) := state.pointer else {
        return false;
    };
    for bounds in state.fields.view() {
        if bounds.contains(point) {
            return true;
        }
    }
    return false;
};

/// The presses of this tick and, for the one held longest, its repeats.
const State.presses_read := fn(state: *mut State) {
    let given := &state.given;
    let is_typing := state.editor.owner != 0;
    let mut fresh: ?Press = .none;
    // With control or alt an arrow is another command, such as moving what has the focus, and the focus stays.
    let is_free := not given.is_commanding() and not given.is_alternating();
    for press in meta.values(Press) {
        if given.pressed[meta.enum_value(press)] and (is_free or not press.is_direction()) {
            state.presses[meta.enum_value(press)] = true;
            // An arrow is a direction and a caret key at once. A menu repeats the direction, a field the caret.
            if fresh is .none or is_typing {
                fresh = .some(*press);
            }
        }
    }
    if fresh is .some(_) {
        state.presses_repeating = fresh;
        state.repeat_seconds = -REPEAT_DELAY;
    }
    let .some(held) := state.presses_repeating else {
        return;
    };
    if state.presses[meta.enum_value(held)] {
        return;
    }
    if not given.down[meta.enum_value(held)] or (held.is_direction() and not is_free) {
        state.presses_repeating = .none;
        return;
    }
    state.repeat_seconds += given.elapsed_seconds;
    if state.repeat_seconds >= REPEAT_INTERVAL {
        state.repeat_seconds -= REPEAT_INTERVAL;
        state.presses[meta.enum_value(held)] = true;
    }
};

pub const State.has_press := fn(state: *State, press: Press) -> b8 {
    return state.presses[meta.enum_value(press)];
};

/// Closes the pass: the keys move the focus here, so a confirm and a direction in one tick act on the old one.
pub const State.end := fn(state: *mut State)
requires state.containers.count == 1 and state.look_depth == 0 and state.disabled_depth == 0
{
    let is_input := state.is_input();
    state.dock_space = state.undocked;
    if state.is_focus_first_seen {
        state.focus_first = 0;
    }
    state.focus_step_all();

    if is_input {
        let given := &state.given;
        let mut is_declared: b8 = false;
        for widget in state.widgets.view() {
            is_declared = is_declared or widget.id == state.active;
        }
        if is_declared {
            state.active_pass = state.pass_serial;
        } else if state.active != 0 and given.is_pointer_down and state.active_pass + 2 == state.pass_serial {
            log.warn("a held widget is gone: words of its label that change belong before a ##name", .{});
        }

        // A lifted finger leaves nothing lit, which a mouse at rest over a widget does.
        if given.is_touch and given.is_pointer_released and state.editor.owner == 0 and state.open == 0 {
            state.focus_set(0);
        }
        if not given.is_pointer_down {
            state.active = 0;
            state.drag_scroll = 0;
            state.drag_panel = 0;
            state.resize_panel = 0;
        }

        state.fields = state.fields_next;
        state.world_claims = state.world_claims_next;
        state.floats = state.floats_next;

        // The field left the interface while it was typed into, as when its menu closes.
        if state.editor.owner != 0 and (not state.is_editing_seen or state.is_typing_dismissed) {
            state.typing_stop();
        }
        if state.editor.owner == 0 {
            state.is_typing_ended = false;
            state.typing_row = .{};
        }
        if not state.is_waiting_seen {
            state.typing_waiting = .none;
        }
        // The widget it hung from is gone, as when the page around it changed.
        if state.open == state.open_before and not state.is_open_seen {
            state.open = 0;
        }
        if state.open != state.open_before {
            state.cue_set(if state.open != 0 { .open } else { .close });
        }
    }
    state.containers.clear();
    state.returning = .none;
    state.pass = .none;
};

/// Hands the focus on where its widget is gone, and moves it by the keys.
const State.focus_step_all := fn(state: *mut State) {
    let count := state.widgets.count;
    // A row that is scrolled away is still there. A key scrolled its list back to it instead.
    if count == 0 or (state.focus_culled != 0 and state.focus_culled == state.focus) {
        return;
    }
    let is_backward := state.given.is_shifted();
    let is_keyed := state.has_press(.up)
        or state.has_press(.down)
        or state.has_press(.left)
        or state.has_press(.right)
        or state.has_press(.tab);

    let mut index := state.focus_found;
    // One that vanished, as every label does when the language changes, leaves the focus to whatever has its place.
    if index is .none and state.focus != 0 {
        index = .some(math.min(state.focus_index, count - 1));
    }
    let before := index;
    let is_inherited := state.focus_found is .none and index is .some(_);
    if let .some(found) := index {
        index = .some(state.focus_step(found, is_backward));
    } else if is_keyed {
        // Nothing has the focus until a key asks for it.
        let is_last := state.has_press(.up) or (state.has_press(.tab) and is_backward);
        index = .some(if is_last { count - 1 } else { 0 });
    }

    if state.is_input() {
        state.focus_tabbed = 0;
    }
    let .some(reached) := index else {
        return;
    };
    state.focus_set(state.widgets[reached].id);
    state.focus_index = reached;
    if index == before {
        state.is_focus_inherited = state.is_focus_inherited or is_inherited;
        return;
    }
    state.is_reveal_due = true;
    state.is_focus_keyed = is_keyed;
    state.cue_set(.hover);
    if state.has_press(.tab) {
        state.focus_tabbed = state.widgets[reached].id;
    }
    // The panel it moved into comes forward, so the keys and the pointer agree on which is in front.
    if let .some(panel) := state.widgets[reached].root_panel {
        state.panel_raise(panel);
    }
};

/// Where a direction or tab goes from `index`, `index` itself where nothing was pressed or nothing lies that way.
const State.focus_step := fn(state: *State, index: u64, is_backward: b8) -> u64 {
    // In an open list the keys go round inside it. One longer than its view does that itself, `choice_list`.
    let is_trapped := index >= state.trap.start and index < state.trap.end;
    let low := if is_trapped { state.trap.start } else { 0 };
    let high := if is_trapped { state.trap.end } else { state.widgets.count };
    let own := &state.widgets[index];

    if own.grid != 0 {
        for direction in &.{ Press.up, Press.down, Press.left, Press.right } {
            let is_sideways := *direction == .left or *direction == .right;
            if not state.has_press(*direction) or (is_sideways and own.is_sideways) {
                continue;
            }
            if let .some(cell) := state.grid_step(index, low, high, *direction) {
                return cell;
            }
            if is_sideways {
                continue;
            }
            // Past its first or last line the keys leave the grid whole.
            let mut edge := index;
            if *direction == .up {
                while edge > low and state.widgets[edge].grid == own.grid limit iterations WIDGETS_MAX {
                    edge -= 1;
                }
            } else {
                while edge + 1 < high and state.widgets[edge].grid == own.grid limit iterations WIDGETS_MAX {
                    edge += 1;
                }
            }
            if state.widgets[edge].grid != own.grid {
                return if *direction == .up { state.widgets[edge].group } else { edge };
            }
        }
    }

    // A group is one line: a widget alone, or everything of a row. Up and down keep the place in it.
    let first := own.group;
    let position := index - first;
    if state.has_press(.up) {
        let last := if first > low { first - 1 } else { high - 1 };
        let target := math.min(state.widgets[last].group + position, last);
        let above := state.widgets[target].grid;
        // Up into a grid lands on its last line, not on its first.
        return if above != 0 and above != own.grid { state.grid_last_line(above, target, low, high) } else { target };
    }
    if state.has_press(.down) {
        let mut next := first;
        while next < high and state.widgets[next].group == first limit iterations WIDGETS_MAX {
            next += 1;
        }
        if next == high {
            next = low;
        }
        let mut last := next;
        while last + 1 < high and state.widgets[last + 1].group == next limit iterations WIDGETS_MAX {
            last += 1;
        }
        return math.min(next + position, last);
    }
    if state.has_press(.left) and not own.is_sideways and index > first {
        return index - 1;
    }
    if state.has_press(.right) and not own.is_sideways {
        if index + 1 < state.widgets.count and state.widgets[index + 1].group == first {
            return index + 1;
        }
    }
    if state.has_press(.tab) {
        let span := high - low;
        return low + (index - low + (if is_backward { span - 1 } else { 1 })) % span;
    }
    return index;
};

/// The widget of the same grid nearest that way: the nearest line first, and in it the nearest column. By where they
/// are, so a grid of panels is walked as one of buttons is.
const State.grid_step := fn(state: *State, index: u64, low: u64, high: u64, direction: Press) -> ?u64 {
    let own := &state.widgets[index];
    let middle := own.bounds.center();
    let is_vertical := direction == .up or direction == .down;
    let is_forward := direction == .down or direction == .right;
    let axis: u64 = if is_vertical { 1 } else { 0 };
    let lead := if is_vertical { own.bounds.y } else { own.bounds.x };
    let trail := if is_vertical { own.bounds.far().y } else { own.bounds.far().x };

    let mut best: ?u64 = .none;
    let mut best_along := f32.infinity;
    let mut best_across := f32.infinity;
    for other_index in low .. high {
        let other := &state.widgets[other_index];
        let at := other.bounds.center();
        if other_index == index or other.grid != own.grid {
            continue;
        }
        let is_ahead := if is_forward { at[axis] >= trail } else { at[axis] <= lead };
        if not is_ahead {
            continue;
        }
        let is_beside := (at.y >= own.bounds.y and at.y <= own.bounds.far().y)
            or (middle.y >= other.bounds.y and middle.y <= other.bounds.far().y);
        if not is_vertical and not is_beside {
            continue;
        }
        let along := math.abs(at[axis] - middle[axis]);
        let across := math.abs(at[1 - axis] - middle[1 - axis]);
        // Half a pixel is the same line.
        if along < best_along - 0.5 or (along <= best_along + 0.5 and across < best_across) {
            best = .some(other_index);
            best_along = along;
            best_across = across;
        }
    }
    return best;
};

const State.grid_last_line := fn(state: *State, grid: u64, fallback: u64, low: u64, high: u64) -> u64 {
    let mut best := fallback;
    for index in low .. high {
        let widget := &state.widgets[index];
        if widget.grid != grid {
            continue;
        }
        let held := &state.widgets[best];
        let is_lower := widget.bounds.y > held.bounds.y + 0.5 or held.grid != grid;
        let is_before := math.abs(widget.bounds.y - held.bounds.y) <= 0.5 and widget.bounds.x < held.bounds.x;
        if is_lower or is_before {
            best = index;
        }
    }
    return best;
};

// Focus and presses.

pub const State.focus_set := fn(state: *mut State, id: u64) {
    if state.focus != id {
        state.focus = id;
        state.is_focus_inherited = false;
        state.focus_row = .{};
        state.focus_changed_seconds = state.given.now_seconds;
    }
};

/// The focus to the widget at `index` of this pass.
pub const State.focus_to := fn(state: *mut State, index: u64) {
    state.focus_set(state.widgets[index].id);
    state.is_focus_inherited = false;
    state.focus_index = index;
    state.focus_found = .some(index);
};

/// The focus to the widget `id`, whether it was declared before in this pass or comes after.
pub const State.focus_give := fn(state: *mut State, id: u64) {
    state.focus_set(id);
    state.is_focus_inherited = false;
    state.focus_found = .none;
    for index in 0 .. state.widgets.count {
        if state.widgets[index].id == id {
            state.focus_index = index;
            state.focus_found = .some(index);
            return;
        }
    }
};

/// Hangs the list `key` open. The widget `from` gets the focus back from it.
pub const State.open_set := fn(state: *mut State, key: u64, from: u64) {
    state.open = key;
    state.open_from = from;
};

pub const State.open_close := fn(state: *mut State, is_refocusing: b8) {
    if is_refocusing and state.open_from != 0 {
        state.focus_give(state.open_from);
    }
    state.open = 0;
    state.open_from = 0;
};

/// Whether tab has just arrived at the field `id`, which starts the typing in it.
pub const State.tabbed_take := fn(state: *mut State, id: u64) -> b8 {
    if not state.is_input() or state.disabled_depth > 0 or state.focus_tabbed != id {
        return false;
    }
    state.focus_tabbed = 0;
    return true;
};

/// Forgets who used the interface. Everything starts from its default, so a field that is new here cannot be left out;
/// named is only what is the program's own, and what the next layout begins with.
pub const State.visitor_forget := fn(state: *mut State)
requires state.pass is .none
{
    for panel in &mut state.panels {
        *panel = panel.measured();
    }
    *state = .{
        panel_ids = state.panel_ids,
        panels = state.panels,
        panels_used = state.panels_used,
        // Past the last pass by two, so none of its panels stands any more.
        pass_serial = state.pass_serial + 2,
        dock_space = state.dock_space,
        reports = state.reports,
        report_next = state.report_next,
        given = .{ size = state.given.size, now_seconds = state.given.now_seconds },
        scale = state.scale,
        looks = state.looks,
    };
};

/// The panel as the layout measured it, and nothing of what anybody did with it.
const PanelState.measured := fn(panel: *PanelState) -> PanelState {
    return .{
        id = panel.id,
        size = panel.size,
        content = panel.content,
        content_room = panel.content_room,
        fixed = panel.fixed,
        grow = panel.grow,
        count = panel.count,
        is_measured = panel.is_measured,
        scale = panel.scale,
        has_scrolling_body = panel.has_scrolling_body,
        bounds = panel.bounds,
        seen_seconds = panel.seen_seconds,
        shown_seconds = panel.shown_seconds,
        height = panel.height,
    };
};

/// Gives up the focus, the typing, the open list and every drag, as when a menu opens over a game.
pub const State.focus_reset := fn(state: *mut State) {
    state.typing_end();
    state.focus_set(0);
    state.focus_first = 0;
    state.focus_index = 0;
    state.focus_tabbed = 0;
    state.active = 0;
    state.is_reveal_due = true;
    state.open = 0;
    state.drag_scroll = 0;
    state.drag_panel = 0;
    state.resize_panel = 0;
};

pub const State.cue_set := fn(state: *mut State, cue: Cue) {
    if state.is_input() and meta.enum_value(cue) > meta.enum_value(state.cue) {
        state.cue = cue;
    }
};

/// One more than there is room for joins the last. That takes too much of the pointer and never too little, or a click
/// on a dialog would reach what lies under it.
const claim_add := fn(claims: *mut list.Fixed(Rect, $capacity), bounds: Rect) {
    if claims.count < capacity {
        push(claims, bounds);
    } else {
        claims[capacity - 1] = claims[capacity - 1].hull(bounds);
    }
};

/// Whether something that hangs open lies at `point` over what is declared now: what was declared before by where it is,
/// and what comes after by where the last input pass had it. `closed` is a container that has just been closed.
pub const State.is_claimed := fn(state: *State, point: f32x2, closed: u64 = 0) -> b8 {
    for bounds in state.claims.view() {
        if bounds.contains(point) {
            return true;
        }
    }
    for hung in state.floats.view() {
        if hung.bounds.contains(point) and hung.key != closed and not state.is_inside(hung.key) {
            return true;
        }
    }
    return false;
};

/// Whether the container `key` is among those that are open.
const State.is_inside := fn(state: *State, key: u64) -> b8 {
    for container in state.containers.view() {
        if container.key == key {
            return true;
        }
    }
    return false;
};

/// Whether something let go at `point` lands in the open container, and not in what lies over it.
pub const State.is_reachable := fn(state: *State, point: f32x2) -> b8 {
    let top := state.top();
    if top.is_inert or state.is_claimed(point) or not top.clip.contains(point) {
        return false;
    }
    return if state.floats_open() == 0 and let .some(root) := top.root_panel {
        not state.is_panel_covered(root, point)
    } else {
        true
    };
};

pub const State.world_claim := fn(state: *mut State, bounds: Rect) {
    if state.is_input() and bounds.width > 0.0 and bounds.height > 0.0 {
        claim_add(&mut state.world_claims_next, bounds);
    }
};

/// Where a point of the surface is in the layout, which is mirrored only as it is drawn.
pub const State.unmirrored := fn(state: *State, point: f32x2) -> f32x2 {
    let given := &state.given;
    return if given.preferences.is_mirrored { .{ given.size.x - point.x, point.y } } else { point };
};

/// Whether the interface has the pointer at `point`, so a click there is none on the scene behind.
pub const State.has_pointer_at := fn(state: *State, point: f32x2) -> b8 {
    for bounds in state.world_claims.view() {
        if bounds.contains(point) {
            return true;
        }
    }
    return false;
};

/// The pointer where it reaches the open container, `.none` where something covers it or the container is cut off
/// there.
pub const State.pointer_here := fn(state: *State) -> ?f32x2 {
    let top := state.top();
    let point := state.pointer?;
    if top.is_covered or state.is_claimed(point) or not top.clip.contains(point) {
        return .none;
    }
    return .some(point);
};

/// Registers what takes the focus and the presses at `bounds`. The id is 0 when the pass holds no more widgets, and
/// then there is nothing to draw either.
pub const State.widget := fn(
    state: *mut State,
    label: String,
    bounds: Rect,
    is_sideways: b8,
    site: meta.Location,
) -> WidgetState {
    let id := state.id_unique(state.id(label, site), label, site);
    return state.widget_register(id, bounds, is_sideways);
};

/// Whether a warning named `key` has not been given lately, since a pass would repeat it sixty times a second.
pub const State.is_first_report := fn(state: *mut State, key: u64) -> b8 {
    for reported in &state.reports {
        if *reported == key {
            return false;
        }
    }
    state.reports[state.report_next] = key;
    state.report_next = (state.report_next + 1) % REPORTS_KEPT;
    return true;
};

/// Two of one name from one call stand apart by their order. That is right until the order changes, so it is said once.
pub const State.id_unique := fn(state: *mut State, named: u64, label: String, site: meta.Location) -> u64 {
    let top := state.top();
    let list_unkeyed := if top.list_unkeyed_here() is .some(_) { top.key } else { top.list_unkeyed };
    if list_unkeyed != 0 and state.is_first_report(list_unkeyed) {
        log.warn(
            "a row of a list has no key, so the focus stays on its number when rows come and go: put it in `keyed`",
            .{ label, file = site.file, line = site.line },
        );
    }
    let mut id := named;
    let mut ordinal: u64 = 0;
    while state.is_declared(id) limit iterations WIDGETS_MAX + 1 {
        ordinal += 1;
        id = id_ordinal(named, ordinal);
    }
    if ordinal == 1 and state.is_first_report(named) {
        log.warn(
            "two widgets share a label and a call, so their order tells them apart: put them in `keyed`",
            .{ label, file = site.file, line = site.line },
        );
    }
    return id;
};

/// Whether this pass has registered a widget of `id`: one probe of `widget_slots`, and no walk over the widgets.
const State.is_declared := fn(state: *State, id: u64) -> b8 {
    return state.widget_slots[state.widget_slot(id)] != 0;
};

/// The slot of `widget_slots` that holds the widget of `id`, or the empty one where it is to be put.
const State.widget_slot := fn(state: *State, id: u64) -> u64 {
    let mut slot := id % WIDGET_SLOTS;
    while state.widget_slots[slot] != 0 limit iterations WIDGET_SLOTS {
        if state.widgets[u64.(state.widget_slots[slot]) - 1].id == id {
            break;
        }
        slot = (slot + 1) % WIDGET_SLOTS;
    }
    return slot;
};

const State.widget_register := fn(state: *mut State, id: u64, bounds: Rect, is_sideways: b8) -> WidgetState {
    let top := state.top();
    let given := &state.given;
    state.widget_last = id;
    if state.disabled_depth > 0 {
        // Whatever kind of field it is, it gives the keyboard back.
        if state.editor.owner == id and state.is_input() {
            state.is_typing_ended = true;
        }
        return .{ id, is_disabled = true };
    }
    if top.is_inert {
        // Under a modal panel it looks as ever and takes nothing. Its focus goes nowhere, not to a widget of the panel.
        if state.focus == id {
            state.focus_set(0);
        }
        if state.editor.owner == id and state.is_input() {
            state.is_typing_ended = true;
        }
        return .{ id };
    }
    if state.widgets.count == WIDGETS_MAX {
        return .{};
    }

    let index := state.widgets.count;
    push(
        &mut state.widgets,
        .{ id, group = top.group.or(index), grid = top.grid, root_panel = top.root_panel, bounds, is_sideways },
    );
    state.widget_slots[state.widget_slot(id)] = convert.exact(u16, index + 1);
    let root_id := if let .some(root) := top.root_panel { state.panels[root].id } else { 0 };
    if state.focus_first != 0 and root_id == state.focus_first {
        state.focus_set(id);
        state.focus_first = 0;
    }
    if state.focus == id {
        state.focus_found = .some(index);
    }
    state.stagger_read(id, index);

    let mut widget: WidgetState = .{ id };
    if state.is_input() {
        // Hover, press and release read this one answer, or a widget lit under another panel would take the confirm.
        let mut is_inside := if let .some(point) := state.pointer_here() { bounds.contains(point) } else { false };
        if not top.is_solid {
            state.world_claim(bounds.intersection(top.clip));
        }

        // The pointer moves the same focus as the keys. Only when it moves, so one at rest does not take it back, and
        // not while typing. A finger has no hover, or one on its way to scroll would light every row it crossed.
        let is_hovering := given.has_pointer_moved and state.editor.owner == 0 and not given.is_touch;
        if is_inside and (given.is_pointer_pressed or is_hovering) {
            if state.focus != id {
                state.cue_set(.hover);
            }
            state.focus_set(id);
            state.is_focus_inherited = false;
            state.focus_found = .some(index);
        }

        // The press that brought its panel forward was spent on that.
        if state.panel_raised != 0 and root_id == state.panel_raised {
            is_inside = false;
        }
        if is_inside {
            state.pointed = id;
        }
        if is_inside and given.is_pointer_pressed {
            state.active = id;
            state.active_pass = state.pass_serial;
            state.cue_set(.press);
            // A button in a title bar is pressed, and the panel is not dragged by it.
            if state.is_drag_started {
                state.drag_panel = 0;
                state.is_drag_started = false;
            }
        }

        let is_confirmed := state.focus == id
            and state.is_confirming
            and (state.editor.owner == 0 or state.editor.owner == id);
        widget.is_activated = is_confirmed or (state.active == id and given.is_pointer_released and is_inside);
        if widget.is_activated {
            state.is_focus_inherited = false;
            state.cue_set(.activate);
            state.bounce = id;
            state.bounce_seconds = given.now_seconds;
        }
    }

    widget.is_focused = state.focus == id;
    if widget.is_focused {
        state.focus_scroller = state.scroller();
        state.focus_row = state.list_row_here();
    }
    widget.is_held = (state.active == id and given.is_pointer_down) or (widget.is_focused and given.is_confirm_down);
    state.animate(&mut widget);
    if widget.is_focused and state.is_reveal_due {
        state.reveal(bounds);
        state.is_reveal_due = false;
    }
    return widget;
};

/// The row of the innermost list that is open.
const State.list_row_here := fn(state: *State) -> ListRow {
    let mut depth := state.containers.count;
    while depth > 0 limit iterations DEPTH_MAX {
        depth -= 1;
        let container := &state.containers[depth];
        if let .some(rows) := container.list {
            return .{
                list = container.key,
                row = rows.first + math.max(container.count, 1) - 1,
                row_key = if container.scope_key != rows.scope_key { container.scope_key } else { 0 },
            };
        }
    }
    return .{};
};

/// The nth widget of a panel that has just appeared fades in n staggers after it.
const State.stagger_read := fn(state: *mut State, id: u64, index: u64) {
    let style := &state.look().style;
    let is_still := state.given.preferences.has_reduced_motion;
    if style.appear_stagger_seconds <= 0.0 or style.appear_seconds <= 0.0 or is_still {
        return;
    }
    let .some(root) := state.top().root_panel else {
        return;
    };
    for container in state.containers.view() {
        if container.panel == .some(root) {
            let ordinal := convert.round_nearest(f32, index - container.widget_first);
            let elapsed := convert.round_nearest(f32, state.given.now_seconds - state.panels[root].shown_seconds);
            state.stagger_widget = id;
            state.stagger_opacity = Easing.at(
                .smooth,
                (elapsed - ordinal * style.appear_stagger_seconds) / style.appear_seconds,
            );
            return;
        }
    }
};

const State.animate := fn(state: *mut State, widget: *mut WidgetState) {
    let style := &state.look().style;
    let now := state.given.now_seconds;
    widget.focus = if widget.is_focused { 1.0 } else { 0.0 };
    widget.press = if widget.is_held { 1.0 } else { 0.0 };
    if state.is_input() or state.given.preferences.has_reduced_motion {
        return;
    }
    if widget.is_focused {
        widget.pop = math.clamp(
            convert.round_nearest(f32, (now - state.focus_changed_seconds) / POP_SECONDS),
            0.0 ..= 1.0,
        );
    }
    if state.bounce == widget.id {
        widget.bounce = math.clamp(
            convert.round_nearest(f32, (now - state.bounce_seconds) / BOUNCE_SECONDS),
            0.0 ..= 1.0,
        );
    }
    if style.transition_seconds <= 0.0 {
        return;
    }

    // Only one lit or fading holds a slot, a handful on any screen.
    let entry := &mut state.animations[widget.id % ANIMATIONS_MAX];
    if entry.id != widget.id {
        if widget.focus == 0.0 and widget.press == 0.0 {
            return;
        }
        *entry = .{ id = widget.id, seconds = now };
    }
    let step := convert.round_nearest(f32, (now - entry.seconds) / f64.(style.transition_seconds));
    entry.seconds = now;
    entry.focus = toward(entry.focus, widget.focus, step);
    entry.press = toward(entry.press, widget.press, step);
    if widget.focus == 0.0 and widget.press == 0.0 and entry.focus == 0.0 and entry.press == 0.0 {
        entry.id = 0;
    }
    widget.focus = style.easing.at(entry.focus);
    widget.press = style.easing.at(entry.press);
};

const toward := fn(from: f32, to: f32, step: f32) -> f32 {
    return if to > from { math.min(from + step, to) } else { math.max(from - step, to) };
};

/// The product of the groups around, so a faded group inside a faded one fades twice.
pub const State.opacity := fn(state: *State, widget: u64) -> f32 {
    let group := if state.opacities.count > 0 { state.opacities[state.opacities.count - 1] } else { 1.0 };
    return if widget != 0 and widget == state.stagger_widget { group * state.stagger_opacity } else { group };
};

// Typing.

/// Hands the keyboard to the field `id`.
pub const State.typing_start := fn(state: *mut State, id: u64, bounds: Rect, kind: input.TextKind) {
    state.editor.owner = id;
    state.is_editing_seen = true;
    state.typing_row = state.list_row_here();
    let mut area := bounds;
    if state.given.preferences.is_mirrored {
        area.x = state.given.size.x - bounds.far().x;
    }
    state.typing = .some(.{ id, area, kind });
    state.typing_float = 0;
    for container in state.containers.view() {
        if container.is_floating {
            state.typing_float = container.key;
        }
    }
};

pub const State.typing_stop := fn(state: *mut State) {
    state.editor.owner = 0;
    state.typing = .none;
};

/// Ends the typing from outside of the field. What an input method has open only the field can write into its text, so
/// then it ends in its next turn.
pub const State.typing_end := fn(state: *mut State) {
    if state.editor.owner != 0 and state.given.composing.text.count > 0 {
        state.is_typing_ended = true;
    } else {
        state.typing_stop();
    }
};

/// Whether the field `id` may take the keyboard. While another has it, that one ends first, in a turn of its own, so
/// that nothing typed or composed in it is lost, and `id` waits for the next pass.
pub const State.typing_ask := fn(state: *mut State, id: u64, is_clicked: b8) -> b8 {
    if state.editor.owner == 0 or state.editor.owner == id {
        state.typing_waiting = .none;
        state.is_typing_ended = false;
        return true;
    }
    let mut waiting := state.typing_waited(id).or(.{ id });
    waiting.is_clicked = waiting.is_clicked or is_clicked;
    state.typing_waiting = .some(waiting);
    state.is_waiting_seen = true;
    return false;
};

pub const State.typing_waited := fn(state: *State, id: u64) -> ?Waiting {
    return if let .some(waiting) := state.typing_waiting and waiting.id == id { .some(waiting) } else { .none };
};

/// Whether the field that has the keyboard is to give it back in this turn without reading a key.
pub const State.is_typing_over := fn(state: *State, widget: *WidgetState) -> b8 {
    return widget.is_disabled or state.top().is_inert or state.is_typing_ended;
};

pub const State.field_note := fn(state: *mut State, bounds: Rect) {
    let top := state.top();
    let is_live := state.is_input() and state.disabled_depth == 0 and not top.is_covered and not top.is_inert;
    if is_live {
        claim_add(&mut state.fields_next, bounds.intersection(top.clip));
    }
};

// Panels.

pub const State.panel_find := fn(state: *State, id: u64) -> ?u64 {
    for index in 0 .. state.panels_used {
        if state.panel_ids[index] == id {
            return .some(index);
        }
    }
    return .none;
};

/// The slot of the panel `id`, a new one at the first pass. A full table gives up the panel gone longest, and there is
/// none when this very pass declared all of them.
pub const State.panel_claim := fn(state: *mut State, id: u64) -> ?u64 {
    // They come in the same order every pass, so the next one is where the last one was found.
    for step in 0 .. state.panels_used {
        let index := (state.panel_next + step) % state.panels_used;
        if state.panel_ids[index] == id {
            state.panel_next = (index + 1) % PANELS_MAX;
            return .some(index);
        }
    }
    // The slots are taken in order, so the first free one is the one past the last taken.
    let free := state.panels_used;
    let mut chosen: ?u64 = .none;
    let mut chosen_pass := state.pass_serial;
    if free < PANELS_MAX {
        chosen = .some(free);
    } else {
        for index in 0 .. PANELS_MAX {
            if state.panels[index].pass < chosen_pass {
                chosen = .some(index);
                chosen_pass = state.panels[index].pass;
            }
        }
    }
    let index := chosen?;
    state.panel_ids[index] = id;
    state.panels[index] = .{ id };
    state.panels_used = math.max(state.panels_used, index + 1);
    state.panel_next = (index + 1) % PANELS_MAX;
    return .some(index);
};

/// A panel stands while the pass before this one, or this one, declared it.
const State.is_standing := fn(state: *State, index: u64) -> b8 {
    let panel := &state.panels[index];
    return panel.is_top and panel.id != 0 and panel.pass + 1 >= state.pass_serial;
};

const PanelState.is_over := fn(panel: *PanelState, other: *PanelState) -> b8 {
    return if panel.z != other.z { panel.z > other.z } else { panel.order > other.order };
};

/// By where the panels over it were last, since the one that covers it may not have been declared yet.
const State.is_panel_covered := fn(state: *State, index: u64, point: f32x2) -> b8 {
    for other in 0 .. state.panels_used {
        if other != index and not state.panels[other].is_passive and state.is_standing(other) and state.panels[
            other
        ].is_over(&state.panels[index]) {
            if state.panels[other].bounds.contains(point) {
                return true;
            }
        }
    }
    return false;
};

const State.is_under_modal := fn(state: *State, index: ?u64) -> b8 {
    for other in 0 .. state.panels_used {
        if index == .some(other) or not state.is_standing(other) or not state.panels[other].is_modal {
            continue;
        }
        let .some(own) := index else {
            return true;
        };
        if state.panels[other].is_over(&state.panels[own]) {
            return true;
        }
    }
    return false;
};

/// Brings a panel to the front of its `z`. True when it was partly hidden, so a press on it was meant for that.
const State.panel_raise := fn(state: *mut State, index: u64) -> b8 {
    if not state.is_input() or not state.panels[index].is_raisable {
        return false;
    }
    let mut is_behind: b8 = false;
    let mut is_hidden: b8 = false;
    for other in 0 .. state.panels_used {
        let panel := &state.panels[other];
        if other == index or not state.is_standing(other) or panel.z != state.panels[index].z {
            continue;
        }
        if panel.order > state.panels[index].order {
            is_behind = true;
            let shared := panel.bounds.intersection(state.panels[index].bounds);
            is_hidden = is_hidden or (shared.width > 0.0 and shared.height > 0.0);
        }
    }
    if is_behind {
        state.raises += 1;
        state.panels[index].order = state.raises;
    }
    return is_hidden;
};

/// Whether the widget `id` would take a press where the pointer was in the last input pass. If so its window comes to
/// the front now, or the press would be spent on that.
pub const State.pointed_take := fn(state: *mut State, id: u64) -> b8 {
    if id == 0 or state.pointed != id {
        return false;
    }
    for widget in state.widgets.view() {
        if widget.id == id and let .some(root) := widget.root_panel and state.panels[root].is_raisable {
            state.raises += 1;
            state.panels[root].order = state.raises;
        }
    }
    return true;
};

/// How many of the standing panels lie under it, which is the layer it is drawn in.
const State.panel_rank := fn(state: *State, index: u64) -> u64 {
    let mut rank: u64 = 0;
    for other in 0 .. state.panels_used {
        if other != index and state.is_standing(other) and state.panels[index].is_over(&state.panels[other]) {
            rank += 1;
        }
    }
    return rank;
};

/// How many of the standing panels have a lower `z`.
pub const State.panels_below := fn(state: *State, z: s32) -> u64 {
    let mut count: u64 = 0;
    for index in 0 .. state.panels_used {
        if state.is_standing(index) and state.panels[index].z < z {
            count += 1;
        }
    }
    return count;
};

/// How far along its way in a panel is, 1 once it stands.
pub const State.panel_appear := fn(state: *mut State, index: u64) -> f32 {
    let style := &state.look().style;
    let now := state.given.now_seconds;
    let panel := &mut state.panels[index];
    // The frame's own length comes on top, or on a machine slower than the gap every panel would look new every frame.
    if now - panel.seen_seconds > APPEAR_GAP + f64.(state.given.elapsed_seconds) {
        panel.shown_seconds = now;
    }
    panel.seen_seconds = now;
    if style.appear_seconds <= 0.0 or state.given.preferences.has_reduced_motion {
        return 1.0;
    }
    return style.easing.at(convert.round_nearest(f32, now - panel.shown_seconds) / style.appear_seconds);
};

pub const Insets := struct {
    before: f32x2;
    after: f32x2;
};

pub const State.insets := fn(state: *State, options: *Panel) -> Insets {
    let look := state.look();
    if options.is_frameless {
        let pad := state.pixels(options.padding.or(0.0));
        return .{ before = .{ pad, pad }, after = .{ pad, pad } };
    }
    let skin := &look.style.panel_skin;
    if options.padding is .none and skin.texture != "" {
        let density := if skin.density > 0.0 { skin.density } else { 1.0 };
        return .{
            before = .{ state.pixels(skin.left / density), state.pixels(skin.top / density) },
            after = .{ state.pixels(skin.right / density), state.pixels(skin.bottom / density) },
        };
    }
    let pad := (if let .some(own) := options.padding { state.pixels(own) } else { look.padding }) + look.outline;
    // A title bar lies at the top edge, not a padding under it.
    let top := if options.title != "" and options.padding is .none { look.title_inset + look.outline } else { pad };
    return .{ before = .{ pad, top }, after = .{ pad, pad } };
};

const dock_rest := fn(area: Rect, dock: Dock, taken: f32) -> Rect {
    let mut rest := area;
    if dock == .left or dock == .right {
        rest.width = math.max(area.width - taken, 0.0);
    } else if dock != .none {
        rest.height = math.max(area.height - taken, 0.0);
    }
    if dock == .left {
        rest.x += taken;
    } else if dock == .top {
        rest.y += taken;
    }
    return rest;
};

/// The length of something that is nobody's child, within `available`.
const State.extent := fn(state: *State, size: Size, measured: f32, available: f32) -> f32 {
    let wanted := switch size.kind {
        case .fixed: { state.pixels(size.value) };
        case .grow: { math.round(available * size.value) };
        case .auto, .fit: { measured };
    };
    return math.min(state.bounded(size, wanted), available);
};

const State.bounded := fn(state: *State, size: Size, length: f32) -> f32 {
    let least := math.max(length, state.pixels(size.minimum));
    return if size.maximum > 0.0 { math.min(least, state.pixels(size.maximum)) } else { least };
};

const fill_or := fn(first: f32, second: f32) -> f32 {
    return if first > 0.0 { first } else { second };
};

/// What an open list or a dialog is placed by. A length of 0 is the panel's own.
pub const Floating := struct {
    bounds: Rect;
    /// The top of what it hangs from, so it opens upwards where there is more room; 0 for never.
    above: f32 = 0.0;
};

pub const Opening := struct {
    options: Panel;
    /// Of the title at the title's size.
    title_width: f32 = 0.0;
    float: ?Floating = .none;
    /// The scale outside a panel that has one of its own.
    scale_outer: ?f32 = .none;
};

/// What the next panel of the open container is remembered by.
pub const State.panel_key := fn(state: *State, id: String, site: meta.Location) -> u64 {
    let parent := state.top();
    if let .some(rows) := parent.list {
        return id_ordinal(parent.key, parent.count + rows.slot);
    }
    if id != "" {
        return id_named(parent.scope_key, id);
    }
    return id_make(id_ordinal(parent.key, parent.count), site_hash(site));
};

/// Opens a container, named by `id` or, for an empty one, by its place. False when there is no room for one more, and
/// then neither its content nor its end is to run.
pub const State.panel_begin := fn(state: *mut State, id: String, opening: *Opening, site: meta.Location) -> b8 {
    let options := &opening.options;
    let parent := *state.top();
    // A tree of a file or a stranger's message may nest without end.
    if state.containers.count == DEPTH_MAX {
        state.size_next = .none;
        if state.is_first_report(DEPTH_MAX) {
            log.warn(
                "panels nest deeper than the interface holds",
                .{ id, depth_max = DEPTH_MAX, file = site.file, line = site.line },
            );
        }
        return false;
    }
    let is_floating := opening.float is .some(_);
    let is_top := not is_floating and state.containers.count == 1;
    assert not options.is_modal or is_top;
    assert options.direction != .grid or options.columns > 0 or options.column_minimum > 0.0;

    // A row of a list is remembered by its slot in the view, so the slots are used again as it scrolls, while the ids
    // inside follow the row itself.
    let is_list_row := parent.list is .some(_) and not is_floating;
    let unkeyed := parent.list_unkeyed_here();
    let row: ?u64 = if not is_list_row {
        .none
    } else if let .some(rows) := unkeyed {
        .some(id_ordinal(parent.key, rows.first + parent.count))
    } else {
        .some(parent.scope_key)
    };
    let list_unkeyed := if is_list_row and unkeyed is .some(_) { parent.key } else { parent.list_unkeyed };
    let is_named := id != "" and row is .none;
    let key := if is_floating and is_named { id_named(parent.scope_key, id) } else { state.panel_key(id, site) };
    let scope_key := row.or(if is_named { key } else { parent.scope_key });
    let .some(index) := state.panel_claim(key) else {
        state.size_next = .none;
        if state.is_first_report(PANELS_MAX) {
            log.warn("more panels in one pass than the interface holds", .{ id, panels_max = PANELS_MAX });
        }
        return false;
    };

    let panel := &mut state.panels[index];
    panel.pass = state.pass_serial;
    panel.is_top = is_top;
    panel.is_modal = options.is_modal;
    panel.is_passive = options.is_passive;
    if is_top {
        if key == state.focus_first {
            state.is_focus_first_seen = true;
        }
        if panel.order == 0 {
            if let .some(returning) := &mut state.returning {
                returning.placed += 1;
                panel.order = returning.placed;
            } else {
                state.raises += 1;
                panel.order = state.raises;
            }
        }
        panel.z = options.z;
        panel.is_raisable = not options.is_frameless or options.is_draggable;
    }

    // A float is cut loose from its container, but not from the modal panel over it.
    let is_inert := if is_top { state.is_under_modal(.some(index)) } else { parent.is_inert };
    let is_covered := is_inert
        or (if is_top and let .some(point) := state.pointer {
            state.is_panel_covered(index, point)
        } else if is_top or is_floating { false } else { parent.is_covered });

    // What was measured holds at the scale it was measured at.
    let ratio := if panel.scale > 0.0 { state.scale / panel.scale } else { 1.0 };
    if math.abs(ratio - 1.0) > RESCALE_TOLERANCE {
        panel.size = math.ceil(panel.size * ratio);
        panel.content = panel.content * ratio;
        panel.content_room = panel.content_room * ratio;
        panel.scroll = panel.scroll * ratio;
        let scrolled := convert.round_nearest(f64, panel.scrolled) * f64.(ratio);
        panel.scrolled = convert.saturate(s64, math.round(scrolled));
        panel.fixed *= ratio;
    }
    panel.scale = state.scale;

    let look := state.look();
    let role := if options.role != .inherit { options.role } else { parent.role };
    let insets := state.insets(options);
    let before := insets.before;
    let mut after := insets.after;
    let header := if options.title != "" { look.title_bar + look.title_gap } else { 0.0 };
    let chrome: f32x2 = .{ before.x + after.x, before.y + after.y + header };

    let placed := if let .some(float) := opening.float {
        state.float_place(index, options, &float)
    } else if is_top {
        state.top_place(index, opening, header, before.y, is_covered)
    } else {
        state.child_place(index, options, &parent)
    };
    let bounds := placed.bounds;
    let mut room := placed.room;

    let mut layer := parent.layer;
    if is_top {
        state.panels[index].bounds = bounds;
        // A press anywhere in it brings it forward, and one that did is spent on that.
        if let .some(point) := state.pointer {
            if state.given.is_pointer_pressed
                and not is_covered
                and not state.is_claimed(point)
                and bounds.contains(point)
                and state.panel_raise(index)
                {
                    state.panel_raised = key;
                }
        }
        layer = 1 + convert.exact(s32, state.panel_rank(index));
    } else if is_floating {
        // Over every panel, since what opened it is in front already.
        layer = 1 + convert.exact(s32, PANELS_MAX) + convert.exact(s32, state.floats_open());
    }
    state.layer_top = math.max(state.layer_top, layer);

    let main: u64 = if options.direction == .column { 1 } else { 0 };
    let gap := if let .some(own) := options.gap { state.pixels(own) } else { look.spacing };
    let mut extent: f32x2 = .{ math.max(bounds.width - chrome.x, 0.0), math.max(bounds.height - chrome.y, 0.0) };

    // An axis scrolls when its content was longer than the room it has now, and than the one it was measured in, or a
    // child sized by its parent's room would bring a bar and lose it every other pass. A row or a cell never does: it
    // would take the wheel from its list.
    let is_cell := parent.columns is .some(_) and parent.main == 0;
    let is_row := not is_floating and (row is .some(_) or state.is_row_next or is_cell);
    state.is_row_next = false;
    let known := &state.panels[index];
    let mut is_overflowing: b8[2] = .{ false, false };
    let mut is_scrolling: b8[2] = .{ false, false };
    for axis in 0 .. 2 {
        let held := math.max(extent[axis], known.content_room[axis]);
        is_overflowing[axis] = known.is_measured and known.content[axis] > held + 0.5 and not is_row;
        // The bar stands in a strip across the other axis, and there must be some content beside it.
        is_scrolling[axis] = is_overflowing[axis]
            and extent[axis] > 0.0
            and extent[1 - axis] > look.scroll_gutter[1 - axis];
    }
    let gutter: f32x2 = .{
        if is_scrolling[1] { look.scroll_gutter.x } else { 0.0 },
        if is_scrolling[0] { look.scroll_gutter.y } else { 0.0 },
    };
    after = after + gutter;
    for axis in 0 .. 2 {
        extent[axis] = math.max(extent[axis] - gutter[axis], 0.0);
        room[axis] = math.max(room[axis] - gutter[axis] - chrome[axis], 0.0);
    }

    let scroll: f32x2 = .{
        if is_scrolling[0] { known.scroll.x } else { 0.0 },
        if is_scrolling[1] { known.scroll.y } else { 0.0 },
    };
    let corner: f32x2 = .{ bounds.x + before.x, bounds.y + before.y + header };
    let mut clip := if is_floating { state.containers[0].clip } else { parent.clip };
    let mut view := if is_floating { state.containers[0].view } else { parent.view };
    if is_overflowing[0] or is_overflowing[1] {
        // Half the padding around the content stays, so the edge of a focused widget is not cut.
        let slack: f32 = if options.is_frameless { 0.0 } else { 0.5 };
        let slack_before := math.round(before * slack);
        let slack_after := math.round((after - gutter) * slack);
        clip = clip.intersection(rect_of(corner - slack_before, extent + slack_before + slack_after));
        view = view.intersection(rect_of(corner, extent));
    }

    let gaps := if known.count > 1 { gap * convert.round_nearest(f32, known.count - 1) } else { 0.0 };
    let is_line := main == 0;
    push(
        &mut state.containers,
        .{
            origin = corner - scroll,
            extent,
            room,
            main,
            gap,
            options = *options,
            overflow = if options.overflow != .inherit { options.overflow } else { parent.overflow },
            role,
            grow_space = if extent[main] > 0.0 { math.max(extent[main] - known.fixed - gaps, 0.0) } else { 0.0 },
            grow_total = known.grow,
            key,
            scope_key,
            group = if not is_line {
                .none
            } else if parent.main == 0 and not is_floating {
                parent.group
            } else {
                .some(state.widgets.count)
            },
            grid = if options.direction == .grid or options.direction == .flow {
                key
            } else if is_floating {
                0
            } else {
                parent.grid
            },
            panel = .some(index),
            root_panel = if is_top { .some(index) } else { parent.root_panel },
            widget_first = state.widgets.count,
            layer,
            bounds,
            before,
            after,
            header,
            title_width = opening.title_width,
            scroll,
            clip,
            view,
            is_floating,
            is_covered,
            is_inert,
            is_solid = if is_top {
                options.title != "" or options.is_draggable or options.is_modal
            } else {
                is_floating or parent.is_solid
            },
            is_hidden = parent.is_hidden or not known.is_measured or look.line_height(role) <= 0.0,
            is_scrolling,
            scale_outer = opening.scale_outer,
            list_unkeyed,
        },
    );
    return true;
};

const rect_of := fn(position: f32x2, size: f32x2) -> Rect {
    return .{ x = position.x, y = position.y, width = size.x, height = size.y };
};

const State.floats_open := fn(state: *State) -> u64 {
    let mut count: u64 = 0;
    for container in state.containers.view() {
        if container.is_floating {
            count += 1;
        }
    }
    return count;
};

const Placed := struct {
    bounds: Rect;
    room: f32x2;
};

const State.float_place := fn(state: *mut State, index: u64, options: *Panel, float: *Floating) -> Placed {
    let screen := state.containers[0].clip;
    let measured := state.panels[index].size;
    let width := fill_or(float.bounds.width, state.extent(options.width, measured.x, screen.width));
    let height := fill_or(float.bounds.height, state.extent(options.height, measured.y, screen.height));
    let mut y := float.bounds.y;
    if float.above > 0.0 and y + height > screen.far().y and float.above - screen.y > screen.far().y - y {
        y = float.above - height;
    }
    // Pushed back inside, so a list opened on the last row is whole.
    let bounds: Rect = .{
        x = math.clamp(float.bounds.x, screen.x ..= math.max(screen.far().x - width, screen.x)),
        y = math.clamp(y, screen.y ..= math.max(screen.far().y - height, screen.y)),
        width,
        height,
    };
    state.placement = .{ bounds, natural = measured, size = options.height, source = .surface };
    return .{ bounds, room = .{ width, height } };
};

const State.top_place := fn(
    state: *mut State,
    index: u64,
    opening: *Opening,
    header: f32,
    inset: f32,
    is_covered: b8,
) -> Placed {
    let options := &opening.options;
    let look := state.look();
    let measured := state.panels[index].size;
    let is_docked := options.dock != .none;
    // A modal panel covers the docked ones, so it has their room too.
    let area := if options.is_modal { state.safe } else { state.undocked };
    let outer := opening.scale_outer.or(state.scale);
    let zoom := state.scale / outer;

    let mut size: f32x2 = .{
        state.extent(options.width, measured.x, area.width * zoom),
        state.extent(options.height, measured.y, area.height * zoom),
    };
    // 0, 0.5 or 1 across and down, so one expression anchors to either edge or the middle.
    let mut across := convert.round_nearest(f32, meta.enum_value(options.anchor) % 3) * 0.5;
    let mut down := convert.round_nearest(f32, meta.enum_value(options.anchor) / 3) * 0.5;
    let mut offset := math.round(options.offset * outer + options.offset_share * state.given.size);

    if is_docked {
        let is_side := options.dock == .left or options.dock == .right;
        let is_far := options.dock == .right or options.dock == .bottom;
        if is_side {
            size.y = area.height;
        } else {
            size.x = area.width;
        }
        across = if is_side and is_far { 1.0 } else { 0.0 };
        down = if not is_side and is_far { 1.0 } else { 0.0 };
        offset = .{ 0.0, 0.0 };
        let taken := (if is_side { size.x } else { size.y }) + look.margin;
        state.undocked = dock_rest(area, options.dock, taken);
    }

    // Placed, dragged and clamped as at scale 1, and then grown about that rectangle's centre.
    let base := size / zoom;
    let mut bounds: Rect = .{
        x = math.round(area.x + (area.width - base.x) * across + offset.x * (1.0 - across * 2.0)),
        y = math.round(area.y + (area.height - base.y) * down + offset.y * (1.0 - down * 2.0)),
        width = base.x,
        height = base.y,
    };
    let rise := math.round(look.style.appear_offset * outer);
    bounds.y += math.round((1.0 - state.panel_appear(index)) * rise);

    // A fold changes the height, and the anchor would move the title bar by its share of that.
    if let .some(from) := state.panels[index].folded_from {
        if math.abs(size.y - from) > 0.5 {
            state.panels[index].drag.y += (size.y - from) * down;
            state.panels[index].folded_from = .none;
        }
    }

    if options.is_draggable and not is_docked {
        let anchored: f32x2 = .{ bounds.x, bounds.y };
        let shown := clamp_into(area, anchored + state.panels[index].drag, base);
        // The whole visible bar is the handle, the frame's top edge with it.
        let strip := if header > 0.0 { inset + look.title_bar } else { look.line_height(.body) };
        let grip: Rect = .{
            x = shown.x + (base.x - size.x) * 0.5,
            y = shown.y + (base.y - size.y) * 0.5,
            width = size.x,
            height = strip,
        };
        state.panel_drag(index, grip, is_covered);
        let dragged := clamp_into(area, anchored + state.panels[index].drag, base);
        state.panels[index].drag = dragged - anchored;
        bounds.x = dragged.x;
        bounds.y = dragged.y;
    }
    if zoom != 1.0 {
        bounds = rect_of(math.round(bounds.center() - size * 0.5), size);
    }

    // What the offset leaves, kept free on both sides unless the anchor centres that axis.
    let mut room: f32x2 = .{
        (area.width - (if across == 0.5 { 0.0 } else { offset.x * 2.0 })) * zoom,
        (area.height - (if down == 0.5 { 0.0 } else { offset.y * 2.0 })) * zoom,
    };
    let sizes: Size[2] = .{ options.width, options.height };
    for axis in 0 .. 2 {
        if sizes[axis].kind == .fixed or sizes[axis].kind == .grow {
            room[axis] = math.min(room[axis], size[axis]);
        }
        if sizes[axis].maximum > 0.0 {
            room[axis] = math.min(room[axis], state.pixels(sizes[axis].maximum));
        }
    }

    if options.title != "" or options.is_draggable {
        state.world_claim(bounds);
    }
    if options.is_modal {
        state.world_claim(state.containers[0].clip);
    }
    state.placement = .{ bounds, natural = measured, size = options.width, source = .surface };
    return .{ bounds, room };
};

const clamp_into := fn(area: Rect, position: f32x2, size: f32x2) -> f32x2 {
    return .{
        math.clamp(position.x, area.x ..= math.max(area.far().x - size.x, area.x)),
        math.clamp(position.y, area.y ..= math.max(area.far().y - size.y, area.y)),
    };
};

const State.panel_drag := fn(state: *mut State, index: u64, grip: Rect, is_covered: b8) {
    let .some(point) := state.pointer else {
        return;
    };
    if not state.is_input() {
        return;
    }
    let key := state.panels[index].id;
    let is_taken := state.given.is_pointer_pressed and not is_covered and state.drag_panel == 0;
    if is_taken and grip.contains(point) and not state.is_claimed(point) {
        state.drag_panel = key;
        state.drag_grip = point - state.panels[index].drag;
        state.is_drag_started = true;
    }
    // The move that comes with the release counts, so the panel rests where the button came up.
    if state.drag_panel == key {
        state.panels[index].drag = point - state.drag_grip;
    }
};

const State.child_place := fn(state: *mut State, index: u64, options: *Panel, parent: *Container) -> Placed {
    let main := parent.main;
    let cross := 1 - main;
    let sizes: Size[2] = .{ options.width, options.height };
    let fills := sizes[cross].kind == .auto;
    let mut natural := state.panels[index].size;

    // Across, a set length is decided here. Along, the container decides with the rest of its children.
    let parent_across := fill_or(parent.extent[cross], parent.room[cross]);
    if sizes[cross].kind == .fixed or sizes[cross].kind == .grow {
        natural[cross] = state.extent(sizes[cross], natural[cross], parent_across);
    }
    let (along, _) := state.size_of(parent, sizes[main]);
    let bounds := state.place(sizes[main], natural, fills);
    let placed: f32x2 = .{ bounds.width, bounds.height };

    // One that fits may take what its parent may, not what its parent took last pass, or the two chase each other.
    let mut room: f32x2 = .{ 0.0, 0.0 };
    room[cross] = if sizes[cross].kind == .fit or (main == 1 and fills) {
        parent.room[cross]
    } else {
        fill_or(placed[cross], parent_across)
    };
    room[main] = if parent.options.direction == .grid {
        state.grid_cell_room(parent)
    } else if along.kind == .fixed or along.kind == .grow {
        placed[main]
    } else {
        parent.room[main]
    };
    for axis in 0 .. 2 {
        if sizes[axis].maximum > 0.0 {
            room[axis] = math.min(room[axis], state.pixels(sizes[axis].maximum));
        }
    }
    return .{ bounds, room };
};

/// Closes the innermost container and remembers what it measured.
pub const State.panel_end := fn(state: *mut State)
requires state.containers.count > 1
{
    let .some(closed) := state.containers.pop() else {
        return;
    };
    let parent := state.top();
    let look := state.look();
    let options := &closed.options;
    let .some(index) := closed.panel else {
        return;
    };
    let content := state.content_shown(&closed);
    let fitted := state.content_natural(&closed);
    let mut natural: f32x2 = .{
        math.max(fitted.x, closed.title_width) + closed.before.x + closed.after.x,
        fitted.y + closed.header + closed.before.y + closed.after.y,
    };
    let sizes: Size[2] = .{ options.width, options.height };
    let around: Size[2] = .{ parent.options.width, parent.options.height };
    for axis in 0 .. 2 {
        natural[axis] = state.bounded(sizes[axis], natural[axis]);
        // No longer than a parent whose length is set, so what does not fit scrolls here and not in both.
        let is_bounded := around[axis].kind == .fixed or around[axis].kind == .grow;
        if not closed.is_floating and state.containers.count > 1 and is_bounded and parent.extent[axis] > 0.0 {
            natural[axis] = math.min(natural[axis], parent.extent[axis]);
        }
    }

    let panel := &mut state.panels[index];
    panel.size = math.ceil(natural);
    // A font still loading measures nothing, and that must not last.
    panel.is_measured = look.line_height(closed.role) > 0.0;
    panel.content = content;
    panel.content_room = .{
        closed.extent.x + (if closed.is_scrolling[1] { look.scroll_gutter.x } else { 0.0 }),
        closed.extent.y + (if closed.is_scrolling[0] { look.scroll_gutter.y } else { 0.0 }),
    };
    panel.fixed = closed.fixed;
    panel.grow = closed.grow;
    panel.count = closed.count;

    let is_row := parent.list is .some(_) and not closed.is_floating;
    let reach: f32x2 = .{
        if closed.extent.x > 0.0 { math.max(content.x - closed.extent.x, 0.0) } else { 0.0 },
        if closed.extent.y > 0.0 and not is_row { math.max(content.y - closed.extent.y, 0.0) } else { 0.0 },
    };
    let shown := closed.bounds.intersection(if closed.is_floating { closed.clip } else { parent.clip });
    if (reach.x > 0.0 or reach.y > 0.0) and not closed.is_solid {
        state.world_claim(shown);
    }
    if state.is_input() {
        state.scroll_read(index, &closed, reach, shown);
    }
    let moved := &mut state.panels[index];
    moved.scroll.x = math.clamp(moved.scroll.x, 0.0 ..= reach.x);
    if let .some(rows) := closed.list {
        moved.scrolled = if reach.y > 0.0 { rows.resting(moved.scrolled_asked()) } else { 0 };
        moved.scroll.y = 0.0;
        if rows.is_following and moved.scrolled >= rows.reach {
            moved.has_left_end = false;
        } else if rows.is_following and moved.scrolled < rows.scrolled {
            moved.has_left_end = true;
        }
    } else {
        moved.scrolled = 0;
        moved.scroll.y = math.clamp(moved.scroll.y, 0.0 ..= reach.y);
    }
    state.last = closed.bounds;

    if closed.is_floating {
        // The focus in an open list stays there until it closes.
        // It is the innermost that keeps it.
        if let .some(found) := state.focus_found
            and found >= closed.widget_first
            and (found < state.trap.start or found >= state.trap.end) {
                state.trap = closed.widget_first .. state.widgets.count;
            }
        // Claimed as it closes, so its own widgets were reached and everything declared after it is not.
        claim_add(&mut state.claims, closed.bounds);
        if state.is_input() and state.floats_next.count < FLOATS_MAX {
            push(&mut state.floats_next, .{ key = closed.key, bounds = closed.bounds });
        }
        state.world_claim(closed.bounds);
    }
};

/// The wheel, a finger, the paging keys and the bars, each going to the innermost container it can move.
const State.scroll_read := fn(state: *mut State, index: u64, closed: *Container, reach: f32x2, shown: Rect) {
    let look := state.look();
    let given := &state.given;
    let key := state.panels[index].id;
    let point := state.pointer.or(.{ -1.0e6, -1.0e6 });
    let is_under := not closed.is_covered and not state.is_claimed(point, closed.key) and shown.contains(point);
    let panel := &mut state.panels[index];

    if is_under and (reach.x > 0.0 or reach.y > 0.0) {
        let mut step := look.scroll_step;
        if let .some(rows) := closed.list and rows.stride > 0 {
            let stride := convert.round_nearest(f32, rows.stride);
            step = math.max(math.round(step / stride), 1.0) * stride;
        }
        let axis: u64 = if given.is_shifted() or reach.y <= 0.0 { 0 } else { 1 };
        if reach[axis] > 0.0 and state.wheel.y != 0.0 {
            panel.scroll[axis] -= state.wheel.y * step;
            state.wheel.y = 0.0;
        }
        // The sideways scroll of a trackpad.
        if reach.x > 0.0 and state.wheel.x != 0.0 {
            panel.scroll.x -= state.wheel.x * step;
            state.wheel.x = 0.0;
        }
    }

    if given.is_touch and given.is_pointer_down and not state.is_carrying {
        if state.touch_scroller == 0 and not closed.is_covered and shown.contains(state.touch_origin) {
            let travel := math.abs(point - state.touch_origin);
            let slop := state.pixels(TOUCH_SLOP);
            let is_down := reach.y > 0.0 and travel.y > slop and travel.y >= travel.x;
            let is_across := reach.x > 0.0 and travel.x > slop and travel.x > travel.y;
            if is_down or is_across {
                // The press it began as is let go, so lifting the finger does nothing.
                state.touch_scroller = key;
                state.touch_last = state.touch_origin;
                state.active = 0;
            }
        }
        if state.touch_scroller == key {
            let step := point - state.touch_last;
            state.touch_last = point;
            panel.scroll.x -= if reach.x > 0.0 { step.x } else { 0.0 };
            panel.scroll.y -= if reach.y > 0.0 { step.y } else { 0.0 };
        }
    }

    // The keys page what the pointer is over, and with it over nothing that scrolls, what has the focus.
    if reach.y > 0.0 and state.page != 0.0 and (is_under or key == state.focus_scroller) {
        if math.is_infinite(state.page) {
            panel.scroll_share_set(closed, 1, if state.page < 0.0 { 0.0 } else { 1.0 }, reach.y);
        } else {
            panel.scroll.y += state.page * closed.extent.y;
        }
        state.page = 0.0;
    }

    for axis in u64.(0) .. 2 {
        if closed.is_scrolling[axis] and reach[axis] > 0.0 {
            state.bar_drag(index, closed, axis, reach[axis]);
        }
    }
};

/// To a part of the way there is, 0 its start and 1 its end.
const PanelState.scroll_share_set := fn(panel: *mut PanelState, closed: *Container, axis: u64, share: f32, reach: f32) {
    if axis == 1 and let .some(rows) := closed.list {
        panel.scrolled = convert.saturate(s64, math.round(f64.(share) * convert.round_nearest(f64, rows.reach)));
        panel.scroll.y = 0.0;
    } else {
        panel.scroll[axis] = math.round(share * reach);
    }
};

/// Of a list: where it is to be, with what was asked for since.
const PanelState.scrolled_asked := fn(panel: *PanelState) -> s64 {
    return math.add_saturate(panel.scrolled, convert.saturate(s64, math.round(panel.scroll.y)));
};

/// A scrollbar: the part that moves and the whole strip it moves in.
pub const Bar := struct {
    thumb: Rect;
    strip: Rect;
    is_held: b8;
};

const bar_key := fn(panel: u64, axis: u64) -> u64 {
    return id_ordinal(panel ^ 0x5CA1AB1E00000000, axis);
};

pub const State.bar := fn(state: *State, closed: *Container, axis: u64) -> Bar {
    let thickness := state.pixels(SCROLLBAR);
    let track := closed.extent[axis];
    let total := math.max(state.content_shown(closed)[axis], track);
    let length := math.min(math.max(math.round(track * (track / total)), state.pixels(THUMB_MIN)), track);
    let share := if total <= track {
        0.0
    } else if axis == 1 and let .some(rows) := closed.list {
        convert.round_nearest(f32, rows.scrolled) / convert.round_nearest(f32, math.max(rows.reach, 1))
    } else {
        math.clamp(closed.scroll[axis] / (total - track), 0.0 ..= 1.0)
    };
    let start := closed.origin[axis] + closed.scroll[axis];
    // In the middle of the padding after the content, which the gutter widened.
    let gutter := closed.after[1 - axis];
    let far := if axis == 0 { closed.bounds.far().y } else { closed.bounds.far().x };
    let edge := far - gutter;

    let mut thumb_at: f32x2 = .{ 0.0, 0.0 };
    let mut thumb_size: f32x2 = .{ 0.0, 0.0 };
    let mut strip_at: f32x2 = .{ 0.0, 0.0 };
    let mut strip_size: f32x2 = .{ 0.0, 0.0 };
    thumb_at[axis] = math.round(start + (track - length) * share);
    thumb_at[1 - axis] = math.round(edge + (gutter - thickness) * 0.5);
    thumb_size[axis] = length;
    thumb_size[1 - axis] = thickness;
    strip_at[axis] = start;
    strip_at[1 - axis] = edge;
    strip_size[axis] = track;
    strip_size[1 - axis] = gutter;
    return .{
        thumb = rect_of(thumb_at, thumb_size),
        strip = rect_of(strip_at, strip_size),
        is_held = state.drag_scroll == bar_key(closed.key, axis),
    };
};

const State.bar_drag := fn(state: *mut State, index: u64, closed: *Container, axis: u64, reach: f32) {
    let .some(point) := state.pointer else {
        return;
    };
    let bar := state.bar(closed, axis);
    let key := bar_key(closed.key, axis);
    let start := if axis == 0 { bar.thumb.x } else { bar.thumb.y };
    let length := if axis == 0 { bar.thumb.width } else { bar.thumb.height };
    let is_free := not closed.is_covered and state.drag_scroll == 0 and not state.is_claimed(point, closed.key);
    if state.given.is_pointer_pressed and is_free and bar.strip.contains(point) {
        // A press beside the thumb brings its middle under the pointer and holds it there.
        let is_on_thumb := point[axis] >= start and point[axis] < start + length;
        state.drag_scroll = key;
        state.drag_scroll_grip = if is_on_thumb { point[axis] - start } else { length * 0.5 };
    }
    if state.drag_scroll != key {
        return;
    }
    let room := closed.extent[axis] - length;
    let from := closed.origin[axis] + closed.scroll[axis];
    let share := if room > 0.0 {
        math.clamp((point[axis] - state.drag_scroll_grip - from) / room, 0.0 ..= 1.0)
    } else {
        0.0
    };
    state.panels[index].scroll_share_set(closed, axis, share, reach);
};

const State.scroller := fn(state: *State) -> u64 {
    let mut depth := state.containers.count;
    while depth > 1 limit iterations DEPTH_MAX {
        depth -= 1;
        let container := &state.containers[depth];
        if container.is_scrolling[0] or container.is_scrolling[1] {
            return container.key;
        }
    }
    return 0;
};

/// Scrolls every container around until `bounds` shows, the innermost first.
pub const State.reveal := fn(state: *mut State, bounds: Rect) {
    let mut first: f32x2 = .{ bounds.x, bounds.y };
    let mut last: f32x2 = .{ bounds.far().x, bounds.far().y + state.look().depth };
    let mut depth := state.containers.count;
    while depth > 1 limit iterations DEPTH_MAX {
        depth -= 1;
        let container := state.containers[depth];
        let .some(index) := container.panel else {
            return;
        };
        for axis in 0 .. 2 {
            if not container.is_scrolling[axis] {
                continue;
            }
            // What this overshoots, the end of the panel clamps.
            let start := container.origin[axis] + container.scroll[axis];
            let end := start + container.extent[axis];
            let step := if first[axis] < start {
                first[axis] - start
            } else if last[axis] > end {
                last[axis] - end
            } else {
                0.0
            };
            state.panels[index].scroll[axis] += step;
            // Where it will stand, for the container around this one.
            first[axis] -= step;
            last[axis] -= step;
        }
        if container.is_floating {
            return;
        }
    }
};

// Placing children.

/// The size of the next child along its container, and who said so.
pub const State.size_of := fn(state: *State, container: *Container, own: Size) -> (Size, SizeSource) {
    if let .some(size) := state.size_next {
        return (size, .call);
    }
    if own.kind != .auto {
        return (own, .options);
    }
    if let .some(rows) := container.list and rows.tops.count > 0 and rows.first + container.count < rows.count {
        let row := rows.first + container.count;
        return (.{ kind = .fixed, value = convert.round_nearest(f32, rows.tops[row + 1] - rows.tops[row]) }, .row);
    }
    // Only in a row: the children of the table itself are its rows.
    if let .some(columns) := container.columns and container.main == 0 and container.count < columns.widths.count {
        let width := columns.widths[container.count];
        return (if width > 0.0 { .{ kind = .fixed, value = width } } else { .{ kind = .grow, value = 1.0 } }, .column);
    }
    if container.options.children.kind == .auto {
        return (container.options.children, .content);
    }
    return (container.options.children, if container.list is .some(_) { .row } else { .container });
};

/// The part of what is left that a child of `weight` gets, `.none` in a container that has not counted weights yet.
const Container.share := fn(container: *Container, weight: f32) -> ?f32 {
    if container.grow_total <= 0.0 {
        return .none;
    }
    // From sums, so the rounding of each share leaves the row neither short nor long by a pixel.
    let placed := container.grow_placed;
    let start := math.round(container.grow_space * math.min(placed / container.grow_total, 1.0));
    let end := math.round(container.grow_space * math.min((placed + weight) / container.grow_total, 1.0));
    return .some(end - start);
};

/// Which edge the words of a label in it go to. The align of a row places its children up and down, so they start.
pub const Container.text_align := fn(container: *Container) -> Align {
    if container.main == 1 {
        return container.options.align;
    }
    if let .some(columns) := container.columns and container.count < columns.aligns.count {
        return columns.aligns[container.count];
    }
    return .start;
};

/// How wide the text of the next child may be, infinite for no bound.
pub const State.text_room := fn(state: *State) -> f32 {
    let top := state.top();
    // The room and not the width, or a column that fits its content would wrap to what it took last pass.
    if top.main == 1 or top.options.direction == .flow {
        return top.room.x;
    }
    if top.options.direction == .grid {
        return state.grid_cell_room(top);
    }
    let (size, _) := state.size_of(top, .{});
    let most := if size.maximum > 0.0 { state.pixels(size.maximum) } else { f32.infinity };
    if size.kind == .fixed {
        return math.min(state.pixels(size.value), most);
    }
    if size.kind == .grow and let .some(share) := top.share(size.value) {
        return math.min(share, most);
    }
    let gap := if top.count > 0 { top.gap } else { 0.0 };
    return math.min(math.max(top.room.x - top.used - gap, 0.0), most);
};

const State.grid_columns := fn(state: *State, grid: *Container, width: f32) -> u64 {
    if grid.options.columns > 0 {
        return grid.options.columns;
    }
    let cell := state.pixels(grid.options.column_minimum);
    return math.max(convert.saturate(u64, math.floor((width + grid.gap) / (cell + grid.gap))), 1);
};

const State.grid_cell := fn(state: *State, grid: *Container, column: u64) -> f32 {
    let width := fill_or(grid.extent.x, grid.room.x);
    let columns := state.grid_columns(grid, width);
    let cells := math.max(width - grid.gap * convert.round_nearest(f32, columns - 1), 0.0);
    let start := math.round(cells * convert.round_nearest(f32, column) / convert.round_nearest(f32, columns));
    let end := math.round(cells * convert.round_nearest(f32, column + 1) / convert.round_nearest(f32, columns));
    return end - start;
};

/// From the grid's room and not its extent, which fits what was wrapped to it.
const State.grid_cell_room := fn(state: *State, grid: *Container) -> f32 {
    let columns := state.grid_columns(grid, grid.room.x);
    let cells := math.max(grid.room.x - grid.gap * convert.round_nearest(f32, columns - 1), 0.0);
    return math.ceil(cells / convert.round_nearest(f32, columns));
};

pub const Container.line_break := fn(container: *mut Container, spacing: f32) {
    container.line_widest = math.max(container.line_widest, container.used);
    container.line_start += container.across + spacing;
    container.line_first = container.count;
    container.used = 0.0;
    container.across = 0.0;
    container.across_shown = 0.0;
};

/// The place of the next child, which wants `natural` and across the container the whole of it where it `fills`.
pub const State.place := fn(state: *mut State, own: Size, natural: f32x2, fills: b8) -> Rect {
    let (size, chosen) := state.size_of(state.top(), own);
    state.size_next = .none;
    let mut source := chosen;
    let spacing := state.look().spacing;
    let known := *state.top();
    let main := known.main;
    let cross := 1 - main;
    let is_flow := known.options.direction == .flow;
    let is_grid := known.options.direction == .grid;
    // A share of a line that moves means nothing.
    assert not is_flow or size.kind != .grow;

    let mut along := natural[main];
    if is_grid {
        source = .cell;
        let columns := state.grid_columns(&known, fill_or(known.extent.x, known.room.x));
        if known.count - known.line_first >= columns {
            state.top().line_break(known.gap);
        }
        along = state.grid_cell(&known, state.top().count - state.top().line_first);
        state.top().cell_natural = math.max(known.cell_natural, math.round(natural[main]));
    } else {
        if size.kind == .fixed {
            along = state.pixels(size.value);
        } else if size.kind == .grow {
            along = known.share(size.value).or(along);
            state.top().grow_placed += size.value;
            state.top().grow += size.value;
        }
        along = math.round(state.bounded(size, along));
        if size.kind != .grow {
            state.top().fixed += along;
        }
    }

    let container := state.top();
    let mut taken := along;
    if let .some(rows) := known.list {
        if rows.tops.count > 0 {
            // From the program's own offsets, so rounding never opens a seam between two rows.
            let row := rows.first + known.count;
            along = convert.round_nearest(f32, rows.top(row + 1) - rows.top(row));
            assert along >= 0.0;
            taken = along;
        } else {
            // It takes its stride whatever it asked for, so the rows after it stay on theirs.
            taken = convert.round_nearest(f32, rows.stride);
        }
    }
    // The first of a line stays on it, so one too long for any runs past instead of leaving an empty line.
    let is_first := container.count == container.line_first;
    if is_flow and not is_first and container.used + container.gap + along > container.room[main] {
        container.line_break(spacing);
    }

    // Across, a flow and a grid are all their lines, so there is no whole to fill.
    let whole := if is_flow or is_grid { 0.0 } else { container.extent[cross] };
    let is_filling := fills and whole > 0.0;
    let wanted := math.round(natural[cross]);
    let across := if is_filling { whole } else { wanted };
    let gap := if container.count > container.line_first { container.gap } else { 0.0 };
    let aligned := if whole > 0.0 and not is_filling {
        math.round((whole - across) * convert.round_nearest(f32, meta.enum_value(container.options.align)) * 0.5)
    } else {
        0.0
    };

    let mut position: f32x2 = .{ 0.0, 0.0 };
    position[main] = container.origin[main] + container.used + gap;
    position[cross] = container.origin[cross] + container.line_start + aligned;
    let mut lengths: f32x2 = .{ 0.0, 0.0 };
    lengths[main] = along;
    lengths[cross] = across;

    container.used += gap + taken;
    container.across = math.max(container.across, wanted);
    container.across_shown = math.max(
        container.across_shown,
        if is_filling { math.min(wanted, whole) } else { wanted },
    );
    container.count += 1;

    let bounds := rect_of(position, lengths);
    state.last = bounds;
    state.placement = .{ bounds, natural, size, source, is_filling, container = known.key, ordinal = known.count };
    return bounds;
};

/// What the children took, which is what a fitting container takes.
const State.content_natural := fn(state: *State, container: *Container) -> f32x2 {
    let mut along := math.max(container.used, container.line_widest);
    let across := container.line_start + container.across;
    if container.options.direction == .grid and container.count > 0 {
        // Of cells cut from the grid's own width a size would never settle. One line of its widest cell does.
        let columns := container.options.columns;
        let cells := if columns > 0 { math.min(container.count, columns) } else { container.count };
        let cell := math.max(container.cell_natural, state.pixels(container.options.column_minimum));
        along = cell * convert.round_nearest(f32, cells) + container.gap * convert.round_nearest(f32, cells - 1);
    }
    return if container.main == 1 { .{ across, along } } else { .{ along, across } };
};

/// What there is to scroll over.
const State.content_shown := fn(state: *State, container: *Container) -> f32x2 {
    let mut content := state.content_natural(container);
    content[1 - container.main] = container.line_start + container.across_shown;
    if container.options.direction == .grid {
        content[container.main] = math.max(container.used, container.line_widest);
    }
    return content;
};

// Lists and tables.

pub const List := struct {
    count: u64;
    /// Of every row, in units.
    row_height: f32 = 0.0;
    /// Instead of `row_height`, where each row begins and after them where the last one ends, from 0 and in whole units,
    /// so that the last of many rows stands as exactly as the first.
    row_tops: Slice(*u64) = .{};
    height: Size = .{};
    /// In this pass it scrolls as little as shows this row.
    shown: ?u64 = .none;
    /// It shows the newest row, until the person scrolls up and again once they are back at the end.
    is_following_end: b8 = false;
};

/// After `panel_begin` of the list's own panel: the rows there are to declare.
pub const State.list_begin := fn(state: *mut State, rows: *List, table: ?Columns, table_panel: ?u64) -> Range(u64) {
    let top := *state.top();
    let .some(index) := top.panel else {
        return 0 .. 0;
    };
    if let .some(around) := table_panel {
        // Read by the header next pass, which is declared before this.
        state.panels[around].has_scrolling_body = top.is_scrolling[1];
    }
    let pixels := convert.saturate(s64, state.pixels(state.row_height(rows)));
    let mut place: ListPosition = .{
        count = rows.count,
        stride = if rows.row_tops.count > 0 { 0 } else { math.max(pixels, 1) },
        tops = rows.row_tops,
        scale = state.scale,
        is_following = rows.is_following_end,
        scope_key = top.scope_key,
    };
    place.reach = place.reach_in(convert.saturate(s64, math.ceil(top.extent.y)));

    // Moved before the rows are chosen, so this very pass shows the newest, or what was asked for.
    let panel := &mut state.panels[index];
    if let .some(row) := rows.shown and row < rows.count {
        let start := place.top(row);
        let end := place.top(row + 1) - convert.saturate(s64, top.extent.y);
        panel.scrolled = math.max(math.min(panel.scrolled_asked(), start), end);
        panel.scroll.y = 0.0;
        panel.has_left_end = true;
    }
    if top.is_scrolling[1] {
        place.scrolled = if rows.is_following_end and not panel.has_left_end {
            place.reach
        } else {
            math.clamp(panel.scrolled_asked(), 0 ..= place.reach)
        };
        panel.scrolled = place.scrolled;
        panel.scroll.y = 0.0;
    }

    // From the top of the view, near which the numbers are small, and not from the first row. By what the clip leaves,
    // so a list scrolled by a container around it is cut as well.
    let origin := top.origin.y + top.scroll.y;
    let view_top := math.add_saturate(place.scrolled, convert.saturate(s64, math.floor(top.clip.y - origin)));
    let view_bottom := math.add_saturate(place.scrolled, convert.saturate(s64, math.ceil(top.clip.far().y - origin)));
    let first := place.row_at(view_top);
    place.end = math.min(place.row_at(view_bottom) + 1 + LIST_OVERSCAN, rows.count);
    place.first = math.min(if first > LIST_OVERSCAN { first - LIST_OVERSCAN } else { 0 }, place.end);

    let container := state.top();
    container.origin.y = origin;
    container.scroll.y = 0.0;
    container.used = convert.round_nearest(f32, place.top(place.first) - place.scrolled);
    container.list = .some(place);
    container.columns = table;

    // The focus stays on a row that is scrolled away, and a key that would move it scrolls back to it first.
    let row := state.focus_row.row;
    let is_culled := row < rows.count and (row < place.first or row >= place.end) and state.scroller() != 0;
    if state.focus != 0 and state.focus_row.list == top.key and is_culled {
        state.focus_culled = state.focus;
        state.focus_scroller = state.scroller();
        // So do letters and a backspace as they are typed. What is still composed, delete and a held eraser do not.
        let is_written := state.is_input() and state.editor.owner == state.focus and state.given.typed.count > 0;
        let is_moving := is_written
            or state.has_press(.up)
            or state.has_press(.down)
            or state.has_press(.left)
            or state.has_press(.right)
            or state.has_press(.tab);
        if is_moving and top.is_scrolling[1] {
            let extent := convert.saturate(s64, top.extent.y);
            state.panels[index].scrolled = if row < place.first { place.top(row) } else { place.top(row + 1) - extent };
        } else if is_moving {
            // The whole list stands in a container that scrolls it.
            let start := convert.round_nearest(f32, place.top(row) - place.scrolled);
            let end := convert.round_nearest(f32, place.top(row + 1) - place.scrolled);
            state.reveal(.{ x = top.clip.x, y = origin + start, width = 0.0, height = end - start });
        }
    }
    return place.first .. place.end;
};

/// Before `list_begin`: finds the rows of the focus and of the typing again where rows came or went since, by their key.
pub const State.rows_find := fn(state: *mut State, count: u64, $key: fn(index: u64) -> u64) {
    if state.focus != 0 {
        let row := state.row_again(&state.focus_row, count, key);
        state.focus_row.row = row;
    }
    let row := state.row_again(&state.typing_row, count, key);
    state.typing_row.row = row;
};

/// Where `known` stands in the open list, `count` where it is gone.
const State.row_again := fn(state: *State, known: *ListRow, count: u64, $key: fn(index: u64) -> u64) -> u64 {
    let top := state.top();
    if known.list != top.key or known.row_key == 0 {
        return known.row;
    }
    if known.row < count and id_ordinal(top.scope_key, key(known.row)) == known.row_key {
        return known.row;
    }
    for index in 0 .. count {
        if id_ordinal(top.scope_key, key(index)) == known.row_key {
            return index;
        }
    }
    return count;
};

/// After the rows in view: the one that is typed into where it is not among them. It is declared in the input pass all
/// the same, so what is typed reaches its value however the typing ends.
pub const State.typing_row_apart := fn(state: *State) -> ?u64 {
    let top := state.top();
    let rows := top.list?;
    let known := &state.typing_row;
    let is_here := state.is_input() and known.list == top.key and known.row < rows.count;
    return if is_here and (known.row < rows.first or known.row >= rows.end) { .some(known.row) } else { .none };
};

/// Makes `row` the next one of the open list, at its own place. The caller puts the container back as it was.
pub const State.row_apart_begin := fn(state: *mut State, row: u64) {
    let top := state.top();
    let .some(rows) := &mut top.list else {
        return;
    };
    rows.first = row;
    rows.end = row + 1;
    rows.slot = SLOT_APART;
    top.count = 0;
    top.used = convert.round_nearest(f32, rows.top(row) - rows.scrolled);
};

pub const State.row_height := fn(state: *State, rows: *List) -> f32 {
    return if state.given.is_touch { math.max(rows.row_height, TAP_TARGET) } else { rows.row_height };
};

/// Before `panel_end`: the list is as long as all its rows, not as the ones in view.
pub const State.list_end := fn(state: *mut State) {
    let top := state.top();
    let .some(rows) := top.list else {
        return;
    };
    assert top.count <= rows.end - rows.first;
    top.used = if rows.reach > 0 {
        top.extent.y + convert.round_nearest(f32, rows.reach)
    } else {
        convert.round_nearest(f32, rows.top(rows.count))
    };
};

const CELL_INSET: f32 = 10.0;

/// After `panel_begin` of a table's row: the cells keep off its ends, so no text meets the end of a stripe.
pub const State.row_begin := fn(state: *mut State, table: *Container) {
    // A header over a list with a bar leaves the room the rows leave.
    let mut gutter: f32 = 0.0;
    if table.list is .none and let .some(index) := table.panel {
        if state.panels[index].has_scrolling_body {
            gutter = state.look().scroll_gutter.x;
        }
    }
    let inset := state.pixels(CELL_INSET);
    let taken := inset * 2.0 + gutter;
    let row := state.top();
    row.columns = table.columns;
    row.origin.x += inset;
    row.extent.x = math.max(row.extent.x - taken, 0.0);
    row.room.x = math.max(row.room.x - taken, 0.0);
    row.grow_space = math.max(row.grow_space - taken, 0.0);
};
