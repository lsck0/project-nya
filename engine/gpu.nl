//! The GPU: a device, what lives on it, and frames drawn into windows, over SDL's GPU API. Shaders are functions of the
//! program marked `@shader`, `std/gpu`, whose names this module passes on.
//!
//! With `engine/app` there is nothing to open. The device, `context.gpu.device`, and a screen for each window are there
//! before `start`, every window has its frame while the `draw` systems run, and `frame_of(view)` is that frame:
//!
//! ```nya
//! const TRIANGLE := gpu.shaders(triangle_vertex, triangle_fragment);
//!
//! #app.System.{ phase = .draw }
//! const triangle_draw := fn(view: *mut window.Window) {
//!     let .some(frame) := gpu.frame_of(view) else {
//!         return;
//!     };
//!     _ = frame.draw(.{ pipeline = context.state.pipeline, vertices = .some(context.state.corners), count = 3 });
//! };
//! ```
//!
//! A program with a loop of its own does the same by hand:
//!
//! ```nya
//! let device := gpu.Device.open(context.allocator)!;
//! defer device.close();
//! let screen := device.screen_open(view)!;
//! while view.is_open() limit none {
//!     if let .some(frame) := screen.frame_begin()! {
//!         _ = frame.draw(.{ pipeline, vertices = .some(corners), count = 3 });
//!         frame.end()!;
//!     }
//! }
//! ```
//!
//! Colors are premultiplied everywhere: red, green and blue are already multiplied by alpha, a picture is converted as
//! it is loaded, and `.alpha` blends ONE over ONE_MINUS_SRC_ALPHA. With straight alpha a filter would mix the color
//! hidden in empty texels into every edge.
//!
//! Without a window or a GPU the same program runs under `gpu.headless()`: everything is made, checked, counted and
//! listed, and only the pixels are missing.
scope gpu;

const app := scope "engine/app";
const devices := scope "engine/gpu/device";
const error := scope "std/error";
const log := scope "std/log";
const outputs := scope "engine/gpu/output";
const pipelines := scope "engine/gpu/pipeline";
const records := scope "engine/gpu/record";
const screens := scope "engine/gpu/screen";
const tables := scope "engine/gpu/table";
const timing := scope "engine/gpu/times";
const validation := scope "engine/gpu/validation";
const window := scope "engine/window";

/// What shader functions are written with.
pub const .{
    Texture2D,
    Texture3D,
    ddx,
    ddy,
    discard,
    fwidth,
    instance_index,
    invocation,
    layout,
    position,
    sampler,
    storage,
    target,
    texture,
    trap_read,
    uniform,
    vertex_index,
    workgroup,
} := scope "std/gpu";

pub const .{ brightness, saturate, smoothstep, unmultiplied } := scope "engine/gpu/shading";

pub const .{
    Claim,
    DeviceRequest,
    Error,
    Fault,
    FaultKind,
    Gpu,
    LABEL_BYTES_MAX,
    Label,
    Operation,
    Refused,
    Simulation,
    Swapchain,
    Table,
    headless,
    number,
    refused,
    simulated,
} := tables;

pub const .{
    Address,
    Alpha,
    Buffer,
    BufferEntry,
    BufferOptions,
    ComputePipeline,
    Copy,
    Device,
    DeviceOptions,
    Filter,
    ImageOptions,
    Memory,
    Pipeline,
    Region,
    SamplerOptions,
    Texture,
    TextureEntry,
    TextureOptions,
    TextureState,
    bytes_of,
    premultiply,
    texture_bytes,
} := devices;

pub const .{
    Attribute,
    Blend,
    ComputePipelineEntry,
    ComputeShader,
    Depth,
    PipelineEntry,
    PipelineOptions,
    Shaders,
    Stage,
    StageKind,
    TargetShape,
    Uniform,
    Variant,
    compute_shader,
    instanced_shaders,
    shaders,
    uniform_bytes,
    uniform_of,
} := pipelines;

pub const .{
    Binding,
    CaptureOptions,
    Dispatch,
    Draw,
    DrawRecord,
    Frame,
    FrameStatistics,
    HighDynamicRange,
    Outcome,
    Present,
    Rect,
    Screen,
    ScreenOptions,
    Target,
    target_of,
} := screens;

pub const .{ FullscreenVarying, FullscreenVertex, Image, Shaded, fullscreen_vertex } := outputs;
pub const .{ Call, Record } := records;
pub const .{ SectionTime } := timing;
pub const .{ Counts } := validation;

/// The window's open frame, `.none` outside of a frame and while the window cannot be drawn on.
pub const frame_of := fn(view: *window.Window) -> ?*mut Frame {
    let .some(device) := context.gpu.device else {
        return .none;
    };
    let .some(screen) := device.screen_of(view) else {
        return .none;
    };
    return screen.frame_open();
};

/// The window's screen, `.none` for one without.
pub const screen_of := fn(view: *window.Window) -> ?*mut Screen {
    let .some(device) := context.gpu.device else {
        return .none;
    };
    return device.screen_of(view);
};

// What `engine/app` runs.

/// A display without windows to see has no use for a device, unless the program brought a table of its own.
const table_choose := fn() {
    if let .some(display) := context.windows.display and display.capabilities.is_headless {
        if context.gpu.table.simulation is .none {
            context.gpu.table = headless();
        }
    }
};

/// The device a patched program kept across its restart is used as it is.
#app.System.{ phase = .device_open, provides = .{ .gpu } }
const device_open := fn() -> Result(void, error.Error) {
    table_choose();
    // A phase that fails leaves out this module's `device_close`.
    defer(.error) device_close();
    let device := if let .some(kept) := context.gpu.device {
        kept
    } else {
        Device.open(context.allocator, context.gpu.options)!
    };
    for view in window.walk() {
        if device.screen_of(view) is .none {
            _ = device.screen_open(view, context.gpu.screen)!;
        }
    }
};

#app.System.{ phase = .device_close }
const device_close := fn() {
    if let .some(device) := context.gpu.device {
        device.close();
    }
};

/// The first window opens before the device, which claims it as it opens.
#window.Opened
const window_claim := fn(view: *mut window.Window) -> Result(void, error.Error) {
    if let .some(device) := context.gpu.device {
        _ = device.screen_open(view, context.gpu.screen)!;
    }
};

#window.Closing
const window_release := fn(view: *mut window.Window) {
    if let .some(screen) := screen_of(view) {
        screen.close();
    }
};

#app.System.{ phase = .draw_begin, needs = .{ .gpu } }
const frames_begin := fn() {
    let .some(device) := context.gpu.device else {
        return;
    };
    for index in 0 .. device.screens.items.count {
        // The screen logs why it has none.
        _ = device.screens[index].frame_begin();
        if device.is_lost {
            return;
        }
    }
};

#app.System.{ phase = .draw_end, needs = .{ .gpu } }
const frames_end := fn() {
    let .some(device) := context.gpu.device else {
        return;
    };
    for index in 0 .. device.screens.items.count {
        if let .some(frame) := device.screens[index].frame_open() {
            if let .error(failure) := frame.end() and not device.is_lost {
                log.error("a frame was not submitted", .{ failure = f"{failure}" });
            }
        }
    }
};
