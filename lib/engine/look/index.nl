//! What an entity looks like, as fields of the program's own entity: a cube, a frame of a sheet, a light, its place among
//! the others in a 2D scene. The world is only read. `engine/look/flat` draws the 2D ones, and the ground they are on.
//!
//! ```nya
//! const Entity := struct {
//!     position: f32x3;
//!     solid: look.Solid = .{};
//!     figure: look.Figure = .{};
//!     order: look.DrawOrder = .{};
//!     glow: look.Glow = .{};
//! };
//!
//! look.solids_draw(&mut scene, &world, .solid, alpha);
//! let seen := look.view_box(view);
//! let shown := look.visible(frame_memory, &mut world, .order, seen.low, seen.high, alpha)!;
//! look.figures_draw(view, shown, .figure, sheets, alpha);
//! ```
//!
//! Hidden entities, `world.Status.hidden`, are left out everywhere. A field that says nothing draws nothing.
scope look;

const .{ arena, list, math, slice } := scope "std";
const meta := scope "std/meta";
const render3d := scope "engine/render3d";
const .{ Box, Row, World } := scope "engine/world";
pub const .{
    Figure,
    GroundLook,
    Seen,
    figures_draw,
    ground_draw,
    lights_draw,
    tile_layer_draw,
    tilemap_draw,
    view_box,
} := scope "engine/look/flat";

// A CUBE FOR WHAT HAS NO MODEL YET

pub const Solid := struct {
    /// Of all three sides; 0 is none.
    size: f32x3 = .{ 0, 0, 0 };
    paint: render3d.Paint = .{};
};

/// `alpha` is how far the frame lies between two ticks, `Row.transform_at`.
@trace("look.solids")
pub const solids_draw := fn(scene: *mut render3d.Scene, world: *World($E), $field: meta.Field(E), alpha: f32)
requires field.type == Solid
{
    for row in world.query(.{ without_status = .{ .dying, .hidden } }) {
        let solid := row.at(field);
        solid_draw(scene, solid, row.transform_at(alpha));
    }
};

/// `solids_draw` of the entities in `box` only, which the world's index finds without a look at the rest. The box is
/// the view grown by half the largest a solid is, since an entity is found by its position and a cube reaches past it.
@trace("look.solids_in")
pub const solids_draw_in := fn(
    scene: *mut render3d.Scene,
    world: *mut World($E),
    $field: meta.Field(E),
    alpha: f32,
    box: Box,
)
requires field.type == Solid
{
    for row in world.in_box(box, .{ without_status = .{ .dying, .hidden } }) {
        let solid := row.at(field);
        solid_draw(scene, solid, row.transform_at(alpha));
    }
};

const solid_draw := fn(scene: *mut render3d.Scene, solid: *Solid, placed: $Placed) {
    if solid.size.x > 0.0 and solid.size.y > 0.0 and solid.size.z > 0.0 {
        scene.cube(placed.position, solid.size * placed.scale, placed.rotation, solid.paint);
    }
};

// WHO STANDS BEFORE WHOM IN A 2D SCENE

pub const DrawOrder := struct {
    /// Higher is drawn later, over the rest.
    layer: f32 = 0.0;
    /// Drawn by how far down it stands instead, so a walker passes behind a tree and before it.
    by_height: b8 = false;
    /// From its position down to its feet.
    feet: f32 = 0.0;
    /// Which texture it draws, for the program to say: of two as deep, those of one number are drawn together.
    batch: u32 = 0;
};

/// By where it is drawn, not where the last tick left it, so two that cross swap on the frame their pictures pass.
pub const DrawOrder.depth := fn(order: *DrawOrder, position: f32x3) -> f32 {
    return if order.by_height { position.y + order.feet } else { order.layer };
};

/// How far past the view something still counts as in it, since a picture reaches past its position.
pub const MARGIN: f32 = 128.0;

const Ranked := struct {
    depth: f32;
    batch: u32;
    slot: u32;
};

const Ranked.is_before := fn(left: *Ranked, right: *Ranked) -> b8 {
    if left.depth != right.depth {
        return left.depth < right.depth;
    }
    return if left.batch != right.batch { left.batch < right.batch } else { left.slot < right.slot };
};

