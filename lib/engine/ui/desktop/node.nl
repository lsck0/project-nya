//! A graph of nodes on a canvas that pans and zooms: titled boxes with ports down both sides, and the links between
//! them. The caller owns the nodes and the links and declares them every pass; a `Graph` holds where the canvas looks
//! and reports the links a person draws and takes away.
//!
//! ```nya
//! interface.node_canvas(
//!     "graph",
//!     &mut graph,
//!     fn[mut graph, mut positions, links](interface) {
//!         interface.node(&mut graph, .{ key = 1, title = "source", position = &mut positions[0], outputs = .{"out"} });
//!         interface.node(&mut graph, .{ key = 2, title = "sink", position = &mut positions[1], inputs = .{"in"} });
//!         for link in links {
//!             interface.node_link(&graph, *link);
//!         }
//!     },
//! );
//! if let .some(link) := graph.connected {
//!     links_add(link);
//! }
//! if let .some(port) := graph.detached {
//!     links_drop(port);
//! }
//! ```
//!
//! The empty canvas drags the view, the wheel zooms about the pointer, a title bar moves its node, an output starts a
//! link and an input lets go of what runs into it. The zoom scales boxes and ports and never the letters, since a font
//! is drawn once for each size.
scope node;

const convert := scope "std/convert";
const hash := scope "std/hash";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const ui := scope "engine/ui";
const .{ Color } := scope "std/color";
const .{ Rect } := scope "std/rect";

const Interface := ui.Interface;

/// The ports a pass remembers the place of. A port past them is drawn, and no link finds it.
pub const PORTS_MAX: u64 = 256;

/// Slots of the table that finds a port by its node, side and number: twice the ports, so a probe ends soon.
const PORT_SLOTS: u64 = PORTS_MAX * 2;

// In units, before the zoom.

pub const WIDTH: f32 = 160.0;
/// The side of a port's square.
pub const PORT: f32 = 10.0;
/// The thickness of a link.
pub const LINK: f32 = 2.0;
/// How far a link that runs backwards goes on from its output, and comes towards its input, before it turns.
pub const LINK_LEAD: f32 = 16.0;
/// What `Graph.fit` leaves free at every edge.
pub const FIT_MARGIN: f32 = 24.0;

pub const ZOOM_MIN: f32 = 0.25;
pub const ZOOM_MAX: f32 = 4.0;
/// The share one notch of the wheel changes the zoom by.
pub const ZOOM_STEP: f32 = 0.1;

/// Down to this zoom a row keeps the height of a small line, so a graph fitted into a small window keeps the names of
/// its ports.
const LEGIBLE_ZOOM: f32 = 0.5;

/// How much taller than its row a line may be and still count as fitting, for sizes that were rounded.
const FIT_SLACK: f32 = 0.5;

const NUMBER_NODES: u64 = 0;
const NUMBER_PORTS: u64 = 1;
const NUMBER_PORTS_DROPPED: u64 = 2;
const NUMBER_ZOOM: u64 = 3;

/// A canvas while it is on screen. The states are the gestures.
const CANVAS: live.Kind = .{
    name = "ui node canvas",
    states = .{ "idle", "panning", "linking", "dragging" },
    numbers = .{
        .{ name = "nodes" },
        .{ name = "ports", bound = .refuses },
        .{ name = "dropped ports" },
        .{ name = "zoom percent" },
    },
};

/// An input or an output of a node, counted from the top.
pub const Port := struct {
    node: u64;
    index: u64;
};

/// From an output to an input.
pub const Link := struct {
    from: Port;
    to: Port;
};

pub const Node := struct {
    /// Names the node in a link. No two of one graph share it.
    key: u64;
    title: String = "";
    /// Its top left corner in the graph, in units. A drag writes it.
    position: *mut f32x2;
    width: f32 = WIDTH;
    /// A port for each, with its name beside it; one with an empty name has none.
    inputs: Slice(*String) = .{};
    outputs: Slice(*String) = .{};
};

/// The view of one graph, which the caller keeps from pass to pass. Without pointers, so it survives a hot reload.
pub const Graph := struct {
    /// How far the graph's origin lies from the canvas's corner, in pixels.
    pan: f32x2 = .{ 0.0, 0.0 };
    zoom: f32 = 1.0;

    // What the last pass found, written by every one.

    /// Somebody drew this link.
    connected: ?Link = .none;
    /// Somebody pressed this input to take away what runs into it. The caller drops the link, if there is one.
    detached: ?Port = .none;
    /// Ports that found no room in the table, so links to them are not drawn.
    ports_dropped: u64 = 0;

    memory: Memory = .{};
};

