//! How a character runs, jumps and falls: a tuned motion rather than an honest one, with a jump that forgives a press a
//! little early or late. It knows no solver; `World.walk` moves a body by it, in the plane and in space alike.
scope character;

const convert := scope "std/convert";
const live := scope "std/live";
const math := scope "std/math";

/// Below this much of a stick's way a character is let stand.
pub const DEADZONE: f32 = 0.01;

/// Speeds in world units per second, `acceleration` and `gravity` per second squared.
pub const Tuning := struct {
    speed: f32;
    acceleration: f32;
    deceleration: f32;
    /// The share of both that is left in the air.
    air_control: f32;
    jump_speed: f32;
    /// Seconds a jump is still taken after the ground is gone, and before it comes.
    coyote_time: f32 = 0.10;
    jump_buffer: f32 = 0.12;
    gravity: f32;
    /// How much heavier the fall is than the rise.
    fall_factor: f32;
    /// What is left of the rise when the jump is let go.
    jump_cut: f32 = 0.4;
    fall_speed_max: f32;
};

/// For a side view with 32 pixels to a metre.
pub const PLANAR: Tuning = .{
    speed = 220.0,
    acceleration = 2400.0,
    deceleration = 2600.0,
    air_control = 0.65,
    jump_speed = 520.0,
    gravity = 1400.0,
    fall_factor = 1.9,
    fall_speed_max = 1200.0,
};

/// For a world in metres.
pub const SPATIAL: Tuning = .{
    speed = 5.0,
    acceleration = 40.0,
    deceleration = 50.0,
    air_control = 0.6,
    jump_speed = 6.5,
    gravity = 20.0,
    fall_factor = 1.8,
    fall_speed_max = 30.0,
};

pub const Input := struct {
    /// Along the ground, `x` and `z` of space. Longer than 1 counts as 1.
    move: f32x2 = .{};
    /// Went down since the last step.
    is_jump_pressed: b8 = false;
    is_jump_held: b8 = false;
};

/// Plain data: copy it, save it, send it.
pub const Character := struct {
    tuning: Tuning;
    is_grounded: b8 = false;
    /// Rising by a jump that is still held.
    is_jumping: b8 = false;
    /// Has jumped, and the ground it jumped off is still told as under it: contacts are those the last step began with.
    is_leaving: b8 = false;
    /// How the ground it stands on or left last moves along, which it keeps in the air.
    carried: f32x2 = .{};
    /// In the last step alone, for a sound or a cloud of dust.
    has_jumped: b8 = false;
    has_landed: b8 = false;
    /// Of length 1, the last way it moved.
    facing: f32x2 = .{ 1, 0 };
    coyote_left: f32 = 0.0;
    buffer_left: f32 = 0.0;
};

pub const Motion := struct {
    along: f32x2;
    up: f32;
};

