//! What a frame shows, said once: a list of things in the arena of the frame, which every pass draws from. It touches no
//! GPU and no window.
//!
//! ```nya
//! let mut scene := renderer.scene(frame_memory, .{ camera, size, sun, shadows = .{ strength = 0.5 } });
//! scene.sphere(ball.position, 0.5, .{ color = .{ 0.9, 0.2, 0.1, 1 } });
//! scene.mesh(rock, .{ position = .{ 3, 0, 1 } });
//! ```
//!
//! A thing is tested against every pass as it is given, so what nobody sees costs six dot products and no vertex.
//! `scene.sight` tells why something does not show, and `scene.unseen` lists what was left out, with the line that drew
//! it.
scope scene;

const .{ arena, convert, handle, hash, list, live, math, meta } := scope "std";
const .{ Bounds } := scope "engine/asset";
const field := scope "engine/field";
const gpu := scope "engine/gpu";
const decals := scope "engine/render3d/decal";
const shape := scope "engine/render3d/shape";
const .{ Camera, View } := scope "engine/render3d/camera";
const .{ Frustum, Passes, Plane, Sphere, skinned_sphere } := scope "engine/render3d/cull";
const .{ Disturber, Plant, Patch, PlantSway } := scope "engine/render3d/foliage";
const .{ LIGHTS_MAX, Lamp, Sun } := scope "engine/render3d/light";
const meshes := scope "engine/render3d/mesh";
const .{ Mesh } := meshes;
const .{ Occlusion } := scope "engine/render3d/occlusion";
const .{ CloudShadow, Fog, Ground, Material, Surroundings } := scope "engine/render3d/shading";
const .{ CASCADES_MAX, Cascade, Shadows } := scope "engine/render3d/shadow";
const .{ Sky } := scope "engine/render3d/sky";
const .{ Copy, Pose } := scope "engine/render3d/surface";
const .{ Volume } := scope "engine/render3d/volume";
const .{ Water } := scope "engine/render3d/water";

pub const MeshHandle := meshes.Handle;

/// One pass a shadow map and the camera's.
pub const PASSES_MAX: u32 = 1 + CASCADES_MAX;

pub const Blend := enum u8 {
    /// By alpha: things of a colour that is not solid are drawn last, the farthest first.
    alpha;
    /// Added to what is behind: fire, sparks. It casts no shadow.
    additive;
    /// The texture's holes are holes, in the shadow too.
    cutout;
};

pub const Depth := enum u8 {
    tested;
    /// Over everything, in the order given: gizmos.
    overlay;
};

/// How a thing is drawn, whatever it is. Things of one look and one mesh share a draw.
pub const Look := struct {
    material: Material = .{};
    blend: Blend = .alpha;
    depth: Depth = .tested;
    casts: b8 = true;
    /// The program's own shader in place of the renderer's, `render3d.program_of`.
    program: ?*Program = .none;
};

/// A program's fragment shader with each of the vertex shaders it may meet. It lives as long as the renderer.
pub const Program := struct {
    name: String;
    /// The line that made it, which tells two of one name apart.
    site: meta.Location;
    triangles: gpu.Shaders;
    copies: gpu.Shaders;
    skinned: gpu.Shaders;
};

const Look.is_same := fn(left: *Look, right: *Look) -> b8 {
    let a := &left.material;
    let b := &right.material;
    let is_program := switch (left.program, right.program) {
        case (.some(one), .some(other)): { meta.same(one, other) };
        case (.none, .none): { true };
        case _: { false };
    };
    return is_program
        and left.blend == right.blend
        and left.depth == right.depth
        and left.casts == right.casts
        and a.highlight == b.highlight
        and a.softness == b.softness
        and a.rim == b.rim
        and a.glow == b.glow
        and a.edge == b.edge
        and a.refraction == b.refraction
        and a.blur == b.blur;
};

pub const Paint := struct {
    /// Linear, over 1 for what blooms. Alpha under 1 lets through what is behind.
    color: f32x4 = .{ 1, 1, 1, 1 };
    look: Look = .{};
};

/// `count` things in a row, from `first` on, of one of the scene's lists.
pub const Run := struct {
    first: u32;
    count: u32;
};

pub const Body := union {
    /// Vertices made this frame, and what they are painted with.
    triangles: struct { run: Run; texture: ?gpu.Texture; };
    copies: struct { mesh: MeshHandle; run: Run; };
    skinned: struct { mesh: MeshHandle; pose: u32; };
    plants: struct { mesh: MeshHandle; run: Run; };
    /// Copies again, all of one patch. The rows of a patch that `Renderer.patch_create` uploaded stand in `kept`, and
    /// `run` counts them from 0.
    blades: struct { mesh: MeshHandle; run: Run; patch: u32; kept: ?gpu.Buffer; };
    decal: struct { run: Run; texture: gpu.Texture; };
    water: u32;
    volume: u32;
};

/// One thing given to the scene.
pub const Item := struct {
    body: Body;
    /// Row of `Scene.looks`.
    look: u32;
    sphere: Sphere;
    /// Drawn after what is solid, by distance.
    is_translucent: b8;
    seen: Passes;
    site: meta.Location;
};

/// Why a sphere is drawn, or is not.
pub const Sight := union {
    seen: Passes;
    /// Wholly behind this plane of the camera, and in no shadow map either.
    outside: Plane;
    /// Behind a wall of the scene's `Occlusion`, and in no shadow map either.
    hidden;
};

pub const Unseen := struct {
    sphere: Sphere;
    sight: Sight;
    site: meta.Location;
};

pub const Pool := struct {
    mesh: MeshHandle;
    placed: math.Transform;
    water: Water;
};

/// Something that was left out because its place or its size is a NaN or an infinity, or a camera no view can be made of.
/// What only a shader reads is not looked at: a NaN in the turn of one bone or in a plant's `frequency` or `phase` makes
/// those vertices vanish, and nothing counts them.
pub const Lost := struct {
    /// The mesh's, or what kind of thing it is.
    name: String;
    site: meta.Location;
};

/// Drawing never fails; what memory refused is left out and counted.
pub const Statistics := struct {
    items: u32 = 0;
    culled: u32 = 0;
    occluded: u32 = 0;
    /// Refused by the arena, a lamp too many, a palette of too few bones, or in `Scene.lost`. More than 0 is a defect.
    dropped: u32 = 0;
};

pub const Options := struct {
    camera: Camera = .{};
    /// Of the target in pixels.
    size: f32x2;
    sun: Sun = .{};
    fog: Fog = .{};
    shadows: Shadows = .{};
    ground: ?Ground = .none;
    clouds: CloudShadow = .{};
    sky: ?Sky = .none;
    /// What foliage leans in.
    air: ?field.Air = .none;
    /// The clock water runs by, the simulation's, so what floats rides the wave that is drawn.
    seconds: f32 = 0.0;
    /// Walls the program drew into it for this very camera.
    occlusion: ?*mut Occlusion = .none;
};

/// The meshes behind `cube`, `sphere`, `cylinder` and `capsule`.
pub const Solids := struct {
    cube: MeshHandle;
    sphere: MeshHandle;
    cylinder: MeshHandle;
    /// A cylinder without its caps.
    tube: MeshHandle;
};

