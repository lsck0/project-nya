//! Where things are that are out of view: an arrow at the edge of the screen on the way to a target beyond it, and a
//! strip that shows marks by their bearing from where the player looks. Both are panels of words and icons, so every
//! presenter has them, and what places them are functions of plain numbers.
//!
//! ```nya
//! let keeper := camera.world_to_screen(keeper_position);
//! interface.compass_indicator("keeper", keeper, safe, .{ label = "keeper" });
//!
//! interface.compass("compass", heading, .{
//!     field_of_view = math.pi / 2.0,
//!     width = 420.0,
//!     cardinals = .{ "N", "E", "S", "W" },
//!     markers = &.{ .{ bearing = to_village, label = "village", distance = .{ value = 120.0, unit = "m" } } },
//! });
//! ```
scope compass;

const convert := scope "std/convert";
const math := scope "std/math";
const meta := scope "std/meta";
const slice := scope "std/slice";
const ui := scope "engine/ui";
const .{ Color } := scope "std/color";
const .{ Rect } := scope "std/rect";

const Interface := ui.Interface;

pub const MARKERS_MAX: u64 = 16;

/// North, east, south and west.
pub const CARDINALS: u64 = 4;

/// The directions an arrow points in. Words cannot be turned, so it is the nearest eighth of a turn.
pub const OCTANTS: u64 = 8;

const MARKS_MAX: u64 = MARKERS_MAX + CARDINALS;

/// The width of one mark as a share of the strip's, room for a short word.
const CELL_SHARE: f32 = 0.16;

/// From the right and on clockwise, as `Pin.octant` counts.
const ARROWS: String[OCTANTS] = .{ ">", "v>", "v", "<v", "<", "<^", "^", "^>" };

/// Where the way from the middle of a rectangle to a target leaves it.
pub const Pin := struct {
    /// On the edge.
    point: f32x2;
    /// Of the way, in radians, 0 to the right and a quarter turn down.
    angle: f32;
    /// The angle in eighths of a turn, 0 right, 2 down, 4 left and 6 up.
    octant: u64;
};

/// Shown without a fraction, `120 m`, and as a dash where it is no distance.
pub const Distance := struct {
    value: f32;
    unit: String = "";
};

pub const Indicator := struct {
    label: String = "";
    icon: ?*ui.Icon = .none;
    distance: ?Distance = .none;
    /// `.none` for the colour of text.
    color: ?Color = .none;
};

pub const Marker := struct {
    /// In radians clockwise from north, as the heading.
    bearing: f32;
    label: String = "";
    icon: ?*ui.Icon = .none;
    distance: ?Distance = .none;
    /// Of the label, `.none` for the colour of text.
    color: ?Color = .none;
};

pub const Strip := struct {
    /// How much of the circle the strip spans, in radians, around the heading.
    field_of_view: f32;
    /// At scale 1.
    width: f32;
    anchor: ui.Anchor = .top;
    offset: f32x2 = .{ 0.0, 0.0 };
    /// North, east, south and west in the player's language.
    cardinals: String[CARDINALS];
    /// One outside the field of view stays at the end it is nearer to. More than six marks in view at once no longer
    /// fit side by side and push one another off their places.
    markers: Slice(*Marker) = .{};
};

/// A mark on its way into the strip, its middle at `place`, 0 to 1 along it.
const Mark := struct {
    place: f32 = 0.0;
    content: union {
        cardinal: u64;
        marker: u64;
    } = .cardinal(0);
};

/// A target in the very middle points up.
pub const pin := fn(target: f32x2, safe: Rect) -> Pin
requires safe.width > 0.0 and safe.height > 0.0 and math.is_finite(target)
{
    let center := safe.center();
    let half: f32x2 = .{ safe.width * 0.5, safe.height * 0.5 };
    let offset := target - center;
    let toward: f32x2 = if offset.x == 0.0 and offset.y == 0.0 { .{ 0.0, -1.0 } } else { offset };

    // How far along the way each pair of sides lies. It leaves through the nearer one, and through both at a corner.
    let across := if toward.x == 0.0 { f32.infinity } else { half.x / math.abs(toward.x) };
    let down := if toward.y == 0.0 { f32.infinity } else { half.y / math.abs(toward.y) };
    let crossing := center + toward * math.min(across, down);

    // The side that is met is written exactly, so no rounding puts the point beside it.
    let mut point: f32x2 = .{
        math.clamp(crossing.x, safe.x ..= safe.far().x),
        math.clamp(crossing.y, safe.y ..= safe.far().y),
    };
    if across <= down {
        point.x = if toward.x > 0.0 { safe.far().x } else { safe.x };
    }
    if down <= across {
        point.y = if toward.y > 0.0 { safe.far().y } else { safe.y };
    }

    let angle := math.atan2(toward.y, toward.x);
    let eighths := math.round(angle / math.tau * convert.exact(f32, OCTANTS));
    let turned := if eighths < 0.0 { eighths + convert.exact(f32, OCTANTS) } else { eighths };
    return .{ point, angle, octant = convert.saturate(u64, turned) % OCTANTS };
};

