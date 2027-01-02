//! The operators over numbers, R-032, R-116: what the interpreter, `debug` and `release` give at the edges of every
//! type, against values worked out here, and where they trap.
//!
//! 1. `scalar_cases` and `lane_cases` judge every operator over every pair of edges.
//! 2. `group_functions` writes them as functions that give the number of the first case that is wrong.
//! 3. `groups_run` calls each while compiling and at run time.

use frontend::lang::Scalar;
use harness::sim::Platform;

use super::{assert_traps, mode_run, source_run, trap_check};
use crate::codegen_spirv::body::{draw_run, readers_take};
use crate::lower::shader::{declaration_lower, program_load};

const BINARY: &[&str] = &["+", "-", "*", "+%", "-%", "*%"];
const BINARY_UNSIGNED: &[&str] = &["/", "%", "&", "|", "^"];
/// The lanes of the vectors, the most a 128-bit lane has.
const LANE_COUNT: usize = 4;
/// The cases of one function, as many as a long function of a program has.
const GROUP_CASES: usize = 100;

fn binary_operators(scalar: Scalar) -> impl Iterator<Item = &'static str> {
    let unsigned = if scalar.is_signed() { &[] } else { BINARY_UNSIGNED };
    BINARY.iter().chain(unsigned).copied()
}

fn prefix_operator(scalar: Scalar) -> &'static str {
    if scalar.is_signed() { "-" } else { "~" }
}

/// An integer of any type, by its sign and magnitude.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Exact {
    is_negative: bool,
    magnitude: u128,
}

impl Exact {
    fn signed(is_negative: bool, magnitude: u128) -> Self {
        Self { is_negative: is_negative && magnitude != 0, magnitude }
    }

    /// The value of the low bits of `bits` in a type.
    fn from_bits(scalar: Scalar, bits: u128) -> Self {
        let bits = bits & width_mask(scalar);
        let is_negative = scalar.is_signed() && bits >> (scalar.bits() - 1) == 1;
        Self::signed(is_negative, if is_negative { bits.wrapping_neg() & width_mask(scalar) } else { bits })
    }

    /// Two's complement at 128 bits.
    fn bits(self) -> u128 {
        if self.is_negative { self.magnitude.wrapping_neg() } else { self.magnitude }
    }

    /// The exact sum, `None` past 128 bits of magnitude.
    fn plus(self, other: Self) -> Option<Self> {
        if self.is_negative == other.is_negative {
            return Some(Self::signed(self.is_negative, self.magnitude.checked_add(other.magnitude)?));
        }
        let is_first_larger = self.magnitude >= other.magnitude;
        let sign = if is_first_larger { self.is_negative } else { other.is_negative };
        Some(Self::signed(sign, self.magnitude.abs_diff(other.magnitude)))
    }

    fn times(self, other: Self) -> Option<Self> {
        let magnitude = self.magnitude.checked_mul(other.magnitude)?;
        Some(Self::signed(self.is_negative != other.is_negative, magnitude))
    }

    fn negated(self) -> Self {
        Self::signed(!self.is_negative, self.magnitude)
    }

    fn is_held(self, scalar: Scalar) -> bool {
        let largest = if scalar.is_signed() { width_mask(scalar) >> 1 } else { width_mask(scalar) };
        let below = u128::from(scalar.is_signed());
        self.magnitude <= if self.is_negative { largest * below + below } else { largest }
    }

    fn literal(self) -> String {
        format!("{}{}", if self.is_negative { "-" } else { "" }, self.magnitude)
    }
}

fn width_mask(scalar: Scalar) -> u128 {
    u128::MAX >> (128 - scalar.bits())
}

/// The ends of a type, their neighbours, those around zero and around the middle of its bits.
fn edges(scalar: Scalar) -> Vec<Exact> {
    let mask = width_mask(scalar);
    let top = 1 << (scalar.bits() - 1);
    let half = 1 << (scalar.bits() / 2);
    let bits = [0, 1, 2, 3, half - 1, half, top - 1, top, top + 1, mask - 1, mask];
    let mut edges: Vec<Exact> = Vec::new();
    for edge in bits.map(|bits| Exact::from_bits(scalar, bits)) {
        if !edges.contains(&edge) {
            edges.push(edge);
        }
    }
    edges
}

