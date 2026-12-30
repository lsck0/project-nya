//! Where the sun's shadow maps look. The view is cut into cascades by distance, each covered by one square map, the
//! near ones sharp and the far ones wide.
//!
//! A map moves in whole texels and changes its size in steps, so a shadow's edge stands still while the camera moves,
//! turns or kicks its field of view.
scope shadow;

const .{ convert, math } := scope "std";
const .{ Camera } := scope "engine/render3d/camera";

pub const CASCADES_MAX: u32 = 3;

/// Where the light shines when nobody says.
pub const DIRECTION_DEFAULT: f32x3 = .{ -0.4, -1.0, -0.6 };

const MAP_SIZE_MAX: u32 = 4096;

/// An extent grows to the next of this many steps a doubling.
const EXTENT_STEPS: f32 = 8.0;

/// Above it a light shines straight up, where the smooth frame has its one break.
const LIGHT_UP_MAX: f32 = 0.999;

/// The share of the logarithmic split; the rest is even, which keeps the first cascade from shrinking to nothing.
const SPLIT_LOGARITHMIC: f32 = 0.75;

/// How a scene casts, all of it changeable between two frames.
pub const Shadows := struct {
    /// How dark full shade is, from 0, which skips the maps and costs nothing, to 1.
    strength: f32 = 0.0;
    /// World units from the camera the last cascade reaches.
    range: f32 = 12.0;
    /// Where the first cascade starts. An orbiting camera sets it to the empty gap before it, or the sharpest map is
    /// spent on air.
    start: f32 = 0.0;
    /// How far the light's volume reaches along its rays, or 0 for four times its half width.
    depth: f32 = 0.0;
    /// Depth slack against a surface shading itself.
    bias: f32 = 0.0005;
    cascades: u32 = 2;
    /// Texels along one map's side.
    map_size: u32 = 1024;
    /// The hue full shade turns to, by its alpha. Its brightness does not matter.
    tint: f32x4 = .{ 1, 1, 1, 0 };
    /// Off only to show what the snapping is for.
    snaps: b8 = true;
    /// Fits the cascades to this camera instead of the scene's, as an editor does that looks at a game's shadows from
    /// outside.
    anchor: ?Camera = .none;
} requires strength >= 0.0
    and strength <= 1.0
    and range > 0.0
    and start >= 0.0
    and depth >= 0.0
    and cascades >= 1
    and cascades <= CASCADES_MAX
    and map_size >= 256
    and map_size <= MAP_SIZE_MAX
// A texel is then an exact binary share of the map, so the snapped grid never drifts.
    and (map_size & (map_size - 1)) == 0;

/// One map's square volume.
pub const Cascade := struct {
    center: f32x3;
    /// Half its width.
    extent: f32;
    depth: f32;
    view_projection: f32x4x4;
};

/// The light's own axes. They turn smoothly with every light that shines down; a frame built on the world's up spins a
/// quarter turn when the sun crosses the zenith.
pub const LightBasis := struct {
    forward: f32x3;
    right: f32x3;
    up: f32x3;
};

pub const light_basis := fn(direction: f32x3) -> LightBasis {
    let forward := math.normalize_or(direction, math.normalize(DIRECTION_DEFAULT));
    let share := 1.0 / (1.0 - math.min(forward.y, LIGHT_UP_MAX));
    let across: f32x3 = .{ 1.0 - forward.x * forward.x * share, forward.x, -forward.x * forward.z * share };
    let right := math.normalize(across - forward * math.dot(across, forward));
    return .{ forward, right, up = math.cross(forward, right) };
};

pub const Cascade.create := fn(center: f32x3, extent: f32, depth: f32, light: *LightBasis) -> Cascade {
    // A sun has no place, so the eye backs off by half the depth and the whole volume lies in front of it.
    let eye := center - light.forward * (depth * 0.5);
    let near := math.min(0.01, depth * 0.01);
    let projection := math.orthographic_view(extent * 2.0, .{ aspect = 1.0, near, far = depth });
    return .{ center, extent, depth, view_projection = projection * math.look_at(eye, center, light.up) };
};

/// Distances along the view.
const Span := struct {
    near: f32;
    far: f32;
};

