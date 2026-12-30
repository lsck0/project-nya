//! Dice as compile time literals. `dice"2d6+1"` is checked while compiling and is a constant with its terms, bounds,
//! mean and exact distribution; a mistake is an error at its byte. `parse` reads the same text at run time, for dice in
//! a data file.
//!
//! ```nya
//! const DAMAGE := dice"4d6kh3 + 2";
//! let roll := DAMAGE.roll(context.random);
//! println(f"{roll}"); // 4d6kh3 + 2 = 14: 5 [1] 3 4 +2, loot seed 0x00000000000004d2, after 31 draws
//! ```
//!
//! `NdS` rolls N dice of S sides, N being 1 when left out and `d%` a `d100`. After it, `khK` or `keep highest K` keeps
//! the K highest, `kl` the lowest, `dh` and `dl` drop as many, K being 1 when left out. Terms and whole numbers are
//! joined by `+` and `-`; blanks may stand between any two.
scope dice;

const arena := scope "std/arena";
const .{ convert, io, list, math, meta, random, text } := scope "std";
const error := scope "std/error";
const explain := scope "engine/rules/explain";

pub const TERMS_MAX: u64 = 8;
pub const COUNT_MAX: u32 = 100;
pub const SIDES_MIN: u32 = 2;
pub const SIDES_MAX: u32 = 1000;
pub const CONSTANT_MAX: s32 = 100000;
pub const TEXT_MAX: u64 = 128;

/// The most dice one roll throws.
pub const DICE_MAX: u64 = TERMS_MAX * COUNT_MAX;

/// What a distribution may cost, in added products and in totals listed. Dice past it, or with more outcomes than a
/// `u128` counts, have none; their bounds and mean are always known.
const DISTRIBUTION_WORK_MAX: u64 = 10_000_000;
const DISTRIBUTION_TOTALS_MAX: u64 = 4096;

pub const Keep := union {
    all;
    highest: u32;
    lowest: u32;
};

pub const Term := struct {
    count: u32;
    sides: u32;
    keep: Keep = .all;
    is_subtracted: b8 = false;
} requires count >= 1 and count <= COUNT_MAX and sides >= SIDES_MIN and sides <= SIDES_MAX;

/// How many dice of a term count toward its total.
pub const Term.kept := fn(term: Term) -> u32 {
    return switch term.keep {
        case .all: { term.count };
        case .highest(count): { count };
        case .lowest(count): { count };
    };
};

/// Every total and in how many of the equally likely outcomes it falls, counted, never sampled or rounded.
pub const Distribution := struct {
    /// The total `ways[0]` counts, each next one a step higher.
    first: s32;
    ways: Slice(*u128);
    outcomes: u128;
};

pub const Dice := struct {
    text: String;
    terms: Slice(*Term);
    constant: s32;
    minimum: s32;
    maximum: s32;
    mean: f64;
    /// `.none` for dice past the bounds above, and for dice from `parse_lazy` until `distribution_make`.
    distribution: ?Distribution;
    /// Whether `distribution` was worked out, so that its `.none` then says "past the bounds".
    is_distribution_made: b8 = true;
};

pub const Problem := union {
    empty;
    too_long;
    /// A term is dice, `2d6`, or a whole number.
    expected_term;
    expected_sides;
    /// After a term stands `+`, `-` or the end.
    expected_operator;
    too_many_terms;
    /// Outside 1 to `COUNT_MAX`.
    count_out_of_range;
    /// Outside `SIDES_MIN` to `SIDES_MAX`.
    sides_out_of_range;
    constant_out_of_range;
    /// Keeps none or more than are thrown, or drops them all.
    keep_out_of_range;
};

pub const Malformed := struct {
    problem: Problem;
    /// The byte the problem stands at.
    offset: u64;
};

