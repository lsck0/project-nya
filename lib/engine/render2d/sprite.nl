//! Pictures: whole, in part, turned, bent to four corners, in nine pieces, and as frames of a sheet.
//!
//! A picture that is still loading draws nothing and is listed so. One that failed draws a magenta stand-in, which no
//! one takes for part of the game.
scope sprite;

const asset := scope "engine/asset";
const cameras := scope "engine/render2d/camera";
const canvases := scope "engine/render2d/canvas";
const convert := scope "std/convert";
const gpu := scope "engine/gpu";
const list := scope "std/list";
const math := scope "std/math";
const meta := scope "std/meta";
const shader := scope "engine/render2d/shader";
const shapes := scope "engine/render2d/shapes";
const window := scope "engine/window";

const .{ Canvas } := canvases;
const .{ Rect } := cameras;
const .{ Shader } := shader;
const .{ BLACK, Color, MAGENTA, WHITE } := scope "std/color";

/// The side of the stand-in for a picture whose size is not known.
const MISSING_SIDE: f32 = 64.0;

pub const PictureOptions := struct {
    /// The part to draw, in the picture's pixels, `.none` for all of it.
    source: ?Rect = .none;
    /// Multiplies the picture, white leaving it as it is.
    tint: Color = WHITE;
    /// Clockwise about `origin`.
    rotation: f32 = 0.0;
    /// Where the turning point is, 0 to 1 from the top left of what is drawn.
    origin: f32x2 = .{ 0.5, 0.5 };
    is_mirrored: b8 = false;
    is_upside_down: b8 = false;
    /// The program's own fragment function, `shader(...)`.
    shader: ?Shader = .none;
    /// `.none` for the texture's own.
    sampler: ?gpu.SamplerOptions = .none;
};

/// Draws the texture over `area`.
pub const picture := fn(
    view: *mut window.Window,
    texture: gpu.Texture,
    area: Rect,
    options: PictureOptions = .{},
    site: meta.Location = meta.caller(),
) {
    let mut source: Rect = .{};
    if let .some(part) := options.source {
        source = part;
    }
    if options.rotation == 0.0 and not options.is_mirrored and not options.is_upside_down {
        texture_record(
            texture,
            "texture_rect",
            .{ source.x, source.y, source.width, source.height, area.x, area.y, area.width, area.height },
            options.tint,
        );
    } else {
        turned_record(texture, &source, &area, &options);
    }
    let mut corners := area.corners();
    if options.rotation != 0.0 {
        let pivot: f32x2 = .{ area.x + area.width * options.origin.x, area.y + area.height * options.origin.y };
        let cosine := math.cos(options.rotation);
        let sine := math.sin(options.rotation);
        for corner in 0 .. 4 {
            let from := corners[corner] - pivot;
            corners[corner] = pivot
                + f32x2.{ from.x * cosine - from.y * sine, from.x * sine + from.y * cosine };
        }
    }
    corners_draw(view, "picture", texture, corners, &options, site);
};

/// At its own size, a pixel of it a unit.
pub const picture := fn(
    view: *mut window.Window,
    texture: gpu.Texture,
    position: f32x2,
    options: PictureOptions = .{},
    site: meta.Location = meta.caller(),
) {
    let size := if let .some(part) := options.source {
        f32x2.{ part.width, part.height }
    } else {
        texture_size(texture).or(.{ 0.0, 0.0 })
    };
    let area: Rect = .{ x = position.x, y = position.y, width = size.x, height = size.y };
    picture(view, texture, area, options, site);
};

/// The texture pulled onto four corners, from its top left clockwise. Turning and mirroring is up to the corners.
pub const picture_quad := fn(
    view: *mut window.Window,
    texture: gpu.Texture,
    corners: f32x2[4],
    options: PictureOptions = .{},
    site: meta.Location = meta.caller(),
) {
    let mut source: Rect = .{};
    if let .some(part) := options.source {
        source = part;
    }
    texture_record(
        texture,
        "texture_quad",
        .{
            source.x,
            source.y,
            source.width,
            source.height,
            corners[0].x,
            corners[0].y,
            corners[1].x,
            corners[1].y,
            corners[2].x,
            corners[2].y,
            corners[3].x,
            corners[3].y,
        },
        options.tint,
    );
    corners_draw(view, "picture_quad", texture, corners, &options, site);
};

