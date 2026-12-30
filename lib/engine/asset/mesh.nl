//! Models out of FBX files, through ufbx: triangles in runs of one material, the images on them, and where there is one
//! the skeleton with its clips, every space turned to metres with y up.
//!
//! ```nya
//! const HERO := asset.mesh("hero.fbx");
//! // Its images lie beside it instead of in it: a program that embeds its assets names them.
//! const CART := asset.mesh("cart.fbx", .{}, .{ asset.beside("cart.png"), asset.beside("wheel.png") });
//! ```
//!
//! ufbx is a C library, so no constant can be read from a model, R-077. What is checked while compiling is that the file
//! is there and is an FBX, and a loader thread reads the rest.
scope mesh;

const arena := scope "std/arena";
const asset := scope "engine/asset";
const convert := scope "std/convert";
const gpu := scope "engine/gpu";
const image := scope "engine/asset/image";
const iter := scope "std/iter";
const list := scope "std/list";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const slice := scope "std/slice";
const text := scope "std/text";
const ufbx := scope "ufbx";
const .{
    BONES_MAX,
    Bone,
    CLIP_SECONDS_MIN,
    Clip,
    Skeleton,
    WEIGHTS_PER_VERTEX,
    bone_id,
    clip_id,
} := scope "engine/skeleton";

/// How often a clip is sampled in a second, at the least: more than shows between two poses that are mixed.
const FRAME_RATE: f64 = 30.0;

/// A quarter of an hour, past which a clip is a broken file.
const CLIP_SECONDS_MAX: f64 = 900.0;

/// How deep the nodes of a file may nest, since a clip walks up from each bone.
const NODE_DEPTH_MAX: u32 = 256;

/// Under it a highlight is a point no pixel meets.
const SOFTNESS_MIN: f32 = 0.02;

/// Blender writes half of what its highlight shows.
const SPECULAR_SCALE: f32 = 2.0;

pub const Vertex := struct {
    position: f32x3;
    normal: f32x3 = .{ 0, 1, 0 };
    /// Over 1 it glows into the bloom.
    color: f32x4 = .{ 1, 1, 1, 1 };
    uv: f32x2 = .{ 0, 0 };
};

/// A vertex that up to four bones move. Both words hold four bytes, the first in the lowest: the bones' numbers, and
/// how much each moves it, 255 in all.
pub const SkinnedVertex := struct {
    position: f32x3;
    normal: f32x3 = .{ 0, 1, 0 };
    color: f32x4 = .{ 1, 1, 1, 1 };
    uv: f32x2 = .{ 0, 0 };
    bones: u32 = 0;
    weights: u32 = 255;
};

pub const Bounds := struct {
    low: f32x3;
    high: f32x3;
};

/// How a part takes light, as far as the file says.
pub const Style := struct {
    /// 0 is a mirror and 1 is chalk.
    softness: f32;
    highlight: f32;
    /// How much light it gives of its own.
    glow: f32;
};

/// A run of vertices with one material.
pub const Part := struct {
    first: u32;
    count: u32;
    /// In `Mesh.textures`.
    texture: ?u32 = .none;
    style: ?Style = .none;
    /// The middle of its vertices.
    center: f32x3 = .{ 0, 0, 0 };
    /// The material's own, which its vertices already carry.
    color: f32x4 = .{ 1, 1, 1, 1 };
};

pub const MeshOptions := struct {
    /// For the images on it.
    texture: image.TextureOptions = .{ has_levels = true, sampler = .{ address = .repeat } };
    /// Keeps the vertices in memory once the GPU has them, for collision, rays and tools.
    keeps_vertices: b8 = true;
};

pub const Mesh := struct {
    name: String;
    /// Three for each triangle. Edges are hard where two normals meet, so no two triangles share one.
    vertex_count: u32;
    /// Empty where `MeshOptions.keeps_vertices` says so.
    vertices: Slice(*Vertex);
    /// Of `SkinnedVertex` where there is a skeleton and else of `Vertex`. `.none` in a program without a `gpu.Device`.
    buffer: ?gpu.Buffer = .none;
    parts: Slice(*Part);
    textures: Slice(*mut image.Texture);
    bounds: Bounds;
    skeleton: ?Skeleton = .none;
    keeps_vertices: b8;
    /// Until `upload`.
    skinned: Slice(*SkinnedVertex) = .{};
};

pub const Mesh.Options := MeshOptions;
pub const Mesh.asset_name := "mesh";

pub const Mesh.Facts := struct {
    /// As the file names it, 7400 for FBX 7.4. 0 for a text file.
    version: u32;
};

const BINARY_MAGIC := "Kaydara FBX Binary  \x00\x1A\x00";
const VERSION_AT: u64 = 23;

