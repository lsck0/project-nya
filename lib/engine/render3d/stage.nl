//! Draws a scene into a picture of its own, runs the effects that need its distances and normals over it, and puts it
//! where `render2d` draws. The only way to have `Effects`, several samples with glass that bends, and
//! `settings.graphics().render_scale`.
//!
//! ```nya
//! let mut stage := render3d.Stage.create(device);
//! defer stage.destroy();
//! // each frame
//! let mut scene := renderer.scene(frame_memory, .{ camera, size = stage.size(frame) });
//! scene.cube(.{ 0, 0.5, 0 });
//! render2d.post_begin(view, &.{ bloom = .some(.{}) });
//! stage.draw(&mut renderer, frame, &mut scene, &.{ occlusion = .some(.{}), ink = .some(.{}) })!;
//! render2d.post_end(view);
//! ```
//!
//! `draw` is `open`, `Renderer.draw`, `passes` and `close`. The passes are `render2d.Pass`es in a list, so a program that
//! takes the steps itself puts its own between them, leaves one out or turns two around:
//!
//! ```nya
//! renderer.draw(frame, &mut scene, stage.open(frame, &scene))!;
//! let mut passes := stage.passes(&scene, &effects)!;
//! passes.insert(0, .{ name = "outline", shaders = &OUTLINE, textures = slice.of_one(&stage.normals()) })!;
//! stage.close(frame, &scene, passes[..]);
//! ```
//!
//! What it holds at 1920 by 1080, all of it by the square of `render_scale`: 41 MB, with four samples 199 MB, the
//! picture, the normals and the depth; once an effect runs 17 MB for the picture it goes over to; 0.5 MB for the shades of
//! `contact` and `occlusion`; 4 MB for `focus` and `light_shafts`. An effect that is off for a frame gives its textures
//! back. `device.memory_of("render3d scene")` and `device.memory_of("render3d effects")` say what it is.
//!
//! Each pass is a section by its name, so `Device.times_read` has its time on the GPU, and `steps` lists what ran.
scope stage;

const .{ arena, convert, list, live, log, math, meta, slice } := scope "std";
const effect := scope "engine/render3d/effect";
const .{ DebugView, Effects, Eye } := effect;
const gpu := scope "engine/gpu";
const render2d := scope "engine/render2d";
const .{ Renderer, target_open } := scope "engine/render3d/renderer";
const .{ Scene } := scope "engine/render3d/scene";
const sdl := scope "sdl";
const settings := scope "engine/settings";
const targets := scope "engine/render3d/target";
const .{ CASCADES_MAX } := scope "engine/render3d/shadow";
const .{ shimmer_rise } := scope "engine/render2d/post";

const PURPOSE_SCENE := gpu.Label.of("render3d scene");
const PURPOSE_EFFECTS := gpu.Label.of("render3d effects");

/// Nothing drawn, at no distance.
const CLEAR: f32x4 = .{ 0, 0, 0, 0 };

const PICTURE_FORMAT := sdl.SDL_GPU_TEXTUREFORMAT_R16G16B16A16_FLOAT;
/// How hidden a place is, one number.
const SHADE_FORMAT := sdl.SDL_GPU_TEXTUREFORMAT_R8_UNORM;

const NUMBER_PASSES: u64 = 0;
const NUMBER_WIDTH: u64 = 1;
const NUMBER_HEIGHT: u64 = 2;
const NUMBER_SAMPLES: u64 = 3;
const NUMBER_SCENE_BYTES: u64 = 4;
const NUMBER_EFFECT_BYTES: u64 = 5;
const STATE_REFUSED: u64 = 1;
const STAGE: live.Kind = .{
    name = "3d stage",
    numbers = .{
        .{ name = "passes" },
        .{ name = "width" },
        .{ name = "height" },
        .{ name = "samples" },
        .{ name = "scene bytes", unit = .bytes },
        .{ name = "effect bytes", unit = .bytes },
    },
    // Refused: the scene is drawn straight to where it goes and has no effects.
    states = .{ "drawing", "refused" },
};

