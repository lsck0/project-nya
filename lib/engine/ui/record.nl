//! The presenter that draws nothing and keeps what it was told: every widget of the last pass as a value, and the pass
//! as text, a line a widget. A test finds a button by its label and presses where it stands, and two dumps show in a
//! diff what moved. It needs no window, no terminal and no font: every letter is one cell wide.
//!
//! ```nya
//! let mut recorder := record.Recorder.create()!;
//! defer recorder.destroy();
//! let mut interface := ui.Interface(record.Recorder, record.PRESENTER).create(&mut recorder);
//! menu(&mut interface);
//! let save := recorder.find(.button, "Save").or_error(.missing)!;
//! io.print(recorder.dump());
//! ```
scope record;

const arena := scope "std/arena";
const convert := scope "std/convert";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const present := scope "engine/ui/present";
const text := scope "std/text";
const url := scope "std/url";
const ui := scope "engine/ui";

/// The widgets of one pass. One past it is counted and not kept.
pub const WIDGETS_MAX: u64 = 4096;

/// What the kept widgets may point at, all together.
const MEMORY_BYTES_MAX: u64 = 4194304;

/// One letter, in the pixels of a terminal's cell, so a recorded layout is the one a terminal gets.
pub const CELL: f32x2 = .{ 8.0, 16.0 };

const NUMBER_WIDGETS: u64 = 0;
const NUMBER_DROPPED: u64 = 1;
const NUMBER_PASSES: u64 = 2;

const RECORDER: live.Kind = .{
    name = "ui recorder",
    numbers = .{ .{ name = "widgets" }, .{ name = "dropped widgets" }, .{ name = "passes" } },
};

pub const Options := struct {
    cell: f32x2 = CELL;
    widgets_max: u64 = WIDGETS_MAX;
    /// Holds the list of widgets, not what they point at.
    memory: *mut arena.Arena = context.allocator;
};

pub const Recorder := struct {
    options: Options;
    /// Holds what the widgets point at, and is reset with them.
    memory: arena.Arena;
    room: Slice(*mut present.WidgetDraw);
    count: u64 = 0;
    /// How many this pass drew that did not fit.
    dropped: u64 = 0;
    object: live.Object;
};

pub const PRESENTER: present.Presenter(Recorder) = .{
    name = "recorder",
    has_visual_order = true,
    can_mirror = true,
    look_build,
    look_use,
    measure,
    advance,
    fit,
    draw,
};

pub const Recorder.create := fn(
    options: Options = .{},
    site: meta.Location = meta.caller(),
) -> Result(Recorder, arena.OutOfMemory)
requires options.cell.x > 0.0 and options.cell.y > 0.0
{
    let room := options.memory.push_uninitialized(present.WidgetDraw, options.widgets_max, site)!;
    let memory := arena.Arena.create(.{ name = "ui recorder", capacity_bytes = MEMORY_BYTES_MAX }, site)!;
    let object := context.live.open(&RECORDER, "recorder", site);
    context.live.capacity_set(object, NUMBER_WIDGETS, options.widgets_max);
    return .{ options, memory, room, object };
};

#resource.Release
pub const Recorder.destroy := fn(recorder: *mut Recorder) {
    context.live.close(recorder.object);
    recorder.memory.destroy();
};

/// Forgets the last pass. Call it before each one, or two passes stand in one list.
pub const Recorder.reset := fn(recorder: *mut Recorder) {
    recorder.memory.reset();
    recorder.count = 0;
    recorder.dropped = 0;
    context.live.set(recorder.object, NUMBER_WIDGETS, 0);
    context.live.add(recorder.object, NUMBER_PASSES, 1);
};

/// The widgets of the pass, in the order they were drawn, valid until the next `reset`.
pub const Recorder.widgets := fn(recorder: *Recorder) -> Slice(*present.WidgetDraw) {
    return recorder.room[..recorder.count];
};

