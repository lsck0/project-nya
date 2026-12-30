//! Panes that tile a container, as an editor or an operations console is laid out: a tree of splits whose leaves are
//! tabs. The program owns the tree. Each pane's own buttons change it, close, add, split and maximize, and so do the
//! functions here. It is saved as one line of text. A tab is one of the program's views, open in one pane at most.
//!
//! ```nya
//! const VIEWS: Slice(*String) = &.{ "system", "history", "log" };
//! let mut layout := tiles.parse("column(0.6, row(0.5, pane(system*), pane(history*)), pane(log*))", VIEWS)!;
//!
//! interface.tiles("tiles", &mut layout, VIEWS, fn(interface, view) view_show(interface, view));
//! ```
//!
//! In the text `row(<share>, <node>, <node>)` lies side by side and `column(...)` one above the other. The share is the
//! first node's. `pane(<view>, ...)` has a `*` behind the view it shows. Space between the words is free.
scope tiles;

const arena := scope "std/arena";
const convert := scope "std/convert";
const error := scope "std/error";
const io := scope "std/io";
const list := scope "std/list";
const math := scope "std/math";
const meta := scope "std/meta";
const text := scope "std/text";
const ui := scope "engine/ui";
const .{ Rect } := scope "std/rect";

const Interface := ui.Interface;

/// As many as a 4K screen shows side by side and still reads.
pub const PANES_MAX: u64 = 8;
pub const NODES_MAX: u64 = PANES_MAX * 2 - 1;
/// Views a program names, and so the tabs of one pane.
pub const VIEWS_MAX: u64 = 32;
/// Splits inside each other. Each is two containers that are open at once.
pub const DEPTH_MAX: u32 = 4;
/// Of either side of a split, so a layout read from a file hides no pane in a sliver.
pub const SHARE_MIN: f32 = 0.05;

const PANE_MINIMUM: f32 = 96.0;
const PANE_INSET: f32 = 2.0;
const EMPTY := "No views open. Add one with +.";

pub const Way := enum u8 {
    /// Side by side.
    row;
    /// One above the other.
    column;
};

pub const Pane := struct {
    tabs: list.Fixed(u8, VIEWS_MAX) = .{};
    /// Of `tabs`, the one that shows.
    active: u8 = 0;
    /// Where the last pass placed what is under the tabs, in pixels.
    body: Rect = .{};
};

pub const Fork := struct {
    way: Way;
    /// Of the first child.
    share: f32 = 0.5;
    children: u8[2] = .{};
};

pub const Kind := union {
    /// A slot of no node.
    free;
    fork: Fork;
    pane: Pane;
};

pub const Node := struct {
    /// The fork it hangs in, unread at the root.
    parent: u8 = 0;
    kind: Kind = .free;
};

/// A layout, by `create` or `parse`. Its nodes are to be read, and changed by the functions here.
pub const Tiles := struct {
    nodes: Node[NODES_MAX] = .{};
    root: u8 = 0;
    /// The pane something was last done in, where `show` opens a view that is open nowhere.
    focused: u8 = 0;
    /// The pane that fills the whole room.
    maximized: ?u8 = .none;
    /// Numbers of views are below it.
    view_count: u32 = 0;
    /// A bit for each view that is a viewport.
    viewports: u32 = 0;
    /// Another number than before says the layout is worth saving again.
    revision: u32 = 0;
};

/// One empty pane.
pub const Tiles.create := fn(view_count: u32) -> Tiles
requires view_count <= VIEWS_MAX
{
    let mut tiles: Tiles = .{ view_count };
    tiles.nodes[0].kind = .pane(.{});
    return tiles;
};

// The tree.

const Tiles.pane := fn(tiles: *mut Tiles, node: u64) -> *mut Pane {
    return switch &mut tiles.nodes[node].kind {
        case .pane(pane): { pane };
        case _: { unreachable("the node is a pane") };
    };
};

pub const Tiles.is_pane := fn(tiles: *Tiles, node: u64) -> b8 {
    return node < NODES_MAX and tiles.nodes[node].kind is .pane(_);
};

const Tiles.free_count := fn(tiles: *Tiles) -> u64 {
    let mut count: u64 = 0;
    for node in &tiles.nodes {
        count += if node.kind is .free { 1 } else { 0 };
    }
    return count;
};