pub const Problem.message := fn(problem: Problem) -> String {
    return switch problem {
        case .empty: { "no dice; write `2d6`" };
        case .too_long: { "dice are at most 128 bytes long" };
        case .expected_term: { "expected dice, `2d6`, or a whole number" };
        case .expected_sides: { "expected the number of sides, `d6`, or `d%`" };
        case .expected_operator: { "expected `+`, `-` or the end" };
        case .too_many_terms: { "at most 8 terms of dice" };
        case .count_out_of_range: { "1 to 100 dice are thrown at once" };
        case .sides_out_of_range: { "a die has 2 to 1000 sides" };
        case .constant_out_of_range: { "the whole numbers add up to at most 100000 either way" };
        case .keep_out_of_range: { "keep or drop at least one die, and leave at least one" };
    };
};

/// `dice"2d6+1"`, a constant.
pub const dice := fn($source: String) -> Dice {
    return switch parse(source, meta.arena()) {
        case .value(thrown): { thrown };
        case .error(.malformed(at)): { meta.fail_at(source, at.offset, at.problem.message()) };
        case .error(.out_of_memory): { meta.fail_at(source, 0, "no memory for these dice's distribution") };
    };
};

/// Dice read while the program runs, from a file or a player. Their terms and distribution live in `memory`; what the
/// distribution took to make does not. `parse_lazy` leaves the distribution for `Dice.distribution_make`.
pub const parse := fn(
    source: String,
    memory: *mut arena.Arena,
) -> Result(Dice, union { malformed: Malformed; out_of_memory; }) {
    let mut thrown := parse_lazy(source, memory)!;
    thrown.distribution_make(memory)!;
    return .value(thrown);
};

/// `parse` without the distribution, which is most of what it costs, for dice that are rolled and never asked for their
/// odds.
pub const parse_lazy := fn(
    source: String,
    memory: *mut arena.Arena,
) -> Result(Dice, union { malformed: Malformed; out_of_memory; }) {
    let mut terms: list.Fixed(Term, TERMS_MAX) = .{};
    let constant := terms_read(source, &mut terms)!;
    let mut minimum := constant;
    let mut maximum := constant;
    let mut mean := convert.exact(f64, constant);
    for term in terms {
        let lowest := convert.exact(s32, term.kept());
        let highest := convert.exact(s32, term.kept() * term.sides);
        if term.is_subtracted {
            minimum -= highest;
            maximum -= lowest;
            mean -= term.mean();
        } else {
            minimum += lowest;
            maximum += highest;
            mean += term.mean();
        }
    }
    return .value(
        .{
            text = source.copy(memory)!,
            terms = memory.copy(terms.view())!,
            constant,
            minimum,
            maximum,
            mean,
            distribution = .none,
            is_distribution_made = false,
        },
    );
};

/// Makes the distribution of dice from `parse_lazy`, which `.distribution` holds from then on: `.none` for dice past
/// the bounds above. It is made once, and the working memory it needs is the thread's scratch arena's.
pub const Dice.distribution_make := fn(pool: *mut Dice, memory: *mut arena.Arena) -> Result(void, arena.OutOfMemory) {
    if pool.is_distribution_made {
        return .value;
    }
    pool.distribution = distribution_of(pool.terms, pool.constant, memory)!;
    pool.is_distribution_made = true;
};

// READING

const Reader := struct {
    source: String;
    offset: u64 = 0;
};

const Reader.peek := fn(reader: *mut Reader) -> u8 {
    let bytes := reader.source.bytes();
    while reader.offset < bytes.count and text.is_space(bytes[reader.offset]) limit iterations TEXT_MAX {
        reader.offset += 1;
    }
    return if reader.offset < bytes.count { bytes[reader.offset] } else { 0 };
};

const Reader.fail := fn(reader: *Reader, problem: Problem) -> union { malformed: Malformed; } {
    return .malformed(.{ problem, offset = reader.offset });
};

/// The letters that stand here, `kh` or `keep`, compared in any case.
const Reader.word := fn(reader: *mut Reader, word: String) -> b8 {
    _ = reader.peek();
    // By bytes, since the source may have a longer character here, which a `String` is never cut in.
    let bytes := reader.source.bytes();
    let end := reader.offset + word.count;
    if end > bytes.count or not text.equal_ignore_ascii_case(bytes[reader.offset .. end], word.bytes()) {
        return false;
    }
    reader.offset = end;
    return true;
};

