//! Conditions as values: what must hold before a door opens, an item is worn, a line is said. A `Condition(Check)`
//! joins the program's own checks, a union, so a condition in code or in a data file names only things that exist, and
//! asking it needs one function from a check to its answer.
//!
//! ```nya
//! const Check := union { has: Tag; at_least: struct { stat: Stat; amount: f32; }; };
//! const MASTER: condition.Condition(Check) =
//!     .all(.{ .check(.at_least(.{ stat = .strength, amount = 14.0 })), .none_of(.{ .check(.has(.cursed)) }) });
//! if MASTER.holds(fn[player](check) player.meets(check)) { ... }
//! ```
//!
//! `Compare(Name)` is the check for arithmetic over named numbers, `strength + dexterity >= 2 * level`.
scope condition;

const arena := scope "std/arena";
const .{ io, list, meta, text } := scope "std";
const error := scope "std/error";

/// How deep conditions and terms nest.
pub const DEPTH_MAX: u32 = 16;

/// How deep the types of a check nest.
const TYPE_DEPTH_MAX := 64;

pub const Condition := union(Check: type) {
    /// Holds, what an item without a requirement asks.
    always;
    @implicit check: Check;
    all: Slice(*Condition(Check));
    any: Slice(*Condition(Check));
    none_of: Slice(*Condition(Check));
};

pub const ConditionProblem := union {
    /// It, or a term in one of its checks, nests deeper than `DEPTH_MAX`, where asking it would trap.
    too_deep;
};

pub const ConditionProblem.format := fn(
    problem: *ConditionProblem,
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    switch *problem {
        case .too_deep: { out.write(f"a condition or a term in it nests more than {DEPTH_MAX} deep")!; };
    }
};

/// `condition` itself once it can be asked. Whatever takes conditions from a file calls this before it asks one.
pub const Condition.checked := fn(condition: Condition($Check)) -> Result(Condition(Check), ConditionProblem) {
    return if condition.is_too_deep() { .error(.too_deep) } else { .value(condition) };
};

/// Every type that says this of itself is asked by a `Condition` whose checks hold it in a payload, a field or an
/// array. A check with terms behind a slice or a pointer of its own has to attach it.
pub const Condition.is_too_deep := fn(condition: *Condition($Check)) -> b8 {
    return condition.is_deeper_than(DEPTH_MAX);
};

const Condition.is_deeper_than := fn(condition: *Condition($Check), levels: u32) -> b8
limit depth DEPTH_MAX + 1
{
    if levels == 0 {
        return true;
    }
    let parts: Slice(*Condition(Check)) = switch *condition {
        case .always: { .{} };
        case .check(check): {
            return holds_too_deep(&check);
        };
        case .all(inner), .any(inner), .none_of(inner): { inner };
    };
    for part in parts {
        if part.is_deeper_than(levels - 1) {
            return true;
        }
    }
    return false;
};

/// Whether something in `item` says that it `is_too_deep`.
const holds_too_deep := fn(item: *$T) -> b8
limit depth TYPE_DEPTH_MAX
{
    if meta.is_attached(T, "is_too_deep") {
        return item.is_too_deep();
    }
    if T == String {
        return false;
    }
    let mut holds := false;
    switch meta.kind(T) {
        case .struct, .tuple: {
            unroll for field in meta.fields(T) {
                let part := meta.field_get(*item, field);
                holds = holds or holds_too_deep(&part);
            }
        };
        case .union: {
            unroll for variant in meta.variants(T) {
                if variant.type != void {
                    if let .some(payload) := meta.variant_get(item, variant) {
                        holds = holds or holds_too_deep(payload);
                    }
                }
            }
        };
        case .array: {
            for index in 0 .. T.count {
                let part := (*item)[index];
                holds = holds or holds_too_deep(&part);
            }
        };
        case .distinct: {
            let base := meta.part_types(T)[0].(*item);
            holds = holds_too_deep(&base);
        };
        case _: {};
    }
    return holds;
};

/// Asks left to right and stops at the first answer that settles it.
pub const Condition.holds := fn(condition: *Condition($Check), $answer: fn(check: *Check) -> b8) -> b8
limit depth DEPTH_MAX
{
    switch *condition {
        case .always: { return true; };
        case .check(check): { return answer(&check); };
        case .all(parts): {
            for part in parts {
                if not part.holds(answer) {
                    return false;
                }
            }
            return true;
        };
        case .any(parts): {
            for part in parts {
                if part.holds(answer) {
                    return true;
                }
            }
            return false;
        };
        case .none_of(parts): {
            for part in parts {
                if part.holds(answer) {
                    return false;
                }
            }
            return true;
        };
    }
};

pub const Line := struct(Check: type) {
    condition: *Condition(Check);
    depth: u32;
    holds: b8;
};

/// Every part and its answer, each part before those inside it. Unlike `holds` it asks all of them, since a player who
/// lacks two things is told both.
pub const Condition.explain := fn(
    condition: *Condition($Check),
    $answer: fn(check: *Check) -> b8,
    memory: *mut arena.Arena,
) -> Result(Slice(*Line(Check)), arena.OutOfMemory) {
    let mut lines := list.DynamicArray(Line(Check)).create(memory);
    // The parts are counted first, so the lines are made in one piece and no abandoned buffer stays in `memory`.
    lines.reserve(condition.parts_count())!;
    _ = condition.lines_write(answer, 0, &mut lines)!;
    return .value(lines.items);
};

