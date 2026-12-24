//! Numerical methods over `f64`: differential equations, roots, minima, integrals, linear systems, splines, histograms
//! and springs. `math.numerics` names it. A method that iterates says how it ended: its answer carries the iterations
//! it took, and its error the point it stopped at. The caller's function is a compile time argument, so a loop calls it
//! directly, and it may capture what it needs.
//!
//! ```nya
//! let root := numerics.root_brent(0.0..=2.0, fn(x) x * x - 2.0)!;
//! log.debug(f"{root.x} in {root.iterations} steps");
//! ```
scope numerics;

const .{ convert, math, meta, slice } := scope "std";
const elementary := scope "std/math/elementary";

/// The distance from 1 to the next `f64`.
const EPSILON: f64 = 0x1p-52;

/// `(sqrt(5) - 1) / 2`: what a golden section keeps of its interval.
const GOLDEN: f64 = 0.61803398874989484820;

/// How often adaptive Simpson halves an interval, and how often it calls its function in all.
const INTEGRATE_DEPTH_MAX: u32 = 48;
const INTEGRATE_CALLS_MAX: u32 = 65536;

/// The error of two halves against their whole, for a fourth order rule: `2^4 - 1`.
const RICHARDSON: f64 = 15.0;

/// A longer frame is a stall, and a spring moves on by only this much of it, in seconds.
const SPRING_STEP_MAX: f32 = 0.1;

// DIFFERENTIAL EQUATIONS

/// One step of `y' = rate(time, y)`. First order: the error of a run halves with its step.
pub const step_euler_explicit := fn(
    state: f64[$N],
    time: f64,
    step: f64,
    $rate: fn(time: f64, state: f64[N]) -> f64[N],
) -> f64[N]
requires N > 0
{
    return moved(state, step, rate(time, state));
};

/// Symplectic, for a state that holds all positions, then all their velocities: the velocities move first, then the
/// positions by the new velocities. Energy stays bounded where `step_euler_explicit`'s grows. Two calls a step.
pub const step_euler_semi_implicit := fn(
    state: f64[$N],
    time: f64,
    step: f64,
    $rate: fn(time: f64, state: f64[N]) -> f64[N],
) -> f64[N]
requires N % 2 == 0
{
    let mut next := state;
    let pushes := rate(time, next);
    for index in N / 2 .. N {
        next[index] += step * pushes[index];
    }
    let velocities := rate(time, next);
    for index in 0 .. N / 2 {
        next[index] += step * velocities[index];
    }
    return next;
};

/// The classic Runge-Kutta step. Fourth order: the error of a run falls sixteen fold as its step halves. Four calls.
pub const step_rk4 := fn(state: f64[$N], time: f64, step: f64, $rate: fn(time: f64, state: f64[N]) -> f64[N]) -> f64[N]
requires N > 0
{
    let half := 0.5 * step;
    let first := rate(time, state);
    let second := rate(time + half, moved(state, half, first));
    let third := rate(time + half, moved(state, half, second));
    let fourth := rate(time + step, moved(state, step, third));
    let mut next := state;
    for index in 0 .. N {
        next[index] += step / 6.0 * (first[index] + 2.0 * second[index] + 2.0 * third[index] + fourth[index]);
    }
    return next;
};

const moved := fn(state: f64[$N], step: f64, rate: f64[N]) -> f64[N] {
    let mut next := state;
    for index in 0 .. N {
        next[index] += step * rate[index];
    }
    return next;
};

/// What `advance_adaptive` keeps between calls: the step it found carries over, and the counts show what it cost.
pub const Adaptive := struct {
    /// The error one step may make in a component, against one plus the component's size.
    tolerance: f64 = 1e-9;
    /// The next step to try. `.none` starts at a hundredth of the first interval.
    step: ?f64 = .none;
    /// `.none` is 1e-12 of the interval.
    step_min: ?f64 = .none;
    /// `.none` is the whole interval.
    step_max: ?f64 = .none;
    steps_max: u32 = 100_000;
    accepted: u64 = 0;
    rejected: u64 = 0;
} requires tolerance > 0.0;

