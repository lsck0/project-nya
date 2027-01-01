//! The device and what it owns: textures, buffers, samplers, pipelines and the memory they take. Each stands in
//! `context.live` with its name, the place that made it and its numbers, and is reached by a handle, so one that was
//! released traps where it is used instead of drawing whatever came after it.
scope device;

const app := scope "engine/app";
const arena := scope "std/arena";
const build := scope "std/build";
const convert := scope "std/convert";
const error := scope "std/error";
const handle := scope "std/handle";
const hot := scope "std/hot";
const image := scope "sdl_image";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const pipelines := scope "engine/gpu/pipeline";
const raw := scope "std/os/raw";
const records := scope "engine/gpu/record";
const screens := scope "engine/gpu/screen";
const sdl := scope "sdl";
const storage := scope "std/memory";
const tables := scope "engine/gpu/table";
const text := scope "std/text";
const timing := scope "engine/gpu/times";
const reports := scope "engine/gpu/traps";
const validation := scope "engine/gpu/validation";
const window := scope "engine/window";

const .{ Error, Label, Refused } := tables;
const .{ ComputePipelineEntry, ComputeShader, PipelineEntry, PipelineOptions, Shaders, TargetShape } := pipelines;

pub const Texture := handle.Handle(TextureEntry);
pub const Buffer := handle.Handle(BufferEntry);
pub const Pipeline := handle.Handle(PipelineEntry);
pub const ComputePipeline := handle.Handle(ComputePipelineEntry);

/// The first staging buffer. It doubles until the largest upload fits.
const STAGING_BYTES_FIRST: u32 = 1048576;

/// Every format may be copied from an offset of this multiple.
const STAGING_ALIGNMENT: u32 = 16;

/// The largest single upload, past which SDL's 32 bits for a size end.
const UPLOAD_BYTES_MAX: u64 = 2147483648;

/// A frame's memory is held for as many frames as are in flight, `DeviceOptions.frames_in_flight`, and its own.
const FRAMES_HELD_MAX: u64 = 4;

const TEXTURE_BYTES: u64 = 0;
const BUFFER_BYTES: u64 = 1;
const TRANSFER_BYTES: u64 = 2;
const CREATED: u64 = 3;
const RELEASED: u64 = 4;
const RETIRED: u64 = 5;
const UPLOADED: u64 = 6;
const SHADERS_REFUSED: u64 = 7;
pub const UNTIMED: u64 = 8;
const UNFRAMED: u64 = 9;

const DEVICE := live.Kind.{
    name = "gpu device",
    numbers = .{
        .{ name = "textures", unit = .bytes },
        .{ name = "buffers", unit = .bytes },
        .{ name = "transfer", unit = .bytes },
        .{ name = "created" },
        .{ name = "released" },
        .{ name = "waiting for release" },
        .{ name = "uploaded", unit = .bytes },
        .{ name = "shaders refused" },
        .{ name = "submissions not timed" },
        .{ name = "held without a frame", unit = .bytes },
    },
};

const TEXTURE := live.Kind.{
    name = "gpu texture",
    numbers = .{
        .{ name = "size", unit = .bytes },
        .{ name = "width" },
        .{ name = "height" },
        .{ name = "levels" },
        .{ name = "samples" },
        .{ name = "version" },
    },
    states = .{ "reserved", "ready", "failed" },
};

const BUFFER := live.Kind.{
    name = "gpu buffer",
    numbers = .{ .{ name = "size", unit = .bytes }, .{ name = "elements" } },
};

const PIPELINE := live.Kind.{
    name = "gpu pipeline",
    numbers = .{ .{ name = "variants" }, .{ name = "draws", measured_only = true } },
};

const COMPUTE_PIPELINE := live.Kind.{
    name = "gpu compute pipeline",
    numbers = .{ .{ name = "dispatches", measured_only = true } },
};

pub const DeviceOptions := struct {
    /// Turns on Vulkan's validation layer and SDL's own checks. `NYA_GPU_DEBUG=1` in the environment does as well.
    validates: b8 = build.mode == .debug;
    /// 1 to 3. More seldom waits for the GPU and shows the player's input later.
    frames_in_flight: u32 = 2;
    prefers_low_power: b8 = false;
    /// SDL takes memory back only as a frame of a window is submitted. Once this much was uploaded or released since
    /// the last one, as while every window is minimized or before the first is drawn, the device waits for the GPU
    /// instead. So does a program that draws, where more than this comes between two of its frames: one long wait for
    /// each time this much is loaded. Uploads inside a frame never wait.
    unframed_bytes_max: u64 = 67108864;
} requires frames_in_flight >= 1 and frames_in_flight <= 3;

pub const Filter := enum u8 {
    linear;
    nearest;
};

pub const Address := enum u8 {
    clamp;
    repeat;
    mirror;
};

pub const SamplerOptions := struct {
    filter: Filter = .linear;
    address: Address = .clamp;
    /// Between mip levels.
    level_filter: Filter = .linear;
    /// For a shadow map: the sample is the share of texels for which it holds.
    compare: ?sdl.SDL_GPUCompareOp = .none;
    /// 0 is off.
    anisotropy: f32 = 0.0;
};

const compare_is_same := fn(left: ?sdl.SDL_GPUCompareOp, right: ?sdl.SDL_GPUCompareOp) -> b8 {
    return switch left {
        case .some(comparison): { if let .some(other) := right { comparison == other } else { false } };
        case .none: { right is .none };
    };
};

pub const SamplerOptions.is_same := fn(left: *SamplerOptions, right: *SamplerOptions) -> b8 {
    let compares := compare_is_same(left.compare, right.compare);
    return compares and left.filter == right.filter and left.address == right.address
        and left.level_filter == right.level_filter and left.anisotropy == right.anisotropy;
};

const SamplerEntry := struct {
    options: SamplerOptions;
    raw: ?*mut sdl.SDL_GPUSampler;
    /// SDL refused it, which the log has said. It is asked again once `REFUSED_FRAMES` frames went by.
    is_refused: b8 = false;
    /// `Device.frames` when SDL was asked last.
    asked_at: u64 = 0;
};

pub const TextureState := enum u8 {
    /// Its pixels are on their way. Drawing it draws nothing.
    reserved;
    ready;
    /// They will not come, and `failure` says why.
    failed;
};

pub const TextureEntry := struct {
    /// `.none` until it is ready, and always without a device.
    raw: ?*mut sdl.SDL_GPUTexture = .none;
    name: Label = .{};
    purpose: Label = .{};
    failure: Label = .{};
    width: u32 = 0;
    height: u32 = 0;
    /// Layers, or the depth of a 3D texture.
    layers: u32 = 1;
    levels: u32 = 1;
    samples: u32 = 1;
    format: sdl.SDL_GPUTextureFormat = sdl.SDL_GPU_TEXTUREFORMAT_INVALID;
    usage: sdl.SDL_GPUTextureUsageFlags = 0;
    /// How a draw samples it that states nothing else.
    sampler: SamplerOptions = .{};
    state: TextureState = .reserved;
    bytes: u64 = 0;
    /// One more each time other pixels came behind the handle.
    version: u32 = 0;
    /// False for one the program made with SDL itself, which it releases itself.
    is_owned: b8 = true;
    object: live.Object = .{};
};

pub const TextureOptions := struct {
    /// What lists, RenderDoc and messages call it.
    name: String = "";
    width: u32;
    height: u32;
    /// Layers, or the depth of a 3D texture.
    layers: u32 = 1;
    levels: u32 = 1;
    samples: u32 = 1;
    format: sdl.SDL_GPUTextureFormat = sdl.SDL_GPU_TEXTUREFORMAT_R8G8B8A8_UNORM;
    kind: sdl.SDL_GPUTextureType = sdl.SDL_GPU_TEXTURETYPE_2D;
    usage: sdl.SDL_GPUTextureUsageFlags = sdl.SDL_GPU_TEXTUREUSAGE_SAMPLER;
    sampler: SamplerOptions = .{};
};

pub const Alpha := enum u8 {
    /// As image files have it, a color beside its alpha. It is multiplied in before the upload.
    straight;
    /// Multiplied in already.
    premultiplied;
};

pub const ImageOptions := struct {
    sampler: SamplerOptions = .{};
    /// Every smaller level as well, for a picture drawn much smaller than it is.
    has_levels: b8 = false;
    alpha: Alpha = .straight;
};

pub const BufferEntry := struct {
    raw: ?*mut sdl.SDL_GPUBuffer = .none;
    name: Label = .{};
    purpose: Label = .{};
    size: u32 = 0;
    usage: sdl.SDL_GPUBufferUsageFlags = 0;
    /// What `buffer_from` put in and how many, empty and 0 for one made by its size.
    element: String = "";
    count: u32 = 0;
    object: live.Object = .{};
};