pub const Scene := struct {
    memory: *mut arena.Arena;
    view: View;
    around: Surroundings;
    sky: ?Sky;
    air: ?field.Air;
    seconds: f32;
    occlusion: ?*mut Occlusion;
    solids: Solids;
    mesh_pool: *handle.Pool(Mesh);
    /// For the frame's hash alone.
    device: ?*mut gpu.Device;
    /// The look of the last call that was hashed.
    recorded: Look;
    cascades: list.Fixed(Cascade, CASCADES_MAX);
    /// The camera's, then each cascade's.
    frustums: list.Fixed(Frustum, PASSES_MAX);
    items: list.DynamicArray(Item);
    looks: list.DynamicArray(Look);
    vertices: shape.Vertices;
    copies: list.DynamicArray(Copy);
    poses: list.DynamicArray(Pose);
    bones: list.DynamicArray(f32x4x4);
    plants: list.DynamicArray(Plant);
    patches: list.DynamicArray(Patch);
    disturbers: list.DynamicArray(Disturber);
    disturbed: Disturbed;
    pools: list.DynamicArray(Pool);
    volumes: list.DynamicArray(Volume);
    lamps: list.DynamicArray(Lamp);
    /// Filled in the builds that measure.
    unseen: list.DynamicArray(Unseen);
    /// The first of each line and name; `Statistics.dropped` counts them all. `Renderer.end` names each in the log
    /// once.
    lost: list.Fixed(Lost, 8);
    statistics: Statistics;
    /// The line that made it.
    site: meta.Location;
};

/// `Renderer.scene` calls it. `cascades` are the maps the sun's shadow is drawn into, none without one.
pub const Scene.create := fn(
    memory: *mut arena.Arena,
    options: *Options,
    solids: Solids,
    mesh_pool: *handle.Pool(Mesh),
    cascades: list.Fixed(Cascade, CASCADES_MAX),
    device: ?*mut gpu.Device = .none,
    site: meta.Location = meta.caller(),
) -> Scene {
    let view := options.camera.view(options.size);
    let mut scene: Scene = .{
        memory,
        view,
        around = .{
            sun = options.sun,
            fog = options.fog,
            shadows = options.shadows,
            ground = options.ground,
            clouds = options.clouds,
        },
        sky = options.sky,
        air = options.air,
        seconds = options.seconds,
        occlusion = options.occlusion,
        solids,
        mesh_pool,
        device,
        recorded = .{},
        cascades,
        frustums = .{},
        items = list.DynamicArray(Item).create(memory),
        looks = list.DynamicArray(Look).create(memory),
        vertices = shape.Vertices.create(memory),
        copies = list.DynamicArray(Copy).create(memory),
        poses = list.DynamicArray(Pose).create(memory),
        bones = list.DynamicArray(f32x4x4).create(memory),
        plants = list.DynamicArray(Plant).create(memory),
        patches = list.DynamicArray(Patch).create(memory),
        disturbers = list.DynamicArray(Disturber).create(memory),
        disturbed = Disturbed.none(),
        pools = list.DynamicArray(Pool).create(memory),
        volumes = list.DynamicArray(Volume).create(memory),
        lamps = list.DynamicArray(Lamp).create(memory),
        unseen = list.DynamicArray(Unseen).create(memory),
        lost = .{},
        statistics = .{},
        site,
    };
    scene.frustum_add(Frustum.from_matrix(view.view_projection));
    for cascade in &cascades {
        let mut frustum := Frustum.from_matrix(cascade.view_projection);
        frustum.near_open();
        scene.frustum_add(frustum);
    }
    scene.record_begin();
    if not options.camera.is_placed() {
        scene.lose(1, "camera", site);
    }
    if not options.sun.is_placed() {
        scene.around.sun.direction = Sun.{}.direction;
        scene.lose(1, "sun", site);
    }
    if let .some(sky) := &options.sky and not sky.is_placed() {
        scene.sky = .none;
        scene.lose(1, "sky", site);
    }
    return scene;
};

/// Where the bodies that bend plants stand, seen from above: the box around them and the largest radius, so a plant far
/// from every one of them is known to be touched by none without asking each.
const Disturbed := struct {
    low: f32x2;
    high: f32x2;
    reach: f32;
};

/// Farther than any place of a scene, so a box that starts there is inside out until a body widens it.
const WORLD_FAR: f32 = 1.0e30;

/// No body: every sphere is clear of the box.
const Disturbed.none := fn() -> Disturbed {
    return .{ low = .{ WORLD_FAR, WORLD_FAR }, high = .{ -WORLD_FAR, -WORLD_FAR }, reach = 0.0 };
};

/// The bodies that may touch a plant of this sphere: all of them, or none where the sphere is clear of the box around
/// them.
const Scene.disturbers_near := fn(scene: *Scene, center: f32x3, radius: f32) -> Slice(*Disturber) {
    let disturbed := &scene.disturbed;
    let reach := disturbed.reach + radius;
    let is_clear := center.x < disturbed.low.x - reach
        or center.x > disturbed.high.x + reach
        or center.z < disturbed.low.y - reach
        or center.z > disturbed.high.y + reach;
    if is_clear {
        return .{};
    }
    return scene.disturbers[..];
};

/// How many each list of a scene held at its end, which the renderer keeps so that the next scene is given room at
/// once and its lists never grow while they fill.
pub const Sizes := struct {
    items: u64 = 0;
    looks: u64 = 0;
    vertices: u64 = 0;
    copies: u64 = 0;
    poses: u64 = 0;
    bones: u64 = 0;
    plants: u64 = 0;
    patches: u64 = 0;
    disturbers: u64 = 0;
    pools: u64 = 0;
    volumes: u64 = 0;
    lamps: u64 = 0;
};

pub const Scene.sizes := fn(scene: *Scene) -> Sizes {
    return .{
        items = scene.items.items.count,
        looks = scene.looks.items.count,
        vertices = scene.vertices.items.count,
        copies = scene.copies.items.count,
        poses = scene.poses.items.count,
        bones = scene.bones.items.count,
        plants = scene.plants.items.count,
        patches = scene.patches.items.count,
        disturbers = scene.disturbers.items.count,
        pools = scene.pools.items.count,
        volumes = scene.volumes.items.count,
        lamps = scene.lamps.items.count,
    };
};

/// What the next scene is given room for: the sizes of this one, or where it was smaller than what came before, that
/// less an eighth, so a size that falls is followed slowly.
pub const Sizes.merge := fn(kept: Sizes, ended: Sizes) -> Sizes {
    return .{
        items = size_kept(kept.items, ended.items),
        looks = size_kept(kept.looks, ended.looks),
        vertices = size_kept(kept.vertices, ended.vertices),
        copies = size_kept(kept.copies, ended.copies),
        poses = size_kept(kept.poses, ended.poses),
        bones = size_kept(kept.bones, ended.bones),
        plants = size_kept(kept.plants, ended.plants),
        patches = size_kept(kept.patches, ended.patches),
        disturbers = size_kept(kept.disturbers, ended.disturbers),
        pools = size_kept(kept.pools, ended.pools),
        volumes = size_kept(kept.volumes, ended.volumes),
        lamps = size_kept(kept.lamps, ended.lamps),
    };
};

const size_kept := fn(kept: u64, ended: u64) -> u64 {
    return math.max(ended, kept - kept / 8);
};

