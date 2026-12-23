//! What a world of bodies sounds like: the hits of a step as blows, its walls as what muffles a voice, and
//! what lies on the ground under a step.
//!
//! ```nya
//! const .{ impacts, Walls } := scope "engine/look/sound";
//!
//! let hits := bodies.step(&mut monsters, tick.seconds);
//! let blows := impacts(context.temporary, bodies.physics, hits, fn(owner) bank_of(owner))!;
//! _ = surfaces.impacts_play(blows);
//!
//! let mut walls := Walls.of(bodies.physics, .of(.stone));
//! context.audio.rays_set(.some(&mut walls.caster));
//! ```
//!
//! `engine/look` does not name this module: whoever imports it imports `engine/audio` and its systems with it.
scope sound;

const .{ arena, flags, iter, math, meta } := scope "std";
const audio := scope "engine/audio";
const physics := scope "engine/physics";
const propagation := scope "engine/audio/propagation";
const surface := scope "engine/audio/surface";
const .{ GroundSample } := scope "engine/world";

// BLOWS

/// The `.impact` hits of a step as `Surfaces.impacts_play` takes them. `bank_of` names what a body is made of by its
/// owner, `.none` for a body without one. A body that is gone since has no blow.
@trace("look.impacts")
pub const impacts := fn(
    memory: *mut arena.Arena,
    world: *physics.spatial.World($Layer, $Owner),
    hits: Slice(*physics.spatial.Hit),
    $bank_of: fn(owner: ?Owner) -> *surface.Bank,
) -> Result(Slice(*surface.Hit), arena.OutOfMemory) {
    return blows(memory, world, hits, bank_of);
};

@trace("look.impacts")
pub const impacts := fn(
    memory: *mut arena.Arena,
    world: *physics.planar.World($Layer, $Owner),
    hits: Slice(*physics.planar.Hit),
    $bank_of: fn(owner: ?Owner) -> *surface.Bank,
) -> Result(Slice(*surface.Hit), arena.OutOfMemory) {
    return blows(memory, world, hits, bank_of);
};

const blows := fn(
    memory: *mut arena.Arena,
    world: *$W,
    hits: Slice(*$H),
    $bank_of: $F,
) -> Result(Slice(*surface.Hit), arena.OutOfMemory) {
    let heard := memory.push_uninitialized(surface.Hit, hits.count)!;
    let mut count: u64 = 0;
    for hit in hits {
        if hit.kind != .impact or not world.contains(hit.body) or not world.contains(hit.other) {
            continue;
        }
        heard[count] = .{
            a = bank_of(world.owner(hit.body)),
            b = bank_of(world.owner(hit.other)),
            mass_a = world.mass(hit.body),
            mass_b = world.mass(hit.other),
            // A blow is weighed in joules, so in metres.
            speed = hit.speed / world.units_per_meter,
            place = place_at(hit.point),
        };
        count += 1;
    }
    return .value(heard[0 .. count]);
};

const place_at := fn(point: f32x3) -> audio.Place {
    return .point(point);
};

const place_at := fn(point: f32x2) -> audio.Place {
    return .flat(point);
};

// WALLS

/// Answers the rays of the sound from the bodies of `world` in a layer of `meets`. Leave out the layer of the listener
/// and of what makes the sounds, or they muffle themselves. It stays where it is while the sound has it.
pub const Walls := struct(W: type, Layer: type) {
    /// First, since `cast` finds the rest from it.
    caster: propagation.RayCaster;
    world: *W;
    meets: flags.flags(Layer);
};

pub const Walls.of := fn(
    world: *physics.spatial.World($L, $Owner),
    meets: flags.flags(L) = .all,
) -> Walls(physics.spatial.World(L, Owner), L) {
    return .{
        caster = .{
            cast = fn(caster: *mut propagation.RayCaster, rays: Slice(*propagation.Ray), fractions: Slice(*mut f32)) {
                let walls := meta.cast(*mut Walls(physics.spatial.World(L, Owner), L), caster);
                for (index, ray) in rays |> iter.enumerate() {
                    fractions[index] = share_of(
                        walls.world.cast(ray.origin, ray.reach, walls.meets),
                        math.length(ray.reach),
                    );
                }
            },
        },
        world,
        meets,
    };
};

pub const Walls.of := fn(
    world: *physics.planar.World($L, $Owner),
    meets: flags.flags(L) = .all,
) -> Walls(physics.planar.World(L, Owner), L) {
    return .{
        caster = .{
            cast = fn(caster: *mut propagation.RayCaster, rays: Slice(*propagation.Ray), fractions: Slice(*mut f32)) {
                let walls := meta.cast(*mut Walls(physics.planar.World(L, Owner), L), caster);
                for (index, ray) in rays |> iter.enumerate() {
                    fractions[index] = share_of(
                        walls.world.cast(ray.origin.xy, ray.reach.xy, walls.meets),
                        math.length(ray.reach.xy),
                    );
                }
            },
        },
        world,
        meets,
    };
};

/// How far along a cast of `length` it struck. 1 for a miss, and for a ray that starts inside a solid.
const share_of := fn(struck: ?$Cast, length: f32) -> f32 {
    let .some(wall) := struck else {
        return 1.0;
    };
    return if wall.distance > 0.0 and length > 0.0 { math.min(wall.distance / length, 1.0) } else { 1.0 };
};

// WEATHER

/// What lies on the ground, for `Surfaces.weather`: sampled where the listener walks.
pub const weather_of := fn(sample: *GroundSample) -> surface.Weather {
    return .{ wetness = sample.wetness, snow_depth = sample.snow, water_depth = sample.puddle };
};
