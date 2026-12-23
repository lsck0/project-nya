//! The executors of `crates/fuzz/src/executors.rs`, P3's harness: the interpreter against the LLVM `-O0` build over
//! the edge-value corpus, every float compared by its canonical encoding, R-042; the interpreter's budgets, R-080, kept
//! apart from the comparison; planted lowering bugs caught by the IR verifier before any executor runs, R-347; and
//! the reference mode trapping on every fixture of `tests/semantics/`, R-349.
//!
//! The corpus is written here, apart from the generator: for each integer class every operator `std` attaches to it
//! but the shifts over each pair of its edge values, its minimum, `-1`, `0`, `1`, its width and its maximum, the high
//! bit alone for the unsigned ones, and prefix `-` over each of the signed ones; for `f32` and `f64` every operator and
//! comparison over each pair of theirs, both zeros, subnormals, the smallest normal, `1`, `-1`, the width, the largest
//! finite values, both infinities and two NaNs, and `math.fma` over each triple; `b8`'s `==`, `!=`, `and`, `or` and
//! `not`, R-030; every `std/convert` conversion between every integer width in each signedness and both floats, and
//! between `f16` and `f32` both ways over `f16`'s own edge values, R-199; the lanes of four vector types under every
//! operator `std` attaches to them but the shifts, whole-vector `==` and `!=` among them, each binary one also with a
//! scalar of the lane type on either side; and the initialization-mask memory model: structs with padding and a nested
//! array copied whole and written by field and element. Beside the corpus, 10k generated programs run through both
//! executors, together performing every operation of the corpus over every edge value. The shifts, `<<` with set high
//! bits among them, join the corpus at P5 with R-116's `$U`, PROJECT_SPEC, Decisions; `push_uninitialized` slots wait
//! on the arena's `Result`, TODO.md, Questions.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use backend::ir::opcode::Opcode;
use fuzz::executors::{
    Budget, Budgets, Call, ExecutionError, Executor, LoweringBug, Operation, Outcome, RunOptions, Value, calls_run,
    program_generated,
};
use harness::sim::{FileSystem, Platform, RealFileSystem, SeededTest, seeded_run};

const SEMANTICS_DIRECTORY: &str = "tests/semantics";
/// The fixtures P3's exit gate names and those of R-325's illegal behaviours, an access through a pointer whose
/// target's lifetime ended, by a block's end and by `reset`, and an invalid `char`, enum and union tag crossing from C,
/// each with its trap kind.
const SEMANTICS_FIXTURES_NAMED: &[(&str, Option<&str>)] = &[
    ("out_of_provenance_step", Some("memory")),
    ("cross_push_step", Some("memory")),
    ("push_uninitialized_read", Some("uninitialized")),
    ("c_bool_two", Some("tag")),
    ("ended_lifetime_block", Some("memory")),
    ("ended_lifetime_reset", Some("memory")),
    ("invalid_char_from_c", Some("tag")),
    ("invalid_enum_from_c", Some("tag")),
    ("invalid_union_tag_from_c", Some("tag")),
];
/// What a `debug` build reads from a `push_uninitialized` slot, R-328.
const UNINITIALIZED_FILL: u8 = 0xaa;

const F16_CANONICAL_NAN: u128 = 0x7e00;
const F32_CANONICAL_NAN: u128 = 0x7fc0_0000;
const F64_CANONICAL_NAN: u128 = 0x7ff8_0000_0000_0000;
const F64_SIGN_BIT: u128 = 0x8000_0000_0000_0000;

/// A scalar class of the corpus: its name, its width in bits, whether it is signed, whether it is a float.
#[derive(Clone, Copy)]
struct Scalar {
    name: &'static str,
    bits: u32,
    signed: bool,
    float: bool,
}

const fn integer(name: &'static str, bits: u32, signed: bool) -> Scalar {
    Scalar { name, bits, signed, float: false }
}

const INTEGERS: &[Scalar] = &[
    integer("u8", 8, false),
    integer("u16", 16, false),
    integer("u32", 32, false),
    integer("u64", 64, false),
    integer("u128", 128, false),
    integer("s8", 8, true),
    integer("s16", 16, true),
    integer("s32", 32, true),
    integer("s64", 64, true),
    integer("s128", 128, true),
];
const F16: Scalar = Scalar { name: "f16", bits: 16, signed: true, float: true };
const F32: Scalar = Scalar { name: "f32", bits: 32, signed: true, float: true };
const F64: Scalar = Scalar { name: "f64", bits: 64, signed: true, float: true };
const FLOATS: &[Scalar] = &[F32, F64];

/// `b8`, no integer, R-030: its edge values are its two, `false` and `true`.
const B8: Scalar = integer("b8", 8, false);
const B8_EDGES: &[u128] = &[0, 1];

/// The bit pattern of every edge value of `f16`, in the corpus's order.
const F16_EDGES: &[u128] = &[
    0x0000, // 0
    0x8000, // -0
    0x0001, // the smallest subnormal
    0x03ff, // the largest subnormal
    0x0400, // the smallest normal
    0x3c00, // 1
    0xbc00, // -1
    0x4c00, // 16, the width
    0x7bff, // the largest finite
    0xfbff, // the smallest finite, the minimum
    0x7c00, // infinity
    0xfc00, // -infinity
    0x7e00, // the canonical quiet NaN
    0xfe01, // a negative NaN with a payload
];
/// The bit pattern of every edge value of `f32`, in the corpus's order.
const F32_EDGES: &[u128] = &[
    0x0000_0000, // 0
    0x8000_0000, // -0
    0x0000_0001, // the smallest subnormal
    0x007f_ffff, // the largest subnormal
    0x0080_0000, // the smallest normal
    0x3f80_0000, // 1
    0xbf80_0000, // -1
    0x4200_0000, // 32, the width
    0x7f7f_ffff, // the largest finite
    0xff7f_ffff, // the smallest finite, the minimum
    0x7f80_0000, // infinity
    0xff80_0000, // -infinity
    0x7fc0_0000, // the canonical quiet NaN
    0xffc0_0001, // a negative NaN with a payload
];
/// The bit pattern of every edge value of `f64`, in the corpus's order.
const F64_EDGES: &[u128] = &[
    0x0000_0000_0000_0000,
    0x8000_0000_0000_0000,
    0x0000_0000_0000_0001,
    0x000f_ffff_ffff_ffff,
    0x0010_0000_0000_0000,
    0x3ff0_0000_0000_0000,
    0xbff0_0000_0000_0000,
    0x4050_0000_0000_0000, // 64, the width
    0x7fef_ffff_ffff_ffff,
    0xffef_ffff_ffff_ffff,
    0x7ff0_0000_0000_0000,
    0xfff0_0000_0000_0000,
    0x7ff8_0000_0000_0000,
    0xfff8_0000_0000_0001,
];

fn mask(bits: u32) -> u128 {
    if bits == 128 { u128::MAX } else { (1u128 << bits) - 1 }
}

