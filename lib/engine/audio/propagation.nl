//! How sound finds its way through a world: what stands between a voice and the ear and how thick it is, the way round
//! its edge, the room around the ear and the echoes off its walls, and the pitch of what moves.
//!
//! The world answers rays and nothing else, so physics, a grid or three lines of a test will do:
//!
//! ```nya
//! context.audio.rays_set(.some(&mut physics_rays));
//! context.audio.propagation_set(.{ is_enabled = true });
//! ```
//!
//! Rays are cast on the thread that calls `update`, a fixed number a frame shared in turn, and nothing is allocated.
scope propagation;

const convert := scope "std/convert";
const effects := scope "engine/audio/effects";
const live := scope "std/live";
const math := scope "std/math";
const panner := scope "engine/audio/panner";

/// Sounds at once, music aside.
pub const VOICES_MAX: u32 = 32;

/// The most rays one update casts, whatever `Propagation.ray_budget` asks.
pub const RAYS_MAX: u32 = 256;
pub const VOICE_RAYS_MAX: u32 = 8;

/// Places beside a blocker that are tried for a way round it, two rays each: right, left, up and down. A plane has the
/// first two.
const PROBES: u64 = 4;

/// Solids told apart along one path, so that two thin walls are not one thick one. What lies past the last counts as
/// solid.
const LAYERS: u32 = 3;

/// The room's directions cast again each update. All of them take four updates.
const ENVIRONMENT_SLICE: u32 = 4;
const DIRECTIONS_MAX: u64 = 14;

/// How long the room takes to follow the ear into another, in milliseconds.
const ENVIRONMENT_GLIDE_MS: f32 = 600.0;

/// A small closed room rings short and bright, a large one long and dark.
const ROOM_SMALL: f32 = 0.35;
const ROOM_LARGE: f32 = 0.88;
const DAMPING_SMALL: f32 = 0.2;
const DAMPING_LARGE: f32 = 0.7;
const ROOM_WET: f32 = 0.45;
/// A smaller room than this is switched off, not run where nobody hears it.
const ROOM_SILENT: f32 = 0.02;

/// An echo off a wall beside the ear and one at the edge of range. Air and walls eat treble.
const ECHO_NEAR_HZ: f32 = 9000.0;
const ECHO_FAR_HZ: f32 = 1800.0;
const ECHO_FAR_GAIN: f32 = 0.3;

/// The frequency a bend round an edge is judged at, the middle of what a game's sounds carry.
const DIFFRACTION_HZ: f32 = 500.0;
/// A bend that loses this much is as dull as one thin wall.
const DIFFRACTION_DULL_DB: f32 = 15.0;

/// How far past a surface a ray is inside, in world units. A thinner solid is stepped over.
const STEP: f32 = 0.01;
const TINY: f32 = 1e-6;

/// The lowest a wall filters to, in hertz, and where it filters nothing.
const FLOOR_HZ: f32 = 80.0;
const OPEN_HZ: f32 = 20000.0;

/// The most of the speed of sound either end counts as moving, so that a teleport is no chirp.
const DOPPLER_SPEED_SHARE: f32 = 0.5;
const DOPPLER_SMOOTHING_MS: f32 = 60.0;
/// The least change of pitch worth telling the mixer, under two cents.
const DOPPLER_STEP: f32 = 0.001;

/// Six axes and eight corners.
const DIRECTIONS_SPACE: f32x3[DIRECTIONS_MAX] = .{
    .{ 1.0, 0.0, 0.0 },
    .{ -1.0, 0.0, 0.0 },
    .{ 0.0, 1.0, 0.0 },
    .{ 0.0, -1.0, 0.0 },
    .{ 0.0, 0.0, 1.0 },
    .{ 0.0, 0.0, -1.0 },
    .{ 0.577, 0.577, 0.577 },
    .{ -0.577, 0.577, 0.577 },
    .{ 0.577, -0.577, 0.577 },
    .{ -0.577, -0.577, 0.577 },
    .{ 0.577, 0.577, -0.577 },
    .{ -0.577, 0.577, -0.577 },
    .{ 0.577, -0.577, -0.577 },
    .{ -0.577, -0.577, -0.577 },
};

/// Four axes and four diagonals.
const DIRECTIONS_PLANE: f32x3[_] = .{
    .{ 1.0, 0.0, 0.0 },
    .{ -1.0, 0.0, 0.0 },
    .{ 0.0, 1.0, 0.0 },
    .{ 0.0, -1.0, 0.0 },
    .{ 0.7071, 0.7071, 0.0 },
    .{ -0.7071, 0.7071, 0.0 },
    .{ 0.7071, -0.7071, 0.0 },
    .{ -0.7071, -0.7071, 0.0 },
};

