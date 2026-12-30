//! The interface: menus, tools and overlays in calls that run every frame. There is no tree to keep in step with the
//! program: a widget is a call, what it edits is the program's own value, and what it returns is what just happened.
//!
//! ```nya
//! let mut shown := ui.Interface(shapes.Shapes, shapes.PRESENTER).create(&mut window_shapes);
//!
//! const menu := fn(interface: *mut Interface($State, $presenter), settings: *mut Settings) {
//!     interface.panel("menu", .{ title = "Settings", width = ui.fixed(320.0) }, fn[settings](interface) {
//!         interface.slider("volume", &mut settings.volume, .{});
//!         if interface.button("quit") {
//!             app.quit();
//!         }
//!     });
//! };
//!
//! // In the tick, where what is pressed is decided, and in the draw, where the same calls show it.
//! shown.show(.input, &given, fn[settings](interface) menu(interface, settings));
//! shown.show(.draw, &given, fn[settings](interface) menu(interface, settings));
//! ```
//!
//! A widget is told from the others by its label and the line that calls it. A label that changes keeps a part that
//! does not after the last `##`, "Music 47%##music", and what a loop makes stands in a `list` or in `keyed`, each by a key of its
//! record and not by its place, so that the focus and what is typed stay with the record as others come and go.
//!
//! What draws is a table, `present.Presenter`, chosen while compiling: a window, a terminal and a page of HTML run the
//! same calls. Everything works with the keys alone, from right to left and at any size of text, since every widget
//! goes through the one place that knows of those. `why` says of anything on the screen why it is there and as large.
//!
//! More widgets are attached by their own files, for a program that imports them: `engine/ui/form` makes a form of a
//! struct, `entry` has number and date fields, `menu` the menu bar and the command palette, `overlay` what floats,
//! `drag` what is carried, `tiles` a window of panes, `sound` clicks and captions, and `desktop/` and `game/` what
//! those two need. `engine/ui/theme` picks the theme and reloads it as its file changes.
scope ui;

const app_event := scope "engine/event";
const convert := scope "std/convert";
const core := scope "engine/ui/core";
const drag := scope "engine/ui/drag";
const edit := scope "engine/ui/edit";
const entry := scope "engine/ui/entry";
const explain := scope "engine/ui/explain";
const hash := scope "std/hash";
const http := scope "std/http";
const input := scope "engine/input";
const listing := scope "engine/ui/listing";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const menus := scope "engine/ui/menu";
const meta := scope "std/meta";
const overlay := scope "engine/ui/overlay";
const present := scope "engine/ui/present";
const qr := scope "std/qr";
const readout := scope "engine/ui/game/readout";
const text := scope "std/text";
const time := scope "std/time";
const url := scope "std/url";

pub const .{
    Align,
    Anchor,
    Columns,
    Cue,
    Direction,
    Dock,
    Input,
    List,
    Panel,
    Pass,
    Press,
    Size,
    SizeKind,
    id_named,
    id_ordinal,
} := scope "engine/ui/core";
pub const .{
    DARK,
    Easing,
    HIGH_CONTRAST,
    LIGHT,
    Overflow,
    Palette,
    Preferences,
    ScaleMode,
    Skin,
    Sounds,
    StateColors,
    StateSkins,
    Style,
    StyleChange,
    SyntaxColors,
    TextRole,
    Theme,
    Tone,
    Variant,
    theme_embed,
    theme_for,
} := scope "engine/ui/style";
pub const .{ DRAG_KINDS_MAX, Payload } := scope "engine/ui/drag";
pub const .{ Presenter, WidgetDraw, WidgetState } := scope "engine/ui/present";
const .{ BLACK, Color, WHITE } := scope "std/color";
const .{ Rect } := scope "std/rect";

/// How deep styles nest.
pub const STYLE_DEPTH_MAX: u64 = 4;

/// Of the accent, in the ground of what is chosen.
pub const CHOSEN_SHARE: f32 = 0.30;

pub const TOASTS_MAX: u64 = 4;
pub const TOAST_BYTES_MAX: u64 = 96;

const TOAST_SHOW_SECONDS: f64 = 3.0;
const TOAST_FADE_SECONDS: f64 = 0.4;
const SPINNER_FRAMES: String[4] = .{ "|", "/", "-", "\\" };
const SPINNER_RATE: f64 = 10.0;
const DIALOG_Z: s32 = 1000;
const STRIPE_ALPHA: f32 = 0.12;
const HUE_STEP: f32 = 10.0;
const HEX_BYTES_MAX: u64 = 9;
/// Pages at either side of the current one that a long strip still shows, and how many pages a short one has at most.
const PAGES_AROUND: u64 = 1;
const PAGES_WHOLE: u64 = 7;
const SESSION_SCROLLS_MAX: u64 = 4;
/// Slots of what `measure` said in a pass, direct mapped: a few hundred texts are on a screen.
const MEASURES_SLOTS: u64 = 512;
const MENU_ITEMS_MAX: u64 = menus.DEPTH_MAX - 1;

// In units.
const TOAST_WIDTH: f32 = 240.0;
const KEY_HINT_GAP: f32 = 16.0;
const PICKER_FIELD: f32 = 96.0;
const PICKER_BAR: f32 = 12.0;
const PROGRESS_HEIGHT: f32 = 8.0;
const SKELETON_HEIGHT: f32 = 12.0;
const SEPARATOR_HEIGHT: f32 = 8.0;
const QR_MODULE: f32 = 4.0;
const UPLOAD_PICKER_WIDTH: f32 = 240.0;
const GRIP: f32 = 12.0;
const WINDOW_MINIMUM: f32x2 = .{ 96.0, 64.0 };
const SPLIT_DIVIDER: f32 = 8.0;
const SPLIT_LINE: f32 = 1.0;
const SPLIT_PANE_MINIMUM: f32 = 48.0;
const SPLIT_KEY_STEP: f32 = 0.05;

/// What a slider and a number field show behind the point at most.
pub const DECIMALS_MAX: u64 = edit.DECIMALS_MAX;

const NUMBER_WIDGETS: u64 = 0;
const NUMBER_PANELS: u64 = 1;
const NUMBER_PASSES: u64 = 2;

const INTERFACE: live.Kind = .{
    name = "interface",
    numbers = .{ .{ name = "widgets that take input" }, .{ name = "panels", bound = .evicts }, .{ name = "passes" } },
};

/// The square signs of a title bar, a tree and a toolbar, which every presenter draws its own way.
pub const Mark := enum u8 {
    close;
    collapsed;
    expanded;
    menu;
    grip;
    add;
    split_row;
    split_column;
    maximize;
    restore;
    pause;
    play;
    step_back;
    step_forward;
    stop;
    step_many;
    new;
    open;
    save;
    save_as;
    undo;
    redo;
};

pub const TagShape := enum u8 {
    chip;
    pill;
    dot;
};

pub const Icon := struct {
    texture: String;
    /// Of the texture, in its pixels, the whole of it at no size.
    source: Rect = .{};
    /// Multiplied in, `.none` for the texture as it is.
    tint: ?Color = .none;
};

pub const fixed := fn(units: f32) -> Size {
    return .{ kind = .fixed, value = units };
};

/// As long as what it holds.
pub const fit := fn() -> Size {
    return .{ kind = .fit };
};

/// A share of what the others leave, by `weight`. Of a top level panel a share of the surface.
pub const grow := fn(weight: f32 = 1.0) -> Size {
    return .{ kind = .grow, value = weight };
};

pub const Options := struct {
    /// For the live view and the log.
    name: String = "";
    /// Kept as long as the interface is.
    theme: *Theme = &DARK;
};

const Toast := struct {
    words: text.Fixed(TOAST_BYTES_MAX) = .{};
    born_seconds: f64 = 0.0;
};

/// What `measure` said of some words, kept while `generation` is the interface's.
const Measured := struct {
    key: u64 = 0;
    size: f32x2 = .{ 0.0, 0.0 };
    generation: u64 = 0;
};

/// One interface on one surface. `State` is the presenter's and lives as long.
pub const Interface := struct(State: type, presenter: Presenter(State)) {
    surface_state: *mut State;
    state: core.State = .{};
    /// Of the passes to come.
    style: Style;
    variants: Slice(*Variant);
    styles: Style[STYLE_DEPTH_MAX + 1];
    /// Styles that are open past the deepest one kept, which changed nothing.
    styles_over: u64 = 0;
    /// Of the look built at each depth in this pass, 0 where it is not told by a variant of the theme. See `style_open`.
    looks_keys: u64[STYLE_DEPTH_MAX + 1] = .{};
    /// What `measure` said of words in this pass, by a hash of the words and how they were measured. See `measure_cached`.
    measures: Measured[MEASURES_SLOTS] = .{};
    /// Counts the looks built and the passes begun, so what was measured before them is never used again.
    measure_generation: u64 = 0;
    toasts: list.Fixed(Toast, TOASTS_MAX) = .{};
    carried: drag.Carrying = .{};
    records: explain.Records = .{};

    /// Where the open action list was asked for.
    open_at: Rect = .{};
    choice_entering: ?ChoiceEntering = .none;
    is_dragging: b8 = false;
    /// Where a slider that changes on release will land.
    pending: f32 = 0.0;
    /// The part of a colour picker that is held, and the hue a grey does not remember.
    picker_part: PickerPart = .none;
    hue_owner: u64 = 0;
    hue: f32 = 0.0;
    hex: text.Fixed(HEX_BYTES_MAX) = .{};
    trap_first: ?u64 = .none;
    /// A window's grip lies in the corner of what it holds.
    has_grip: b8 = false;
    number: entry.Number = .{};
    date: entry.DateShown = .{};
    menu: menus.Chain = .{};
    popovers: overlay.Popovers = .{};
    /// The rows of `context.live` for the views a program owns, open while they are drawn.
    listing: listing.Listing = .{};

    /// What the platform was last told of the field that is typed into.
    typing_shown: ?core.Typing = .none;
    /// A tap on the field that is typed into, for which a keyboard that was put away comes back.
    is_typing_tapped: b8 = false;
    /// Since the last input pass. The draw passes after it are still given what was composed.
    is_composition_ended: b8 = false;
    /// What an input method had open when the interface wrote it into a text and cut it off.
    letters_landed: text.Fixed(input.COMPOSITION_BYTES_MAX) = .{};
    object: live.Object;
};

/// The open list of choices of which `row` is still to get the focus.
const ChoiceEntering := struct {
    list: u64;
    row: u64;
};

const PickerPart := enum u8 {
    none;
    plane;
    hue;
    alpha;
};

pub const Interface.create := fn(
    surface_state: *mut $State,
    options: Options = .{},
    site: meta.Location = meta.caller(),
) -> Interface(State, $presenter) {
    let object := context.live.open(&INTERFACE, options.name, site);
    context.live.capacity_set(object, NUMBER_WIDGETS, core.WIDGETS_MAX);
    context.live.capacity_set(object, NUMBER_PANELS, core.PANELS_MAX);
    return .{
        surface_state,
        style = options.theme.style,
        variants = options.theme.variants,
        styles = .{ options.theme.style, .. },
        object,
    };
};

#resource.Release
pub const Interface.destroy := fn(interface: *mut Interface($State, $presenter), site: meta.Location = meta.caller()) {
    interface.typing_tell(.none);
    interface.listing.close();
    context.live.close(interface.object, site);
};

// Styles.

/// Takes effect with the next pass.
pub const Interface.theme_set := fn(interface: *mut Interface($State, $presenter), theme: *Theme) {
    if let .some(problem) := theme.style.problem() {
        log.warn("a theme no interface can be drawn with is left out", .{ field = problem.field, kind = problem.kind });
        return;
    }
    interface.style = theme.style;
    interface.variants = theme.variants;
};

/// Everything until `style_pop` is drawn in the variant `name` of the theme. The look of a variant that was just open at
/// this depth is not built again: `key_hints` opens the same one for every hint.
pub const Interface.style_push := fn(interface: *mut Interface($State, $presenter), name: String) {
    for index in 0 .. interface.variants.count {
        let variant := &interface.variants[index];
        if variant.name == name {
            interface.style_open(variant.changes, .some(index));
            return;
        }
    }
    if interface.state.is_first_report(id_named(STYLE_DEPTH_MAX, name)) {
        log.warn("the theme has no such variant", .{ name });
    }
    let none: Slice(*StyleChange) = .{};
    interface.style_push(none);
};

/// A few fields of the style around, for one place: `style_push(&.{ .{ outline = 2.0 } })`. Past `STYLE_DEPTH_MAX` the
/// style around stays.
pub const Interface.style_push := fn(interface: *mut Interface($State, $presenter), changes: Slice(*StyleChange)) {
    interface.style_open(changes, .none);
};

/// Opens the style `changes` make of the one around. A `variant` of the theme is told by its place, so the look built
/// for it stands while the same one is opened again at this depth, in this scale, under the same styles, within a pass.
/// A pass builds them again, since what a presenter builds a look from may have loaded in between.
const Interface.style_open := fn(
    interface: *mut Interface($State, $presenter),
    changes: Slice(*StyleChange),
    variant: ?u64,
) {
    let depth := interface.state.look_depth;
    if depth == STYLE_DEPTH_MAX {
        interface.styles_over += 1;
        if interface.state.is_first_report(STYLE_DEPTH_MAX) {
            log.warn("styles nest deeper than the interface holds", .{ depth_max = STYLE_DEPTH_MAX });
        }
        return;
    }
    let around := interface.looks_keys[depth];
    let key := if let .some(place) := variant and around != 0 {
        hash.of_seeded((place, convert.bits(interface.state.scale)), around) | 1
    } else {
        0
    };
    if key != 0 and interface.looks_keys[depth + 1] == key {
        interface.state.look_depth = depth + 1;
        presenter.look_use(interface.surface_state, depth + 1);
        return;
    }
    interface.styles[depth + 1] = interface.styles[depth].with(changes);
    interface.look_open(depth + 1);
    interface.looks_keys[depth + 1] = key;
};

pub const Interface.style_pop := fn(interface: *mut Interface($State, $presenter))
requires interface.state.look_depth > 0
{
    if interface.styles_over > 0 {
        interface.styles_over -= 1;
        return;
    }
    interface.state.look_depth -= 1;
    presenter.look_use(interface.surface_state, interface.state.look_depth);
};

/// `children` in the variant `name` of the theme.
pub const Interface.styled := fn(
    interface: *mut Interface($State, $presenter),
    name: String,
    $children: fn(interface: *mut Interface(State, presenter)),
) {
    interface.style_push(name);
    children(interface);
    interface.style_pop();
};

const Interface.look_open := fn(interface: *mut Interface($State, $presenter), depth: u64) {
    interface.looks_keys[depth] = 0;
    interface.measure_generation += 1;
    let mut style := interface.styles[depth];
    // What a person asks for wins over any style.
    style.letter_spacing += interface.state.given.preferences.letter_spacing;
    let scale := interface.state.scale;
    interface.state.looks[depth] = presenter.look_build(interface.surface_state, depth, &style, scale);
    interface.state.look_depth = depth;
    presenter.look_use(interface.surface_state, depth);
};

// The pass.

/// One pass over `screen`: `.input` in the tick and `.draw` in the frame, with the same calls in both.
pub const Interface.show := fn(
    interface: *mut Interface($State, $presenter),
    pass: Pass,
    given: *Input,
    $screen: fn(interface: *mut Interface(State, presenter)),
) {
    interface.begin(pass, given);
    screen(interface);
    interface.end();
};

/// `show` in two halves, for a frame whose systems each add their part.
@trace("ui.begin")
pub const Interface.begin := fn(interface: *mut Interface($State, $presenter), pass: Pass, given: *Input)
requires interface.state.pass is .none and given.size.x > 0.0 and given.size.y > 0.0
{
    let mut seen := *given;
    seen.preferences.is_mirrored = seen.preferences.is_mirrored and presenter.can_mirror;
    if pass == .input {
        interface.is_composition_ended = false;
        interface.letters_again_drop(&mut seen);
    } else if interface.is_composition_ended {
        seen.composing = .{ text = "", start = 0, count = 0 };
    }
    interface.state.given = seen;
    interface.state.scale = core.scale_of(&interface.style, &seen);
    interface.styles[0] = interface.style;
    interface.styles_over = 0;
    // The looks of the pass before are built again, from whatever the presenter has loaded since.
    interface.looks_keys = .{};
    interface.look_open(0);
    interface.looks_keys[0] = 1;
    interface.state.begin(pass, &seen);
    interface.trap_first = .none;
    interface.carry_begin();
    if pass == .draw {
        interface.records.begin();
    }
};

@trace("ui.end")
pub const Interface.end := fn(interface: *mut Interface($State, $presenter)) {
    let is_input := interface.is_input();
    interface.carry_end();
    if not is_input {
        interface.listing.settle(interface.state.pass_serial);
    } else {
        interface.number.settle();
    }
    interface.state.end();
    if is_input {
        if not interface.state.given.is_pointer_down {
            interface.is_dragging = false;
            interface.picker_part = .none;
        }
        interface.typing_tell(interface.state.typing);
    }
    if live.IS_MEASURING {
        context.live.set(interface.object, NUMBER_WIDGETS, interface.state.widgets.count);
        context.live.add(interface.object, NUMBER_PASSES, 1);
    }
};