/// Callers count the free slots before they begin a change.
const Tiles.take := fn(tiles: *mut Tiles, kind: Kind) -> u8 {
    for index in 0 .. NODES_MAX {
        if tiles.nodes[index].kind is .free {
            tiles.nodes[index] = .{ kind };
            return convert.exact(u8, index);
        }
    }
    unreachable("a change counted a free node before it took one");
};

const Tiles.depth := fn(tiles: *Tiles, node: u64) -> u64 {
    let mut depth: u64 = 0;
    let mut at := node;
    while at != u64.(tiles.root) limit iterations NODES_MAX {
        at = u64.(tiles.nodes[at].parent);
        depth += 1;
    }
    return depth;
};

const Tiles.first_pane := fn(tiles: *Tiles, node: u64) -> u8 {
    let mut at := node;
    while let .fork(fork) := tiles.nodes[at].kind limit iterations NODES_MAX {
        at = u64.(fork.children[0]);
    }
    return convert.exact(u8, at);
};

/// The pane `view` is open in, and its place in the tabs.
const Tiles.locate := fn(tiles: *Tiles, view: u32) -> ?(u64, u64) {
    for index in 0 .. NODES_MAX {
        if let .pane(pane) := tiles.nodes[index].kind {
            for place in 0 .. pane.tabs.count {
                if u32.(pane.tabs[place]) == view {
                    return .some((index, place));
                }
            }
        }
    }
    return .none;
};

pub const Tiles.pane_of := fn(tiles: *Tiles, view: u32) -> ?u64 {
    return if let .some((pane, _)) := tiles.locate(view) { .some(pane) } else { .none };
};

/// Where the last pass placed `view`, in pixels: what a scene in a viewport takes for its camera and its picking. `.none`
/// for one behind another tab or another pane that is maximized.
pub const Tiles.body := fn(tiles: *Tiles, view: u32) -> ?Rect {
    let .some((index, place)) := tiles.locate(view) else {
        return .none;
    };
    let .pane(pane) := tiles.nodes[index].kind else {
        return .none;
    };
    let is_behind := if let .some(maximized) := tiles.maximized { u64.(maximized) != index } else { false };
    if is_behind or place != u64.(pane.active) {
        return .none;
    }
    return if pane.body.height > 0.0 { .some(pane.body) } else { .none };
};

/// Puts `replacement` where `node` hangs.
const Tiles.replace := fn(tiles: *mut Tiles, node: u64, replacement: u8) {
    if node == u64.(tiles.root) {
        tiles.root = replacement;
        return;
    }
    let parent := tiles.nodes[node].parent;
    if let .fork(fork) := &mut tiles.nodes[u64.(parent)].kind {
        fork.children[if u64.(fork.children[0]) == node { 0 } else { 1 }] = replacement;
    }
    tiles.nodes[u64.(replacement)].parent = parent;
};

/// Takes `view` out of its pane, whose neighbour then shows. A pane that is left empty closes, and its sibling gets the
/// room.
const Tiles.unplace := fn(tiles: *mut Tiles, view: u32) {
    let .some((index, place)) := tiles.locate(view) else {
        return;
    };
    let pane := tiles.pane(index);
    let _ := pane.tabs.remove(place);
    if (place < u64.(pane.active) or u64.(pane.active) >= pane.tabs.count) and pane.active > 0 {
        pane.active -= 1;
    }
    if pane.tabs.count > 0 or index == u64.(tiles.root) {
        return;
    }
    let parent := u64.(tiles.nodes[index].parent);
    let .fork(fork) := tiles.nodes[parent].kind else {
        unreachable("a node that is not the root hangs in a fork");
    };
    let sibling := fork.children[if u64.(fork.children[0]) == index { 1 } else { 0 }];
    tiles.replace(parent, sibling);
    tiles.nodes[index] = .{};
    tiles.nodes[parent] = .{};
    if u64.(tiles.focused) == index {
        tiles.focused = tiles.first_pane(u64.(sibling));
    }
    if let .some(maximized) := tiles.maximized and u64.(maximized) == index {
        tiles.maximized = .none;
    }
};

const Tiles.put := fn(tiles: *mut Tiles, index: u64, view: u32) {
    let pane := tiles.pane(index);
    pane.active = convert.exact(u8, pane.tabs.count);
    let is_kept := pane.tabs.push(convert.exact(u8, view)) is .value(_);
    assert is_kept;
};

