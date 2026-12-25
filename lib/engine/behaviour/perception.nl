//! What an agent has seen and heard, and how sure it still is.
//!
//! ```nya
//! if GUARD_SENSES.sees(guard.position, guard.facing, player.position) and has_line(eye, player.position) {
//!     guard.memory.see(player_handle, player.position);
//! }
//! guard.memory.hear(&GUARD_SENSES, guard.position, .{ position = shot, radius = 30.0, source = .some(player_handle) });
//! guard.memory.tick(&GUARD_SENSES, seconds);
//! ```
scope perception;

const .{ convert, handle, list, math } := scope "std";

/// Past it the weakest memory gives way. A guard's handful and not a crowd.
pub const REMEMBERED_MAX: u64 = 8;

/// How a kind of agent senses.
pub const Senses := struct {
    /// From the eye, in world units.
    sight_range: f32;
    /// In radians off where it faces; pi sees all around.
    sight_half_angle: f32;
    /// How far the eye is above the agent's position.
    eye_height: f32 = 0.0;
    /// What every noise's reach is multiplied by, 0 for the deaf.
    hearing: f32 = 1.0;
    /// How long a certain memory takes to fade away.
    memory_seconds: f32;
} requires sight_range > 0 and sight_half_angle > 0 and sight_half_angle <= math.pi and eye_height >= 0
    and hearing >= 0 and memory_seconds > 0;

pub const Senses.eye := fn(senses: *Senses, position: f32x3) -> f32x3 {
    return position + .{ 0.0, senses.eye_height, 0.0 };
};

/// Why something is out of sight.
pub const Unseen := enum u8 {
    too_far;
    outside_cone;
    /// The agent faces nowhere, its direction being zero.
    faces_nowhere;
};

/// `.none` when `target` is within the cone. Ask this before paying for the ray.
pub const Senses.unseen := fn(senses: *Senses, position: f32x3, facing: f32x3, target: f32x3) -> ?Unseen {
    let facing_length := math.length(facing);
    if facing_length <= 0 {
        return .some(.faces_nowhere);
    }
    let offset := target - senses.eye(position);
    let distance := math.length(offset);
    if distance > senses.sight_range {
        return .some(.too_far);
    }
    // What stands on the eye is seen whichever way it faces.
    if distance <= 0 {
        return .none;
    }
    // Held to a cosine's range, or rounding would hide what is straight behind from one that sees all around.
    let cosine := math.clamp(math.dot(offset, facing) / (distance * facing_length), -1.0 ..= 1.0);
    return if cosine >= math.cos(senses.sight_half_angle) { .none } else { .some(.outside_cone) };
};

pub const Senses.sees := fn(senses: *Senses, position: f32x3, facing: f32x3, target: f32x3) -> b8 {
    return senses.unseen(position, facing, target) is .none;
};

pub const Sense := enum u8 {
    sight;
    hearing;
};

/// How sure an agent is of one thing it sensed, 7 fields and about 64 bytes. `Memory` holds `REMEMBERED_MAX` of them in
/// place, so one is a guard's handful and a crowd of thousands takes about half a kilobyte each: a crowd keeps what it
/// needs of the world in a coarser form of its own and gives `Memory` to the few agents that act on what they know.
pub const Remembered := struct(E: type) {
    /// `.none` for a noise nobody made.
    source: ?handle.Handle(E) = .none;
    /// Where it was last sensed, and when on the memory's clock.
    position: f32x3 = .{ 0.0, 0.0, 0.0 };
    sensed: f64 = 0.0;
    /// 1 when seen, and falling by 1 over `Senses.memory_seconds` a second.
    confidence: f32 = 0.0;
    /// What gave it the confidence it has.
    sense: Sense = .sight;
    /// The confidence it was last raised to and when, from which it falls, so the fade is the same at any tick.
    peak: f32 = 0.0;
    peaked: f64 = 0.0;
};

