//! Projectiles that never fly through anything: each step is cast as a ray and then cast on, through what it pierces
//! and off what it bounces from, until the step is used up. What a hit does is the program's; the pool says what was
//! hit.
//!
//! ```nya
//! let mut shots := projectile.Pool(Entity, Damage).create(memory, .{});
//! _ = shots.spawn(.{ position, velocity, kind = .arrow, damage = 12.0, owner = .some(archer) })!;
//! for hit in shots.tick(delta_s, gravity, fn[physics](ray) physics.cast(ray), fn[monsters](entity) place_of(entity)) {
//!     ...
//! }
//! ```
//!
//! A `Pool` goes back in time with the world, so a program puts it into the struct that `engine/rewind` keeps.
scope projectile;

const arena := scope "std/arena";
const error := scope "std/error";
const .{ convert, handle, hash, list, live, log, math, meta } := scope "std";
const values := scope "engine/world/value";

/// How many things one projectile remembers having gone through.
pub const PIERCED_MAX: u64 = 8;
/// How often one is cast in one step. One that needs more stops where its last ray ended and goes on in the next.
pub const CASTS_MAX: u32 = 8;
/// How far past a surface it goes on, so the next ray does not meet the same one.
const SKIN: f32 = 0.001;

pub const Options := struct {
    name: String = "projectiles";
    /// The most that fly at once.
    capacity: u32 = 256;
    /// The most hits one step tells of. The rest still happen, and are counted.
    hits_max: u32 = 128;
};

pub const Homing := struct(Entity: type) {
    turn_radians_per_s: f32;
    /// Flown to while it has a place, `point` otherwise.
    entity: ?Entity = .none;
    point: f32x3 = .{ 0.0, 0.0, 0.0 };
};

pub const Projectile := struct(Entity: type, Damage: type) {
    position: f32x3;
    velocity: f32x3;
    kind: Damage;
    damage: f32;
    /// Never hit by it.
    owner: ?Entity = .none;
    lifetime_s: f32 = 5.0;
    /// The share of the world's gravity that pulls it.
    gravity_scale: f32 = 0.0;
    /// Which layers it meets, handed to the cast.
    layers: u64 = u64.maximum;
    homing: ?Homing(Entity) = .none;
    /// How many entities it goes through, then how often it bounces, before it stops.
    pierce: u32 = 0;
    bounce: u32 = 0;
    /// The share of its speed a bounce keeps.
    restitution: f32 = 1.0;
    /// What it went through already, kept by the pool. `spawn` begins it empty.
    pierced: list.Fixed(Entity, PIERCED_MAX) = .{};
};

pub const Ray := struct {
    origin: f32x3;
    /// The way to go, its length the distance.
    translation: f32x3;
    layers: u64;
};

/// What a ray met first. `entity` is `.none` for the ground, which nothing pierces.
pub const Met := struct(Entity: type) {
    entity: ?Entity;
    point: f32x3;
    normal: f32x3;
};

pub const Outcome := enum {
    pierced;
    bounced;
    stopped;
};

pub const Hit := struct(Entity: type, Damage: type) {
    projectile: handle.Handle(Projectile(Entity, Damage));
    owner: ?Entity;
    met: Met(Entity);
    /// As it came in.
    velocity: f32x3;
    kind: Damage;
    damage: f32;
    outcome: Outcome;
};

const KIND: live.Kind = .{
    name = "projectiles",
    numbers = .{ .{ name = "flying" }, .{ name = "hits" }, .{ name = "hits not told of", bound = .overwrites } },
};
const FLYING: u64 = 0;
const HITS: u64 = 1;
const HITS_DROPPED: u64 = 2;

pub const Pool := struct(Entity: type, Damage: type) {
    flying: handle.Pool(Projectile(Entity, Damage));
    hits: list.DynamicArray(Hit(Entity, Damage));
    capacity: u32;
    hits_max: u32;
    hits_dropped: u64 = 0;
    /// A full pool is logged once until `clear`; `context.live` counts every shot refused.
    is_full_logged: b8 = false;
    object: live.Object = .{};
} requires Entity: Equatable;