/// `.none` until its size is known.
const texture_size := fn(texture: gpu.Texture) -> ?f32x2 {
    let .some(device) := context.gpu.device else {
        return .none;
    };
    let entry := device.texture(texture);
    if entry.width == 0 or entry.height == 0 {
        return .none;
    }
    return .some(cameras.size_in_pixels(.{ entry.width, entry.height }));
};

/// Whether the texture can be drawn now. Where not, the call is listed and a failed one stood in for.
const texture_ready := fn(
    canvas: *mut Canvas,
    what: String,
    texture: gpu.Texture,
    area: Rect,
    site: meta.Location,
) -> b8 {
    let .some(device) := context.gpu.device else {
        return false;
    };
    return switch device.texture(texture).state {
        case .ready: { true };
        case .reserved: {
            canvas.drop(what, .texture_loading, site);
            false
        };
        case .failed: {
            canvas.drop(what, .texture_failed, site);
            missing_draw(canvas.view, area, site);
            false
        };
    };
};

/// Why it failed is in the log once, by whoever loaded it.
const missing_draw := fn(view: *mut window.Window, area: Rect, site: meta.Location) {
    let place: Rect = .{
        x = area.x,
        y = area.y,
        width = if area.width > 0.0 { area.width } else { MISSING_SIDE },
        height = if area.height > 0.0 { area.height } else { MISSING_SIDE },
    };
    let bar := math.min(place.width, place.height) * 0.16;
    shapes.rectangle(view, place, .{ color = MAGENTA }, site);
    let corners := place.corners();
    shapes.line(view, corners[0], corners[2], bar, BLACK, site);
    shapes.line(view, corners[3], corners[1], bar, BLACK, site);
};

const corners_draw := fn(
    view: *mut window.Window,
    what: String,
    texture: gpu.Texture,
    corners: f32x2[4],
    options: *PictureOptions,
    site: meta.Location,
) {
    let .some(canvas) := canvases.canvas_of(view) else {
        return;
    };
    if options.tint.alpha <= 0.0 {
        canvas.drop(what, .invisible, site);
        return;
    }
    let low := math.min(math.min(corners[0], corners[1]), math.min(corners[2], corners[3]));
    let high := math.max(math.max(corners[0], corners[1]), math.max(corners[2], corners[3]));
    let covered: Rect = .{ x = low.x, y = low.y, width = high.x - low.x, height = high.y - low.y };
    if not texture_ready(canvas, what, texture, covered, site) {
        return;
    }
    if not (covered.width > 0.0 and covered.height > 0.0) {
        canvas.drop(what, .invisible, site);
        return;
    }
    let size := texture_size(texture).or(.{ 1.0, 1.0 });
    let mut uv_low: f32x2 = .{ 0.0, 0.0 };
    let mut uv_high: f32x2 = .{ 1.0, 1.0 };
    if let .some(part) := &options.source {
        uv_low = .{ part.x / size.x, part.y / size.y };
        uv_high = .{ (part.x + part.width) / size.x, (part.y + part.height) / size.y };
    }
    if options.is_mirrored {
        let left := uv_low.x;
        uv_low.x = uv_high.x;
        uv_high.x = left;
    }
    if options.is_upside_down {
        let top := uv_low.y;
        uv_low.y = uv_high.y;
        uv_high.y = top;
    }
    let need: canvases.Need = .{
        texture = .some(binding_of(texture, options.sampler)),
        shader = Shader.address(&options.shader),
        vertices = 4,
        indices = 6,
    };
    let .some(room) := canvas.room(what, &need, site) else {
        return;
    };
    let kind := shader.kind_pack(.picture, room.slot);
    room.quad(0, corners, uv_low, uv_high, shader.color_pack(options.tint.to_vector()), kind);
    canvas.room_close(&room);
};