pub const Mesh.check := fn(content: Slice(*u8), _: *MeshOptions) -> Result(Mesh.Facts, String) {
    if content.count >= VERSION_AT + 4 and content[0 .. VERSION_AT] == BINARY_MAGIC.bytes() {
        let version := u32.(content[VERSION_AT]) | (u32.(content[VERSION_AT + 1]) << 8)
            | (u32.(content[VERSION_AT + 2]) << 16) | (u32.(content[VERSION_AT + 3]) << 24);
        return .value(.{ version });
    }
    // The text form begins with a comment that names it, behind other comments at most.
    let head := content[0 .. math.min(content.count, 1024)];
    return if text.contains(head, "FBX".bytes()) and text.contains(head, ";".bytes()) {
        .value(.{ version = 0 })
    } else {
        .error("the file is no FBX model")
    };
};

// Reading ufbx.

/// The elements of one of ufbx's lists, a pointer and a count.
const items := fn(first: ?*mut $T, count: u64) -> Slice(*T) {
    return if let .some(start) := first { .{ start, count } } else { .{} };
};

/// The same for a list of pointers. ufbx leaves none of them null.
const pointers := fn(first: ?*mut ?*mut $T, count: u64) -> Slice(*(*T)) {
    return if let .some(start) := first { .{ start = meta.cast(*(*T), start), count } } else { .{} };
};

const words := fn(value: ufbx.ufbx_string, memory: *mut arena.Arena) -> Result(String, arena.OutOfMemory) {
    let .some(start) := value.data else {
        return .value("");
    };
    let bytes: Slice(*u8) = .{ start = meta.cast(*u8, start), count = value.length };
    // Out of ufbx's memory, which goes when the file was read.
    return .value(text.from_utf8_lossy(memory, memory.copy(bytes)!)!);
};

/// ufbx counts in `f64`.
const narrow := fn(value: f64) -> f32 {
    return convert.round_nearest(f32, value);
};

const vector := fn(value: ufbx.ufbx_vec3) -> f32x3 {
    return .{ narrow(value.x), narrow(value.y), narrow(value.z) };
};

const matrix := fn(value: ufbx.ufbx_matrix) -> f32x4x4 {
    return .{
        .{ vector(value.cols[0]), 0 },
        .{ vector(value.cols[1]), 0 },
        .{ vector(value.cols[2]), 0 },
        .{ vector(value.cols[3]), 1 },
    };
};

const transform := fn(value: ufbx.ufbx_matrix) -> math.Transform {
    let parts := ufbx.ufbx_matrix_to_transform(&value);
    let turned := parts.rotation;
    let lanes: f32x4 = .{ narrow(turned.x), narrow(turned.y), narrow(turned.z), narrow(turned.w) };
    return .{
        position = vector(parts.translation),
        // One in `f64` is not quite one in `f32`.
        rotation = math.Quaternion.{ lanes = math.normalize_or(lanes, .{ 0, 0, 0, 1 }) },
        scale = vector(parts.scale),
    };
};

const product := fn(left: ufbx.ufbx_matrix, right: ufbx.ufbx_matrix) -> ufbx.ufbx_matrix {
    return ufbx.ufbx_matrix_mul(&left, &right);
};

const inverse := fn(value: ufbx.ufbx_matrix) -> ufbx.ufbx_matrix {
    return ufbx.ufbx_matrix_invert(&value);
};

const skin_of := fn(source: *ufbx.ufbx_mesh) -> ?*ufbx.ufbx_skin_deformer {
    let skins := pointers(source.skin_deformers.data, source.skin_deformers.count);
    if skins.count == 0 or skins[0].clusters.count == 0 {
        return .none;
    }
    return .some(skins[0]);
};

const clusters_of := fn(skin: *ufbx.ufbx_skin_deformer) -> Slice(*(*ufbx.ufbx_skin_cluster)) {
    return pointers(skin.clusters.data, skin.clusters.count);
};

/// A skeleton and what ties the file's vertices to it.
const Rigging := struct {
    skeleton: Skeleton;
    skin: *ufbx.ufbx_skin_deformer;
    /// The node behind each bone, by which the skins of other meshes find it.
    nodes: (?*mut ufbx.ufbx_node)[BONES_MAX] = .{};
    /// From the skin's own space to the world as it was bound: y up and in metres, as the vertices are stored.
    bind: ufbx.ufbx_matrix;
};

