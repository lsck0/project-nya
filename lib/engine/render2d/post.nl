//! Effects over a finished picture: what is drawn between `post_begin` and `post_end` goes into a texture of its own
//! and through the effects onto the target.
//!
//! ```nya
//! const LOOK: render2d.Post = .{ bloom = .some(.{}), vignette = .some(.{ amount = 0.35 }) };
//!
//! render2d.post_begin(view, &LOOK);
//! // The scene.
//! render2d.post_end(view);
//! // An interface, which no effect touches.
//! ```
//!
//! An effect that is `.none`, or that the player switched off in `engine/settings`, costs nothing. They run in the
//! order `Post` declares them, the program's own passes before `bloom`. The effects that only change a pixel by itself,
//! from `speed_lines` to `crt`, are one last pass that draws over the target, as one picture is shown. An effect that
//! reads depth or normals, as ambient occlusion does, belongs to the 3D renderer, which gives it to `post_end` as a
//! pass.
scope post;

const cameras := scope "engine/render2d/camera";
const canvases := scope "engine/render2d/canvas";
const convert := scope "std/convert";
const gpu := scope "engine/gpu";
const list := scope "std/list";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const sdl := scope "sdl";
const settings := scope "engine/settings";
const slice := scope "std/slice";
const window := scope "engine/window";

const .{ Canvas } := canvases;
const .{ BLACK, Color, WHITE } := scope "std/color";

const CLEAR: f32x4 = .{ 0.0, 0.0, 0.0, 0.0 };

/// The weights of the luma that edges and glows are found by.
const LUMA: f32x3 = .{ 0.299, 0.587, 0.114 };

/// Between pictures of this module: linear, and the edge goes on past the edge.
const SAMPLER: gpu.SamplerOptions = .{};

// What a program sets.

pub const Post := struct {
    /// Sharp in a band across the picture and soft above and below it, which makes a scene look like a model.
    tilt_shift: ?TiltShift = .none;
    /// Hot air rising from the picture's lower edge. Off for a player who asked for less motion.
    heat_shimmer: ?HeatShimmer = .none;
    /// Eyes that get used to the dark and the light.
    eye_adaptation: ?EyeAdaptation = .none;
    /// Smooths the edges in the picture, whatever drew them.
    antialias: ?Antialias = .none;
    /// A glow around what is bright.
    bloom: ?Bloom = .none;
    speed_lines: ?SpeedLines = .none;
    vignette: ?Vignette = .none;
    /// Colors looked up in a table.
    grade: ?Grade = .none;
    pixelate: ?Pixelate = .none;
    is_grayscale: b8 = false;
    /// An old screen, last of all.
    crt: ?Crt = .none;
};

pub const TiltShift := struct {
    /// The band's middle, 0 at the top and 1 at the bottom.
    center: f32 = 0.5;
    /// Half its height, as a part of the picture's.
    band: f32 = 0.08;
    /// How far past the band the blur is full.
    falloff: f32 = 0.24;
    /// Of the blur, in pixels, up to 24.
    radius: f32 = 10.0;
    /// Steps from sharp to soft, up to 16.
    layers: u32 = 3;
};

pub const HeatShimmer := struct {
    /// The largest pull, as a part of the picture's height. Past 0.05 the picture tears.
    strength: f32 = 0.004;
    /// How fast the ripples rise, in heights a second.
    speed: f32 = 0.15;
    /// Ripples down the picture. They are twice as wide as high.
    scale: f32 = 24.0;
    /// How much of the height shimmers, from the bottom up.
    band: f32 = 0.5;
};

pub const EyeAdaptation := struct {
    /// The mean brightness the picture is brought to.
    key: f32 = 0.25;
    /// Limits, so that a cave does not turn gray nor a snow field white.
    exposure_min: f32 = 0.5;
    exposure_max: f32 = 2.0;
    /// Nine tenths of the way to a darker and to a brighter scene.
    dark_seconds: f32 = 3.0;
    bright_seconds: f32 = 1.0;
    /// How much color goes as the exposure rises, 0 to 1.
    saturation: f32 = 0.2;
};

pub const Antialias := struct {
    /// How much a speck of one pixel is smoothed, 0 to 1.
    subpixel: f32 = 0.75;
    /// How much of the brightest neighbor a step has to be to count as an edge.
    threshold: f32 = 0.125;
};

pub const Bloom := struct {
    /// The luma past which a pixel glows.
    threshold: f32 = 0.75;
    intensity: f32 = 1.0;
    /// Pixels between the blur's taps, up to 8.
    spread: f32 = 3.0;
};

/// Spikes that point at where the view is heading, drawn anew a few times a second as in animation.
pub const SpeedLines := struct {
    /// How many show and how far they reach in, 0 to 1.
    amount: f32 = 0.5;
    /// Where they meet, from the top left.
    center: f32x2 = .{ 0.5, 0.5 };
    /// How many fit around the circle.
    density: f32 = 140.0;
    /// The free middle at the full amount, as a part of the height.
    clear_radius: f32 = 0.28;
    color: Color = WHITE;
    drawings_per_second: f32 = 12.0;
};

pub const Vignette := struct {
    /// How far the corners go to the color, 0 to 1.
    amount: f32 = 0.35;
    /// Where it starts, from the middle in heights of the picture.
    radius: f32 = 0.45;
    /// From there to the full amount.
    softness: f32 = 0.45;
    color: Color = BLACK;
};

pub const Grade := struct {
    /// `asset.Lut.texture`: the slices of a color cube beside each other, blue across them. The table also holds what
    /// helps a player who does not see a color, `asset.LutOptions.vision`.
    table: gpu.Texture;
    strength: f32 = 1.0;
};

pub const Pixelate := struct {
    /// Blocks across and down.
    blocks: f32x2 = .{ 320.0, 180.0 };
};

pub const Crt := struct {
    curvature: f32 = 0.15;
    /// Dark lines down the picture.
    scanlines: f32 = 240.0;
    scanline_strength: f32 = 0.3;
    /// How far red and blue stand apart at the edge, 0 for none.
    aberration: f32 = 0.3;
};

/// A pass of the program's own or of another module.
///
/// ```nya
/// const RIPPLE := gpu.shaders(gpu.fullscreen_vertex, ripple_fragment);
///
/// let ripple: render2d.Pass = .{ name = "ripple", shaders = &RIPPLE, uniforms = slice.of_one(&given) };
/// render2d.post_end(view, slice.of_one(&ripple));
/// ```
///
/// The fragment function takes a `gpu.FullscreenVarying`, the picture as its sampler 0 with alpha multiplied in, and
/// what stands here after it.
pub const Pass := struct {
    /// In the list of draws and of times.
    name: String;
    shaders: *gpu.Shaders;
    textures: Slice(*gpu.Binding) = .{};
    uniforms: Slice(*gpu.Uniform) = .{};
    /// A pass into a texture beside the picture, which the next passes may name, and the picture goes on unchanged.
    target: ?gpu.Texture = .none;
};

// The chain.

const STEP_TEXTURES: u64 = 4;
const STEPS_MAX: u64 = 16;

/// Passes that ran, by name, in their order.
pub const Steps := list.Fixed(String, STEPS_MAX);

