//! A window's picture and the frames drawn into it.
//!
//! A frame is a list of draws, each a value that says everything it needs. Render passes are not opened by hand: one
//! opens at the first draw and closes at the first command that cannot stand in one, so a program cannot forget one.
//! In the builds that measure, `frame.draws()` tells for each draw who asked for it and what became of it.
scope screen;

const app := scope "engine/app";
const arena := scope "std/arena";
const convert := scope "std/convert";
const devices := scope "engine/gpu/device";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const outputs := scope "engine/gpu/output";
const pipelines := scope "engine/gpu/pipeline";
const raw := scope "std/os/raw";
const sdl := scope "sdl";
const slice := scope "std/slice";
const tables := scope "engine/gpu/table";
const time := scope "std/time";
const timing := scope "engine/gpu/times";
const reports := scope "engine/gpu/traps";
const window := scope "engine/window";

const .{ Buffer, ComputePipeline, Copy, Device, Pipeline, SamplerOptions, Texture } := devices;
const .{ COLOR_TARGETS_MAX, TargetShape, Uniform } := pipelines;
const .{ Claim, Error, Label } := tables;

/// Pictures one draw or dispatch may bind.
pub const TEXTURES_MAX: u64 = 16;
pub const STORAGE_MAX: u64 = 8;

/// How long after the last `present_skip` frames still go through a texture that is kept, so the next one finds it.
const SKIP_FRAMES_KEPT: u32 = 600;

/// The most a capture may take: a frame of 8K at 4 bytes a pixel.
const CAPTURE_BYTES_MAX: u64 = 268435456;

const FRAMES: u64 = 0;
const DRAWS: u64 = 1;
const DROPPED: u64 = 2;
const PASSES: u64 = 3;
const WAITED: u64 = 4;
const RECORDED: u64 = 5;
const MISSED: u64 = 6;

const SCREEN := live.Kind.{
    name = "gpu screen",
    numbers = .{
        .{ name = "frames" },
        .{ name = "draws" },
        .{ name = "dropped draws" },
        .{ name = "passes" },
        .{ name = "waited for the window", unit = .nanoseconds },
        .{ name = "recorded", unit = .nanoseconds },
        .{ name = "missed frames" },
    },
};

pub const Present := enum u8 {
    vertical_sync;
    /// The newest finished frame at each refresh, without tearing and without waiting.
    mailbox;
    /// At once, torn or not.
    immediate;
};

pub const HighDynamicRange := struct {
    /// The brightest highlight in multiples of the white of a page, 1 to 10.
    peak: f32 = 2.5;
    /// The encoded value past which a color of the scene counts as a highlight.
    highlight: f32 = 0.95;
    /// The white of a page, for a display that takes absolute light.
    paper_white_nits: f32 = 203.0;
} requires peak >= 1.0 and peak <= 10.0;

pub const ScreenOptions := struct {
    /// Samples a pixel, 1, 2, 4 or 8. The most the device can up to that.
    samples: u32 = 4;
    /// `.none` follows `window.Options.has_vertical_sync`.
    present: ?Present = .none;
    has_depth: b8 = true;
    /// What a frame starts as.
    clear: f32x4 = .{ 0.0, 0.0, 0.0, 1.0 };
    /// Shown as such where the display can, else as before.
    high_dynamic_range: ?HighDynamicRange = .none;
};

pub const CaptureOptions := struct {
    /// Where a PNG goes, `.none` to only keep the pixels for `captured`.
    path: ?String = .none;
    /// A frame of a single color is an error in the log.
    expects_drawing: b8 = false;
};

const Capture := struct {
    is_wanted: b8 = false;
    path: ?String = .none;
    expects_drawing: b8 = false;
    /// Holds the path until the frame is drawn and its pixels after.
    memory: ?arena.Arena = .none;
    image: ?outputs.Image = .none;
};

pub const FrameStatistics := struct {
    number: u64 = 0;
    draws: u32 = 0;
    /// Draws that did not happen. `Screen.draws` says why for each.
    dropped: u32 = 0;
    vertices: u64 = 0;
    passes: u32 = 0;
    pipeline_binds: u32 = 0;
    dispatches: u32 = 0;
    uploads: u64 = 0;
    upload_bytes: u64 = 0;
    /// How long the window made the frame wait.
    waited: time.Duration = .{};
    /// From there to the submission.
    recorded: time.Duration = .{};
    /// The frame before was shown again.
    is_repeated: b8 = false;
};

/// What `Device.sample_count` said for a format and a wanted count, which no frame asks again.
const SamplesAsked := struct {
    format: sdl.SDL_GPUTextureFormat;
    wanted: u32;
    answer: u32;
};

/// What a window's textures were last asked to be.
const Asked := struct {
    present: Present;
    has_high_dynamic_range: b8 = false;
    /// The window's.
    size: u32x2;
};

pub const Screen := struct {
    device: *mut Device;
    view: *mut window.Window;
    /// A change is taken up as the next frame begins.
    options: ScreenOptions;
    /// `.none` before the window had a size, which it needs to be claimed.
    asked: ?Asked = .none;
    is_claimed: b8 = false;
    /// The window took `claim`, so it has textures to give. False before it is claimed, and after it refused a change
    /// and what it had before as well.
    has_output: b8 = false;
    /// What the window agreed to, or is going to be asked for.
    claim: Claim;
    /// What everything up to the last step draws in, whatever the window is encoded in.
    format: sdl.SDL_GPUTextureFormat;
    /// In pixels, the window's.
    size: u32x2 = .{ 0, 0 };
    samples: u32 = 1;
    /// The device's answer for `format` and `options.samples`, asked again only where either changed.
    samples_asked: ?SamplesAsked = .none;
    /// With more than one sample a pixel, where they are drawn.
    multisampled: ?Texture = .none;
    depth: ?Texture = .none;
    /// The picture on its way to the window, where it cannot be drawn there at once.
    scene: ?Texture = .none;
    /// The one shown last, while frames may be skipped.
    kept: ?Texture = .none;
    kept_frames: u32 = 0;
    skips_next: b8 = false;
    /// Somebody wanted to read the picture before it was finished, so the next frame is drawn where that is possible.
    reads_picture: b8 = false;
    output: ?Pipeline = .none;
    mask: ?Pipeline = .none;
    frame: ?Frame = .none;
    number: u64 = 0;
    /// Frames that failed to begin, all of them and those since the last that did begin.
    missed: u64 = 0;
    missed_in_a_row: u64 = 0;
    last: FrameStatistics = .{};
    /// The draws of the open frame and of the one before.
    records: list.DynamicArray(DrawRecord);
    records_last: list.DynamicArray(DrawRecord);
    capture: Capture = .{};
    object: live.Object = .{};
};

const present_wanted := fn(view: *window.Window, options: *ScreenOptions) -> Present {
    return options.present.or(if view.has_vertical_sync { .vertical_sync } else { .mailbox });
};

const claim_of := fn(present: Present) -> Claim {
    return .{
        format = sdl.SDL_GPU_TEXTUREFORMAT_B8G8R8A8_UNORM,
        composition = sdl.SDL_GPU_SWAPCHAINCOMPOSITION_SDR,
        present = switch present {
            case .vertical_sync: { sdl.SDL_GPU_PRESENTMODE_VSYNC };
            case .mailbox: { sdl.SDL_GPU_PRESENTMODE_MAILBOX };
            case .immediate: { sdl.SDL_GPU_PRESENTMODE_IMMEDIATE };
        },
    };
};

pub const open := fn(
    device: *mut Device,
    view: *mut window.Window,
    options: ScreenOptions,
    site: meta.Location,
) -> Result(*mut Screen, Error) {
    let claim := claim_of(present_wanted(view, &options));
    let screen := device.memory.push_uninitialized(Screen, 1)!.start;
    *screen = .{
        device,
        view,
        options,
        claim,
        format = claim.format,
        records = list.DynamicArray(DrawRecord).create(device.memory),
        records_last = list.DynamicArray(DrawRecord).create(device.memory),
        object = context.live.open(&SCREEN, view.title(), site),
    };
    defer(.error) {
        window_release(screen);
        context.live.close(screen.object);
    }
    if can_claim(view) {
        screen.claim_fit()!;
    }
    device.screens.push(screen)!;
    view.screen = .some(raw.typed(u8, screen));
    return .value(screen);
};

