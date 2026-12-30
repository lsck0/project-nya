//! What a window's presenter draws with: a style's fonts and pictures, and shapes and letters faded, mirrored and clipped
//! as the widget being drawn asks. `engine/ui/shapes` draws the widgets with it.
//!
//! ```nya
//! const draw := fn(painter: *mut shapes.Painter, widget: *present.WidgetDraw) {
//!     if not (widget.content is .button) {
//!         shapes.draw(painter, widget);
//!     } else if painter.widget_begin(widget) {
//!         let body := painter.body(widget.bounds);
//!         painter.line(widget.role, widget.label, body, .center, painter.look().style.accent);
//!         painter.widget_end(widget);
//!     }
//! };
//! ```
//!
//! A presenter of a program's own takes over one widget so and leaves the rest as they are. Between `widget_begin` and
//! `widget_end` every function here fades by the widget's opacity and reflects about its mirror, each exactly once, so a
//! caller gives places as the layout has them and colours as the style has them.
scope painter;

const arena := scope "std/arena";
const asset := scope "engine/asset";
const convert := scope "std/convert";
const gpu := scope "engine/gpu";
const hash := scope "std/hash";
const live := scope "std/live";
const log := scope "std/log";
const map := scope "std/map";
const math := scope "std/math";
const meta := scope "std/meta";
const present := scope "engine/ui/present";
const render2d := scope "engine/render2d";
const text := scope "std/text";
const ui := scope "engine/ui";
const window := scope "engine/window";
const .{ Color } := scope "std/color";
const .{ Rect } := scope "std/rect";

/// A picture whose path ends so is a vector, rasterised at the size it is drawn at.
const VECTOR_SUFFIX := ".svg";
/// The longest side a vector is rasterised at. Drawn larger it is stretched.
const VECTOR_SIDE_MAX: u32 = 4096;

/// How many widgets drawn short of whole a pass remembers. More are counted only.
pub const MISSES_MAX: u64 = 64;

const MISS_LABELS_BYTES: u64 = 1 << 16;

/// Fonts a style named in vain, each logged once.
const FONTS_MISSING_MAX: u64 = 16;

/// A label's outline is copies of it in a ring. Eight touch each other up to this many pixels; past it their diagonals
/// leave gaps, so there are sixteen.
const OUTLINE_FINE: f32 = 2.0;
const OUTLINE_COPIES: u64 = 8;
const OUTLINE_COPIES_WIDE: u64 = 16;

/// A click grows a widget this much further than focus does.
const BOUNCE: f32 = 1.5;

const ROLES: u64 = meta.values(ui.TextRole).count;

/// The faces and the spacing a person reads best, over whatever a style names.
pub const Reading := struct {
    face: ReadingFace = .style;
    /// Added after every letter, at scale 1.
    letter_spacing: f32 = 0.0;
};

pub const ReadingFace := enum u8 {
    /// The style's own.
    style;
    /// The bundled text face. Code keeps its monospace.
    plain;
    mono;
};

pub const Options := struct {
    reading: Reading = .{};
    memory: *mut arena.Arena = context.allocator;
};

/// How a widget came out. Everything but `drawn` is a widget that shows less than it should.
pub const Outcome := enum u8 {
    drawn;
    /// It lies outside its clip.
    clipped;
    /// Its opacity is 0.
    transparent;
    /// Neither the widget nor the style names a picture.
    picture_unnamed;
    /// Not there yet. A skin's flat shape stood in.
    picture_loading;
    /// Refused, and logged with the reason.
    picture_failed;
    font_loading;
    /// Too small for what it holds: a code whose modules would be thinner than a pixel, a chart without a plot.
    no_room;
    no_memory;
    /// The program runs without a GPU, which no picture is shown without.
    no_device;
};

/// A widget of the last pass that was drawn short of whole.
pub const Miss := struct {
    outcome: Outcome;
    kind: present.Kind;
    id: u64;
    label: String;
    bounds: Rect;
};

const NUMBER_WIDGETS: u64 = 0;
const NUMBER_MISSES: u64 = 1;
const NUMBER_PICTURES: u64 = 2;
const NUMBER_PICTURES_FAILED: u64 = 3;

const SURFACE: live.Kind = .{
    name = "ui shapes",
    numbers = .{ .{ name = "widgets" }, .{ name = "misses" }, .{ name = "pictures" }, .{ name = "pictures failed" } },
};

/// Counted for a pass, and zero after `reset`.
pub const Statistics := struct {
    widgets: u64 = 0;
    outcomes: u64[meta.values(Outcome).count] = .{};
};

pub const Statistics.count_of := fn(statistics: *Statistics, outcome: Outcome) -> u64 {
    return statistics.outcomes[meta.enum_value(outcome)];
};

/// Where the copies of a label that make its outline lie beside it, in whole pixels, as a style and a scale give them.
const Ring := struct {
    count: u64 = 0;
    offsets: f32x2[OUTLINE_COPIES_WIDE] = .{};
};

/// One depth of styles: what the layout reads, and the fonts only this file needs.
const Depth := struct {
    look: present.Look;
    fonts: render2d.Font[ROLES];
    /// A panel with a scale of its own lies over one at the window's.
    scale: f32;
    outline_ring: Ring;
};

const TextureReference := asset.Reference(asset.Texture);

const Picture := struct {
    shown: TextureReference;
    /// The same vector at a larger size, on its way. The smaller one is drawn until it is there.
    next: ?TextureReference = .none;
    /// The longest side it was asked for at.
    side: u32;
    is_failure_logged: b8 = false;
};

pub const Painter := struct {
    /// Where it draws. A program may point it at another window between two passes.
    view: *mut window.Window;
    assets: *mut asset.Assets;
    /// A settings screen writes it at any time, and the next pass reads it.
    reading: Reading;
    memory: *mut arena.Arena;
    depths: Slice(*mut Depth);
    depth: u64 = 0;
    pictures: map.Map(String, Picture);
    /// No memory was left for another one, so none is asked for again.
    is_picture_refused: b8 = false;
    fonts_missing: u64[FONTS_MISSING_MAX] = .{};
    fonts_missing_count: u64 = 0;
    statistics: Statistics = .{};
    missed: Slice(*mut Miss);
    missed_count: u64 = 0;
    miss_labels: arena.Arena;
    object: live.Object;

    // Of the widget being drawn.

    state: present.WidgetState = .{};
    opacity: f32 = 1.0;
    /// The width x is reflected about; 0 draws as laid out.
    mirror: f32 = 0.0;
    /// On the window, so already reflected. `.none` cuts nothing.
    clip: ?Rect = .none;
    outcome: Outcome = .drawn;
    /// What the program had set around the widget.
    layer_outside: s32 = 0;
    clip_outside: ?Rect = .none;
};

