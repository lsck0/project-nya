//! What a person notices first on a screen, checked by the program: widgets on top of each other, words cut or running
//! out of their box, something hanging off the window, text too faint to read, and what blinks. The audit is a presenter
//! around another one. Every widget is still drawn, and is kept as well.
//!
//! ```nya
//! let mut kept := audit.Audit.create()!;
//! defer kept.destroy();
//! let mut audited: audit.Audited(painter.Painter, shapes.PRESENTER) = .{ state = &mut window_shapes, audit = &mut kept };
//! let mut interface := ui.Interface(type_of(audited), audit.presenter(shapes.PRESENTER)).create(&mut audited);
//! menu(&mut interface);
//! for finding in kept.run(.{ width = 1280.0, height = 720.0 }) {
//!     log.warn(kept.line(finding));
//! }
//! kept.reset();
//! ```
//!
//! It sees what the layout decided and no pixels. Contrast is the text's colour against the panel or the body it stands
//! on; text straight over a scene is not judged. The findings fail a test before a person has to look at the picture.
scope audit;

const arena := scope "std/arena";
const convert := scope "std/convert";
const hash := scope "std/hash";
const list := scope "std/list";
const live := scope "std/live";
const math := scope "std/math";
const meta := scope "std/meta";
const storage := scope "std/memory";
const present := scope "engine/ui/present";
const readout := scope "engine/ui/game/readout";
const record := scope "engine/ui/record";
const slice := scope "std/slice";
const text := scope "std/text";
const ui := scope "engine/ui";
const .{ BLACK, Color, TRANSPARENT } := scope "std/color";
const .{ Rect } := scope "std/rect";

/// A screen with more is broken in a way the first ones already say.
pub const FINDINGS_MAX: u64 = 64;

/// How many frames in a row are compared for what blinks.
pub const STEADY_FRAMES: u64 = 4;

/// Pixels two widgets may share, or one may hang past an edge. Rounding and the growth on focus are no faults.
pub const SLACK: f32 = 2.0;

/// A body this opaque is a ground of its own, whatever is under it.
const GROUND_ALPHA_MIN: f32 = 0.9;

const ELLIPSIS := "\u{2026}";

const NUMBER_WIDGETS: u64 = 0;
const NUMBER_FINDINGS: u64 = 1;
const NUMBER_RUNS: u64 = 2;

const AUDIT: live.Kind = .{
    name = "ui audit",
    numbers = .{ .{ name = "widgets" }, .{ name = "findings" }, .{ name = "runs" } },
};

/// The contrast text is held to, of WCAG 2.2. Disabled widgets are exempt there and here.
pub const Level := enum u8 {
    /// What every screen has to pass: 4.5, and 3 for a title.
    double;
    /// What a high contrast theme has to pass: 7, and 4.5 for a title.
    triple;
};

pub const Level.contrast_minimum := fn(level: Level, role: ui.TextRole) -> f32 {
    let is_large := role == .title;
    return switch level {
        case .double: { if is_large { 3.0 } else { 4.5 } };
        case .triple: { if is_large { 4.5 } else { 7.0 } };
    };
};

pub const Fault := enum u8 {
    /// Two widgets cover each other and neither is meant to.
    overlap;
    /// The words end in an ellipsis: the box is narrower than what it has to say.
    text_cut;
    /// A label is wider or taller than its box and runs over its neighbours.
    text_overflow;
    off_window;
    low_contrast;
    /// More widgets than the audit keeps, so the rest was not judged.
    audit_full;
    /// There in the first and the last of the frames compared, and gone in one between.
    blink;
    /// In one place of the order in the first and the last, and in another between.
    reorder;
};

pub const Finding := struct {
    fault: Fault;
    /// The one at fault, by its place in `Audit.widgets`.
    widget: u64;
    /// What it covers, of an overlap.
    other: ?u64 = .none;
    /// Pixels shared, hanging out or running over; the contrast; the widgets drawn; the frame it was gone in.
    amount: f32 = 0.0;
};