/// Its frame, where one is open, is thrown away. The window goes back to whoever opened it.
#resource.Release
pub const Screen.close := fn(screen: *mut Screen, site: meta.Location = meta.caller()) {
    let device := screen.device;
    if let .some(frame) := &mut screen.frame {
        frame.pass_end();
        // A command buffer that took the window's texture can only be submitted.
        _ = device.submit(frame.commands);
        if frame.commands_window is .some(_) {
            _ = device.submit(frame.commands_window);
        }
        screen.frame = .none;
        device.frames_open -= 1;
    }
    _ = device.idle_wait();
    reports.submitted(device, screen, .none);
    texture_drop(device, &mut screen.multisampled);
    texture_drop(device, &mut screen.depth);
    texture_drop(device, &mut screen.scene);
    texture_drop(device, &mut screen.kept);
    if let .some(pipeline) := screen.output {
        device.pipeline_release(pipeline);
    }
    if let .some(pipeline) := screen.mask {
        device.pipeline_release(pipeline);
    }
    if let .some(memory) := &mut screen.capture.memory {
        memory.destroy();
        screen.capture.memory = .none;
    }
    window_release(screen);
    // Another screen of the window, on another device, is found by the list.
    if let .some(kept) := screen.view.screen and meta.same(raw.typed(Screen, kept), screen) {
        screen.view.screen = .none;
    }
    context.live.close(screen.object, site);
    for index in 0 .. device.screens.items.count {
        if meta.same(device.screens[index], screen) {
            _ = device.screens.remove(index);
            return;
        }
    }
};

const window_release := fn(screen: *mut Screen) {
    if not screen.is_claimed {
        return;
    }
    screen.is_claimed = false;
    screen.has_output = false;
    if let .some(gpu) := screen.device.raw and let .some(raw) := screen.view.raw {
        sdl.SDL_ReleaseWindowFromGPUDevice(gpu, raw);
    }
};

/// SDL says yes to claiming a window of no size, as a minimized one is under Windows, and does not know it afterwards.
const can_claim := fn(view: *window.Window) -> b8 {
    return view.pixels.x > 0 and view.pixels.y > 0 and not (view.mode is .minimized);
};

const texture_drop := fn(device: *mut Device, held: *mut ?Texture) {
    if let .some(texture) := *held {
        device.texture_release(texture);
        *held = .none;
    }
};

/// Takes effect with the next frame.
pub const Screen.options_set := fn(screen: *mut Screen, options: ScreenOptions) {
    screen.options = options;
};

/// Claims the window the first time, and asks it for what the options and its vertical sync say now, where that is
/// something new. SDL makes the window's textures anew for it, so it stands between two frames. An error means that the
/// window has no output. It is asked again once the options, the vertical sync or its size change, and every
/// `REFUSED_FRAMES` frames it missed.
///
/// Linear light is asked for first, since it needs no curve beside sRGB's, and HDR10 where a driver offers only that.
const Screen.claim_fit := fn(screen: *mut Screen) -> Result(void, tables.Refused) {
    let present := present_wanted(screen.view, &screen.options);
    let has_high_dynamic_range := screen.options.high_dynamic_range is .some(_);
    let size := screen.view.pixels;
    if let .some(asked) := &screen.asked {
        let is_same := present == asked.present and has_high_dynamic_range == asked.has_high_dynamic_range;
        if is_same and screen.has_output {
            return;
        }
        let is_known := is_same and asked.size.x == size.x and asked.size.y == size.y;
        if is_known and screen.missed_in_a_row % tables.REFUSED_FRAMES != 0 {
            return .error(.{ operation = .window_change, reason = "the window refused every output" });
        }
    }
    // Kept whatever comes of it: a window that refuses would mostly refuse at every frame.
    screen.asked = .some(.{ present, has_high_dynamic_range, size });
    let device := screen.device;
    let table := &mut context.gpu.table;
    let mut wanted := claim_of(present);
    if not screen.is_claimed {
        switch table.window_claim(device.raw, screen.view.raw, wanted) {
            case .value(claim): {
                screen.is_claimed = true;
                screen.claim_take(claim);
            };
            case .error(refusal): { return .error(device.refused(refusal)); };
        }
        if not has_high_dynamic_range {
            return;
        }
    }
    let before := screen.claim;
    if has_high_dynamic_range {
        let mut reason: String = "the window does not offer it";
        unroll for composition in .{
            sdl.SDL_GPU_SWAPCHAINCOMPOSITION_HDR_EXTENDED_LINEAR,
            sdl.SDL_GPU_SWAPCHAINCOMPOSITION_HDR10_ST2084,
        } {
            wanted.composition = composition;
            switch table.window_change(device.raw, screen.view.raw, wanted) {
                case .value(claim): {
                    if claim.composition == composition {
                        screen.claim_take(claim);
                        return;
                    }
                };
                case .error(refusal): {
                    if device.refused(refusal).is_lost {
                        return .error(refusal);
                    }
                    reason = refusal.reason;
                };
            }
        }
        log.info(
            "the window has no high dynamic range, so it is shown without",
            .{ window = screen.view.title(), reason },
        );
        wanted.composition = sdl.SDL_GPU_SWAPCHAINCOMPOSITION_SDR;
    }
    let refusal := switch table.window_change(device.raw, screen.view.raw, wanted) {
        case .value(claim): {
            screen.claim_take(claim);
            return;
        };
        case .error(answered): { device.refused(answered) };
    };
    // SDL has let go of the textures the window had by now, so what it had before has to be asked for again.
    screen.has_output = false;
    if refusal.is_lost {
        return .error(refusal);
    }
    let again := switch table.window_change(device.raw, screen.view.raw, before) {
        case .value(claim): { claim };
        case .error(answered): { return .error(device.refused(answered)); };
    };
    screen.claim_take(again);
    log.warn(
        "the window keeps its output, since another was refused",
        .{ window = screen.view.title(), reason = refusal.reason },
    );
};

const Screen.claim_take := fn(screen: *mut Screen, claim: Claim) {
    screen.claim = claim;
    screen.has_output = true;
    // With a high dynamic range the picture is encoded for the window at the end, in whatever format that has.
    if not screen.has_high_dynamic_range() and screen.format != claim.format {
        screen.format = claim.format;
        // Of no size, so that the frame makes its textures in the new format.
        screen.size = .{ 0, 0 };
    }
};

pub const Screen.has_high_dynamic_range := fn(screen: *Screen) -> b8 {
    return screen.claim.composition != sdl.SDL_GPU_SWAPCHAINCOMPOSITION_SDR;
};

/// The last finished frame.
pub const Screen.statistics := fn(screen: *Screen) -> FrameStatistics {
    return screen.last;
};

/// The draws of the last finished frame, empty in a build that does not measure.
pub const Screen.draws := fn(screen: *Screen) -> Slice(*DrawRecord) {
    return screen.records_last[..];
};

/// Takes the next frame that is drawn, or the open one. A headless device draws nothing to take.
pub const Screen.capture_request := fn(screen: *mut Screen, options: CaptureOptions = .{}) -> Result(void, Error) {
    if screen.device.is_headless() {
        log.warn("a headless frame has no pixels to capture", .{});
        return;
    }
    if screen.capture.memory is .none {
        let name := "gpu capture";
        screen.capture.memory = .some(arena.Arena.create(.{ name, capacity_bytes = CAPTURE_BYTES_MAX })!);
    }
    let .some(memory) := &mut screen.capture.memory else {
        unreachable("made above");
    };
    screen.capture.image = .none;
    memory.reset();
    let path: ?String = if let .some(wanted) := options.path { .some(wanted.copy(memory)!) } else { .none };
    screen.capture.path = path;
    screen.capture.expects_drawing = options.expects_drawing;
    screen.capture.is_wanted = true;
};

/// The last capture's pixels, until the next one is requested.
pub const Screen.captured := fn(screen: *Screen) -> ?*outputs.Image {
    return if let .some(image) := &screen.capture.image { .some(image) } else { .none };
};

/// The open frame, or the next one, is not shown: the window keeps the picture before it. For a frame that lacks
/// something, a shader still being made as an example. The first call of a while has no picture kept yet and shows the
/// frame as it is.
pub const Screen.present_skip := fn(screen: *mut Screen) {
    screen.skips_next = true;
    screen.kept_frames = SKIP_FRAMES_KEPT;
};