/// What a `Graph` keeps for itself.
@opaque
pub const Memory := struct {
    gesture: Gesture = .idle;
    canvas: Rect = .{};
    /// Pixels a unit has at zoom 1.
    scale: f32 = 1.0;
    /// This pass's press landed on a node.
    is_hit: b8 = false;
    is_drop_logged: b8 = false;
    nodes: u64 = 0;
    ports: list.Fixed(Anchor, PORTS_MAX) = .{};
    /// Where each port stands in `ports` plus one, found by hashing its node, side and number; 0 is a free slot.
    port_slots: u16[PORT_SLOTS] = .{};
};

/// What the pressed button is doing. One at a time.
const Gesture := union {
    idle;
    /// The pointer less the pan, where the canvas was taken.
    panning: f32x2;
    /// A link from this output to wherever the pointer is.
    linking: Port;
    dragging: Drag;
};

const Drag := struct {
    node: u64;
    /// From the node's corner to where it was taken, in units.
    grip: f32x2;
};

const Side := enum u8 {
    input;
    output;
};

/// Where a link meets a port in this pass.
const Anchor := struct {
    port: Port;
    side: Side;
    at: f32x2;
};

const Graph.pixels_per_unit := fn(graph: *Graph) -> f32 {
    return graph.memory.scale * graph.zoom;
};

const Graph.to_screen := fn(graph: *Graph, place: f32x2) -> f32x2 {
    let canvas := graph.memory.canvas;
    let scale := graph.pixels_per_unit();
    return .{
        canvas.x + graph.pan.x + math.round(place.x * scale),
        canvas.y + graph.pan.y + math.round(place.y * scale),
    };
};

const Graph.to_graph := fn(graph: *Graph, point: f32x2) -> f32x2 {
    let canvas := graph.memory.canvas;
    let scale := graph.pixels_per_unit();
    return .{ (point.x - canvas.x - graph.pan.x) / scale, (point.y - canvas.y - graph.pan.y) / scale };
};

const Graph.anchor := fn(graph: *Graph, port: Port, side: Side) -> ?f32x2 {
    return graph.memory.anchor_find(port, side);
};

/// The first slot a port probes from.
const port_slot_first := fn(port: Port, side: Side) -> u64 {
    let place := port.index * 2 + u64.(meta.enum_value(side));
    return hash.of_seeded(place, port.node) % PORT_SLOTS;
};

/// Remembers `anchor`, the last one of `ports`, in the table.
const Memory.anchor_index := fn(memory: *mut Memory, anchor: *Anchor) {
    let mut slot := port_slot_first(anchor.port, anchor.side);
    for _ in 0 .. PORT_SLOTS {
        if memory.port_slots[slot] == 0 {
            memory.port_slots[slot] = u16.(memory.ports.count);
            return;
        }
        slot = (slot + 1) % PORT_SLOTS;
    }
};

/// Where the port stands, one probe sequence over the table and not a scan of every port.
const Memory.anchor_find := fn(memory: *Memory, port: Port, side: Side) -> ?f32x2 {
    let mut slot := port_slot_first(port, side);
    for _ in 0 .. PORT_SLOTS {
        let held := u64.(memory.port_slots[slot]);
        if held == 0 {
            return .none;
        }
        let anchor := &memory.ports[held - 1];
        if anchor.side == side and anchor.port.node == port.node and anchor.port.index == port.index {
            return .some(anchor.at);
        }
        slot = (slot + 1) % PORT_SLOTS;
    }
    return .none;
};

/// Zooms and pans so that all of `area`, in units, stands in the middle of the canvas, never larger than at zoom 1.
/// Call it inside `node_canvas` and before the first node, which then already stands in the new view.
pub const Graph.fit := fn(graph: *mut Graph, area: Rect)
requires area.width >= 0.0 and area.height >= 0.0
{
    let canvas := graph.memory.canvas;
    let scale := graph.memory.scale;
    let margin := math.round(FIT_MARGIN * scale) * 2.0;

    let mut zoom: f32 = 1.0;
    if area.width > 0.0 {
        zoom = math.min(zoom, math.max(canvas.width - margin, 1.0) / (area.width * scale));
    }
    if area.height > 0.0 {
        zoom = math.min(zoom, math.max(canvas.height - margin, 1.0) / (area.height * scale));
    }
    graph.zoom = math.clamp(zoom, ZOOM_MIN ..= ZOOM_MAX);

    let whole := graph.pixels_per_unit();
    graph.pan = .{
        math.round((canvas.width - area.width * whole) * 0.5 - area.x * whole),
        math.round((canvas.height - area.height * whole) * 0.5 - area.y * whole),
    };
};

