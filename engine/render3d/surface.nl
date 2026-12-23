//! The shaders every solid thing is drawn with: triangles made this frame, copies of a mesh, meshes on a skeleton, and
//! what each of them writes into a shadow map.
//!
//! A copy is a `u32` that steps once an instance and names a row of a table, so one table serves every pass and a pass
//! uploads only the numbers of what it sees.
scope surface;

const .{ convert, gpu, math } := scope "std";
const .{ Vertex } := scope "engine/asset";
const .{ Cell, Lamp } := scope "engine/render3d/light";
const .{ Surface } := scope "engine/render3d/shader";
const .{ saturate, unmultiplied } := scope "engine/gpu";
const .{ Base, GroundCell, Shading, shade, shadow, surface, weathered } := scope "engine/render3d/shading";

/// A `Vertex` and the copy it belongs to, from a second buffer: `gpu.instanced_shaders` holds the fields against both.
pub const CopyVertex := struct {
    position: f32x3;
    normal: f32x3;
    color: f32x4;
    uv: f32x2;
    copy: u32;
};

pub const SkinnedCopyVertex := struct {
    position: f32x3;
    normal: f32x3;
    color: f32x4;
    uv: f32x2;
    bones: u32;
    weights: u32;
    copy: u32;
};

@gpu.layout(.std430)
pub const Copy := struct {
    model: f32x4x4 = f32x4x4.identity;
    tint: f32x4 = .{ 1, 1, 1, 1 };
};

/// One skeleton posed. Its bones, from their rest place into the world, start at `first_bone` of the bones' table.
@gpu.layout(.std430)
pub const Pose := struct {
    tint: f32x4 = .{ 1, 1, 1, 1 };
    first_bone: u32;
};

/// What a pass sees through.
@gpu.layout(.std140)
pub const Projection := struct {
    view_projection: f32x4x4;
    /// Added to the depth a shadow map records. A leaf's front and back are one sheet, which shades itself without it.
    bias: f32 = 0.0;
};

pub const SHEET_BIAS: f32 = 0.0008;

/// Alpha below it is a hole in a cutout.
pub const CUTOUT_ALPHA: f32 = 0.5;

pub const Point := struct {
    @gpu.position position: f32x4;
    normal: f32x3;
    color: f32x4;
    world: f32x3;
    uv: f32x2;
};

pub const ShadowPoint := struct {
    @gpu.position position: f32x4;
    depth: f32;
    uv: f32x2;
};

pub const shadow_point := fn(projection: *Projection, world: f32x3, uv: f32x2) -> ShadowPoint {
    let position := projection.view_projection * f32x4.{ world, 1 };
    return .{ position, depth = position.z / position.w + projection.bias, uv };
};

// WHERE A VERTEX IS

/// Turned and stretched, never moved, and of length 1 again. Exact for a mesh scaled evenly.
const direction_turned := fn(model: *f32x4x4, direction: f32x3) -> f32x3 {
    return math.normalize((*model * f32x4.{ direction, 0 }).xyz);
};

const Skinned := struct {
    position: f32x3;
    normal: f32x3;
};

/// One of the four numbers in `SkinnedVertex.bones` or `weights`.
pub const byte_of := fn(word: u32, index: u32) -> u32 {
    return (word >> (index * 8)) & 0xFF;
};

const skinned := fn(vertex: *SkinnedCopyVertex, first_bone: u32, bones: Slice(*f32x4x4)) -> Skinned {
    let mut position: f32x3 = .{ 0, 0, 0 };
    let mut normal: f32x3 = .{ 0, 0, 0 };
    for index in u32.(0) .. 4 {
        let weight := convert.exact(f32, byte_of(vertex.weights, index)) / 255.0;
        if weight > 0.0 {
            let bone := &bones[first_bone + byte_of(vertex.bones, index)];
            position += (*bone * f32x4.{ vertex.position, 1 }).xyz * weight;
            normal += (*bone * f32x4.{ vertex.normal, 0 }).xyz * weight;
        }
    }
    return .{ position, normal = math.normalize(normal) };
};

@shader(.vertex)
pub const plain_vertex := fn(vertex: Vertex, @gpu.uniform(0) projection: *Projection) -> Point {
    return .{
        position = projection.view_projection * f32x4.{ vertex.position, 1 },
        normal = vertex.normal,
        color = vertex.color,
        world = vertex.position,
        uv = vertex.uv,
    };
};

@shader(.vertex)
pub const copy_vertex := fn(
    vertex: CopyVertex,
    @gpu.uniform(0) projection: *Projection,
    @gpu.storage(0) copies: Slice(*Copy),
) -> Point {
    let copy := &copies[vertex.copy];
    let world := (copy.model * f32x4.{ vertex.position, 1 }).xyz;
    return .{
        position = projection.view_projection * f32x4.{ world, 1 },
        normal = direction_turned(&copy.model, vertex.normal),
        color = vertex.color * copy.tint,
        world,
        uv = vertex.uv,
    };
};