/// The least height of a direction that looks at the sky.
const SKY: f32 = 0.5;

/// From `origin` to `origin + reach`.
pub const Ray := struct {
    origin: f32x3 = .{ 0.0, 0.0, 0.0 };
    reach: f32x3 = .{ 0.0, 0.0, 0.0 };
};

/// What answers rays for a world. It stands first in a struct of the caller's, which `cast` finds again from it.
pub const RayCaster := struct {
    /// Writes how far each ray gets before its first hit, from 0 at its origin to 1 at its end, and 1 for a miss. A ray
    /// that starts inside a solid does not hit it.
    cast: fn(caster: *mut RayCaster, rays: Slice(*Ray), fractions: Slice(*mut f32));
};

pub const Space := enum u8 {
    /// Voices at a point, heard by the 3D listener.
    space;
    /// Voices on a plane, heard by the 2D one.
    plane;
};

const Space.directions := fn(space: Space) -> Slice(*f32x3) {
    return switch space {
        case .space: { DIRECTIONS_SPACE[..] };
        case .plane: { DIRECTIONS_PLANE[..] };
    };
};

const Space.probes := fn(space: Space) -> u32 {
    return switch space {
        case .space: { convert.exact(u32, PROBES) };
        case .plane: { convert.exact(u32, PROBES / 2) };
    };
};

pub const Propagation := struct {
    is_enabled: b8 = false;
    space: Space = .space;
    /// Rays an update for all voices and the room. Never less than the room and one voice at its dearest need.
    ray_budget: u32 = 64;
    /// Rays spread over each voice's extent. The share that is blocked is how hidden it is.
    voice_rays: u32 = 4;
    /// The extent of a voice played without one, in world units.
    radius: f32 = 0.25;
    /// What one thin wall leaves: this much of the treble, in hertz, and of the level.
    lowpass_hz: f32 = 900.0;
    transmission: f32 = 0.4;
    /// World units of solid that leave about a third of that.
    thickness: f32 = 2.0;
    smoothing_ms: f32 = 90.0;
    /// Looks for a way round what blocks a voice, and moves a hidden one toward the opening.
    has_diffraction: b8 = true;
    diffraction_reach: f32 = 2.0;
    /// Measures the room and drives the sound bus's reverb with it, over any set there.
    has_environment: b8 = true;
    environment_range: f32 = 30.0;
    /// How loud the walls echo, 0 to 1. It needs the room.
    reflections: f32 = 0.0;
    /// World units a second.
    speed_of_sound: f32 = panner.SPEED_OF_SOUND;
    /// How much of the Doppler shift a moving voice gets, from 0 to 1 as in air. It holds with tracing off as well.
    doppler: f32 = 0.0;
} requires voice_rays >= 1 and voice_rays <= 8 and radius > 0.0 and lowpass_hz >= 80.0 and lowpass_hz <= 20000.0
    and transmission >= 0.0 and transmission <= 1.0 and thickness > 0.0 and smoothing_ms > 0.0
    and diffraction_reach > 0.0 and environment_range > 0.0 and reflections >= 0.0 and reflections <= 1.0
    and speed_of_sound > 0.0 and doppler >= 0.0 and doppler <= 1.0;

const Propagation.reflects := fn(settings: *Propagation) -> b8 {
    return settings.has_environment and settings.reflections > 0.0;
};

/// What an update may cast. A smaller budget than one hidden voice costs would never trace it again.
pub const Propagation.rays := fn(settings: *Propagation) -> u32 {
    let room := if settings.has_environment { ENVIRONMENT_SLICE } else { 0 };
    let echoes := if settings.reflects() { convert.exact(u32, effects.TAPS) } else { 0 };
    let probes := if settings.has_diffraction { 2 * settings.space.probes() } else { 0 };
    let smallest := room + echoes + settings.voice_rays + 2 * LAYERS + probes;
    return math.clamp(settings.ray_budget, smallest ..= RAYS_MAX);
};

/// The room as the ear's rays see it.
pub const Environment := struct {
    /// The share of directions that hit something in range: 0 in the open, 1 closed in.
    enclosure: f32 = 0.0;
    /// How far off what they hit is, on average.
    distance: f32 = 0.0;
    /// The share of the directions that look up and hit something: 0 under the sky, 1 under a roof. Always 0 on a plane.
    cover: f32 = 0.0;
    reverb: effects.Reverb = .{ room_size = 0.0, wet = 0.0 };
};

