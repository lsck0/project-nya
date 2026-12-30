//! A frame as data: the passes a scene is drawn in and every draw of each, worked out before the GPU is asked for
//! anything. It needs no device, so a test reads what a frame would draw, and a program changes it before it is drawn.
//!
//! ```nya
//! let mut prepared := frame.prepare(&mut scene)!;
//! if let .some(far) := prepared.pass("shadow 2") { far.is_on = false; } // leave one out
//! prepared.passes.push(prepared.own("scan", scan))!;                       // add one's own
//! ```
scope frame;

const .{ arena, convert, list, map, math, meta, slice } := scope "std";
const engine_gpu := scope "engine/gpu";
const light := scope "engine/render3d/light";
const .{ Material, Shading } := scope "engine/render3d/shading";
const .{ Passes } := scope "engine/render3d/cull";
const .{ Blend, Depth, Item, Look, MeshHandle, PASSES_MAX, Program, Run, Scene } := scope "engine/render3d/scene";

/// The vertices of a draw and what moves them.
pub const Source := enum u8 {
    triangles;
    copies;
    skinned;
    plants;
    blades;
    water;
    volume;
    sky;
};

/// What colours its pixels.
pub const Finish := enum u8 {
    plain;
    textured;
    cutout;
    decal;
    /// Bends the scene behind it, which has to have been copied by then.
    glass;
    /// `Water`, `Volume` and the sky bring their own.
    own;
};

/// All that a pipeline depends on.
pub const Recipe := struct {
    source: Source;
    finish: Finish;
    blend: Blend = .alpha;
    depth: Depth = .tested;
    /// Whether what is behind shows through.
    is_translucent: b8 = false;
    is_shadow: b8 = false;
    /// A volume the eye is in, `Volume.is_entered`.
    is_inside: b8 = false;
    /// The program's own shader, `.none` for the renderer's.
    program: ?ProgramKey = .none;
};

/// Which program it is. The line tells two of one name apart, and the name two that one line makes. Not the shaders'
/// key, which a hot patch changes while the pipeline stays.
pub const ProgramKey := struct {
    name: String;
    site: meta.Location;
};

/// One draw.
pub const Step := struct {
    recipe: Recipe;
    /// Row of `Frame.shadings`.
    look: u32;
    texture: ?engine_gpu.Texture = .none;
    program: ?*Program = .none;
    mesh: ?MeshHandle = .none;
    /// Of `Frame.indices` for `triangles`, else of the mesh's vertices.
    vertices: Run;
    /// Of `Frame.rows`: which copies, poses, plants or blades. Unused by the rest.
    rows: Run = .{ first = 0, count = 1 };
    /// The patch, the pool or the volume.
    number: u32 = 0;
    /// The rows of the copies where a patch of blades keeps them on the GPU, `RetainedPatch`. `.none` for those of
    /// `Frame.rows`' own stream.
    copies: ?engine_gpu.Buffer = .none;
    /// Things of the scene in it.
    items: u32 = 1;
    /// The line that gave the first of them, which `gpu.Frame.draws` shows.
    site: meta.Location;
};

pub const Kind := union {
    /// Into the map of this cascade.
    shadow: u32;
    camera;
    /// The program's: called in its turn with the frame to draw into. It leaves the target as it found it.
    own: fn(frame: *mut engine_gpu.Frame, scene: *Scene);
};

pub const Pass := struct {
    name: String;
    kind: Kind;
    is_on: b8 = true;
    steps: list.DynamicArray(Step);
    /// Things of the scene it draws.
    items: u32 = 0;
};

pub const Frame := struct {
    scene: *mut Scene;
    passes: list.DynamicArray(Pass);
    /// Into `scene.vertices`: each pass its own, so what it does not see is not drawn.
    indices: list.DynamicArray(u32);
    rows: list.DynamicArray(u32);
    /// A row for each look of the scene.
    shadings: list.DynamicArray(Shading);
    lamps: light.Grid;
    /// Whether some step needs the scene behind it, or the sky mirrored.
    needs_scene: b8 = false;
    needs_mirror: b8 = false;
};

/// A pass of the program's, to be put among the others.
pub const Frame.own := fn(frame: *Frame, name: String, draw: fn(frame: *mut engine_gpu.Frame, scene: *Scene)) -> Pass {
    return .{ name, kind = .own(draw), steps = list.DynamicArray(Step).create(frame.scene.memory) };
};