/// `bearing` as it is seen from `heading`, in [-pi, pi), negative to the left.
pub const bearing_relative := fn(bearing: f32, heading: f32) -> f32 {
    return math.angle_wrap(bearing - heading);
};

/// Where `bearing` stands on a strip of `field_of_view` around `heading`, -1 at its left end and 1 at its right. One
/// that lies past an end stands at it.
pub const bearing_share := fn(bearing: f32, heading: f32, field_of_view: f32) -> f32
requires field_of_view > 0.0 and field_of_view <= math.tau
{
    return math.clamp(bearing_relative(bearing, heading) / (field_of_view * 0.5), -1.0 ..= 1.0);
};

pub const bearing_is_in_view := fn(bearing: f32, heading: f32, field_of_view: f32) -> b8
requires field_of_view > 0.0 and field_of_view <= math.tau
{
    return math.abs(bearing_relative(bearing, heading)) <= field_of_view * 0.5;
};

/// An arrow just inside the edge of `safe`, towards `target`, both in pixels of the screen, with what `options` puts
/// beside it. Nothing shows while the target is inside `safe`, nor for one that no camera could place, whose numbers are
/// not finite.
pub const Interface.compass_indicator := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    target: f32x2,
    safe: Rect,
    options: Indicator = .{},
    site: meta.Location = meta.caller(),
) {
    if safe.width <= 0.0 or safe.height <= 0.0 or safe.contains(target) or not math.is_finite(target) {
        return;
    }
    // The world is not mirrored with the interface, so both are turned back to where they are laid out.
    let aim := interface.state.unmirrored(target);
    let mut around := safe;
    if interface.is_mirrored() {
        around.x = interface.state.unmirrored(.{ safe.far().x, safe.y }).x;
    }

    // As large as it was last pass, so that all of it stands inside. In its first pass it has no size yet.
    let last := interface.panel_last(id, site).or(.{});
    let half: f32x2 = .{ last.width * 0.5, last.height * 0.5 };
    let inner: Rect = .{
        x = around.x + half.x,
        y = around.y + half.y,
        width = math.max(around.width - last.width, 1.0),
        height = math.max(around.height - last.height, 1.0),
    };
    let edge := pin(aim, inner);
    let arrow := if interface.is_mirrored() {
        ARROWS[(OCTANTS + OCTANTS / 2 - edge.octant) % OCTANTS]
    } else {
        ARROWS[edge.octant]
    };

    // It hangs from the corner it is nearest to and grows towards the middle, so not even the first pass puts it over
    // the edge. The offset counts from the room that docked panels left.
    let room := interface.undocked();
    let middle := inner.center();
    let is_right := edge.point.x >= middle.x;
    let is_bottom := edge.point.y >= middle.y;
    let offset: f32x2 = .{
        if is_right { room.far().x - edge.point.x - half.x } else { edge.point.x - half.x - room.x },
        if is_bottom { room.far().y - edge.point.y - half.y } else { edge.point.y - half.y - room.y },
    };
    let anchor: ui.Anchor = if is_bottom {
        if is_right { .bottom_right } else { .bottom_left }
    } else {
        if is_right { .top_right } else { .top_left }
    };

    // Side by side at the left and right edge and stacked at the others, the arrow always on the side that faces out.
    let is_across := edge.octant == 0 or edge.octant == 4;
    let is_arrow_first := if is_across { edge.octant == 4 } else { edge.octant > 4 };
    let panel: ui.Panel = .{
        anchor,
        offset = offset / interface.scale(),
        direction = if is_across { .row } else { .column },
        align = .center,
        role = .small,
        // Two of them towards one side may touch, which two frames must not.
        is_frameless = true,
    };
    if not interface.panel_begin(id, panel, site) {
        return;
    }
    let color := options.color.or(interface.look().style.text.normal);
    if is_arrow_first {
        interface.label(arrow, color);
    }
    details_show(interface, options.icon, options.label, options.distance, .{ label = color, distance = color });
    if not is_arrow_first {
        interface.label(arrow, color);
    }
    interface.panel_end();
};