/// What the audit knows of a widget beside the widget itself.
pub const Fact := struct {
    /// How many scrims were drawn before it. What covers across one is meant to.
    plane: u32;
    /// What of it the clip leaves, of no size where it leaves nothing.
    seen: Rect;
    /// A panel a person can move, or one that such a panel holds. It may lie over the panels that are none.
    is_window: b8 = false;
    /// The colour of its words, and of a panel its own paper.
    ink: Color = TRANSPARENT;
    /// What the words stand on, opaque; `.none` over a scene.
    ground: ?Color = .none;
    /// A label's size, measured in the room it was given.
    natural: f32x2 = .{ 0.0, 0.0 };
    padding: f32;
    spacing: f32;
    radius: f32;
    outline: f32;
    line_height: f32;
};

pub const Fact.is_seen := fn(fact: *Fact) -> b8 {
    return fact.seen.width > 0.0 and fact.seen.height > 0.0;
};

/// A widget of a frame gone by, as much as tells one that blinks from one that moves.
const Trace := struct {
    /// Of its kind and words.
    key: u64 = 0;
    /// Which of the seen ones with this key it is, counted from 0 in the order drawn.
    ordinal: u32 = 0;
    kind: present.Kind = .rule;
    is_seen: b8 = false;
    layer: s32 = 0;
    plane: u32 = 0;
    bounds: Rect = .{};
};

pub const Options := struct {
    widgets_max: u64 = 1024;
    level: Level = .double;
    memory: *mut arena.Arena = context.allocator;
};

pub const Audit := struct {
    level: Level;
    recorder: record.Recorder;
    /// One for each widget of the recorder.
    facts: Slice(*mut Fact);
    /// The places in `widgets` of the panels with paper of their own, in the order drawn, so `ground_under` looks at
    /// panels and not at every widget.
    framed: Slice(*mut u64);
    framed_count: u64 = 0;
    /// The seen widgets that are no decoration, by where their box starts, left to right.
    overlap_order: Slice(*mut u64);
    /// The first `FINDINGS_MAX` overlaps found, by the widget drawn first and then the one drawn after it, which is the
    /// order a pass over the widgets reports them in. `overlaps_next` is how many `run` has reported already.
    overlaps: list.Fixed(Finding, FINDINGS_MAX) = .{};
    overlaps_next: u64 = 0;
    looks: present.Look[present.LOOKS_MAX];
    depth: u64 = 0;
    plane: u32 = 0;
    findings: list.Fixed(Finding, FINDINGS_MAX) = .{};
    /// `STEADY_FRAMES` rows of `facts.count`, used as a ring.
    traces: Slice(*mut Trace);
    /// How many slots each table of a frame has: twice the widgets, so a probe ends within a few steps.
    trace_slots: u64;
    /// `STEADY_FRAMES` rows of `trace_slots`: where the seen trace of these words and this ordinal stands, as its place
    /// in the row of `traces` plus 1, and 0 in a slot that is empty.
    trace_places: Slice(*mut u32);
    /// The same for the seen labels, by the corner and the height of their box.
    label_places: Slice(*mut u32);
    /// What `steady_keep` counts ordinals with: the latest trace of each words, as a place plus 1.
    trace_latest: Slice(*mut u32);
    trace_counts: u64[STEADY_FRAMES] = .{};
    trace_first: u64 = 0;
    trace_frames: u64 = 0;
    object: live.Object;
};

pub const Audit.create := fn(
    options: Options = .{},
    site: meta.Location = meta.caller(),
) -> Result(Audit, arena.OutOfMemory)
requires options.widgets_max > 0
{
    let memory := options.memory;
    let facts := memory.push_uninitialized(Fact, options.widgets_max, site)!;
    let framed := memory.push_uninitialized(u64, options.widgets_max, site)!;
    let overlap_order := memory.push_uninitialized(u64, options.widgets_max, site)!;
    let traces := memory.push_slice(Trace, options.widgets_max * STEADY_FRAMES, site)!;
    let trace_slots := options.widgets_max * 2;
    let trace_places := memory.push_slice(u32, trace_slots * STEADY_FRAMES, site)!;
    let label_places := memory.push_slice(u32, trace_slots * STEADY_FRAMES, site)!;
    let trace_latest := memory.push_slice(u32, trace_slots, site)!;
    let recorder := record.Recorder.create(.{ widgets_max = options.widgets_max, memory }, site)!;
    let object := context.live.open(&AUDIT, "ui audit", site);
    return .{
        level = options.level,
        recorder,
        facts,
        framed,
        overlap_order,
        looks = .{},
        traces,
        trace_slots,
        trace_places,
        label_places,
        trace_latest,
        object,
    };
};

