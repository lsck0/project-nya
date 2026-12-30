//! Abilities: a cost, a cooldown with charges, a cast that takes time and can be broken off, and a shape in the world.
//! What a cast does to those it reaches is the program's: the cast names its statuses and its damage.
//!
//! ```nya
//! let cast := abilities.begin(&ABILITIES, .fireball, .{ origin, direction }, fn[mana](cost) mana.pay(cost.amount))!;
//! let step := abilities.tick(&ABILITIES, delta_s, is_stunned);
//! if let .some(cast) := step and cast.state == .completed { ... }
//! ```
scope ability;

const .{ convert, list, live, math } := scope "std";
const cooldown := scope "engine/rules/cooldown";
const keyed := scope "std/keyed";

pub const HELD_MAX: u64 = 8;
pub const STATUSES_MAX: u64 = 4;
pub const COOLDOWN_MAX_S: f32 = 3600.0;
pub const CHARGES_MAX: u32 = 99;
pub const CAST_MAX_S: f32 = 60.0;
pub const RANGE_MAX: f32 = 10000.0;

/// A direction shorter than this points nowhere, and a target nearer than this stands at the tip of the cone.
const DIRECTION_MIN: f32 = 0.000001;
/// So a cast made of many short steps ends with the last of them.
const CAST_EPSILON_S: f32 = 0.0001;

/// Where an ability lands, each shape with the numbers it has and no others.
pub const Targeting := union {
    self;
    point: struct { range: f32; };
    /// Everything within `range` and half of `angle_degrees` to either side.
    cone: struct { range: f32; angle_degrees: f32; };
    /// Around a point within `range`, or around the caster where that is 0.
    area: struct { radius: f32; range: f32 = 0.0; };
    /// The program flies it, as with `engine/gameplay/projectile`.
    projectile: struct { range: f32; radius: f32 = 0.0; };
};

pub const Definition := struct(Resource: type, Status: type, Damage: type) {
    cooldown_s: f32 = 1.0;
    charges: u32 = 1;
    /// 0 casts at once.
    cast_s: f32 = 0.0;
    cost: ?struct { resource: Resource; amount: f32; } = .none;
    targeting: Targeting = .self;
    statuses: Slice(*Status) = .{};
    damage: ?struct { kind: Damage; amount: f32; } = .none;
};

pub const Problem := union {
    cooldown;
    charges;
    cast;
    cost;
    /// A range, radius or angle outside its bounds.
    targeting;
    /// More than `STATUSES_MAX`, or one twice.
    statuses;
    damage;
};

const is_within := fn(value: f32, maximum: f32) -> b8 {
    return value > 0.0 and value <= maximum;
};

const Targeting.is_valid := fn(targeting: Targeting) -> b8 {
    return switch targeting {
        case .self: { true };
        case .point(shape): { is_within(shape.range, RANGE_MAX) };
        case .cone(shape): { is_within(shape.range, RANGE_MAX) and is_within(shape.angle_degrees, 360.0) };
        case .area(shape): {
            is_within(shape.radius, RANGE_MAX) and (shape.range == 0.0 or is_within(shape.range, RANGE_MAX))
        };
        case .projectile(shape): {
            is_within(shape.range, RANGE_MAX) and (shape.radius == 0.0 or is_within(shape.radius, RANGE_MAX))
        };
    };
};

pub const Definition.check := fn(
    definition: *Definition($Resource, $Status, $Damage),
) -> Result(void, union { invalid: Problem; }) {
    if not is_within(definition.cooldown_s, COOLDOWN_MAX_S) {
        return .error(.invalid(.cooldown));
    }
    if definition.charges == 0 or definition.charges > CHARGES_MAX {
        return .error(.invalid(.charges));
    }
    if not (definition.cast_s >= 0.0 and definition.cast_s <= CAST_MAX_S) {
        return .error(.invalid(.cast));
    }
    if let .some(cost) := definition.cost and not is_within(cost.amount, f32.maximum) {
        return .error(.invalid(.cost));
    }
    if not definition.targeting.is_valid() {
        return .error(.invalid(.targeting));
    }
    if definition.statuses.count > STATUSES_MAX {
        return .error(.invalid(.statuses));
    }
    for position in 0 .. definition.statuses.count {
        for earlier in 0 .. position {
            if definition.statuses[earlier] == definition.statuses[position] {
                return .error(.invalid(.statuses));
            }
        }
    }
    if let .some(damage) := definition.damage and not is_within(damage.amount, f32.maximum) {
        return .error(.invalid(.damage));
    }
};

