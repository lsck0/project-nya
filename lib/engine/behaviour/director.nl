//! Pacing a fight: waves of foes sent along a curve that builds up, peaks and lets the player breathe, by how hard the
//! player is pressed.
scope director;

const .{ convert, error, io, list, live, log, math, meta, random, text } := scope "std";
const shown := scope "engine/shown";

pub const GROUPS_MAX: u64 = 8;
/// A burst of more is spread over the next ticks.
pub const SPAWNS_MAX: u64 = 8;

@serialized
pub const Phase := enum u8 {
    /// Spawning while the intensity is under the peak.
    build_up = 0;
    /// Holding, and spawning only when the intensity fell back under the peak.
    peak = 1;
    /// Nothing spawns, and for longer when the player is still hurt.
    relax = 2;
};

pub const Pacing := struct {
    build_up_seconds: f32;
    peak_seconds: f32;
    relax_seconds: f32;
    /// Where a build-up ends, and above which nothing spawns.
    intensity_peak: f32;
    gain_per_damage: f32;
    gain_per_kill: f32;
    decay_per_second: f32;
    /// Under this share of health it relaxes at once.
    relax_below_health: f32;
    alive_max: u32;
    /// How much a group's interval varies, as a share of it, so spawns do not tick like a clock.
    interval_jitter: f32 = 0.0;
} requires build_up_seconds > 0 and peak_seconds >= 0 and relax_seconds >= 0 and intensity_peak > 0
    and gain_per_damage >= 0 and gain_per_kill >= 0 and decay_per_second >= 0 and relax_below_health >= 0
    and relax_below_health <= 1 and alive_max > 0 and interval_jitter >= 0 and interval_jitter <= 1;

/// Foes of one kind a wave sends, one at a time. `Foe` is the game's enum of them, or its prefabs' names.
pub const Group := struct(Foe: type) {
    foe: Foe;
    count: u32;
    interval_seconds: f32;
    /// Its skill. Of the groups that are ready the one nearest the player's goes first.
    rating: f32 = 0.0;
} requires count > 0 and interval_seconds > 0 and rating >= 0;

pub const Wave := struct(Foe: type) {
    groups: Slice(*Group(Foe));
    /// It opens once the intensity lies between them.
    intensity_low: f32 = 0.0;
    intensity_high: f32 = f32.maximum;
} requires groups.count > 0 and groups.count <= GROUPS_MAX and intensity_low >= 0 and intensity_low <= intensity_high;

pub const Script := struct(Foe: type) {
    pacing: Pacing;
    waves: Slice(*Wave(Foe));
    /// Whether the waves begin again after the last.
    is_looping: b8 = false;
} requires waves.count > 0;

/// How far a script is played, plain values for a saved game. A new game begins with `.{}`.
pub const Director := struct {
    phase: Phase = .build_up;
    phase_seconds: f32 = 0.0;
    intensity: f32 = 0.0;
    /// The wave that spawns or waits to open, and how often all of them were spent.
    wave: u32 = 0;
    round: u32 = 0;
    is_wave_open: b8 = false;
    is_finished: b8 = false;
    /// How many each group of the open wave sent, and how long until its next, below zero by what a tick overshot.
    sent: u32[GROUPS_MAX] = meta.zero(u32[GROUPS_MAX]);
    waits: f32[GROUPS_MAX] = meta.zero(f32[GROUPS_MAX]);
    spawned: u32 = 0;
    /// Its foes alive after the last tick, those just sent among them.
    alive: u32 = 0;
    /// Why the last tick sent no more than it did.
    held_by: Held = .nothing_ready;
} requires math.is_finite(intensity) and intensity >= 0 and math.is_finite(phase_seconds) and phase_seconds >= 0
    and are_finite(waits);

const are_finite := fn(waits: f32[GROUPS_MAX]) -> b8 {
    for wait in waits[..] {
        if not math.is_finite(*wait) {
            return false;
        }
    }
    return true;
};

@serialized
pub const Held := enum u8 {
    /// Every group waits out its interval or is spent.
    nothing_ready = 0;
    relaxing = 1;
    /// The player is pressed as hard as the pacing allows.
    at_peak = 2;
    too_many_alive = 3;
    /// `SPAWNS_MAX` went out, and the rest follow in the next tick.
    tick_full = 4;
    /// The next wave's bounds do not hold the intensity.
    wave_closed = 5;
    finished = 6;
};

/// The player's state this tick.
pub const Pressure := struct {
    health: f32;
    /// The share of health lost this tick.
    damage: f32 = 0.0;
    kills: u32 = 0;
    rating: f32 = 0.0;
    /// This director's foes alive now.
    alive: u32;
} requires health >= 0 and health <= 1 and math.is_finite(damage) and damage >= 0;

pub const Spawn := struct(Foe: type) {
    foe: Foe;
    wave: u32;
    group: u32;
};