/// What the world does to one voice.
pub const Path := struct {
    gain: f32 = 1.0;
    /// 0 is clear, 1 as dull as behind one thin wall, more behind thicker ones.
    muffle: f32 = 0.0;
    /// Added to the voice's position, toward the way round what hides it.
    offset: f32x3 = .{ 0.0, 0.0, 0.0 };
    /// Where the three ease to, from the last trace.
    gain_goal: f32 = 1.0;
    muffle_goal: f32 = 0.0;
    offset_goal: f32x3 = .{ 0.0, 0.0, 0.0 };
    /// The share of the voice's rays that were blocked.
    occlusion: f32 = 0.0;
    /// Where along the path the blocker starts, 0 to 1.
    blocker: f32 = 0.5;
    /// Solids the middle ray went into.
    solids: u32 = 0;
    is_traced: b8 = false;
};

/// The cutoff a muffled voice is filtered at, `.none` where nothing muffles it.
pub const Path.lowpass_hz := fn(path: *Path, wall_hz: f32) -> ?f32 {
    if path.muffle < 0.01 {
        return .none;
    }
    // Geometric, so each wall takes the same share of the band.
    return .some(math.max(OPEN_HZ * math.pow(wall_hz / OPEN_HZ, path.muffle), FLOOR_HZ));
};

/// A voice as the tracer sees it.
pub const Emitter := struct {
    position: f32x3 = .{ 0.0, 0.0, 0.0 };
    radius: ?f32 = .none;
    is_active: b8 = false;
};

pub const Ear := struct {
    position: f32x3;
    right: f32x3;
};

/// Everything a trace keeps from one update to the next.
pub const Tracer := struct {
    paths: Path[VOICES_MAX] = .{};
    environment: Environment = .{};
    reflections: effects.Reflections = .{};
    /// How far the room's directions got. All open at first, so a reverb fades in.
    open: f32[DIRECTIONS_MAX] = everywhere_open();
    direction_next: u32 = 0;
    voice_next: u32 = 0;
    rays: Ray[RAYS_MAX] = .{};
    fractions: f32[RAYS_MAX] = .{};
    /// Cast by the last update.
    rays_cast: u32 = 0;
    /// Voices the last update followed.
    emitter_count: u32 = 0;
};

/// How a tracer is listed in `context.live`.
pub const TRACER: live.Kind = .{
    name = "sound rays",
    numbers = .{
        .{ name = "rays in the last update", bound = .refuses },
        .{ name = "emitters", bound = .refuses },
        .{ name = "emitters behind something" },
        .{ name = "enclosure in thousandths" },
        .{ name = "cover in thousandths" },
    },
};
const NUMBER_RAYS: u64 = 0;
const NUMBER_EMITTERS: u64 = 1;
const NUMBER_BEHIND: u64 = 2;
const NUMBER_ENCLOSURE: u64 = 3;
const NUMBER_COVER: u64 = 4;

/// Writes it into `object`, one of the kind `TRACER`, on the thread that steps the tracer and closes the object.
/// `context.audio` does so for its own.
pub const Tracer.show := fn(tracer: *Tracer, settings: *Propagation, object: live.Object) {
    let mut behind_count: u64 = 0;
    for path in tracer.paths[..] {
        behind_count += if path.occlusion > 0.0 { 1 } else { 0 };
    }
    context.live.capacity_set(object, NUMBER_RAYS, settings.rays());
    context.live.set(object, NUMBER_RAYS, tracer.rays_cast);
    context.live.capacity_set(object, NUMBER_EMITTERS, VOICES_MAX);
    context.live.set(object, NUMBER_EMITTERS, tracer.emitter_count);
    context.live.set(object, NUMBER_BEHIND, behind_count);
    context.live.set(object, NUMBER_ENCLOSURE, convert.saturate(u64, tracer.environment.enclosure * 1000.0));
    context.live.set(object, NUMBER_COVER, convert.saturate(u64, tracer.environment.cover * 1000.0));
};

const everywhere_open := fn() -> f32[DIRECTIONS_MAX] {
    let mut fractions: f32[DIRECTIONS_MAX] = .{};
    for fraction in fractions[..] {
        *fraction = 1.0;
    }
    return fractions;
};