/// Room for `sizes` and an eighth more in each list, in one growth each. A list the arena has no room for stays as it
/// is and grows as it is filled, where the arena says if it cannot.
pub const Scene.reserve := fn(scene: *mut Scene, sizes: *Sizes) {
    _ = scene.items.reserve(size_padded(sizes.items));
    _ = scene.looks.reserve(size_padded(sizes.looks));
    _ = scene.vertices.reserve(size_padded(sizes.vertices));
    _ = scene.copies.reserve(size_padded(sizes.copies));
    _ = scene.poses.reserve(size_padded(sizes.poses));
    _ = scene.bones.reserve(size_padded(sizes.bones));
    _ = scene.plants.reserve(size_padded(sizes.plants));
    _ = scene.patches.reserve(size_padded(sizes.patches));
    _ = scene.disturbers.reserve(size_padded(sizes.disturbers));
    _ = scene.pools.reserve(size_padded(sizes.pools));
    _ = scene.volumes.reserve(size_padded(sizes.volumes));
    _ = scene.lamps.reserve(size_padded(sizes.lamps));
};

const size_padded := fn(count: u64) -> u64 {
    return count + count / 8;
};

/// A pass past the last there is room for cannot come, since cascades are as many at most.
const Scene.frustum_add := fn(scene: *mut Scene, frustum: Frustum) {
    if scene.frustums.push(frustum) is .error(_) {
        unreachable;
    }
};

// WHAT IS SEEN

/// Where a sphere would be drawn, without drawing it.
pub const Scene.sight := fn(scene: *Scene, sphere: Sphere, casts: b8 = true) -> Sight {
    let mut seen: Passes = .{};
    let mut outside: ?Plane = .none;
    let passes := if casts { scene.frustums.count } else { 1 };
    for pass in 0 .. passes {
        if scene.frustums[pass].sees(sphere.center, sphere.radius) {
            seen.add(convert.truncate(u32, pass));
        } else if pass == 0 {
            // Only the camera's plane is told, and only of what it does not see.
            outside = scene.frustums[pass].rejecting(sphere.center, sphere.radius);
        }
    }
    let mut is_hidden := false;
    if seen.has(0) {
        if let .some(occlusion) := scene.occlusion {
            is_hidden = occlusion.hides(sphere.center, sphere.radius);
            if is_hidden {
                seen.remove(0);
            }
        }
    }
    if not seen.is_empty() {
        return .seen(seen);
    }
    return if is_hidden { .hidden } else { .outside(outside.or(.near)) };
};

/// Counts things that are left out for a number that is none.
pub const Scene.lose := fn(scene: *mut Scene, count: u32, name: String, site: meta.Location) {
    scene.statistics.dropped += count;
    for thing in &scene.lost {
        if thing.site == site and thing.name == name {
            return;
        }
    }
    // The first few are enough to find the fault by.
    _ = scene.lost.push(.{ name, site });
};

/// Whether something can stand there. If not it is lost.
const Scene.has_place := fn(scene: *mut Scene, placed: *math.Transform, name: String, site: meta.Location) -> b8 {
    if meshes.is_placed(placed) {
        return true;
    }
    scene.lose(1, name, site);
    return false;
};

/// Those of many things that have a place, so one that has none takes no other with it. The same list where all do.
const Scene.placed_of := fn(scene: *mut Scene, things: Slice(*$T), name: String, site: meta.Location) -> Slice(*T) {
    let mut lost: u32 = 0;
    for thing in things {
        if not thing.is_placed() {
            lost += 1;
        }
    }
    if lost == 0 {
        return things;
    }
    scene.lose(lost, name, site);
    let mut kept := list.DynamicArray(T).create(scene.memory);
    for thing in things {
        if thing.is_placed() and not scene.keep(kept.push(*thing)) {
            break;
        }
    }
    return kept[..];
};

/// The passes that see it, and nothing where none does, which is counted and in measuring builds listed.
const Scene.see := fn(scene: *mut Scene, sphere: Sphere, casts: b8, name: String, site: meta.Location) -> ?Passes {
    // Every plane lets a NaN through, and in the order by distance it would leave the others in any order.
    if not math.is_finite(sphere.center) or math.is_nan(sphere.radius) {
        scene.lose(1, name, site);
        return .none;
    }
    let sight := scene.sight(sphere, casts);
    if let .seen(passes) := sight {
        return .some(passes);
    }
    if sight is .hidden {
        scene.statistics.occluded += 1;
    } else {
        scene.statistics.culled += 1;
    }
    if live.IS_MEASURING {
        _ = scene.keep(scene.unseen.push(.{ sphere, sight, site }));
    }
    return .none;
};

/// False, and counted, where memory was refused.
const Scene.keep := fn(scene: *mut Scene, kept: Result(void, arena.OutOfMemory)) -> b8 {
    if kept is .error(_) {
        scene.statistics.dropped += 1;
        return false;
    }
    return true;
};

/// The row of a look, the last one's again where it is the same, as it is for most.
pub const Scene.look_row := fn(scene: *mut Scene, look: *Look) -> ?u32 {
    let mut row := scene.looks.items.count;
    while row > 0 limit iterations 16 {
        row -= 1;
        if scene.looks[row].is_same(look) {
            return .some(convert.truncate(u32, row));
        }
        // A scene has a handful of looks; one that has hundreds repeats a few rows rather than searching them all.
        if scene.looks.items.count - row >= 16 {
            break;
        }
    }
    return if scene.keep(scene.looks.push(*look)) {
        .some(convert.truncate(u32, scene.looks.items.count - 1))
    } else {
        .none
    };
};

const Scene.item_add := fn(
    scene: *mut Scene,
    body: Body,
    look: *Look,
    is_translucent: b8,
    sphere: Sphere,
    seen: Passes,
    site: meta.Location,
) {
    let .some(row) := scene.look_row(look) else {
        return;
    };
    if scene.keep(scene.items.push(.{ body, look = row, sphere, is_translucent, seen, site })) {
        scene.statistics.items += 1;
    }
};

const lets_through := fn(color: f32x4, look: *Look) -> b8 {
    return switch look.blend {
        case .alpha: { color.w < 1.0 or look.material.refraction > 0.0 };
        case .additive: { true };
        case .cutout: { false };
    };
};

/// What lets light through where it adds light casts nothing.
const throws_shade := fn(look: *Look) -> b8 {
    return look.casts and look.blend != .additive and look.depth == .tested;
};

// TRIANGLES MADE THIS FRAME

/// Everything `build` appends is one thing, culled whole. A function of `render3d.shape` or the program's own.
pub const Scene.triangles := fn(
    scene: *mut Scene,
    sphere: Sphere,
    paint: Paint,
    $build: fn(out: *mut shape.Vertices) -> shape.Built,
    texture: ?gpu.Texture = .none,
    site: meta.Location = meta.caller(),
) {
    let .some(seen) := scene.see(sphere, throws_shade(&paint.look), "triangles", site) else {
        return;
    };
    let first := scene.vertices.items.count;
    if not scene.keep(build(&mut scene.vertices)) {
        scene.vertices.truncate(first);
        return;
    }
    let run: Run = .{
        first = convert.truncate(u32, first),
        count = convert.truncate(u32, scene.vertices.items.count - first),
    };
    if run.count > 0 {
        let clear := lets_through(paint.color, &paint.look);
        scene.item_add(.triangles(.{ run, texture }), &paint.look, clear, sphere, seen, site);
    }
};