/// The textures a window's effects take, kept from frame to frame.
pub const Chain := struct {
    options: Post = .{};
    is_open: b8 = false;
    /// With the screen's samples, `.none` where it has one.
    drawn: ?gpu.Texture = .none;
    picture: ?gpu.Texture = .none;
    depth: ?gpu.Texture = .none;
    /// The other one of the two that passes go back and forth between.
    between: ?gpu.Texture = .none;
    half: ?gpu.Texture = .none;
    /// What the eyes are used to, now and a frame before.
    adapted: (?gpu.Texture)[2] = .{ .none, .none };
    adapted_latest: u64 = 0;
    is_adapted: b8 = false;
    bloom_shown: f32 = 0.0;
    /// What ran in the last frame, in its order.
    steps: Steps = .{};
    size: u32x2 = .{ 0, 0 };
};

pub const Chain.release := fn(chain: *mut Chain, device: *mut gpu.Device) {
    texture_drop(device, &mut chain.drawn);
    texture_drop(device, &mut chain.picture);
    texture_drop(device, &mut chain.depth);
    texture_drop(device, &mut chain.between);
    texture_drop(device, &mut chain.half);
    texture_drop(device, &mut chain.adapted[0]);
    texture_drop(device, &mut chain.adapted[1]);
    *chain = .{ options = chain.options };
};

const texture_drop := fn(device: *mut gpu.Device, held: *mut ?gpu.Texture) {
    if let .some(texture) := *held {
        device.texture_release(texture);
    }
    *held = .none;
};

/// Where the scene is drawn: as many samples as the target around it has, and depth where that has it, so that a scene
/// looks the same with effects as without.
const Chain.target_make := fn(
    chain: *mut Chain,
    device: *mut gpu.Device,
    shape: *gpu.TargetShape,
    size: u32x2,
) -> Result(gpu.Target, gpu.Error) {
    let format := shape.colors[0];
    if chain.size.x != size.x or chain.size.y != size.y {
        chain.release(device);
        chain.size = size;
    }
    // Each by what it is itself, since a target may have no depth, and either changes without the other.
    if let .some(before) := chain.drawn and not is_alike(device.texture(before), shape.samples, format) {
        texture_drop(device, &mut chain.drawn);
    }
    if let .some(before) := chain.depth {
        let is_kept := if let .some(depth_format) := shape.depth {
            is_alike(device.texture(before), shape.samples, depth_format)
        } else {
            false
        };
        if not is_kept {
            texture_drop(device, &mut chain.depth);
        }
    }
    let picture := canvases.target_ensure(device, &mut chain.picture, "scene", size, format)!;
    let mut target: gpu.Target = .{};
    if shape.samples > 1 {
        if chain.drawn is .none {
            chain.drawn = .some(
                device.texture_create(
                    .{
                        name = "scene samples",
                        width = size.x,
                        height = size.y,
                        samples = shape.samples,
                        format,
                        usage = sdl.SDL_GPU_TEXTUREUSAGE_COLOR_TARGET,
                    },
                )!,
            );
        }
        _ = target.colors.push(chain.drawn.or(picture));
        _ = target.resolves.push(picture);
    } else {
        texture_drop(device, &mut chain.drawn);
        _ = target.colors.push(picture);
    }
    if let .some(depth_format) := shape.depth {
        if chain.depth is .none {
            chain.depth = .some(
                device.texture_create(
                    .{
                        name = "scene depth",
                        width = size.x,
                        height = size.y,
                        samples = shape.samples,
                        format = depth_format,
                        usage = sdl.SDL_GPU_TEXTUREUSAGE_DEPTH_STENCIL_TARGET,
                    },
                )!,
            );
        }
        target.depth = chain.depth;
    }
    return .value(target);
};

const is_alike := fn(entry: *gpu.TextureEntry, samples: u32, format: sdl.SDL_GPUTextureFormat) -> b8 {
    return entry.samples == samples and entry.format == format;
};

/// What follows goes into the scene's texture. Where that cannot be made it goes where it went and the effects are left
/// out, with a line in the log.
pub const post_begin := fn(view: *mut window.Window, options: *Post, site: meta.Location = meta.caller()) {
    let .some(canvas) := canvases.canvas_of(view) else {
        return;
    };
    canvas.chain.options = *options;
    let .some(frame) := canvas.frame else {
        canvas.drop("post_begin", .no_frame, site);
        return;
    };
    if canvas.chain.is_open {
        log.warn("post_begin was called again before post_end", .{ window = view.title() });
        return;
    }
    let shape := *frame.target_shape();
    if shape.colors.count == 0 {
        // A headless device has no target to match, and nothing is drawn.
        return;
    }
    let before := frame.device.purpose_set(gpu.Label.of("post"));
    let made := canvas.chain.target_make(frame.device, &shape, frame.target_size());
    _ = frame.device.purpose_set(before);
    switch made {
        // Transparent, since what is there already shows through where the scene leaves it free.
        case .value(target): { canvas.chain.is_open = canvas.target_push(target, .some(CLEAR)); };
        case .error(failure): {
            log.error("a scene is drawn without its effects", .{ failure = f"{failure}" });
            canvas.drop("post_begin", .out_of_memory, site);
        };
    }
};

/// Whether draws go into the scene's texture now.
pub const post_is_open := fn(view: *mut window.Window) -> b8 {
    return if let .some(canvas) := canvases.canvas_of(view) { canvas.chain.is_open } else { false };
};

/// The effects that ran in the last `post_end`, by name. Their times are the sections of `gpu.Device.times_read`.
pub const post_steps := fn(view: *mut window.Window) -> Slice(*String) {
    return if let .some(canvas) := canvases.canvas_of(view) { canvas.chain.steps.view() } else { .{} };
};

const StepTarget := union {
    /// The next picture.
    picture;
    beside: gpu.Texture;
};

/// Where the picture stands on its way through the passes.
const Walk := struct {
    canvas: *mut Canvas;
    frame: *mut gpu.Frame;
    site: meta.Location;
    /// What the next pass reads.
    source: gpu.Texture;
    /// Where it writes.
    destination: gpu.Texture;
    steps: *mut Steps;
};

/// Runs one pass and returns whether it was drawn. One that reads what a pass before it failed to draw is left out, and
/// so is what reads that one's.
const Walk.step := fn(
    walk: *mut Walk,
    name: String,
    shaders: *gpu.Shaders,
    extra: Slice(*gpu.Binding),
    uniforms: Slice(*gpu.Uniform),
    target: StepTarget = .picture,
) -> b8 {
    let is_drawn := walk.pass_draw(name, shaders, extra, uniforms, target);
    if let .beside(texture) := target {
        walk.canvas.stale_set(texture, not is_drawn);
    }
    return is_drawn;
};

/// Remembers for the rest of the frame whether the texture lacks what was to be drawn into it.
const Canvas.stale_set := fn(canvas: *mut Canvas, texture: gpu.Texture, is_stale: b8) {
    for index in 0 .. canvas.stale.count {
        if canvas.stale[index] == texture {
            if not is_stale {
                _ = canvas.stale.remove_swap(index);
            }
            return;
        }
    }
    if is_stale and canvas.stale.push(texture) is .error(_) {
        log.error("more passes failed than are remembered, so a later one may show an old picture", .{});
    }
};

const Canvas.is_stale := fn(canvas: *Canvas, texture: gpu.Texture) -> b8 {
    for known in canvas.stale.view() {
        if *known == texture {
            return true;
        }
    }
    return false;
};

