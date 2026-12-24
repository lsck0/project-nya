//! Plants that lean in the wind, shiver and bend away from whoever walks through them, in the vertex shader. Nothing of
//! it feeds back into a simulation.
//!
//! The wind is `engine/field`'s, sampled on the CPU where each plant stands, behind walls and hills too, so a plant leans
//! with the gust that pushes the smoke and the cloth beside it. The shader turns that into a sway and a shiver.
scope foliage;

const .{ gpu, math } := scope "std";
const field := scope "engine/field";
const .{ Copy, CopyVertex, Point, Projection, ShadowPoint, shadow_point } := scope "engine/render3d/surface";
const .{ fraction } := scope "engine/render3d/shader";
const .{ saturate } := scope "engine/gpu";

/// The most bodies that bend one plant; the nearest count.
pub const DISTURBERS: u32 = 4;

/// How a plant moves: `field.Sway` with leaves that shiver on it.
pub const PlantSway := struct {
    /// World units the tip leans per unit of wind, whatever the plant's height.
    amplitude: f32 = 0.2;
    /// Radians a second it bends at.
    frequency: f32 = 1.0;
    /// 0 bends all the way, 1 not at all.
    stiffness: f32 = 0.0;
    /// World units leaves shiver, and how fast.
    flutter: f32 = 0.0;
    flutter_frequency: f32 = 6.0;
    /// Sets plants apart. `.none` takes it from where the plant stands.
    phase: ?f32 = .none;
    // A NaN passes: it makes the plant's sphere one, and `Scene` leaves the plant out.
} requires not (amplitude < 0.0) and not (stiffness < 0.0) and not (stiffness > 1.0) and not (flutter < 0.0);

/// A canopy that shimmers more than it leans.
pub const LEAVES: PlantSway = .{
    amplitude = 0.12,
    frequency = 1.6,
    stiffness = 0.35,
    flutter = 0.1,
    flutter_frequency = 7.0,
};
/// A little, in a gust.
pub const BRANCHES: PlantSway = .{ amplitude = 0.06, frequency = 0.5, stiffness = 0.8 };
/// All of it, slowly.
pub const GRASS: PlantSway = .{ amplitude = 0.35, frequency = 1.1, stiffness = 0.1 };

/// Something that pushes plants away from itself.
pub const Disturber := struct {
    position: f32x3;
    radius: f32;
    strength: f32 = 1.0;
    // A NaN passes: `Scene.disturb` leaves it out.
} requires not (radius <= 0.0);

/// A plant, or what all blades of a patch of grass share, as the shader reads it.
@gpu.layout(.std430)
pub const Plant := struct {
    model: f32x4x4 = f32x4x4.identity;
    tint: f32x4 = .{ 1, 1, 1, 1 };
    /// The velocity of the air at its root.
    wind: f32x3 = .{ 0, 0, 0 };
    amplitude: f32;
    frequency: f32;
    stiffness: f32;
    flutter: f32;
    flutter_frequency: f32;
    phase: f32;
    heights_per_unit: f32;
    disturber_count: u32 = 0;
    /// Where, and the radius last.
    disturbers: f32x4[DISTURBERS] = .{ .{ 0, 0, 0, 0 }, .{ 0, 0, 0, 0 }, .{ 0, 0, 0, 0 }, .{ 0, 0, 0, 0 } };
    disturber_strengths: f32x4 = .{ 0, 0, 0, 0 };
};

/// `height` is the mesh's, from its root up, and `wind` what `field.Air.sample` says at the root.
pub const Plant.create := fn(sway: *PlantSway, model: f32x4x4, tint: f32x4, height: f32, wind: f32x3) -> Plant {
    let root := model[3].xyz;
    return .{
        model,
        tint,
        wind,
        amplitude = sway.amplitude,
        // `field.Wind.clock` closes over whole steps of 0.1, and the shiver's one and a half times over ones of 0.2.
        frequency = math.max(math.snap(sway.frequency, 0.1), 0.1),
        stiffness = sway.stiffness,
        flutter = sway.flutter,
        flutter_frequency = math.max(math.snap(sway.flutter_frequency, 0.2), 0.2),
        phase = sway.phase.or(phase_of(root)),
        heights_per_unit = 1.0 / math.max(height, 1e-4),
    };
};