/// `.none` where no digit stands. A number past `maximum` is `problem`, told at its first digit.
const Reader.number := fn(
    reader: *mut Reader,
    maximum: u32,
    problem: Problem,
) -> Result(?u32, union { malformed: Malformed; }) {
    if not text.is_digit(reader.peek()) {
        return .value(.none);
    }
    let start := reader.offset;
    let bytes := reader.source.bytes();
    let mut value: u32 = 0;
    while reader.offset < bytes.count and text.is_digit(bytes[reader.offset]) limit iterations TEXT_MAX {
        value = value * 10 + (bytes[reader.offset] - '0');
        if value > maximum {
            return .error(.malformed(.{ problem, offset = start }));
        }
        reader.offset += 1;
    }
    return .value(.some(value));
};

/// The dice into `terms`; the whole numbers' sum is returned.
const terms_read := fn(
    source: String,
    terms: *mut list.Fixed(Term, TERMS_MAX),
) -> Result(s32, union { malformed: Malformed; }) {
    let mut reader: Reader = .{ source };
    if source.count > TEXT_MAX {
        return .error(reader.fail(.too_long));
    }
    if reader.peek() == 0 and reader.offset == source.count {
        return .error(reader.fail(.empty));
    }
    let mut constant: s32 = 0;
    let mut is_subtracted := false;
    if reader.peek() == '+' or reader.peek() == '-' {
        is_subtracted = reader.peek() == '-';
        reader.offset += 1;
    }
    loop limit iterations TEXT_MAX {
        _ = reader.peek();
        let start := reader.offset;
        // Up to the constant's bound, since only what follows says which of the two the number is.
        let number := reader.number(convert.exact(u32, CONSTANT_MAX), .constant_out_of_range)!;
        if reader.word("d") {
            let count := number.or(1);
            if count == 0 or count > COUNT_MAX {
                return .error(.malformed(.{ problem = .count_out_of_range, offset = start }));
            }
            if terms.push(reader.term(count, is_subtracted)!) is .error(_) {
                return .error(.malformed(.{ problem = .too_many_terms, offset = start }));
            }
        } else if let .some(whole) := number {
            constant += if is_subtracted { -convert.exact(s32, whole) } else { convert.exact(s32, whole) };
            if math.abs(constant) > CONSTANT_MAX {
                return .error(.malformed(.{ problem = .constant_out_of_range, offset = start }));
            }
        } else {
            return .error(reader.fail(.expected_term));
        }

        switch reader.peek() {
            case '+': { is_subtracted = false; };
            case '-': { is_subtracted = true; };
            case _: {
                if reader.offset < source.count {
                    return .error(reader.fail(.expected_operator));
                }
                return .value(constant);
            };
        }
        reader.offset += 1;
    }
};

/// What follows the `d`: the sides and what is kept.
const Reader.term := fn(
    reader: *mut Reader,
    count: u32,
    is_subtracted: b8,
) -> Result(Term, union { malformed: Malformed; }) {
    _ = reader.peek();
    let sides_at := reader.offset;
    let sides := if reader.word("%") {
        100
    } else {
        let .some(sides) := reader.number(SIDES_MAX, .sides_out_of_range)! else {
            return .error(reader.fail(.expected_sides));
        };
        sides
    };
    if sides < SIDES_MIN {
        return .error(.malformed(.{ problem = .sides_out_of_range, offset = sides_at }));
    }

    _ = reader.peek();
    let keep_at := reader.offset;
    // The words before the letters, since `keep` opens with a `k`.
    let is_kept := if reader.word("keep") or reader.word("k") {
        true
    } else if reader.word("drop") or reader.word("d") {
        false
    } else {
        return .value(.{ count, sides, is_subtracted });
    };
    let is_highest := if reader.word("highest") or reader.word("h") {
        true
    } else if reader.word("lowest") or reader.word("l") {
        false
    } else {
        return .error(reader.fail(.expected_operator));
    };
    let named := reader.number(COUNT_MAX, .keep_out_of_range)!.or(1);
    if named == 0 or named > count or (not is_kept and named == count) {
        return .error(.malformed(.{ problem = .keep_out_of_range, offset = keep_at }));
    }
    // Dropping the lowest is keeping the rest, the highest.
    let keep: Keep = if is_kept == is_highest {
        .highest(if is_kept { named } else { count - named })
    } else {
        .lowest(if is_kept { named } else { count - named })
    };
    return .value(.{ count, sides, keep, is_subtracted });
};

