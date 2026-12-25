//! A number and what changes it: `(base + flats) * (1 + shares) * factors`, held inside its bounds. The program says
//! what a source is, an enum or a union of its own, so a stat explains itself in the program's words.
//!
//! ```nya
//! let mut strength: stat.Stat(Source) = .{ base = 10.0 };
//! strength.add(.{ source = .rage, operation = .share, amount = 0.5, remaining_s = 8.0 })!;
//! println(f"{strength.value()}: {strength.explain()}"); // 15.0: 10.0 base, +50% from .rage = 15.0
//! ```
scope stat;

const .{ convert, list, live, math } := scope "std";
const explain := scope "engine/rules/explain";
const keyed := scope "std/keyed";

pub const MODIFIERS_MAX: u64 = 16;

/// The base, every modifier and one bound.
pub const STEPS_MAX: u64 = MODIFIERS_MAX + 2;

/// A time this short is over, so ten steps of a tenth end what lasts a second. Statuses share it.
pub const EXPIRY_EPSILON_S: f32 = 0.0001;

pub const Operation := enum u8 {
    /// Added to the base.
    flat;
    /// A share of the base and the flats, summed with the other shares: two of 0.5 double.
    share;
    /// A factor of its own: two of 1.5 make 2.25.
    factor;
};

pub const Modifier := struct(Source: type) {
    source: Source;
    operation: Operation;
    amount: f32;
    /// `.none` holds until its source is removed.
    remaining_s: ?f32 = .none;
};

/// What an item or a status does to one stat, with no source yet: the form a data file holds.
pub const Change := struct(Name: type) {
    stat: Name;
    operation: Operation;
    amount: f32;
};

pub const Stat := struct(Source: type) {
    base: f32 = 0.0;
    minimum: f32 = f32.minimum;
    maximum: f32 = f32.maximum;
    /// The largest amount first, see `add`.
    modifiers: list.Fixed(Modifier(Source), MODIFIERS_MAX) = .{};
} requires Source: Equatable and math.is_finite(base) and minimum <= maximum;

/// Every stat of one creature, by the program's enum of stats.
pub const Stats := fn(Name: type, Source: type) -> type {
    return keyed.Keyed(Name, Stat(Source));
};

/// The value `explain` ends on, folded without writing the steps down: a read of one number costs one pass over the
/// modifiers, three of them in the order `explain` takes them, so both give the same bits.
pub const Stat.value := fn(stat: *Stat($Source)) -> f32 {
    let mut value := stat.base;
    for modifier in stat.modifiers {
        if modifier.operation == .flat {
            value = held(value + modifier.amount);
        }
    }
    let whole := value;
    let mut shares: f32 = 0.0;
    for modifier in stat.modifiers {
        if modifier.operation == .share {
            shares = held(shares + modifier.amount);
            value = held(whole * (1.0 + shares));
        }
    }
    for modifier in stat.modifiers {
        if modifier.operation == .factor {
            value = held(value * modifier.amount);
        }
    }
    return math.clamp(value, stat.minimum ..= stat.maximum);
};

/// The value and every step to it, flats before shares before factors, in each group the largest amount first. A step
/// past what an `f32` holds stops at its end, so a factor of 0 still makes 0 of it.
pub const Stat.explain := fn(stat: *Stat($Source)) -> explain.Steps(Source, STEPS_MAX) {
    let mut explained: explain.Steps(Source, STEPS_MAX) = .{};
    explained.take(.base, .none, stat.base, stat.base);
    for modifier in stat.modifiers {
        if modifier.operation == .flat {
            explained.take(.flat, .some(modifier.source), modifier.amount, held(explained.value + modifier.amount));
        }
    }
    let whole := explained.value;
    let mut shares: f32 = 0.0;
    for modifier in stat.modifiers {
        if modifier.operation == .share {
            shares = held(shares + modifier.amount);
            explained.take(.share, .some(modifier.source), modifier.amount, held(whole * (1.0 + shares)));
        }
    }
    for modifier in stat.modifiers {
        if modifier.operation == .factor {
            explained.take(.factor, .some(modifier.source), modifier.amount, held(explained.value * modifier.amount));
        }
    }
    if explained.value < stat.minimum {
        explained.take(.bound, .none, stat.minimum, stat.minimum);
    } else if explained.value > stat.maximum {
        explained.take(.bound, .none, stat.maximum, stat.maximum);
    }
    return explained;
};

const held := fn(value: f32) -> f32 {
    return math.clamp(value, f32.minimum ..= f32.maximum);
};

/// Puts it where its amount stands among the others and not behind the last: a sum of floats depends on its order, and
/// so a stat built again after a load, or by other steps, has the same bits. Equal amounts may stand either way.
///
/// `time_not_positive` is a time that is zero, negative, infinite or a NaN.
pub const Stat.add := fn(
    stat: *mut Stat($Source),
    modifier: Modifier(Source),
) -> Result(void, union { full; amount_not_finite; time_not_positive; }) {
    if not math.is_finite(modifier.amount) {
        return .error(.amount_not_finite);
    }
    if let .some(remaining_s) := modifier.remaining_s {
        if not (remaining_s > 0.0 and math.is_finite(remaining_s)) {
            return .error(.time_not_positive);
        }
    }
    let mut position: u64 = 0;
    while position < stat.modifiers.count and stat.modifiers[position].amount >= modifier.amount
        limit iterations MODIFIERS_MAX + 1
        {
            position += 1;
        }
    stat.modifiers.insert(position, modifier)!;
};