/// `.none` for a file without a skin.
const rigging_read := fn(loading: *mut asset.Loading, scene: *ufbx.ufbx_scene) -> Result(?Rigging, asset.Failure) {
    let mut first: ?*ufbx.ufbx_skin_deformer = .none;
    for source in pointers(scene.meshes.data, scene.meshes.count) {
        if first is .none {
            first = skin_of(*source);
        }
    }
    let .some(skin) := first else {
        return .value(.none);
    };
    let clusters := clusters_of(skin);
    let order := clusters_order(clusters, scene, loading.staging)!;
    if clusters.count > BONES_MAX {
        log.warn(
            "a model has more bones than a skeleton holds, and loses the deepest",
            .{ model = loading.path, bones = clusters.count, held = BONES_MAX },
        );
    }
    let bone_count := math.min(clusters.count, BONES_MAX);
    // The same through every cluster.
    let bind := product(clusters[0].bind_to_world, clusters[0].geometry_to_bone);
    let bones := loading.memory.push_uninitialized(Bone, bone_count)!;
    let mut rigging: Rigging = .{ skeleton = .{ bones, clips = .{}, stamp = 0 }, skin, bind };
    for index in 0 .. bone_count {
        let cluster := clusters[order[index].cluster];
        rigging.nodes[index] = cluster.bone_node;
        let mut parent: ?u32 = .none;
        // Parents stand in front, so a kept bone's parent is kept too.
        for above in 0 .. index {
            if order[index].parent == .some(order[above].cluster) {
                parent = .some(convert.exact(u32, above));
            }
        }
        // The nodes would say where a bone stands under the armature and other nodes that are no bones, which nothing
        // here knows. Its matrices say it against its parent, and for a root against the world.
        let outer := if let .some(above) := parent {
            clusters[order[above].cluster].geometry_to_bone
        } else {
            bind
        };
        let name := if let .some(node) := cluster.bone_node { words(node.name, loading.memory)! } else { "bone" };
        bones[index] = .{
            name,
            id = bone_id(name),
            parent,
            inverse_bind = matrix(product(cluster.geometry_to_bone, inverse(bind))),
            rest = transform(product(outer, inverse(cluster.geometry_to_bone))),
        };
    }
    rigging.skeleton.stamp = Skeleton.stamp_of(bones);
    rigging.skeleton.clips = clips_read(loading, scene, &rigging)!;
    rigging.skeleton.is_clips_sorted = true;
    if let .some(reason) := rigging.skeleton.fault() {
        return .error(loading.malformed(reason));
    }
    return .value(.some(rigging));
};

const Placed := struct {
    cluster: u32;
    /// The cluster of the nearest node above that has one. Helpers and the armature have none.
    parent: ?u32 = .none;
    depth: u32 = 0;
};

/// The clusters with parents before children, as a pose is put together in one pass; a file lists them as the artist
/// made them. Those cut off at the end are then leaves.
const clusters_order := fn(
    clusters: Slice(*(*ufbx.ufbx_skin_cluster)),
    scene: *ufbx.ufbx_scene,
    memory: *mut arena.Arena,
) -> Result(Slice(*Placed), arena.OutOfMemory) {
    // The cluster of each node, so a file of many clusters deep in a chain costs one walk up for each.
    let of_nodes := memory.push_slice(?u32, scene.nodes.count)!;
    for (index, cluster) in clusters |> iter.enumerate() {
        if let .some(node) := cluster.bone_node and of_nodes[node.typed_id] is .none {
            of_nodes[node.typed_id] = .some(convert.exact(u32, index));
        }
    }
    let order := memory.push_uninitialized(Placed, clusters.count)!;
    let mut depth_max: u32 = 0;
    for (index, cluster) in clusters |> iter.enumerate() {
        let mut found: Placed = .{ cluster = convert.exact(u32, index) };
        let mut above := if let .some(node) := cluster.bone_node { node.parent } else { .none };
        while let .some(node) := above limit iterations NODE_DEPTH_MAX {
            if let .some(other) := of_nodes[node.typed_id] {
                if found.parent is .none {
                    found.parent = .some(other);
                }
                found.depth += 1;
            }
            above = node.parent;
        }
        depth_max = math.max(depth_max, found.depth);
        order[index] = found;
    }
    let sorted := memory.push_uninitialized(Placed, clusters.count)!;
    let mut count: u64 = 0;
    for depth in 0 ..= depth_max {
        for entry in order {
            if entry.depth == depth {
                sorted[count] = *entry;
                count += 1;
            }
        }
    }
    return .value(sorted);
};