pub const SplitError := union {
    /// `PANES_MAX` are open.
    too_many;
    /// The pane is `DEPTH_MAX` splits deep.
    too_deep;
    /// The pane shows nothing, or nothing but `view`, so one side would be empty.
    nothing_left;
};

/// Splits `pane` and moves `view` into the new one behind it, out of wherever it was open. It gives the new pane.
pub const Tiles.split := fn(tiles: *mut Tiles, pane: u64, way: Way, view: u32) -> Result(u64, SplitError)
requires tiles.is_pane(pane) and view < tiles.view_count
{
    if tiles.free_count() < 2 {
        return .error(.too_many);
    }
    if tiles.depth(pane) >= u64.(DEPTH_MAX) {
        return .error(.too_deep);
    }
    let tab_count := tiles.pane(pane).tabs.count;
    let is_here := if let .some(had) := tiles.pane_of(view) { had == pane } else { false };
    if tab_count == 0 or (tab_count == 1 and is_here) {
        return .error(.nothing_left);
    }
    // Out first. The pane it leaves may close, and `pane` never does, since it keeps a tab.
    tiles.unplace(view);
    let added := tiles.take(.pane(.{}));
    let fork := tiles.take(.fork(.{ way, children = .{ convert.exact(u8, pane), added } }));
    tiles.replace(pane, fork);
    tiles.nodes[pane].parent = fork;
    tiles.nodes[u64.(added)].parent = fork;
    tiles.put(u64.(added), view);
    // The room goes back to the tree, so the new pane is seen.
    tiles.maximized = .none;
    tiles.focused = added;
    tiles.revision +%= 1;
    return .value(u64.(added));
};

/// Shows `view` in `pane`, moved there from wherever it was open.
pub const Tiles.tab_add := fn(tiles: *mut Tiles, pane: u64, view: u32)
requires tiles.is_pane(pane) and view < tiles.view_count
{
    let mut is_here: b8 = false;
    if let .some((had, place)) := tiles.locate(view) and had == pane {
        tiles.pane(pane).active = convert.exact(u8, place);
        is_here = true;
    }
    if not is_here {
        // Its last tab may be all another pane had, which closes; this one stays, whatever closes beside it.
        tiles.unplace(view);
        tiles.put(pane, view);
    }
    tiles.focused = convert.exact(u8, pane);
    tiles.revision +%= 1;
};

/// Closes `view` where it is open.
pub const Tiles.tab_remove := fn(tiles: *mut Tiles, view: u32)
requires view < tiles.view_count
{
    if tiles.pane_of(view) is .some(_) {
        tiles.unplace(view);
        tiles.revision +%= 1;
    }
};

/// Brings `view` to the front, in the focused pane where it is open nowhere, and over the whole room while a pane is
/// maximized.
pub const Tiles.show := fn(tiles: *mut Tiles, view: u32)
requires view < tiles.view_count
{
    let focused := if tiles.is_pane(u64.(tiles.focused)) { tiles.focused } else { tiles.first_pane(u64.(tiles.root)) };
    let pane := tiles.pane_of(view).or(u64.(focused));
    tiles.tab_add(pane, view);
    if tiles.maximized is .some(_) {
        tiles.maximized = .some(convert.exact(u8, pane));
    }
};

/// The pane of a viewport draws nothing and leaves the pointer alone, so the scene behind shows through and takes the
/// clicks there. `body` says where that is.
pub const Tiles.viewport_set := fn(tiles: *mut Tiles, view: u32, is_viewport: b8)
requires view < tiles.view_count
{
    let bit := u32.(1) << view;
    tiles.viewports = if is_viewport { tiles.viewports | bit } else { tiles.viewports & ~bit };
};

pub const Tiles.is_viewport := fn(tiles: *Tiles, view: u32) -> b8 {
    return view < tiles.view_count and ((tiles.viewports >> view) & 1) == 1;
};

/// Lets `pane` fill the whole room, or gives the room back to the tree with `.none`.
pub const Tiles.maximize_set := fn(tiles: *mut Tiles, pane: ?u64)
requires ((pane is .none) or tiles.is_pane(pane.or(0)))
{
    if let .some(index) := pane {
        tiles.maximized = .some(convert.exact(u8, index));
        tiles.focused = convert.exact(u8, index);
    } else {
        tiles.maximized = .none;
    }
    tiles.revision +%= 1;
};