/// Opens, moves and closes the on-screen keyboard and the input method where the field has changed. A platform that
/// refuses still sends keys, so typing goes on.
const Interface.typing_tell := fn(interface: *mut Interface($State, $presenter), wanted: ?core.Typing) {
    let shown := interface.typing_shown;
    interface.typing_shown = wanted;
    let .some(view) := interface.state.given.view else {
        return;
    };
    let .some(typing) := wanted else {
        if shown is .some(_) {
            input.text_end();
        }
        return;
    };
    if let .some(before) := shown and before.id != typing.id and interface.state.given.composing.text.count > 0 {
        // What the last field left unfinished is not to land in this one.
        interface.composition_end();
    }
    let is_new := if let .some(before) := shown { before.id != typing.id or before.kind != typing.kind } else { true };
    let is_tapped := interface.is_typing_tapped;
    interface.is_typing_tapped = false;
    if (is_new or is_tapped) and let .error(problem) := input.text_begin(view, typing.kind, is_tapped) {
        log.warn("the platform opens no text input", .{ problem });
        return;
    }
    let area := typing.area;
    if let .error(problem) := input.text_area_set(view, .{ area.x, area.y, area.width, area.height }) {
        log.debug("the platform takes no text area", .{ problem });
    }
};

/// Drops what an input method has open. The next pass that types opens it anew.
pub const Interface.composition_end := fn(interface: *mut Interface($State, $presenter)) {
    if interface.state.given.view is .some(_) {
        input.text_end();
    }
    interface.typing_shown = .none;
    interface.is_composition_ended = true;
    interface.state.given.composing = .{ text = "", start = 0, count = 0 };
};

/// `composition_end` after what was open has been written into the text.
pub const Interface.composition_land := fn(interface: *mut Interface($State, $presenter)) {
    interface.letters_landed.set(interface.state.given.composing.text);
    interface.composition_end();
};

/// Leaves out the letters that `composition_land` wrote where the input method sends them once more. SDL 3.4.20, as its
/// source reads, only resets ibus and fcitx when text input stops, and a reset may commit what was open; that one does
/// is suspected and was not seen. Any key, press, letter or new composition since then ends the wait, so a person who
/// types the same again keeps it.
const Interface.letters_again_drop := fn(interface: *mut Interface($State, $presenter), given: *mut Input) {
    if interface.letters_landed.count == 0 {
        return;
    }
    let is_new := given.keys.count > 0 or given.is_pointer_pressed;
    let has_more := is_new or given.typed.count > 0 or given.composing.text.count > 0;
    if not is_new
        and given.typed.count > 0
        and let .letters(letters) := given.typed[0]
        and letters == interface.letters_landed.view() {
            given.typed = given.typed[1..];
        }
    if has_more {
        interface.letters_landed.clear();
    }
};

/// Ends what an input method has open and leaves its letters in the text, however the typing ends. False where there
/// were none, or none that may be shown.
const Interface.composition_keep := fn(
    interface: *mut Interface($State, $presenter),
    target: *mut edit.Target,
    is_masked: b8,
) -> b8 {
    let state := &mut interface.state;
    let composing := state.given.composing.text;
    if composing.count == 0 {
        return false;
    }
    if is_masked {
        interface.composition_end();
        return false;
    }
    let line := edit.one_line(composing);
    if line != "" {
        state.editor.selection_replace(target, line, .typed, true);
    }
    interface.composition_land();
    return line != "";
};

/// What the interface wants heard after a pass, for `engine/audio`, `.none` for silence.
pub const Sound := struct {
    asset: String;
    /// To vary the pitch by, so typing is not one note over and over.
    pitch_semitones: f32 = 0.0;
};

pub const Interface.sound_take := fn(interface: *mut Interface($State, $presenter)) -> ?Sound {
    let cue := interface.state.cue;
    interface.state.cue = .none;
    let sounds := &interface.style.sounds;
    if cue == .hover {
        let now := interface.state.given.now_seconds;
        if now < interface.state.cue_hover_seconds {
            return .none;
        }
        interface.state.cue_hover_seconds = now + f64.(sounds.hover_interval_seconds);
    }
    let asset := switch cue {
        case .none: { "" };
        case .hover: { sounds.hover };
        case .press: { sounds.press };
        case .type: { sounds.type };
        case .erase: { sounds.erase };
        case .activate: { sounds.activate };
        case .open: { sounds.open };
        case .close: { sounds.close };
        case .submit: { sounds.submit };
        case .refuse: { sounds.refuse };
    };
    if asset == "" {
        return .none;
    }
    return .some(.{ asset, pitch_semitones = if cue == .type { interface.style.type_pitch_semitones } else { 0.0 } });
};

// What a widget is built from. A widget of a program's own is these: `place`, `widget`, and where `is_drawn`, `draw`.

pub const Interface.is_input := fn(interface: *Interface($State, $presenter)) -> b8 {
    return interface.state.is_input();
};

/// Grows with every pass.
pub const Interface.pass := fn(interface: *Interface($State, $presenter)) -> u64 {
    return interface.state.pass_serial;
};

pub const Interface.look := fn(interface: *Interface($State, $presenter)) -> *present.Look {
    return interface.state.look();
};

pub const Interface.role := fn(interface: *Interface($State, $presenter)) -> TextRole {
    return interface.state.role();
};

/// Pixels to a unit.
pub const Interface.scale := fn(interface: *Interface($State, $presenter)) -> f32 {
    return interface.state.scale;
};

pub const Interface.pixels := fn(interface: *Interface($State, $presenter), units: f32) -> f32 {
    return interface.state.pixels(units);
};

pub const Interface.surface := fn(interface: *Interface($State, $presenter)) -> Rect {
    return .{ width = interface.state.given.size.x, height = interface.state.given.size.y };
};

/// What the docked panels left of the surface so far.
pub const Interface.undocked := fn(interface: *Interface($State, $presenter)) -> Rect {
    return interface.state.undocked;
};

/// Of a widget that is one line, higher where a finger is to hit it.
pub const Interface.item_height := fn(interface: *Interface($State, $presenter)) -> f32 {
    return interface.state.item_height();
};

pub const Interface.is_mirrored := fn(interface: *Interface($State, $presenter)) -> b8 {
    return interface.state.given.preferences.is_mirrored;
};

/// A mirrored widget is drawn from the other side, and the letters in it are not: where the pointer is to them.
pub const Interface.mirror_keep_x := fn(interface: *Interface($State, $presenter), x: f32, bounds: Rect) -> f32 {
    return if interface.is_mirrored() { bounds.x + bounds.far().x - x } else { x };
};

/// Room for the next widget, at least `minimum`, and across the container all of it where it `fills`.
pub const Interface.place := fn(interface: *mut Interface($State, $presenter), minimum: f32x2, fills: b8) -> Rect {
    let bounds := interface.state.place(.{}, minimum, fills);
    interface.record("", .place);
    return bounds;
};

/// Of the last widget or container.
pub const Interface.last_bounds := fn(interface: *Interface($State, $presenter)) -> Rect {
    return interface.state.last;
};

pub const Interface.id := fn(interface: *Interface($State, $presenter), label: String, site: meta.Location) -> u64 {
    return interface.state.id(label, site);
};

/// Registers what takes the focus and the presses. `is_sideways` keeps left and right for its own value. An id of 0 is
/// a pass with no more room, which has been logged, and then there is nothing to draw.
pub const Interface.widget := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    bounds: Rect,
    is_sideways: b8,
    site: meta.Location,
) -> WidgetState {
    let widget := interface.state.widget(label, bounds, is_sideways, site);
    if widget.id == 0 and interface.state.is_first_report(core.WIDGETS_MAX + 1) {
        log.warn(
            "more widgets in one pass than the interface holds",
            .{ label, file = site.file, line = site.line, widgets_max = core.WIDGETS_MAX },
        );
    }
    if not interface.is_input() {
        interface.records.named(&widget, label, bounds, site);
    }
    return widget;
};

/// This is the pass that draws, and some of `bounds` shows.
pub const Interface.is_drawn := fn(interface: *Interface($State, $presenter), bounds: Rect) -> b8 {
    let top := interface.state.top();
    if interface.is_input() or top.is_hidden {
        return false;
    }
    let look := interface.look();
    let reach := bounds.expanded((look.pop + look.depth + look.lift + look.shadow_blur + look.shadow_drop + 1.0));
    let shown := reach.intersection(top.clip);
    return shown.width > 0.0 and shown.height > 0.0;
};

/// Hands a finished widget to the presenter, in the clip and the layer of the open container.
pub const Interface.draw := fn(interface: *mut Interface($State, $presenter), widget: WidgetDraw) {
    let top := interface.state.top();
    let mut finished := widget;
    interface.draw_in(&mut finished, top.clip, top.layer);
};

/// Finishes `widget` in place with what the open container and the interface add to it, and hands it on.
const Interface.draw_in := fn(
    interface: *mut Interface($State, $presenter),
    widget: *mut WidgetDraw,
    clip: Rect,
    layer: s32,
) {
    let surface := interface.surface();
    if widget.role == .inherit {
        widget.role = interface.role();
    }
    widget.opacity *= interface.state.opacity(widget.state.id);
    widget.clip = clip;
    widget.is_unclipped = clip == surface;
    widget.layer = layer;
    widget.mirror = if interface.is_mirrored() { surface.width } else { 0.0 };
    widget.nesting = convert.exact(u32, interface.state.containers.count - 1);
    interface.records.drawn(widget);
    presenter.draw(interface.surface_state, widget);
};

/// Notes why the last placed thing is where it is, for `why`.
const Interface.record := fn(interface: *mut Interface($State, $presenter), label: String, kind: explain.Origin) {
    if live.IS_MEASURING and not interface.is_input() {
        interface.records.place(&interface.state, label, kind);
    }
};

pub const Interface.text_width := fn(
    interface: *mut Interface($State, $presenter),
    role: TextRole,
    label: String,
) -> f32 {
    return interface.measure_cached(role, present.label_shown(label), 0.0, .visible).x;
};

/// What of `label` is shown in `room`: all of it, or its beginning and an ellipsis. The width of all of it is the one
/// `text_width` keeps, so a label that fits is not measured twice.
pub const Interface.text_cut := fn(
    interface: *mut Interface($State, $presenter),
    role: TextRole,
    label: String,
    room: f32,
) -> String {
    if interface.text_width(role, label) <= room {
        return present.label_shown(label);
    }
    return present.text_cut(presenter, interface.surface_state, role, label, room);
};

/// What the presenter measures `content` at, kept for the rest of the pass or until a look is built: the same words
/// are measured by the row that places them, by the cut that fits them and by what draws them. A pass starts with
/// nothing kept, since what is measured with may have loaded since.
const Interface.measure_cached := fn(
    interface: *mut Interface($State, $presenter),
    role: TextRole,
    content: String,
    room: f32,
    overflow: Overflow,
) -> f32x2 {
    let how := (
        meta.enum_value(role),
        meta.enum_value(overflow),
        interface.state.look_depth,
        convert.bits(interface.state.scale),
        convert.bits(room),
    );
    let key := hash.of_seeded(content, hash.of(how)) | 1;
    let kept := &mut interface.measures[key % MEASURES_SLOTS];
    if kept.key == key and kept.generation == interface.measure_generation {
        return kept.size;
    }
    let size := presenter.measure(interface.surface_state, role, content, room, overflow);
    *kept = .{ key, size, generation = interface.measure_generation };
    return size;
};

/// Where the letter after the first `bytes` bytes of `words` begins. It reads `##` as text.
pub const Interface.text_advance := fn(
    interface: *mut Interface($State, $presenter),
    role: TextRole,
    words: String,
    bytes: u64,
) -> f32 {
    return presenter.advance(interface.surface_state, role, words, bytes);
};

/// How many leading bytes fit in `room`.
pub const Interface.text_fit := fn(
    interface: *mut Interface($State, $presenter),
    role: TextRole,
    words: String,
    room: f32,
) -> u64 {
    return presenter.fit(interface.surface_state, role, words, room);
};

/// A line of a field as it is shown, to ask the next three of.
pub const Interface.line := fn(
    interface: *mut Interface($State, $presenter),
    words: String,
    is_masked: b8 = false,
) -> edit.Line {
    return edit.line_of(words, is_masked, presenter.has_visual_order);
};

pub const Interface.line_width := fn(
    interface: *mut Interface($State, $presenter),
    role: TextRole,
    line: *edit.Line,
) -> f32 {
    return line.width(fn[interface, role](words, bytes) interface.text_advance(role, words, bytes));
};

/// From the start of the line to a caret at `offset`.
pub const Interface.line_caret_x := fn(
    interface: *mut Interface($State, $presenter),
    role: TextRole,
    line: *edit.Line,
    offset: u64,
) -> f32 {
    return line.caret_x(offset, fn[interface, role](words, bytes) interface.text_advance(role, words, bytes));
};

/// The offset whose caret is nearest to `x`.
pub const Interface.line_offset_at := fn(
    interface: *mut Interface($State, $presenter),
    role: TextRole,
    line: *edit.Line,
    x: f32,
) -> u64 {
    return line.offset_at(x, fn[interface, role](words, bytes) interface.text_advance(role, words, bytes));
};

/// The pieces a selected range is drawn in.
pub const Interface.line_spans := fn(
    interface: *mut Interface($State, $presenter),
    role: TextRole,
    line: *edit.Line,
    range: Range(u64),
) -> edit.Spans {
    return line.spans(range, fn[interface, role](words, bytes) interface.text_advance(role, words, bytes));
};

pub const Interface.clipboard_text := fn(interface: *mut Interface($State, $presenter)) -> String {
    return interface.state.given.clipboard_text();
};

pub const Interface.clipboard_text_set := fn(interface: *mut Interface($State, $presenter), words: String) -> b8 {
    return interface.state.given.clipboard_text_set(words);
};

/// The pointer where it reaches the open container, `.none` where something lies over it.
pub const Interface.pointer := fn(interface: *Interface($State, $presenter)) -> ?f32x2 {
    return interface.state.pointer_here();
};

pub const PointerEvents := struct {
    has_moved: b8;
    is_pressed: b8;
    is_down: b8;
    is_released: b8;
};

pub const Interface.pointer_events := fn(interface: *Interface($State, $presenter)) -> PointerEvents {
    let given := &interface.state.given;
    return .{
        has_moved = given.has_pointer_moved,
        is_pressed = given.is_pointer_pressed,
        is_down = given.is_pointer_down,
        is_released = given.is_pointer_released,
    };
};

/// Keeps the pointer from the scene behind `bounds`.
pub const Interface.claim := fn(interface: *mut Interface($State, $presenter), bounds: Rect) {
    interface.state.world_claim(bounds);
};

pub const Take := enum u8 {
    up;
    down;
    left;
    right;
    tab;
    confirm;
    cancel;
};

/// Whether it was pressed. Nothing after sees that press.
pub const Interface.press_take := fn(interface: *mut Interface($State, $presenter), press: Take) -> b8 {
    let state := &mut interface.state;
    let direction: ?Press = switch press {
        case .up: { .some(.up) };
        case .down: { .some(.down) };
        case .left: { .some(.left) };
        case .right: { .some(.right) };
        case .tab: { .some(.tab) };
        case .confirm, .cancel: { .none };
    };
    if let .some(way) := direction {
        let is_pressed := state.has_press(way);
        state.presses[meta.enum_value(way)] = false;
        return is_pressed;
    }
    let is_pressed := if press == .confirm { state.is_confirming } else { state.is_cancelling };
    if press == .confirm {
        state.is_confirming = false;
    } else {
        state.is_cancelling = false;
    }
    return is_pressed;
};

pub const Interface.focus := fn(interface: *Interface($State, $presenter)) -> u64 {
    return interface.state.focus;
};

pub const Interface.focus_set := fn(interface: *mut Interface($State, $presenter), id: u64) {
    interface.state.focus_set(id);
};

/// The keys go round among the widgets up to `focus_trap_end` while one of them has the focus.
pub const Interface.focus_trap_begin := fn(interface: *mut Interface($State, $presenter)) {
    interface.trap_first = .some(interface.state.widgets.count);
};

pub const Interface.focus_trap_end := fn(interface: *mut Interface($State, $presenter)) {
    let state := &mut interface.state;
    let .some(first) := interface.trap_first else {
        return;
    };
    interface.trap_first = .none;
    if let .some(found) := state.focus_found and found >= first {
        state.trap = first .. state.widgets.count;
    }
};

/// What the ids of the open container are hashed into. A row set apart by something else than its place, its record's
/// number, is `identity_set(ui.id_ordinal(around, number))`.
pub const Interface.identity := fn(interface: *Interface($State, $presenter)) -> u64 {
    return interface.state.top().scope_key;
};

pub const Interface.identity_set := fn(interface: *mut Interface($State, $presenter), key: u64) {
    interface.state.top().scope_key = key;
};

/// `children` with ids of their own under `key`, for what a loop makes.
pub const Interface.keyed := fn(
    interface: *mut Interface($State, $presenter),
    key: u64,
    $children: fn(interface: *mut Interface(State, presenter)),
) {
    let around := interface.identity();
    interface.identity_set(id_ordinal(around, key));
    children(interface);
    interface.identity_set(around);
};