/// The samples the device draws the screen's format with, asked of it only where the format or the wanted count changed.
const Screen.samples_read := fn(screen: *mut Screen) -> u32 {
    let wanted := screen.options.samples;
    if let .some(asked) := screen.samples_asked {
        if asked.format == screen.format and asked.wanted == wanted {
            return asked.answer;
        }
    }
    let answer := screen.device.sample_count(screen.format, wanted);
    screen.samples_asked = .some(.{ format = screen.format, wanted, answer });
    return answer;
};

/// Makes what the frame needs at the window's size now.
const Screen.textures_fit := fn(screen: *mut Screen, size: u32x2, needs_scene: b8) -> Result(void, Error) {
    let device := screen.device;
    let samples := screen.samples_read();
    if screen.size.x != size.x or screen.size.y != size.y or screen.samples != samples {
        texture_drop(device, &mut screen.multisampled);
        texture_drop(device, &mut screen.depth);
        texture_drop(device, &mut screen.scene);
        texture_drop(device, &mut screen.kept);
        screen.size = size;
        screen.samples = samples;
    }
    if not needs_scene {
        texture_drop(device, &mut screen.scene);
    }
    if screen.kept_frames == 0 {
        texture_drop(device, &mut screen.kept);
    }
    if not screen.options.has_depth {
        texture_drop(device, &mut screen.depth);
    }
    let before := device.purpose_set(Label.of("screen"));
    defer _ = device.purpose_set(before);
    if samples > 1 and screen.multisampled is .none {
        screen.multisampled = .some(
            device.texture_create(
                .{
                    name = "screen samples",
                    width = size.x,
                    height = size.y,
                    samples,
                    format = screen.format,
                    usage = sdl.SDL_GPU_TEXTUREUSAGE_COLOR_TARGET,
                },
            )!,
        );
    }
    if screen.options.has_depth and screen.depth is .none {
        screen.depth = .some(
            device.texture_create(
                .{
                    name = "screen depth",
                    width = size.x,
                    height = size.y,
                    samples,
                    format = device.depth_format(samples),
                    usage = sdl.SDL_GPU_TEXTUREUSAGE_DEPTH_STENCIL_TARGET,
                },
            )!,
        );
    }
    if needs_scene and screen.scene is .none {
        screen.scene = .some(
            device.texture_create(
                .{
                    name = "screen picture",
                    width = size.x,
                    height = size.y,
                    format = screen.format,
                    usage = sdl.SDL_GPU_TEXTUREUSAGE_COLOR_TARGET | sdl.SDL_GPU_TEXTUREUSAGE_SAMPLER,
                },
            )!,
        );
    }
};

/// The window's next frame, open until `Frame.end`. `.none` while there is nothing to draw on, as for a minimized
/// window. An error leaves this frame out, and the next may be fine again, unless `device.is_lost`: then nothing is
/// drawn any more until the program closes the device and opens another.
pub const Screen.frame_begin := fn(screen: *mut Screen) -> Result(?*mut Frame, Error)
requires screen.frame is .none
{
    @trace("gpu frame begin") {
        let begun := screen.frame_take();
        switch begun {
            case .error(failure): {
                // A loss was told by the call that found it.
                if not screen.device.is_lost {
                    screen.frame_missed(f"{failure}");
                }
            };
            case .value(taken): {
                if taken is .some(_) and screen.missed_in_a_row > 0 {
                    log.info(
                        "the window has frames again",
                        .{ window = screen.view.title(), missed = screen.missed_in_a_row },
                    );
                    screen.missed_in_a_row = 0;
                }
            };
        }
        return begun;
    }
};

/// Logs the first of a row alone, since the reason mostly stands for many frames.
const Screen.frame_missed := fn(screen: *mut Screen, reason: String) {
    if screen.missed_in_a_row == 0 {
        log.error("a window has no frame", .{ window = screen.view.title(), reason });
    }
    screen.missed += 1;
    screen.missed_in_a_row += 1;
    context.live.set(screen.object, MISSED, screen.missed);
};

const Screen.frame_take := fn(screen: *mut Screen) -> Result(?*mut Frame, Error) {
    let device := screen.device;
    if not screen.view.is_drawable() {
        return .value(.none);
    }
    timing.take(device);
    reports.take(device);
    screen.claim_fit()!;
    let commands := device.commands_acquire()!;
    let before := context.clock.elapsed();
    let swapchain := switch device.swapchain_acquire(commands, screen.view) {
        case .value(taken): { taken };
        case .error(refusal): {
            // Nothing was taken, and only what has asked for a texture makes SDL take memory back when it is submitted.
            _ = device.submit(commands);
            return .error(refusal);
        };
    };
    let began := context.clock.elapsed();
    if not swapchain.is_visible {
        // Submitted and not cancelled, since that is what makes SDL take back the memory of earlier uploads.
        _ = device.submit(commands)!;
        device.frame_submitted();
        return .value(.none);
    }
    if screen.claim.present == sdl.SDL_GPU_PRESENTMODE_VSYNC {
        app.display_paced();
    }
    device.shaders_refresh();
    let size: u32x2 = if swapchain.width > 0 { .{ swapchain.width, swapchain.height } } else { screen.view.pixels };
    let is_timed := device.times.is_running();
    screen.kept_frames = math.max(screen.kept_frames, 1) - 1;
    let needs_scene := screen.has_high_dynamic_range() or screen.reads_picture or screen.capture.is_wanted
        or screen.kept_frames > 0 or is_timed;
    screen.reads_picture = false;
    // Only the command buffer that took the window's texture may write it, so where the frame is cut into several
    // it waits until the others are submitted.
    let split: ?(?*mut sdl.SDL_GPUCommandBuffer) = if is_timed {
        switch device.commands_acquire() {
            case .value(first): { .some(first) };
            case .error(refusal): {
                _ = device.submit(commands);
                return .error(refusal);
            };
        }
    } else {
        .none
    };
    if let .error(failure) := screen.textures_fit(size, needs_scene) {
        // What took the window's texture can only be submitted.
        commands_cancel(split.or(.none));
        _ = device.submit(commands);
        return .error(failure);
    }
    device.frames_open += 1;
    screen.number += 1;
    screen.records.clear();
    screen.frame = .some(
        .{
            device,
            screen,
            number = screen.number,
            commands = split.or(commands),
            commands_window = if split is .some(_) { commands } else { .none },
            swapchain = swapchain.texture,
            surface = screen.surface(swapchain.texture),
            clear = .some(screen.options.clear),
            clears_depth = true,
            began,
            uploads_before = device.numbers.uploads,
            upload_bytes_before = device.numbers.uploaded_bytes,
            statistics = .{ number = screen.number, waited = began - before },
        },
    );
    return .value(screen.frame_open());
};

/// For one that took no texture of a window.
const commands_cancel := fn(commands: ?*mut sdl.SDL_GPUCommandBuffer) {
    if let .some(raw) := commands and not sdl.SDL_CancelGPUCommandBuffer(raw) {
        log.warn("a command buffer was not cancelled", .{ reason = tables.refused(.submit).reason });
    }
};

/// The open frame, `.none` between two.
pub const Screen.frame_open := fn(screen: *mut Screen) -> ?*mut Frame {
    return if let .some(frame) := &mut screen.frame { .some(frame) } else { .none };
};

/// What the frame draws into for the window.
const Screen.surface := fn(screen: *Screen, swapchain: ?*mut sdl.SDL_GPUTexture) -> Surface {
    let device := screen.device;
    let mut surface := Surface.{ size = screen.size, is_screen = true };
    surface.shape.samples = screen.samples;
    // One format always fits a list of four.
    _ = surface.shape.colors.push(screen.format);
    let shown := if let .some(scene) := screen.scene { device.texture(scene).raw } else { swapchain };
    if let .some(multisampled) := screen.multisampled {
        surface.colors[0] = device.texture(multisampled).raw;
        surface.resolves[0] = shown;
    } else {
        surface.colors[0] = shown;
    }
    if let .some(depth) := screen.depth {
        surface.depth = device.texture(depth).raw;
        surface.shape.depth = .some(device.texture(depth).format);
    }
    return surface;
};

// The frame.

/// Textures drawn into instead of the screen. Their size is the first color's, or the depth's where there is none.
pub const Target := struct {
    colors: list.Fixed(Texture, COLOR_TARGETS_MAX) = .{};
    /// Where a color of several samples ends up as one, at the same place in the list.
    resolves: list.Fixed(Texture, COLOR_TARGETS_MAX) = .{};
    depth: ?Texture = .none;
    /// The layer of an array or the side of a cube, and the level, that is drawn into.
    layer: u32 = 0;
    level: u32 = 0;
};