/// One voice's rays of this update, and what is needed to read them.
const Trace := struct {
    voice: u32 = 0;
    first: u32 = 0;
    radius: f32 = 0.0;
    /// Where the path ends, short of the source by its radius, so that a sound on a wall is not hidden by it.
    end: f32x3 = .{ 0.0, 0.0, 0.0 };
    length: f32 = 0.0;
    probe_count: u32 = 0;
    probes: f32x3[PROBES] = .{};
    layers: Layers = .{};
};

/// The solids along the middle ray, one more found with each batch.
const Layers := struct {
    is_open: b8 = false;
    /// Batches paid for.
    passes: u32 = 0;
    solids: u32 = 0;
    thickness: f32 = 0.0;
    /// Distances from the ear: the last two entries found, and where the last solid ends.
    entry: f32 = 0.0;
    entry_before: f32 = 0.0;
    exit: f32 = 0.0;
    ray: u32 = 0;
};

pub const Tracer.reset := fn(tracer: *mut Tracer) {
    *tracer = .{};
};

/// One update: a part of the room, then as many voices as the budget holds, new ones first, then in turn.
pub const Tracer.step := fn(
    tracer: *mut Tracer,
    settings: *Propagation,
    caster: *mut RayCaster,
    ear: *Ear,
    emitters: *Emitter[VOICES_MAX],
    seconds: f32,
) {
    let mut count: u32 = 0;
    let directions := settings.space.directions();
    let direction_count := convert.exact(u32, directions.count);
    let slice_count := if settings.has_environment { ENVIRONMENT_SLICE } else { 0 };
    for step in 0 .. slice_count {
        let direction := directions[(tracer.direction_next + step) % direction_count];
        tracer.ray_add(&mut count, .{ origin = ear.position, reach = direction * settings.environment_range });
    }

    let mut traces: Trace[VOICES_MAX] = .{};
    let trace_count := tracer.voices_choose(settings, ear, emitters, &mut count, &mut traces);
    caster.cast(tracer.rays[0 .. count], tracer.fractions[0 .. count]);

    for step in 0 .. slice_count {
        let direction := (tracer.direction_next + step) % direction_count;
        tracer.open[direction] = math.clamp(tracer.fractions[step], 0.0 ..= 1.0);
    }
    tracer.direction_next = (tracer.direction_next + slice_count) % direction_count;
    tracer.layers_find(settings, caster, ear, traces[0 .. trace_count], &mut count);
    for trace in traces[0 .. trace_count] {
        tracer.trace_read(settings, ear, emitters[trace.voice].position, trace);
    }

    // By time and not by update, so a voice the budget passed over settles as fast as the others.
    let ease := ease_of(settings.smoothing_ms, seconds);
    tracer.emitter_count = 0;
    for voice in 0 .. VOICES_MAX {
        let path := &mut tracer.paths[voice];
        if not emitters[voice].is_active {
            *path = .{};
            continue;
        }
        tracer.emitter_count += 1;
        path.gain += (path.gain_goal - path.gain) * ease;
        path.muffle += (path.muffle_goal - path.muffle) * ease;
        path.offset += (path.offset_goal - path.offset) * ease;
    }
    if settings.has_environment {
        tracer.room_estimate(settings, ease_of(ENVIRONMENT_GLIDE_MS, seconds));
    }
    if settings.reflects() {
        tracer.room_echo(settings, caster, ear, emitters, &mut count);
    }
    tracer.rays_cast = count;
    assert count <= settings.rays();
};

const ease_of := fn(milliseconds: f32, seconds: f32) -> f32 {
    return 1.0 - math.exp(-seconds * 1000.0 / milliseconds);
};

const Tracer.ray_add := fn(tracer: *mut Tracer, count: *mut u32, ray: Ray) {
    tracer.rays[*count] = ray;
    *count += 1;
};