/// With the sampler it will be drawn with written out, so that two ways to say the same share a place in a batch.
const binding_of := fn(texture: gpu.Texture, sampler: ?gpu.SamplerOptions) -> gpu.Binding {
    let mut options: gpu.SamplerOptions = .{};
    if let .some(device) := context.gpu.device {
        options = device.texture(texture).sampler;
    }
    return .{ texture, sampler = .some(sampler.or(options)) };
};

// Assets.

/// How a picture of another shape fills an area.
pub const Fit := enum u8 {
    /// All of it is seen and the rest of the area stays free.
    contain;
    /// All of the area is filled and the picture's longer side is cut.
    cover;
    /// Pulled to the area's shape.
    stretch;
    /// In the middle at its own size.
    none;
};

pub const ImageOptions := struct {
    /// `.none` for the whole target.
    area: ?Rect = .none;
    fit: Fit = .contain;
    tint: Color = WHITE;
    shader: ?Shader = .none;
    sampler: ?gpu.SamplerOptions = .none;
};

/// Draws an embedded picture, which is opened at its first use:
///
/// ```nya
/// const HERO := asset.image("hero.png");
///
/// render2d.image(view, HERO, .{ fit = .contain });
/// ```
pub const image := fn(
    view: *mut window.Window,
    $wanted: asset.Asset(asset.Texture),
    options: ImageOptions = .{},
    site: meta.Location = meta.caller(),
) {
    let .some(canvas) := canvases.canvas_of(view) else {
        return;
    };
    switch context.assets.shown(wanted, site) {
        case .ready(texture): { image_draw(canvas, texture, &options, site); };
        case .loading: { canvas.drop("image", .texture_loading, site); };
        case .failed(_): {
            canvas.drop("image", .texture_failed, site);
            missing_draw(view, options.area.or(.{}), site);
        };
    }
};

/// Draws a picture the running program opened itself.
pub const image := fn(
    view: *mut window.Window,
    wanted: asset.Reference(asset.Texture),
    options: ImageOptions = .{},
    site: meta.Location = meta.caller(),
) {
    let .some(canvas) := canvases.canvas_of(view) else {
        return;
    };
    let .some(store) := context.assets.store else {
        canvas.drop("image", .texture_failed, site);
        return;
    };
    if let .some(texture) := store.get(wanted) {
        image_draw(canvas, texture, &options, site);
    } else if store.failure(wanted) is .some(_) {
        canvas.drop("image", .texture_failed, site);
        missing_draw(view, options.area.or(.{}), site);
    } else {
        canvas.drop("image", .texture_loading, site);
    }
};

const image_draw := fn(canvas: *mut Canvas, loaded: *asset.Texture, options: *ImageOptions, site: meta.Location) {
    let .some(texture) := loaded.texture else {
        canvas.drop("image", .texture_failed, site);
        missing_draw(canvas.view, options.area.or(.{}), site);
        return;
    };
    let whole := canvas.size();
    let area := options.area.or(.{ width = whole.x, height = whole.y });
    let size := cameras.size_in_pixels(loaded.size);
    let (place, source) := fit_place(area, size, options.fit);
    let drawn: PictureOptions = .{
        source = .some(source),
        tint = options.tint,
        shader = options.shader,
        sampler = options.sampler,
    };
    picture(canvas.view, texture, place, drawn, site);
};

/// Where a picture of `size` goes in `area`, and which part of it.
pub const fit_place := fn(area: Rect, size: f32x2, fit: Fit) -> (Rect, Rect) {
    let whole: Rect = .{ width = size.x, height = size.y };
    if not (size.x > 0.0 and size.y > 0.0) {
        return .{ area, whole };
    }
    let across := area.width / size.x;
    let down := area.height / size.y;
    let scale := switch fit {
        case .stretch: { return .{ area, whole }; };
        case .contain: { math.min(across, down) };
        case .cover: {
            // The area's shape cut out of the middle.
            let scale := math.max(across, down);
            if not (scale > 0.0) {
                return .{ area, whole };
            }
            let seen: f32x2 = .{ area.width / scale, area.height / scale };
            let cut: Rect = .{
                x = (size.x - seen.x) * 0.5,
                y = (size.y - seen.y) * 0.5,
                width = seen.x,
                height = seen.y,
            };
            return .{ area, cut };
        };
        case .none: { 1.0 };
    };
    let drawn := size * scale;
    let place: Rect = .{
        x = area.x + (area.width - drawn.x) * 0.5,
        y = area.y + (area.height - drawn.y) * 0.5,
        width = drawn.x,
        height = drawn.y,
    };
    return .{ place, whole };
};