#resource.Release
pub const Audit.destroy := fn(audit: *mut Audit) {
    audit.recorder.destroy();
    context.live.close(audit.object);
};

/// Forgets the frame and its findings. Call it before the next one is drawn. The frames kept for `steady_run` stay.
pub const Audit.reset := fn(audit: *mut Audit) {
    audit.recorder.reset();
    audit.findings = .{};
    audit.overlaps = .{};
    audit.overlaps_next = 0;
    audit.framed_count = 0;
    audit.plane = 0;
};

pub const Audit.widgets := fn(audit: *Audit) -> Slice(*present.WidgetDraw) {
    return audit.recorder.widgets();
};

/// The place in `widgets` of the topmost one of `kind` with these words that is not clipped away: a dialog's button and
/// not the one its scrim dims. Of several on one layer it is the first drawn.
pub const Audit.find := fn(audit: *Audit, kind: present.Kind, label: String) -> ?u64 {
    let mut found: ?u64 = .none;
    for index in 0 .. audit.recorder.count {
        let widget := &audit.widgets()[index];
        if widget.kind() != kind or widget.label != label or not audit.facts[index].is_seen() {
            continue;
        }
        let is_above := if let .some(best) := found { audit.is_over(index, best) } else { true };
        if is_above {
            found = index;
        }
    }
    return found;
};

const Audit.is_over := fn(audit: *Audit, index: u64, other: u64) -> b8 {
    let plane := audit.facts[index].plane;
    let other_plane := audit.facts[other].plane;
    return plane > other_plane
        or (plane == other_plane and audit.widgets()[index].layer > audit.widgets()[other].layer);
};

// The presenter around the presenter.

/// The state of `presenter(inner)`.
pub const Audited := struct(State: type, inner: present.Presenter(State)) {
    state: *mut State;
    audit: *mut Audit;
};

pub const presenter := fn($inner: present.Presenter($State)) -> present.Presenter(Audited(State, inner)) {
    return .{
        name = inner.name,
        has_visual_order = inner.has_visual_order,
        can_mirror = inner.can_mirror,
        look_build,
        look_use,
        measure,
        advance,
        fit,
        draw,
    };
};

const look_build := fn(
    audited: *mut Audited($State, $inner),
    depth: u64,
    style: *ui.Style,
    scale: f32,
) -> present.Look {
    let look := inner.look_build(audited.state, depth, style, scale);
    audited.audit.looks[depth] = look;
    return look;
};

const look_use := fn(audited: *mut Audited($State, $inner), depth: u64) {
    audited.audit.depth = depth;
    inner.look_use(audited.state, depth);
};

const measure := fn(
    audited: *mut Audited($State, $inner),
    role: ui.TextRole,
    content: String,
    room: f32,
    overflow: ui.Overflow,
) -> f32x2 {
    return inner.measure(audited.state, role, content, room, overflow);
};

const advance := fn(audited: *mut Audited($State, $inner), role: ui.TextRole, content: String, bytes: u64) -> f32 {
    return inner.advance(audited.state, role, content, bytes);
};

const fit := fn(audited: *mut Audited($State, $inner), role: ui.TextRole, content: String, room: f32) -> u64 {
    return inner.fit(audited.state, role, content, room);
};

const draw := fn(audited: *mut Audited($State, $inner), widget: *present.WidgetDraw) {
    inner.draw(audited.state, widget);

    // Measured by `Interface.label` in the look it was laid out in, where it measured at all. A label with no room of its
    // own is measured here, at the width of its box.
    let natural: f32x2 = if let .label(label) := widget.content and widget.label.count > 0 {
        if label.natural != f32x2.{ 0.0, 0.0 } {
            label.natural
        } else {
            let room := if label.room > 0.0 { label.room } else { widget.bounds.width };
            inner.measure(audited.state, widget.role, widget.label, room, label.overflow)
        }
    } else {
        .{ 0.0, 0.0 }
    };
    audited.audit.keep(widget, natural);
};

