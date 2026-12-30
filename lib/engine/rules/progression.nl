//! Levels and experience. A curve made as a constant is checked level by level while compiling, so a formula that asks
//! less for a later level never ships.
//!
//! ```nya
//! const LEVELS := progression.Levels(50).create(.exponential(.{ base = 100.0, growth = 1.15 }), 1)!;
//! let gained := hero.add(&LEVELS, 250);
//! ```
scope progression;

const .{ convert, live, math } := scope "std";

pub const LEVEL_MAX: u64 = 1000;
pub const POINTS_PER_LEVEL_MAX: u32 = 1000;

/// Every whole number up to here is an `f64`.
pub const EXPERIENCE_MAX: u64 = u64.(1) << 53;

/// The whole experience a level asks for, from level 1 on.
pub const Curve := union {
    /// One entry per level.
    table: Slice(*u64);
    /// `scale * level^power + offset`
    polynomial: struct { scale: f64; power: f64; offset: f64 = 0.0; };
    /// `base * growth^level`
    exponential: struct { base: f64; growth: f64; };
};

pub const Problem := union {
    points;
    /// The table has no entry for it.
    missing;
    /// Infinite, a NaN or past `EXPERIENCE_MAX`.
    too_much;
    /// Rounded to a whole number it asks no more than the level before.
    not_rising;
};

/// The experience each level starts at, level 0 at none.
@opaque
pub const Levels := struct(level_max: u64) {
    thresholds: u64[level_max + 1];
    points_per_level: u32;
} requires level_max >= 1 and level_max <= LEVEL_MAX;

pub const Levels.create := fn(
    curve: Curve,
    points_per_level: u32 = 0,
) -> Result(Levels($level_max), union { invalid: struct { problem: Problem; level: u64; }; }) {
    if points_per_level > POINTS_PER_LEVEL_MAX {
        return .error(.invalid(.{ problem = .points, level = 0 }));
    }
    let mut levels: Levels(level_max) = .{ thresholds = .{}, points_per_level };
    for level in 1 ..= level_max {
        let number := convert.exact(f64, level);
        let asked := switch curve {
            case .table(entries): {
                if level > entries.count {
                    return .error(.invalid(.{ problem = .missing, level }));
                }
                if entries[level - 1] > EXPERIENCE_MAX {
                    return .error(.invalid(.{ problem = .too_much, level }));
                }
                convert.exact(f64, entries[level - 1])
            };
            case .polynomial(shape): { shape.scale * math.pow(number, shape.power) + shape.offset };
            case .exponential(shape): { shape.base * math.pow(shape.growth, number) };
        };
        if not (asked <= convert.exact(f64, EXPERIENCE_MAX)) {
            return .error(.invalid(.{ problem = .too_much, level }));
        }
        let threshold := convert.exact(u64, math.round(math.max(asked, 0.0)));
        if threshold <= levels.thresholds[level - 1] {
            return .error(.invalid(.{ problem = .not_rising, level }));
        }
        levels.thresholds[level] = threshold;
    }
    return .value(levels);
};

/// The whole experience `level` starts at, `.none` past the last.
pub const Levels.experience_for := fn(levels: *Levels($level_max), level: u64) -> ?u64 {
    return if level <= level_max { .some(levels.thresholds[level]) } else { .none };
};

/// The level so much experience reaches.
pub const Levels.level_at := fn(levels: *Levels($level_max), experience: u64) -> u64 {
    // The thresholds rise, so the last one reached lies between the two that close in on it.
    let mut reached: u64 = 0;
    let mut beyond: u64 = level_max + 1;
    while beyond - reached > 1 limit iterations 64 {
        let middle := (reached + beyond) / 2;
        if levels.thresholds[middle] <= experience {
            reached = middle;
        } else {
            beyond = middle;
        }
    }
    return reached;
};

pub const Progression := struct {
    level: u64 = 0;
    experience: u64 = 0;
    points_unspent: u64 = 0;
} requires level <= LEVEL_MAX and experience <= EXPERIENCE_MAX;

/// Adds experience, held at the last level's, awards each new level's points and says how many levels it gained. A
/// level higher than its experience stays, whether the program set it or a save has it from when the curve had more
/// levels.
pub const Progression.add := fn(progression: *mut Progression, levels: *Levels($level_max), experience: u64) -> u64 {
    let sum := math.add_saturate(progression.experience, experience);
    progression.experience = math.min(sum, levels.thresholds[level_max]);
    let level := math.max(progression.level, levels.level_at(progression.experience));
    let gained := level - progression.level;
    progression.level = level;
    let points := gained * levels.points_per_level;
    progression.points_unspent = math.add_saturate(progression.points_unspent, points);
    return gained;
};

/// How far along to the next level, 1 at the last.
pub const Progression.share := fn(progression: *Progression, levels: *Levels($level_max)) -> f32 {
    if progression.level >= level_max {
        return 1.0;
    }
    let low := levels.thresholds[progression.level];
    let high := levels.thresholds[progression.level + 1];
    let along := math.clamp(progression.experience, low ..= high) - low;
    return convert.round_nearest(f32, convert.exact(f64, along) / convert.exact(f64, high - low));
};

pub const Progression.points_spend := fn(
    progression: *mut Progression,
    points: u64,
) -> Result(void, union { too_few_points: struct { left: u64; }; }) {
    if points > progression.points_unspent {
        return .error(.too_few_points(.{ left = progression.points_unspent }));
    }
    progression.points_unspent -= points;
};

const LEVEL: u64 = 0;
const EXPERIENCE: u64 = 1;
const EXPERIENCE_LEFT: u64 = 2;
const POINTS: u64 = 3;
/// What `context.live` shows of it, see `show`.
pub const PROGRESSION: live.Kind = .{
    name = "progression",
    numbers = .{
        .{ name = "level", bound = .overwrites },
        .{ name = "experience" },
        .{ name = "experience to the next level" },
        .{ name = "points unspent" },
    },
};

/// Writes the numbers into `object` for `context.live`. Whoever holds the progression opens the object with
/// `PROGRESSION` and keeps it beside the progression, never inside it, calls this on its own thread after the last
/// change of a frame and after a load, and closes the object where the progression ends. One is for a creature somebody
/// watches, not for every one of a crowd.
pub const Progression.show := fn(progression: *Progression, levels: *Levels($level_max), object: live.Object) {
    let next := levels.experience_for(progression.level + 1).or(progression.experience);
    context.live.capacity_set(object, LEVEL, level_max);
    context.live.set(object, LEVEL, progression.level);
    context.live.set(object, EXPERIENCE, progression.experience);
    context.live.set(object, EXPERIENCE_LEFT, math.subtract_saturate(next, progression.experience));
    context.live.set(object, POINTS, progression.points_unspent);
};