/// Where a run stopped short. The state and the time stay at the last step it kept.
pub const AdvanceError := union {
    /// The smallest step still misses the tolerance: the equation is stiff there or has a pole.
    too_steep: struct { time: f64; step: f64; };
    not_finite: struct { time: f64; };
    too_many_steps: struct { time: f64; };
};

// Dormand and Prince's tableau, J. Comp. Appl. Math. 6, 1980. The last row is also the fifth order result.
const STAGE_TIMES: f64[7] = .{ 0.0, 1.0 / 5.0, 3.0 / 10.0, 4.0 / 5.0, 8.0 / 9.0, 1.0, 1.0 };
const STAGE_WEIGHTS: f64[7][6] = .{
    .{ 0.0, 0.0, 0.0, 0.0, 0.0, 0.0 },
    .{ 1.0 / 5.0, 0.0, 0.0, 0.0, 0.0, 0.0 },
    .{ 3.0 / 40.0, 9.0 / 40.0, 0.0, 0.0, 0.0, 0.0 },
    .{ 44.0 / 45.0, -56.0 / 15.0, 32.0 / 9.0, 0.0, 0.0, 0.0 },
    .{ 19372.0 / 6561.0, -25360.0 / 2187.0, 64448.0 / 6561.0, -212.0 / 729.0, 0.0, 0.0 },
    .{ 9017.0 / 3168.0, -355.0 / 33.0, 46732.0 / 5247.0, 49.0 / 176.0, -5103.0 / 18656.0, 0.0 },
    .{ 35.0 / 384.0, 0.0, 500.0 / 1113.0, 125.0 / 192.0, -2187.0 / 6784.0, 11.0 / 84.0 },
};
/// The fourth order result, whose distance from the fifth order one is the estimate of the error.
const FOURTH_ORDER_WEIGHTS: f64[7] = .{
    5179.0 / 57600.0,
    0.0,
    7571.0 / 16695.0,
    393.0 / 640.0,
    -92097.0 / 339200.0,
    187.0 / 2100.0,
    1.0 / 40.0,
};

/// By how much one step's length may differ from the last one's.
const STEP_SHRINK_MOST: f64 = 0.2;
const STEP_GROW_MOST: f64 = 5.0;

/// Moves `state` from `time` to exactly `until`, in steps as long as the tolerance allows.
pub const advance_adaptive := fn(
    state: *mut f64[$N],
    time: *mut f64,
    until: f64,
    control: *mut Adaptive,
    $rate: fn(time: f64, state: f64[N]) -> f64[N],
) -> Result(void, AdvanceError)
requires *time <= until
{
    let span := until - *time;
    let step_max := control.step_max.or(span);
    let step_min := math.min(control.step_min.or(span * 1e-12), step_max);
    let mut step := control.step.or(span * 0.01);

    for _ in 0 .. control.steps_max {
        let left := until - *time;
        if left <= 0.0 {
            break;
        }
        step = math.clamp(step, step_min ..= step_max);
        // The last step ends on `until` itself, not where rounding would put it.
        let is_last := step >= left;
        if is_last {
            step = left;
        }

        let mut stages: f64[7][N] = .{};
        for stage in u64.(0) .. 7 {
            let at := combined(*state, step, stages[..stage], STAGE_WEIGHTS[stage][..stage]);
            stages[stage] = rate(*time + STAGE_TIMES[stage] * step, at);
        }
        let next := combined(*state, step, stages[..6], STAGE_WEIGHTS[6][..]);
        let rough := combined(*state, step, stages[..], FOURTH_ORDER_WEIGHTS[..]);

        let mut miss: f64 = 0.0;
        for index in 0 .. N {
            let extent := 1.0 + math.max(math.abs(state[index]), math.abs(next[index]));
            miss = math.max(miss, math.abs(next[index] - rough[index]) / (control.tolerance * extent));
        }
        // A trial step may overflow where a shorter one does not, so that only rejects it.
        if not math.is_finite(miss) {
            control.rejected += 1;
            if step <= step_min {
                return .error(.not_finite(.{ time = *time }));
            }
            step *= STEP_SHRINK_MOST;
            continue;
        }

        // The best next step scales with the fifth root of the miss; a tenth is kept back, and the change is bounded.
        let factor := if miss > 0.0 {
            math.clamp(0.9 * math.pow(miss, -0.2), STEP_SHRINK_MOST ..= STEP_GROW_MOST)
        } else {
            STEP_GROW_MOST
        };
        if miss <= 1.0 {
            *state = next;
            *time = if is_last { until } else { *time + step };
            control.accepted += 1;
            // A step cut short to end on `until` says nothing about the next one, so the one before it carries over.
            if not is_last {
                step = math.clamp(step * factor, step_min ..= step_max);
                control.step = .some(step);
            }
            continue;
        }
        control.rejected += 1;
        if step <= step_min {
            return .error(.too_steep(.{ time = *time, step }));
        }
        step *= factor;
    }
    if *time < until {
        return .error(.too_many_steps(.{ time = *time }));
    }
};

