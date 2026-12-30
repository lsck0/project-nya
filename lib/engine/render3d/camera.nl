//! Where a scene is seen from, and the way between a point of the world and a pixel.
//!
//! ```nya
//! let camera: Camera = .{ position = .{ 0, 4, 9 }, target = player.position };
//! let view := camera.view(target_size);
//! if let .some(pixel) := view.pixel(enemy.position) { marker_draw(pixel); }
//! ```
scope camera;

const .{ math } := scope "std";

/// How a depth becomes a size.
pub const Lens := union {
    /// Things shrink with distance. The whole angle from bottom to top, in radians.
    perspective: f32;
    /// They do not. World units shown from bottom to top.
    orthographic: f32;
};

pub const Camera := struct {
    position: f32x3 = .{ 0, 0, 5 };
    target: f32x3 = .{ 0, 0, 0 };
    up: f32x3 = .{ 0, 1, 0 };
    lens: Lens = .perspective(math.pi / 3.0);
    near: f32 = 0.1;
    far: f32 = 1000.0;
    // A NaN passes: `Renderer.scene` sees from where the last scene was seen.
} requires not (near <= 0.0) and not (near >= far);

/// Whether every number of it is one a view can be made of.
pub const Camera.is_placed := fn(camera: *Camera) -> b8 {
    let is_open := switch camera.lens {
        case .perspective(field_of_view): { field_of_view > 0.0 and field_of_view < math.pi };
        case .orthographic(height): { height > 0.0 and math.is_finite(height) };
    };
    return is_open
        and camera.near > 0.0
        and camera.near < camera.far
        and math.is_finite(camera.position)
        and math.is_finite(camera.target)
        and math.is_finite(camera.up)
        and math.is_finite(camera.far);
};

/// A camera's axes, of length 1. All zero but `up` where the camera aims at itself, which names no direction.
pub const Basis := struct {
    forward: f32x3;
    right: f32x3;
    up: f32x3;
};

/// A camera over a target of a size: all that culling, picking and the shaders ask of it.
pub const View := struct {
    camera: Camera;
    basis: Basis;
    /// The target's size in pixels.
    size: f32x2;
    aspect: f32;
    view_projection: f32x4x4;
};

pub const Ray := struct {
    origin: f32x3;
    direction: f32x3;
};

pub const Camera.basis := fn(camera: *Camera) -> Basis {
    let toward := camera.target - camera.position;
    if math.length(toward) < 1e-4 {
        return .{ forward = .{ 0, 0, 0 }, right = .{ 0, 0, 0 }, up = .{ 0, 1, 0 } };
    }
    let forward := math.normalize(toward);
    let mut across := math.cross(forward, camera.up);
    if math.length(across) < 1e-6 {
        // Aimed along its own up: any right serves, so the world axis furthest from the aim gives one.
        let aside: f32x3 = if math.abs(forward.x) < 0.9 { .{ 1, 0, 0 } } else { .{ 0, 0, 1 } };
        across = math.cross(forward, aside);
    }
    let right := math.normalize(across);
    return .{ forward, right, up = math.cross(right, forward) };
};

/// `size` is that of the texture drawn into, not of the window, so a texture of another shape is not stretched. A
/// minimised window's zero counts as a square. A camera that is not `is_placed` sees what `Camera` sees by its
/// defaults; `Renderer.scene` keeps to the last good one instead and says so.
pub const Camera.view := fn(given: *Camera, size: f32x2) -> View {
    let camera := if given.is_placed() { *given } else { Camera.{} };
    let aspect := if size.x > 0.0 and size.y > 0.0 { size.x / size.y } else { 1.0 };
    let depth: math.View = .{ aspect, near = camera.near, far = camera.far };
    let projection := switch camera.lens {
        case .perspective(field_of_view): { math.perspective(field_of_view, depth) };
        case .orthographic(height): { math.orthographic_view(height, depth) };
    };
    let basis := camera.basis();
    return .{
        camera,
        basis,
        size,
        aspect,
        view_projection = projection * math.look_at(camera.position, camera.position + basis.forward, basis.up),
    };
};