/// What an operator gives, or the kind of its trap.
fn binary_judge(scalar: Scalar, operator: &str, [left, right]: [Exact; 2]) -> Result<Exact, &'static str> {
    let wrapped = |bits: u128| Ok(Exact::from_bits(scalar, bits));
    let exact = match operator {
        "+" => left.plus(right),
        "-" => left.plus(right.negated()),
        "*" => left.times(right),
        // The low bits of a sum, a difference and a product do not depend on the signs.
        "+%" => return wrapped(left.bits().wrapping_add(right.bits())),
        "-%" => return wrapped(left.bits().wrapping_sub(right.bits())),
        "*%" => return wrapped(left.bits().wrapping_mul(right.bits())),
        "/" | "%" if right.magnitude == 0 => return Err("division"),
        "/" => return wrapped(left.magnitude / right.magnitude),
        "%" => return wrapped(left.magnitude % right.magnitude),
        "&" => return wrapped(left.bits() & right.bits()),
        "|" => return wrapped(left.bits() | right.bits()),
        "^" => return wrapped(left.bits() ^ right.bits()),
        _ => panic!("no operator `{operator}`"),
    };
    exact.filter(|exact| exact.is_held(scalar)).ok_or("overflow")
}

fn prefix_judge(scalar: Scalar, value: Exact) -> Result<Exact, &'static str> {
    if !scalar.is_signed() {
        return Ok(Exact::from_bits(scalar, !value.bits()));
    }
    Some(value.negated()).filter(|negated| negated.is_held(scalar)).ok_or("overflow")
}

/// An operator over operands that it does not trap on, and what it gives.
struct Case {
    operator: &'static str,
    operands: Vec<Exact>,
    expected: Exact,
}

fn scalar_cases(scalar: Scalar) -> Vec<Case> {
    let mut cases = Vec::new();
    for value in edges(scalar) {
        if let Ok(expected) = prefix_judge(scalar, value) {
            cases.push(Case { operator: prefix_operator(scalar), operands: vec![value], expected });
        }
    }
    for operator in binary_operators(scalar) {
        for left in edges(scalar) {
            for right in edges(scalar) {
                if let Ok(expected) = binary_judge(scalar, operator, [left, right]) {
                    cases.push(Case { operator, operands: vec![left, right], expected });
                }
            }
        }
    }
    cases
}

/// An operand that is known only at run time: `none` is zero, which no compiler sees.
fn hidden(value: &str) -> String {
    format!("(({value}) -% none)")
}

/// A comparison that is false where a case is wrong.
fn scalar_checks(scalar: Scalar) -> Vec<String> {
    let check = |case: &Case| {
        let shown: Vec<String> = case.operands.iter().map(|operand| hidden(&operand.literal())).collect();
        let used = if let [left, right] = &shown[..] {
            format!("{left} {} {right}", case.operator)
        } else {
            format!("{}{}", case.operator, shown[0])
        };
        format!("({used}) == ({})", case.expected.literal())
    };
    scalar_cases(scalar).iter().map(check).collect()
}

/// The cases of `scalar_cases` again, as many of one operator in each vector as it has lanes.
fn lane_checks(scalar: Scalar) -> Vec<String> {
    let cases = scalar_cases(scalar);
    let mut checks = Vec::new();
    for of_operator in
        cases.chunk_by(|left, right| left.operator == right.operator && left.operands.len() == right.operands.len())
    {
        for start in (0..of_operator.len()).step_by(LANE_COUNT) {
            let lane = |lane: usize| &of_operator[(start + lane) % of_operator.len()];
            let vector = |part: &dyn Fn(&Case) -> Exact| {
                let lanes: Vec<String> = (0..LANE_COUNT).map(|index| part(lane(index)).literal()).collect();
                format!("{scalar}x{LANE_COUNT}.{{ {} }}", lanes.join(", "))
            };
            let operator = of_operator[start].operator;
            let first = hidden(&vector(&|case| case.operands[0]));
            let used = if of_operator[start].operands.len() == 2 {
                format!("{first} {operator} {}", hidden(&vector(&|case| case.operands[1])))
            } else {
                format!("{operator}{first}")
            };
            checks.push(format!("({used}) == {}", vector(&|case| case.expected)));
        }
    }
    checks
}