/// How far the wind can carry any part of a plant, for the sphere it is culled by.
///
/// The C engine multiplies this by the plant's height, though its shader moves every plant by the same world units: one
/// lower than 1 was culled while its tip still showed, and a tall one was drawn for nothing. So what is drawn at the
/// picture's edge differs from it.
pub const PlantSway.reach := fn(sway: *PlantSway, wind: *field.Wind) -> f32 {
    // `Plant.offset`'s own greatest: 0.75 + 0.3 of a lean, whose `field.sway_share` is 1 at most, and 1 to the side
    // with 0.35 up of a shiver.
    let lean := sway.amplitude * 1.05 * wind.speed_max();
    return (lean + sway.flutter * 1.06) * (1.0 - sway.stiffness);
};

/// How far the bodies around it can push a plant of this sphere, which its sphere has to grow by as well.
pub const PlantSway.pushed := fn(sway: *PlantSway, disturbers: Slice(*Disturber), center: f32x3, radius: f32) -> f32 {
    let mut most: f32 = 0.0;
    for disturber in disturbers {
        if math.distance(disturber.position.xz, center.xz) <= disturber.radius + radius {
            most += math.abs(disturber.strength);
        }
    }
    return most * (1.0 - sway.stiffness);
};

/// Takes the nearest of those that can touch a plant of this sphere, seen from above.
pub const Plant.disturb := fn(plant: *mut Plant, disturbers: Slice(*Disturber), center: f32x3, radius: f32) {
    let mut distances: f32x4 = .{ 0, 0, 0, 0 };
    for disturber in disturbers {
        let distance := math.distance(disturber.position.xz, center.xz);
        if distance > disturber.radius + radius {
            continue;
        }
        let mut place := plant.disturber_count;
        while place > 0 and distances[place - 1] > distance limit iterations DISTURBERS {
            place -= 1;
        }
        if place == DISTURBERS {
            continue;
        }
        plant.disturber_count = math.min(plant.disturber_count + 1, DISTURBERS);
        let mut slot := plant.disturber_count - 1;
        while slot > place limit iterations DISTURBERS {
            plant.disturbers[slot] = plant.disturbers[slot - 1];
            plant.disturber_strengths[slot] = plant.disturber_strengths[slot - 1];
            distances[slot] = distances[slot - 1];
            slot -= 1;
        }
        plant.disturbers[place] = .{ disturber.position, disturber.radius };
        plant.disturber_strengths[place] = disturber.strength;
        distances[place] = distance;
    }
};

const phase_of := fn(root: f32x3) -> f32 {
    return root.x * 12.9898 + root.z * 78.233;
};

/// How far a point of a plant is from its rest. `flexibility` is the vertex colour's alpha: 0 at a trunk, 1 at a leaf.
pub const Plant.offset := fn(
    plant: *Plant,
    blowing: f32x3,
    seconds: f32,
    phase: f32,
    world: f32x3,
    height: f32,
    flexibility: f32,
) -> f32x3 {
    let share := saturate(math.max(height, 0.0) * plant.heights_per_unit);
    let reach := share * share * flexibility * saturate(1.0 - plant.stiffness);
    let variation := fraction(math.sin(phase) * 43758.5453);
    let angle := seconds * plant.frequency + math.dot(world.xz, field.SWAY_TRAVEL) + phase * math.tau;
    let mut offset := blowing * (reach * plant.amplitude * (0.75 + 0.3 * variation) * field.sway_share(angle));

    let speed := math.length(blowing);
    let along: f32x3 = if speed > 1e-5 { blowing / speed } else { .{ 0, 0, 0 } };
    if plant.flutter > 0.0 {
        let rate := seconds * plant.flutter_frequency;
        let sideways := math.sin(rate + math.dot(world.xz, f32x2.{ 1.7, 1.3 }) + phase * 12.0);
        let upward := math.sin(rate * 1.5 + math.dot(world.xz, f32x2.{ -1.1, 2.3 }) + phase * 7.0);
        let side := math.normalize(math.cross(f32x3.{ 0, 1, 0 }, along + f32x3.{ 1e-4, 0, 0 }));
        offset += side * (reach * plant.flutter * sideways) + f32x3.{ 0, reach * plant.flutter * 0.35 * upward, 0 };
    }
    for index in 0 .. plant.disturber_count {
        let disturber := plant.disturbers[index];
        let away: f32x3 = .{ world.x - disturber.x, 0, world.z - disturber.z };
        let distance := math.length(away);
        if distance < disturber.w {
            let push := if distance > 1e-4 { away / distance } else { along };
            let near := 1.0 - distance / disturber.w;
            offset += push * (reach * plant.disturber_strengths[index] * near * near);
        }
    }
    return offset;
};

@gpu.layout(.std140)
pub const Clock := struct {
    /// `field.Wind.clock`.
    seconds: f32;
};

