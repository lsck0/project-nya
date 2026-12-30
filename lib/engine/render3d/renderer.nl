//! Draws scenes through `engine/gpu`: the buffers they are uploaded into, the shadow maps, the pipelines and the passes.
//!
//! ```nya
//! let mut renderer := render3d.Renderer.create(level_memory, device, .{})!;
//! defer renderer.destroy();
//! let mut scene := renderer.scene(frame_memory, .{ camera, size });
//! scene.cube(.{ 0, 0, 0 });
//! renderer.draw(frame, &mut scene)!;
//! ```
//!
//! `draw` is `frame.prepare`, `upload` and `pass_draw` for each pass; a program that wants another order calls those.
//! `Device.times` gives the GPU's time of each pass by its name once `Device.times_set` turned them on, and each pass is a
//! span of the CPU's. Everything it holds on the GPU has a name and the purpose `render3d` or `shadows`.
//!
//! What a hot reload keeps: the renderer with all its buffers, meshes and maps. A changed shader remakes its pipelines at
//! the next frame, `engine/gpu`, and a changed look is only a constant of the next scene.
scope renderer;

const .{ arena, convert, handle, list, live, log, map, math, meta } := scope "std";
const asset := scope "engine/asset";
const .{ SkinnedVertex, Vertex } := asset;
const frames := scope "engine/render3d/frame";
const gpu := scope "engine/gpu";
const render2d := scope "engine/render2d";
const sdl := scope "sdl";
const shape := scope "engine/render3d/shape";
const .{ Clock, blade_vertex, plant_shadow_vertex, plant_vertex } := scope "engine/render3d/foliage";
const .{ Camera } := scope "engine/render3d/camera";
const .{ Frame, Pass, Recipe, Step } := scope "engine/render3d/frame";
const .{ Kind, Mesh, MeshPart } := scope "engine/render3d/mesh";
const .{ MeshHandle, Options, Placed, Program, RetainedPatch, Scene, Sizes, Solids, patch_rows } :=
    scope "engine/render3d/scene";
const .{ WHOLE_TARGET, whole_target, whole_target_far } := scope "engine/render3d/shader";
const .{ CASCADES_MAX, Cascade, Grid } := scope "engine/render3d/shadow";
const sky := scope "engine/render3d/sky";
const surfaces := scope "engine/render3d/surface";
const targets := scope "engine/render3d/target";
const volumes := scope "engine/render3d/volume";
const .{ Volume } := volumes;
const waters := scope "engine/render3d/water";

// THE SHADERS, each vertex stage with each fragment stage it meets

const Finishes := struct {
    plain: gpu.Shaders;
    textured: gpu.Shaders;
    cutout: gpu.Shaders;
    decal: gpu.Shaders;
    glass: gpu.Shaders;
};

/// `Element` is a mesh's vertex, which the first buffer holds, and the second then holds the numbers of the copies. `void`
/// is a stage that takes no copies.
const paired := fn($vertex: $V, $fragment: $F, Element: type) -> gpu.Shaders {
    if Element == void {
        return gpu.shaders(vertex, fragment);
    } else {
        return gpu.instanced_shaders(vertex, fragment, Element, u32);
    }
};

const finishes := fn($vertex: $V, Element: type) -> Finishes {
    return .{
        plain = paired(vertex, surfaces.plain_fragment, Element),
        textured = paired(vertex, surfaces.textured_fragment, Element),
        cutout = paired(vertex, surfaces.cutout_fragment, Element),
        decal = paired(vertex, surfaces.decal_fragment, Element),
        glass = paired(vertex, surfaces.glass_fragment, Element),
    };
};

const Shades := struct {
    plain: gpu.Shaders;
    cutout: gpu.Shaders;
};

const shades := fn($vertex: $V, Element: type) -> Shades {
    return .{
        plain = paired(vertex, surfaces.shadow_fragment, Element),
        cutout = paired(vertex, surfaces.shadow_cutout_fragment, Element),
    };
};

const TRIANGLES := finishes(surfaces.plain_vertex, void);
const COPIES := finishes(surfaces.copy_vertex, Vertex);
const SKINNED := finishes(surfaces.skinned_vertex, SkinnedVertex);
const PLANTS := finishes(plant_vertex, Vertex);
const BLADES := finishes(blade_vertex, Vertex);
const TRIANGLES_SHADE := shades(surfaces.plain_shadow_vertex, void);
const COPIES_SHADE := shades(surfaces.copy_shadow_vertex, Vertex);
const SKINNED_SHADE := shades(surfaces.skinned_shadow_vertex, SkinnedVertex);
const PLANTS_SHADE := shades(plant_shadow_vertex, Vertex);
const WATER := gpu.shaders(waters.water_vertex, waters.water_fragment);
const VOLUME := gpu.shaders(volumes.volume_vertex, volumes.volume_fragment);
const SKY := gpu.shaders(whole_target_far, sky.sky_fragment);
const COPY := gpu.shaders(whole_target, targets.copy_fragment);

/// A program's own fragment shader, for `Look.program`. It takes what `surface.plain_fragment` takes, or what
/// `surface.textured_fragment` does; another one does not build. Plants and blades keep the renderer's shader.
pub const program_of := fn($name: String, $fragment: $F, site: meta.Location = meta.caller()) -> Program
requires binds_as_surface(&gpu.shaders(surfaces.plain_vertex, fragment).fragment)
{
    return .{
        name,
        site,
        triangles = paired(surfaces.plain_vertex, fragment, void),
        copies = paired(surfaces.copy_vertex, fragment, Vertex),
        skinned = paired(surfaces.skinned_vertex, fragment, SkinnedVertex),
    };
};

/// Whether `step_draw` can bind what the stage declares: the shading, the lamps' cells, the lamps, the ground, the
/// shadow maps and at most one picture.
const binds_as_surface := fn(stage: *gpu.Stage) -> b8 {
    return stage.uniform_buffers == 1
        and stage.uniforms[0] == TRIANGLES.plain.fragment.uniforms[0]
        and stage.storage_buffers == TRIANGLES.plain.fragment.storage_buffers
        and stage.storage_textures == 0
        and (stage.samplers == TRIANGLES.plain.fragment.samplers
        or stage.samplers == TRIANGLES.textured.fragment.samplers);
};

/// Constants all, as a pipeline asks for: it takes a changed shader up through them.
const shaders_of := fn(step: *Step) -> *gpu.Shaders {
    let recipe := &step.recipe;
    if recipe.is_shadow {
        let pair := switch recipe.source {
            case .copies: { &COPIES_SHADE };
            case .skinned: { &SKINNED_SHADE };
            case .plants: { &PLANTS_SHADE };
            case _: { &TRIANGLES_SHADE };
        };
        return if recipe.finish == .cutout { &pair.cutout } else { &pair.plain };
    }
    if let .some(own) := step.program {
        switch recipe.source {
            case .triangles: { return &own.triangles; };
            case .copies: { return &own.copies; };
            case .skinned: { return &own.skinned; };
            case _: {};
        }
    }
    let set := switch recipe.source {
        case .water: { return &WATER; };
        case .volume: { return &VOLUME; };
        case .sky: { return &SKY; };
        case .triangles: { &TRIANGLES };
        case .copies: { &COPIES };
        case .skinned: { &SKINNED };
        case .plants: { &PLANTS };
        case .blades: { &BLADES };
    };
    return switch recipe.finish {
        case .plain: { &set.plain };
        case .textured: { &set.textured };
        case .cutout: { &set.cutout };
        case .decal: { &set.decal };
        case .glass: { &set.glass };
        case .own: { &set.plain };
    };
};