const combined := fn(state: f64[$N], step: f64, stages: Slice(*f64[N]), weights: Slice(*f64)) -> f64[N] {
    let mut next := state;
    for index in 0 .. N {
        let mut rate: f64 = 0.0;
        for stage in 0 .. stages.count {
            rate += weights[stage] * stages[stage][index];
        }
        next[index] += step * rate;
    }
    return next;
};

// ROOTS AND MINIMA

pub const Search := struct {
    /// How near the answer must be: this much, or this share of an answer above 1. An `f64`'s own precision is enough
    /// where it asks for more.
    tolerance: f64 = 1e-12;
    iterations_max: u32 = 200;
} requires tolerance > 0.0;

pub const Found := struct {
    x: f64;
    iterations: u32;
};

pub const SearchError := union {
    /// The function has one sign at both ends, so no crossing is known to lie between.
    no_crossing: struct { at_low: f64; at_high: f64; };
    /// The slope there is zero or not finite, so no line leads on.
    flat: struct { x: f64; };
    not_finite: struct { x: f64; };
    not_converged: Found;
};

const Search.reached := fn(search: Search, x: f64) -> f64 {
    return math.max(search.tolerance * math.max(1.0, math.abs(x)), EPSILON * math.abs(x));
};

const crosses := fn(at_low: f64, at_high: f64) -> Result(void, SearchError) {
    // A NaN at an end is no sign either.
    if math.is_nan(at_low) or math.is_nan(at_high) or (at_low > 0.0) == (at_high > 0.0) {
        return .error(.no_crossing(.{ at_low, at_high }));
    }
};

/// A root by halving the range, between whose ends `function` must change its sign. Fails to converge only where
/// `iterations_max` halvings cannot close the range.
pub const root_bisect := fn(
    range: RangeInclusive(f64),
    $function: fn(x: f64) -> f64,
    search: Search = .{},
) -> Result(Found, SearchError)
requires range.start <= range.end
{
    let mut low := range.start;
    let mut high := range.end;
    let at_low := function(low);
    let at_high := function(high);
    if at_low == 0.0 {
        return .value(.{ x = low, iterations = 0 });
    }
    if at_high == 0.0 {
        return .value(.{ x = high, iterations = 0 });
    }
    crosses(at_low, at_high)!;

    for iteration in 0 .. search.iterations_max {
        // Each half on its own, since the whole range may be wider than an `f64` reaches.
        let half := high * 0.5 - low * 0.5;
        let middle := low + half;
        let at_middle := function(middle);
        if math.is_nan(at_middle) {
            return .error(.not_finite(.{ x = middle }));
        }
        if at_middle == 0.0 or half <= search.reached(middle) {
            return .value(.{ x = middle, iterations = iteration + 1 });
        }
        if (at_middle > 0.0) == (at_low > 0.0) {
            low = middle;
        } else {
            high = middle;
        }
    }
    return .error(.not_converged(.{ x = low * 0.5 + high * 0.5, iterations = search.iterations_max }));
};