/// `assets` has to outlive it.
pub const Painter.create := fn(
    view: *mut window.Window,
    assets: *mut asset.Assets,
    options: Options = .{},
    site: meta.Location = meta.caller(),
) -> Result(Painter, arena.OutOfMemory) {
    let memory := options.memory;
    let depths := memory.push_uninitialized(Depth, present.LOOKS_MAX, site)!;
    let missed := memory.push_uninitialized(Miss, MISSES_MAX, site)!;
    let labels: arena.Options = .{ name = "ui shapes misses", capacity_bytes = MISS_LABELS_BYTES };
    let miss_labels := arena.Arena.create(labels, site)!;
    let object := context.live.open(&SURFACE, "window interface", site);
    return .{
        view,
        assets,
        reading = options.reading,
        memory,
        depths,
        pictures = map.Map(String, Picture).create(memory, site),
        missed,
        miss_labels,
        object,
    };
};

#resource.Release
pub const Painter.destroy := fn(painter: *mut Painter) {
    for (_, picture) in painter.pictures {
        painter.assets.close(picture.shown);
        if let .some(next) := picture.next {
            painter.assets.close(next);
        }
    }
    painter.miss_labels.destroy();
    context.live.close(painter.object);
};

/// Forgets the last pass, whose numbers stand in `context.live` from here on. Call it before each one.
pub const Painter.reset := fn(painter: *mut Painter) {
    let widgets := painter.statistics.widgets;
    context.live.set(painter.object, NUMBER_WIDGETS, widgets);
    context.live.set(painter.object, NUMBER_MISSES, widgets - painter.statistics.count_of(.drawn));
    context.live.set(painter.object, NUMBER_PICTURES, painter.pictures.count);
    painter.statistics = .{};
    painter.missed_count = 0;
    painter.miss_labels.reset();
};

/// The first `MISSES_MAX` widgets of the pass that came out short of whole, in the order they were drawn.
pub const Painter.misses := fn(painter: *Painter) -> Slice(*Miss) {
    return painter.missed[..painter.missed_count];
};

/// A picture of the program, which styles and icons name by its path. It comes from wherever the program's assets do, so
/// an embedded one needs no file. A vector stays at the size the asset's options give it.
pub const Painter.picture_open := fn(
    painter: *mut Painter,
    $picture: asset.Asset(asset.Texture),
    site: meta.Location = meta.caller(),
) -> Result(void, arena.OutOfMemory) {
    if painter.pictures.contains(picture.source.path) {
        return;
    }
    let shown := painter.assets.open(picture, site)!;
    if painter.pictures.put(picture.source.path, .{ shown, side = u32.maximum }, site) is .error(_) {
        painter.assets.close(shown);
        return .error(.out_of_memory);
    }
};

// Looks and fonts.

@trace("ui.shapes.look")
pub const look_build := fn(painter: *mut Painter, depth: u64, style: *ui.Style, scale: f32) -> present.Look {
    let mut look := present.look_scale(style, scale);

    let mut body := if style.font.count > 0 { painter.face_named(style.font) } else { render2d.face_default() };
    if style.font.count == 0 and body == render2d.FACE_TEXT {
        // The built-in look is a status panel's, which reads in the monospace.
        body = render2d.FACE_MONO;
    }
    let mut title := if style.title_font.count > 0 {
        painter.face_named(style.title_font)
    } else if body == render2d.FACE_TEXT {
        // A title is the heavier cut of the same face rather than a larger size of it.
        render2d.FACE_STRONG
    } else {
        body
    };
    let mono := if style.mono_font.count > 0 { painter.face_named(style.mono_font) } else { render2d.FACE_MONO };
    switch painter.reading.face {
        case .style: {
        };
        case .plain: {
            body = render2d.FACE_TEXT;
            title = render2d.FACE_STRONG;
        };
        case .mono: {
            body = render2d.FACE_MONO;
            title = render2d.FACE_MONO;
        };
    }

    // Whole pixels, since the letters are placed on them.
    let spacing := math.round((style.letter_spacing + painter.reading.letter_spacing) * scale);
    let mut fonts: render2d.Font[ROLES] = .{};
    for role in meta.values(ui.TextRole) {
        let (face, size) := switch role {
            case .inherit, .body: { (body, style.body_size) };
            case .small: { (body, style.small_size) };
            case .title: { (title, style.title_size) };
            case .mono: { (mono, style.body_size) };
        };
        // At the scaled size, so text is as sharp at 4K as at 720p, and in whole points, which are few atlases.
        let font: render2d.Font = .{ face, size = math.max(math.round(size * scale), 1.0), letter_spacing = spacing };
        fonts[meta.enum_value(role)] = font;
        look.line_heights[meta.enum_value(role)] = math.ceil(font.line_height());
    }

    // The bar is chrome and no row, so it has half a padding around its text, a quarter above it and a whole one below,
    // in which the hairline lies.
    let line := look.line_height(.title);
    look.title_bar = if line > 0.0 { math.round(line + look.padding * 0.5) } else { 0.0 };
    look.title_inset = math.round(look.padding * 0.25);
    look.title_gap = look.padding;

    painter.depths[depth] = .{ look, fonts, scale, outline_ring = ring_of(style, scale) };
    return look;
};

/// The outline of a label is copies of it in a ring, which a look keeps so that no label works out the angles again.
const ring_of := fn(style: *ui.Style, scale: f32) -> Ring {
    let mut ring: Ring = .{};
    let width := math.round(style.text_outline * scale);
    if not (style.text_outline_color.alpha > 0.0 and width > 0.0) {
        return ring;
    }
    ring.count = if width > OUTLINE_FINE { OUTLINE_COPIES_WIDE } else { OUTLINE_COPIES };
    for index in 0 .. ring.count {
        let turn := convert.round_nearest(f32, index) * math.tau / convert.round_nearest(f32, ring.count);
        ring.offsets[index] = .{ math.round(math.cos(turn) * width), math.round(math.sin(turn) * width) };
    }
    return ring;
};