// Asking.

/// Whether `units` fit across the safe part of the surface, for a layout that has a narrow form.
pub const Interface.can_fit := fn(interface: *Interface($State, $presenter), units: f32) -> b8 {
    return interface.state.safe.width >= interface.pixels(units);
};

/// What the open container may still grow to.
pub const Interface.room := fn(interface: *Interface($State, $presenter)) -> f32x2 {
    return interface.state.top().room;
};

/// Everything until `disabled_end` is shown and does nothing.
pub const Interface.disabled_begin := fn(interface: *mut Interface($State, $presenter)) {
    interface.state.disabled_depth += 1;
};

pub const Interface.disabled_end := fn(interface: *mut Interface($State, $presenter))
requires interface.state.disabled_depth > 0
{
    interface.state.disabled_depth -= 1;
};

pub const Interface.is_disabled := fn(interface: *Interface($State, $presenter)) -> b8 {
    return interface.state.disabled_depth > 0;
};

/// Shown and does nothing while `is_disabled`.
pub const Interface.disabled := fn(
    interface: *mut Interface($State, $presenter),
    is_disabled: b8,
    $children: fn(interface: *mut Interface(State, presenter)),
) {
    interface.state.disabled_depth += if is_disabled { 1 } else { 0 };
    children(interface);
    interface.state.disabled_depth -= if is_disabled { 1 } else { 0 };
};

/// Escape or its like was pressed and nothing in the interface had a use for it.
pub const Interface.is_cancelled := fn(interface: *Interface($State, $presenter)) -> b8 {
    return interface.state.is_cancelling;
};

/// Return ended the typing in the last field.
pub const Interface.is_submitted := fn(interface: *Interface($State, $presenter)) -> b8 {
    return interface.state.is_submitted;
};

/// Escape ended the typing in the last field.
pub const Interface.is_escaped := fn(interface: *Interface($State, $presenter)) -> b8 {
    return interface.state.is_escaped;
};

/// The keys are letters now, so none of them is a shortcut.
pub const Interface.is_typing := fn(interface: *Interface($State, $presenter)) -> b8 {
    return interface.state.editor.owner != 0;
};

/// The interface has the pointer, so a click is none on the scene behind.
pub const Interface.has_pointer := fn(interface: *Interface($State, $presenter)) -> b8 {
    return if let .some(point) := interface.state.pointer { interface.state.has_pointer_at(point) } else { false };
};

/// Whether an event is the interface's and no game's: a press or a notch over it. A release and a move are everybody's,
/// or a drag begun on the scene and let go over a panel would never end.
pub const Interface.claims := fn(interface: *Interface($State, $presenter), happened: *app_event.Event) -> b8 {
    return switch happened.kind {
        case .mouse_down(press): { interface.state.has_pointer_at(interface.state.unmirrored(press.position)) };
        case .mouse_wheel(wheel): { interface.state.has_pointer_at(interface.state.unmirrored(wheel.position)) };
        case _: { false };
    };
};

/// Handles every key, letter, press and notch, for a screen that has the game behind it stand still.
pub const modal_event := fn(happened: *mut app_event.Event) -> b8 {
    let is_input := switch happened.kind {
        case .key_down(_), .key_up(_), .text_typed(_), .text_composed(_): { true };
        case .mouse_down(_), .mouse_up(_), .mouse_wheel(_): { true };
        case _: { false };
    };
    happened.is_handled = happened.is_handled or is_input;
    return is_input;
};

pub const Interface.focus_reset := fn(interface: *mut Interface($State, $presenter)) {
    interface.state.focus_reset();
    interface.is_dragging = false;
};

/// Ends the typing, as a press beside the field does. A field that waits for the end, as one for a number, takes what
/// was typed in the next input pass.
pub const Interface.typing_end := fn(interface: *mut Interface($State, $presenter)) {
    interface.state.typing_end();
};

/// The first widget of the panel `name` gets the focus as soon as there is one.
pub const Interface.focus_first := fn(interface: *mut Interface($State, $presenter), name: String) {
    interface.state.focus_first = id_named(core.ROOT_KEY, name);
};

/// Whether `widget` would take a press where the pointer was in the last input pass, which one under a dialog, a list or a
/// window does not. For a program that presses it next: its window comes to the front, so the press is not spent on that.
pub const Interface.pointed_take := fn(interface: *mut Interface($State, $presenter), widget: u64) -> b8 {
    return interface.state.pointed_take(widget);
};

/// The widget the pointer is pressed on.
pub const Interface.active := fn(interface: *Interface($State, $presenter)) -> ?u64 {
    return if interface.state.active != 0 { .some(interface.state.active) } else { .none };
};

/// Where the top level panel `name` stands, `.none` before it was laid out.
pub const Interface.panel_bounds := fn(interface: *Interface($State, $presenter), name: String) -> ?Rect {
    let index := interface.state.panel_find(id_named(core.ROOT_KEY, name))?;
    let panel := &interface.state.panels[index];
    return if panel.is_top and panel.is_measured { .some(panel.bounds) } else { .none };
};

/// Of the open container.
pub const Interface.panel_bounds := fn(interface: *Interface($State, $presenter)) -> Rect {
    return interface.state.top().bounds;
};

/// What the panel `id` that is about to be opened here measured in the last pass, `.none` in its first.
pub const Interface.panel_last := fn(
    interface: *Interface($State, $presenter),
    id: String,
    site: meta.Location,
) -> ?Rect {
    let state := &interface.state;
    let key := state.panel_key(id, site);
    let panel := &state.panels[state.panel_find(key)?];
    if not panel.is_measured or panel.pass + 2 < state.pass_serial {
        return .none;
    }
    return .some(.{ x = panel.bounds.x, y = panel.bounds.y, width = panel.size.x, height = panel.size.y });
};

/// What every docked panel left, of the last pass, for a scene that is drawn beside them.
pub const Interface.dock_space := fn(interface: *Interface($State, $presenter)) -> Rect {
    return interface.state.dock_space;
};

pub const Interface.why := fn(interface: *Interface($State, $presenter), point: f32x2) -> ?*explain.Record {
    return interface.records.at(point);
};

/// Why the widget or panel labelled `label` has its size, its place and its state, from the last draw pass.
/// `f"{record}"` says it in words. Only builds that measure keep it.
pub const Interface.why := fn(interface: *Interface($State, $presenter), label: String) -> ?*explain.Record {
    return interface.records.find(label);
};

/// What a tool panel beside `point` on the scene is laid out by.
pub const Beside := struct {
    /// In pixels of the surface.
    point: f32x2;
    gap: f32 = 0.0;
    /// Of the height of the surface, kept free at the top: the panel goes under the point instead.
    top_reserved_share: f32 = 0.0;
    is_clamped: b8 = true;
};

/// `base` anchored so that the panel `name` stands over `beside.point`, or under it where there is no room.
pub const Interface.panel_beside := fn(
    interface: *Interface($State, $presenter),
    name: String,
    beside: Beside,
    base: Panel,
) -> Panel {
    let state := &interface.state;
    let last := interface.panel_bounds(name).or(.{});
    let area := if state.pass is .some(_) { state.undocked } else { state.dock_space };
    let gap := beside.gap * state.scale;
    let size: f32x2 = .{ last.width, last.height };
    let near: f32x2 = .{ area.x, area.y };
    let far: f32x2 = .{ area.far().x - size.x, area.far().y - size.y };
    let top := math.max(near.y, beside.top_reserved_share * state.given.size.y);
    let above := beside.point.y - gap - size.y;
    let mut corner: f32x2 = .{ beside.point.x - size.x * 0.5, if above >= top { above } else { beside.point.y + gap } };
    if beside.is_clamped {
        corner.x = math.clamp(corner.x, near.x ..= math.max(far.x, near.x));
        corner.y = math.clamp(corner.y, top ..= math.max(far.y, top));
    }
    // From the nearer corner, so one at the right edge grows into the surface and not off it.
    let is_right := corner.x + size.x * 0.5 > area.center().x;
    let is_low := corner.y + size.y * 0.5 > area.center().y;
    let mut panel := base;
    panel.anchor = if is_low {
        if is_right { .bottom_right } else { .bottom_left }
    } else if is_right {
        .top_right
    } else {
        .top_left
    };
    panel.offset = .{
        if is_right { far.x - corner.x } else { corner.x - near.x },
        if is_low { far.y - corner.y } else { corner.y - near.y },
    };
    panel.offset = panel.offset / state.scale;
    panel.offset_share = .{ 0.0, 0.0 };
    return panel;
};

/// What of an interface is worth keeping over a restart of the program or between two requests of a page, for
/// `engine/settings`, a crash report or a cookie. It is `Plain`, R-331, so its bytes are the value and hold nothing but
/// what is named here. What is typed is never in it, since it may be a secret.
pub const Session := struct {
    focus: u64 = 0;
    open: u64 = 0;
    /// What gets the focus back from the innermost dialog or popover, 0 where neither is open.
    opener: u64 = 0;
    /// The window in front of the others.
    front: u64 = 0;
    /// The calendar that is open, 0 for none, and a day of the month it shows, `time.Date.days`.
    calendar: u64 = 0;
    calendar_day: s64 = 0;
    /// How many menus of a bar hang open, the first of them `open`, and the items the others hang from.
    menu_depth: u64 = 0;
    menu_items: u64[MENU_ITEMS_MAX] = .{};
    scrolls: ScrollKept[SESSION_SCROLLS_MAX] = .{};
    toasts: ToastKept[TOASTS_MAX] = .{};
};

/// A panel of 0 is none.
pub const ScrollKept := struct {
    panel: u64 = 0;
    scroll: f32x2 = .{ 0.0, 0.0 };
    /// Of a list, down, in whole pixels.
    scrolled: s64 = 0;
    /// 1 where the person scrolled away from the end the list follows.
    has_left_end: u64 = 0;
};

/// One without words is none.
pub const ToastKept := struct {
    words: u8[TOAST_BYTES_MAX] = .{};
    count: u32 = 0;
    /// An age and no time, since the clock may start anew.
    age_seconds: f32 = 0.0;
};

pub const Interface.session := fn(interface: *Interface($State, $presenter)) -> Session {
    let state := &interface.state;
    let mut session: Session = .{
        focus = state.focus,
        open = state.open,
        opener = interface.opener_innermost(),
        calendar = interface.date.key,
        calendar_day = interface.date.month.days(),
    };
    if interface.menu.depth > 0 and interface.menu.path[0] == state.open {
        session.menu_depth = interface.menu.depth;
        for index in 0 .. MENU_ITEMS_MAX {
            session.menu_items[index] = interface.menu.path[index + 1];
        }
    }
    for index in 0 .. interface.toasts.count {
        let toast := &interface.toasts[index];
        let words := toast.words.view().bytes();
        let kept := &mut session.toasts[index];
        for place in 0 .. words.count {
            kept.words[place] = words[place];
        }
        kept.count = convert.exact(u32, words.count);
        kept.age_seconds = convert.saturate(f32, state.given.now_seconds - toast.born_seconds);
    }
    let mut count: u64 = 0;
    let mut order: u64 = 0;
    for index in 0 .. core.PANELS_MAX {
        let panel := &state.panels[index];
        if state.panel_ids[index] == 0 {
            continue;
        }
        if panel.is_top and panel.is_raisable and not panel.is_modal and panel.order > order {
            order = panel.order;
            session.front = panel.id;
        }
        let is_moved := panel.scroll.x != 0.0 or panel.scroll.y != 0.0 or panel.scrolled != 0 or panel.has_left_end;
        if not is_moved or count == SESSION_SCROLLS_MAX {
            continue;
        }
        session.scrolls[count] = .{
            panel = panel.id,
            scroll = panel.scroll,
            scrolled = panel.scrolled,
            has_left_end = if panel.has_left_end { 1 } else { 0 },
        };
        count += 1;
    }
    return session;
};

/// What the innermost popover, or else the dialog in front, gives the focus back to.
const Interface.opener_innermost := fn(interface: *Interface($State, $presenter)) -> u64 {
    let mut opener: u64 = 0;
    let mut order: u64 = 0;
    for panel in &interface.state.panels {
        if panel.is_dialog_open and panel.order >= order {
            opener = panel.opener;
            order = panel.order;
        }
    }
    for popover in &interface.popovers.levels {
        if popover.key != 0 {
            opener = popover.opener;
        }
    }
    return opener;
};

/// Gives the interface to whoever the session is of. Nothing of who used it before is left: not what they typed, nor
/// what they had open, folded, picked up or coloured. A pass for the new one comes next, before any of their input is
/// replayed, so that the interface stands as they saw it.
///
/// Any bytes are taken: a session from elsewhere may name what is not there, and what is no value is left out.
pub const Interface.session_restore := fn(interface: *mut Interface($State, $presenter), session: *Session)
requires interface.state.pass is .none
{
    interface.state.visitor_forget();
    // The same way as the state: from the defaults, but for what is the program's.
    *interface = .{
        surface_state = interface.surface_state,
        state = interface.state,
        style = interface.style,
        variants = interface.variants,
        styles = interface.styles,
        listing = interface.listing,
        typing_shown = interface.typing_shown,
        object = interface.object,
    };
    let state := &mut interface.state;
    state.focus = session.focus;
    state.open_set(session.open, session.focus);
    // Somebody new has none of the three, and a dialog they are greeted with takes the focus.
    if session.focus != 0 or session.front != 0 or session.opener != 0 {
        state.returning = .some(.{ opener = session.opener });
    }
    if session.front != 0 and let .some(index) := state.panel_claim(session.front) {
        // Every other is placed below this number in the first pass, and raised above it later.
        state.raises = core.PANELS_MAX + 1;
        state.panels[index].order = state.raises;
        state.panels[index].pass = state.pass_serial;
    }
    if session.calendar != 0 and let .some(month) := calendar_month_read(session.calendar_day) {
        interface.date = .{ key = session.calendar, month };
    }
    if session.menu_depth > 0 and session.menu_depth <= menus.DEPTH_MAX {
        interface.menu.depth = session.menu_depth;
        interface.menu.path[0] = session.open;
        for index in 0 .. MENU_ITEMS_MAX {
            interface.menu.path[index + 1] = session.menu_items[index];
        }
    }
    for kept in &session.toasts {
        let count := math.min(u64.(kept.count), TOAST_BYTES_MAX);
        let words := text.from_utf8(kept.words[..count]).or("");
        if words == "" or not math.is_finite(kept.age_seconds) {
            continue;
        }
        let mut toast: Toast = .{ born_seconds = state.given.now_seconds - f64.(math.max(kept.age_seconds, 0.0)) };
        toast.words.set(words);
        core.push(&mut interface.toasts, toast);
    }
    for kept in &session.scrolls {
        if kept.panel == 0 or not math.is_finite(kept.scroll.x) or not math.is_finite(kept.scroll.y) {
            continue;
        }
        let claimed := state.panel_claim(kept.panel);
        if claimed is .none {
            log.warn("a session has more scroll places than there is room for", .{ panels_max = core.PANELS_MAX });
            break;
        }
        if let .some(index) := claimed {
            state.panels[index].scroll = kept.scroll;
            state.panels[index].scrolled = math.clamp(kept.scrolled, 0 ..= core.LIST_END);
            state.panels[index].has_left_end = kept.has_left_end != 0;
            // As if it had just been declared, so that the next one does not take its slot.
            state.panels[index].pass = state.pass_serial;
        }
    }
};

const calendar_month_read := fn(day: s64) -> ?time.Date {
    let earliest: time.Date = .{ year = 0 };
    let latest: time.Date = .{ year = time.YEAR_MAX, month = 12, day = 31 };
    return if day >= earliest.days() and day <= latest.days() { .some(time.Date.from_days(day)) } else { .none };
};

// Containers.

/// Opens a container; `panel_end` closes it only where this is true. `panel` is the same around its children.
@trace("ui.panel")
pub const Interface.panel_begin := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    options: Panel = .{},
    site: meta.Location = meta.caller(),
) -> b8 {
    return interface.container_begin(id, options, .none, site);
};

pub const Interface.panel := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    options: Panel,
    $children: fn(interface: *mut Interface(State, presenter)),
    site: meta.Location = meta.caller(),
) {
    if interface.panel_begin(id, options, site) {
        children(interface);
        interface.panel_end();
    }
};

/// A container over everything, at `bounds`, whose lengths of 0 are the panel's own. `panel_end` closes it. With
/// `above` it opens upwards from there where there is more room.
pub const Interface.float_begin := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    options: Panel,
    bounds: Rect,
    site: meta.Location,
    above: f32 = 0.0,
) -> b8 {
    return interface.container_begin(id, options, .some(.{ bounds, above }), site);
};