/// A root near `guess` by Newton's method: the digits that are right double each step, once it is near.
pub const root_newton := fn(
    guess: f64,
    $function: fn(x: f64) -> f64,
    $slope: fn(x: f64) -> f64,
    search: Search = .{},
) -> Result(Found, SearchError) {
    let mut x := guess;
    for iteration in 0 .. search.iterations_max {
        let value := function(x);
        if value == 0.0 {
            return .value(.{ x, iterations = iteration });
        }
        let steepness := slope(x);
        if steepness == 0.0 or not math.is_finite(steepness) {
            return .error(.flat(.{ x }));
        }
        let step := value / steepness;
        let next := x - step;
        if not math.is_finite(next) {
            return .error(.not_finite(.{ x }));
        }
        x = next;
        if math.abs(step) <= search.reached(x) {
            return .value(.{ x, iterations = iteration + 1 });
        }
    }
    return .error(.not_converged(.{ x, iterations = search.iterations_max }));
};

/// Newton's method without a slope: the line through the last two points stands for it. The root may lie outside them.
pub const root_secant := fn(
    first: f64,
    second: f64,
    $function: fn(x: f64) -> f64,
    search: Search = .{},
) -> Result(Found, SearchError)
requires first != second
{
    let mut before := first;
    let mut x := second;
    let mut at_before := function(before);
    let mut at_x := function(x);
    for iteration in 0 .. search.iterations_max {
        if at_x == 0.0 {
            return .value(.{ x, iterations = iteration });
        }
        if at_x == at_before {
            return .error(.flat(.{ x }));
        }
        let step := at_x * (x - before) / (at_x - at_before);
        before = x;
        at_before = at_x;
        x -= step;
        if not math.is_finite(x) {
            return .error(.not_finite(.{ x = before }));
        }
        if math.abs(step) <= search.reached(x) {
            return .value(.{ x, iterations = iteration + 1 });
        }
        at_x = function(x);
    }
    return .error(.not_converged(.{ x, iterations = search.iterations_max }));
};

/// The one to take where the slope is unknown: as sure as `root_bisect` and mostly as fast as `root_secant`.
///
/// Brent's zero, "Algorithms for Minimization without Derivatives", 1973, chapter 4: `best` is the nearest point so
/// far, `before` the one before it, and `across` the end that keeps a root between itself and `best`.
pub const root_brent := fn(
    range: RangeInclusive(f64),
    $function: fn(x: f64) -> f64,
    search: Search = .{},
) -> Result(Found, SearchError)
requires range.start <= range.end
{
    let mut before := range.start;
    let mut best := range.end;
    let mut at_before := function(before);
    let mut at_best := function(best);
    if at_before == 0.0 {
        return .value(.{ x = before, iterations = 0 });
    }
    if at_best == 0.0 {
        return .value(.{ x = best, iterations = 0 });
    }
    crosses(at_before, at_best)!;

    let mut across := before;
    let mut at_across := at_before;
    let mut step := best - before;
    let mut step_before := step;
    for iteration in 0 .. search.iterations_max {
        if (at_best > 0.0) == (at_across > 0.0) {
            across = before;
            at_across = at_before;
            step = best - before;
            step_before = step;
        }
        if math.abs(at_across) < math.abs(at_best) {
            before = best;
            best = across;
            across = before;
            at_before = at_best;
            at_best = at_across;
            at_across = at_before;
        }

        let tolerance := 2.0 * EPSILON * math.abs(best) + 0.5 * search.reached(best);
        let middle := 0.5 * across - 0.5 * best;
        if math.abs(middle) <= tolerance or at_best == 0.0 {
            return .value(.{ x = best, iterations = iteration });
        }

        let mut wanted := middle;
        let mut wanted_before := middle;
        if math.abs(step_before) >= tolerance and math.abs(at_before) > math.abs(at_best) {
            let ratio := at_best / at_before;
            let mut rise := 2.0 * middle * ratio;
            let mut run := 1.0 - ratio;
            if before != across {
                // Three points: the parabola through them, lying on its side.
                let near := at_best / at_across;
                let far := at_before / at_across;
                rise = ratio * (2.0 * middle * far * (far - near) - (best - before) * (near - 1.0));
                run = (far - 1.0) * (near - 1.0) * (ratio - 1.0);
            }
            if rise > 0.0 {
                run = -run;
            }
            rise = math.abs(rise);
            // Only a step well inside the range that shrinks faster than halving would.
            if 2.0 * rise < math.min(3.0 * middle * run - math.abs(tolerance * run), math.abs(step_before * run)) {
                wanted = rise / run;
                wanted_before = step;
            }
        }
        step = wanted;
        step_before = wanted_before;

        before = best;
        at_before = at_best;
        best += if math.abs(step) > tolerance { step } else { math.copy_sign(tolerance, middle) };
        at_best = function(best);
        if math.is_nan(at_best) {
            return .error(.not_finite(.{ x = best }));
        }
    }
    return .error(.not_converged(.{ x = best, iterations = search.iterations_max }));
};