// Nine pieces.

/// The most times a middle is repeated each way.
pub const TILES_MAX: u64 = 16;

pub const NineSliceOptions := struct {
    /// The part of the texture to cut up, `.none` for all of it.
    source: ?Rect = .none;
    /// How far the borders reach in, in the texture's pixels.
    left: f32 = 0.0;
    right: f32 = 0.0;
    top: f32 = 0.0;
    bottom: f32 = 0.0;
    /// Of the borders on the screen.
    scale: f32 = 1.0;
    /// The middles are repeated instead of stretched.
    is_tiled: b8 = false;
    /// The inmost piece is left out.
    is_hollow: b8 = false;
    tint: Color = WHITE;
};

/// One stretch of a cut along one side.
pub const Piece := struct {
    source: f32;
    source_size: f32;
    place: f32;
    size: f32;
    is_middle: b8 = false;
};

pub const Pieces := list.Fixed(Piece, TILES_MAX + 2);

pub const CutOptions := struct {
    /// Where the texture's part begins and how long it is.
    source: f32;
    source_size: f32;
    border_start: f32;
    border_end: f32;
    place: f32;
    size: f32;
    scale: f32 = 1.0;
    is_tiled: b8 = false;
};

/// Cuts one side into its start, its middles and its end.
pub const pieces_of := fn(cut: CutOptions) -> Pieces {
    let mut pieces: Pieces = .{};
    // Written so that what is no number is refused as well.
    let is_whole := math.is_finite(cut.source_size) and math.is_finite(cut.size);
    if not (is_whole and cut.source_size > 0.0 and cut.size > 0.0) {
        return pieces;
    }
    let scale := if cut.scale > 0.0 and math.is_finite(cut.scale) { cut.scale } else { 1.0 };
    // Borders wider than the source together are cut back, or the middle would have a negative size.
    let start := math.clamp(math.max_number(cut.border_start, 0.0), 0.0 ..= cut.source_size);
    let end := math.clamp(math.max_number(cut.border_end, 0.0), 0.0 ..= cut.source_size - start);
    // Whole pixels keep a scaled border crisp.
    let mut start_size := math.round(start * scale);
    let mut end_size := math.round(end * scale);
    if start_size + end_size > cut.size {
        // Too short for both corners: they shrink alike and meet instead of covering each other.
        start_size = math.round(cut.size * (start_size / (start_size + end_size)));
        end_size = cut.size - start_size;
    }
    // Each push has room: a start, an end and no more tiles than `TILES_MAX`.
    if start_size > 0.0 {
        _ = pieces.push(.{ source = cut.source, source_size = start, place = cut.place, size = start_size });
    }
    let middle_source := cut.source_size - start - end;
    let middle := cut.size - start_size - end_size;
    if middle_source > 0.0 and middle > 0.0 {
        // Whole tiles, as many as come nearest to their own size, each stretched a little so the last meets the border.
        let mut tiles: u32 = 1;
        if cut.is_tiled {
            let wanted := math.max(math.round(middle_source * scale), 1.0);
            let most := convert.round_nearest(f32, TILES_MAX);
            tiles = convert.saturate(u32, math.clamp(math.round(middle / wanted), 1.0 ..= most));
        }
        let tile := middle / convert.round_nearest(f32, tiles);
        for index in 0 .. tiles {
            let offset := math.round(convert.round_nearest(f32, index) * tile);
            let next := convert.round_nearest(f32, index + 1) * tile;
            let reach := if index + 1 == tiles { middle } else { math.round(next) };
            _ = pieces.push(
                .{
                    source = cut.source + start,
                    source_size = middle_source,
                    place = cut.place + start_size + offset,
                    size = reach - offset,
                    is_middle = true,
                },
            );
        }
    }
    if end_size > 0.0 {
        _ = pieces.push(
            .{
                source = cut.source + cut.source_size - end,
                source_size = end,
                place = cut.place + cut.size - end_size,
                size = end_size,
            },
        );
    }
    return pieces;
};