/// What one agent remembers, the surest first. Handles are this run's, so a program leaves it out of its saves.
pub const Memory := struct(E: type) {
    remembered: list.Fixed(Remembered(E), REMEMBERED_MAX) = .{};
    clock: f64 = 0.0;
};

/// How near each other two noises without a source are taken for one.
const SAME_NOISE_DISTANCE: f32 = 2.0;

pub const Memory.see := fn(memory: *mut Memory($E), source: handle.Handle(E), position: f32x3) {
    memory.remember(.some(source), position, 1.0, .sight);
};

pub const Noise := struct(E: type) {
    position: f32x3;
    /// How far it carries.
    radius: f32;
    source: ?handle.Handle(E) = .none;
} requires radius >= 0;

/// Whether the agent at `position` heard it. The nearer the noise the surer it is.
pub const Memory.hear := fn(memory: *mut Memory($E), senses: *Senses, position: f32x3, noise: Noise(E)) -> b8 {
    let reach := noise.radius * senses.hearing;
    let distance := math.distance(noise.position, senses.eye(position));
    if distance >= reach {
        return false;
    }
    memory.remember(noise.source, noise.position, 1.0 - distance / reach, .hearing);
    return true;
};

/// Fades every memory and forgets the ones that are gone.
pub const Memory.tick := fn(memory: *mut Memory($E), senses: *Senses, seconds: f32)
requires seconds >= 0
{
    memory.clock += seconds;
    for one in memory.remembered.view() {
        let faded := (memory.clock - one.peaked) / senses.memory_seconds;
        one.confidence = convert.round_nearest(f32, one.peak - faded);
    }
    // All fall alike, so the order stands.
    memory.remembered.retain(fn(one) one.confidence > 0);
};

/// The surest one.
pub const Memory.best := fn(memory: *Memory($E)) -> ?Remembered(E) {
    return if memory.remembered.count == 0 { .none } else { .some(memory.remembered[0]) };
};

pub const Memory.of := fn(memory: *Memory($E), source: handle.Handle(E)) -> ?Remembered(E) {
    for one in memory.remembered.view() {
        if one.source == .some(source) {
            return .some(*one);
        }
    }
    return .none;
};

const Memory.remember := fn(
    memory: *mut Memory($E),
    source: ?handle.Handle(E),
    position: f32x3,
    confidence: f32,
    sense: Sense,
) {
    let known := &mut memory.remembered;
    let new: Remembered(E) = .{
        source,
        position,
        sensed = memory.clock,
        confidence,
        sense,
        peak = confidence,
        peaked = memory.clock,
    };
    let mut at := known.count;
    for index in 0 .. known.count {
        let is_near := source is .some(_) or math.distance(known[index].position, position) <= SAME_NOISE_DISTANCE;
        if known[index].source == source and is_near {
            at = index;
            break;
        }
    }

    let mut updated := new;
    if at < known.count {
        // Where it is now is always news. How sure the agent is only rises, so a faint noise blurs no sighting.
        let before := known.remove(at);
        if confidence < before.confidence {
            updated = before;
            updated.position = position;
            updated.sensed = memory.clock;
        }
    } else if known.count == REMEMBERED_MAX {
        if known[REMEMBERED_MAX - 1].confidence >= confidence {
            return;
        }
        _ = known.pop();
    }

    let mut slot: u64 = 0;
    while slot < known.count and not is_before(&updated, &known[slot]) limit iterations REMEMBERED_MAX {
        slot += 1;
    }
    let inserted := known.insert(slot, updated);
    assert inserted is .value(_);
};

/// The surer first, then the later one, then the lower slot, so every run keeps the same order.
const is_before := fn(left: *Remembered($E), right: *Remembered(E)) -> b8 {
    if left.confidence != right.confidence {
        return left.confidence > right.confidence;
    }
    if left.sensed != right.sensed {
        return left.sensed > right.sensed;
    }
    return slot_of(left.source) < slot_of(right.source);
};

const slot_of := fn(source: ?handle.Handle($E)) -> u32 {
    return if let .some(known) := source { known.slot } else { 0 };
};