/// `gpu.target_of(glow)`
pub const target_of := fn(color: Texture, depth: ?Texture = .none) -> Target {
    let mut target := Target.{ depth };
    _ = target.colors.push(color);
    return target;
};

/// A target as SDL's passes take it.
const Surface := struct {
    colors: (?*mut sdl.SDL_GPUTexture)[COLOR_TARGETS_MAX] = .{ .none, .none, .none, .none };
    resolves: (?*mut sdl.SDL_GPUTexture)[COLOR_TARGETS_MAX] = .{ .none, .none, .none, .none };
    depth: ?*mut sdl.SDL_GPUTexture = .none;
    layer: u32 = 0;
    level: u32 = 0;
    shape: TargetShape = .{};
    size: u32x2 = .{ 0, 0 };
    is_screen: b8 = false;
};

pub const Rect := struct {
    x: s32 = 0;
    y: s32 = 0;
    width: s32 = 0;
    height: s32 = 0;
};

/// A picture and how it is sampled, `.none` for as the texture says.
pub const Binding := struct {
    texture: Texture;
    sampler: ?SamplerOptions = .none;
};

/// Everything one draw needs. What a shader binds stands in the order of its slots.
pub const Draw := struct {
    pipeline: Pipeline;
    vertices: ?Buffer = .none;
    /// One element an instance, for the shaders of `instanced_shaders`.
    instances: ?Buffer = .none;
    /// 32 bits an index. Without it the vertices are drawn in their own order.
    indices: ?Buffer = .none;
    textures: Slice(*Binding) = .{};
    vertex_textures: Slice(*Binding) = .{};
    storage: Slice(*Buffer) = .{};
    vertex_storage: Slice(*Buffer) = .{};
    uniforms: Slice(*Uniform) = .{};
    vertex_uniforms: Slice(*Uniform) = .{};
    /// Indices, or vertices without any.
    count: u32;
    first: u32 = 0;
    /// Added to every index.
    vertex_offset: s32 = 0;
    instance_count: u32 = 1;
    first_instance: u32 = 0;
    /// What lies outside is not drawn, in the target's pixels from its top left.
    scissor: ?Rect = .none;
    /// Where the picture of the vertex function goes, the whole target when `.none`.
    viewport: ?Rect = .none;
};

/// What became of a draw.
pub const Outcome := enum u8 {
    drawn;
    /// Counted and checked. There is no device to draw it.
    headless;
    /// SDL refused the pipeline for this target. `device.pipeline(it).variants` has the reason.
    pipeline_refused;
    /// SDL opened no pass.
    pass_refused;
    /// A texture's pixels are still on their way.
    texture_loading;
    /// A texture's pixels will not come. Its entry has the reason.
    texture_failed;
    /// SDL refused a sampler, and the device has no other.
    sampler_refused;
    /// It has no vertices or no instances.
    nothing_to_draw;
    /// The scissor lies outside of the target.
    outside_target;
    /// There was no memory for the buffer a compute shader reports its traps in.
    memory_refused;
};

pub const Outcome.is_drawn := fn(outcome: Outcome) -> b8 {
    return outcome == .drawn or outcome == .headless;
};

pub const DrawRecord := struct {
    site: meta.Location;
    pipeline: Label;
    section: Label;
    count: u32;
    instances: u32;
    outcome: Outcome;
    /// The pass it stands in, counted from 1.
    pass: u32;
    /// Whether it had to change the pipeline.
    binds_pipeline: b8;
};

/// What the open pass has bound, so equal binds in a row are made once.
const Bound := struct {
    pipeline: ?Pipeline = .none;
    vertices: ?Buffer = .none;
    instances: ?Buffer = .none;
    indices: ?Buffer = .none;
    scissor: Rect = .{};
    viewport: Rect = .{};
};

pub const Frame := struct {
    device: *mut Device;
    screen: *mut Screen;
    number: u64;
    /// SDL's command buffer, for whatever this module does not do. End the pass with `Frame.pass_end` before a command
    /// that cannot stand in one. Another one stands here after a section while times are measured.
    commands: ?*mut sdl.SDL_GPUCommandBuffer;
    /// The one that took the window's texture, where the frame is cut into several.
    commands_window: ?*mut sdl.SDL_GPUCommandBuffer = .none;
    swapchain: ?*mut sdl.SDL_GPUTexture = .none;
    pass: ?*mut sdl.SDL_GPURenderPass = .none;
    /// Also true where there is no device to have a pass.
    has_pass: b8 = false;
    surface: Surface;
    /// What the next pass starts with instead of what stands in the target.
    clear: ?f32x4 = .none;
    clears_depth: b8 = false;
    bound: Bound = .{};
    section: Label = .{};
    has_scene_mark: b8 = false;
    began: time.Duration = .{};
    uploads_before: u64 = 0;
    upload_bytes_before: u64 = 0;
    statistics: FrameStatistics = .{};
};

/// The pass that is open for the current target, opened if there is none: for commands of SDL's own inside it. They
/// must leave no pipeline or buffer of theirs bound that a later `Frame.draw` would not set, which `Frame.pass_end`
/// also makes sure of. `.none` in a headless run.
pub const Frame.pass_open := fn(frame: *mut Frame) -> ?*mut sdl.SDL_GPURenderPass {
    if frame.has_pass {
        return frame.pass;
    }
    frame.pass_start();
    return frame.pass;
};

/// Opens a pass that keeps what it draws. Where the color has samples it also becomes the picture at the pass's end, so
/// a target's last pass needs no pass of its own to resolve it, and a pass the frame cuts and goes on with, with `LOAD`,
/// finds the samples as they were.
const Frame.pass_start := fn(frame: *mut Frame) {
    let surface := &frame.surface;
    frame.has_pass = true;
    frame.bound = .{};
    frame.statistics.passes += 1;
    let mut colors := meta.zero(sdl.SDL_GPUColorTargetInfo[COLOR_TARGETS_MAX]);
    for index in 0 .. surface.shape.colors.count {
        let color := &mut colors[index];
        color.texture = surface.colors[index];
        color.layer_or_depth_plane = surface.layer;
        color.mip_level = surface.level;
        color.load_op = sdl.SDL_GPU_LOADOP_LOAD;
        if let .some(cleared) := frame.clear {
            color.load_op = sdl.SDL_GPU_LOADOP_CLEAR;
            color.clear_color = .{
                r = c_float.(cleared.x),
                g = c_float.(cleared.y),
                b = c_float.(cleared.z),
                a = c_float.(cleared.w),
            };
        }
        color.store_op = sdl.SDL_GPU_STOREOP_STORE;
        if surface.resolves[index] is .some(_) {
            color.store_op = sdl.SDL_GPU_STOREOP_RESOLVE_AND_STORE;
            color.resolve_texture = surface.resolves[index];
        }
    }
    let mut depth := meta.zero(sdl.SDL_GPUDepthStencilTargetInfo);
    depth.texture = surface.depth;
    depth.clear_depth = 1.0;
    depth.load_op = if frame.clears_depth { sdl.SDL_GPU_LOADOP_CLEAR } else { sdl.SDL_GPU_LOADOP_LOAD };
    depth.store_op = sdl.SDL_GPU_STOREOP_STORE;
    depth.stencil_load_op = depth.load_op;
    depth.stencil_store_op = sdl.SDL_GPU_STOREOP_STORE;
    frame.clear = .none;
    frame.clears_depth = false;
    if let .some(commands) := frame.commands {
        let has_depth := surface.depth is .some(_);
        frame.pass = sdl.SDL_BeginGPURenderPass(
            commands,
            &colors[0],
            convert.exact(u32, surface.shape.colors.count),
            if has_depth { .some(&depth) } else { .none },
        );
    }
};

/// Before commands of SDL's own that cannot stand in a pass. The next draw opens another, which goes on where this one
/// stopped.
pub const Frame.pass_end := fn(frame: *mut Frame) {
    if let .some(pass) := frame.pass {
        sdl.SDL_EndGPURenderPass(pass);
    }
    frame.pass = .none;
    frame.has_pass = false;
};