pub const BufferOptions := struct {
    name: String = "";
    size: u32;
    usage: sdl.SDL_GPUBufferUsageFlags = sdl.SDL_GPU_BUFFERUSAGE_VERTEX;
};

const Retired := union {
    texture: *mut sdl.SDL_GPUTexture;
    buffer: *mut sdl.SDL_GPUBuffer;
    transfer: *mut sdl.SDL_GPUTransferBuffer;
};

/// Every upload's way to the GPU. What it was filled with stays until the GPU has read it: a fill that no longer fits
/// takes fresh memory from SDL instead of waiting.
const Staging := struct {
    raw: ?*mut sdl.SDL_GPUTransferBuffer = .none;
    size: u32 = 0;
    used: u32 = 0;
    /// How often fresh memory was needed, in this frame and the ones that may be in flight.
    started: u32[FRAMES_HELD_MAX] = .{};
    turn: u64 = 0;
    /// The memories SDL keeps for it, which it uses again and gives back only with the buffer.
    copies: u32 = 0;
    /// Of smaller buffers before it, until SDL has let go of them.
    replaced_bytes: u64 = 0;
};

/// Shaders no pipeline could be made of.
const ShaderRefusal := struct {
    shaders: *Shaders;
    /// Of the code that was refused. A patch changes it, and then it is worth another try.
    key: u64;
    operation: tables.Operation;
    /// SDL's words, cut where a `Label` ends, which is enough for a line of the log and takes no memory of the arena.
    reason: Label;
};

pub const Memory := struct {
    texture_bytes: u64 = 0;
    buffer_bytes: u64 = 0;
    /// All memory uploads and downloads take, with what SDL still holds of it. An estimate: it takes the frames in
    /// flight for one window's, so with several windows it can be too low.
    transfer_bytes: u64 = 0;
    /// Uploaded or released since a frame was submitted, `DeviceOptions.unframed_bytes_max`.
    unframed_bytes: u64 = 0;
    textures: u64 = 0;
    buffers: u64 = 0;
    /// Everything ever made. A steady frame adds nothing to it.
    created: u64 = 0;
    released: u64 = 0;
    /// Released by the program and still held for an open frame.
    waiting: u64 = 0;
    uploads: u64 = 0;
    uploaded_bytes: u64 = 0;
};

pub const Device := struct {
    /// SDL's device, for whatever this module does not do. `.none` in a headless run.
    raw: ?*mut sdl.SDL_GPUDevice = .none;
    /// Nothing waits for the GPU any more, and what is released is given back to SDL as ever.
    is_lost: b8 = false;
    memory: *mut arena.Arena;
    options: DeviceOptions = .{};
    /// Whether SDL is told the names of textures and buffers and the sections of a frame, `Device.open`.
    has_names: b8 = false;
    driver: Label = .{};
    textures: handle.Pool(TextureEntry);
    buffers: handle.Pool(BufferEntry);
    pipelines: handle.Pool(PipelineEntry);
    compute_pipelines: handle.Pool(ComputePipelineEntry);
    shader_refusals: list.DynamicArray(ShaderRefusal);
    samplers: list.DynamicArray(SamplerEntry);
    /// The entry of `samplers` that `Device.sampler` found last, tried first since draws repeat their options.
    sampler_last: u64 = 0;
    /// `hot.revision()` when `shaders_refresh` walked the pipelines last.
    shaders_revision: u32 = 0;
    screens: list.DynamicArray(*mut screens.Screen);
    staging: Staging = .{};
    /// `output.fullscreen_buffer`.
    fullscreen: ?Buffer = .none;
    retired: list.DynamicArray(Retired);
    /// Nothing is released while one is open, since it may still name it.
    frames_open: u32 = 0;
    /// Submitted so far, of all windows.
    frames: u64 = 0;
    purpose: Label = .{};
    numbers: Memory = .{};
    record: records.Record = .{};
    times: timing.Times = .{};
    /// Where compute shaders say that they trapped, `engine/gpu/traps`.
    trap_places: list.DynamicArray(reports.Place);
    /// Places for traps that are zeroed already, ahead of the dispatches that take them.
    trap_ready: list.DynamicArray(reports.Place);
    trap_reports: list.DynamicArray(reports.Report);
    trap_submissions: list.DynamicArray(reports.Submission);
    trap_submission: u64 = 0;
    validation: validation.Validation = .{};
    object: live.Object = .{};
};