const Walk.pass_draw := fn(
    walk: *mut Walk,
    name: String,
    shaders: *gpu.Shaders,
    extra: Slice(*gpu.Binding),
    uniforms: Slice(*gpu.Uniform),
    target: StepTarget,
) -> b8 {
    for binding in extra {
        if walk.canvas.is_stale(binding.texture) {
            walk.canvas.drop(name, .input_missing, walk.site);
            return false;
        }
    }
    let .some(pipeline) := canvases.pipeline_of(walk.frame.device, shaders, .none) else {
        walk.canvas.drop(name, .shader_refused, walk.site);
        return false;
    };
    let mut textures: list.Fixed(gpu.Binding, STEP_TEXTURES) = .{};
    _ = textures.push(.{ texture = walk.source, sampler = .some(SAMPLER) });
    for binding in extra {
        if textures.push(*binding) is .error(_) {
            log.error("a pass reads more textures than one can", .{ pass = name, most = STEP_TEXTURES });
            return false;
        }
    }
    let into := switch target {
        case .picture: { walk.destination };
        case .beside(texture): { texture };
    };
    let section := walk.frame.section_set(gpu.Label.of(name));
    walk.frame.target_set(.some(&gpu.target_of(into)), .some(CLEAR));
    let drawn := walk.frame.fullscreen(pipeline, textures.view(), uniforms, walk.site);
    _ = walk.frame.section_set(section);
    switch drawn {
        case .value(outcome): {
            // The device lists why.
            if not outcome.is_drawn() {
                return false;
            }
        };
        case .error(failure): {
            log.error("a pass was not drawn", .{ pass = name, failure = f"{failure}" });
            return false;
        };
    }
    if walk.steps.push(name) is .error(_) {
        log.warn("more passes ran than are listed", .{ most = STEPS_MAX });
    }
    if target is .picture {
        walk.destination = walk.source;
        walk.source = into;
    }
    return true;
};

const Walk.passes := fn(walk: *mut Walk, passes: Slice(*Pass)) {
    for pass in passes {
        let target: StepTarget = if let .some(beside) := pass.target { .beside(beside) } else { .picture };
        _ = walk.step(pass.name, pass.shaders, pass.textures, pass.uniforms, target);
    }
};

/// What `passes_run` left.
pub const Passed := struct {
    /// One of the two textures it was given.
    picture: gpu.Texture;
    steps: Steps = .{};
};

/// Runs passes over a picture of the caller's own, for a module whose scene is not drawn between `post_begin` and
/// `post_end`. They go back and forth between `picture` and `between`, two textures alike. Draws go where they went
/// before.
pub const passes_run := fn(
    view: *mut window.Window,
    picture: gpu.Texture,
    between: gpu.Texture,
    passes: Slice(*Pass),
    site: meta.Location = meta.caller(),
) -> Passed {
    let mut passed: Passed = .{ picture };
    let .some(canvas) := canvases.canvas_of(view) else {
        return passed;
    };
    let .some(frame) := canvas.frame else {
        return passed;
    };
    canvas.flush(.target);
    let mut walk: Walk = .{ canvas, frame, site, source = picture, destination = between, steps = &mut passed.steps };
    walk.passes(passes);
    passed.picture = walk.source;
    canvas.target_resume();
    return passed;
};

/// Runs the effects and puts the picture where the scene would have gone. `passes` run in their order after
/// `antialias`.
pub const post_end := fn(view: *mut window.Window, passes: Slice(*Pass) = .{}, site: meta.Location = meta.caller()) {
    let .some(canvas) := canvases.canvas_of(view) else {
        return;
    };
    let .some(frame) := canvas.frame else {
        return;
    };
    let chain := &mut canvas.chain;
    if not chain.is_open {
        return;
    }
    chain.is_open = false;
    chain.steps.clear();
    // Back to the target around the scene, by which the scene's samples become one.
    canvas.target_pop();
    let .some(picture) := chain.picture else {
        return;
    };
    @trace("post effects") {
        let mut last := picture;
        let mut finish := Finish.empty();
        let device := frame.device;
        let format := device.texture(picture).format;
        let before := device.purpose_set(gpu.Label.of("post"));
        switch canvases.target_ensure(device, &mut chain.between, "scene between", chain.size, format) {
            case .value(between): {
                let mut walk: Walk = .{
                    canvas,
                    frame,
                    site,
                    source = picture,
                    destination = between,
                    steps = &mut chain.steps,
                };
                finish = effects_run(&mut walk, chain, passes);
                last = walk.source;
            };
            case .error(failure): { log.error("a scene has no effects", .{ failure = f"{failure}" }); };
        }
        _ = device.purpose_set(before);
        canvas.target_resume();
        // Over what was there before the scene, as if it had been drawn there. The last effects draw it themselves.
        let is_finished := finish.names.count > 0 and finish.draw(canvas, frame, last, site);
        if is_finished {
            for name in finish.names.view() {
                if chain.steps.push(*name) is .error(_) {
                    log.warn("more passes ran than are listed", .{ most = STEPS_MAX });
                }
            }
        } else if let .some(pipeline) := canvases.pipeline_of(device, &COPY, .alpha) {
            let source: gpu.Binding = .{ texture = last, sampler = .some(SAMPLER) };
            if let .error(failure) := frame.fullscreen(pipeline, slice.of_one(&source), .{}, site) {
                log.error("a scene is not shown", .{ failure = f"{failure}" });
            }
        } else {
            canvas.drop("post_end", .shader_refused, site);
        }
        // What follows is an interface, which high dynamic range does not lift.
        frame.scene_end();
    }
};