const Interface.container_begin := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    options: Panel,
    float: ?core.Floating,
    site: meta.Location,
) -> b8 {
    let state := &mut interface.state;
    let is_top := float is .none and state.containers.count == 1;
    let mut opening: core.Opening = .{ options, float };
    let zoom := math.max(math.round(options.scale * core.ZOOM_STEPS), 1.0) / core.ZOOM_STEPS;
    let is_zoomed := is_top and options.dock == .none and zoom != 1.0 and state.look_depth < STYLE_DEPTH_MAX;
    let parent_clip := if float is .some(_) { state.containers[0].clip } else { state.top().clip };
    if is_zoomed {
        opening.scale_outer = .some(state.scale);
        state.scale *= zoom;
        interface.styles[state.look_depth + 1] = interface.styles[state.look_depth];
        interface.look_open(state.look_depth + 1);
    }
    if options.title != "" {
        opening.title_width = math.ceil(interface.text_width(.title, options.title));
    }
    if not state.panel_begin(id, &opening, site) {
        interface.zoom_end(opening.scale_outer);
        return false;
    }
    interface.record(if id != "" { id } else { options.title }, .panel);
    if not options.is_frameless and interface.is_drawn(state.top().bounds) {
        let container := state.top();
        let mut frame: WidgetDraw = .{
            content = .panel(
                .{
                    options = &options,
                    title_width = opening.title_width,
                    inset = container.before,
                    bar = if options.title != "" { interface.look().title_bar } else { 0.0 },
                    title_room = options.title_room,
                    is_floating = float is .some(_) or is_top,
                },
            ),
            bounds = container.bounds,
            label = present.label_shown(options.title),
        };
        interface.draw_in(&mut frame, parent_clip, container.layer);
    }
    return true;
};

const Interface.zoom_end := fn(interface: *mut Interface($State, $presenter), scale_outer: ?f32) {
    if let .some(scale) := scale_outer {
        interface.state.scale = scale;
        interface.style_pop();
    }
};

pub const Interface.panel_end := fn(interface: *mut Interface($State, $presenter)) {
    let state := &mut interface.state;
    let closed := state.top();
    let scale_outer := closed.scale_outer;
    if not interface.is_input() and not closed.is_hidden {
        let around := if closed.is_floating {
            state.containers[0].clip
        } else {
            state.containers[state.containers.count - 2].clip
        };
        for axis in u64.(0) .. 2 {
            if not closed.is_scrolling[axis] {
                continue;
            }
            let bar := state.bar(closed, axis);
            let mut thumb: WidgetDraw = .{
                content = .scrollbar(.{ strip = bar.strip, axis = if axis == 0 { .across } else { .down } }),
                bounds = bar.thumb,
                state = .{ is_held = bar.is_held, focus = if bar.is_held { 1.0 } else { 0.0 } },
            };
            interface.draw_in(&mut thumb, around, closed.layer);
        }
    }
    state.panel_end();
    interface.zoom_end(scale_outer);
};

/// How large the next child is along its container, instead of what its container says.
pub const Interface.size_next := fn(interface: *mut Interface($State, $presenter), size: Size) {
    interface.state.size_next = .some(size);
};

/// Empty room, in units. A width of 0 is the whole row's.
pub const Interface.space := fn(interface: *mut Interface($State, $presenter), width: f32, height: f32) -> Rect {
    return interface.place(.{ interface.pixels(width), interface.pixels(height) }, width <= 0.0);
};

/// The rest of a flow goes on the next line.
pub const Interface.line_break := fn(interface: *mut Interface($State, $presenter)) {
    let spacing := interface.look().spacing;
    let top := interface.state.top();
    if top.options.direction == .flow and top.count > top.line_first {
        top.line_break(spacing);
    }
};

/// What of the open container shows, for a widget that draws only that part of itself.
pub const Interface.view := fn(interface: *Interface($State, $presenter)) -> Rect {
    return interface.state.top().view;
};

/// Scrolls the containers around until `bounds` shows.
pub const Interface.scroll_to := fn(interface: *mut Interface($State, $presenter), bounds: Rect) {
    interface.state.reveal(bounds);
};

/// The panel `id` inside the open one stands at its end from the next pass on.
pub const Interface.scroll_to_end := fn(interface: *mut Interface($State, $presenter), id: String) {
    let state := &mut interface.state;
    if let .some(index) := state.panel_find(id_named(state.top().scope_key, id)) {
        let panel := &mut state.panels[index];
        // Past the end, which the end of the panel clamps.
        panel.scroll = math.max(panel.content - panel.content_room, 0.0);
        panel.scrolled = core.LIST_END;
    }
};

pub const Fill := struct {
    content: f32;
    room: f32;
};

/// How high the content of the panel around everything was and how much it may be, for a list that takes what is left.
pub const Interface.root_fill := fn(interface: *Interface($State, $presenter)) -> ?Fill {
    let state := &interface.state;
    let index := state.top().root_panel?;
    if not state.panels[index].is_measured {
        return .none;
    }
    for container in state.containers.view() {
        if container.panel == .some(index) {
            return .some(.{ content = state.panels[index].content.y, room = container.room.y });
        }
    }
    return .none;
};

/// Dims everything declared before it.
pub const Interface.scrim := fn(interface: *mut Interface($State, $presenter)) {
    if not interface.is_input() {
        interface.draw(.{ content = .scrim, bounds = interface.surface() });
    }
};

/// The ground of the whole surface, where the style has one.
pub const Interface.page := fn(interface: *mut Interface($State, $presenter)) {
    if not interface.is_input() and interface.look().style.page != "" {
        interface.draw(.{ content = .page, bounds = interface.surface() });
    }
};

/// Everything until `opacity_end` is drawn at `opacity` of what it is.
pub const Interface.opacity_begin := fn(interface: *mut Interface($State, $presenter), opacity: f32)
requires interface.state.opacities.count < core.OPACITY_DEPTH_MAX
{
    let state := &mut interface.state;
    let around := if state.opacities.count > 0 { state.opacities[state.opacities.count - 1] } else { 1.0 };
    core.push(&mut state.opacities, around * math.clamp(opacity, 0.0 ..= 1.0));
};

pub const Interface.opacity_end := fn(interface: *mut Interface($State, $presenter))
requires interface.state.opacities.count > 0
{
    interface.state.opacities.truncate(interface.state.opacities.count - 1);
};

pub const Interface.opacity := fn(
    interface: *mut Interface($State, $presenter),
    opacity: f32,
    $children: fn(interface: *mut Interface(State, presenter)),
) {
    interface.opacity_begin(opacity);
    children(interface);
    interface.opacity_end();
};

const rule := fn(interface: *mut Interface($State, $presenter)) {
    let bounds := interface.space(0.0, interface.look().style.rule);
    if interface.is_drawn(bounds) {
        interface.draw(.{ content = .rule, bounds, color = interface.look().style.line });
    }
};

/// A framed panel with a caption over a rule.
pub const Interface.card := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    title: String,
    subtitle: String,
    $children: fn(interface: *mut Interface(State, presenter)),
    site: meta.Location = meta.caller(),
) {
    if not interface.panel_begin(id, .{}, site) {
        return;
    }
    if title != "" and interface.panel_begin("title", .{ role = .small, is_frameless = true }) {
        interface.header(title, true);
        interface.panel_end();
    }
    if subtitle != "" and interface.panel_begin("subtitle", .{ role = .small, is_frameless = true }) {
        interface.label(subtitle, interface.look().style.text_dim);
        interface.panel_end();
    }
    rule(interface);
    children(interface);
    interface.panel_end();
};

/// A line that folds what is under it away. The flag is the program's.
pub const Interface.section := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    is_open: *mut b8,
    $children: fn(interface: *mut Interface(State, presenter)),
    site: meta.Location = meta.caller(),
) {
    let look := interface.look();
    let role := interface.role();
    let chrome := look.padding * 3.0 + look.line_height(role);
    let row := interface.row_place(label, chrome);
    let widget := interface.widget(label, row, false, site);
    if widget.is_activated {
        let was_open := *is_open;
        *is_open = not was_open;
        interface.state.cue_set(if was_open { .close } else { .open });
    }
    if widget.id != 0 and interface.is_drawn(row) {
        interface.draw(
            .{
                content = .section(.{ mark = if *is_open { .expanded } else { .collapsed } }),
                bounds = row,
                state = widget,
                label = interface.text_cut(role, label, row.width - chrome),
            },
        );
    }
    // In by the padding, so the fold reads as holding what is under it.
    let body: Panel = .{ padding = .some(look.style.padding), is_frameless = true };
    if *is_open and interface.panel_begin(label, body, site) {
        children(interface);
        interface.panel_end();
    }
};

/// A section of a set of which one is open at most: `open` is its number, or none.
pub const Interface.accordion := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    index: u64,
    open: *mut ?u64,
    $children: fn(interface: *mut Interface(State, presenter)),
    site: meta.Location = meta.caller(),
) {
    let was_open := *open == .some(index);
    let mut is_open := was_open;
    interface.section(label, &mut is_open, children, site);
    if is_open != was_open {
        *open = if is_open { .some(index) } else { .none };
    }
};

/// Of a line that is a label, `chrome` beside it and as high as an item.
const Interface.row_place := fn(interface: *mut Interface($State, $presenter), label: String, chrome: f32) -> Rect {
    let width := math.ceil(interface.text_width(interface.role(), label));
    return interface.place(.{ width + chrome, interface.item_height() }, true);
};

// Windows.

pub const Window := struct {
    title: String;
    panel: Panel = .{};
    can_close: b8 = true;
    can_collapse: b8 = false;
    can_resize: b8 = false;
    /// Behind a button at the left of the title bar.
    menu: Slice(*String) = .{};
};

/// The program's, to keep and to save: a layout loaded from a file is where the window goes.
pub const WindowState := struct {
    is_open: b8 = true;
    is_collapsed: b8 = false;
    /// In units, 0 for what the panel asks for.
    size: f32x2 = .{ 0.0, 0.0 };
    /// From where the panel is anchored.
    offset: f32x2 = .{ 0.0, 0.0 };
    /// What was picked from the menu in this pass.
    menu_picked: ?u64 = .none;
};

pub const Interface.window := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    options: Window,
    state: *mut WindowState,
    $children: fn(interface: *mut Interface(State, presenter)),
    site: meta.Location = meta.caller(),
) {
    if interface.window_begin(id, options, state, site) {
        children(interface);
        interface.window_end();
    }
};

pub const Interface.window_begin := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    options: Window,
    window_state: *mut WindowState,
    site: meta.Location = meta.caller(),
) -> b8
requires options.title != "" and interface.state.containers.count == 1
{
    window_state.menu_picked = .none;
    if not window_state.is_open {
        return false;
    }
    let state := &mut interface.state;
    let side := interface.look().title_bar;
    let mut panel := options.panel;
    panel.title = options.title;
    panel.is_draggable = true;
    if options.can_resize and window_state.size.x > 0.0 {
        panel.width = fixed(window_state.size.x);
    }
    if options.can_resize and window_state.size.y > 0.0 {
        panel.height = fixed(window_state.size.y);
    }
    if window_state.is_collapsed {
        panel.height = fit();
    }
    let has_menu := options.menu.count > 0;
    let closers := (if options.can_close { side } else { 0.0 }) + (if options.can_collapse { side } else { 0.0 });
    panel.title_room = .{ if has_menu { side } else { 0.0 }, closers };

    // An offset the program wrote since the last pass is where the window goes.
    if let .some(index) := state.panel_claim(id_named(core.ROOT_KEY, id)) {
        let placed := &mut state.panels[index];
        let is_place := math.is_finite(window_state.offset.x) and math.is_finite(window_state.offset.y);
        if is_place and window_state.offset != placed.drag_reported {
            placed.drag = window_state.offset * state.scale;
        }
    }
    if not interface.panel_begin(id, panel, site) {
        return false;
    }
    let .some(index) := state.top().panel else {
        return true;
    };
    window_state.offset = state.panels[index].drag / state.scale;
    state.panels[index].drag_reported = window_state.offset;
    let bounds := state.top().bounds;
    state.panels[index].height = bounds.height;

    // The bar and the grip are outside the part a scrolling window cuts its content to.
    let inner := state.top().clip;
    state.top().clip = state.containers[0].clip;
    interface.window_chrome(&options, window_state, index);
    state.top().clip = inner;

    // After the chevron, so the next pass, the first that can have another height, keeps the title bar still.
    let folding := &mut state.panels[index];
    if folding.is_folded != window_state.is_collapsed {
        folding.is_folded = window_state.is_collapsed;
        // One that was folded when the session was taken is where it belongs.
        if state.returning is .none {
            folding.folded_from = .some(folding.height);
        }
    }
    if not window_state.is_open or window_state.is_collapsed {
        interface.panel_end();
        return false;
    }
    interface.has_grip = options.can_resize;
    return true;
};

const Interface.window_chrome := fn(
    interface: *mut Interface($State, $presenter),
    options: *Window,
    window_state: *mut WindowState,
    index: u64,
    site: meta.Location = meta.caller(),
) {
    let state := &mut interface.state;
    let side := interface.look().title_bar;
    let container := *state.top();
    let bounds := container.bounds;
    let bar_y := bounds.y + container.before.y;
    let mut right := bounds.far().x - container.after.x;
    // Placed from the right and declared from the left, so tab walks the bar the way it reads.
    let close: Rect = .{ x = right - side, y = bar_y, width = side, height = side };
    right -= if options.can_close { side } else { 0.0 };
    let collapse: Rect = .{ x = right - side, y = bar_y, width = side, height = side };

    if options.menu.count > 0 {
        let button: Rect = .{ x = bounds.x + container.before.x, y = bar_y, width = side, height = side };
        let key := id_named(container.scope_key, "menu");
        let was_open := state.open == key;
        if interface.chrome_button("menu", button, .menu, site) {
            state.open_set(if was_open { 0 } else { key }, state.widget_last);
        }
        if was_open {
            state.is_open_seen = true;
            let mut picked: u64 = 0;
            if interface.choice_list("menu", options.menu, &mut picked, .{ trigger = button, is_marked = false }) {
                window_state.menu_picked = .some(picked);
                state.open_close(true);
            }
            interface.open_dismiss(button);
        }
    }
    if options.can_collapse {
        let mark: Mark = if window_state.is_collapsed { .collapsed } else { .expanded };
        if interface.chrome_button("collapse", collapse, mark, site) {
            window_state.is_collapsed = not window_state.is_collapsed;
            state.cue_set(if window_state.is_collapsed { .close } else { .open });
        }
    }
    if options.can_close and interface.chrome_button("close", close, .close, site) {
        window_state.is_open = false;
        state.cue_set(.close);
    }
    if options.can_resize and not window_state.is_collapsed {
        let length := interface.pixels(GRIP);
        let grip: Rect = .{ x = bounds.far().x - length, y = bounds.far().y - length, width = length, height = length };
        interface.window_resize(window_state, index, bounds, grip);
        if interface.is_drawn(grip) {
            interface.draw(.{ content = .grip(.{ mark = .grip }), bounds = grip });
        }
    }
};

pub const Interface.window_end := fn(interface: *mut Interface($State, $presenter))
requires interface.state.containers.count == 2
{
    // The grip lies inside the padding, and what it takes beyond that and a gap is kept free of the last widget.
    if interface.has_grip {
        let look := interface.look();
        interface.has_grip = false;
        _ = interface.space(0.0, math.max(GRIP - (look.padding + look.spacing) / interface.scale(), 1.0));
    }
    interface.panel_end();
};

const Interface.window_resize := fn(
    interface: *mut Interface($State, $presenter),
    window_state: *mut WindowState,
    index: u64,
    bounds: Rect,
    grip: Rect,
) {
    let state := &mut interface.state;
    if not interface.is_input() {
        return;
    }
    let .some(point) := state.pointer else {
        return;
    };
    let key := state.panels[index].id;
    let is_reached := if let .some(here) := state.pointer_here() { grip.contains(here) } else { false };
    if state.given.is_pointer_pressed and state.resize_panel == 0 and is_reached {
        state.resize_panel = key;
        state.resize_grip = point;
        if window_state.size.x <= 0.0 {
            window_state.size.x = bounds.width / state.scale;
        }
        if window_state.size.y <= 0.0 {
            window_state.size.y = bounds.height / state.scale;
        }
        // One press does not drag it too.
        state.is_drag_started = false;
        state.drag_panel = 0;
    }
    if state.resize_panel != key {
        return;
    }
    // By how far the pointer moved. An anchor at the right or the bottom moves the corner the size is measured from,
    // and a size read off the pointer's place would run away.
    let before := window_state.size;
    window_state.size = math.max(before + (point - state.resize_grip) / state.scale, WINDOW_MINIMUM);
    state.resize_grip = point;
    // The anchor moves the panel by its share of the change, which is taken back, so the corner stays under the
    // pointer.
    let anchor := u64.(meta.enum_value(state.top().options.anchor));
    let share: f32x2 = .{ convert.round_nearest(f32, anchor % 3) * 0.5, convert.round_nearest(f32, anchor / 3) * 0.5 };
    state.panels[index].drag = state.panels[index].drag + (window_state.size - before) * state.scale * share;
};

/// A square button that is a sign, in room its container already has.
const Interface.chrome_button := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    bounds: Rect,
    mark: Mark,
    site: meta.Location,
) -> b8 {
    let widget := interface.widget(label, bounds, false, site);
    if widget.id != 0 and interface.is_drawn(bounds) {
        // Its ground only once there is something to see, so a quiet title bar is a title and three signs.
        interface.draw(
            .{
                content = .chrome(.{ mark, has_body = widget.is_focused or widget.is_held }),
                bounds,
                state = widget,
                label = present.label_shown(label),
            },
        );
    }
    return widget.is_activated;
};

