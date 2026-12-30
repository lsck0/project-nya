//! The shader functions behind every 2D draw, and the program's own in their place.
scope shader;

const cameras := scope "engine/render2d/camera";
const convert := scope "std/convert";
const gpu := scope "engine/gpu";
const math := scope "std/math";
const meta := scope "std/meta";

/// The most a value for a program's shader may take.
pub const UNIFORM_BYTES_MAX: u64 = 128;

/// 24 bytes.
pub const Vertex := struct {
    /// In the camera's world, or in the target's pixels without one.
    position: f32x2;
    uv: f32x2;
    /// Red, green, blue and alpha from the lowest byte up, alpha multiplied in.
    color: u32;
    /// `kind_pack`.
    kind: u32;
};

/// What stands behind a vertex: a color alone, a picture, a letter's coverage, or its distance to the letter's edge.
pub const Kind := enum u32 {
    color;
    picture;
    coverage;
    distance;
};

/// The kind, the texture's place in the batch, and for a distance how much of its range one pixel crosses.
pub const kind_pack := fn(kind: Kind, slot: u32, smoothing: f32 = 0.0) -> u32 {
    return meta.enum_value(kind) | (slot << 4) | (convert.saturate(u32, gpu.saturate(smoothing) * 65535.0 + 0.5) << 16);
};

/// A straight color, 0 to 1 a channel, as a vertex holds it.
pub const color_pack := fn(color: f32x4) -> u32 {
    let alpha := gpu.saturate(color.w);
    let mut packed := convert.saturate(u32, alpha * 255.0 + 0.5) << 24;
    unroll for lane in u32.(0) .. 3 {
        packed |= convert.saturate(u32, gpu.saturate(color[lane]) * alpha * 255.0 + 0.5) << (8 * lane);
    }
    return packed;
};

const color_unpack := fn(packed: u32) -> f32x4 {
    return .{
        convert.round_nearest(f32, packed & 255) / 255.0,
        convert.round_nearest(f32, (packed >> 8) & 255) / 255.0,
        convert.round_nearest(f32, (packed >> 16) & 255) / 255.0,
        convert.round_nearest(f32, packed >> 24) / 255.0,
    };
};

/// From the world to the target.
@gpu.layout(.std140)
pub const Space := struct {
    transform: f32x4x4;
};

pub const Space.create := fn(view: *cameras.View, size: f32x2) -> Space {
    // Pixels from the top left to -1 to 1 from the bottom left, after the camera.
    let across := 2.0 / size.x;
    let up := -2.0 / size.y;
    return .{
        transform = .{
            .{ view.right.x * across, view.right.y * up, 0.0, 0.0 },
            .{ view.down.x * across, view.down.y * up, 0.0, 0.0 },
            .{ 0.0, 0.0, 1.0, 0.0 },
            .{ view.offset.x * across - 1.0, view.offset.y * up + 1.0, 0.0, 1.0 },
        },
    };
};

const place := fn(vertex: *Vertex, space: *Space) -> f32x4 {
    return space.transform * f32x4.{ vertex.position.x, vertex.position.y, 0.0, 1.0 };
};

/// What a program's fragment function is given.
pub const Varying := struct {
    /// The pixel in the target, from its top left.
    @gpu.position
    position: f32x4;
    /// The picture from its top left, 0 to 1.
    uv: f32x2;
    /// The tint, alpha multiplied in. `picture.sample(input.uv) * input.color` draws as without a shader.
    color: f32x4;
};

pub const Shaded := gpu.Shaded;

@shader(.vertex)
pub const varying_vertex := fn(vertex: Vertex, @gpu.uniform(0) space: *Space) -> Varying {
    return .{ position = place(&vertex, space), uv = vertex.uv, color = color_unpack(vertex.color) };
};

const BuiltInVarying := struct {
    @gpu.position
    position: f32x4;
    uv: f32x2;
    color: f32x4;
    kind: u32;
};

@shader(.vertex)
const built_in_vertex := fn(vertex: Vertex, @gpu.uniform(0) space: *Space) -> BuiltInVarying {
    return .{
        position = place(&vertex, space),
        uv = vertex.uv,
        color = color_unpack(vertex.color),
        kind = vertex.kind,
    };
};

