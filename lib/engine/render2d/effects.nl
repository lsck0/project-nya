//! What lies over a scene: light, haze, a blur of what is behind, a glow along the edges, a flash.
scope effects;

const cameras := scope "engine/render2d/camera";
const canvases := scope "engine/render2d/canvas";
const convert := scope "std/convert";
const gpu := scope "engine/gpu";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const settings := scope "engine/settings";
const shader := scope "engine/render2d/shader";
const shapes := scope "engine/render2d/shapes";
const slice := scope "std/slice";
const window := scope "engine/window";

const .{ Canvas } := canvases;
const .{ Rect } := cameras;
const .{ Color } := scope "std/color";

pub const LIGHTS_MAX: u32 = 16;

pub const Light := struct {
    /// In the camera's world.
    position: f32x2;
    /// Where it ends, in the same units.
    radius: f32;
    color: f32x3 = .{ 1.0, 1.0, 1.0 };
    intensity: f32 = 1.0;
};

@gpu.layout(.std140)
const LightsUniform := struct {
    /// The position in pixels, the radius and the intensity.
    lights: f32x4[LIGHTS_MAX] = .{};
    colors: f32x4[LIGHTS_MAX] = .{};
    /// The fourth is how many lights there are.
    ambient: f32x4;
};

/// What a pixel is multiplied by. Every light falls off smoothly to nothing at its radius.
@shader(.fragment)
const lights_fragment := fn(input: gpu.FullscreenVarying, @gpu.uniform(0) scene: *LightsUniform) -> gpu.Shaded {
    let mut sum := scene.ambient.xyz;
    for index in 0 .. LIGHTS_MAX {
        let light := scene.lights[index];
        if convert.round_nearest(f32, index) >= scene.ambient.w or light.z <= 0.0 {
            break;
        }
        let share := math.length(light.xy - input.position.xy) / light.z;
        if share < 1.0 {
            let falloff := 1.0 - share * share;
            sum += scene.colors[index].xyz * (falloff * falloff * light.w);
        }
    }
    return .{ color = .{ sum.x, sum.y, sum.z, 1.0 } };
};

const LIGHTS := gpu.shaders(gpu.fullscreen_vertex, lights_fragment);

/// Leaves of everything drawn so far what `ambient` and the lights show of it. The first `LIGHTS_MAX` lights count, so
/// put those that matter first.
pub const lights_apply := fn(
    view: *mut window.Window,
    lights: Slice(*Light),
    ambient: f32x3,
    site: meta.Location = meta.caller(),
) {
    let .some(canvas) := canvases.canvas_of(view) else {
        return;
    };
    let .some(frame) := canvas.frame else {
        canvas.drop("lights_apply", .no_frame, site);
        return;
    };
    // The scene has to be there before it is multiplied.
    canvas.flush(.requested);
    if lights.count > LIGHTS_MAX and not context.render2d.is_lights_told {
        context.render2d.is_lights_told = true;
        log.warn("only some lights are drawn", .{ lights = lights.count, most = LIGHTS_MAX });
    }
    let .some(pipeline) := canvases.pipeline_of(frame.device, &LIGHTS, .multiply) else {
        canvas.drop("lights_apply", .shader_refused, site);
        return;
    };
    let place := canvas.view_now();
    let zoom := canvas.zoom();
    let count := math.min(lights.count, LIGHTS_MAX);
    let mut uniform: LightsUniform = .{
        ambient = .{ ambient.x, ambient.y, ambient.z, convert.round_nearest(f32, count) },
    };
    for index in 0 .. count {
        let light := &lights[index];
        let pixel := place.to_screen(light.position);
        uniform.lights[index] = .{ pixel.x, pixel.y, light.radius * zoom, light.intensity };
        uniform.colors[index] = .{ light.color.x, light.color.y, light.color.z, 0.0 };
    }
    let given := gpu.uniform_of(LIGHTS, .fragment, 0, &uniform);
    if let .error(failure) := frame.fullscreen(pipeline, .{}, slice.of_one(&given), site) {
        log.error("the lights were not drawn", .{ failure = f"{failure}" });
    }
};

/// Air between the planes of a flat world.
pub const Haze := struct {
    color: Color = .{ red = 0.7, green = 0.75, blue = 0.8 };
    /// How much a unit of distance hides, 0 to 64.
    density: f32 = 0.0;
    /// How much thinner it is at the top of the target, 0 to 1.
    falloff: f32 = 0.0;
};