/// Every animation of the file, sampled at even steps, so a moment is found by a multiplication and no search.
const clips_read := fn(
    loading: *mut asset.Loading,
    scene: *ufbx.ufbx_scene,
    rigging: *Rigging,
) -> Result(Slice(*Clip), asset.Failure) {
    let stacks := pointers(scene.anim_stacks.data, scene.anim_stacks.count);
    let bones := rigging.skeleton.bones;
    let clips := loading.memory.push_uninitialized(Clip, stacks.count)!;
    let mut worlds: Worlds = .{ known = loading.staging.push_slice(World, scene.nodes.count)! };
    let mut is_parent: b8[BONES_MAX] = .{};
    for bone in 0 .. bones.count {
        if let .some(parent) := bones[bone].parent {
            is_parent[parent] = true;
        }
    }
    for (index, stack) in stacks |> iter.enumerate() {
        let name := words(stack.name, loading.memory)!;
        let span := math.max(stack.time_end - stack.time_begin, 0.0);
        // A pose is often exported as one tick of the file's clock, which would go round millions of times a second.
        let seconds := if span < f64.(CLIP_SECONDS_MIN) { 0.0 } else { span };
        if not (seconds <= CLIP_SECONDS_MAX) {
            return .error(
                loading.unsupported(f"clip {name} lasts {seconds} seconds, and at most {CLIP_SECONDS_MAX} are read"),
            );
        }
        let frame_count := convert.round_nearest(u32, math.ceil(seconds * FRAME_RATE)) + 1;
        let rate := if seconds > 0.0 { convert.exact(f64, frame_count - 1) / seconds } else { FRAME_RATE };
        let frames := loading.memory.push_uninitialized(math.Transform, u64.(frame_count) * bones.count)!;
        for frame in 0 .. frame_count {
            worlds.moment += 1;
            let time := math.min(stack.time_begin + convert.exact(f64, frame) / rate, stack.time_end);
            // The world first and then each bone against its parent bone, which need not be its node's parent.
            let mut world := meta.zero(ufbx.ufbx_matrix[BONES_MAX]);
            let mut world_inverse := meta.zero(ufbx.ufbx_matrix[BONES_MAX]);
            for bone in 0 .. bones.count {
                world[bone] = worlds.at(stack.anim, rigging.nodes[bone], time);
            }
            // Each parent once, not once for each of its children.
            for bone in 0 .. bones.count {
                if is_parent[bone] {
                    world_inverse[bone] = inverse(world[bone]);
                }
            }
            for bone in 0 .. bones.count {
                let local := if let .some(parent) := bones[bone].parent {
                    product(world_inverse[parent], world[bone])
                } else {
                    world[bone]
                };
                frames[u64.(frame) * bones.count + bone] = transform(local);
            }
        }
        clips[index] = .{
            name,
            id = clip_id(name),
            seconds = narrow(seconds),
            frame_count,
            frame_rate = narrow(rate),
            frames,
        };
    }
    // In order of id, so that `Skeleton.clip` finds one by halving.
    slice.sort_by(clips, fn(left, right) u64.(left.id) < u64.(right.id), .some(loading.staging));
    return .value(clips);
};

const World := struct {
    matrix: ufbx.ufbx_matrix;
    /// The one of `Worlds` it holds for, 0 for none yet.
    moment: u32;
};

/// Where each node is at one moment, worked out once for all bones below it.
const Worlds := struct {
    known: Slice(*mut World);
    moment: u32 = 0;
};

const Worlds.at := fn(
    worlds: *mut Worlds,
    animation: ?*mut ufbx.ufbx_anim,
    node: ?*mut ufbx.ufbx_node,
    time: f64,
) -> ufbx.ufbx_matrix {
    let mut chain: list.Fixed(*mut ufbx.ufbx_node, NODE_DEPTH_MAX) = .{};
    let mut step := node;
    let mut world := ufbx.ufbx_identity_matrix;
    while let .some(at) := step limit iterations NODE_DEPTH_MAX {
        let known := &worlds.known[at.typed_id];
        if known.moment == worlds.moment {
            world = known.matrix;
            break;
        }
        // `scene_check` refused a deeper file.
        _ = chain.push(at);
        step = at.parent;
    }
    while let .some(at) := chain.pop() limit iterations NODE_DEPTH_MAX {
        let local := ufbx.ufbx_evaluate_transform(animation, at, time);
        world = product(world, ufbx.ufbx_transform_to_matrix(&local));
        worlds.known[at.typed_id] = .{ matrix = world, moment = worlds.moment };
    }
    return world;
};

/// What moves a vertex, packed as `SkinnedVertex` has it.
const Influence := struct {
    bones: u32 = 0;
    weights: u32 = 255;
};

/// One mesh of the file on its way into the model.
const Source := struct {
    mesh: *ufbx.ufbx_mesh;
    /// `.none` for a mesh that no bone moves.
    skin: ?*ufbx.ufbx_skin_deformer = .none;
    /// The skeleton's bone for each cluster of `skin`, `.none` for one that was cut off.
    cluster_bones: Slice(*?u8) = .{};
    /// Into the space the vertices are stored in.
    onto_world: ufbx.ufbx_matrix;
};

