//! Flat pictures: shapes, images, sprites and text, in layers and through a camera, with light and effects over them.
//!
//! ```nya
//! #app.System.{ phase = .draw }
//! const hud_draw := fn(view: *mut window.Window) {
//!     render2d.rectangle(view, .{ x = 20, y = 20, width = 200, height = 40 }, .{ color = PANEL, radius = 8 });
//!     render2d.text(view, .{ size = 18 }, "Score", .{ 32, 30 });
//! };
//! ```
//!
//! Every call takes the window it draws into and finds the frame through it. Positions are pixels from the top left, or
//! a camera's world after `camera_set`. Colors are `std/color`'s and are multiplied by their alpha on
//! the way, as pictures are when they load. A shape, a tint and a text hold 8 bits a channel, so past 1 is 1.
//!
//! Calls are gathered and drawn together, later ones over earlier ones and higher layers over lower ones. Whoever draws
//! into the frame without this module, as `engine/render3d` does, calls `flush(view)` first. Outside of the `draw`
//! phase, and in a program without a device, a call draws nothing.
//!
//! In the builds that measure, `drawn(view)` has every call of the last frame with its place in the program, why it
//! began a batch of its own, and why it drew nothing where it did not. `batches(view)` has the batches, `statistics`
//! the sums, which the log takes as `render2d.*` too.
//!
//! What stands here holds across a hot reload: faces, laid out text, letters and pipelines. A changed shader function
//! replaces its pipeline at the next frame.
scope render2d;

const app := scope "engine/app";
const cameras := scope "engine/render2d/camera";
const canvases := scope "engine/render2d/canvas";
const cover := scope "engine/render2d/cover";
const gpu := scope "engine/gpu";
const window := scope "engine/window";
const .{ Color } := scope "std/color";

pub const .{ Camera, Follow, Follower, Isometric, Rect, Shake, TopDown, View, blend } := cameras;

pub const .{ Kind, Shaded, Shader, Varying, Vertex, shader, varying_vertex } := scope "engine/render2d/shader";

pub const .{
    BatchRecord,
    Blend,
    Canvas,
    Clock,
    Drawn,
    Drop,
    Flush,
    Need,
    Render2d,
    Room,
    Split,
    State,
    Statistics,
    canvas_existing,
    canvas_of,
    flash_limit,
    pipeline_of,
} := canvases;

pub const .{
    RectangleOptions,
    circle,
    gradient,
    line,
    polyline,
    rectangle,
    ring,
    triangle,
} := scope "engine/render2d/shapes";

pub const .{
    CutOptions,
    Fit,
    ImageOptions,
    NineSliceOptions,
    PictureOptions,
    Piece,
    Pieces,
    Sheet,
    Sprite,
    fit_place,
    image,
    nine_slice,
    picture,
    picture_quad,
    pieces_of,
    sprite,
} := scope "engine/render2d/sprite";

pub const .{ FACE_MONO, FACE_STRONG, FACE_TEXT, Face } := scope "engine/render2d/faces";

pub const .{
    Align,
    FaceError,
    FaceSource,
    Font,
    Fonts,
    Glyph,
    Line,
    Run,
    TextOptions,
    TextStatistics,
    face,
    face_default,
    face_default_set,
    face_fallback_add,
    face_names,
    face_register,
    faces_update,
    run_of,
    text,
    text_statistics,
} := scope "engine/render2d/text";

pub const .{
    Haze,
    LIGHTS_MAX,
    Light,
    backdrop_blur,
    edge_glow,
    flash,
    haze,
    lights_apply,
} := scope "engine/render2d/effects";

pub const .{
    Antialias,
    Bloom,
    Crt,
    EyeAdaptation,
    Grade,
    HeatShimmer,
    Pass,
    Passed,
    Pixelate,
    Post,
    SpeedLines,
    Steps,
    TiltShift,
    Vignette,
    passes_run,
    post_begin,
    post_end,
    post_is_open,
    post_steps,
} := scope "engine/render2d/post";

// How what follows is drawn. Each setter returns what held before, to be put back. All of it starts over each frame.

pub const state := fn(view: *mut window.Window) -> State {
    return if let .some(canvas) := canvas_of(view) { canvas.state } else { .{} };
};

pub const state_set := fn(view: *mut window.Window, wanted: State) -> State {
    return if let .some(canvas) := canvas_of(view) { canvas.state_set(wanted) } else { .{} };
};

pub const layer := fn(view: *mut window.Window) -> s32 {
    return state(view).layer;
};

/// Higher ones cover lower ones, whatever the order of the calls.
pub const layer_set := fn(view: *mut window.Window, wanted: s32) -> s32 {
    let before := if let .some(canvas) := canvas_of(view) {
        let mut changed := canvas.state;
        changed.layer = wanted;
        canvas.state_set(changed).layer
    } else {
        State.{}.layer
    };
    if let .some(written) := canvases.recording() {
        written.call("layer_set");
        written.write(wanted);
    }
    return before;
};

pub const clip := fn(view: *mut window.Window) -> ?Rect {
    return state(view).clip;
};

/// Nothing is drawn outside of it, `.none` for the whole target. In the target's pixels, whatever the camera.
pub const clip_set := fn(view: *mut window.Window, wanted: ?Rect) -> ?Rect {
    let before := if let .some(canvas) := canvas_of(view) {
        let mut changed := canvas.state;
        changed.clip = wanted;
        canvas.state_set(changed).clip
    } else {
        State.{}.clip
    };
    if let .some(written) := canvases.recording() {
        if let .some(area) := wanted {
            written.call("scissor_begin");
            written.write(area);
        } else {
            written.call("scissor_end");
        }
    }
    return before;
};