/// The edge values of `scalar` as bit patterns of its width.
fn edges(scalar: Scalar) -> Vec<u128> {
    if scalar.name == B8.name {
        return B8_EDGES.to_vec();
    }
    if scalar.float {
        return match scalar.bits {
            16 => F16_EDGES.to_vec(),
            32 => F32_EDGES.to_vec(),
            _ => F64_EDGES.to_vec(),
        };
    }
    let all = mask(scalar.bits);
    let high = 1u128 << (scalar.bits - 1);
    let width = u128::from(scalar.bits);
    if scalar.signed {
        // The minimum, -1, 0, 1, the width and the maximum.
        vec![high, all, 0, 1, width, high - 1]
    } else {
        // 0, the minimum, 1, the width, the high bit alone, and -1 as the maximum, every bit set.
        vec![0, 1, width, high, all]
    }
}

fn value(type_name: &str, bits: u128, bytes: usize) -> Value {
    Value { type_name: type_name.to_owned(), bytes: bits.to_le_bytes()[..bytes].to_vec() }
}

fn scalar_value(scalar: Scalar, bits: u128) -> Value {
    value(scalar.name, bits, (scalar.bits / 8) as usize)
}

fn bits_hex(value: &Value) -> String {
    value.bytes.iter().rev().fold(String::from("0x"), |mut text, byte| {
        write!(text, "{byte:02x}").expect("a String takes the digits");
        text
    })
}

/// One program of the corpus: its name, its source, its calls, each with the label it is reported by, and the
/// operations its functions perform.
struct Program {
    name: String,
    source: String,
    calls: Vec<(String, Call)>,
    operations: BTreeSet<Operation>,
}

/// The operation a function returning `expression` performs: `left <symbol> right`, a prefix `-`, `~` or `not` over
/// `value`, or a call `<symbol>(...)`; a `switch` records its own.
fn operation_of(parameters: &[(&str, &str)], result: &str, expression: &str) -> Option<Operation> {
    let symbol = if expression.starts_with("switch ") {
        return None;
    } else if let Some(rest) = expression.strip_prefix("left ") {
        rest.split(' ').next()?
    } else if let Some(prefix) = expression.strip_suffix("value") {
        prefix.trim_end()
    } else {
        expression.split_once('(')?.0
    };
    let operands = parameters.iter().map(|(_, type_name)| (*type_name).to_owned()).collect();
    Some(Operation { symbol: symbol.to_owned(), operands, result: result.to_owned() })
}

impl Program {
    fn new(name: &str, imports: &[&str]) -> Self {
        let mut source = String::from("scope main;\n\n");
        for import in imports {
            writeln!(source, "const {import} := scope \"std/{import}\";").expect("a String takes the line");
        }
        Self { name: name.to_owned(), source, calls: Vec::new(), operations: BTreeSet::new() }
    }

    fn function(&mut self, name: &str, parameters: &[(&str, &str)], result: &str, expression: &str) {
        self.operations.extend(operation_of(parameters, result, expression));
        let parameters: Vec<String> =
            parameters.iter().map(|(name, type_name)| format!("{name}: {type_name}")).collect();
        write!(
            self.source,
            "\nconst {name} := fn({}) -> {result} {{\n    return {expression};\n}};\n",
            parameters.join(", ")
        )
        .expect("a String takes the function");
    }

    fn call(&mut self, function: &str, arguments: Vec<Value>) {
        let label =
            format!("{}.{function}({})", self.name, arguments.iter().map(bits_hex).collect::<Vec<_>>().join(", "));
        self.calls.push((label, Call { function: function.to_owned(), arguments }));
    }

    fn pairs(&mut self, function: &str, scalar: Scalar) {
        let values = edges(scalar);
        for left in &values {
            for right in &values {
                self.call(function, vec![scalar_value(scalar, *left), scalar_value(scalar, *right)]);
            }
        }
    }
}

const BINARY: &[(&str, &str)] = &[("left", "{T}"), ("right", "{T}")];

fn parameters_of(type_name: &str, count: usize) -> Vec<(&'static str, String)> {
    ["first", "second", "third"][..count].iter().map(|name| (*name, type_name.to_owned())).collect()
}

fn binary_function(program: &mut Program, name: &str, type_name: &str, result: &str, expression: &str) {
    let parameters: Vec<(&str, String)> =
        BINARY.iter().map(|(name, pattern)| (*name, pattern.replace("{T}", type_name))).collect();
    let parameters: Vec<(&str, &str)> =
        parameters.iter().map(|(name, type_name)| (*name, type_name.as_str())).collect();
    program.function(name, &parameters, result, expression);
}

/// A binary function over two operand types, a vector and a scalar of its lane type in either order.
fn mixed_function(program: &mut Program, name: &str, operands: (&str, &str), result: &str, expression: &str) {
    program.function(name, &[("left", operands.0), ("right", operands.1)], result, expression);
}

/// Every operator `std` attaches to an integer class but the shifts, R-116, R-032: the checked and wrapping
/// arithmetic, the comparisons, and the division, remainder and bitwise operators of the unsigned classes, the
/// `math.div_truncate` and `math.rem_truncate` and prefix `-` of the signed ones; only those import `std/math`, R-124.
fn integer_program(scalar: Scalar) -> Program {
    let name = scalar.name;
    let imports: &[&str] = if scalar.signed { &["math"] } else { &[] };
    let mut program = Program::new(name, imports);
    let mut operators: Vec<(&str, &str, &str)> = vec![
        ("add", name, "left + right"),
        ("subtract", name, "left - right"),
        ("multiply", name, "left * right"),
        ("add_wrap", name, "left +% right"),
        ("subtract_wrap", name, "left -% right"),
        ("multiply_wrap", name, "left *% right"),
        ("equal", "b8", "left == right"),
        ("not_equal", "b8", "left != right"),
        ("less", "b8", "left < right"),
        ("less_equal", "b8", "left <= right"),
        ("greater", "b8", "left > right"),
        ("greater_equal", "b8", "left >= right"),
    ];
    if scalar.signed {
        operators.push(("divide_truncate", name, "math.div_truncate(left, right)"));
        operators.push(("remainder_truncate", name, "math.rem_truncate(left, right)"));
    } else {
        operators.extend([
            ("divide", name, "left / right"),
            ("remainder", name, "left % right"),
            ("and", name, "left & right"),
            ("or", name, "left | right"),
            ("xor", name, "left ^ right"),
        ]);
    }
    for (function, result, expression) in &operators {
        binary_function(&mut program, function, name, result, expression);
        program.pairs(function, scalar);
    }
    let (unary, expression) = if scalar.signed { ("negate", "-value") } else { ("complement", "~value") };
    program.function(unary, &[("value", name)], name, expression);
    for edge in edges(scalar) {
        program.call(unary, vec![scalar_value(scalar, edge)]);
    }
    program
}

/// `b8`'s operators, R-030: `==`, `!=`, `and` and `or` over each pair of its values and `not` over each.
fn boolean_program() -> Program {
    let mut program = Program::new("b8", &[]);
    let operators: &[(&str, &str)] = &[
        ("equal", "left == right"),
        ("not_equal", "left != right"),
        ("and", "left and right"),
        ("or", "left or right"),
    ];
    for (function, expression) in operators {
        binary_function(&mut program, function, B8.name, B8.name, expression);
        program.pairs(function, B8);
    }
    program.function("not", &[("value", B8.name)], B8.name, "not value");
    for edge in edges(B8) {
        program.call("not", vec![scalar_value(B8, edge)]);
    }
    program
}