/// A frame of any size out of one texture, whose corners keep their shape.
pub const nine_slice := fn(
    view: *mut window.Window,
    texture: gpu.Texture,
    area: Rect,
    options: NineSliceOptions,
    site: meta.Location = meta.caller(),
) {
    let .some(canvas) := canvases.canvas_of(view) else {
        return;
    };
    if not texture_ready(canvas, "nine_slice", texture, area, site) {
        return;
    }
    let size := texture_size(texture).or(.{ 1.0, 1.0 });
    let source := options.source.or(.{ width = size.x, height = size.y });
    let columns := pieces_of(
        .{
            source = source.x,
            source_size = source.width,
            border_start = options.left,
            border_end = options.right,
            place = area.x,
            size = area.width,
            scale = options.scale,
            is_tiled = options.is_tiled,
        },
    );
    let rows := pieces_of(
        .{
            source = source.y,
            source_size = source.height,
            border_start = options.top,
            border_end = options.bottom,
            place = area.y,
            size = area.height,
            scale = options.scale,
            is_tiled = options.is_tiled,
        },
    );
    let mut count: u32 = 0;
    for row in rows.view() {
        for column in columns.view() {
            count += if options.is_hollow and row.is_middle and column.is_middle { 0 } else { 1 };
        }
    }
    if count == 0 or options.tint.alpha <= 0.0 {
        canvas.drop("nine_slice", .invisible, site);
        return;
    }
    let need: canvases.Need = .{
        texture = .some(binding_of(texture, .none)),
        vertices = count * 4,
        indices = count * 6,
    };
    let .some(room) := canvas.room("nine_slice", &need, site) else {
        return;
    };
    let color := shader.color_pack(options.tint.to_vector());
    let kind := shader.kind_pack(.picture, room.slot);
    let mut quad: u32 = 0;
    for row in rows.view() {
        for column in columns.view() {
            if options.is_hollow and row.is_middle and column.is_middle {
                continue;
            }
            let place: Rect = .{ x = column.place, y = row.place, width = column.size, height = row.size };
            let uv_low: f32x2 = .{ column.source / size.x, row.source / size.y };
            let uv_size: f32x2 = .{ column.source_size / size.x, row.source_size / size.y };
            room.quad(quad, place.corners(), uv_low, uv_low + uv_size, color, kind);
            quad += 1;
        }
    }
    canvas.room_close(&room);
};

// Sheets.

/// A texture of frames as large as each other, counted along the rows from the top left.
pub const Sheet := struct {
    texture: gpu.Texture;
    frame: u32x2;
    /// Between two frames.
    spacing: u32 = 0;
    /// Around all of them.
    margin: u32 = 0;
} requires frame.x > 0 and frame.y > 0;

/// Columns and rows, none until the texture has a size.
pub const Sheet.shape := fn(sheet: *Sheet) -> u32x2 {
    let size := texture_size(sheet.texture).or(.{ 0.0, 0.0 });
    return .{ frames_across(size.x, sheet.frame.x, sheet), frames_across(size.y, sheet.frame.y, sheet) };
};

/// A frame takes its size and the gap after it, which the last one has not.
const frames_across := fn(size: f32, frame: u32, sheet: *Sheet) -> u32 {
    // Wide enough for any margin and spacing a file may state.
    let whole := u64.(convert.saturate(u32, size));
    let margins := u64.(sheet.margin) * 2;
    let usable := if whole > margins { whole - margins } else { 0 };
    return convert.exact(u32, (usable + sheet.spacing) / (u64.(frame) + sheet.spacing));
};

pub const Sheet.count := fn(sheet: *Sheet) -> u32 {
    let shape := sheet.shape();
    return shape.x * shape.y;
};

const frame_start := fn(place: u32, frame: u32, sheet: *Sheet) -> f32 {
    return convert.round_nearest(f32, sheet.margin + u64.(place) * (u64.(frame) + sheet.spacing));
};

