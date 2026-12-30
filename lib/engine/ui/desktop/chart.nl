//! Lines, bars and dots over shared axes, or a bare sparkline without them.
//!
//! ```nya
//! let mut frames: chart.History = .{};
//! frames.record(seconds, milliseconds);
//! interface.chart("frame time", .{
//!     series = .{ frames.series(.line, "ms") },
//!     marks = .{ .{ value = 16.7, label = "budget", tone = .red } },
//!     x_axis = .elapsed,
//!     has_axes = true,
//! });
//! ```
//!
//! The ranges, the ticks, the colours and the point under the pointer are worked out here once, so a presenter only maps
//! a `Frame` onto its pixels or cells. Tick labels and legend are ordinary labels and rules, which every presenter has.
scope chart;

const convert := scope "std/convert";
const math := scope "std/math";
const meta := scope "std/meta";
const present := scope "engine/ui/present";
const time := scope "std/time";
const ui := scope "engine/ui";
const zone := scope "std/time/zone";
const .{ Color } := scope "std/color";
const .{ Rect } := scope "std/rect";

const Interface := ui.Interface;

/// The points of a series that are shown, the newest ones.
pub const POINTS_MAX: u64 = 256;

pub const SERIES_MAX: u64 = 8;

/// On one axis. Past a dozen a reader counts the labels instead of reading them.
pub const TICKS_MAX: u64 = 12;

/// More levels than these are a series of their own.
pub const MARKS_MAX: u64 = 4;

// Sizes at scale 1.

/// What a chart asks for before its panel has a say.
pub const WIDTH: f32 = 160.0;
pub const LINE_WIDTH: f32 = 2.0;
/// The radius of a scatter's dot.
pub const DOT: f32 = 2.5;
pub const SWATCH: f32 = 8.0;

/// How much of a slot its bars fill. The rest is the gap to the next one.
pub const BAR_SHARE: f32 = 0.7;

/// How strongly a filled line washes the plot under it.
pub const FILL_SHARE: f32 = 0.24;

const SECONDS_MINUTE: f64 = 60.0;
const SECONDS_HOUR: f64 = 3600.0;
const SECONDS_DAY: f64 = 86400.0;
const SECONDS_YEAR: f64 = 31536000.0;

/// From four weeks a clock's labels name the month, since the day would repeat.
const SECONDS_MONTH_LABEL: f64 = 2419200.0;

const NANOSECONDS_PER_SECOND: f64 = 1000000000.0;

/// What an `Instant` spans to either side of 1970, less a day and some for the zone. A time beyond is a number.
const CLOCK_SECONDS_MAX: f64 = 9200000000.0;

/// Whole seconds, minutes, hours, days, weeks, months and years.
const TIME_STEPS: f64[25] = .{
    1.0,
    2.0,
    5.0,
    10.0,
    15.0,
    30.0,
    60.0,
    120.0,
    300.0,
    600.0,
    900.0,
    1800.0,
    3600.0,
    7200.0,
    10800.0,
    21600.0,
    43200.0,
    86400.0,
    172800.0,
    604800.0,
    1209600.0,
    2592000.0,
    7776000.0,
    15552000.0,
    SECONDS_YEAR,
};

const NICE_STEPS: f64[3] = .{ 1.0, 2.0, 5.0 };

/// The bounds of the axes, so that a range has a width that is a number and its steps stay one too.
const X_LIMIT: f64 = 1e300;
const Y_LIMIT: f32 = 3.4028234663852886e38;
const STEP_MIN: f64 = 1e-300;

/// The part of its value a flat series' range is widened by to each side, far above the steps of an `f32`.
const FLAT_SHARE: f64 = 0.001;

/// Of a step, how far beyond an end of the axis a tick still belongs to it.
const TICK_SLACK: f64 = 0.001;

const DECIMALS_MAX: u64 = 6;

/// Beyond it a number is written with an exponent.
const POSITIONAL_MAX: f64 = 1e15;

/// In heights of a line: what a y tick asks for, and the least two of its labels stand apart.
const Y_TICK_LINES: f64 = 2.0;
const Y_LABEL_LINES: f32 = 1.5;

/// How often the x step grows before the labels are given up.
const FIT_TRIES: u64 = 8;

/// A step grown by this lands on the next one: 1 to 2, 2 to 5, 5 to 10, 15 seconds to 30.
const STEP_GROWTH: f64 = 1.5;