const skinned_source := fn(
    source: *ufbx.ufbx_mesh,
    skin: *ufbx.ufbx_skin_deformer,
    rigging: *Rigging,
    memory: *mut arena.Arena,
) -> Result(Source, arena.OutOfMemory) {
    let clusters := clusters_of(skin);
    let bones := memory.push_uninitialized(?u8, clusters.count)!;
    let mut onto_reference: ?ufbx.ufbx_matrix = if skin == rigging.skin {
        .some(ufbx.ufbx_identity_matrix)
    } else {
        .none
    };
    for (index, cluster) in clusters |> iter.enumerate() {
        bones[index] = .none;
        for bone in 0 .. rigging.skeleton.bones.count {
            if rigging.nodes[bone] != cluster.bone_node {
                continue;
            }
            bones[index] = .some(convert.exact(u8, bone));
            if onto_reference is .none {
                // A bone both skins have leads from this mesh's space into that of the skin the skeleton was read from.
                for shared in clusters_of(rigging.skin) {
                    if shared.bone_node == cluster.bone_node {
                        onto_reference = .some(product(inverse(shared.geometry_to_bone), cluster.geometry_to_bone));
                    }
                }
            }
            break;
        }
    }
    return .value(
        .{
            mesh = source,
            skin = .some(skin),
            cluster_bones = bones,
            onto_world = product(rigging.bind, onto_reference.or(ufbx.ufbx_identity_matrix)),
        },
    );
};

/// The four strongest, which ufbx lists first. A vertex nothing moves holds to the first bone; without a weight it would
/// fall to the origin.
const Source.influence := fn(source: *Source, corner: u32) -> Influence {
    let .some(skin) := source.skin else {
        return .{};
    };
    let numbers := items(source.mesh.vertex_indices.data, source.mesh.vertex_indices.count);
    let entries := items(skin.vertices.data, skin.vertices.count);
    let weights := items(skin.weights.data, skin.weights.count);
    if corner >= numbers.count or numbers[corner] >= entries.count {
        return .{};
    }
    let entry := &entries[numbers[corner]];
    let mut bones: u32[WEIGHTS_PER_VERTEX] = .{};
    let mut shares: f32[WEIGHTS_PER_VERTEX] = .{};
    let mut taken: u32 = 0;
    let mut total: f32 = 0.0;
    for index in 0 .. entry.num_weights {
        let at := u64.(entry.weight_begin) + index;
        if taken == WEIGHTS_PER_VERTEX or at >= weights.count {
            break;
        }
        let weight := &weights[at];
        let share := narrow(weight.weight);
        // The share of a bone that was cut off goes to the others of this vertex, and to no bone it never had.
        if weight.cluster_index < source.cluster_bones.count and share > 0.0
            and let .some(bone) := source.cluster_bones[weight.cluster_index]
            {
                bones[taken] = bone;
                shares[taken] = share;
                total += share;
                taken += 1;
            }
    }
    if not (total > 0.0 and math.is_finite(total)) {
        return .{};
    }
    let mut packed: Influence = .{ weights = 0 };
    let mut left: u32 = 255;
    // From the weakest, so what rounding leaves over goes to the strongest, where it does not show.
    for done in 0 .. taken {
        let place := taken - 1 - done;
        let rounded := convert.round_nearest(u32, shares[place] / total * 255.0);
        let part := if place == 0 { left } else { math.min(rounded, left) };
        left -= part;
        packed.bones |= bones[place] << (place * 8);
        packed.weights |= part << (place * 8);
    }
    return packed;
};

// Materials.

/// A material's number, or `otherwise` for one that is none, which would spread over all it lights.
const finite_or := fn(value: f32, otherwise: f32) -> f32 {
    return if math.is_finite(value) { value } else { otherwise };
};

const style_of := fn(material: *ufbx.ufbx_material) -> Style {
    let roughness := &material.pbr.roughness;
    let rough: f32 = if roughness.has_value { finite_or(narrow(roughness.value_real), 1.0) } else { 1.0 };
    let softness := math.clamp(rough, 0.0 ..= 1.0);
    let specular := finite_or(narrow(material.fbx.specular_factor.value_real), 0.0) * SPECULAR_SCALE;
    let emission := vector(material.fbx.emission_color.value_vec3);
    let strength := narrow(material.fbx.emission_factor.value_real);
    return .{
        softness = math.max(softness, SOFTNESS_MIN),
        highlight = math.clamp(specular, 0.0 ..= 1.0) * (1.0 - softness),
        glow = math.max(finite_or(strength * math.max(emission.x, math.max(emission.y, emission.z)), 0.0), 0.0),
    };
};

/// An image stands in place of the colour: Blender writes its grey beside every image, which would darken each by a
/// fifth.
const color_of := fn(material: *ufbx.ufbx_material, has_texture: b8) -> f32x4 {
    let factor := &material.fbx.diffuse_factor;
    let strength: f32 = if factor.has_value { narrow(factor.value_real) } else { 1.0 };
    let color: f32x3 = if has_texture { .{ 1, 1, 1 } } else { vector(material.fbx.diffuse_color.value_vec3) };
    let whole := color * strength;
    return if math.is_finite(whole) { .{ whole, 1 } } else { .{ 1, 1, 1, 1 } };
};