const slice_perspective := fn(whole: Span, cascade: u32, cascades: u32) -> Span {
    return .{ near = split(whole, cascade, cascades), far = split(whole, cascade + 1, cascades) };
};

const split := fn(whole: Span, place: u32, cascades: u32) -> f32 {
    let share := convert.exact(f32, place) / convert.exact(f32, cascades);
    let logarithmic := whole.near * math.pow(whole.far / whole.near, share);
    return math.lerp(math.lerp(whole.near, whole.far, share), logarithmic, SPLIT_LOGARITHMIC);
};

const Ball := struct {
    center: f32x3;
    radius: f32;
};

/// Around the cascade's slice of the view. A ball, not a box, so turning the camera moves it and never resizes it.
const slice_ball := fn(camera: *Camera, aspect: f32, shadows: *Shadows, cascade: u32) -> Ball {
    let forward := camera.basis().forward;
    let near := math.max(shadows.start, camera.near);
    return switch camera.lens {
        case .perspective(field_of_view): {
            let far := math.max(shadows.range, near * 1.001);
            let slice := slice_perspective(.{ near, far }, cascade, shadows.cascades);
            // How far a corner of the view leans out per unit of distance.
            let lean := math.sqrt(1.0 + aspect * aspect) * math.tan(field_of_view * 0.5);
            let lean_squared := lean * lean;
            let sum := slice.far + slice.near;
            let difference := slice.far - slice.near;
            if lean_squared * lean_squared >= difference / sum {
                // So wide that the far end's own circle holds the slice.
                Ball.{ center = camera.position + forward * slice.far, radius = slice.far * lean }
            } else {
                let squares := slice.far * slice.far + slice.near * slice.near;
                Ball.{
                    center = camera.position + forward * (0.5 * sum * (1.0 + lean_squared)),
                    radius = 0.5 * math.sqrt(
                        difference * difference
                            + 2.0 * squares * lean_squared
                            + sum * sum * lean_squared * lean_squared,
                    ),
                }
            }
        };
        case .orthographic(height): {
            let far := math.max(math.min(shadows.range, camera.far), near + 0.001);
            // A texel covers the same ground at every depth, so the slices are even.
            let slice := (far - near) / convert.exact(f32, shadows.cascades);
            let half: f32x3 = .{ height * aspect * 0.5, height * 0.5, slice * 0.5 };
            Ball.{
                center = camera.position + forward * (near + slice * (convert.exact(f32, cascade) + 0.5)),
                radius = math.length(half),
            }
        };
    };
};

/// Where the texels are counted from. It outlives a frame: under a still light it stays, and a light that turns turns
/// the grid about a point beside the camera, not about the world's origin far away, where every texel would jump.
pub const Grid := struct {
    origin: f32x3 = .{ 0, 0, 0 };
    direction: f32x3 = .{ 0, 0, 0 };
};

/// The cascade's volume for the scene's camera, or `shadows.anchor`.
pub const Grid.fit := fn(
    grid: *mut Grid,
    camera: *Camera,
    aspect: f32,
    direction: f32x3,
    shadows: *Shadows,
    cascade: u32,
) -> Cascade
requires cascade < shadows.cascades
{
    let light := light_basis(direction);
    let ball := if let .some(anchor) := &shadows.anchor {
        slice_ball(anchor, aspect, shadows, cascade)
    } else {
        slice_ball(camera, aspect, shadows, cascade)
    };
    let mut center := ball.center;
    let mut extent := ball.radius;
    if shadows.snaps {
        extent = math.exp2(math.ceil(math.log2(extent) * EXTENT_STEPS) / EXTENT_STEPS);
        let texel := extent * 2.0 / convert.exact(f32, shadows.map_size);
        let offset := center - grid.origin;
        let along_right := math.dot(offset, light.right);
        let along_up := math.dot(offset, light.up);
        center += light.right * (math.floor(along_right / texel) * texel - along_right);
        center += light.up * (math.floor(along_up / texel) * texel - along_up);
        if cascade == 0 and light.forward != grid.direction {
            grid.origin = center;
            grid.direction = light.forward;
        }
    }
    let depth := if shadows.depth > 0.0 { shadows.depth } else { extent * 4.0 };
    return Cascade.create(center, extent, depth, &light);
};