const Audit.keep := fn(audit: *mut Audit, widget: *present.WidgetDraw, natural: f32x2) {
    if widget.kind() == .scrim {
        audit.plane += 1;
    }
    let index := audit.recorder.count;
    record.PRESENTER.draw(&mut audit.recorder, widget);
    if audit.recorder.count == index {
        return;
    }
    let look := &audit.looks[audit.depth];
    let mut fact: Fact = .{
        plane = audit.plane,
        seen = if widget.is_unclipped { widget.bounds } else { widget.bounds.intersection(widget.clip) },
        natural,
        padding = look.padding,
        spacing = look.spacing,
        radius = look.radius,
        outline = look.outline,
        line_height = look.line_height(widget.role),
    };
    if let .panel(panel) := widget.content {
        fact.is_window = panel.options.is_draggable;
    }
    audit.colors_set(index, &mut fact);
    audit.facts[index] = fact;
    if audit.is_framed(index) {
        audit.framed[audit.framed_count] = index;
        audit.framed_count += 1;
    }
};

/// Reads the ink off the widget, and the ground off the panel under it and its own body.
const Audit.colors_set := fn(audit: *Audit, index: u64, fact: *mut Fact) {
    let widget := &audit.widgets()[index];
    let style := &audit.looks[audit.depth].style;
    let under := audit.ground_under(index);
    fact.ground = under;
    fact.ink = style.text.normal.mixed(style.text.focused, widget.state.focus);

    // A body the presenter draws in the colours of a button.
    let mut has_body := false;
    switch &widget.content {
        case .panel(panel): {
            fact.ink = panel.options.fill.or(style.panel);
            fact.ground = .none;
        };
        case .label, .meter, .heat, .pair: {
            fact.ink = widget.color;
        };
        case .tag(marker): {
            fact.ink = widget.color;
            if marker.shape == .chip {
                let body := style.button.normal.mixed(marker.tone, readout.TAG_WASH);
                fact.ground = .some(present.color_with_alpha(body, 1.0));
            }
        };
        case .chrome(chrome): {
            has_body = chrome.has_body;
            if not has_body {
                fact.ink = if widget.state.is_disabled { style.text.disabled } else { style.text.normal };
            }
        };
        case .button, .upload, .selectable, .toggle, .slider, .radio, .dropdown, .field, .segment, .section: {
            has_body = true;
        };
        case .scrim, .page, .color_picker, .chart, .icon, .qr, .grip, .scrollbar: {
        };
        case .rule, .stripe, .underline, .row, .menu_item, .radial, .header: {
        };
    }
    if has_body {
        let body := style.button.normal.mixed(style.button.focused, widget.state.focus);
        if under is .some(_) or body.alpha >= GROUND_ALPHA_MIN {
            fact.ground = .some(color_over(under.or(BLACK), body));
        }
    }
};

/// The paper of the nearest panel under the middle of a widget, on its layer. A panel is drawn before what it holds, and
/// only the panels with paper of their own, the `framed` ones, are looked at.
const Audit.ground_under := fn(audit: *Audit, index: u64) -> ?Color {
    let widgets := audit.widgets();
    let layer := widgets[index].layer;
    let middle := widgets[index].bounds.center();
    for back in 0 .. audit.framed_count {
        let place := audit.framed[audit.framed_count - 1 - back];
        let panel := &widgets[place];
        if panel.layer == layer and panel.bounds.contains(middle) {
            return .some(color_over(BLACK, audit.facts[place].ink));
        }
    }
    return .none;
};

/// `color` laid over an opaque `under`.
const color_over := fn(under: Color, color: Color) -> Color {
    return present.color_with_alpha(under.mixed(color, color.alpha), 1.0);
};

/// A panel with paper of its own.
const Audit.is_framed := fn(audit: *Audit, index: u64) -> b8 {
    return if let .panel(panel) := audit.widgets()[index].content { not panel.options.is_frameless } else { false };
};

// Judging a frame.

/// Judges every widget kept since the last `reset` against the surface's rectangle.
@trace("ui.audit.run")
pub const Audit.run := fn(audit: *mut Audit, surface: Rect) -> Slice(*Finding)
requires surface.width > 0.0 and surface.height > 0.0
{
    audit.findings = .{};
    let count := audit.recorder.count;
    if audit.recorder.dropped > 0 and count > 0 {
        let drawn := convert.round_nearest(f32, count + audit.recorder.dropped);
        audit.report(.{ fault = .audit_full, widget = count - 1, amount = drawn });
    }
    audit.windows_spread();
    audit.overlaps_find();
    for index in 0 .. count {
        // A row scrolled out of its list is nobody's to judge.
        if audit.facts[index].is_seen() {
            audit.judge(index, surface);
            audit.overlaps_report(index);
        }
    }
    context.live.set(audit.object, NUMBER_WIDGETS, count);
    context.live.set(audit.object, NUMBER_FINDINGS, audit.findings.count);
    context.live.add(audit.object, NUMBER_RUNS, 1);
    return audit.findings.view();
};

