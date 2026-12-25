//! What a presenter is, R-176: the table of functions the one interface is instantiated over, R-083. The interface lays
//! out, takes input and decides what every widget shows, once. A presenter measures text and draws one finished widget
//! at a time, so the same calls are a GPU window, a terminal or a page of HTML, and none of them can disagree on what a
//! click lands on.
//!
//! ```nya
//! let mut cells := terminal_ui.Cells.create(.{})!;
//! let mut interface := ui.Interface(terminal_ui.Cells, terminal_ui.PRESENTER).create(&mut cells);
//! ```
//!
//! A presenter of a program's own is one more table: write its functions, fill a `Presenter(State)`, and every widget
//! there is goes through it. A program that picks one at run time does so with a `switch` over the instantiations.
scope present;

const chart := scope "engine/ui/desktop/chart";
const math := scope "std/math";
const meta := scope "std/meta";
const qr := scope "std/qr";
const text := scope "std/text";
const url := scope "std/url";
const ui := scope "engine/ui";
const .{ Color, Hsv, TRANSPARENT } := scope "std/color";
const .{ Rect } := scope "std/rect";

/// How far styles nest. Each depth has a look of its own, so popping a style measures nothing again.
pub const LOOKS_MAX: u64 = ui.STYLE_DEPTH_MAX + 1;

/// The spans a selection breaks into where text runs both ways.
pub const SELECTION_SPANS_MAX: u64 = 4;

/// Between the words a widget shows and the rest of its id: "Music 47%##music" shows "Music 47%".
pub const ID_SEPARATOR := "##";

const ELLIPSIS := "\u{2026}";

/// Of the text's colour, over the row of a table the pointer rests on.
pub const ROW_HOVER_ALPHA: f32 = 0.07;

/// Pixels at scale 1 of the strip a scrolling panel keeps for its bar, and that a notch of the wheel moves.
const SCROLL_GUTTER: f32 = 12.0;
const SCROLL_STEP: f32 = 40.0;

pub const color_with_alpha := fn(color: Color, alpha: f32) -> Color {
    let mut changed := color;
    changed.alpha = alpha;
    return changed;
};

/// A grey has no hue, so it takes `hue_of_grey`, or a picker's bar would jump to red on the way through white.
pub const color_hsv := fn(color: Color, hue_of_grey: f32) -> Hsv {
    let mut hsv := color.to_hsv();
    if hsv.saturation == 0.0 {
        hsv.hue = hue_of_grey;
    }
    return hsv;
};

/// Moved in by `amount` on every side, and to no size where that is more than there is.
pub const inset := fn(bounds: Rect, amount: f32) -> Rect {
    let within := bounds.expanded(-amount);
    return .{ x = within.x, y = within.y, width = math.max(within.width, 0.0), height = math.max(within.height, 0.0) };
};

/// A style at one scale: every size in whole pixels, the colours as the style has them.
pub const Look := struct {
    style: ui.Style;
    margin: f32;
    padding: f32;
    spacing: f32;
    radius: f32;
    outline: f32;
    depth: f32;
    pop: f32;
    lift: f32;
    shadow_blur: f32;
    shadow_drop: f32;
    blur: f32;
    page_tile: f32;
    focus_bar: f32;
    item_height: f32;
    rule: f32;
    tracking: f32;
    meter_cell: f32;
    meter_gap: f32;
    meter_height: f32;
    heat_height: f32;
    /// The strip beside the content for the bar that scrolls down, and the one under it for the bar that scrolls across.
    scroll_gutter: f32x2;
    scroll_step: f32;
    title_bar: f32 = 0.0;
    title_inset: f32;
    title_gap: f32;
    /// Of each text role. The presenter fills them in, since only it knows its fonts.
    line_heights: f32[meta.values(ui.TextRole).count] = .{};
};

pub const Look.line_height := fn(look: *Look, role: ui.TextRole) -> f32 {
    return look.line_heights[meta.enum_value(role)];
};