// Splits.

pub const Split := struct {
    /// `.row` puts the panes side by side, `.column` one over the other.
    direction: Direction = .row;
    width: Size = .{ kind = .grow, value = 1.0 };
    height: Size = .{ kind = .grow, value = 1.0 };
    pane_minimum: f32 = SPLIT_PANE_MINIMUM;
};

/// Two panes and a divider the person moves. `share` is the first one's and the program's to keep.
pub const Interface.split := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    options: Split,
    share: *mut f32,
    $first: fn(interface: *mut Interface(State, presenter)),
    $second: fn(interface: *mut Interface(State, presenter)),
    site: meta.Location = meta.caller(),
)
requires (options.direction == .row or options.direction == .column)
{
    let outer: Panel = .{
        direction = options.direction,
        width = options.width,
        height = options.height,
        gap = .some(0.0),
        is_frameless = true,
    };
    if not interface.panel_begin(id, outer, site) {
        return;
    }
    let minimum := interface.pixels(options.pane_minimum);
    // 0 is a split nobody has moved yet, and a surface that shrank may have left it past a minimum.
    *share = interface.split_clamp(if *share > 0.0 { *share } else { 0.5 }, minimum);
    let before := *share;
    interface.size_next(grow(before));
    interface.panel("first", .{ is_frameless = true }, first);
    interface.split_divider(share, minimum, site);
    interface.size_next(grow(1.0 - before));
    interface.panel("second", .{ is_frameless = true }, second);
    interface.panel_end();
};

const Interface.split_clamp := fn(interface: *Interface($State, $presenter), share: f32, minimum: f32) -> f32 {
    let top := interface.state.top();
    let room := top.extent[top.main] - interface.pixels(SPLIT_DIVIDER);
    if room <= 0.0 {
        return math.clamp(share, 0.0 ..= 1.0);
    }
    if room < minimum * 2.0 {
        return 0.5;
    }
    return math.clamp(share, minimum / room ..= 1.0 - minimum / room);
};

const Interface.split_divider := fn(
    interface: *mut Interface($State, $presenter),
    share: *mut f32,
    minimum: f32,
    site: meta.Location,
) {
    let split := *interface.state.top();
    let main := split.main;
    let thickness := interface.pixels(SPLIT_DIVIDER);
    interface.size_next(fixed(SPLIT_DIVIDER));
    let bounds := interface.place(.{ 0.0, 0.0 }, true);
    let widget := interface.widget("divider", bounds, true, site);
    if interface.is_input() and widget.id != 0 and not widget.is_disabled {
        if widget.is_focused {
            *share += interface.sideways() * SPLIT_KEY_STEP;
        }
        let room := split.extent[main] - thickness;
        if interface.state.active == widget.id and interface.state.given.is_pointer_down and room > 0.0 {
            if let .some(point) := interface.state.pointer {
                *share = (point[main] - split.origin[main] - thickness * 0.5) / room;
            }
        }
        *share = interface.split_clamp(*share, minimum);
    }
    if widget.id == 0 or not interface.is_drawn(bounds) {
        return;
    }
    // A seam at rest, and twice that in the accent in the hand.
    let is_lit := widget.is_focused or widget.is_held;
    let line := math.max(math.round(interface.pixels(SPLIT_LINE) * (if is_lit { 2.0 } else { 1.0 })), 1.0);
    let inset := math.round((thickness - line) * 0.5);
    let style := &interface.look().style;
    interface.draw(
        .{
            content = .rule,
            bounds = if main == 0 {
                .{ x = bounds.x + inset, y = bounds.y, width = line, height = bounds.height }
            } else {
                .{ x = bounds.x, y = bounds.y + inset, width = bounds.width, height = line }
            },
            state = widget,
            color = if is_lit { style.accent } else { style.line },
        },
    );
};

/// -1 for left, 1 for right.
const Interface.sideways := fn(interface: *Interface($State, $presenter)) -> f32 {
    let state := &interface.state;
    return (if state.has_press(.right) { 1.0 } else { 0.0 }) - (if state.has_press(.left) { 1.0 } else { 0.0 });
};

// Tables and lists.

pub const Table := struct {
    /// In units, 0 for a share of what the others leave.
    widths: Slice(*f32);
    aligns: Slice(*Align) = .{};
    headers: Slice(*String) = .{};
    is_striped: b8 = false;
    height: Size = .{};
};

pub const Interface.table_begin := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    table: Table,
    site: meta.Location = meta.caller(),
) -> b8
requires table.widths.count > 0
{
    if not interface.panel_begin(id, .{ height = table.height, is_frameless = true }, site) {
        return false;
    }
    interface.state.top().columns = .some(
        .{ widths = table.widths, aligns = table.aligns, is_striped = table.is_striped },
    );
    if table.headers.count > 0 {
        if interface.table_row_begin() {
            for header in table.headers {
                interface.label(*header, interface.look().style.text_dim);
            }
            interface.table_row_end();
        }
        rule(interface);
    }
    return true;
};

pub const Interface.table_end := fn(interface: *mut Interface($State, $presenter)) {
    // A row a list cuts then reads as going on, and not as the next widget.
    if interface.state.top().count > 2 {
        rule(interface);
    }
    interface.panel_end();
};

pub const Interface.table := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    table: Table,
    $rows: fn(interface: *mut Interface(State, presenter)),
    site: meta.Location = meta.caller(),
) {
    if interface.table_begin(id, table, site) {
        rows(interface);
        interface.table_end();
    }
};

/// Every child until `table_row_end` is a cell, by the widths of the table.
pub const Interface.table_row_begin := fn(interface: *mut Interface($State, $presenter)) -> b8
requires interface.state.top().columns is .some(_)
{
    let table := *interface.state.top();
    let index := (if let .some(rows) := table.list { rows.first } else { 0 }) + table.count;
    interface.state.is_row_next = true;
    let is_open := interface.panel_begin("", .{ direction = .row, align = .center, is_frameless = true });
    interface.state.is_row_next = false;
    if not is_open {
        return false;
    }
    interface.state.row_begin(&table);
    let is_striped := if let .some(columns) := table.columns { columns.is_striped } else { false };
    let bounds := interface.panel_bounds();
    if is_striped and index % 2 == 1 and interface.is_drawn(bounds) {
        let ink := interface.look().style.text_dim;
        interface.draw(.{ content = .stripe, bounds, color = present.color_with_alpha(ink, ink.alpha * STRIPE_ALPHA) });
    }
    return true;
};

pub const Interface.table_row_end := fn(interface: *mut Interface($State, $presenter)) {
    interface.panel_end();
};

pub const Interface.table_row := fn(
    interface: *mut Interface($State, $presenter),
    $cells: fn(interface: *mut Interface(State, presenter)),
) {
    if interface.table_row_begin() {
        cells(interface);
        interface.table_row_end();
    }
};

/// Before its cells: the whole row can be pressed. True in the pass that did.
pub const Interface.table_row_select := fn(
    interface: *mut Interface($State, $presenter),
    is_selected: b8,
    site: meta.Location = meta.caller(),
) -> b8
requires interface.state.top().columns is .some(_) and interface.state.top().count == 0
{
    let bounds := interface.panel_bounds();
    let widget := interface.widget("row", bounds, false, site);
    if widget.id != 0 and interface.is_drawn(bounds) {
        interface.draw(.{ content = .row(.{ is_on = is_selected }), bounds, state = widget });
    }
    return widget.is_activated;
};

/// Opens a list and returns which of its rows to declare, which are those in view: a million cost what twenty do. Each
/// row goes into a `keyed` by its record; `list` does so itself, and it alone keeps the row that is typed into declared
/// while it is out of view, so rows with fields belong there. A list of more than some hundred thousand rows needs a
/// height of its own, since what scrolls it from outside counts in an `f32`.
pub const Interface.list_begin := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    rows: List,
    site: meta.Location = meta.caller(),
) -> ?Range(u64)
requires (rows.row_height > 0.0 or rows.row_tops.count == rows.count + 1)
{
    return if interface.list_panel_begin(id, &rows, site) { .some(interface.list_rows_begin(&rows)) } else { .none };
};

const Interface.list_panel_begin := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    rows: *List,
    site: meta.Location,
) -> b8 {
    let panel: Panel = .{
        height = rows.height,
        children = if rows.row_tops.count > 0 { .{} } else { fixed(interface.state.row_height(rows)) },
        gap = .some(0.0),
        is_frameless = true,
    };
    return interface.panel_begin(id, panel, site);
};

const Interface.list_rows_begin := fn(interface: *mut Interface($State, $presenter), rows: *List) -> Range(u64) {
    let state := &mut interface.state;
    let around := state.containers[state.containers.count - 2];
    let is_in_table := around.columns is .some(_) and around.main == 1;
    let columns := if is_in_table { around.columns } else { .none };
    return state.list_begin(rows, columns, if is_in_table { around.panel } else { .none });
};

pub const Interface.list_end := fn(interface: *mut Interface($State, $presenter)) {
    interface.state.list_end();
    interface.panel_end();
};

/// `row` for each of the rows in view, every one a child of its own. `key` is a number that stays with the record of a
/// row wherever it stands, such as its id in a database, and only a list that never changes gives the index itself.
pub const Interface.list := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    rows: List,
    $key: fn(index: u64) -> u64,
    $row: fn(interface: *mut Interface(State, presenter), index: u64),
    site: meta.Location = meta.caller(),
)
requires (rows.row_height > 0.0 or rows.row_tops.count == rows.count + 1)
{
    if not interface.list_panel_begin(id, &rows, site) {
        return;
    }
    interface.state.rows_find(rows.count, key);
    let around := interface.identity();
    for index in interface.list_rows_begin(&rows) {
        interface.identity_set(id_ordinal(around, key(index)));
        row(interface, index);
    }
    if let .some(index) := interface.state.typing_row_apart() {
        let outer := *interface.state.top();
        interface.state.row_apart_begin(index);
        interface.identity_set(id_ordinal(around, key(index)));
        row(interface, index);
        *interface.state.top() = outer;
    }
    interface.identity_set(around);
    interface.list_end();
};

// Words and pictures.

/// `words` as they are: nothing is pressed here that needs a name, so `##` is shown like any other letters.
pub const Interface.label := fn(interface: *mut Interface($State, $presenter), words: String) {
    interface.label(words, interface.look().style.text.normal);
};

pub const Interface.label := fn(interface: *mut Interface($State, $presenter), words: String, ink: Color) {
    let top := interface.state.top();
    let role := top.role;
    let overflow := top.overflow;
    let shown_ink := if interface.is_disabled() { interface.look().style.text.disabled } else { ink };
    // Read before the place, which moves a row on to its next column.
    let align := top.text_align();
    let room := interface.state.text_room();

    // It never runs out of its column, nor across a row past a width of its own, so there it ends in an ellipsis. A
    // container that fits its content grows to hold it before anything is cut.
    let (own, _) := interface.state.size_of(top, .{});
    let is_bounded := top.main == 1 or own.kind == .fixed or own.kind == .grow or own.maximum > 0.0;
    let is_cut := is_bounded and overflow == .visible;
    let shown := if is_cut and interface.measure_cached(role, words, 0.0, .visible).x > room {
        present.words_cut(presenter, interface.surface_state, role, words, room)
    } else {
        words
    };
    let size := interface.measure_cached(role, shown, room, overflow);
    let bounds := interface.state.place(.{}, math.ceil(size), false);
    interface.record(words, .place);
    if interface.is_drawn(bounds) {
        // Where there is no room of its own the audit measures at the width the box came to, so `natural` is left out.
        let natural := if room > 0.0 { size } else { f32x2.{ 0.0, 0.0 } };
        interface.draw(
            .{ content = .label(.{ room, overflow, align, natural }), bounds, label = shown, color = shown_ink },
        );
    }
};

/// How high `words` stand wrapped in the open container, in units and with `inset` units taken off the room, for a row
/// whose height a list has to know before it is declared.
pub const Interface.label_height := fn(
    interface: *mut Interface($State, $presenter),
    words: String,
    inset: f32 = 0.0,
) -> f32
requires inset >= 0.0
{
    let room := math.max(interface.state.text_room() - interface.pixels(inset), 1.0);
    let size := interface.measure_cached(interface.role(), words, room, .wrap);
    return math.ceil(size.y) / interface.scale();
};

pub const KeyHint := struct {
    action: input.ActionId;
    label: String;
};

/// The keys or buttons that do something, each as a cap with what it does. An action that is not bound is left out.
pub const Interface.key_hints := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    hints: Slice(*KeyHint),
    site: meta.Location = meta.caller(),
) {
    // A flow, so a long line breaks between two hints and not inside one.
    let row: Panel = .{
        direction = .flow,
        align = .center,
        role = .small,
        gap = .some(KEY_HINT_GAP),
        is_frameless = true,
    };
    if not interface.panel_begin(id, row, site) {
        return;
    }
    for hint in hints {
        let key := input.action_label(hint.action, context.temporary).or("");
        if key == "" or not interface.panel_begin("", .{ direction = .row, align = .center, is_frameless = true }) {
            continue;
        }
        interface.style_push("key");
        if interface.panel_begin("", .{ align = .center }) {
            interface.label(key);
            interface.panel_end();
        }
        interface.style_pop();
        interface.label(hint.label);
        interface.panel_end();
    }
    interface.panel_end();
};

/// A picture as high as a line of the text around it, or `size` units.
pub const Interface.icon := fn(interface: *mut Interface($State, $presenter), icon: Icon, size: f32 = 0.0)
requires size >= 0.0 and icon.source.width >= 0.0 and icon.source.height >= 0.0
{
    let side := if size > 0.0 { interface.pixels(size) } else { interface.look().line_height(interface.role()) };
    let bounds := interface.place(.{ side, side }, false);
    if interface.is_drawn(bounds) {
        let state: WidgetState = .{ is_disabled = interface.is_disabled() };
        interface.draw(.{ content = .icon(&icon), bounds, state });
    }
};

/// A code to scan, each module `module` units wide.
pub const Interface.qr := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    code: *qr.Code,
    module: f32 = QR_MODULE,
)
requires code.size > 0 and module > 0.0
{
    let modules := convert.round_nearest(f32, code.size + 2 * qr.QUIET_ZONE);
    let side := math.round(interface.pixels(module) * modules);
    let bounds := interface.place(.{ side, side }, false);
    interface.record(label, .place);
    if interface.is_drawn(bounds) {
        interface.draw(.{ content = .qr(code), bounds, label });
    }
};

const Interface.chip := fn(interface: *mut Interface($State, $presenter), words: String, ink: Color, fill: ?Color) {
    let padding := math.round(interface.look().style.padding * 0.5);
    let panel: Panel = .{ width = fit(), role = .small, align = .center, padding = .some(padding), fill };
    if interface.panel_begin("", panel) {
        interface.label(words, ink);
        interface.panel_end();
    }
};

/// A word in a frame of its own size.
pub const Interface.badge := fn(interface: *mut Interface($State, $presenter), words: String) {
    interface.chip(words, interface.look().style.text.normal, .none);
};

/// A person's initials on the accent. Where there is a photo, `icon` shows it instead.
pub const Interface.avatar := fn(interface: *mut Interface($State, $presenter), initials: String) {
    let accent := interface.look().style.accent;
    // Neither the text nor the panel of a theme reaches 4.5:1 on a middle blue; one end of the scale always does.
    let is_light := WHITE.contrast(accent) >= BLACK.contrast(accent);
    interface.chip(initials, if is_light { WHITE } else { BLACK }, .some(accent));
};

/// How much is done, 0 to 1.
pub const Interface.progress := fn(interface: *mut Interface($State, $presenter), share: f32) {
    let bounds := interface.space(0.0, PROGRESS_HEIGHT);
    if not interface.is_drawn(bounds) {
        return;
    }
    let style := &interface.look().style;
    let done := math.clamp(share, 0.0 ..= 1.0);
    interface.draw(.{ content = .stripe, bounds, color = style.track });
    if done > 0.0 {
        let filled: Rect = .{
            x = bounds.x,
            y = bounds.y,
            width = math.round(bounds.width * done),
            height = bounds.height,
        };
        interface.draw(.{ content = .underline(.{}), bounds = filled, color = style.accent });
    }
};

/// Something is under way and nobody knows for how long. It turns while the game is paused.
pub const Interface.spinner := fn(interface: *mut Interface($State, $presenter)) {
    let frame := convert.saturate(u64, interface.state.given.now_seconds * SPINNER_RATE) % SPINNER_FRAMES.count;
    interface.label(SPINNER_FRAMES[frame], interface.look().style.accent);
};

/// Stands in for what has not arrived yet. A width of 0 is the whole row's.
pub const Interface.skeleton := fn(
    interface: *mut Interface($State, $presenter),
    width: f32 = 0.0,
    height: f32 = SKELETON_HEIGHT,
)
requires width >= 0.0 and height > 0.0
{
    let bounds := interface.space(width, height);
    if interface.is_drawn(bounds) {
        interface.draw(.{ content = .stripe, bounds, color = interface.look().style.track });
    }
};