/// Every ability a program has, checked: `const ABILITIES := ability.Definitions(...).create(TABLE)!;`.
@opaque
pub const Definitions := struct(Ability: type, Resource: type, Status: type, Damage: type) {
    table: keyed.Keyed(Ability, Definition(Resource, Status, Damage));
};

pub const Definitions.create := fn(
    table: keyed.Keyed($Ability, Definition($Resource, $Status, $Damage)),
) -> Result(
    Definitions(Ability, Resource, Status, Damage),
    union { invalid: struct { ability: String; problem: Problem; }; },
) {
    for (name, definition) in table {
        if let .error(.invalid(problem)) := definition.check() {
            return .error(.invalid(.{ ability = keyed.name_of(name), problem }));
        }
    }
    return .value(.{ table });
};

pub const Definitions.get := fn(
    definitions: *Definitions($Ability, $Resource, $Status, $Damage),
    ability: Ability,
) -> *Definition(Resource, Status, Damage) {
    return &definitions.table[ability];
};

/// Where a caster stands and aims. `direction` serves cones and projectiles, `point` points and areas.
pub const Aim := struct {
    origin: f32x3 = .{ 0.0, 0.0, 0.0 };
    direction: f32x3 = .{ 0.0, 0.0, 0.0 };
    point: f32x3 = .{ 0.0, 0.0, 0.0 };
};

pub const Held := struct(Ability: type) {
    ability: Ability;
    cooldown: cooldown.Cooldown;
};

const Casting := struct(Ability: type) {
    ability: Ability;
    aim: Aim;
    elapsed_s: f32 = 0.0;
} requires elapsed_s >= 0.0 and math.is_finite(elapsed_s);

/// The abilities of one caster, who casts one at a time.
pub const Abilities := struct(Ability: type) {
    /// In the order they were given, the order of a hotbar.
    held: list.Fixed(Held(Ability), HELD_MAX) = .{};
    casting: ?Casting(Ability) = .none;
};

/// Whether it holds each ability once and casts one of them at a place, for abilities read from a save.
pub const Abilities.verify := fn(abilities: *Abilities($Ability)) -> Result(void, union { corrupt: Ability; }) {
    for position in 0 .. abilities.held.count {
        for earlier in 0 .. position {
            if abilities.held[earlier].ability == abilities.held[position].ability {
                return .error(.corrupt(abilities.held[position].ability));
            }
        }
    }
    if let .some(casting) := abilities.casting {
        let aim := casting.aim;
        let is_aimed := math.is_finite(aim.origin) and math.is_finite(aim.direction) and math.is_finite(aim.point);
        if not is_aimed or abilities.find(casting.ability) is .none {
            return .error(.corrupt(casting.ability));
        }
    }
};

pub const CastState := enum {
    casting;
    completed;
    /// Broken off. What it cost stays spent.
    cancelled;
};

pub const Cast := struct(Ability: type, Resource: type, Status: type, Damage: type) {
    ability: Ability;
    state: CastState;
    /// How far along, 0 to 1.
    share: f32;
    /// Its direction of length one, its point within range.
    aim: Aim;
    /// In the table of definitions, which an edit under a running game changes in its place.
    definition: *Definition(Resource, Status, Damage);
};

pub const Abilities.add := fn(
    abilities: *mut Abilities($Ability),
    definitions: *Definitions(Ability, $Resource, $Status, $Damage),
    ability: Ability,
) -> Result(void, union { held_already; full; }) {
    if abilities.find(ability) is .some(_) {
        return .error(.held_already);
    }
    let definition := definitions.get(ability);
    let ready := cooldown.Cooldown.create(definition.cooldown_s, definition.charges);
    abilities.held.push(.{ ability, cooldown = ready })!;
};

/// Takes it away and breaks its cast off. The others keep their order. Says whether it was held.
pub const Abilities.remove := fn(abilities: *mut Abilities($Ability), ability: Ability) -> b8 {
    if let .some(casting) := abilities.casting and casting.ability == ability {
        abilities.casting = .none;
    }
    let before := abilities.held.count;
    abilities.held.retain(fn[ability](held) held.ability != ability);
    return abilities.held.count < before;
};

pub const Abilities.find := fn(abilities: *Abilities($Ability), ability: Ability) -> ?*Held(Ability) {
    for held in abilities.held {
        if held.ability == ability {
            return .some(held);
        }
    }
    return .none;
};

