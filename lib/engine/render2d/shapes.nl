//! Shapes out of triangles. Colors are straight, 0 to 1 a channel, and angles are radians clockwise.
scope shapes;

const cameras := scope "engine/render2d/camera";
const canvases := scope "engine/render2d/canvas";
const convert := scope "std/convert";
const math := scope "std/math";
const meta := scope "std/meta";
const shader := scope "engine/render2d/shader";
const window := scope "engine/window";

const .{ Room } := canvases;
const .{ Rect } := cameras;
const .{ color_pack } := shader;
const .{ Color, WHITE } := scope "std/color";

pub const RectangleOptions := struct {
    color: Color = WHITE;
    /// The color runs into this one from top to bottom.
    color_bottom: ?Color = .none;
    /// Of the corners, at most half the shorter side.
    radius: f32 = 0.0;
    /// How thick a frame along the inside is drawn instead of the area, 0 for the area.
    outline: f32 = 0.0;
    /// How wide the edge fades out, half of it inward and half outward: a shadow. An outline has none.
    blur: f32 = 0.0;
    /// About the middle.
    rotation: f32 = 0.0;
};

pub const rectangle := fn(
    view: *mut window.Window,
    area: Rect,
    options: RectangleOptions = .{},
    site: meta.Location = meta.caller(),
) {
    rectangle_record(&area, &options);
    let .some(canvas) := canvases.canvas_of(view) else {
        return;
    };
    let bottom := options.color_bottom.or(options.color);
    if not (area.width > 0.0 and area.height > 0.0) or (options.color.alpha <= 0.0 and bottom.alpha <= 0.0) {
        canvas.drop("rectangle", .invisible, site);
        return;
    }
    let shorter := math.min(area.width, area.height);
    // A comparison is false for what is no number, which would reach the count of segments.
    let radius := if options.radius > 0.0 { math.min(options.radius, shorter * 0.5) } else { 0.0 };
    // Wider than that a small one would fade past its own middle.
    let half := if options.outline > 0.0 or not (options.blur > 0.0) {
        0.0
    } else {
        math.min(options.blur * 0.625, shorter * 0.5)
    };
    let outer := radius + half;
    let zoom := canvas.zoom();
    let mut edge: Edge = .{
        area,
        radius,
        segments = if outer > 0.0 { convert.saturate(u32, math.clamp(outer * zoom * 0.5, 2.0 ..= 16.0)) } else { 0 },
        rotation = if options.rotation == 0.0 { .{ 1.0, 0.0 } } else { .{
            math.cos(options.rotation),
            math.sin(options.rotation),
        } },
        top = options.color.to_vector(),
        bottom = bottom.to_vector(),
    };
    edge.arc_fill();
    let count := edge.count();
    let is_ring := options.outline > 0.0;
    let has_middle := not is_ring;
    let has_ring := is_ring or half > 0.0;
    // The middle is a fan about its first corner, which a convex shape allows.
    let need: canvases.Need = .{
        vertices = if has_ring { count * 2 } else { count },
        indices = (if has_middle { (count - 2) * 3 } else { 0 }) + (if has_ring { count * 6 } else { 0 }),
    };
    let .some(room) := canvas.room("rectangle", &need, site) else {
        return;
    };
    let mut written: u32 = 0;
    if has_middle {
        edge.write(&room, 0, half, 1.0);
        written = fan_write(&room, 0, 0, count);
        if has_ring {
            edge.write(&room, count, -half, 0.0);
        }
    } else {
        edge.write(&room, 0, math.min(options.outline, shorter * 0.5), 1.0);
        edge.write(&room, count, 0.0, 1.0);
    }
    if has_ring {
        _ = ring_write(&room, written, 0, count, count);
    }
    canvas.room_close(&room);
};

pub const rectangle := fn(
    view: *mut window.Window,
    position: f32x2,
    size: f32x2,
    color: Color,
    site: meta.Location = meta.caller(),
) {
    rectangle(view, .{ x = position.x, y = position.y, width = size.x, height = size.y }, .{ color }, site);
};