const Audit.report := fn(audit: *mut Audit, finding: Finding) {
    if audit.findings.count < FINDINGS_MAX {
        _ = audit.findings.push(finding);
    }
};

/// The panels inside a window move with it, so they lie over what it lies over.
const Audit.windows_spread := fn(audit: *mut Audit) {
    let count := audit.recorder.count;
    for index in 0 .. count {
        if not audit.facts[index].is_window {
            continue;
        }
        for inner in index + 1 .. count {
            // The planes only count up, so what lies past the window's own has no window in it.
            if audit.facts[inner].plane != audit.facts[index].plane {
                break;
            }
            if audit.facts[inner].is_window {
                continue;
            }
            if audit.is_level(index, inner) and audit.holds(index, inner) {
                audit.facts[inner].is_window = true;
            }
        }
    }
};

const Audit.is_level := fn(audit: *Audit, index: u64, other: u64) -> b8 {
    return audit.facts[index].plane == audit.facts[other].plane
        and audit.widgets()[index].layer == audit.widgets()[other].layer;
};

const Audit.judge := fn(audit: *mut Audit, index: u64, surface: Rect) {
    let widget := &audit.widgets()[index];
    let fact := &audit.facts[index];
    let kind := widget.kind();
    if kind != .scrim and kind != .page {
        let across := math.max(surface.x - fact.seen.x, fact.seen.far().x - surface.far().x);
        let down := math.max(surface.y - fact.seen.y, fact.seen.far().y - surface.far().y);
        let hanging := math.max(across, down);
        if hanging > SLACK {
            audit.report(.{ fault = .off_window, widget = index, amount = hanging });
        }
    }

    let chosen := if let .dropdown(dropdown) := widget.content { dropdown.chosen } else { "" };
    if is_cut(widget.label) or is_cut(chosen) {
        audit.report(.{ fault = .text_cut, widget = index });
    }
    if kind == .label and widget.label.count > 0 {
        let across := fact.natural.x - widget.bounds.width;
        let over := math.max(across, fact.natural.y - widget.bounds.height);
        if over > SLACK {
            audit.report(.{ fault = .text_overflow, widget = index, amount = over });
        }
    }
    let has_words := widget.label.count > 0 or chosen.count > 0;
    if let .some(ground) := fact.ground and has_words and not widget.state.is_disabled {
        let contrast := fact.ink.contrast(ground);
        if contrast < audit.level.contrast_minimum(widget.role) {
            audit.report(.{ fault = .low_contrast, widget = index, amount = contrast });
        }
    }
};

const is_cut := fn(content: String) -> b8 {
    return content.count > ELLIPSIS.count and text.ends_with(content, ELLIPSIS);
};

/// Finds the overlaps of the whole frame in one sweep from left to right: a widget is tried against the ones that start
/// before it ends, and not against every later one. They are kept in the order `run` reports them in, so a pair is
/// reported once, by the one drawn first.
const Audit.overlaps_find := fn(audit: *mut Audit) {
    audit.overlaps = .{};
    audit.overlaps_next = 0;
    let mut ordered: u64 = 0;
    for index in 0 .. audit.recorder.count {
        if audit.facts[index].is_seen() and not is_decoration(audit.widgets()[index].kind()) {
            audit.overlap_order[ordered] = index;
            ordered += 1;
        }
    }
    let order := audit.overlap_order[0 .. ordered];
    let facts := audit.facts;
    slice.sort_by(order, fn[facts](left, right) facts[*left].seen.x < facts[*right].seen.x);
    for place in 0 .. ordered {
        let end := audit.facts[order[place]].seen.far().x;
        for next in place + 1 .. ordered {
            if audit.facts[order[next]].seen.x >= end {
                break;
            }
            audit.overlap_try(math.min(order[place], order[next]), math.max(order[place], order[next]));
        }
    }
};

