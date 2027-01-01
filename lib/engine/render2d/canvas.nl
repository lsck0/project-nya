//! What is drawn into one window, gathered until something has to be drawn for it.
//!
//! Every shape, picture and letter becomes triangles in one list. Neighbours that the GPU can draw in one go form a
//! batch. A new one starts where the shader, the blending, the clip, the camera or the layer changes, or where a
//! batch would need more than `TEXTURES_MAX` textures. `flush` sorts the batches by layer, joins those that nothing
//! drawn between keeps apart, uploads once and draws.
//!
//! In the builds that measure, `drawn(view)` lists every call with its place in the program, its batch, why that batch
//! was started, and why the call was left out where it was; `batches(view)` lists the batches.
scope canvas;

const arena := scope "std/arena";
const cameras := scope "engine/render2d/camera";
const convert := scope "std/convert";
const gpu := scope "engine/gpu";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const post := scope "engine/render2d/post";
const raw := scope "std/os/raw";
const sdl := scope "sdl";
const settings := scope "engine/settings";
const shader := scope "engine/render2d/shader";
const slice := scope "std/slice";
const storage := scope "std/memory";
const texts := scope "engine/render2d/text";
const window := scope "engine/window";

const .{ Camera, Rect, View } := cameras;
const .{ Shader, Space, Vertex } := shader;

pub const VERTICES_MAX: u32 = 98304;
pub const INDICES_MAX: u32 = VERTICES_MAX * 2;
pub const BATCHES_MAX: u64 = 512;
pub const TEXTURES_MAX: u64 = 4;

/// Different values of the program's own shaders that one flush holds.
const SHADERS_MAX: u64 = 64;

/// How many batches back one may be joined.
const JOIN_DISTANCE_MAX: u64 = 16;

/// Cameras one flush can hold, each change being another.
const SPACES_MAX: u64 = 64;

const CANVAS_BYTES_MAX: u64 = 67108864;

const CALLS: u64 = 0;
const LEFT_OUT: u64 = 1;
const BATCHES: u64 = 2;
const JOINED: u64 = 3;
const FLUSHES: u64 = 4;
const VERTICES: u64 = 5;
const REFUSED: u64 = 6;

const CANVAS := live.Kind.{
    name = "canvas",
    numbers = .{
        .{ name = "calls" },
        .{ name = "left out" },
        .{ name = "batches" },
        .{ name = "joined batches" },
        .{ name = "flushes" },
        .{ name = "vertices" },
        .{ name = "batches refused" },
    },
};

pub const Blend := enum u8 {
    alpha;
    additive;
    /// Darkens what is there by the drawn color.
    multiply;
    /// Replaces what is there.
    none;
};

/// Why a batch does not go on the one before it.
pub const Split := enum u8 {
    /// The first of a flush.
    first;
    layer;
    shader;
    /// Another value for the program's own shader.
    uniform;
    blend;
    clip;
    camera;
    /// It would need more textures than one batch binds.
    textures;
};

/// Why a call drew nothing.
pub const Drop := enum u8 {
    /// The window has no frame open: outside of the `draw` phase, or while it is minimized.
    no_frame;
    /// It has no size, or its color is transparent.
    invisible;
    /// More triangles than one flush holds.
    too_large;
    texture_loading;
    /// The stand-in for a missing picture is drawn in its place.
    texture_failed;
    font_missing;
    /// What it reads was not kept: the first frame that asks for the screen's picture has none yet.
    screen_unread;
    shader_refused;
    /// A pass before it was to draw what it reads and did not, so it would show what stood there in an earlier frame.
    input_missing;
    out_of_memory;
};

/// Why what was gathered had to be drawn.
pub const Flush := enum u8 {
    /// The frame ends.
    frame_end;
    /// Something else draws over it: a 3D scene, a post effect, a draw of the program's own.
    requested;
    /// Another target.
    target;
    /// The vertices, indices, batches or cameras are full.
    full;
};

/// One call.
pub const Drawn := struct {
    site: meta.Location;
    /// `rectangle`, `sprite`, `text`.
    what: String;
    layer: s32;
    vertices: u32;
    /// `batches(view)[batch]`, no batch for a call that was left out.
    batch: ?u32;
    /// Why it started its batch, `.none` where it joined the open one.
    split: ?Split;
    dropped: ?Drop;
};

pub const BatchRecord := struct {
    site: meta.Location;
    split: Split;
    layer: s32;
    calls: u32;
    vertices: u32;
    textures: u32;
    /// The flush it was drawn in, counted from 0.
    flush: u32;
    /// The batch it was drawn together with.
    joined: ?u32 = .none;
    outcome: gpu.Outcome = .nothing_to_draw;
};

pub const Statistics := struct {
    calls: u32 = 0;
    dropped: u32 = 0;
    vertices: u32 = 0;
    indices: u32 = 0;
    batches: u32 = 0;
    /// Batches drawn together with an earlier one.
    joined: u32 = 0;
    /// Batches, joined ones as one, not drawn since their shader has no pipeline. `gpu.Device.shader_refusal` says why.
    refused: u32 = 0;
    flushes: u32 = 0;
    /// By `Split`.
    splits: u32[SPLITS] = .{};
    /// By `Flush`.
    flush_reasons: u32[FLUSH_REASONS] = .{};
    /// By `Drop`.
    drops: u32[DROPS] = .{};
};

const SPLITS: u64 = meta.values(Split).count;
const FLUSH_REASONS: u64 = meta.values(Flush).count;
const DROPS: u64 = meta.values(Drop).count;

/// The area a batch covers in the target.
const Bounds := struct {
    low: f32x2 = .{ f32.infinity, f32.infinity };
    high: f32x2 = .{ -f32.infinity, -f32.infinity };
};

const Bounds.overlaps := fn(left: *Bounds, right: *Bounds) -> b8 {
    // Asked the other way round, so that a corner that is no number overlaps everything and nothing is drawn across it.
    let is_beside := left.low.x >= right.high.x or right.low.x >= left.high.x;
    let is_above := left.low.y >= right.high.y or right.low.y >= left.high.y;
    return not is_beside and not is_above;
};