/// What a layout that came from elsewhere, as out of a save, breaks: one tree without loose ends, only its root empty,
/// each view open once at most. `.none` for a sound one.
pub const Tiles.problem := fn(tiles: *Tiles) -> ?String {
    if u64.(tiles.view_count) > VIEWS_MAX {
        return .some("it has more views than a layout names");
    }
    let mut seen: b8[NODES_MAX] = .{};
    let mut open: b8[VIEWS_MAX] = .{};
    if let .some(problem) := tiles.problem_under(u64.(tiles.root), 0, &mut seen, &mut open) {
        return .some(problem);
    }
    for index in 0 .. NODES_MAX {
        if not seen[index] and not (tiles.nodes[index].kind is .free) {
            return .some("a node hangs outside of the tree");
        }
    }
    if not tiles.is_pane(u64.(tiles.focused)) {
        return .some("the focus is on no pane");
    }
    if let .some(maximized) := tiles.maximized and not tiles.is_pane(u64.(maximized)) {
        return .some("what is maximized is no pane");
    }
    return .none;
};

const Tiles.problem_under := fn(
    tiles: *Tiles,
    index: u64,
    depth: u32,
    seen: *mut b8[NODES_MAX],
    open: *mut b8[VIEWS_MAX],
) -> ?String
limit depth DEPTH_MAX + 2
{
    if index >= NODES_MAX or seen[index] {
        return .some("a link leads nowhere or in a circle");
    }
    seen[index] = true;
    switch tiles.nodes[index].kind {
        case .free: { return .some("a link leads to no node"); };
        case .pane(pane): {
            if pane.tabs.count == 0 and index != u64.(tiles.root) {
                return .some("a pane beside others is empty");
            }
            if pane.tabs.count > 0 and u64.(pane.active) >= pane.tabs.count {
                return .some("a pane shows a tab it does not have");
            }
            for tab in pane.tabs.view() {
                if u32.(tab) >= tiles.view_count {
                    return .some("a tab is no view of the program");
                }
                if open[u64.(tab)] {
                    return .some("a view is open twice");
                }
                open[u64.(tab)] = true;
            }
        };
        case .fork(fork): {
            if depth == DEPTH_MAX {
                return .some("its splits nest too deep");
            }
            if not is_share(fork.share) {
                return .some("a split leaves one side no room");
            }
            for child in fork.children {
                if u64.(child) < NODES_MAX and u64.(tiles.nodes[u64.(child)].parent) != index {
                    return .some("a node names another split than the one it hangs in");
                }
                if let .some(problem) := tiles.problem_under(u64.(child), depth + 1, seen, open) {
                    return .some(problem);
                }
            }
        };
    }
    return .none;
};

/// False for what is no number too.
const is_share := fn(share: f32) -> b8 {
    return share >= SHARE_MIN and share <= 1.0 - SHARE_MIN;
};

// As text.

/// What a view may be called, so that it reads back as one word.
pub const is_name := fn(name: String) -> b8 {
    for byte in name.bytes() {
        if not is_name_byte(*byte) {
            return false;
        }
    }
    return name.count > 0;
};

const is_name_byte := fn(byte: u8) -> b8 {
    let is_letter := (byte >= 'a' and byte <= 'z') or (byte >= 'A' and byte <= 'Z');
    return is_letter or (byte >= '0' and byte <= '9') or byte == '_' or byte == '-';
};

/// The line `parse` reads, which lasts as long as `context.temporary`.
pub const Tiles.to_text := fn(tiles: *Tiles, names: Slice(*String)) -> String
requires names.count == u64.(tiles.view_count) and (tiles.problem() is .none)
{
    for name in names {
        assert is_name(*name);
    }
    let mut written := text.Buffer.create(context.temporary);
    let is_written := tiles.node_write(u64.(tiles.root), names, &mut written) is .value(_);
    assert is_written;
    return written.view();
};

