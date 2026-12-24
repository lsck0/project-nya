//! The last step of a frame: from the picture the program drew to the window's own encoding, and to a file.
scope output;

const arena := scope "std/arena";
const convert := scope "std/convert";
const devices := scope "engine/gpu/device";
const file := scope "std/file";
const graphics := scope "std/gpu";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const pipelines := scope "engine/gpu/pipeline";
const sdl := scope "sdl";
const shading := scope "engine/gpu/shading";
const tables := scope "engine/gpu/table";

const .{ Error } := tables;

/// A checked capture narrower than this is not judged: a sliver of sky is one color with everything drawn.
const JUDGED_SIDE_MIN: u32 = 16;

// A triangle over the whole target, for every pass that works on a picture.

pub const FullscreenVertex := struct {
    position: f32x2;
};

pub const FullscreenVarying := struct {
    @graphics.position
    position: f32x4;
    /// From the top left, 0 to 1.
    uv: f32x2;
};

pub const Shaded := struct {
    @graphics.target(0)
    color: f32x4;
};

/// The vertex function of every fullscreen pipeline: `gpu.shaders(gpu.fullscreen_vertex, blur_fragment)`.
@shader(.vertex)
pub const fullscreen_vertex := fn(vertex: FullscreenVertex) -> FullscreenVarying {
    return .{
        position = .{ vertex.position.x, vertex.position.y, 0.0, 1.0 },
        uv = .{ 0.5 + 0.5 * vertex.position.x, 0.5 - 0.5 * vertex.position.y },
    };
};

/// One triangle past the edges instead of two, whose shared edge would be shaded twice.
const FULLSCREEN: FullscreenVertex[3] = .{
    .{ position = .{ -1.0, -1.0 } },
    .{ position = .{ 3.0, -1.0 } },
    .{ position = .{ -1.0, 3.0 } },
};

/// The triangle's buffer, made at its first use.
pub const fullscreen_buffer := fn(device: *mut devices.Device) -> Result(devices.Buffer, Error) {
    if let .some(made) := device.fullscreen {
        return .value(made);
    }
    let made := device.buffer_from("fullscreen triangle", FULLSCREEN[..])!;
    device.fullscreen = .some(made);
    return .value(made);
};

// High dynamic range.

pub const Encoding := enum u32 {
    /// Linear light with sRGB's primaries, `paper_white_linear` being the white of a page.
    linear;
    /// HDR10: BT.2020 primaries through the PQ curve, in nits.
    perceptual;
};

@graphics.layout(.std140)
pub const OutputUniform := struct {
    encoding: u32 = 0;
    /// The brightest highlight, in multiples of the white of a page.
    peak: f32 = 1.0;
    /// The encoded value past which a color is a highlight.
    highlight: f32 = 1.0;
    paper_white_nits: f32 = 203.0;
    /// The white of a page in linear light, which is not 1 where the system counts from another white.
    paper_white_linear: f32 = 1.0;
    /// 1 where the picture's alpha tells the scene, 0, from what covers it.
    is_masked: u32 = 0;
};

const srgb_to_linear := fn(color: f32x3) -> f32x3 {
    let mut linear: f32x3 = .{};
    unroll for lane in 0 .. 3 {
        linear[lane] = if color[lane] <= 0.04045 {
            color[lane] / 12.92
        } else {
            math.pow((color[lane] + 0.055) / 1.055, 2.4)
        };
    }
    return linear;
};

const perceptual_encode := fn(nits: f32x3) -> f32x3 {
    let mut encoded: f32x3 = .{};
    unroll for lane in 0 .. 3 {
        let share := math.pow(shading.saturate(nits[lane] / 10000.0), 0.1593017578125);
        encoded[lane] = math.pow((0.8359375 + 18.8515625 * share) / (1.0 + 18.6875 * share), 78.84375);
    }
    return encoded;
};

/// The frame holds sRGB with white at 1, which decoded is what the compositor shows as the white of a page, so it comes
/// out as it does without high dynamic range. Only what the scene squeezed against white is lifted toward `peak`.
@shader(.fragment)
const output_fragment := fn(
    input: FullscreenVarying,
    @graphics.sampler(0) scene_picture: graphics.Texture2D(f32x4),
    @graphics.uniform(0) options: *OutputUniform,
) -> Shaded {
    let drawn := scene_picture.sample(input.uv);
    let color := shading.saturate(drawn.xyz);
    let scene_share := if options.is_masked == 1 { 1.0 - shading.saturate(drawn.w) } else { 1.0 };
    // By the brightest channel, so a lifted highlight keeps its hue.
    let brightest := math.max(color.x, math.max(color.y, color.z));
    let lift := math.lerp(1.0, options.peak, shading.smoothstep(options.highlight, 1.0, brightest) * scene_share);
    let light := srgb_to_linear(color) * lift;
    if options.encoding == 0 {
        let shown := light * options.paper_white_linear;
        return .{ color = .{ shown.x, shown.y, shown.z, 1.0 } };
    }
    let wide: f32x3 = .{
        math.dot(light, .{ 0.6274, 0.3293, 0.0433 }),
        math.dot(light, .{ 0.0691, 0.9195, 0.0114 }),
        math.dot(light, .{ 0.0164, 0.0880, 0.8956 }),
    };
    let encoded := perceptual_encode(wide * options.paper_white_nits);
    return .{ color = .{ encoded.x, encoded.y, encoded.z, 1.0 } };
};

