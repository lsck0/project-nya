//! What a status panel is made of: a section's header, a meter of cells, a strip of heat, a caption over its value, a
//! tag, a slim bar, a callout and a row of joined choices. Each works out everything there is to show, the caption in
//! capitals, how many cells are filled, where the strip lies, so every presenter shows the same and only draws.
//!
//! ```nya
//! interface.header("system");
//! interface.meter("memory", 0.75, .{ value = "45.5/60G", tone = .green });
//! interface.heat_strip("load", history, .{ high = 8.0, tone = .orange });
//! if interface.segmented("range", &.{ "hour", "day", "week" }, &mut range) {
//!     history_load(range);
//! }
//! ```
scope readout;

const convert := scope "std/convert";
const math := scope "std/math";
const meta := scope "std/meta";
const present := scope "engine/ui/present";
const text := scope "std/text";
const ui := scope "engine/ui";
const .{ Color, WHITE } := scope "std/color";
const .{ Rect } := scope "std/rect";

const Interface := ui.Interface;

/// The samples one strip reads, the newest of a longer history.
pub const HEAT_SAMPLES_MAX: u64 = 1024;

/// How far the last filled cell of a meter is lit towards white.
pub const METER_HEAD_SHARE: f32 = 0.40;

/// How much of its tone washes a tag's paper.
pub const TAG_WASH: f32 = 0.16;

/// How much of the tone the coldest column has, so a strip of nothing but zeros still shows as one.
const HEAT_FLOOR_SHARE: f32 = 0.18;

/// Above this share a column glows.
const HEAT_GLOW_START: f32 = 0.8;

const CALLOUT_WASH: f32 = 0.08;
const CALLOUT_EDGE: f32 = 3.0;
const BAR_HEIGHT: f32 = 6.0;
const BAR_WIDTH: f32 = 72.0;

/// Before the caption of a header and of a strip.
const CHEVRON := "> ";

pub const MeterOptions := struct {
    tone: ui.Tone = .accent;
    /// The reading at the end of the row, "75%  45.5/60G".
    value: String = "";
    /// `.none` for as many of the style's `meter_cell` as the row holds.
    cells: ?u64 = .none;
};

pub const HeatOptions := struct {
    tone: ui.Tone = .accent;
    /// What the coldest and the hottest colour stand for. Without a span between them they are 0 and 1.
    low: f32 = 0.0;
    high: f32 = 1.0;
    /// The least width of the caption at scale 1, so that strips under one another begin at one place.
    caption_width: f32 = 0.0;
};

pub const TagOptions := struct {
    shape: ui.TagShape = .chip;
    tone: ui.Tone = .accent;
    /// A dot before the words, which the shape `.dot` always has.
    has_dot: b8 = false;
};

pub const BarOptions := struct {
    tone: ui.Tone = .accent;
    /// The reading after the bar.
    value: String = "";
    /// At scale 1. A bar that fills takes what the reading leaves of the row.
    width: f32 = BAR_WIDTH;
    fills: b8 = false;
};

pub const tone_color := fn(style: *ui.Style, tone: ui.Tone) -> Color {
    return style.tone(tone);
};

/// The colour of a strip where it is `share` hot: the track with a little of the tone, up to the tone itself, and in
/// the hottest fifth on towards white. A `share` that is not finite is cold.
pub const heat_color := fn(style: *ui.Style, tone: ui.Tone, share: f32) -> Color {
    let heat := share_of(share);
    let hot := tone_color(style, tone);
    let warm := style.track.mixed(hot, HEAT_FLOOR_SHARE + (1.0 - HEAT_FLOOR_SHARE) * heat);
    let glow := math.max(heat - HEAT_GLOW_START, 0.0) / (1.0 - HEAT_GLOW_START);
    let head := hot.mixed(WHITE, METER_HEAD_SHARE * 0.5);
    return present.color_with_alpha(warm.mixed(head, glow), 1.0);
};

/// How hot `column` of `columns` is, 0 to 1: the hottest sample it covers, and 0 where it covers none that is a number.
/// With fewer samples than columns, several columns show the same one.
pub const heat_share := fn(heat: *present.HeatDraw, column: u64, columns: u64) -> f32
requires column < columns and heat.high > heat.low
{
    let count := heat.samples.count;
    let start := column * count / columns;
    let end := math.max((column + 1) * count / columns, start + 1);
    let mut hottest: ?f32 = .none;
    for sample in heat.samples[start .. math.min(end, count)] {
        if math.is_finite(*sample) {
            hottest = math.max(hottest.or(*sample), *sample);
        }
    }
    let .some(value) := hottest else {
        return 0.0;
    };
    return math.clamp((value - heat.low) / (heat.high - heat.low), 0.0 ..= 1.0);
};

