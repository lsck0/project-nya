//! Waiting: a `Cooldown` of one or more charges that come back one after another, and a `Timer` that fires once or
//! again and again. Both are plain values run by the step they are given, so they pause, save and replay with their
//! owner.
scope cooldown;

const .{ convert, live, math } := scope "std";
const stat := scope "engine/rules/stat";

pub const CHARGES_MAX: u32 = 1024;

pub const Cooldown := struct {
    duration_s: f32;
    charges_max: u32 = 1;
    charges: u32;
    /// Until the next charge, zero while all are there.
    remaining_s: f32 = 0.0;
    is_paused: b8 = false;
} requires duration_s > 0.0
    and math.is_finite(duration_s)
    and charges_max >= 1
    and charges_max <= CHARGES_MAX
    and charges <= charges_max
    and remaining_s >= 0.0
    and remaining_s <= duration_s;

/// Ready, with every charge.
pub const Cooldown.create := fn(duration_s: f32, charges_max: u32 = 1) -> Cooldown {
    return .{ duration_s, charges_max, charges = charges_max };
};

/// How much of a time may be missing and it is over all the same, as with a stat's modifiers: sixty steps of a sixtieth
/// add up to a little less than a second. Never more than half of it, so no time is over at its start.
const slack_of := fn(duration_s: f32) -> f32 {
    return math.min(stat.EXPIRY_EPSILON_S, duration_s * 0.5);
};

/// Runs it on and says how many charges came back. A long step gives as many as short ones of the same length in
/// all, give or take what the short ones lose to rounding.
pub const Cooldown.tick := fn(cooldown: *mut Cooldown, delta_s: f32) -> u32
requires delta_s >= 0.0 and math.is_finite(delta_s)
{
    if cooldown.is_paused {
        return 0;
    }
    let slack_s := slack_of(cooldown.duration_s);
    let mut regained: u32 = 0;
    let mut left_s := delta_s;
    while cooldown.charges < cooldown.charges_max and left_s + slack_s >= cooldown.remaining_s
        limit iterations CHARGES_MAX
        {
            left_s = math.max(0.0, left_s - cooldown.remaining_s);
            cooldown.charges += 1;
            cooldown.remaining_s = if cooldown.charges < cooldown.charges_max { cooldown.duration_s } else { 0.0 };
            regained += 1;
        }
    if cooldown.charges < cooldown.charges_max {
        cooldown.remaining_s -= left_s;
    }
    return regained;
};

/// Spends a charge, or says how long the next one takes.
pub const Cooldown.use := fn(
    cooldown: *mut Cooldown,
) -> Result(void, union { not_ready: struct { remaining_s: f32; }; }) {
    if cooldown.charges == 0 {
        return .error(.not_ready(.{ remaining_s = cooldown.remaining_s }));
    }
    // A charge on its way keeps its progress; only a full cooldown starts one.
    if cooldown.charges == cooldown.charges_max {
        cooldown.remaining_s = cooldown.duration_s;
    }
    cooldown.charges -= 1;
};

pub const Cooldown.is_ready := fn(cooldown: *Cooldown) -> b8 {
    return cooldown.charges > 0;
};

/// 0 with nothing back yet, 1 with every charge there, for a bar.
pub const Cooldown.share := fn(cooldown: *Cooldown) -> f32 {
    if cooldown.charges == cooldown.charges_max {
        return 1.0;
    }
    let along := 1.0 - cooldown.remaining_s / cooldown.duration_s;
    return (convert.round_nearest(f32, cooldown.charges) + along) / convert.round_nearest(f32, cooldown.charges_max);
};

pub const Cooldown.reset := fn(cooldown: *mut Cooldown) {
    cooldown.charges = cooldown.charges_max;
    cooldown.remaining_s = 0.0;
};

/// Takes on another length and number of charges, as when a definition changed under it. A charge under way keeps its
/// time as far as the new length allows, and one that a full cooldown gets room for takes its whole time.
pub const Cooldown.retune := fn(cooldown: *mut Cooldown, duration_s: f32, charges_max: u32)
requires duration_s > 0.0 and math.is_finite(duration_s) and charges_max >= 1 and charges_max <= CHARGES_MAX
{
    let charges := math.min(cooldown.charges, charges_max);
    let remaining_s := if charges == charges_max {
        0.0
    } else if cooldown.charges == cooldown.charges_max {
        duration_s
    } else {
        math.min(cooldown.remaining_s, duration_s)
    };
    *cooldown = .{ duration_s, charges_max, charges, remaining_s, is_paused = cooldown.is_paused };
};