pub const OUTPUT := pipelines.shaders(fullscreen_vertex, output_fragment);

/// Zero alpha over everything drawn so far, which marks it as the scene.
@shader(.fragment)
const mask_fragment := fn(_: FullscreenVarying) -> Shaded {
    return .{ color = .{ 0.0, 0.0, 0.0, 0.0 } };
};

pub const MASK := pipelines.shaders(fullscreen_vertex, mask_fragment);

// Captures.

/// A finished frame, RGBA8 rows from the top.
pub const Image := struct {
    width: u32 = 0;
    height: u32 = 0;
    pixels: Slice(*mut u8) = .{};
};

/// `raw` as RGBA8, `.none` for a format that is not 8 bits a channel.
pub const image_read := fn(
    memory: *mut arena.Arena,
    raw: Slice(*u8),
    size: u32x2,
    format: sdl.SDL_GPUTextureFormat,
) -> Result(?Image, Error) {
    let is_blue_first := format == sdl.SDL_GPU_TEXTUREFORMAT_B8G8R8A8_UNORM
        or format == sdl.SDL_GPU_TEXTUREFORMAT_B8G8R8A8_UNORM_SRGB;
    let is_red_first := format == sdl.SDL_GPU_TEXTUREFORMAT_R8G8B8A8_UNORM
        or format == sdl.SDL_GPU_TEXTUREFORMAT_R8G8B8A8_UNORM_SRGB;
    if not (is_blue_first or is_red_first) {
        return .value(.none);
    }
    let pixels := memory.push_slice(u8, raw.count)!;
    for pixel in 0 .. raw.count / 4 {
        let start := pixel * 4;
        pixels[start] = if is_blue_first { raw[start + 2] } else { raw[start] };
        pixels[start + 1] = raw[start + 1];
        pixels[start + 2] = if is_blue_first { raw[start] } else { raw[start + 2] };
        // What a window shows is opaque whatever its alpha says.
        pixels[start + 3] = 255;
    }
    return .value(.some(.{ width = size.x, height = size.y, pixels }));
};

/// Whether more than one color stands in the picture. One too narrow to judge passes.
pub const Image.is_drawn := fn(image: *Image) -> b8 {
    if image.width < JUDGED_SIDE_MIN or image.height < JUDGED_SIDE_MIN {
        return true;
    }
    for index in 4 .. image.pixels.count {
        if image.pixels[index] != image.pixels[index % 4] {
            return true;
        }
    }
    return false;
};

/// As a PNG file. A reader sees the old file or the whole new one.
pub const Image.write := fn(image: *Image, path: String) -> Result(void, tables.Refused) {
    let surface := sdl.SDL_CreateSurfaceFrom(
        convert.exact(s32, image.width),
        convert.exact(s32, image.height),
        sdl.SDL_PIXELFORMAT_RGBA32,
        .some(image.pixels.start),
        convert.exact(s32, image.width * 4),
    );
    let .some(picture) := surface else {
        return .error(tables.refused(.image_write));
    };
    defer sdl.SDL_DestroySurface(picture);
    let .some(stream) := sdl.SDL_IOFromDynamicMem() else {
        return .error(tables.refused(.image_write));
    };
    defer {
        _ = sdl.SDL_CloseIO(stream);
    }
    if not sdl.SDL_SavePNG_IO(picture, stream, false) {
        return .error(tables.refused(.image_write));
    }
    let properties := sdl.SDL_GetIOProperties(stream);
    let start := sdl.SDL_GetPointerProperty(properties, sdl.SDL_PROP_IOSTREAM_DYNAMIC_MEMORY_POINTER, .none);
    let .some(bytes) := meta.cast(u8, start) else {
        return .error(tables.refused(.image_write));
    };
    let size := tables.number(u64, sdl.SDL_GetIOSize(stream), .image_write, "the size of a picture's file")!;
    if let .error(failure) := file.write(path, .{ start = bytes, count = size }) {
        log.error("a capture was not written", .{ path, failure = f"{failure}" });
        return .error(.{ operation = .image_write, reason = f"{path}: {failure}" });
    }
};