const sphere_of := fn(corners: Slice(*f32x3)) -> Sphere {
    let mut center: f32x3 = .{ 0, 0, 0 };
    for corner in corners {
        center += *corner;
    }
    center = center / convert.exact(f32, corners.count);
    let mut radius: f32 = 0.0;
    for corner in corners {
        radius = math.max(radius, math.distance(*corner, center));
    }
    return .{ center, radius };
};

/// Seen from the side `a`, `b`, `c` run counterclockwise on.
pub const Scene.triangle := fn(
    scene: *mut Scene,
    a: f32x3,
    b: f32x3,
    c: f32x3,
    paint: Paint = .{},
    site: meta.Location = meta.caller(),
) {
    scene.record("3d_triangle", (a, b, c, paint.color), &paint.look);
    let corners: f32x3[3] = .{ a, b, c };
    let color := paint.color;
    scene.triangles(
        sphere_of(corners[..]),
        paint,
        fn[a, b, c, color](out: *mut shape.Vertices) -> shape.Built { return shape.triangle(out, a, b, c, color); },
        .none,
        site,
    );
};

pub const Scene.quad := fn(
    scene: *mut Scene,
    a: f32x3,
    b: f32x3,
    c: f32x3,
    d: f32x3,
    paint: Paint = .{},
    texture: ?gpu.Texture = .none,
    site: meta.Location = meta.caller(),
) {
    scene.record("3d_quad", (a, b, c, d, paint.color), &paint.look);
    let corners: f32x3[4] = .{ a, b, c, d };
    let color := paint.color;
    scene.triangles(
        sphere_of(corners[..]),
        paint,
        fn[a, b, c, d, color](out: *mut shape.Vertices) -> shape.Built {
            return shape.quad(out, a, b, c, d, color);
        },
        texture,
        site,
    );
};

/// Level, facing up.
pub const Scene.plane := fn(
    scene: *mut Scene,
    center: f32x3,
    size: f32x2,
    paint: Paint = .{},
    site: meta.Location = meta.caller(),
) {
    scene.record("3d_plane", (center, size, paint.color), &paint.look);
    let across: f32x3 = .{ size.x * 0.5, 0, 0 };
    let along: f32x3 = .{ 0, 0, size.y * 0.5 };
    let color := paint.color;
    scene.triangles(
        .{ center, radius = math.length(size) * 0.5 },
        paint,
        fn[center, across, along, color](out: *mut shape.Vertices) -> shape.Built {
            return shape.quad(
                out,
                center - across + along,
                center + across + along,
                center + across - along,
                center - across - along,
                color,
            );
        },
        .none,
        site,
    );
};

/// Its base at `from`, its tip at `to`.
pub const Scene.cone := fn(
    scene: *mut Scene,
    from: f32x3,
    to: f32x3,
    radius: f32,
    paint: Paint = .{},
    site: meta.Location = meta.caller(),
) {
    scene.record("3d_cone", (from, to, radius, paint.color), &paint.look);
    let half := math.distance(from, to) * 0.5;
    let color := paint.color;
    scene.triangles(
        .{ center = (from + to) * 0.5, radius = math.sqrt(half * half + radius * radius) },
        paint,
        fn[from, to, radius, color](out: *mut shape.Vertices) -> shape.Built {
            return shape.round(out, .{ from, to, radius_from = radius, radius_to = 0.0, color });
        },
        .none,
        site,
    );
};

pub const Billboard := struct {
    center: f32x3;
    size: f32x2 = .{ 1, 1 };
    /// In the plane of the view, in radians.
    rotation: f32 = 0.0;
    color: f32x4 = .{ 1, 1, 1, 1 };
};

const Billboard.is_placed := fn(billboard: *Billboard) -> b8 {
    return math.is_finite(billboard.center) and math.is_finite(billboard.size) and math.is_finite(billboard.rotation);
};

/// Pictures that face the camera, in runs that are culled and sorted whole.
pub const Scene.billboards := fn(
    scene: *mut Scene,
    given: Slice(*Billboard),
    texture: ?gpu.Texture = .none,
    look: Look = .{ casts = false },
    site: meta.Location = meta.caller(),
) {
    scene.record("3d_billboards", (convert.truncate(u32, given.count),), &look);
    if scene.is_recording() {
        for billboard in given {
            scene.record_values((billboard.center, billboard.size, billboard.rotation, billboard.color));
        }
    }
    let billboards := scene.placed_of(given, "billboard", site);
    let right := scene.view.basis.right;
    let up := scene.view.basis.up;
    let mut first: u64 = 0;
    while first < billboards.count limit iterations billboards.count {
        let run := billboards[first .. run_end(billboards, first, &look)];
        let mut low := run[0].center;
        let mut high := low;
        let mut reach: f32 = 0.0;
        for billboard in run {
            low = math.min(low, billboard.center);
            high = math.max(high, billboard.center);
            reach = math.max(reach, math.length(billboard.size) * 0.5);
        }
        scene.triangles(
            .{ center = (low + high) * 0.5, radius = math.length(high - low) * 0.5 + reach },
            .{ color = run[0].color, look },
            fn[run, right, up](out: *mut shape.Vertices) -> shape.Built {
                for billboard in run {
                    let cosine := math.cos(billboard.rotation);
                    let sine := math.sin(billboard.rotation);
                    let across := (right * cosine + up * sine) * (billboard.size.x * 0.5);
                    let above := (up * cosine - right * sine) * (billboard.size.y * 0.5);
                    let center := billboard.center;
                    shape.quad(
                        out,
                        center - across - above,
                        center + across - above,
                        center + across + above,
                        center - across + above,
                        billboard.color,
                    )!;
                }
                return .value;
            },
            texture,
            site,
        );
        first += run.count;
    }
};

/// Enough things a run to share one test, few enough that a run still culls.
const RUN_MAX: u64 = 64;

/// Where the run that starts at `first` ends: things of a run are all clear or all solid.
const run_end := fn(things: Slice(*$T), first: u64, look: *Look) -> u64 {
    let clear := lets_through(things[first].color, look);
    let mut end := first + 1;
    while end < things.count and end - first < RUN_MAX and lets_through(
        things[end].color,
        look,
    ) == clear limit iterations RUN_MAX {
        end += 1;
    }
    return end;
};

pub const Streak := struct {
    from: f32x3;
    to: f32x3;
    thickness: f32;
    color: f32x4 = .{ 1, 1, 1, 1 };
};

const Streak.is_placed := fn(streak: *Streak) -> b8 {
    return math.is_finite(streak.from) and math.is_finite(streak.to) and math.is_finite(streak.thickness);
};

/// Strips that turn their face to the camera: tracers, rain.
pub const Scene.streaks := fn(
    scene: *mut Scene,
    given: Slice(*Streak),
    look: Look = .{ casts = false },
    site: meta.Location = meta.caller(),
) {
    let eye := scene.view.camera.position;
    scene.record("3d_streaks", (eye, convert.truncate(u32, given.count)), &look);
    if scene.is_recording() {
        for streak in given {
            scene.record_values((streak.from, streak.to, streak.thickness, streak.color));
        }
    }
    let streaks := scene.placed_of(given, "streak", site);
    let mut first: u64 = 0;
    while first < streaks.count limit iterations streaks.count {
        let run := streaks[first .. run_end(streaks, first, &look)];
        let mut low := run[0].from;
        let mut high := low;
        let mut thickest: f32 = 0.0;
        for streak in run {
            low = math.min(low, math.min(streak.from, streak.to));
            high = math.max(high, math.max(streak.from, streak.to));
            thickest = math.max(thickest, streak.thickness);
        }
        scene.triangles(
            .{ center = (low + high) * 0.5, radius = math.length(high - low) * 0.5 + thickest },
            .{ color = run[0].color, look },
            fn[run, eye](out: *mut shape.Vertices) -> shape.Built {
                for streak in run {
                    shape.streak(out, eye, streak.from, streak.to, streak.thickness, streak.color)!;
                }
                return .value;
            },
            .none,
            site,
        );
        first += run.count;
    }
};

