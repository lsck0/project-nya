//! Choosing by score: each action multiplies what it considers, and the highest wins. A brain is data over the game's
//! own enums of actions and inputs, tuned in a `.nc` file.
//!
//! ```nya
//! const FOE := behaviour.Brain(Action, Input).{ choices = .{
//!     .{ action = .attack, considerations = .{ .{ input = .distance, high = 20.0, curve = .linear, slope = -1.0,
//!         y_offset = 1.0 } } },
//!     .{ action = .flee, weight = 1.5, considerations = .{ .{ input = .health, curve = .logistic, slope = -1.0,
//!         exponent = 12.0, x_offset = 0.3, y_offset = 1.0 } } },
//! } }.checked()!;
//! let pick := FOE.pick(foe.action, 0.1, fn[foe](input) foe.read(input));
//! ```
scope utility;

const .{ arena, convert, error, io, math, text } := scope "std";

/// How a normalised input `x` turns into a score.
pub const Curve := enum u8 {
    /// `slope * (x - x_offset) + y_offset`
    linear;
    /// `slope * (x - x_offset) ^ exponent + y_offset`, and `y_offset` alone where the base is below zero and the
    /// exponent not whole.
    power;
    /// `slope / (1 + e ^ (-exponent * (x - x_offset))) + y_offset`
    logistic;
    /// `slope + y_offset` from `x_offset` on, `y_offset` below it.
    step;
    /// `slope / (x - x_offset) + y_offset`, and at `x_offset` itself 1 or 0 by the sign of `slope`.
    inverse;
};

/// One input through one curve, a factor of its action's score.
pub const Consideration := struct(Input: type) {
    input: Input;
    curve: Curve = .linear;
    /// The input's range, mapped onto 0 to 1 and held there. The other way around it falls.
    low: f32 = 0.0;
    high: f32 = 1.0;
    slope: f32 = 1.0;
    exponent: f32 = 1.0;
    x_offset: f32 = 0.0;
    y_offset: f32 = 0.0;
    /// How far it can pull its action down. At 0 it is ignored.
    weight: f32 = 1.0;
} requires math.is_finite(low) and math.is_finite(high) and low != high and math.is_finite(slope)
    and math.is_finite(exponent) and math.is_finite(x_offset) and math.is_finite(
        y_offset,
    ) and weight >= 0 and weight <= 1;

pub const Choice := struct(Action: type, Input: type) {
    action: Action;
    /// What the product is multiplied by, a band an urgent action is lifted into.
    weight: f32 = 1.0;
    /// Without any it always scores its weight, a floor the others must beat.
    considerations: Slice(*Consideration(Input)) = .{};
} requires math.is_finite(weight) and weight >= 0;

pub const Brain := struct(Action: type, Input: type) {
    choices: Slice(*Choice(Action, Input));
} requires Action: Equatable;

pub const BrainProblem := union {
    no_choices;
    /// The choice at the second place names the action of the one at the first.
    same_action: (u32, u32);
};

pub const BrainProblem.format := fn(
    problem: *BrainProblem,
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    switch *problem {
        case .no_choices: { out.write("a brain has at least one choice")!; };
        case .same_action(places): {
            out.write(f"choices[{places.0}] and choices[{places.1}] are the same action")!;
        };
    }
};

/// `brain` itself once it has choices, each action one. Called on a constant, a failure is the build's.
pub const Brain.checked := fn(brain: Brain($Action, $Input)) -> Result(Brain(Action, Input), BrainProblem) {
    if brain.choices.count == 0 {
        return .error(.no_choices);
    }
    for later in 0 .. brain.choices.count {
        for earlier in 0 .. later {
            if brain.choices[earlier].action == brain.choices[later].action {
                return .error(.same_action((convert.exact(u32, earlier), convert.exact(u32, later))));
            }
        }
    }
    return .value(brain);
};

/// What the curve answers for `input`, from 0 to 1. A curve whose arithmetic gives no number answers 0, so an action
/// nobody can score is not chosen.
pub const Consideration.answer := fn(consideration: *Consideration($Input), input: f32) -> f32 {
    let x := math.clamp((input - consideration.low) / (consideration.high - consideration.low), 0.0 ..= 1.0);
    let from_offset := x - consideration.x_offset;
    let slope := consideration.slope;
    let exponent := consideration.exponent;
    let shaped := switch consideration.curve {
        case .linear: { slope * from_offset };
        case .power: {
            let is_flat := from_offset < 0 and exponent != math.floor(exponent);
            if is_flat { 0.0 } else { slope * math.pow(from_offset, exponent) }
        };
        case .logistic: { slope / (1.0 + math.exp(-exponent * from_offset)) };
        case .step: { if x >= consideration.x_offset { slope } else { 0.0 } };
        case .inverse: {
            if from_offset == 0 {
                return if slope > 0 {
                    1.0
                } else if slope < 0 {
                    0.0
                } else {
                    math.clamp(consideration.y_offset, 0.0 ..= 1.0)
                };
            }
            slope / from_offset
        };
    };
    let y := shaped + consideration.y_offset;
    return if math.is_nan(y) { 0.0 } else { math.clamp(y, 0.0 ..= 1.0) };
};

