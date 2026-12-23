//! Game time. It moves only with ticks, by the step times a scale, and stands still while the game is paused, so the
//! simulation reads one clock that a pause, a slow motion and a debugger's single step all act on.
//!
//! A tick at double speed is two steps, one at half speed is a step every other tick: the simulation always sees the
//! same step, and what it computes is the same at any speed.
scope game_clock;

const app := scope "engine/app";
const convert := scope "std/convert";
const log := scope "std/log";
const math := scope "std/math";
const time := scope "std/time";

pub const SCALE_MAX: f32 = 16.0;

pub const GameClock := struct {
    now: time.Duration = .{};
    /// The part of `now` the simulation has been stepped through. What is between is less than a step.
    stepped: time.Duration = .{};
    /// 0 to `SCALE_MAX`.
    scale: f32 = 1.0;
    is_paused: b8 = false;
    /// The reasons it stands still beside `is_paused`, a menu inside a menu.
    holds: u32 = 0;
    /// Steps asked for while paused and not yet taken.
    requested: u32 = 0;
    /// How many steps the tick at hand takes, and how many there have been.
    steps: u32 = 0;
    steps_total: u64 = 0;
    /// The number of the step at hand, from 0: the `number` of an `app.Tick` as the game's systems see it.
    step_now: u64 = 0;
    /// How far this tick moved it.
    advanced: time.Duration = .{};
};

const held := fn() -> *mut GameClock {
    return &mut context.app.game;
};

/// Moves it by one tick of `step` and answers how many steps the game takes. `app.tick_begin` calls it.
pub const advance := fn(step: time.Duration) -> u32 {
    let clock := held();
    clock.steps = 0;
    clock.advanced = .{};
    if game_is_paused() {
        if clock.requested == 0 {
            return 0;
        }
        // One whole step whatever the scale, for a person who steps through the game wants to see each.
        clock.requested -= 1;
        clock.advanced = step;
    } else {
        let scaled := convert.round_nearest(f64, step.count) * convert.exact(f64, clock.scale);
        clock.advanced = time.nanoseconds(convert.saturate(s64, math.round(scaled)));
    }
    clock.now = clock.now + clock.advanced;
    clock.steps = convert.saturate(u32, (clock.now - clock.stepped).count / step.count);
    clock.stepped = clock.stepped + step * convert.exact(s64, clock.steps);
    clock.steps_total += clock.steps;
    return clock.steps;
};

pub const game_time := fn() -> time.Duration {
    return held().now;
};

/// Either way forgets the steps asked for.
pub const game_pause_set := fn(is_paused: b8) {
    let clock := held();
    clock.requested = 0;
    if clock.is_paused != is_paused {
        clock.is_paused = is_paused;
        log.debug("game clock", .{ is_paused });
    }
};

pub const game_is_paused := fn() -> b8 {
    return held().is_paused or held().holds > 0;
};

/// Stands it still until the `game_release` that belongs to it, whatever else pauses or releases.
pub const game_hold := fn() {
    held().holds += 1;
};

pub const game_release := fn()
requires held().holds > 0
{
    held().holds -= 1;
};

/// How fast it moves while nothing holds it.
pub const game_scale := fn() -> f32 {
    return held().scale;
};

pub const game_scale_set := fn(scale: f32)
requires not math.is_nan(scale)
{
    let used := math.clamp(scale, 0.0 ..= SCALE_MAX);
    if used != scale {
        log.warn("the game clock's scale is out of range", .{ found = scale, most = SCALE_MAX, used });
    }
    held().scale = used;
};

/// Takes `count` steps although paused, one a tick. A game that is not paused ignores it.
pub const game_step := fn(count: u32 = 1) {
    if game_is_paused() {
        held().requested = math.add_saturate(held().requested, count);
    }
};

/// Between the last game step and the next, 0 to 1, for drawing what the game clock moves. It stands while paused.
pub const game_alpha := fn() -> f32 {
    let clock := held();
    let step := app.step();
    let mut ahead := convert.round_nearest(f64, (clock.now - clock.stepped).count);
    if not game_is_paused() {
        ahead += convert.round_nearest(f64, step.count) * convert.exact(f64, clock.scale * app.frame().alpha);
    }
    let span := convert.round_nearest(f64, step.count) * math.max(1.0, convert.exact(f64, clock.steps));
    return convert.round_nearest(f32, math.clamp(ahead / span, 0.0 ..= 1.0));
};

/// To its start, at full speed and running, as for a new game. What holds it still holds it.
pub const game_reset := fn() {
    let holds := held().holds;
    *held() = .{ holds };
};