/// Functions `<name>_<index>(none)`, each the number of the first of its checks that is false, and how many they are.
fn group_functions(name: &str, scalar: Scalar, checks: &[String]) -> (String, usize) {
    let mut source = String::new();
    for (index, group) in checks.chunks(GROUP_CASES).enumerate() {
        source.push_str(&format!("const {name}_{index} := fn(none: {scalar}) -> u32 {{\n"));
        for (position, check) in group.iter().enumerate() {
            source.push_str(&format!("    if not ({check}) {{\n        return {};\n    }}\n", position + 1));
        }
        source.push_str("    return 0;\n};\n\n");
    }
    (source, checks.len().div_ceil(GROUP_CASES))
}

/// Runs the checks over each type while compiling, in `debug` and in `release`.
fn checks_run(name: &str, scalars: &[Scalar], checks_of: fn(Scalar) -> Vec<String>) {
    let mut source = "scope main;\n\nconst io := scope \"std/io\";\n\n\
        @c_import(.{ library = \"c\" })\nconst getpid: fn() -> s32;\n\n"
        .to_owned();
    let mut calls = String::new();
    for &scalar in scalars {
        let group_name = format!("checks_{scalar}");
        let checks = checks_of(scalar);
        let (functions, group_count) = group_functions(&group_name, scalar, &checks);
        source.push_str(&functions);
        calls.push_str(&format!("    let none_{scalar}: {scalar} = if getpid() == 0 {{ 1 }} else {{ 0 }};\n"));
        for index in 0..group_count {
            source.push_str(&format!("const WHILE_COMPILING_{scalar}_{index} := {group_name}_{index}(0);\n\n"));
            for call in [format!("WHILE_COMPILING_{scalar}_{index}"), format!("{group_name}_{index}(none_{scalar})")] {
                calls.push_str(&format!("    if {call} != 0 {{\n        io.println(\"{call}\");\n    }}\n"));
            }
        }
        assert!(checks.len() > 10, "{scalar} has its edges");
    }
    source.push_str(&format!("const main := fn() {{\n{calls}    io.println(\"done\");\n}};\n"));
    for mode in ["debug", "release"] {
        let run = mode_run(&format!("{name}_{mode}"), &source, mode);
        assert_eq!((run.code, run.stdout.as_str()), (0, "done\n"), "{name} in {mode}: {}", run.stderr);
    }
}

#[test]
fn r116_every_integer_operator_is_right_at_every_edge_in_every_way_to_run() {
    checks_run("number_operators", Scalar::INTEGERS, scalar_checks);
}

#[test]
fn r045_every_integer_operator_over_lanes_is_the_scalar_one_of_each_lane() {
    checks_run("lane_operators", Scalar::INTEGERS, lane_checks);
}

const FLOATS: &str = "scope main;

const io := scope \"std/io\";

const negated := fn(value: FLOAT) -> FLOAT {
    return -value;
};

const is_negative_zero := fn(value: FLOAT) -> b8 {
    return value == 0.0 and 1.0 / value < 0.0;
};

const wrong := fn(zero: FLOAT, one: FLOAT) -> u32 {
    let infinity := one / zero;
    let nan := zero / zero;
    if not is_negative_zero(negated(zero)) {
        return 1;
    }
    if is_negative_zero(0.0 - zero) or is_negative_zero(negated(-zero)) {
        return 2;
    }
    if negated(infinity) != 0.0 - infinity or negated(negated(infinity)) != infinity {
        return 3;
    }
    if negated(nan) == negated(nan) {
        return 4;
    }
    if negated(one) != -1.0 or -(one + 1) != -2.0 {
        return 5;
    }
    let lanes := -FLOATx4.{ zero, one, infinity, -one };
    if not is_negative_zero(lanes.x) or lanes.y != -1.0 or lanes.z != -infinity or lanes.w != 1.0 {
        return 6;
    }
    return 0;
};