/// How many parts there are, this one and all inside it.
const Condition.parts_count := fn(condition: *Condition($Check)) -> u64
limit depth DEPTH_MAX
{
    let parts: Slice(*Condition(Check)) = switch *condition {
        case .always, .check(_): { .{} };
        case .all(inner), .any(inner), .none_of(inner): { inner };
    };
    let mut count: u64 = 1;
    for part in parts {
        count += part.parts_count();
    }
    return count;
};

const Condition.lines_write := fn(
    condition: *Condition($Check),
    $answer: fn(check: *Check) -> b8,
    depth: u32,
    lines: *mut list.DynamicArray(Line(Check)),
) -> Result(b8, arena.OutOfMemory)
limit depth DEPTH_MAX
{
    let line := lines.items.count;
    _ = lines.push(.{ condition, depth, holds = true })!;
    let mut holding: u64 = 0;
    let parts: Slice(*Condition(Check)) = switch *condition {
        case .always: { .{} };
        case .check(check): {
            lines.items[line].holds = answer(&check);
            return .value(lines.items[line].holds);
        };
        case .all(parts): { parts };
        case .any(parts): { parts };
        case .none_of(parts): { parts };
    };
    for part in parts {
        holding += if part.lines_write(answer, depth + 1, lines)! { 1 } else { 0 };
    }
    let holds := switch *condition {
        case .always: { true };
        case .check(_): { unreachable };
        case .all(_): { holding == parts.count };
        case .any(_): { holding > 0 };
        case .none_of(_): { holding == 0 };
    };
    lines.items[line].holds = holds;
    return .value(holds);
};

/// `yes  .at_least(...)`, indented by how deep it stands.
pub const Line.format := fn(line: *Line($Check), out: *mut io.Writer, _: text.Options) -> Result(void, error.Error)
requires Check: Formattable
{
    for _ in 0 .. line.depth {
        out.write("  ")!;
    }
    out.write(if line.holds { "yes  " } else { "no   " })!;
    switch *line.condition {
        case .always: { out.write("always")!; };
        case .check(check): { out.write(f"{check}")!; };
        case .all(_): { out.write("all of")!; };
        case .any(_): { out.write("any of")!; };
        case .none_of(_): { out.write("none of")!; };
    }
};

// ARITHMETIC

/// A number worked out from the program's named ones.
pub const Term := union(Name: type) {
    number: f32;
    @implicit named: Name;
    sum: Slice(*Term(Name));
    product: Slice(*Term(Name));
    /// The first less all the others.
    difference: Slice(*Term(Name));
    /// The first divided by each of the others in turn.
    quotient: Slice(*Term(Name));
};

pub const Term.is_too_deep := fn(term: *Term($Name)) -> b8 {
    return term.is_deeper_than(DEPTH_MAX);
};

const Term.is_deeper_than := fn(term: *Term($Name), levels: u32) -> b8
limit depth DEPTH_MAX + 1
{
    if levels == 0 {
        return true;
    }
    let parts: Slice(*Term(Name)) = switch *term {
        case .number(_), .named(_): { .{} };
        case .sum(inner), .product(inner), .difference(inner), .quotient(inner): { inner };
    };
    for part in parts {
        if part.is_deeper_than(levels - 1) {
            return true;
        }
    }
    return false;
};

/// Division by zero is an error, since an infinity would pass every check.
pub const Term.value := fn(term: *Term($Name), $read: fn(name: Name) -> f32) -> Result(f32, union { division_by_zero; })
limit depth DEPTH_MAX
{
    switch *term {
        case .number(number): { return .value(number); };
        case .named(name): { return .value(read(name)); };
        case .sum(parts): {
            let mut total: f32 = 0.0;
            for part in parts {
                total += part.value(read)!;
            }
            return .value(total);
        };
        case .product(parts): {
            let mut total: f32 = 1.0;
            for part in parts {
                total *= part.value(read)!;
            }
            return .value(total);
        };
        case .difference(parts): {
            let mut total: f32 = 0.0;
            for position in 0 .. parts.count {
                let value := parts[position].value(read)!;
                total = if position == 0 { value } else { total - value };
            }
            return .value(total);
        };
        case .quotient(parts): {
            let mut total: f32 = 1.0;
            for position in 0 .. parts.count {
                let value := parts[position].value(read)!;
                if position > 0 and value == 0.0 {
                    return .error(.division_by_zero);
                }
                total = if position == 0 { value } else { total / value };
            }
            return .value(total);
        };
    }
};

pub const Comparison := enum {
    equal;
    not_equal;
    less;
    at_most;
    greater;
    at_least;
};

/// Two numbers held against each other, a check a program's union may hold.
pub const Compare := struct(Name: type) {
    left: Term(Name);
    comparison: Comparison;
    right: Term(Name);
};

pub const Compare.is_too_deep := fn(compare: *Compare($Name)) -> b8 {
    return compare.left.is_too_deep() or compare.right.is_too_deep();
};

pub const Compare.holds := fn(
    compare: *Compare($Name),
    $read: fn(name: Name) -> f32,
) -> Result(b8, union { division_by_zero; }) {
    let left := compare.left.value(read)!;
    let right := compare.right.value(read)!;
    return .value(
        switch compare.comparison {
            case .equal: { left == right };
            case .not_equal: { left != right };
            case .less: { left < right };
            case .at_most: { left <= right };
            case .greater: { left > right };
            case .at_least: { left >= right };
        },
    );
};