const Bounds.add := fn(bounds: *mut Bounds, other: *Bounds) {
    bounds.low = math.min(bounds.low, other.low);
    bounds.high = math.max(bounds.high, other.high);
};

const Batch := struct {
    layer: s32 = 0;
    first: u32 = 0;
    count: u32 = 0;
    /// In `Canvas.shaders`, where the flush keeps the value of the program's own shader.
    shader: ?*Shader = .none;
    blend: Blend = .alpha;
    scissor: ?gpu.Rect = .none;
    space: u32 = 0;
    textures: list.Fixed(gpu.Binding, TEXTURES_MAX) = .{};
    bounds: Bounds = .{};
    /// In the records, and the site its draw is listed under.
    record: u32 = 0;
    site: meta.Location;
};

/// Targets inside of one another.
const TARGETS_MAX: u64 = 4;

/// How bright a flash was, so that the next frame's is no large step from it.
pub const FlashLimit := struct {
    last: f32 = 0.0;
    shown: f32 = 0.0;
    frame: u64 = 0;
};

/// A slow frame counts as no longer than this.
const FLASH_SECONDS_MAX: f32 = 0.05;

/// `wanted`, or as near to it as one frame may go from `shown`.
pub const flash_limit := fn(shown: f32, wanted: f32, seconds: f32) -> f32
requires math.is_finite(shown) and math.is_finite(wanted) and seconds >= 0.0
{
    let step := settings.FLASH_RATE_MAX * math.min(seconds, FLASH_SECONDS_MAX);
    return math.clamp(wanted, shown - step ..= shown + step);
};

/// How what follows is drawn, until it is set again. All of it goes back to this at each frame's start.
pub const State := struct {
    /// Higher ones cover lower ones. Within one, later calls cover earlier ones. This holds among what is drawn
    /// at once: a later flush, also one because the canvas is full, covers all layers of the one before.
    layer: s32 = 0;
    /// `.none` draws in the target's pixels.
    camera: ?Camera = .none;
    /// Nothing is drawn outside of it. In the target's pixels, whatever the camera.
    clip: ?Rect = .none;
    blend: Blend = .alpha;
};

pub const Canvas := struct {
    view: *mut window.Window;
    memory: arena.Arena;
    /// `.none` outside of a frame.
    frame: ?*mut gpu.Frame = .none;
    frame_number: u64 = 0;
    state: State = .{};
    space: ?u32 = .none;
    spaces: list.Fixed(View, SPACES_MAX) = .{};
    vertices: Slice(*mut Vertex);
    vertex_count: u32 = 0;
    indices: Slice(*mut u32);
    /// The indices again, in the order they are drawn.
    ordered: Slice(*mut u32);
    index_count: u32 = 0;
    batches: list.Fixed(Batch, BATCHES_MAX) = .{};
    /// The values of the program's own shaders that the batches name, each once, until the flush.
    shaders: list.Fixed(Shader, SHADERS_MAX) = .{};
    /// The draws of a flush: batches that were joined, in the order they are drawn. Not in the canvas itself, since
    /// a draw is handed to calls that take the canvas too.
    draws: Slice(*mut Joined);
    /// Whether the last batch may still grow.
    is_open: b8 = false;
    /// The log has said that a call was too large, and that the last flush was refused.
    is_large_told: b8 = false;
    is_refusal_told: b8 = false;
    /// What is drawn into in place of the screen, the last one now.
    targets: list.Fixed(gpu.Target, TARGETS_MAX) = .{};
    /// The post effects' textures and what they are to do.
    chain: post.Chain = .{};
    /// A blur's two steps, half as large as what it blurs.
    backdrop: (?gpu.Texture)[2] = .{ .none, .none };
    flash: FlashLimit = .{};
    vertex_buffer: gpu.Buffer;
    index_buffer: gpu.Buffer;
    statistics: Statistics = .{};
    statistics_last: Statistics = .{};
    calls: list.DynamicArray(Drawn);
    /// Calls and batches this frame made past `CALLS_PER_FRAME_MAX` and `RECORDS_PER_FRAME_MAX`, which are not listed.
    calls_unlisted: u64 = 0;
    records_unlisted: u64 = 0;
    /// What this frame's passes were to draw and did not. A pass that reads one of them is left out.
    stale: list.Fixed(gpu.Texture, STALE_MAX) = .{};
    calls_last: list.DynamicArray(Drawn);
    records: list.DynamicArray(BatchRecord);
    records_last: list.DynamicArray(BatchRecord);
    object: live.Object = .{};
};

pub const Clock := struct {
    /// Since the frame before.
    seconds: f32 = 0.0;
    /// Of all frames.
    running: f64 = 0.0;
};

/// A pipeline of this module, one for each shader and blending in use.
const PipelineKept := struct {
    shaders: *gpu.Shaders;
    blend: Blend;
    pipeline: gpu.Pipeline;
};

/// `context.render2d`: the canvas of each window and what they share.
#context.Field.{ name = "render2d" }
pub const Render2d := struct {
    /// The time of the frame, for effects that move by themselves.
    clock: Clock = .{};
    canvases: list.Fixed(*mut Canvas, window.WINDOWS_MAX) = .{};
    /// Windows whose canvas could not be made, which the log has said. Each call tries again.
    refused: list.Fixed(window.Handle, window.WINDOWS_MAX) = .{};
    pipelines: list.Fixed(PipelineKept, PIPELINES_MAX) = .{};
    /// The log has said that they are full.
    is_full_told: b8 = false;
    /// And that a scene has more lights than are drawn.
    is_lights_told: b8 = false;
    fonts: texts.Fonts = .{};
};

const PIPELINES_MAX: u64 = 128;

/// Calls that are listed while a window has no frame. The statistics count the others.
const CALLS_OUTSIDE_MAX: u64 = 1024;

/// Calls and batches a frame lists in the builds that measure, held in room reserved when the canvas opens. The
/// statistics count the others, and the log says how many were left out.
const CALLS_PER_FRAME_MAX: u64 = 65536;
const RECORDS_PER_FRAME_MAX: u64 = 8192;

