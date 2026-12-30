//! Why something on the screen is where it is, as large as it is and in the state it is in. The interface notes it as
//! it lays out and draws, in builds that measure, and `Interface.why` finds it again by a point or a label:
//!
//! ```
//! button "Save" at 12,40, 296 x 28
//!   from menu.nl:41:19
//!   along 28: its content asks for 28
//!   across 296: it fills what its container has
//!   child 2 of its container, in layer 0
//!   it has the focus
//! ```
scope explain;

const core := scope "engine/ui/core";
const error := scope "std/error";
const io := scope "std/io";
const live := scope "std/live";
const meta := scope "std/meta";
const present := scope "engine/ui/present";
const text := scope "std/text";
const list := scope "std/list";
const .{ Rect } := scope "std/rect";

/// Things of one pass that are kept. A pass with more says so in `Records.dropped`.
pub const RECORDS_MAX: u64 = 512;
pub const LABEL_BYTES_MAX: u64 = 48;

pub const Origin := enum u8 {
    place;
    panel;
};

pub const Record := struct {
    label: text.Fixed(LABEL_BYTES_MAX) = .{};
    origin: Origin;
    placement: core.Placement;
    /// Of a panel, what its children name it by.
    key: u64 = 0;
    /// The call that made it, `.none` for what takes no input.
    site: ?meta.Location = .none;
    state: present.WidgetState = .{};
    /// What it was drawn as, `.none` for what was not drawn.
    kind: ?present.Kind = .none;
    opacity: f32 = 1.0;
    layer: s32;
    clip: Rect;
    is_disabled: b8;
    /// A modal panel stands over it, so it takes no input.
    is_inert: b8;
    is_covered: b8;
    /// Not measured yet, or without a font.
    is_hidden: b8;
    has_overflowed: b8[2] = .{ false, false };
    /// The container it stands in, by its place in `Records.items`.
    parent: ?u64 = .none;
    direction: core.Direction;
    scale: f32;
};

pub const Records := struct {
    items: list.Fixed(Record, RECORDS_MAX) = .{};
    dropped: u64 = 0;
};

/// Forgets the last pass.
pub const Records.begin := fn(records: *mut Records) {
    records.items.clear();
    records.dropped = 0;
};

/// Notes what `state` has just placed.
pub const Records.place := fn(records: *mut Records, state: *core.State, label: String, origin: Origin) {
    let top := state.top();
    let depth := state.containers.count;
    // A panel is open already, so what holds it is one further out.
    let holder := if origin == .panel and depth > 1 { &state.containers[depth - 2] } else { top };
    let mut record: Record = .{
        origin,
        placement = state.placement,
        key = if origin == .panel { top.key } else { 0 },
        layer = top.layer,
        clip = holder.clip,
        is_disabled = state.disabled_depth > 0,
        is_inert = top.is_inert,
        is_covered = top.is_covered,
        is_hidden = top.is_hidden,
        parent = records.panel_find(holder.key),
        direction = holder.options.direction,
        scale = state.scale,
    };
    if origin == .panel {
        record.placement.bounds = top.bounds;
        record.has_overflowed = top.is_scrolling;
    }
    record.label.set(present.label_shown(label));
    if records.items.push(record) is .error {
        records.dropped += 1;
    }
};

const Records.panel_find := fn(records: *Records, key: u64) -> ?u64 {
    let mut index := records.items.count;
    while index > 0 limit iterations RECORDS_MAX {
        index -= 1;
        if records.items[index].origin == .panel and records.items[index].key == key {
            return .some(index);
        }
    }
    return .none;
};

/// The widget that takes input in the place noted last.
pub const Records.named := fn(
    records: *mut Records,
    widget: *present.WidgetState,
    label: String,
    bounds: Rect,
    site: meta.Location,
) {
    if not live.IS_MEASURING or records.items.count == 0 {
        return;
    }
    let last := records.items[records.items.count - 1];
    if last.origin == .panel or last.placement.bounds != bounds {
        // It lies in room its container already had, as the buttons of a title bar and a whole row do.
        let mut inner := last;
        inner.origin = .place;
        inner.key = 0;
        inner.kind = .none;
        inner.placement = .{ bounds, natural = .{ bounds.width, bounds.height }, source = .container };
        if records.items.push(inner) is .error {
            records.dropped += 1;
            return;
        }
    }
    let record := &mut records.items[records.items.count - 1];
    record.label.set(present.label_shown(label));
    record.site = .some(site);
    record.state = *widget;
};