/// Where a function with one valley in the range is least, by golden section, at one call a step. A function is flat
/// near its minimum, so the answer is good to about the square root of the machine's precision, whatever the tolerance
/// asks.
pub const minimum_golden := fn(
    range: RangeInclusive(f64),
    $function: fn(x: f64) -> f64,
    search: Search = .{},
) -> Result(Found, SearchError)
requires range.start <= range.end
{
    let mut low := range.start;
    let mut high := range.end;
    let mut left := high - GOLDEN * (high - low);
    let mut right := low + GOLDEN * (high - low);
    let mut at_left := function(left);
    let mut at_right := function(right);
    for iteration in 0 .. search.iterations_max {
        let middle := 0.5 * (low + high);
        if high - low <= 2.0 * search.reached(middle) {
            return .value(.{ x = middle, iterations = iteration });
        }
        if math.is_nan(at_left) or math.is_nan(at_right) {
            return .error(.not_finite(.{ x = if math.is_nan(at_left) { left } else { right } }));
        }
        if at_left <= at_right {
            high = right;
            right = left;
            at_right = at_left;
            left = high - GOLDEN * (high - low);
            at_left = function(left);
        } else {
            low = left;
            left = right;
            at_left = at_right;
            right = low + GOLDEN * (high - low);
            at_right = function(right);
        }
    }
    return .error(.not_converged(.{ x = 0.5 * (low + high), iterations = search.iterations_max }));
};

// INTEGRALS

/// By the trapezoid rule over `intervals` equal parts.
pub const integrate_trapezoid := fn(range: Range(f64), intervals: u32, $function: fn(x: f64) -> f64) -> f64
requires intervals > 0
{
    let width := (range.end - range.start) / intervals;
    let mut sum := 0.5 * (function(range.start) + function(range.end));
    for index in 1 .. intervals {
        sum += function(range.start + index * width);
    }
    return sum * width;
};

/// By Simpson's rule over `intervals` equal parts, taken in pairs. Exact for cubics.
pub const integrate_simpson := fn(range: Range(f64), intervals: u32, $function: fn(x: f64) -> f64) -> f64
requires intervals > 0 and intervals % 2 == 0
{
    let width := (range.end - range.start) / intervals;
    let mut sum := function(range.start) + function(range.end);
    for index in 1 .. intervals {
        let weight: f64 = if index % 2 == 1 { 4.0 } else { 2.0 };
        sum += weight * function(range.start + index * width);
    }
    return sum * width / 3.0;
};

pub const Integral := struct {
    value: f64;
    calls: u32;
};

pub const IntegrateError := union {
    /// The halvings or the calls ran out near this `x`.
    too_steep: struct { x: f64; calls: u32; };
    not_finite;
};