@shader(.vertex)
pub const skinned_vertex := fn(
    vertex: SkinnedCopyVertex,
    @gpu.uniform(0) projection: *Projection,
    @gpu.storage(0) poses: Slice(*Pose),
    @gpu.storage(1) bones: Slice(*f32x4x4),
) -> Point {
    let pose := &poses[vertex.copy];
    let moved := skinned(&vertex, pose.first_bone, bones);
    return .{
        position = projection.view_projection * f32x4.{ moved.position, 1 },
        normal = moved.normal,
        color = vertex.color * pose.tint,
        world = moved.position,
        uv = vertex.uv,
    };
};

@shader(.vertex)
pub const plain_shadow_vertex := fn(vertex: Vertex, @gpu.uniform(0) projection: *Projection) -> ShadowPoint {
    return shadow_point(projection, vertex.position, vertex.uv);
};

@shader(.vertex)
pub const copy_shadow_vertex := fn(
    vertex: CopyVertex,
    @gpu.uniform(0) projection: *Projection,
    @gpu.storage(0) copies: Slice(*Copy),
) -> ShadowPoint {
    let world := copies[vertex.copy].model * f32x4.{ vertex.position, 1 };
    return shadow_point(projection, world.xyz, vertex.uv);
};

@shader(.vertex)
pub const skinned_shadow_vertex := fn(
    vertex: SkinnedCopyVertex,
    @gpu.uniform(0) projection: *Projection,
    @gpu.storage(0) poses: Slice(*Pose),
    @gpu.storage(1) bones: Slice(*f32x4x4),
) -> ShadowPoint {
    return shadow_point(projection, skinned(&vertex, poses[vertex.copy].first_bone, bones).position, vertex.uv);
};

// WHAT COLOUR A PIXEL IS

/// Every entry below binds the same slots, so a program's own takes over the renderer's by the same parameters: the
/// shading, the lamps' cells, the lamps, the ground, the shadow maps, then its own textures.
@shader(.fragment)
pub const plain_fragment := fn(
    point: Point,
    @gpu.uniform(0) shading: *Shading,
    @gpu.storage(0) cells: Slice(*Cell),
    @gpu.storage(1) lamps: Slice(*Lamp),
    @gpu.storage(2) ground: Slice(*GroundCell),
    @gpu.sampler(0) shadow_map: gpu.Texture2D(f32),
) -> Surface {
    return lit(&point, point.color, shading, cells, lamps, ground, shadow_map);
};

/// A surface the weather lies on, with every light on it.
pub const lit := fn(
    point: *Point,
    color: f32x4,
    shading: *Shading,
    cells: Slice(*Cell),
    lamps: Slice(*Lamp),
    ground: Slice(*GroundCell),
    shadow_map: gpu.Texture2D(f32),
) -> Surface {
    let normal := math.normalize(point.normal);
    let sunlight := shadow(shading, shadow_map, point.world, normal);
    let dry: Base = .{ color = color.xyz, normal, gloss = shading.highlight };
    let base := weathered(shading, ground, dry, point.world);
    let light := shade(shading, cells, lamps, base, point.world, sunlight);
    return surface(shading, light, color.w, normal, point.world);
};

/// A picture holds its colours with the alpha multiplied in, and light falls on them without it.
const straight := fn(texel: f32x4) -> f32x4 {
    return .{ unmultiplied(texel), texel.w };
};

@shader(.fragment)
pub const textured_fragment := fn(
    point: Point,
    @gpu.uniform(0) shading: *Shading,
    @gpu.storage(0) cells: Slice(*Cell),
    @gpu.storage(1) lamps: Slice(*Lamp),
    @gpu.storage(2) ground: Slice(*GroundCell),
    @gpu.sampler(0) shadow_map: gpu.Texture2D(f32),
    @gpu.sampler(1) albedo: gpu.Texture2D(f32x4),
) -> Surface {
    return lit(&point, point.color * straight(albedo.sample(point.uv)), shading, cells, lamps, ground, shadow_map);
};

@shader(.fragment)
pub const cutout_fragment := fn(
    point: Point,
    @gpu.uniform(0) shading: *Shading,
    @gpu.storage(0) cells: Slice(*Cell),
    @gpu.storage(1) lamps: Slice(*Lamp),
    @gpu.storage(2) ground: Slice(*GroundCell),
    @gpu.sampler(0) shadow_map: gpu.Texture2D(f32),
    @gpu.sampler(1) albedo: gpu.Texture2D(f32x4),
) -> Surface {
    let texel := albedo.sample(point.uv);
    if texel.w < CUTOUT_ALPHA {
        gpu.discard();
    }
    let color: f32x4 = .{ point.color.xyz * unmultiplied(texel), point.color.w };
    return lit(&point, color, shading, cells, lamps, ground, shadow_map);
};