/// It takes the room for all of `capacity` here, or at the first shots where that fails. `memory` is not an arena that
/// another part of a history puts back whole, as physics does with its own.
pub const Pool.create := fn(
    memory: *mut arena.Arena,
    options: Options = .{},
    site: meta.Location = meta.caller(),
) -> Pool($Entity, $Damage) {
    let object := context.live.open(&KIND, options.name, site);
    context.live.capacity_set(object, FLYING, options.capacity);
    let mut flying := handle.Pool(Projectile(Entity, Damage)).create(memory, site);
    if flying.reserve(options.capacity) is .error(_) {
        log.warn("no memory for all projectiles at once", .{ pool = options.name, capacity = options.capacity });
    }
    return .{
        flying,
        hits = list.DynamicArray(Hit(Entity, Damage)).create(memory, site),
        capacity = options.capacity,
        hits_max = options.hits_max,
        object,
    };
};

#resource.Release
pub const Pool.destroy := fn(pool: *mut Pool($Entity, $Damage)) {
    // Shots still in the air when a level ends are no leak.
    pool.clear();
    pool.flying.destroy();
    context.live.close(pool.object);
    pool.object = .{};
};

pub const Pool.clear := fn(pool: *mut Pool($Entity, $Damage)) {
    for (shot, _) in &mut pool.flying {
        pool.flying.free(shot);
    }
    pool.is_full_logged = false;
    context.live.set(pool.object, FLYING, 0);
};

pub const Pool.spawn := fn(
    pool: *mut Pool($Entity, $Damage),
    projectile: Projectile(Entity, Damage),
    site: meta.Location = meta.caller(),
) -> Result(
    handle.Handle(Projectile(Entity, Damage)),
    union { full; invalid: union { lifetime; restitution; turn; place; gravity; damage; }; out_of_memory; },
) {
    // Said as what must hold, so a NaN fails each one too.
    if not (projectile.lifetime_s > 0.0 and math.is_finite(projectile.lifetime_s)) {
        return .error(.invalid(.lifetime));
    }
    if not (projectile.restitution >= 0.0 and projectile.restitution <= 1.0) {
        return .error(.invalid(.restitution));
    }
    if let .some(homing) := projectile.homing {
        if not (homing.turn_radians_per_s >= 0.0 and math.is_finite(homing.turn_radians_per_s)) {
            return .error(.invalid(.turn));
        }
        if not math.is_finite(homing.point) {
            return .error(.invalid(.place));
        }
    }
    if not math.is_finite(projectile.gravity_scale) {
        return .error(.invalid(.gravity));
    }
    if not math.is_finite(projectile.damage) {
        return .error(.invalid(.damage));
    }
    if not (math.is_finite(projectile.position) and math.is_finite(projectile.velocity)) {
        return .error(.invalid(.place));
    }
    if pool.flying.count >= pool.capacity {
        if not pool.is_full_logged {
            pool.is_full_logged = true;
            log.warn("no room for a projectile, further ones are only counted", .{ capacity = pool.capacity });
        }
        context.live.failed(pool.object, "full");
        return .error(.full);
    }
    let mut started := projectile;
    started.pierced = .{};
    let spawned := pool.flying.insert(started, site)!;
    context.live.set(pool.object, FLYING, pool.flying.count);
    return .value(spawned);
};

/// Takes it out of the air. One that is gone already is left be.
pub const Pool.despawn := fn(pool: *mut Pool($Entity, $Damage), projectile: handle.Handle(Projectile(Entity, Damage))) {
    if pool.flying.contains(projectile) {
        pool.flying.free(projectile);
        context.live.set(pool.object, FLYING, pool.flying.count);
    }
};

/// Flies every projectile one step and returns what they met, in the order it happened to each, good until the next
/// step. `cast` answers a ray, `place_of` says where a homing target is, `.none` once it is gone.
@trace("projectile.tick")
pub const Pool.tick := fn(
    pool: *mut Pool($Entity, $Damage),
    delta_s: f32,
    gravity: f32x3,
    $cast: fn(ray: Ray) -> ?Met(Entity),
    $place_of: fn(entity: Entity) -> ?f32x3,
) -> Slice(*Hit(Entity, Damage))
requires delta_s >= 0.0 and math.is_finite(delta_s) and math.is_finite(gravity)
{
    pool.hits.clear();
    let dropped_before := pool.hits_dropped;
    for (shot, projectile) in &mut pool.flying {
        projectile.turn(delta_s, place_of);
        projectile.velocity += gravity * (projectile.gravity_scale * delta_s);
        // One that a huge pull has taken past every number is nowhere, and nothing could cast it.
        let is_flying := math.is_finite(projectile.velocity)
            and pool.sweep(shot, projectile, delta_s, cast)
            and math.is_finite(projectile.position);
        projectile.lifetime_s -= delta_s;
        if not is_flying or projectile.lifetime_s <= 0.0 {
            pool.flying.free(shot);
        }
    }
    if pool.hits_dropped > dropped_before {
        log.warn(
            "more projectile hits in one step than it tells of",
            .{ told = pool.hits.items.count, dropped = pool.hits_dropped - dropped_before },
        );
    }
    context.live.set(pool.object, FLYING, pool.flying.count);
    context.live.set(pool.object, HITS, pool.hits.items.count);
    context.live.set(pool.object, HITS_DROPPED, pool.hits_dropped);
    return pool.hits.items;
};