/// Everything the target was given so far, as a picture that can be read. The pass that draws samples ends in their
/// resolve, so this only ends the pass, and opens one for a clear that nothing drew on.
const Frame.target_finish := fn(frame: *mut Frame) {
    // A clear nobody drew on still clears.
    if frame.clear is .some(_) or frame.clears_depth {
        _ = frame.pass_open();
    }
    frame.pass_end();
};

/// Draws go into `target` from here on, `.none` for the screen. With `clear` it starts as that color, else as it is.
pub const Frame.target_set := fn(frame: *mut Frame, target: ?*Target, clear: ?f32x4 = .none) {
    frame.target_finish();
    if let .some(wanted) := target {
        frame.surface = frame.surface_of(wanted);
    } else {
        frame.surface = frame.screen.surface(frame.swapchain);
    }
    frame.clear = clear;
    frame.clears_depth = clear is .some(_) and frame.surface.depth is .some(_);
};

const Frame.surface_of := fn(frame: *Frame, target: *Target) -> Surface {
    let device := frame.device;
    let mut surface := Surface.{ layer = target.layer, level = target.level };
    for index in 0 .. target.colors.count {
        let entry := device.texture(target.colors[index]);
        surface.colors[index] = entry.raw;
        surface.shape.samples = entry.samples;
        _ = surface.shape.colors.push(entry.format);
        if index == 0 {
            surface.size = .{ math.max(entry.width >> target.level, 1), math.max(entry.height >> target.level, 1) };
        }
        if index < target.resolves.count {
            surface.resolves[index] = device.texture(target.resolves[index]).raw;
        }
    }
    if let .some(depth) := target.depth {
        let entry := device.texture(depth);
        surface.depth = entry.raw;
        surface.shape.depth = .some(entry.format);
        if target.colors.count == 0 {
            surface.size = .{ entry.width, entry.height };
            surface.shape.samples = entry.samples;
        }
    }
    return surface;
};

/// Everything in the current target gives way to `color`.
pub const Frame.clear_to := fn(frame: *mut Frame, color: f32x4) {
    frame.pass_end();
    frame.clear = .some(color);
};

/// What comes next is in front of everything drawn before.
pub const Frame.depth_clear := fn(frame: *mut Frame) {
    if frame.surface.depth is .some(_) or frame.device.is_headless() {
        frame.pass_end();
        frame.clears_depth = true;
    }
};

pub const Frame.target_shape := fn(frame: *Frame) -> *TargetShape {
    return &frame.surface.shape;
};

/// In pixels.
pub const Frame.target_size := fn(frame: *Frame) -> u32x2 {
    return frame.surface.size;
};

pub const Frame.is_on_screen := fn(frame: *Frame) -> b8 {
    return frame.surface.is_screen;
};

/// The screen as drawn so far, to be read by a draw into another target. `.none` in the first frame that asks, whose
/// picture goes straight to the window; from the next one on it is there, as long as every frame asks.
pub const Frame.screen_read := fn(frame: *mut Frame) -> ?Texture {
    frame.screen.reads_picture = true;
    if frame.surface.is_screen and frame.screen.scene is .some(_) {
        frame.target_finish();
    }
    return frame.screen.scene;
};

/// What the target's rectangle keeps of `wanted`.
const rect_cut := fn(wanted: Rect, size: u32x2) -> Rect {
    let left := math.clamp(wanted.x, 0 ..= convert.exact(s32, size.x));
    let top := math.clamp(wanted.y, 0 ..= convert.exact(s32, size.y));
    let right := convert.exact(s32, math.clamp(s64.(wanted.x) + math.max(wanted.width, 0), 0 ..= s64.(size.x)));
    let bottom := convert.exact(s32, math.clamp(s64.(wanted.y) + math.max(wanted.height, 0), 0 ..= s64.(size.y)));
    return .{ x = left, y = top, width = right - left, height = bottom - top };
};

/// The textures and samplers of one draw as SDL takes them, found once by `textures_resolve` and bound by `textures_bind`.
const TextureBindings := struct {
    raws: sdl.SDL_GPUTextureSamplerBinding[TEXTURES_MAX];
    count: u32 = 0;
};

/// Whether every texture has pixels and a sampler, and what else becomes of the draw. Fills `resolved` with what the
/// bind takes, so the sampler of a binding is looked up once for the draw.
const textures_resolve := fn(
    device: *mut Device,
    bindings: Slice(*Binding),
    resolved: *mut TextureBindings,
) -> ?Outcome {
    assert bindings.count <= TEXTURES_MAX;
    let has_sampler := device.raw is .some(_);
    resolved.count = convert.exact(u32, bindings.count);
    for index in 0 .. bindings.count {
        let binding := bindings[index];
        let entry := device.texture(binding.texture);
        switch entry.state {
            case .ready: {};
            case .reserved: { return .some(.texture_loading); };
            case .failed: { return .some(.texture_failed); };
        }
        let sampler: ?*mut sdl.SDL_GPUSampler = if has_sampler {
            device.sampler(binding.sampler.or(entry.sampler))
        } else {
            .none
        };
        if has_sampler and sampler is .none {
            return .some(.sampler_refused);
        }
        resolved.raws[index] = .{ texture = entry.raw, sampler };
    }
    return .none;
};

pub const Frame.draw := fn(frame: *mut Frame, draw: Draw, site: meta.Location = meta.caller()) -> Outcome {
    let binds_before := frame.statistics.pipeline_binds;
    let outcome := frame.draw_run(&draw);
    if outcome.is_drawn() {
        frame.statistics.draws += 1;
        frame.statistics.vertices += u64.(draw.count) * draw.instance_count;
        frame.device.pipeline_drew(draw.pipeline);
    } else {
        frame.statistics.dropped += 1;
    }
    if live.IS_MEASURING {
        let record := DrawRecord.{
            site,
            pipeline = frame.device.pipeline(draw.pipeline).name,
            section = frame.section,
            count = draw.count,
            instances = draw.instance_count,
            outcome,
            pass = frame.statistics.passes,
            binds_pipeline = frame.statistics.pipeline_binds != binds_before,
        };
        if frame.screen.records.push(record) is .error(_) {
            log.warn("no memory to list a draw", .{});
        }
    }
    return outcome;
};

const Frame.draw_run := fn(frame: *mut Frame, draw: *Draw) -> Outcome {
    let device := frame.device;
    if draw.count == 0 or draw.instance_count == 0 {
        return .nothing_to_draw;
    }
    let mut fragment_bindings := meta.zero(TextureBindings);
    let mut vertex_bindings := meta.zero(TextureBindings);
    if let .some(outcome) := textures_resolve(device, draw.textures, &mut fragment_bindings) {
        return outcome;
    }
    if let .some(outcome) := textures_resolve(device, draw.vertex_textures, &mut vertex_bindings) {
        return outcome;
    }
    let size := frame.surface.size;
    let whole := Rect.{ width = convert.exact(s32, size.x), height = convert.exact(s32, size.y) };
    let scissor := if let .some(wanted) := draw.scissor { rect_cut(wanted, size) } else { whole };
    if scissor.width <= 0 or scissor.height <= 0 {
        return .outside_target;
    }
    if live.IS_MEASURING {
        draw_check(device, draw);
    }
    let variant := device.pipeline_variant(draw.pipeline, &frame.surface.shape);
    if variant.is_refused {
        return .pipeline_refused;
    }
    let pass := frame.pass_open();
    let is_bound := if let .some(bound) := frame.bound.pipeline { bound == draw.pipeline } else { false };
    if not is_bound {
        frame.bound.pipeline = .some(draw.pipeline);
        frame.statistics.pipeline_binds += 1;
    }
    let .some(commands) := frame.commands else {
        return .headless;
    };
    let .some(pipeline) := variant.raw else {
        unreachable("a device gives a pipeline or a reason");
    };
    let .some(open_pass) := pass else {
        frame.bound.pipeline = .none;
        return .pass_refused;
    };
    if not is_bound {
        sdl.SDL_BindGPUGraphicsPipeline(open_pass, pipeline);
    }
    if not frame.bound.scissor.is_same(scissor) {
        frame.bound.scissor = scissor;
        sdl.SDL_SetGPUScissor(open_pass, &.{ x = scissor.x, y = scissor.y, w = scissor.width, h = scissor.height });
    }
    let viewport := draw.viewport.or(whole);
    if not frame.bound.viewport.is_same(viewport) {
        frame.bound.viewport = viewport;
        sdl.SDL_SetGPUViewport(
            open_pass,
            &.{
                x = c_float.(convert.round_nearest(f32, viewport.x)),
                y = c_float.(convert.round_nearest(f32, viewport.y)),
                w = c_float.(convert.round_nearest(f32, viewport.width)),
                h = c_float.(convert.round_nearest(f32, viewport.height)),
                min_depth = 0.0,
                max_depth = 1.0,
            },
        );
    }
    buffer_bind(device, open_pass, 0, draw.vertices, &mut frame.bound.vertices);
    buffer_bind(device, open_pass, 1, draw.instances, &mut frame.bound.instances);
    textures_bind(open_pass, &vertex_bindings, sdl.SDL_BindGPUVertexSamplers);
    textures_bind(open_pass, &fragment_bindings, sdl.SDL_BindGPUFragmentSamplers);
    storage_bind(device, open_pass, draw.vertex_storage, sdl.SDL_BindGPUVertexStorageBuffers);
    storage_bind(device, open_pass, draw.storage, sdl.SDL_BindGPUFragmentStorageBuffers);
    for uniform in draw.vertex_uniforms {
        let count := convert.exact(u32, uniform.bytes.count);
        sdl.SDL_PushGPUVertexUniformData(commands, uniform.slot, uniform.bytes.start, count);
    }
    for uniform in draw.uniforms {
        let count := convert.exact(u32, uniform.bytes.count);
        sdl.SDL_PushGPUFragmentUniformData(commands, uniform.slot, uniform.bytes.start, count);
    }
    if let .some(indices) := draw.indices {
        let is_kept := if let .some(bound) := frame.bound.indices { bound == indices } else { false };
        if not is_kept {
            frame.bound.indices = .some(indices);
            let binding := sdl.SDL_GPUBufferBinding.{ buffer = device.buffer(indices).raw, offset = 0 };
            sdl.SDL_BindGPUIndexBuffer(open_pass, &binding, sdl.SDL_GPU_INDEXELEMENTSIZE_32BIT);
        }
        sdl.SDL_DrawGPUIndexedPrimitives(
            open_pass,
            draw.count,
            draw.instance_count,
            draw.first,
            draw.vertex_offset,
            draw.first_instance,
        );
    } else {
        sdl.SDL_DrawGPUPrimitives(open_pass, draw.count, draw.instance_count, draw.first, draw.first_instance);
    }
    return .drawn;
};