const Segment := struct {
    start: f64 = 0.0;
    end: f64 = 0.0;
    at_start: f64 = 0.0;
    at_middle: f64 = 0.0;
    at_end: f64 = 0.0;
    whole: f64 = 0.0;
    tolerance: f64 = 0.0;
    depth: u32 = 0;
};

/// To within about `tolerance`, by Simpson's rule, halving only where the function needs it.
pub const integrate_adaptive := fn(
    range: Range(f64),
    tolerance: f64,
    $function: fn(x: f64) -> f64,
) -> Result(Integral, IntegrateError)
requires tolerance > 0.0
{
    let at_start := function(range.start);
    let at_end := function(range.end);
    let at_middle := function(0.5 * (range.start + range.end));
    let mut calls: u32 = 3;
    let mut total: f64 = 0.0;

    // The left half is always taken first, so at most one right half waits per level.
    let mut waiting: Segment[INTEGRATE_DEPTH_MAX + 1] = .{};
    let mut waiting_count: u32 = 1;
    waiting[0] = .{
        start = range.start,
        end = range.end,
        at_start,
        at_middle,
        at_end,
        whole = simpson(range.end - range.start, at_start, at_middle, at_end),
        tolerance,
    };
    while waiting_count > 0 limit iterations INTEGRATE_CALLS_MAX {
        waiting_count -= 1;
        let segment := waiting[waiting_count];
        let middle := 0.5 * (segment.start + segment.end);
        let at_left := function(0.5 * (segment.start + middle));
        let at_right := function(0.5 * (middle + segment.end));
        calls += 2;

        let left := simpson(middle - segment.start, segment.at_start, at_left, segment.at_middle);
        let right := simpson(segment.end - middle, segment.at_middle, at_right, segment.at_end);
        let change := left + right - segment.whole;
        if math.is_nan(change) {
            return .error(.not_finite);
        }
        if math.abs(change) <= RICHARDSON * segment.tolerance {
            total += left + right + change / RICHARDSON;
            continue;
        }
        if segment.depth == INTEGRATE_DEPTH_MAX or calls >= INTEGRATE_CALLS_MAX {
            return .error(.too_steep(.{ x = middle, calls }));
        }

        let halved := segment.tolerance * 0.5;
        let depth := segment.depth + 1;
        waiting[waiting_count] = .{
            start = middle,
            end = segment.end,
            at_start = segment.at_middle,
            at_middle = at_right,
            at_end = segment.at_end,
            whole = right,
            tolerance = halved,
            depth,
        };
        waiting[waiting_count + 1] = .{
            start = segment.start,
            end = middle,
            at_start = segment.at_start,
            at_middle = at_left,
            at_end = segment.at_middle,
            whole = left,
            tolerance = halved,
            depth,
        };
        waiting_count += 2;
    }
    return if math.is_finite(total) { .value(.{ value = total, calls }) } else { .error(.not_finite) };
};

const simpson := fn(width: f64, at_start: f64, at_middle: f64, at_end: f64) -> f64 {
    return width / 6.0 * (at_start + 4.0 * at_middle + at_end);
};

// LINEAR SYSTEMS

pub const LinearError := union {
    /// To working precision, the column depends on those before it, however large or small its numbers are.
    singular: struct { column: u64; };
    not_finite;
};