/// Builds the first batch of rays of as many voices as fit, and returns how many those are.
const Tracer.voices_choose := fn(
    tracer: *mut Tracer,
    settings: *Propagation,
    ear: *Ear,
    emitters: *Emitter[VOICES_MAX],
    count: *mut u32,
    traces: *mut Trace[VOICES_MAX],
) -> u32 {
    // The echoes are cast last, from what the room found, so the voices leave them their rays. Layers come in later
    // batches and are paid for here.
    let echoes := if settings.reflects() { convert.exact(u32, effects.TAPS) } else { 0 };
    let budget := settings.rays() - echoes;
    let mut committed := *count;
    let mut chosen: u32 = 0;
    let mut is_chosen: b8[VOICES_MAX] = .{};
    // A one shot is over before its turn would come, so untraced voices go first.
    for pass in 0 .. 2 {
        let is_turn := pass == 1;
        for step in 0 .. VOICES_MAX {
            let voice := if is_turn { (tracer.voice_next + step) % VOICES_MAX } else { step };
            let emitter := &emitters[voice];
            let path := &tracer.paths[voice];
            if not emitter.is_active or is_chosen[voice] or (not is_turn and path.is_traced) {
                continue;
            }
            let cost := path.cost(settings);
            if committed + cost > budget {
                // The next update starts here, so no voice starves.
                if is_turn {
                    tracer.voice_next = voice;
                }
                return chosen;
            }
            traces[chosen] = tracer.trace_build(settings, ear, emitter, voice, count);
            committed += cost;
            chosen += 1;
            is_chosen[voice] = true;
            if is_turn {
                tracer.voice_next = (voice + 1) % VOICES_MAX;
            }
        }
    }
    return chosen;
};

/// The rays of a trace, given what the last one found: layers and probes only while something was in the way, or before
/// anything is known.
const Path.cost := fn(path: *Path, settings: *Propagation) -> u32 {
    let clear := settings.voice_rays + 1;
    if path.is_traced and path.occlusion <= 0.0 {
        return clear;
    }
    let probes := if settings.has_diffraction { 2 * settings.space.probes() } else { 0 };
    return clear + 2 * path.passes() - 1 + probes;
};

/// A first trace is heard as it is and so paid in full. Later a new solid is lumped with the last one once.
const Path.passes := fn(path: *Path) -> u32 {
    return if path.is_traced { math.clamp(path.solids, 1 ..= LAYERS) } else { LAYERS };
};

const Tracer.trace_build := fn(
    tracer: *mut Tracer,
    settings: *Propagation,
    ear: *Ear,
    emitter: *Emitter,
    voice: u32,
    count: *mut u32,
) -> Trace {
    let path := tracer.paths[voice];
    let radius := emitter.radius.or(settings.radius);
    let to_source := emitter.position - ear.position;
    let distance := math.length(to_source);
    // Inside its own radius a source has no path to block. Its rays are cast all the same, so the cost is what was paid.
    let direction := if distance > TINY { to_source / distance } else { f32x3.{ 0.0, 0.0, -1.0 } };
    let is_plane := settings.space is .plane;
    let (right: f32x3, up: f32x3) := if is_plane {
        (.{ -direction.y, direction.x, 0.0 }, .{ 0.0, 0.0, 0.0 })
    } else {
        let level: f32x3 = if math.abs(direction.y) < 0.9 { .{ 0.0, 1.0, 0.0 } } else { .{ 1.0, 0.0, 0.0 } };
        let across := math.normalize(math.cross(direction, level));
        (across, math.cross(across, direction))
    };
    let length := math.max(distance - radius, 0.0);
    let end := ear.position + direction * length;
    let mut trace: Trace = .{ voice, first = *count, radius, end, length };

    // The middle first. Its way back below tells how thick what it hit is.
    tracer.ray_add(count, .{ origin = ear.position, reach = end - ear.position });
    let around := settings.voice_rays;
    for index in 1 .. around {
        let spread := if is_plane {
            // On alternating sides and wider each time, so two rays cover both edges.
            let ring := convert.round_nearest(f32, (index + 1) / 2);
            let reach := ring / convert.round_nearest(f32, around / 2) * radius;
            right * if_odd(index, reach, -reach)
        } else {
            let turn := convert.round_nearest(f32, index - 1) / convert.round_nearest(f32, around - 1) * math.tau;
            (right * math.cos(turn) + up * math.sin(turn)) * radius
        };
        tracer.ray_add(count, ray_short(ear.position, emitter.position + spread, radius));
    }
    tracer.ray_add(count, .{ origin = end, reach = ear.position - end });

    let is_hidden := not path.is_traced or path.occlusion > 0.0;
    trace.layers.passes = if is_hidden { path.passes() } else { 0 };
    if not settings.has_diffraction or not is_hidden {
        return trace;
    }
    // Beside where the blocker started last time, so the probes stand either side of its edge.
    let blocker := ear.position + direction * (length * path.blocker);
    let sides := f32x3[PROBES].{ right, -right, up, -up };
    trace.probe_count = settings.space.probes();
    for index in 0 .. trace.probe_count {
        let corner := blocker + sides[index] * settings.diffraction_reach;
        trace.probes[index] = corner;
        tracer.ray_add(count, .{ origin = ear.position, reach = corner - ear.position });
        tracer.ray_add(count, .{ origin = corner, reach = end - corner });
    }
    return trace;
};