/// A picture laid over the ground. Draw it any time; it lies over everything solid.
pub const Scene.decal := fn(
    scene: *mut Scene,
    drapes: *mut decals.Drapes,
    decal: *decals.Decal,
    probe: decals.Probe,
    look: Look = .{ casts = false },
    site: meta.Location = meta.caller(),
) {
    let sphere: Sphere = .{ center = decal.center, radius = math.length(decal.size) * 0.5 };
    if not math.is_finite(sphere.radius) or not math.is_finite(decal.rotation) {
        scene.lose(1, "decal", site);
        return;
    }
    let .some(seen) := scene.see(sphere, false, "decal", site) else {
        return;
    };
    let first := scene.vertices.items.count;
    if not scene.keep(drapes.lay(&mut scene.vertices, decal, probe)) {
        scene.vertices.truncate(first);
        return;
    }
    let run: Run = .{
        first = convert.truncate(u32, first),
        count = convert.truncate(u32, scene.vertices.items.count - first),
    };
    scene.item_add(.decal(.{ run, texture = decal.texture }), &look, true, sphere, seen, site);
};

// COPIES OF MESHES

pub const Placed := struct {
    transform: math.Transform = .{};
    tint: f32x4 = .{ 1, 1, 1, 1 };
};

const Placed.is_placed := fn(copy: *Placed) -> b8 {
    return meshes.is_placed(&copy.transform);
};

/// One copy of a mesh.
pub const Scene.mesh := fn(
    scene: *mut Scene,
    mesh: MeshHandle,
    placed: math.Transform = .{},
    paint: Paint = .{},
    site: meta.Location = meta.caller(),
)
requires scene.mesh_pool.get(mesh).kind == .solid
{
    let name := scene.mesh_pool.get(mesh).name;
    scene.record("3d_mesh", (name, placed.position, placed.scale, placed.rotation.lanes, paint.color), &paint.look);
    scene.copy_add(mesh, placed, paint, site);
};

const Scene.copy_add := fn(
    scene: *mut Scene,
    mesh: MeshHandle,
    placed: math.Transform,
    paint: Paint,
    site: meta.Location,
) {
    let entry := scene.mesh_pool.get(mesh);
    if not scene.has_place(&placed, entry.name, site) {
        return;
    }
    let sphere := entry.bounds.sphere(&placed);
    let .some(seen) := scene.see(sphere, throws_shade(&paint.look), entry.name, site) else {
        return;
    };
    let first := convert.truncate(u32, scene.copies.items.count);
    if scene.keep(scene.copies.push(.{ model = placed.to_matrix(), tint = paint.color })) {
        let clear := lets_through(paint.color, &paint.look);
        let run: Run = .{ first, count = 1 };
        scene.item_add(.copies(.{ mesh, run }), &paint.look, clear, sphere, seen, site);
    }
};

/// Many copies, seen or not as one, for a fence or a patch of rocks. A whole map of them is better given in patches.
pub const Scene.meshes := fn(
    scene: *mut Scene,
    mesh: MeshHandle,
    given: Slice(*Placed),
    look: Look = .{},
    site: meta.Location = meta.caller(),
)
requires scene.mesh_pool.get(mesh).kind == .solid
{
    let entry := scene.mesh_pool.get(mesh);
    scene.record("3d_mesh_instances", (entry.name, convert.truncate(u32, given.count)), &look);
    if scene.is_recording() {
        for copy in given {
            let placed := &copy.transform;
            scene.record_values((placed.position, placed.scale, placed.rotation.lanes, copy.tint));
        }
    }
    let copies := scene.placed_of(given, entry.name, site);
    if copies.count == 0 {
        return;
    }
    let sphere := sphere_around(&entry.bounds, copies, 0.0);
    let .some(seen) := scene.see(sphere, throws_shade(&look), entry.name, site) else {
        return;
    };
    let .some(run) := scene.rows_add(copies) else {
        return;
    };
    let mut clear := false;
    for copy in copies {
        clear = clear or lets_through(copy.tint, &look);
    }
    scene.item_add(.copies(.{ mesh, run }), &look, clear, sphere, seen, site);
};

const Scene.rows_add := fn(scene: *mut Scene, copies: Slice(*Placed)) -> ?Run {
    let first := scene.copies.items.count;
    if not scene.keep(scene.copies.reserve(first + copies.count)) {
        return .none;
    }
    for copy in copies {
        if not scene.keep(scene.copies.push(.{ model = copy.transform.to_matrix(), tint = copy.tint })) {
            scene.copies.truncate(first);
            return .none;
        }
    }
    return .some(.{ first = convert.truncate(u32, first), count = convert.truncate(u32, copies.count) });
};

/// Around every copy, padded by how far each may be moved past its rest.
const sphere_around := fn(bounds: *Bounds, copies: Slice(*Placed), reach: f32) -> Sphere {
    let first := bounds.sphere(&copies[0].transform);
    let mut low := first.center;
    let mut high := first.center;
    let mut radius := first.radius;
    for copy in copies {
        let sphere := bounds.sphere(&copy.transform);
        low = math.min(low, sphere.center);
        high = math.max(high, sphere.center);
        radius = math.max(radius, sphere.radius);
    }
    return .{ center = (low + high) * 0.5, radius = math.length(high - low) * 0.5 + radius + reach };
};

/// `size` is the whole box's.
pub const Scene.cube := fn(
    scene: *mut Scene,
    center: f32x3,
    size: f32x3 = .{ 1, 1, 1 },
    rotation: math.Quaternion = math.Quaternion.identity,
    paint: Paint = .{},
    site: meta.Location = meta.caller(),
) {
    scene.record("3d_cube", (center, size, rotation.lanes, paint.color), &paint.look);
    scene.copy_add(scene.solids.cube, .{ position = center, rotation, scale = size }, paint, site);
};

/// The box's twelve edges.
pub const Scene.cube_outline := fn(
    scene: *mut Scene,
    center: f32x3,
    size: f32x3 = .{ 1, 1, 1 },
    rotation: math.Quaternion = math.Quaternion.identity,
    thickness: f32 = 0.02,
    paint: Paint = .{},
    site: meta.Location = meta.caller(),
) {
    scene.record("3d_cube_outline", (center, size, rotation.lanes, thickness, paint.color), &paint.look);
    let placed: math.Transform = .{ position = center, rotation, scale = size };
    if not scene.has_place(&placed, "cube outline", site) {
        return;
    }
    for axis in 0 .. 3 {
        for corner in u64.(0) .. 4 {
            let mut from: f32x3 = .{ -0.5, -0.5, -0.5 };
            from[(axis + 1) % 3] = if (corner & 1) == 0 { -0.5 } else { 0.5 };
            from[(axis + 2) % 3] = if (corner & 2) == 0 { -0.5 } else { 0.5 };
            let mut to := from;
            to[axis] = 0.5;
            scene.line_add(placed.point(from), placed.point(to), thickness, paint, site);
        }
    }
};