/// The first widget of `kind` whose shown words are `label`, `.none` for any.
pub const Recorder.find := fn(recorder: *Recorder, kind: present.Kind, label: ?String = .none) -> ?*present.WidgetDraw {
    for widget in recorder.widgets() {
        if widget.kind() == kind and widget.label == label.or(widget.label) {
            return widget;
        }
    }
    return .none;
};

/// The topmost widget that takes input at `point` of the surface, which is what a press there reaches.
pub const Recorder.at := fn(recorder: *Recorder, point: f32x2) -> ?*present.WidgetDraw {
    let mut found: ?*present.WidgetDraw = .none;
    for widget in recorder.widgets() {
        // The places are the layout's, which a presenter that mirrors draws reflected.
        let place: f32x2 = if widget.mirror > 0.0 { .{ widget.mirror - point.x, point.y } } else { point };
        let is_hit := widget.state.id != 0 and widget.bounds.intersection(widget.clip).contains(place);
        let is_covered := if let .some(other) := found { other.layer > widget.layer } else { false };
        if is_hit and not is_covered {
            found = widget;
        }
    }
    return found;
};

/// A line for each widget, in the order they were drawn: its kind, `x,y`, `width x height`, the letters `dfha` for
/// disabled, focused, held and activated, and its label. In `memory`.
pub const Recorder.dump := fn(
    recorder: *Recorder,
    memory: *mut arena.Arena = context.temporary,
) -> Result(String, arena.OutOfMemory) {
    let mut out := text.Buffer.create(memory);
    for widget in recorder.widgets() {
        let state := widget.state;
        let disabled := if state.is_disabled { 'd' } else { '-' };
        let focused := if state.is_focused { 'f' } else { '-' };
        let held := if state.is_held { 'h' } else { '-' };
        let activated := if state.is_activated { 'a' } else { '-' };
        let place := f"{pixels(widget.bounds.x):>4},{pixels(widget.bounds.y):<4}";
        let size := f"{pixels(widget.bounds.width):>4}x{pixels(widget.bounds.height):<4}";
        out.write(f"{widget.kind():<12} {place} {size} {disabled}{focused}{held}{activated} {widget.label}\n")!;
    }
    if recorder.dropped > 0 {
        out.write(f"{recorder.dropped} more widgets than the recorder holds\n")!;
    }
    return out.view();
};

const pixels := fn(value: f32) -> s32 {
    return convert.saturate(s32, value);
};

const look_build := fn(recorder: *mut Recorder, _: u64, style: *ui.Style, scale: f32) -> present.Look {
    let mut look := present.look_scale(style, scale);
    // One face of one size: a title differs from a body by its role and not by its height.
    for height in &mut look.line_heights {
        *height = recorder.options.cell.y;
    }
    return look;
};

/// Every depth measures alike.
const look_use := fn(_: *mut Recorder, _: u64) {};

const measure := fn(
    recorder: *mut Recorder,
    _: ui.TextRole,
    content: String,
    room: f32,
    overflow: ui.Overflow,
) -> f32x2 {
    let cell := recorder.options.cell;
    let width := characters_width(cell, content);
    if overflow != .wrap or room <= 0.0 or width <= room {
        return .{ width, cell.y };
    }
    let columns := math.max(math.floor(room / cell.x), 1.0);
    return .{ columns * cell.x, math.ceil(width / (columns * cell.x)) * cell.y };
};

const advance := fn(recorder: *mut Recorder, _: ui.TextRole, content: String, bytes: u64) -> f32 {
    return characters_width(recorder.options.cell, text.truncate(content, bytes));
};

const characters_width := fn(cell: f32x2, content: String) -> f32 {
    let mut count: u32 = 0;
    for _ in content {
        count += 1;
    }
    return convert.round_nearest(f32, count) * cell.x;
};

const fit := fn(recorder: *mut Recorder, _: ui.TextRole, content: String, room: f32) -> u64 {
    let mut width: f32 = 0.0;
    let mut bytes: u64 = 0;
    for character in content {
        width += recorder.options.cell.x;
        if width > room {
            break;
        }
        bytes += text.encode(character).count;
    }
    return bytes;
};