const if_odd := fn(index: u32, odd: f32, even: f32) -> f32 {
    return if index % 2 == 1 { odd } else { even };
};

/// Toward `to` and `radius` short of it.
const ray_short := fn(from: f32x3, to: f32x3, radius: f32) -> Ray {
    let toward := to - from;
    let reach := math.length(toward);
    let share := if reach > TINY { math.max(reach - radius, 0.0) / reach } else { 0.0 };
    return .{ origin = from, reach = toward * share };
};

/// Sums the solid along each blocked middle ray, one layer a batch. From just inside the last entry a ray onward meets
/// the next entry, and one back the exit before it, since a ray does not see the solid it starts in.
const Tracer.layers_find := fn(
    tracer: *mut Tracer,
    settings: *Propagation,
    caster: *mut RayCaster,
    ear: *Ear,
    traces: Slice(*mut Trace),
    count: *mut u32,
) {
    for trace in traces {
        let ahead := tracer.fractions[trace.first];
        let back := math.clamp(tracer.fractions[trace.first + settings.voice_rays], 0.0 ..= 1.0);
        let layers := &mut trace.layers;
        layers.is_open = ahead < 1.0 and trace.length > 0.0;
        layers.solids = if layers.is_open { 1 } else { 0 };
        layers.entry = ahead * trace.length;
        layers.entry_before = layers.entry;
        layers.exit = (1.0 - back) * trace.length;
    }
    for layer in 0 .. LAYERS {
        let first := *count;
        for trace in traces {
            let layers := &mut trace.layers;
            if not layers.is_open or layer >= layers.passes {
                continue;
            }
            let inside := layers.entry + STEP;
            if inside >= layers.exit {
                layers.close();
                continue;
            }
            let origin := ear.position + (trace.end - ear.position) * (inside / trace.length);
            layers.ray = *count;
            tracer.ray_add(count, .{ origin, reach = trace.end - origin });
            if layer > 0 {
                tracer.ray_add(count, .{ origin, reach = ear.position - origin });
            }
        }
        if *count == first {
            break;
        }
        caster.cast(tracer.rays[first .. *count], tracer.fractions[first .. *count]);
        for trace in traces {
            let layers := &mut trace.layers;
            if not layers.is_open or layer >= layers.passes {
                continue;
            }
            let inside := layers.entry + STEP;
            if layer > 0 {
                // A miss on the way back means the two solids overlap: the one before runs on into this one.
                let back := tracer.fractions[layers.ray + 1];
                let left := if back < 1.0 { math.min(inside * (1.0 - back), layers.entry) } else { layers.entry };
                layers.thickness += math.max(left - layers.entry_before, 0.0);
            }
            let ahead := tracer.fractions[layers.ray];
            if ahead >= 1.0 {
                layers.close();
                continue;
            }
            layers.entry_before = layers.entry;
            layers.entry = inside + ahead * (trace.length - inside);
            layers.solids += 1;
        }
    }
    // Out of batches: the solid whose end is unknown runs to the last exit.
    for trace in traces {
        let layers := &mut trace.layers;
        if layers.is_open {
            layers.thickness += math.max(layers.exit - layers.entry_before, 0.0);
        }
    }
};

/// The solid entered last is the last one, and ends where the way back began.
const Layers.close := fn(layers: *mut Layers) {
    layers.thickness += math.max(layers.exit - layers.entry, 0.0);
    layers.is_open = false;
};