const pipeline_options := fn(recipe: *Recipe) -> gpu.PipelineOptions {
    let mut options: gpu.PipelineOptions = .{ name = "render3d", blend = .none };
    // A sheet, a leaf or a cut out picture, is seen from both sides. So is a volume's box, but only once.
    let is_sheet := recipe.finish == .cutout or recipe.source == .plants or recipe.source == .blades;
    if not is_sheet and recipe.source != .water and recipe.source != .sky {
        options.cull = sdl.SDL_GPU_CULLMODE_BACK;
    }
    options.depth = .some(.{});
    if recipe.is_shadow {
        return options;
    }
    if recipe.source == .sky {
        // At the far plane exactly, so it fills what nothing else did.
        options.depth = .some(.{ writes = false, compare = sdl.SDL_GPU_COMPAREOP_LESS_OR_EQUAL });
        options.writes_further_targets = false;
        return options;
    }
    // What is solid blends too: a picture on it may have soft edges of its own.
    options.blend = if recipe.blend == .additive { .additive } else { .alpha };
    if recipe.is_translucent {
        options.depth = .some(.{ writes = false });
        // What one sees through leaves the distances behind it to the ink and the fog.
        options.writes_further_targets = false;
    }
    if recipe.is_inside {
        // The far side, which is there wherever the eye stands. The march ends at what is solid, so no depth is tested.
        options.cull = sdl.SDL_GPU_CULLMODE_FRONT;
        options.depth = .none;
    }
    if recipe.depth == .overlay {
        options.depth = .none;
        options.writes_further_targets = false;
        options.cull = sdl.SDL_GPU_CULLMODE_NONE;
    }
    return options;
};

// WHAT IT HOLDS

const PURPOSE := gpu.Label.of("render3d");

/// A buffer written anew each frame and never smaller than what it last had to take.
const Stream := struct {
    name: String;
    usage: sdl.SDL_GPUBufferUsageFlags;
    /// `.none` only while `Streams.create` runs.
    buffer: ?gpu.Buffer = .none;
    capacity: u32 = 0;
};

const STREAM_LEAST: u32 = 4096;

/// Room for `size` bytes. A refusal leaves the buffer it had.
const Stream.reserve := fn(stream: *mut Stream, device: *mut gpu.Device, size: u32) -> Result(void, gpu.Error) {
    if size <= stream.capacity {
        return .value;
    }
    let mut capacity := math.max(stream.capacity, STREAM_LEAST);
    while capacity < size limit iterations 32 {
        // Twice over 2 GiB is no `u32`.
        capacity = if capacity > u32.maximum / 2 { size } else { capacity * 2 };
    }
    let grown := device.buffer_create(.{ name = stream.name, size = capacity, usage = stream.usage })!;
    stream.release(device);
    stream.buffer = .some(grown);
    stream.capacity = capacity;
    return .value;
};

const Stream.write := fn(
    stream: *mut Stream,
    device: *mut gpu.Device,
    copy: *mut gpu.Copy,
    bytes: Slice(*u8),
) -> Result(void, gpu.Error) {
    stream.reserve(device, convert.exact(u32, bytes.count))!;
    if bytes.count > 0 {
        copy.buffer(stream.bound(), 0, bytes, true)!;
    }
    return .value;
};

const Stream.bound := fn(stream: *Stream) -> gpu.Buffer {
    let .some(buffer) := stream.buffer else {
        unreachable;
    };
    return buffer;
};

const Stream.release := fn(stream: *Stream, device: *mut gpu.Device) {
    if let .some(buffer) := stream.buffer {
        device.buffer_release(buffer);
    }
};

/// Each has a buffer from the start, since a shader's slot is bound whether it reads anything or not.
const Streams := struct {
    vertices: Stream = .{ name = "render3d vertices", usage = VERTEX };
    indices: Stream = .{ name = "render3d indices", usage = INDEX };
    rows: Stream = .{ name = "render3d rows", usage = VERTEX };
    copies: Stream = .{ name = "render3d copies", usage = STORAGE };
    poses: Stream = .{ name = "render3d poses", usage = STORAGE };
    bones: Stream = .{ name = "render3d bones", usage = STORAGE };
    plants: Stream = .{ name = "render3d plants", usage = STORAGE };
    cells: Stream = .{ name = "render3d lamp cells", usage = STORAGE };
    lamps: Stream = .{ name = "render3d lamps", usage = STORAGE };
    ground: Stream = .{ name = "render3d ground", usage = STORAGE };
};

const VERTEX := sdl.SDL_GPU_BUFFERUSAGE_VERTEX;
const INDEX := sdl.SDL_GPU_BUFFERUSAGE_INDEX;
const STORAGE := sdl.SDL_GPU_BUFFERUSAGE_GRAPHICS_STORAGE_READ;

const Streams.create := fn(device: *mut gpu.Device) -> Result(Streams, gpu.Error) {
    let mut streams: Streams = .{};
    defer(.error) streams.release(device);
    for stream in streams.all() {
        stream.reserve(device, STREAM_LEAST)!;
    }
    return .value(streams);
};

const Streams.release := fn(streams: *mut Streams, device: *mut gpu.Device) {
    for stream in streams.all() {
        stream.release(device);
    }
};

const Streams.all := fn(streams: *mut Streams) -> (*mut Stream)[10] {
    return .{
        &mut streams.vertices,
        &mut streams.indices,
        &mut streams.rows,
        &mut streams.copies,
        &mut streams.poses,
        &mut streams.bones,
        &mut streams.plants,
        &mut streams.cells,
        &mut streams.lamps,
        &mut streams.ground,
    };
};

/// How many scenes of different sizes a frame may have before their targets push each other out.
const CAPTURES_MAX: u64 = 4;
/// Frames a target stays after the last one that asked for it, in which a window that is dragged leaves many behind.
const CAPTURE_FRAMES: u64 = 2;

/// A target of the renderer's own: the shadow maps side by side, the scene as it stands behind glass and water, a sky
/// drawn mirrored. One for each size that the scenes of a frame have.
const Captures := struct {
    kept: list.Fixed(targets.Kept, CAPTURES_MAX) = .{};
    /// The one the scene being drawn asked for.
    current: ?u64 = .none;
};

const VolumeTexture := struct {
    /// `.none` where the device refused it.
    texture: ?gpu.Texture = .none;
    cells: u32x3 = .{ 0, 0, 0 };
    refusal: targets.Refusal = .{};
    /// The number of the last frame whose scene had a volume in this slot.
    used: u64 = 0;
    /// Where the colours lay and their `generation` when they were last sent, with 0 for none that stays.
    sent_from: u64 = 0;
    sent_generation: u32 = 0;
};

/// Frames a slot of volumes keeps its texture after the last one that had a volume in it.
const VOLUME_FRAMES: u64 = 120;

/// Of the last scene drawn.
pub const Statistics := struct {
    passes: u32 = 0;
    /// Draws the GPU was given, over all passes, and those that came to nothing: a texture still loads, a shader was
    /// refused. `gpu.Frame.draws` tells each one's outcome.
    draws: u32 = 0;
    draws_refused: u32 = 0;
    vertices: u64 = 0;
    copies: u64 = 0;
    items: u32 = 0;
    culled: u32 = 0;
    occluded: u32 = 0;
    dropped: u32 = 0;
    lamps: u32 = 0;
    /// Lamps that full cells left out.
    lamps_left_out: u32 = 0;
};