const WHILE_COMPILING := wrong(0.0, 1.0);

const main := fn() {
    if WHILE_COMPILING == 0 {
        io.println(\"while compiling\");
    }
    if wrong(0.0, 1.0) == 0 {
        io.println(\"at run time\");
    }
};
";

#[test]
fn r116_a_negated_float_flips_its_sign_alone() {
    for float in ["f32", "f64"] {
        for mode in ["debug", "release"] {
            let run = mode_run(&format!("negated_{float}_{mode}"), &FLOATS.replace("FLOAT", float), mode);
            let printed = (run.code, run.stdout.as_str());
            assert_eq!(printed, (0, "while compiling\nat run time\n"), "{float} in {mode}: {}", run.stderr);
        }
    }
}

const NAMED: &str = "scope main;

const io := scope \"std/io\";

const Depth := distinct s32;
const Mask := distinct u16;

const LOW: u8 = 6;
const HIGH: u8 = ~LOW;
const OFFSET: s16 = 300;
const BACK: s16 = -OFFSET;

const cleared := fn(flags: u32, position: u8) -> u32 {
    return flags & ~(1 << position);
};

const masks_agree := fn(position: u8) -> b8 {
    let low: u32 = ~(1 << position);
    let high: s32 = -(1 + 1) -% 1;
    return (4294967295 & ~((1 << position) | 1)) == (low & 4294967294) and high == -3;
};

const depth_negated := fn(depth: Depth) -> Depth {
    return -depth;
};

const mask_next := fn(mask: Mask) -> Mask {
    return ~mask +% 1;
};

const through := fn(count: *s64, bits: *u8) -> s64 {
    return -count + ~bits;
};

const generic := fn(value: $T) -> T
requires T: Unsigned
{
    return ~value;
};

const main := fn() {
    let count: s32 = 41;
    let flags: u32 = 255;
    let top: u8 = 255;
    let wide: s64 = 5;
    if not (-(1 + count) == -42) {
        io.println(\"check 1 is wrong\");
    }
    if not (-count - -count == 0) {
        io.println(\"check 2 is wrong\");
    }
    if not ((flags & ~u32.(1)) == 254) {
        io.println(\"check 3 is wrong\");
    }
    if not (cleared(flags, 3) == 247) {
        io.println(\"check 4 is wrong\");
    }
    if not (top +% 1 == 0) {
        io.println(\"check 5 is wrong\");
    }
    if not (1 +% top == 0) {
        io.println(\"check 6 is wrong\");
    }
    if not (top *% 2 == 254) {
        io.println(\"check 7 is wrong\");
    }
    if not (flags +% (1 << LOW) == 319) {
        io.println(\"check 8 is wrong\");
    }
    if not (HIGH == 249 and BACK == -300) {
        io.println(\"check 9 is wrong\");
    }
    if not (masks_agree(5)) {
        io.println(\"check 0 is wrong\");
    }
    if not (depth_negated(Depth.(7)) == Depth.(-7)) {
        io.println(\"check 10 is wrong\");
    }
    if not (mask_next(Mask.(1)) == Mask.(65535)) {
        io.println(\"check 11 is wrong\");
    }
    if not (through(&wide, &LOW) == 244) {
        io.println(\"check 12 is wrong\");
    }
    if not (generic(top) == 0 and generic(flags) == 4294967040) {
        io.println(\"check 13 is wrong\");
    }
    io.println(\"named\");
};
";

#[test]
fn r116_the_operators_take_literals_constants_distinct_types_and_pointers() {
    for mode in ["debug", "release"] {
        let run = mode_run(&format!("number_operands_{mode}"), NAMED, mode);
        assert_eq!((run.code, run.stdout.as_str()), (0, "named\n"), "{mode}: {}", run.stderr);
    }
}

/// Conditions over what `UNTYPED_ITEMS` declares and the locals of `untyped_run`.
const UNTYPED_CHECKS: &[&str] = &[
    "wide == 2147483648",
    "product() == 4294967296",
    "SUM == 44 and WIDE_SUM == 2147483648",
    "small == 3 and far == 5000000001",
    "same(0 -% 1) == 4294967295",
    "counted + (1 +% 2) == 4294967298",
    "(1 +% 2) == three and three == 1 +% 2",
    "chained == 88 and inverted == 252",
    // Without a place that says a type it is `s32`, R-261.
    "alone == -2147483648 and -2147483648 == 2147483647 +% 1",
    "-depth == Depth.(-7) and -(&held) == Depth.(-7)",
    "~mask == Mask.(65534)",
    "depth +% depth == Depth.(14) and mask -% Mask.(2) == Mask.(65535) and depth *% 3 == Depth.(21)",
    "depth + depth == Depth.(14) and 1 + depth == Depth.(8) and held - depth == Depth.(0)",
    "depth == depth and depth < Depth.(8)",
    "-length == Length.(-1.5) and length + length == Length.(3.0)",
];

const UNTYPED_ITEMS: &str = "scope main;

const io := scope \"std/io\";

const Depth := distinct s32;
const Mask := distinct u16;
const Length := distinct f32;

const SUM: u8 = 200 +% 100;
const WIDE_SUM: s64 = 2147483647 +% 1;

const product := fn() -> s64 {
    return 65536 *% 65536;
};

const same := fn(value: u32) -> u32 {
    return value;
};
";

/// An operator that does not fold over two untyped numbers waits for the type of its place, R-261, R-282, and one over
/// a pointer to a distinct number reads it, R-033, R-283.
#[test]
fn r116_the_operators_wait_for_a_type_and_read_distinct_numbers_through_pointers() {
    let checks: String = UNTYPED_CHECKS
        .iter()
        .map(|check| format!("    if not ({check}) {{\n        io.println(\"wrong: {check}\");\n    }}\n"))
        .collect();
    let source = format!(
        "{UNTYPED_ITEMS}
const untyped_run := fn(depth: *Depth, mask: *Mask, length: *Length) {{
    let held := Depth.(7);
    let counted: u64 = 4294967295;
    let three: u64 = 3;
    let wide: s64 = 2147483647 +% 1;
    let small: u64 = 1 +% 2;
    let far: u64 = 1 +% 5000000000;
    let chained: u8 = (1 +% 2) *% 200;
    let inverted: u8 = ~(1 +% 2);
    let alone := 2147483647 +% 1;
{checks}}};

const main := fn() {{
    let depth := Depth.(7);
    let mask := Mask.(1);
    let length := Length.(1.5);
    untyped_run(&depth, &mask, &length);
    io.println(\"waited\");
}};
"
    );
    for mode in ["debug", "release"] {
        let run = mode_run(&format!("number_untyped_{mode}"), &source, mode);
        assert_eq!((run.code, run.stdout.as_str()), (0, "waited\n"), "{mode}: {}", run.stderr);
    }
}

/// Conditions over the parameters of `overloaded_run`, pointers to distinct numbers and one value.
const OVERLOADED_CHECKS: &[&str] = &[
    "-depth == Depth.(-7) and ~mask == Mask.(65534) and -length == Length.(-1.5)",
    "depth * depth == Depth.(49) and depth +% depth == Depth.(14) and mask -% Mask.(2) == Mask.(65535)",
    "depth + 1 == Depth.(8) and 1 + depth == Depth.(8) and depth *% 3 == Depth.(21)",
    "depth + held == Depth.(14) and held - depth == Depth.(0) and length + length == Length.(3.0)",
    "depth == depth and depth == held and held == depth and depth != Depth.(8) and depth < Depth.(8)",
    "chosen == 5000000001",
];

/// The operators that a distinct number inherits are found through a pointer beside free overloads of their symbols,
/// which make each choice one among several, R-192, and branches wait as the operators in them do.
#[test]
fn r116_the_operators_read_distinct_numbers_through_pointers_beside_overloads() {
    let infix = ["+", "-", "*", "+%", "-%", "*%"].map(|symbol| {
        format!("const (_ {symbol} _) := fn(scale: Depth, pair: Pair) -> Pair {{\n    return pair;\n}};\n")
    });
    let compared = ["==", "!=", "<"]
        .map(|symbol| format!("const (_ {symbol} _) := fn(left: Pair, right: Pair) -> b8 {{\n    return true;\n}};\n"));
    let prefix =
        ["-", "~"].map(|symbol| format!("const ({symbol}_) := fn(pair: Pair) -> Pair {{\n    return pair;\n}};\n"));
    let overloads = [infix.concat(), compared.concat(), prefix.concat()].concat();
    let checks: String = OVERLOADED_CHECKS
        .iter()
        .map(|check| format!("    if not ({check}) {{\n        io.println(\"wrong: {check}\");\n    }}\n"))
        .collect();
    let source = format!(
        "{UNTYPED_ITEMS}
const Pair := struct {{
    depth: Depth;
}};

{overloads}
const overloaded_run := fn(depth: *Depth, mask: *Mask, length: *Length, held: Depth) {{
    let chosen: u64 = if held == Depth.(7) {{ 1 +% 5000000000 }} else {{ 1 +% 2 }};
{checks}}};

const main := fn() {{
    let depth := Depth.(7);
    let mask := Mask.(1);
    let length := Length.(1.5);
    overloaded_run(&depth, &mask, &length, depth);
    io.println(\"chosen\");
}};
"
    );
    for mode in ["debug", "release"] {
        let run = mode_run(&format!("number_overloaded_{mode}"), &source, mode);
        assert_eq!((run.code, run.stdout.as_str()), (0, "chosen\n"), "{mode}: {}", run.stderr);
    }
}

const OWN: &str = "scope main;

const io := scope \"std/io\";

const M := distinct s32;
const N := distinct s32;

const M.(_ + _) := fn(left: *M, right: *M) -> M {
    return M.(9);
};
const M.(-_) := fn(operand: *M) -> M {
    return M.(9);
};
const M.(_ < _) := fn(left: *M, right: *M) -> b8 {
    return false;
};
const N.(_ + _) := fn(left: *N, right: *N) -> u32 {
    return 9;
};

const taken := fn(value: M, writing: *mut M, other: *mut N) -> b8 {
    let infix := writing + value == M.(9) and value + writing == M.(9) and writing + writing == M.(9);
    let literal := writing + M.(1) == M.(9) and writing + 1 == M.(9) and 1 + writing == M.(9);
    let prefix := -writing == M.(9) and -value == M.(9);
    let compared := writing < M.(8) or value < writing;
    let counted: u32 = other + other;
    return infix and literal and prefix and not compared and counted == 9 and writing * value == M.(6);
};

const main := fn() {
    let mut place := M.(3);
    let mut other := N.(3);
    if taken(M.(2), &mut place, &mut other) {
        io.println(\"own\");
    }
};
";

/// An operator attached to a distinct number over pointers replaces the inherited one for a `*mut` operand too, which
/// passes as a `*`, R-033, R-283, and the symbols that the program leaves stay inherited.
#[test]
fn r116_an_own_operator_over_pointers_replaces_the_inherited_one() {
    for mode in ["debug", "release"] {
        let run = mode_run(&format!("number_own_{mode}"), OWN, mode);
        assert_eq!((run.code, run.stdout.as_str()), (0, "own\n"), "{mode}: {}", run.stderr);
    }
}

/// The smallest value of each signed type has no negative one, R-116.
#[test]
fn r116_a_negated_minimum_traps_at_its_operator_in_every_signed_type() {
    for &scalar in Scalar::INTEGERS.iter().filter(|scalar| scalar.is_signed()) {
        let minimum = Exact::signed(true, 1 << (scalar.bits() - 1)).literal();
        let source = format!(
            "scope main;\n\nconst negated := fn(value: {scalar}) -> {scalar} {{\n    return -value;\n}};\n\n\
             const main := fn() {{\n    let value := negated({minimum});\n}};\n"
        );
        let run = source_run(&format!("negated_minimum_{scalar}"), source.as_bytes());
        assert_traps(&run, source.as_bytes(), "overflow", "return -value", "-");
        let run = mode_run(&format!("negated_minimum_{scalar}_release"), &source, "release");
        trap_check(&run, "a negated minimum in release", "", "overflow", &source, "return -value;");
    }
}

/// A triangle whose corners are white where `is_right`, which gets values that only its corner's index tells.
const SHADED: &str = "scope main;

const gpu := scope \"std/gpu\";

const Corner := struct {
    @gpu.position position: f32x4;
    color: f32x4;
};

const is_right := fn(value: u32, number: s32, position: u32, bits: u32, sum: s32) -> b8 {
    let flags := ~u32x2.{ value, 7 } *% u32x2.{ 3, 3 };
    let numbers := -s32x2.{ number, 5 } -% s32x2.{ 1, 1 };
    let held := (value & ~(1 << position)) +% flags.x -% flags.y;
    return held == bits and -number +% numbers.x *% numbers.y == sum;
};

const judged := fn(corner: u32) -> b8 {
    switch corner {
CASES        case _: { return true; };
    }
};

@shader(.vertex)
const corner_shaded := fn(@gpu.vertex_index corner: u32) -> Corner {
    let light: f32 = if judged(corner) { 1.0 } else { 0.0 };
    let color := f32x4.{ light, light, light, 1.0 };
    switch corner {
        case 0: { return .{ position = .{ 0.0, 0.6, 0.0, 1.0 }, color }; };
        case 1: { return .{ position = .{ 0.6, -0.6, 0.0, 1.0 }, color }; };
        case _: { return .{ position = .{ -0.6, -0.6, 0.0, 1.0 }, color }; };
    }
};

@shader(.fragment)
const pixel_shaded := fn(corner: Corner) -> @gpu.target(0) f32x4 {
    return corner.color;
};
";

/// Integer arithmetic wraps in a shader, R-095, so the smallest value is its own negation there.
#[test]
fn r116_the_operators_give_a_shader_what_the_host_works_out() {
    const SIDE: usize = 16;
    let judge = |value: u32, number: i32, position: u32| {
        let flags = [value, 7].map(|lane| (!lane).wrapping_mul(3));
        let numbers = [number, 5].map(|lane| lane.wrapping_neg().wrapping_sub(1));
        let bits = (value & !(1 << position)).wrapping_add(flags[0]).wrapping_sub(flags[1]);
        (bits, number.wrapping_neg().wrapping_add(numbers[0].wrapping_mul(numbers[1])))
    };
    let mut cases = String::new();
    for (corner, (value, number)) in (0..).zip([(u32::MAX, 9), (3, i32::MIN), (0, i32::MAX)]) {
        let position = u32::try_from(corner).expect("three corners");
        let (bits, sum) = judge(value, number, position);
        // The corner takes part, so that no compiler works the case out.
        let (value, number) = (value.wrapping_sub(position), number.wrapping_sub(corner));
        cases.push_str(&format!(
            "        case {corner}: {{ return is_right({value} +% corner, {number} +% s32.({corner}), corner, {bits}, \
             {sum}); }};\n"
        ));
    }
    let source = SHADED.replace("CASES", &cases);
    let program = program_load(&source);
    let shaders = ["corner_shaded", "pixel_shaded"].map(|name| {
        let shader = declaration_lower(&program, name).unwrap_or_else(|| panic!("`{name}` is an entry"));
        readers_take(name, &shader).unwrap_or_else(|error| panic!("{error}"));
        shader
    });
    let drawn = draw_run(&Platform::real(), "number_operators", [&shaders[0], &shaders[1]], (SIDE, "-"), "index");
    for (row, column) in [(5, 8), (9, 8), (12, 11), (12, 4)] {
        let start = 4 * (row * SIDE + column);
        assert_eq!(drawn[start..start + 4], [255; 4], "row {row}, column {column}: a corner's result is wrong");
    }
}