const Tracer.trace_read := fn(tracer: *mut Tracer, settings: *Propagation, ear: *Ear, source: f32x3, trace: *Trace) {
    let fractions := tracer.fractions[trace.first .. RAYS_MAX];
    let mut blocked: u32 = 0;
    for index in 0 .. settings.voice_rays {
        blocked += if fractions[index] < 1.0 { 1 } else { 0 };
    }
    let occlusion := convert.round_nearest(f32, blocked) / convert.round_nearest(f32, settings.voice_rays);
    let walls := trace.layers.thickness / settings.thickness;
    let mut hidden_gain := settings.transmission * math.exp(-walls);
    let mut hidden_muffle := 1.0 + walls;
    let mut heard := source;

    // A way round has both its legs clear. The loudest wins, heard from its corner at the detour's length.
    for index in 0 .. trace.probe_count {
        let leg := settings.voice_rays + 1 + 2 * index;
        if fractions[leg] < 1.0 or fractions[leg + 1] < 1.0 {
            continue;
        }
        let toward := trace.probes[index] - ear.position;
        let first := math.length(toward);
        let second := math.length(trace.end - trace.probes[index]);
        if first < TINY or second < TINY {
            continue;
        }
        // Maekawa's screen: the detour in half wavelengths sets the loss, 5 dB grazing the edge and 13 dB a wavelength
        // round it. Treble bends worse, so the loss dulls as well.
        let detour := math.max(first + second - trace.length, 0.0);
        let fresnel := 2.0 * detour * DIFFRACTION_HZ / settings.speed_of_sound;
        let loss_db := 10.0 * math.log10(3.0 + 20.0 * fresnel);
        let gain := panner.decibels_gain(-loss_db);
        if gain > hidden_gain {
            hidden_gain = gain;
            hidden_muffle = loss_db / DIFFRACTION_DULL_DB;
            heard = ear.position + toward / first * (first + second + trace.radius);
        }
    }

    let gain := 1.0 - occlusion + occlusion * hidden_gain;
    // Of all that arrives, the share that came hidden: it decides how dull and how far displaced the voice is.
    let hidden := if gain > TINY { occlusion * hidden_gain / gain } else { 1.0 };
    let path := &mut tracer.paths[trace.voice];
    path.occlusion = occlusion;
    path.solids = trace.layers.solids;
    path.gain_goal = gain;
    path.muffle_goal = hidden * hidden_muffle;
    path.offset_goal = (heard - source) * hidden;
    if fractions[0] < 1.0 {
        path.blocker = math.clamp(fractions[0], 0.0 ..= 1.0);
    }
    // The first result is taken as it is: easing in from open would be heard.
    if not path.is_traced {
        path.gain = path.gain_goal;
        path.muffle = path.muffle_goal;
        path.offset = path.offset_goal;
        path.is_traced = true;
    }
};

const Tracer.room_estimate := fn(tracer: *mut Tracer, settings: *Propagation, ease: f32) {
    let directions := settings.space.directions();
    let mut hits: u32 = 0;
    let mut sum: f32 = 0.0;
    let mut sky: u32 = 0;
    let mut sky_hits: u32 = 0;
    for index in 0 .. directions.count {
        let is_hit := tracer.open[index] < 1.0;
        if is_hit {
            hits += 1;
            sum += tracer.open[index] * settings.environment_range;
        }
        if settings.space is .space and directions[index].y >= SKY {
            sky += 1;
            sky_hits += if is_hit { 1 } else { 0 };
        }
    }
    let cover := if sky > 0 { convert.round_nearest(f32, sky_hits) / convert.round_nearest(f32, sky) } else { 0.0 };
    let enclosure := convert.round_nearest(f32, hits) / convert.round_nearest(f32, directions.count);
    let distance := if hits > 0 { sum / convert.round_nearest(f32, hits) } else { settings.environment_range };
    let size := math.clamp(distance / settings.environment_range, 0.0 ..= 1.0);
    let room_size := enclosure * math.lerp(ROOM_SMALL, ROOM_LARGE, size);

    let room := &mut tracer.environment;
    room.enclosure += (enclosure - room.enclosure) * ease;
    room.distance += (distance - room.distance) * ease;
    room.cover += (cover - room.cover) * ease;
    let reverb := &mut room.reverb;
    reverb.room_size += (room_size - reverb.room_size) * ease;
    reverb.damping += (math.lerp(DAMPING_SMALL, DAMPING_LARGE, size) - reverb.damping) * ease;
    // Squared, so that a floor alone, half of the directions, is a hint of a room and not half of one.
    reverb.wet += (ROOM_WET * enclosure * enclosure - reverb.wet) * ease;
    if room_size < ROOM_SILENT and reverb.room_size < ROOM_SILENT {
        reverb.room_size = 0.0;
    }
};

