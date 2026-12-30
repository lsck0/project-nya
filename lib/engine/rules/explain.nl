//! Why a number is what it is, as data. A rule that yields a number also yields its `Steps`: the base, each change with
//! the program's own value for what made it, and the number before and after. A number that was drawn carries its
//! `Origin`, from which the same draw comes again.
scope explain;

const .{ io, list, random, text } := scope "std";
const error := scope "std/error";

pub const Operation := enum u8 {
    /// The number the others start from.
    base;
    /// Added to the base.
    flat;
    /// A share, added to the other shares; the sum of the base and the flats grows by them once.
    share;
    /// A factor of its own.
    factor;
    /// Held inside bounds, `amount` the bound.
    bound;
    /// Drawn, `amount` the draw.
    drawn;
};

pub const Step := struct(Source: type) {
    operation: Operation = .base;
    /// `.none` where the number itself is the reason: its base and its bounds.
    source: ?Source = .none;
    amount: f32 = 0.0;
    before: f32 = 0.0;
    after: f32 = 0.0;
};

pub const Steps := struct(Source: type, capacity: u64) {
    value: f32 = 0.0;
    steps: list.Fixed(Step(Source), capacity) = .{};
};

/// Takes `value` to `after` and writes down why. A step past the capacity still counts, and is not written down.
pub const Steps.take := fn(
    explained: *mut Steps($Source, $capacity),
    operation: Operation,
    source: ?Source,
    amount: f32,
    after: f32,
) {
    _ = explained.steps.push(.{ operation, source, amount, before = explained.value, after });
    explained.value = after;
};

/// `12.0 base, +3.0 from .sword = 15.0, +50% from .rage = 22.5, held at 20.0`
pub const Steps.format := fn(
    explained: *Steps($Source, $capacity),
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error)
requires Source: Formattable
{
    let mut separator := "";
    for step in explained.steps {
        out.write(separator)!;
        separator = ", ";
        step.format(out, .{})!;
    }
};

pub const Step.format := fn(step: *Step($Source), out: *mut io.Writer, _: text.Options) -> Result(void, error.Error)
requires Source: Formattable
{
    switch step.operation {
        case .base: { out.write(f"{step.amount} base")!; };
        case .flat: { out.write(f"{step.amount:+}")!; };
        case .share: { out.write(f"{step.amount * 100.0:+}%")!; };
        case .factor: { out.write(f"times {step.amount}")!; };
        case .bound: { out.write(f"held at {step.amount}")!; };
        case .drawn: { out.write(f"drew {step.amount}")!; };
    }
    if let .some(source) := step.source {
        out.write(f" from {source}")!;
    }
    if step.operation != .base and step.operation != .bound {
        out.write(f" = {step.after}")!;
    }
};

/// Where a draw came from: a generator's name and all it stood on before the draw.
pub const Origin := struct {
    name: String;
    state: random.State;
};

pub const Origin.of := fn(generator: *random.Generator) -> Origin {
    return .{ name = generator.name, state = generator.state() };
};

/// A generator that draws what was drawn from here on, to play one roll again.
pub const Origin.replay := fn(origin: *Origin) -> Result(random.Generator, union { invalid_state; }) {
    let mut generator := random.create(.{ seed_words = origin.state.seed, name = origin.name });
    generator.restore(origin.state)!;
    return .value(generator);
};

/// `loot seed 0x00000000000004d2, after 31 draws`, the seed's words beyond the first only where one is set.
pub const Origin.format := fn(origin: *Origin, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    let seed := origin.state.seed;
    out.write(f"{origin.name} seed 0x")!;
    if (seed[1] | seed[2] | seed[3]) != 0 {
        out.write(f"{seed[3]:0>16x}{seed[2]:0>16x}{seed[1]:0>16x}")!;
    }
    out.write(f"{seed[0]:0>16x}, after {origin.state.draws} draws")!;
};
