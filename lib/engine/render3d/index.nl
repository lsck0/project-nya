//! Scenes in three dimensions: shapes, meshes, skinned meshes, foliage, water, smoke, decals and a sky, under a sun with
//! shadows, lamps and fog, drawn flat and clean as a picture is.
//!
//! ```nya
//! let mut renderer := render3d.Renderer.create(level_memory, device, .{})!;
//! defer renderer.destroy();
//! // each frame
//! let mut scene := renderer.scene(
//!     frame_memory,
//!     .{ camera = .{ position = .{ 4, 3, 6 } }, size, shadows = .{ strength = 0.5 }, sky = .some(.{}) },
//! );
//! scene.plane(.{ 0, 0, 0 }, .{ 20, 20 }, .{ color = .{ 0.4, 0.6, 0.3, 1 } });
//! scene.cube(.{ 0, 0.5, 0 });
//! renderer.draw(frame, &mut scene)!;
//! ```
//!
//! A model out of a file is a mesh of the frame it is loaded in:
//!
//! ```nya
//! if let .ready(hero) := context.assets.shown(HERO) {
//!     scene.mesh(renderer.model(frame_memory, hero)!, .{ position = .{ 2, 0, 0 } });
//! }
//! ```
//!
//! Through a `Stage` the scene gets what needs its distances and normals, `Effects`, and the person's render scale:
//!
//! ```nya
//! stage.draw(&mut renderer, frame, &mut scene, &.{ occlusion = .some(.{}), ink = .some(.{}) })!;
//! ```
//!
//! A scene is a value in the arena of the frame and says what is there. `frame.prepare` turns it into passes and draws,
//! still as data and without a GPU; `Renderer.draw` hands those to `engine/gpu`. A program that wants its own order, a
//! pass left out or one more in between does the three steps itself.
//!
//! | question                                   | answer                                                         |
//! |--------------------------------------------|----------------------------------------------------------------|
//! | why is this not on the screen              | `scene.sight(sphere)`, `scene.unseen`, `gpu.Frame.draws`       |
//! | what is drawn, by which line, in which pass | `prepared.passes`, each `Step` with its `site`                |
//! | how long did a pass take                   | the spans `render3d.*` on the CPU, `gpu.Device.times` on the GPU |
//! | how much was drawn, culled or lost         | `renderer.statistics`, and `3d renderer` in `context.live`     |
//! | which memory it takes                      | `device.memory_of("render3d")`, of `shadows`, of `render3d scene` |
//! |                                            | and of `render3d effects`                                      |
//! | what does an effect see, or do             | `Effects.view`, a `DebugView`                                  |
//! | which effects ran, and what do they hold   | `stage.steps`, and `3d stage` in `context.live`                |
//! | does a run draw what another drew          | `device.record_begin` and `record_end`                         |
//!
//! Every shader is a function beside the CPU's half of it, so a pixel's colour can be asked for in a test.
scope render3d;

pub const .{ Bounds, SkinnedVertex, Vertex } := scope "engine/asset";
pub const cull := scope "engine/render3d/cull";
pub const decal := scope "engine/render3d/decal";
pub const effect := scope "engine/render3d/effect";
pub const foliage := scope "engine/render3d/foliage";
pub const frame := scope "engine/render3d/frame";
pub const light := scope "engine/render3d/light";
pub const shader := scope "engine/render3d/shader";
pub const shading := scope "engine/render3d/shading";
pub const shape := scope "engine/render3d/shape";
pub const surface := scope "engine/render3d/surface";
pub const target := scope "engine/render3d/target";
pub const terrain := scope "engine/render3d/terrain";
pub const .{ Camera, Lens, Ray, View } := scope "engine/render3d/camera";
pub const .{ Frustum, Plane, Sphere } := cull;
pub const .{ Decal, Drapes, Landing, Probe } := decal;
pub const .{ Detail, Level } := scope "engine/render3d/detail";
pub const .{
    AmbientOcclusion,
    ContactShade,
    DebugView,
    Effects,
    Eye,
    Focus,
    HotAir,
    HotColumn,
    Ink,
    LightShafts,
    MotionBlur,
    Reflections,
} := effect;
pub const .{ BRANCHES, Disturber, GRASS, LEAVES, PlantSway } := foliage;
pub const .{ Frame, Pass, Step, prepare } := frame;
pub const .{ Lamp, Sun } := light;
pub const .{ Mesh, MeshPart } := scope "engine/render3d/mesh";
pub const .{ Occlusion } := scope "engine/render3d/occlusion";
pub const .{ Renderer, RendererOptions, program_of } := scope "engine/render3d/renderer";
pub const .{ Billboard, Blend, Depth, Look, MeshHandle, Options, Paint, Placed, RetainedPatch, Scene, Sight, Streak } :=
    scope "engine/render3d/scene";
pub const .{ CloudShadow, Fog, Ground, Material, Weathering } := shading;
pub const .{ Shadows } := scope "engine/render3d/shadow";
pub const .{ Stage } := scope "engine/render3d/stage";
pub const .{ Clouds, Disc, Sky } := scope "engine/render3d/sky";
pub const .{ Volume } := scope "engine/render3d/volume";
pub const .{ Water } := scope "engine/render3d/water";

const math := scope "std/math";

/// How much of a thing is drawn as it comes near: none of it within `hidden`, all of it `band` further out, so a prop at
/// the lens fades and does not fill the view.
pub const fade_near := fn(distance: f32, hidden: f32, band: f32) -> f32
requires band > 0.0
{
    return math.clamp((distance - hidden) / band, 0.0 ..= 1.0);
};

/// And as it recedes: all of it until `band` short of `reach`, none at it. With `Fog.reach`, a prop is gone before the
/// far plane cuts it.
pub const fade_far := fn(distance: f32, reach: f32, band: f32) -> f32
requires band > 0.0
{
    return math.clamp((reach - distance) / band, 0.0 ..= 1.0);
};