/// The nearest walls the room's rays hit, which return first and loudest, as echoes of the sound bus.
const Tracer.room_echo := fn(
    tracer: *mut Tracer,
    settings: *Propagation,
    caster: *mut RayCaster,
    ear: *Ear,
    emitters: *Emitter[VOICES_MAX],
    count: *mut u32,
) {
    let directions := settings.space.directions();
    let mut nearest: u64[effects.TAPS] = .{};
    let mut found: u64 = 0;
    for index in 0 .. directions.count {
        if tracer.open[index] >= 1.0 {
            continue;
        }
        let mut place := found;
        while place > 0 and tracer.open[nearest[place - 1]] > tracer.open[index] limit iterations effects.TAPS {
            place -= 1;
        }
        if place >= effects.TAPS {
            continue;
        }
        found = math.min(found + 1, effects.TAPS);
        let mut later := found - 1;
        while later > place limit iterations effects.TAPS {
            nearest[later] = nearest[later - 1];
            later -= 1;
        }
        nearest[place] = index;
    }

    // The nearest voice stands for the bus, so a wall it cannot see does not echo. With none, the ear is the source.
    let mut source: ?*Emitter = .none;
    let mut source_distance: f32 = 0.0;
    for emitter in emitters {
        let distance := math.distance(emitter.position, ear.position);
        if emitter.is_active and (source is .none or distance < source_distance) {
            source = .some(emitter);
            source_distance = distance;
        }
    }
    let first := *count;
    if let .some(emitter) := source and found > 0 {
        for index in 0 .. found {
            let reach := math.max(tracer.open[nearest[index]] * settings.environment_range - STEP, 0.0);
            let wall := ear.position + directions[nearest[index]] * reach;
            tracer.ray_add(count, ray_short(wall, emitter.position, emitter.radius.or(settings.radius)));
        }
        caster.cast(tracer.rays[first .. *count], tracer.fractions[first .. *count]);
    }
    for index in 0 .. effects.TAPS {
        let tap := &mut tracer.reflections.taps[index];
        if index >= found or (source is .some(_) and tracer.fractions[first + index] < 1.0) {
            tap.gain = 0.0;
            continue;
        }
        let share := tracer.open[nearest[index]];
        *tap = .{
            // There and back.
            delay_s = 2.0 * share * settings.environment_range / settings.speed_of_sound,
            gain = settings.reflections * math.lerp(1.0, ECHO_FAR_GAIN, share),
            pan = math.clamp(math.dot(directions[nearest[index]], ear.right), -1.0 ..= 1.0),
            lowpass_hz = math.lerp(ECHO_NEAR_HZ, ECHO_FAR_HZ, share),
        };
    }
};

// WHAT MOVES

pub const Moving := struct {
    position: f32x3;
    velocity: f32x3;
};

/// The rate a voice is heard at as it and the ear move, `amount` of the way from 1.
pub const doppler_ratio := fn(ear: Moving, source: Moving, speed_of_sound: f32, amount: f32) -> f32
requires speed_of_sound > 0.0
{
    let line := source.position - ear.position;
    let distance := math.length(line);
    if distance < TINY {
        return 1.0;
    }
    let away := line / distance;
    let most := speed_of_sound * DOPPLER_SPEED_SHARE;
    // Each end's speed along the line, positive where it opens the gap.
    let ear_away := math.clamp(-math.dot(ear.velocity, away), -most ..= most);
    let source_away := math.clamp(math.dot(source.velocity, away), -most ..= most);
    let ratio := (speed_of_sound - ear_away) / (speed_of_sound + source_away);
    return math.lerp(1.0, ratio, math.clamp(amount, 0.0 ..= 1.0));
};

/// One voice's shift, eased from the way it moved since the last update.
pub const Doppler := struct {
    ratio: f32 = 1.0;
    before: ?f32x3 = .none;
};

pub const Doppler.follow := fn(
    doppler: *mut Doppler,
    settings: *Propagation,
    ear: *Moving,
    position: f32x3,
    seconds: f32,
) {
    let before := doppler.before;
    if settings.doppler <= 0.0 {
        *doppler = .{ before = .some(position) };
        return;
    }
    doppler.before = .some(position);
    // Time stands still: the voice keeps its shift, and the next step measures from here.
    if seconds <= 0.0 {
        return;
    }
    let mut goal: f32 = 1.0;
    if let .some(from) := before {
        let moving: Moving = .{ position, velocity = (position - from) / seconds };
        let ratio := doppler_ratio(*ear, moving, settings.speed_of_sound, settings.doppler);
        // Positions far enough apart are an infinite speed, and the ease would keep what comes of it.
        goal = if math.is_finite(ratio) { ratio } else { 1.0 };
    }
    doppler.ratio += (goal - doppler.ratio) * ease_of(DOPPLER_SMOOTHING_MS, seconds);
    // An ease never arrives, so the last bit is taken whole, and a voice at rest is at exactly its own pitch.
    if math.abs(goal - doppler.ratio) < DOPPLER_STEP / 4 {
        doppler.ratio = goal;
    }
};