/// Textures one frame's passes may fail to draw.
pub const STALE_MAX: u64 = 32;

/// Where a call is written down while the device keeps a record, `.none` at all other times.
pub const recording := fn() -> ?*mut gpu.Record {
    let .some(device) := context.gpu.device else {
        return .none;
    };
    return if device.record.is_running { .some(&mut device.record) } else { .none };
};

/// The window's canvas with the frame that is open now, `.none` without a device. It is made at its first use, and at
/// the first call of a frame it starts over.
pub const canvas_of := fn(view: *mut window.Window) -> ?*mut Canvas {
    let found := canvas_find(view);
    let canvas := if let .some(kept) := found {
        kept
    } else {
        let .some(device) := context.gpu.device else {
            return .none;
        };
        switch canvas_open(device, view) {
            case .value(made): {
                _ = refusal_forget(view);
                made
            };
            case .error(failure): {
                let is_told := refusal_forget(view);
                // There is a place for each window that can be open.
                _ = context.render2d.refused.push(view.handle);
                if not is_told {
                    log.error("a window has no canvas", .{ window = view.title(), failure = f"{failure}" });
                }
                return .none;
            };
        }
    };
    canvas.frame = gpu.frame_of(view);
    if let .some(frame) := canvas.frame and frame.number != canvas.frame_number {
        canvas.frame_start(frame.number);
    }
    return .some(canvas);
};

/// Takes the window off the list of those without a canvas, and returns whether it stood there.
const refusal_forget := fn(view: *window.Window) -> b8 {
    let refused := &mut context.render2d.refused;
    for index in 0 .. refused.count {
        if refused[index] == view.handle {
            _ = refused.remove_swap(index);
            return true;
        }
    }
    return false;
};

/// The same for one who draws beside it: `.none` too for a window that has had no canvas so far.
pub const canvas_existing := fn(view: *mut window.Window) -> ?*mut Canvas {
    return if canvas_find(view) is .some(_) { canvas_of(view) } else { .none };
};

/// The window keeps where its canvas stands, which `canvas_open` sets and `canvas_close` clears.
const canvas_find := fn(view: *window.Window) -> ?*mut Canvas {
    let kept := view.canvas?;
    return .some(raw.typed(Canvas, kept));
};

const canvas_open := fn(device: *mut gpu.Device, view: *mut window.Window) -> Result(*mut Canvas, gpu.Error) {
    let mut memory := arena.Arena.create(.{ name = "canvas", capacity_bytes = CANVAS_BYTES_MAX })!;
    defer(.error) memory.destroy();
    let canvas := memory.push_uninitialized(Canvas, 1)!.start;
    let before := device.purpose_set(gpu.Label.of("canvas"));
    defer _ = device.purpose_set(before);
    let vertex_bytes := convert.exact(u32, meta.type_info(Vertex).size) * VERTICES_MAX;
    let vertex_buffer := device.buffer_create(.{ name = "canvas vertices", size = vertex_bytes })!;
    defer(.error) device.buffer_release(vertex_buffer);
    let index_buffer := device.buffer_create(
        .{ name = "canvas indices", size = INDICES_MAX * 4, usage = sdl.SDL_GPU_BUFFERUSAGE_INDEX },
    )!;
    defer(.error) device.buffer_release(index_buffer);
    let vertices := memory.push_uninitialized(Vertex, VERTICES_MAX)!;
    let indices := memory.push_uninitialized(u32, INDICES_MAX)!;
    let ordered := memory.push_uninitialized(u32, INDICES_MAX)!;
    let draws := memory.push_uninitialized(Joined, BATCHES_MAX)!;
    *canvas = .{ view, memory, vertices, indices, ordered, draws, vertex_buffer, index_buffer };
    // The arena lies in the canvas from here on, so that is where the lists take their memory.
    canvas.calls = list.DynamicArray(Drawn).create(&mut canvas.memory);
    canvas.calls_last = list.DynamicArray(Drawn).create(&mut canvas.memory);
    canvas.records = list.DynamicArray(BatchRecord).create(&mut canvas.memory);
    canvas.records_last = list.DynamicArray(BatchRecord).create(&mut canvas.memory);
    if live.IS_MEASURING {
        // Room for all a frame lists, so that no growth leaves a block behind in an arena that never frees one.
        let is_reserved := canvas.calls.reserve(CALLS_PER_FRAME_MAX) is .value(_)
            and canvas.calls_last.reserve(CALLS_PER_FRAME_MAX) is .value(_)
            and canvas.records.reserve(RECORDS_PER_FRAME_MAX) is .value(_)
            and canvas.records_last.reserve(RECORDS_PER_FRAME_MAX) is .value(_);
        if not is_reserved {
            log.warn("a canvas has no room for the calls it lists", .{ window = view.title() });
        }
    }
    canvas.object = context.live.open(&CANVAS, view.title());
    if context.render2d.canvases.push(canvas) is .error(_) {
        unreachable("a window can be open that has no place in the list");
    }
    view.canvas = .some(raw.typed(u8, canvas));
    return .value(canvas);
};

/// Before the window's screen closes.
pub const canvas_close := fn(view: *mut window.Window) {
    _ = refusal_forget(view);
    view.canvas = .none;
    let kept := &mut context.render2d.canvases;
    for index in 0 .. kept.count {
        let canvas := kept[index];
        if canvas.view.handle != view.handle {
            continue;
        }
        _ = kept.remove(index);
        if let .some(device) := context.gpu.device {
            device.buffer_release(canvas.vertex_buffer);
            device.buffer_release(canvas.index_buffer);
            for half in 0 .. 2 {
                if let .some(texture) := canvas.backdrop[half] {
                    device.texture_release(texture);
                }
            }
            canvas.chain.release(device);
        }
        context.live.close(canvas.object);
        // It holds the canvas itself.
        let mut memory := canvas.memory;
        memory.destroy();
        return;
    }
};

