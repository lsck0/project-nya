//! Textures to draw into, made and given back as one, and kept from frame to frame for who asks in each.
scope target;

const .{ list, log, meta } := scope "std";
const engine_gpu := scope "engine/gpu";
const gpu := scope "std/gpu";
const sdl := scope "sdl";
const .{ Surface, TargetPoint } := scope "engine/render3d/shader";

const DRAWN_AND_READ := sdl.SDL_GPU_TEXTUREUSAGE_COLOR_TARGET | sdl.SDL_GPU_TEXTUREUSAGE_SAMPLER;

/// What a camera draws into to be looked at again, by glass, water and smoke as by the effects that come after:
/// colour over 1, then normals and the distance, 0 where nothing was drawn.
pub const SCENE_FORMATS: sdl.SDL_GPUTextureFormat[2] = .{
    sdl.SDL_GPU_TEXTUREFORMAT_R16G16B16A16_FLOAT,
    sdl.SDL_GPU_TEXTUREFORMAT_R16G16B16A16_FLOAT,
};

pub const TargetOptions := struct {
    formats: Slice(*sdl.SDL_GPUTextureFormat) = SCENE_FORMATS[..];
    /// A pixel's. Over 1, each colour has a second texture that keeps the picture made of them.
    samples: u32 = 1;
    has_depth: b8 = false;
    filter: engine_gpu.Filter = .linear;
} requires formats.count >= 1 and formats.count <= 4 and samples >= 1;

/// Give it back with `release`. The device may have fewer samples to give than it is asked for.
pub const create := fn(
    device: *mut engine_gpu.Device,
    name: String,
    size: u32x2,
    options: TargetOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(engine_gpu.Target, engine_gpu.Error)
requires size.x > 0 and size.y > 0
{
    let mut target: engine_gpu.Target = .{};
    defer(.error) release(device, &target);
    let mut samples := options.samples;
    for format in options.formats {
        samples = device.sample_count(*format, samples);
    }
    let mut wanted: engine_gpu.TextureOptions = .{
        name,
        width = size.x,
        height = size.y,
        usage = DRAWN_AND_READ,
        sampler = .{ filter = options.filter },
    };
    for format in options.formats {
        wanted.format = *format;
        let picture := device.texture_create(wanted, site)!;
        // `requires` lets no more formats in than there is room for.
        if samples == 1 {
            _ = target.colors.push(picture);
            continue;
        }
        _ = target.resolves.push(picture);
        let mut drawn := wanted;
        drawn.samples = samples;
        drawn.usage = sdl.SDL_GPU_TEXTUREUSAGE_COLOR_TARGET;
        _ = target.colors.push(device.texture_create(drawn, site)!);
    }
    if options.has_depth {
        wanted.format = device.depth_format(samples);
        wanted.samples = samples;
        wanted.usage = sdl.SDL_GPU_TEXTUREUSAGE_DEPTH_STENCIL_TARGET;
        target.depth = .some(device.texture_create(wanted, site)!);
    }
    return .value(target);
};

/// What can be read of a target once something else is drawn into.
pub const pictures := fn(target: *engine_gpu.Target) -> Slice(*engine_gpu.Texture) {
    return if target.resolves.count > 0 { target.resolves.view() } else { target.colors.view() };
};

pub const release := fn(device: *mut engine_gpu.Device, target: *engine_gpu.Target) {
    for color in &target.colors {
        device.texture_release(*color);
    }
    for picture in &target.resolves {
        device.texture_release(*picture);
    }
    if let .some(depth) := target.depth {
        device.texture_release(depth);
    }
};

// KEPT WHILE ONE ASKS

/// How often one asks before a device that refused is asked again: about two seconds of frames.
const ASKS_BETWEEN: u32 = 120;

/// What was refused may be there later, once memory is free again. Asked in each frame it would cost each frame.
pub const Refusal := struct {
    is_set: b8 = false;
    waits: u32 = 0;
};

/// Whether to ask the device this time.
pub const Refusal.is_due := fn(refusal: *mut Refusal) -> b8 {
    if refusal.waits == 0 {
        return true;
    }
    refusal.waits -= 1;
    return false;
};

/// True for the first of a row, the one to log.
pub const Refusal.set := fn(refusal: *mut Refusal) -> b8 {
    let is_first := not refusal.is_set;
    *refusal = .{ is_set = true, waits = ASKS_BETWEEN };
    return is_first;
};

/// A target that stays as long as the same one is asked for.
pub const Kept := struct {
    /// `.none` before it is asked for, and while the device refuses it.
    target: ?engine_gpu.Target = .none;
    size: u32x2 = .{ 0, 0 };
    samples: u32 = 0;
    has_depth: b8 = false;
    filter: engine_gpu.Filter = .linear;
    formats: list.Fixed(sdl.SDL_GPUTextureFormat, 4) = .{};
    refusal: Refusal = .{};
    /// How often its textures came or went.
    changes: u32 = 0;
    /// Whoever keeps several writes here when it was last asked for.
    used: u64 = 0;
};

pub const Kept.is_of := fn(kept: *Kept, size: u32x2, options: *TargetOptions) -> b8 {
    return kept.size == size
        and kept.samples == options.samples
        and kept.has_depth == options.has_depth
        and kept.filter == options.filter
        and kept.formats.view() == options.formats;
};

/// The one there is, or a new one where another was asked for before. `.none`, and one line in the log, where the device
/// refuses it.
pub const Kept.fit := fn(
    kept: *mut Kept,
    device: *mut engine_gpu.Device,
    name: String,
    size: u32x2,
    options: TargetOptions,
) -> ?*engine_gpu.Target
requires size.x > 0 and size.y > 0
{
    if not kept.is_of(size, &options) {
        kept.drop(device);
        kept.size = size;
        kept.samples = options.samples;
        kept.has_depth = options.has_depth;
        kept.filter = options.filter;
        for format in options.formats {
            // `requires` lets no more formats in than there is room for.
            _ = kept.formats.push(*format);
        }
    }
    if kept.target is .none and kept.refusal.is_due() {
        switch create(device, name, size, options) {
            case .value(target): {
                kept.target = .some(target);
                kept.refusal = .{};
                kept.changes += 1;
            };
            case .error(failure): {
                if kept.refusal.set() {
                    log.error(
                        "a target was refused, so a 3d scene is drawn without it",
                        .{ target = name, width = size.x, height = size.y, failure = f"{failure}" },
                    );
                }
            };
        }
    }
    return if let .some(target) := &kept.target { .some(target) } else { .none };
};

/// Gives the textures back. The next `fit` asks anew.
pub const Kept.drop := fn(kept: *mut Kept, device: *mut engine_gpu.Device) {
    let mut changes := kept.changes;
    if let .some(target) := &kept.target {
        release(device, target);
        changes += 1;
    }
    *kept = .{ changes, used = kept.used };
};

/// Both textures of a scene as they are.
@shader(.fragment)
pub const copy_fragment := fn(
    point: TargetPoint,
    @gpu.sampler(0) color: gpu.Texture2D(f32x4),
    @gpu.sampler(1) normal_and_distance: gpu.Texture2D(f32x4),
) -> Surface {
    // A texture's rows run down, a target's up.
    let at: f32x2 = .{ point.uv.x, 1.0 - point.uv.y };
    return .{ color = color.sample_level(at, 0.0), normal_and_distance = normal_and_distance.sample_level(at, 0.0) };
};