const Tiles.node_write := fn(
    tiles: *Tiles,
    index: u64,
    names: Slice(*String),
    written: *mut text.Buffer,
) -> Result(void, arena.OutOfMemory)
limit depth DEPTH_MAX + 1
{
    switch tiles.nodes[index].kind {
        case .free: {};
        case .fork(fork): {
            written.write(if fork.way == .row { "row(" } else { "column(" })!;
            written.write(f"{fork.share:.3}")!;
            written.write(", ")!;
            tiles.node_write(u64.(fork.children[0]), names, written)!;
            written.write(", ")!;
            tiles.node_write(u64.(fork.children[1]), names, written)!;
            written.write(")")!;
        };
        case .pane(pane): {
            written.write("pane(")!;
            for place in 0 .. pane.tabs.count {
                if place > 0 {
                    written.write(", ")!;
                }
                written.write(names[u64.(pane.tabs[place])])!;
                if place == u64.(pane.active) {
                    written.write("*")!;
                }
            }
            written.write(")")!;
        };
    }
};

pub const ParseError := struct {
    /// The byte it stopped at.
    at: u64;
    reason: String;
};

pub const ParseError.format := fn(
    failure: *ParseError,
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    return out.write(f"{failure.reason} at byte {failure.at}");
};

const Reader := struct {
    source: Slice(*u8);
    at: u64 = 0;
    names: Slice(*String);
    tiles: Tiles;
};

/// Any text is safe to read. Views that `names` has and the text leaves out are closed.
pub const parse := fn(source: String, names: Slice(*String)) -> Result(Tiles, ParseError)
requires names.count <= VIEWS_MAX
{
    let mut reader: Reader = .{
        source = source.bytes(),
        names,
        tiles = .{ view_count = convert.exact(u32, names.count) },
    };
    let root := reader.node(0, 0)!;
    reader.skip();
    if reader.at != reader.source.count {
        return .error(.{ at = reader.at, reason = "there is more after the layout" });
    }
    reader.tiles.root = root;
    reader.tiles.focused = reader.tiles.first_pane(u64.(root));
    // What the words can still get wrong, as an empty pane beside another.
    if let .some(reason) := reader.tiles.problem() {
        return .error(.{ at = reader.at, reason });
    }
    return .value(reader.tiles);
};

const Reader.skip := fn(reader: *mut Reader) {
    while reader.at < reader.source.count and text.is_space(
        reader.source[reader.at],
    ) limit iterations reader.source.count {
        reader.at += 1;
    }
};

const Reader.accept := fn(reader: *mut Reader, byte: u8) -> b8 {
    reader.skip();
    if reader.at == reader.source.count or reader.source[reader.at] != byte {
        return false;
    }
    reader.at += 1;
    return true;
};

const Reader.expect := fn(reader: *mut Reader, byte: u8, reason: String) -> Result(void, ParseError) {
    return if reader.accept(byte) { .value(.{}) } else { .error(.{ at = reader.at, reason }) };
};

const Reader.word := fn(reader: *mut Reader) -> String {
    reader.skip();
    let start := reader.at;
    while reader.at < reader.source.count and is_name_byte(
        reader.source[reader.at],
    ) limit iterations reader.source.count {
        reader.at += 1;
    }
    return text.from_utf8(reader.source[start .. reader.at]).or("");
};

const Reader.node := fn(reader: *mut Reader, parent: u8, depth: u32) -> Result(u8, ParseError)
limit depth DEPTH_MAX + 2
{
    reader.skip();
    let start := reader.at;
    let word := reader.word();
    let is_fork := word == "row" or word == "column";
    if not is_fork and word != "pane" {
        return .error(.{ at = start, reason = "row, column or pane is missing" });
    }
    // A split takes itself and a pane on each side at the least, so a tree that runs out is refused before it does.
    if reader.tiles.free_count() < (if is_fork { 3 } else { 1 }) {
        return .error(.{ at = start, reason = f"there are more than {PANES_MAX} panes" });
    }
    if is_fork and depth == DEPTH_MAX {
        return .error(.{ at = start, reason = f"splits nest more than {DEPTH_MAX} deep" });
    }
    reader.expect('(', "( is missing")!;
    if not is_fork {
        let index := reader.tiles.take(.pane(.{}));
        reader.tiles.nodes[u64.(index)].parent = parent;
        reader.tabs(u64.(index))!;
        return .value(index);
    }

    let way: Way = if word == "row" { .row } else { .column };
    let index := reader.tiles.take(.fork(.{ way }));
    reader.tiles.nodes[u64.(index)].parent = parent;
    let share := reader.share()!;
    reader.expect(',', ", is missing")!;
    let first := reader.node(index, depth + 1)!;
    reader.expect(',', ", is missing")!;
    let second := reader.node(index, depth + 1)!;
    reader.expect(')', ") is missing")!;
    reader.tiles.nodes[u64.(index)].kind = .fork(.{ way, share, children = .{ first, second } });
    return .value(index);
};