pub const Scene.sphere := fn(
    scene: *mut Scene,
    center: f32x3,
    radius: f32,
    paint: Paint = .{},
    site: meta.Location = meta.caller(),
) {
    scene.record("3d_sphere", (center, radius, paint.color), &paint.look);
    scene.sphere_add(center, radius, paint, site);
};

const Scene.sphere_add := fn(scene: *mut Scene, center: f32x3, radius: f32, paint: Paint, site: meta.Location) {
    // Not `radius > 0.0`, which would hide a NaN that `copy_add` counts.
    if not (radius <= 0.0) {
        scene.copy_add(scene.solids.sphere, .{ position = center, scale = .{ radius, radius, radius } }, paint, site);
    }
};

/// Between two points, a solid of height 1 stretched along y and as wide as told.
const Scene.stretched_add := fn(
    scene: *mut Scene,
    mesh: MeshHandle,
    from: f32x3,
    to: f32x3,
    width: f32,
    paint: Paint,
    site: meta.Location,
) {
    let axis := to - from;
    let length := math.length(axis);
    if not math.is_finite(length) or not math.is_finite(width) {
        scene.lose(1, scene.mesh_pool.get(mesh).name, site);
        return;
    }
    if length <= 0.0 or width <= 0.0 {
        return;
    }
    let rotation := math.Quaternion.between(.{ 0, 1, 0 }, axis / length);
    let placed: math.Transform = .{ position = (from + to) * 0.5, rotation, scale = .{ width, length, width } };
    scene.copy_add(mesh, placed, paint, site);
};

pub const Scene.cylinder := fn(
    scene: *mut Scene,
    from: f32x3,
    to: f32x3,
    radius: f32,
    paint: Paint = .{},
    site: meta.Location = meta.caller(),
) {
    scene.record("3d_cylinder", (from, to, radius, paint.color), &paint.look);
    scene.stretched_add(scene.solids.cylinder, from, to, radius, paint, site);
};

/// A cylinder that ends in half spheres: a limb without seams.
pub const Scene.capsule := fn(
    scene: *mut Scene,
    from: f32x3,
    to: f32x3,
    radius: f32,
    paint: Paint = .{},
    site: meta.Location = meta.caller(),
) {
    scene.record("3d_capsule", (from, to, radius, paint.color), &paint.look);
    scene.stretched_add(scene.solids.tube, from, to, radius, paint, site);
    scene.sphere_add(from, radius, paint, site);
    scene.sphere_add(to, radius, paint, site);
};

/// A limb that narrows, as `steps` capsules that each reach `overlap` of a step back over the last, or joints pinch.
pub const Scene.capsule_tapered := fn(
    scene: *mut Scene,
    from: f32x3,
    to: f32x3,
    radius_from: f32,
    radius_to: f32,
    steps: u32 = 6,
    overlap: f32 = 0.5,
    paint: Paint = .{},
    site: meta.Location = meta.caller(),
)
requires steps > 0 and overlap >= 0.0
{
    let count := convert.exact(f32, steps);
    for step in 0 .. steps {
        let at := convert.exact(f32, step);
        scene.capsule(
            math.lerp(from, to, math.max((at - overlap) / count, 0.0)),
            math.lerp(from, to, (at + 1.0) / count),
            math.lerp(radius_from, radius_to, (at + 0.5) / count),
            paint,
            site,
        );
    }
};

/// As a square rod, `thickness` in world units.
pub const Scene.line := fn(
    scene: *mut Scene,
    from: f32x3,
    to: f32x3,
    thickness: f32 = 0.02,
    paint: Paint = .{},
    site: meta.Location = meta.caller(),
) {
    scene.record("3d_line", (from, to, thickness, paint.color), &paint.look);
    scene.line_add(from, to, thickness, paint, site);
};

const Scene.line_add := fn(
    scene: *mut Scene,
    from: f32x3,
    to: f32x3,
    thickness: f32,
    paint: Paint,
    site: meta.Location,
) {
    scene.stretched_add(scene.solids.cube, from, to, thickness, paint, site);
};

/// Lines on the ground, `half` cells out from the origin each way.
pub const Scene.grid := fn(
    scene: *mut Scene,
    half: u32,
    cell: f32 = 1.0,
    paint: Paint = .{},
    site: meta.Location = meta.caller(),
)
requires cell > 0.0
{
    scene.record("3d_grid", (half, cell, paint.color), &paint.look);
    let extent := convert.exact(f32, half) * cell;
    if not math.is_finite(extent) {
        scene.lose(1, scene.mesh_pool.get(scene.solids.cube).name, site);
        return;
    }
    if extent <= 0.0 {
        return;
    }
    // One item for all the lines, each a square rod of the width `cell * 0.02`, so the grid costs one test of its sphere.
    let reach := cell * 0.01;
    let color := paint.color;
    scene.triangles(
        .{ center = .{ 0, 0, 0 }, radius = math.length(f32x3.{ extent, reach, extent }) },
        paint,
        fn[extent, reach, half, cell, color](out: *mut shape.Vertices) -> shape.Built {
            for number in 0 ..= half * 2 {
                let offset := convert.exact(f32, number) * cell - extent;
                shape.box(out, .{ offset, 0, 0 }, .{ reach, reach, extent }, color)!;
                shape.box(out, .{ 0, 0, offset }, .{ extent, reach, reach }, color)!;
            }
            return .value;
        },
        .none,
        site,
    );
};

/// A mesh on a skeleton, `palette` its bones from their rest into the model's space. One of fewer bones than the mesh
/// has is left out and counted as dropped, since its vertices would follow the bones of the next.
pub const Scene.skinned := fn(
    scene: *mut Scene,
    mesh: MeshHandle,
    palette: Slice(*f32x4x4),
    model: f32x4x4 = f32x4x4.identity,
    paint: Paint = .{},
    site: meta.Location = meta.caller(),
)
requires scene.mesh_pool.get(mesh).kind == .skinned
{
    let entry := scene.mesh_pool.get(mesh);
    if palette.count < u64.(entry.bones) {
        scene.statistics.dropped += 1;
        return;
    }
    let .some(sphere) := skinned_sphere(palette, model, entry.bounds) else {
        return;
    };
    let .some(seen) := scene.see(sphere, throws_shade(&paint.look), entry.name, site) else {
        return;
    };
    let first := scene.bones.items.count;
    if not scene.keep(scene.bones.reserve(first + palette.count)) {
        return;
    }
    for bone in palette {
        if not scene.keep(scene.bones.push(model * *bone)) {
            scene.bones.truncate(first);
            return;
        }
    }
    let pose := convert.truncate(u32, scene.poses.items.count);
    if scene.keep(scene.poses.push(.{ tint = paint.color, first_bone = convert.truncate(u32, first) })) {
        let clear := lets_through(paint.color, &paint.look);
        scene.item_add(.skinned(.{ mesh, pose }), &paint.look, clear, sphere, seen, site);
    }
};

// WHAT THE WIND AND THE WATER MOVE

