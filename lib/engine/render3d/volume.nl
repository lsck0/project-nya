//! A box of coloured air: smoke, dust, a cloud one can walk into. Its cells are a colour and how much of what is behind
//! one cell's width of it is hidden, so a simulation's grid is drawn as it is.
//!
//! What is solid hides the air behind it and ends a ray inside of it. With the eye inside this needs a target that can
//! be read, as `render3d.Stage` and `render3d.target.create` make; on another one the air then lies over everything.
scope volume;

const .{ convert, gpu, math, meta } := scope "std";
const .{ View } := scope "engine/render3d/camera";
const .{ fraction } := scope "engine/render3d/shader";
const .{ saturate } := scope "engine/gpu";
const .{ Projection } := scope "engine/render3d/surface";

pub const CELLS_MAX: u32 = 64 * 128 * 64;
/// The most samples a pixel takes, and how many it takes in a cell while they last.
const STEPS_MAX: f32 = 160.0;
const STEPS_PER_CELL: f32 = 2.0;

pub const Volume := struct {
    /// The low corner and the whole size, in world units.
    origin: f32x3;
    size: f32x3;
    cells: u32x3;
    /// x fastest, then y, then z. Over 1 a cell glows into the bloom.
    colors: Slice(*f32x4);
    /// A number the program changes whenever `colors` change and keeps while they do not, so a volume that stands still
    /// is not converted and sent to the GPU again. 0 for colours that are sent every frame. Two volumes of one run of
    /// frames need not differ in it: the renderer also tells them by where their colours lie.
    generation: u32 = 0;
    // A NaN passes: `Scene.volume` leaves it out.
} requires not (size.x <= 0.0)
    and not (size.y <= 0.0)
    and not (size.z <= 0.0)
    and colors.count == convert.exact(u64, cells.x) * convert.exact(u64, cells.y) * convert.exact(u64, cells.z)
    and colors.count > 0
    and colors.count <= convert.exact(u64, CELLS_MAX);

/// Whether the eye is in it, or so near that the near plane cuts its front open.
pub const Volume.is_entered := fn(volume: *Volume, view: *View) -> b8 {
    let camera := &view.camera;
    switch camera.lens {
        case .perspective(_): {
            let nearest := math.clamp(camera.position, volume.origin ..= volume.origin + volume.size);
            let tangent := camera.tangent();
            let corner := camera.near * math.sqrt(1.0 + tangent * tangent * (1.0 + view.aspect * view.aspect));
            return math.distance(nearest, camera.position) <= corner;
        };
        case .orthographic(_): {
            // The near plane may be as wide as the world, so it counts wherever it cuts the box.
            let half := volume.size * 0.5;
            let along := math.dot(volume.origin + half - camera.position, view.basis.forward);
            return math.abs(along - camera.near) <= math.dot(half, math.abs(view.basis.forward));
        };
    }
};

@gpu.layout(.std140)
pub const March := struct {
    origin: f32x3;
    /// World units between two samples.
    step: f32;
    size: f32x3;
    steps: f32;
    eye: f32x3;
    /// The width a cell's alpha hides over.
    cell: f32;
    /// Which way every ray runs under an orthographic lens.
    forward: f32x3;
    is_orthographic: f32;
    /// One pixel, as a share of the target.
    texel: f32x2;
    has_distance: f32 = 0.0;
};

pub const March.create := fn(volume: *Volume, view: *View) -> March {
    let cells := volume.cells;
    let widths := volume.size
        / f32x3.{ convert.exact(f32, cells.x), convert.exact(f32, cells.y), convert.exact(f32, cells.z) };
    let cell := math.min(math.min(widths.x, widths.y), widths.z);
    let step := cell / STEPS_PER_CELL;
    return .{
        origin = volume.origin,
        step,
        size = volume.size,
        steps = math.min(math.ceil(math.length(volume.size) / step) + 1.0, STEPS_MAX),
        eye = view.camera.position,
        cell,
        forward = view.basis.forward,
        is_orthographic = switch view.camera.lens {
            case .perspective(_): { 0.0 };
            case .orthographic(_): { 1.0 };
        },
        texel = 1.0 / view.size,
    };
};

/// A corner of the box, 0 or 1 a lane.
pub const BoxVertex := struct {
    corner: f32x3;
};

/// The box's twelve triangles, seen from outside.
pub const BOX: BoxVertex[36] = box_triangles();