pub const Rect.is_same := fn(left: Rect, right: Rect) -> b8 {
    return left.x == right.x and left.y == right.y and left.width == right.width and left.height == right.height;
};

/// What a debug layer would only say by a number: the draw binds what its shaders take.
const draw_check := fn(device: *Device, draw: *Draw) {
    let shaders := &device.pipeline(draw.pipeline).made;
    assert draw.textures.count == shaders.fragment.samplers;
    assert draw.vertex_textures.count == shaders.vertex.samplers;
    assert draw.storage.count == shaders.fragment.storage_buffers;
    assert draw.vertex_storage.count == shaders.vertex.storage_buffers;
    assert draw.uniforms.count == shaders.fragment.uniform_buffers;
    assert draw.vertex_uniforms.count == shaders.vertex.uniform_buffers;
    for uniform in draw.uniforms {
        assert uniform.type_name == shaders.fragment.uniforms[uniform.slot];
    }
    for uniform in draw.vertex_uniforms {
        assert uniform.type_name == shaders.vertex.uniforms[uniform.slot];
    }
    assert holds(device, draw.vertices, shaders.vertex_type);
    assert holds(device, draw.instances, shaders.instance_type);
};

/// Whether the buffer holds elements of the type, as far as it knows, and is there only where a type is.
const holds := fn(device: *Device, buffer: ?Buffer, type_name: String) -> b8 {
    let .some(bound) := buffer else {
        return type_name == "";
    };
    let element := device.buffer(bound).element;
    return type_name != "" and (element == "" or element == type_name);
};

const buffer_bind := fn(
    device: *Device,
    pass: *mut sdl.SDL_GPURenderPass,
    slot: u32,
    wanted: ?Buffer,
    bound: *mut ?Buffer,
) {
    let .some(buffer) := wanted else {
        return;
    };
    if let .some(before) := *bound and before == buffer {
        return;
    }
    *bound = wanted;
    let binding := sdl.SDL_GPUBufferBinding.{ buffer = device.buffer(buffer).raw, offset = 0 };
    sdl.SDL_BindGPUVertexBuffers(pass, slot, &binding, 1);
};

const textures_bind := fn(pass: *mut $P, resolved: *TextureBindings, $bind: $F) {
    if resolved.count == 0 {
        return;
    }
    bind(pass, 0, &resolved.raws[0], resolved.count);
};

const storage_bind := fn(device: *Device, pass: *mut $P, buffers: Slice(*Buffer), $bind: $F) {
    if buffers.count == 0 {
        return;
    }
    assert buffers.count <= STORAGE_MAX;
    let mut raws: (?*mut sdl.SDL_GPUBuffer)[STORAGE_MAX] = meta.zero((?*mut sdl.SDL_GPUBuffer)[STORAGE_MAX]);
    for index in 0 .. buffers.count {
        raws[index] = device.buffer(buffers[index]).raw;
    }
    bind(pass, 0, &raws[0], convert.exact(u32, buffers.count));
};

/// Every draw of the frame so far, empty in a build that does not measure.
pub const Frame.draws := fn(frame: *Frame) -> Slice(*DrawRecord) {
    return frame.screen.records[..];
};

/// A pass over the whole target, for a pipeline of `fullscreen_vertex`: a filter, a blur, a grade.
pub const Frame.fullscreen := fn(
    frame: *mut Frame,
    pipeline: Pipeline,
    textures: Slice(*Binding) = .{},
    uniforms: Slice(*Uniform) = .{},
    site: meta.Location = meta.caller(),
) -> Result(Outcome, Error) {
    return frame.fullscreen_within(pipeline, textures, uniforms, .none, site);
};

/// `fullscreen` that shades only the pixels of `scissor`, in the target's own, `.none` for all of them: a blur of one
/// panel costs the panel and not the target.
pub const Frame.fullscreen_within := fn(
    frame: *mut Frame,
    pipeline: Pipeline,
    textures: Slice(*Binding),
    uniforms: Slice(*Uniform),
    scissor: ?Rect,
    site: meta.Location,
) -> Result(Outcome, Error) {
    let vertices := outputs.fullscreen_buffer(frame.device)!;
    return .value(frame.draw(.{ pipeline, vertices = .some(vertices), textures, uniforms, scissor, count = 3 }, site));
};

/// Uploads inside the frame, before the draws that follow. End it before the next draw.
pub const Frame.copy := fn(frame: *mut Frame) -> Copy {
    frame.pass_end();
    return frame.device.copy_on(frame.commands, false);
};

/// One run of a compute shader.
pub const Dispatch := struct {
    pipeline: ComputePipeline;
    textures: Slice(*Binding) = .{};
    storage: Slice(*Buffer) = .{};
    written_textures: Slice(*Texture) = .{};
    written_buffers: Slice(*Buffer) = .{};
    uniforms: Slice(*Uniform) = .{};
    /// Workgroups each way, not invocations. 0 counts as 1.
    groups: u32x3;
};

/// A trap in the shader ends the program with the shader's own site, a frame or a few after it.
pub const Frame.compute := fn(frame: *mut Frame, dispatch: Dispatch, site: meta.Location = meta.caller()) -> Outcome {
    let outcome := frame.compute_run(&dispatch, site);
    if outcome.is_drawn() {
        frame.statistics.dispatches += 1;
        frame.device.compute_pipeline_ran(dispatch.pipeline);
    } else {
        frame.statistics.dropped += 1;
    }
    return outcome;
};

/// The dispatch binds what its shader takes, all but the buffer for traps.
const dispatch_check := fn(shader: *pipelines.ComputeShader, dispatch: *Dispatch) {
    let own_count: u32 = if shader.trap_read is .some(_) { 1 } else { 0 };
    assert dispatch.textures.count == shader.stage.samplers;
    assert dispatch.storage.count == shader.stage.storage_buffers;
    assert dispatch.written_textures.count == shader.written_textures;
    assert dispatch.written_buffers.count + own_count == shader.written_buffers;
    assert dispatch.uniforms.count == shader.stage.uniform_buffers;
    for uniform in dispatch.uniforms {
        assert uniform.type_name == shader.stage.uniforms[uniform.slot];
    }
};