/// Every float operator and comparison over each pair of edge values, negation over each, and `math.fma` over each
/// triple, R-042.
fn float_program(scalar: Scalar) -> Program {
    let name = scalar.name;
    let mut program = Program::new(name, &["math"]);
    let operators: &[(&str, &str, &str)] = &[
        ("add", name, "left + right"),
        ("subtract", name, "left - right"),
        ("multiply", name, "left * right"),
        ("divide", name, "left / right"),
        ("equal", "b8", "left == right"),
        ("not_equal", "b8", "left != right"),
        ("less", "b8", "left < right"),
        ("less_equal", "b8", "left <= right"),
        ("greater", "b8", "left > right"),
        ("greater_equal", "b8", "left >= right"),
    ];
    for (function, result, expression) in operators {
        binary_function(&mut program, function, name, result, expression);
        program.pairs(function, scalar);
    }
    program.function("negate", &[("value", name)], name, "-value");
    let values = edges(scalar);
    for edge in &values {
        program.call("negate", vec![scalar_value(scalar, *edge)]);
    }
    let parameters = parameters_of(name, 3);
    let parameters: Vec<(&str, &str)> =
        parameters.iter().map(|(name, type_name)| (*name, type_name.as_str())).collect();
    program.function("fma", &parameters, name, "math.fma(first, second, third)");
    for first in &values {
        for second in &values {
            for third in &values {
                let arguments = [first, second, third].map(|bits| scalar_value(scalar, *bits));
                program.call("fma", arguments.to_vec());
            }
        }
    }
    program
}

/// The scalars conversions run between: every integer width once in each signedness and both floats.
const CONVERSION_SCALARS: &[Scalar] = &[
    integer("u8", 8, false),
    integer("s8", 8, true),
    integer("u16", 16, false),
    integer("s16", 16, true),
    integer("u32", 32, false),
    integer("s32", 32, true),
    integer("u64", 64, false),
    integer("s64", 64, true),
    integer("u128", 128, false),
    integer("s128", 128, true),
    F32,
    F64,
];

/// `f16`, a storage type converting to and from `f32` alone through `std/convert`, R-199.
const F16_CONVERSIONS: &[(Scalar, Scalar)] = &[(F16, F32), (F32, F16)];

/// The `std/convert` conversions from `source` to `target` that R-031 defines but `checked`: `exact` between any two,
/// `truncate` narrowing an integer or from a float to an integer, `round_nearest` from a float to an integer, between
/// floats and into a float, `saturate` into an integer.
fn conversions(source: Scalar, target: Scalar) -> Vec<&'static str> {
    let mut names = vec!["exact"];
    if (!source.float && !target.float && target.bits < source.bits) || (source.float && !target.float) {
        names.push("truncate");
    }
    if source.float || target.float {
        names.push("round_nearest");
    }
    if !target.float {
        names.push("saturate");
    }
    names
}

fn conversion_program() -> Program {
    let mut program = Program::new("convert", &["convert"]);
    let pairs = CONVERSION_SCALARS
        .iter()
        .flat_map(|source| CONVERSION_SCALARS.iter().map(move |target| (*source, *target)))
        .filter(|(source, target)| source.name != target.name)
        .chain(F16_CONVERSIONS.iter().copied());
    for (source, target) in pairs {
        for conversion in conversions(source, target) {
            let function = format!("{conversion}_{}_{}", source.name, target.name);
            let expression = format!("convert.{conversion}({}, value)", target.name);
            program.function(&function, &[("value", source.name)], target.name, &expression);
            for edge in edges(source) {
                program.call(&function, vec![scalar_value(source, edge)]);
            }
        }
        checked_functions(&mut program, source, target);
    }
    program
}

/// `convert.checked(T, value) -> ?T` between `source` and `target`, R-031, read through two functions so no result
/// carries an optional's padding: `checked_present_<S>_<T>` whether it is `.some`, `checked_<S>_<T>` its value with
/// `.none` read as zero.
fn checked_functions(program: &mut Program, source: Scalar, target: Scalar) {
    let call = format!("convert.checked({}, value)", target.name);
    let zero = if target.float { "0.0" } else { "0" };
    let present = format!("checked_present_{}_{}", source.name, target.name);
    let present_body =
        format!("switch {call} {{\n        case .some(_) {{ true }}\n        case .none {{ false }}\n    }}");
    program.function(&present, &[("value", source.name)], "b8", &present_body);
    let checked = format!("checked_{}_{}", source.name, target.name);
    let checked_body = format!(
        "switch {call} {{\n        case .some(converted) {{ converted }}\n        case .none {{ {zero} }}\n    }}"
    );
    program.function(&checked, &[("value", source.name)], target.name, &checked_body);
    program.operations.insert(Operation {
        symbol: "convert.checked".to_owned(),
        operands: vec![source.name.to_owned()],
        result: format!("?{}", target.name),
    });
    for function in [&present, &checked] {
        for edge in edges(source) {
            program.call(function, vec![scalar_value(source, edge)]);
        }
    }
}

/// A vector type of the corpus: its name, its lane scalar and its lane count.
const VECTORS: &[(&str, Scalar, usize)] = &[
    ("s32x4", integer("s32", 32, true), 4),
    ("u32x4", integer("u32", 32, false), 4),
    ("f32x4", F32, 4),
    ("f64x2", F64, 2),
];

fn vector_value(type_name: &str, lane: Scalar, lanes: &[u128]) -> Value {
    let lane_bytes = (lane.bits / 8) as usize;
    let bytes = lanes.iter().flat_map(|bits| bits.to_le_bytes()[..lane_bytes].to_vec()).collect();
    Value { type_name: type_name.to_owned(), bytes }
}

/// Lane-wise arithmetic, R-045, R-032: every operator `std` attaches to the vector type but the shifts, each lane over
/// the lane scalar's edge values, the two operands' lanes drawn apart so every lane meets every edge value on the
/// left, NaN lanes among them for a float `==`; whole-vector `==` and `!=` giving one `b8`, R-110; each binary operator
/// also with a scalar of the lane type on either side, applied to every lane, R-045, R-192; and prefix `-` or `~` over
/// each lane's edge values.
fn vector_program() -> Program {
    let mut program = Program::new("vector", &[]);
    for (type_name, lane, count) in VECTORS {
        let mut operators = vec![("add", "left + right"), ("subtract", "left - right"), ("multiply", "left * right")];
        operators.extend([("equal", "left == right"), ("not_equal", "left != right")]);
        if lane.float || !lane.signed {
            operators.push(("divide", "left / right"));
        }
        if !lane.float {
            operators.extend([("add_wrap", "left +% right"), ("subtract_wrap", "left -% right")]);
            operators.push(("multiply_wrap", "left *% right"));
        }
        if !lane.float && !lane.signed {
            operators.extend([("remainder", "left % right"), ("and", "left & right"), ("or", "left | right")]);
            operators.push(("xor", "left ^ right"));
        }
        let values = edges(*lane);
        let (unary, expression) =
            if lane.float || lane.signed { ("negate", "-value") } else { ("complement", "~value") };
        let function = format!("{unary}_{type_name}");
        program.function(&function, &[("value", type_name)], type_name, expression);
        for index in 0..values.len() {
            let lanes: Vec<u128> = (0..*count).map(|lane| values[(index + lane) % values.len()]).collect();
            program.call(&function, vec![vector_value(type_name, *lane, &lanes)]);
        }
        for (operator, expression) in operators {
            let result = if expression.contains('=') { B8.name } else { type_name };
            let function = format!("{operator}_{type_name}");
            binary_function(&mut program, &function, type_name, result, expression);
            let vector_first = format!("{operator}_{type_name}_{}", lane.name);
            mixed_function(&mut program, &vector_first, (type_name, lane.name), result, expression);
            let scalar_first = format!("{operator}_{}_{type_name}", lane.name);
            mixed_function(&mut program, &scalar_first, (lane.name, type_name), result, expression);
            for index in 0..values.len() * values.len() {
                let left: Vec<u128> = (0..*count).map(|lane| values[(index + lane) % values.len()]).collect();
                let right: Vec<u128> =
                    (0..*count).map(|lane| values[(index / values.len() + lane * 3) % values.len()]).collect();
                let vector = vector_value(type_name, *lane, &left);
                let scalar = scalar_value(*lane, values[index / values.len()]);
                program.call(&function, vec![vector.clone(), vector_value(type_name, *lane, &right)]);
                program.call(&vector_first, vec![vector.clone(), scalar.clone()]);
                program.call(&scalar_first, vec![scalar, vector]);
            }
        }
    }
    program
}