const box_triangles := fn() -> BoxVertex[36] {
    const CORNERS: u32[36] = .{
        0,
        2,
        3,
        0,
        3,
        1,
        4,
        5,
        7,
        4,
        7,
        6,
        0,
        4,
        6,
        0,
        6,
        2,
        1,
        3,
        7,
        1,
        7,
        5,
        0,
        1,
        5,
        0,
        5,
        4,
        2,
        6,
        7,
        2,
        7,
        3,
    };
    let mut triangles := meta.zero(BoxVertex[36]);
    for index in 0 .. 36 {
        let corner := CORNERS[index];
        triangles[index].corner = .{
            convert.exact(f32, corner & 1),
            convert.exact(f32, (corner >> 1) & 1),
            convert.exact(f32, corner >> 2),
        };
    }
    return triangles;
};

pub const BoxPoint := struct {
    @gpu.position position: f32x4;
    world: f32x3;
};

@shader(.vertex)
pub const volume_vertex := fn(
    vertex: BoxVertex,
    @gpu.uniform(0) projection: *Projection,
    @gpu.uniform(1) march: *March,
) -> BoxPoint {
    let world := march.origin + vertex.corner * march.size;
    return .{ position = projection.view_projection * f32x4.{ world, 1 }, world };
};

/// Interleaved gradient noise: it breaks the steps' rings into grain the eye reads over.
///
/// The C engine starts the march this share of a step into the box and never counts what lies before it, so smoke about
/// a step deep came out half as dense and grainy. Here every step counts whole and the noise only says where in it the
/// cell is read, so thin smoke is denser than in the C engine and as dense as its cells say.
const jitter := fn(pixel: f32x2) -> f32 {
    return fraction(52.9829189 * fraction(math.dot(pixel, f32x2.{ 0.06711056, 0.00583715 })));
};

/// Where a ray enters the box, 0 where it starts inside, and where it leaves it.
const crossing := fn(march: *March, start: f32x3, direction: f32x3) -> f32x2 {
    let mut enters: f32 = 0.0;
    let mut leaves: f32 = f32.maximum;
    for axis in 0 .. 3 {
        let heading := direction[axis];
        if math.abs(heading) > 1e-6 {
            let low := (march.origin[axis] - start[axis]) / heading;
            let high := low + march.size[axis] / heading;
            enters = math.max(enters, math.min(low, high));
            leaves = math.min(leaves, math.max(low, high));
        }
    }
    return .{ enters, leaves };
};

@shader(.fragment)
pub const volume_fragment := fn(
    point: BoxPoint,
    @gpu.uniform(0) march: *March,
    @gpu.sampler(0) cells: gpu.Texture3D(f32x4),
    @gpu.sampler(1) distances: gpu.Texture2D(f32x4),
) -> @gpu.target(0) f32x4 {
    let is_parallel := march.is_orthographic > 0.0;
    let direction := if is_parallel { march.forward } else { math.normalize(point.world - march.eye) };
    // From the eye, or its plane where rays are parallel, so either side of the box gives the same ray.
    let start := if is_parallel {
        point.world - direction * math.dot(point.world - march.eye, direction)
    } else {
        march.eye
    };
    let mut span := crossing(march, start, direction);
    if march.has_distance > 0.0 {
        // What stands inside the box ends the ray.
        let scene := distances.sample_level(point.position.xy * march.texel, 0.0).w;
        if scene > 0.0 {
            // Counted from the eye, which a parallel ray passes at a distance.
            let aside := math.distance(start, march.eye);
            span.y = math.min(span.y, math.sqrt(math.max(scene * scene - aside * aside, 0.0)));
        }
    }
    let way := math.max(span.y - span.x, 0.0);
    let entry := start + direction * span.x;
    let step := math.max(march.step, way / march.steps);
    let mut light: f32x3 = .{ 0, 0, 0 };
    let mut let_through: f32 = 1.0;
    let mut along: f32 = 0.0;
    let within := jitter(point.position.xy);
    for _ in 0 .. convert.truncate(u32, math.min(math.ceil(way / step), march.steps)) {
        let width := math.max(math.min(step, way - along), 0.0);
        let place := entry + direction * (along + width * within);
        let cell := cells.sample_level((place - march.origin) / march.size, 0.0);
        let hidden := 1.0 - math.pow(saturate(1.0 - cell.w), width / march.cell);
        light += cell.xyz * (let_through * hidden);
        let_through *= 1.0 - hidden;
        if let_through < 0.01 {
            break;
        }
        along += step;
    }
    let cover := 1.0 - let_through;
    if cover <= 0.001 {
        gpu.discard();
    }
    return .{ light, cover };
};