/// `copy` of a vertex is the plant's number.
@shader(.vertex)
pub const plant_vertex := fn(
    vertex: CopyVertex,
    @gpu.uniform(0) projection: *Projection,
    @gpu.uniform(1) clock: *Clock,
    @gpu.storage(0) plants: Slice(*Plant),
) -> Point {
    let plant := &plants[vertex.copy];
    let rest := (plant.model * f32x4.{ vertex.position, 1 }).xyz;
    let offset := plant.offset(plant.wind, clock.seconds, plant.phase, rest, vertex.position.y, vertex.color.w);
    return leaned(&vertex, &plant.model, plant.tint, plant.heights_per_unit, rest, offset, projection);
};

@shader(.vertex)
pub const plant_shadow_vertex := fn(
    vertex: CopyVertex,
    @gpu.uniform(0) projection: *Projection,
    @gpu.uniform(1) clock: *Clock,
    @gpu.storage(0) plants: Slice(*Plant),
) -> ShadowPoint {
    let plant := &plants[vertex.copy];
    let rest := (plant.model * f32x4.{ vertex.position, 1 }).xyz;
    let offset := plant.offset(plant.wind, clock.seconds, plant.phase, rest, vertex.position.y, vertex.color.w);
    return shadow_point(projection, rest + offset, vertex.uv);
};

/// A field of blades: the box they stand in and the wind at its corners, so a gust is seen crossing the field at the
/// price of four samples.
@gpu.layout(.std140)
pub const Patch := struct {
    low: f32x2;
    high: f32x2;
    /// At the low corner, at high x, at high z and at both.
    winds: f32x4[4];
    /// The row of the plants' table that every blade of the patch shares.
    plant: u32;
    seconds: f32;
};

pub const Patch.create := fn(air: *field.Air, low: f32x3, high: f32x3, plant: u32) -> Patch {
    let middle := (low.y + high.y) * 0.5;
    return .{
        low = low.xz,
        high = high.xz,
        winds = .{
            .{ air.sample(.{ low.x, middle, low.z }), 0 },
            .{ air.sample(.{ high.x, middle, low.z }), 0 },
            .{ air.sample(.{ low.x, middle, high.z }), 0 },
            .{ air.sample(.{ high.x, middle, high.z }), 0 },
        },
        plant,
        seconds = air.wind.clock,
    };
};

pub const Patch.wind := fn(patch: *Patch, at: f32x2) -> f32x3 {
    let across := (at - patch.low) / math.max(patch.high - patch.low, f32x2.{ 1e-4, 1e-4 });
    let share := math.clamp(across, f32x2.{ 0, 0 } ..= f32x2.{ 1, 1 });
    let near := math.lerp(patch.winds[0], patch.winds[1], share.x);
    let far := math.lerp(patch.winds[2], patch.winds[3], share.x);
    return math.lerp(near, far, share.y).xyz;
};

/// Grass: `copy` is the blade's own place and tint, and the patch says how it moves.
@shader(.vertex)
pub const blade_vertex := fn(
    vertex: CopyVertex,
    @gpu.uniform(0) projection: *Projection,
    @gpu.uniform(1) patch: *Patch,
    @gpu.storage(0) blades: Slice(*Copy),
    @gpu.storage(1) plants: Slice(*Plant),
) -> Point {
    let blade := &blades[vertex.copy];
    let plant := &plants[patch.plant];
    let root := blade.model[3].xyz;
    let rest := (blade.model * f32x4.{ vertex.position, 1 }).xyz;
    let wind := patch.wind(root.xz);
    let offset := plant.offset(wind, patch.seconds, phase_of(root), rest, vertex.position.y, vertex.color.w);
    return leaned(&vertex, &blade.model, blade.tint * plant.tint, plant.heights_per_unit, rest, offset, projection);
};

const leaned := fn(
    vertex: *CopyVertex,
    model: *f32x4x4,
    tint: f32x4,
    heights_per_unit: f32,
    rest: f32x3,
    offset: f32x3,
    projection: *Projection,
) -> Point {
    let world := rest + offset;
    let upright := math.normalize((*model * f32x4.{ vertex.normal, 0 }).xyz);
    let lean := f32x3.{ offset.x, 0, offset.z } * (heights_per_unit * 1.5);
    return .{
        position = projection.view_projection * f32x4.{ world, 1 },
        normal = math.normalize(upright - lean),
        color = .{ vertex.color.xyz * tint.xyz, tint.w },
        world,
        uv = vertex.uv,
    };
};
