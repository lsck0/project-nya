//! Triangles that stay on the GPU, to be drawn many times.
scope mesh;

const .{ handle, math, slice } := scope "std";
const asset := scope "engine/asset";
const gpu := scope "engine/gpu";
const .{ Lamp } := scope "engine/render3d/light";
const .{ Material } := scope "engine/render3d/shading";
const .{ Bounds } := asset;

/// A run of a mesh's vertices that is drawn in one look.
pub const MeshPart := struct {
    first: u32 = 0;
    count: u32;
    /// What it is painted with, times its vertices' colour. One that still loads is waited for, not drawn plain.
    texture: ?gpu.Texture = .none;
    /// Its own surface; `.none` wears what the draw says.
    material: ?Material = .none;
    /// Where light from it comes from, and in which colour, where `material` glows.
    center: f32x3 = .{ 0, 0, 0 };
    color: f32x3 = .{ 1, 1, 1 };
};

pub const Kind := enum u8 {
    /// Of `Vertex`.
    solid;
    /// Of `SkinnedVertex`, drawn with `Scene.skinned`.
    skinned;
};

pub const Mesh := struct {
    name: String;
    kind: Kind;
    vertices: gpu.Buffer;
    count: u32;
    /// The maker's, who keeps them as long as the mesh. Empty for a mesh that is one part, `whole`; `runs` gives
    /// either.
    parts: Slice(*MeshPart) = .{};
    whole: MeshPart;
    bounds: Bounds;
    /// The least a palette for `Scene.skinned` holds. 0 for a solid one.
    bones: u32 = 0;
    /// The buffer is a loaded model's, which gives it back itself, `Renderer.model`.
    is_borrowed: b8 = false;
};

/// What is drawn of it, one part after the other.
pub const Mesh.runs := fn(mesh: *Mesh) -> Slice(*MeshPart) {
    return if mesh.parts.count > 0 { mesh.parts } else { slice.of_one(&mesh.whole) };
};

pub const Handle := handle.Handle(Mesh);

/// A part of a loaded model, with the texture and the surface its file gave it.
pub const MeshPart.loaded := fn(model: *asset.Mesh, part: *asset.Part) -> MeshPart {
    return .{
        first = part.first,
        count = part.count,
        texture = if let .some(number) := part.texture { model.textures[number].texture } else { .none },
        material = if let .some(style) := &part.style {
            .some(
                .{
                    highlight = math.clamp(style.highlight, 0.0 ..= 1.0),
                    softness = math.clamp(style.softness, 0.0 ..= 1.0),
                    glow = math.max(style.glow, 0.0),
                },
            )
        } else {
            .none
        },
        center = part.center,
        color = part.color.xyz,
    };
};

/// Whether every number of it is one. A thing whose place is none cannot be drawn, and turning by it would trap.
pub const is_placed := fn(placed: *math.Transform) -> b8 {
    return math.is_finite(placed.position) and math.is_finite(placed.rotation.lanes) and math.is_finite(placed.scale);
};

/// World units a glowing part of a mesh at scale 1 lights around it.
const GLOW_RANGE: f32 = 4.0;

/// Light from a part that glows, for a mesh drawn at `placed`: `Scene.lamp` takes it. `.none` for one that does not,
/// or that is scaled to nothing.
pub const MeshPart.lamp := fn(part: *MeshPart, placed: math.Transform, tint: f32x3 = .{ 1, 1, 1 }) -> ?Lamp
requires is_placed(&placed)
{
    let material := part.material?;
    if material.glow <= 0.0 {
        return .none;
    }
    let scale := math.abs(placed.scale);
    let range := GLOW_RANGE * math.max(scale.x, math.max(scale.y, scale.z));
    if range <= 0.0 {
        return .none;
    }
    return .some(
        .{ position = placed.point(part.center), range, color = part.color * tint, intensity = material.glow },
    );
};
