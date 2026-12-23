//! Health, damage and healing. A hit never reaches past death, a blocked one says why, and a landed one carries the
//! steps from what was dealt out to what was taken.
//!
//! ```nya
//! let mut health: health.Health(Damage) = .{ current = 100.0, maximum = 100.0 };
//! health.resistances[.fire] = 0.5;
//! let result := health.hit(.{ kind = .fire, amount = 30.0, source = dragon })!;
//! if let .landed(hit) := result and hit.is_fatal { ... }
//! ```
scope health;

const .{ convert, live, math } := scope "std";
const explain := scope "engine/rules/explain";
const keyed := scope "std/keyed";

pub const Health := struct(Damage: type) {
    current: f32;
    maximum: f32;
    /// The share of each kind that is not taken: 1 is immune, below 0 is weak against it.
    resistances: keyed.Keyed(Damage, f32) = .{};
    /// How long a hit protects from the next.
    invulnerable_after_hit_s: f32 = 0.0;
    invulnerable_s: f32 = 0.0;
} requires Damage: Enumeration
    and math.is_finite(current)
    and maximum > 0.0
    and math.is_finite(maximum)
    and invulnerable_after_hit_s >= 0.0
    and invulnerable_s >= 0.0;

/// Whether every resistance is a number, for health read from a save. The clause says the rest.
pub const Health.verify := fn(health: *Health($Damage)) -> Result(void, union { corrupt: Damage; }) {
    for (kind, resistance) in health.resistances {
        if not math.is_finite(*resistance) {
            return .error(.corrupt(kind));
        }
    }
};

pub const Hit := struct(Damage: type, Source: type) {
    kind: Damage;
    amount: f32;
    source: Source;
    /// Handed on with the result for whoever moves the body and holds the clock.
    knockback: f32x3 = .{ 0.0, 0.0, 0.0 };
    hitstop_s: f32 = 0.0;
};

/// What took part in a hit, for its steps.
pub const Cause := enum {
    dealt_out;
    resistance;
    /// No more than was left.
    health_left;
};

pub const Landed := struct(Damage: type, Source: type) {
    hit: Hit(Damage, Source);
    /// What was taken, and how it came from the hit's amount.
    dealt: explain.Steps(Cause, 3);
    /// True once per life.
    is_fatal: b8;
};

pub const HitResult := union(Damage: type, Source: type) {
    landed: Landed(Damage, Source);
    refused_dead;
    refused_invulnerable: struct { remaining_s: f32; };
};

/// A hit that takes nothing, as one that a resistance brings to 0, lands and starts no invulnerable time: whoever
/// stands in a fire that does not burn them is not safe from swords.
pub const Health.hit := fn(
    health: *mut Health($Damage),
    hit: Hit(Damage, $Source),
) -> Result(HitResult(Damage, Source), union { invalid_amount; }) {
    if not (hit.amount >= 0.0 and math.is_finite(hit.amount)) {
        return .error(.invalid_amount);
    }
    if health.is_dead() {
        return .value(.refused_dead);
    }
    if health.is_invulnerable() {
        return .value(.refused_invulnerable(.{ remaining_s = health.invulnerable_s }));
    }
    let mut dealt: explain.Steps(Cause, 3) = .{};
    dealt.take(.base, .some(.dealt_out), hit.amount, hit.amount);
    let resistance := math.min(health.resistances[hit.kind], 1.0);
    if resistance != 0.0 {
        dealt.take(.factor, .some(.resistance), 1.0 - resistance, hit.amount * (1.0 - resistance));
    }
    if dealt.value > health.current {
        dealt.take(.bound, .some(.health_left), health.current, health.current);
    }
    let left := health.current - dealt.value;
    // Said as what must hold to live, here and in `is_dead`, so a NaN is no life without an end.
    let is_fatal := not (left > 0.0);
    health.current = if is_fatal { 0.0 } else { left };
    if dealt.value > 0.0 {
        health.invulnerable_s = health.invulnerable_after_hit_s;
    }
    return .value(.landed(.{ hit, dealt, is_fatal }));
};

/// Heals up to the maximum and returns by how much. The dead stay dead; `reset` is what revives.
pub const Health.heal := fn(health: *mut Health($Damage), amount: f32) -> Result(f32, union { invalid_amount; }) {
    if not (amount >= 0.0 and math.is_finite(amount)) {
        return .error(.invalid_amount);
    }
    if health.is_dead() {
        return .value(0.0);
    }
    let healed := math.min(amount, math.max(health.maximum - health.current, 0.0));
    health.current += healed;
    return .value(healed);
};