/// How much finer than a tick the readout under the pointer is.
const READOUT_PRECISION: f64 = 10.0;

/// In an order that keeps like colours apart.
const TONES: ui.Tone[SERIES_MAX] = .{ .accent, .red, .yellow, .cyan, .violet, .green, .orange, .blue };

pub const Kind := enum u8 {
    line;
    /// From the floor to each point, the bars of several series beside each other.
    bar;
    /// In any order along x.
    scatter;
};

/// What the x of a point means.
pub const XAxis := union {
    /// Thousands are written as `k`, `M` and `G`.
    number;
    /// Seconds, written `45s`, `1:30` or `2:00:00`, with ticks at whole seconds, minutes, hours or days.
    elapsed;
    /// Seconds since 1970, as a time of day in this zone, or as a date where the ticks are days apart.
    clock: zone.Zone;
};

pub const Series := struct {
    /// One that is not finite is a gap: a line stops before it and goes on after it, and it has no bar.
    values: Slice(*f32);
    /// Where each value stands along x, ascending for a line and for bars. A point whose place is not finite is
    /// passed over. Empty puts them at 0, 1, 2 and on.
    places: Slice(*f64) = .{};
    kind: Kind = .line;
    /// What the legend and the readout call it. One without a name is in no legend.
    label: String = "";
    /// `.none` takes the next tone of the style.
    color: ?Color = .none;
    /// The area under a line is washed in its colour.
    is_filled: b8 = false;
};

/// A level across the plot, such as a budget, named in the legend with its value.
pub const Mark := struct {
    value: f32;
    label: String = "";
    tone: ui.Tone = .accent;
};

pub const Span := struct(T: type) {
    low: T;
    high: T;
};

pub const Chart := struct {
    series: Slice(*Series);
    /// One outside the y range is named and not drawn.
    marks: Slice(*Mark) = .{};
    /// `.none`, and a span that is empty, fits the points: x exactly, y rounded out to whole ticks and, for bars with
    /// axes, taking in 0.
    x_span: ?Span(f64) = .none;
    y_span: ?Span(f32) = .none;
    x_axis: XAxis = .number;
    /// Ticks with labels at the left and the bottom. Without them it is a sparkline.
    has_axes: b8 = false;
    /// Of the plot alone, at scale 1; `.none` for four lines of text.
    height: ?f32 = .none;
    /// A line down the plot, where a scrubber stands.
    guide: ?f64 = .none;
};

/// The part of a series that is shown.
pub const Points := struct {
    values: Slice(*f32);
    places: Slice(*f64);
};

pub const Points.x := fn(points: *Points, index: u64) -> f64 {
    return if points.places.count == 0 { convert.round_nearest(f64, index) } else { points.places[index] };
};

/// The point closest to `x` that has a value.
pub const Points.nearest := fn(points: *Points, x: f64) -> ?u64 {
    let mut found: ?u64 = .none;
    let mut least: f64 = 0.0;
    for index in 0 .. points.values.count {
        let distance := math.abs(points.x(index) - x);
        if not math.is_finite(distance) or not math.is_finite(points.values[index]) {
            continue;
        }
        if found is .none or distance < least {
            found = .some(index);
            least = distance;
        }
    }
    return found;
};

pub const Series.recent := fn(series: *Series) -> Points
requires (series.places.count == 0 or series.places.count == series.values.count)
{
    let start := math.subtract_saturate(series.values.count, POINTS_MAX);
    let places := if series.places.count == 0 { series.places } else { series.places[start..] };
    return .{ values = series.values[start..], places };
};

pub const Ticks := struct {
    places: f64[TICKS_MAX] = .{};
    count: u64 = 0;
    /// There were more than have room, so the step has to grow.
    is_over: b8 = false;
};

pub const Ticks.view := fn(ticks: *Ticks) -> Slice(*f64) {
    return ticks.places[..ticks.count];
};

/// The pointer on the plot, there only while some series has a point to read out.
pub const Hover := struct {
    x: f64;
};

/// What a presenter needs to put a chart on a plot of any size: `high` is above `low` on both axes, and all four are
/// finite.
pub const Frame := struct {
    x_low: f64 = 0.0;
    x_high: f64 = 1.0;
    y_low: f32 = 0.0;
    y_high: f32 = 1.0;
    /// Where bars stand: 0, or the end of the y range closest to it.
    bar_floor: f32 = 0.0;
    /// The least x between two bars of one series.
    bar_slot: f64 = 1.0;
    bar_series: u64 = 0;
    /// Which of the bars in a slot a series has.
    bar_places: u64[SERIES_MAX] = .{};
    colors: Color[SERIES_MAX] = .{};
    x_ticks: Ticks = .{};
    y_ticks: Ticks = .{};
    hover: ?Hover = .none;
};