/// `index` against `other`, drawn after it.
const Audit.overlap_try := fn(audit: *mut Audit, index: u64, other: u64) {
    if audit.is_meant(index, other) {
        return;
    }
    let shared := audit.facts[index].seen.intersection(audit.facts[other].seen);
    if shared.width > SLACK and shared.height > SLACK {
        let amount := math.min(shared.width, shared.height);
        audit.overlap_keep(.{ fault = .overlap, widget = index, other = .some(other), amount });
    }
};

/// Files `finding` among the overlaps by the order of its two widgets, and lets the last of `FINDINGS_MAX` go.
const Audit.overlap_keep := fn(audit: *mut Audit, finding: Finding) {
    let mut position := audit.overlaps.count;
    for back in 0 .. audit.overlaps.count {
        let held := &audit.overlaps[audit.overlaps.count - 1 - back];
        if held.widget < finding.widget or (held.widget == finding.widget and held.other.or(0) <= finding.other.or(0)) {
            break;
        }
        position -= 1;
    }
    if position == FINDINGS_MAX {
        return;
    }
    if audit.overlaps.count == FINDINGS_MAX {
        _ = audit.overlaps.pop();
    }
    _ = audit.overlaps.insert(position, finding);
};

/// Reports the overlaps of `index`, which `run` reaches in the order of the widgets.
const Audit.overlaps_report := fn(audit: *mut Audit, index: u64) {
    for next in audit.overlaps_next .. audit.overlaps.count {
        if audit.overlaps[next].widget != index {
            return;
        }
        audit.report(audit.overlaps[next]);
        audit.overlaps_next = next + 1;
    }
};

/// Whether `other`, drawn after `index`, may cover it.
const Audit.is_meant := fn(audit: *Audit, index: u64, other: u64) -> b8 {
    let widget := &audit.widgets()[index];
    let over := &audit.widgets()[other];
    let fact := &audit.facts[index];
    let over_fact := &audit.facts[other];
    if fact.plane != over_fact.plane {
        // What a scrim dims has to stay under what came after it. On a higher layer it shows through the dialog.
        return widget.layer <= over.layer;
    }
    if widget.layer != over.layer {
        // Across layers only two panels are judged: a list opened over its field is meant to be, a window that hides a
        // menu is not.
        let (.panel(panel), .panel(over_panel)) := (widget.content, over.content) else {
            return true;
        };
        if panel.options.is_frameless or over_panel.options.is_frameless {
            return true;
        }
        // Of two that float the upper is a menu over something that floats itself; a higher `z` says so aloud.
        let is_raised := if over.layer > widget.layer {
            over_panel.options.z > panel.options.z
        } else {
            panel.options.z > over_panel.options.z
        };
        if panel.is_floating or over_panel.is_floating or is_raised or fact.is_window != over_fact.is_window {
            return true;
        }
    } else if audit.is_framed(index) and audit.is_framed(other) and is_floating(widget) != is_floating(over) {
        return true;
    }
    return audit.holds(index, other) or audit.holds(other, index);
};

const is_floating := fn(widget: *present.WidgetDraw) -> b8 {
    return if let .panel(panel) := widget.content { panel.is_floating } else { false };
};

/// What lies on or along other widgets by its nature.
const is_decoration := fn(kind: present.Kind) -> b8 {
    return kind == .scrim or kind == .page or kind == .scrollbar or kind == .rule or kind == .stripe
        or kind == .underline;
};

/// `outer` contains `inner` on purpose: a panel or a row what is in it, and anything its icon.
const Audit.holds := fn(audit: *Audit, outer: u64, inner: u64) -> b8 {
    let holder := &audit.widgets()[outer];
    let held := &audit.widgets()[inner];
    let is_panel := holder.kind() == .panel;
    if not is_panel and holder.kind() != .row and held.kind() != .icon {
        return false;
    }
    // A panel inside another shares its layer, so two of one size on two layers are piled up.
    if is_panel and held.kind() == .panel and holder.layer != held.layer {
        return false;
    }
    let room := audit.facts[outer].seen.expanded(SLACK);
    let seen := audit.facts[inner].seen;
    let starts_inside := seen.x >= room.x and seen.y >= room.y and seen.x <= room.far().x and seen.y <= room.far().y;
    if starts_inside and seen.far().x <= room.far().x and seen.far().y <= room.far().y {
        return true;
    }
    // What a scrolling panel holds runs past its bottom, but begins inside and is no wider.
    return is_panel and holder.layer == held.layer and starts_inside and seen.width <= room.width;
};