/// The camera of the frame before, by which `MotionBlur` knows what moved.
const Before := struct {
    view_projection: f32x4x4;
    frame: u64;
};

pub const Stage := struct {
    device: *mut gpu.Device;
    /// The picture, and the normals with the distance.
    drawn: targets.Kept = .{};
    /// The picture passes go over to and back.
    between: targets.Kept = .{};
    /// At half the size: how hidden a place is, and light or a blur.
    shade: targets.Kept = .{};
    soft: targets.Kept = .{};
    size: u32x2 = .{ 0, 0 };
    /// Asked for; the device may have fewer to give.
    samples: u32 = 0;
    is_open: b8 = false;
    /// The number of the frame it was opened in.
    frame: u64 = 0;
    before: ?Before = .none;
    /// What ran in the last frame, in its order.
    steps: render2d.Steps = .{};
    /// How often textures had come or gone when `context.live` was last told.
    changes_told: u32 = 0;
    object: live.Object = .{};
};

/// Holds no texture before its first `open`.
pub const Stage.create := fn(device: *mut gpu.Device, site: meta.Location = meta.caller()) -> Stage {
    return .{ device, object = context.live.open(&STAGE, "render3d", site) };
};

pub const Stage.destroy := fn(stage: *mut Stage) {
    for kept in stage.kept() {
        kept.drop(stage.device);
    }
    context.live.close(stage.object);
    stage.object = .{};
};

const Stage.kept := fn(stage: *mut Stage) -> (*mut targets.Kept)[4] {
    return .{ &mut stage.drawn, &mut stage.between, &mut stage.shade, &mut stage.soft };
};

const Stage.hold := fn(
    stage: *mut Stage,
    kept: *mut targets.Kept,
    name: String,
    purpose: gpu.Label,
    size: u32x2,
    options: targets.TargetOptions,
) -> ?*gpu.Target {
    let before := stage.device.purpose_set(purpose);
    defer stage.device.purpose_set(before);
    return kept.fit(stage.device, name, size, options);
};

/// The camera jumped, so nothing it did since the last frame is a motion.
pub const Stage.camera_cut := fn(stage: *mut Stage) {
    stage.before = .none;
};

/// For `Options.size`: the pixels of what is drawn into now, by the person's `render_scale`.
pub const Stage.size := fn(_: *Stage, frame: *gpu.Frame) -> f32x2 {
    let whole := frame.target_size();
    if whole.x == 0 or whole.y == 0 {
        return .{ 0, 0 };
    }
    let scale := math.clamp(settings.graphics().render_scale, 0.25 ..= 1.0);
    let size: f32x2 = .{ convert.round_nearest(f32, whole.x) * scale, convert.round_nearest(f32, whole.y) * scale };
    return .{ math.max(math.round(size.x), 1.0), math.max(math.round(size.y), 1.0) };
};

/// An empty target for the scene, of its size and with as many samples as what is drawn into now. `.none`, which
/// `Renderer.draw` takes as well, where there is nothing to draw into or the device refused it: the scene then goes
/// straight to where it would have been put, without effects.
pub const Stage.open := fn(stage: *mut Stage, frame: *mut gpu.Frame, scene: *Scene) -> ?*gpu.Target {
    // What `render2d` holds belongs to the target that is left.
    if let .some(canvas) := render2d.canvas_existing(frame.screen.view) {
        canvas.flush(.target);
    }
    stage.is_open = false;
    stage.frame = frame.number;
    let size: u32x2 = .{ convert.saturate(u32, scene.view.size.x), convert.saturate(u32, scene.view.size.y) };
    if size.x == 0 or size.y == 0 {
        return .none;
    }
    stage.size = size;
    stage.samples = math.max(frame.target_shape().samples, 1);
    let options: targets.TargetOptions = .{ samples = stage.samples, has_depth = true };
    let made := stage.hold(&mut stage.drawn, "3d scene", PURPOSE_SCENE, size, options);
    let .some(target) := made else {
        return .none;
    };
    frame.target_set(.some(target), .some(CLEAR));
    // Now, since shadow maps are drawn before the camera's pass comes back here.
    _ = frame.pass_open();
    stage.is_open = true;
    return .some(target);
};