/// The initialization-mask memory model, R-277, R-330: `Padded` has three bytes of padding after `tag` and two at its
/// end, `Nested` a nested array between padding; each is copied whole, a padding byte never read, and written by
/// field or element, so every call has one meaning on both executors.
const MEMORY_SOURCE: &str = "scope memory;

const Padded := struct {
    tag: u8;
    value: u32;
    small: u16;
};

const Nested := struct {
    head: u8;
    items: u16[3];
    last: u64;
};

const padded_copy := fn(tag: u8, value: u32) -> u32 {
    let original: Padded = .{ tag = tag, value = value, small = 7 };
    let mut copy := original;
    copy.small = 9;
    return copy.value + copy.tag + copy.small;
};

const nested_copy := fn(head: u8, middle: u16) -> u64 {
    let original: Nested = .{ head = head, items = .{ 1, 2, 3 }, last = 4 };
    let mut copy := original;
    copy.items[1] = middle;
    return copy.last + copy.head + copy.items[0] + copy.items[1] + copy.items[2];
};
";

const U8: Scalar = integer("u8", 8, false);
const U16: Scalar = integer("u16", 16, false);
const U32: Scalar = integer("u32", 32, false);

fn memory_program() -> Program {
    let mut program = Program {
        name: "memory".to_owned(),
        source: MEMORY_SOURCE.to_owned(),
        calls: Vec::new(),
        operations: BTreeSet::new(),
    };
    let calls: &[(&str, Scalar, Scalar)] = &[("padded_copy", U8, U32), ("nested_copy", U8, U16)];
    for (function, left, right) in calls {
        for left_bits in edges(*left) {
            for right_bits in edges(*right) {
                program.call(function, vec![scalar_value(*left, left_bits), scalar_value(*right, right_bits)]);
            }
        }
    }
    program
}

fn corpus() -> Vec<Program> {
    let mut programs: Vec<Program> = INTEGERS.iter().map(|scalar| integer_program(*scalar)).collect();
    programs.push(boolean_program());
    programs.extend(FLOATS.iter().map(|scalar| float_program(*scalar)));
    programs.push(conversion_program());
    programs.push(vector_program());
    programs.push(memory_program());
    programs
}

/// The value with every NaN lane of a float type written as the canonical quiet NaN with a clear sign, R-042, R-289.
fn canonical(outcome: &Outcome) -> Outcome {
    let Outcome::Returned(value) = outcome else { return outcome.clone() };
    let lane_type = value.type_name.split('x').next().unwrap_or_default();
    let (lane_bytes, canonical_nan, exponent, mantissa) = match lane_type {
        "f16" => (2, F16_CANONICAL_NAN, 0x7c00u128, 0x03ffu128),
        "f32" => (4, F32_CANONICAL_NAN, 0x7f80_0000u128, 0x007f_ffffu128),
        "f64" => (8, F64_CANONICAL_NAN, 0x7ff0_0000_0000_0000, 0x000f_ffff_ffff_ffff),
        _ => return outcome.clone(),
    };
    let mut bytes = Vec::with_capacity(value.bytes.len());
    for lane in value.bytes.chunks(lane_bytes) {
        let mut word = [0u8; 16];
        word[..lane.len()].copy_from_slice(lane);
        let bits = u128::from_le_bytes(word);
        let is_nan = bits & exponent == exponent && bits & mantissa != 0;
        let bits = if is_nan { canonical_nan } else { bits };
        bytes.extend_from_slice(&bits.to_le_bytes()[..lane.len()]);
    }
    Outcome::Returned(Value { type_name: value.type_name.clone(), bytes })
}

fn options(executor: Executor) -> RunOptions {
    RunOptions { executor, budgets: None, planted: None }
}

fn work_directory(name: &str) -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join("executors").join(name)
}

/// Writes `source` as `<name>.nl` under the test's work directory and gives its path.
fn source_write(platform: &Platform, name: &str, source: &str) -> PathBuf {
    let path = work_directory("sources").join(format!("{name}.nl"));
    platform.files.write(&path, source.as_bytes()).expect("the program writes");
    path
}

fn run(platform: &Platform, path: &Path, options: &RunOptions, calls: &[Call]) -> Vec<Outcome> {
    let outcomes = calls_run(platform, path, options, calls)
        .unwrap_or_else(|error| panic!("{} under {:?}: {error}", path.display(), options.executor));
    assert_eq!(outcomes.len(), calls.len(), "{} under {:?}: one outcome per call", path.display(), options.executor);
    outcomes
}

fn returned(type_name: &str, bits: u128, bytes: usize) -> Outcome {
    Outcome::Returned(value(type_name, bits, bytes))
}

fn trapped(kind: &str) -> Outcome {
    Outcome::Trapped(kind.to_owned())
}