/// Turns toward the target by at most what the step allows and keeps the speed. A target at no place turns nothing.
const Projectile.turn := fn(
    projectile: *mut Projectile($Entity, $Damage),
    delta_s: f32,
    $place_of: fn(entity: Entity) -> ?f32x3,
) {
    let .some(homing) := projectile.homing else {
        return;
    };
    let mut target := homing.point;
    if let .some(entity) := homing.entity and let .some(place) := place_of(entity) {
        target = place;
    }
    let speed := math.length(projectile.velocity);
    // By halves, since the way to a far target may be longer than an `f32` holds.
    let toward := math.normalize_or(target * 0.5 - projectile.position * 0.5, .{ 0.0, 0.0, 0.0 });
    if not (speed > 0.0 and math.is_finite(speed) and math.is_finite(target)) or math.length(toward) <= 0.0 {
        return;
    }
    let heading := projectile.velocity / speed;
    projectile.velocity = turned_toward(heading, toward, homing.turn_radians_per_s * delta_s) * speed;
};

/// `from` turned toward `to` by at most `most` radians, all three of length one.
const turned_toward := fn(from: f32x3, to: f32x3, most: f32) -> f32x3 {
    let along := math.dot(from, to);
    // The part of `to` beside `from`, the way to turn.
    let mut beside := to - from * along;
    let across := math.length(beside);
    if math.atan2(across, along) <= most {
        return to;
    }
    // Straight behind there is no way to turn, and any will do. Nearly straight ahead there is one, however short.
    if along < 0.0 and across < SKIN {
        let axis: f32x3 = if math.abs(from.x) < 0.9 { .{ 1.0, 0.0, 0.0 } } else { .{ 0.0, 1.0, 0.0 } };
        beside = axis - from * math.dot(axis, from);
    }
    return math.normalize(from * math.cos(most) + math.normalize(beside) * math.sin(most));
};

// GOING BACK

const CopyError := union {
    /// It was never taken, or taking it failed.
    nothing_kept;
};

/// The shots of one moment, with the slots they fly in, so that a run that goes on gives the same handles again.
pub const Copy := struct(Entity: type, Damage: type) {
    flying: handle.Pool(Projectile(Entity, Damage));
    is_whole: b8 = false;
};

pub const Pool.Copy := Copy(Entity, Damage);

/// Room for every shot the pool can hold, so taking it and going back to it need no memory.
pub const Pool.copy_create := fn(
    pool: *Pool($Entity, $Damage),
    memory: *mut arena.Arena,
) -> Result(Copy(Entity, Damage), error.Error) {
    let mut flying := handle.Pool(Projectile(Entity, Damage)).create(.{ memory = .some(memory), is_listed = false });
    flying.reserve(pool.capacity)!;
    return .value(.{ flying });
};

pub const Pool.copy_destroy := fn(copy: *mut Copy($Entity, $Damage)) {
    copy.flying.destroy();
    copy.is_whole = false;
};

pub const Pool.copy_take := fn(
    pool: *mut Pool($Entity, $Damage),
    copy: *mut Copy(Entity, Damage),
) -> Result(void, error.Error) {
    copy.is_whole = false;
    copy.flying.copy_from(&pool.flying)!;
    copy.is_whole = true;
};

pub const Pool.copy_ready := fn(
    pool: *mut Pool($Entity, $Damage),
    copy: *Copy(Entity, Damage),
) -> Result(void, error.Error) {
    if not copy.is_whole {
        return .error(error.create(CopyError.nothing_kept, "the copy holds no moment of the projectiles"));
    }
    pool.flying.reserve(copy.flying.slots.items.count)!;
};