/// The normals, with the distance from the eye in their alpha and 0 there where nothing was drawn, for a program's own
/// pass while the stage is open. `effect.Eye` makes a point of the world of it.
pub const Stage.normals := fn(stage: *Stage) -> gpu.Binding
requires stage.is_open
{
    let .some(target) := &stage.drawn.target else {
        unreachable;
    };
    // Not filtered: between two surfaces there is no third.
    return .{ texture = targets.pictures(target)[1], sampler = .some(.{ filter = .nearest }) };
};

/// The passes of one frame while they are put together.
const Plan := struct {
    memory: *mut arena.Arena;
    passes: list.DynamicArray(render2d.Pass);
    normals: gpu.Binding;
    shown: ?DebugView;
};

/// 1 where the effect is the one looked at.
const Plan.shows := fn(plan: *Plan, own: DebugView) -> u32 {
    return if let .some(shown) := plan.shown and shown == own { 1 } else { 0 };
};

/// A pass's numbers, where they live as long as the scene.
const Plan.keep := fn(plan: *mut Plan, value: $T) -> Result(*T, arena.OutOfMemory) {
    return .value(plan.memory.copy(slice.of_one(&value))!.start);
};

/// Reads the picture, then `textures`. Writes the next picture, or `target`.
const Plan.add := fn(
    plan: *mut Plan,
    name: String,
    shaders: *gpu.Shaders,
    uniform: gpu.Uniform,
    textures: gpu.Binding[$count],
    target: ?gpu.Texture = .none,
) -> Result(void, arena.OutOfMemory) {
    let pass: render2d.Pass = .{
        name,
        shaders,
        textures = plan.memory.copy(textures[..])!,
        uniforms = plan.memory.copy(slice.of_one(&uniform))!,
        target,
    };
    plan.passes.push(pass)!;
    return .value;
};

/// What an effect runs with: as it is set while the person has it on, with its defaults at least while it is the one
/// looked at, and not at all after that one.
const chosen := fn(options: ?$T, is_on: b8, shown: ?DebugView, own: DebugView) -> ?T {
    if let .some(view) := shown {
        if own == view {
            return .some(options.or(meta.default(T)));
        }
        if meta.enum_value(own) > meta.enum_value(view) {
            return .none;
        }
    }
    return if is_on { options } else { .none };
};