pub const Frame.holds := fn(frame: *Frame, x: f64) -> b8 {
    return math.is_finite(x) and frame.x_low <= x and x <= frame.x_high;
};

/// Where `x` stands in `plot`, outside of it for an `x` the frame does not hold.
pub const Frame.x_at := fn(frame: *Frame, plot: Rect, x: f64) -> f32 {
    let share := (x - frame.x_low) / (frame.x_high - frame.x_low);
    return convert.saturate(f32, f64.(plot.x) + share * f64.(plot.width));
};

/// How far up the plot `value` stands, 0 to 1. One outside the range stands at its end.
pub const Frame.y_share := fn(frame: *Frame, value: f32) -> f32 {
    let low := f64.(frame.y_low);
    let share := (f64.(value) - low) / (f64.(frame.y_high) - low);
    return convert.round_nearest(f32, math.clamp(share, 0.0 ..= 1.0));
};

pub const Frame.y_at := fn(frame: *Frame, plot: Rect, value: f32) -> f32 {
    return plot.far().y - plot.height * frame.y_share(value);
};

pub const Frame.bar_width := fn(frame: *Frame, plot: Rect) -> f32
requires frame.bar_series > 0
{
    let slot := frame.bar_slot / (frame.x_high - frame.x_low) * f64.(plot.width);
    return convert.saturate(f32, slot) * BAR_SHARE / convert.round_nearest(f32, frame.bar_series);
};

/// From the x of a point to the left edge of the bar that series number `index` has there.
pub const Frame.bar_offset := fn(frame: *Frame, plot: Rect, index: u64) -> f32 {
    let before := convert.round_nearest(f32, frame.bar_places[index]);
    return frame.bar_width(plot) * (before - 0.5 * convert.round_nearest(f32, frame.bar_series));
};

/// The newest points of something recorded once a tick. Each is stored twice, half the room apart, so what is shown is
/// always one piece and a series reads it in place.
pub const History := struct {
    places: f64[2 * POINTS_MAX] = .{};
    values: f32[2 * POINTS_MAX] = .{};
    start: u64 = 0;
    count: u64 = 0;
};

pub const History.record := fn(history: *mut History, x: f64, value: f32) {
    let slot := (history.start + history.count) % POINTS_MAX;
    for copy in u64.(0) .. 2 {
        history.places[slot + copy * POINTS_MAX] = x;
        history.values[slot + copy * POINTS_MAX] = value;
    }
    if history.count < POINTS_MAX {
        history.count += 1;
    } else {
        history.start = (history.start + 1) % POINTS_MAX;
    }
};

/// It reads the history where it lies, so it stands until the next `record`.
pub const History.series := fn(history: *History, kind: Kind = .line, label: String = "") -> Series {
    let end := history.start + history.count;
    return .{
        values = history.values[history.start .. end],
        places = history.places[history.start .. end],
        kind,
        label,
    };
};

// Steps and ticks.

/// The smallest step from `raw` on that the axis writes well: 1, 2 or 5 times a power of ten, or a whole unit of time.
const step_from := fn(axis: *XAxis, raw: f64) -> f64 {
    if not math.is_finite(raw) or raw <= 0.0 {
        return 1.0;
    }
    if *axis is .number {
        return step_decimal(raw);
    }
    if raw < 1.0 {
        // A clock shows no part of a second, so a finer step would write one time twice.
        return if *axis is .elapsed { step_decimal(raw) } else { 1.0 };
    }
    for step in &TIME_STEPS {
        if *step >= raw {
            return *step;
        }
    }
    return step_decimal(raw / SECONDS_YEAR) * SECONDS_YEAR;
};

const step_decimal := fn(raw: f64) -> f64 {
    let wanted := math.max(raw, STEP_MIN);
    let magnitude := math.pow(10.0, math.floor(math.log10(wanted)));
    let leading := wanted / magnitude;
    // What lies this little over a step is the rounding of the division.
    for nice in &NICE_STEPS {
        if leading <= *nice + 0.0001 {
            return *nice * magnitude;
        }
    }
    return 10.0 * magnitude;
};