pub const Health.tick := fn(health: *mut Health($Damage), delta_s: f32)
requires delta_s >= 0.0
{
    health.invulnerable_s = math.max(health.invulnerable_s - delta_s, 0.0);
};

pub const Health.is_dead := fn(health: *Health($Damage)) -> b8 {
    return not (health.current > 0.0);
};

pub const Health.is_invulnerable := fn(health: *Health($Damage)) -> b8 {
    return health.invulnerable_s > 0.0;
};

pub const Health.share := fn(health: *Health($Damage)) -> f32 {
    return math.clamp(health.current / health.maximum, 0.0 ..= 1.0);
};

/// Full and vulnerable: a spawn, a revival.
pub const Health.reset := fn(health: *mut Health($Damage)) {
    health.current = health.maximum;
    health.invulnerable_s = 0.0;
};

const LEFT: u64 = 0;
const INVULNERABLE: u64 = 1;
/// What `context.live` shows of it, see `show`.
pub const Health.KIND: live.Kind = .{
    name = "health",
    numbers = .{ .{ name = "left in thousandths", bound = .overwrites }, .{ name = "invulnerable in milliseconds" } },
    states = .{ "alive", "invulnerable", "dead" },
};

/// Writes the numbers into `object` for `context.live`. Whoever holds the health opens the object with `Health.KIND`
/// and keeps it beside the health, never inside it, calls this on its own thread after the last change of a frame and
/// after a load, and closes the object where the health ends. One is for a creature somebody watches, not for every one
/// of a crowd.
pub const Health.show := fn(health: *Health($Damage), object: live.Object) {
    context.live.capacity_set(object, LEFT, convert.saturate(u64, health.maximum * 1000.0));
    context.live.set(object, LEFT, convert.saturate(u64, health.current * 1000.0));
    context.live.set(object, INVULNERABLE, convert.saturate(u64, health.invulnerable_s * 1000.0));
    context.live.state_set(object, if health.is_dead() { 2 } else if health.is_invulnerable() { 1 } else { 0 });
};

/// The short freeze of a heavy hit. It takes the program's fixed step and gives the game's, none while it holds. A
/// frame's time has no place here: the freeze would end at another tick on each machine and in each replay.
///
/// ```nya
/// const STEP_S: f32 = 1.0 / 60.0;
/// while clock.step_due() {
///     game.step(hitstop.tick(STEP_S));
/// }
/// ```
pub const Hitstop := struct {
    left_s: f32 = 0.0;
} requires left_s >= 0.0 and math.is_finite(left_s);

/// The longer of what is left and `duration_s`, so a light hit never cuts a heavy one's freeze short.
pub const Hitstop.start := fn(hitstop: *mut Hitstop, duration_s: f32)
requires duration_s >= 0.0 and math.is_finite(duration_s)
{
    hitstop.left_s = math.max(hitstop.left_s, duration_s);
};

/// Runs the freeze down by one step and returns the one the game takes: nothing of one the freeze reached into.
pub const Hitstop.tick := fn(hitstop: *mut Hitstop, delta_s: f32) -> f32
requires delta_s >= 0.0
{
    if not hitstop.is_running() {
        return delta_s;
    }
    hitstop.left_s = math.max(hitstop.left_s - delta_s, 0.0);
    return 0.0;
};

pub const Hitstop.is_running := fn(hitstop: *Hitstop) -> b8 {
    return hitstop.left_s > 0.0;
};

const HITSTOP_LEFT: u64 = 0;
/// What `context.live` shows of it, see `show`.
pub const Hitstop.KIND: live.Kind = .{
    name = "hitstop",
    numbers = .{ .{ name = "left in milliseconds" } },
    states = .{ "running", "frozen" },
};

/// Writes what is left into `object` for `context.live`. Whoever holds the freeze opens the object with `Hitstop.KIND`
/// and keeps it beside the freeze, never inside it, calls this on its own thread after the last change of a frame and
/// after a load, and closes the object where the freeze ends.
pub const Hitstop.show := fn(hitstop: *Hitstop, object: live.Object) {
    context.live.set(object, HITSTOP_LEFT, convert.saturate(u64, hitstop.left_s * 1000.0));
    context.live.state_set(object, if hitstop.is_running() { 1 } else { 0 });
};