/// The cardinal marks in view around `heading`, in radians clockwise from north, and every marker at its bearing.
pub const Interface.compass := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    heading: f32,
    options: Strip,
    site: meta.Location = meta.caller(),
)
requires options.width > 0.0 and options.markers.count <= MARKERS_MAX
{
    let mut room: Mark[MARKS_MAX] = .{};
    let mut count: u64 = 0;
    for index in 0 .. CARDINALS {
        let bearing := convert.round_nearest(f32, index) * math.tau / convert.exact(f32, CARDINALS);
        if bearing_is_in_view(bearing, heading, options.field_of_view) {
            let place := cell_place(bearing, heading, options.field_of_view);
            room[count] = .{ place, content = .cardinal(index) };
            count += 1;
        }
    }
    for index in 0 .. options.markers.count {
        let place := cell_place(options.markers[index].bearing, heading, options.field_of_view);
        room[count] = .{ place, content = .marker(index) };
        count += 1;
    }

    // In the order they stand. Two at one place keep theirs, or they would swap from pass to pass.
    let marks := room[..count];
    if interface.is_mirrored() {
        // East stays to the right of north on the screen, whichever way the words around are read.
        for mark in marks {
            mark.place = 1.0 - mark.place;
        }
    }
    slice.sort_by(marks, fn(left, right) left.place < right.place);

    let panel: ui.Panel = .{
        anchor = options.anchor,
        offset = options.offset,
        width = ui.fixed(options.width),
        direction = .row,
        align = .center,
        gap = 0.0,
        role = .small,
    };
    if not interface.panel_begin(id, panel, site) {
        return;
    }

    // Cells and gaps all grow by their share of the strip and the shares add up to 1, so each mark lands at its place.
    let mut cursor: f32 = 0.0;
    for mark in marks {
        let start := mark.place - CELL_SHARE * 0.5;
        gap_show(interface, start - cursor);
        cell_show(interface, &options, mark);
        cursor = math.max(cursor, start) + CELL_SHARE;
    }
    gap_show(interface, 1.0 - cursor);
    interface.panel_end();
};

/// The middle of the cell of `bearing`, 0 to 1 along the strip, so far in that the whole cell is on it.
const cell_place := fn(bearing: f32, heading: f32, field_of_view: f32) -> f32 {
    let share := (bearing_share(bearing, heading, field_of_view) + 1.0) * 0.5;
    return CELL_SHARE * 0.5 + share * (1.0 - CELL_SHARE);
};

const gap_show := fn(interface: *mut Interface($State, $presenter), share: f32) {
    if share > 0.0 {
        interface.size_next(ui.grow(share));
        _ = interface.place(.{ 0.0, 0.0 }, false);
    }
};

const cell_show := fn(interface: *mut Interface($State, $presenter), options: *Strip, mark: *Mark) {
    interface.size_next(ui.grow(CELL_SHARE));

    // Without a name, so that a marker called as a cardinal mark is keeps a size of its own.
    if not interface.panel_begin("", .{ is_frameless = true, align = .center, overflow = .shrink, gap = 0.0 }) {
        return;
    }
    let style := &interface.look().style;
    switch mark.content {
        case .cardinal(index): {
            interface.label(options.cardinals[index], style.text_dim);
        };
        case .marker(index): {
            let marker := &options.markers[index];
            let label := marker.color.or(style.text.normal);
            let colors: DetailColors = .{ label, distance = style.text_dim };
            details_show(interface, marker.icon, marker.label, marker.distance, colors);
        };
    }
    interface.panel_end();
};

const DetailColors := struct {
    label: Color;
    distance: Color;
};

const details_show := fn(
    interface: *mut Interface($State, $presenter),
    icon: ?*ui.Icon,
    label: String,
    distance: ?Distance,
    colors: DetailColors,
) {
    if let .some(picture) := icon {
        interface.icon(*picture);
    }
    if label != "" {
        interface.label(label, colors.label);
    }
    if let .some(far) := distance {
        let number := if math.is_finite(far.value) and far.value >= 0.0 { f"{far.value:.0}" } else { "-" };
        interface.label(if far.unit == "" { number } else { f"{number} {far.unit}" }, colors.distance);
    }
};