/// The most of each that a warning named, so a thing that goes wrong in every frame is told once, and again when it gets
/// worse.
const Told := struct {
    dropped: u32 = 0;
    lamps_left_out: u32 = 0;
    draws_refused: u32 = 0;
    /// What had no place. One that finds no room is not named.
    lost: list.Fixed(ToldLost, 32) = .{};
};

/// `Lost` for longer than a scene: a mesh takes its name with it when it is freed, so this holds a copy.
const ToldLost := struct {
    name: gpu.Label;
    site: meta.Location;
};

const Told.has_lost := fn(told: *Told, thing: *ToldLost) -> b8 {
    for known in &told.lost {
        if known.site == thing.site and known.name.text() == thing.name.text() {
            return true;
        }
    }
    return false;
};

const NUMBER_DRAWS: u64 = 0;
const NUMBER_VERTICES: u64 = 1;
const NUMBER_COPIES: u64 = 2;
const NUMBER_CULLED: u64 = 3;
const NUMBER_OCCLUDED: u64 = 4;
const NUMBER_DROPPED: u64 = 5;
const NUMBER_REFUSED: u64 = 6;
const NUMBER_MESHES: u64 = 7;
const NUMBER_LAMPS: u64 = 8;
const NUMBER_LAMPS_LEFT_OUT: u64 = 9;
const NUMBER_PIPELINES: u64 = 10;
const NUMBER_PIPELINES_REFUSED: u64 = 11;
const NUMBER_SHADOW_MAPS: u64 = 12;
const NUMBER_VOLUMES: u64 = 13;
const NUMBER_POOLS: u64 = 14;
const NUMBER_PLANTS: u64 = 15;
const RENDERER: live.Kind = .{
    name = "3d renderer",
    numbers = .{
        .{ name = "draws" },
        .{ name = "vertices" },
        .{ name = "copies" },
        .{ name = "culled" },
        .{ name = "occluded" },
        .{ name = "dropped" },
        .{ name = "draws refused" },
        .{ name = "meshes" },
        .{ name = "lamps" },
        .{ name = "lamps left out" },
        .{ name = "pipelines" },
        .{ name = "pipelines refused" },
        .{ name = "shadow maps" },
        .{ name = "volumes" },
        .{ name = "water pools" },
        .{ name = "plants" },
    },
};

pub const Renderer := struct {
    memory: *mut arena.Arena;
    device: *mut gpu.Device;
    meshes: handle.Pool(Mesh);
    /// Meshes of loaded models, which `end` forgets.
    borrowed: list.DynamicArray(MeshHandle);
    solids: Solids;
    /// `.none` for a recipe whose shaders the device refuses.
    pipelines: map.Map(Recipe, ?gpu.Pipeline);
    /// Of `pipelines`, the ones that are `.none`. One repaired since counts until something is drawn with it.
    pipelines_refused: u32 = 0;
    streams: Streams;
    box: gpu.Buffer;
    corners: gpu.Buffer;
    /// One white pixel: the shadow map where there is none, and any picture that is not there.
    white: gpu.Texture;
    /// The camera of the last scene that had one a view can be made of.
    seen_from: Camera = .{};
    /// Where the shadow's texels are counted from, kept over frames. Scenes of one frame under suns of different
    /// directions take it from each other, and then their shadows' edges crawl as the camera moves.
    grid: Grid;
    maps: Captures = .{};
    /// Whether a shadow pass of this scene ran, so the maps are its own.
    has_shade: b8 = false;
    behind: Captures = .{};
    mirror: Captures = .{};
    /// Whether this scene's sky was drawn into it.
    has_mirror: b8 = false;
    volumes: list.DynamicArray(VolumeTexture);
    meteors: sky.Meteors;
    copy_pipeline: gpu.Pipeline;
    statistics: Statistics = .{};
    told: Told = .{};
    /// What the scenes drawn so far held, which each new scene is given room for.
    sizes: Sizes = .{};
    /// The recipe the last draw took its pipeline for, and that pipeline.
    recipe_last: ?Recipe = .none;
    pipeline_last: ?gpu.Pipeline = .none;
    object: live.Object = .{};
};

pub const RendererOptions := struct {
    /// Of the shooting stars.
    seed: u64 = 0;
};