/// The images of a model, each read once however many materials name it.
const Pictures := struct {
    textures: list.DynamicArray(image.Texture);
    asked: list.DynamicArray(Asked);
};

const Asked := struct {
    /// The image in the file, by its address there, or empty.
    content: ?*u8;
    /// The image beside the file.
    path: String;
    /// `.none` for one that could not be read, which is told once.
    texture: ?u32;
};

const Pictures.asked_find := fn(pictures: *mut Pictures, content: ?*u8, path: String) -> ?*Asked {
    for asked in pictures.asked {
        if asked.content == content and (content is .some or asked.path == path) {
            return .some(asked);
        }
    }
    return .none;
};

const Pictures.find := fn(
    pictures: *mut Pictures,
    loading: *mut asset.Loading,
    named: *ufbx.ufbx_texture,
    options: *image.TextureOptions,
) -> Result(?u32, arena.OutOfMemory) {
    let has_content := named.content.size > 0;
    let content: ?*u8 = if has_content and let .some(start) := named.content.data {
        .some(meta.cast(*u8, start))
    } else {
        .none
    };
    // An image asked for before is found by the words as ufbx has them, before they are copied for the first time.
    let own_words := if named.relative_filename.length > 0 { named.relative_filename } else { named.filename };
    let raw: Slice(*u8) = if let .some(first) := own_words.data {
        .{ start = meta.cast(*u8, first), count = own_words.length }
    } else {
        .{}
    };
    if let .value(borrowed) := text.from_utf8(raw) and let .some(found) := pictures.asked_find(content, borrowed) {
        return .value(found.texture);
    }
    let relative := words(named.relative_filename, loading.memory)!;
    let path := if relative.count > 0 { relative } else { words(named.filename, loading.memory)! };
    if let .some(found) := pictures.asked_find(content, path) {
        return .value(found.texture);
    }
    let name := words(named.name, loading.memory)!;
    let read := if let .some(start) := content {
        image.read(loading, name, .{ start, count = named.content.size }, options)
    } else {
        picture_beside(loading, name, path, options)
    };
    let mut texture: ?u32 = .none;
    switch read {
        case .value(made): {
            texture = .some(convert.exact(u32, pictures.textures.items.count));
            pictures.textures.push(made)!;
        };
        case .error(.out_of_memory): { return .error(.{}); };
        case .error(reason): {
            log.warn(
                "an image of a model could not be read, and what wears it is drawn without",
                .{ model = loading.path, image = name, path, reason },
            );
        };
    }
    pictures.asked.push(.{ content, path, texture })!;
    return .value(texture);
};

const picture_beside := fn(
    loading: *mut asset.Loading,
    name: String,
    path: String,
    options: *image.TextureOptions,
) -> Result(image.Texture, asset.Failure) {
    if path.count == 0 {
        return .error(loading.malformed("the image is not in the file, and the file names none beside it"));
    }
    let content := loading.beside(loading, path)!;
    return image.read(loading, name, content, options);
};

// The model.

pub const Mesh.decode := fn(
    loading: *mut asset.Loading,
    options: *MeshOptions,
    _: ?*Mesh.Facts,
) -> Result(Mesh, asset.Failure) {
    // Exporters disagree about both. A face of any number of corners is cut into triangles below.
    let settings: ufbx.ufbx_load_opts = .{
        target_axes = ufbx.ufbx_axes_right_handed_y_up,
        target_unit_meters = 1.0,
        generate_missing_normals = true,
        // What the file packs may expand to no more than an asset may take.
        temp_allocator = .{ memory_limit = asset.ASSET_BYTES_MAX },
        result_allocator = .{ memory_limit = asset.ASSET_BYTES_MAX },
    };
    let mut refusal := meta.zero(ufbx.ufbx_error);
    let opened := ufbx.ufbx_load_memory(loading.bytes.start, loading.bytes.count, &settings, &mut refusal);
    let .some(scene) := opened else {
        return .error(loading.malformed(words(refusal.description, loading.staging)!));
    };
    defer ufbx.ufbx_free_scene(scene);
    let vertices_max := scene_check(loading, scene)!;

    let rigging := rigging_read(loading, scene)!;
    let mut model: Model = .{
        vertices = loading_vertices(loading, options.keeps_vertices).push_uninitialized(Vertex, vertices_max)!,
        influences = loading.staging.push_uninitialized(Influence, if rigging is .some { vertices_max } else { 0 })!,
        parts = .create(loading.memory),
        pictures = .{ textures = .create(loading.memory), asked = .create(loading.staging) },
        triangle = .{},
    };
    for held in pointers(scene.meshes.data, scene.meshes.count) {
        let source := *held;
        model.triangle = loading.staging.push_uninitialized(u32, source.max_face_triangles * 3)!;
        if let .some(ridden) := &rigging and let .some(skin) := skin_of(source) {
            // Its bones place it, wherever and however often its node stands.
            model.add(loading, options, &skinned_source(source, skin, ridden, loading.staging)!)!;
            continue;
        }
        let instances := pointers(source.instances.data, source.instances.count);
        if instances.count == 0 {
            model.add(loading, options, &.{ mesh = source, onto_world = ufbx.ufbx_identity_matrix })!;
        }
        for node in instances {
            model.add(loading, options, &.{ mesh = source, onto_world = node.geometry_to_world })!;
        }
    }
    if model.count == 0 {
        return .error(loading.malformed("the model has no triangles"));
    }
    if not model.is_finite {
        return .error(loading.malformed("a vertex of the model has a place, or one on its image, that is not finite"));
    }
    let vertices := model.vertices[..model.count];
    let mut mesh: Mesh = .{
        name = loading.path,
        vertex_count = convert.exact(u32, model.count),
        vertices,
        parts = model.parts.items,
        textures = model.pictures.textures.items,
        bounds = bounds_of(vertices),
        keeps_vertices = options.keeps_vertices,
    };
    if let .some(ridden) := &rigging {
        mesh.skeleton = .some(ridden.skeleton);
        mesh.skinned = model.skinned(loading.staging)!;
    }
    log.debug(
        "a model was read",
        .{
            model = loading.path,
            triangles = model.count / 3,
            parts = mesh.parts.count,
            textures = mesh.textures.count,
            bones = if let .some(ridden) := &rigging { ridden.skeleton.bones.count } else { 0 },
            clips = if let .some(ridden) := &rigging { ridden.skeleton.clips.count } else { 0 },
        },
    );
    return .value(mesh);
};