const Reader.share := fn(reader: *mut Reader) -> Result(f32, ParseError) {
    reader.skip();
    let start := reader.at;
    while reader.at < reader.source.count and reader.source[reader.at] != ',' limit iterations reader.source.count {
        reader.at += 1;
    }
    let words := text.trim(text.from_utf8(reader.source[start .. reader.at]).or(""));
    let share := f32.parse(words).or(f32.nan);
    if not is_share(share) {
        return .error(.{ at = start, reason = f"a share from {SHARE_MIN} to {1.0 - SHARE_MIN} is missing" });
    }
    return .value(share);
};

const Reader.tabs := fn(reader: *mut Reader, index: u64) -> Result(void, ParseError) {
    if reader.accept(')') {
        return .value(.{});
    }
    let mut active: ?u8 = .none;
    // No view is open twice, so there are no more turns than views.
    for _ in 0 .. VIEWS_MAX {
        reader.skip();
        let start := reader.at;
        let word := reader.word();
        let mut view: ?u32 = .none;
        for place in 0 .. reader.names.count {
            if reader.names[place] == word {
                view = .some(convert.exact(u32, place));
            }
        }
        let .some(found) := view else {
            return .error(.{ at = start, reason = "the name of a view is missing" });
        };
        if reader.tiles.pane_of(found) is .some(_) {
            return .error(.{ at = start, reason = f"{word} is open twice" });
        }
        reader.tiles.put(index, found);
        if reader.accept('*') and active is .none {
            active = .some(reader.tiles.pane(index).active);
        }
        if not reader.accept(',') {
            break;
        }
    }
    reader.tiles.pane(index).active = active.or(0);
    return reader.expect(')', ") is missing");
};

// The pass.

/// What a pane's button asked for. It is done after the last pane, so none changes under the walk.
const Ask := union {
    nothing;
    close: u32;
    add: struct { pane: u64; view: u32; };
    split: struct { pane: u64; way: Way; view: u32; };
    maximize: ?u64;
};

/// The layout, in all the room its container gives it. `body` fills the pane of each view that shows.
pub const Interface.tiles := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    tiles: *mut Tiles,
    names: Slice(*String),
    $body: fn(interface: *mut Interface(State, presenter), view: u32),
    site: meta.Location = meta.caller(),
)
requires names.count == u64.(tiles.view_count) and (tiles.problem() is .none)
{
    let frame: ui.Panel = .{ width = ui.grow(), height = ui.grow(), is_frameless = true };
    if not interface.panel_begin(id, frame, site) {
        return;
    }
    let start := if let .some(maximized) := tiles.maximized { u64.(maximized) } else { u64.(tiles.root) };
    let mut ask: Ask = .nothing;
    let census := tiles.census(names);
    interface.tile(tiles, names, &census, start, &mut ask, body);
    interface.panel_end();
    switch ask {
        case .nothing: {};
        case .close(view): { tiles.tab_remove(view); };
        case .add(added): { tiles.tab_add(added.pane, added.view); };
        case .maximize(pane): { tiles.maximize_set(pane); };
        case .split(split): {
            // The button is only there where there is room.
            let is_split := tiles.split(split.pane, split.way, split.view) is .value(_);
            assert is_split;
        };
    }
};

/// What every pane of a pass asks of the whole layout, counted once before the first pane and not by each.
const Census := struct {
    /// The views that are open in no pane, which the add button of each pane lists.
    closed_names: String[VIEWS_MAX] = .{};
    closed_views: u32[VIEWS_MAX] = .{};
    closed_count: u64 = 0;
    free_nodes: u64 = 0;
};