/// The passes before the finish effects, whose own are left in the result for `Finish.draw`.
const effects_run := fn(walk: *mut Walk, chain: *mut Chain, passes: Slice(*Pass)) -> Finish {
    let options := &chain.options;
    let device := walk.frame.device;
    let format := device.texture(walk.source).format;
    let size := cameras.size_in_pixels(chain.size);
    let aspect := size.x / size.y;
    let clock := &context.render2d.clock;
    let switches := settings.graphics();
    let comfort := settings.accessibility();
    let has_tilt := options.tilt_shift is .some(_) and switches.depth_of_field;
    let has_bloom := options.bloom is .some(_) and switches.bloom;
    let mut half: ?gpu.Texture = .none;
    if has_tilt or has_bloom {
        // Rounded up, so that an odd size still covers its last row.
        let wanted: u32x2 = .{ (chain.size.x + 1) / 2, (chain.size.y + 1) / 2 };
        switch canvases.target_ensure(device, &mut chain.half, "scene half", wanted, format) {
            case .value(made): { half = .some(made); };
            case .error(failure): { log.error("no glow and no tilt shift", .{ failure = f"{failure}" }); };
        }
    } else {
        texture_drop(device, &mut chain.half);
    }

    if let .some(tilt) := &options.tilt_shift and let .some(soft) := half and has_tilt {
        let uniform: TiltUniform = .{
            texel = .{ 1.0 / size.x, 1.0 / size.y },
            radius = math.clamp(tilt.radius, 0.0 ..= 24.0),
            center = gpu.saturate(tilt.center),
            band = math.clamp(tilt.band, 0.0 ..= 0.5),
            falloff = math.max(tilt.falloff, 0.0001),
            layers = convert.round_nearest(f32, math.clamp(tilt.layers, 1 ..= 16)),
        };
        let given := gpu.uniform_of(TILT_BLUR, .fragment, 0, &uniform);
        _ = walk.step("tilt shift blur", &TILT_BLUR, .{}, slice.of_one(&given), .beside(soft));
        let blurred: gpu.Binding = .{ texture = soft, sampler = .some(SAMPLER) };
        _ = walk.step("tilt shift", &TILT, slice.of_one(&blurred), slice.of_one(&given));
    }
    if let .some(shimmer) := &options.heat_shimmer and shimmer.strength > 0.0 and not comfort.reduced_motion {
        let scale := math.clamp(shimmer.scale, 1.0 ..= 128.0);
        let uniform: ShimmerUniform = .{
            strength = math.clamp(shimmer.strength, 0.0 ..= 0.05),
            scale,
            rise = shimmer_rise(shimmer.speed, scale),
            aspect,
            band = math.clamp(shimmer.band, 0.01 ..= 1.0),
        };
        let given := gpu.uniform_of(SHIMMER, .fragment, 0, &uniform);
        _ = walk.step("heat shimmer", &SHIMMER, .{}, slice.of_one(&given));
    }
    if let .some(adaptation) := &options.eye_adaptation and switches.eye_adaptation {
        adaptation_run(walk, chain, adaptation);
    } else {
        texture_drop(device, &mut chain.adapted[0]);
        texture_drop(device, &mut chain.adapted[1]);
        chain.is_adapted = false;
    }
    if let .some(antialias) := &options.antialias and switches.edge_smoothing {
        let uniform: AntialiasUniform = .{
            texel = .{ 1.0 / size.x, 1.0 / size.y },
            subpixel = gpu.saturate(antialias.subpixel),
            threshold = gpu.saturate(antialias.threshold),
        };
        let given := gpu.uniform_of(ANTIALIAS, .fragment, 0, &uniform);
        _ = walk.step("antialias", &ANTIALIAS, .{}, slice.of_one(&given));
    }
    walk.passes(passes);
    if let .some(bloom) := &options.bloom and let .some(glow) := half and has_bloom {
        let spread := math.clamp(bloom.spread, 0.0 ..= 8.0);
        let mut intensity := math.clamp(bloom.intensity, 0.0 ..= 4.0);
        if comfort.flash_reduction {
            intensity = canvases.flash_limit(chain.bloom_shown, intensity, clock.seconds);
        }
        // Followed without the wish too, so that turning it on in the middle of a glow does not drop it to nothing.
        chain.bloom_shown = intensity;
        let uniform: BloomUniform = .{
            spread = .{ spread / size.x, spread / size.y },
            threshold = math.clamp(bloom.threshold, 0.0 ..= 4.0),
            intensity,
        };
        let gathered := gpu.uniform_of(BLOOM_GATHER, .fragment, 0, &uniform);
        _ = walk.step("bloom gather", &BLOOM_GATHER, .{}, slice.of_one(&gathered), .beside(glow));
        let added := gpu.uniform_of(BLOOM, .fragment, 0, &uniform);
        let light: gpu.Binding = .{ texture = glow, sampler = .some(SAMPLER) };
        _ = walk.step("bloom", &BLOOM, slice.of_one(&light), slice.of_one(&added));
    } else {
        chain.bloom_shown = 0.0;
    }
    // The last effects are drawn by `Finish.draw`, in one pass over the target.
    let mut finish := Finish.empty();
    let uniform := &mut finish.uniform;
    uniform.aspect = aspect;
    uniform.pixel = 1.0 / size.y;
    if let .some(lines) := &options.speed_lines and lines.amount > 0.0 {
        uniform.has_lines = 1.0;
        uniform.lines_center = lines.center;
        // Each drawing stands for some frames. It wraps so that the number keeps its precision.
        uniform.lines_drawing = convert.round_nearest(
            f32,
            math.fmod(math.floor(clock.running * lines.drawings_per_second), 997.0),
        );
        uniform.lines_amount = gpu.saturate(lines.amount);
        uniform.lines_density = math.max(math.round(math.clamp(lines.density, 0.0 ..= 1024.0)), 1.0);
        uniform.lines_clear_radius = math.clamp(lines.clear_radius, 0.0 ..= 2.0);
        uniform.lines_color = lines.color.to_vector();
        _ = finish.names.push("speed lines");
    }
    if let .some(vignette) := &options.vignette and vignette.amount > 0.0 {
        uniform.has_vignette = 1.0;
        uniform.vignette_amount = gpu.saturate(vignette.amount);
        uniform.vignette_radius = math.clamp(vignette.radius, 0.0 ..= 2.0);
        uniform.vignette_softness = math.clamp(vignette.softness, 0.0001 ..= 2.0);
        uniform.vignette_color = vignette.color.to_vector();
        _ = finish.names.push("vignette");
    }
    if let .some(grade) := &options.grade and grade.strength > 0.0 {
        let table := device.texture(grade.table);
        if table.state == .ready and table.height > 1 {
            uniform.has_grade = 1.0;
            uniform.grade_side = convert.round_nearest(f32, table.height);
            uniform.grade_strength = gpu.saturate(grade.strength);
            finish.table = .some(grade.table);
            _ = finish.names.push("grade");
        } else {
            let reason: canvases.Drop = if table.state == .reserved { .texture_loading } else { .texture_failed };
            walk.canvas.drop("grade", reason, walk.site);
        }
    }
    if let .some(blocks) := &options.pixelate {
        uniform.blocks = math.max(blocks.blocks, f32x2.{ 1.0, 1.0 });
        _ = finish.names.push("pixelate");
    }
    if options.is_grayscale {
        uniform.has_gray = 1.0;
        _ = finish.names.push("grayscale");
    }
    if let .some(crt) := &options.crt {
        uniform.has_crt = 1.0;
        uniform.crt_curvature = crt.curvature;
        uniform.crt_scanlines = crt.scanlines;
        uniform.crt_scanline_strength = gpu.saturate(crt.scanline_strength);
        uniform.crt_aberration = crt.aberration;
        _ = finish.names.push("crt");
    }
    return finish;
};

/// The effects that stand last, which are one pass.
const Finish := struct {
    uniform: FinishUniform;
    /// Of the effects that are in `uniform`, in their order.
    names: list.Fixed(String, FINISH_EFFECTS_MAX) = .{};
    /// The grade's table, where there is a grade.
    table: ?gpu.Texture = .none;
};

const Finish.empty := fn() -> Finish {
    return .{ uniform = meta.zero(FinishUniform) };
};