pub const Frame.pass := fn(frame: *mut Frame, name: String) -> ?*mut Pass {
    for pass in &mut frame.passes {
        if pass.name == name {
            return .some(pass);
        }
    }
    return .none;
};

/// Everything solid, grouped; what lies on it; what lets through, the farthest first; what lies over all.
const Stage := enum u8 {
    solid;
    decal;
    sky;
    clear;
    overlay;
};

/// Decals and gizmos lie over each other as they were given.
const Stage.keeps_order := fn(stage: Stage) -> b8 {
    return stage == .decal or stage == .overlay;
};

/// One item, or one part of a mesh, in the order it is to be drawn in.
const Entry := struct {
    stage: Stage;
    /// From the eye; 0 where the order does not ask for it.
    distance: f32;
    /// Groups what can share a draw: source, finish, look and texture.
    group: u64;
    mesh: u32;
    /// As they were given.
    order: u32;
    part: u32;
    look: u32;
    texture: ?engine_gpu.Texture;
    /// The passes that draw its item.
    seen: Passes;
};

const Entry.is_before := fn(left: *Entry, right: *Entry) -> b8 {
    if left.stage != right.stage {
        return meta.enum_value(left.stage) < meta.enum_value(right.stage);
    }
    if left.stage.keeps_order() {
        return if left.order != right.order { left.order < right.order } else { left.part < right.part };
    }
    if left.distance != right.distance {
        return left.distance > right.distance;
    }
    if left.group != right.group {
        return left.group < right.group;
    }
    if left.mesh != right.mesh {
        return left.mesh < right.mesh;
    }
    return if left.order != right.order { left.order < right.order } else { left.part < right.part };
};

const Textures := map.Map(engine_gpu.Texture, u32);

/// What the passes take from the items, counted while the entries are made.
const Totals := struct {
    /// Items each pass draws.
    items: u32[PASSES_MAX] = .{ 0, 0, 0, 0 };
    /// Vertex numbers and rows over all passes, which the lists are given room for.
    indices: u64 = 0;
    rows: u64 = 0;
};

/// The passes an entry list is made for.
const Span := struct {
    first: u32;
    end: u32;
    is_shadow: b8;
};

/// Works the frame out. Everything lies in the scene's arena.
///
/// 1. The camera's entries and the shadows' entries are made and sorted once each, however many cascades there are.
/// 2. The lists are given room for all the passes will add.
/// 3. Each pass takes its own entries from them in order, and its steps are made.
/// 4. A row of shading is made for each look, the last of which a part's own material may have added.
@trace("render3d.prepare")
pub const prepare := fn(scene: *mut Scene) -> Result(Frame, arena.OutOfMemory) {
    let memory := scene.memory;
    let lamps := light.Grid.create(memory, scene.lamps[..])!;
    let mut frame: Frame = .{
        scene,
        passes = list.DynamicArray(Pass).create(memory),
        indices = list.DynamicArray(u32).create(memory),
        rows = list.DynamicArray(u32).create(memory),
        shadings = list.DynamicArray(Shading).create(memory),
        lamps,
    };
    let mut textures := Textures.create(.{ memory = .some(memory), hashing = .fast });
    let mut totals: Totals = .{};
    let camera := frame.entries_make(.{ first = 0, end = 1, is_shadow = false }, &mut textures, &mut totals)!;
    let cascades := convert.truncate(u32, scene.cascades.count);
    let mut shadows := list.DynamicArray(Entry).create(memory);
    if cascades > 0 {
        shadows = frame.entries_make(.{ first = 1, end = 1 + cascades, is_shadow = true }, &mut textures, &mut totals)!;
    }
    frame.passes.reserve(u64.(cascades) + 1)!;
    frame.indices.reserve(totals.indices)!;
    frame.rows.reserve(totals.rows)!;
    const NAMES: String[3] = .{ "shadow 0", "shadow 1", "shadow 2" };
    for cascade in 0 .. scene.cascades.count {
        let kind: Kind = .shadow(convert.truncate(u32, cascade));
        let number := convert.truncate(u32, cascade) + 1;
        frame.pass_add(NAMES[cascade], kind, number, &shadows, totals.items[number])!;
    }
    frame.pass_add("scene", .camera, 0, &camera, totals.items[0])!;
    // Last, since a part's own material may have added looks.
    let shading := Shading.create(&scene.around, scene.view.camera.position, &frame.lamps, scene.cascades.view());
    frame.shadings.reserve(scene.looks.items.count)!;
    for look in &scene.looks {
        frame.shadings.push(shading.with(&look.material))!;
    }
    return .value(frame);
};