/// The effects as passes, in the order of `Effects`, for `close`. Empty where the stage is not open. They live in the
/// scene's memory.
pub const Stage.passes := fn(
    stage: *mut Stage,
    scene: *Scene,
    effects: *Effects,
) -> Result(list.DynamicArray(render2d.Pass), arena.OutOfMemory) {
    let memory := scene.memory;
    if not stage.is_open {
        return .value(list.DynamicArray(render2d.Pass).create(memory));
    }
    let shown := effects.view;
    let switches := settings.graphics();
    let has_shade := switches.ambient_occlusion;
    let contact := chosen(effects.contact, has_shade, shown, .contact);
    let occlusion := chosen(effects.occlusion, has_shade, shown, .occlusion);
    let reflections := chosen(effects.reflections, switches.reflections, shown, .reflections);
    let ink := chosen(effects.ink, true, shown, .ink);
    let motion_blur := chosen(effects.motion_blur, switches.motion_blur, shown, .motion);
    let focus := chosen(effects.focus, switches.depth_of_field, shown, .focus);
    let has_motion := not settings.accessibility().reduced_motion;
    let hot_air := chosen(effects.hot_air, has_motion, shown, .hot_air);
    let shafts := chosen(effects.light_shafts, switches.light_shafts, shown, .light_shafts);

    // Rounded up, so that an odd size still covers its last row.
    let half: u32x2 = .{ (stage.size.x + 1) / 2, (stage.size.y + 1) / 2 };
    let mut shade: ?gpu.Texture = .none;
    if contact is .some(_) or occlusion is .some(_) {
        let made := stage.hold(&mut stage.shade, "3d shade", PURPOSE_EFFECTS, half, .{ formats = .{ SHADE_FORMAT } });
        shade = if let .some(target) := made { .some(target.colors[0]) } else { .none };
    } else {
        stage.shade.drop(stage.device);
    }
    let mut soft: ?gpu.Texture = .none;
    if focus is .some(_) or shafts is .some(_) {
        let made := stage.hold(&mut stage.soft, "3d soft", PURPOSE_EFFECTS, half, .{ formats = .{ PICTURE_FORMAT } });
        soft = if let .some(target) := made { .some(target.colors[0]) } else { .none };
    } else {
        stage.soft.drop(stage.device);
    }

    let mut plan: Plan = .{
        memory,
        passes = list.DynamicArray(render2d.Pass).create(memory),
        normals = stage.normals(),
        shown,
    };
    let eye := Eye.create(&scene.view, &scene.around.fog);
    if let .some(view) := shown and meta.enum_value(view) <= meta.enum_value(DebugView.cascades) {
        buffers_add(&mut plan, scene, eye, view)!;
    }
    if let .some(options) := &contact and let .some(target) := shade {
        contact_add(&mut plan, options, eye, target)!;
    }
    if let .some(options) := &occlusion and let .some(target) := shade {
        occlusion_add(&mut plan, options, eye, target)!;
    }
    if let .some(options) := &reflections {
        reflections_add(&mut plan, options, scene, eye)!;
    }
    if let .some(options) := &ink {
        ink_add(&mut plan, options, eye)!;
    }
    if let .some(options) := &motion_blur {
        stage.motion_add(&mut plan, options, scene, eye)!;
    }
    if let .some(options) := &focus and let .some(target) := soft {
        focus_add(&mut plan, options, eye, target)!;
    }
    if let .some(options) := &hot_air {
        hot_air_add(&mut plan, options, eye)!;
    }
    if let .some(options) := &shafts and let .some(target) := soft {
        shafts_add(&mut plan, options, scene, target)!;
    }
    return .value(plan.passes);
};

const buffers_add := fn(plan: *mut Plan, scene: *Scene, eye: Eye, view: DebugView) -> Result(void, arena.OutOfMemory) {
    let mut cascades := meta.zero(f32x4x4[CASCADES_MAX]);
    for index in 0 .. scene.cascades.count {
        cascades[index] = scene.cascades[index].view_projection;
    }
    let uniform := plan.keep(
        effect.BuffersUniform.{
            eye,
            cascades,
            cascade_count = convert.truncate(u32, scene.cascades.count),
            shown = meta.enum_value(view),
        },
    )!;
    let given := gpu.uniform_of(effect.BUFFERS, .fragment, 0, uniform);
    return plan.add("scene buffers", &effect.BUFFERS, given, .{ plan.normals });
};

const contact_add := fn(
    plan: *mut Plan,
    options: *effect.ContactShade,
    eye: Eye,
    target: gpu.Texture,
) -> Result(void, arena.OutOfMemory) {
    let gathered := plan.keep(
        effect.ContactUniform.{ eye, radius = options.radius, radius_pixels = options.radius_pixels },
    )!;
    plan.add(
        "contact shade gather",
        &effect.CONTACT_GATHER,
        gpu.uniform_of(effect.CONTACT_GATHER, .fragment, 0, gathered),
        .{ plan.normals },
        .some(target),
    )!;
    let laid: effect.ShadeUniform = .{
        eye,
        strength = gpu.saturate(options.strength),
        band = options.band,
        softness = options.softness,
        shows = plan.shows(.contact),
    };
    return shade_add(plan, "contact shade", laid, target);
};