/// The sizes of `style` at `scale`, before a presenter bends them to what it can draw.
pub const look_scale := fn(style: *ui.Style, scale: f32) -> Look {
    assert scale > 0.0;
    let gutter := math.round(SCROLL_GUTTER * scale);
    return .{
        style = *style,
        margin = math.round(style.margin * scale),
        padding = math.round(style.padding * scale),
        spacing = math.round(style.spacing * scale),
        radius = math.round(style.radius * scale),
        outline = math.round(style.outline * scale),
        depth = math.round(style.depth * scale),
        pop = math.round(style.pop * scale),
        lift = math.round(style.lift * scale),
        shadow_blur = math.round(style.shadow_blur * scale),
        shadow_drop = math.round(style.shadow_drop * scale),
        blur = math.round(style.blur * scale),
        page_tile = math.round(style.page_tile * scale),
        // Below one pixel these would not be seen at all.
        focus_bar = math.max(math.round(style.focus_bar * scale), 1.0),
        item_height = math.round(style.item_height * scale),
        rule = math.max(math.round(style.rule * scale), 1.0),
        tracking = math.round(style.tracking * scale),
        meter_cell = math.max(math.round(style.meter_cell * scale), 1.0),
        meter_gap = math.round(style.meter_gap * scale),
        meter_height = math.max(math.round(style.meter_height * scale), 1.0),
        heat_height = math.max(math.round(style.heat_height * scale), 1.0),
        scroll_gutter = .{ gutter, gutter },
        scroll_step = math.round(SCROLL_STEP * scale),
        title_inset = math.round(style.padding * scale),
        title_gap = math.round(style.spacing * scale),
    };
};

/// How a widget stands with the pointer and the keys. A widget nobody can press leaves it at its defaults.
pub const WidgetState := struct {
    /// 0 for a widget that takes no input.
    id: u64 = 0;
    is_disabled: b8 = false;
    is_focused: b8 = false;
    is_held: b8 = false;
    /// It did what it does in this very pass.
    is_activated: b8 = false;
    /// How far each has eased in, 0 to 1.
    focus: f32 = 0.0;
    press: f32 = 0.0;
    /// How far the growth on focus and the bounce on activation have run, 1 at rest.
    pop: f32 = 1.0;
    bounce: f32 = 1.0;
};

/// Which of the four colours the state asks for, on the way between them while it changes.
pub const state_color := fn(colors: *ui.StateColors, state: *WidgetState) -> Color {
    if state.is_disabled {
        return colors.disabled;
    }
    return colors.normal.mixed(colors.focused, state.focus).mixed(colors.pressed, state.press);
};

/// A line of text being edited, in the whole of its bytes and offsets into them.
pub const FieldDraw := struct {
    /// Where the text goes, without the label beside it.
    bounds: Rect;
    /// Hidden characters are already written as dots, so a presenter never sees a password.
    content: String;
    /// What an input method has not finished yet, shown at the caret and part of no value.
    composing: String = "";
    composing_selected: Range(u64) = 0 .. 0;
    placeholder: String = "";
    /// The most bytes it holds, for a client that does its own editing.
    bytes_max: u64;
    caret: u64 = 0;
    /// The other end of the selection, the caret where nothing is selected.
    anchor: u64 = 0;
    /// Pixels the line is scrolled by, so the caret stays inside.
    shift: f32 = 0.0;
    is_editing: b8 = false;
    is_masked: b8 = false;
    /// From the start of the line, before `shift`, in the order the letters are shown.
    caret_x: f32 = 0.0;
    /// The start and end of each run of selected letters, in the same measure.
    selection: Slice(*f32x2) = .{};
    /// The name a posted form carries it under.
    name: String = "";
    /// Of a number within a range, the share of it that is reached.
    fill: ?f32 = .none;
};

/// What a widget shows beyond its label. The variant is the widget's kind.
pub const Content := union {
    /// Dims everything drawn before it.
    scrim;
    /// The ground of the whole surface.
    page;
    panel: PanelDraw;
    label: LabelDraw;
    button;
    selectable: ChoiceDraw;
    toggle: ChoiceDraw;
    slider: SliderDraw;
    radio: ChoiceDraw;
    dropdown: DropdownDraw;
    field: FieldDraw;
    color_picker: PickerDraw;
    chart: ChartDraw;
    icon: *ui.Icon;
    qr: *qr.Code;
    section: MarkDraw;
    /// One square button of a title bar.
    chrome: MarkDraw;
    /// The corner a window is resized by.
    grip: MarkDraw;
    scrollbar: ScrollbarDraw;
    /// A hairline, across or down by whichever side is longer.
    rule;
    /// Paper under every other row of a table.
    stripe;
    /// The mark of the open tab, and a solid bar wherever one is needed.
    underline: UnderlineDraw;
    row: ChoiceDraw;
    menu_item: MenuItemDraw;
    upload: UploadDraw;
    radial: RadialDraw;
    header: HeaderDraw;
    meter: MeterDraw;
    heat: HeatDraw;
    pair: PairDraw;
    segment: ChoiceDraw;
    tag: TagDraw;
};

pub const Kind := meta.Variant(Content);

