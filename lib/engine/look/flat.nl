//! The 2D side of `look`: entities drawn from sheets, their lights, a line of ground and a map of tiles, all through
//! `render2d` under the camera that is set.
//!
//! ```nya
//! _ = render2d.camera_set(view, .some(.top_down(.{ position = hero.position.xy })));
//! let seen := look.view_box(view);
//! look.tilemap_draw(view, &map, &TILES, seconds);
//! let shown := look.visible(frame_memory, &mut world, .order, seen.low, seen.high, alpha)!;
//! look.figures_draw(view, shown, .figure, sheets, alpha);
//! _ = look.lights_draw(view, &world, .glow, alpha, .{ 0.2, 0.2, 0.3 });
//! ```
scope flat;

const .{ convert, math, meta } := scope "std";
const clip := scope "engine/clip";
const .{ Color, WHITE } := scope "std/color";
const .{ Glow, Kept, Lit, lights } := scope "engine/look";
const render2d := scope "engine/render2d";
const .{ TerrainLine, TileLayer, Tilemap } := scope "engine/terrain";
const window := scope "engine/window";
const .{ Row, World } := scope "engine/world";

/// A rectangle of the world.
pub const Seen := struct {
    low: f32x2;
    high: f32x2;
};

/// All the camera shows, and the corners beside it where the camera is turned.
pub const view_box := fn(view: *mut window.Window) -> Seen {
    let size := render2d.size(view);
    let first := render2d.to_world(view, .{ 0, 0 });
    let mut seen: Seen = .{ low = first, high = first };
    for pixel in f32x2[3].{ .{ size.x, 0 }, size, .{ 0, size.y } } {
        let corner := render2d.to_world(view, pixel);
        seen.low = math.min(seen.low, corner);
        seen.high = math.max(seen.high, corner);
    }
    return seen;
};

// ENTITIES

/// What an entity is drawn as: a frame of one of the program's sheets. It holds no texture, so it is saved, and ticks
/// without a window.
pub const Figure := struct {
    /// Which sheet, `.none` for nothing.
    sheet: ?u32 = .none;
    /// While `animator` plays nothing.
    frame: u32 = 0;
    animator: clip.Animator = .{};
    /// How it stands. A `part` of its own goes before any frame.
    stands: clip.Sprite = .{ origin = .{ 0.5, 0.5 } };
};

/// `.none` where there is nothing to draw: no sheet, or not this frame in it, as while its texture loads.
pub const Figure.sprite := fn(figure: *Figure, sheets: Slice(*render2d.Sheet)) -> ?render2d.Sprite {
    let .some(number) := figure.sheet else {
        return .none;
    };
    if u64.(number) >= sheets.count {
        return .none;
    }
    let sheet := &sheets[number];
    let stands := &figure.stands;
    let source: render2d.Rect = if let .some(part) := &stands.part {
        .{ x = part.x, y = part.y, width = part.width, height = part.height }
    } else if let .some(area) := sheet.area(figure.animator.frame().or(figure.frame)) {
        area
    } else {
        return .none;
    };
    return .some(
        .{
            texture = sheet.texture,
            source = .some(source),
            origin = stands.origin,
            scale = stands.scale,
            rotation = stands.rotation,
            is_mirrored = stands.is_flipped_x,
            is_upside_down = stands.is_flipped_y,
            tint = stands.tint,
        },
    );
};

/// Entities in the order they are given, as `visible` sorts them. `alpha` is how far the frame lies between two ticks.
@trace("look.figures")
pub const figures_draw := fn(
    view: *mut window.Window,
    rows: Slice(*Row(*mut World($E))),
    $field: meta.Field(E),
    sheets: Slice(*render2d.Sheet),
    alpha: f32,
    site: meta.Location = meta.caller(),
)
requires field.type == Figure
{
    for row in rows {
        if let .some(drawn) := row.at(field).sprite(sheets) {
            let placed := row.transform_at(alpha);
            let mut scaled := drawn;
            scaled.scale = drawn.scale * placed.scale.xy;
            render2d.sprite(view, &scaled, placed.position.xy, site);
        }
    }
};

/// Lights everything drawn so far by the entities whose light reaches the view, as many as `render2d` has room for. What
/// found none is counted.
@trace("look.lights_draw")
pub const lights_draw := fn(
    view: *mut window.Window,
    world: *World($E),
    $field: meta.Field(E),
    alpha: f32,
    ambient: f32x3,
    site: meta.Location = meta.caller(),
) -> Kept
requires field.type == Glow
{
    let seen := view_box(view);
    let mut lit := meta.zero(Lit[render2d.LIGHTS_MAX]);
    let kept := lights(world, field, seen.low, seen.high, alpha, lit[..]);
    let mut given := meta.zero(render2d.Light[render2d.LIGHTS_MAX]);
    for index in 0 .. kept.count {
        let glow := &lit[index].glow;
        given[index] = .{
            position = lit[index].position,
            radius = glow.radius,
            color = glow.color,
            intensity = glow.intensity,
        };
    }
    render2d.lights_apply(view, given[0 .. kept.count], ambient, site);
    return kept;
};

// THE GROUND