/// The rectangles of a node, worked out alike for the pass that takes input and the one that draws.
const Metrics := struct {
    bounds: Rect;
    title: Rect;
    row: f32;
    marker: f32;
    padding: f32;
};

const metrics_of := fn(interface: *mut Interface($State, $presenter), graph: *Graph, item: *Node) -> Metrics {
    let look := interface.look();
    let zoom := graph.zoom;
    let scale := graph.pixels_per_unit();
    let line := look.line_height(interface.role());

    // Nothing gets thinner than a pixel, so a node seen from very far is still a node.
    let padding := math.max(math.round(look.padding * zoom), 1.0);
    let legible := if zoom >= LEGIBLE_ZOOM { math.ceil(look.line_height(.small)) } else { 1.0 };
    let row := math.max(math.round(line * zoom), math.max(legible, 1.0));
    let title_height := math.max(math.round((line + look.padding) * zoom), 1.0);
    let marker := math.max(math.round(PORT * scale), 2.0);

    let rows := convert.round_nearest(f32, math.max(item.inputs.count, item.outputs.count));
    let corner := graph.to_screen(*item.position);
    let title: Rect = .{ x = corner.x, y = corner.y, width = math.round(item.width * scale), height = title_height };
    let mut bounds := title;
    bounds.height = title_height + rows * row + padding;
    return .{ bounds, title, row, marker, padding };
};

/// On the edge itself, in the middle of the port's row.
const Metrics.anchor := fn(metrics: *Metrics, side: Side, index: u64) -> f32x2 {
    let rows_above := convert.round_nearest(f32, index);
    let x := if side == .output { metrics.bounds.far().x } else { metrics.bounds.x };
    return .{ math.round(x), math.round(metrics.title.far().y + (rows_above + 0.5) * metrics.row) };
};

const Metrics.port := fn(metrics: *Metrics, side: Side, index: u64) -> Rect {
    let at := metrics.anchor(side, index);
    let half := math.round(metrics.marker * 0.5);
    return .{ x = at.x - half, y = at.y - half, width = metrics.marker, height = metrics.marker };
};

const Metrics.port_at := fn(metrics: *Metrics, side: Side, count: u64, point: f32x2) -> ?u64 {
    for index in 0 .. count {
        if metrics.port(side, index).contains(point) {
            return .some(index);
        }
    }
    return .none;
};

/// What a press at `point` of this node begins. The ports come before the title, so one that reaches into the bar is
/// a port and no handle, and the rest of the body does nothing.
const Graph.press := fn(graph: *mut Graph, item: *Node, metrics: *Metrics, point: f32x2) {
    // A node declared later lies on top, so it takes back what one below made of the same press.
    graph.memory.is_hit = true;
    graph.memory.gesture = .idle;
    graph.detached = .none;

    if let .some(index) := metrics.port_at(.output, item.outputs.count, point) {
        graph.memory.gesture = .linking(.{ node = item.key, index });
    } else if let .some(index) := metrics.port_at(.input, item.inputs.count, point) {
        graph.detached = .some(.{ node = item.key, index });
    } else if metrics.title.contains(point) {
        let taken := graph.to_graph(point);
        let grip: f32x2 = .{ taken.x - item.position.x, taken.y - item.position.y };
        graph.memory.gesture = .dragging(.{ node = item.key, grip });
    }
};