/// The program's device, which stands in `context.gpu.device` until `close`. `memory` lives as long as it.
pub const Device.open := fn(
    memory: *mut arena.Arena,
    options: DeviceOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(*mut Device, Error) {
    let mut chosen := options;
    if let .some(wish) := context.environment.variable("NYA_GPU_DEBUG") {
        chosen.validates = chosen.validates or wish == "1";
    }
    // Only a validation layer or a capture tool reads the names, so SDL is told them where one may.
    let has_names := chosen.validates or context.environment.variable("ENABLE_VULKAN_RENDERDOC_CAPTURE") is .some(_);
    let mut checks := validation.Validation.{};
    if chosen.validates {
        checks = validation.begin(memory);
    }
    let before := context.clock.elapsed();
    let table := &mut context.gpu.table;
    let request := tables.DeviceRequest.{
        validates = chosen.validates,
        prefers_low_power = chosen.prefers_low_power,
        frames_in_flight = chosen.frames_in_flight,
    };
    let raw := switch table.device_open(request) {
        case .value(opened): { opened };
        case .error(refusal): {
            open_failure_explain(&refusal);
            return .error(refusal);
        };
    };
    defer(.error) {
        if let .some(gpu) := raw {
            sdl.SDL_DestroyGPUDevice(gpu);
        }
    }
    let device := memory.push_uninitialized(Device, 1)!.start;
    *device = .{
        raw,
        memory,
        options = chosen,
        has_names,
        driver = driver_read(raw),
        textures = handle.Pool(TextureEntry).create(.{ memory = .some(memory), name = "gpu textures" }),
        buffers = handle.Pool(BufferEntry).create(.{ memory = .some(memory), name = "gpu buffers" }),
        pipelines = handle.Pool(PipelineEntry).create(.{ memory = .some(memory), name = "gpu pipelines" }),
        compute_pipelines = handle.Pool(ComputePipelineEntry).create(
            .{ memory = .some(memory), name = "gpu compute pipelines" },
        ),
        shader_refusals = list.DynamicArray(ShaderRefusal).create(memory),
        samplers = list.DynamicArray(SamplerEntry).create(memory),
        screens = list.DynamicArray(*mut screens.Screen).create(memory),
        retired = list.DynamicArray(Retired).create(memory),
        trap_places = list.DynamicArray(reports.Place).create(memory),
        trap_ready = list.DynamicArray(reports.Place).create(memory),
        trap_reports = list.DynamicArray(reports.Report).create(memory),
        trap_submissions = list.DynamicArray(reports.Submission).create(memory),
        validation = checks,
    };
    device.object = context.live.open(&DEVICE, device.driver.text(), site);
    context.gpu.device = .some(device);
    log.info(
        "gpu device open",
        .{ driver = device.driver.text(), validates = chosen.validates, took = context.clock.elapsed() - before },
    );
    return .value(device);
};

/// Under Wayland RenderDoc's layer refuses every surface, and all SDL says is that no driver would do.
const open_failure_explain := fn(refusal: *Refused) {
    let environment := context.environment;
    let captures := environment.variable("ENABLE_VULKAN_RENDERDOC_CAPTURE") is .some(_)
        or environment.variable("RENDERDOC_CAPTUREOPTS") is .some(_);
    if captures and environment.variable("WAYLAND_DISPLAY") is .some(_) {
        log.error(
            "no GPU device: RenderDoc cannot capture under Wayland, so start with SDL_VIDEO_DRIVER=x11",
            .{ reason = refusal.reason },
        );
    } else {
        log.error("no GPU device", .{ reason = refusal.reason });
    }
};

const driver_read := fn(raw: ?*mut sdl.SDL_GPUDevice) -> Label {
    let .some(gpu) := raw else {
        return Label.of("headless");
    };
    let backend := sdl_words(sdl.SDL_GetGPUDeviceDriver(gpu));
    let properties := sdl.SDL_GetGPUDeviceProperties(gpu);
    let name := sdl_words(sdl.SDL_GetStringProperty(properties, sdl.SDL_PROP_GPU_DEVICE_NAME_STRING, .none));
    return Label.of(f"{backend}, {name}");
};

const sdl_words := fn(pointer: ?*u8) -> String {
    let .some(start) := pointer else {
        return "unknown";
    };
    return switch text.from_c(start) {
        case .value(words): { words };
        case .error(_): { "not UTF-8" };
    };
};

/// Waits for the GPU, then releases everything the device made, what the program forgot included.
#resource.Release
pub const Device.close := fn(device: *mut Device, site: meta.Location = meta.caller()) {
    if let .error(refusal) := device.idle_wait() and not refusal.is_lost {
        log.warn("the GPU did not come to rest", .{ reason = refusal.reason });
    }
    while device.screens.items.count > 0 limit none {
        device.screens[device.screens.items.count - 1].close();
    }
    timing.end(device);
    reports.close(device);
    // A frame a crash left open does not come back for them.
    device.frames_open = 0;
    device.retired_release();
    for (_, entry) in device.textures.walk() {
        context.live.close(entry.object, site);
        if entry.is_owned and let .some(raw) := entry.raw {
            device.release_now(.texture(raw));
        }
    }
    for (_, entry) in device.buffers.walk() {
        context.live.close(entry.object, site);
        if let .some(raw) := entry.raw {
            device.release_now(.buffer(raw));
        }
    }
    for (_, entry) in device.pipelines.walk() {
        context.live.close(entry.object, site);
        entry.raw_release(device.raw);
    }
    for (_, entry) in device.compute_pipelines.walk() {
        context.live.close(entry.object, site);
        if let .some(gpu) := device.raw and let .some(raw) := entry.raw {
            sdl.SDL_ReleaseGPUComputePipeline(gpu, raw);
        }
    }
    if let .some(raw) := device.staging.raw {
        device.release_now(.transfer(raw));
    }
    device.textures.destroy();
    device.buffers.destroy();
    device.pipelines.destroy();
    device.compute_pipelines.destroy();
    if let .some(gpu) := device.raw {
        for sampler in device.samplers.items {
            if let .some(raw) := sampler.raw {
                sdl.SDL_ReleaseGPUSampler(gpu, raw);
            }
        }
        sdl.SDL_DestroyGPUDevice(gpu);
    }
    device.raw = .none;
    // What the layer says of the destruction too.
    _ = device.validation_read();
    context.live.close(device.object, site);
    if let .some(current) := context.gpu.device and meta.same(current, device) {
        context.gpu.device = .none;
    }
};

// What may find the device lost.

/// Hears every refusal of the calls below, so that a loss is told once, wherever it showed.
pub const Device.refused := fn(device: *mut Device, refusal: Refused) -> Refused {
    if refusal.is_lost and not device.is_lost {
        device.is_lost = true;
        context.live.failed(device.object, refusal.reason);
        app.device_lost(f"{refusal.operation}: {refusal.reason}");
    }
    return refusal;
};

const lost := fn(operation: tables.Operation) -> Refused {
    return .{ operation, reason = "the device is lost", is_lost = true };
};

pub const Device.commands_acquire := fn(device: *mut Device) -> Result(?*mut sdl.SDL_GPUCommandBuffer, Refused) {
    if device.is_lost {
        return .error(lost(.commands_acquire));
    }
    let table := &mut context.gpu.table;
    return switch table.commands_acquire(device.raw) {
        case .value(commands): { .value(commands) };
        case .error(refusal): { .error(device.refused(refusal)) };
    };
};

pub const Device.swapchain_acquire := fn(
    device: *mut Device,
    commands: ?*mut sdl.SDL_GPUCommandBuffer,
    view: *window.Window,
) -> Result(tables.Swapchain, Refused) {
    let table := &mut context.gpu.table;
    return switch table.swapchain_acquire(commands, view.raw) {
        case .value(taken): { .value(taken) };
        case .error(refusal): { .error(device.refused(refusal)) };
    };
};

/// On a lost device too, since a command buffer ends in no other way.
pub const Device.submit := fn(
    device: *mut Device,
    commands: ?*mut sdl.SDL_GPUCommandBuffer,
    fenced: b8 = false,
) -> Result(?*mut sdl.SDL_GPUFence, Refused) {
    let table := &mut context.gpu.table;
    return switch table.submit(commands, fenced) {
        case .value(fence): { .value(fence) };
        case .error(refusal): { .error(device.refused(refusal)) };
    };
};

pub const Device.fence_wait := fn(device: *mut Device, fence: ?*mut sdl.SDL_GPUFence) -> Result(void, Refused) {
    if device.is_lost {
        return .error(lost(.fence_wait));
    }
    let table := &mut context.gpu.table;
    if let .error(refusal) := table.fence_wait(device.raw, fence) {
        return .error(device.refused(refusal));
    }
};

pub const Device.idle_wait := fn(device: *mut Device) -> Result(void, Refused) {
    if device.is_lost {
        return .error(lost(.idle_wait));
    }
    let table := &mut context.gpu.table;
    if let .error(refusal) := table.idle_wait(device.raw) {
        return .error(device.refused(refusal));
    }
    device.staging.started = .{};
    device.reclaimed();
};

/// A frame that had a window's texture was submitted, after which SDL takes back what the GPU is done with.
pub const Device.frame_submitted := fn(device: *mut Device) {
    device.frames += 1;
    let staging := &mut device.staging;
    staging.turn = (staging.turn + 1) % (u64.(device.options.frames_in_flight) + 1);
    staging.started[staging.turn] = 0;
    device.reclaimed();
};

const Device.reclaimed := fn(device: *mut Device) {
    device.numbers.unframed_bytes = 0;
    // A buffer the open frame may still name is not released yet.
    if device.retired.items.count == 0 {
        device.numbers.transfer_bytes -= device.staging.replaced_bytes;
        device.staging.replaced_bytes = 0;
    }
    device.numbers_show();
};

/// Whether `bytes` more are too many to hold until a frame of a window is submitted. An open frame is soon.
const Device.unframed_is_full := fn(device: *Device, bytes: u64) -> b8 {
    return device.frames_open == 0 and not device.is_lost
        and device.numbers.unframed_bytes + bytes > device.options.unframed_bytes_max;
};

/// Counts what SDL holds until the next frame of a window is submitted, and waits for the GPU where that is too much.
const Device.unframed_add := fn(device: *mut Device, bytes: u64) {
    let is_full := device.unframed_is_full(bytes);
    device.numbers.unframed_bytes += bytes;
    context.live.set(device.object, UNFRAMED, device.numbers.unframed_bytes);
    if not is_full {
        return;
    }
    // Before the wait, which is when SDL takes it back.
    device.staging_drop();
    if let .error(refusal) := device.idle_wait() and not refusal.is_lost {
        log.warn("the GPU did not come to rest, so what was uploaded stays", .{ reason = refusal.reason });
        // Tried again after as much once more, and not at every upload.
        device.numbers.unframed_bytes = 0;
    }
};

/// SDL gives back what a burst of uploads took only with the buffer. The next upload makes another.
const Device.staging_drop := fn(device: *mut Device) {
    let staging := &mut device.staging;
    if let .some(raw) := staging.raw {
        device.retire(.transfer(raw));
    }
    *staging = .{ turn = staging.turn, replaced_bytes = staging.replaced_bytes + u64.(staging.size) * staging.copies };
};

pub const Device.is_headless := fn(device: *Device) -> b8 {
    return device.raw is .none;
};

/// Whether 2D textures of `format` may be used so. A headless device says yes to all.
pub const Device.supports := fn(
    device: *Device,
    format: sdl.SDL_GPUTextureFormat,
    usage: sdl.SDL_GPUTextureUsageFlags,
) -> b8 {
    let .some(gpu) := device.raw else {
        return true;
    };
    return sdl.SDL_GPUTextureSupportsFormat(gpu, format, sdl.SDL_GPU_TEXTURETYPE_2D, usage);
};

/// Every effect written as a compute shader writes a texture, which some drivers cannot.
pub const Device.supports_compute := fn(device: *Device) -> b8 {
    return device.supports(sdl.SDL_GPU_TEXTUREFORMAT_R8G8B8A8_UNORM, sdl.SDL_GPU_TEXTUREUSAGE_COMPUTE_STORAGE_WRITE);
};

/// The most samples at or below `wanted` the device draws `format` with.
pub const Device.sample_count := fn(device: *Device, format: sdl.SDL_GPUTextureFormat, wanted: u32) -> u32 {
    let mut samples: u32 = if wanted >= 8 { 8 } else if wanted >= 4 { 4 } else if wanted >= 2 { 2 } else { 1 };
    let .some(gpu) := device.raw else {
        return samples;
    };
    while samples > 1 limit iterations 3 {
        if sdl.SDL_GPUTextureSupportsSampleCount(gpu, format, pipelines.sample_count_raw(samples)) {
            break;
        }
        samples /= 2;
    }
    return samples;
};

/// 24 bits with a stencil where the device draws it at `samples`, else 32 bits of depth alone.
pub const Device.depth_format := fn(device: *Device, samples: u32) -> sdl.SDL_GPUTextureFormat {
    let packed := sdl.SDL_GPU_TEXTUREFORMAT_D24_UNORM_S8_UINT;
    let is_drawn := device.supports(packed, sdl.SDL_GPU_TEXTUREUSAGE_DEPTH_STENCIL_TARGET)
        and device.sample_count(packed, samples) == samples;
    return if is_drawn { packed } else { sdl.SDL_GPU_TEXTUREFORMAT_D32_FLOAT };
};

// Memory.

/// What everything on the device takes now.
pub const Device.memory_read := fn(device: *Device) -> Memory {
    let mut numbers := device.numbers;
    numbers.textures = device.textures.count;
    numbers.buffers = device.buffers.count;
    numbers.waiting = device.retired.items.count;
    return numbers;
};

/// The bytes of all textures and buffers made while `purpose` was set, as "shadows" or "text".
pub const Device.memory_of := fn(device: *mut Device, purpose: String) -> u64 {
    let mut bytes: u64 = 0;
    for (_, entry) in device.textures.walk() {
        bytes += if entry.purpose.text() == purpose { entry.bytes } else { 0 };
    }
    for (_, entry) in device.buffers.walk() {
        bytes += if entry.purpose.text() == purpose { entry.size } else { 0 };
    }
    return bytes;
};

/// What is made from here on belongs to `purpose`. Returns the one before, to be put back.
pub const Device.purpose_set := fn(device: *mut Device, purpose: Label) -> Label {
    let before := device.purpose;
    device.purpose = purpose;
    return before;
};

/// Puts the device's numbers in the list, which is for whoever looks at it: once a frame and where the retired are
/// released, and not at each texture, buffer or upload made or released. `memory_read` has them exact at any time.
const Device.numbers_show := fn(device: *mut Device) {
    context.live.set(device.object, TEXTURE_BYTES, device.numbers.texture_bytes);
    context.live.set(device.object, BUFFER_BYTES, device.numbers.buffer_bytes);
    context.live.set(device.object, CREATED, device.numbers.created);
    context.live.set(device.object, RELEASED, device.numbers.released);
    context.live.set(device.object, RETIRED, device.retired.items.count);
    context.live.set(device.object, UPLOADED, device.numbers.uploaded_bytes);
    context.live.set(device.object, TRANSFER_BYTES, device.numbers.transfer_bytes);
    context.live.set(device.object, UNFRAMED, device.numbers.unframed_bytes);
};

const Device.retire := fn(device: *mut Device, retired: Retired) {
    if device.frames_open == 0 {
        device.release_now(retired);
        return;
    }
    if device.retired.push(retired) is .error(_) {
        log.error("no memory to hold a release back, so it happens inside the frame", .{});
        device.release_now(retired);
    }
};

const Device.release_now := fn(device: *mut Device, retired: Retired) {
    device.numbers.released += 1;
    let .some(gpu) := device.raw else {
        return;
    };
    switch retired {
        case .texture(raw): { sdl.SDL_ReleaseGPUTexture(gpu, raw); };
        case .buffer(raw): { sdl.SDL_ReleaseGPUBuffer(gpu, raw); };
        case .transfer(raw): { sdl.SDL_ReleaseGPUTransferBuffer(gpu, raw); };
    }
};

/// Oldest first, and only once no frame is open.
pub const Device.retired_release := fn(device: *mut Device) {
    if device.frames_open > 0 {
        return;
    }
    for index in 0 .. device.retired.items.count {
        device.release_now(device.retired[index]);
    }
    device.retired.clear();
    device.numbers_show();
};

// Samplers.

/// SDL's sampler for `options`, one for each distinct options, kept until the device closes. In place of a refused one
/// it gives another that compares alike, since a picture sampled in another way is better than none. `.none` without a
/// device, and where there is no other: SDL crashes on a binding without a sampler, so then nothing may be drawn with
/// it. A refused one is asked of SDL again after `REFUSED_FRAMES` frames, not at every use.
pub const Device.sampler := fn(device: *mut Device, options: SamplerOptions) -> ?*mut sdl.SDL_GPUSampler {
    if device.sampler_last < device.samplers.items.count {
        let latest := &device.samplers[device.sampler_last];
        if not latest.is_refused and latest.options.is_same(&options) {
            return latest.raw;
        }
    }
    let mut known: ?u64 = .none;
    for index in 0 .. device.samplers.items.count {
        let kept := &device.samplers[index];
        if kept.options.is_same(&options) {
            if not kept.is_refused {
                device.sampler_last = index;
                return kept.raw;
            }
            known = .some(index);
        }
    }
    if let .some(index) := known {
        if device.frames - device.samplers[index].asked_at < tables.REFUSED_FRAMES {
            return device.sampler_alike(options.compare);
        }
    }
    let address := switch options.address {
        case .clamp: { sdl.SDL_GPU_SAMPLERADDRESSMODE_CLAMP_TO_EDGE };
        case .repeat: { sdl.SDL_GPU_SAMPLERADDRESSMODE_REPEAT };
        case .mirror: { sdl.SDL_GPU_SAMPLERADDRESSMODE_MIRRORED_REPEAT };
    };
    let filter := filter_raw(options.filter);
    let mut information := meta.zero(sdl.SDL_GPUSamplerCreateInfo);
    information.min_filter = filter;
    information.mag_filter = filter;
    information.mipmap_mode = switch options.level_filter {
        case .linear: { sdl.SDL_GPU_SAMPLERMIPMAPMODE_LINEAR };
        case .nearest: { sdl.SDL_GPU_SAMPLERMIPMAPMODE_NEAREST };
    };
    information.address_mode_u = address;
    information.address_mode_v = address;
    information.address_mode_w = address;
    information.max_lod = 1000.0;
    information.enable_anisotropy = options.anisotropy > 0.0;
    information.max_anisotropy = c_float.(options.anisotropy);
    if let .some(comparison) := options.compare {
        information.enable_compare = true;
        information.compare_op = comparison;
    }
    let table := &mut context.gpu.table;
    let mut entry := SamplerEntry.{ options, raw = .none, asked_at = device.frames };
    switch table.sampler_create(device.raw, &information) {
        case .value(made): { entry.raw = made; };
        case .error(refusal): {
            entry.is_refused = true;
            if known is .none {
                log.error(
                    "a sampler was refused, so one that compares alike is used if there is one",
                    .{ reason = refusal.reason },
                );
            }
        };
    }
    if let .some(index) := known {
        device.samplers[index] = entry;
    } else if device.samplers.push(entry) is .error(_) {
        log.error("no memory to keep a sampler", .{});
    }
    if not entry.is_refused {
        return entry.raw;
    }
    return device.sampler_alike(options.compare);
};

/// A sampler that exists and compares as `compare` does, `.none` where there is none.
const Device.sampler_alike := fn(device: *Device, compare: ?sdl.SDL_GPUCompareOp) -> ?*mut sdl.SDL_GPUSampler {
    for other in device.samplers.items {
        if other.raw is .some(_) and compare_is_same(other.options.compare, compare) {
            return other.raw;
        }
    }
    return .none;
};

pub const filter_raw := fn(filter: Filter) -> sdl.SDL_GPUFilter {
    return switch filter {
        case .linear: { sdl.SDL_GPU_FILTER_LINEAR };
        case .nearest: { sdl.SDL_GPU_FILTER_NEAREST };
    };
};

// Textures.

/// Every level, layer and sample.
pub const texture_bytes := fn(options: *TextureOptions) -> u64 {
    let mut bytes: u64 = 0;
    for level in 0 .. math.max(options.levels, 1) {
        // A 3D texture's depth halves with each level, layers do not.
        let depth := if options.kind == sdl.SDL_GPU_TEXTURETYPE_3D { options.layers >> level } else { options.layers };
        bytes += sdl.SDL_CalculateGPUTextureFormatSize(
            options.format,
            math.max(options.width >> level, 1),
            math.max(options.height >> level, 1),
            math.max(depth, 1),
        );
    }
    return bytes * math.max(options.samples, 1);
};

/// Its pixels are whatever the memory held until something writes them.
pub const Device.texture_create := fn(
    device: *mut Device,
    options: TextureOptions,
    site: meta.Location = meta.caller(),
) -> Result(Texture, Error) {
    let made := device.texture_reserve(options.name, site)!;
    if let .error(failure) := device.texture_fill(made, options) {
        device.texture_release(made);
        return .error(failure);
    }
    return .value(made);
};

/// A handle whose pixels are still on their way. A draw may name it and draws nothing until `texture_fill`, or what
/// stands for a missing picture after `texture_fail`.
pub const Device.texture_reserve := fn(
    device: *mut Device,
    name: String,
    site: meta.Location = meta.caller(),
) -> Result(Texture, Error) {
    let object := context.live.open(&TEXTURE, name, site);
    let entry := TextureEntry.{ name = Label.of(name), purpose = device.purpose, object };
    return switch device.textures.insert(entry, site) {
        case .value(made): { .value(made) };
        case .error(full): {
            context.live.close(object);
            .error(full)
        };
    };
};

/// Puts a texture of `options` behind the handle in place of what was there, whose pixels the open frames still see.
/// Every holder of the handle draws the new one from then on.
pub const Device.texture_fill := fn(
    device: *mut Device,
    texture: Texture,
    options: TextureOptions,
) -> Result(void, Error) {
    assert options.width > 0 and options.height > 0;
    let mut information := meta.zero(sdl.SDL_GPUTextureCreateInfo);
    information.type = options.kind;
    information.format = options.format;
    information.usage = options.usage;
    information.width = options.width;
    information.height = options.height;
    information.layer_count_or_depth = math.max(options.layers, 1);
    information.num_levels = math.max(options.levels, 1);
    information.sample_count = pipelines.sample_count_raw(options.samples);
    let entry := &mut device.textures[texture];
    let table := &mut context.gpu.table;
    let raw := switch table.texture_create(device.raw, &information) {
        case .value(made): { made };
        case .error(refusal): {
            log.error(
                "a texture was refused",
                .{
                    texture = entry.name.text(),
                    width = options.width,
                    height = options.height,
                    reason = refusal.reason,
                },
            );
            return .error(refusal);
        };
    };
    if device.has_names and let .some(gpu) := device.raw and let .some(made) := raw {
        sdl.SDL_SetGPUTextureName(gpu, made, entry.name.c_text());
    }
    device.texture_put(entry, raw, &options, true);
};

const Device.texture_put := fn(
    device: *mut Device,
    entry: *mut TextureEntry,
    raw: ?*mut sdl.SDL_GPUTexture,
    options: *TextureOptions,
    is_owned: b8,
) {
    device.texture_take(entry);
    entry.raw = raw;
    entry.width = options.width;
    entry.height = options.height;
    entry.layers = math.max(options.layers, 1);
    entry.levels = math.max(options.levels, 1);
    entry.samples = math.max(options.samples, 1);
    entry.format = options.format;
    entry.usage = options.usage;
    entry.sampler = options.sampler;
    entry.state = .ready;
    entry.failure = .{};
    entry.version += 1;
    entry.is_owned = is_owned;
    entry.bytes = if is_owned { texture_bytes(options) } else { 0 };
    device.numbers.created += 1;
    device.numbers.texture_bytes += entry.bytes;
    context.live.state_set(entry.object, meta.enum_value(TextureState.ready));
    context.live.set(entry.object, 0, entry.bytes);
    context.live.set(entry.object, 1, entry.width);
    context.live.set(entry.object, 2, entry.height);
    context.live.set(entry.object, 3, entry.levels);
    context.live.set(entry.object, 4, entry.samples);
    context.live.set(entry.object, 5, entry.version);
};

/// Takes the pixels from behind the handle.
const Device.texture_take := fn(device: *mut Device, entry: *mut TextureEntry) {
    let bytes := entry.bytes;
    device.numbers.texture_bytes -= bytes;
    entry.bytes = 0;
    if entry.is_owned and let .some(raw) := entry.raw {
        device.retire(.texture(raw));
    }
    entry.raw = .none;
    device.unframed_add(bytes);
};

/// The pixels will not come. A draw of the handle shows the stand-in for a missing picture, and `reason` stands in the
/// lists.
pub const Device.texture_fail := fn(device: *mut Device, texture: Texture, reason: String) {
    let entry := &mut device.textures[texture];
    // The last good pixels stay.
    if entry.state != .ready {
        entry.state = .failed;
        context.live.state_set(entry.object, meta.enum_value(TextureState.failed));
    }
    entry.failure = Label.of(reason);
    context.live.failed(entry.object, reason);
    log.error("a texture has no pixels", .{ texture = entry.name.text(), reason });
};

/// Lists a texture the program made with SDL itself, so it draws as any other. Releasing the handle leaves `raw` to the
/// program.
pub const Device.texture_adopt := fn(
    device: *mut Device,
    raw: *mut sdl.SDL_GPUTexture,
    options: TextureOptions,
    site: meta.Location = meta.caller(),
) -> Result(Texture, Error) {
    let made := device.texture_reserve(options.name, site)!;
    device.texture_put(&mut device.textures[made], .some(raw), &options, false);
    return .value(made);
};

/// A texture out of the bytes of a PNG, a JPEG or any other file SDL_image reads. Its colors are the file's sRGB values
/// with the alpha multiplied in, since a filter between a covered and an empty texel would otherwise mix in the color
/// hidden behind the empty one.
pub const Device.texture_from_image := fn(
    device: *mut Device,
    name: String,
    bytes: Slice(*u8),
    options: ImageOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(Texture, Error) {
    let decoded := image_decode(name, bytes)!;
    defer sdl.SDL_DestroySurface(decoded);
    let width := tables.number(u32, decoded.w, .image_decode, "an image's width")!;
    let height := tables.number(u32, decoded.h, .image_decode, "an image's height")!;
    let row_bytes := u64.(width) * 4;
    let pitch := tables.number(u64, decoded.pitch, .image_decode, "the bytes of an image's row")!;
    let .some(source) := decoded.pixels else {
        return .error(.{ operation = .image_decode, reason = f"{name} has no pixels" });
    };
    // The surface is this function's own copy, so its pixels are changed where they lie: its rows are packed over the
    // padding that SDL leaves after each, and the alpha is multiplied in, with no copy of the picture.
    let rows := Slice(*mut u8).{ start = source, count = pitch * height };
    if pitch != row_bytes {
        for row in 1 .. u64.(height) {
            storage.move(rows, row * pitch .. row * pitch + row_bytes, row * row_bytes);
        }
    }
    let pixels := rows[0 .. row_bytes * height];
    let mut uploaded := options;
    if options.alpha == .straight {
        premultiply(pixels);
        uploaded.alpha = .premultiplied;
    }
    return device.texture_from_pixels(name, .{ width, height }, pixels, uploaded, site);
};

/// The file as RGBA8 rows.
const image_decode := fn(name: String, bytes: Slice(*u8)) -> Result(*mut sdl.SDL_Surface, Refused) {
    let .some(stream) := sdl.SDL_IOFromConstMem(bytes.start, bytes.count) else {
        return .error(tables.refused(.image_decode));
    };
    // It closes the stream either way.
    let .some(read) := image.IMG_Load_IO(stream, true) else {
        let refusal := tables.refused(.image_decode);
        log.error("an image did not decode", .{ image = name, reason = refusal.reason });
        return .error(refusal);
    };
    defer sdl.SDL_DestroySurface(read);
    let .some(converted) := sdl.SDL_ConvertSurface(read, sdl.SDL_PIXELFORMAT_RGBA32) else {
        return .error(tables.refused(.image_decode));
    };
    return .value(converted);
};

/// Multiplies the alpha of RGBA8 pixels into their colors, rounded to the nearest.
pub const premultiply := fn(pixels: Slice(*mut u8))
requires pixels.count % 4 == 0
{
    for pixel in 0 .. pixels.count / 4 {
        let start := pixel * 4;
        let alpha := u32.(pixels[start + 3]);
        for channel in start .. start + 3 {
            pixels[channel] = convert.truncate(u8, (u32.(pixels[channel]) * alpha + 127) / 255);
        }
    }
};

/// RGBA8 rows from the top, without gaps.
pub const Device.texture_from_pixels := fn(
    device: *mut Device,
    name: String,
    size: u32x2,
    pixels: Slice(*u8),
    options: ImageOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(Texture, Error)
requires pixels.count == u64.(size.x) * u64.(size.y) * 4
{
    let mut ready := pixels;
    if options.alpha == .straight {
        let multiplied := context.temporary.copy(pixels)!;
        premultiply(multiplied);
        ready = multiplied;
    }
    let mut levels: u32 = 1;
    if options.has_levels {
        while math.max(size.x, size.y) >> levels > 0 limit iterations 32 {
            levels += 1;
        }
    }
    // SDL draws each level from the one above.
    let usage: sdl.SDL_GPUTextureUsageFlags = if levels > 1 {
        sdl.SDL_GPU_TEXTUREUSAGE_SAMPLER | sdl.SDL_GPU_TEXTUREUSAGE_COLOR_TARGET
    } else {
        sdl.SDL_GPU_TEXTUREUSAGE_SAMPLER
    };
    let made := device.texture_create(
        .{ name, width = size.x, height = size.y, levels, usage, sampler = options.sampler },
        site,
    )!;
    defer(.error) device.texture_release(made);
    let mut copy := device.copy_begin()!;
    defer copy.close();
    copy.texture(made, .{}, ready)!;
    if levels > 1 {
        copy.levels_make(made);
    }
    copy.end()!;
    return .value(made);
};

/// Traps with kind `handle` once it was released.
pub const Device.texture := fn(device: *Device, texture: Texture) -> *TextureEntry {
    return device.textures.get(texture);
};

/// The handle is gone at once, SDL's texture once no open frame can name it.
#resource.Release
pub const Device.texture_release := fn(device: *mut Device, texture: Texture, site: meta.Location = meta.caller()) {
    let entry := &mut device.textures[texture];
    device.texture_take(entry);
    context.live.close(entry.object, site);
    device.textures.free(texture, site);
};

// Buffers.

pub const Device.buffer_create := fn(
    device: *mut Device,
    options: BufferOptions,
    site: meta.Location = meta.caller(),
) -> Result(Buffer, Error)
requires options.size > 0
{
    let mut information := meta.zero(sdl.SDL_GPUBufferCreateInfo);
    information.usage = options.usage;
    information.size = options.size;
    let table := &mut context.gpu.table;
    let raw := switch table.buffer_create(device.raw, &information) {
        case .value(made): { made };
        case .error(refusal): {
            log.error("a buffer was refused", .{ buffer = options.name, size = options.size, reason = refusal.reason });
            return .error(refusal);
        };
    };
    let name := Label.of(options.name);
    if device.has_names and let .some(gpu) := device.raw and let .some(made) := raw {
        sdl.SDL_SetGPUBufferName(gpu, made, name.c_text());
    }
    let object := context.live.open(&BUFFER, options.name, site);
    context.live.set(object, 0, options.size);
    let entry := BufferEntry.{
        raw,
        name,
        purpose = device.purpose,
        size = options.size,
        usage = options.usage,
        object,
    };
    switch device.buffers.insert(entry, site) {
        case .value(made): {
            device.numbers.created += 1;
            device.numbers.buffer_bytes += options.size;
            return .value(made);
        };
        case .error(full): {
            context.live.close(object);
            if let .some(made) := raw {
                device.release_now(.buffer(made));
            }
            return .error(full);
        };
    }
};

/// The bytes of a run of plain values, as an upload takes them.
pub const bytes_of := fn(values: Slice(*$T)) -> Slice(*u8) {
    if values.count == 0 {
        return .{};
    }
    let first := meta.bytes(&values[0]);
    return .{ start = first.start, count = first.count * values.count };
};

/// A buffer that holds `values`. In a build that measures, a draw holds the element's type against the pipeline's.
pub const Device.buffer_from := fn(
    device: *mut Device,
    name: String,
    values: Slice(*$T),
    usage: sdl.SDL_GPUBufferUsageFlags = sdl.SDL_GPU_BUFFERUSAGE_VERTEX,
    site: meta.Location = meta.caller(),
) -> Result(Buffer, Error)
requires values.count > 0
{
    let bytes := bytes_of(values);
    let size := tables.number(u32, bytes.count, .buffer_create, "a buffer's size")!;
    let count := tables.number(u32, values.count, .buffer_create, "the number of a buffer's values")!;
    let made := device.buffer_create(.{ name, size, usage }, site)!;
    defer(.error) device.buffer_release(made);
    let entry := &mut device.buffers[made];
    entry.element = meta.type_info(T).name;
    entry.count = count;
    context.live.set(entry.object, 1, values.count);
    let mut copy := device.copy_begin()!;
    defer copy.close();
    copy.buffer(made, 0, bytes)!;
    copy.end()!;
    return .value(made);
};

/// Traps with kind `handle` once it was released.
pub const Device.buffer := fn(device: *Device, buffer: Buffer) -> *BufferEntry {
    return device.buffers.get(buffer);
};

#resource.Release
pub const Device.buffer_release := fn(device: *mut Device, buffer: Buffer, site: meta.Location = meta.caller()) {
    let entry := &device.buffers[buffer];
    let bytes := entry.size;
    device.numbers.buffer_bytes -= bytes;
    if let .some(raw) := entry.raw {
        device.retire(.buffer(raw));
    }
    context.live.close(entry.object, site);
    device.buffers.free(buffer, site);
    device.unframed_add(bytes);
};

// Uploads.

/// Where an upload goes. Of no size it is the whole level.
pub const Region := struct {
    x: u32 = 0;
    y: u32 = 0;
    z: u32 = 0;
    width: u32 = 0;
    height: u32 = 0;
    depth: u32 = 1;
    level: u32 = 0;
    layer: u32 = 0;
    /// Nothing of the old pixels is needed, so SDL may hand out fresh memory instead of waiting for the frames that
    /// still read them.
    cycles: b8 = false;
};

/// How many textures may wait for their levels before they are drawn.
const LEVELS_WAITING_MAX: u64 = 32;

/// Uploads recorded one after another. One from `device.copy_begin` is submitted by `end`; one from `frame.copy`
/// belongs to its frame. `defer copy.close();` beside its begin covers every way out before the `end`.
///
/// One that is submitted by `end` is submitted in parts where it takes more than `DeviceOptions.unframed_bytes_max`. If
/// a part is refused, what follows is not copied, and `end` answers with the reason.
pub const Copy := struct {
    device: *mut Device;
    commands: ?*mut sdl.SDL_GPUCommandBuffer;
    pass: ?*mut sdl.SDL_GPUCopyPass;
    is_submitted_at_end: b8;
    is_open: b8 = true;
    uploads: u32 = 0;
    /// Since the last part.
    bytes: u64 = 0;
    /// Why a part or its pass was refused.
    failure: ?Refused = .none;
    /// Levels are drawn, which no copy pass can, so they wait for one to end.
    levels: list.Fixed(Texture, LEVELS_WAITING_MAX) = .{};
};

pub const Device.copy_begin := fn(device: *mut Device) -> Result(Copy, Error) {
    let commands := device.commands_acquire()!;
    return .value(device.copy_on(commands, true));
};

/// Into a command buffer that is being recorded and has no pass open.
pub const Device.copy_on := fn(
    device: *mut Device,
    commands: ?*mut sdl.SDL_GPUCommandBuffer,
    is_submitted_at_end: b8,
) -> Copy {
    let mut copy := Copy.{ device, commands, pass = .none, is_submitted_at_end };
    copy.pass_begin();
    return copy;
};

pub const Staged := struct {
    transfer: ?*mut sdl.SDL_GPUTransferBuffer;
    offset: u32;
};

/// Puts `bytes` where the GPU can read them.
pub const Device.stage := fn(device: *mut Device, bytes: Slice(*u8)) -> Result(Staged, Error) {
    if bytes.count > UPLOAD_BYTES_MAX {
        return .error(.{ operation = .transfer_create, reason = f"{bytes.count} bytes are too many for one upload" });
    }
    let size := convert.exact(u32, bytes.count);
    let staging := &mut device.staging;
    let table := &mut context.gpu.table;
    if size > staging.size {
        let mut wanted := math.max(staging.size, STAGING_BYTES_FIRST);
        while wanted < size limit iterations 32 {
            wanted *= 2;
        }
        let mut information := meta.zero(sdl.SDL_GPUTransferBufferCreateInfo);
        information.usage = sdl.SDL_GPU_TRANSFERBUFFERUSAGE_UPLOAD;
        information.size = wanted;
        let made := table.transfer_create(device.raw, &information)!;
        if let .some(old) := staging.raw {
            device.retire(.transfer(old));
        }
        device.numbers.created += 1;
        device.numbers.transfer_bytes += wanted;
        *staging = .{
            raw = made,
            size = wanted,
            copies = 1,
            replaced_bytes = staging.replaced_bytes + u64.(staging.size) * staging.copies,
        };
    }
    let next := (u64.(staging.used) + STAGING_ALIGNMENT - 1) / STAGING_ALIGNMENT * STAGING_ALIGNMENT;
    let starts_over := staging.used == 0 or next + size > staging.size;
    let offset: u32 = if starts_over { 0 } else { convert.exact(u32, next) };
    if starts_over and staging.used > 0 {
        staging.started[staging.turn] += 1;
    } else {
        staging.started[staging.turn] = math.max(staging.started[staging.turn], 1);
    }
    let mut taken: u32 = 0;
    for count in staging.started {
        taken += *count;
    }
    if taken > staging.copies {
        device.numbers.transfer_bytes += u64.(taken - staging.copies) * staging.size;
        staging.copies = taken;
    }
    if let .some(start) := table.transfer_map(device.raw, staging.raw, starts_over)! {
        let whole := Slice(*mut u8).{ start, count = staging.size };
        let into := whole[u64.(offset) .. u64.(offset) + bytes.count];
        storage.copy(into, bytes);
        if let .some(gpu) := device.raw and let .some(raw) := staging.raw {
            sdl.SDL_UnmapGPUTransferBuffer(gpu, raw);
        }
    }
    staging.used = offset + size;
    return .value(.{ transfer = staging.raw, offset });
};

const Copy.pass_begin := fn(copy: *mut Copy) {
    let .some(commands) := copy.commands else {
        return;
    };
    copy.pass = sdl.SDL_BeginGPUCopyPass(commands);
    if copy.pass is .none {
        copy.failure = .some(copy.device.refused(tables.refused(.pass_begin)));
    }
};

const Copy.pass_end := fn(copy: *mut Copy) {
    if let .some(pass) := copy.pass {
        sdl.SDL_EndGPUCopyPass(pass);
    }
    copy.pass = .none;
};

/// Submits what was recorded and waits for the GPU, where it is too much to be held at once.
const Copy.part_end := fn(copy: *mut Copy) {
    let device := copy.device;
    if not copy.is_submitted_at_end or not device.unframed_is_full(copy.bytes) {
        return;
    }
    copy.pass_end();
    let commands := copy.commands;
    copy.commands = .none;
    if let .error(refusal) := device.submit(commands) {
        copy.failure = .some(refusal);
        return;
    }
    device.retired_release();
    device.unframed_add(copy.bytes);
    copy.bytes = 0;
    switch device.commands_acquire() {
        case .value(next): {
            copy.commands = next;
            copy.pass_begin();
        };
        case .error(refusal): { copy.failure = .some(refusal); };
    }
};

const Copy.add := fn(copy: *mut Copy, bytes: u64) {
    copy.uploads += 1;
    copy.bytes += bytes;
    copy.device.numbers.uploads += 1;
    copy.device.numbers.uploaded_bytes += bytes;
};

/// `pixels` in the texture's format, rows from the top without gaps.
pub const Copy.texture := fn(
    copy: *mut Copy,
    texture: Texture,
    region: Region,
    pixels: Slice(*u8),
) -> Result(void, Error) {
    let entry := copy.device.texture(texture);
    let is_whole := region.width == 0 and region.height == 0;
    let width := if is_whole { math.max(entry.width >> region.level, 1) } else { region.width };
    let height := if is_whole { math.max(entry.height >> region.level, 1) } else { region.height };
    assert pixels.count == sdl.SDL_CalculateGPUTextureFormatSize(entry.format, width, height, region.depth);
    if copy.failure is .some(_) {
        return;
    }
    let staged := copy.device.stage(pixels)!;
    copy.add(pixels.count);
    if let .some(pass) := copy.pass and entry.raw is .some(_) {
        let source := sdl.SDL_GPUTextureTransferInfo.{
            transfer_buffer = staged.transfer,
            offset = staged.offset,
            pixels_per_row = 0,
            rows_per_layer = 0,
        };
        let destination := sdl.SDL_GPUTextureRegion.{
            texture = entry.raw,
            mip_level = region.level,
            layer = region.layer,
            x = region.x,
            y = region.y,
            z = region.z,
            w = width,
            h = height,
            d = region.depth,
        };
        sdl.SDL_UploadToGPUTexture(pass, &source, &destination, region.cycles);
    }
    copy.part_end();
};

/// With `cycles`, what the buffer held is lost and no frame that still reads it is waited for.
pub const Copy.buffer := fn(
    copy: *mut Copy,
    buffer: Buffer,
    offset: u32,
    bytes: Slice(*u8),
    cycles: b8 = false,
) -> Result(void, Error) {
    let entry := copy.device.buffer(buffer);
    assert u64.(offset) + bytes.count <= entry.size;
    if bytes.count == 0 or copy.failure is .some(_) {
        return;
    }
    let staged := copy.device.stage(bytes)!;
    copy.add(bytes.count);
    if let .some(pass) := copy.pass and entry.raw is .some(_) {
        let source := sdl.SDL_GPUTransferBufferLocation.{ transfer_buffer = staged.transfer, offset = staged.offset };
        let destination := sdl.SDL_GPUBufferRegion.{
            buffer = entry.raw,
            offset,
            size = convert.exact(u32, bytes.count),
        };
        sdl.SDL_UploadToGPUBuffer(pass, &source, &destination, cycles);
    }
    copy.part_end();
};

/// Every level of the texture out of its first, which is copied before this call. They are drawn at the end, or as soon
/// as too many wait.
pub const Copy.levels_make := fn(copy: *mut Copy, texture: Texture) {
    if copy.levels.count == LEVELS_WAITING_MAX {
        copy.pass_end();
        copy.levels_draw();
        copy.pass_begin();
    }
    // It has room now.
    _ = copy.levels.push(texture);
};

/// The levels of all that wait. No pass may be open.
const Copy.levels_draw := fn(copy: *mut Copy) {
    if let .some(commands) := copy.commands {
        for texture in copy.levels.view() {
            if not copy.device.textures.contains(*texture) {
                log.error(
                    "a texture was released before its copy ended, so it gets no levels",
                    .{ texture = *texture },
                );
                continue;
            }
            if let .some(raw) := copy.device.texture(*texture).raw {
                sdl.SDL_GenerateMipmapsForGPUTexture(commands, raw);
            }
        }
    }
    copy.levels.clear();
};

/// Throws away what was not submitted, and does nothing after `end`. In a frame, what was recorded goes with it.
#resource.Release
pub const Copy.close := fn(copy: *mut Copy) {
    if not copy.is_open {
        return;
    }
    copy.is_open = false;
    copy.pass_end();
    if copy.is_submitted_at_end and let .some(commands) := copy.commands {
        _ = sdl.SDL_CancelGPUCommandBuffer(commands);
    }
};

#resource.Release
pub const Copy.end := fn(copy: *mut Copy) -> Result(void, Error) {
    if let .some(refusal) := copy.failure {
        copy.close();
        return .error(refusal);
    }
    copy.is_open = false;
    copy.pass_end();
    copy.levels_draw();
    if copy.is_submitted_at_end {
        _ = copy.device.submit(copy.commands)!;
        copy.device.retired_release();
        copy.device.unframed_add(copy.bytes);
    }
};

// Pipelines.

/// `shaders` is a constant, `&PICTURE`. SDL makes a pipeline for the formats, samples and depth it draws into, so one
/// is made for each such target at the first draw into it; `device.pipeline(handle).variants` lists them.
///
/// Refused shaders are logged once. Until a patch changes them, or on another device, every later call answers with the
/// same reason and asks SDL nothing, so whoever makes its pipelines at the first use may call this in every frame.
pub const Device.pipeline_create := fn(
    device: *mut Device,
    shaders: *Shaders,
    options: PipelineOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(Pipeline, Error) {
    if let .some(refusal) := device.shader_refusal(shaders) {
        return .error(refusal);
    }
    let name := if options.name.count > 0 { options.name } else { shaders.name };
    let mut entry := PipelineEntry.{ name = Label.of(name), shaders, key = shaders.key, made = *shaders, options };
    if let .error(refusal) := entry.shaders_make(device.raw) {
        device.shader_refuse(shaders, name, &refusal);
        return .error(refusal);
    }
    device.shader_refusal_drop(shaders);
    entry.object = context.live.open(&PIPELINE, name, site);
    return switch device.pipelines.insert(entry, site) {
        case .value(made): { .value(made) };
        case .error(full): {
            context.live.close(entry.object);
            entry.raw_release(device.raw);
            device.shader_refuse(shaders, name, &.{ operation = .pipeline_create, reason = "out of memory" });
            .error(full)
        };
    };
};

/// Remembers that no pipeline can be made of `shaders`, in place of what was said of their code before a patch.
const Device.shader_refuse := fn(device: *mut Device, shaders: *Shaders, pipeline: String, refusal: *Refused) {
    log.error("a shader was refused", .{ pipeline, shader = shaders.name, reason = refusal.reason });
    let kept := ShaderRefusal.{
        shaders,
        key = shaders.key,
        operation = refusal.operation,
        reason = Label.of(refusal.reason),
    };
    let mut is_known := false;
    for earlier in &mut device.shader_refusals {
        if meta.same(earlier.shaders, shaders) {
            *earlier = kept;
            is_known = true;
        }
    }
    if not is_known and device.shader_refusals.push(kept) is .error(_) {
        log.error("a refused shader is not remembered and is asked for again", .{ shader = shaders.name });
    }
    context.live.set(device.object, SHADERS_REFUSED, device.shader_refusals.items.count);
};

/// Forgets a refusal that a patch cured.
const Device.shader_refusal_drop := fn(device: *mut Device, shaders: *Shaders) {
    let refusals := &mut device.shader_refusals;
    for index in 0 .. refusals.items.count {
        if meta.same(refusals[index].shaders, shaders) {
            _ = refusals.remove_swap(index);
            context.live.set(device.object, SHADERS_REFUSED, refusals.items.count);
            return;
        }
    }
};

/// Why no pipeline is made of `shaders`, `.none` where none was refused or a patch changed them since.
pub const Device.shader_refusal := fn(device: *Device, shaders: *Shaders) -> ?Refused {
    for refusal in &device.shader_refusals {
        if meta.same(refusal.shaders, shaders) and refusal.key == shaders.key {
            return .some(.{ operation = refusal.operation, reason = refusal.reason.text() });
        }
    }
    return .none;
};

/// Traps with kind `handle` once it was released.
pub const Device.pipeline := fn(device: *Device, pipeline: Pipeline) -> *PipelineEntry {
    return device.pipelines.get(pipeline);
};

/// The pipeline for a target of `shape`, made where there is none yet. `is_refused` says whether SDL refused it.
pub const Device.pipeline_variant := fn(
    device: *mut Device,
    pipeline: Pipeline,
    shape: *TargetShape,
) -> *pipelines.Variant {
    let entry := &mut device.pipelines[pipeline];
    return entry.variant(device.raw, shape, device.frames);
};

/// Counts a draw against the pipeline, in the builds that measure.
pub const Device.pipeline_drew := fn(device: *mut Device, pipeline: Pipeline) {
    if live.IS_MEASURING {
        let entry := &mut device.pipelines[pipeline];
        entry.draws += 1;
        context.live.set(entry.object, 1, entry.draws);
    }
};

#resource.Release
pub const Device.pipeline_release := fn(device: *mut Device, pipeline: Pipeline, site: meta.Location = meta.caller()) {
    let entry := &mut device.pipelines[pipeline];
    entry.raw_release(device.raw);
    context.live.close(entry.object, site);
    device.pipelines.free(pipeline, site);
};

pub const Device.compute_pipeline_create := fn(
    device: *mut Device,
    shader: *ComputeShader,
    name: String = "",
    site: meta.Location = meta.caller(),
) -> Result(ComputePipeline, Error) {
    let called := if name.count > 0 { name } else { shader.stage.entry };
    if not device.supports_compute() {
        log.warn("the device writes no textures from compute shaders", .{ pipeline = called });
        return .error(.{ operation = .compute_pipeline_create, reason = "the device has no compute" });
    }
    let raw := switch pipelines.compute_make(device.raw, shader) {
        case .value(made): { made };
        case .error(refusal): {
            log.error("a compute shader was refused", .{ pipeline = called, reason = refusal.reason });
            return .error(refusal);
        };
    };
    let object := context.live.open(&COMPUTE_PIPELINE, called, site);
    return .value(
        device.compute_pipelines.insert(
            .{ name = Label.of(called), shader, key = shader.key, made = *shader, raw, object },
            site,
        )!,
    );
};

pub const Device.compute_pipeline := fn(device: *Device, pipeline: ComputePipeline) -> *ComputePipelineEntry {
    return device.compute_pipelines.get(pipeline);
};

/// Counts a dispatch against the pipeline, in the builds that measure.
pub const Device.compute_pipeline_ran := fn(device: *mut Device, pipeline: ComputePipeline) {
    if live.IS_MEASURING {
        let entry := &mut device.compute_pipelines[pipeline];
        entry.dispatches += 1;
        context.live.set(entry.object, 0, entry.dispatches);
    }
};

#resource.Release
pub const Device.compute_pipeline_release := fn(
    device: *mut Device,
    pipeline: ComputePipeline,
    site: meta.Location = meta.caller(),
) {
    let entry := &device.compute_pipelines[pipeline];
    if let .some(gpu) := device.raw and let .some(raw) := entry.raw {
        sdl.SDL_ReleaseGPUComputePipeline(gpu, raw);
    }
    context.live.close(entry.object, site);
    device.compute_pipelines.free(pipeline, site);
};

/// Makes the pipelines whose shader a patch changed anew, R-097. One SDL refuses goes on as it was, and is not asked
/// again until its shader changes once more. Only a new revision of the program can have changed a shader, so the
/// pipelines are walked once for each.
pub const Device.shaders_refresh := fn(device: *mut Device) {
    let revision := hot.revision();
    if revision == device.shaders_revision {
        return;
    }
    device.shaders_revision = revision;
    for (_, entry) in device.pipelines.walk() {
        if entry.key == entry.shaders.key {
            continue;
        }
        if let .error(refusal) := entry.shaders_make(device.raw) {
            entry.key = entry.shaders.key;
            refresh_refused(entry.object, entry.name.text(), &refusal);
        } else {
            log.info("a pipeline was made anew for its changed shader", .{ pipeline = entry.name.text() });
        }
    }
    for (_, entry) in device.compute_pipelines.walk() {
        if entry.key == entry.shader.key {
            continue;
        }
        entry.key = entry.shader.key;
        switch pipelines.compute_make(device.raw, entry.shader) {
            case .value(made): {
                if let .some(gpu) := device.raw and let .some(old) := entry.raw {
                    sdl.SDL_ReleaseGPUComputePipeline(gpu, old);
                }
                entry.raw = made;
                entry.made = *entry.shader;
                log.info("a pipeline was made anew for its changed shader", .{ pipeline = entry.name.text() });
            };
            case .error(refusal): { refresh_refused(entry.object, entry.name.text(), &refusal); };
        }
    }
};

const refresh_refused := fn(object: live.Object, pipeline: String, refusal: *Refused) {
    context.live.failed(object, refusal.reason);
    log.error("a changed shader was refused, so its pipeline stays as it was", .{ pipeline, reason = refusal.reason });
};

// Screens.

/// The window's surface and the textures sized with it. `view` stays open longer than the screen.
pub const Device.screen_open := fn(
    device: *mut Device,
    view: *mut window.Window,
    options: screens.ScreenOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(*mut screens.Screen, Error) {
    return screens.open(device, view, options, site);
};

/// The screen of a window, `.none` for one that has none. The window keeps where its screen stands, which `Screen.open`
/// sets and `Screen.close` clears; one that a window has on another device is found by the list.
pub const Device.screen_of := fn(device: *Device, view: *window.Window) -> ?*mut screens.Screen {
    if let .some(kept) := view.screen {
        let screen := raw.typed(screens.Screen, kept);
        if meta.same(screen.device, device) {
            return .some(screen);
        }
    }
    for index in 0 .. device.screens.items.count {
        if device.screens[index].view.handle == view.handle {
            return .some(device.screens[index]);
        }
    }
    return .none;
};

// Records, times and validation.

/// From here on every drawing call a renderer is given goes into one hash, which a headless run of the same calls gives
/// again. The C engine's hash of equal calls is the same number.
pub const Device.record_begin := fn(device: *mut Device) {
    device.record = .{ is_running = true };
};

pub const Device.record_end := fn(device: *mut Device) -> records.Record {
    device.record.is_running = false;
    return device.record;
};

/// Splits each frame into one submission a section and times each on the GPU, which costs some speed.
pub const Device.times_set := fn(device: *mut Device, measures: b8) -> Result(void, error.Error) {
    if measures {
        return timing.begin(device);
    }
    timing.end(device);
};

/// What each section took on the GPU in the frames it finished so far.
pub const Device.times_read := fn(device: *mut Device) -> Slice(*timing.SectionTime) {
    timing.take(device);
    return device.times.sections.view();
};

/// What the validation layer wrote since the last call, all of it 0 where the device does not validate. The first lines
/// are logged.
pub const Device.validation_read := fn(device: *mut Device) -> validation.Counts {
    return validation.read(&mut device.validation);
};