const occlusion_add := fn(
    plan: *mut Plan,
    options: *effect.AmbientOcclusion,
    eye: Eye,
    target: gpu.Texture,
) -> Result(void, arena.OutOfMemory) {
    let gathered := plan.keep(
        effect.OcclusionUniform.{
            eye,
            radius = options.radius,
            bias = options.bias,
            samples = math.min(options.samples, effect.OCCLUSION_SAMPLES_MAX),
        },
    )!;
    plan.add(
        "ambient occlusion gather",
        &effect.OCCLUSION_GATHER,
        gpu.uniform_of(effect.OCCLUSION_GATHER, .fragment, 0, gathered),
        .{ plan.normals },
        .some(target),
    )!;
    let laid: effect.ShadeUniform = .{
        eye,
        strength = gpu.saturate(options.strength),
        band = 0.0,
        softness = 0.0,
        shows = plan.shows(.occlusion),
    };
    return shade_add(plan, "ambient occlusion", laid, target);
};

const shade_add := fn(
    plan: *mut Plan,
    name: String,
    laid: effect.ShadeUniform,
    shade: gpu.Texture,
) -> Result(void, arena.OutOfMemory) {
    let given := gpu.uniform_of(effect.SHADE_APPLY, .fragment, 0, plan.keep(laid)!);
    return plan.add(name, &effect.SHADE_APPLY, given, .{ plan.normals, .{ texture = shade } });
};

const reflections_add := fn(
    plan: *mut Plan,
    options: *effect.Reflections,
    scene: *Scene,
    eye: Eye,
) -> Result(void, arena.OutOfMemory) {
    let sun := &scene.around.sun;
    let uniform := plan.keep(
        effect.ReflectionsUniform.{
            eye,
            sky = sun.sky.or(sun.color),
            distance = options.distance,
            ground = sun.ground.or(sun.color),
            thickness = options.thickness,
            strength = gpu.saturate(options.strength),
            head_on = gpu.saturate(options.head_on),
            steps = math.min(options.steps, effect.REFLECTION_STEPS_MAX),
            shows = plan.shows(.reflections),
        },
    )!;
    let given := gpu.uniform_of(effect.REFLECTIONS, .fragment, 0, uniform);
    return plan.add("reflections", &effect.REFLECTIONS, given, .{ plan.normals });
};

const ink_add := fn(plan: *mut Plan, options: *effect.Ink, eye: Eye) -> Result(void, arena.OutOfMemory) {
    let uniform := plan.keep(
        effect.InkUniform.{
            eye,
            color = options.color,
            width = math.min(options.width, 16.0),
            crease_cosine = math.cos(math.radians(options.crease)),
            fade_start = options.fade_start,
            fade_end = math.max(options.fade_end, options.fade_start + 1.0),
            shows = plan.shows(.ink),
        },
    )!;
    let given := gpu.uniform_of(effect.INK, .fragment, 0, uniform);
    return plan.add("ink", &effect.INK, given, .{ plan.normals });
};

/// None in the first frame after a cut or a pause, whose camera stands anywhere.
const Stage.motion_add := fn(
    stage: *Stage,
    plan: *mut Plan,
    options: *effect.MotionBlur,
    scene: *Scene,
    eye: Eye,
) -> Result(void, arena.OutOfMemory) {
    let seconds := context.render2d.clock.seconds;
    let mut view_projection := scene.view.view_projection;
    let mut has_motion := false;
    if let .some(before) := &stage.before and before.frame + 1 == stage.frame and seconds > 0.0 {
        view_projection = before.view_projection;
        has_motion = true;
    }
    if not has_motion and plan.shows(.motion) == 0 {
        return .value;
    }
    let uniform := plan.keep(
        effect.MotionUniform.{
            eye,
            view_projection,
            scale = if has_motion { math.min(options.strength, 4.0) / (60.0 * seconds) } else { 0.0 },
            longest = options.longest,
            shows = plan.shows(.motion),
        },
    )!;
    let given := gpu.uniform_of(effect.MOTION, .fragment, 0, uniform);
    return plan.add("motion blur", &effect.MOTION, given, .{ plan.normals });
};