/// The entries of every item that one of the passes in `span` draws, in the order they are drawn in.
const Frame.entries_make := fn(
    frame: *mut Frame,
    span: Span,
    textures: *mut Textures,
    totals: *mut Totals,
) -> Result(list.DynamicArray(Entry), arena.OutOfMemory) {
    let scene := frame.scene;
    let mut entries := list.DynamicArray(Entry).create(scene.memory);
    for order in 0 .. scene.items.items.count {
        let item := &scene.items[order];
        let mut passes_seen: u64 = 0;
        for pass in span.first .. span.end {
            if item.seen.has(pass) {
                totals.items[pass] += 1;
                passes_seen += 1;
            }
        }
        if passes_seen == 0 {
            continue;
        }
        totals.add_runs(item, passes_seen);
        frame.entries_add(&mut entries, convert.truncate(u32, order), span.is_shadow, textures)!;
    }
    if not span.is_shadow and scene.sky is .some(_) {
        let sky: Entry = .{
            stage = .sky,
            distance = 0.0,
            group = 0,
            mesh = 0,
            order = 0,
            part = 0,
            look = 0,
            texture = .none,
            seen = Passes.camera,
        };
        entries.push(sky)!;
    }
    slice.sort_unstable_by(entries[..], Entry.is_before);
    return .value(entries);
};

/// What `passes_seen` passes will take from the item's run: its vertex numbers or its rows.
const Totals.add_runs := fn(totals: *mut Totals, item: *Item, passes_seen: u64) {
    switch item.body {
        case .triangles(body): { totals.indices += u64.(body.run.count) * passes_seen; };
        case .decal(body): { totals.indices += u64.(body.run.count) * passes_seen; };
        case .copies(body): { totals.rows += u64.(body.run.count) * passes_seen; };
        case .plants(body): { totals.rows += u64.(body.run.count) * passes_seen; };
        case .blades(body): { totals.rows += u64.(body.run.count) * passes_seen; };
        case .skinned(_): { totals.rows += passes_seen; };
        case _: {};
    }
};

/// The steps of one pass, out of `entries` which are in order already: the ones its items are drawn in.
const Frame.pass_add := fn(
    frame: *mut Frame,
    name: String,
    kind: Kind,
    number: u32,
    entries: *list.DynamicArray(Entry),
    items: u32,
) -> Result(void, arena.OutOfMemory) {
    let scene := frame.scene;
    let is_shadow := number > 0;
    let mut pass: Pass = .{ name, kind, steps = list.DynamicArray(Step).create(scene.memory), items };
    let mut previous: ?Entry = .none;
    for position in 0 .. entries.items.count {
        let entry := &entries.items[position];
        if not entry.seen.has(number) {
            continue;
        }
        frame.step_add(&mut pass, entry, previous, is_shadow)!;
        previous = .some(*entry);
    }
    frame.passes.push(pass)!;
    return .value;
};