/// Every canvas and pipeline and the fonts' textures, before the device closes.
pub const all_close := fn() {
    while context.render2d.canvases.count > 0 limit none {
        canvas_close(context.render2d.canvases[0].view);
    }
    if let .some(device) := context.gpu.device {
        for index in 0 .. context.render2d.pipelines.count {
            device.pipeline_release(context.render2d.pipelines[index].pipeline);
        }
    }
    context.render2d.pipelines.clear();
    context.render2d.refused.clear();
    context.render2d.is_full_told = false;
    context.render2d.is_lights_told = false;
    texts.close(&mut context.render2d.fonts);
};

const Canvas.frame_start := fn(canvas: *mut Canvas, number: u64) {
    if canvas.batches.count > 0 {
        log.warn(
            "a frame ended without what was drawn last, since nothing called render2d.flush",
            .{ window = canvas.view.title(), batches = canvas.batches.count },
        );
    }
    if canvas.targets.count > 0 {
        log.warn("a frame ended inside of a target", .{ window = canvas.view.title() });
        canvas.targets.clear();
    }
    // The scene of a `post_begin` without its end is lost, and must not cover this frame's.
    canvas.chain.is_open = false;
    canvas.frame_number = number;
    canvas.state = .{};
    canvas.gathered_clear();
    canvas.statistics = .{};
    canvas.calls.clear();
    canvas.records.clear();
    canvas.calls_unlisted = 0;
    canvas.records_unlisted = 0;
    canvas.stale.clear();
};

const Canvas.gathered_clear := fn(canvas: *mut Canvas) {
    canvas.vertex_count = 0;
    canvas.index_count = 0;
    canvas.batches.clear();
    canvas.shaders.clear();
    canvas.spaces.clear();
    canvas.space = .none;
    canvas.is_open = false;
};

/// The frame is over: what it took and left out can be read until the next one is.
pub const Canvas.frame_finish := fn(canvas: *mut Canvas) {
    if canvas.calls_unlisted > 0 or canvas.records_unlisted > 0 {
        log.warn(
            "a frame made more calls than are listed",
            .{
                window = canvas.view.title(),
                calls_unlisted = canvas.calls_unlisted,
                batches_unlisted = canvas.records_unlisted,
            },
        );
    }
    let calls := canvas.calls;
    canvas.calls = canvas.calls_last;
    canvas.calls_last = calls;
    let records := canvas.records;
    canvas.records = canvas.records_last;
    canvas.records_last = records;
    let last := canvas.statistics;
    canvas.statistics_last = last;
    context.live.set(canvas.object, CALLS, last.calls);
    context.live.set(canvas.object, LEFT_OUT, last.dropped);
    context.live.set(canvas.object, BATCHES, last.batches);
    context.live.set(canvas.object, JOINED, last.joined);
    context.live.set(canvas.object, FLUSHES, last.flushes);
    context.live.set(canvas.object, VERTICES, last.vertices);
    context.live.set(canvas.object, REFUSED, last.refused);
    log.gauge("render2d.calls", last.calls);
    log.gauge("render2d.dropped", last.dropped);
    log.gauge("render2d.batches", last.batches - last.joined);
    log.gauge("render2d.vertices", last.vertices);
    log.gauge("render2d.refused", last.refused);
};

// Taking in triangles.

/// What a call needs from its batch.
pub const Need := struct {
    /// `.none` for a color alone. One that is released before the flush leaves the whole batch out, `.texture_failed`.
    texture: ?gpu.Binding = .none;
    /// The program's own fragment function, which is given `texture` in slot 0. It stands where the caller keeps it
    /// for the call, and the canvas keeps the value it needs for the flush.
    shader: ?*Shader = .none;
    vertices: u32;
    indices: u32;
};

/// Where a call writes its triangles. Its indices count from its own first vertex.
pub const Room := struct {
    vertices: Slice(*mut Vertex);
    indices: Slice(*mut u32);
    base: u32;
    /// Which of the batch's textures it draws.
    slot: u32;
};

/// Two triangles from four corners, clockwise from the top left, as the `index`th quad of the room.
pub const Room.quad := fn(
    room: *Room,
    index: u32,
    corners: f32x2[4],
    uv_low: f32x2,
    uv_high: f32x2,
    color: u32,
    kind: u32,
) {
    let first := index * 4;
    let uvs := f32x2[4].{ uv_low, .{ uv_high.x, uv_low.y }, uv_high, .{ uv_low.x, uv_high.y } };
    for corner in u32.(0) .. 4 {
        room.vertices[first + corner] = .{ position = corners[corner], uv = uvs[corner], color, kind };
    }
    let order := u32[6].{ 0, 1, 2, 0, 2, 3 };
    for place in u32.(0) .. 6 {
        room.indices[index * 6 + place] = first + order[place];
    }
};

/// Lists a call that draws nothing.
pub const Canvas.drop := fn(canvas: *mut Canvas, what: String, reason: Drop, site: meta.Location) {
    canvas.statistics.calls += 1;
    canvas.statistics.dropped += 1;
    canvas.statistics.drops[meta.enum_value(reason)] += 1;
    canvas.call_list(
        .{
            site,
            what,
            layer = canvas.state.layer,
            vertices = 0,
            batch = .none,
            split = .none,
            dropped = .some(reason),
        },
    );
};

const Canvas.call_list := fn(canvas: *mut Canvas, call: Drawn) {
    if not live.IS_MEASURING {
        return;
    }
    // Only a frame's start empties the list, and a minimized window has none for hours.
    if canvas.frame is .none and canvas.calls.items.count >= CALLS_OUTSIDE_MAX {
        return;
    }
    if canvas.calls.items.count >= CALLS_PER_FRAME_MAX {
        canvas.calls_unlisted += 1;
        return;
    }
    if canvas.calls.push(call) is .error(_) {
        log.warn("no memory to list a call", .{});
    }
};