/// Draws `last` with the finish effects over the target, in one pass with the blend that puts a scene over what stood
/// there. Returns whether it was drawn, which is not for a refused shader. `last` is as the effects before left it.
const Finish.draw := fn(
    finish: *Finish,
    canvas: *mut Canvas,
    frame: *mut gpu.Frame,
    last: gpu.Texture,
    site: meta.Location,
) -> b8 {
    let .some(pipeline) := canvases.pipeline_of(frame.device, &FINISH, .alpha) else {
        canvas.drop(FINISH_PASS, .shader_refused, site);
        return false;
    };
    let picture: gpu.Binding = .{ texture = last, sampler = .some(SAMPLER) };
    // A texture the shader leaves unread where there is no grade.
    let table: gpu.Binding = .{ texture = finish.table.or(last), sampler = .some(SAMPLER) };
    let textures: gpu.Binding[2] = .{ picture, table };
    let given := gpu.uniform_of(FINISH, .fragment, 0, &finish.uniform);
    let section := frame.section_set(gpu.Label.of(FINISH_PASS));
    let drawn := frame.fullscreen(pipeline, textures[..], slice.of_one(&given), site);
    _ = frame.section_set(section);
    if let .error(failure) := drawn {
        log.error("a pass was not drawn", .{ pass = FINISH_PASS, failure = f"{failure}" });
        return false;
    }
    return if let .value(outcome) := drawn { outcome.is_drawn() } else { false };
};

const adaptation_run := fn(walk: *mut Walk, chain: *mut Chain, options: *EyeAdaptation) {
    let device := walk.frame.device;
    let seconds := context.render2d.clock.seconds;
    let format := sdl.SDL_GPU_TEXTUREFORMAT_R16_FLOAT;
    for index in 0 .. 2 {
        let made := canvases.target_ensure(device, &mut chain.adapted[index], "eye adaptation", .{ 1, 1 }, format);
        if let .error(failure) := made {
            log.error("no eye adaptation", .{ failure = f"{failure}" });
            return;
        }
    }
    let latest := 1 - chain.adapted_latest;
    let .some(used_to) := chain.adapted[chain.adapted_latest] else {
        return;
    };
    let .some(measured) := chain.adapted[latest] else {
        return;
    };
    let exposure_min := gpu.saturate(options.exposure_min);
    let running := convert.round_nearest(f32, math.fmod(context.render2d.clock.running, 1000.0));
    let uniform: AdaptationUniform = .{
        key = math.clamp(options.key, 0.001 ..= 1.0),
        exposure_min,
        exposure_max = math.clamp(math.max(options.exposure_max, exposure_min), 0.0 ..= 8.0),
        saturation = gpu.saturate(options.saturation),
        // The first measurement is taken as it is.
        rate_dark = if chain.is_adapted { adaptation_rate(options.dark_seconds, seconds) } else { 1.0 },
        rate_bright = if chain.is_adapted { adaptation_rate(options.bright_seconds, seconds) } else { 1.0 },
        is_first = if chain.is_adapted { 0.0 } else { 1.0 },
        // Another grid of taps each frame, which over a second cover the picture.
        jitter = .{ math.fmod(running * 61.8034, 1.0), math.fmod(running * 38.1966, 1.0) },
    };
    let given := gpu.uniform_of(ADAPTATION_MEASURE, .fragment, 0, &uniform);
    let old: gpu.Binding = .{ texture = used_to, sampler = .some(SAMPLER) };
    let step := "eye adaptation measure";
    if not walk.step(step, &ADAPTATION_MEASURE, slice.of_one(&old), slice.of_one(&given), .beside(measured)) {
        // The last measurement stands, and the next frame measures again.
        return;
    }
    let new: gpu.Binding = .{ texture = measured, sampler = .some(SAMPLER) };
    _ = walk.step("eye adaptation", &ADAPTATION, slice.of_one(&new), slice.of_one(&given));
    chain.adapted_latest = latest;
    chain.is_adapted = true;
};

/// How much of the way one frame goes, for nine tenths of it in `wanted` seconds, 0 being at once.
const adaptation_rate := fn(wanted: f32, elapsed: f32) -> f32 {
    return if wanted > 0.0 { 1.0 - math.exp(-elapsed * math.ln(10.0) / math.min(wanted, 60.0)) } else { 1.0 };
};

// The effects. Pictures have their alpha multiplied in, before and after.

const luma := fn(color: f32x4) -> f32 {
    return math.dot(color.xyz, LUMA);
};

const fraction := fn(value: f32) -> f32 {
    return value - math.floor(value);
};

/// A number between 0 and 1 that looks like chance and is the same for the same place.
const scatter := fn(first: f32, second: f32) -> f32 {
    return fraction(math.sin(first * 12.9898 + second * 78.233) * 43758.5453);
};

@shader(.fragment)
const copy_fragment := fn(input: gpu.FullscreenVarying, @gpu.sampler(0) picture: gpu.Texture2D(f32x4)) -> gpu.Shaded {
    return .{ color = picture.sample_level(input.uv, 0.0) };
};

const COPY := gpu.shaders(gpu.fullscreen_vertex, copy_fragment);

@gpu.layout(.std140)
const TiltUniform := struct {
    texel: f32x2;
    radius: f32;
    center: f32;
    band: f32;
    falloff: f32;
    layers: f32;
};

/// How far out of focus a height is, 0 to 1, in steps.
const tilt_amount := fn(tilt: *TiltUniform, height: f32) -> f32 {
    let outside := math.abs(height - tilt.center) - tilt.band;
    return math.round(gpu.saturate(outside / tilt.falloff) * tilt.layers) / tilt.layers;
};

/// Where a blur looks, of its reach: a hexagon's corners at half and at full reach, and the middles of its sides.
pub const HEXAGON: f32x2[18] = .{
    .{ 0.5, 0.0 },
    .{ 0.25, 0.433 },
    .{ -0.25, 0.433 },
    .{ -0.5, 0.0 },
    .{ -0.25, -0.433 },
    .{ 0.25, -0.433 },
    .{ 1.0, 0.0 },
    .{ 0.5, 0.866 },
    .{ -0.5, 0.866 },
    .{ -1.0, 0.0 },
    .{ -0.5, -0.866 },
    .{ 0.5, -0.866 },
    .{ 0.75, 0.433 },
    .{ 0.0, 0.866 },
    .{ -0.75, 0.433 },
    .{ -0.75, -0.433 },
    .{ 0.0, -0.866 },
    .{ 0.75, -0.433 },
};

/// How much a tap counts: a bright point out of focus is a bright disc, not a gray smear.
pub const highlight_weight := fn(color: f32x4) -> f32 {
    return 1.0 + 6.0 * gpu.smoothstep(0.85, 1.0, luma(color));
};

@shader(.fragment)
const tilt_blur_fragment := fn(
    input: gpu.FullscreenVarying,
    @gpu.sampler(0) picture: gpu.Texture2D(f32x4),
    @gpu.uniform(0) tilt: *TiltUniform,
) -> gpu.Shaded {
    let reach := tilt_amount(tilt, input.uv.y) * tilt.radius;
    let middle := picture.sample_level(input.uv, 0.0);
    let mut weight := highlight_weight(middle);
    let mut sum := middle * weight;
    if reach > 0.0 {
        for index in 0 .. 18 {
            let place := input.uv + HEXAGON[index] * reach * tilt.texel;
            // A sharp neighbor does not bleed into the blur beside it.
            let own := tilt_amount(tilt, place.y) * tilt.radius;
            let covers := gpu.saturate(own - math.length(HEXAGON[index]) * reach + 1.0);
            let color := picture.sample_level(place, 0.0);
            let share := covers * highlight_weight(color);
            sum += color * share;
            weight += share;
        }
    }
    return .{ color = sum / weight };
};

const TILT_BLUR := gpu.shaders(gpu.fullscreen_vertex, tilt_blur_fragment);