// What blinks.

/// Keeps the frame as the latest of `STEADY_FRAMES`. Call it before `reset`.
pub const Audit.steady_keep := fn(audit: *mut Audit) {
    if audit.trace_frames == STEADY_FRAMES {
        audit.trace_first = (audit.trace_first + 1) % STEADY_FRAMES;
        audit.trace_frames -= 1;
    }
    let row := (audit.trace_first + audit.trace_frames) % STEADY_FRAMES;
    audit.trace_frames += 1;
    audit.trace_counts[row] = audit.recorder.count;
    let start := row * audit.facts.count;
    let traces := audit.traces[start .. start + audit.recorder.count];
    let places := audit.places_of(row);
    let labels := audit.labels_of(row);
    let latest := audit.trace_latest;
    storage.fill(places, 0);
    storage.fill(labels, 0);
    storage.fill(latest, 0);
    for index in 0 .. audit.recorder.count {
        let widget := &audit.widgets()[index];
        let fact := &audit.facts[index];
        let key := hash.of((widget.kind(), widget.label));
        traces[index] = .{
            key,
            kind = widget.kind(),
            is_seen = fact.is_seen(),
            layer = widget.layer,
            plane = fact.plane,
            bounds = widget.bounds,
        };
        if fact.is_seen() {
            audit.trace_file(traces, index, row);
        }
    }
};

/// Gives the seen trace at `index` its ordinal among the ones with its words, and files it in the tables of its frame.
const Audit.trace_file := fn(audit: *mut Audit, traces: Slice(*mut Trace), index: u64, row: u64) {
    let trace := &mut traces[index];
    let filed := convert.exact(u32, index + 1);
    let latest_slot := latest_slot_of(audit.trace_latest, traces, trace.key);
    let before := audit.trace_latest[latest_slot];
    if before != 0 {
        trace.ordinal = traces[u64.(before) - 1].ordinal + 1;
    }
    audit.trace_latest[latest_slot] = filed;
    let places := audit.places_of(row);
    places[place_slot_of(places, traces, trace.key, trace.ordinal)] = filed;
    if trace.kind != .label {
        return;
    }
    let labels := audit.labels_of(row);
    let label_slot := label_slot_of(labels, traces, trace.bounds);
    if labels[label_slot] == 0 {
        labels[label_slot] = filed;
    }
};

/// The tables of the ring's `row`.
const Audit.places_of := fn(audit: *mut Audit, row: u64) -> Slice(*mut u32) {
    return audit.trace_places[row * audit.trace_slots .. (row + 1) * audit.trace_slots];
};

const Audit.labels_of := fn(audit: *mut Audit, row: u64) -> Slice(*mut u32) {
    return audit.label_places[row * audit.trace_slots .. (row + 1) * audit.trace_slots];
};

/// Call it when something is pressed: what that changes does not blink.
pub const Audit.steady_clear := fn(audit: *mut Audit) {
    audit.trace_frames = 0;
};

/// `frame` counted from the oldest kept.
const Audit.traces_of := fn(audit: *Audit, frame: u64) -> Slice(*Trace) {
    let row := (audit.trace_first + frame) % STEADY_FRAMES;
    let start := row * audit.facts.count;
    return audit.traces[start .. start + audit.trace_counts[row]];
};

/// Compares the frames kept, of which the last has to be the one the audit still holds. Nothing is found under three,
/// since what blinks is there before and after.
@trace("ui.audit.steady_run")
pub const Audit.steady_run := fn(audit: *mut Audit) -> Slice(*Finding) {
    audit.findings = .{};
    if audit.trace_frames < 3 {
        return audit.findings.view();
    }
    let last := audit.trace_frames - 1;
    let latest := audit.traces_of(last);
    assert latest.count == audit.recorder.count;
    let first_row := audit.trace_first % STEADY_FRAMES;
    for index in 0 .. latest.count {
        let trace := &latest[index];
        if not trace.is_seen {
            continue;
        }
        // Rows with the same words are matched one to one, by the ordinal `steady_keep` counted.
        let .some(first) := trace_find(audit.places_of(first_row), audit.traces_of(0), trace.key, trace.ordinal) else {
            continue;
        };
        let had_place := first.layer == trace.layer and first.plane == trace.plane;
        for frame in 1 .. last {
            let row := (audit.trace_first + frame) % STEADY_FRAMES;
            let traces := audit.traces_of(frame);
            if let .some(there) := trace_find(audit.places_of(row), traces, trace.key, trace.ordinal) {
                if had_place and (there.layer != trace.layer or there.plane != trace.plane) {
                    audit.report(.{ fault = .reorder, widget = index, amount = convert.round_nearest(f32, frame) });
                    break;
                }
            } else if trace.kind != .label or not has_label_at(audit.labels_of(row), traces, trace.bounds) {
                audit.report(.{ fault = .blink, widget = index, amount = convert.round_nearest(f32, frame) });
                break;
            }
        }
    }
    return audit.findings.view();
};