const loading_vertices := fn(loading: *mut asset.Loading, keeps: b8) -> *mut arena.Arena {
    return if keeps { loading.memory } else { loading.staging };
};

/// How many vertices the model may get, or why the file is refused.
const scene_check := fn(loading: *mut asset.Loading, scene: *ufbx.ufbx_scene) -> Result(u64, asset.Failure) {
    for node in pointers(scene.nodes.data, scene.nodes.count) {
        if node.node_depth >= NODE_DEPTH_MAX {
            return .error(loading.unsupported(f"the nodes of the model nest deeper than {NODE_DEPTH_MAX}"));
        }
    }
    let mut vertices: u64 = 0;
    for source in pointers(scene.meshes.data, scene.meshes.count) {
        vertices += source.num_triangles * 3 * math.max(source.instances.count, 1);
        // Here already, since the sum over a crafted file has no bound.
        if vertices > u32.maximum {
            return .error(loading.unsupported(f"the model has {vertices} vertices or more, and a draw counts fewer"));
        }
    }
    if vertices == 0 {
        return .error(loading.malformed("the model has no triangles"));
    }
    return .value(vertices);
};

const Model := struct {
    vertices: Slice(*mut Vertex);
    /// Beside the vertices, where there is a skeleton.
    influences: Slice(*mut Influence);
    count: u64 = 0;
    parts: list.DynamicArray(Part);
    pictures: Pictures;
    /// The corners of one face cut into triangles.
    triangle: Slice(*mut u32);
    is_finite: b8 = true;
};

/// A mesh once, one part for each of its materials.
const Model.add := fn(
    model: *mut Model,
    loading: *mut asset.Loading,
    options: *MeshOptions,
    source: *Source,
) -> Result(void, asset.Failure) {
    let mesh := source.mesh;
    let runs := items(mesh.material_parts.data, mesh.material_parts.count);
    let materials := pointers(mesh.materials.data, mesh.materials.count);
    // Once for the mesh, not for each of its faces.
    let onto_normals := ufbx.ufbx_matrix_for_normals(&source.onto_world);
    if runs.count == 0 {
        let first := model.count;
        for face in 0 .. mesh.faces.count {
            model.face_add(source, &onto_normals, convert.exact(u32, face), .{ 1, 1, 1, 1 });
        }
        model.part_add(first, .{ first = 0, count = 0 })!;
    }
    for (index, run) in runs |> iter.enumerate() {
        let mut part: Part = .{ first = 0, count = 0 };
        if index < materials.count {
            let material := materials[index];
            part.style = .some(style_of(material));
            // The second for exporters that write only the newer kind of material.
            let named := if material.fbx.diffuse_color.texture is .some {
                material.fbx.diffuse_color.texture
            } else {
                material.pbr.base_color.texture
            };
            if run.num_triangles > 0 and let .some(texture) := named {
                part.texture = model.pictures.find(loading, texture, &options.texture)!;
            }
            // After it, so a part whose image could not be read keeps its own colour.
            part.color = color_of(material, part.texture is .some);
        }
        let first := model.count;
        for face in items(run.face_indices.data, run.face_indices.count) {
            model.face_add(source, &onto_normals, *face, part.color);
        }
        model.part_add(first, part)!;
    }
};