@shader(.fragment)
const tilt_fragment := fn(
    input: gpu.FullscreenVarying,
    @gpu.sampler(0) picture: gpu.Texture2D(f32x4),
    @gpu.sampler(1) blurred: gpu.Texture2D(f32x4),
    @gpu.uniform(0) tilt: *TiltUniform,
) -> gpu.Shaded {
    let share := gpu.saturate(tilt_amount(tilt, input.uv.y) * tilt.layers);
    let sharp := picture.sample_level(input.uv, 0.0);
    return .{ color = math.lerp(sharp, blurred.sample_level(input.uv, 0.0), share) };
};

const TILT := gpu.shaders(gpu.fullscreen_vertex, tilt_fragment);

/// Where the shimmer's noise begins again.
const SHIMMER_PERIOD: f32 = 256.0;

@gpu.layout(.std140)
const ShimmerUniform := struct {
    strength: f32;
    scale: f32;
    rise: f32;
    aspect: f32;
    band: f32;
};

const shimmer_corner := fn(cell: f32x2, period: f32) -> f32 {
    return scatter(cell.x, cell.y - period * math.floor(cell.y / period));
};

const shimmer_noise := fn(place: f32x2, period: f32) -> f32 {
    let cell: f32x2 = .{ math.floor(place.x), math.floor(place.y) };
    let within := place - cell;
    let share := within * within * (f32x2.{ 3.0, 3.0 } - within * 2.0);
    let top := math.lerp(shimmer_corner(cell, period), shimmer_corner(cell + f32x2.{ 1.0, 0.0 }, period), share.x);
    let bottom := math.lerp(
        shimmer_corner(cell + f32x2.{ 0.0, 1.0 }, period),
        shimmer_corner(cell + f32x2.{ 1.0, 1.0 }, period),
        share.x,
    );
    return math.lerp(top, bottom, share.y);
};

/// Two sizes of ripples, -1 to 1.
const shimmer_ripple := fn(place: f32x2, salt: f32x2) -> f32 {
    let low := shimmer_noise(place + salt, SHIMMER_PERIOD);
    let high := shimmer_noise(place * 2.0 + salt, SHIMMER_PERIOD * 2.0);
    return (low + high * 0.5) / 1.5 * 2.0 - 1.0;
};

/// How far the ripples have risen, wrapped where the noise repeats, so that a long run neither jumps nor loses its
/// precision.
pub const shimmer_rise := fn(speed: f32, scale: f32) -> f32 {
    let risen := context.render2d.clock.running * math.clamp(speed, 0.0 ..= 4.0) * scale;
    return convert.round_nearest(f32, math.fmod(risen, f64.(SHIMMER_PERIOD)));
};

/// Which way hot air pulls a place of the picture, for a strength of 1: mostly sideways, as rising air bends light.
pub const shimmer_pull := fn(uv: f32x2, aspect: f32, scale: f32, rise: f32) -> f32x2 {
    let place: f32x2 = .{ uv.x * aspect * 0.5 * scale, uv.y * scale + rise };
    let across := shimmer_ripple(place, .{ 0.0, 0.0 });
    let down := shimmer_ripple(place, .{ 37.0, 0.0 }) * 0.35;
    return .{ across / aspect, down };
};

@shader(.fragment)
const shimmer_fragment := fn(
    input: gpu.FullscreenVarying,
    @gpu.sampler(0) picture: gpu.Texture2D(f32x4),
    @gpu.uniform(0) shimmer: *ShimmerUniform,
) -> gpu.Shaded {
    let weight := 1.0 - gpu.smoothstep(shimmer.band * 0.4, shimmer.band, 1.0 - input.uv.y);
    let pull := shimmer_pull(input.uv, shimmer.aspect, shimmer.scale, shimmer.rise);
    let offset := pull * (shimmer.strength * weight);
    return .{ color = picture.sample_level(input.uv + offset, 0.0) };
};

const SHIMMER := gpu.shaders(gpu.fullscreen_vertex, shimmer_fragment);

@gpu.layout(.std140)
const AdaptationUniform := struct {
    key: f32;
    exposure_min: f32;
    exposure_max: f32;
    saturation: f32;
    rate_dark: f32;
    rate_bright: f32;
    jitter: f32x2;
    /// 1 where nothing was measured before.
    is_first: f32;
};

/// The mean brightness as a power of two, eased from what the eyes were used to.
@shader(.fragment)
const adaptation_measure_fragment := fn(
    input: gpu.FullscreenVarying,
    @gpu.sampler(0) picture: gpu.Texture2D(f32x4),
    @gpu.sampler(1) used_to: gpu.Texture2D(f32x4),
    @gpu.uniform(0) adaptation: *AdaptationUniform,
) -> gpu.Shaded {
    let mut sum: f32 = 0.0;
    let mut weight: f32 = 0.0;
    for row in 0 .. 8 {
        for column in 0 .. 8 {
            let cell: f32x2 = .{ convert.round_nearest(f32, column), convert.round_nearest(f32, row) };
            let place := (cell + adaptation.jitter) / 8.0;
            let color := picture.sample_level(place, 0.0);
            let bright := gpu.brightness(gpu.unmultiplied(color));
            sum += math.log2(math.max(bright, 0.001)) * color.w;
            weight += color.w;
        }
    }
    let before := if adaptation.is_first > 0.5 {
        math.log2(adaptation.key)
    } else {
        used_to.sample_level(input.uv, 0.0).x
    };
    let mut after := before;
    if weight >= 0.001 {
        let measured := sum / weight;
        let rate := if measured < before { adaptation.rate_dark } else { adaptation.rate_bright };
        after = math.lerp(before, measured, rate);
    }
    return .{ color = .{ after, 0.0, 0.0, 1.0 } };
};

const ADAPTATION_MEASURE := gpu.shaders(gpu.fullscreen_vertex, adaptation_measure_fragment);

@shader(.fragment)
const adaptation_fragment := fn(
    input: gpu.FullscreenVarying,
    @gpu.sampler(0) picture: gpu.Texture2D(f32x4),
    @gpu.sampler(1) used_to: gpu.Texture2D(f32x4),
    @gpu.uniform(0) adaptation: *AdaptationUniform,
) -> gpu.Shaded {
    let color := picture.sample_level(input.uv, 0.0);
    let straight := gpu.unmultiplied(color);
    let middle := math.exp2(used_to.sample_level(.{ 0.5, 0.5 }, 0.0).x);
    let exposure := math.clamp(adaptation.key / middle, adaptation.exposure_min ..= adaptation.exposure_max);
    // White stays white, and what is dark is lifted the most.
    let bright := gpu.brightness(straight);
    let exposed := bright * exposure / (1.0 + (exposure - 1.0) * gpu.saturate(bright));
    let lit := straight * (exposed / math.max(bright, 0.0001));
    let amount := 1.0 - adaptation.saturation * math.clamp(math.log2(exposure), -1.0 ..= 1.0);
    let result := math.max(math.lerp(f32x3.{ exposed, exposed, exposed }, lit, amount), f32x3.{ 0.0, 0.0, 0.0 });
    return .{ color = .{ result.x * color.w, result.y * color.w, result.z * color.w, color.w } };
};

const ADAPTATION := gpu.shaders(gpu.fullscreen_vertex, adaptation_fragment);