const SPAWNED: u64 = 0;
const WAVE: u64 = 1;
const ROUND: u64 = 2;
const ALIVE: u64 = 3;
const INTENSITY: u64 = 4;
const IN_PHASE: u64 = 5;

pub const Director.KIND: live.Kind = .{
    name = "behaviour director",
    numbers = .{
        .{ name = "spawned" },
        .{ name = "wave" },
        .{ name = "round" },
        .{ name = "alive" },
        .{ name = "intensity in thousandths" },
        .{ name = "in this phase", unit = .nanoseconds },
    },
    // In the order of `Phase`.
    states = .{ "build up", "peak", "relax" },
};

pub const Director.show := fn(director: *Director, object: live.Object) {
    context.live.state_set(object, convert.exact(u64, meta.enum_value(director.phase)));
    context.live.set(object, SPAWNED, director.spawned);
    context.live.set(object, WAVE, director.wave);
    context.live.set(object, ROUND, director.round);
    context.live.set(object, ALIVE, director.alive);
    context.live.set(object, INTENSITY, shown.thousandths(director.intensity));
    context.live.set(object, IN_PHASE, shown.nanoseconds(f64.(director.phase_seconds)));
};

pub const DirectorResumed := struct {
    director: Director;
    /// The wave the save was in, where the script no longer has it and begins with its first again.
    wave_gone: ?u32;
    /// Whether an intensity or a wait was cut to what the script can bring about, or an end taken back because the
    /// script loops now.
    is_repaired: b8;
};

/// How many times the peak an intensity from a save may be. More would hold everything back until it decayed.
const INTENSITY_PEAKS_MAX: f32 = 16.0;

/// Goes on from a save, or after a reload.
pub const Script.resume := fn(script: *Script($Foe), saved: Director) -> DirectorResumed {
    let mut director := saved;
    let wave_gone := script.place_fit(&mut director);
    let is_repaired := script.repair(&mut director);
    if is_repaired {
        log.warn(
            "a director's save did not fit its script and was cut to it",
            .{ intensity = saved.intensity, was_finished = saved.is_finished },
        );
    }
    if wave_gone is .none {
        log.info("a director goes on", .{ wave = saved.wave, round = saved.round });
    }
    return .{ director, wave_gone, is_repaired };
};

const Script.repair := fn(script: *Script($Foe), director: *mut Director) -> b8 {
    let pacing := &script.pacing;
    let intensity := math.min(director.intensity, pacing.intensity_peak * INTENSITY_PEAKS_MAX);
    let mut is_repaired := intensity < director.intensity or (director.is_finished and script.is_looping);
    director.intensity = intensity;
    director.is_finished = director.is_finished and not script.is_looping;
    let groups := script.waves[director.wave].groups;
    for index in 0 .. groups.count {
        let wait := math.min(director.waits[index], groups[index].interval_seconds * (1.0 + pacing.interval_jitter));
        is_repaired = is_repaired or wait < director.waits[index];
        director.waits[index] = wait;
    }
    return is_repaired;
};

/// A reload may have made the script shorter.
const Script.place_fit := fn(script: *Script($Foe), director: *mut Director) -> ?u32 {
    if director.wave < script.waves.count {
        return .none;
    }
    let gone := director.wave;
    log.warn("a director's wave is gone, so it begins with the first", .{ wave = gone, waves = script.waves.count });
    director.wave = 0;
    director.is_wave_open = false;
    return .some(gone);
};

/// Moves the pacing on and returns the foes to spawn now, in order. It draws only from `generator`.
pub const Script.tick := fn(
    script: *Script($Foe),
    director: *mut Director,
    generator: *mut random.Generator,
    pressure: Pressure,
    seconds: f32,
) -> list.Fixed(Spawn(Foe), SPAWNS_MAX)
requires seconds >= 0
{
    @trace("behaviour.director.tick") {
        let phase := director.phase;
        let held_by := director.held_by;
        let spawns := script.place_tick(director, generator, pressure, seconds);
        if director.phase != phase {
            log.debug(
                "a director changed its phase",
                .{ from = phase, to = director.phase, intensity = director.intensity },
            );
        }
        if director.held_by != held_by {
            log.debug(
                "what holds a director back changed",
                .{ from = held_by, to = director.held_by, wave = director.wave },
            );
        }
        director.alive = math.add_saturate(pressure.alive, convert.exact(u32, spawns.count));
        return spawns;
    }
};