/// Room for a call's triangles in the open batch, or in a new one. `.none` where the call cannot be drawn, which it
/// then is listed as.
pub const Canvas.room := fn(canvas: *mut Canvas, what: String, need: *Need, site: meta.Location) -> ?Room {
    if canvas.frame is .none {
        canvas.drop(what, .no_frame, site);
        return .none;
    }
    if need.vertices > VERTICES_MAX or need.indices > INDICES_MAX {
        canvas.drop(what, .too_large, site);
        if not canvas.is_large_told {
            canvas.is_large_told = true;
            log.warn("a shape has more triangles than a frame's batch holds", .{ what, vertices = need.vertices });
        }
        return .none;
    }
    if canvas.vertex_count + need.vertices > VERTICES_MAX or canvas.index_count + need.indices > INDICES_MAX
        or canvas.batches.count == BATCHES_MAX or canvas.shaders_are_full(need.shader)
        or (canvas.spaces.count == SPACES_MAX and canvas.space_find() is .none)
        {
            canvas.flush(.full);
        }
    let space := canvas.space_use();
    let split := canvas.split_of(need, space);
    if let .some(reason) := split {
        canvas.batch_start(need, space, reason, site);
    }
    let batch := &mut canvas.batches[canvas.batches.count - 1];
    let slot := if let .some(texture) := need.texture { batch_texture(batch, texture) } else { 0 };
    let base := canvas.vertex_count;
    let first := canvas.index_count;
    canvas.vertex_count += need.vertices;
    canvas.index_count += need.indices;
    batch.count += need.indices;
    canvas.statistics.calls += 1;
    canvas.statistics.vertices += need.vertices;
    canvas.statistics.indices += need.indices;
    if live.IS_MEASURING and batch.record < canvas.records.items.count {
        let record := &mut canvas.records[batch.record];
        record.calls += 1;
        record.vertices += need.vertices;
        record.textures = convert.exact(u32, batch.textures.count);
    }
    canvas.call_list(
        .{
            site,
            what,
            layer = canvas.state.layer,
            vertices = need.vertices,
            batch = .some(batch.record),
            split,
            dropped = .none,
        },
    );
    return .some(
        .{
            vertices = canvas.vertices[base .. base + need.vertices],
            indices = canvas.indices[first .. first + need.indices],
            base,
            slot,
        },
    );
};

/// From the world of what is drawn now to the target's pixels.
pub const Canvas.view_now := fn(canvas: *Canvas) -> View {
    return if let .some(camera) := &canvas.state.camera { camera.view(canvas.size()) } else { .{} };
};

/// Pixels a unit of the camera's world, the mean where it differs by direction.
pub const Canvas.zoom := fn(canvas: *Canvas) -> f32 {
    let view := canvas.view_now();
    return math.sqrt(math.abs(view.right.x * view.down.y - view.down.x * view.right.y));
};

/// The camera's view among those of the flush, where it stands there.
const Canvas.space_find := fn(canvas: *Canvas) -> ?u32 {
    if canvas.space is .some(_) {
        return canvas.space;
    }
    let view := canvas.view_now();
    for index in 0 .. canvas.spaces.count {
        if view_is_same(&canvas.spaces[index], &view) {
            return .some(convert.exact(u32, index));
        }
    }
    return .none;
};

/// The same, which enters it where it is new.
const Canvas.space_use := fn(canvas: *mut Canvas) -> u32 {
    let space := if let .some(known) := canvas.space_find() {
        known
    } else {
        // `room` flushed a full list.
        _ = canvas.spaces.push(canvas.view_now());
        convert.exact(u32, canvas.spaces.count - 1)
    };
    canvas.space = .some(space);
    return space;
};

const view_is_same := fn(left: *View, right: *View) -> b8 {
    return left.right.x == right.right.x and left.right.y == right.right.y and left.down.x == right.down.x
        and left.down.y == right.down.y and left.offset.x == right.offset.x and left.offset.y == right.offset.y;
};

/// The target's, in pixels.
pub const Canvas.size := fn(canvas: *Canvas) -> f32x2 {
    let size := if let .some(frame) := canvas.frame { frame.target_size() } else { canvas.view.pixels };
    return cameras.size_in_pixels(size);
};

const shader_is_same := fn(left: ?*Shader, right: ?*Shader) -> b8 {
    let .some(first) := left else {
        return right is .none;
    };
    let .some(second) := right else {
        return false;
    };
    return meta.same(first.shaders, second.shaders);
};

const uniform_is_same := fn(left: ?*Shader, right: ?*Shader) -> b8 {
    if let .some(first) := left and let .some(second) := right {
        return first.value_is_same(second);
    }
    return true;
};

/// The place in `canvas.shaders` of a value like `wanted`.
const Canvas.shader_find := fn(canvas: *Canvas, wanted: *Shader) -> ?u64 {
    for index in 0 .. canvas.shaders.count {
        let kept := &canvas.shaders[index];
        if meta.same(kept.shaders, wanted.shaders) and kept.value_is_same(wanted) {
            return .some(index);
        }
    }
    return .none;
};

/// Whether keeping `wanted` for a batch needs a place that the flush's table has not.
const Canvas.shaders_are_full := fn(canvas: *Canvas, wanted: ?*Shader) -> b8 {
    let .some(own) := wanted else {
        return false;
    };
    return canvas.shaders.count == SHADERS_MAX and canvas.shader_find(own) is .none;
};

/// The value of `wanted` as the batch holds it until the flush, kept once however many batches name it.
const Canvas.shader_keep := fn(canvas: *mut Canvas, wanted: ?*Shader) -> ?*Shader {
    let .some(own) := wanted else {
        return .none;
    };
    if let .some(place) := canvas.shader_find(own) {
        return .some(&canvas.shaders[place]);
    }
    // `room` flushed a full table.
    _ = canvas.shaders.push(*own);
    return .some(&canvas.shaders[canvas.shaders.count - 1]);
};

const scissor_is_same := fn(left: ?gpu.Rect, right: ?gpu.Rect) -> b8 {
    let .some(first) := left else {
        return right is .none;
    };
    return if let .some(second) := right { first.is_same(second) } else { false };
};

/// Every pixel the area touches.
const clip_pixels := fn(clip: ?Rect) -> ?gpu.Rect {
    let .some(area) := clip else {
        return .none;
    };
    let left := math.floor(area.x);
    let top := math.floor(area.y);
    return .some(
        .{
            x = convert.saturate(s32, left),
            y = convert.saturate(s32, top),
            width = convert.saturate(s32, math.ceil(area.x + area.width) - left),
            height = convert.saturate(s32, math.ceil(area.y + area.height) - top),
        },
    );
};