const Tiles.census := fn(tiles: *Tiles, names: Slice(*String)) -> Census {
    let mut census: Census = .{};
    let mut open_views: u32 = 0;
    for node in &tiles.nodes {
        if let .pane(pane) := node.kind {
            for place in 0 .. pane.tabs.count {
                open_views = open_views | (u32.(1) << u32.(pane.tabs[place]));
            }
        } else if node.kind is .free {
            census.free_nodes += 1;
        }
    }
    for view in 0 .. tiles.view_count {
        if ((open_views >> view) & 1) == 0 {
            census.closed_names[census.closed_count] = names[u64.(view)];
            census.closed_views[census.closed_count] = view;
            census.closed_count += 1;
        }
    }
    return census;
};

const Interface.tile := fn(
    interface: *mut Interface($State, $presenter),
    tiles: *mut Tiles,
    names: Slice(*String),
    census: *Census,
    index: u64,
    ask: *mut Ask,
    $body: fn(interface: *mut Interface(State, presenter), view: u32),
)
limit depth DEPTH_MAX + 1
{
    let .fork(fork) := tiles.nodes[index].kind else {
        interface.tile_pane(tiles, names, census, index, ask, body);
        return;
    };
    let mut share := fork.share;
    let options: ui.Split = .{
        direction = if fork.way == .row { .row } else { .column },
        pane_minimum = PANE_MINIMUM,
        width = ui.grow(),
        height = ui.grow(),
    };
    // Named by its node, which no string is made of.
    let around := interface.identity();
    interface.identity_set(ui.id_ordinal(around, index));
    interface.split(
        "split",
        options,
        &mut share,
        fn[tiles, names, census, fork, ask](interface) {
            interface.tile(tiles, names, census, u64.(fork.children[0]), ask, body);
        },
        fn[tiles, names, census, fork, ask](interface) {
            interface.tile(tiles, names, census, u64.(fork.children[1]), ask, body);
        },
    );
    interface.identity_set(around);
    share = math.clamp(share, SHARE_MIN ..= 1.0 - SHARE_MIN);
    if share != fork.share and let .fork(kept) := &mut tiles.nodes[index].kind {
        kept.share = share;
        tiles.revision +%= 1;
    }
};

const Interface.tile_pane := fn(
    interface: *mut Interface($State, $presenter),
    tiles: *mut Tiles,
    names: Slice(*String),
    census: *Census,
    index: u64,
    ask: *mut Ask,
    $body: fn(interface: *mut Interface(State, presenter), view: u32),
) {
    let before := *tiles.pane(index);
    let view: ?u32 = if before.tabs.count > 0 { .some(u32.(before.tabs[u64.(before.active)])) } else { .none };
    // A hole the scene shows through: no ground, no tabs and no claim on the pointer.
    let is_viewport := if let .some(shown) := view { tiles.is_viewport(shown) } else { false };
    let frame: ui.Panel = .{
        width = ui.grow(),
        height = ui.grow(),
        gap = .some(0.0),
        padding = if is_viewport { .none } else { .some(PANE_INSET) },
        is_frameless = is_viewport,
    };
    // Named by its node, which no string is made of.
    let around := interface.identity();
    interface.identity_set(ui.id_ordinal(around, index));
    let is_open := interface.panel_begin("pane", frame);
    if not is_open {
        interface.identity_set(around);
        return;
    }
    // Inside, the pane has an identity of its own, and the one around it is given back where the pane ends.
    if not is_viewport {
        // Beside a viewport a click on the empty part of a pane is none on the scene.
        let top := *interface.state.top();
        interface.state.world_claim(top.bounds.intersection(top.clip));
        interface.tile_bar(tiles, names, census, index, ask);
        interface.separator();
    }
    let inner: ui.Panel = .{
        width = ui.grow(),
        height = ui.grow(),
        padding = if is_viewport { .none } else { .some(interface.look().style.padding) },
        is_frameless = true,
    };
    // By the view and not by the pane, so each keeps its own place as the tabs change.
    let pane_key := interface.identity();
    if let .some(shown) := view {
        interface.identity_set(ui.id_ordinal(pane_key, u64.(shown)));
    }
    let is_body_open := interface.panel_begin("body", inner);
    if is_body_open {
        if let .some(shown) := view {
            interface.keyed(u64.(shown), fn[shown](interface) body(interface, shown));
        } else {
            interface.label(EMPTY, interface.look().style.text_dim);
        }
        interface.panel_end();
        tiles.pane(index).body = interface.last_bounds();
    }
    // Where the body is open the pane is the top again only now.
    interface.identity_set(pane_key);
    interface.panel_end();
    interface.identity_set(around);
};