pub const camera := fn(view: *mut window.Window) -> ?Camera {
    return state(view).camera;
};

/// Positions are the camera's world from here on, `.none` for the target's pixels.
pub const camera_set := fn(view: *mut window.Window, wanted: ?Camera) -> ?Camera {
    let before := if let .some(canvas) := canvas_of(view) {
        let mut changed := canvas.state;
        changed.camera = wanted;
        canvas.state_set(changed).camera
    } else {
        State.{}.camera
    };
    return before;
};

pub const blend_set := fn(view: *mut window.Window, wanted: Blend) -> Blend {
    let before := if let .some(canvas) := canvas_of(view) {
        let mut changed := canvas.state;
        changed.blend = wanted;
        canvas.state_set(changed).blend
    } else {
        State.{}.blend
    };
    return before;
};

/// The world's point under a pixel of the target, as for the pointer.
pub const to_world := fn(view: *mut window.Window, pixel: f32x2) -> f32x2 {
    return if let .some(canvas) := canvas_of(view) { canvas.view_now().to_world(pixel) } else { pixel };
};

pub const to_screen := fn(view: *mut window.Window, world: f32x2) -> f32x2 {
    return if let .some(canvas) := canvas_of(view) { canvas.view_now().to_screen(world) } else { world };
};

/// Of what is drawn into now, in pixels.
pub const size := fn(view: *mut window.Window) -> f32x2 {
    return if let .some(canvas) := canvas_of(view) {
        canvas.size()
    } else {
        cameras.size_in_pixels(view.pixels)
    };
};

// What it is drawn into.

/// Draws go into `target`, `gpu.target_of(texture)`, until `target_end`. With `clear` it starts as that color, else as
/// it is. False where there is no frame or too many targets are open, and what follows is not drawn into it.
pub const target_begin := fn(view: *mut window.Window, target: gpu.Target, clear: ?Color = .none) -> b8 {
    let .some(canvas) := canvas_of(view) else {
        return false;
    };
    // A target holds colors with their alpha multiplied in, as everything drawn into it does.
    let start: ?f32x4 = if let .some(color) := clear {
        .some(.{ color.red * color.alpha, color.green * color.alpha, color.blue * color.alpha, color.alpha })
    } else {
        .none
    };
    return canvas.target_push(target, start);
};

/// Only after a `target_begin` that was true.
pub const target_end := fn(view: *mut window.Window) {
    if let .some(canvas) := canvas_of(view) {
        canvas.target_pop();
    }
};

/// Draws everything gathered so far, before something draws into the frame itself.
pub const flush := fn(view: *mut window.Window) {
    if let .some(canvas) := canvas_of(view) {
        canvas.flush(.requested);
    }
};

// What was drawn.

/// Of the last whole frame.
pub const statistics := fn(view: *mut window.Window) -> Statistics {
    return if let .some(canvas) := canvas_of(view) { canvas.statistics_last } else { .{} };
};

/// Every call of the last whole frame in its order, none in a build that does not measure. It holds until the frame
/// after the current one begins.
pub const drawn := fn(view: *mut window.Window) -> Slice(*Drawn) {
    return if let .some(canvas) := canvas_of(view) { canvas.calls_last.items } else { .{} };
};

pub const batches := fn(view: *mut window.Window) -> Slice(*BatchRecord) {
    return if let .some(canvas) := canvas_of(view) { canvas.records_last.items } else { .{} };
};

// What `engine/app` runs. A program with a loop of its own calls these four itself.

/// Moves the effects' time on, once a frame.
pub const clock_advance := fn(seconds: f32) {
    let clock := &mut context.render2d.clock;
    clock.seconds = seconds;
    clock.running += seconds;
};

/// Draws what is gathered in every window, before `gpu.Frame.end`.
pub const frames_finish := fn() {
    let kept := &context.render2d.canvases;
    for index in 0 .. kept.count {
        let canvas := kept[index];
        if canvas_of(canvas.view) is .some(_) and canvas.frame is .some(_) {
            canvas.flush(.frame_end);
            canvas.frame_finish();
        }
    }
};

/// Before the window's screen closes.
pub const canvas_close := fn(view: *mut window.Window) {
    canvases.canvas_close(view);
};

/// Before the device closes.
pub const all_close := fn() {
    canvases.all_close();
};

#app.System.{ phase = .frame }
const clock_system := fn(frame: app.Frame) {
    clock_advance(frame.seconds);
};

/// After the store took in what changed, and before any text is drawn.
#app.System.{ phase = .draw_begin, after = .{ "asset.program_update" } }
const faces_system := fn() {
    faces_update();
};

/// The cover of a running `engine/tween/transition`. What should stay above it is drawn into the highest layer by a
/// system of this phase that stands after `render2d.cover_system` and before `render2d.finish_system`.
#app.System.{ phase = .draw_end, before = .{ "render2d.finish_system" }, needs = .{ .gpu } }
const cover_system := fn() {
    for view in window.walk() {
        if view.is_drawable() {
            cover.draw(view);
        }
    }
};

#app.System.{ phase = .draw_end, before = .{ "gpu.frames_end" }, needs = .{ .gpu } }
const finish_system := fn() {
    frames_finish();
};

/// The highest order closes first, and the screen's is 0.
#window.Closing.{ order = 1 }
const window_release := fn(view: *mut window.Window) {
    canvases.canvas_close(view);
};

/// A phase before `device_close`, while the device can still take its textures back, and before the store frees the bytes
/// of the faces.
#app.System.{ phase = .asset_close, before = .{ "asset.program_close" } }
const close_system := fn() {
    canvases.all_close();
};