/// Below it a step in brightness is noise.
const CONTRAST_MIN: f32 = 0.0312;
/// How often the search goes on along an edge.
const EDGE_STEPS: u32 = 10;

@gpu.layout(.std140)
const AntialiasUniform := struct {
    texel: f32x2;
    subpixel: f32;
    threshold: f32;
};

/// FXAA: finds the edge a pixel lies at, follows it to both ends, and moves the sample across it by how near the end
/// is.
@shader(.fragment)
const antialias_fragment := fn(
    input: gpu.FullscreenVarying,
    @gpu.sampler(0) picture: gpu.Texture2D(f32x4),
    @gpu.uniform(0) antialias: *AntialiasUniform,
) -> gpu.Shaded {
    let uv := input.uv;
    let texel := antialias.texel;
    let center := picture.sample_level(uv, 0.0);
    let middle := luma(center);
    let north := luma(picture.sample_level(uv + f32x2.{ 0.0, -texel.y }, 0.0));
    let south := luma(picture.sample_level(uv + f32x2.{ 0.0, texel.y }, 0.0));
    let west := luma(picture.sample_level(uv + f32x2.{ -texel.x, 0.0 }, 0.0));
    let east := luma(picture.sample_level(uv + f32x2.{ texel.x, 0.0 }, 0.0));
    let lowest := math.min(middle, math.min(math.min(north, south), math.min(west, east)));
    let highest := math.max(middle, math.max(math.max(north, south), math.max(west, east)));
    let contrast := highest - lowest;
    if contrast < math.max(CONTRAST_MIN, highest * antialias.threshold) {
        return .{ color = center };
    }
    let north_west := luma(picture.sample_level(uv + f32x2.{ -texel.x, -texel.y }, 0.0));
    let north_east := luma(picture.sample_level(uv + f32x2.{ texel.x, -texel.y }, 0.0));
    let south_west := luma(picture.sample_level(uv + f32x2.{ -texel.x, texel.y }, 0.0));
    let south_east := luma(picture.sample_level(uv + f32x2.{ texel.x, texel.y }, 0.0));

    // A speck of one pixel has no edge to follow and is mixed with its neighbors.
    let sides := north + south + west + east;
    let around := (2.0 * sides + north_west + north_east + south_west + south_east) / 12.0;
    let speck := gpu.smoothstep(0.0, 1.0, math.abs(around - middle) / contrast);
    let speck_blend := speck * speck * antialias.subpixel;

    let level := math.abs(north + south - 2.0 * middle) * 2.0 + math.abs(north_east + south_east - 2.0 * east)
        + math.abs(north_west + south_west - 2.0 * west);
    let upright := math.abs(east + west - 2.0 * middle) * 2.0 + math.abs(north_east + north_west - 2.0 * north)
        + math.abs(south_east + south_west - 2.0 * south);
    let is_level := level >= upright;
    let mut across: f32x2 = if is_level { .{ 0.0, texel.y } } else { .{ texel.x, 0.0 } };
    let after := if is_level { south } else { east };
    let before := if is_level { north } else { west };
    let mut opposite := after;
    let mut gradient := math.abs(after - middle);
    if math.abs(before - middle) > gradient {
        across = -across;
        opposite = before;
        gradient = math.abs(before - middle);
    }

    let along: f32x2 = if is_level { .{ texel.x, 0.0 } } else { .{ 0.0, texel.y } };
    let edge := uv + across * 0.5;
    let edge_luma := (middle + opposite) * 0.5;
    let end_contrast := gradient * 0.25;
    let steps: f32[EDGE_STEPS] = .{ 1.0, 1.5, 2.0, 2.0, 2.0, 2.0, 2.0, 2.0, 4.0, 8.0 };
    let mut forward := edge;
    let mut backward := edge;
    let mut forward_delta: f32 = 0.0;
    let mut backward_delta: f32 = 0.0;
    let mut is_forward_end := false;
    let mut is_backward_end := false;
    for step in 0 .. EDGE_STEPS {
        if is_forward_end and is_backward_end {
            break;
        }
        if not is_forward_end {
            forward += along * steps[step];
            forward_delta = luma(picture.sample_level(forward, 0.0)) - edge_luma;
            is_forward_end = math.abs(forward_delta) >= end_contrast;
        }
        if not is_backward_end {
            backward -= along * steps[step];
            backward_delta = luma(picture.sample_level(backward, 0.0)) - edge_luma;
            is_backward_end = math.abs(backward_delta) >= end_contrast;
        }
    }
    let ahead := if is_level { forward.x - uv.x } else { forward.y - uv.y };
    let behind := if is_level { uv.x - backward.x } else { uv.y - backward.y };
    let nearest := math.min(ahead, behind);
    let nearest_delta := if ahead <= behind { forward_delta } else { backward_delta };
    // Where the end goes the way the pixel does, the pixel lies on the right side of the edge already.
    let edge_blend := if (nearest_delta >= 0.0) == (middle - edge_luma >= 0.0) {
        0.0
    } else {
        0.5 - nearest / (ahead + behind)
    };
    return .{ color = picture.sample_level(uv + across * math.max(speck_blend, edge_blend), 0.0) };
};

const ANTIALIAS := gpu.shaders(gpu.fullscreen_vertex, antialias_fragment);

@gpu.layout(.std140)
const BloomUniform := struct {
    spread: f32x2;
    threshold: f32;
    intensity: f32;
};

/// The bright parts, blurred.
@shader(.fragment)
const bloom_gather_fragment := fn(
    input: gpu.FullscreenVarying,
    @gpu.sampler(0) picture: gpu.Texture2D(f32x4),
    @gpu.uniform(0) bloom: *BloomUniform,
) -> gpu.Shaded {
    let mut glow: f32x4 = .{ 0.0, 0.0, 0.0, 0.0 };
    for row in 0 .. 4 {
        for column in 0 .. 4 {
            let cell: f32x2 = .{ convert.round_nearest(f32, column), convert.round_nearest(f32, row) };
            let offset := (cell - f32x2.{ 1.5, 1.5 }) * bloom.spread;
            let color := picture.sample_level(input.uv + offset, 0.0);
            glow += color * gpu.smoothstep(bloom.threshold, bloom.threshold + 0.25, luma(color));
        }
    }
    return .{ color = .{ glow.x / 16.0, glow.y / 16.0, glow.z / 16.0, 1.0 } };
};

const BLOOM_GATHER := gpu.shaders(gpu.fullscreen_vertex, bloom_gather_fragment);

@shader(.fragment)
const bloom_fragment := fn(
    input: gpu.FullscreenVarying,
    @gpu.sampler(0) picture: gpu.Texture2D(f32x4),
    @gpu.sampler(1) glow: gpu.Texture2D(f32x4),
    @gpu.uniform(0) bloom: *BloomUniform,
) -> gpu.Shaded {
    let color := picture.sample_level(input.uv, 0.0);
    let light := glow.sample_level(input.uv, 0.0) * bloom.intensity;
    // It covers what is behind the scene as much as it is bright.
    let alpha := gpu.saturate(color.w + gpu.saturate(luma(light)));
    return .{ color = .{ color.x + light.x, color.y + light.y, color.z + light.z, alpha } };
};

const BLOOM := gpu.shaders(gpu.fullscreen_vertex, bloom_fragment);