/// The multiples of `step` from `low` to `high`. A clock's fall on the hours and days of its zone, also across the night
/// in which its clocks are put forward or back.
const ticks_between := fn(axis: *XAxis, low: f64, high: f64, step: f64) -> Ticks
requires step > 0.0
{
    let offset := zone_offset(axis, low);
    // A range is kept in fewer digits than its ticks, so the ones at its very ends may lie a hair beyond.
    let slack := step * TICK_SLACK;
    let first := math.ceil((low + offset - slack) / step) * step;
    let mut ticks: Ticks = .{};
    // One more at each end, for a place that a change of the clocks moves out of the range or onto another.
    for index in 0 .. TICKS_MAX + 2 {
        let shown := first + convert.round_nearest(f64, index) * step;
        let own := if step > SECONDS_HOUR { zone_offset(axis, shown - offset) } else { offset };
        let mut place := shown - own;
        let local := place + zone_offset(axis, place);
        if step > SECONDS_HOUR and local < shown {
            // The clocks skip this hour, as where they go forward at midnight: the day begins with the change.
            place = shown - (local - place);
        }
        if place > high + slack {
            break;
        }
        let is_new := ticks.count == 0 or place > ticks.places[ticks.count - 1];
        if place < low - slack or not is_new {
            continue;
        }
        if ticks.count == TICKS_MAX {
            ticks.is_over = true;
            break;
        }
        ticks.places[ticks.count] = place;
        ticks.count += 1;
    }
    return ticks;
};

// Labels.

/// `value` with as many digits after the point as a step of `step` has, and never `-0`.
const decimal_text := fn(value: f64, step: f64) -> String {
    let shown := if math.abs(value) < step * 1e-6 { 0.0 } else { value };
    if math.abs(shown) >= POSITIONAL_MAX {
        let exponent := math.floor(math.log10(math.abs(shown)));
        return f"{shown / math.pow(10.0, exponent):.2}e{exponent:.0}";
    }
    let decimals := if step >= 1.0 or step <= 0.0 {
        0
    } else {
        math.min(convert.saturate(u64, math.ceil(-math.log10(step) - 1e-9)), DECIMALS_MAX)
    };
    return switch decimals {
        case 0: { f"{shown:.0}" };
        case 1: { f"{shown:.1}" };
        case 2: { f"{shown:.2}" };
        case 3: { f"{shown:.3}" };
        case 4: { f"{shown:.4}" };
        case 5: { f"{shown:.5}" };
        case _: { f"{shown:.6}" };
    };
};

/// A step of thousands writes thousands, so a tick reads `12k`.
const number_text := fn(value: f64, step: f64) -> String {
    if step >= 1e9 {
        return f"{decimal_text(value / 1e9, step / 1e9)}G";
    }
    if step >= 1e6 {
        return f"{decimal_text(value / 1e6, step / 1e6)}M";
    }
    if step >= 1e3 {
        return f"{decimal_text(value / 1e3, step / 1e3)}k";
    }
    return decimal_text(value, step);
};

const elapsed_text := fn(value: f64, step: f64) -> String {
    if step < 1.0 {
        return f"{decimal_text(value, step)}s";
    }
    let seconds := convert.saturate(u64, math.round(math.abs(value)));
    let sign := if value < 0.0 and seconds > 0 { "-" } else { "" };
    let minutes := seconds / 60;
    let hours := seconds / 3600;
    if step >= SECONDS_DAY {
        return f"{sign}{seconds / 86400}d";
    }
    if seconds < 60 and step < SECONDS_MINUTE {
        return f"{sign}{seconds}s";
    }
    if hours == 0 {
        return f"{sign}{minutes}:{seconds % 60:0>2}";
    }
    if step >= SECONDS_MINUTE {
        return f"{sign}{hours}:{minutes % 60:0>2}";
    }
    return f"{sign}{hours}:{minutes % 60:0>2}:{seconds % 60:0>2}";
};

/// `.none` for a time no `Instant` holds.
const instant_at := fn(seconds: f64) -> ?time.Instant {
    if not math.is_finite(seconds) or math.abs(seconds) >= CLOCK_SECONDS_MAX {
        return .none;
    }
    let count := convert.round_nearest(s64, math.round(seconds * NANOSECONDS_PER_SECOND));
    return .some(time.EPOCH + time.nanoseconds(count));
};