#[test]
fn r042_executors_agree_on_the_edge_value_corpus() {
    let platform = Platform::real();
    let mut both: BTreeMap<String, (Outcome, Outcome)> = BTreeMap::new();
    let mut disagreements = Vec::new();
    for program in corpus() {
        let path = source_write(&platform, &program.name, &program.source);
        let calls: Vec<Call> = program.calls.iter().map(|(_, call)| call.clone()).collect();
        let interpreted = run(&platform, &path, &options(Executor::Interpreter), &calls);
        let compiled = run(&platform, &path, &options(Executor::LlvmO0), &calls);
        for (((label, _), interpreted), compiled) in program.calls.iter().zip(interpreted).zip(compiled) {
            if canonical(&interpreted) != canonical(&compiled) {
                disagreements.push(format!("{label}: interpreter {interpreted:?}, llvm -O0 {compiled:?}"));
            }
            both.insert(label.clone(), (interpreted, compiled));
        }
    }
    assert_eq!(disagreements, Vec::<String>::new(), "the executors disagree");
    let expected: &[(&str, Outcome)] = &[
        ("s32.add(0x7fffffff, 0x00000001)", trapped("overflow")),
        ("u32.add_wrap(0xffffffff, 0x00000001)", returned("u32", 0, 4)),
        ("s32.divide_truncate(0x80000000, 0xffffffff)", trapped("overflow")),
        ("s32.remainder_truncate(0x80000000, 0xffffffff)", returned("s32", 0, 4)),
        ("u32.divide(0x00000020, 0x00000000)", trapped("division")),
        ("u8.multiply(0x80, 0x08)", trapped("overflow")),
        ("f32.multiply(0x00000001, 0x3f800000)", returned("f32", 0x0000_0001, 4)),
        ("f64.add(0x0000000000000001, 0x0000000000000000)", returned("f64", 0x1, 8)),
        ("f32.subtract(0x7f800000, 0x7f800000)", returned("f32", F32_CANONICAL_NAN, 4)),
        ("convert.saturate_f32_s32(0x7fc00000)", returned("s32", 0, 4)),
        ("convert.truncate_f32_s32(0x7fc00000)", trapped("overflow")),
        ("convert.round_nearest_f32_s32(0x7f800000)", trapped("overflow")),
        ("convert.saturate_f32_s32(0xff800000)", returned("s32", 0x8000_0000, 4)),
        ("convert.exact_s32_u8(0xffffffff)", trapped("overflow")),
        ("convert.truncate_u32_u8(0x00000020)", returned("u8", 0x20, 1)),
        ("convert.exact_s16_u16(0xffff)", trapped("overflow")),
        ("convert.truncate_u16_u8(0x8000)", returned("u8", 0, 1)),
        ("convert.checked_present_s32_u8(0xffffffff)", returned("b8", 0, 1)),
        ("convert.checked_s32_u8(0xffffffff)", returned("u8", 0, 1)),
        ("convert.checked_present_u32_u8(0x00000020)", returned("b8", 1, 1)),
        ("convert.checked_u32_u8(0x00000020)", returned("u8", 0x20, 1)),
        ("convert.checked_present_f32_s32(0x7fc00000)", returned("b8", 0, 1)),
        ("convert.checked_f32_s32(0x3f800000)", returned("s32", 1, 4)),
        ("convert.exact_f16_f32(0x0001)", returned("f32", 0x3380_0000, 4)),
        ("convert.exact_f16_f32(0x03ff)", returned("f32", 0x387f_c000, 4)),
        ("convert.exact_f16_f32(0x7bff)", returned("f32", 0x477f_e000, 4)),
        ("convert.exact_f16_f32(0xfc00)", returned("f32", 0xff80_0000, 4)),
        ("convert.exact_f16_f32(0x7e00)", returned("f32", F32_CANONICAL_NAN, 4)),
        ("convert.exact_f16_f32(0xfe01)", returned("f32", F32_CANONICAL_NAN, 4)),
        ("convert.exact_f32_f16(0x42000000)", returned("f16", 0x5000, 2)),
        ("convert.exact_f32_f16(0x7f800000)", returned("f16", 0x7c00, 2)),
        ("convert.exact_f32_f16(0x7fc00000)", returned("f16", F16_CANONICAL_NAN, 2)),
        ("convert.exact_f32_f16(0x00000001)", trapped("overflow")),
        ("convert.exact_f32_f16(0x7f7fffff)", trapped("overflow")),
        ("convert.checked_present_f32_f16(0x00000001)", returned("b8", 0, 1)),
        ("convert.checked_present_f16_f32(0x0001)", returned("b8", 1, 1)),
        ("b8.equal(0x01, 0x01)", returned("b8", 1, 1)),
        ("b8.not_equal(0x01, 0x00)", returned("b8", 1, 1)),
        ("b8.and(0x01, 0x00)", returned("b8", 0, 1)),
        ("b8.or(0x00, 0x01)", returned("b8", 1, 1)),
        ("b8.not(0x00)", returned("b8", 1, 1)),
        ("s32.negate(0x80000000)", trapped("overflow")),
        ("s32.negate(0x00000001)", returned("s32", 0xffff_ffff, 4)),
        ("s8.negate(0x7f)", returned("s8", 0x81, 1)),
        ("u8.complement(0x80)", returned("u8", 0x7f, 1)),
        ("memory.padded_copy(0x08, 0x00000020)", returned("u32", 0x20 + 8 + 9, 4)),
        ("memory.padded_copy(0xff, 0xffffffff)", trapped("overflow")),
        ("memory.nested_copy(0x08, 0x0010)", returned("u64", 4 + 8 + 1 + 0x10 + 3, 8)),
    ];
    for (label, outcome) in expected {
        let (interpreted, compiled) = both.get(*label).unwrap_or_else(|| panic!("the corpus calls {label}"));
        assert_eq!((canonical(interpreted), canonical(compiled)), (outcome.clone(), outcome.clone()), "{label}");
    }
}

/// Lane-wise goldens, R-045, R-032, R-042: a checked lane overflowing traps the whole call, the wrapping add wraps each
/// lane apart, infinities subtracted give canonical NaN lanes beside exact ones, a subnormal lane halved rounds to even
/// beside a `-0.0` lane; whole-vector `==` and `!=` give one `b8`, a NaN lane unequal to itself and `-0.0` equal to
/// `0.0`, R-110; and a scalar on either side applies to every lane, a lane overflowing under it trapping.
#[test]
fn r042_vector_lanes_trap_wrap_and_give_canonical_nans_on_both_executors() {
    let platform = Platform::real();
    let s32 = integer("s32", 32, true);
    let u32 = integer("u32", 32, false);
    let mut program = Program::new("lanes", &[]);
    binary_function(&mut program, "add_s32x4", "s32x4", "s32x4", "left + right");
    binary_function(&mut program, "add_wrap_u32x4", "u32x4", "u32x4", "left +% right");
    binary_function(&mut program, "subtract_f32x4", "f32x4", "f32x4", "left - right");
    binary_function(&mut program, "multiply_f64x2", "f64x2", "f64x2", "left * right");
    binary_function(&mut program, "equal_f32x4", "f32x4", "b8", "left == right");
    binary_function(&mut program, "not_equal_f32x4", "f32x4", "b8", "left != right");
    binary_function(&mut program, "equal_u32x4", "u32x4", "b8", "left == right");
    mixed_function(&mut program, "multiply_f32x4_f32", ("f32x4", "f32"), "f32x4", "left * right");
    mixed_function(&mut program, "subtract_f32_f32x4", ("f32", "f32x4"), "f32x4", "left - right");
    mixed_function(&mut program, "add_s32_s32x4", ("s32", "s32x4"), "s32x4", "left + right");
    let s32x4 = |lanes: &[u128]| vector_value("s32x4", s32, lanes);
    let u32x4 = |lanes: &[u128]| vector_value("u32x4", u32, lanes);
    let f32x4 = |lanes: &[u128]| vector_value("f32x4", F32, lanes);
    let f64x2 = |lanes: &[u128]| vector_value("f64x2", F64, lanes);
    program.call("add_s32x4", vec![s32x4(&[0x7fff_ffff, 0, 1, 0xffff_ffff]), s32x4(&[1, 0, 1, 0xffff_ffff])]);
    program.call("add_s32x4", vec![s32x4(&[1, 2, 3, 4]), s32x4(&[10, 20, 30, 0xffff_ffd8])]);
    program.call("add_wrap_u32x4", vec![u32x4(&[0xffff_ffff, 1, 0x8000_0000, 0]), u32x4(&[1, 1, 0x8000_0000, 0])]);
    let infinity = 0x7f80_0000;
    let negative_infinity = 0xff80_0000;
    program.call(
        "subtract_f32x4",
        vec![
            f32x4(&[infinity, 0x3f80_0000, negative_infinity, 0]),
            f32x4(&[infinity, 0x3f80_0000, negative_infinity, 0x8000_0000]),
        ],
    );
    program.call(
        "multiply_f64x2",
        vec![f64x2(&[1, 0x3ff0_0000_0000_0000]), f64x2(&[0x3fe0_0000_0000_0000, F64_SIGN_BIT])],
    );
    let one = 0x3f80_0000;
    let two = 0x4000_0000;
    let with_nan = f32x4(&[one, F32_CANONICAL_NAN, 0, two]);
    program.call("equal_f32x4", vec![with_nan.clone(), with_nan.clone()]);
    program.call("not_equal_f32x4", vec![with_nan.clone(), with_nan]);
    program.call("equal_f32x4", vec![f32x4(&[one, 0x8000_0000, two, 0]), f32x4(&[one, 0, two, 0x8000_0000])]);
    program.call("equal_u32x4", vec![u32x4(&[1, 2, 3, 4]), u32x4(&[1, 2, 3, 5])]);
    program.call("multiply_f32x4_f32", vec![f32x4(&[one, two, 0x8000_0000, infinity]), scalar_value(F32, two)]);
    program.call("subtract_f32_f32x4", vec![scalar_value(F32, two), f32x4(&[one, two, infinity, 0])]);
    program.call("add_s32_s32x4", vec![scalar_value(s32, 1), s32x4(&[1, 2, 0x7fff_ffff, 4])]);
    program.call("add_s32_s32x4", vec![scalar_value(s32, 0xffff_ffff), s32x4(&[1, 2, 3, 0x8000_0001])]);
    let path = source_write(&platform, &program.name, &program.source);
    let calls: Vec<Call> = program.calls.iter().map(|(_, call)| call.clone()).collect();
    let expected = vec![
        trapped("overflow"),
        Outcome::Returned(s32x4(&[11, 22, 33, 0xffff_ffdc])),
        Outcome::Returned(u32x4(&[0, 2, 0, 0])),
        Outcome::Returned(f32x4(&[F32_CANONICAL_NAN, 0, F32_CANONICAL_NAN, 0])),
        Outcome::Returned(f64x2(&[0, F64_SIGN_BIT])),
        returned("b8", 0, 1),
        returned("b8", 1, 1),
        returned("b8", 1, 1),
        returned("b8", 0, 1),
        Outcome::Returned(f32x4(&[two, 0x4080_0000, 0x8000_0000, infinity])),
        Outcome::Returned(f32x4(&[one, 0, negative_infinity, two])),
        trapped("overflow"),
        Outcome::Returned(s32x4(&[0, 1, 2, 0x8000_0000])),
    ];
    let interpreted = run(&platform, &path, &options(Executor::Interpreter), &calls);
    assert_eq!(interpreted, expected, "the interpreter, NaN lanes written canonical");
    let compiled: Vec<Outcome> =
        run(&platform, &path, &options(Executor::LlvmO0), &calls).iter().map(canonical).collect();
    assert_eq!(compiled, expected, "llvm -O0 by canonical encoding");
}