/// Colors, pictures and letters in one shader, so an interface of all three is one draw.
@shader(.fragment)
const built_in_fragment := fn(
    input: BuiltInVarying,
    @gpu.sampler(0) first: gpu.Texture2D(f32x4),
    @gpu.sampler(1) second: gpu.Texture2D(f32x4),
    @gpu.sampler(2) third: gpu.Texture2D(f32x4),
    @gpu.sampler(3) fourth: gpu.Texture2D(f32x4),
) -> Shaded {
    // Taken before any branch, since a change can only be read where all four pixels of a block do the same. The
    // level is then chosen by hand, and only the texture the vertex names is read, and only for a kind that reads one.
    let across := gpu.ddx(input.uv);
    let down := gpu.ddy(input.uv);
    let kind := input.kind & 15;
    let mut texel: f32x4 = .{ 1.0, 1.0, 1.0, 1.0 };
    if kind != 0 {
        texel = switch (input.kind >> 4) & 3 {
            case 0: { first.sample_level(input.uv, texture_level(first.size(), across, down)) };
            case 1: { second.sample_level(input.uv, texture_level(second.size(), across, down)) };
            case 2: { third.sample_level(input.uv, texture_level(third.size(), across, down)) };
            case _: { fourth.sample_level(input.uv, texture_level(fourth.size(), across, down)) };
        };
    }
    return .{
        color = switch kind {
            case 0: { input.color };
            case 1: { texel * input.color };
            case 2: { input.color * texel.x };
            case _: {
                let smoothing := convert.round_nearest(f32, input.kind >> 16) / 65535.0;
                input.color * gpu.smoothstep(0.5 - smoothing, 0.5 + smoothing, texel.x)
            };
        },
    };
};

/// The level a sample reads at where the picture changes by `across` and `down` to the next pixel: the one the sampler
/// itself picks, which is 0 where the texture has no smaller ones.
const texture_level := fn(size: u32x2, across: f32x2, down: f32x2) -> f32 {
    let texels: f32x2 = .{ convert.round_nearest(f32, size.x), convert.round_nearest(f32, size.y) };
    let reach_across := across * texels;
    let reach_down := down * texels;
    let spread := math.max(math.dot(reach_across, reach_across), math.dot(reach_down, reach_down));
    return math.max(0.5 * math.log2(math.max(spread, 0.0000001)), 0.0);
};

/// Colors alone, for a batch with no texture: the pixel needs no sampler.
@shader(.fragment)
const built_in_color_fragment := fn(input: BuiltInVarying) -> Shaded {
    return .{ color = input.color };
};

pub const BUILT_IN := gpu.shaders(built_in_vertex, built_in_fragment);
pub const BUILT_IN_COLOR := gpu.shaders(built_in_vertex, built_in_color_fragment);

/// A fragment function of the program's, for `ImageOptions.shader` and its like, with the value it is given.
pub const Shader := struct {
    shaders: *gpu.Shaders;
    value: u8[UNIFORM_BYTES_MAX] = .{};
    value_count: u64 = 0;
    value_type: String = "";
};

/// Whether `$fragment` can stand in place of the built-in one: it reads the picture and at most one value.
const is_fitting := fn($joined: gpu.Shaders) -> b8 {
    let stage := &joined.fragment;
    return stage.samplers <= 1 and stage.uniform_buffers <= 1 and stage.storage_buffers == 0
        and stage.storage_textures == 0 and joined.targets == 1;
};

/// `render2d.shader(picture_fragment)`, `picture_fragment` being
/// `fn(input: render2d.Varying, @gpu.sampler(0) picture: gpu.Texture2D(f32x4)) -> render2d.Shaded`. A function that
/// asks for more than a draw gives does not compile.
pub const shader := fn($fragment: $F) -> Shader
requires is_fitting(gpu.shaders(varying_vertex, fragment))
    and gpu.shaders(varying_vertex, fragment).fragment.uniform_buffers == 0
{
    const SHADERS := gpu.shaders(varying_vertex, fragment);
    return .{ shaders = &SHADERS };
};

/// With a value for the function's `@gpu.uniform(0)`, of just its type.
pub const shader := fn($fragment: $F, value: *$T) -> Shader
requires is_fitting(gpu.shaders(varying_vertex, fragment))
    and gpu.shaders(varying_vertex, fragment).takes(.fragment, 0, T)
    and meta.type_info(T).size <= UNIFORM_BYTES_MAX
{
    const SHADERS := gpu.shaders(varying_vertex, fragment);
    let mut made: Shader = .{ shaders = &SHADERS, value_type = meta.type_info(T).name };
    for byte in meta.bytes(value) {
        made.value[made.value_count] = *byte;
        made.value_count += 1;
    }
    return made;
};

pub const Shader.uniform := fn(own: *Shader) -> gpu.Uniform {
    return .{ slot = 0, bytes = own.value[..own.value_count], type_name = own.value_type };
};

/// The shader that stands in `held`, by its address, which is good for as long as `held` stands there.
pub const Shader.address := fn(held: *?Shader) -> ?*Shader {
    return if let .some(own) := held { .some(own) } else { .none };
};

pub const Shader.value_is_same := fn(left: *Shader, right: *Shader) -> b8 {
    if left.value_count != right.value_count {
        return false;
    }
    for index in 0 .. left.value_count {
        if left.value[index] != right.value[index] {
            return false;
        }
    }
    return true;
};