/// The points of a corner's arc on the circle of radius 1, one more than the segments of a corner, which is at most 16.
const ARC_POINTS_MAX: u64 = 17;

/// The rim of a rectangle, clockwise from the left end of its top left corner.
const Edge := struct {
    area: Rect;
    radius: f32;
    /// Of each corner, 0 for a sharp one.
    segments: u32;
    /// The cosine and the sine.
    rotation: f32x2;
    top: f32x4;
    bottom: f32x4;
    /// The top left corner's arc, `arc_fill`. The other corners' are it turned by quarters.
    arc: f32x2[ARC_POINTS_MAX] = .{};
};

const Edge.count := fn(edge: *Edge) -> u32 {
    return 4 * (edge.segments + 1);
};

/// Finds the points of the arc once, for every `write` of the rim, which each place a point of it at each corner.
const Edge.arc_fill := fn(edge: *mut Edge) {
    if edge.segments == 0 {
        return;
    }
    for step in 0 ..= edge.segments {
        let share := convert.round_nearest(f32, step) / convert.round_nearest(f32, edge.segments);
        let angle := math.pi * (1.0 + 0.5 * share);
        edge.arc[step] = .{ math.cos(angle), math.sin(angle) };
    }
};

/// A point of the top left corner's arc at another corner, which is a quarter turn clockwise from the one before.
const arc_turned := fn(point: f32x2, corner: u32) -> f32x2 {
    return switch corner {
        case 0: { point };
        case 1: { .{ -point.y, point.x } };
        case 2: { .{ -point.x, -point.y } };
        case _: { .{ point.y, -point.x } };
    };
};

/// Its points moved inward by `inset`, outward where that is negative.
const Edge.write := fn(edge: *Edge, room: *Room, first: u32, inset: f32, opacity: f32) {
    let area := &edge.area;
    let reach := math.max(edge.radius, inset);
    let radius := math.max(edge.radius - inset, 0.0);
    let middle: f32x2 = .{ area.x + area.width * 0.5, area.y + area.height * 0.5 };
    let half: f32x2 = .{ area.width * 0.5 - reach, area.height * 0.5 - reach };
    let sides: f32x2[4] = .{ .{ -1.0, -1.0 }, .{ 1.0, -1.0 }, .{ 1.0, 1.0 }, .{ -1.0, 1.0 } };
    // One color all over where the rim does not run from one to another.
    let is_flat := edge.top.x == edge.bottom.x and edge.top.y == edge.bottom.y and edge.top.z == edge.bottom.z
        and edge.top.w == edge.bottom.w;
    let flat_packed := color_pack(.{ edge.top.x, edge.top.y, edge.top.z, edge.top.w * opacity });
    let mut at := first;
    for corner in u32.(0) .. 4 {
        for step in 0 ..= edge.segments {
            let mut offset := sides[corner] * half;
            if edge.segments > 0 {
                offset += arc_turned(edge.arc[step], corner) * radius;
            }
            let packed := if is_flat {
                flat_packed
            } else {
                let height := math.clamp((middle.y + offset.y - area.y) / area.height, 0.0 ..= 1.0);
                let color := math.lerp(edge.top, edge.bottom, height);
                color_pack(.{ color.x, color.y, color.z, color.w * opacity })
            };
            let turned: f32x2 = .{
                offset.x * edge.rotation.x - offset.y * edge.rotation.y,
                offset.x * edge.rotation.y + offset.y * edge.rotation.x,
            };
            vertex_write(room, at, middle + turned, packed);
            at += 1;
        }
    }
};

const vertex_write := fn(room: *Room, index: u32, position: f32x2, color: u32) {
    room.vertices[index] = .{ position, uv = .{ 0.0, 0.0 }, color, kind = shader.kind_pack(.color, 0) };
};