const clock_text := fn(place: *zone.Zone, value: f64, step: f64, is_readout: b8) -> String {
    let .some(instant) := instant_at(value) else {
        return number_text(value, step);
    };
    let (date, clock) := {
        let civil := place.local(instant).civil;
        (civil.date, civil.time)
    };
    if is_readout {
        return f"{date} {clock.to_second()}";
    }
    if step < SECONDS_MINUTE {
        return f"{clock.to_second()}";
    }
    if step < SECONDS_DAY {
        return f"{clock.hour:0>2}:{clock.minute:0>2}";
    }
    if step < SECONDS_MONTH_LABEL {
        return f"{date.month:0>2}-{date.day:0>2}";
    }
    return f"{date.year:0>4}-{date.month:0>2}";
};

const x_text := fn(axis: *XAxis, value: f64, step: f64, is_readout: b8 = false) -> String {
    if not math.is_finite(value) {
        return "-";
    }
    return switch axis {
        case .number: { number_text(value, if is_readout { step / READOUT_PRECISION } else { step }) };
        case .elapsed: { elapsed_text(value, if is_readout { math.min(step, 1.0) } else { step }) };
        case .clock(place): { clock_text(place, value, step, is_readout) };
    };
};

/// The x a clock's ticks are moved by, so they fall on whole hours and days of its zone.
const zone_offset := fn(axis: *XAxis, x: f64) -> f64 {
    let .clock(place) := axis else {
        return 0.0;
    };
    let .some(instant) := instant_at(x) else {
        return 0.0;
    };
    return f64.(place.kind_at(instant).offset_seconds);
};

// The frame.

/// `span` where it has a width to show.
const span_given := fn(span: ?Span($T)) -> ?Span(T) {
    let given := span?;
    return if given.low < given.high { .some(given) } else { .none };
};

const Extent := struct {
    x: Span(f64);
    y: Span(f32);
};

/// The ranges the points take, the colours, and the places of the bars. The ticks come later, once the plot's size is
/// known.
const frame_fit := fn(plotted: *Chart, style: *ui.Style) -> Frame {
    let mut frame: Frame = .{};
    let mut extent: ?Extent = .none;
    let mut slot: ?f64 = .none;
    for index in 0 .. plotted.series.count {
        let series := &plotted.series[index];
        let points := series.recent();
        frame.colors[index] = series.color.or(style.tone(TONES[index]));
        if series.kind == .bar {
            frame.bar_places[index] = frame.bar_series;
            frame.bar_series += 1;
        }
        for point in 0 .. points.values.count {
            let x := points.x(point);
            let y := points.values[point];
            if not math.is_finite(x) or not math.is_finite(y) {
                continue;
            }
            extent = .some(
                if let .some(seen) := extent {
                    .{
                        x = .{ low = math.min(seen.x.low, x), high = math.max(seen.x.high, x) },
                        y = .{ low = math.min(seen.y.low, y), high = math.max(seen.y.high, y) },
                    }
                } else {
                    .{ x = .{ low = x, high = x }, y = .{ low = y, high = y } }
                },
            );
            if series.kind == .bar and point > 0 {
                let apart := x - points.x(point - 1);
                if math.is_finite(apart) and apart > 0.0 {
                    slot = .some(math.min(slot.or(apart), apart));
                }
            }
        }
    }

    let fitted := extent.or(.{ x = .{ low = 0.0, high = 1.0 }, y = .{ low = 0.0, high = 1.0 } });
    let mut x := fitted.x;
    let mut y := fitted.y;
    frame.bar_slot = slot.or(1.0);
    if frame.bar_series > 0 {
        // Half a slot to either side, so the first and the last bar are whole.
        x = .{ low = x.low - frame.bar_slot * 0.5, high = x.high + frame.bar_slot * 0.5 };
        if plotted.has_axes {
            y = .{ low = math.min(y.low, 0.0), high = math.max(y.high, 0.0) };
        }
    }
    x = span_given(plotted.x_span).or(x);
    y = span_given(plotted.y_span).or(y);

    frame.set_x(x);
    frame.set_y(y, plotted.has_axes);
    return frame;
};

/// A single x stands in the middle of its range.
const Frame.set_x := fn(frame: *mut Frame, x: Span(f64)) {
    let low := math.clamp(x.low, -X_LIMIT ..= X_LIMIT);
    let high := math.clamp(x.high, -X_LIMIT ..= X_LIMIT);
    let pad := if low < high { 0.0 } else { math.max(math.abs(low) * FLAT_SHARE, 0.5) };
    frame.x_low = low - pad;
    frame.x_high = high + pad;
};

