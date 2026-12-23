//! Draws the ground `engine/terrain` makes: a mesh a chunk, uploaded when its level of detail changes and culled alone.
//!
//! ```nya
//! let mut drawn := render3d.terrain.TerrainMeshes.create(level_memory);
//! hills.levels_select(camera.position)!;
//! drawn.update(&mut renderer, &mut hills)!;
//! drawn.draw(&mut scene);
//! ```
scope terrain;

const .{ arena, list, meta } := scope "std";
const .{ Vertex } := scope "engine/asset";
const gpu := scope "engine/gpu";
const mesh := scope "engine/render3d/mesh";
const ground := scope "engine/terrain";
const .{ Renderer } := scope "engine/render3d/renderer";
const .{ Refusal } := scope "engine/render3d/target";
const .{ Paint, Scene } := scope "engine/render3d/scene";

pub const TerrainMeshes := struct {
    memory: *mut arena.Arena;
    /// By a chunk's index, `.none` before it has any geometry.
    chunks: list.DynamicArray(?mesh.Handle);
    refusal: Refusal = .{};
};

pub const TerrainMeshes.create := fn(memory: *mut arena.Arena, site: meta.Location = meta.caller()) -> TerrainMeshes {
    return .{ memory, chunks = list.DynamicArray(?mesh.Handle).create(memory, site) };
};

/// Uploads what waits. Where the device refuses a chunk, the ones before it are up. All that waited is uploaded again,
/// but only some two seconds of calls later, since a device that goes on refusing would cost every frame.
@trace("render3d.terrain")
pub const TerrainMeshes.update := fn(
    meshes: *mut TerrainMeshes,
    renderer: *mut Renderer,
    terrain: *mut ground.Terrain,
) -> Result(void, gpu.Error) {
    if not meshes.refusal.is_due() {
        return .value;
    }
    defer(.error) _ = meshes.refusal.set();
    let scratch := arena.scratch(meshes.memory);
    for chunk in terrain.pending() {
        let start := scratch.scope_begin();
        defer scratch.scope_end(start);
        let given := terrain.vertices_of(chunk);
        let vertices := scratch.push_uninitialized(Vertex, given.count)!;
        for index in 0 .. given.count {
            let vertex := &given[index];
            vertices[index] = .{
                position = .{ vertex.position[0], vertex.position[1], vertex.position[2] },
                normal = .{ vertex.normal[0], vertex.normal[1], vertex.normal[2] },
                color = .{ vertex.color[0], vertex.color[1], vertex.color[2], vertex.color[3] },
            };
        }
        for _ in meshes.chunks.items.count ..= u64.(chunk.index) {
            meshes.chunks.push(.none)!;
        }
        // The new one first, so a refusal leaves the old ground and not a hole.
        let uploaded := renderer.mesh_create("terrain chunk", vertices)!;
        if let .some(old) := meshes.chunks[chunk.index] {
            renderer.mesh_free(old);
        }
        meshes.chunks[chunk.index] = .some(uploaded);
    }
    meshes.refusal = .{};
    terrain.uploaded();
    return .value;
};

pub const TerrainMeshes.draw := fn(meshes: *TerrainMeshes, scene: *mut Scene, paint: Paint = .{}) {
    for chunk in &meshes.chunks {
        if let .some(uploaded) := *chunk {
            scene.mesh(uploaded, .{}, paint);
        }
    }
};

/// Frees the meshes. The ground itself stays.
pub const TerrainMeshes.destroy := fn(meshes: *mut TerrainMeshes, renderer: *mut Renderer) {
    for chunk in &meshes.chunks {
        if let .some(uploaded) := *chunk {
            renderer.mesh_free(uploaded);
        }
    }
    meshes.chunks.clear();
};