/// `tick` without the logging. The spawns, at most `SPAWNS_MAX` of `Foe` and two `u32` each, come back by value, which
/// the code generator returns in the caller's place; a director count that shows a copy here takes an out pointer.
const Script.place_tick := fn(
    script: *Script($Foe),
    director: *mut Director,
    generator: *mut random.Generator,
    pressure: Pressure,
    seconds: f32,
) -> list.Fixed(Spawn(Foe), SPAWNS_MAX)
requires seconds >= 0
{
    let pacing := &script.pacing;
    let mut spawns: list.Fixed(Spawn(Foe), SPAWNS_MAX) = .{};
    _ = script.place_fit(director);

    let gained := pressure.damage * pacing.gain_per_damage
        + convert.round_nearest(f32, pressure.kills) * pacing.gain_per_kill;
    let intensity := director.intensity + gained - pacing.decay_per_second * seconds;
    director.intensity = math.clamp(intensity, 0.0 ..= f32.maximum);
    director.phase_seconds += seconds;
    director.phase_step(pacing, pressure.health < pacing.relax_below_health);
    if director.is_finished {
        director.held_by = .finished;
        return spawns;
    }

    let wave := &script.waves[director.wave];
    if not director.is_wave_open {
        if director.intensity < wave.intensity_low or director.intensity > wave.intensity_high {
            director.held_by = .wave_closed;
            return spawns;
        }
        // Every group is ready at once, so a wave is felt the tick it opens.
        director.wave_clear();
        director.is_wave_open = true;
    }

    // One already due holds at most a tick's overshoot, so a relax banks no burst.
    for group in 0 .. wave.groups.count {
        let wait := director.waits[group];
        director.waits[group] = if wait > 0 { wait - seconds } else { math.max(wait, -seconds) };
    }

    let mut alive := pressure.alive;
    loop limit iterations SPAWNS_MAX + 1 {
        director.held_by = director.hold(pacing, alive, spawns.count);
        if director.held_by != .nothing_ready {
            break;
        }
        let .some(index) := director.group_ready(wave, pressure.rating) else {
            break;
        };
        let group := &wave.groups[index];
        let pushed := spawns.push(.{ foe = group.foe, wave = director.wave, group = convert.exact(u32, index) });
        assert pushed is .value(_);
        director.sent[index] += 1;
        director.waits[index] += generator.jittered(group.interval_seconds, pacing.interval_jitter);
        director.spawned = math.add_saturate(director.spawned, 1);
        alive += 1;
    }

    if director.is_spent(wave) {
        director.wave_clear();
        director.is_wave_open = false;
        if director.wave + 1 < script.waves.count {
            director.wave += 1;
        } else {
            director.round = math.add_saturate(director.round, 1);
            director.is_finished = not script.is_looping;
            director.wave = if script.is_looping { 0 } else { director.wave };
        }
    }
    return spawns;
};

const Director.hold := fn(director: *Director, pacing: *Pacing, alive: u32, spawned: u64) -> Held {
    if director.phase == .relax {
        return .relaxing;
    }
    if director.intensity >= pacing.intensity_peak {
        return .at_peak;
    }
    if alive >= pacing.alive_max {
        return .too_many_alive;
    }
    return if spawned == SPAWNS_MAX { .tick_full } else { .nothing_ready };
};

const Director.wave_clear := fn(director: *mut Director) {
    director.sent = meta.zero(u32[GROUPS_MAX]);
    director.waits = meta.zero(f32[GROUPS_MAX]);
};

const Director.phase_step := fn(director: *mut Director, pacing: *Pacing, is_hurt: b8) {
    let next: Phase = switch director.phase {
        case .build_up: {
            if is_hurt {
                .relax
            } else if director.intensity >= pacing.intensity_peak or director.phase_seconds >= pacing.build_up_seconds {
                .peak
            } else {
                .build_up
            }
        };
        case .peak: { if is_hurt or director.phase_seconds >= pacing.peak_seconds { .relax } else { .peak } };
        case .relax: {
            if not is_hurt and director.phase_seconds >= pacing.relax_seconds { .build_up } else { .relax }
        };
    };
    if next != director.phase {
        director.phase = next;
        director.phase_seconds = 0.0;
    }
};

/// Of equally near ones the first in the wave.
const Director.group_ready := fn(director: *Director, wave: *Wave($Foe), rating: f32) -> ?u64 {
    let mut ready: ?u64 = .none;
    let mut gap_least := f32.maximum;
    for index in 0 .. wave.groups.count {
        let group := &wave.groups[index];
        let gap := math.abs(group.rating - rating);
        if director.sent[index] < group.count and director.waits[index] <= 0 and (ready is .none or gap < gap_least) {
            ready = .some(index);
            gap_least = gap;
        }
    }
    return ready;
};

const Director.is_spent := fn(director: *Director, wave: *Wave($Foe)) -> b8 {
    for index in 0 .. wave.groups.count {
        if director.sent[index] < wave.groups[index].count {
            return false;
        }
    }
    return true;
};

/// One line for a debug window.
pub const Director.format := fn(
    director: *Director,
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    out.write(f"{director.phase} for {director.phase_seconds:.1} s, intensity {director.intensity:.2}, ")!;
    out.write(
        f"wave {director.wave} of round {director.round}, {director.spawned} spawned, held by {director.held_by}",
    )!;
};