/// A veil as thick as the air between two planes `distance` apart. Drawn after each plane from the furthest on, the
/// veils add up as fog does.
pub const haze := fn(view: *mut window.Window, air: Haze, distance: f32, site: meta.Location = meta.caller()) {
    if not (air.density > 0.0 and distance > 0.0) {
        return;
    }
    let density := math.clamp(air.density, 0.0 ..= 64.0);
    let bottom := with_alpha(air.color, air.color.alpha * (1.0 - math.exp(-density * distance)));
    let top := with_alpha(bottom, bottom.alpha * (1.0 - gpu.saturate(air.falloff)));
    over_all(view, .{ top, top, bottom, bottom }, site);
};

const with_alpha := fn(color: Color, alpha: f32) -> Color {
    let mut result := color;
    result.alpha = alpha;
    return result;
};

/// The colors over the whole target, whatever the camera.
const over_all := fn(view: *mut window.Window, colors: Color[4], site: meta.Location) {
    let size := target_size(view);
    without_camera(
        view,
        fn[view, size, colors, site]() {
            shapes.gradient(view, .{ width = size.x, height = size.y }, colors, site);
        },
    );
};

const target_size := fn(view: *mut window.Window) -> f32x2 {
    return if let .some(canvas) := canvases.canvas_of(view) {
        canvas.size()
    } else {
        cameras.size_in_pixels(view.pixels)
    };
};

/// Runs `draw` in the target's pixels.
const without_camera := fn(view: *mut window.Window, $draw: fn()) {
    let .some(canvas) := canvases.canvas_of(view) else {
        draw();
        return;
    };
    let mut state := canvas.state;
    state.camera = .none;
    let before := canvas.state_set(state);
    draw();
    _ = canvas.state_set(before);
};

/// A glow from the target's edges inward, as for a wound or a warning.
pub const edge_glow := fn(
    view: *mut window.Window,
    /// How far it reaches, as a part of the shorter side, up to half.
    reach: f32,
    color: Color,
    intensity: f32 = 1.0,
    site: meta.Location = meta.caller(),
)
requires reach >= 0.0 and reach <= 0.5
{
    if not (intensity > 0.0) {
        return;
    }
    let size := target_size(view);
    let edge := reach * math.min(size.x, size.y);
    let full := with_alpha(color, color.alpha * intensity);
    let clear := with_alpha(color, 0.0);
    without_camera(
        view,
        fn[view, size, edge, full, clear, site]() {
            shapes.gradient(view, .{ width = size.x, height = edge }, .{ full, full, clear, clear }, site);
            let low: Rect = .{ y = size.y - edge, width = size.x, height = edge };
            shapes.gradient(view, low, .{ clear, clear, full, full }, site);
            shapes.gradient(view, .{ width = edge, height = size.y }, .{ full, clear, clear, full }, site);
            let right: Rect = .{ x = size.x - edge, width = edge, height = size.y };
            shapes.gradient(view, right, .{ clear, full, full, clear }, site);
        },
    );
};

/// The color over the whole target. For a player who asked for calm flashes it comes and goes by small steps.
pub const flash := fn(view: *mut window.Window, color: Color, intensity: f32, site: meta.Location = meta.caller()) {
    let mut coverage := color.alpha * math.max(intensity, 0.0);
    if settings.accessibility().flash_reduction and let .some(canvas) := canvases.canvas_of(view) {
        coverage = flash_calmed(canvas, coverage);
    }
    if not (coverage > 0.0) {
        return;
    }
    let size := target_size(view);
    without_camera(
        view,
        fn[view, size, color, coverage, site]() {
            let area: Rect = .{ width = size.x, height = size.y };
            shapes.rectangle(view, area, .{ color = with_alpha(color, coverage) }, site);
        },
    );
};

const flash_calmed := fn(canvas: *mut Canvas, coverage: f32) -> f32 {
    let kept := &mut canvas.flash;
    if kept.frame != canvas.frame_number {
        // The last flash counts only where it was drawn in the frame just before. One that asked for none showed none.
        kept.last = if kept.frame + 1 == canvas.frame_number { kept.shown } else { 0.0 };
        kept.shown = 0.0;
        kept.frame = canvas.frame_number;
    }
    // Several in one frame each step from the last frame, and the next steps from the brightest.
    let shown := canvases.flash_limit(kept.last, coverage, context.render2d.clock.seconds);
    kept.shown = math.max(kept.shown, shown);
    return shown;
};