/// How many of `cells` are filled at `share`: the nearest whole number, but never none while there is something, so
/// that what runs is seen to run. A `share` that is not finite fills none.
pub const meter_filled := fn(share: f32, cells: u64) -> u64 {
    if cells == 0 or share_of(share) == 0.0 {
        return 0;
    }
    let filled := math.round(math.min(share, 1.0) * convert.round_nearest(f32, cells));
    return math.clamp(convert.saturate(u64, filled), 1 ..= cells);
};

/// 0 to 1, and 0 for what is not finite, as the share of a capacity of 0 is.
const share_of := fn(share: f32) -> f32 {
    return if math.is_finite(share) { math.clamp(share, 0.0 ..= 1.0) } else { 0.0 };
};

/// One step under the text around it, so a caption is quieter than what it names.
const caption_role := fn(role: ui.TextRole) -> ui.TextRole {
    return if role == .title { .body } else { .small };
};

/// The words of `label` as a caption shows them.
const caption_of := fn(label: String) -> String {
    let shown := present.label_shown(label);
    return text.to_upper(context.temporary, shown).or(shown);
};

/// With the style's tracking after every letter where the writing allows it, as a presenter spaces a caption.
const caption_width := fn(interface: *mut Interface($State, $presenter), role: ui.TextRole, caption: String) -> f32 {
    let mut letters: u64 = 0;
    for _ in caption {
        letters += 1;
    }
    if letters == 0 {
        return 0.0;
    }
    let tracking := if present.can_spread(caption) { interface.look().tracking } else { 0.0 };
    let spread := tracking * convert.round_nearest(f32, letters);
    return math.ceil(interface.text_width(role, caption) + spread);
};

const line_of := fn(interface: *Interface($State, $presenter), role: ui.TextRole) -> f32 {
    return math.max(interface.look().line_height(role), 1.0);
};

/// What `text_cut` gives of `label` in `room`, where `label_width` is what `text_width` already measured of it, or
/// more: a label that fits is not measured again.
const Interface.text_cut_measured := fn(
    interface: *mut Interface($State, $presenter),
    role: ui.TextRole,
    label: String,
    label_width: f32,
    room: f32,
) -> String {
    if label_width <= room {
        return present.label_shown(label);
    }
    return interface.text_cut(role, label, room);
};

/// `> SYSTEM` over a hairline as wide as the row. A bare one is the words alone.
pub const Interface.header := fn(interface: *mut Interface($State, $presenter), label: String, is_bare: b8 = false) {
    let look := interface.look();
    let role := interface.role();
    let caption := caption_of(label);
    let words := caption_width(interface, role, caption);
    let line := line_of(interface, role);
    let minimum: f32x2 = if is_bare {
        .{ words, line }
    } else {
        .{ caption_width(interface, role, CHEVRON) + words, line + look.spacing + look.rule }
    };
    let bounds := interface.place(minimum, true);
    if not interface.is_drawn(bounds) {
        return;
    }
    interface.draw(
        .{
            content = .header(.{ is_bare }),
            bounds,
            role,
            label = caption,
            color = if is_bare { look.style.text_dim } else { look.style.line },
        },
    );
};

/// A row of cells, `share` of them filled, under its caption and its value.
pub const Interface.meter := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    share: f32,
    options: MeterOptions = .{},
) {
    let look := interface.look();
    let role := caption_role(interface.role());
    let caption := caption_of(label);
    let line := line_of(interface, role);
    let gap := math.round(look.spacing * 0.5);
    let words := caption_width(interface, role, caption) + look.padding;

    // A style may have cells of no size, and a row holds no countless number of them.
    let pitch := math.max(look.meter_cell + look.meter_gap, 1.0);
    let asked := convert.round_nearest(f32, options.cells.or(0)) * pitch - look.meter_gap;
    let value_width := interface.text_width(role, options.value);
    let width := math.max(words + math.ceil(value_width), asked);
    let bounds := interface.place(.{ width, line + gap + look.meter_height }, true);
    if not interface.is_drawn(bounds) {
        return;
    }
    let fitting := convert.saturate(u64, math.floor((bounds.width + look.meter_gap) / pitch));
    let cells := math.max(options.cells.or(fitting), 1);
    let value := interface.text_cut_measured(role, options.value, value_width, math.max(bounds.width - words, 0.0));
    interface.draw(
        .{
            content = .meter(
                .{
                    value,
                    bar = .{
                        x = bounds.x,
                        y = bounds.y + line + gap,
                        width = bounds.width,
                        height = look.meter_height,
                    },
                    share = share_of(share),
                    cells,
                    filled = meter_filled(share, cells),
                    tone = options.tone,
                },
            ),
            bounds,
            role,
            label = caption,
            color = tone_color(&look.style, options.tone),
        },
    );
};