const draw := fn(recorder: *mut Recorder, widget: *present.WidgetDraw) {
    let is_kept := recorder.count < recorder.options.widgets_max
        and recorder.keep(widget) is .value(_);
    if not is_kept {
        if recorder.dropped == 0 {
            log.warn("the ui recorder is full", .{ widgets = recorder.count, label = widget.label });
        }
        recorder.dropped += 1;
        context.live.add(recorder.object, NUMBER_DROPPED, 1);
        return;
    }
    context.live.set(recorder.object, NUMBER_WIDGETS, recorder.count);
};

/// The widget with everything it points at copied, since a label may stand on the stack of who drew it.
const Recorder.keep := fn(recorder: *mut Recorder, widget: *present.WidgetDraw) -> Result(void, arena.OutOfMemory) {
    let memory := &mut recorder.memory;
    let mut kept := *widget;
    kept.label = arena.print(memory, widget.label)!;
    switch &mut kept.content {
        case .panel(panel): {
            let options := pointed_copy(memory, panel.options)!;
            options.title = arena.print(memory, options.title)!;
            panel.options = options;
        };
        case .dropdown(dropdown): {
            dropdown.chosen = arena.print(memory, dropdown.chosen)!;
        };
        case .field(field): {
            field_copy(memory, field)!;
        };
        case .color_picker(picker): {
            field_copy(memory, &mut picker.field)!;
        };
        case .chart(plot): {
            let chart := pointed_copy(memory, plot.chart)!;
            let series := memory.copy(chart.series)!;
            for one in series {
                one.values = memory.copy(one.values)!;
                one.places = memory.copy(one.places)!;
                one.label = arena.print(memory, one.label)!;
            }
            chart.series = series;
            let marks := memory.copy(chart.marks)!;
            for mark in marks {
                mark.label = arena.print(memory, mark.label)!;
            }
            chart.marks = marks;
            plot.chart = chart;
            plot.frame = pointed_copy(memory, plot.frame)!;
        };
        case .icon(icon): {
            *icon = pointed_copy(memory, *icon)!;
        };
        case .qr(code): {
            *code = pointed_copy(memory, *code)!;
        };
        case .menu_item(item): {
            item.hint = arena.print(memory, item.hint)!;
        };
        case .upload(upload): {
            // It was one, so its copy is.
            let .value(action) := url.parse_target(arena.print(memory, f"{upload.action}")!) else {
                unreachable;
            };
            upload.action = action;
            upload.return_to = arena.print(memory, upload.return_to)!;
            upload.accept = arena.print(memory, upload.accept)!;
        };
        case .radial(radial): {
            let items := memory.copy(radial.items)!;
            for item in items {
                *item = arena.print(memory, *item)!;
            }
            radial.items = items;
        };
        case .meter(meter): {
            meter.value = arena.print(memory, meter.value)!;
        };
        case .heat(heat): {
            heat.samples = memory.copy(heat.samples)!;
        };
        case .pair(pair): {
            pair.value = arena.print(memory, pair.value)!;
            pair.unit = arena.print(memory, pair.unit)!;
        };
        case .scrim, .page, .label, .button, .selectable, .toggle, .slider, .radio, .section, .chrome, .grip, .scrollbar: {
        };
        case .rule, .stripe, .underline, .row, .header, .segment, .tag: {
        };
    }
    recorder.room[recorder.count] = kept;
    recorder.count += 1;
};

const field_copy := fn(memory: *mut arena.Arena, field: *mut present.FieldDraw) -> Result(void, arena.OutOfMemory) {
    field.content = arena.print(memory, field.content)!;
    field.composing = arena.print(memory, field.composing)!;
    field.placeholder = arena.print(memory, field.placeholder)!;
    field.selection = memory.copy(field.selection)!;
    field.name = arena.print(memory, field.name)!;
};

const pointed_copy := fn(memory: *mut arena.Arena, value: *$T) -> Result(*mut T, arena.OutOfMemory) {
    let copy := memory.push(T)!;
    *copy = *value;
    return copy;
};