/// A flat series stands in the middle where there are axes, so that its tick reads its value, and on the floor of a
/// sparkline.
const Frame.set_y := fn(frame: *mut Frame, y: Span(f32), has_axes: b8) {
    let mut low := math.clamp(y.low, -Y_LIMIT ..= Y_LIMIT);
    let mut high := math.clamp(y.high, -Y_LIMIT ..= Y_LIMIT);
    if high <= low {
        let pad := math.max(math.abs(low) * convert.round_nearest(f32, FLAT_SHARE), 1.0);
        // Next to the largest number there is room on one side only.
        let has_room := high <= Y_LIMIT - pad;
        if has_room {
            high += pad;
        }
        if (has_axes and low >= pad - Y_LIMIT) or not has_room {
            low -= pad;
        }
    }
    frame.y_low = low;
    frame.y_high = high;
    frame.bar_floor = math.clamp(0.0, low ..= high);
};

/// Sets the y ticks for a plot this high and gives their step. A range that was fitted is rounded out to them.
const Frame.y_ticks_set := fn(frame: *mut Frame, plotted: *Chart, height: f32, line: f32) -> f64 {
    let axis: XAxis = .number;
    let low := f64.(frame.y_low);
    let high := f64.(frame.y_high);
    let room := f64.(math.max(line, 1.0)) * Y_TICK_LINES;
    let wanted := math.floor(math.clamp(f64.(height) / room, 2.0 ..= 11.0));
    let is_fitted := span_given(plotted.y_span) is .none;
    let mut step := step_from(&axis, (high - low) / wanted);
    // Rounding out can add a tick, so the step grows until every label has room.
    for _ in 0 .. TICKS_MAX {
        if is_fitted {
            frame.y_low = convert.saturate(f32, math.floor(low / step) * step);
            frame.y_high = convert.saturate(f32, math.ceil(high / step) * step);
            frame.bar_floor = math.clamp(0.0, frame.y_low ..= frame.y_high);
        }
        frame.y_ticks = ticks_between(&axis, f64.(frame.y_low), f64.(frame.y_high), step);
        if frame.y_ticks.count <= 2 {
            break;
        }
        let gaps := convert.round_nearest(f32, frame.y_ticks.count - 1);
        if not frame.y_ticks.is_over and gaps * math.max(line, 1.0) * Y_LABEL_LINES <= height {
            break;
        }
        step = step_from(&axis, step * STEP_GROWTH);
    }
    return step;
};

const TickLabel := struct {
    words: String = "";
    bounds: Rect = .{};
};

const TickLabels := TickLabel[TICKS_MAX];

/// Sets the x ticks of `plot` and gives their step and their labels, which stand side by side in `row`. Where not even
/// two fit there are no ticks.
const x_ticks_set := fn(
    interface: *mut Interface($State, $presenter),
    frame: *mut Frame,
    axis: *XAxis,
    plot: Rect,
    row: Rect,
    gap: f32,
) -> (f64, TickLabels) {
    let span := frame.x_high - frame.x_low;
    let mut labels: TickLabels = .{};

    // The label at the far end tells how many may fit.
    let sample := x_text(axis, frame.x_high, step_from(axis, span / 4.0));
    let width := math.max(interface.text_width(.small, sample) + gap * 2.0, 1.0);
    let wanted := math.floor(math.clamp(plot.width / width, 1.0 ..= 11.0));
    let mut step := step_from(axis, span / f64.(wanted));

    for _ in 0 .. FIT_TRIES {
        frame.x_ticks = ticks_between(axis, frame.x_low, frame.x_high, step);
        let mut fits := not frame.x_ticks.is_over;
        let mut end := row.x - gap;
        for index in 0 .. frame.x_ticks.count {
            let words := x_text(axis, frame.x_ticks.places[index], step);
            let taken := math.ceil(interface.text_width(.small, words));
            let centered := math.round(frame.x_at(plot, frame.x_ticks.places[index]) - taken * 0.5);
            let x := math.clamp(centered, row.x ..= math.max(row.far().x - taken, row.x));
            labels[index] = .{ words, bounds = .{ x, y = row.y, width = taken, height = row.height } };
            fits = fits and x >= end + gap;
            end = x + taken;
        }
        if fits {
            return (step, labels);
        }
        step = step_from(axis, step * STEP_GROWTH);
    }
    frame.x_ticks = .{};
    return (step, labels);
};