/// The `x` with `rows * x = right`, by Gaussian elimination with partial pivoting. `rows[r][c]` is row `r`, column `c`.
/// Each row and each column is first scaled near 1 by a power of two, which rounds nothing, so the units of an equation
/// or an unknown do not matter.
pub const linear_solve := fn(rows: f64[$N][N], right: f64[N]) -> Result(f64[N], LinearError) {
    let mut left := rows;
    let mut solution := right;
    // The exponent of each row's largest number, and of each column's once its rows are scaled.
    let mut row_powers: s32[N] = .{};
    let mut column_powers: s32[N] = .{};
    for row in 0 .. N {
        let mut largest: f64 = 0.0;
        for column in 0 .. N {
            largest = math.max(largest, math.abs(left[row][column]));
        }
        if not math.is_finite(largest) {
            return .error(.not_finite);
        }
        row_powers[row] = if largest > 0.0 { elementary.exponent(largest) } else { 0 };
    }
    for column in 0 .. N {
        let mut most: s32 = POWER_NONE;
        for row in 0 .. N {
            let size := math.abs(left[row][column]);
            if size > 0.0 {
                most = math.max(most, elementary.exponent(size) - row_powers[row]);
            }
        }
        column_powers[column] = if most == POWER_NONE { 0 } else { most };
    }
    for row in 0 .. N {
        for column in 0 .. N {
            left[row][column] = elementary.scale(left[row][column], -row_powers[row] - column_powers[column]);
        }
        solution[row] = elementary.scale(solution[row], -row_powers[row]);
    }

    // Beside numbers near 1 a pivot this small is rounding, not information.
    let noise := convert.round_nearest(f64, N) * EPSILON;
    for column in 0 .. N {
        let mut pivot := column;
        for row in column + 1 .. N {
            if math.abs(left[row][column]) > math.abs(left[pivot][column]) {
                pivot = row;
            }
        }
        if math.abs(left[pivot][column]) <= noise {
            return .error(.singular(.{ column }));
        }
        slice.swap(left[..], column, pivot);
        slice.swap(solution[..], column, pivot);
        for row in column + 1 .. N {
            let factor := left[row][column] / left[column][column];
            for place in column .. N {
                left[row][place] -= factor * left[column][place];
            }
            solution[row] -= factor * solution[column];
        }
    }

    for done in 1 ..= N {
        let row := N - done;
        for column in row + 1 .. N {
            solution[row] -= left[row][column] * solution[column];
        }
        solution[row] /= left[row][row];
    }
    for column in 0 .. N {
        solution[column] = elementary.scale(solution[column], -column_powers[column]);
        if not math.is_finite(solution[column]) {
            return .error(.not_finite);
        }
    }
    return .value(solution);
};

/// Less than the power of any number in a scaled row.
const POWER_NONE: s32 = -10000;

// SPLINES

pub const Knot := struct {
    x: f64 = 0.0;
    y: f64 = 0.0;
};

/// The smoothest curve through `N` knots: a cubic between each two, its slope and its curvature continuous, and no
/// curvature at either end.
pub const CubicSpline := struct(N: u64) {
    knots: Knot[N];
    /// The second derivative at each knot.
    curvatures: f64[N];
} requires N >= 2;

/// The first knot that is not finite, or whose `x` is not above the one before it.
pub const KnotError := union {
    not_finite: struct { index: u64; };
    not_increasing: struct { index: u64; };
};

pub const cubic_spline := fn(knots: Knot[$N]) -> Result(CubicSpline(N), KnotError)
requires N >= 2
{
    for index in 0 .. N {
        if not math.is_finite(knots[index].x) or not math.is_finite(knots[index].y) {
            return .error(.not_finite(.{ index }));
        }
        if index > 0 and knots[index].x <= knots[index - 1].x {
            return .error(.not_increasing(.{ index }));
        }
    }

    // The curvatures solve a system with three diagonals whose middle one dominates, so no pivoting is needed.
    let mut diagonal: f64[N] = .{};
    let mut curvatures: f64[N] = .{};
    for index in 1 .. N - 1 {
        let before := knots[index].x - knots[index - 1].x;
        let after := knots[index + 1].x - knots[index].x;
        let slope_before := (knots[index].y - knots[index - 1].y) / before;
        let slope_after := (knots[index + 1].y - knots[index].y) / after;
        diagonal[index] = 2.0 * (before + after);
        curvatures[index] = 6.0 * (slope_after - slope_before);
        if index > 1 {
            let factor := before / diagonal[index - 1];
            diagonal[index] -= factor * before;
            curvatures[index] -= factor * curvatures[index - 1];
        }
    }
    for done in 1 .. N - 1 {
        let index := N - 1 - done;
        let after := knots[index + 1].x - knots[index].x;
        curvatures[index] = (curvatures[index] - after * curvatures[index + 1]) / diagonal[index];
    }
    return .value(.{ knots, curvatures });
};