/// A history as colour, the oldest sample at the left. Each column shows the hottest one it covers, so no peak is lost
/// to a narrow row.
pub const Interface.heat_strip := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    samples: Slice(*f32),
    options: HeatOptions = .{},
) {
    let look := interface.look();
    let role := caption_role(interface.role());
    let caption := caption_of(label);
    let own := caption_width(interface, role, CHEVRON) + caption_width(interface, role, caption);
    let column := math.max(own, interface.pixels(options.caption_width)) + look.padding;
    let height := math.max(look.heat_height, line_of(interface, role));
    let bounds := interface.place(.{ column + look.meter_cell * 4.0, height }, true);
    if not interface.is_drawn(bounds) {
        return;
    }
    let has_span := options.high > options.low;
    interface.draw(
        .{
            content = .heat(
                .{
                    samples = samples[samples.count - math.min(samples.count, HEAT_SAMPLES_MAX)..],
                    low = if has_span { options.low } else { 0.0 },
                    high = if has_span { options.high } else { 1.0 },
                    strip = .{
                        x = bounds.x + column,
                        y = bounds.y,
                        width = math.max(bounds.width - column, 0.0),
                        height = bounds.height,
                    },
                    tone = options.tone,
                },
            ),
            bounds,
            role,
            label = caption,
            color = tone_color(&look.style, options.tone),
        },
    );
};

/// A caption over its value, with the unit small behind it.
pub const Interface.pair := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    value: String,
    unit: String = "",
) {
    let look := interface.look();
    let role := interface.role();
    let small := caption_role(role);
    let caption := caption_of(label);
    let unit_width := if unit == "" {
        0.0
    } else {
        math.round(look.padding * 0.5) + math.ceil(interface.text_width(small, unit))
    };
    let value_width := interface.text_width(role, value);
    let reading := math.ceil(value_width) + unit_width;
    let width := math.max(caption_width(interface, small, caption), reading);
    let height := line_of(interface, small) + line_of(interface, role);
    let bounds := interface.place(.{ width, height }, true);
    if not interface.is_drawn(bounds) {
        return;
    }
    let shown := interface.text_cut_measured(role, value, value_width, math.max(bounds.width - unit_width, 0.0));
    interface.draw(
        .{ content = .pair(.{ value = shown, unit }), bounds, role, label = caption, color = look.style.text_dim },
    );
};

/// A word with a frame or a dot, no wider than it needs. The words of a pill are in its tone, since a pill is a status;
/// those of the others are in the colour of text.
pub const Interface.tag := fn(interface: *mut Interface($State, $presenter), label: String, options: TagOptions = .{}) {
    let look := interface.look();
    let role := interface.role();
    let shown := present.label_shown(label);
    let is_framed := options.shape != .dot;
    let has_dot := options.has_dot or not is_framed;
    let line := line_of(interface, role);
    let inset := if is_framed { math.round(look.padding * 0.75) } else { 0.0 };
    let dot := if has_dot { math.round(line * 0.4) + math.round(look.padding * 0.5) } else { 0.0 };
    let width := math.ceil(interface.text_width(role, shown)) + dot + inset * 2.0;
    let height := line + (if is_framed { math.round(look.padding * 0.5) } else { 0.0 });
    let place := interface.place(.{ width, height }, false);
    if not interface.is_drawn(place) {
        return;
    }
    let tone := tone_color(&look.style, options.tone);
    interface.draw(
        .{
            content = .tag(.{ shape = options.shape, has_dot, tone }),
            bounds = .{ x = place.x, y = place.y, width = math.min(width, place.width), height = place.height },
            role,
            label = shown,
            color = if options.shape == .pill { tone } else { look.style.text.normal },
        },
    );
};