/// Triangles from the first point to all others. Returns where the next index goes.
const fan_write := fn(room: *Room, at: u32, first: u32, count: u32) -> u32 {
    let mut written := at;
    for step in 1 .. count - 1 {
        room.indices[written] = first;
        room.indices[written + 1] = first + step;
        room.indices[written + 2] = first + step + 1;
        written += 3;
    }
    return written;
};

/// The band between two closed rims of as many points.
const ring_write := fn(room: *Room, at: u32, inner: u32, outer: u32, count: u32) -> u32 {
    let mut written := at;
    for step in 0 .. count {
        let next := (step + 1) % count;
        let corners: u32[6] = .{ inner + step, outer + step, outer + next, inner + step, outer + next, inner + next };
        for place in u32.(0) .. 6 {
            room.indices[written + place] = corners[place];
        }
        written += 6;
    }
    return written;
};

/// `colors` from the top left clockwise.
pub const gradient := fn(view: *mut window.Window, area: Rect, colors: Color[4], site: meta.Location = meta.caller()) {
    if let .some(written) := canvases.recording() {
        written.call("rect_gradient");
        written.write(area);
        for corner in 0 .. 4 {
            written.write(colors[corner]);
        }
    }
    let .some(canvas) := canvases.canvas_of(view) else {
        return;
    };
    if not (area.width > 0.0 and area.height > 0.0) {
        canvas.drop("gradient", .invisible, site);
        return;
    }
    let .some(room) := canvas.room("gradient", &.{ vertices = 4, indices = 6 }, site) else {
        return;
    };
    let corners := area.corners();
    for corner in u32.(0) .. 4 {
        vertex_write(&room, corner, corners[corner], color_pack(colors[corner].to_vector()));
    }
    _ = fan_write(&room, 0, 0, 4);
    canvas.room_close(&room);
};

pub const triangle := fn(
    view: *mut window.Window,
    corners: f32x2[3],
    color: Color,
    site: meta.Location = meta.caller(),
) {
    triangle_record(corners, color);
    let .some(canvas) := canvases.canvas_of(view) else {
        return;
    };
    if color.alpha <= 0.0 {
        canvas.drop("triangle", .invisible, site);
        return;
    }
    let .some(room) := canvas.room("triangle", &.{ vertices = 3, indices = 3 }, site) else {
        return;
    };
    for corner in u32.(0) .. 3 {
        vertex_write(&room, corner, corners[corner], color_pack(color.to_vector()));
    }
    _ = fan_write(&room, 0, 0, 3);
    canvas.room_close(&room);
};

/// Vertices or indices of `count` pieces. Far too many are still too many for the canvas, which leaves the call out.
const times := fn(count: u64, each: u64) -> u32 {
    return convert.saturate(u32, math.min(count, u32.maximum) * each);
};

/// As many corners as its size on the screen needs.
const circle_segments := fn(pixels: f32) -> u32 {
    // Also for what is no number, which no clamp takes in.
    if not (pixels > 0.0) {
        return 8;
    }
    let most := math.clamp(pixels, 64.0 ..= 512.0);
    return convert.saturate(u32, math.clamp(pixels * 1.5, 8.0 ..= most));
};

/// The points of the circle by turning the one before by a step. Every 16th is found anew, so that the turns' rounding
/// does not add up.
const circle_write := fn(room: *Room, first: u32, center: f32x2, radius: f32, count: u32, color: u32) {
    let step_angle := math.tau / convert.round_nearest(f32, count);
    let turn: f32x2 = .{ math.cos(step_angle), math.sin(step_angle) };
    let mut unit: f32x2 = .{ 1.0, 0.0 };
    for step in 0 .. count {
        if step % 16 == 0 {
            let angle := math.tau * convert.round_nearest(f32, step) / convert.round_nearest(f32, count);
            unit = .{ math.cos(angle), math.sin(angle) };
        }
        vertex_write(room, first + step, center + unit * radius, color);
        unit = .{ unit.x * turn.x - unit.y * turn.y, unit.x * turn.y + unit.y * turn.x };
    }
};