/// Every charge back and no cast: a new life.
pub const Abilities.reset := fn(abilities: *mut Abilities($Ability)) {
    for held in &mut abilities.held {
        held.cooldown.reset();
    }
    abilities.casting = .none;
};

/// Begins a cast, or finishes one that takes no time. `pay` takes the cost from the caster and says whether it could;
/// it is asked last, so nothing else refuses a cast that was paid for.
pub const Abilities.begin := fn(
    abilities: *mut Abilities($Ability),
    definitions: *Definitions(Ability, $Resource, $Status, $Damage),
    ability: Ability,
    aim: Aim,
    $pay: fn(resource: Resource, amount: f32) -> b8,
) -> Result(
    Cast(Ability, Resource, Status, Damage),
    union {
        not_held;
        /// Another cast is under way.
        casting: Ability;
        not_ready: struct { remaining_s: f32; };
        aimed_nowhere;
        cannot_pay;
    },
) {
    let definition := definitions.get(ability);
    if let .some(casting) := abilities.casting {
        return .error(.casting(casting.ability));
    }
    for held in &mut abilities.held {
        if held.ability != ability {
            continue;
        }
        cooldown_follow(&mut held.cooldown, definition);
        if not held.cooldown.is_ready() {
            return .error(.not_ready(.{ remaining_s = held.cooldown.remaining_s }));
        }
        let placed := aim_place(definition.targeting, aim).or_error(.aimed_nowhere)!;
        if let .some(cost) := definition.cost and not pay(cost.resource, cost.amount) {
            return .error(.cannot_pay);
        }
        held.cooldown.use()!;
        let is_instant := definition.cast_s == 0.0;
        if not is_instant {
            abilities.casting = .some(.{ ability, aim = placed });
        }
        return .value(
            .{
                ability,
                state = if is_instant { .completed } else { .casting },
                share = if is_instant { 1.0 } else { 0.0 },
                aim = placed,
                definition,
            },
        );
    }
    return .error(.not_held);
};

/// Runs cooldowns and the cast on by one step and returns the cast as it now stands, `.none` when there is none. The
/// cast of an ability that is not held any more is broken off.
pub const Abilities.tick := fn(
    abilities: *mut Abilities($Ability),
    definitions: *Definitions(Ability, $Resource, $Status, $Damage),
    delta_s: f32,
    is_broken_off: b8 = false,
) -> ?Cast(Ability, Resource, Status, Damage)
requires delta_s >= 0.0 and math.is_finite(delta_s)
{
    for held in &mut abilities.held {
        cooldown_follow(&mut held.cooldown, definitions.get(held.ability));
        _ = held.cooldown.tick(delta_s);
    }
    let .some(casting) := abilities.casting else {
        return .none;
    };
    // The definition as it is now, so an edit under a running cast counts for how it ends.
    let definition := definitions.get(casting.ability);
    let is_cancelled := is_broken_off or abilities.find(casting.ability) is .none;
    let elapsed_s := if is_cancelled { casting.elapsed_s } else { casting.elapsed_s + delta_s };
    let state: CastState = if is_cancelled {
        .cancelled
    } else if elapsed_s + CAST_EPSILON_S >= definition.cast_s {
        .completed
    } else {
        .casting
    };
    abilities.casting = if state == .casting {
        .some(.{ ability = casting.ability, aim = casting.aim, elapsed_s })
    } else {
        .none
    };
    let is_whole := state == .completed or definition.cast_s == 0.0;
    return .some(
        .{
            ability = casting.ability,
            state,
            share = if is_whole { 1.0 } else { math.min(1.0, elapsed_s / definition.cast_s) },
            aim = casting.aim,
            definition,
        },
    );
};

const cooldown_follow := fn(held: *mut cooldown.Cooldown, definition: *Definition($Resource, $Status, $Damage)) {
    if held.duration_s != definition.cooldown_s or held.charges_max != definition.charges {
        held.retune(definition.cooldown_s, definition.charges);
    }
};