/// An empty run would bind an image and draw nothing.
const Model.part_add := fn(model: *mut Model, first: u64, part: Part) -> Result(void, arena.OutOfMemory) {
    let count := model.count - first;
    if count == 0 {
        return;
    }
    let mut sum: f32x3 = .{ 0, 0, 0 };
    for vertex in model.vertices[first .. model.count] {
        sum += vertex.position;
    }
    let mut placed := part;
    placed.first = convert.exact(u32, first);
    placed.count = convert.exact(u32, count);
    placed.center = sum / convert.round_nearest(f32, count);
    model.parts.push(placed)!;
};

const Model.face_add := fn(
    model: *mut Model,
    source: *Source,
    onto_normals: *ufbx.ufbx_matrix,
    face: u32,
    color: f32x4,
) {
    let mesh := source.mesh;
    let faces := items(mesh.faces.data, mesh.faces.count);
    let triangles := ufbx.ufbx_triangulate_face(model.triangle.start, model.triangle.count, mesh, faces[face]);
    let positions := items(mesh.vertex_position.values.data, mesh.vertex_position.values.count);
    let normals := items(mesh.vertex_normal.values.data, mesh.vertex_normal.values.count);
    let uvs := items(mesh.vertex_uv.values.data, mesh.vertex_uv.values.count);
    for corner in model.triangle[0 .. u64.(triangles) * 3] {
        if model.count == model.vertices.count {
            return;
        }
        let position := attribute(positions, mesh.vertex_position.indices, *corner);
        let normal := attribute(normals, mesh.vertex_normal.indices, *corner);
        let mut uv: f32x2 = .{ 0, 0 };
        // Not every mesh has them. FBX counts from the lower edge.
        if mesh.vertex_uv.exists {
            let found := attribute(uvs, mesh.vertex_uv.indices, *corner);
            uv = .{ narrow(found.x), narrow(1.0 - found.y) };
        }
        // Stretched unevenly a normal loses its length.
        let turned := vector(ufbx.ufbx_transform_direction(onto_normals, normal));
        let placed := vector(ufbx.ufbx_transform_position(&source.onto_world, position));
        model.is_finite = model.is_finite and math.is_finite(placed) and math.is_finite(uv);
        model.vertices[model.count] = .{
            position = placed,
            normal = math.normalize_or(turned, .{ 0, 1, 0 }),
            color,
            uv,
        };
        if model.influences.count > 0 {
            model.influences[model.count] = source.influence(*corner);
        }
        model.count += 1;
    }
};

/// What ufbx's own inline functions do, which no archive holds.
const attribute := fn(values: Slice(*$T), numbers: ufbx.ufbx_uint32_list, corner: u32) -> T {
    return values[items(numbers.data, numbers.count)[corner]];
};

const Model.skinned := fn(model: *Model, memory: *mut arena.Arena) -> Result(Slice(*SkinnedVertex), arena.OutOfMemory) {
    let skinned := memory.push_uninitialized(SkinnedVertex, model.count)!;
    for index in 0 .. model.count {
        let vertex := &model.vertices[index];
        let influence := &model.influences[index];
        skinned[index] = .{
            position = vertex.position,
            normal = vertex.normal,
            color = vertex.color,
            uv = vertex.uv,
            bones = influence.bones,
            weights = influence.weights,
        };
    }
    return .value(skinned);
};

/// Of `Vertex` or of `SkinnedVertex` where it rests.
pub const bounds_of := fn(vertices: Slice(*$V)) -> Bounds
requires vertices.count > 0 and (V == Vertex or V == SkinnedVertex)
{
    let mut low := vertices[0].position;
    let mut high := low;
    for vertex in vertices {
        low = math.min(low, vertex.position);
        high = math.max(high, vertex.position);
    }
    return .{ low, high };
};

pub const Mesh.upload := fn(mesh: *mut Mesh, uploads: *mut asset.Uploads) -> Result(void, asset.Failure) {
    if let .some(skeleton) := &mesh.skeleton {
        uploads.named(skeleton.names_add())!;
    }
    for texture in mesh.textures {
        texture.upload(uploads)!;
    }
    mesh.buffer = if mesh.skeleton is .some {
        uploads.buffer(mesh.skinned, mesh.name)!
    } else {
        uploads.buffer(mesh.vertices, mesh.name)!
    };
    mesh.skinned = .{};
    if not mesh.keeps_vertices {
        mesh.vertices = .{};
    }
};

pub const Mesh.release := fn(mesh: *mut Mesh, device: ?*mut gpu.Device) {
    for texture in mesh.textures {
        texture.release(device);
    }
    if let .some(owner) := device and let .some(buffer) := mesh.buffer {
        owner.buffer_release(buffer);
        mesh.buffer = .none;
    }
};