const hover_find := fn(plotted: *Chart, frame: *Frame, plot: Rect, pointer: f32x2) -> ?Hover {
    if plot.width <= 0.0 or not plot.contains(pointer) {
        return .none;
    }
    let share := f64.((pointer.x - plot.x) / plot.width);
    let x := frame.x_low + share * (frame.x_high - frame.x_low);
    for series in plotted.series {
        if series.recent().nearest(x) is .some(_) {
            return .some(.{ x });
        }
    }
    return .none;
};

/// The x of the first series that has a point there, then the name and value of each.
const readout_text := fn(plotted: *Chart, hover: Hover, x_step: f64, y_step: f64) -> String {
    let mut words := "";
    for series in plotted.series {
        let points := series.recent();
        let .some(index) := points.nearest(hover.x) else {
            continue;
        };
        if words == "" {
            words = x_text(&plotted.x_axis, points.x(index), x_step, true);
        }
        let value := number_text(f64.(points.values[index]), y_step / READOUT_PRECISION);
        let space := if series.label == "" { "" } else { " " };
        words = f"{words}  {series.label}{space}{value}";
    }
    return words;
};

// Drawing.

const label_draw := fn(
    interface: *mut Interface($State, $presenter),
    bounds: Rect,
    words: String,
    color: Color,
    align: ui.Align = .start,
) {
    interface.draw(.{ content = .label(.{ room = bounds.width, align }), bounds, role = .small, label = words, color });
};

/// The row above the plot, filled from its left end.
const Legend := struct {
    row: Rect;
    x: f32;
    gap: f32;
    ink: Color;
};

/// One entry: a swatch of `height` in `color`, then `name`. False once the row is full.
const Legend.entry := fn(
    legend: *mut Legend,
    interface: *mut Interface($State, $presenter),
    name: String,
    color: Color,
    height: f32,
) -> b8 {
    let row := legend.row;
    let swatch := math.round(interface.pixels(SWATCH));
    let words_x := legend.x + swatch + legend.gap * 0.5;
    let room := row.far().x - words_x;
    if room < swatch {
        return false;
    }
    let words := interface.text_cut(.small, name, room);
    let width := math.ceil(interface.text_width(.small, words));
    interface.draw(
        .{
            content = .rule,
            bounds = .{ x = legend.x, y = math.round(row.y + (row.height - height) * 0.5), width = swatch, height },
            color,
        },
    );
    label_draw(interface, .{ x = words_x, y = row.y, width, height = row.height }, words, legend.ink);
    legend.x = words_x + width + legend.gap * 2.0;
    return true;
};

const legend_draw := fn(
    interface: *mut Interface($State, $presenter),
    plotted: *Chart,
    frame: *Frame,
    row: Rect,
    gap: f32,
    y_step: f64,
) {
    let style := &interface.look().style;
    let mut legend: Legend = .{ row, x = row.x, gap, ink = style.text_dim };
    let swatch := math.round(interface.pixels(SWATCH));
    for index in 0 .. plotted.series.count {
        let name := plotted.series[index].label;
        if name != "" and not legend.entry(interface, name, frame.colors[index], swatch) {
            return;
        }
    }
    // A dash, as the mark itself is a level and no area.
    let dash := math.max(math.round(interface.pixels(LINE_WIDTH)), 1.0);
    for mark in plotted.marks {
        let value := number_text(f64.(mark.value), y_step / READOUT_PRECISION);
        let name := if mark.label == "" { value } else { f"{mark.label} {value}" };
        if not legend.entry(interface, name, style.tone(mark.tone), dash) {
            return;
        }
    }
};

const marks_draw := fn(interface: *mut Interface($State, $presenter), plotted: *Chart, frame: *Frame, plot: Rect) {
    let height := math.max(math.round(interface.pixels(1.0)), 1.0);
    for mark in plotted.marks {
        if not math.is_finite(mark.value) or mark.value < frame.y_low or mark.value > frame.y_high {
            continue;
        }
        let lowest := math.max(plot.far().y - height, plot.y);
        let y := math.clamp(math.round(frame.y_at(plot, mark.value)), plot.y ..= lowest);
        interface.draw(
            .{
                content = .rule,
                bounds = .{ x = plot.x, y, width = plot.width, height },
                color = interface.look().style.tone(mark.tone),
            },
        );
    }
};