// CHANCES

/// The mean total: of K highest of N dice the sum over every face of how many of the K show at least that face.
const Term.mean := fn(term: Term) -> f64 {
    let sides := convert.exact(f64, term.sides);
    let kept := convert.exact(f64, term.kept());
    let is_lowest := switch term.keep {
        case .all: { return kept * (sides + 1.0) / 2.0; };
        case .highest(_): { false };
        case .lowest(_): { true };
    };
    let mut highest: f64 = 0.0;
    for face in 1 ..= term.sides {
        // The binomial's terms from none of the dice up. The smallest is (1 / 1000)^100, which an `f64` still holds.
        let chance := convert.exact(f64, term.sides - face + 1) / sides;
        if face == 1 {
            highest += kept;
            continue;
        }
        let mut exactly := 1.0;
        for _ in 0 .. term.count {
            exactly *= 1.0 - chance;
        }
        for reaching in 1 ..= term.count {
            let left := term.count - reaching + 1;
            exactly *= convert.exact(f64, left) / convert.exact(f64, reaching) * chance / (1.0 - chance);
            highest += exactly * math.min(convert.exact(f64, reaching), kept);
        }
    }
    // Turning every die over, 1 for S, makes the lowest the highest.
    return if is_lowest { kept * (sides + 1.0) - highest } else { highest };
};

/// The ways to every total of `terms`, or `.none` past the bounds above.
const distribution_of := fn(
    terms: Slice(*Term),
    constant: s32,
    memory: *mut arena.Arena,
) -> Result(?Distribution, arena.OutOfMemory) {
    let mut outcomes: u128 = 1;
    let mut totals: u64 = 1;
    let mut work: u64 = 0;
    for term in terms {
        for _ in 0 .. term.count {
            let .value(product) := math.multiply_checked(outcomes, u128.(term.sides)) else {
                return .value(.none);
            };
            outcomes = product;
        }
        let kept: u64 = term.kept();
        let span := kept * (term.sides - 1) + 1;
        totals += span - 1;
        work += if term.keep is .all {
            totals * term.count
        } else {
            u64.(term.sides) * term.count * term.count * kept * term.sides / 2 + totals * span
        };
    }
    if totals > DISTRIBUTION_TOTALS_MAX or work > DISTRIBUTION_WORK_MAX {
        return .value(.none);
    }

    // The tables of the work are the scratch arena's and are given back at the end; only the result lies in `memory`.
    let scratch := arena.scratch(memory);
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    let mut ways := scratch.push_slice(u128, totals)!;
    let mut next := scratch.push_slice(u128, totals)!;
    let mut count: u64 = 1;
    let mut first := constant;
    ways[0] = 1;
    for term in terms {
        let kept := convert.exact(s32, term.kept());
        first += if term.is_subtracted { -kept * convert.exact(s32, term.sides) } else { kept };
        if term.keep is .all {
            for _ in 0 .. term.count {
                count = die_added(ways, count, term.sides, next);
                (ways, next) = (next, ways);
            }
        } else {
            count = term_added(ways, count, term, next, scratch)!;
            (ways, next) = (next, ways);
        }
    }
    return .value(.some(.{ first, ways = memory.copy(ways[0 .. count])!, outcomes }));
};

/// Each total of one more die is the sum of the `sides` totals below it, carried along as a window.
const die_added := fn(ways: Slice(*u128), count: u64, sides: u32, out: Slice(*mut u128)) -> u64 {
    let added := count + sides - 1;
    let mut window: u128 = 0;
    for total in 0 .. added {
        if total < count {
            window += ways[total];
        }
        if total >= sides {
            window -= ways[total - sides];
        }
        out[total] = window;
    }
    return added;
};