/// Every scalar a call's arguments hold, each vector argument split into its lanes: the type name and the bytes.
fn argument_scalars(calls: &[Call]) -> BTreeSet<(String, Vec<u8>)> {
    let mut scalars = BTreeSet::new();
    for argument in calls.iter().flat_map(|call| &call.arguments) {
        let lane =
            argument.type_name.split_once('x').filter(|(_, count)| count.bytes().all(|byte| byte.is_ascii_digit()));
        let Some((lane, _)) = lane else {
            scalars.insert((argument.type_name.clone(), argument.bytes.clone()));
            continue;
        };
        let lane_bytes = lane[1..].parse::<usize>().expect("a lane type names its width") / 8;
        for bytes in argument.bytes.chunks(lane_bytes) {
            scalars.insert((lane.to_owned(), bytes.to_vec()));
        }
    }
    scalars
}

/// Each seed's generated program through both executors, R-042, P3's exit criterion: the outcomes agree by canonical
/// encoding call by call, some call returns a value, every operation a program states appears in its source, and the
/// 10k programs together perform every operation of the edge-value corpus, each operator, conversion, vector type and
/// `math.fma`, and pass every edge value of the corpus, NaNs and subnormals among them, as an argument or a lane.
#[test]
fn r042_executors_agree_on_10k_generated_programs() {
    let platform = Platform::real();
    let mut returned_count = 0u64;
    let mut seeds_run = 0u64;
    let mut operations: BTreeSet<Operation> = BTreeSet::new();
    let mut scalars: BTreeSet<(String, Vec<u8>)> = BTreeSet::new();
    let test = SeededTest {
        target: "fuzz",
        name: "executors::r042_executors_agree_on_10k_generated_programs",
        seeds_full: 10_000,
    };
    seeded_run(&test, |seed| {
        seeds_run += 1;
        let program = program_generated(seed);
        if program.calls.is_empty() {
            return Err("the generated program makes no call".to_owned());
        }
        if let Some(operation) = program.operations.iter().find(|operation| !program.source.contains(&operation.symbol))
        {
            return Err(format!("{operation:?} is stated but its source never writes {}", operation.symbol));
        }
        operations.extend(program.operations.iter().cloned());
        scalars.extend(argument_scalars(&program.calls));
        let path = source_write(&platform, &format!("generated_{}", seed.0), &program.source);
        let interpreted = calls_run(&platform, &path, &options(Executor::Interpreter), &program.calls)
            .map_err(|error| format!("the interpreter: {error}"))?;
        let compiled = calls_run(&platform, &path, &options(Executor::LlvmO0), &program.calls)
            .map_err(|error| format!("llvm -O0: {error}"))?;
        if interpreted.len() != program.calls.len() || compiled.len() != program.calls.len() {
            return Err(format!(
                "{} calls, {} and {} outcomes",
                program.calls.len(),
                interpreted.len(),
                compiled.len()
            ));
        }
        for ((call, interpreted), compiled) in program.calls.iter().zip(&interpreted).zip(&compiled) {
            if canonical(interpreted) != canonical(compiled) {
                return Err(format!("{call:?}: interpreter {interpreted:?}, llvm -O0 {compiled:?}"));
            }
            if matches!(interpreted, Outcome::Returned(_)) {
                returned_count += 1;
            }
        }
        Ok(())
    });
    assert!(returned_count > 0, "some generated call returns a value");
    if seeds_run < test.seeds_full {
        return;
    }
    let corpus = corpus();
    let expected_operations: BTreeSet<Operation> =
        corpus.iter().flat_map(|program| program.operations.iter().cloned()).collect();
    let missing: Vec<&Operation> = expected_operations.difference(&operations).collect();
    assert_eq!(missing, Vec::<&Operation>::new(), "operations no generated program performs");
    let corpus_calls: Vec<Call> =
        corpus.iter().flat_map(|program| program.calls.iter().map(|(_, call)| call.clone())).collect();
    let expected_scalars = argument_scalars(&corpus_calls);
    let missing: Vec<&(String, Vec<u8>)> = expected_scalars.difference(&scalars).collect();
    assert_eq!(missing, Vec::<&(String, Vec<u8>)>::new(), "edge values no generated call passes");
}

/// `1 + 2^-12` as `f32`: its square is `1 + 2^-11 + 2^-24`, which rounds to even, `1 + 2^-11`, so the fused
/// `x * x - round(x * x)` is `2^-24` exactly where an unfused one gives zero.
const FMA_FACTOR: u128 = 0x3f80_0800;
const FMA_PRODUCT_ROUNDED_NEGATED: u128 = 0xbf80_1000;
const FMA_RESIDUAL: u128 = 0x3380_0000;