/// An entry for the item, or one for each part of its mesh.
const Frame.entries_add := fn(
    frame: *mut Frame,
    entries: *mut list.DynamicArray(Entry),
    order: u32,
    is_shadow: b8,
    textures: *mut Textures,
) -> Result(void, arena.OutOfMemory) {
    let scene := frame.scene;
    let item := &scene.items[order];
    let item_look := &scene.looks[item.look];
    let distance := if item.is_translucent and item_look.depth == .tested {
        distance_of(scene, item)
    } else {
        0.0
    };
    let mut entry: Entry = .{
        stage = switch item.body {
            case .decal(_): { .decal };
            case _: {
                if item_look.depth == .overlay { .overlay } else if item.is_translucent { .clear } else { .solid }
            };
        },
        distance,
        group = 0,
        mesh = 0,
        order,
        part = 0,
        look = item.look,
        texture = .none,
        seen = item.seen,
    };
    let keeps_order := entry.stage.keeps_order();
    let source := u64.(meta.enum_value(source_of(item)));
    let mesh := switch item.body {
        case .copies(body): { .some(body.mesh) };
        case .skinned(body): { .some(body.mesh) };
        case .plants(body): { .some(body.mesh) };
        case .blades(body): { .some(body.mesh) };
        case .triangles(body): {
            entry.texture = body.texture;
            ?MeshHandle.none
        };
        case .decal(body): {
            entry.texture = .some(body.texture);
            ?MeshHandle.none
        };
        case .water(_): { ?MeshHandle.none };
        case .volume(_): { ?MeshHandle.none };
    };
    let .some(drawn) := mesh else {
        entry.group = group_of(source, &mut entry, keeps_order, is_shadow, textures)!;
        entries.push(entry)!;
        return .value;
    };
    entry.mesh = drawn.slot;
    let parts := scene.mesh_pool.get(drawn).runs();
    for part in 0 .. parts.count {
        entry.part = convert.truncate(u32, part);
        entry.texture = parts[part].texture;
        entry.look = item.look;
        if let .some(material) := parts[part].material {
            // The row may be a new look, which moves the looks, so the look is read again here.
            entry.look = scene.look_row(&scene.looks[item.look].wearing(material)).or(item.look);
        }
        entry.group = group_of(source, &mut entry, keeps_order, is_shadow, textures)!;
        entries.push(entry)!;
    }
    return .value;
};

/// A part's own surface, under what the draw says of the rest.
const Look.wearing := fn(look: *Look, material: Material) -> Look {
    let mut worn := *look;
    worn.material = material;
    return worn;
};

const group_of := fn(
    source: u64,
    entry: *Entry,
    keeps_order: b8,
    is_shadow: b8,
    textures: *mut Textures,
) -> Result(u64, arena.OutOfMemory) {
    if keeps_order {
        return .value(0);
    }
    let mut texture: u64 = 0;
    if let .some(named) := entry.texture {
        let next := convert.truncate(u32, textures.count) + 1;
        let known := textures.get(named);
        if known is .none {
            _ = textures.put(named, next)!;
        }
        texture = u64.(known.or(next));
    }
    if is_shadow and entry.texture is .none {
        // A shadow has no material, only holes, so all looks share a draw.
        entry.look = 0;
    }
    return .value((source << 56) | (u64.(entry.look) << 28) | texture);
};

const distance_of := fn(scene: *Scene, item: *Item) -> f32 {
    let view := &scene.view;
    let offset := item.sphere.center - view.camera.position;
    return switch view.camera.lens {
        case .perspective(_): { math.length(offset) };
        // What is nearer under parallel rays is so along the view alone.
        case .orthographic(_): { math.dot(offset, view.basis.forward) };
    };
};

const source_of := fn(item: *Item) -> Source {
    return switch item.body {
        case .triangles(_): { .triangles };
        case .decal(_): { .triangles };
        case .copies(_): { .copies };
        case .skinned(_): { .skinned };
        case .plants(_): { .plants };
        case .blades(_): { .blades };
        case .water(_): { .water };
        case .volume(_): { .volume };
    };
};

const recipe_of := fn(item: *Item, look: *Look, texture: ?engine_gpu.Texture, is_shadow: b8) -> Recipe {
    let source := source_of(item);
    let is_cutout := look.blend == .cutout and texture is .some(_);
    let finish: Finish = switch item.body {
        case .decal(_): { .decal };
        case .water(_): { .own };
        case .volume(_): { .own };
        case _: {
            if is_cutout {
                .cutout
            } else if is_shadow {
                .plain
            } else if look.material.refraction > 0.0 {
                .glass
            } else if texture is .some(_) {
                .textured
            } else {
                .plain
            }
        };
    };
    if is_shadow {
        return .{ source, finish, is_shadow };
    }
    return .{
        source,
        finish,
        blend = look.blend,
        depth = look.depth,
        is_translucent = item.is_translucent,
        program = if let .some(own) := look.program { .some(.{ name = own.name, site = own.site }) } else { .none },
    };
};