const binding_is_same := fn(left: *gpu.Binding, right: *gpu.Binding) -> b8 {
    if left.texture != right.texture {
        return false;
    }
    let .some(first) := &left.sampler else {
        return right.sampler is .none;
    };
    return if let .some(second) := &right.sampler { first.is_same(second) } else { false };
};

const texture_place := fn(batch: *Batch, texture: *gpu.Binding) -> ?u32 {
    for index in 0 .. batch.textures.count {
        if binding_is_same(&batch.textures[index], texture) {
            return .some(convert.exact(u32, index));
        }
    }
    return .none;
};

/// Its place in the batch, which `split_of` made sure of.
const batch_texture := fn(batch: *mut Batch, texture: gpu.Binding) -> u32 {
    if let .some(place) := texture_place(batch, &texture) {
        return place;
    }
    _ = batch.textures.push(texture);
    return convert.exact(u32, batch.textures.count - 1);
};

/// Why the call cannot go into the open batch, `.none` where it can.
const Canvas.split_of := fn(canvas: *Canvas, need: *Need, space: u32) -> ?Split {
    if not canvas.is_open or canvas.batches.count == 0 {
        return .some(.first);
    }
    let batch := &canvas.batches[canvas.batches.count - 1];
    if batch.layer != canvas.state.layer {
        return .some(.layer);
    }
    if not shader_is_same(batch.shader, need.shader) {
        return .some(.shader);
    }
    if not uniform_is_same(batch.shader, need.shader) {
        return .some(.uniform);
    }
    if batch.blend != canvas.state.blend {
        return .some(.blend);
    }
    if not scissor_is_same(batch.scissor, clip_pixels(canvas.state.clip)) {
        return .some(.clip);
    }
    if batch.space != space {
        return .some(.camera);
    }
    if let .some(texture) := &need.texture and texture_place(batch, texture) is .none {
        // A shader of the program's reads one picture.
        let most := if need.shader is .some(_) { 1 } else { TEXTURES_MAX };
        if batch.textures.count >= most {
            return .some(.textures);
        }
    }
    return .none;
};

const Canvas.batch_start := fn(canvas: *mut Canvas, need: *Need, space: u32, split: Split, site: meta.Location) {
    let batch := Batch.{
        layer = canvas.state.layer,
        first = canvas.index_count,
        shader = canvas.shader_keep(need.shader),
        blend = canvas.state.blend,
        scissor = clip_pixels(canvas.state.clip),
        space,
        record = convert.exact(u32, canvas.records.items.count),
        site,
    };
    // `room` flushed a full list.
    _ = canvas.batches.push(batch);
    canvas.is_open = true;
    canvas.statistics.batches += 1;
    canvas.statistics.splits[meta.enum_value(split)] += 1;
    if live.IS_MEASURING and canvas.records.items.count >= RECORDS_PER_FRAME_MAX {
        canvas.records_unlisted += 1;
    } else if live.IS_MEASURING {
        let record := BatchRecord.{
            site,
            split,
            layer = canvas.state.layer,
            calls = 0,
            vertices = 0,
            textures = 0,
            flush = canvas.statistics.flushes,
        };
        if canvas.records.push(record) is .error(_) {
            log.warn("no memory to list a batch", .{});
        }
    }
};

/// Has to follow the writing of a room's vertices: it takes them to the target's pixels, from which the batch knows
/// what it covers, and turns the room's indices into the list's.
pub const Canvas.room_close := fn(canvas: *mut Canvas, room: *Room) {
    let batch := &mut canvas.batches[canvas.batches.count - 1];
    let view := &canvas.spaces[batch.space];
    let mut bounds := Bounds.{};
    for index in 0 .. room.vertices.count {
        let place := view.to_screen(room.vertices[index].position);
        bounds.low = math.min(bounds.low, place);
        bounds.high = math.max(bounds.high, place);
    }
    batch.bounds.add(&bounds);
    for index in 0 .. room.indices.count {
        room.indices[index] += room.base;
    }
};

// State.

pub const Canvas.state_set := fn(canvas: *mut Canvas, state: State) -> State {
    let before := canvas.state;
    canvas.state = state;
    canvas.space = .none;
    return before;
};

// Targets.

/// Draws go into `target` from here on, in its pixels and without the camera before. False where that many are open or
/// no frame is. `clear` has its alpha multiplied in.
pub const Canvas.target_push := fn(canvas: *mut Canvas, target: gpu.Target, clear: ?f32x4) -> b8 {
    let .some(frame) := canvas.frame else {
        return false;
    };
    canvas.flush(.target);
    if canvas.targets.push(target) is .error(_) {
        log.error("targets stand too deep in each other", .{ most = TARGETS_MAX });
        return false;
    }
    frame.target_set(.some(&target), clear);
    canvas.space = .none;
    return true;
};

/// Back to what was drawn into before.
pub const Canvas.target_pop := fn(canvas: *mut Canvas) {
    canvas.flush(.target);
    _ = canvas.targets.pop();
    canvas.target_resume();
};

/// The target again after a pass that drew elsewhere, as it was left.
pub const Canvas.target_resume := fn(canvas: *mut Canvas) {
    let .some(frame) := canvas.frame else {
        return;
    };
    if canvas.targets.count > 0 {
        frame.target_set(.some(&mut canvas.targets[canvas.targets.count - 1]));
    } else {
        frame.target_set(.none);
    }
    canvas.space = .none;
};

/// Everything drawn into the target so far, to be read by a pass into another one.
pub const Canvas.target_read := fn(canvas: *mut Canvas) -> ?gpu.Texture {
    let .some(frame) := canvas.frame else {
        return .none;
    };
    if canvas.targets.count == 0 {
        return frame.screen_read();
    }
    let target := &canvas.targets[canvas.targets.count - 1];
    return if target.resolves.count > 0 {
        .some(target.resolves[0])
    } else if target.colors.count > 0 {
        .some(target.colors[0])
    } else {
        .none
    };
};