/// Folds a term that keeps some of its dice into `ways`.
const term_added := fn(
    ways: Slice(*u128),
    count: u64,
    term: Term,
    out: Slice(*mut u128),
    memory: *mut arena.Arena,
) -> Result(u64, arena.OutOfMemory) {
    let thrown: u64 = term.count;
    let kept: u64 = term.kept();
    let sides: u64 = term.sides;
    let row := kept * sides + 1;
    // `placed * row + sum`: the ways to throw `placed` dice of the faces seen so far, from the highest face down, whose
    // kept ones add up to `sum`. Where a new face lands is chosen among the dice placed by then and not among all of
    // them, so no row counts more than the outcomes of its own dice, which a `u128` holds.
    let sums := memory.push_slice(u128, (thrown + 1) * row)!;
    sums[0] = 1;
    for turn in 0 .. sides {
        let face := sides - turn;
        // From the fullest row down, so a row is read before this face adds to it.
        for step in 0 .. thrown {
            let placed := thrown - 1 - step;
            let mut choices: u128 = 1;
            for more in 1 ..= thrown - placed {
                choices = choices * (placed + more) / more;
                let counted := math.min(more, math.subtract_saturate(kept, placed));
                for sum in 0 .. row - counted * face {
                    let from := sums[placed * row + sum];
                    if from != 0 {
                        sums[(placed + more) * row + sum + counted * face] += from * choices;
                    }
                }
            }
        }
    }

    // The highest and a sum added need no turning, the lowest and a sum subtracted each turn it once.
    let is_turned := (term.keep is .lowest(_)) != term.is_subtracted;
    let span := row - kept;
    let added := count + span - 1;
    for total in 0 .. added {
        out[total] = 0;
    }
    for position in 0 .. span {
        let sum := if is_turned { kept * sides - position } else { kept + position };
        let here := sums[thrown * row + sum];
        for total in 0 .. count {
            out[total + position] += ways[total] * here;
        }
    }
    return .value(added);
};

pub const Distribution.last := fn(distribution: *Distribution) -> s32 {
    return distribution.first + convert.exact(s32, distribution.ways.count) - 1;
};

pub const Distribution.ways_to := fn(distribution: *Distribution, total: s32) -> u128 {
    if total < distribution.first or total > distribution.last() {
        return 0;
    }
    return distribution.ways[convert.exact(u64, total - distribution.first)];
};

pub const Distribution.chance := fn(distribution: *Distribution, total: s32) -> f64 {
    return convert.round_nearest(f64, distribution.ways_to(total)) / convert.round_nearest(f64, distribution.outcomes);
};

/// The chance of `total` or more, a check against a difficulty.
pub const Distribution.chance_at_least := fn(distribution: *Distribution, total: s32) -> f64 {
    let mut ways: u128 = 0;
    for reached in math.max(total, distribution.first) .. distribution.last() + 1 {
        ways += distribution.ways_to(reached);
    }
    return convert.round_nearest(f64, ways) / convert.round_nearest(f64, distribution.outcomes);
};

/// One line per total: the total, its chance and the chance to reach it, a table for a console or a tool tip. The
/// chance to reach a total is the ways of all, less those below it, which one running sum carries along.
pub const Distribution.format := fn(
    distribution: *Distribution,
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    let mut ways_all: u128 = 0;
    for ways in distribution.ways {
        ways_all += *ways;
    }
    let mut ways_below: u128 = 0;
    for total in distribution.first .. distribution.last() + 1 {
        let exactly := distribution.chance(total) * 100.0;
        let at_least := convert.round_nearest(f64, ways_all - ways_below) / convert.round_nearest(
            f64,
            distribution.outcomes,
        );
        out.write(f"{total:>6} {exactly:>7.3}% {at_least * 100.0:>7.3}%\n")!;
        ways_below += distribution.ways_to(total);
    }
};

// ROLLING

pub const Face := struct {
    value: u16 = 0;
    /// The term that threw it.
    term: u8 = 0;
    is_kept: b8 = false;
};

/// A roll and why: every die thrown, those left out too, and the generator as it stood.
pub const Roll := struct {
    dice: *Dice;
    total: s32;
    faces: list.Fixed(Face, DICE_MAX);
    origin: explain.Origin;
};