/// A decal: a texture laid over what is there, cut half way through its alpha and a pixel soft, so it stays crisp at any
/// size. Its grid's normals shorten to 0 where the ground ended, which cuts it there.
@shader(.fragment)
pub const decal_fragment := fn(
    point: Point,
    @gpu.uniform(0) shading: *Shading,
    @gpu.storage(0) cells: Slice(*Cell),
    @gpu.storage(1) lamps: Slice(*Lamp),
    @gpu.storage(2) ground: Slice(*GroundCell),
    @gpu.sampler(0) shadow_map: gpu.Texture2D(f32),
    @gpu.sampler(1) albedo: gpu.Texture2D(f32x4),
) -> Surface {
    let texel := albedo.sample(point.uv);
    let shape := math.min(texel.w, math.length(point.normal));
    let cover := saturate((shape - 0.5) / math.max(gpu.fwidth(shape), 1e-4) + 0.5);
    if cover <= 0.0 {
        gpu.discard();
    }
    let color: f32x4 = .{ point.color.xyz * unmultiplied(texel), point.color.w * cover };
    return lit(&point, color, shading, cells, lamps, ground, shadow_map);
};

@gpu.layout(.std140)
pub const Glass := struct {
    /// One pixel of the scene behind, as a share of it.
    texel: f32x2;
    refraction: f32;
    blur: f32;
};

/// The most the view through glass moves and blurs, as a share of the target.
const GLASS_OFFSET: f32 = 0.06;
const GLASS_BLUR: f32 = 0.02;

const BLUR_TAPS: f32x2[13] = .{
    .{ 0, 0 },
    .{ 1, 0 },
    .{ -1, 0 },
    .{ 0, 1 },
    .{ 0, -1 },
    .{ 0.7, 0.7 },
    .{ -0.7, 0.7 },
    .{ 0.7, -0.7 },
    .{ -0.7, -0.7 },
    .{ 2, 0 },
    .{ -2, 0 },
    .{ 0, 2 },
    .{ 0, -2 },
};

const seen_through := fn(glass: *Glass, scene: gpu.Texture2D(f32x4), at: f32x2, normal: f32x3) -> f32x3 {
    let inside := glass.texel ..= 1.0 - glass.texel;
    let middle := math.clamp(at + normal.xy * (glass.refraction * GLASS_OFFSET), inside);
    let radius := glass.blur * GLASS_BLUR;
    if radius <= 0.0 {
        return scene.sample(middle).xyz;
    }
    let mut sum: f32x3 = .{ 0, 0, 0 };
    for tap in 0 .. 13 {
        sum += scene.sample(math.clamp(middle + BLUR_TAPS[tap] * radius, inside)).xyz;
    }
    return sum / 13.0;
};

/// What stands behind it, bent and tinted by the alpha, with the light on its own surface added.
@shader(.fragment)
pub const glass_fragment := fn(
    point: Point,
    @gpu.uniform(0) shading: *Shading,
    @gpu.uniform(1) glass: *Glass,
    @gpu.storage(0) cells: Slice(*Cell),
    @gpu.storage(1) lamps: Slice(*Lamp),
    @gpu.sampler(0) shadow_map: gpu.Texture2D(f32),
    @gpu.sampler(1) scene: gpu.Texture2D(f32x4),
) -> Surface {
    let normal := math.normalize(point.normal);
    let behind := seen_through(glass, scene, point.position.xy * glass.texel, normal);
    let tinted := math.lerp(behind, behind * point.color.xyz, point.color.w);
    let sunlight := shadow(shading, shadow_map, point.world, normal);
    let base: Base = .{ color = point.color.xyz, normal, gloss = shading.highlight };
    let light := shade(shading, cells, lamps, base, point.world, sunlight);
    let added := math.max(light - point.color.xyz * shading.ambient, f32x3.{ 0, 0, 0 });
    return surface(shading, tinted + added, 1.0, normal, point.world);
};

/// A shadow map holds the depth the sun saw first, in its red.
@shader(.fragment)
pub const shadow_fragment := fn(point: ShadowPoint) -> @gpu.target(0) f32x4 {
    return .{ point.depth, 0, 0, 1 };
};

@shader(.fragment)
pub const shadow_cutout_fragment := fn(
    point: ShadowPoint,
    @gpu.sampler(0) albedo: gpu.Texture2D(f32x4),
) -> @gpu.target(0) f32x4 {
    if albedo.sample(point.uv).w < CUTOUT_ALPHA {
        gpu.discard();
    }
    return .{ point.depth, 0, 0, 1 };
};