/// Takes off everything `source` put on and says how many that were.
pub const Stat.remove := fn(stat: *mut Stat($Source), source: Source) -> u64 {
    let before := stat.modifiers.count;
    stat.modifiers.retain(fn[source](modifier) modifier.source != source);
    return before - stat.modifiers.count;
};

/// The longest time a timed modifier of `source` still has, `.none` when it has no timed one.
pub const Stat.remaining := fn(stat: *Stat($Source), source: Source) -> ?f32 {
    let mut longest: ?f32 = .none;
    for modifier in stat.modifiers {
        if let .some(remaining_s) := modifier.remaining_s {
            if modifier.source == source {
                longest = .some(math.max(longest.or(0.0), remaining_s));
            }
        }
    }
    return longest;
};

/// Runs the timed modifiers down and says how many ended.
pub const Stat.tick := fn(stat: *mut Stat($Source), delta_s: f32) -> u64
requires delta_s >= 0.0
{
    for modifier in &mut stat.modifiers {
        if let .some(remaining_s) := &mut modifier.remaining_s {
            *remaining_s -= delta_s;
        }
    }
    let before := stat.modifiers.count;
    stat.modifiers.retain(fn(modifier) modifier.remaining_s.or(f32.maximum) > EXPIRY_EPSILON_S);
    return before - stat.modifiers.count;
};

/// Makes `change` the one modifier `source` has on `stat`, and says whether that changed anything. A save loaded into
/// fresh stats and a definition edited under a running game are both put right by it.
pub const Stat.keep := fn(
    stat: *mut Stat($Source),
    source: Source,
    operation: Operation,
    amount: f32,
) -> Result(b8, union { full; amount_not_finite; time_not_positive; }) {
    let mut count: u64 = 0;
    let mut is_current := false;
    for modifier in stat.modifiers {
        if modifier.source == source {
            count += 1;
            is_current = modifier.operation == operation and modifier.amount == amount and modifier.remaining_s is .none;
        }
    }
    if count == 1 and is_current {
        return .value(false);
    }
    _ = stat.remove(source);
    stat.add(.{ source, operation, amount })!;
    return .value(true);
};

/// Whether every modifier is one `add` would have taken, for a stat read from a save.
pub const Stat.verify := fn(stat: *Stat($Source)) -> Result(void, union { corrupt: struct { modifier: u64; }; }) {
    for position in 0 .. stat.modifiers.count {
        let modifier := &stat.modifiers[position];
        let is_timed := if let .some(remaining_s) := modifier.remaining_s {
            remaining_s > 0.0 and math.is_finite(remaining_s)
        } else {
            true
        };
        if not (math.is_finite(modifier.amount) and is_timed) {
            return .error(.corrupt(.{ modifier = position }));
        }
    }
};

/// `count` equal changes in one amount: flats and shares add up, factors multiply.
pub const stacked := fn(operation: Operation, amount: f32, count: u32) -> f32
requires count > 0
{
    if operation != .factor {
        return amount * convert.round_nearest(f32, count);
    }
    let mut product := amount;
    for _ in 1 .. count {
        product *= amount;
    }
    return product;
};

const MODIFIERS: u64 = 0;
const MODIFIERS_MOST: u64 = 1;
const NEXT_END: u64 = 2;
/// What `context.live` shows of it, see `show`.
pub const STATS: live.Kind = .{
    name = "stats",
    numbers = .{
        .{ name = "modifiers" },
        .{ name = "modifiers of the fullest stat", bound = .refuses },
        .{ name = "next end in milliseconds" },
    },
};

/// Writes the counts into `object` for `context.live`. Whoever holds the stats opens the object with `STATS` and keeps
/// it beside the stats, never inside them, calls this on its own thread after the last change of a frame and after a
/// load, and closes the object where the stats end. One is for a creature somebody watches, not for every one of a
/// crowd.
pub const show := fn(stats: *Stats($Name, $Source), object: live.Object) {
    let mut count: u64 = 0;
    let mut most: u64 = 0;
    let mut next_s: f32 = 0.0;
    for (_, stat) in *stats {
        count += stat.modifiers.count;
        most = math.max(most, stat.modifiers.count);
        for modifier in stat.modifiers {
            if let .some(remaining_s) := modifier.remaining_s and (next_s == 0.0 or remaining_s < next_s) {
                next_s = remaining_s;
            }
        }
    }
    context.live.set(object, MODIFIERS, count);
    context.live.capacity_set(object, MODIFIERS_MOST, MODIFIERS_MAX);
    context.live.set(object, MODIFIERS_MOST, most);
    context.live.set(object, NEXT_END, convert.saturate(u64, next_s * 1000.0));
};