/// Every die is thrown before any is left out, in the order of the terms, so what is kept never moves the draws after.
pub const Dice.roll := fn(pool: *Dice, generator: *mut random.Generator) -> Roll {
    let mut roll: Roll = .{ dice = pool, total = pool.constant, faces = .{}, origin = explain.Origin.of(generator) };
    for number in 0 .. pool.terms.count {
        let term := pool.terms[number];
        let start := roll.faces.count;
        for _ in 0 .. term.count {
            let value := convert.exact(u16, generator.below(term.sides) + 1);
            let face: Face = .{ value, term = convert.exact(u8, number), is_kept = term.keep is .all };
            if roll.faces.push(face) is .error(_) {
                meta.trap(.unreachable, "dice throw at most `DICE_MAX`");
            }
        }
        let thrown := roll.faces.view()[start..];
        switch term.keep {
            case .all: {};
            case .highest(count): { best_keep(thrown, count, true); };
            case .lowest(count): { best_keep(thrown, count, false); };
        }
        let mut sum: s32 = 0;
        for face in thrown {
            sum += if face.is_kept { face.value } else { 0 };
        }
        roll.total += if term.is_subtracted { -sum } else { sum };
    }
    return roll;
};

/// What `roll` totals, with the same draws in the same order, for a caller that wants the number and not why: no die is
/// written down but those of a term that leaves some out, which are judged in a row of one term's size.
pub const Dice.total := fn(pool: *Dice, generator: *mut random.Generator) -> s32 {
    let mut total := pool.constant;
    for number in 0 .. pool.terms.count {
        let term := pool.terms[number];
        let mut sum: s32 = 0;
        if term.keep is .all {
            for _ in 0 .. term.count {
                sum += convert.exact(s32, generator.below(term.sides) + 1);
            }
        } else {
            let mut thrown: Face[COUNT_MAX] = meta.zero(Face[COUNT_MAX]);
            let faces := thrown[0 .. u64.(term.count)];
            for face in faces {
                *face = .{ value = convert.exact(u16, generator.below(term.sides) + 1) };
            }
            switch term.keep {
                case .all: {};
                case .highest(count): { best_keep(faces, count, true); };
                case .lowest(count): { best_keep(faces, count, false); };
            }
            for face in faces {
                sum += if face.is_kept { face.value } else { 0 };
            }
        }
        total += if term.is_subtracted { -sum } else { sum };
    }
    return total;
};

/// Among equal faces the first thrown is kept.
const best_keep := fn(faces: Slice(*mut Face), count: u32, is_highest: b8) {
    for _ in 0 .. count {
        let mut best: ?u64 = .none;
        for position in 0 .. faces.count {
            if faces[position].is_kept {
                continue;
            }
            let .some(held) := best else {
                best = .some(position);
                continue;
            };
            let is_better := if is_highest {
                faces[position].value > faces[held].value
            } else {
                faces[position].value < faces[held].value
            };
            if is_better {
                best = .some(position);
            }
        }
        if let .some(position) := best {
            faces[position].is_kept = true;
        }
    }
};

/// The source as it was written: `4d6kh3 + 2`.
pub const Dice.format := fn(pool: *Dice, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(pool.text)!;
};

/// `4d6kh3 + 2 = 14: 5 [1] 3 4 +2, loot seed 0x00000000000004d2, after 31 draws`, a die left out in brackets.
pub const Roll.format := fn(roll: *Roll, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(f"{roll.dice} = {roll.total}:")!;
    let mut term_last: ?u8 = .none;
    for face in roll.faces {
        let is_first := term_last != .some(face.term);
        term_last = .some(face.term);
        if is_first and roll.dice.terms[face.term].is_subtracted {
            out.write(" -")!;
        } else if is_first and face.term > 0 {
            out.write(" +")!;
        }
        out.write(if face.is_kept { f" {face.value}" } else { f" [{face.value}]" })!;
    }
    if roll.dice.constant != 0 {
        out.write(f" {roll.dice.constant:+}")!;
    }
    out.write(f", {roll.origin}")!;
};