/// What the last effects need, which run in one pass: each is a function of the pixel alone, and `pixelate` only moves
/// where the pixel is read, so one read of the picture serves them all. An effect that is not there has its `has_`
/// number at 0, and `blocks` at 0.
@gpu.layout(.std140)
const FinishUniform := struct {
    lines_center: f32x2;
    aspect: f32;
    lines_drawing: f32;
    lines_amount: f32;
    lines_density: f32;
    lines_clear_radius: f32;
    /// The height of a pixel in the picture's.
    pixel: f32;
    lines_color: f32x4;
    vignette_amount: f32;
    vignette_radius: f32;
    vignette_softness: f32;
    /// Entries of the grade's table along each channel.
    grade_side: f32;
    vignette_color: f32x4;
    grade_strength: f32;
    crt_curvature: f32;
    crt_scanlines: f32;
    crt_scanline_strength: f32;
    crt_aberration: f32;
    has_lines: f32;
    has_vignette: f32;
    has_grade: f32;
    /// Blocks across and down of `pixelate`, 0 for none.
    blocks: f32x2;
    has_gray: f32;
    has_crt: f32;
};

/// The effects in `FinishUniform`, in the order `Post` declares them.
const FINISH_EFFECTS_MAX: u64 = 6;

const FINISH_PASS := "finish";

const lines_apply := fn(scene: f32x4, uv: f32x2, finish: *FinishUniform) -> f32x4 {
    let offset := (uv - finish.lines_center) * f32x2.{ finish.aspect, 1.0 };
    let radius := math.max(math.length(offset), finish.pixel);
    let around := (math.atan2(offset.y, offset.x) / math.tau + 0.5) * finish.lines_density;
    let wedge := math.floor(around);
    let aside := math.abs(fraction(around) - 0.5);
    let is_there := scatter(wedge, finish.lines_drawing) <= finish.lines_amount * 0.5;
    let start := finish.lines_clear_radius * (2.2 - 1.2 * finish.lines_amount)
        + scatter(wedge, finish.lines_drawing + 7.0) * 0.2;
    let widest := math.lerp(0.04, 0.32, scatter(wedge, finish.lines_drawing + 3.0));
    let half_width := widest * gpu.saturate((radius - start) / 0.4);
    // A pixel's width in wedges, for an edge that is smooth at every radius.
    let pixel := finish.lines_density * finish.pixel / (math.tau * radius);
    let shown: f32 = if is_there { finish.lines_color.w } else { 0.0 };
    let coverage := gpu.saturate((half_width - aside) / pixel) * shown;
    let line: f32x4 = .{ finish.lines_color.x, finish.lines_color.y, finish.lines_color.z, 1.0 };
    return scene * (1.0 - coverage) + line * coverage;
};

const vignette_apply := fn(scene: f32x4, uv: f32x2, finish: *FinishUniform) -> f32x4 {
    let offset := (uv - f32x2.{ 0.5, 0.5 }) * f32x2.{ finish.aspect, 1.0 };
    let edge := gpu.smoothstep(
        finish.vignette_radius,
        finish.vignette_radius + finish.vignette_softness,
        math.length(offset),
    );
    let share := edge * finish.vignette_amount * finish.vignette_color.w;
    let color: f32x4 = .{ finish.vignette_color.x, finish.vignette_color.y, finish.vignette_color.z, 1.0 };
    return scene * (1.0 - share) + color * share;
};

/// Speed lines, vignette, grade, pixelate, grayscale and an old screen over the picture, each only where `finish` has
/// it. A CRT reads the picture at three places, and so runs the others at each.
@shader(.fragment)
const finish_fragment := fn(
    input: gpu.FullscreenVarying,
    @gpu.sampler(0) picture: gpu.Texture2D(f32x4),
    @gpu.sampler(1) table: gpu.Texture2D(f32x4),
    @gpu.uniform(0) finish: *FinishUniform,
) -> gpu.Shaded {
    let has_crt := finish.has_crt > 0.5;
    let mut uv := input.uv;
    let mut apart: f32x2 = .{ 0.0, 0.0 };
    if has_crt {
        // Bent outward, each side by how far along the other it is.
        let mut from := (input.uv - f32x2.{ 0.5, 0.5 }) * 2.0;
        let bend_x := from.y * finish.crt_curvature;
        from.x *= 1.0 + bend_x * bend_x;
        let bend_y := from.x * finish.crt_curvature;
        from.y *= 1.0 + bend_y * bend_y;
        uv = from * 0.5 + f32x2.{ 0.5, 0.5 };
        if uv.x < 0.0 or uv.x > 1.0 or uv.y < 0.0 or uv.y > 1.0 {
            return .{ color = .{ 0.0, 0.0, 0.0, 1.0 } };
        }
        apart = (uv - f32x2.{ 0.5, 0.5 }) * (finish.crt_aberration * 0.01);
    }
    let places: f32x2[3] = .{ uv, uv + apart, uv - apart };
    let reads := if has_crt { 3 } else { 1 };
    let mut colors: f32x4[3] = .{};
    for index in 0 .. 3 {
        if index >= reads {
            break;
        }
        let mut at := places[index];
        if finish.blocks.x > 0.5 {
            let place := at * finish.blocks;
            let middle: f32x2 = .{ math.floor(place.x) + 0.5, math.floor(place.y) + 0.5 };
            at = middle / finish.blocks;
        }
        let mut color := picture.sample_level(at, 0.0);
        if finish.has_lines > 0.5 {
            color = lines_apply(color, at, finish);
        }
        if finish.has_vignette > 0.5 {
            color = vignette_apply(color, at, finish);
        }
        if finish.has_grade > 0.5 {
            let straight := gpu.unmultiplied(color);
            let shown := gpu.saturate(straight);
            let entry := shown * (finish.grade_side - 1.0);
            // Blue lies between two slices, which are mixed by hand.
            let slab := math.min(math.floor(entry.z), finish.grade_side - 2.0);
            let near: f32x2 = .{
                (slab * finish.grade_side + entry.x + 0.5) / (finish.grade_side * finish.grade_side),
                (entry.y + 0.5) / finish.grade_side,
            };
            let far := near + f32x2.{ 1.0 / finish.grade_side, 0.0 };
            let graded := math.lerp(table.sample_level(near, 0.0), table.sample_level(far, 0.0), entry.z - slab);
            // The table ends at 1. What a glow has above it is kept and stands on what the table gives.
            let result := math.lerp(straight, graded.xyz + (straight - shown), finish.grade_strength);
            color = .{ result.x * color.w, result.y * color.w, result.z * color.w, color.w };
        }
        if finish.has_gray > 0.5 {
            let gray := luma(color);
            color = .{ gray, gray, gray, color.w };
        }
        colors[index] = color;
    }
    if not has_crt {
        return .{ color = colors[0] };
    }
    let line := math.sin(uv.y * finish.crt_scanlines * math.pi);
    let scanline := 1.0 - finish.crt_scanline_strength * (0.5 - line * 0.5);
    let corner := uv.x * (1.0 - uv.y) * uv.y * (1.0 - uv.x) * 15.0;
    let shade := scanline * gpu.saturate(math.pow(corner, 0.25));
    return .{ color = .{ colors[1].x * shade, colors[0].y * shade, colors[2].z * shade, colors[0].w } };
};

const FINISH := gpu.shaders(gpu.fullscreen_vertex, finish_fragment);