/// The tabs, a close behind the one that shows, and at the end add, split side by side, split below and maximize.
const Interface.tile_bar := fn(
    interface: *mut Interface($State, $presenter),
    tiles: *mut Tiles,
    names: Slice(*String),
    census: *Census,
    index: u64,
    ask: *mut Ask,
) {
    let bar: ui.Panel = .{
        direction = .row,
        width = ui.grow(),
        align = .center,
        gap = .some(0.0),
        is_frameless = true,
    };
    if not interface.panel_begin("bar", bar) {
        return;
    }
    let pane := *tiles.pane(index);
    let active := u64.(pane.active);
    let mut cell: Rect = .{};
    for place in 0 .. pane.tabs.count {
        let view := u32.(pane.tabs[place]);
        let name := names[u64.(view)];
        if interface.selectable(name, place == active, true) and place != active {
            tiles.tab_add(index, view);
        }
        if place == active {
            cell = interface.last_bounds();
            if interface.mark_button(f"close {name}", .close) {
                *ask = .close(view);
            }
        }
    }
    let thickness := interface.look().focus_bar;
    let mark: Rect = .{
        x = math.round(cell.x),
        y = math.round(cell.far().y - thickness),
        width = math.round(cell.width),
        height = thickness,
    };
    if cell.width > 0.0 and interface.is_drawn(mark) {
        interface.draw(.{ content = .underline(.{}), bounds = mark, color = interface.look().style.accent });
    }
    interface.size_next(ui.grow());
    let _ := interface.space(0.0, 0.0);

    let shown := if pane.tabs.count > 0 { names[u64.(pane.tabs[active])] } else { "pane" };
    if let .some(picked) := interface.tile_add(shown, census.closed_names[..census.closed_count]) {
        *ask = .add(.{ pane = index, view = census.closed_views[picked] });
    }

    // The shown view moves into the new pane where others stay behind, and else the first closed one opens there.
    let has_others := pane.tabs.count > 1;
    let has_room := census.free_nodes >= 2 and tiles.depth(index) < u64.(DEPTH_MAX);
    let can_split := pane.tabs.count > 0 and (has_others or census.closed_count > 0) and has_room;
    let moved := if has_others { u32.(pane.tabs[active]) } else { census.closed_views[0] };
    interface.disabled(
        not can_split,
        fn[ask, shown, index, moved](interface) {
            if interface.mark_button(f"{shown}: split side by side", .split_row) {
                *ask = .split(.{ pane = index, way = .row, view = moved });
            }
            if interface.mark_button(f"{shown}: split below", .split_column) {
                *ask = .split(.{ pane = index, way = .column, view = moved });
            }
        },
    );
    let is_maximized := if let .some(maximized) := tiles.maximized { u64.(maximized) == index } else { false };
    let what := if is_maximized { "restore" } else { "maximize" };
    if interface.mark_button(f"{shown}: {what}", if is_maximized { .restore } else { .maximize }) {
        *ask = .maximize(if is_maximized { .none } else { .some(index) });
    }
    interface.panel_end();
};

/// The button that lists the views that are open nowhere. With none it is greyed and stays, so the row does not shift.
const Interface.tile_add := fn(
    interface: *mut Interface($State, $presenter),
    shown: String,
    closed: Slice(*String),
) -> ?u64 {
    let state := &mut interface.state;
    let key := ui.id_named(state.top().scope_key, "add");
    let is_open := state.open == key and closed.count > 0;
    let mut is_pressed: b8 = false;
    interface.disabled(
        closed.count == 0,
        fn[shown, mut is_pressed](interface) {
            is_pressed = interface.mark_button(f"{shown}: add a tab", .add);
        },
    );
    let button := interface.last_bounds();
    if is_pressed {
        state.open_set(if is_open { 0 } else { key }, state.widget_last);
    }
    if not is_open {
        return .none;
    }
    state.is_open_seen = true;
    let mut picked: u64 = 0;
    let is_taken := interface.choice_list("add", closed, &mut picked, .{ trigger = button, is_marked = false });
    if interface.is_input() {
        interface.open_dismiss(button);
    }
    state.last = button;
    if not is_taken {
        return .none;
    }
    state.open_close(true);
    return .some(picked);
};