const CHARGES: u64 = 0;
const NEXT_CHARGE: u64 = 1;
/// What `context.live` shows of it, see `show`.
pub const Cooldown.KIND: live.Kind = .{
    name = "cooldown",
    numbers = .{ .{ name = "charges", bound = .overwrites }, .{ name = "next charge in milliseconds" } },
    states = .{ "ready", "waiting", "paused" },
};

/// Writes the numbers into `object` for `context.live`. Whoever holds the cooldown opens the object with
/// `Cooldown.KIND` and keeps it beside the cooldown, never inside it, calls this on its own thread after the last
/// change of a frame and after a load, and closes the object where the cooldown ends.
pub const Cooldown.show := fn(cooldown: *Cooldown, object: live.Object) {
    context.live.capacity_set(object, CHARGES, cooldown.charges_max);
    context.live.set(object, CHARGES, cooldown.charges);
    context.live.set(object, NEXT_CHARGE, convert.saturate(u64, cooldown.remaining_s * 1000.0));
    context.live.state_set(object, if cooldown.is_paused { 2 } else if cooldown.is_ready() { 0 } else { 1 });
};

pub const Timer := struct {
    duration_s: f32;
    is_repeating: b8 = false;
    is_paused: b8 = false;
    elapsed_s: f32 = 0.0;
    /// How often since the last reset.
    fired: u64 = 0;
} requires duration_s > 0.0 and math.is_finite(duration_s) and elapsed_s >= 0.0 and math.is_finite(elapsed_s);

/// Runs it on and says how often it fired, more than once where a repeating one is shorter than the step.
pub const Timer.tick := fn(timer: *mut Timer, delta_s: f32) -> u64
requires delta_s >= 0.0 and math.is_finite(delta_s)
{
    if timer.is_paused or timer.is_done() {
        return 0;
    }
    let elapsed_s := timer.elapsed_s + delta_s;
    let slack_s := slack_of(timer.duration_s);
    if elapsed_s + slack_s < timer.duration_s {
        timer.elapsed_s = elapsed_s;
        return 0;
    }
    if not timer.is_repeating {
        timer.elapsed_s = timer.duration_s;
        timer.fired += 1;
        return 1;
    }
    // Divided, not walked: a short timer under a long stall would spin for every firing.
    let count := convert.saturate(u64, math.floor((elapsed_s + slack_s) / timer.duration_s));
    let rest_s := elapsed_s - convert.round_nearest(f32, count) * timer.duration_s;
    timer.elapsed_s = math.clamp(rest_s, 0.0 ..= timer.duration_s);
    timer.fired = math.add_saturate(timer.fired, count);
    return count;
};

/// Whether it fired its one time. A repeating one is never done.
pub const Timer.is_done := fn(timer: *Timer) -> b8 {
    return not timer.is_repeating and timer.fired > 0;
};

pub const Timer.share := fn(timer: *Timer) -> f32 {
    return math.min(1.0, timer.elapsed_s / timer.duration_s);
};

/// From the start; a paused one stays paused.
pub const Timer.reset := fn(timer: *mut Timer) {
    timer.elapsed_s = 0.0;
    timer.fired = 0;
};

const FIRED: u64 = 0;
const ELAPSED: u64 = 1;
/// What `context.live` shows of it, see `show`.
pub const Timer.KIND: live.Kind = .{
    name = "timer",
    numbers = .{ .{ name = "fired" }, .{ name = "elapsed in milliseconds", bound = .overwrites } },
    states = .{ "running", "paused", "done" },
};

/// Writes the numbers into `object` for `context.live`. Whoever holds the timer opens the object with `Timer.KIND` and
/// keeps it beside the timer, never inside it, calls this on its own thread after the last change of a frame and after
/// a load, and closes the object where the timer ends.
pub const Timer.show := fn(timer: *Timer, object: live.Object) {
    context.live.set(object, FIRED, timer.fired);
    context.live.capacity_set(object, ELAPSED, convert.saturate(u64, timer.duration_s * 1000.0));
    context.live.set(object, ELAPSED, convert.saturate(u64, timer.elapsed_s * 1000.0));
    context.live.state_set(object, if timer.is_done() { 2 } else if timer.is_paused { 1 } else { 0 });
};