/// The factor `answer` becomes among `count` of them. Dave Mark's make-up raises each toward 1 by what the others will
/// take off it, so an action is not worse for considering more.
const Consideration.factor := fn(consideration: *Consideration($Input), answer: f32, count: u64) -> f32 {
    let make_up := 1.0 - 1.0 / convert.round_nearest(f32, count);
    let weighted := 1.0 - consideration.weight * (1.0 - answer);
    return weighted + (1.0 - weighted) * make_up * weighted;
};

pub const Choice.score := fn(choice: *Choice($Action, $Input), $read: fn(input: Input) -> f32) -> f32 {
    let mut product: f32 = 1.0;
    for consideration in choice.considerations {
        let answer := consideration.answer(read(consideration.input));
        product *= consideration.factor(answer, choice.considerations.count);
    }
    return product * choice.weight;
};

pub const Pick := struct(Action: type) {
    action: Action;
    score: f32;
    /// The best of the others, which lost by so little or so much.
    second: ?Action = .none;
    second_score: f32 = 0.0;
    is_changed: b8;
};

/// The best action, `current` lifted by `inertia` so a near tie does not flip every tick. Of equal ones the first wins.
/// An action a reload took out of the brain holds nothing back.
pub const Brain.pick := fn(
    brain: *Brain($Action, $Input),
    current: ?Action,
    inertia: f32,
    $read: fn(input: Input) -> f32,
) -> Pick(Action)
requires brain.choices.count > 0 and inertia >= 0
{
    let mut best: Pick(Action) = .{ action = brain.choices[0].action, score = -1.0, is_changed = true };
    for index in 0 .. brain.choices.count {
        let choice := &brain.choices[index];
        let is_current := current == .some(choice.action);
        let score := choice.score(read) + (if is_current { inertia } else { 0.0 });
        if index == 0 or score > best.score {
            best = .{
                action = choice.action,
                score,
                second = if index == 0 { .none } else { .some(best.action) },
                second_score = if index == 0 { 0.0 } else { best.score },
                is_changed = not is_current,
            };
        } else if best.second is .none or score > best.second_score {
            best.second = .some(choice.action);
            best.second_score = score;
        }
    }
    return best;
};

/// Picks for every subject in one pass, `picks[index]` holding what `subjects[index]` did until now and what it does
/// next.
pub const Brain.pick_all := fn(
    brain: *Brain($Action, $Input),
    subjects: Slice(*$S),
    picks: Slice(*mut ?Pick(Action)),
    inertia: f32,
    $read: fn(subject: *S, input: Input) -> f32,
)
requires subjects.count == picks.count
{
    @trace("behaviour.utility.pick_all") {
        for index in 0 .. subjects.count {
            let subject := &subjects[index];
            let current: ?Action = if let .some(before) := picks[index] { .some(before.action) } else { .none };
            picks[index] = .some(brain.pick(current, inertia, fn[subject](input) read(subject, input)));
        }
    }
};

/// One consideration of one action, and an action without any as one row.
pub const Weighed := struct(Action: type, Input: type) {
    action: Action;
    action_score: f32;
    input: ?Input = .none;
    value: f32 = 0.0;
    answer: f32 = 1.0;
    factor: f32 = 1.0;
};

/// How each score came to be, for a debug window.
pub const Brain.weigh := fn(
    brain: *Brain($Action, $Input),
    memory: *mut arena.Arena,
    $read: fn(input: Input) -> f32,
) -> Result(Slice(*Weighed(Action, Input)), arena.OutOfMemory) {
    let mut count: u64 = 0;
    for choice in brain.choices {
        count += math.max(choice.considerations.count, 1);
    }
    let rows := memory.push_uninitialized(Weighed(Action, Input), count)!;
    let mut row: u64 = 0;
    for choice in brain.choices {
        let action_score := choice.score(read);
        if choice.considerations.count == 0 {
            rows[row] = .{ action = choice.action, action_score };
            row += 1;
        }
        for consideration in choice.considerations {
            let value := read(consideration.input);
            let answer := consideration.answer(value);
            rows[row] = .{
                action = choice.action,
                action_score,
                input = .some(consideration.input),
                value,
                answer,
                factor = consideration.factor(answer, choice.considerations.count),
            };
            row += 1;
        }
    }
    return .value(rows);
};