/// The slot of the table `places` where the seen trace of these words and this ordinal stands, or the empty one where
/// it is to stand.
const place_slot_of := fn(places: Slice(*u32), traces: Slice(*Trace), key: u64, ordinal: u32) -> u64 {
    let mut slot := hash.of((key, ordinal)) % places.count;
    while places[slot] != 0 limit iterations places.count {
        let held := &traces[u64.(places[slot]) - 1];
        if held.key == key and held.ordinal == ordinal {
            break;
        }
        slot = (slot + 1) % places.count;
    }
    return slot;
};

/// The slot of the table `latest` of these words, or the empty one where they are to stand.
const latest_slot_of := fn(latest: Slice(*u32), traces: Slice(*Trace), key: u64) -> u64 {
    let mut slot := hash.of(key) % latest.count;
    while latest[slot] != 0 limit iterations latest.count {
        if traces[u64.(latest[slot]) - 1].key == key {
            break;
        }
        slot = (slot + 1) % latest.count;
    }
    return slot;
};

/// The slot of the table `labels` of the label with this corner and height, or the empty one where it is to stand.
const label_slot_of := fn(labels: Slice(*u32), traces: Slice(*Trace), bounds: Rect) -> u64 {
    // Adding 0 turns a negative zero into the zero it equals.
    let corner := (convert.bits(bounds.x + 0.0), convert.bits(bounds.y + 0.0), convert.bits(bounds.height + 0.0));
    let mut slot := hash.of(corner) % labels.count;
    while labels[slot] != 0 limit iterations labels.count {
        let held := &traces[u64.(labels[slot]) - 1].bounds;
        if held.x == bounds.x and held.y == bounds.y and held.height == bounds.height {
            break;
        }
        slot = (slot + 1) % labels.count;
    }
    return slot;
};

const trace_find := fn(places: Slice(*u32), traces: Slice(*Trace), key: u64, ordinal: u32) -> ?*Trace {
    let slot := place_slot_of(places, traces, key, ordinal);
    if places[slot] == 0 {
        return .none;
    }
    return .some(&traces[u64.(places[slot]) - 1]);
};

/// A label that counts changes its words, and its width with them, but not its corner or its line.
const has_label_at := fn(labels: Slice(*u32), traces: Slice(*Trace), bounds: Rect) -> b8 {
    return labels[label_slot_of(labels, traces, bounds)] != 0;
};

/// A finding in words: `overlap        button 'Save' at 8,16 80x16 over label 'Name' at 40,16 64x16, 40`. In
/// `context.temporary`, from a frame that is still kept.
pub const Audit.line := fn(audit: *Audit, finding: *Finding) -> String {
    let name := f"{finding.fault}";
    let fault := text.replace(context.temporary, name, "_", " ").or(name);
    let widget := widget_line(&audit.widgets()[finding.widget]);
    let over := if let .some(other) := finding.other { f" over {widget_line(&audit.widgets()[other])}" } else { "" };
    return f"{fault:<14} {widget}{over}, {math.round(finding.amount * 100.0) / 100.0}";
};

const widget_line := fn(widget: *present.WidgetDraw) -> String {
    let bounds := widget.bounds;
    let place := f"{pixels(bounds.x)},{pixels(bounds.y)} {pixels(bounds.width)}x{pixels(bounds.height)}";
    return f"{widget.kind()} '{widget.label}' at {place}";
};

const pixels := fn(value: f32) -> s32 {
    return convert.saturate(s32, value);
};