/// The texture in `held`, made anew where it is missing or of another size or format.
pub const target_ensure := fn(
    device: *mut gpu.Device,
    held: *mut ?gpu.Texture,
    name: String,
    size: u32x2,
    format: sdl.SDL_GPUTextureFormat,
) -> Result(gpu.Texture, gpu.Error) {
    if let .some(texture) := *held {
        let entry := device.texture(texture);
        if entry.width == size.x and entry.height == size.y and entry.format == format {
            return .value(texture);
        }
        device.texture_release(texture);
        *held = .none;
    }
    let usage: sdl.SDL_GPUTextureUsageFlags = sdl.SDL_GPU_TEXTUREUSAGE_COLOR_TARGET | sdl.SDL_GPU_TEXTUREUSAGE_SAMPLER;
    let made := device.texture_create(.{ name, width = size.x, height = size.y, format, usage })!;
    *held = .some(made);
    return .value(made);
};

// Drawing what was gathered.

/// Sorts by layer. Equal layers keep their order.
const Canvas.order_make := fn(canvas: *Canvas, order: *mut list.Fixed(u16, BATCHES_MAX)) {
    let mut is_sorted := true;
    for index in 0 .. canvas.batches.count {
        is_sorted = is_sorted and (index == 0 or canvas.batches[index - 1].layer <= canvas.batches[index].layer);
        // As many places as batches.
        _ = order.push(convert.exact(u16, index));
    }
    if not is_sorted {
        slice.sort_by(
            order.view(),
            fn[canvas](left: *u16, right: *u16) canvas.batches[*left].layer.compare(&canvas.batches[*right].layer),
        );
    }
};

/// Whether the two can be one draw, where nothing in between is in the way.
const batches_join := fn(before: *Batch, after: *Batch) -> b8 {
    if before.space != after.space or before.blend != after.blend or not shader_is_same(before.shader, after.shader)
        or not uniform_is_same(before.shader, after.shader) or not scissor_is_same(before.scissor, after.scissor)
        {
            return false;
        }
    // A vertex names its texture by its place, so the places both have must agree.
    for index in 0 .. math.min(before.textures.count, after.textures.count) {
        if not binding_is_same(&before.textures[index], &after.textures[index]) {
            return false;
        }
    }
    return true;
};

/// One draw: a chain of batches in the order they cover each other.
const Joined := struct {
    batch: Batch;
    chain: list.Fixed(u16, CHAIN_MAX) = .{};
};

/// Batches one draw may be joined from.
const CHAIN_MAX: u64 = 32;

/// Draws everything gathered so far, below whatever comes next.
pub const Canvas.flush := fn(canvas: *mut Canvas, reason: Flush) {
    if canvas.batches.count == 0 {
        return;
    }
    @trace("render2d flush") {
        if let .some(frame) := canvas.frame {
            let drawn := canvas.batches_draw(frame);
            if let .error(failure) := drawn and not canvas.is_refusal_told {
                log.error("a canvas was not drawn", .{ failure = f"{failure}" });
            }
            canvas.is_refusal_told = drawn is .error(_);
        }
        canvas.statistics.flushes += 1;
        canvas.statistics.flush_reasons[meta.enum_value(reason)] += 1;
        canvas.gathered_clear();
    }
};

/// The batches in `order` as draws, with the indices of each draw laid out in a run of the upload: the indices as the
/// calls wrote them, where the draws stand as the batches did, else `canvas.ordered`.
const Canvas.batches_draw := fn(canvas: *mut Canvas, frame: *mut gpu.Frame) -> Result(void, gpu.Error) {
    let mut order := list.Fixed(u16, BATCHES_MAX).{};
    canvas.order_make(&mut order);
    let draws := canvas.draws;
    let draw_count := canvas.draws_join(&order, draws);
    let is_in_place := canvas.draws_place(draws[..draw_count]);
    let written := draws_index_count(draws[..draw_count]);
    if not is_in_place {
        canvas.draws_indices_order(draws[..draw_count]);
    }
    let indices := if is_in_place { canvas.indices[..written] } else { canvas.ordered[..written] };
    let mut copy := frame.copy();
    defer copy.close();
    // Nothing of a flush before this one is needed, and the frames that still read it keep it.
    copy.buffer(canvas.vertex_buffer, 0, gpu.bytes_of(canvas.vertices[..canvas.vertex_count]), true)!;
    copy.buffer(canvas.index_buffer, 0, gpu.bytes_of(indices), true)!;
    copy.end()!;
    for index in 0 .. draw_count {
        canvas.batch_draw(frame, &draws[index].batch);
    }
};

/// Fills `draws`: each batch of `order` goes into an earlier draw that can take it, or makes one. Returns how many.
const Canvas.draws_join := fn(
    canvas: *mut Canvas,
    order: *list.Fixed(u16, BATCHES_MAX),
    draws: Slice(*mut Joined),
) -> u64 {
    let mut draw_count: u64 = 0;
    for position in 0 .. order.count {
        let index := order[position];
        let batch := &canvas.batches[index];
        if let .some(earlier) := join_find(draws[..draw_count], batch) {
            let into := &mut draws[earlier];
            for slot in into.batch.textures.count .. batch.textures.count {
                _ = into.batch.textures.push(batch.textures[slot]);
            }
            into.batch.bounds.add(&batch.bounds);
            into.batch.count += batch.count;
            // `join_find` leaves a full chain alone.
            _ = into.chain.push(index);
            canvas.statistics.joined += 1;
            if live.IS_MEASURING and batch.record < canvas.records.items.count {
                canvas.records[batch.record].joined = .some(into.batch.record);
            }
            continue;
        }
        draws[draw_count] = .{ batch = *batch };
        _ = draws[draw_count].chain.push(index);
        draw_count += 1;
    }
    return draw_count;
};

/// Gives each draw its first index in the upload, and returns whether every batch already stands there in the indices
/// the calls wrote: nothing was joined across a gap, and no layer moved a batch.
const Canvas.draws_place := fn(canvas: *Canvas, draws: Slice(*mut Joined)) -> b8 {
    let mut written: u32 = 0;
    let mut is_in_place := true;
    for index in 0 .. draws.count {
        let joined := &mut draws[index];
        joined.batch.first = written;
        for link in joined.chain.view() {
            let source := &canvas.batches[*link];
            is_in_place = is_in_place and source.first == written;
            written += source.count;
        }
    }
    return is_in_place;
};