const Frame.compute_run := fn(frame: *mut Frame, dispatch: *Dispatch, site: meta.Location) -> Outcome {
    let device := frame.device;
    let mut bindings := meta.zero(TextureBindings);
    if let .some(outcome) := textures_resolve(device, dispatch.textures, &mut bindings) {
        return outcome;
    }
    let entry := device.compute_pipeline(dispatch.pipeline);
    if live.IS_MEASURING {
        dispatch_check(&entry.made, dispatch);
    }
    frame.pass_end();
    let trap_place: ?reports.Place = if let .some(read) := entry.made.trap_read {
        switch reports.open(device, frame.screen, frame.commands, entry.name, read, site) {
            case .value(place): { .some(place) };
            case .error(failure): {
                if not device.is_lost {
                    log.error(
                        "a compute shader has no buffer to report traps in, so it does not run",
                        .{ pipeline = entry.name.text(), failure = f"{failure}" },
                    );
                }
                return .memory_refused;
            };
        }
    } else {
        .none
    };
    let .some(commands) := frame.commands else {
        return .headless;
    };
    let .some(pipeline) := entry.raw else {
        unreachable("a device gives a pipeline or none is listed");
    };
    let mut textures := meta.zero(sdl.SDL_GPUStorageTextureReadWriteBinding[STORAGE_MAX]);
    for index in 0 .. dispatch.written_textures.count {
        textures[index].texture = device.texture(dispatch.written_textures[index]).raw;
    }
    let mut buffers := meta.zero(sdl.SDL_GPUStorageBufferReadWriteBinding[STORAGE_MAX]);
    for index in 0 .. dispatch.written_buffers.count {
        buffers[index].buffer = device.buffer(dispatch.written_buffers[index]).raw;
    }
    let mut buffer_count := convert.exact(u32, dispatch.written_buffers.count);
    if let .some(place) := trap_place {
        buffers[buffer_count].buffer = place.buffer;
        buffer_count += 1;
    }
    let opened := sdl.SDL_BeginGPUComputePass(
        commands,
        &textures[0],
        convert.exact(u32, dispatch.written_textures.count),
        &buffers[0],
        buffer_count,
    );
    let .some(pass) := opened else {
        if trap_place is .some(_) {
            reports.withdraw(device);
        }
        return .pass_refused;
    };
    sdl.SDL_BindGPUComputePipeline(pass, pipeline);
    textures_bind(pass, &bindings, sdl.SDL_BindGPUComputeSamplers);
    storage_bind(device, pass, dispatch.storage, sdl.SDL_BindGPUComputeStorageBuffers);
    for uniform in dispatch.uniforms {
        let count := convert.exact(u32, uniform.bytes.count);
        sdl.SDL_PushGPUComputeUniformData(commands, uniform.slot, uniform.bytes.start, count);
    }
    let groups := dispatch.groups;
    sdl.SDL_DispatchGPUCompute(pass, math.max(groups.x, 1), math.max(groups.y, 1), math.max(groups.z, 1));
    sdl.SDL_EndGPUComputePass(pass);
    if let .some(place) := trap_place {
        reports.collect(device, commands, place);
    }
    return .drawn;
};

/// Names what follows: in RenderDoc, in the list of draws and, while the device measures, as a time of its own. Returns
/// the name before it, to be put back.
pub const Frame.section_set := fn(frame: *mut Frame, name: Label) -> Label {
    let before := frame.section;
    if before.text() == name.text() {
        return before;
    }
    if frame.commands_window is .some(_) {
        frame.commands_cut();
    }
    frame.section = name;
    if frame.device.has_names and let .some(commands) := frame.commands {
        sdl.SDL_InsertGPUDebugLabel(commands, name.c_text());
    }
    return before;
};

/// Submits what was recorded, to be timed, and goes on in another command buffer.
const Frame.commands_cut := fn(frame: *mut Frame) {
    frame.pass_end();
    let next := switch frame.device.commands_acquire() {
        case .value(taken): { taken };
        case .error(refusal): {
            // The same one goes on, and the two sections are timed as one.
            if not frame.device.is_lost {
                log.warn("a section of the frame is not timed on its own", .{ reason = refusal.reason });
            }
            return;
        };
    };
    let submitted := timing.submit(frame.device, frame.commands, frame.section);
    if let .error(refusal) := submitted and not frame.device.is_lost {
        log.error("a section of the frame was not submitted", .{ reason = refusal.reason });
    }
    frame.commands = next;
};

/// The scene is drawn, and what follows covers it: an interface, a cursor. High dynamic range lifts the scene alone.
pub const Frame.scene_end := fn(frame: *mut Frame) {
    let screen := frame.screen;
    if not screen.has_high_dynamic_range() or not frame.surface.is_screen or frame.has_scene_mark {
        return;
    }
    let made := screen.pipeline_kept(&mut screen.mask, &outputs.MASK, .{ name = "scene mark", blend = .alpha_replace });
    if let .some(pipeline) := made and let .value(outcome) := frame.fullscreen(pipeline) {
        frame.has_scene_mark = outcome.is_drawn();
    }
};

/// The pipeline in `held`, made at its first use.
const Screen.pipeline_kept := fn(
    screen: *mut Screen,
    held: *mut ?Pipeline,
    shaders: *pipelines.Shaders,
    options: pipelines.PipelineOptions,
) -> ?Pipeline {
    if *held is .none {
        // The device logs a refusal once and remembers it.
        if let .value(made) := screen.device.pipeline_create(shaders, options) {
            *held = .some(made);
        }
    }
    return *held;
};

/// Submits the frame to the window. The pointer is dead after it.
pub const Frame.end := fn(frame: *mut Frame) -> Result(void, Error) {
    @trace("gpu frame end") {
        let screen := frame.screen;
        let device := frame.device;
        if not frame.surface.is_screen {
            frame.target_set(.none);
        }
        frame.target_finish();
        let is_repeated := screen.skips_next and screen.kept is .some(_);
        screen.skips_next = false;
        if screen.kept_frames > 0 and not is_repeated {
            // The picture just drawn is the one kept, and the next is drawn over the older.
            let drawn := screen.scene;
            screen.scene = screen.kept;
            screen.kept = drawn;
        }
        let shown := if is_repeated or screen.kept_frames > 0 { screen.kept } else { screen.scene };
        let download: ?*mut sdl.SDL_GPUTransferBuffer = if screen.capture.is_wanted {
            frame.capture_record(shown)
        } else {
            .none
        };
        let mut submitted: Result(void, tables.Refused) = .value(.{});
        if frame.commands_window is .some(_) {
            submitted = timing.submit(device, frame.commands, frame.section);
            frame.commands = frame.commands_window;
            frame.commands_window = .none;
        }
        if let .some(picture) := shown {
            frame.present(picture);
        }
        let has_reports := reports.is_awaited(device, screen);
        let ended := device.submit(frame.commands, download is .some(_) or has_reports);
        let fence: ?*mut sdl.SDL_GPUFence = if let .value(given) := ended { given } else { .none };
        frame.statistics.uploads = device.numbers.uploads - frame.uploads_before;
        frame.statistics.upload_bytes = device.numbers.uploaded_bytes - frame.upload_bytes_before;
        frame.statistics.recorded = context.clock.elapsed() - frame.began;
        frame.statistics.is_repeated = is_repeated;
        screen.last = frame.statistics;
        screen.statistics_show();
        let drawn := screen.records;
        screen.records = screen.records_last;
        screen.records_last = drawn;
        screen.frame = .none;
        device.frames_open -= 1;
        device.retired_release();
        if ended is .value(_) {
            device.frame_submitted();
        }
        if let .some(raw) := download {
            if ended is .value(_) {
                screen.capture_finish(raw, fence);
            } else if let .some(gpu) := device.raw {
                sdl.SDL_ReleaseGPUTransferBuffer(gpu, raw);
                device.numbers.transfer_bytes -= capture_bytes(screen.size);
            }
        }
        if has_reports {
            reports.submitted(device, screen, fence);
        } else if let .some(raw) := fence and let .some(gpu) := device.raw {
            sdl.SDL_ReleaseGPUFence(gpu, raw);
        }
        if let .error(first) := submitted {
            if let .error(second) := ended and not device.is_lost {
                log.error("the end of a frame was refused too", .{ reason = second.reason });
            }
            return .error(first);
        }
        _ = ended!;
    }
};

