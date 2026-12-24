//! Chance that feels fair: a `Bag` that gives everything in it before anything comes again, and a `Streak` whose chance
//! grows with every miss and still comes out as the one asked for.
scope fair;

const .{ convert, list, live, math, random } := scope "std";

/// The least chance of a streak. A rarer one takes thousands of tries and is loot with pity.
pub const CHANCE_MIN: f64 = 0.001;

/// Halvings of the interval the step lies in: 2^-48 of the chance is far below what an `f32` keeps.
const HALVINGS: u32 = 48;

/// Holds up to `capacity` things and hands them out shuffled. The two lists stand apart, so a thing that a later
/// version has not is only missing from a saved bag.
pub const Bag := struct(T: type, capacity: u64) {
    /// What is left of this round, the next one last. A new bag has nothing left, so the first draw shuffles.
    coming: list.Fixed(T, capacity) = .{};
    given: list.Fixed(T, capacity) = .{};
    last: ?T = .none;
    /// Never opens a round with what closed the one before, unless there is nothing else.
    is_repeat_avoided: b8 = false;
    round: u64 = 0;
} requires T: Equatable;

/// `copies` more of `item`. The next draw begins a round with them in it; what was left of the one under way is not
/// given, so a bag is best filled before its first draw. No copies change nothing.
pub const Bag.add := fn(bag: *mut Bag($T, $capacity), item: T, copies: u64 = 1) -> Result(void, union { full; }) {
    if copies > math.subtract_saturate(capacity, bag.count()) {
        return .error(.full);
    }
    if copies == 0 {
        return;
    }
    bag.round_end();
    for _ in 0 .. copies {
        bag.given.push(item)!;
    }
};

/// How many things it holds, given or not.
pub const Bag.count := fn(bag: *Bag($T, $capacity)) -> u64 {
    return bag.coming.count + bag.given.count;
};

/// Puts what was not given to what was.
const Bag.round_end := fn(bag: *mut Bag($T, $capacity)) {
    while let .some(item) := bag.coming.pop() limit iterations capacity + 1 {
        if bag.given.push(item) is .error(_) {
            // Only a document has more than `capacity` in both lists, and then the bag holds as much as it can.
            return;
        }
    }
};

pub const Bag.left := fn(bag: *Bag($T, $capacity)) -> u64 {
    return bag.coming.count;
};

/// `.none` from a bag with nothing in it.
pub const Bag.draw := fn(bag: *mut Bag($T, $capacity), generator: *mut random.Generator) -> ?T {
    if bag.coming.count == 0 {
        bag.refill(generator);
    }
    let item := bag.coming.pop()?;
    _ = bag.given.push(item);
    bag.last = .some(item);
    return .some(item);
};

const Bag.refill := fn(bag: *mut Bag($T, $capacity), generator: *mut random.Generator) {
    if bag.given.count == 0 {
        return;
    }
    bag.coming = bag.given;
    bag.given.clear();
    let items := bag.coming.view();
    generator.shuffle(items);
    // Changing places with the first one that differs keeps the count of each in every round.
    let next := items.count - 1;
    if let .some(last) := bag.last and bag.is_repeat_avoided and items[next] == last {
        for position in 0 .. next {
            if items[position] != last {
                (items[next], items[position]) = (items[position], items[next]);
                break;
            }
        }
    }
    bag.round = math.add_saturate(bag.round, 1);
};

/// As before the first draw.
pub const Bag.reset := fn(bag: *mut Bag($T, $capacity)) {
    bag.round_end();
    bag.last = .none;
    bag.round = 0;
};

const LEFT: u64 = 0;
const ROUNDS: u64 = 1;
/// What `context.live` shows of it, see `show`.
pub const Bag.KIND: live.Kind = .{
    name = "fair bag",
    numbers = .{ .{ name = "left in the round", bound = .overwrites }, .{ name = "rounds" } },
};

/// Writes the counts into `object` for `context.live`. Whoever holds the bag opens the object with `Bag.KIND` and keeps
/// it beside the bag, never inside it, calls this on its own thread after the last change of a frame and after a load,
/// and closes the object where the bag ends.
pub const Bag.show := fn(bag: *Bag($T, $capacity), object: live.Object) {
    context.live.capacity_set(object, LEFT, bag.count());
    context.live.set(object, LEFT, bag.left());
    context.live.set(object, ROUNDS, bag.round);
};

/// A chance of `step` on the first try, twice that on the second and so on, back to the start after a hit. Its long
/// run is `chance`.
pub const Streak := struct {
    chance: f64;
    step: f64;
    misses: u32 = 0;
} requires step > 0.0 and step <= 1.0;

/// The step that comes out as `chance`. It is found by halving, so a chance the program fixes belongs in a constant,
/// `const CRITICAL := fair.streak(0.25);`, which finds it while compiling.
pub const streak := fn(chance: f64) -> Streak
requires chance >= CHANCE_MIN and chance <= 1.0
{
    if chance == 1.0 {
        return .{ chance, step = 1.0 };
    }
    // The rate climbs with the step, and a step of the chance itself is past it already.
    let mut low: f64 = 0.0;
    let mut high := chance;
    for _ in 0 .. HALVINGS {
        let middle := (low + high) * 0.5;
        if rate_of(middle) < chance {
            low = middle;
        } else {
            high = middle;
        }
    }
    return .{ chance, step = high };
};

/// One over the mean number of tries.
const rate_of := fn(step: f64) -> f64 {
    let mut unmet: f64 = 1.0;
    let mut tries: f64 = 0.0;
    for count in 1 ..= tries_until_sure(step) {
        let hit := math.min(1.0, step * convert.exact(f64, count)) * unmet;
        tries += convert.exact(f64, count) * hit;
        unmet -= hit;
        if unmet <= 0.0 {
            break;
        }
    }
    return 1.0 / tries;
};

const tries_until_sure := fn(step: f64) -> u32 {
    return convert.saturate(u32, math.ceil(1.0 / step));
};

/// The try that hits whatever is drawn, counted from the last hit.
pub const Streak.tries_max := fn(run: *Streak) -> u32 {
    return tries_until_sure(run.step);
};

/// The chance of the next try.
pub const Streak.chance_next := fn(run: *Streak) -> f64 {
    let tries := math.add_saturate(run.misses, 1);
    // By count, so that rounding never lets a streak run on.
    return if tries >= run.tries_max() { 1.0 } else { math.min(1.0, run.step * convert.exact(f64, tries)) };
};

pub const Streak.roll := fn(run: *mut Streak, generator: *mut random.Generator) -> b8 {
    let is_hit := generator.chance(run.chance_next());
    run.misses = if is_hit { 0 } else { math.add_saturate(run.misses, 1) };
    return is_hit;
};

const MISSES: u64 = 0;
const CHANCE_NEXT: u64 = 1;
/// What `context.live` shows of it, see `show`.
pub const Streak.KIND: live.Kind = .{
    name = "fair streak",
    numbers = .{ .{ name = "misses", bound = .overwrites }, .{ name = "next chance in thousandths" } },
};

/// Writes the numbers into `object` for `context.live`. Whoever holds the streak opens the object with `Streak.KIND`
/// and keeps it beside the streak, never inside it, calls this on its own thread after the last change of a frame and
/// after a load, and closes the object where the streak ends.
pub const Streak.show := fn(run: *Streak, object: live.Object) {
    context.live.capacity_set(object, MISSES, run.tries_max());
    context.live.set(object, MISSES, run.misses);
    context.live.set(object, CHANCE_NEXT, convert.saturate(u64, run.chance_next() * 1000.0));
};