/// Bends the plants given after it away from a body.
pub const Scene.disturb := fn(scene: *mut Scene, disturber: Disturber, site: meta.Location = meta.caller()) {
    if not math.is_finite(f32x4.{ disturber.position, disturber.radius }) or not math.is_finite(disturber.strength) {
        scene.lose(1, "disturber", site);
        return;
    }
    if scene.keep(scene.disturbers.push(disturber)) {
        let disturbed := &mut scene.disturbed;
        disturbed.low = math.min(disturbed.low, disturber.position.xz);
        disturbed.high = math.max(disturbed.high, disturber.position.xz);
        disturbed.reach = math.max(disturbed.reach, disturber.radius);
    }
};

/// The blades of a patch of grass that stay as they are, uploaded once: `Renderer.patch_create` makes it and
/// `Renderer.patch_free` gives it back, and `Scene.grass_patch` draws it.
pub const RetainedPatch := struct {
    mesh: MeshHandle;
    /// A row of `Copy` for each blade.
    buffer: gpu.Buffer;
    count: u32;
    /// The lowest and the highest place of a blade.
    low: f32x3;
    high: f32x3;
    /// Around every blade, before the wind and the bodies that push it.
    sphere: Sphere;
};

/// What `Renderer.patch_create` uploads: the blades that have a place as rows, where they lie, and the ones left out.
pub const PatchRows := struct {
    rows: Slice(*mut Copy);
    low: f32x3;
    high: f32x3;
    sphere: Sphere;
};

/// In `memory`, which holds them until they are uploaded. `.none` where no blade has a place.
pub const patch_rows := fn(
    memory: *mut arena.Arena,
    bounds: *Bounds,
    given: Slice(*Placed),
) -> Result(?PatchRows, arena.OutOfMemory) {
    let kept := memory.push_uninitialized(Placed, given.count)!;
    let mut count: u64 = 0;
    for blade in given {
        if blade.is_placed() {
            kept[count] = *blade;
            count += 1;
        }
    }
    if count == 0 {
        return .value(.none);
    }
    let blades := kept[0 .. count];
    let rows := memory.push_uninitialized(Copy, count)!;
    let mut low := blades[0].transform.position;
    let mut high := low;
    for index in 0 .. count {
        let blade := &blades[index];
        rows[index] = .{ model = blade.transform.to_matrix(), tint = blade.tint };
        low = math.min(low, blade.transform.position);
        high = math.max(high, blade.transform.position);
    }
    return .value(.some(.{ rows, low, high, sphere = sphere_around(bounds, blades, 0.0) }));
};

/// A mesh with its root at y = 0 and in its vertices' alpha how far each gives, 0 at the trunk.
pub const Scene.plant := fn(
    scene: *mut Scene,
    mesh: MeshHandle,
    placed: math.Transform,
    sway: PlantSway = .{},
    paint: Paint = .{},
    site: meta.Location = meta.caller(),
)
requires scene.mesh_pool.get(mesh).kind == .solid
{
    let entry := scene.mesh_pool.get(mesh);
    if not scene.has_place(&placed, entry.name, site) {
        return;
    }
    let bounds := &entry.bounds;
    let mut sphere := bounds.sphere(&placed);
    let mut wind: f32x3 = .{ 0, 0, 0 };
    if let .some(air) := &scene.air {
        sphere.radius += sway.reach(air.wind);
    }
    sphere.radius += sway.pushed(scene.disturbers_near(sphere.center, sphere.radius), sphere.center, sphere.radius);
    let .some(seen) := scene.see(sphere, throws_shade(&paint.look), entry.name, site) else {
        return;
    };
    if let .some(air) := &scene.air {
        wind = air.sample(placed.position);
    }
    let mut plant := Plant.create(&sway, placed.to_matrix(), paint.color, bounds.high.y, wind);
    plant.disturb(scene.disturbers_near(sphere.center, sphere.radius), sphere.center, sphere.radius);
    let first := convert.truncate(u32, scene.plants.items.count);
    if scene.keep(scene.plants.push(plant)) {
        let clear := lets_through(paint.color, &paint.look);
        let run: Run = .{ first, count = 1 };
        scene.item_add(.plants(.{ mesh, run }), &paint.look, clear, sphere, seen, site);
    }
};

/// A patch of blades in one draw, each at its own place in the wind. It casts nothing. Blades that stay where they are
/// are better uploaded once, `Renderer.patch_create`, and drawn by `grass_patch`.
pub const Scene.grass := fn(
    scene: *mut Scene,
    mesh: MeshHandle,
    given: Slice(*Placed),
    sway: PlantSway = .{},
    paint: Paint = .{},
    site: meta.Location = meta.caller(),
)
requires scene.mesh_pool.get(mesh).kind == .solid
{
    let entry := scene.mesh_pool.get(mesh);
    let blades := scene.placed_of(given, entry.name, site);
    if blades.count == 0 {
        return;
    }
    let bounds := &entry.bounds;
    let mut low := blades[0].transform.position;
    let mut high := low;
    for blade in blades {
        low = math.min(low, blade.transform.position);
        high = math.max(high, blade.transform.position);
    }
    let reach := if let .some(air) := &scene.air { sway.reach(air.wind) } else { 0.0 };
    let sphere := sphere_around(bounds, blades, reach);
    let .some(planted) := scene.blades_plant(mesh, sphere, low, high, &sway, &paint, site) else {
        return;
    };
    let .some(run) := scene.rows_add(blades) else {
        return;
    };
    let body: Body = .blades(.{ mesh, run, patch = planted.patch, kept = .none });
    scene.item_add(body, &paint.look, false, planted.sphere, planted.seen, site);
};

/// The blades of a `RetainedPatch`, which cost one test of the patch's sphere and one draw, however many there are.
pub const Scene.grass_patch := fn(
    scene: *mut Scene,
    patch: *RetainedPatch,
    sway: PlantSway = .{},
    paint: Paint = .{},
    site: meta.Location = meta.caller(),
) {
    let reach := if let .some(air) := &scene.air { sway.reach(air.wind) } else { 0.0 };
    let mut sphere := patch.sphere;
    sphere.radius += reach;
    let .some(planted) := scene.blades_plant(patch.mesh, sphere, patch.low, patch.high, &sway, &paint, site) else {
        return;
    };
    let run: Run = .{ first = 0, count = patch.count };
    let body: Body = .blades(.{ mesh = patch.mesh, run, patch = planted.patch, kept = .some(patch.buffer) });
    scene.item_add(body, &paint.look, false, planted.sphere, planted.seen, site);
};

/// What `blades_plant` made of a patch.
const Planted := struct {
    /// The sphere with the bodies that push the blades counted in.
    sphere: Sphere;
    seen: Passes;
    /// Row of `Scene.patches`.
    patch: u32;
};

/// What a patch of blades shares: the passes that see it, its plant and the wind over it. `.none` where it is seen by
/// none or memory was refused.
const Scene.blades_plant := fn(
    scene: *mut Scene,
    mesh: MeshHandle,
    reached: Sphere,
    low: f32x3,
    high: f32x3,
    sway: *PlantSway,
    paint: *Paint,
    site: meta.Location,
) -> ?Planted {
    let entry := scene.mesh_pool.get(mesh);
    let mut sphere := reached;
    sphere.radius += sway.pushed(scene.disturbers_near(sphere.center, sphere.radius), sphere.center, sphere.radius);
    let .some(seen) := scene.see(sphere, false, entry.name, site) else {
        return .none;
    };
    let mut plant := Plant.create(sway, f32x4x4.identity, paint.color, entry.bounds.high.y, .{ 0, 0, 0 });
    plant.disturb(scene.disturbers_near(sphere.center, sphere.radius), sphere.center, sphere.radius);
    let row := convert.truncate(u32, scene.plants.items.count);
    if not scene.keep(scene.plants.push(plant)) {
        return .none;
    }
    let patch := if let .some(air) := &scene.air {
        Patch.create(air, low, high, row)
    } else {
        Patch.{ low = low.xz, high = high.xz, winds = .{}, plant = row, seconds = 0.0 }
    };
    let number := convert.truncate(u32, scene.patches.items.count);
    if not scene.keep(scene.patches.push(patch)) {
        return .none;
    }
    return .some(.{ sphere, seen, patch = number });
};