pub const Interface.separator := fn(interface: *mut Interface($State, $presenter)) {
    let skin := &interface.look().style.separator_skin;
    // A skin's row is as high as its borders.
    let borders := if skin.texture != "" { (skin.top + skin.bottom) / math.max(skin.density, 1.0) } else { 0.0 };
    let row := interface.space(0.0, math.max(SEPARATOR_HEIGHT, borders));
    if not interface.is_drawn(row) {
        return;
    }
    let thickness := math.max(interface.pixels(1.0), 1.0);
    let line: Rect = .{
        x = row.x,
        y = math.round(row.y + (row.height - thickness) * 0.5),
        width = row.width,
        height = thickness,
    };
    interface.draw(
        .{ content = .underline(.{ separated_row = .some(row) }), bounds = line, color = interface.look().style.line },
    );
};

/// `words` beside `trigger` while the pointer rests on it or the keys gave the focus to the widget in it.
pub const Interface.tooltip := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    trigger: Rect,
    words: String,
    site: meta.Location = meta.caller(),
) {
    // Only as it is drawn: in the input pass its float would take the very click its trigger is there for.
    if interface.is_input() {
        return;
    }
    let state := &interface.state;
    let is_focused := if state.is_focus_keyed and let .some(found) := state.focus_found {
        trigger.contains(state.widgets[found].bounds.center())
    } else {
        false
    };
    let point := interface.pointer();
    let is_hovered := if let .some(over) := point { trigger.contains(over) } else { false };
    if not is_hovered and not is_focused {
        return;
    }
    let from_x := if is_hovered { point.or(.{ trigger.x, 0.0 }).x } else { trigger.x };
    let panel: Panel = .{ role = .small };
    let insets := interface.state.insets(&panel);
    let width := math.ceil(interface.text_width(.small, words)) + insets.before.x + insets.after.x;
    let gap := interface.pixels(SEPARATOR_HEIGHT);
    let under: Rect = .{ x = from_x, y = trigger.far().y + gap, width };
    if interface.float_begin(id, panel, under, site, trigger.y - gap) {
        interface.label(words);
        interface.panel_end();
    }
};

/// Says something for a few seconds, wherever the program calls `toasts`.
pub const Interface.toast := fn(interface: *mut Interface($State, $presenter), words: String) {
    if interface.toasts.count == TOASTS_MAX {
        _ = interface.toasts.remove(0);
    }
    let mut toast: Toast = .{ born_seconds = interface.state.given.now_seconds };
    toast.words.set(words);
    core.push(&mut interface.toasts, toast);
};

/// Shows the last few `toast`s in the corner, for a few seconds each. Call it last.
pub const Interface.toasts := fn(interface: *mut Interface($State, $presenter), site: meta.Location = meta.caller()) {
    let now := interface.state.given.now_seconds;
    // They came in order, so they go in order.
    for _ in 0 .. interface.toasts.count {
        if now - interface.toasts[0].born_seconds < TOAST_SHOW_SECONDS + TOAST_FADE_SECONDS {
            break;
        }
        _ = interface.toasts.remove(0);
    }
    if interface.is_input() or interface.toasts.count == 0 {
        return;
    }
    let width := interface.pixels(TOAST_WIDTH);
    let area := interface.undocked();
    let corner: Rect = .{ x = area.far().x - width, y = area.y, width };
    if not interface.float_begin(
        "toasts",
        .{ width = fixed(TOAST_WIDTH), is_frameless = true, is_announced = true },
        corner,
        site,
    ) {
        return;
    }
    let shown := interface.toasts;
    for toast in shown.view() {
        let fading := math.max(now - toast.born_seconds - TOAST_SHOW_SECONDS, 0.0) / TOAST_FADE_SECONDS;
        interface.opacity_begin(1.0 - convert.saturate(f32, fading));
        // Wrapped: it is read once, and one that ends in an ellipsis is lost.
        if interface.panel_begin("", .{ width = grow(), role = .small, overflow = .wrap }) {
            interface.label(toast.words.view());
            interface.panel_end();
        }
        interface.opacity_end();
    }
    interface.panel_end();
};

// What is pressed.

/// True in the pass that activated it.
pub const Interface.button := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    site: meta.Location = meta.caller(),
) -> b8 {
    return interface.button_place(label, .none, site);
};

pub const Interface.button := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    icon: Icon,
    site: meta.Location = meta.caller(),
) -> b8 {
    return interface.button_place(label, .some(icon), site);
};

const Interface.button_place := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    icon: ?Icon,
    site: meta.Location,
) -> b8 {
    let padding := interface.look().padding;
    let role := interface.role();
    let side := if icon is .some(_) { interface.look().line_height(role) } else { 0.0 };
    // Kept free at both sides, so the words stay in the middle and never run under the picture.
    let slot := if icon is .some(_) { side + padding } else { 0.0 };
    let chrome := (padding + slot) * 2.0;
    let bounds := interface.row_place(label, chrome);
    let widget := interface.widget(label, bounds, false, site);
    if widget.id == 0 or not interface.is_drawn(bounds) {
        return widget.is_activated;
    }
    let shown := interface.text_cut(role, label, bounds.width - chrome);
    interface.draw(.{ content = .button, bounds, state = widget, label = shown });
    if let .some(picture) := icon {
        let left := bounds.x + (bounds.width - math.ceil(interface.text_width(role, shown))) * 0.5 - slot;
        interface.draw(
            .{
                content = .icon(&picture),
                bounds = .{
                    x = math.round(left),
                    y = math.round(bounds.y + (bounds.height - side) * 0.5),
                    width = side,
                    height = side,
                },
                state = .{ is_disabled = widget.is_disabled },
            },
        );
    }
    return widget.is_activated;
};

/// A square button of a toolbar. What it does is said by its label, which shows while the pointer rests on it.
pub const Interface.mark_button := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    mark: Mark,
    site: meta.Location = meta.caller(),
) -> b8 {
    let side := interface.item_height();
    let bounds := interface.place(.{ side, side }, false);
    let is_activated := interface.chrome_button(label, bounds, mark, site);
    // A disabled one is explained as well, in ink that can be read.
    let depth := interface.state.disabled_depth;
    interface.state.disabled_depth = 0;
    interface.tooltip(label, bounds, present.label_shown(label), site);
    interface.state.disabled_depth = depth;
    interface.state.last = bounds;
    return is_activated;
};

/// A line of a list to choose from. True in the pass that activated it.
pub const Interface.selectable := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    is_on: b8,
    is_tab: b8 = false,
    site: meta.Location = meta.caller(),
) -> b8 {
    let chrome := interface.selectable_chrome(is_tab);
    let choice: present.ChoiceDraw = .{ is_on, is_tab };
    let bounds := interface.row_place(label, chrome);
    let widget := interface.widget(label, bounds, false, site);
    interface.choice_draw(.selectable(choice), &widget, bounds, label, chrome);
    return widget.is_activated;
};

pub const Interface.selectable_chrome := fn(interface: *Interface($State, $presenter), is_tab: b8) -> f32 {
    let padding := interface.look().padding;
    return if is_tab { padding * 2.0 } else { padding * 3.0 + math.round(interface.item_height() * 0.14) * 2.0 };
};

pub const Interface.choice_draw := fn(
    interface: *mut Interface($State, $presenter),
    content: present.Content,
    widget: *WidgetState,
    bounds: Rect,
    label: String,
    chrome: f32,
) {
    if widget.id != 0 and interface.is_drawn(bounds) {
        let shown := interface.text_cut(interface.role(), label, bounds.width - chrome);
        interface.draw(.{ content, bounds, state = *widget, label = shown });
    }
};

/// A switch. True in the pass that changed `value`.
pub const Interface.toggle := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    value: *mut b8,
    site: meta.Location = meta.caller(),
) -> b8 {
    return interface.toggle_place(label, value, false, site);
};

/// A `toggle` that is a box with a tick.
pub const Interface.checkbox := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    value: *mut b8,
    site: meta.Location = meta.caller(),
) -> b8 {
    return interface.toggle_place(label, value, true, site);
};

const Interface.toggle_place := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    value: *mut b8,
    is_box: b8,
    site: meta.Location,
) -> b8 {
    let pill := math.round(interface.item_height() * 0.5);
    let chrome := interface.look().padding * 3.0 + (if is_box { pill } else { math.round(pill * 1.8) });
    let bounds := interface.row_place(label, chrome);
    let widget := interface.widget(label, bounds, true, site);
    let before := *value;
    let mut after := before != widget.is_activated;
    if widget.is_focused and interface.state.has_press(.left) {
        after = false;
    }
    if widget.is_focused and interface.state.has_press(.right) {
        after = true;
    }
    *value = after;
    interface.choice_draw(.toggle(.{ is_on = after, is_box }), &widget, bounds, label, chrome);
    return after != before;
};

/// One of a set that shares `selected`, which it sets to `value`. True in the pass that changed it.
pub const Interface.radio := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    selected: *mut $T,
    value: T,
    site: meta.Location = meta.caller(),
) -> b8 {
    let chrome := interface.look().padding * 3.0 + math.round(interface.item_height() * 0.22) * 2.0;
    let bounds := interface.row_place(label, chrome);
    let widget := interface.widget(label, bounds, false, site);
    let has_changed := widget.is_activated and *selected != value;
    if has_changed {
        *selected = value;
    }
    interface.choice_draw(.radio(.{ is_on = *selected == value }), &widget, bounds, label, chrome);
    return has_changed;
};

pub const Slider := struct {
    minimum: f32 = 0.0;
    maximum: f32 = 1.0;
    /// What a key moves it by, and what a drag snaps to; 0 for none of both.
    step: f32 = 0.0;
    /// The value stands behind the label, times `shown_scale`, so 0 to 1 can read as a percentage.
    is_shown: b8 = false;
    shown_scale: f32 = 1.0;
    decimals: u64 = 0;
    unit: String = "";
    /// The value changes once it is let go, for one that is dear to apply.
    is_on_release: b8 = false;
} requires minimum < maximum and step >= 0.0 and decimals <= DECIMALS_MAX;

/// True in the pass that changed `value`.
pub const Interface.slider := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    value: *mut f32,
    options: Slider = .{},
    site: meta.Location = meta.caller(),
) -> b8 {
    let state := &mut interface.state;
    let padding := interface.look().padding;
    let role := interface.role();
    let height := interface.item_height();
    let radius := math.round(height * 0.2);
    let chrome := padding * 3.0 + height * 2.0;
    // The words change as it is dragged, and what follows `##` does not. The number is formatted inside the one string.
    let named := if options.is_shown {
        let digits := math.min(options.decimals, edit.DECIMALS_MAX);
        let number := f64.(*value * options.shown_scale);
        f"{present.label_shown(label)} {number:.{digits}}{options.unit}##{present.label_name(label)}"
    } else {
        label
    };
    let bounds := interface.row_place(named, chrome);
    let shown := interface.text_cut(role, named, bounds.width - chrome);
    let words := math.ceil(interface.text_width(role, shown));

    // Past the words, in by the knob, so that it reaches both ends. Without words it is the whole row, to seek with.
    let label_room := if words > 0.0 { math.max(bounds.width * 0.5, words + padding * 2.0) } else { padding };
    let track_x := math.round(bounds.x + label_room + radius);
    let track: Rect = .{
        x = track_x,
        y = bounds.y,
        width = math.max(bounds.far().x - padding - radius - track_x, 1.0),
        height = bounds.height,
    };

    let widget := interface.widget(named, bounds, true, site);
    let before := *value;
    let is_active := widget.id != 0 and state.active == widget.id;
    let given := &state.given;
    if interface.is_input() and widget.id != 0 and not widget.is_disabled {
        if widget.is_focused {
            *value += interface.sideways() * options.step;
        }
        let point := state.pointer.or(.{ 0.0, 0.0 });
        // A press past the words takes the knob, and one on them only the focus. A finger takes it once it moves
        // across, since one that goes up or down scrolls the panel; a tap sets it.
        let grip_x := track.x - radius * 2.0;
        let travel := math.abs(point - state.touch_origin);
        let is_across := travel.x > interface.pixels(core.TOUCH_SLOP) and travel.x > travel.y;
        let is_on_track := state.touch_origin.x >= grip_x;
        if is_active and not given.is_touch and given.is_pointer_pressed and point.x >= grip_x {
            interface.is_dragging = true;
        }
        if is_active and given.is_touch and given.is_pointer_down and is_on_track and is_across {
            interface.is_dragging = true;
        }
        let is_released := is_active and given.is_pointer_released;
        let is_tapped := is_released and given.is_touch and not interface.is_dragging and is_on_track;
        // The pass that lets go as well, or a press and its release in one pass would do nothing.
        let is_held := is_active and interface.is_dragging and (given.is_pointer_down or is_released);
        if is_held or is_tapped {
            let share := math.clamp((point.x - track.x) / track.width, 0.0 ..= 1.0);
            let mut placed := math.lerp(options.minimum, options.maximum, share);
            if options.step > 0.0 {
                let steps := math.round((placed - options.minimum) / options.step);
                placed = options.minimum + steps * options.step;
            }
            if options.is_on_release and is_held {
                interface.pending = math.clamp(placed, options.minimum ..= options.maximum);
            } else {
                *value = placed;
            }
        }
        if options.is_on_release and is_released and interface.is_dragging {
            *value = interface.pending;
        }
        *value = math.clamp(*value, options.minimum ..= options.maximum);
    }

    if widget.id != 0 and interface.is_drawn(bounds) {
        // It is drawn where it will land.
        let is_pending := options.is_on_release and is_active and interface.is_dragging and given.is_pointer_down;
        let drawn := if is_pending { interface.pending } else { *value };
        let share := math.clamp((drawn - options.minimum) / (options.maximum - options.minimum), 0.0 ..= 1.0);
        interface.draw(.{ content = .slider(.{ track, share }), bounds, state = widget, label = shown });
    }
    return *value != before;
};

/// A plane of saturation and value, a bar of hue, one of alpha and a field for the hexadecimal digits. True in the pass
/// that changed `value`.
pub const Interface.color_picker := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    value: *mut Color,
    site: meta.Location = meta.caller(),
) -> b8 {
    let state := &mut interface.state;
    let padding := interface.look().padding;
    let gap := interface.look().spacing;
    let role := interface.role();
    let height := interface.item_height();
    let field := interface.pixels(PICKER_FIELD);
    let bar := interface.pixels(PICKER_BAR);
    let chrome := padding * 3.0 + height * 4.0;
    let wanted: f32x2 = .{
        math.ceil(interface.text_width(role, label)) + chrome,
        height + field + bar + gap * 2.0 + padding,
    };
    let bounds := interface.place(wanted, true);
    let caption := interface.text_cut(role, label, bounds.width - chrome);
    let words := math.ceil(interface.text_width(role, caption));

    let inset := math.round(padding * 0.5);
    let side := height - inset * 2.0;
    let swatch: Rect = .{
        x = math.round(bounds.x + math.max(bounds.width * 0.4, words + padding * 2.0)),
        y = bounds.y + inset,
        width = side,
        height = side,
    };
    let hex_x := swatch.far().x + gap;
    let hex: Rect = .{
        x = hex_x,
        y = swatch.y,
        width = math.max(bounds.far().x - padding - hex_x, 1.0),
        height = side,
    };
    let plane: Rect = .{
        x = bounds.x + padding,
        y = bounds.y + height + gap,
        width = math.max(bounds.width - padding * 2.0 - gap - bar, 1.0),
        height = field,
    };
    let hue: Rect = .{ x = plane.far().x + gap, y = plane.y, width = bar, height = field };
    let alpha: Rect = .{
        x = plane.x,
        y = plane.far().y + gap,
        width = math.max(bounds.width - padding * 2.0, 1.0),
        height = bar,
    };

    let widget := interface.widget(label, bounds, true, site);
    if widget.id == 0 {
        return false;
    }
    let before := *value;
    // A grey has no hue, so the one it was dragged from stays while the picker has the focus.
    let mut hsv := present.color_hsv(before, if interface.hue_owner == widget.id { interface.hue } else { 0.0 });
    let given := &state.given;
    let is_active := state.active == widget.id;
    if interface.is_input() and not widget.is_disabled {
        let mut has_moved: b8 = false;
        let step := if widget.is_focused { interface.sideways() * HUE_STEP } else { 0.0 };
        if step != 0.0 {
            hsv.hue = math.fmod(hsv.hue + step + 360.0, 360.0);
            has_moved = true;
        }
        let point := state.pointer.or(.{ 0.0, 0.0 });
        // What the press landed on has the pointer until it is let go, however far that goes.
        if given.is_pointer_pressed and is_active {
            interface.picker_part = if plane.contains(point) {
                .plane
            } else if hue.contains(point) {
                .hue
            } else if alpha.contains(point) {
                .alpha
            } else {
                .none
            };
        }
        if is_active and (given.is_pointer_down or given.is_pointer_released) and interface.picker_part != .none {
            switch interface.picker_part {
                case .plane: {
                    hsv.saturation = math.clamp((point.x - plane.x) / plane.width, 0.0 ..= 1.0);
                    hsv.value = 1.0 - math.clamp((point.y - plane.y) / plane.height, 0.0 ..= 1.0);
                };
                case .hue: {
                    // Never the whole way round, which is red again.
                    hsv.hue = math.clamp((point.y - hue.y) / hue.height, 0.0 ..= 0.999) * 360.0;
                };
                case .alpha: {
                    hsv.alpha = math.clamp((point.x - alpha.x) / alpha.width, 0.0 ..= 1.0);
                };
                case .none: {};
            }
            has_moved = true;
        }
        // Converted only then, so a colour nobody touches does not drift.
        if has_moved {
            *value = Color.from_hsv(hsv);
        }
    }
    if widget.is_focused {
        interface.hue_owner = widget.id;
        interface.hue = hsv.hue;
    }

    // Typed into a copy that outlives the pass, since the colour changes only once the digits are whole.
    let is_editing := state.editor.owner == widget.id;
    let is_clicked := is_active and given.is_pointer_released and hex.contains(state.pointer.or(.{ -1.0, -1.0 }));
    let is_confirmed := widget.is_focused and state.is_confirming;
    let is_asked := state.tabbed_take(widget.id) or is_confirmed or is_clicked;
    let is_starting := interface.is_input() and not is_editing and is_asked;
    let mut shown: text.Fixed(HEX_BYTES_MAX) = .{};
    if is_editing {
        shown = interface.hex;
    } else {
        shown.set(hex_text(*value));
    }
    let mut target := edit.target_of(&mut shown, HEX_BYTES_MAX);
    let typed := interface.field(&widget, is_starting, hex, hex, &mut target, false);
    if state.editor.owner == widget.id {
        // One copy for all pickers, so only the one that is typed into writes it.
        interface.hex = shown;
    }
    if typed.has_changed {
        if let .value(read) := Color.from_hex(shown.view()) {
            *value = read;
        }
    }

    if interface.is_drawn(bounds) {
        let picker: present.PickerDraw = .{ plane, hue, alpha, swatch, hsv, value = *value, field = typed.drawn };
        interface.draw(.{ content = .color_picker(picker), bounds, state = widget, label = caption });
    }
    return *value != before;
};