/// Whether the node moved.
const node_input := fn(
    interface: *mut Interface($State, $presenter),
    graph: *mut Graph,
    item: *Node,
    metrics: *Metrics,
) -> b8 {
    let given := &interface.state.given;
    let mut has_moved := false;

    // A drag follows the pointer wherever it goes, over other panels too.
    if let .dragging(drag) := graph.memory.gesture
        and drag.node == item.key
        and given.is_pointer_down
        and let .some(pointer) := interface.state.pointer {
            let point := graph.to_graph(pointer);
            let next: f32x2 = .{ point.x - drag.grip.x, point.y - drag.grip.y };
            has_moved = next.x != item.position.x or next.y != item.position.y;
            *item.position = next;
        }

    let .some(point) := interface.pointer() else {
        return has_moved;
    };
    // Half of a port stands outside the box.
    let half := math.round(metrics.marker * 0.5);
    let bounds := metrics.bounds;
    let reach: Rect = .{
        x = bounds.x - half,
        y = bounds.y - half,
        width = bounds.width + half * 2.0,
        height = bounds.height + half * 2.0,
    };
    if not reach.contains(point) or not graph.memory.canvas.contains(point) {
        return has_moved;
    }

    if given.is_pointer_pressed {
        graph.press(item, metrics, point);
    }
    if let .linking(from) := graph.memory.gesture and given.is_pointer_released {
        // Written by every node under the pointer, so the topmost has the last word, and one that covers a port with
        // its body takes the link from it. No link runs from a node into itself.
        let port := metrics.port_at(.input, item.inputs.count, point);
        graph.connected = if let .some(index) := port and from.node != item.key {
            .some(.{ from, to = .{ node = item.key, index } })
        } else {
            .none
        };
    }
    return has_moved;
};

/// The panel's role where a line of it fits `height`, the small one where only that does, and `.none` where nothing is
/// legible: letters do not shrink with the zoom, and would run over the next row.
const role_fitting := fn(interface: *mut Interface($State, $presenter), height: f32) -> ?ui.TextRole {
    let look := interface.look();
    let role := interface.role();
    if look.line_height(role) <= height + FIT_SLACK {
        return .some(role);
    }
    return if look.line_height(.small) <= height + FIT_SLACK { .some(.small) } else { .none };
};

const words_draw := fn(
    interface: *mut Interface($State, $presenter),
    bounds: Rect,
    role: ui.TextRole,
    words: String,
    color: Color,
    align: ui.Align,
) {
    interface.draw(.{ content = .label(.{ room = bounds.width, align }), bounds, role, label = words, color });
};

/// The squares of one side and the name beside each. Names keep to their half of the box, so the two of one row never
/// meet.
const ports_draw := fn(
    interface: *mut Interface($State, $presenter),
    metrics: *Metrics,
    side: Side,
    names: Slice(*String),
) {
    let look := interface.look();
    let style := &look.style;
    let role := role_fitting(interface, metrics.row);
    let middle := metrics.bounds.center().x;
    let gap := metrics.padding;

    for index in 0 .. names.count {
        let port := metrics.port(side, index);
        interface.draw(.{ content = .rule, bounds = port, color = style.accent });

        let .some(shown) := role else {
            continue;
        };
        if names[index] == "" {
            continue;
        }
        let height := look.line_height(shown);
        let y := math.round(port.center().y - height * 0.5);
        let left := if side == .input { port.far().x + gap } else { middle + gap * 0.5 };
        let right := if side == .input { middle - gap * 0.5 } else { port.x - gap };
        let align: ui.Align = if side == .input { .start } else { .end };
        let bounds: Rect = .{ x = left, y, width = math.max(right - left, 0.0), height };
        words_draw(interface, bounds, shown, names[index], style.text_dim, align);
    }
};

const node_draw := fn(interface: *mut Interface($State, $presenter), item: *Node, metrics: *Metrics) {
    let style := &interface.look().style;
    let options: ui.Panel = .{};
    interface.draw(.{ content = .panel(.{ options = &options, is_floating = true }), bounds = metrics.bounds });

    let title := metrics.title;
    interface.draw(.{ content = .rule, bounds = title, color = style.button.normal });
    if let .some(role) := role_fitting(interface, title.height) and item.title != "" {
        let bounds: Rect = .{
            x = title.x + metrics.padding,
            y = title.y,
            width = math.max(title.width - metrics.padding * 2.0, 0.0),
            height = title.height,
        };
        words_draw(interface, bounds, role, item.title, style.text.normal, .start);
    }
    ports_draw(interface, metrics, .input, item.inputs);
    ports_draw(interface, metrics, .output, item.outputs);
};