// A blur of what is behind.

@gpu.layout(.std140)
const BlurUniform := struct {
    /// From one tap to the next, in the picture's width and height.
    step: f32x2;
    /// How many samples each tap is spread over, 1 to `BLUR_PARTS_MAX`.
    parts: f32;
};

/// Samples a tap is spread over where the taps stand far apart, which is what a bilinear sample covers of the source.
const BLUR_PARTS_MAX: u32 = 4;

/// Nine taps along one direction, each of up to four samples, so that a wide one shows no stripes.
@shader(.fragment)
const blur_fragment := fn(
    input: gpu.FullscreenVarying,
    @gpu.sampler(0) picture: gpu.Texture2D(f32x4),
    @gpu.uniform(0) blur: *BlurUniform,
) -> gpu.Shaded {
    let weights: f32[9] = .{
        0.0162162162,
        0.0540540541,
        0.1216216216,
        0.1945945946,
        0.2270270270,
        0.1945945946,
        0.1216216216,
        0.0540540541,
        0.0162162162,
    };
    let parts := blur.parts;
    let mut sum: f32x4 = .{ 0.0, 0.0, 0.0, 0.0 };
    for tap in 0 .. 9 {
        for part in 0 .. BLUR_PARTS_MAX {
            let part_number := convert.round_nearest(f32, part);
            if part_number >= parts {
                break;
            }
            let offset := convert.round_nearest(f32, tap) - 4.0 + (part_number + 0.5) / parts - 0.5;
            sum += picture.sample_level(input.uv + blur.step * offset, 0.0) * (weights[tap] / parts);
        }
    }
    return .{ color = sum };
};

const BLUR := gpu.shaders(gpu.fullscreen_vertex, blur_fragment);

/// The pixels around a blurred area that the two passes shade beyond it, so that a sample of the blurred picture at the
/// area's edge finds shaded pixels on both sides.
const BACKDROP_MARGIN: f32 = 4.0;

/// How far the nine taps reach from a pixel, in the taps' steps.
const BLUR_REACH: f32 = 4.375;

/// Shows everything drawn before it out of focus in `area`, which is in the target's pixels: frosted glass behind a
/// panel. `radius` is in pixels. The screen's picture is there from the second frame on that asks for it.
pub const backdrop_blur := fn(view: *mut window.Window, area: Rect, radius: f32, site: meta.Location = meta.caller()) {
    let .some(canvas) := canvases.canvas_of(view) else {
        return;
    };
    if not (radius > 0.0 and area.width > 0.0 and area.height > 0.0) {
        canvas.drop("backdrop_blur", .invisible, site);
        return;
    }
    if canvas.frame is .none {
        canvas.drop("backdrop_blur", .no_frame, site);
        return;
    }
    canvas.flush(.requested);
    let .some(sharp) := canvas.target_read() else {
        canvas.drop("backdrop_blur", .screen_unread, site);
        return;
    };
    let blurred := switch backdrop_make(canvas, sharp, area, radius, site) {
        case .value(texture): { texture };
        case .error(reason): {
            canvas.drop("backdrop_blur", reason, site);
            return;
        };
    };
    let size := canvas.size();
    let mut state := canvas.state;
    state.camera = .none;
    state.blend = .alpha;
    let before := canvas.state_set(state);
    let texture: gpu.Binding = .{ texture = blurred, sampler = .some(.{}) };
    let need: canvases.Need = .{ texture = .some(texture), vertices = 4, indices = 6 };
    if let .some(room) := canvas.room("backdrop_blur", &need, site) {
        let white := shader.color_pack(.{ 1.0, 1.0, 1.0, 1.0 });
        let low: f32x2 = .{ area.x / size.x, area.y / size.y };
        let high: f32x2 = .{ (area.x + area.width) / size.x, (area.y + area.height) / size.y };
        room.quad(0, area.corners(), low, high, white, shader.kind_pack(.picture, room.slot));
        canvas.room_close(&room);
    }
    // Another backdrop writes over this one's texture, so it is drawn before that can happen.
    canvas.flush(.requested);
    _ = canvas.state_set(before);
};