pub const look_use := fn(painter: *mut Painter, depth: u64) {
    assert depth < painter.depths.count;
    painter.depth = depth;
};

/// A name nobody registered draws in the default face, as no name does.
const Painter.face_named := fn(painter: *mut Painter, name: String) -> render2d.Face {
    if let .some(face) := render2d.face(name) {
        return face;
    }
    let key := hash.of(name);
    for missing in painter.fonts_missing[..painter.fonts_missing_count] {
        if *missing == key {
            return render2d.face_default();
        }
    }
    if painter.fonts_missing_count < FONTS_MISSING_MAX {
        painter.fonts_missing[painter.fonts_missing_count] = key;
        painter.fonts_missing_count += 1;
        log.warn("a ui style names a font nobody registered", .{ font = name });
    }
    return render2d.face_default();
};

pub const Painter.look := fn(painter: *Painter) -> *present.Look {
    return &painter.depths[painter.depth].look;
};

pub const Painter.font := fn(painter: *Painter, role: ui.TextRole) -> render2d.Font {
    return painter.depths[painter.depth].fonts[meta.enum_value(role)];
};

/// `value` at scale 1 as whole pixels.
pub const Painter.pixels := fn(painter: *Painter, value: f32) -> f32 {
    return math.round(value * painter.depths[painter.depth].scale);
};

/// `pixels`, and at least one of them, so a line stays there at any scale.
pub const Painter.stroke := fn(painter: *Painter, value: f32) -> f32 {
    return math.max(painter.pixels(value), 1.0);
};

/// The height of one row. Marks inside a widget are sized by it and not by the widget, so a row its container stretched
/// keeps the marks of its neighbours.
pub const Painter.row_height := fn(painter: *Painter, role: ui.TextRole) -> f32 {
    let look := painter.look();
    return if look.item_height > 0.0 {
        look.item_height
    } else {
        look.line_height(role) + math.round(look.padding * 1.5)
    };
};

// Measuring. The shaped lines are kept by `render2d`, so measuring one again, cutting it and drawing it shape it once.

/// A font and how wide a text is in it.
pub const Fitting := struct {
    font: render2d.Font;
    width: f32;
};

pub const Painter.fitting := fn(
    painter: *Painter,
    role: ui.TextRole,
    content: String,
    room: f32,
    overflow: ui.Overflow,
) -> Fitting {
    let mut font := painter.font(role);
    let mut width := font.width(content);
    if overflow != .shrink or room <= 0.0 or width <= room {
        return .{ font, width };
    }
    // Whole points, or a line whose digits change every frame would ask for an atlas every frame.
    font.size = math.max(math.floor(font.size * (room / width)), 1.0);
    width = font.width(content);
    if width > room and font.size > 1.0 {
        font.size -= 1.0;
        width = font.width(content);
    }
    // A size that is not loaded yet is 0 wide. Holding the room keeps the panel from collapsing for that frame.
    return .{ font, width = if width > 0.0 { width } else { room } };
};

/// A shrunk line keeps the height of its role, so a row of labels stays a row.
pub const measure := fn(
    painter: *mut Painter,
    role: ui.TextRole,
    content: String,
    room: f32,
    overflow: ui.Overflow,
) -> f32x2 {
    let fitting := painter.fitting(role, content, room, overflow);
    if overflow == .wrap and room > 0.0 and fitting.width > room {
        return fitting.font.measure(content, room);
    }
    return .{ fitting.width, painter.look().line_height(role) };
};

pub const advance := fn(painter: *mut Painter, role: ui.TextRole, content: String, bytes: u64) -> f32 {
    return if bytes == 0 { 0.0 } else { painter.font(role).advance(content, bytes) };
};