pub const circle := fn(
    view: *mut window.Window,
    center: f32x2,
    radius: f32,
    color: Color,
    site: meta.Location = meta.caller(),
) {
    if let .some(written) := canvases.recording() {
        written.call("circle");
        written.write(center);
        written.write(radius);
        written.write(color);
    }
    let .some(canvas) := canvases.canvas_of(view) else {
        return;
    };
    if not (radius > 0.0) or color.alpha <= 0.0 {
        canvas.drop("circle", .invisible, site);
        return;
    }
    let count := circle_segments(radius * canvas.zoom());
    let .some(room) := canvas.room("circle", &.{ vertices = count, indices = (count - 2) * 3 }, site) else {
        return;
    };
    circle_write(&room, 0, center, radius, count, color_pack(color.to_vector()));
    _ = fan_write(&room, 0, 0, count);
    canvas.room_close(&room);
};

/// A circle with a round hole. `segments` 0 takes as many as it needs, and few make it a ring of straight pieces.
pub const ring := fn(
    view: *mut window.Window,
    center: f32x2,
    radius_inner: f32,
    radius_outer: f32,
    color: Color,
    segments: u32 = 0,
    site: meta.Location = meta.caller(),
) {
    let wanted := if segments > 0 { math.max(segments, 3) } else { circle_segments(radius_outer) };
    if canvases.recording() is .some(_) {
        ring_record(center, radius_inner, radius_outer, color, wanted);
    }
    let .some(canvas) := canvases.canvas_of(view) else {
        return;
    };
    if not (radius_outer > radius_inner and radius_inner >= 0.0) or color.alpha <= 0.0 {
        canvas.drop("ring", .invisible, site);
        return;
    }
    let count := if segments > 0 { wanted } else { circle_segments(radius_outer * canvas.zoom()) };
    let need: canvases.Need = .{ vertices = times(count, 2), indices = times(count, 6) };
    let .some(room) := canvas.room("ring", &need, site) else {
        return;
    };
    circle_write(&room, 0, center, radius_inner, count, color_pack(color.to_vector()));
    circle_write(&room, count, center, radius_outer, count, color_pack(color.to_vector()));
    _ = ring_write(&room, 0, 0, count, count);
    canvas.room_close(&room);
};

pub const line := fn(
    view: *mut window.Window,
    from: f32x2,
    to: f32x2,
    thickness: f32,
    color: Color,
    site: meta.Location = meta.caller(),
) {
    if let .some(written) := canvases.recording() {
        written.call("line");
        written.write(from);
        written.write(to);
        written.write(thickness);
        written.write(color);
    }
    let points: f32x2[2] = .{ from, to };
    lines_draw(view, "line", points[0 .. 2], thickness, color, site);
};

/// A line from each point to the next. They meet without a joint, so a thick one shows its corners.
pub const polyline := fn(
    view: *mut window.Window,
    points: Slice(*f32x2),
    thickness: f32,
    color: Color,
    site: meta.Location = meta.caller(),
) {
    if let .some(written) := canvases.recording() {
        written.call("polyline");
        written.write(convert.saturate(u32, points.count));
        written.write(thickness);
        written.write(color);
        for point in points {
            written.write(*point);
        }
    }
    lines_draw(view, "polyline", points, thickness, color, site);
};

/// Half the thickness to the side of a piece, `.none` for a piece of no length.
const side_of := fn(from: f32x2, to: f32x2, thickness: f32) -> ?f32x2 {
    let along := to - from;
    let length := math.length(along);
    if not (length > 0.0) {
        return .none;
    }
    return .some(f32x2.{ -along.y, along.x } * (thickness * 0.5 / length));
};