const focus_add := fn(
    plan: *mut Plan,
    options: *effect.Focus,
    eye: Eye,
    target: gpu.Texture,
) -> Result(void, arena.OutOfMemory) {
    let uniform := plan.keep(
        effect.FocusUniform.{
            texel = eye.texel,
            radius = math.clamp(options.radius, 0.0 ..= 24.0),
            distance = options.distance,
            range = options.range,
            falloff = math.max(options.falloff.or(options.range * 2.0), 0.0001),
            layers = convert.round_nearest(f32, math.clamp(options.layers, 1 ..= 16)),
            shows = plan.shows(.focus),
        },
    )!;
    let blurred := gpu.uniform_of(effect.FOCUS_BLUR, .fragment, 0, uniform);
    plan.add("focus blur", &effect.FOCUS_BLUR, blurred, .{ plan.normals }, .some(target))!;
    let given := gpu.uniform_of(effect.FOCUS, .fragment, 0, uniform);
    return plan.add("focus", &effect.FOCUS, given, .{ plan.normals, .{ texture = target } });
};

const hot_air_add := fn(plan: *mut Plan, options: *effect.HotAir, eye: Eye) -> Result(void, arena.OutOfMemory) {
    let scale := math.clamp(options.scale, 1.0 ..= 128.0);
    let mut uniform: effect.HotAirUniform = .{
        eye,
        strength = math.min(options.strength, 0.05),
        scale,
        rise = shimmer_rise(options.speed, scale),
        distance_full = options.distance_full,
        low = options.low,
        high = options.high,
        center = .{ 0, 0 },
        radius = 0.0,
        shows = plan.shows(.hot_air),
    };
    if let .some(column) := &options.column {
        uniform.center = column.center;
        uniform.radius = column.radius;
    }
    let given := gpu.uniform_of(effect.HOT_AIR, .fragment, 0, plan.keep(uniform)!);
    return plan.add("hot air", &effect.HOT_AIR, given, .{ plan.normals });
};

/// How far the camera may turn from the sun, as a cosine, before the shafts begin to fade.
const SHAFTS_FACING: f32 = 0.5;

/// None where the sun is behind the camera, or rays are parallel and it is nowhere in the picture.
const shafts_add := fn(
    plan: *mut Plan,
    options: *effect.LightShafts,
    scene: *Scene,
    target: gpu.Texture,
) -> Result(void, arena.OutOfMemory) {
    let view := &scene.view;
    let mut toward := -scene.around.sun.direction;
    if let .some(sky) := &scene.sky and sky.sun.intensity > 0.0 {
        // The one that is seen.
        toward = sky.sun.direction;
    }
    let clip := view.view_projection * f32x4.{ toward, 0 };
    let is_ahead := view.camera.lens is .perspective(_) and clip.w > 1e-4;
    if not is_ahead and plan.shows(.light_shafts) == 0 {
        return .value;
    }
    let facing := gpu.saturate(math.dot(view.basis.forward, math.normalize(toward)) / SHAFTS_FACING);
    let place: f32x2 = if is_ahead {
        .{ clip.x / clip.w * 0.5 + 0.5, 0.5 - clip.y / clip.w * 0.5 }
    } else {
        .{ 0.5, 0.5 }
    };
    let uniform := plan.keep(
        effect.ShaftsUniform.{
            sun = place,
            length = math.min(options.length, 1.0),
            threshold = options.threshold,
            aspect = view.aspect,
            intensity = if is_ahead { math.min(options.intensity, 4.0) * facing } else { 0.0 },
            shows = plan.shows(.light_shafts),
        },
    )!;
    let gathered := gpu.uniform_of(effect.SHAFTS_GATHER, .fragment, 0, uniform);
    plan.add("light shafts gather", &effect.SHAFTS_GATHER, gathered, .{ plan.normals }, .some(target))!;
    let given := gpu.uniform_of(effect.SHAFTS_APPLY, .fragment, 0, uniform);
    return plan.add("light shafts", &effect.SHAFTS_APPLY, given, .{ .{ texture = target } });
};