/// Draws `plotted`, which is read during the call and not kept. While the pointer is on the plot the legend's row reads
/// the nearest points out, so that it stays in one place; a chart with no legend shows them in a tooltip.
@trace("ui.chart")
pub const Interface.chart := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    plotted: Chart,
    site: meta.Location = meta.caller(),
)
requires plotted.series.count <= SERIES_MAX and plotted.marks.count <= MARKS_MAX
{
    let look := interface.look();
    let style := &look.style;
    let line := look.line_height(.small);
    let gap := math.max(math.round(look.spacing * 0.5), 1.0);

    let mut has_legend := plotted.marks.count > 0;
    for series in plotted.series {
        has_legend = has_legend or series.label != "";
    }
    let height := switch plotted.height {
        case .some(units): { interface.pixels(units) };
        case .none: { math.round(look.line_height(interface.role()) * 4.0) };
    };
    let legend_height := if has_legend { line + gap } else { 0.0 };
    let axis_height := if plotted.has_axes { line + gap } else { 0.0 };
    let bounds := interface.place(.{ interface.pixels(WIDTH), height + legend_height + axis_height }, true);
    if not interface.is_drawn(bounds) {
        return;
    }

    let mut frame := frame_fit(&plotted, style);
    let mut plot: Rect = .{ x = bounds.x, y = bounds.y + legend_height, width = bounds.width, height };
    let mut x_step := (frame.x_high - frame.x_low) / READOUT_PRECISION;
    let mut y_step := (f64.(frame.y_high) - f64.(frame.y_low)) / READOUT_PRECISION;
    let mut x_labels: TickLabels = .{};
    let mut y_labels: TickLabels = .{};
    if plotted.has_axes {
        y_step = frame.y_ticks_set(&plotted, height, line);
        let mut column: f32 = 0.0;
        // Each label is made once, for the width of the column here and for the drawing below.
        for index in 0 .. frame.y_ticks.count {
            let words := number_text(frame.y_ticks.places[index], y_step);
            y_labels[index] = .{ words };
            let width := interface.text_width(.small, words);
            column = math.max(column, math.ceil(width) + gap);
        }
        // The labels' column may not take half of a narrow chart.
        if column < plot.width * 0.5 {
            plot.x += column;
            plot.width -= column;
        } else {
            frame.y_ticks = .{};
        }
        let row: Rect = .{ x = bounds.x, y = plot.far().y + gap, width = bounds.width, height = line };
        (x_step, x_labels) = x_ticks_set(interface, &mut frame, &plotted.x_axis, plot, row, gap);
    }
    if let .some(pointer) := interface.pointer() {
        frame.hover = hover_find(&plotted, &frame, plot, pointer);
    }

    interface.draw(
        .{
            content = .chart(.{ chart = &plotted, frame = &frame }),
            bounds = plot,
            label = present.label_shown(label),
            color = frame.colors[0],
        },
    );
    marks_draw(interface, &plotted, &frame, plot);
    if let .some(guide) := plotted.guide and frame.holds(guide) {
        let width := math.max(math.round(interface.pixels(LINE_WIDTH)), 1.0);
        let last := math.max(plot.far().x - width, plot.x);
        let x := math.clamp(math.round(frame.x_at(plot, guide) - width * 0.5), plot.x ..= last);
        interface.draw(
            .{ content = .rule, bounds = .{ x, y = plot.y, width, height = plot.height }, color = style.accent },
        );
    }

    for index in 0 .. frame.y_ticks.count {
        let centered := math.round(frame.y_at(plot, convert.saturate(f32, frame.y_ticks.places[index])) - line * 0.5);
        let y := math.clamp(centered, plot.y ..= math.max(plot.far().y - line, plot.y));
        let place: Rect = .{ x = bounds.x, y, width = plot.x - bounds.x - gap, height = line };
        label_draw(interface, place, y_labels[index].words, style.text_dim, .end);
    }
    for tick in &x_labels[..frame.x_ticks.count] {
        label_draw(interface, tick.bounds, tick.words, style.text_dim);
    }

    let row: Rect = .{ x = plot.x, y = bounds.y, width = bounds.far().x - plot.x, height = line };
    if let .some(hover) := frame.hover {
        let words := readout_text(&plotted, hover, x_step, y_step);
        if has_legend {
            label_draw(interface, row, interface.text_cut(.small, words, row.width), style.text.normal);
        } else {
            interface.tooltip(label, plot, words, site);
        }
    } else if has_legend {
        legend_draw(interface, &plotted, &frame, row, gap, y_step);
    }
};