/// Half the view's height at distance 1 of a perspective lens; 0 for an orthographic one, whose rays are parallel.
pub const Camera.tangent := fn(camera: *Camera) -> f32 {
    return switch camera.lens {
        case .perspective(field_of_view): { math.tan(field_of_view * 0.5) };
        case .orthographic(_): { 0.0 };
    };
};

pub const View.clip := fn(view: *View, point: f32x3) -> f32x4 {
    return view.view_projection * f32x4.{ point, 1 };
};

/// `.none` for a point behind a perspective camera. An orthographic one has a pixel for every point, those behind it too:
/// its rays are parallel. A point beside the view has a pixel outside of it.
pub const View.pixel := fn(view: *View, point: f32x3) -> ?f32x2 {
    let clip := view.clip(point);
    if clip.w <= 0.0 {
        return .none;
    }
    return .some(view.size * 0.5 * f32x2.{ 1.0 + clip.x / clip.w, 1.0 - clip.y / clip.w });
};

/// A minimised window's zero counts as one pixel, so nothing is divided by it.
const View.pixels := fn(view: *View) -> f32x2 {
    return math.max(view.size, f32x2.{ 1, 1 });
};

/// The pixel, or the one on the edge toward the point, for an arrow to what is off screen.
pub const View.pixel_clamped := fn(view: *View, point: f32x3) -> f32x2 {
    let half := view.pixels() * 0.5;
    if let .some(pixel) := view.pixel(point) {
        return math.clamp(pixel, f32x2.{ 0, 0 } ..= view.size);
    }
    // Behind the eye the division flips the point through the centre, so it is pushed out along where it lies.
    let clip := view.clip(point);
    let away: f32x2 = .{ clip.x, -clip.y };
    let reach := math.max(math.abs(away.x) / half.x, math.abs(away.y) / half.y);
    return if reach > 0.0 { half + away / reach } else { half };
};

/// `margin` is in pixels around the target.
pub const View.is_on_screen := fn(view: *View, point: f32x3, margin: f32 = 0.0) -> b8 {
    let .some(pixel) := view.pixel(point) else {
        return false;
    };
    return pixel.x >= -margin
        and pixel.y >= -margin
        and pixel.x <= view.size.x + margin
        and pixel.y <= view.size.y + margin;
};

/// The ray under a pixel, from the camera's axes and so without a matrix inverse.
pub const View.ray := fn(view: *View, pixel: f32x2) -> Ray {
    let size := view.pixels();
    let across := pixel.x / size.x * 2.0 - 1.0;
    let above := 1.0 - pixel.y / size.y * 2.0;
    let axes := view.basis;
    return switch view.camera.lens {
        case .perspective(field_of_view): {
            let tangent := math.tan(field_of_view * 0.5);
            Ray.{
                origin = view.camera.position,
                direction = math.normalize_or(
                    axes.forward + axes.right * (across * tangent * view.aspect) + axes.up * (above * tangent),
                    axes.forward,
                ),
            }
        };
        case .orthographic(height): {
            let half := height * 0.5;
            Ray.{
                origin = view.camera.position + axes.right * (across * half * view.aspect) + axes.up * (above * half),
                direction = axes.forward,
            }
        };
    };
};

/// Where on the target, from the top left and 1 across, a camera that moves along `motion` is headed: the place speed
/// lines run from, `render2d.SpeedLines`. The middle where it moves sideways or backwards, or rays are parallel.
pub const View.heading := fn(view: *View, motion: f32x3, middle: f32x2 = .{ 0.5, 0.5 }) -> f32x2 {
    let speed := math.length(motion);
    let tangent := view.camera.tangent();
    if speed <= 0.0 or tangent <= 0.0 {
        return middle;
    }
    let depth := math.dot(motion, view.basis.forward);
    let weight := math.clamp((depth / speed - 0.15) / 0.35, 0.0 ..= 1.0);
    if weight <= 0.0 {
        return middle;
    }
    let across := math.dot(motion, view.basis.right) / (depth * tangent * view.aspect);
    let above := math.dot(motion, view.basis.up) / (depth * tangent);
    return math.lerp(middle, f32x2.{ 0.5 + across * 0.5, 0.5 - above * 0.5 }, weight);
};