/// Joins the draw before it where nothing but the vertices or the rows differ.
const Frame.step_add := fn(
    frame: *mut Frame,
    pass: *mut Pass,
    entry: *Entry,
    previous: ?Entry,
    is_shadow: b8,
) -> Result(void, arena.OutOfMemory) {
    let scene := frame.scene;
    if entry.stage == .sky {
        let recipe: Recipe = .{ source = .sky, finish = .own };
        pass.steps.push(.{ recipe, look = 0, vertices = .{ first = 0, count = 3 }, site = scene.site })!;
        return .value;
    }
    let item := &scene.items[entry.order];
    let look := &scene.looks[entry.look];
    let joins := if let .some(last) := &previous { entry.joins(last, scene) } else { false };
    if joins {
        let step := &mut pass.steps[pass.steps.items.count - 1];
        step.items += 1;
        switch item.body {
            case .triangles(body): { step.vertices.count += frame.indices_add(body.run)!.count; };
            case .decal(body): { step.vertices.count += frame.indices_add(body.run)!.count; };
            case .copies(body): { step.rows.count += frame.rows_add(body.run)!.count; };
            case .plants(body): { step.rows.count += frame.rows_add(body.run)!.count; };
            case .skinned(body): {
                step.rows.count += frame.rows_add(.{ first = body.pose, count = 1 })!.count;
            };
            case _: { unreachable; };
        }
        return .value;
    }
    let mut step: Step = .{
        recipe = recipe_of(item, look, entry.texture, is_shadow),
        look = entry.look,
        texture = entry.texture,
        program = look.program,
        vertices = .{ first = 0, count = 0 },
        site = item.site,
    };
    if step.recipe.finish == .glass {
        frame.needs_scene = true;
    }
    switch item.body {
        case .triangles(body): { step.vertices = frame.indices_add(body.run)!; };
        case .decal(body): { step.vertices = frame.indices_add(body.run)!; };
        case .copies(body): {
            step.mesh = .some(body.mesh);
            step.rows = frame.rows_add(body.run)!;
        };
        case .plants(body): {
            step.mesh = .some(body.mesh);
            step.rows = frame.rows_add(body.run)!;
        };
        case .skinned(body): {
            step.mesh = .some(body.mesh);
            step.rows = frame.rows_add(.{ first = body.pose, count = 1 })!;
        };
        case .blades(body): {
            step.mesh = .some(body.mesh);
            step.number = body.patch;
            step.copies = body.kept;
            step.rows = frame.rows_add(body.run)!;
        };
        case .water(number): {
            let pool := &scene.pools[number];
            step.mesh = .some(pool.mesh);
            step.number = number;
            step.vertices.count = scene.mesh_pool.get(pool.mesh).count;
            frame.needs_scene = frame.needs_scene or pool.water.refraction > 0.0 or pool.water.depth_foam > 0.0;
            frame.needs_mirror = frame.needs_mirror or (pool.water.reflection > 0.0 and scene.sky is .some(_));
        };
        case .volume(number): {
            step.number = number;
            step.vertices.count = 36;
            step.recipe.is_inside = scene.volumes[number].is_entered(&scene.view);
            frame.needs_scene = true;
        };
    }
    if step.vertices.count == 0 {
        if let .some(mesh) := step.mesh {
            let part := &scene.mesh_pool.get(mesh).runs()[entry.part];
            step.vertices = .{ first = part.first, count = part.count };
        }
    }
    pass.steps.push(step)!;
    return .value;
};

const Entry.joins := fn(entry: *Entry, last: *Entry, scene: *Scene) -> b8 {
    if entry.stage != last.stage or entry.look != last.look or entry.texture != last.texture {
        return false;
    }
    let source := source_of(&scene.items[entry.order]);
    if source != source_of(&scene.items[last.order]) {
        return false;
    }
    return switch source {
        case .triangles: { true };
        case .copies: { entry.mesh == last.mesh and entry.part == last.part };
        case .plants: { entry.mesh == last.mesh and entry.part == last.part };
        case .skinned: { entry.mesh == last.mesh and entry.part == last.part };
        case _: { false };
    };
};

const Frame.indices_add := fn(frame: *mut Frame, run: Run) -> Result(Run, arena.OutOfMemory) {
    let first := convert.truncate(u32, frame.indices.items.count);
    for vertex in run.first .. run.first + run.count {
        frame.indices.push(vertex)!;
    }
    return .value(.{ first, count = run.count });
};

const Frame.rows_add := fn(frame: *mut Frame, run: Run) -> Result(Run, arena.OutOfMemory) {
    let first := convert.truncate(u32, frame.rows.items.count);
    for row in run.first .. run.first + run.count {
        frame.rows.push(row)!;
    }
    return .value(.{ first, count = run.count });
};