/// The hits of the last step are gone with it. How many were never told of goes on counting.
pub const Pool.copy_restore := fn(pool: *mut Pool($Entity, $Damage), copy: *Copy(Entity, Damage)) {
    if pool.flying.copy_from(&copy.flying) is .error(_) {
        meta.trap(.unreachable, "`copy_ready` made room for every shot");
    }
    pool.hits.clear();
    context.live.set(pool.object, FLYING, pool.flying.count);
    context.live.set(pool.object, HITS, 0);
};

pub const Pool.digest := fn(pool: *Pool($Entity, $Damage)) -> u64
requires values.is_plain_in_run(Projectile(Entity, Damage))
{
    let mut hasher := hash.Hasher.create(0);
    pool.flying.slots_digest(&mut hasher);
    for position in 0 .. pool.flying.slots.items.count {
        let state := pool.flying.slot_read(position);
        if state.use is .live {
            let shot: handle.Handle(Projectile(Entity, Damage)) = .{
                generation = state.generation,
                slot = convert.exact(u32, position),
            };
            values.digest(&mut hasher, pool.flying.get(shot));
        }
    }
    return hasher.finish();
};

/// Casts until the step is used up and says whether it still flies.
const Pool.sweep := fn(
    pool: *mut Pool($Entity, $Damage),
    shot: handle.Handle(Projectile(Entity, Damage)),
    projectile: *mut Projectile(Entity, Damage),
    delta_s: f32,
    $cast: fn(ray: Ray) -> ?Met(Entity),
) -> b8 {
    let mut left_s := delta_s;
    for _ in 0 .. CASTS_MAX {
        let translation := projectile.velocity * left_s;
        let length := math.length(translation);
        if length <= 0.0 {
            return true;
        }
        let ray: Ray = .{ origin = projectile.position, translation, layers = projectile.layers };
        let .some(met) := cast(ray) else {
            projectile.position += translation;
            return true;
        };
        let direction := translation / length;
        let flown := math.dot(met.point - projectile.position, direction) / length;
        left_s *= 1.0 - math.clamp(flown, 0.0 ..= 1.0);

        let velocity := projectile.velocity;
        if projectile.looks_past(met.entity) {
            projectile.position = met.point + direction * SKIN;
        } else if projectile.pierce > 0 and met.entity is .some(_) {
            projectile.pierce -= 1;
            if let .some(entity) := met.entity {
                // One past the room is met again by the next ray, and pierced again.
                _ = projectile.pierced.push(entity);
            }
            pool.hit_tell(shot, projectile, met, velocity, .pierced);
            projectile.position = met.point + direction * SKIN;
        } else if projectile.bounce > 0 {
            projectile.bounce -= 1;
            pool.hit_tell(shot, projectile, met, velocity, .bounced);
            let mirrored := velocity - met.normal * (2.0 * math.dot(velocity, met.normal));
            projectile.velocity = mirrored * projectile.restitution;
            projectile.position = met.point + met.normal * SKIN;
        } else {
            pool.hit_tell(shot, projectile, met, velocity, .stopped);
            projectile.position = met.point;
            return false;
        }
    }
    return true;
};

const Projectile.looks_past := fn(projectile: *Projectile($Entity, $Damage), met: ?Entity) -> b8 {
    let .some(entity) := met else {
        return false;
    };
    if projectile.owner == .some(entity) {
        return true;
    }
    for pierced in projectile.pierced {
        if pierced == entity {
            return true;
        }
    }
    return false;
};

const Pool.hit_tell := fn(
    pool: *mut Pool($Entity, $Damage),
    shot: handle.Handle(Projectile(Entity, Damage)),
    projectile: *Projectile(Entity, Damage),
    met: Met(Entity),
    velocity: f32x3,
    outcome: Outcome,
) {
    let hit: Hit(Entity, Damage) = .{
        projectile = shot,
        owner = projectile.owner,
        met,
        velocity,
        kind = projectile.kind,
        damage = projectile.damage,
        outcome,
    };
    if pool.hits.items.count >= pool.hits_max or pool.hits.push(hit) is .error(_) {
        pool.hits_dropped += 1;
    }
};