/// One node of the canvas that is open. It takes no room in the layout: `position` places it, and the order of the calls
/// is the order from back to front. True where it was dragged in this pass.
pub const Interface.node := fn(interface: *mut Interface($State, $presenter), graph: *mut Graph, item: Node) -> b8 {
    let metrics := metrics_of(interface, graph, &item);
    graph.memory.nodes += 1;
    let has_moved := interface.is_input() and node_input(interface, graph, &item, &metrics);

    // A tooltip or a menu declared next is about this node.
    interface.state.last = metrics.bounds;

    for side in meta.values(Side) {
        let count := if *side == .input { item.inputs.count } else { item.outputs.count };
        for index in 0 .. count {
            let anchor: Anchor = .{
                port = .{ node = item.key, index },
                side = *side,
                at = metrics.anchor(*side, index),
            };
            if graph.memory.ports.push(anchor) is .error(_) {
                graph.ports_dropped += 1;
                continue;
            }
            graph.memory.anchor_index(&anchor);
        }
    }

    if interface.is_drawn(metrics.bounds) {
        node_draw(interface, &item, &metrics);
    }
    return has_moved;
};

/// The bar between two points of one axis, reaching half its thickness past both, so that bars meeting at a point close
/// the corner between them.
const segment_draw := fn(
    interface: *mut Interface($State, $presenter),
    from: f32x2,
    to: f32x2,
    thickness: f32,
    color: Color,
) {
    let half := math.round(thickness * 0.5);
    let bounds: Rect = .{
        x = math.min(from.x, to.x) - half,
        y = math.min(from.y, to.y) - half,
        width = math.abs(to.x - from.x) + thickness,
        height = math.abs(to.y - from.y) + thickness,
    };
    interface.draw(.{ content = .rule, bounds, color });
};

/// Under the nodes, one layer down: out of `from`, across half way to `to` and into it. Where the input stands left of
/// the output that upright would cross both boxes, so the link crosses back between the two rows instead.
const wire_draw := fn(interface: *mut Interface($State, $presenter), graph: *Graph, from: f32x2, to: f32x2) {
    let scale := graph.pixels_per_unit();
    let color := interface.look().style.accent;
    let thickness := math.max(math.round(LINK * scale), 1.0);
    let lead := math.round(LINK_LEAD * scale);

    // A link wholly outside of the canvas's clip draws nothing, however many bars it has.
    let reach := thickness + lead;
    let reached: Rect = .{
        x = math.min(from.x, to.x) - reach,
        y = math.min(from.y, to.y) - reach,
        width = math.abs(to.x - from.x) + reach * 2.0,
        height = math.abs(to.y - from.y) + reach * 2.0,
    };
    if not interface.is_drawn(reached) {
        return;
    }

    let top := interface.state.top();
    top.layer -= 1;
    defer top.layer += 1;

    if to.x >= from.x + lead * 2.0 {
        let middle := math.round((from.x + to.x) * 0.5);
        segment_draw(interface, from, .{ middle, from.y }, thickness, color);
        segment_draw(interface, .{ middle, from.y }, .{ middle, to.y }, thickness, color);
        segment_draw(interface, .{ middle, to.y }, to, thickness, color);
        return;
    }
    let out := from.x + lead;
    let back := to.x - lead;
    let lane := math.round((from.y + to.y) * 0.5);
    segment_draw(interface, from, .{ out, from.y }, thickness, color);
    segment_draw(interface, .{ out, from.y }, .{ out, lane }, thickness, color);
    segment_draw(interface, .{ out, lane }, .{ back, lane }, thickness, color);
    segment_draw(interface, .{ back, lane }, .{ back, to.y }, thickness, color);
    segment_draw(interface, .{ back, to.y }, to, thickness, color);
};

/// Draws `link`. Call it after the nodes, whose ports it looks up; one whose ends were not both declared in this pass
/// draws nothing.
pub const Interface.node_link := fn(interface: *mut Interface($State, $presenter), graph: *Graph, link: Link) {
    if not interface.is_drawn(graph.memory.canvas) {
        return;
    }
    if let .some(from) := graph.anchor(link.from, .output) and let .some(to) := graph.anchor(link.to, .input) {
        wire_draw(interface, graph, from, to);
    }
};