/// Without its alpha where that is whole.
const hex_text := fn(value: Color) -> String {
    let packed := value.to_u32();
    let digits := if (packed & 0xFF) == 0xFF { f"#{packed >> 8:0>6x}" } else { f"#{packed:0>8x}" };
    return text.to_ascii_upper(context.temporary, digits).or(digits);
};

// Choices.

/// The widest of `labels` as a line to choose from, in a frame.
const Interface.choices_width := fn(
    interface: *mut Interface($State, $presenter),
    labels: Slice(*String),
    chrome: f32,
) -> f32 {
    let mut widest: f32 = 0.0;
    for label in labels {
        widest = math.max(widest, interface.choice_width(*label));
    }
    let insets := interface.state.insets(&.{});
    return widest + chrome + insets.before.x + insets.after.x;
};

/// The width of one choice in whole pixels, 0 for a separator.
const Interface.choice_width := fn(interface: *mut Interface($State, $presenter), label: String) -> f32 {
    if label == "" {
        return 0.0;
    }
    return math.ceil(interface.text_width(interface.role(), label));
};

/// How a list of choices hangs.
pub const ChoiceList := struct {
    /// What it hangs under.
    trigger: Rect;
    /// `selected` is marked, and with `is_entered` it gets the focus.
    is_marked: b8 = true;
    is_entered: b8 = false;
    /// In pixels, for a list as wide as its field.
    width_minimum: f32 = 0.0;
};

pub const Interface.choice_list := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    labels: Slice(*String),
    selected: *mut u64,
    options: ChoiceList,
    site: meta.Location = meta.caller(),
) -> b8 {
    let trigger := options.trigger;
    let width := interface.choices_width(labels, interface.selectable_chrome(false));
    let under: Rect = .{ x = trigger.x, y = trigger.far().y, width = math.max(width, options.width_minimum) };
    // In a frame, unlike the row, since what hangs over other widgets has to hide them to be read.
    if not interface.float_begin(id, .{}, under, site, trigger.y) {
        return false;
    }
    let state := &mut interface.state;
    let chosen := *selected;
    let mut is_taken: b8 = false;
    let key := state.top().key;
    if options.is_entered and options.is_marked and chosen < labels.count {
        interface.choice_entering = .some(.{ list = key, row = chosen });
    }
    // The row is on screen a pass after the list has measured itself, and gets the focus then.
    let entering: ?u64 = if let .some(asked) := interface.choice_entering and asked.list == key {
        .some(asked.row)
    } else {
        .none
    };
    let row := state.item_height();
    let height := math.min(row * convert.round_nearest(f32, labels.count), math.max(state.safe.height * 0.9, row));
    let rows: List = .{
        count = labels.count,
        row_height = row / state.scale,
        height = fixed(height / state.scale),
        shown = entering,
    };
    interface.list(
        "choices",
        rows,
        fn[labels](index) core.id_named(0, labels[index]),
        fn[labels, chosen, options, key, entering, mut selected, mut is_taken](interface, index) {
            let state := &mut interface.state;
            let first := state.widgets.count;
            let is_chosen := options.is_marked and index == chosen;
            if interface.selectable(labels[index], is_chosen) {
                *selected = index;
                is_taken = true;
            }
            // After it read the confirm of this pass, so the key that opened the list does not pick from it.
            if not interface.is_input() or state.widgets.count == first {
                return;
            }
            if entering == .some(index) {
                state.focus_to(first);
                interface.choice_entering = .none;
                return;
            }
            // The keys go round over the whole list, of which only the rows in view are declared.
            let is_focused := state.focus == state.widgets[first].id;
            if is_focused and index == 0 and state.has_press(.up) {
                state.presses[meta.enum_value(core.Press.up)] = false;
                interface.choice_entering = .some(.{ list = key, row = labels.count - 1 });
            } else if is_focused and index + 1 == labels.count and state.has_press(.down) {
                state.presses[meta.enum_value(core.Press.down)] = false;
                interface.choice_entering = .some(.{ list = key, row = 0 });
            }
        },
    );
    interface.panel_end();
    return is_taken;
};

/// A press that misses the open list and what opened it closes the list.
pub const Interface.open_dismiss := fn(interface: *mut Interface($State, $presenter), trigger: Rect) {
    let state := &mut interface.state;
    if not state.given.is_pointer_pressed {
        return;
    }
    let point := state.pointer.or(.{ -1.0, -1.0 });
    if not trigger.contains(point) and not state.is_claimed(point) {
        state.open_close(false);
    }
};

/// A row that opens a list of `labels`. True in the pass that changed `selected`.
pub const Interface.dropdown := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    labels: Slice(*String),
    selected: *mut u64,
    site: meta.Location = meta.caller(),
) -> b8
requires labels.count > 0
{
    let state := &mut interface.state;
    let role := interface.role();
    let chosen := math.min(*selected, labels.count - 1);
    let chrome := interface.look().padding * 4.0 + math.round(interface.item_height() * 0.18) * 2.0;
    let value_width := math.ceil(interface.text_width(role, labels[chosen]));
    let bounds := interface.row_place(label, chrome + value_width);
    let widget := interface.widget(label, bounds, false, site);
    if widget.id == 0 {
        return false;
    }
    let is_opened := widget.is_activated and state.open != widget.id;
    if widget.is_activated {
        state.open_set(if is_opened { widget.id } else { 0 }, widget.id);
    }
    let is_open := state.open == widget.id;
    state.is_open_seen = state.is_open_seen or is_open;

    if interface.is_drawn(bounds) {
        // The value is what the row is for, so the words give way first, down to half of the room.
        let room := bounds.width - chrome;
        let words := interface.text_cut(role, label, math.max(room - value_width, room * 0.5));
        let rest := room - interface.text_width(role, words);
        let value := interface.text_cut(role, labels[chosen], rest);
        interface.draw(.{ content = .dropdown(.{ chosen = value, is_open }), bounds, state = widget, label = words });
    }
    if not is_open or widget.is_disabled {
        return false;
    }
    let row := state.widgets.count - 1;
    let mut picked := chosen;
    let is_taken := interface.choice_list(
        label,
        labels,
        &mut picked,
        .{ trigger = bounds, is_entered = is_opened, width_minimum = bounds.width },
    );
    interface.open_dismiss(bounds);
    state.last = bounds;
    if not is_taken {
        return false;
    }
    // Back to the row, and not to what takes the place of the option.
    state.focus_to(row);
    state.open = 0;
    *selected = picked;
    return picked != chosen;
};

/// One of an enum's values, by their names.
pub const Interface.dropdown := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    selected: *mut $E,
    site: meta.Location = meta.caller(),
) -> b8
requires meta.kind(E) is .enum
{
    let mut index := value_index(*selected);
    let has_changed := interface.dropdown(label, value_names(E), &mut index, site);
    if has_changed {
        *selected = meta.values(E)[index];
    }
    return has_changed;
};

/// The names of an enum's values as words: `split_row` reads "split row".
pub const value_names := fn(E: type) -> Slice(*String)
requires meta.kind(E) is .enum
{
    const NAMES := {
        let values := meta.values(E);
        let names := meta.arena().push_uninitialized(String, values.count)!;
        for index in 0 .. values.count {
            names[index] = text.replace(meta.arena(), f"{values[index]:?}"[1..], "_", " ")!;
        }
        names
    };
    return NAMES;
};

pub const value_index := fn(value: $E) -> u64
requires meta.kind(E) is .enum
{
    let values := meta.values(E);
    for index in 0 .. values.count {
        if values[index] == value {
            return index;
        }
    }
    unreachable("an enum's value is one of its values");
};

/// Where `trigger` is pressed with `button` or a finger rests on it, or the menu key is pressed while a widget in it that
/// was declared before has the focus, a list of `labels`, of which an empty one is a line. It gives the number
/// of the one that was picked.
pub const Interface.context_menu := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    trigger: Rect,
    labels: Slice(*String),
    button: input.MouseButton = .right,
    site: meta.Location = meta.caller(),
) -> ?u64
requires labels.count > 0
{
    let state := &mut interface.state;
    let key := id_named(interface.identity(), id);
    let given := &state.given;
    let is_button := given.buttons_pressed[meta.enum_value(button)];
    let is_pressed := interface.is_input() and (is_button or state.is_long_pressed);
    let mut is_opened: b8 = false;
    let mut is_entered: b8 = false;
    if is_pressed and state.open != key {
        if let .some(point) := interface.pointer() and trigger.contains(point) {
            interface.open_at = .{ x = point.x, y = point.y };
            is_opened = true;
            // The finger has done what it came for, so lifting it presses nothing.
            state.active = 0;
        }
    }
    let is_asked := given.has_key(.application) or (given.has_key(.f10) and given.is_shifted());
    if interface.is_input() and is_asked and state.open != key and let .some(found) := state.focus_found {
        let focused := state.widgets[found].bounds;
        if trigger.contains(focused.center()) {
            interface.open_at = focused;
            is_opened = true;
            is_entered = true;
        }
    }
    if is_opened {
        state.open_set(key, state.focus);
    }
    if state.open != key {
        return .none;
    }
    return interface.action_list(id, labels, .{ at = interface.open_at, is_pressed, is_opened, is_entered }, site);
};

pub const ActionList := struct {
    /// Its corner, and with a height what it hangs under.
    at: Rect;
    /// Another button than the first was pressed, which closes it as well.
    is_pressed: b8 = false;
    /// It opened in this pass, so the press that did does not close it.
    is_opened: b8 = false;
    /// Its first entry gets the focus.
    is_entered: b8 = false;
};

/// The open list of actions `id`: the part of a menu that `context_menu` and those of `engine/ui/overlay` share.
pub const Interface.action_list := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    labels: Slice(*String),
    options: ActionList,
    site: meta.Location,
) -> ?u64 {
    let state := &mut interface.state;
    state.is_open_seen = true;
    let at := options.at;
    let under: Rect = .{
        x = at.x,
        y = at.far().y,
        width = interface.choices_width(labels, interface.look().padding * 2.0),
    };
    let mut picked: ?u64 = .none;
    if interface.float_begin(id, .{}, under, site, at.y) {
        let mut is_entering := options.is_entered;
        for index in 0 .. labels.count {
            if labels[index] == "" {
                interface.separator();
                continue;
            }
            let first := state.widgets.count;
            if interface.button(labels[index]) {
                picked = .some(index);
            }
            if is_entering and state.widgets.count > first {
                state.focus_to(first);
                is_entering = false;
            }
        }
        interface.panel_end();
    }
    let point := state.pointer.or(.{ -1.0, -1.0 });
    let is_pressed := interface.is_input() and (state.given.is_pointer_pressed or options.is_pressed);
    let is_beside := not state.is_claimed(point) and not at.contains(point);
    if picked is .some(_) {
        state.open_close(true);
    } else if is_pressed and is_beside and not options.is_opened {
        state.open_close(false);
    }
    return picked;
};

/// The pages of a screen side by side. True in the pass that changed `selected`.
pub const Interface.tabs := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    labels: Slice(*String),
    selected: *mut u64,
    site: meta.Location = meta.caller(),
) -> b8
requires labels.count > 0
{
    let state := &mut interface.state;
    let chosen := math.min(*selected, labels.count - 1);
    let parent := state.top();
    // Equal cells while every label fits whole in its share. Past that each takes its own width, on more lines.
    let room := if parent.extent.x > 0.0 { parent.extent.x } else { parent.room.x };
    let mut widest: f32 = 0.0;
    for label in labels {
        widest = math.max(widest, math.ceil(interface.text_width(interface.role(), *label)));
    }
    let count := convert.round_nearest(f32, labels.count);
    let gaps := interface.look().spacing * (count - 1.0);
    let is_wrapping := (widest + interface.selectable_chrome(true)) * count + gaps > room;
    let row: Panel = .{ direction = if is_wrapping { .flow } else { .row }, align = .center, is_frameless = true };
    if not interface.panel_begin(id, row, site) {
        return false;
    }
    let mut has_changed: b8 = false;
    let mut cell: Rect = .{};
    for index in 0 .. labels.count {
        if not is_wrapping {
            interface.size_next(grow());
        }
        let is_picked := interface.selectable(labels[index], index == chosen, true);
        if index == chosen {
            cell = interface.last_bounds();
        } else if is_picked {
            *selected = index;
            has_changed = true;
        }
    }
    let bar := interface.look().focus_bar;
    let mark: Rect = .{
        x = math.round(cell.x),
        y = math.round(cell.far().y - bar),
        width = math.round(cell.width),
        height = bar,
    };
    if interface.is_drawn(mark) {
        interface.draw(.{ content = .underline(.{}), bounds = mark, color = interface.look().style.accent });
    }
    interface.panel_end();
    return has_changed;
};

/// The way here, each step but `current` a button back to it. True in the pass that changed `current`.
pub const Interface.breadcrumb := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    labels: Slice(*String),
    current: *mut u64,
    site: meta.Location = meta.caller(),
) -> b8
requires labels.count > 0
{
    if not interface.panel_begin(id, .{ direction = .row, align = .center, is_frameless = true }, site) {
        return false;
    }
    let here := math.min(*current, labels.count - 1);
    let around := interface.identity();
    let mut has_changed: b8 = false;
    for index in 0 .. labels.count {
        // By its place and not its words: a path such as `/work/nya/nya` repeats them.
        interface.identity_set(id_ordinal(around, index));
        if index > 0 {
            interface.label("/", interface.look().style.text_dim);
        }
        if index == here {
            interface.label(labels[index]);
        } else if interface.button(labels[index]) {
            *current = index;
            has_changed = true;
        }
    }
    interface.panel_end();
    return has_changed;
};

/// Any of a set, one bit of `mask` each. True in the pass that changed it.
pub const Interface.toggle_group := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    labels: Slice(*String),
    mask: *mut u32,
    site: meta.Location = meta.caller(),
) -> b8
requires labels.count > 0 and labels.count <= 32
{
    if not interface.panel_begin(id, .{ direction = .flow, align = .center, is_frameless = true }, site) {
        return false;
    }
    let before := *mask;
    for index in 0 .. labels.count {
        let bit := u32.(1) << convert.exact(u32, index);
        if interface.selectable(labels[index], (*mask & bit) != 0, true) {
            *mask = *mask ^ bit;
        }
    }
    interface.panel_end();
    return *mask != before;
};

/// The pages of something long, from 0: the first, the last and those around `current`. True in the pass that changed
/// it.
pub const Interface.pagination := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    pages: u64,
    current: *mut u64,
    site: meta.Location = meta.caller(),
) -> b8 {
    if not interface.panel_begin(id, .{ direction = .row, align = .center, is_frameless = true }, site) {
        return false;
    }
    let count := math.max(pages, 1);
    let here := math.min(*current, count - 1);
    let mut wanted := here;
    interface.disabled(
        here == 0,
        fn[here, mut wanted](interface) {
            if interface.button("<##previous") {
                wanted = here - 1;
            }
        },
    );
    let mut last: ?u64 = .none;
    let low := if here > PAGES_AROUND { here - PAGES_AROUND } else { 0 };
    let high := math.min(here + PAGES_AROUND, count - 1);
    let is_whole := count <= PAGES_WHOLE;
    // Three runs, so a million pages cost what nine do.
    let runs: Range(u64)[3] = if is_whole {
        .{ 0 .. count, 0 .. 0, 0 .. 0 }
    } else {
        .{ 0 .. 1, math.max(low, 1) .. high + 1, math.max(high + 1, count - 1) .. count }
    };
    for run in &runs {
        for page in *run {
            if let .some(before) := last and page > before + 1 {
                interface.label("...", interface.look().style.text_dim);
            }
            last = .some(page);
            if interface.selectable(f"{page + 1}", page == here, true) {
                wanted = page;
            }
        }
    }
    interface.disabled(
        here + 1 == count,
        fn[here, mut wanted](interface) {
            if interface.button(">##next") {
                wanted = here + 1;
            }
        },
    );
    interface.panel_end();
    let has_changed := wanted != *current;
    *current = wanted;
    return has_changed;
};