const draws_index_count := fn(draws: Slice(*Joined)) -> u64 {
    let mut written: u64 = 0;
    for index in 0 .. draws.count {
        written += u64.(draws[index].batch.count);
    }
    return written;
};

/// The indices of the batches in the order of the draws, in `canvas.ordered`.
const Canvas.draws_indices_order := fn(canvas: *mut Canvas, draws: Slice(*Joined)) {
    let mut written: u64 = 0;
    for index in 0 .. draws.count {
        for link in draws[index].chain.view() {
            let source := &canvas.batches[*link];
            let first := u64.(source.first);
            let count := u64.(source.count);
            storage.copy(canvas.ordered[written .. written + count], canvas.indices[first .. first + count]);
            written += count;
        }
    }
};

/// The draw `batch` can go into: one that can take it, with nothing between that covers a part of it.
const join_find := fn(draws: Slice(*Joined), batch: *Batch) -> ?u64 {
    let furthest := math.min(draws.count, JOIN_DISTANCE_MAX);
    for distance in 1 ..= furthest {
        let position := draws.count - distance;
        let earlier := &draws[position];
        if earlier.chain.count < CHAIN_MAX and batches_join(&earlier.batch, batch) {
            return .some(position);
        }
        if earlier.batch.bounds.overlaps(&batch.bounds) {
            return .none;
        }
    }
    return .none;
};

const Canvas.batch_draw := fn(canvas: *mut Canvas, frame: *mut gpu.Frame, batch: *Batch) {
    let device := frame.device;
    // A batch of colors alone has no picture to read, so it takes the shader that binds none.
    let is_color := batch.shader is .none and batch.textures.count == 0;
    let shaders := if let .some(own) := batch.shader {
        own.shaders
    } else if is_color {
        &shader.BUILT_IN_COLOR
    } else {
        &shader.BUILT_IN
    };
    let .some(pipeline) := pipeline_of(device, shaders, batch.blend) else {
        canvas.outcome_set(batch, .pipeline_refused);
        return;
    };
    for binding in batch.textures.view() {
        if not device.textures.contains(binding.texture) {
            canvas.outcome_set(batch, .texture_failed);
            return;
        }
    }
    let space := Space.create(&canvas.spaces[batch.space], canvas.size());
    let vertex_uniform := gpu.uniform_of(shader.BUILT_IN, .vertex, 0, &space);
    // The built-in shader binds all its places. One that is empty shows the first, which no vertex asks for. Colors alone
    // bind none.
    let mut textures := batch.textures;
    let wanted: u32 = if batch.shader is .some(_) {
        shaders.fragment.samplers
    } else if is_color {
        0
    } else {
        convert.exact(u32, TEXTURES_MAX)
    };
    while textures.count < wanted limit iterations TEXTURES_MAX {
        let filler: gpu.Binding = if textures.count > 0 {
            textures[0]
        } else if let .value(blank) := blank_texture(device) {
            .{ texture = blank }
        } else {
            canvas.outcome_set(batch, .texture_failed);
            return;
        };
        _ = textures.push(filler);
    }
    // A shader of the program's own may paint without reading the picture it is given.
    textures.truncate(math.min(textures.count, wanted));
    let mut uniforms := list.Fixed(gpu.Uniform, 1).{};
    if let .some(own) := batch.shader and own.value_count > 0 {
        _ = uniforms.push(own.uniform());
    }
    let outcome := frame.draw(
        .{
            pipeline,
            vertices = .some(canvas.vertex_buffer),
            indices = .some(canvas.index_buffer),
            textures = textures.view(),
            vertex_uniforms = slice.of_one(&vertex_uniform),
            uniforms = uniforms.view(),
            count = batch.count,
            first = batch.first,
            scissor = batch.scissor,
        },
        batch.site,
    );
    canvas.outcome_set(batch, outcome);
};

const Canvas.outcome_set := fn(canvas: *mut Canvas, batch: *Batch, outcome: gpu.Outcome) {
    if outcome == .pipeline_refused {
        canvas.statistics.refused += 1;
    }
    if live.IS_MEASURING and batch.record < canvas.records.items.count {
        canvas.records[batch.record].outcome = outcome;
    }
};

/// One white texel, for a batch of colors alone.
const blank_texture := fn(device: *mut gpu.Device) -> Result(gpu.Texture, gpu.Error) {
    let fonts := &mut context.render2d.fonts;
    if let .some(made) := fonts.blank {
        return .value(made);
    }
    let made := device.texture_from_pixels("blank", .{ 1, 1 }, .{ 255, 255, 255, 255 })!;
    fonts.blank = .some(made);
    return .value(made);
};

/// The pipeline of a shader under a blending, made at its first use. `.none` for a refused shader, which the device
/// logs once and does not ask SDL about again before a patch changes it.
pub const pipeline_of := fn(device: *mut gpu.Device, shaders: *gpu.Shaders, blend: Blend) -> ?gpu.Pipeline {
    let kept := &mut context.render2d.pipelines;
    for index in 0 .. kept.count {
        if meta.same(kept[index].shaders, shaders) and kept[index].blend == blend {
            return .some(kept[index].pipeline);
        }
    }
    if kept.count == PIPELINES_MAX {
        if not context.render2d.is_full_told {
            context.render2d.is_full_told = true;
            log.error("more shaders are in use than are kept", .{ shader = shaders.name, most = PIPELINES_MAX });
        }
        return .none;
    }
    let how: gpu.Blend = switch blend {
        case .alpha: { .alpha };
        case .additive: { .additive };
        case .multiply: { .multiply };
        case .none: { .none };
    };
    let .value(pipeline) := device.pipeline_create(shaders, .{ blend = how }) else {
        return .none;
    };
    _ = kept.push(.{ shaders, blend, pipeline });
    return .some(pipeline);
};