/// The entities in a rectangle on x and y, the one to draw first at the front. The same world gives the same order.
@trace("look.visible")
pub const visible := fn(
    memory: *mut arena.Arena,
    world: *mut World($E),
    $field: meta.Field(E),
    low: f32x2,
    high: f32x2,
    alpha: f32,
    margin: f32 = MARGIN,
) -> Result(Slice(*Row(*mut World(E))), arena.OutOfMemory)
requires field.type == DrawOrder
{
    let scratch := arena.scratch(memory);
    let start := scratch.scope_begin();
    defer scratch.scope_end(start);
    let mut found := list.DynamicArray(Ranked).create(scratch);
    // Room for all that could be in view, so that the list grows no step by step: it is the frame's scratch.
    found.reserve(world.count(.{ without_status = .{ .dying, .hidden } }))!;
    let box: Box = .{ low = .{ low - margin, -f32.infinity }, high = .{ high + margin, f32.infinity } };
    for row in world.in_box(box, .{ without_status = .{ .dying, .hidden } }) {
        let order := row.at(field);
        let depth := order.depth(row.transform_at(alpha).position);
        // One that is no number has no place in an order, so it is drawn first.
        let ranked := if math.is_nan(depth) { -f32.infinity } else { depth };
        found.push(.{ depth = ranked, batch = order.batch, slot = row.slot })!;
    }
    slice.sort_unstable_by(found[..], Ranked.is_before);
    let rows := memory.push_uninitialized(Row(*mut World(E)), found.items.count)!;
    for index in 0 .. found.items.count {
        rows[index] = .{ world, slot = found[index].slot };
    }
    return .value(rows);
};

// WHICH LIGHTS A 2D SCENE KEEPS

/// A light an entity carries.
pub const Glow := struct {
    color: f32x3 = .{ 1, 1, 1 };
    /// World units it reaches; 0 is none.
    radius: f32 = 0.0;
    intensity: f32 = 1.0;
    /// From the entity, as a lantern held out.
    offset: f32x2 = .{ 0, 0 };
};

pub const Lit := struct {
    position: f32x2;
    glow: Glow;
};

/// How much it matters to a view about `middle`: by reach and strength, and of two alike the nearer.
const Lit.is_before := fn(left: *Lit, right: *Lit, middle: f32x2) -> b8 {
    let left_weight := left.glow.radius * left.glow.intensity;
    let right_weight := right.glow.radius * right.glow.intensity;
    if left_weight != right_weight {
        return left_weight > right_weight;
    }
    return math.distance(left.position, middle) < math.distance(right.position, middle);
};

pub const Kept := struct {
    count: u64;
    /// Lights that reach the view and found no room.
    left_out: u64;
};

/// Fills `out` with the lights that reach a rectangle, the one that matters most first. It asks every entity, since the
/// world's index knows positions and not how far a light reaches. `lights_near` asks those near the rectangle.
@trace("look.lights")
pub const lights := fn(
    world: *World($E),
    $field: meta.Field(E),
    low: f32x2,
    high: f32x2,
    alpha: f32,
    out: Slice(*mut Lit),
) -> Kept
requires field.type == Glow
{
    let mut kept: Kept = .{ count = 0, left_out = 0 };
    for row in world.query(.{ without_status = .{ .dying, .hidden } }) {
        let glow := row.at(field);
        light_keep(glow, row.transform_at(alpha).position.xy, low, high, out, &mut kept);
    }
    return kept;
};

/// `lights` of the entities within `reach_max` of the rectangle, which the world's index finds without a look at the
/// rest. `reach_max` is the most a light reaches past the position of its entity, the largest `Glow.radius` and
/// `Glow.offset` of the program together, since an entity is found by its position; one that reaches further is not
/// found from so far.
@trace("look.lights_near")
pub const lights_near := fn(
    world: *mut World($E),
    $field: meta.Field(E),
    low: f32x2,
    high: f32x2,
    alpha: f32,
    reach_max: f32,
    out: Slice(*mut Lit),
) -> Kept
requires field.type == Glow
{
    let box: Box = .{ low = .{ low - reach_max, -f32.infinity }, high = .{ high + reach_max, f32.infinity } };
    let mut kept: Kept = .{ count = 0, left_out = 0 };
    for row in world.in_box(box, .{ without_status = .{ .dying, .hidden } }) {
        let glow := row.at(field);
        light_keep(glow, row.transform_at(alpha).position.xy, low, high, out, &mut kept);
    }
    return kept;
};

/// Puts the light of an entity among those kept where it belongs, or leaves it out.
const light_keep := fn(
    glow: *Glow,
    entity_position: f32x2,
    low: f32x2,
    high: f32x2,
    out: Slice(*mut Lit),
    kept: *mut Kept,
) {
    let middle := (low + high) * 0.5;
    // Said so that a NaN lights nothing and does not outrank the rest.
    if not (glow.radius > 0.0 and glow.intensity > 0.0) {
        return;
    }
    let position := entity_position + glow.offset;
    let is_reaching := position.x + glow.radius >= low.x
        and position.x - glow.radius <= high.x
        and position.y + glow.radius >= low.y
        and position.y - glow.radius <= high.y;
    if not is_reaching {
        return;
    }
    let light: Lit = .{ position, glow = *glow };
    let mut place := kept.count;
    while place > 0 and light.is_before(&out[place - 1], middle) limit iterations out.count {
        place -= 1;
    }
    if kept.count == out.count {
        kept.left_out += 1;
        if place == out.count {
            return;
        }
    } else {
        kept.count += 1;
    }
    let mut slot := kept.count - 1;
    while slot > place limit iterations out.count {
        out[slot] = out[slot - 1];
        slot -= 1;
    }
    out[place] = light;
};