pub const PanelDraw := struct {
    options: *ui.Panel;
    title_width: f32 = 0.0;
    /// From the panel's corner to its content.
    inset: f32x2 = .{ 0.0, 0.0 };
    /// The height of the title bar, 0 without one.
    bar: f32 = 0.0;
    /// What buttons take of the title bar at its left and at its right.
    title_room: f32x2 = .{ 0.0, 0.0 };
    /// It lies over what was declared before it, so it casts a shadow where the presenter has one.
    is_floating: b8 = false;
};

pub const LabelDraw := struct {
    /// The width it may take, 0 for as much as it wants.
    room: f32 = 0.0;
    overflow: ui.Overflow = .visible;
    align: ui.Align = .start;
    /// Pixels each letter shakes by, and the time that places it.
    shake: f32 = 0.0;
    shake_time: f32 = 0.0;
    /// The size `Interface.label` measured for the shown words in `room`, 0 where it did not measure.
    natural: f32x2 = .{ 0.0, 0.0 };
};

pub const ChoiceDraw := struct {
    is_on: b8;
    /// A selectable that is a tab, whose mark is an underline of its own.
    is_tab: b8 = false;
    /// A toggle drawn as a check box.
    is_box: b8 = false;
};

pub const SliderDraw := struct {
    track: Rect;
    /// 0 to 1 along the track.
    share: f32;
};

pub const DropdownDraw := struct {
    chosen: String;
    is_open: b8;
};

pub const PickerDraw := struct {
    /// Saturation across and value down.
    plane: Rect;
    hue: Rect;
    alpha: Rect;
    swatch: Rect;
    hsv: Hsv;
    value: Color;
    /// The colour as text.
    field: FieldDraw;
};

pub const ChartDraw := struct {
    chart: *chart.Chart;
    frame: *chart.Frame;
};

pub const MarkDraw := struct {
    mark: ui.Mark;
    /// Paper behind the mark, as a button has.
    has_body: b8 = false;
};

pub const Axis := enum u8 {
    across;
    down;
};

pub const ScrollbarDraw := struct {
    /// The whole length the thumb, which is the widget's own rectangle, moves in.
    strip: Rect;
    axis: Axis;
};

pub const UnderlineDraw := struct {
    /// Of a separator, the row its line is centred in, which the style's `separator_skin` fills instead where it has one.
    separated_row: ?Rect = .none;
};

pub const MenuItemDraw := struct {
    /// The keys that do the same, against the right edge.
    hint: String = "";
    is_checked: b8 = false;
    is_submenu: b8 = false;
    is_lit: b8 = false;
};

pub const UploadDraw := struct {
    /// Where on this site the browser posts the file to, and the path it comes back to.
    action: url.Target;
    return_to: String;
    /// What the browser's picker offers, `image/png,.wav`; empty for every file.
    accept: String = "";
};

pub const RadialDraw := struct {
    items: Slice(*String);
    /// The slice that is pointed at.
    lit: ?u64 = .none;
    radius: f32;
    hole: f32;
};

pub const HeaderDraw := struct {
    /// The words alone, without the chevron and the rule.
    is_bare: b8 = false;
};

pub const MeterDraw := struct {
    value: String = "";
    bar: Rect;
    share: f32;
    cells: u64;
    filled: u64;
    tone: ui.Tone;
};

pub const HeatDraw := struct {
    samples: Slice(*f32);
    low: f32;
    high: f32;
    strip: Rect;
    tone: ui.Tone;
};

pub const PairDraw := struct {
    value: String;
    unit: String = "";
};

pub const TagDraw := struct {
    shape: ui.TagShape;
    has_dot: b8 = false;
    tone: Color;
};

/// One widget, whole: where, in which state and what it shows. What it points at stands until `draw` returns.
pub const WidgetDraw := struct {
    content: Content;
    bounds: Rect;
    state: WidgetState = .{};
    role: ui.TextRole = .inherit;
    /// What is shown, the part of the id after `ID_SEPARATOR` already gone.
    label: String = "";
    color: Color = TRANSPARENT;

    // The interface fills these in for every widget.

    opacity: f32 = 1.0;
    /// Where the layout has it, as `bounds` is: a presenter that mirrors turns both round.
    clip: Rect = .{};
    /// The clip is the whole surface, so nothing needs cutting.
    is_unclipped: b8 = true;
    /// A higher layer covers a lower one, whichever was drawn first.
    layer: s32 = 0;
    /// The width of the surface to mirror everything about, for a script read from the right; 0 for none.
    mirror: f32 = 0.0;
    /// How many panels it stands in.
    nesting: u32 = 0;
};

pub const WidgetDraw.kind := fn(widget: *WidgetDraw) -> Kind {
    return meta.variant(widget.content);
};