/// `.none` where a direction is needed and none is given, and where a place or a direction is no number.
const aim_place := fn(targeting: Targeting, aim: Aim) -> ?Aim {
    if not (math.is_finite(aim.origin) and math.is_finite(aim.direction) and math.is_finite(aim.point)) {
        return .none;
    }
    let nowhere: f32x3 = .{ 0.0, 0.0, 0.0 };
    switch targeting {
        case .self: { return .some(.{ origin = aim.origin, direction = nowhere, point = aim.origin }); };
        case .cone(_), .projectile(_): {
            if math.length(aim.direction) <= DIRECTION_MIN {
                return .none;
            }
            return .some(.{ origin = aim.origin, direction = math.normalize(aim.direction), point = aim.origin });
        };
        case .point(shape): {
            return .some(.{ origin = aim.origin, direction = nowhere, point = point_within(aim, shape.range) });
        };
        case .area(shape): {
            return .some(.{ origin = aim.origin, direction = nowhere, point = point_within(aim, shape.range) });
        };
    }
};

/// Past the range the edge toward the point is meant, so a click too far still casts.
const point_within := fn(aim: Aim, range: f32) -> f32x3 {
    if math.length(aim.point - aim.origin) <= range {
        return aim.point;
    }
    // By halves, since the way between two far places may be longer than an `f32` holds.
    let direction := math.normalize_or(aim.point * 0.5 - aim.origin * 0.5, .{ 0.0, 0.0, 0.0 });
    return aim.origin + direction * range;
};

/// The sphere that holds everything the cast can reach, to ask the world for.
pub const Cast.reach := fn(cast: *Cast($Ability, $Resource, $Status, $Damage)) -> (f32x3, f32) {
    return switch cast.definition.targeting {
        case .self: { (cast.aim.origin, 0.0) };
        case .point(_): { (cast.aim.point, 0.0) };
        case .cone(shape): { (cast.aim.origin, shape.range) };
        case .area(shape): { (cast.aim.point, shape.radius) };
        case .projectile(shape): { (cast.aim.origin, shape.range + shape.radius) };
    };
};

/// Whether a cone or an area covers `position`. The other shapes cover none.
pub const Cast.contains := fn(cast: *Cast($Ability, $Resource, $Status, $Damage), position: f32x3) -> b8 {
    switch cast.definition.targeting {
        case .area(shape): { return math.length(position - cast.aim.point) <= shape.radius; };
        case .cone(shape): {
            let offset := position - cast.aim.origin;
            let distance := math.length(offset);
            if distance > shape.range {
                return false;
            }
            if distance <= DIRECTION_MIN {
                return true;
            }
            let along := math.dot(offset / distance, cast.aim.direction);
            return along >= math.cos(math.radians(shape.angle_degrees * 0.5)) - DIRECTION_MIN;
        };
        case .self, .point(_), .projectile(_): { return false; };
    }
};

const HELD: u64 = 0;
const NOT_READY: u64 = 1;
const NEXT_CHARGE: u64 = 2;
const CAST: u64 = 3;
/// What `context.live` shows of it, see `show`.
pub const Abilities.KIND: live.Kind = .{
    name = "abilities",
    numbers = .{
        .{ name = "held", bound = .refuses },
        .{ name = "not ready" },
        .{ name = "next charge in milliseconds" },
        .{ name = "cast so far in milliseconds" },
    },
    states = .{ "idle", "casting" },
};

/// Writes the counts into `object` for `context.live`. Whoever holds the abilities opens the object with
/// `Abilities.KIND` and keeps it beside the abilities, never inside them, calls this on its own thread after the last
/// change of a frame and after a load, and closes the object where the abilities end. One is for a creature somebody
/// watches, not for every one of a crowd.
pub const Abilities.show := fn(abilities: *Abilities($Ability), object: live.Object) {
    let mut not_ready: u64 = 0;
    let mut next_s: f32 = 0.0;
    for held in abilities.held {
        let remaining_s := held.cooldown.remaining_s;
        if not held.cooldown.is_ready() {
            not_ready += 1;
        }
        if remaining_s > 0.0 and (next_s == 0.0 or remaining_s < next_s) {
            next_s = remaining_s;
        }
    }
    let cast_s := if let .some(casting) := abilities.casting { casting.elapsed_s } else { 0.0 };
    context.live.capacity_set(object, HELD, HELD_MAX);
    context.live.set(object, HELD, abilities.held.count);
    context.live.set(object, NOT_READY, not_ready);
    context.live.set(object, NEXT_CHARGE, convert.saturate(u64, next_s * 1000.0));
    context.live.set(object, CAST, convert.saturate(u64, cast_s * 1000.0));
    context.live.state_set(object, if abilities.casting is .some(_) { 1 } else { 0 });
};