#[test]
fn r042_fma_is_fused_and_subnormals_kept_on_both_executors() {
    let platform = Platform::real();
    let mut program = Program::new("fused", &["math"]);
    let parameters = parameters_of("f32", 3);
    let parameters: Vec<(&str, &str)> =
        parameters.iter().map(|(name, type_name)| (*name, type_name.as_str())).collect();
    program.function("fma", &parameters, "f32", "math.fma(first, second, third)");
    binary_function(&mut program, "multiply", "f32", "f32", "left * right");
    binary_function(&mut program, "subtract", "f32", "f32", "left - right");
    program.call(
        "fma",
        [FMA_FACTOR, FMA_FACTOR, FMA_PRODUCT_ROUNDED_NEGATED].map(|bits| scalar_value(F32, bits)).to_vec(),
    );
    // The smallest subnormal halved rounds to even, zero; the largest subnormal minus the smallest stays subnormal.
    program.call("multiply", vec![scalar_value(F32, 0x0000_0001), scalar_value(F32, 0x3f00_0000)]);
    program.call("subtract", vec![scalar_value(F32, 0x007f_ffff), scalar_value(F32, 0x0000_0001)]);
    let path = source_write(&platform, &program.name, &program.source);
    let calls: Vec<Call> = program.calls.iter().map(|(_, call)| call.clone()).collect();
    let expected = vec![returned("f32", FMA_RESIDUAL, 4), returned("f32", 0, 4), returned("f32", 0x007f_fffe, 4)];
    for executor in [Executor::Interpreter, Executor::LlvmO0] {
        assert_eq!(run(&platform, &path, &options(executor), &calls), expected, "{executor:?}");
    }
}

#[test]
fn r042_interpreter_writes_every_new_nan_as_the_canonical_quiet_nan() {
    let platform = Platform::real();
    let mut program = Program::new("nan", &[]);
    for (scalar, infinity) in [(F32, 0x7f80_0000u128), (F64, 0x7ff0_0000_0000_0000)] {
        let name = scalar.name;
        binary_function(&mut program, &format!("subtract_{name}"), name, name, "left - right");
        binary_function(&mut program, &format!("divide_{name}"), name, name, "left / right");
        binary_function(&mut program, &format!("multiply_{name}"), name, name, "left * right");
        program.call(&format!("subtract_{name}"), vec![scalar_value(scalar, infinity), scalar_value(scalar, infinity)]);
        program.call(&format!("divide_{name}"), vec![scalar_value(scalar, 0), scalar_value(scalar, 0)]);
        let negative_zero = 1u128 << (scalar.bits - 1);
        program.call(
            &format!("multiply_{name}"),
            vec![scalar_value(scalar, negative_zero), scalar_value(scalar, infinity)],
        );
    }
    let path = source_write(&platform, &program.name, &program.source);
    let calls: Vec<Call> = program.calls.iter().map(|(_, call)| call.clone()).collect();
    let expected: Vec<Outcome> = [(F32_CANONICAL_NAN, 4, "f32"), (F64_CANONICAL_NAN, 8, "f64")]
        .iter()
        .flat_map(|(bits, bytes, name)| (0..3).map(|_| returned(name, *bits, *bytes)))
        .collect();
    assert_eq!(run(&platform, &path, &options(Executor::Interpreter), &calls), expected);
}

const BUDGET_SOURCE: &str = "scope main;

const sum_below := fn(count: u64) -> u64 {
    let mut total: u64 = 0;
    let mut index: u64 = 0;
    while index < count {
        total = total + index;
        index = index + 1;
    }
    return total;
};

const depth := fn(count: u64) -> u64 {
    if count == 0 {
        return 0;
    }
    return depth(count - 1) + 1;
};
";
const BUDGET_STEPS: u64 = 1_000_000;
const BUDGET_LOOP_COUNT: u64 = 100_000_000;
const BUDGET_LOOP_SUM: u128 = 4_999_999_950_000_000;
const BUDGET_BYTES: u64 = 65_536;
const BUDGET_DEPTH: u64 = 1_000_000;
const BUDGET_DEPTH_SHALLOW: u64 = 1_000;

fn u64_value(value: u64) -> Value {
    scalar_value(integer("u64", 64, false), u128::from(value))
}

fn u64_call(function: &str, argument: u64) -> Call {
    Call { function: function.to_owned(), arguments: vec![u64_value(argument)] }
}

#[test]
fn r080_interpreter_budgets_stop_a_call_that_the_compiled_build_finishes() {
    let platform = Platform::real();
    let path = source_write(&platform, "budget", BUDGET_SOURCE);
    let steps = RunOptions {
        executor: Executor::Interpreter,
        budgets: Some(Budgets { steps: BUDGET_STEPS, bytes: u64::MAX }),
        planted: None,
    };
    let calls = [u64_call("sum_below", 10), u64_call("sum_below", BUDGET_LOOP_COUNT)];
    assert_eq!(run(&platform, &path, &steps, &calls), vec![returned("u64", 45, 8), Outcome::Exceeded(Budget::Steps)]);
    let compiled = run(&platform, &path, &options(Executor::LlvmO0), &calls);
    assert_eq!(compiled, vec![returned("u64", 45, 8), returned("u64", BUDGET_LOOP_SUM, 8)]);
    let memory = RunOptions {
        executor: Executor::Interpreter,
        budgets: Some(Budgets { steps: u64::MAX, bytes: BUDGET_BYTES }),
        planted: None,
    };
    let calls = [u64_call("depth", BUDGET_DEPTH_SHALLOW / 100), u64_call("depth", BUDGET_DEPTH)];
    let shallow = returned("u64", u128::from(BUDGET_DEPTH_SHALLOW / 100), 8);
    assert_eq!(run(&platform, &path, &memory, &calls), vec![shallow, Outcome::Exceeded(Budget::Memory)]);
    let calls = [u64_call("depth", BUDGET_DEPTH_SHALLOW)];
    let deep = vec![returned("u64", u128::from(BUDGET_DEPTH_SHALLOW), 8)];
    assert_eq!(run(&platform, &path, &options(Executor::Interpreter), &calls), deep, "the build's own budgets");
    assert_eq!(run(&platform, &path, &options(Executor::LlvmO0), &calls), deep);
}

const PLANTED_SOURCE: &str = "scope main;

const probe := fn(value: s32) -> s32 {
    let mut total: s32 = value;
    defer total = total + 1;
    total = total + value;
    return total;
};
";
/// `probe`'s stable symbol, R-025.
const PLANTED_SYMBOL: &str = "main.probe(s32) -> s32";
const PLANTED_ARGUMENT: u128 = 5;
const PLANTED_RESULT: u128 = 10;