pub const Records.drawn := fn(records: *mut Records, widget: *present.WidgetDraw) {
    if not live.IS_MEASURING or records.items.count == 0 {
        return;
    }
    let record := &mut records.items[records.items.count - 1];
    // A widget is drawn in several parts, of which the first is the widget.
    if record.kind is .none {
        record.kind = .some(widget.kind());
        record.opacity = widget.opacity;
        record.layer = widget.layer;
        record.clip = widget.clip;
    }
};

/// The one in front at `point`, and of what lies in one layer the innermost.
pub const Records.at := fn(records: *Records, point: f32x2) -> ?*Record {
    let mut found: ?*Record = .none;
    for record in records.items.view() {
        if not record.placement.bounds.contains(point) or not record.clip.contains(point) {
            continue;
        }
        let is_in_front := if let .some(best) := found { record.layer >= best.layer } else { true };
        if is_in_front {
            found = .some(record);
        }
    }
    return found;
};

pub const Records.find := fn(records: *Records, label: String) -> ?*Record {
    for record in records.items.view() {
        if record.label.view() == label {
            return .some(record);
        }
    }
    return .none;
};

/// What holds `record`, for walking outwards.
pub const Records.parent := fn(records: *Records, record: *Record) -> ?*Record {
    return .some(&records.items[record.parent?]);
};

const source_text := fn(source: core.SizeSource) -> String {
    return switch source {
        case .content: { "its content" };
        case .call: { "`size_next` before it" };
        case .options: { "its own options" };
        case .container: { "its container's `children`" };
        case .column: { "the width of its column" };
        case .row: { "the height of its row" };
        case .cell: { "the grid's cells" };
        case .surface: { "the surface" };
    };
};

pub const Record.format := fn(record: *Record, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    let bounds := record.placement.bounds;
    let placement := &record.placement;
    let is_across := record.direction == .row or record.direction == .flow;
    let along := if is_across { bounds.width } else { bounds.height };
    let across := if is_across { bounds.height } else { bounds.width };
    let natural := if is_across { placement.natural } else { placement.natural.yx };

    if record.origin == .panel {
        out.write("panel")!;
    } else if let .some(kind) := record.kind {
        out.write(f"{kind:?}"[1..])!;
    } else {
        out.write("widget")!;
    }
    out.write(f" {record.label.view():?} at {bounds.x:.0},{bounds.y:.0}, {bounds.width:.0} x {bounds.height:.0}\n")!;
    if let .some(site) := record.site {
        out.write(f"  from {site.file}:{site.line}:{site.column}\n")!;
    }

    let source := source_text(placement.source);
    let size := placement.size;
    switch size.kind {
        case .auto, .fit: {
            out.write(f"  along {along:.0}: its content asks for {natural.x:.0}\n")!;
        };
        case .fixed: {
            out.write(f"  along {along:.0}: {source} says {size.value} units at a scale of {record.scale}\n")!;
        };
        case .grow: {
            out.write(f"  along {along:.0}: {source} says a share of {size.value} of what is left\n")!;
        };
    }
    if size.minimum > 0.0 or size.maximum > 0.0 {
        out.write(f"  held to at least {size.minimum} units and at most {size.maximum}, 0 for no bound\n")!;
    }
    if placement.is_filling {
        out.write(f"  across {across:.0}: it fills what its container has\n")!;
    } else {
        out.write(f"  across {across:.0}: its content asks for {natural.y:.0}\n")!;
    }
    if record.has_overflowed[0] or record.has_overflowed[1] {
        out.write("  it scrolls, since what it holds is longer than its room\n")!;
    }
    out.write(f"  child {placement.ordinal} of its container, in layer {record.layer}\n")!;

    let shown := bounds.intersection(record.clip);
    if record.is_hidden {
        out.write("  not shown: it has not been measured yet, or its font is not there\n")!;
    } else if shown.width <= 0.0 or shown.height <= 0.0 {
        out.write("  not shown: its container cuts it off here\n")!;
    } else if record.opacity <= 0.0 {
        out.write("  not shown: the opacity around it is 0\n")!;
    }
    if record.is_disabled {
        out.write("  takes no input: it stands in `disabled`\n")!;
    } else if record.is_inert {
        out.write("  takes no input: a modal panel is open\n")!;
    } else if record.is_covered {
        out.write("  has no pointer: something lies over it there\n")!;
    }
    if record.state.is_focused {
        out.write("  it has the focus\n")!;
    }
    if record.state.is_held {
        out.write("  it is held down\n")!;
    }
};