/// The motion after a step of `seconds`, given the one before and that of the ground under it, `.none` in the air.
/// `input` steers relative to the ground, and the character shares the ground's motion, also when it jumps off.
pub const Character.step := fn(
    character: *mut Character,
    input: Input,
    before: Motion,
    ground: ?Motion,
    seconds: f32,
) -> Motion
requires math.is_finite(input.move) and math.is_finite(seconds)
{
    if seconds <= 0.0 {
        return before;
    }
    let rising := before.up - (if let .some(told) := ground { told.up } else { 0.0 });
    character.is_leaving = character.is_leaving and ground is .some(_) and rising > 0.0;
    let below := if character.is_leaving { .none } else { ground };
    let is_grounded := below is .some(_);
    if let .some(found) := below {
        character.carried = found.along;
    }
    let lifted := if let .some(found) := below { found.up } else { 0.0 };
    let tuning := &character.tuning;
    character.has_landed = is_grounded and not character.is_grounded;
    character.has_jumped = false;
    character.is_grounded = is_grounded;
    character.coyote_left = if is_grounded { tuning.coyote_time } else { math.max(
        character.coyote_left - seconds,
        0.0,
    ) };
    character.buffer_left = if input.is_jump_pressed {
        tuning.jump_buffer
    } else {
        math.max(character.buffer_left - seconds, 0.0)
    };

    let length := math.length(input.move);
    let move := if length > 1.0 { input.move / length } else { input.move };
    let amount := math.min(length, 1.0);
    let is_moving := amount > DEADZONE;
    let control := if is_grounded { 1.0 } else { tuning.air_control };
    let rate := (if is_moving { tuning.acceleration } else { tuning.deceleration }) * control;
    let wanted := character.carried + move * tuning.speed;
    let missing := wanted - before.along;
    let distance := math.length(missing);
    let along := if distance <= rate * seconds {
        wanted
    } else {
        before.along + missing * (rate * seconds / distance)
    };
    if is_moving {
        character.facing = move / amount;
    }

    let mut up := before.up - lifted;
    if character.buffer_left > 0.0 and character.coyote_left > 0.0 {
        up = tuning.jump_speed;
        character.is_jumping = true;
        character.has_jumped = true;
        character.is_leaving = is_grounded;
        character.is_grounded = false;
        character.buffer_left = 0.0;
        character.coyote_left = 0.0;
    }
    let is_rising := up > 0.0;
    if character.is_jumping and is_rising and not input.is_jump_held {
        up *= tuning.jump_cut;
    }
    character.is_jumping = character.is_jumping and is_rising and input.is_jump_held;
    let gravity := tuning.gravity * (if is_rising { 1.0 } else { tuning.fall_factor });
    return .{ along, up = lifted + math.max(up - gravity * seconds, -tuning.fall_speed_max) };
};

/// Forgets a jump under way and one asked for, after a teleport or a respawn.
pub const Character.reset := fn(character: *mut Character) {
    character.is_jumping = false;
    character.is_leaving = false;
    character.carried = .{};
    character.has_jumped = false;
    character.has_landed = false;
    character.coyote_left = 0.0;
    character.buffer_left = 0.0;
};

// SEEN WHILE IT RUNS

/// What a character is in `context.live`: `context.live.open(&character.CHARACTER, "hero")`.
pub const CHARACTER: live.Kind = .{
    name = "character",
    numbers = .{
        .{ name = "speed along the ground, thousandths of a unit per second" },
        .{ name = "speed up, thousandths of a unit per second" },
        .{ name = "speed down, thousandths of a unit per second" },
        .{ name = "late jump still taken", unit = .nanoseconds },
        .{ name = "early jump still taken", unit = .nanoseconds },
    },
    states = .{ "on the ground", "jumping", "rising", "falling" },
};
const SPEED_ALONG: u64 = 0;
const SPEED_UP: u64 = 1;
const SPEED_DOWN: u64 = 2;
const COYOTE_LEFT: u64 = 3;
const BUFFER_LEFT: u64 = 4;
const ON_GROUND: u64 = 0;
const JUMPING: u64 = 1;
const RISING: u64 = 2;
const FALLING: u64 = 3;

/// Writes the character into `object`, after its last step of a frame and after a save was loaded over it. Whoever
/// holds the character opens the object beside it, never in it, and closes it on the same thread where the character
/// ends.
/// `motion` is what its body does now, which the character does not keep: `World.walker_show` reads it.
pub const Character.show := fn(character: *Character, motion: Motion, object: live.Object) {
    let state := if character.is_grounded {
        ON_GROUND
    } else if character.is_jumping {
        JUMPING
    } else if motion.up > 0.0 {
        RISING
    } else {
        FALLING
    };
    context.live.state_set(object, state);
    // A speed the other way is below 0, which `saturate` makes 0.
    context.live.set(object, SPEED_ALONG, convert.saturate(u64, math.length(motion.along) * 1e3));
    context.live.set(object, SPEED_UP, convert.saturate(u64, motion.up * 1e3));
    context.live.set(object, SPEED_DOWN, convert.saturate(u64, -motion.up * 1e3));
    context.live.set(object, COYOTE_LEFT, convert.saturate(u64, character.coyote_left * 1e9));
    context.live.set(object, BUFFER_LEFT, convert.saturate(u64, character.buffer_left * 1e9));
};