/// Neither casts a shadow nor takes one. It shows the scene behind it, its sky and its depth only where the camera draws
/// into a texture; on the screen itself it is `Water.opacity` clear.
pub const Scene.water := fn(
    scene: *mut Scene,
    mesh: MeshHandle,
    placed: math.Transform,
    water: Water = .{},
    material: Material = .{ highlight = 1.0, rim = 0.0 },
    site: meta.Location = meta.caller(),
)
// Again what `field.Waves` asks for, since a field may have been set since and a check that fails in a shader only drops
// the pixel. A NaN fails as well.
requires scene.mesh_pool.get(mesh).kind == .solid
    and water.waves.amplitude >= 0.0
    and water.waves.frequency > 0.0
    and water.waves.speed >= 0.0
    and water.waves.choppiness >= 0.0
    and water.waves.choppiness <= 1.0
{
    let entry := scene.mesh_pool.get(mesh);
    if not scene.has_place(&placed, entry.name, site) {
        return;
    }
    let mut sphere := entry.bounds.sphere(&placed);
    sphere.radius += water.reach();
    let .some(seen) := scene.see(sphere, false, entry.name, site) else {
        return;
    };
    let number := convert.truncate(u32, scene.pools.items.count);
    if scene.keep(scene.pools.push(.{ mesh, placed, water })) {
        scene.item_add(.water(number), &Look.{ material, casts = false }, true, sphere, seen, site);
    }
};

/// Coloured air. `volume.colors` has to live until the scene is drawn.
pub const Scene.volume := fn(scene: *mut Scene, volume: Volume, site: meta.Location = meta.caller()) {
    let sphere: Sphere = .{ center = volume.origin + volume.size * 0.5, radius = math.length(volume.size) * 0.5 };
    let .some(seen) := scene.see(sphere, false, "volume", site) else {
        return;
    };
    let number := convert.truncate(u32, scene.volumes.items.count);
    if scene.keep(scene.volumes.push(volume)) {
        scene.item_add(.volume(number), &Look.{ casts = false }, true, sphere, seen, site);
    }
};

/// Lights everything in the scene, whether given before it or after. One that is not `Lamp.is_placed` is left out and
/// counted as dropped.
pub const Scene.lamp := fn(scene: *mut Scene, lamp: Lamp, site: meta.Location = meta.caller()) {
    if not lamp.is_placed() {
        scene.lose(1, "lamp", site);
        return;
    }
    if scene.lamps.items.count >= convert.exact(u64, LIGHTS_MAX) {
        scene.statistics.dropped += 1;
        return;
    }
    _ = scene.keep(scene.lamps.push(lamp));
};

/// Light from every glowing part of a mesh drawn at `placed`.
pub const Scene.mesh_lamps := fn(
    scene: *mut Scene,
    mesh: MeshHandle,
    placed: math.Transform,
    tint: f32x3 = .{ 1, 1, 1 },
    site: meta.Location = meta.caller(),
) {
    let entry := scene.mesh_pool.get(mesh);
    if not scene.has_place(&placed, entry.name, site) {
        return;
    }
    for part in entry.runs() {
        if let .some(lamp) := part.lamp(placed, tint) {
            scene.lamp(lamp, site);
        }
    }
};

// THE FRAME'S HASH: the calls and their arguments under the C engine's names and in its order, taken before anything is
// culled. What is no call here any more, a look that changes, is folded in as the call it was.

const Scene.record_begin := fn(scene: *mut Scene) {
    let camera := scene.view.camera;
    switch camera.lens {
        case .perspective(field_of_view): {
            scene.call("3d_begin", (camera.position, camera.target, camera.up, field_of_view, camera.near, camera.far));
        };
        case .orthographic(height): {
            let seen := (camera.position, camera.target, camera.up, height, camera.near, camera.far);
            scene.call("3d_begin_orthographic", seen);
        };
    }
    let sun := &scene.around.sun;
    let zero: f32x3 = .{ 0, 0, 0 };
    let sky := sun.sky.or(zero);
    let bounce := sun.ground.or(zero);
    scene.call(
        "3d_light_set",
        (
            sun.direction,
            f32x4.{ sun.color, 1 },
            sun.ambient,
            sun.intensity,
            zero,
            f32x4.{ sky, 1 },
            f32x4.{ bounce, 1 },
        ),
    );
    let fog := &scene.around.fog;
    if fog.density > 0.0 {
        let color := fog.color;
        let state := state_hash(
            .{ color.x, color.y, color.z, 1.0, fog.density, fog.falloff, fog.base, fog.sun, fog.aerial },
        );
        scene.call("3d_fog_set", (state,));
    }
};

const Scene.call := fn(scene: *mut Scene, name: String, values: $T) {
    if let .some(device) := scene.device {
        device.record.call(name);
        scene.record_values(values);
    }
};

const Scene.record_values := fn(scene: *mut Scene, values: $T) {
    if let .some(device) := scene.device {
        unroll for part in meta.fields(T) {
            device.record.write(meta.field_get(values, part));
        }
    }
};

/// Whether the device hashes the calls, which nothing is built for otherwise.
const Scene.is_recording := fn(scene: *Scene) -> b8 {
    let .some(device) := scene.device else {
        return false;
    };
    return device.record.is_running;
};

/// A draw, after whatever its look changes against the draw before it.
const Scene.record := fn(scene: *mut Scene, name: String, values: $T, look: *Look) {
    if not scene.is_recording() {
        // The look is still the last one given, for a recording that begins before the next call.
        scene.recorded = *look;
        return;
    }
    let last := scene.recorded;
    scene.recorded = *look;
    if not last.is_same(look) {
        let worn := &look.material;
        let state := state_hash(
            .{ worn.highlight, worn.softness, worn.rim, worn.refraction, worn.blur, worn.glow, worn.edge },
        );
        scene.call("3d_material_set", (state,));
        if last.blend != look.blend {
            scene.call("3d_blend_set", (s32.(meta.enum_value(look.blend)),));
        }
        if last.depth != look.depth {
            scene.call("3d_depth_set", (s32.(meta.enum_value(look.depth)),));
        }
        if last.casts != look.casts {
            scene.call("3d_shadow_cast_set", (look.casts,));
        }
    }
    scene.call(name, values);
};

/// The C engine's hash of a struct: its fields one by one, each folded into the hash of those before it.
const state_hash := fn(fields: f32[$count]) -> u64 {
    const KEY: (u64, u64) = (0x6E79616E67696E65, 0x73696D756C617465);
    let mut folded: u64 = 0;
    for value in &fields {
        let pair: u64[2] = .{ folded, hash.wyhash(meta.bytes(value)) };
        folded = hash.siphash(meta.bytes(&pair), KEY);
    }
    return folded;
};