/// The wheel and a pan that is under way.
const view_input := fn(interface: *mut Interface($State, $presenter), graph: *mut Graph) {
    let state := &mut interface.state;
    let canvas := graph.memory.canvas;

    if let .some(point) := interface.pointer() and canvas.contains(point) and state.wheel.y != 0.0 {
        // The place under the pointer stays there, so the canvas grows from where a person looks.
        let held := graph.to_graph(point);
        graph.zoom = math.clamp(graph.zoom * (1.0 + state.wheel.y * ZOOM_STEP), ZOOM_MIN ..= ZOOM_MAX);
        let scale := graph.pixels_per_unit();
        graph.pan = .{ point.x - canvas.x - held.x * scale, point.y - canvas.y - held.y * scale };
        // Spent, or the page around the canvas would scroll as well.
        state.wheel = .{ 0.0, 0.0 };
    }
    if let .panning(grip) := graph.memory.gesture
        and state.given.is_pointer_down
        and let .some(pointer) := state.pointer {
            graph.pan = .{ pointer.x - grip.x, pointer.y - grip.y };
        }
};

/// After every node had its chance: a press none took begins a pan, and a button that is up ends every gesture, also a
/// drag whose node the caller has removed since.
const gesture_settle := fn(interface: *mut Interface($State, $presenter), graph: *mut Graph) {
    let given := &interface.state.given;
    let is_free := graph.memory.gesture is .idle and not graph.memory.is_hit;
    if given.is_pointer_pressed and is_free {
        if let .some(point) := interface.pointer() and graph.memory.canvas.contains(point) {
            graph.memory.gesture = .panning(.{ point.x - graph.pan.x, point.y - graph.pan.y });
        }
    }
    if given.is_pointer_released or not given.is_pointer_down {
        graph.memory.gesture = .idle;
    }
};

/// The canvas, over all the room its container has, with what `body` declares on it: nodes back to front, then links.
/// Everything is cut to the canvas. Read `graph.connected` and `graph.detached` after the call.
@trace("ui.node_canvas")
pub const Interface.node_canvas := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    graph: *mut Graph,
    $body: fn(interface: *mut Interface(State, presenter)),
    site: meta.Location = meta.caller(),
) {
    graph.connected = .none;
    graph.detached = .none;
    graph.ports_dropped = 0;
    // Written so that a zoom that is no number starts over too.
    graph.zoom = if graph.zoom > 0.0 { math.clamp(graph.zoom, ZOOM_MIN ..= ZOOM_MAX) } else { 1.0 };

    let key := interface.id(id, site);
    if not interface.panel_begin(id, .{ width = ui.grow(1.0), height = ui.grow(1.0), is_frameless = true }, site) {
        return;
    }
    defer interface.panel_end();

    let canvas := interface.panel_bounds();
    graph.memory.canvas = canvas;
    graph.memory.scale = interface.state.scale;
    graph.memory.is_hit = false;
    graph.memory.ports.clear();
    graph.memory.port_slots = .{};
    graph.memory.nodes = 0;
    let top := interface.state.top();
    top.clip = top.clip.intersection(canvas);

    if interface.is_input() {
        view_input(interface, graph);
    }
    if interface.is_drawn(canvas) {
        interface.draw(.{ content = .stripe, bounds = canvas, color = interface.look().style.track });
    }

    // The nodes stand one layer above the links, which are declared after them.
    top.layer += 1;
    body(interface);

    if let .linking(from) := graph.memory.gesture and interface.is_drawn(canvas) {
        if let .some(start) := graph.anchor(from, .output) and let .some(pointer) := interface.state.pointer {
            wire_draw(interface, graph, start, pointer);
        }
    }
    if interface.is_input() {
        gesture_settle(interface, graph);
    }

    if interface.is_drawn(canvas) {
        let object := interface.listing.row(&CANVAS, key, id, interface.pass(), site);
        let gesture: u64 = switch graph.memory.gesture {
            case .idle: { 0 };
            case .panning(_): { 1 };
            case .linking(_): { 2 };
            case .dragging(_): { 3 };
        };
        context.live.state_set(object, gesture);
        context.live.capacity_set(object, NUMBER_PORTS, PORTS_MAX);
        context.live.set(object, NUMBER_NODES, graph.memory.nodes);
        context.live.set(object, NUMBER_PORTS, graph.memory.ports.count);
        context.live.set(object, NUMBER_PORTS_DROPPED, graph.ports_dropped);
        context.live.set(object, NUMBER_ZOOM, convert.saturate(u64, math.round(graph.zoom * 100.0)));
    }

    // Once each time the table overflows and not with every pass.
    if graph.ports_dropped > 0 and not graph.memory.is_drop_logged {
        log.warn(
            "a node graph has more ports than links can find",
            .{ graph = id, ports_max = PORTS_MAX, dropped = graph.ports_dropped },
        );
    }
    graph.memory.is_drop_logged = graph.ports_dropped > 0;
};