const Screen.statistics_show := fn(screen: *mut Screen) {
    let last := &screen.last;
    context.live.set(screen.object, FRAMES, last.number);
    context.live.set(screen.object, DRAWS, last.draws);
    context.live.set(screen.object, DROPPED, last.dropped);
    context.live.set(screen.object, PASSES, last.passes);
    context.live.set(screen.object, WAITED, last.waited);
    context.live.set(screen.object, RECORDED, last.recorded);
    log.gauge("gpu.draws", last.draws);
    log.gauge("gpu.dropped_draws", last.dropped);
    log.gauge("gpu.passes", last.passes);
    log.gauge("gpu.pipeline_binds", last.pipeline_binds);
    log.gauge("gpu.upload_bytes", last.upload_bytes);
    log.histogram("gpu.waited", last.waited.nanoseconds());
    log.histogram("gpu.recorded", last.recorded.nanoseconds());
};

/// What the display shows as the white of a page, in the linear light SDL's windows take, and how many times brighter
/// it gets. Both change as the window moves to another display.
const DisplayLight := struct {
    white: f32 = 1.0;
    headroom: f32 = f32.infinity;
};

const display_light := fn(view: *window.Window) -> DisplayLight {
    let .some(raw) := view.raw else {
        return .{};
    };
    let properties := sdl.SDL_GetWindowProperties(raw);
    return .{
        white = f32.(sdl.SDL_GetFloatProperty(properties, sdl.SDL_PROP_WINDOW_SDR_WHITE_LEVEL_FLOAT, 1.0)),
        headroom = f32.(sdl.SDL_GetFloatProperty(
            properties,
            sdl.SDL_PROP_WINDOW_HDR_HEADROOM_FLOAT,
            c_float.(f32.infinity),
        )),
    };
};

/// From the picture to the window's texture.
const Frame.present := fn(frame: *mut Frame, picture: Texture) {
    let screen := frame.screen;
    let window_size := frame.screen.size;
    let mut surface := Surface.{ size = window_size };
    surface.colors[0] = frame.swapchain;
    _ = surface.shape.colors.push(screen.claim.format);
    if screen.has_high_dynamic_range() {
        let range := screen.options.high_dynamic_range.or(.{});
        let display := display_light(screen.view);
        let is_linear := screen.claim.composition == sdl.SDL_GPU_SWAPCHAINCOMPOSITION_HDR_EXTENDED_LINEAR;
        let options := outputs.OutputUniform.{
            encoding = meta.enum_value(if is_linear { outputs.Encoding.linear } else { outputs.Encoding.perceptual }),
            // Past what the display has left above white it would cut the highlight flat.
            peak = math.max(math.min(range.peak, display.headroom), 1.0),
            highlight = range.highlight,
            paper_white_nits = range.paper_white_nits,
            paper_white_linear = display.white,
            is_masked = if frame.has_scene_mark { 1 } else { 0 },
        };
        let made := screen.pipeline_kept(
            &mut screen.output,
            &outputs.OUTPUT,
            .{ name = "window output", blend = .none },
        );
        frame.surface = surface;
        frame.clear = .none;
        frame.clears_depth = false;
        if let .some(pipeline) := made {
            let source := Binding.{ texture = picture, sampler = .some(.{ filter = .nearest }) };
            let uniform := pipelines.uniform_of(outputs.OUTPUT, .fragment, 0, &options);
            if let .value(outcome) := frame.fullscreen(pipeline, slice.of_one(&source), slice.of_one(&uniform)) {
                frame.pass_end();
                if outcome.is_drawn() {
                    return;
                }
            }
        }
        // Without the encoding the picture would be shown wrong for good.
        log.error(
            "high dynamic range cannot be drawn, so the window goes back to without",
            .{ window = screen.view.title() },
        );
        screen.options.high_dynamic_range = .none;
        return;
    }
    if let .some(commands) := frame.commands and frame.swapchain is .some(_) {
        let mut blit := meta.zero(sdl.SDL_GPUBlitInfo);
        blit.source.texture = frame.device.texture(picture).raw;
        blit.source.w = window_size.x;
        blit.source.h = window_size.y;
        blit.destination.texture = frame.swapchain;
        blit.destination.w = window_size.x;
        blit.destination.h = window_size.y;
        blit.load_op = sdl.SDL_GPU_LOADOP_DONT_CARE;
        blit.filter = sdl.SDL_GPU_FILTER_NEAREST;
        sdl.SDL_BlitGPUTexture(commands, &blit);
    }
};

// Captures.

const capture_bytes := fn(size: u32x2) -> u64 {
    return u64.(size.x) * size.y * 4;
};

/// Copies the finished picture to where the program can read it.
const Frame.capture_record := fn(frame: *mut Frame, picture: ?Texture) -> ?*mut sdl.SDL_GPUTransferBuffer {
    let screen := frame.screen;
    let table := &mut context.gpu.table;
    let .some(shown) := picture else {
        // Requested while the frame was open and drawn to the window. The next one is drawn where it can be read.
        return .none;
    };
    screen.capture.is_wanted = false;
    let mut information := meta.zero(sdl.SDL_GPUTransferBufferCreateInfo);
    information.usage = sdl.SDL_GPU_TRANSFERBUFFERUSAGE_DOWNLOAD;
    information.size = screen.size.x * screen.size.y * 4;
    let made := switch table.transfer_create(frame.device.raw, &information) {
        case .value(raw): { raw };
        case .error(refusal): {
            log.error("no memory to capture a frame into", .{ reason = refusal.reason });
            return .none;
        };
    };
    if made is .some(_) {
        frame.device.numbers.transfer_bytes += capture_bytes(screen.size);
    }
    if let .some(commands) := frame.commands and let .some(pass) := sdl.SDL_BeginGPUCopyPass(commands) {
        let source := sdl.SDL_GPUTextureRegion.{
            texture = frame.device.texture(shown).raw,
            mip_level = 0,
            layer = 0,
            x = 0,
            y = 0,
            z = 0,
            w = screen.size.x,
            h = screen.size.y,
            d = 1,
        };
        let destination := sdl.SDL_GPUTextureTransferInfo.{
            transfer_buffer = made,
            offset = 0,
            pixels_per_row = 0,
            rows_per_layer = 0,
        };
        sdl.SDL_DownloadFromGPUTexture(pass, &source, &destination);
        sdl.SDL_EndGPUCopyPass(pass);
    }
    return made;
};

/// Waits for the frame, which a capture alone does, and takes its pixels.
const Screen.capture_finish := fn(
    screen: *mut Screen,
    download: *mut sdl.SDL_GPUTransferBuffer,
    fence: ?*mut sdl.SDL_GPUFence,
) {
    let raw := screen.device.raw;
    if let .error(refusal) := screen.capture_take(download, fence) and not screen.device.is_lost {
        log.error("a frame was not captured", .{ failure = f"{refusal}" });
    }
    if let .some(gpu) := raw {
        sdl.SDL_ReleaseGPUTransferBuffer(gpu, download);
        screen.device.numbers.transfer_bytes -= capture_bytes(screen.size);
    }
};

const Screen.capture_take := fn(
    screen: *mut Screen,
    download: *mut sdl.SDL_GPUTransferBuffer,
    fence: ?*mut sdl.SDL_GPUFence,
) -> Result(void, Error) {
    let table := &mut context.gpu.table;
    let raw := screen.device.raw;
    screen.device.fence_wait(fence)!;
    let .some(start) := table.transfer_map(raw, .some(download), false)! else {
        return;
    };
    defer {
        if let .some(gpu) := raw {
            sdl.SDL_UnmapGPUTransferBuffer(gpu, download);
        }
    }
    let .some(memory) := &mut screen.capture.memory else {
        return;
    };
    let count := u64.(screen.size.x) * screen.size.y * 4;
    let .some(image) := outputs.image_read(memory, .{ start, count }, screen.size, screen.format)! else {
        log.error("a frame of this window's format cannot be captured", .{ format = f"{screen.format}" });
        return;
    };
    screen.capture.image = .some(image);
    if screen.capture.expects_drawing and not image.is_drawn() {
        log.error(
            "a captured frame is of a single color",
            .{ window = screen.view.title(), path = screen.capture.path.or("") },
        );
    }
    if let .some(path) := screen.capture.path {
        image.write(path)!;
        log.info("a frame was captured", .{ path, width = image.width, height = image.height });
    }
};