/// A slim bar on one line with its reading behind it, for the cell of a table.
pub const Interface.bar := fn(interface: *mut Interface($State, $presenter), share: f32, options: BarOptions = .{})
requires options.width >= 0.0
{
    let look := interface.look();
    let role := interface.role();
    let has_value := options.value != "";
    let gap := if has_value { look.padding } else { 0.0 };
    let words := if has_value { math.ceil(interface.text_width(role, options.value)) } else { 0.0 };
    let asked := interface.pixels(options.width);
    let bounds := interface.place(.{ asked + gap + words, line_of(interface, role) }, options.fills);
    if not interface.is_drawn(bounds) {
        return;
    }
    let length := if options.fills {
        math.max(bounds.width - gap - words, 0.0)
    } else {
        math.min(asked, bounds.width)
    };
    interface.track_draw(
        .{
            x = bounds.x,
            y = math.round(bounds.y + (bounds.height - bar_height(interface)) * 0.5),
            width = length,
            height = bar_height(interface),
        },
        share,
        tone_color(&look.style, options.tone),
    );
    if not has_value {
        return;
    }
    let x := bounds.x + length + gap;
    let room := math.max(bounds.far().x - x, 0.0);
    interface.draw(
        .{
            content = .label(.{ room }),
            bounds = .{ x, y = bounds.y, width = room, height = bounds.height },
            role,
            label = options.value,
            color = look.style.text.normal,
        },
    );
};

const bar_height := fn(interface: *Interface($State, $presenter)) -> f32 {
    return math.max(interface.pixels(BAR_HEIGHT), 1.0);
};

/// An empty bar over all of `bounds` and `share` of it filled with `color`, at least one pixel while there is something.
/// Call it only where `bounds` is drawn.
pub const Interface.track_draw := fn(
    interface: *mut Interface($State, $presenter),
    bounds: Rect,
    share: f32,
    color: Color,
) {
    interface.draw(.{ content = .stripe, bounds, color = interface.look().style.track });
    let filled := share_of(share);
    if filled > 0.0 {
        let width := math.max(math.round(bounds.width * filled), 1.0);
        interface.draw(
            .{
                content = .underline(.{}),
                bounds = .{ x = bounds.x, y = bounds.y, width, height = bounds.height },
                color,
            },
        );
    }
};

/// A panel as wide as the row, washed with `tone` and with an edge of it at the left, for a note among other content.
pub const Interface.callout := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    tone: ui.Tone,
    $content: fn(interface: *mut Interface(State, presenter)),
    site: meta.Location = meta.caller(),
) {
    let style := &interface.look().style;
    let color := tone_color(style, tone);
    let wash := present.color_with_alpha(style.panel.mixed(color, CALLOUT_WASH), 1.0);
    if not interface.panel_begin(id, .{ width = ui.grow(1.0), fill = wash, overflow = .wrap }, site) {
        return;
    }

    // Before the content, so what stands inside covers it. The height is the one the last pass measured.
    let bounds := interface.panel_bounds();
    let edge: Rect = .{
        x = bounds.x,
        y = bounds.y,
        width = math.max(interface.pixels(CALLOUT_EDGE), 1.0),
        height = bounds.height,
    };
    if bounds.height > 0.0 and interface.is_drawn(edge) {
        interface.draw(.{ content = .underline(.{}), bounds = edge, color });
    }
    content(interface);
    interface.panel_end();
};

/// One of `labels`, side by side in parts of one width. True in the pass that changed `selected`; one past the end
/// shows as the last.
pub const Interface.segmented := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    labels: Slice(*String),
    selected: *mut u64,
    site: meta.Location = meta.caller(),
) -> b8
requires labels.count > 0
{
    // The parts nearly touch, so they read as one control and still as separate targets.
    let gap := interface.look().style.spacing * 0.5;
    if not interface.panel_begin(id, .{ direction = .row, align = .center, gap, is_frameless = true }, site) {
        return false;
    }
    let role := interface.role();
    let padding := interface.look().padding;
    let chosen := math.min(*selected, labels.count - 1);

    // The parts share the width equally, so each asks for the widest label's, or that one would be cut.
    let mut widest: f32 = 0.0;
    for label in labels {
        widest = math.max(widest, interface.text_width(role, *label));
    }
    let minimum: f32x2 = .{ math.ceil(widest) + padding * 2.0, interface.item_height() };

    let mut has_changed := false;
    for index in 0 .. labels.count {
        interface.size_next(ui.grow(1.0));
        let bounds := interface.place(minimum, true);
        let state := interface.widget(labels[index], bounds, false, site);
        if interface.is_drawn(bounds) {
            // Room for the widest label holds every one of them, so then none is measured to be cut.
            let room := math.max(bounds.width - padding * 2.0, 0.0);
            let label := interface.text_cut_measured(role, labels[index], widest, room);
            interface.draw(.{ content = .segment(.{ is_on = index == chosen }), bounds, state, role, label });
        }
        if state.is_activated and index != chosen {
            *selected = index;
            has_changed = true;
        }
    }
    interface.panel_end();
    return has_changed;
};