pub const GroundLook := struct {
    fill: Color = .{ red = 0.16, green = 0.12, blue = 0.10 };
    /// The line along the top.
    surface: Color = .{ red = 0.35, green = 0.55, blue = 0.25 };
    thickness: f32 = 6.0;
    /// World units it is filled below its lowest place.
    depth: f32 = 2000.0;
};

@trace("look.ground")
pub const ground_draw := fn(
    view: *mut window.Window,
    ground: *TerrainLine,
    how: GroundLook = .{},
    site: meta.Location = meta.caller(),
) {
    let points := ground.points;
    let seen := view_box(view);
    // The points in the view and one beyond it on each side, found by their even step.
    let options := &ground.options;
    let from := (seen.low.x - how.thickness + options.half_width) / options.step;
    let to := (seen.high.x + how.thickness + options.half_width) / options.step;
    let first := math.min(convert.saturate(u64, math.floor(from)), points.count - 1);
    let end := math.min(convert.saturate(u64, math.ceil(to)), points.count - 1) + 1;
    if first + 2 > end {
        return;
    }
    // Down is more on y, so the lowest place has the highest number.
    let bottom := ground.highest + how.depth;
    for index in first .. end - 1 {
        let left := points[index];
        let right := points[index + 1];
        render2d.triangle(view, .{ left, right, .{ right.x, bottom } }, how.fill, site);
        render2d.triangle(view, .{ left, .{ right.x, bottom }, .{ left.x, bottom } }, how.fill, site);
    }
    // Over the fill, which would cover half of it.
    render2d.polyline(view, points[first .. end], how.thickness, how.surface, site);
};

/// The layers that show, the first below. `seconds` is the clock of its clips.
@trace("look.tilemap")
pub const tilemap_draw := fn(
    view: *mut window.Window,
    map: *Tilemap,
    sheet: *render2d.Sheet,
    seconds: f32,
    site: meta.Location = meta.caller(),
) {
    // The view's corners are found once for all the layers.
    let seen := view_box(view);
    for layer in 0 .. map.layers.items.count {
        if map.layers[layer].is_visible {
            tile_layer_draw_in(view, map, layer, sheet, seconds, seen, site);
        }
    }
};

/// One layer, shown or not, for a program that draws its figures between two.
pub const tile_layer_draw := fn(
    view: *mut window.Window,
    map: *Tilemap,
    layer: u64,
    sheet: *render2d.Sheet,
    seconds: f32,
    site: meta.Location = meta.caller(),
)
requires layer < map.layers.items.count
{
    tile_layer_draw_in(view, map, layer, sheet, seconds, view_box(view), site);
};

const tile_layer_draw_in := fn(
    view: *mut window.Window,
    map: *Tilemap,
    layer: u64,
    sheet: *render2d.Sheet,
    seconds: f32,
    seen: Seen,
    site: meta.Location,
) {
    let given := &map.layers[layer];
    let frame: f32x2 = .{ convert.round_nearest(f32, sheet.frame.x), convert.round_nearest(f32, sheet.frame.y) };
    let overhang := switch map.orientation {
        case .straight: { math.max(frame - map.tile, f32x2.{ 0, 0 }) };
        case .diagonal: { f32x2.{ 0, 0 } };
    };
    let mut cells := map.cells_in(seen.low, seen.high, overhang);
    cells.high.y = math.min(cells.high.y, map.rows_of(layer));
    if cells.low.x >= cells.high.x or cells.low.y >= cells.high.y {
        return;
    }
    switch map.orientation {
        case .straight: {
            for row in cells.low.y .. cells.high.y {
                for column in cells.low.x .. cells.high.x {
                    tile_draw(view, map, given, sheet, .{ column, row }, seconds, site);
                }
            }
        };
        case .diagonal: {
            // From the back: a tile is before those whose column and row are less together.
            for depth in cells.low.x + cells.low.y ..= cells.high.x + cells.high.y - 2 {
                let first := math.max(cells.low.x, depth - math.min(depth, cells.high.y - 1));
                let last := math.min(cells.high.x - 1, depth - cells.low.y);
                for column in first ..= last {
                    tile_draw(view, map, given, sheet, .{ column, depth - column }, seconds, site);
                }
            }
        };
    }
};

const tile_draw := fn(
    view: *mut window.Window,
    map: *Tilemap,
    layer: *TileLayer,
    sheet: *render2d.Sheet,
    cell: u32x2,
    seconds: f32,
    site: meta.Location,
) {
    let place := u64.(cell.y) * u64.(map.size.x) + u64.(cell.x);
    if place >= layer.tiles.items.count {
        return;
    }
    let .some(frame) := map.frame_of(layer.tiles[place], seconds) else {
        return;
    };
    let .some(source) := sheet.area(frame) else {
        return;
    };
    let options: render2d.PictureOptions = .{
        source = .some(source),
        tint = WHITE.faded(math.clamp(layer.opacity, 0.0 ..= 1.0)),
    };
    let corners := map.corners(cell);
    switch map.orientation {
        // At its own size from the cell's corner, so a tree may stand out of its cell.
        case .straight: {
            let area: render2d.Rect = .{
                x = corners[0].x,
                y = corners[0].y,
                width = source.width,
                height = source.height,
            };
            render2d.picture(view, sheet.texture, area, options, site);
        };
        // Laid onto the diamond, its top edge along x and its left edge along y.
        case .diagonal: { render2d.picture_quad(view, sheet.texture, corners, options, site); };
    }
};