pub const fit := fn(painter: *mut Painter, role: ui.TextRole, content: String, room: f32) -> u64 {
    let font := painter.font(role);
    if let .some(bytes) := font.fit(content, room) {
        return bytes;
    }
    // A line that runs from the right has no beginning at its left end, so the longest beginning that is narrow enough
    // alone is found by halving.
    let mut low: u64 = 0;
    let mut high := content.count;
    while low < high limit iterations 64 {
        let middle := low + (high - low + 1) / 2;
        if font.width(text.truncate(content, middle)) <= room {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    return text.truncate(content, low).count;
};

// Pictures.

/// A picture as it is drawn, its size in its own pixels.
pub const PictureShown := struct {
    texture: gpu.Texture;
    size: f32x2;
};

/// The picture at `path`, or `.none` until it is there. `side` is how long its longer side is drawn, for a vector, and 0
/// where any size will do.
pub const Painter.picture := fn(painter: *mut Painter, path: String, side: u32) -> ?PictureShown {
    let .some(picture) := painter.picture_held(path, side) else {
        return .none;
    };

    // Never smaller again, or one icon drawn at two sizes would load itself in turns.
    // Larger in steps, so a window that is drawn wider does not rasterise it in every frame.
    let is_outgrown := picture.side < VECTOR_SIDE_MAX and side > picture.side and text.ends_with(path, VECTOR_SUFFIX);
    if picture.next is .none and is_outgrown and painter.assets.state(picture.shown) != .failed {
        // Noted also where it is refused, which asking again would not change.
        picture.side = math.min(math.max(side, picture.side + picture.side / 2), VECTOR_SIDE_MAX);
        if let .value(next) := painter.texture_open(path, picture.side) {
            picture.next = .some(next);
        }
    }
    if let .some(next) := picture.next {
        if painter.assets.get(next) is .some(_) {
            painter.assets.close(picture.shown);
            picture.shown = next;
            picture.next = .none;
        } else if painter.assets.state(next) == .failed {
            painter.picture_failure_log(path, next);
            painter.assets.close(next);
            picture.next = .none;
        }
    }

    let found := painter.assets.get(picture.shown);
    if found is .none {
        let has_failed := painter.assets.state(picture.shown) == .failed;
        painter.miss(if has_failed { .picture_failed } else { .picture_loading });
        if has_failed and not picture.is_failure_logged {
            painter.picture_failure_log(path, picture.shown);
            picture.is_failure_logged = true;
        }
    }
    let image := found?;
    let .some(texture) := image.texture else {
        painter.miss(.no_device);
        return .none;
    };
    let size: f32x2 = .{ convert.round_nearest(f32, image.size.x), convert.round_nearest(f32, image.size.y) };
    return .some(.{ texture, size });
};

/// What is known of the picture at `path`, which `picture` changes where it stands. It is loaded at its first ask, and
/// `.none`, with the reason noted, where there is no memory to load it. The one lookup of the path is this one.
const Painter.picture_held := fn(painter: *mut Painter, path: String, side: u32) -> ?*mut Picture {
    if let .some(held) := painter.pictures.get_pointer(path) {
        return .some(held);
    }
    if painter.is_picture_refused {
        painter.miss(.no_memory);
        return .none;
    }
    if painter.picture_load(path, side) is .error(_) {
        painter.is_picture_refused = true;
        log.warn("no memory for another ui picture", .{ path });
        painter.miss(.no_memory);
        return .none;
    }
    return painter.pictures.get_pointer(path);
};

@trace("ui.shapes.picture")
const Painter.picture_load := fn(painter: *mut Painter, path: String, side: u32) -> Result(void, arena.OutOfMemory) {
    // The style that names it may be gone before the picture is.
    let key := arena.print(painter.memory, path)!;
    let first := math.min(side, VECTOR_SIDE_MAX);
    let picture: Picture = .{ shown = painter.texture_open(key, first)!, side = first };
    if painter.pictures.put(key, picture) is .error(_) {
        painter.assets.close(picture.shown);
        return .error(.out_of_memory);
    }
};

const Painter.texture_open := fn(
    painter: *mut Painter,
    path: String,
    side: u32,
) -> Result(TextureReference, arena.OutOfMemory) {
    let size: ?u32x2 = if side > 0 and text.ends_with(path, VECTOR_SUFFIX) { .some(.{ side, side }) } else { .none };
    return painter.assets.open_file(asset.Texture, path, .{ size });
};

const Painter.picture_failure_log := fn(painter: *mut Painter, path: String, picture: TextureReference) {
    context.live.add(painter.object, NUMBER_PICTURES_FAILED, 1);
    log.warn("a ui picture did not load", .{ path, failure = painter.assets.failure(picture) });
};

/// The picture `skin` is cut from, empty for a flat one. A region alone is cut from the panel's sheet, so one picture
/// skins everything.
pub const skin_path := fn(style: *ui.Style, skin: *ui.Skin) -> String {
    let has_region := region_of(skin.source) is .some;
    return if skin.texture.count == 0 and has_region { style.panel_skin.texture } else { skin.texture };
};

/// The skin of the widget's state. A state without one takes the normal one, in the state's own tint.
pub const Painter.state_skin := fn(painter: *Painter, skins: *ui.StateSkins) -> ui.Skin {
    let state := &painter.state;
    let skin := if state.is_disabled {
        &skins.disabled
    } else if state.is_held {
        &skins.pressed
    } else if state.is_focused {
        &skins.focused
    } else {
        &skins.normal
    };
    if skin.texture.count > 0 or region_of(skin.source) is .some {
        return *skin;
    }
    let mut normal := skins.normal;
    if skin.tint is .some(_) {
        normal.tint = skin.tint;
    }
    return normal;
};

/// Whether `skin` was drawn over `bounds`, in `tint` where it has none of its own. A flat or a missing one is not.
pub const Painter.skin_draw := fn(painter: *mut Painter, skin: *ui.Skin, bounds: Rect, tint: Color) -> b8 {
    let path := skin_path(&painter.look().style, skin);
    if path.count == 0 {
        return false;
    }
    let .some(picture) := painter.picture(path, 0) else {
        return false;
    };
    let density := if skin.density > 0.0 { skin.density } else { 1.0 };
    render2d.nine_slice(
        painter.view,
        picture.texture,
        painter.place(bounds),
        .{
            source = region_of(skin.source),
            left = skin.left,
            right = skin.right,
            top = skin.top,
            bottom = skin.bottom,
            scale = painter.depths[painter.depth].scale / density,
            is_tiled = skin.is_tiled,
            is_hollow = skin.is_hollow,
            tint = painter.faded(skin.tint.or(tint)),
        },
    );
    return true;
};

/// Draws the picture at `path`, or the part of it `source` names, over `bounds`: nothing until it is loaded. Mirrored it
/// stands elsewhere, and is not itself reversed.
pub const Painter.picture_draw := fn(painter: *mut Painter, path: String, source: Rect, bounds: Rect, tint: Color) {
    let side := convert.saturate(u32, math.ceil(math.max(bounds.width, bounds.height)));
    let .some(picture) := painter.picture(path, side) else {
        return;
    };
    render2d.picture(
        painter.view,
        picture.texture,
        painter.place(bounds),
        .{ source = region_of(source), tint = painter.faded(tint) },
    );
};

/// The picture shown over `bounds` as `repeats` tiles across and down, each the picture whole, in one quad whose sampler
/// wraps: where the edge of a tile ends, the next begins. The tiles are as large as `bounds` divided by `repeats`.
pub const Painter.picture_repeat := fn(
    painter: *mut Painter,
    picture: PictureShown,
    bounds: Rect,
    repeats: f32x2,
    tint: Color,
) {
    let mut sampler: gpu.SamplerOptions = .{};
    if let .some(device) := context.gpu.device {
        sampler = device.texture(picture.texture).sampler;
    }
    sampler.address = .repeat;
    let source: Rect = .{ width = picture.size.x * repeats.x, height = picture.size.y * repeats.y };
    render2d.picture(
        painter.view,
        picture.texture,
        painter.place(bounds),
        .{ source = .some(source), tint = painter.faded(tint), sampler = .some(sampler) },
    );
};

// One widget.

/// Takes on the widget's state, layer and clip. False, with the reason noted and nothing to draw or end, for a widget
/// nobody could see.
pub const Painter.widget_begin := fn(painter: *mut Painter, widget: *present.WidgetDraw) -> b8 {
    painter.state = widget.state;
    painter.opacity = math.clamp(widget.opacity, 0.0 ..= 1.0);
    painter.mirror = widget.mirror;
    painter.clip = if widget.is_unclipped { .none } else { .some(painter.mirrored(widget.clip)) };
    painter.outcome = .drawn;
    painter.statistics.widgets += 1;

    let is_cut_away := not widget.is_unclipped and (widget.clip.width <= 0.0 or widget.clip.height <= 0.0);
    if painter.opacity <= 0.0 or is_cut_away {
        painter.miss(if is_cut_away { .clipped } else { .transparent });
        painter.outcome_note(widget);
        return false;
    }
    painter.layer_outside = render2d.layer(painter.view);
    painter.clip_outside = render2d.clip(painter.view);
    render2d.layer_set(painter.view, painter.layer_outside + widget.layer);
    painter.clip_to(.none);
    return true;
};

/// Puts the program's own layer and clip back, and notes how the widget came out.
pub const Painter.widget_end := fn(painter: *mut Painter, widget: *present.WidgetDraw) {
    render2d.clip_set(painter.view, painter.clip_outside);
    render2d.layer_set(painter.view, painter.layer_outside);
    // It was drawn all the same, since its shadow may reach into the clip.
    let visible := widget.bounds.intersection(widget.clip);
    if not widget.is_unclipped and (visible.width <= 0.0 or visible.height <= 0.0) {
        painter.miss(.clipped);
    }
    painter.outcome_note(widget);
};

const Painter.outcome_note := fn(painter: *mut Painter, widget: *present.WidgetDraw) {
    painter.statistics.outcomes[meta.enum_value(painter.outcome)] += 1;
    if painter.outcome == .drawn or painter.missed_count == painter.missed.count {
        return;
    }
    // A copy, since the label may stand on the stack of who drew it.
    let label := if let .value(kept) := arena.print(&mut painter.miss_labels, widget.label) { kept } else { "" };
    painter.missed[painter.missed_count] = .{
        outcome = painter.outcome,
        kind = widget.kind(),
        id = widget.state.id,
        label,
        bounds = widget.bounds,
    };
    painter.missed_count += 1;
};

// Drawing. Everything goes through these: each reflects where a thing stands and fades its colour, once.

/// Remembers why the widget comes out short of whole. The first reason stays.
pub const Painter.miss := fn(painter: *mut Painter, outcome: Outcome) {
    if painter.outcome == .drawn {
        painter.outcome = outcome;
    }
};

/// The colour as the widget being drawn shows it.
pub const Painter.faded := fn(painter: *Painter, color: Color) -> Color {
    return color.faded(painter.opacity);
};

pub const Painter.state_color := fn(painter: *Painter, colors: *ui.StateColors) -> Color {
    return present.state_color(colors, &painter.state);
};

pub const Painter.mirrored := fn(painter: *Painter, bounds: Rect) -> Rect {
    let mut turned := bounds;
    if painter.mirror > 0.0 {
        turned.x = painter.mirror - bounds.far().x;
    }
    return turned;
};

pub const Painter.place := fn(painter: *Painter, bounds: Rect) -> Rect {
    return painter.mirrored(bounds);
};

/// The part of a picture `source` names, `.none` at no size for the whole of it.
const region_of := fn(source: Rect) -> ?Rect {
    return if source.width > 0.0 and source.height > 0.0 { .some(source) } else { .none };
};

pub const Painter.point := fn(painter: *Painter, point: f32x2) -> f32x2 {
    return if painter.mirror > 0.0 { .{ painter.mirror - point.x, point.y } } else { point };
};

/// Cuts what follows to `bounds` inside the widget's clip. `.none` goes back to that clip alone.
pub const Painter.clip_to := fn(painter: *mut Painter, bounds: ?Rect) {
    let mut cut := painter.clip;
    if let .some(inner) := bounds {
        cut = .some(if let .some(outer) := painter.clip { outer.intersection(inner) } else { inner });
    }
    render2d.clip_set(painter.view, cut);
};

pub const Painter.fill := fn(painter: *mut Painter, bounds: Rect, color: Color, radius: f32 = 0.0) {
    render2d.rectangle(painter.view, painter.place(bounds), .{ color = painter.faded(color), radius });
};

/// A line `thickness` wide along the inside of `bounds`.
pub const Painter.outline := fn(painter: *mut Painter, bounds: Rect, color: Color, radius: f32, thickness: f32) {
    let place := painter.place(bounds);
    render2d.rectangle(painter.view, place, .{ color = painter.faded(color), radius, outline = thickness });
};

/// One colour a corner, from the top left on clockwise.
pub const Painter.gradient := fn(painter: *mut Painter, bounds: Rect, corners: Color[4]) {
    let mut colors: Color[4] = .{};
    for index in 0 .. corners.count {
        colors[index] = painter.faded(corners[index]);
    }
    if painter.mirror > 0.0 {
        colors = .{ colors[1], colors[0], colors[3], colors[2] };
    }
    render2d.gradient(painter.view, painter.place(bounds), colors);
};

pub const Painter.circle := fn(painter: *mut Painter, center: f32x2, radius: f32, color: Color) {
    render2d.circle(painter.view, painter.point(center), radius, painter.faded(color));
};

pub const Painter.triangle := fn(painter: *mut Painter, corners: f32x2[3], color: Color) {
    let turned: f32x2[3] = .{ painter.point(corners[0]), painter.point(corners[1]), painter.point(corners[2]) };
    render2d.triangle(painter.view, turned, painter.faded(color));
};

/// A straight stroke from each point to the next.
pub const Painter.strokes := fn(painter: *mut Painter, points: f32x2[$count], thickness: f32, color: Color) {
    for index in 1 .. count {
        let from := painter.point(points[index - 1]);
        render2d.line(painter.view, from, painter.point(points[index]), thickness, painter.faded(color));
    }
};

/// One line with its corners joined. The points are turned round where they lie.
pub const Painter.polyline := fn(painter: *mut Painter, points: Slice(*mut f32x2), thickness: f32, color: Color) {
    for point in points {
        *point = painter.point(*point);
    }
    render2d.polyline(painter.view, points, thickness, painter.faded(color));
};

/// A line of text from its top left corner. Mirrored, its box is turned round and the letters in it are not.
pub const Painter.letters := fn(painter: *mut Painter, font: render2d.Font, content: String, at: f32x2, color: Color) {
    if content.count == 0 {
        return;
    }
    if font.line_height() <= 0.0 {
        painter.miss(.font_loading);
        return;
    }
    let x := if painter.mirror > 0.0 { math.round(painter.mirror - at.x - font.width(content)) } else { at.x };
    render2d.text(painter.view, font, content, .{ x, at.y }, .{ color = painter.faded(color) });
};

/// Text broken into lines of `room`. Mirrored, lines that began at its left end at its right.
pub const Painter.paragraph := fn(
    painter: *mut Painter,
    font: render2d.Font,
    content: String,
    at: f32x2,
    room: f32,
    align: ui.Align,
    color: Color,
) {
    if font.line_height() <= 0.0 {
        painter.miss(.font_loading);
        return;
    }
    let is_mirrored := painter.mirror > 0.0;
    let x := if is_mirrored { painter.mirror - at.x - room } else { at.x };
    let shown: render2d.Align = switch align {
        case .start: { if is_mirrored { .end } else { .start } };
        case .center: { .center };
        case .end: { if is_mirrored { .start } else { .end } };
    };
    render2d.text(painter.view, font, content, .{ x, at.y }, .{ color = painter.faded(color), room, align = shown });
};

/// The part of the free space that lies before the text.
pub const align_share := fn(align: ui.Align) -> f32 {
    return switch align {
        case .start: { 0.0 };
        case .center: { 0.5 };
        case .end: { 1.0 };
    };
};

/// A line of text in the middle of `bounds`' height, placed across it by `align`.
pub const Painter.line := fn(
    painter: *mut Painter,
    role: ui.TextRole,
    content: String,
    bounds: Rect,
    align: ui.Align,
    color: Color,
) {
    if content.count == 0 {
        return;
    }
    let font := painter.font(role);
    let x := math.round(bounds.x + (bounds.width - font.width(content)) * align_share(align));
    let y := math.round(bounds.y + (bounds.height - painter.look().line_height(role)) * 0.5);
    painter.letters(font, content, .{ x, y }, color);
};

/// `line` from `left` to the right end of `body`.
pub const Painter.label_line := fn(
    painter: *mut Painter,
    widget: *present.WidgetDraw,
    body: Rect,
    left: f32,
    color: Color,
) {
    let mut bounds := body;
    bounds.x = left;
    bounds.width = math.max(body.far().x - left, 0.0);
    painter.line(widget.role, widget.label, bounds, .start, color);
};

/// The width `Painter.tracked` takes for a caption.
pub const tracked_width := fn(font: render2d.Font, content: String, tracking: f32) -> f32 {
    if tracking <= 0.0 or not present.can_spread(content) {
        return font.width(content);
    }
    let mut width: f32 = 0.0;
    let mut start: u64 = 0;
    for character in content {
        let end := start + text.encode(character).count;
        width += font.width(content[start .. end]) + tracking;
        start = end;
    }
    return width;
};

/// A caption whose letters stand apart, where its writing allows that. It is mirrored as one run, so its letters keep
/// their order. Returns its width.
pub const Painter.tracked := fn(
    painter: *mut Painter,
    role: ui.TextRole,
    content: String,
    at: f32x2,
    color: Color,
) -> f32 {
    let font := painter.font(role);
    let tracking := painter.look().tracking;
    if font.line_height() <= 0.0 {
        painter.miss(.font_loading);
        return 0.0;
    }
    if tracking <= 0.0 or not present.can_spread(content) {
        painter.letters(font, content, .{ math.round(at.x), math.round(at.y) }, color);
        return font.width(content);
    }
    // A mirrored caption starts at its far end, so it has to be measured before its first letter is placed. Otherwise
    // each letter is measured once, as it is drawn, and the sum is the width.
    let mut x := math.round(at.x);
    if painter.mirror > 0.0 {
        x = math.round(painter.mirror - at.x - tracked_width(font, content, tracking));
    }
    let mut width: f32 = 0.0;
    let mut start: u64 = 0;
    for character in content {
        let end := start + text.encode(character).count;
        let letter := content[start .. end];
        render2d.text(painter.view, font, letter, .{ x, math.round(at.y) }, .{ color = painter.faded(color) });
        let step := font.width(letter) + tracking;
        x += step;
        width += step;
        start = end;
    }
    return width;
};

// The parts widgets share.

pub const Painter.shadow := fn(painter: *mut Painter, bounds: Rect) {
    let look := painter.look();
    if look.shadow_blur <= 0.0 {
        return;
    }
    let mut fallen := bounds;
    fallen.y += look.shadow_drop;
    render2d.rectangle(
        painter.view,
        painter.place(fallen),
        .{ color = painter.faded(look.style.shadow), radius = look.radius, blur = look.shadow_blur },
    );
};

/// The paper of a panel or a widget, lit from above where the style has a sheen.
pub const Painter.surface := fn(painter: *mut Painter, bounds: Rect, color: Color) {
    let look := painter.look();
    let sheen := look.style.sheen;
    if sheen.alpha <= 0.0 {
        painter.fill(bounds, color, look.radius);
        return;
    }
    // The paper's own alpha at both ends, so a translucent panel stays as translucent as its style made it.
    let top := color.mixed(present.color_with_alpha(sheen, color.alpha), sheen.alpha);
    render2d.rectangle(
        painter.view,
        painter.place(bounds),
        .{ color = painter.faded(top), color_bottom = .some(painter.faded(color)), radius = look.radius },
    );
};

/// The ledge under a panel or a widget, which a press sinks it onto.
pub const Painter.ledge := fn(painter: *mut Painter, bounds: Rect) {
    let look := painter.look();
    if look.depth > 0.0 {
        let mut lower := bounds;
        lower.y += look.depth;
        painter.fill(lower, look.style.ink, look.radius);
    }
};

/// Shadow, ledge, paper, outline and focus mark of a widget. Returns where the paper came to lie, which is where the rest
/// of the widget goes: grown while focus is new, lifted by focus and sunk by a press.
pub const Painter.body := fn(painter: *mut Painter, bounds: Rect) -> Rect {
    let look := painter.look();
    let style := &look.style;
    let state := painter.state;
    let mut body := bounds;

    if look.pop > 0.0 {
        // At once and then settling, and harder on the click itself, out and back, so a press reads as landing.
        let rest := 1.0 - state.pop;
        let bounce := look.pop * BOUNCE * math.sin(state.bounce * math.pi);
        let growth := math.round(math.max(look.pop * rest * rest, bounce));
        if growth > 0.0 {
            body = bounds.expanded(growth);
        }
    }

    painter.shadow(body);
    // The ledge stays where it is.
    painter.ledge(body);
    body.y += math.round(look.depth * state.press - look.lift * state.focus * (1.0 - state.press));

    let color := painter.state_color(&style.button);
    let skin := painter.state_skin(&style.button_skin);
    if not painter.skin_draw(&skin, body, color) {
        painter.surface(body, color);
    }
    if look.outline > 0.0 {
        painter.outline(body, style.ink, look.radius, look.outline);
    }
    if state.focus > 0.0 {
        // Clear of the rounded corners.
        let bar: Rect = .{
            x = body.x + look.outline,
            y = body.y + look.radius,
            width = look.focus_bar,
            height = math.max(body.height - look.radius * 2.0, 0.0),
        };
        painter.fill(bar, present.color_with_alpha(style.accent, style.accent.alpha * state.focus));
    }
    return body;
};

/// A slider's or a toggle's track, the filled part of one, or a field's box.
pub const Painter.track := fn(painter: *mut Painter, bounds: Rect, radius: f32, color: Color) {
    if bounds.width <= 0.0 {
        return;
    }
    let look := painter.look();
    if not painter.skin_draw(&look.style.track_skin, bounds, color) {
        painter.fill(bounds, color, radius);
    }
    if look.outline > 0.0 {
        painter.outline(bounds, look.style.ink, radius, look.outline);
    }
};

pub const Painter.knob := fn(painter: *mut Painter, center: f32x2, radius: f32, ring: f32, color: Color) {
    let bounds: Rect = .{ x = center.x - radius, y = center.y - radius, width = radius * 2.0, height = radius * 2.0 };
    let style := &painter.look().style;
    if painter.skin_draw(&style.knob_skin, bounds, color) {
        return;
    }
    if ring > 0.0 {
        painter.circle(center, radius + ring, style.ink);
    }
    painter.circle(center, radius, color);
};

/// A label's text over its shadow and its outline, in lines of `room` where that is not 0.
pub const Painter.words := fn(
    painter: *mut Painter,
    font: render2d.Font,
    content: String,
    at: f32x2,
    room: f32,
    align: ui.Align,
    color: Color,
) {
    let style := &painter.look().style;
    if style.text_shadow.alpha > 0.0 {
        let fall: f32x2 = .{ painter.pixels(style.text_shadow_offset.x), painter.pixels(style.text_shadow_offset.y) };
        painter.words_copy(font, content, at, fall, room, align, style.text_shadow);
    }
    let ring := &painter.depths[painter.depth].outline_ring;
    for index in 0 .. ring.count {
        painter.words_copy(font, content, at, ring.offsets[index], room, align, style.text_outline_color);
    }
    painter.words_copy(font, content, at, .{ 0.0, 0.0 }, room, align, color);
};

const Painter.words_copy := fn(
    painter: *mut Painter,
    font: render2d.Font,
    content: String,
    at: f32x2,
    beside: f32x2,
    room: f32,
    align: ui.Align,
    color: Color,
) {
    // The light falls the same way on a mirrored page.
    let across := if painter.mirror > 0.0 { -beside.x } else { beside.x };
    let place: f32x2 = .{ at.x + across, at.y + beside.y };
    if room > 0.0 {
        painter.paragraph(font, content, place, room, align, color);
    } else {
        painter.letters(font, content, place, color);
    }
};

// Marks are strokes and triangles, since chrome cannot rely on the font having them.

pub const Painter.mark := fn(painter: *mut Painter, mark: ui.Mark, bounds: Rect, color: Color) {
    if bounds.width <= 0.0 or bounds.height <= 0.0 {
        return;
    }
    let thickness := painter.stroke(1.5);
    let hairline := painter.stroke(1.0);
    let x := bounds.x;
    let y := bounds.y;
    let width := bounds.width;
    let height := bounds.height;
    let right := bounds.far().x;
    let bottom := bounds.far().y;
    let center := bounds.center();

    switch mark {
        case .close: {
            painter.strokes(.{ .{ x, y }, .{ right, bottom } }, thickness, color);
            painter.strokes(.{ .{ right, y }, .{ x, bottom } }, thickness, color);
        };
        case .expanded: {
            painter.triangle(.{ .{ x, y }, .{ right, y }, .{ center.x, bottom } }, color);
        };
        case .collapsed, .play: {
            painter.triangle(.{ .{ x, y }, .{ right, center.y }, .{ x, bottom } }, color);
        };
        case .menu: {
            // Whole pixels throughout, so that both gaps are the same.
            let step := math.max(math.floor((height - thickness) * 0.5), thickness * 2.0);
            let top := math.round(y + (height - (step * 2.0 + thickness)) * 0.5);
            let left := math.round(x);
            for index in 0 .. 3 {
                let down := top + step * convert.round_nearest(f32, index);
                painter.fill(.{ x = left, y = down, width = math.round(right) - left, height = thickness }, color);
            }
        };
        case .grip: {
            for index in 1 .. 3 {
                let inset := width * convert.round_nearest(f32, index) / 3.0;
                painter.strokes(.{ .{ x + inset, bottom }, .{ right, y + inset } }, thickness, color);
            }
        };
        case .add: {
            painter.cross(bounds, thickness, color);
        };
        case .split_row: {
            // What the pane will look like after.
            painter.outline(bounds, color, hairline, hairline);
            painter.fill(.{ x = math.round(center.x - hairline * 0.5), y, width = hairline, height }, color);
        };
        case .split_column: {
            painter.outline(bounds, color, hairline, hairline);
            painter.fill(.{ x, y = math.round(center.y - hairline * 0.5), width, height = hairline }, color);
        };
        case .maximize: {
            painter.outline(bounds, color, hairline, hairline);
            painter.fill(.{ x, y, width, height = math.max(math.round(height * 0.2), hairline) }, color);
        };
        case .restore: {
            let side := math.round(width * 0.72);
            painter.outline(.{ x = right - side, y, width = side, height = side }, color, hairline, hairline);
            painter.outline(.{ x, y = bottom - side, width = side, height = side }, color, hairline, hairline);
        };
        case .pause: {
            let bar := math.round(width * 0.3);
            let inset := math.round(width * 0.1);
            painter.fill(.{ x = x + inset, y, width = bar, height }, color);
            painter.fill(.{ x = right - inset - bar, y, width = bar, height }, color);
        };
        case .step_back: {
            let bar := math.max(math.round(width * 0.18), thickness);
            painter.fill(.{ x, y, width = bar, height }, color);
            painter.triangle(.{ .{ right, y }, .{ x + bar, center.y }, .{ right, bottom } }, color);
        };
        case .step_forward: {
            let bar := math.max(math.round(width * 0.18), thickness);
            painter.fill(.{ x = right - bar, y, width = bar, height }, color);
            painter.triangle(.{ .{ x, y }, .{ right - bar, center.y }, .{ x, bottom } }, color);
        };
        case .stop: {
            painter.fill(present.inset(bounds, math.round(width * 0.1)), color);
        };
        case .step_many: {
            let bar := math.max(math.round(width * 0.14), thickness);
            let half := (width - bar) * 0.5;
            for index in 0 .. 2 {
                let left := x + half * convert.round_nearest(f32, index);
                painter.triangle(.{ .{ left, y }, .{ left + half, center.y }, .{ left, bottom } }, color);
            }
            painter.fill(.{ x = right - bar, y, width = bar, height }, color);
        };
        case .new: {
            // A page with its corner folded down.
            let left := x + math.round(width * 0.15);
            let edge := right - math.round(width * 0.15);
            let fold := math.round(width * 0.3);
            painter.sheet(.{ x = left, y, width = edge - left, height }, fold, thickness, color);
            let folded: f32x2[3] = .{ .{ edge - fold, y }, .{ edge - fold, y + fold }, .{ edge, y + fold } };
            painter.strokes(folded, thickness, color);
        };
        case .open: {
            // A tray with its front lifted.
            let top := y + math.round(height * 0.2);
            let lid := y + math.round(height * 0.45);
            let tab := x + math.round(width * 0.4);
            let slant := width * 0.2;
            painter.strokes(
                .{ .{ x + slant, lid }, .{ x, bottom }, .{ x, top }, .{ tab, top }, .{ tab + width * 0.1, lid } },
                thickness,
                color,
            );
            painter.strokes(
                .{ .{ x + slant, lid }, .{ right, lid }, .{ right - slant, bottom }, .{ x, bottom } },
                thickness,
                color,
            );
        };
        case .save: {
            painter.disk(.{ x, y = bottom - width, width, height = width }, thickness, color);
        };
        case .save_as: {
            // Smaller, with a plus beside it.
            let side := math.round(width * 0.72);
            painter.disk(.{ x, y = bottom - side, width = side, height = side }, thickness, color);
            let arm := math.round(width * 0.36);
            let middle: f32x2 = .{ right - arm * 0.5, y + arm * 0.5 };
            painter.strokes(.{ .{ right - arm, middle.y }, .{ right, middle.y } }, thickness, color);
            painter.strokes(.{ .{ middle.x, y }, .{ middle.x, y + arm } }, thickness, color);
        };
        case .undo: {
            painter.turn_arrow(bounds, x, right, thickness, color);
        };
        case .redo: {
            painter.turn_arrow(bounds, right, x, thickness, color);
        };
    }
};

const Painter.cross := fn(painter: *mut Painter, bounds: Rect, thickness: f32, color: Color) {
    let center := bounds.center() - thickness * 0.5;
    painter.fill(.{ x = bounds.x, y = math.round(center.y), width = bounds.width, height = thickness }, color);
    painter.fill(.{ x = math.round(center.x), y = bounds.y, width = thickness, height = bounds.height }, color);
};

/// The rim of a page or a disk, `cut` off its upper right corner.
const Painter.sheet := fn(painter: *mut Painter, bounds: Rect, cut: f32, thickness: f32, color: Color) {
    painter.strokes(
        .{
            .{ bounds.x, bounds.y },
            .{ bounds.far().x - cut, bounds.y },
            .{ bounds.far().x, bounds.y + cut },
            .{ bounds.far().x, bounds.far().y },
            .{ bounds.x, bounds.far().y },
            .{ bounds.x, bounds.y },
        },
        thickness,
        color,
    );
};

/// Its shutter at the top and its label at the bottom.
const Painter.disk := fn(painter: *mut Painter, bounds: Rect, thickness: f32, color: Color) {
    let side := bounds.width;
    let right := bounds.far().x;
    let bottom := bounds.far().y;
    painter.sheet(bounds, math.round(side * 0.2), thickness, color);

    let shutter_left := bounds.x + math.round(side * 0.25);
    let shutter_right := right - math.round(side * 0.3);
    let shutter_end := bounds.y + math.round(side * 0.3);
    painter.strokes(
        .{
            .{ shutter_left, bounds.y },
            .{ shutter_left, shutter_end },
            .{ shutter_right, shutter_end },
            .{ shutter_right, bounds.y },
        },
        thickness,
        color,
    );

    let inset := math.round(side * 0.2);
    let label_top := bottom - math.round(side * 0.4);
    painter.strokes(
        .{
            .{ bounds.x + inset, bottom },
            .{ bounds.x + inset, label_top },
            .{ right - inset, label_top },
            .{ right - inset, bottom },
        },
        thickness,
        color,
    );
};

/// An arrow whose head is at `head_x`, its shaft curling down and round at `far_x`.
const Painter.turn_arrow := fn(
    painter: *mut Painter,
    bounds: Rect,
    head_x: f32,
    far_x: f32,
    thickness: f32,
    color: Color,
) {
    let head := (if far_x > head_x { bounds.width } else { -bounds.width }) * 0.35;
    let top := bounds.y + bounds.height * 0.3;
    let low := bounds.far().y - bounds.height * 0.1;
    let neck := head_x + head;
    let bend := far_x - head * 0.5;
    painter.triangle(.{ .{ head_x, top }, .{ neck, bounds.y }, .{ neck, top * 2.0 - bounds.y } }, color);
    painter.strokes(
        .{ .{ neck, top }, .{ bend, top }, .{ far_x, bounds.y + bounds.height * 0.6 }, .{ bend, low }, .{ neck, low } },
        thickness,
        color,
    );
};