/// The curve's height at `x`, and past an end the height of the knot there.
pub const CubicSpline.sample := fn(spline: *CubicSpline($N), x: f64) -> f64
requires not math.is_nan(x)
{
    let after := slice.partition_point(spline.knots[..], fn[x](knot) knot.x <= x);
    if after == 0 {
        return spline.knots[0].y;
    }
    if after == N {
        return spline.knots[N - 1].y;
    }
    let left := spline.knots[after - 1];
    let right := spline.knots[after];
    let width := right.x - left.x;
    let a := (right.x - x) / width;
    let b := (x - left.x) / width;
    let bend := (a * a * a - a) * spline.curvatures[after - 1] + (b * b * b - b) * spline.curvatures[after];
    return a * left.y + b * right.y + bend * (width * width) / 6.0;
};

// HISTOGRAMS

/// Counts `samples` into equal bins over the range, both its ends counted, and returns how many fell into it. The
/// others, NaNs among them, are left out, so `samples.count` minus the result says how many. The bins start from zero.
pub const histogram_fill := fn(bins: Slice(*mut u64), samples: Slice(*f32), range: RangeInclusive(f32)) -> u64
requires bins.count > 0
    and range.start < range.end
    and math.is_finite(range.start)
    and math.is_finite(range.end)
{
    for bin in bins {
        *bin = 0;
    }
    // In f64 the span of two f32 neither overflows nor vanishes, so every share lies in [0, 1].
    let start := f64.(range.start);
    let span := range.end - start;
    let mut counted: u64 = 0;
    for sample in samples {
        if *sample >= range.start and *sample <= range.end {
            let share := (*sample - start) / span;
            let index := convert.truncate(u64, share * convert.round_nearest(f64, bins.count));
            bins[math.min(index, bins.count - 1)] += 1;
            counted += 1;
        }
    }
    return counted;
};

// SPRINGS

/// A value on a spring, stable at any step: move its target whenever you like and `follow` takes it up. `T` is a float
/// or a float vector.
///
/// ```nya
/// let mut zoom: Spring(f32) = .{ value = 1.0 };
/// camera.zoom = zoom.follow(target, seconds);
/// ```
pub const Spring := struct(T: type) {
    value: T;
    velocity: T = meta.zero(T);
    /// Swings a second.
    frequency: f32 = 4.0;
    /// 1 comes to rest soonest without passing the target; below it swings, above it creeps.
    damping: f32 = 1.0;
} requires frequency > 0.0 and damping >= 0.0;

/// Moves the spring on by `seconds`, a tenth of one at most, and gives its new value. One implicit Euler step.
pub const Spring.follow := fn(spring: *mut Spring($T), target: T, seconds: f32) -> T
requires seconds >= 0.0
{
    let step := math.min(seconds, SPRING_STEP_MAX);
    let pull := spring.frequency * math.tau;
    let friction := 1.0 + 2.0 * step * spring.damping * pull;
    let gain := step * (pull * pull);
    let share := 1.0 / (friction + step * gain);
    let value := (spring.value * friction + spring.velocity * step + target * (step * gain)) * share;
    let velocity := (spring.velocity + (target - spring.value) * gain) * share;
    spring.value = value;
    spring.velocity = velocity;
    return value;
};

/// Puts the spring at `value`, at rest: for a jump that easing would betray.
pub const Spring.reset := fn(spring: *mut Spring($T), value: T) {
    spring.value = value;
    spring.velocity = meta.zero(T);
};

/// Near the target and nearly at rest. One that passes its target at speed is not settled.
pub const Spring.is_settled := fn(spring: *Spring($T), target: T, tolerance: f32 = 1e-3) -> b8
requires tolerance > 0.0
{
    return size(target - spring.value) < tolerance and size(spring.velocity) < tolerance;
};

const size := fn(value: f32) -> f32 {
    return math.abs(value);
};
const size := fn(value: $V) -> f32
requires V: Vector
{
    return math.length(value);
};