/// Runs the passes and puts the picture where `render2d` draws, stretched to all of it. `scene` is the one that was
/// drawn. Nothing where the stage is not open.
@trace("render3d.effects")
pub const Stage.close := fn(
    stage: *mut Stage,
    frame: *mut gpu.Frame,
    scene: *Scene,
    passes: Slice(*render2d.Pass),
    site: meta.Location = meta.caller(),
) {
    let object := stage.object;
    stage.steps.clear();
    context.live.state_set(object, if stage.drawn.refusal.is_set { STATE_REFUSED } else { 0 });
    if not stage.is_open {
        return;
    }
    stage.is_open = false;
    let .some(drawn) := &stage.drawn.target else {
        return;
    };
    let mut picture := targets.pictures(drawn)[0];
    if passes.count > 0 {
        let options: targets.TargetOptions = .{ formats = .{ PICTURE_FORMAT } };
        let made := stage.hold(&mut stage.between, "3d between", PURPOSE_EFFECTS, stage.size, options);
        if let .some(between) := made {
            let passed := render2d.passes_run(frame.screen.view, picture, between.colors[0], passes, site);
            picture = passed.picture;
            stage.steps = passed.steps;
        }
    } else {
        stage.between.drop(stage.device);
    }
    target_open(frame, .none);
    if let .some(pipeline) := render2d.pipeline_of(frame.device, &effect.SHOW, .alpha) {
        let before := frame.section_set(gpu.Label.of("3d scene"));
        let source: gpu.Binding = .{ texture = picture };
        if let .error(failure) := frame.fullscreen(pipeline, slice.of_one(&source), .{}, site) {
            log.error("a 3d scene is not shown", .{ failure = f"{failure}" });
        }
        _ = frame.section_set(before);
    }
    // It lifts nothing where this is not the screen, so inside `post_begin` the scene ends with `post_end`.
    frame.scene_end();
    stage.before = .some(.{ view_projection = scene.view.view_projection, frame = stage.frame });
    context.live.set(object, NUMBER_PASSES, stage.steps.count);
    let mut changes: u32 = 0;
    for kept in stage.kept() {
        changes += kept.changes;
    }
    if stage.changes_told != changes {
        stage.changes_told = changes;
        context.live.set(object, NUMBER_WIDTH, stage.size.x);
        context.live.set(object, NUMBER_HEIGHT, stage.size.y);
        context.live.set(object, NUMBER_SAMPLES, stage.samples);
        context.live.set(object, NUMBER_SCENE_BYTES, stage.device.memory_of(PURPOSE_SCENE.text()));
        context.live.set(object, NUMBER_EFFECT_BYTES, stage.device.memory_of(PURPOSE_EFFECTS.text()));
    }
};

/// The whole scene with its effects, to where `render2d` draws. On an error what was drawn until then is shown, without
/// effects, and the frame goes on as after any scene.
pub const Stage.draw := fn(
    stage: *mut Stage,
    renderer: *mut Renderer,
    frame: *mut gpu.Frame,
    scene: *mut Scene,
    effects: *Effects,
    site: meta.Location = meta.caller(),
) -> Result(void, gpu.Error) {
    let into := stage.open(frame, scene);
    defer(.error) stage.close(frame, scene, .{}, site);
    renderer.draw(frame, scene, into)!;
    let passes := stage.passes(scene, effects)!;
    stage.close(frame, scene, passes[..], site);
    return .value;
};