/// The table. Every function takes the presenter's own state, which holds its surface too.
pub const Presenter := struct(State: type) {
    /// For a log line and a title of the debug window.
    name: String;
    /// A caret walks letters as they are shown and not as they are stored, which text of both directions needs.
    has_visual_order: b8 = false;
    /// It draws `WidgetDraw.mirror`.
    can_mirror: b8 = false;
    /// The sizes the layout uses at this depth of styles, and the presenter's chance to refuse those it cannot draw.
    look_build: fn(state: *mut State, depth: u64, style: *ui.Style, scale: f32) -> Look;
    /// Everything until the next call is measured and drawn in the look of `depth`.
    look_use: fn(state: *mut State, depth: u64);
    /// The size `content` takes in `room`, 0 for no bound.
    measure: fn(state: *mut State, role: ui.TextRole, content: String, room: f32, overflow: ui.Overflow) -> f32x2;
    /// Where the letter after the first `bytes` bytes begins, from the start of the line and within it as a whole, kerning
    /// included: what a caret and a pointer go by.
    advance: fn(state: *mut State, role: ui.TextRole, content: String, bytes: u64) -> f32;
    /// How many leading bytes fit in `room`, all of whole characters.
    fit: fn(state: *mut State, role: ui.TextRole, content: String, room: f32) -> u64;
    draw: fn(state: *mut State, widget: *WidgetDraw);
};

/// The part of a label that is shown.
pub const label_shown := fn(label: String) -> String {
    return if let .some(at) := text.find_last(label, ID_SEPARATOR) { label[..at] } else { label };
};

/// The part of a label that names it, all of it where nothing is set apart.
pub const label_name := fn(label: String) -> String {
    return label[text.find_last(label, ID_SEPARATOR).map(fn(at) at + ID_SEPARATOR.count).or(0)..];
};

/// Whether the letters of a caption may stand apart: each has to be whole alone and follow the one before it from the
/// left. Arabic is joined, Hebrew runs the other way, and a mark belongs to the letter under it, so a caption with one
/// of these is drawn as one run, without tracking.
pub const can_spread := fn(content: String) -> b8 {
    for character in content {
        let letter := u32.(character);
        let stands_alone := letter < 0x0300
            or (0x0370 <= letter and letter < 0x0590 and not (0x0483 <= letter and letter <= 0x0489))
            or (0x1E00 <= letter and letter <= 0x200A)
            or (0x2010 <= letter and letter <= 0x2029)
            or (0x2030 <= letter and letter < 0x20D0)
            or (0x2100 <= letter and letter < 0x2DE0)
            or (0x2E00 <= letter and letter < 0xA000 and not (0x302A <= letter and letter <= 0x302F)
            and letter != 0x3099 and letter != 0x309A)
            or (0xAC00 <= letter and letter < 0xD7B0);
        if not stands_alone {
            return false;
        }
    }
    return true;
};

pub const text_width := fn($presenter: Presenter($State), state: *mut State, role: ui.TextRole, label: String) -> f32 {
    return presenter.measure(state, role, label_shown(label), 0.0, .visible).x;
};

/// What of `label` is shown in `room`: all of it, or its beginning and an ellipsis right after a letter. A cut text
/// lies in `context.temporary`.
pub const text_cut := fn(
    $presenter: Presenter($State),
    state: *mut State,
    role: ui.TextRole,
    label: String,
    room: f32,
) -> String {
    return words_cut(presenter, state, role, label_shown(label), room);
};

/// The same of a text that is no label, in which `##` is as good as any other letters.
pub const words_cut := fn(
    $presenter: Presenter($State),
    state: *mut State,
    role: ui.TextRole,
    shown: String,
    room: f32,
) -> String {
    if presenter.measure(state, role, shown, 0.0, .visible).x <= room {
        return shown;
    }
    let dots := text_width(presenter, state, role, ELLIPSIS);
    let mut fitting := if room > dots { presenter.fit(state, role, shown, room - dots) } else { 0 };

    // A prefix that fits inside its line can be wider alone, by the kerning of the pair that was cut.
    while fitting > 0 limit iterations shown.count {
        let kept := spaces_dropped(shown[..fitting]);
        let cut := f"{kept}{ELLIPSIS}";
        if kept.count == 0 or presenter.measure(state, role, cut, 0.0, .visible).x <= room {
            return cut;
        }
        fitting = text.truncate(kept, kept.count - 1).count;
    }
    return ELLIPSIS;
};

/// `content` without the spaces at its end.
const spaces_dropped := fn(content: String) -> String {
    let bytes := content.bytes();
    let mut count := bytes.count;
    while count > 0 and bytes[count - 1] == ' ' limit iterations bytes.count {
        count -= 1;
    }
    return content[..count];
};