const lines_draw := fn(
    view: *mut window.Window,
    what: String,
    points: Slice(*f32x2),
    thickness: f32,
    color: Color,
    site: meta.Location,
) {
    let .some(canvas) := canvases.canvas_of(view) else {
        return;
    };
    let mut count: u64 = 0;
    for index in 1 .. math.max(points.count, 1) {
        count += if side_of(points[index - 1], points[index], thickness) is .some(_) { 1 } else { 0 };
    }
    if count == 0 or not (thickness > 0.0) or color.alpha <= 0.0 {
        canvas.drop(what, .invisible, site);
        return;
    }
    let need: canvases.Need = .{ vertices = times(count, 4), indices = times(count, 6) };
    let .some(room) := canvas.room(what, &need, site) else {
        return;
    };
    let mut quad: u32 = 0;
    for index in 1 .. points.count {
        let from := points[index - 1];
        let to := points[index];
        let .some(side) := side_of(from, to, thickness) else {
            continue;
        };
        room.quad(
            quad,
            .{ from - side, to - side, to + side, from + side },
            .{ 0.0, 0.0 },
            .{ 0.0, 0.0 },
            color_pack(color.to_vector()),
            shader.kind_pack(.color, 0),
        );
        quad += 1;
    }
    canvas.room_close(&room);
};

// As the C engine writes its calls down. It has one for each kind of rectangle.

const rectangle_record := fn(area: *Rect, options: *RectangleOptions) {
    let .some(written) := canvases.recording() else {
        return;
    };
    if options.rotation != 0.0 {
        let has_outline := options.outline > 0.0;
        written.call(if has_outline { "rect_rotated_outline" } else { "rect_rotated" });
        written.write(f32x2.{ area.x + area.width * 0.5, area.y + area.height * 0.5 });
        written.write(f32x2.{ area.width, area.height });
        written.write(options.rotation);
        if has_outline {
            written.write(options.outline);
        }
        written.write(options.color);
        return;
    }
    let bottom := options.color_bottom.or(options.color);
    if options.blur > 0.0 {
        // The C engine's record leaves it out.
        return;
    }
    if options.outline > 0.0 {
        written.call(if options.radius > 0.0 { "rect_rounded_outline" } else { "rect_outline" });
        written.write(*area);
        if options.radius > 0.0 {
            written.write(options.radius);
        }
        written.write(options.outline);
        written.write(options.color);
    } else if options.radius > 0.0 {
        written.call(if options.color_bottom is .some(_) { "rect_rounded_gradient" } else { "rect_rounded" });
        written.write(*area);
        written.write(options.radius);
        written.write(options.color);
        if options.color_bottom is .some(_) {
            written.write(bottom);
        }
    } else if options.color_bottom is .some(_) {
        written.call("rect_gradient");
        written.write(*area);
        written.write(options.color);
        written.write(options.color);
        written.write(bottom);
        written.write(bottom);
    } else {
        written.call("rect");
        written.write(*area);
        written.write(options.color);
    }
};

const triangle_record := fn(corners: f32x2[3], color: Color) {
    let .some(written) := canvases.recording() else {
        return;
    };
    written.call("triangle");
    for corner in 0 .. 3 {
        written.write(corners[corner]);
    }
    written.write(color);
};

/// The C engine makes a ring of triangles.
const ring_record := fn(center: f32x2, radius_inner: f32, radius_outer: f32, color: Color, count: u32) {
    for step in 0 .. count {
        let from := math.tau * convert.round_nearest(f32, step) / convert.round_nearest(f32, count);
        let to := math.tau * convert.round_nearest(f32, step + 1) / convert.round_nearest(f32, count);
        let start: f32x2 = .{ math.cos(from), math.sin(from) };
        let end: f32x2 = .{ math.cos(to), math.sin(to) };
        let low := center + start * radius_inner;
        let far := center + end * radius_outer;
        triangle_record(.{ low, center + start * radius_outer, far }, color);
        triangle_record(.{ low, far, center + end * radius_inner }, color);
    }
};