/// `.none` for a frame the sheet does not have.
pub const Sheet.area := fn(sheet: *Sheet, frame: u32) -> ?Rect {
    let shape := sheet.shape();
    if shape.x == 0 or frame >= shape.x * shape.y {
        return .none;
    }
    return .some(
        .{
            x = frame_start(frame % shape.x, sheet.frame.x, sheet),
            y = frame_start(frame / shape.x, sheet.frame.y, sheet),
            width = convert.round_nearest(f32, sheet.frame.x),
            height = convert.round_nearest(f32, sheet.frame.y),
        },
    );
};

/// A picture that stands at a point, as a figure does.
pub const Sprite := struct {
    texture: gpu.Texture;
    source: ?Rect = .none;
    /// Which of its points stands there and is turned about, 0 to 1 from its top left. A fraction outlives a sheet
    /// redrawn at another size.
    origin: f32x2 = .{ 0.5, 0.5 };
    scale: f32x2 = .{ 1.0, 1.0 };
    rotation: f32 = 0.0;
    is_mirrored: b8 = false;
    is_upside_down: b8 = false;
    tint: Color = WHITE;
    shader: ?Shader = .none;
};

/// A frame of the sheet. One it does not have draws nothing.
pub const Sheet.sprite := fn(sheet: *Sheet, frame: u32) -> Sprite {
    return .{ texture = sheet.texture, source = .some(sheet.area(frame).or(.{})) };
};

pub const Sprite.size := fn(figure: *Sprite) -> f32x2 {
    let size := if let .some(part) := figure.source {
        f32x2.{ part.width, part.height }
    } else {
        texture_size(figure.texture).or(.{ 0.0, 0.0 })
    };
    return size * figure.scale;
};

pub const sprite := fn(
    view: *mut window.Window,
    figure: *Sprite,
    position: f32x2,
    site: meta.Location = meta.caller(),
) {
    let size := figure.size();
    let area: Rect = .{
        x = position.x - size.x * figure.origin.x,
        y = position.y - size.y * figure.origin.y,
        width = size.x,
        height = size.y,
    };
    let options: PictureOptions = .{
        source = figure.source,
        tint = figure.tint,
        rotation = figure.rotation,
        origin = figure.origin,
        is_mirrored = figure.is_mirrored,
        is_upside_down = figure.is_upside_down,
        shader = figure.shader,
    };
    turned_record(figure.texture, &figure.source.or(.{}), &area, &options);
    let mut corners := area.corners();
    if figure.rotation != 0.0 {
        let cosine := math.cos(figure.rotation);
        let sine := math.sin(figure.rotation);
        for corner in 0 .. 4 {
            let from := corners[corner] - position;
            corners[corner] = position + f32x2.{ from.x * cosine - from.y * sine, from.x * sine + from.y * cosine };
        }
    }
    corners_draw(view, "sprite", figure.texture, corners, &options, site);
};

// As the C engine writes its calls down.

const texture_name := fn(texture: gpu.Texture) -> String {
    return if let .some(device) := context.gpu.device { device.texture(texture).name.text() } else { "" };
};

const texture_record := fn(texture: gpu.Texture, call: String, numbers: f32[$count], tint: Color) {
    let .some(written) := canvases.recording() else {
        return;
    };
    written.call(call);
    written.write(texture_name(texture));
    for number in numbers {
        written.write(*number);
    }
    written.write(tint);
};

const turned_record := fn(texture: gpu.Texture, source: *Rect, area: *Rect, options: *PictureOptions) {
    let .some(written) := canvases.recording() else {
        return;
    };
    let origin: f32x2 = .{ options.origin.x * area.width, options.origin.y * area.height };
    written.call("texture_ex");
    written.write(texture_name(texture));
    written.write(*source);
    written.write(f32x2.{ area.x, area.y } + origin);
    written.write(f32x2.{ area.width, area.height });
    written.write(options.rotation);
    written.write(origin);
    written.write(options.is_mirrored);
    written.write(options.is_upside_down);
    written.write(options.tint);
};