/// Where the device refuses anything, what was made before it is given back.
pub const Renderer.create := fn(
    memory: *mut arena.Arena,
    device: *mut gpu.Device,
    options: RendererOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(Renderer, gpu.Error) {
    let purpose := device.purpose_set(PURPOSE);
    defer device.purpose_set(purpose);
    let mut renderer := empty(memory, device, &options, site)!;
    defer(.error) renderer.destroy();
    renderer.solids = .{
        cube = renderer.solid_create("cube", shape.cube)!,
        sphere = renderer.solid_create("sphere", shape.sphere)!,
        cylinder = renderer.solid_create(
            "cylinder",
            fn(out: *mut shape.Vertices) -> shape.Built { return shape.round(out, UNIT_ROUND); },
        )!,
        tube = renderer.solid_create(
            "tube",
            fn(out: *mut shape.Vertices) -> shape.Built { return shape.round(out, UNIT_TUBE); },
        )!,
    };
    return .value(renderer);
};

/// A renderer without its solids, which are meshes and so need one.
const empty := fn(
    memory: *mut arena.Arena,
    device: *mut gpu.Device,
    options: *RendererOptions,
    site: meta.Location,
) -> Result(Renderer, gpu.Error) {
    let white := device.texture_from_pixels("render3d white", .{ 1, 1 }, .{ 255, 255, 255, 255 })!;
    defer(.error) device.texture_release(white);
    let box := device.buffer_from("render3d box", volumes.BOX[..])!;
    defer(.error) device.buffer_release(box);
    let corners := device.buffer_from("render3d whole target", WHOLE_TARGET[..])!;
    defer(.error) device.buffer_release(corners);
    let copy_pipeline := device.pipeline_create(&COPY, .{ name = "render3d copy", blend = .none })!;
    defer(.error) device.pipeline_release(copy_pipeline);
    let streams := Streams.create(device)!;
    return .value(
        .{
            memory,
            device,
            meshes = handle.Pool(Mesh).create(.{ memory = .some(memory), name = "3d meshes" }, site),
            borrowed = list.DynamicArray(MeshHandle).create(memory, site),
            solids = meta.zero(Solids),
            pipelines = map.Map(Recipe, ?gpu.Pipeline).create(.{ memory = .some(memory), hashing = .fast }, site),
            streams,
            box,
            corners,
            white,
            grid = .{},
            volumes = list.DynamicArray(VolumeTexture).create(memory, site),
            meteors = sky.Meteors.create(options.seed),
            copy_pipeline,
            object = context.live.open(&RENDERER, "render3d", site),
        },
    );
};

const UNIT_ROUND: shape.Round = .{ from = .{ 0, -0.5, 0 }, to = .{ 0, 0.5, 0 }, radius_from = 1.0, radius_to = 1.0 };
/// As many facets as a sphere, whose halves close it.
const UNIT_TUBE: shape.Round = .{
    from = .{ 0, -0.5, 0 },
    to = .{ 0, 0.5, 0 },
    radius_from = 1.0,
    radius_to = 1.0,
    segments = shape.SPHERE_SEGMENTS,
    has_caps = false,
};

const Renderer.solid_create := fn(
    renderer: *mut Renderer,
    name: String,
    $build: fn(out: *mut shape.Vertices) -> shape.Built,
) -> Result(MeshHandle, gpu.Error) {
    let scratch := arena.scratch(renderer.memory);
    let start := scratch.scope_begin();
    defer scratch.scope_end(start);
    let mut vertices := shape.Vertices.create(scratch);
    build(&mut vertices)!;
    return renderer.mesh_create(name, vertices[..]);
};

/// Gives back everything on the GPU, meshes nobody freed included.
pub const Renderer.destroy := fn(renderer: *mut Renderer) {
    let device := renderer.device;
    for (_, mesh) in &mut renderer.meshes {
        if not mesh.is_borrowed {
            device.buffer_release(mesh.vertices);
        }
    }
    renderer.meshes.destroy();
    for (_, kept) in &renderer.pipelines {
        if let .some(pipeline) := *kept {
            device.pipeline_release(pipeline);
        }
    }
    device.pipeline_release(renderer.copy_pipeline);
    renderer.streams.release(device);
    device.buffer_release(renderer.box);
    device.buffer_release(renderer.corners);
    device.texture_release(renderer.white);
    for volume in &renderer.volumes {
        if let .some(texture) := volume.texture {
            device.texture_release(texture);
        }
    }
    renderer.maps.release(device);
    renderer.behind.release(device);
    renderer.mirror.release(device);
    context.live.close(renderer.object);
    renderer.object = .{};
};

// MESHES

/// Uploads triangles once, of `Vertex` or of `SkinnedVertex`. Without `parts` the mesh is one; with them they stay the
/// caller's and live as long as the mesh, and so does `name`.
pub const Renderer.mesh_create := fn(
    renderer: *mut Renderer,
    name: String,
    vertices: Slice(*$V),
    parts: Slice(*MeshPart) = .{},
    site: meta.Location = meta.caller(),
) -> Result(MeshHandle, gpu.Error)
requires vertices.count > 0 and vertices.count % 3 == 0
{
    let device := renderer.device;
    let purpose := device.purpose_set(PURPOSE);
    defer device.purpose_set(purpose);
    let count := convert.exact(u32, vertices.count);
    let buffer := device.buffer_from(name, vertices, VERTEX, site)!;
    defer(.error) device.buffer_release(buffer);
    let mesh: Mesh = .{
        name,
        kind = if V == SkinnedVertex { Kind.skinned } else { Kind.solid },
        vertices = buffer,
        count,
        parts,
        whole = .{ count },
        bounds = asset.bounds_of(vertices),
        bones = if V == SkinnedVertex { bones_of(vertices) } else { 0 },
    };
    return .value(renderer.meshes.insert(mesh, site)!);
};

/// How many bones a palette has to have: one more than the highest that moves a vertex.
const bones_of := fn(vertices: Slice(*SkinnedVertex)) -> u32 {
    let mut count: u32 = 0;
    for vertex in vertices {
        for index in u32.(0) .. 4 {
            if surfaces.byte_of(vertex.weights, index) > 0 {
                count = math.max(count, surfaces.byte_of(vertex.bones, index) + 1);
            }
        }
    }
    return count;
};

/// A loaded model as a mesh of this frame: `context.assets.shown(HERO)` gives the model. The handle holds until the next
/// `end`, which `draw` calls, and traps after it, so a file that is loaded anew meanwhile is never drawn from a buffer
/// that is gone. Ask once a frame and draw it as often as needed: copies of one handle share a draw.
pub const Renderer.model := fn(
    renderer: *mut Renderer,
    frame_memory: *mut arena.Arena,
    model: *asset.Mesh,
    site: meta.Location = meta.caller(),
) -> Result(MeshHandle, gpu.Error)
requires model.buffer is .some(_)
{
    let .some(vertices) := model.buffer else {
        unreachable;
    };
    let parts := frame_memory.push_uninitialized(MeshPart, model.parts.count)!;
    for index in 0 .. model.parts.count {
        parts[index] = MeshPart.loaded(model, &model.parts[index]);
    }
    let mesh: Mesh = .{
        name = model.name,
        kind = if model.skeleton is .some(_) { Kind.skinned } else { Kind.solid },
        vertices,
        count = model.vertex_count,
        parts,
        whole = .{ count = model.vertex_count },
        bounds = model.bounds,
        bones = if let .some(skeleton) := &model.skeleton { convert.exact(u32, skeleton.bones.count) } else { 0 },
        is_borrowed = true,
    };
    // Room first, so no mesh is made that `end` would not know of.
    renderer.borrowed.reserve(renderer.borrowed.items.count + 1)!;
    let created := renderer.meshes.insert(mesh, site)!;
    renderer.borrowed.push(created)!;
    return .value(created);
};

/// Uploads the blades of a patch of grass once, so a patch that stays as it is costs a frame no more than one test and one
/// draw: `Scene.grass_patch` draws it, and `patch_free` gives it back, after the frames that draw it are done. `mesh` is
/// the blade, which has to stay as long as the patch. Blades without a place are left out.
pub const Renderer.patch_create := fn(
    renderer: *mut Renderer,
    name: String,
    mesh: MeshHandle,
    blades: Slice(*Placed),
    site: meta.Location = meta.caller(),
) -> Result(RetainedPatch, gpu.Error)
requires blades.count > 0 and renderer.meshes.get(mesh).kind == .solid
{
    let device := renderer.device;
    let purpose := device.purpose_set(PURPOSE);
    defer device.purpose_set(purpose);
    let scratch := arena.scratch(renderer.memory);
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    let .some(made) := patch_rows(scratch, &renderer.meshes.get(mesh).bounds, blades)! else {
        return .error(gpu.Refused.{ operation = .buffer_create, reason = "no blade of the patch has a place" });
    };
    let buffer := device.buffer_from(name, made.rows, STORAGE, site)!;
    return .value(
        .{
            mesh,
            buffer,
            count = convert.exact(u32, made.rows.count),
            low = made.low,
            high = made.high,
            sphere = made.sphere,
        },
    );
};

/// Gives the buffer of a patch back. Frames under way still draw it.
pub const Renderer.patch_free := fn(renderer: *mut Renderer, patch: RetainedPatch) {
    renderer.device.buffer_release(patch.buffer);
};

/// Frames under way still draw it. A handle to it traps from now on.
pub const Renderer.mesh_free := fn(renderer: *mut Renderer, mesh: MeshHandle, site: meta.Location = meta.caller())
requires not renderer.meshes.get(mesh).is_borrowed
{
    renderer.device.buffer_release(renderer.meshes.get(mesh).vertices);
    renderer.meshes.free(mesh, site);
};

// A FRAME

/// An empty scene, its shadow maps already fitted to its camera. A camera that holds a NaN or an infinity counts as a
/// thing dropped, and the scene is seen from where the last one was.
pub const Renderer.scene := fn(
    renderer: *mut Renderer,
    memory: *mut arena.Arena,
    options: Options,
    site: meta.Location = meta.caller(),
) -> Scene {
    let mut given := options;
    let is_lost := not given.camera.is_placed();
    if is_lost {
        given.camera = renderer.seen_from;
    }
    renderer.seen_from = given.camera;
    let mut has_lost_anchor := false;
    if let .some(anchor) := &options.shadows.anchor and not anchor.is_placed() {
        given.shadows.anchor = .none;
        has_lost_anchor = true;
    }
    let mut cascades: list.Fixed(Cascade, CASCADES_MAX) = .{};
    let shadows := &given.shadows;
    if shadows.strength > 0.0 and options.size.y > 0.0 {
        let aspect := options.size.x / options.size.y;
        for cascade in 0 .. shadows.cascades {
            let fitted := renderer.grid.fit(&given.camera, aspect, given.sun.direction, shadows, cascade);
            if cascades.push(fitted) is .error(_) {
                break;
            }
        }
    }
    let mut scene := Scene.create(
        memory,
        &given,
        renderer.solids,
        &renderer.meshes,
        cascades,
        .some(renderer.device),
        site,
    );
    scene.reserve(&renderer.sizes);
    if is_lost {
        scene.lose(1, "camera", site);
    }
    if has_lost_anchor {
        scene.lose(1, "shadow anchor", site);
    }
    return scene;
};

/// Where a scene goes. `.none` is where `render2d` draws now: the screen, or the picture `render2d.post_begin` opened.
pub const target_open := fn(frame: *mut gpu.Frame, into: ?*gpu.Target) {
    if into is .none and let .some(canvas) := render2d.canvas_existing(frame.screen.view) {
        canvas.target_resume();
    } else {
        frame.target_set(into);
    }
};

/// The whole scene into a target, over what stands in it. `.none` is where `render2d` draws now: the screen, or the
/// picture `render2d.post_begin` opened. What `render2d` gathered so far is drawn first, and it goes on after it, after an
/// error too.
@trace("render3d.draw")
pub const Renderer.draw := fn(
    renderer: *mut Renderer,
    frame: *mut gpu.Frame,
    scene: *mut Scene,
    into: ?*gpu.Target = .none,
) -> Result(void, gpu.Error) {
    renderer.statistics = .{};
    defer renderer.end(frame, scene);
    let mut prepared := frames.prepare(scene)!;
    renderer.upload(frame, &mut prepared)!;
    for pass in &prepared.passes {
        renderer.pass_draw(frame, &prepared, pass, into)!;
    }
    return .value;
};

/// Draws what `render2d` still holds, then sends everything the passes read, in one copy. Before the first `pass_draw`
/// of the frame, and after `defer renderer.end(frame, scene)`, which an error needs as well.
@trace("render3d.upload")
pub const Renderer.upload := fn(
    renderer: *mut Renderer,
    frame: *mut gpu.Frame,
    prepared: *mut Frame,
) -> Result(void, gpu.Error) {
    if let .some(canvas) := render2d.canvas_existing(frame.screen.view) {
        canvas.flush(.requested);
    }
    let device := renderer.device;
    let scene := prepared.scene;
    let purpose := device.purpose_set(PURPOSE);
    defer device.purpose_set(purpose);
    renderer.statistics = .{
        items = scene.statistics.items,
        culled = scene.statistics.culled,
        occluded = scene.statistics.occluded,
        dropped = scene.statistics.dropped,
        lamps = convert.truncate(u32, scene.lamps.items.count),
        lamps_left_out = prepared.lamps.left_out,
    };
    renderer.maps_fit(frame, scene);
    renderer.has_mirror = false;
    let mut copy := frame.copy();
    let written := renderer.scene_write(&mut copy, prepared, frame.number);
    // Ended after a refusal too: no draw may begin while the frame's commands hold an open copy.
    let ended := copy.end();
    written!;
    ended!;
    if prepared.needs_mirror {
        renderer.mirror_draw(frame, scene)!;
    }
    return .value;
};

const Renderer.scene_write := fn(
    renderer: *mut Renderer,
    copy: *mut gpu.Copy,
    prepared: *Frame,
    frame_number: u64,
) -> Result(void, gpu.Error) {
    let device := renderer.device;
    let scene := prepared.scene;
    let streams := &mut renderer.streams;
    streams.vertices.write(device, copy, gpu.bytes_of(scene.vertices[..]))!;
    streams.indices.write(device, copy, gpu.bytes_of(prepared.indices[..]))!;
    streams.rows.write(device, copy, gpu.bytes_of(prepared.rows[..]))!;
    streams.copies.write(device, copy, gpu.bytes_of(scene.copies[..]))!;
    streams.poses.write(device, copy, gpu.bytes_of(scene.poses[..]))!;
    streams.bones.write(device, copy, gpu.bytes_of(scene.bones[..]))!;
    streams.plants.write(device, copy, gpu.bytes_of(scene.plants[..]))!;
    streams.cells.write(device, copy, gpu.bytes_of(prepared.lamps.cells))!;
    streams.lamps.write(device, copy, gpu.bytes_of(prepared.lamps.lamps))!;
    let ground := if let .some(ground) := &scene.around.ground {
        meta.bytes(&ground.grid.cells)
    } else {
        Slice(*u8).{}
    };
    streams.ground.write(device, copy, ground)!;
    return renderer.volumes_write(copy, scene, frame_number);
};

/// Hands the frame back to `render2d`, counts it, for `statistics`, `context.live` and the metrics, and forgets its
/// models.
pub const Renderer.end := fn(renderer: *mut Renderer, frame: *mut gpu.Frame, scene: *Scene) {
    target_open(frame, .none);
    renderer.sizes = renderer.sizes.merge(scene.sizes());
    let done := &renderer.statistics;
    let object := renderer.object;
    renderer.device.record.call("3d_end");
    context.live.set(object, NUMBER_DRAWS, done.draws);
    context.live.set(object, NUMBER_VERTICES, done.vertices);
    context.live.set(object, NUMBER_COPIES, done.copies);
    context.live.set(object, NUMBER_CULLED, done.culled);
    context.live.set(object, NUMBER_OCCLUDED, done.occluded);
    context.live.set(object, NUMBER_DROPPED, done.dropped);
    context.live.set(object, NUMBER_REFUSED, done.draws_refused);
    context.live.set(object, NUMBER_MESHES, renderer.meshes.count);
    context.live.set(object, NUMBER_LAMPS, done.lamps);
    context.live.set(object, NUMBER_LAMPS_LEFT_OUT, done.lamps_left_out);
    context.live.set(object, NUMBER_PIPELINES, renderer.pipelines.count - u64.(renderer.pipelines_refused));
    context.live.set(object, NUMBER_PIPELINES_REFUSED, renderer.pipelines_refused);
    context.live.set(object, NUMBER_SHADOW_MAPS, scene.cascades.count);
    context.live.set(object, NUMBER_VOLUMES, scene.volumes.items.count);
    context.live.set(object, NUMBER_POOLS, scene.pools.items.count);
    context.live.set(object, NUMBER_PLANTS, scene.plants.items.count);
    for model in &renderer.borrowed {
        renderer.meshes.free(*model);
    }
    renderer.borrowed.clear();
    let told := &mut renderer.told;
    if done.dropped > told.dropped {
        told.dropped = done.dropped;
        log.warn(
            "a 3d scene lost things to memory, to the lamp limit, to a palette of too few bones or to a NaN",
            .{ dropped = done.dropped },
        );
    }
    for thing in &scene.lost {
        let kept: ToldLost = .{ name = gpu.Label.of(thing.name), site = thing.site };
        if not told.has_lost(&kept) and told.lost.push(kept) is .value(_) {
            log.warn(
                "a 3d scene does without what it was given: its place, its size or its lens is no usable number",
                .{ name = thing.name, file = thing.site.file, line = thing.site.line },
            );
        }
    }
    if done.lamps_left_out > told.lamps_left_out {
        told.lamps_left_out = done.lamps_left_out;
        log.warn("more lamps stand in one place than are drawn there", .{ left_out = done.lamps_left_out });
    }
    if done.draws_refused > told.draws_refused {
        told.draws_refused = done.draws_refused;
        // A texture that still loads is one too, so it is no defect by itself. `gpu.Frame.draws` has each one's outcome.
        log.info("draws of a 3d scene came to nothing", .{ refused = done.draws_refused });
    }
};

/// One map to a cascade, side by side in one texture. Made anew only when their number or size changes. Where the device
/// refuses them the scene has no shadows.
const Renderer.maps_fit := fn(renderer: *mut Renderer, frame: *gpu.Frame, scene: *Scene) {
    renderer.has_shade = false;
    let cascades := convert.truncate(u32, scene.cascades.count);
    if cascades == 0 {
        // Kept: a sun that sets for a moment would cost two textures each time.
        return;
    }
    let device := renderer.device;
    let side := scene.around.shadows.map_size;
    let purpose := device.purpose_set(gpu.Label.of("shadows"));
    defer device.purpose_set(purpose);
    _ = renderer.maps.fit(
        device,
        frame.number,
        "shadow maps",
        .{ side * cascades, side },
        .{ formats = .{ sdl.SDL_GPU_TEXTUREFORMAT_R16_UNORM }, has_depth = true, filter = .nearest },
    );
};

/// Sends each volume's colours to the texture of its slot, which a volume that stands still keeps. A slot that no volume
/// has had for a while gives its texture back.
const Renderer.volumes_write := fn(
    renderer: *mut Renderer,
    copy: *mut gpu.Copy,
    scene: *Scene,
    frame_number: u64,
) -> Result(void, gpu.Error) {
    let device := renderer.device;
    for number in 0 .. scene.volumes.items.count {
        let volume := &scene.volumes[number];
        if number == renderer.volumes.items.count {
            renderer.volumes.push(.{})!;
        }
        let kept := &mut renderer.volumes[number];
        kept.used = frame_number;
        if kept.cells != volume.cells {
            if let .some(before) := kept.texture {
                device.texture_release(before);
            }
            *kept = .{ cells = volume.cells, used = frame_number };
        }
        if kept.texture is .none and kept.refusal.is_due() {
            let made := device.texture_create(
                .{
                    name = "volume",
                    width = volume.cells.x,
                    height = volume.cells.y,
                    layers = volume.cells.z,
                    kind = sdl.SDL_GPU_TEXTURETYPE_3D,
                    format = sdl.SDL_GPU_TEXTUREFORMAT_R16G16B16A16_FLOAT,
                },
            );
            if let .error(failure) := &made and kept.refusal.set() {
                log.error("a volume is left out", .{ cells = volume.cells, failure = f"{failure}" });
            }
            kept.texture = made.value();
        }
        let .some(texture) := kept.texture else {
            continue;
        };
        let from := meta.address(volume.colors.start);
        if volume.generation != 0 and kept.sent_generation == volume.generation and kept.sent_from == from {
            continue;
        }
        volume_send(copy, scene, volume, texture)!;
        let sent := &mut renderer.volumes[number];
        sent.sent_from = from;
        sent.sent_generation = volume.generation;
    }
    renderer.volumes_release(frame_number);
    return .value;
};

/// The colours as halves, in the scene's memory until the copy has taken them, and one copy of the whole texture.
const volume_send := fn(
    copy: *mut gpu.Copy,
    scene: *Scene,
    volume: *Volume,
    texture: gpu.Texture,
) -> Result(void, gpu.Error) {
    let mark := scene.memory.scope_begin();
    defer scene.memory.scope_end(mark);
    let halves := scene.memory.push_uninitialized(f16[4], volume.colors.count)!;
    for index in 0 .. volume.colors.count {
        let color := volume.colors[index];
        for lane in 0 .. 4 {
            // A NaN is empty air and an infinity the brightest there is, where the filter would spread either.
            halves[index][lane] = convert.saturate(f16, color[lane]);
        }
    }
    let whole: gpu.Region = .{ width = volume.cells.x, height = volume.cells.y, depth = volume.cells.z, cycles = true };
    copy.texture(texture, whole, gpu.bytes_of(halves))!;
    return .value;
};

/// Gives back the texture of every slot past this frame's volumes that none has had for `VOLUME_FRAMES`, and the empty
/// slots at the end of the list.
const Renderer.volumes_release := fn(renderer: *mut Renderer, frame_number: u64) {
    let device := renderer.device;
    for number in 0 .. renderer.volumes.items.count {
        let kept := &mut renderer.volumes[number];
        if kept.used + VOLUME_FRAMES >= frame_number {
            continue;
        }
        if let .some(texture) := kept.texture {
            device.texture_release(texture);
            kept.texture = .none;
        }
        kept.sent_generation = 0;
    }
    let mut count := renderer.volumes.items.count;
    while count > 0 limit iterations renderer.volumes.items.count {
        let last := &renderer.volumes[count - 1];
        if last.texture is .some(_) or last.used + VOLUME_FRAMES >= frame_number {
            break;
        }
        count -= 1;
    }
    renderer.volumes.truncate(count);
};

const MIRROR_SIZE_MAX: u32 = 1024;

/// The sky upside down at half the size, which water ripples over.
const Renderer.mirror_draw := fn(
    renderer: *mut Renderer,
    frame: *mut gpu.Frame,
    scene: *Scene,
) -> Result(void, gpu.Error) {
    let .some(shown) := &scene.sky else {
        return .value;
    };
    let size: u32x2 = .{
        math.clamp(convert.truncate(u32, scene.view.size.x) / 2, 1 ..= MIRROR_SIZE_MAX),
        math.clamp(convert.truncate(u32, scene.view.size.y) / 2, 1 ..= MIRROR_SIZE_MAX),
    };
    let fitted := renderer.mirror.fit(
        renderer.device,
        frame.number,
        "mirrored sky",
        size,
        .{ formats = .{ sdl.SDL_GPU_TEXTUREFORMAT_R16G16B16A16_FLOAT } },
    );
    let .some(mirror) := fitted else {
        return .value;
    };
    let before := frame.section_set(gpu.Label.of("mirrored sky"));
    defer frame.section_set(before);
    frame.target_set(.some(mirror), .some(.{ 0, 0, 0, 1 }));
    let uniform := sky.Uniform.create(shown, &scene.view, &mut renderer.meteors).mirrored();
    let recipe: Recipe = .{ source = .sky, finish = .own };
    let step: Step = .{ recipe, look = 0, vertices = .{ first = 0, count = 3 }, site = scene.site };
    let .some(pipeline) := renderer.pipeline_for(&step)! else {
        renderer.statistics.draws_refused += 1;
        return .value;
    };
    let given: gpu.Uniform[1] = .{ gpu.uniform_of(SKY, .fragment, 0, &uniform) };
    let outcome := frame.draw(.{ pipeline, vertices = .some(renderer.corners), uniforms = given[..], count = 3 });
    renderer.count(outcome, 3, 1);
    renderer.has_mirror = outcome.is_drawn();
    return .value;
};

/// The target of this size and kind, and it is the current one from here on.
const Captures.fit := fn(
    captures: *mut Captures,
    device: *mut gpu.Device,
    frame: u64,
    name: String,
    size: u32x2,
    options: targets.TargetOptions,
) -> ?*gpu.Target {
    let kept := &mut captures.kept;
    let mut index: u64 = 0;
    while index < kept.count limit iterations CAPTURES_MAX {
        if kept[index].used + CAPTURE_FRAMES < frame {
            kept[index].drop(device);
            _ = kept.remove_swap(index);
        } else {
            index += 1;
        }
    }
    let mut place := kept.count;
    let mut oldest: u64 = 0;
    for number in 0 .. kept.count {
        if kept[number].is_of(size, &options) {
            place = number;
        }
        if kept[number].used < kept[oldest].used {
            oldest = number;
        }
    }
    if place == kept.count and kept.push(.{}) is .error(_) {
        place = oldest;
    }
    kept[place].used = frame;
    captures.current = .some(place);
    return kept[place].fit(device, name, size, options);
};

const Captures.target := fn(captures: *Captures) -> ?*gpu.Target {
    let place := captures.current?;
    return if let .some(target) := &captures.kept[place].target { .some(target) } else { .none };
};

const Captures.release := fn(captures: *mut Captures, device: *mut gpu.Device) {
    for kept in &mut captures.kept {
        kept.drop(device);
    }
    *captures = .{};
};

/// A copy of what the camera has drawn so far, which glass bends and water reads its bed from. Only a target that keeps
/// normals and distances can be read back, `render3d.target.create`; on any other `.none` says that nothing is behind.
const Renderer.behind_copy := fn(renderer: *mut Renderer, frame: *mut gpu.Frame, into: ?*gpu.Target) -> ?*gpu.Target {
    let .some(target) := into else {
        return .none;
    };
    let device := renderer.device;
    // Samples become a picture as the target is left.
    let pictures := targets.pictures(target);
    if pictures.count < 2 or device.texture(pictures[0]).samples > 1 {
        return .none;
    }
    let color := device.texture(pictures[0]);
    let formats: sdl.SDL_GPUTextureFormat[2] = .{ color.format, device.texture(pictures[1]).format };
    let size: u32x2 = .{ color.width, color.height };
    let purpose := device.purpose_set(PURPOSE);
    defer device.purpose_set(purpose);
    let fitted := renderer.behind.fit(device, frame.number, "scene behind", size, .{ formats = formats[..] });
    let .some(behind) := fitted else {
        return .none;
    };
    let before := frame.section_set(gpu.Label.of("scene behind"));
    frame.target_set(.some(behind));
    let bound: gpu.Binding[2] = .{ .{ texture = pictures[0] }, .{ texture = pictures[1] } };
    let outcome := frame.draw(
        .{ pipeline = renderer.copy_pipeline, vertices = .some(renderer.corners), textures = bound[..], count = 3 },
    );
    renderer.count(outcome, 3, 1);
    frame.target_set(.some(target));
    frame.section_set(before);
    return .some(behind);
};

/// Draws one pass. A pass that is off costs nothing.
@trace("render3d.pass")
pub const Renderer.pass_draw := fn(
    renderer: *mut Renderer,
    frame: *mut gpu.Frame,
    prepared: *Frame,
    pass: *Pass,
    into: ?*gpu.Target = .none,
) -> Result(void, gpu.Error) {
    if not pass.is_on {
        return .value;
    }
    let before := frame.section_set(gpu.Label.of(pass.name));
    defer frame.section_set(before);
    renderer.statistics.passes += 1;
    switch pass.kind {
        case .shadow(cascade): {
            let .some(maps) := renderer.maps.target() else {
                return .value;
            };
            // The first one that is on wipes all of them.
            frame.target_set(.some(maps), if renderer.has_shade { .none } else { .some(.{ 1, 1, 1, 1 }) });
            renderer.has_shade = true;
            let side := convert.exact(s32, prepared.scene.around.shadows.map_size);
            let viewport: gpu.Rect = .{ x = convert.exact(s32, cascade) * side, y = 0, width = side, height = side };
            let view_projection := prepared.scene.cascades[cascade].view_projection;
            for step in &pass.steps {
                renderer.step_draw(frame, prepared, step, view_projection, .some(viewport), .none)!;
            }
        };
        case .camera: {
            target_open(frame, into);
            let view_projection := prepared.scene.view.view_projection;
            let mut behind: ?*gpu.Target = .none;
            let mut is_copied := false;
            for step in &pass.steps {
                let is_reading := step.recipe.finish == .glass
                    or step.recipe.source == .water
                    or step.recipe.source == .volume;
                if is_reading and prepared.needs_scene and not is_copied {
                    // Once: glass seen through glass shows what is solid behind both.
                    behind = renderer.behind_copy(frame, into);
                    is_copied = true;
                }
                renderer.step_draw(frame, prepared, step, view_projection, .none, behind)!;
            }
        };
        case .own(draw): { draw(frame, prepared.scene); };
    }
    return .value;
};

/// `.none` where the device refuses the shaders, and then the rest of the scene is drawn without them. Any other failure
/// is the caller's. The device says why, once, and knows when a patch changed them, so the next draw after a repair has
/// its pipeline.
const Renderer.pipeline_for := fn(renderer: *mut Renderer, step: *Step) -> Result(?gpu.Pipeline, gpu.Error) {
    if let .some(last) := &renderer.recipe_last and *last == step.recipe and renderer.pipeline_last is .some(_) {
        return .value(renderer.pipeline_last);
    }
    let kept := renderer.pipelines.get(step.recipe);
    if let .some(.some(pipeline)) := kept {
        renderer.recipe_last = .some(step.recipe);
        renderer.pipeline_last = .some(pipeline);
        return .value(.some(pipeline));
    }
    let device := renderer.device;
    let purpose := device.purpose_set(PURPOSE);
    defer device.purpose_set(purpose);
    let shaders := shaders_of(step);
    let was_refused := kept is .some(_);
    if was_refused and device.shader_refusal(shaders) is .some(_) {
        return .value(.none);
    }
    let created := device.pipeline_create(shaders, pipeline_options(&step.recipe));
    if let .error(failure) := created and device.shader_refusal(shaders) is .none {
        return .error(failure);
    }
    let made := created.value();
    if let .error(failure) := renderer.pipelines.put(step.recipe, made) {
        if let .some(pipeline) := made {
            device.pipeline_release(pipeline);
        }
        return .error(failure);
    }
    if let .some(pipeline) := made {
        renderer.recipe_last = .some(step.recipe);
        renderer.pipeline_last = .some(pipeline);
    }
    if made is .none and not was_refused {
        renderer.pipelines_refused += 1;
    } else if made is .some(_) and was_refused {
        renderer.pipelines_refused -= 1;
    }
    return .value(made);
};

const Renderer.count := fn(renderer: *mut Renderer, outcome: gpu.Outcome, vertices: u32, copies: u32) {
    let done := &mut renderer.statistics;
    if outcome == .drawn or outcome == .headless {
        done.draws += 1;
        done.vertices += u64.(vertices) * u64.(copies);
        done.copies += u64.(copies);
    } else {
        done.draws_refused += 1;
    }
};

const GLASS_UNIFORMS: u32 = TRIANGLES.glass.fragment.uniform_buffers;

/// Binds what the step's two shaders declare, in the order of their slots.
const Renderer.step_draw := fn(
    renderer: *mut Renderer,
    frame: *mut gpu.Frame,
    prepared: *Frame,
    step: *Step,
    view_projection: f32x4x4,
    viewport: ?gpu.Rect,
    behind: ?*gpu.Target,
) -> Result(void, gpu.Error) {
    let scene := prepared.scene;
    let streams := &renderer.streams;
    let mut drawn := *step;
    if step.recipe.finish == .glass and behind is .none {
        // Nothing can be bent, so it blends as any clear surface does.
        drawn.recipe.finish = if step.texture is .some(_) { .textured } else { .plain };
    }
    let recipe := &drawn.recipe;
    let .some(pipeline) := renderer.pipeline_for(&drawn)! else {
        renderer.statistics.draws_refused += 1;
        return .value;
    };
    let is_sheet := recipe.finish == .cutout or recipe.source == .plants;
    let projection: surfaces.Projection = .{
        view_projection,
        bias = if recipe.is_shadow and is_sheet { surfaces.SHEET_BIAS } else { 0.0 },
    };
    let clock: Clock = .{ seconds = if let .some(air) := &scene.air { air.wind.clock } else { 0.0 } };
    let texel := 1.0 / scene.view.size;

    let mut draw: gpu.Draw = .{ pipeline, count = step.vertices.count, first = step.vertices.first, viewport };
    let mut vertex_uniforms: list.Fixed(gpu.Uniform, 4) = .{};
    let mut fragment_uniforms: list.Fixed(gpu.Uniform, 4) = .{};
    let mut vertex_storage: list.Fixed(gpu.Buffer, 8) = .{};
    let mut storage: list.Fixed(gpu.Buffer, 8) = .{};
    let mut textures: list.Fixed(gpu.Binding, 8) = .{};

    // The vertex stage.
    if recipe.source != .sky {
        put(&mut vertex_uniforms, gpu.uniform_bytes(0, &projection));
    }
    let mut placement := meta.zero(waters.Placement);
    let mut march := meta.zero(volumes.March);
    let mut look := meta.zero(waters.Look);
    let mut shown := meta.zero(sky.Uniform);
    let mut glass: surfaces.Glass = .{ texel, refraction = 0.0, blur = 0.0 };
    switch recipe.source {
        case .triangles: {
            draw.vertices = .some(streams.vertices.bound());
            draw.indices = .some(streams.indices.bound());
        };
        case .copies: { put(&mut vertex_storage, streams.copies.bound()); };
        case .skinned: {
            put(&mut vertex_storage, streams.poses.bound());
            put(&mut vertex_storage, streams.bones.bound());
        };
        case .plants: {
            put(&mut vertex_uniforms, gpu.uniform_bytes(1, &clock));
            put(&mut vertex_storage, streams.plants.bound());
        };
        case .blades: {
            put(&mut vertex_uniforms, gpu.uniform_bytes(1, &scene.patches[step.number]));
            put(&mut vertex_storage, step.copies.or(streams.copies.bound()));
            put(&mut vertex_storage, streams.plants.bound());
        };
        case .water: {
            let pool := &scene.pools[step.number];
            placement = waters.Placement.create(&pool.water, pool.placed.to_matrix(), scene.seconds);
            put(&mut vertex_uniforms, gpu.uniform_of(WATER, .vertex, 1, &placement));
        };
        case .volume: {
            march = volumes.March.create(&scene.volumes[step.number], &scene.view);
            march.has_distance = if behind is .some(_) { 1.0 } else { 0.0 };
            put(&mut vertex_uniforms, gpu.uniform_of(VOLUME, .vertex, 1, &march));
            draw.vertices = .some(renderer.box);
        };
        case .sky: { draw.vertices = .some(renderer.corners); };
    }
    if let .some(mesh) := step.mesh {
        draw.vertices = .some(renderer.meshes.get(mesh).vertices);
        if recipe.source != .water {
            draw.instances = .some(streams.rows.bound());
            draw.instance_count = step.rows.count;
            draw.first_instance = step.rows.first;
        }
    }

    // The fragment stage. A surface's shader is one of many, a program's among them, so what it declares says what it is
    // given.
    let declared := &shaders_of(&drawn).fragment;
    let shadow_map: gpu.Binding = .{
        texture = if let .some(maps) := renderer.maps.target() and renderer.has_shade {
            maps.colors[0]
        } else {
            renderer.white
        },
    };
    let picture: gpu.Binding = .{ texture = step.texture.or(renderer.white) };
    if recipe.is_shadow {
        if declared.samplers > 0 {
            put(&mut textures, picture);
        }
    } else if recipe.source == .sky {
        let .some(given) := &scene.sky else {
            return .value;
        };
        shown = sky.Uniform.create(given, &scene.view, &mut renderer.meteors);
        put(&mut fragment_uniforms, gpu.uniform_of(SKY, .fragment, 0, &shown));
    } else if recipe.source == .volume {
        let .some(texture) := renderer.volumes[step.number].texture else {
            renderer.statistics.draws_refused += 1;
            return .value;
        };
        put(&mut fragment_uniforms, gpu.uniform_of(VOLUME, .fragment, 0, &march));
        put(&mut textures, .{ texture });
        put(&mut textures, captured(renderer, behind, 1));
    } else {
        put(&mut fragment_uniforms, gpu.uniform_bytes(0, &prepared.shadings[step.look]));
        put(&mut storage, streams.cells.bound());
        put(&mut storage, streams.lamps.bound());
        if recipe.source == .water {
            let pool := &scene.pools[step.number];
            let mirrored := if let .some(given) := &scene.sky { given.mirror() } else { MIRROR_DEFAULT };
            look = waters.Look.create(&pool.water, mirrored, scene.seconds);
            look.texel = texel;
            look.has_scene = if behind is .some(_) and pool.water.refraction > 0.0 { 1.0 } else { 0.0 };
            if not renderer.has_mirror {
                // What stands in the target is another scene's sky, or none.
                look.reflection = 0.0;
            }
            look.has_distance = if behind is .some(_) { 1.0 } else { 0.0 };
            put(&mut fragment_uniforms, gpu.uniform_of(WATER, .fragment, 1, &look));
            put(&mut textures, captured(renderer, behind, 0));
            put(&mut textures, captured(renderer, renderer.mirror.target(), 0));
            put(&mut textures, captured(renderer, behind, 1));
        } else if declared.uniform_buffers == GLASS_UNIFORMS {
            let material := &scene.looks[step.look].material;
            glass.refraction = material.refraction;
            glass.blur = material.blur;
            put(&mut fragment_uniforms, gpu.uniform_bytes(1, &glass));
            put(&mut textures, shadow_map);
            put(&mut textures, captured(renderer, behind, 0));
        } else {
            put(&mut storage, streams.ground.bound());
            put(&mut textures, shadow_map);
            if declared.samplers == TRIANGLES.textured.fragment.samplers {
                put(&mut textures, picture);
            }
        }
    }
    draw.vertex_uniforms = vertex_uniforms.view();
    draw.uniforms = fragment_uniforms.view();
    draw.vertex_storage = vertex_storage.view();
    draw.storage = storage.view();
    draw.textures = textures.view();
    // The line that gave the first thing of it, so a capture and `Frame.draws` point into the program.
    renderer.count(frame.draw(draw, step.site), step.vertices.count, draw.instance_count);
    return .value;
};

/// Into a list with room for every slot a shader may have, R-406.
const put := fn(slots: *mut list.Fixed($T, $capacity), item: T) {
    if slots.push(item) is .error(_) {
        unreachable;
    }
};

const MIRROR_DEFAULT: f32x3 = .{ 0.55, 0.68, 0.82 };

/// A capture's colour, or its normals and distances, and white where there is none.
const captured := fn(renderer: *Renderer, capture: ?*gpu.Target, slot: u32) -> gpu.Binding {
    return .{ texture = if let .some(kept) := capture { kept.colors[slot] } else { renderer.white } };
};