#[test]
fn r347_planted_lowering_bugs_are_caught_by_the_verifier_before_the_differential() {
    let platform = Platform::real();
    let path = source_write(&platform, "planted", PLANTED_SOURCE);
    let s32 = integer("s32", 32, true);
    let calls = [Call { function: "probe".to_owned(), arguments: vec![scalar_value(s32, PLANTED_ARGUMENT)] }];
    let expected = vec![returned("s32", PLANTED_RESULT, 4)];
    for executor in [Executor::Interpreter, Executor::LlvmO0] {
        assert_eq!(run(&platform, &path, &options(executor), &calls), expected, "unplanted under {executor:?}");
    }
    let bugs: &[(LoweringBug, Option<Opcode>)] = &[
        (LoweringBug::CleanupEdgeDropped, None),
        (LoweringBug::AddMistyped, Some(Opcode::Add)),
        (LoweringBug::TerminatorDropped, None),
        (LoweringBug::InstructionUsesItself, Some(Opcode::Add)),
    ];
    for (bug, opcode) in bugs {
        let planted = RunOptions { executor: Executor::LlvmO0, budgets: None, planted: Some(*bug) };
        let error = match calls_run(&platform, &path, &planted, &calls) {
            Err(ExecutionError::Verifier(error)) => error,
            other => panic!("{bug:?} reaches past the verifier: {other:?}"),
        };
        assert_eq!(error.function, PLANTED_SYMBOL, "{bug:?} names the function");
        assert!(!error.rule.is_empty(), "{bug:?} names the broken rule");
        if let Some(opcode) = opcode {
            assert_eq!(error.instruction.map(|(_, named)| named), Some(*opcode), "{bug:?} names the instruction");
        }
    }
}

/// Every `<name>.nl` of `tests/semantics/` with the trap kind its `<name>.expected` holds, its one line.
fn semantics_fixtures() -> Vec<(String, PathBuf, String)> {
    let files = RealFileSystem::new();
    let entries = files
        .read_dir(Path::new(SEMANTICS_DIRECTORY))
        .unwrap_or_else(|error| panic!("{SEMANTICS_DIRECTORY} lists: {error}"));
    let mut fixtures = Vec::new();
    for path in entries.into_iter().filter(|path| path.extension().is_some_and(|extension| extension == "nl")) {
        let name = path.file_stem().and_then(|stem| stem.to_str()).expect("a fixture has a UTF-8 name").to_owned();
        let expected_path = path.with_extension("expected");
        let expected =
            files.read(&expected_path).unwrap_or_else(|error| panic!("{} reads: {error}", expected_path.display()));
        let expected = String::from_utf8(expected).expect("an expected file is UTF-8");
        let kind = expected.strip_suffix('\n').unwrap_or_else(|| panic!("{name}.expected ends in one newline"));
        assert!(!kind.is_empty() && !kind.contains('\n'), "{name}.expected holds one trap kind");
        fixtures.push((name, path, kind.to_owned()));
    }
    fixtures
}

#[test]
fn r349_reference_mode_traps_on_every_illegal_behaviour_fixture() {
    let platform = Platform::real();
    let fixtures = semantics_fixtures();
    for (name, kind) in SEMANTICS_FIXTURES_NAMED {
        let fixture = fixtures.iter().find(|(fixture, _, _)| fixture == name);
        let (_, _, expected) = fixture.unwrap_or_else(|| panic!("{SEMANTICS_DIRECTORY} holds {name}.nl"));
        if let Some(kind) = kind {
            assert_eq!(expected, kind, "{name} traps with {kind}");
        }
    }
    let calls = [Call { function: "probe".to_owned(), arguments: Vec::new() }];
    let reference = options(Executor::Reference);
    let mut missed = Vec::new();
    for (name, path, kind) in &fixtures {
        let outcomes = run(&platform, path, &reference, &calls);
        if outcomes != [trapped(kind)] {
            missed.push(format!("{name}: {outcomes:?}, not a trap of kind {kind}"));
        }
    }
    assert_eq!(missed, Vec::<String>::new(), "the reference mode misses illegal behaviour");
    let (_, uninitialized, _) = fixtures
        .iter()
        .find(|(name, _, _)| name == "push_uninitialized_read")
        .expect("the uninitialized read fixture exists");
    let outcomes = run(&platform, uninitialized, &options(Executor::LlvmO0), &calls);
    let read_bytes = match outcomes.as_slice() {
        [Outcome::Returned(value)] => value.bytes.clone(),
        other => panic!("debug reads an uninitialized slot without a trap: {other:?}"),
    };
    assert!(!read_bytes.is_empty() && read_bytes.iter().all(|byte| *byte == UNINITIALIZED_FILL), "debug reads 0xaa");
}

const CHECKED_SOURCE: &str = "scope main;

const Pair := struct {
    left: u32;
    right: u64;
};

const sum := fn(pair: Pair) -> u64 {
    return u64.(pair.left) + pair.right;
};

const twice := fn(pair: Pair) -> u64 {
    return sum(pair) * 2;
};
";

/// What P1a's checker takes runs through the interpreter: a result, a trap by its name, a budget by its kind, and a
/// program with a diagnostic or a call of no function as the error it is.
#[test]
fn the_interpreter_runs_calls_of_a_checked_program() {
    let platform = Platform::real();
    let path = source_write(&platform, "checked", CHECKED_SOURCE);
    let pair = |left: u32, right: u64| {
        let mut bytes = left.to_le_bytes().to_vec();
        bytes.extend([0; 4]);
        bytes.extend(right.to_le_bytes());
        Value { type_name: "checked.Pair".to_owned(), bytes }
    };
    let call = |function: &str, pair: Value| Call { function: function.to_owned(), arguments: vec![pair] };
    let calls = [call("twice", pair(3, 4)), call("sum", pair(1, u64::MAX))];
    let interpreter = options(Executor::Interpreter);
    assert_eq!(run(&platform, &path, &interpreter, &calls), vec![returned("u64", 14, 8), trapped("overflow")]);
    let bounded = |steps, bytes| RunOptions {
        executor: Executor::Interpreter,
        budgets: Some(Budgets { steps, bytes }),
        planted: None,
    };
    let exceeded = |options: RunOptions| run(&platform, &path, &options, &calls[..1]);
    assert_eq!(exceeded(bounded(1, u64::MAX)), vec![Outcome::Exceeded(Budget::Steps)], "`twice` calls `sum`");
    assert_eq!(exceeded(bounded(u64::MAX, 64)), vec![Outcome::Exceeded(Budget::Memory)]);
    let absent = calls_run(&platform, &path, &interpreter, &[call("absent", pair(1, 1))]);
    assert!(matches!(absent, Err(ExecutionError::Build(_))), "{absent:?}");
    let wrong = CHECKED_SOURCE.replace("u64.(pair.left)", "pair.absent");
    let path = source_write(&platform, "checked_wrong", &wrong);
    let refused = calls_run(&platform, &path, &interpreter, &calls);
    assert!(matches!(refused, Err(ExecutionError::Diagnostics(_))), "{refused:?}");
    // An operator declared outside the prelude is a form of P2, refused only where the program has no error.
    let later =
        "\n@precedence(.add)\nconst u64.(_ <+> _) := fn(left: u64, right: u64) -> u64 {\n    return left;\n};\n";
    let path = source_write(&platform, "checked_later", &format!("{CHECKED_SOURCE}{later}"));
    let refused = calls_run(&platform, &path, &interpreter, &calls);
    assert!(matches!(&refused, Err(ExecutionError::Build(reason)) if reason.contains("P2")), "{refused:?}");
    let path = source_write(&platform, "checked_wrong_later", &format!("{wrong}{later}"));
    let refused = calls_run(&platform, &path, &interpreter, &calls);
    assert!(matches!(refused, Err(ExecutionError::Diagnostics(_))), "{refused:?}");
}