/// `area` grown by `across` to the left and right and by `down` above and below.
const backdrop_grown := fn(area: Rect, across: f32, down: f32) -> Rect {
    return .{
        x = area.x - across,
        y = area.y - down,
        width = area.width + across * 2.0,
        height = area.height + down * 2.0,
    };
};

/// Every pixel of the half-size textures that `box`, in the target's pixels, touches.
const backdrop_pixels := fn(box: Rect) -> gpu.Rect {
    let left := math.floor(box.x / 2.0);
    let top := math.floor(box.y / 2.0);
    return .{
        x = convert.saturate(s32, left),
        y = convert.saturate(s32, top),
        width = convert.saturate(s32, math.ceil((box.x + box.width) / 2.0) - left),
        height = convert.saturate(s32, math.ceil((box.y + box.height) / 2.0) - top),
    };
};

/// The samples each tap is spread over where the taps stand `step` source pixels apart: enough that no gap between
/// samples is wider than the two pixels a bilinear sample covers.
const blur_parts := fn(step: f32) -> f32 {
    return math.min(math.max(math.ceil(step / 2.0), 1.0), convert.round_nearest(f32, BLUR_PARTS_MAX));
};

/// `sharp` blurred, of which only `area` and what its blur reads is made. `sharp` itself is no answer where the blur
/// fails: it is the picture that is drawn into.
const backdrop_make := fn(
    canvas: *mut Canvas,
    sharp: gpu.Texture,
    area: Rect,
    radius: f32,
    site: meta.Location,
) -> Result(gpu.Texture, canvases.Drop) {
    let .some(frame) := canvas.frame else {
        return .error(.no_frame);
    };
    let device := frame.device;
    let entry := device.texture(sharp);
    let format := entry.format;
    let whole := cameras.size_in_pixels(.{ entry.width, entry.height });
    // Half the size: it is soft in any case, and a quarter of the pixels is a quarter of the work.
    let half: u32x2 = .{ math.max(entry.width / 2, 1), math.max(entry.height / 2, 1) };
    // The device logs what it refuses.
    let .value(across) := canvases.target_ensure(
        device,
        &mut canvas.backdrop[0],
        "backdrop across",
        half,
        format,
    ) else {
        return .error(.out_of_memory);
    };
    let .value(down) := canvases.target_ensure(device, &mut canvas.backdrop[1], "backdrop", half, format) else {
        return .error(.out_of_memory);
    };
    let .some(pipeline) := canvases.pipeline_of(device, &BLUR, .none) else {
        return .error(.shader_refused);
    };
    let section := frame.section_set(gpu.Label.of("backdrop blur"));
    defer {
        _ = frame.section_set(section);
        canvas.target_resume();
    }
    let sources: gpu.Texture[2] = .{ sharp, across };
    let targets: gpu.Texture[2] = .{ across, down };
    // The two passes make a wide bell out of a narrow one, whose taps stand this far apart.
    let step := radius / math.sqrt(2.0);
    // The second pass reads the first's picture this far above and below each pixel of the area.
    let reach := math.ceil(step * BLUR_REACH) + BACKDROP_MARGIN;
    let areas: Rect[2] = .{
        backdrop_grown(area, BACKDROP_MARGIN, reach + BACKDROP_MARGIN),
        backdrop_grown(area, BACKDROP_MARGIN, BACKDROP_MARGIN),
    };
    // The second pass reads the first's half-size picture.
    let parts: f32[2] = .{ blur_parts(step), blur_parts(step / 2.0) };
    for pass in 0 .. 2 {
        let uniform: BlurUniform = .{
            step = if pass == 0 { .{ step / whole.x, 0.0 } } else { .{ 0.0, step / whole.y } },
            parts = parts[pass],
        };
        let given := gpu.uniform_of(BLUR, .fragment, 0, &uniform);
        let source: gpu.Binding = .{ texture = sources[pass], sampler = .some(.{}) };
        frame.target_set(.some(&gpu.target_of(targets[pass])), .some(.{ 0.0, 0.0, 0.0, 0.0 }));
        let scissor := backdrop_pixels(areas[pass]);
        let .value(outcome) := frame.fullscreen_within(
            pipeline,
            slice.of_one(&source),
            slice.of_one(&given),
            .some(scissor),
            site,
        ) else {
            return .error(.out_of_memory);
        };
        if not outcome.is_drawn() {
            return .error(if outcome == .pipeline_refused { .shader_refused } else { .input_missing });
        }
    }
    return .value(down);
};