/// A name at the left and its value at the right of one row.
pub const Interface.key_value := fn(
    interface: *mut Interface($State, $presenter),
    name: String,
    value: String,
    site: meta.Location = meta.caller(),
) {
    if interface.panel_begin("", .{ direction = .row, align = .center, is_frameless = true }, site) {
        interface.size_next(grow());
        interface.label(name, interface.look().style.text_dim);
        interface.label(value);
        interface.panel_end();
    }
};

/// A message that stays where it is.
pub const Interface.alert := fn(
    interface: *mut Interface($State, $presenter),
    title: String,
    words: String = "",
    is_danger: b8 = false,
    site: meta.Location = meta.caller(),
) {
    // Without a name, so that it shares no measured size with a widget of the same words.
    if interface.panel_begin("", .{ overflow = .wrap }, site) {
        let style := &interface.look().style;
        interface.label(title, if is_danger { style.danger } else { style.text.normal });
        if words != "" {
            interface.label(words, if is_danger { style.danger } else { style.text_dim });
        }
        interface.panel_end();
    }
};

// Dialogs.

pub const Dialog := struct {
    title: String;
    /// On a surface narrower than this many units it is a sheet along the bottom; 0 for never.
    sheet_below: f32 = 0.0;
    is_closed_outside: b8 = false;
};

/// A panel over everything, which takes the input until it is closed: by escape, by the program through `is_open` and,
/// where it says so, by a press beside it.
pub const Interface.dialog := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    options: Dialog,
    is_open: *mut b8,
    $children: fn(interface: *mut Interface(State, presenter)),
    site: meta.Location = meta.caller(),
) {
    if interface.dialog_begin(id, options, is_open, site) {
        children(interface);
        interface.dialog_end();
    }
};

pub const Interface.dialog_begin := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    options: Dialog,
    is_open: *mut b8,
    site: meta.Location = meta.caller(),
) -> b8 {
    let state := &interface.state;
    let is_sheet := options.sheet_below > 0.0 and state.given.size.x < interface.pixels(options.sheet_below);
    let panel: Panel = .{
        anchor = if is_sheet { .bottom } else { .center },
        width = if is_sheet { fixed(state.safe.width / state.scale) } else { fit() },
        title = options.title,
    };
    return interface.modal_begin(id, panel, options.is_closed_outside, is_open, site);
};

pub const Interface.dialog_end := fn(interface: *mut Interface($State, $presenter)) {
    interface.panel_end();
};

/// Any panel as a dialog, for the sheets of `engine/ui/overlay`. `panel_end` closes it.
pub const Interface.modal_begin := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    options: Panel,
    is_closed_outside: b8,
    is_open: *mut b8,
    site: meta.Location,
) -> b8
requires interface.state.containers.count == 1
{
    let state := &mut interface.state;
    let key := id_named(core.ROOT_KEY, id);
    let is_wanted := *is_open;
    if not is_wanted {
        // The focus goes back to what opened it, and not to whatever lies under it at the end.
        if let .some(index) := state.panel_find(key) and state.panels[index].is_dialog_open {
            state.panels[index].is_dialog_open = false;
            state.focus_set(state.panels[index].opener);
        }
        return false;
    }
    let mut appeared: f32 = 1.0;
    if let .some(index) := state.panel_claim(key) {
        appeared = state.panel_appear(index);
        if let .some(returning) := &state.returning and not state.panels[index].is_dialog_open {
            state.panels[index].is_dialog_open = true;
            state.panels[index].opener = returning.opener;
        }
        if not state.panels[index].is_dialog_open {
            state.panels[index].is_dialog_open = true;
            state.panels[index].opener = state.focus;
            // The keys are in it from the start, and not on what lies under it.
            state.focus_first = key;
        }
    }
    // Over every panel of a lower `z` and under the dialog, fading in as that arrives.
    let layer := state.top().layer;
    state.top().layer = 1 + convert.exact(s32, state.panels_below(DIALOG_Z));
    interface.opacity_begin(appeared);
    interface.scrim();
    interface.opacity_end();
    state.top().layer = layer;

    let mut panel := options;
    panel.z = DIALOG_Z;
    panel.is_modal = true;
    if not interface.panel_begin(id, panel, site) {
        return false;
    }
    // Not while a list is open, which that press closes, nor before the dialog has an edge to be outside of.
    let point := state.pointer.or(.{ -1.0, -1.0 });
    let is_beside := is_closed_outside
        and state.given.is_pointer_pressed
        and state.open == 0
        and not state.top().is_hidden
        and not state.top().bounds.contains(point)
        and not state.is_claimed(point);
    // Under another dialog it waits: the keys and the presses are for that one.
    if not state.top().is_inert and (interface.press_take(.cancel) or is_beside) {
        *is_open = false;
        state.cue_set(.close);
    }
    return true;
};

// Fields.

pub const TextInput := struct {
    placeholder: String = "";
    bytes_max: u64 = edit.FIELD_BYTES_MAX;
    is_label_above: b8 = false;
    /// Stars for the letters, nothing of it in the clipboard, and no undo.
    is_masked: b8 = false;
    /// A shortcut was pressed that starts the typing, with everything selected.
    is_typing_started: b8 = false;
    /// The box is filled this far, 0 to 1, behind the letters.
    fill: ?f32 = .none;
};

/// A line of text to edit. True in each pass that changed `value`; `is_submitted` and `is_escaped` say after it how the
/// typing ended.
pub const Interface.text_input := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    value: *mut text.Buffer,
    options: TextInput = .{},
    site: meta.Location = meta.caller(),
) -> b8 {
    let mut target := edit.target_of(value, options.bytes_max);
    return interface.text_input_place(label, &mut target, options, site);
};

pub const Interface.text_input := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    value: *mut text.Fixed($capacity),
    options: TextInput = .{},
    site: meta.Location = meta.caller(),
) -> b8 {
    let mut target := edit.target_of(value, capacity);
    return interface.text_input_place(label, &mut target, options, site);
};

pub const Interface.text_input_place := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    target: *mut edit.Target,
    options: TextInput,
    site: meta.Location,
) -> b8 {
    let state := &mut interface.state;
    let padding := interface.look().padding;
    let role := interface.role();
    let line := interface.look().line_height(role);
    let height := interface.item_height();
    let inset := math.round(math.min(padding * 0.5, (height - line) * 0.5));

    // Above the box the words have a line of their own. A label that shows nothing, "##id", leaves the box the whole
    // widget, so a field fits the cell of a table.
    let words := math.ceil(interface.text_width(role, label));
    let is_bare := words <= 0.0;
    let is_captioned := options.is_label_above and not is_bare;
    let is_whole := options.is_label_above or is_bare;
    let caption := if is_captioned { line + interface.look().spacing } else { 0.0 };
    let chrome := if is_whole { 0.0 } else { padding * 3.0 + height * 3.0 };
    let width := if is_whole { math.max(words, height * 3.0) } else { words + chrome };
    let bounds := interface.place(.{ width, caption + height }, true);

    let shown := interface.text_cut(role, label, bounds.width - chrome);
    let row: Rect = .{ x = bounds.x, y = bounds.y + caption, width = bounds.width, height };
    let beside := math.max(row.width * 0.4, math.ceil(interface.text_width(role, shown)) + padding * 2.0);
    let box_x := if is_whole { row.x + inset } else { math.round(row.x + beside) };
    let box_end := row.far().x - (if is_whole { inset } else { padding });
    let box: Rect = .{
        x = box_x,
        y = row.y + inset,
        width = math.max(box_end - box_x, 1.0),
        height = height - inset * 2.0,
    };

    // The words are part of it, so a click on them starts the typing.
    let widget := interface.widget(label, bounds, false, site);
    state.is_submitted = false;
    state.is_escaped = false;
    if widget.id == 0 {
        return false;
    }
    let is_editing := state.editor.owner == widget.id;
    let is_started := options.is_typing_started and interface.is_input() and not is_editing and not widget.is_disabled;
    let is_tabbed := state.tabbed_take(widget.id);
    if is_started {
        // The focus as well, so the return that ends the typing confirms no other widget.
        state.focus_to(state.widgets.count - 1);
    }
    let is_asked := widget.is_activated or is_started or is_tabbed;
    let mut typed := interface.field(&widget, is_asked, bounds, box, target, options.is_masked);
    if is_started {
        // What it holds is selected, so typing replaces it and an arrow keeps it.
        if state.editor.owner == widget.id {
            state.editor.anchor = 0;
        } else if let .some(waiting) := &mut state.typing_waiting and waiting.id == widget.id {
            waiting.is_whole = true;
        }
    }
    if not interface.is_drawn(bounds) {
        return typed.has_changed;
    }
    typed.drawn.placeholder = options.placeholder;
    // The share is of the number before the typing, and would hide what is selected over it.
    typed.drawn.fill = if typed.drawn.is_editing { .none } else { options.fill };
    // The whole caption and not the cut one, for somebody who hears it.
    typed.drawn.name = present.label_shown(label);
    if is_captioned {
        let inks := &interface.look().style.text;
        interface.draw(
            .{
                content = .label(.{ room = bounds.width }),
                bounds = .{ x = bounds.x, y = bounds.y, width = bounds.width, height = line },
                label = shown,
                color = if widget.is_disabled { inks.disabled } else { inks.normal },
            },
        );
    }
    interface.draw(
        .{ content = .field(typed.drawn), bounds = row, state = widget, label = if is_whole { "" } else { shown } },
    );
    return typed.has_changed;
};

pub const Field := struct {
    has_changed: b8;
    drawn: present.FieldDraw;
};

/// The editing of a field and nothing of its looks, for a widget that has one in it. `is_starting` hands it the
/// keyboard, a press outside of `owner` takes it away, and the text stands in `box`.
pub const Interface.field := fn(
    interface: *mut Interface($State, $presenter),
    widget: *WidgetState,
    is_starting: b8,
    owner: Rect,
    box: Rect,
    target: *mut edit.Target,
    is_masked: b8,
) -> Field {
    let state := &mut interface.state;
    let role := interface.role();
    let margin := math.round(interface.look().padding * 0.5);
    let room := math.max(box.width - margin * 2.0, 1.0);
    let kind: input.TextKind = if is_masked { .password } else { .line };
    let point := state.pointer.or(.{ -1.0, -1.0 });
    let local := interface.mirror_keep_x(point.x, box) - box.x - margin;
    let mut is_editing := state.editor.owner == widget.id;
    let mut has_changed: b8 = false;
    state.field_note(owner);

    let waited := if interface.is_input() { state.typing_waited(widget.id) } else { .none };
    if interface.is_input() and is_editing and state.is_typing_over(widget) {
        has_changed = interface.composition_keep(target, is_masked);
        state.typing_stop();
        is_editing = false;
    } else if interface.is_input()
        and not is_editing
        and (is_starting or waited is .some(_))
        and not widget.is_disabled {
            // By a click the caret stands where that was, and by a key at the end, to write on.
            let was_clicked := if let .some(waiting) := waited { waiting.is_clicked } else { false };
            let is_clicked := was_clicked or (state.given.is_pointer_released and box.contains(point));
            if state.typing_ask(widget.id, is_clicked) {
                let line := interface.line(target.view(), is_masked);
                let caret := if is_clicked {
                    interface.line_offset_at(role, &line, local)
                } else {
                    target.view().count
                };
                state.editor.start(widget.id, caret);
                state.typing_start(widget.id, box, kind);
                if let .some(waiting) := waited {
                    if waiting.is_whole {
                        state.editor.anchor = 0;
                    }
                    // The letters of this pass were meant for it already.
                    is_editing = true;
                }
            }
        }

    if interface.is_input() and is_editing {
        // Again on a tap, which brings back a keyboard the person put away.
        state.typing_start(widget.id, box, kind);
        if is_starting {
            interface.is_typing_tapped = true;
        }
        let given := &state.given;
        let outcome := state.editor.keys_apply(target, given, &state.presses, is_masked, presenter.has_visual_order);
        has_changed = outcome.has_changed;
        if outcome.cue != .none {
            state.cue_set(outcome.cue);
        }

        let is_reached := state.pointer_here() is .some(_);
        let is_pressed := given.is_pointer_pressed and is_reached and box.contains(point);
        let is_held := state.active == widget.id and given.is_pointer_down;
        let is_outside := state.is_typing_dismissed
            or state.typing_waiting is .some(_)
            or (given.is_pointer_pressed and (not is_reached or not owner.contains(point)));
        if is_pressed or is_outside {
            // Kept before the press is measured, which was made on a line that shows it.
            has_changed = interface.composition_keep(target, is_masked) or has_changed;
        }
        if is_pressed or (is_held and given.has_pointer_moved) {
            let line := interface.line(target.view(), is_masked);
            let offset := interface.line_offset_at(role, &line, local + state.editor.scroll);
            state.editor.pointer_apply(target.view(), offset, given, is_pressed, is_held, is_masked);
        }

        // Tab ends the typing as return does, for a program that reads the text once it is over. A confirm that typed
        // something was the space bar.
        let is_returned := given.has_key(.enter) or given.has_key(.keypad_enter);
        let is_confirmed := state.is_confirming and not outcome.is_typing_text;
        let is_cancelled := state.is_cancelling or state.is_cancelling_typing;
        state.is_submitted = state.is_submitted or is_returned;
        if is_returned or state.has_press(.tab) or is_confirmed or is_cancelled or is_outside {
            state.is_escaped = is_cancelled;
            state.typing_stop();
            state.is_cancelling = false;
            state.is_cancelling_typing = false;
            is_editing = false;
        }
    }

    let editor := &mut state.editor;
    let mut line := interface.line(target.view(), is_masked);
    let mut drawn: present.FieldDraw = .{
        bounds = box,
        content = line.words,
        bytes_max = target.bytes_max,
        is_editing,
        is_masked,
    };
    if is_editing {
        editor.clamp(line.source);
        let mut caret := editor.caret;
        let mut anchor := editor.anchor;
        let selected := editor.selection(line.source.count);
        // What an input method composes is the text before it lands, so a password shows none of it.
        let is_composing := not is_masked and state.given.composing.text.count > 0;
        if is_composing and selected.start < selected.end {
            // It stands in the place of what is selected, as it will once it lands.
            line = interface.line(f"{line.source[..selected.start]}{line.source[selected.end..]}", false);
            caret = selected.start;
            anchor = selected.start;
            drawn.content = line.words;
        }
        drawn.caret_x = interface.line_caret_x(role, &line, caret);
        editor.scroll = edit.scroll_to(editor.scroll, drawn.caret_x, interface.line_width(role, &line), room);
        drawn.shift = editor.scroll;
        drawn.caret = line.shown_offset(caret);
        drawn.anchor = line.shown_offset(anchor);
        if selected.start < selected.end and not is_composing {
            drawn.selection = spans_kept(interface.line_spans(role, &line, selected));
        }
        if is_composing {
            let composing := state.given.composing;
            // The system's own numbers, which are not trusted with a sum.
            let from := math.min(u64.(composing.start), composing.text.count);
            let count := math.min(u64.(composing.count), composing.text.count - from);
            drawn.composing = composing.text;
            drawn.composing_selected = from .. from + count;
        }
    }
    return .{ has_changed, drawn };
};

/// Until the end of the frame, past the call that made them.
const spans_kept := fn(spans: edit.Spans) -> Slice(*f32x2) {
    let .value(kept) := context.temporary.push_uninitialized(f32x2, spans.count) else {
        return .{};
    };
    for index in 0 .. spans.count {
        kept[index] = spans[index];
    }
    return kept;
};

pub const Upload := struct {
    /// Where on this site a browser posts the file to, and the path it comes back to.
    action: url.Target;
    return_to: String;
    /// What its picker offers, "image/png,.wav"; empty for every file.
    accept: String = "";
};

/// A page of HTML sends the file itself. On a surface of the program's own it is a button, and true where it was
/// pressed.
pub const Interface.upload := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    options: Upload,
    site: meta.Location = meta.caller(),
) -> b8
requires http.path_is_local(options.action.path()) and http.path_is_local(options.return_to)
{
    let chrome := interface.look().padding * 2.0;
    let bounds := interface.row_place(label, chrome + interface.pixels(UPLOAD_PICKER_WIDTH));
    let widget := interface.widget(label, bounds, false, site);
    let upload: present.UploadDraw = .{
        action = options.action,
        return_to = options.return_to,
        accept = options.accept,
    };
    interface.choice_draw(.upload(upload), &widget, bounds, label, chrome);
    return widget.is_activated;
};
