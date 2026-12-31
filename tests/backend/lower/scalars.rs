//! Scalar intrinsics: the values they compute and the sites their checks trap at.

use backend::ir::{Module, module_verify};
use backend::lower::module_sites_place;
use frontend::diagnostic::LineIndex;
use frontend::lang::{Integer, Scalar};

use crate::codegen_llvm::debug_rules_broken;

use super::{
    Path, Platform, ProcessCommand, ProcessOutput, arguments, assert_traps, database_with, module_run, program_module,
    root_function, source_run, source_write,
};

/// The integer types with operators at P1a; the 128-bit ones are P2's.
const INTEGERS: &[Scalar] =
    &[Scalar::U8, Scalar::U16, Scalar::U32, Scalar::U64, Scalar::S8, Scalar::S16, Scalar::S32, Scalar::S64];
/// The operators every integer type has, then the ones an unsigned type alone has.
const SIGNED_OPERATORS: usize = 9;
const OPERATORS: &[(&str, &str)] = &[
    ("add", "+"),
    ("subtract", "-"),
    ("multiply", "*"),
    ("equal", "=="),
    ("not_equal", "!="),
    ("less", "<"),
    ("less_or_equal", "<="),
    ("greater", ">"),
    ("greater_or_equal", ">="),
    ("divide", "/"),
    ("remainder", "%"),
    ("bits_and", "&"),
    ("bits_or", "|"),
    ("bits_xor", "^"),
];

fn operators(scalar: Scalar) -> &'static [(&'static str, &'static str)] {
    if scalar.is_signed() { &OPERATORS[..SIGNED_OPERATORS] } else { OPERATORS }
}

fn signed(integer: Integer) -> i128 {
    let magnitude = i128::try_from(integer.magnitude).expect("a value of at most 64 bits");
    if integer.negative { -magnitude } else { magnitude }
}

fn range(scalar: Scalar) -> (i128, i128) {
    let (minimum, maximum) = scalar.range();
    (signed(minimum), signed(maximum))
}

/// The smallest and largest values, their neighbours, those around zero, and the two whose sum or product meets an end.
fn edges(scalar: Scalar) -> Vec<i128> {
    let (minimum, maximum) = range(scalar);
    let mut edges = vec![minimum, minimum + 1, -1, 0, 1, 2, maximum / 2, maximum / 2 + 1, maximum - 1, maximum];
    edges.retain(|value| *value >= minimum);
    edges.sort_unstable();
    edges.dedup();
    edges
}

/// What `operator` gives over exact integers, as a nya literal, or the trap's kind.
fn operator_judge(scalar: Scalar, operator: &str, left: i128, right: i128) -> Result<String, &'static str> {
    let truth = |holds: bool| Ok(holds.to_string());
    let value = match operator {
        "==" => return truth(left == right),
        "!=" => return truth(left != right),
        "<" => return truth(left < right),
        "<=" => return truth(left <= right),
        ">" => return truth(left > right),
        ">=" => return truth(left >= right),
        "/" | "%" if right == 0 => return Err("division"),
        "+" => left + right,
        "-" => left - right,
        // Two `u64` values pass even 128 signed bits.
        "*" => match left.checked_mul(right) {
            Some(product) => product,
            None => return Err("overflow"),
        },
        "/" => left / right,
        "%" => left % right,
        "&" => left & right,
        "|" => left | right,
        "^" => left ^ right,
        _ => panic!("no operator `{operator}`"),
    };
    let (minimum, maximum) = range(scalar);
    if value < minimum || value > maximum { Err("overflow") } else { Ok(value.to_string()) }
}

/// A function per operator over two run time values of `scalar`, `add_u8(left, right)`.
fn operator_functions(scalar: Scalar) -> String {
    let function = |(name, operator): &(&str, &str)| {
        let result = if operator_judge(scalar, operator, 1, 1).is_ok_and(|value| value.parse::<bool>().is_ok()) {
            Scalar::B8
        } else {
            scalar
        };
        format!(
            "const {name}_{scalar} := fn(left: {scalar}, right: {scalar}) -> {result} {{\n    \
             return left {operator} right;\n}};\n\n"
        )
    };
    operators(scalar).iter().map(function).collect()
}

/// Runs `functions` and a `main` that prints each of `truths`, a `b8` expression, as the byte 0 or 1, and gives the
/// ones that printed 0.
pub(super) fn truths_run(name: &str, functions: &str, truths: &[String]) -> Vec<String> {
    let mut source = format!(
        "scope main;\n\n@c_import(.{{ library = \"c\", symbol = \"putchar\" }})\nconst truth_put: fn(truth: b8) -> s32;\n\n{functions}"
    );
    let mut calls = String::new();
    // Functions of a few hundred statements, as code is written, and not one of thousands.
    for (index, group) in truths.chunks(200).enumerate() {
        source.push_str(&format!("const group_{index} := fn() {{\n"));
        for (position, truth) in group.iter().enumerate() {
            source.push_str(&format!("    let written_{position} := truth_put({truth});\n"));
        }
        source.push_str("};\n\n");
        calls.push_str(&format!("    group_{index}();\n"));
    }
    source.push_str(&format!("const main := fn() {{\n{calls}}};\n"));
    let run = source_run(name, source.as_bytes());
    assert_eq!((run.code, run.stderr.as_str()), (0, ""), "{name} builds and runs");
    assert_eq!(run.stdout.len(), truths.len(), "{name} prints one byte per truth");
    let false_ones = truths.iter().zip(run.stdout.bytes()).filter(|(_, byte)| *byte != 1);
    false_ones.map(|(truth, _)| truth.clone()).collect()
}

/// R-030: every operator of every integer type gives the exact result for every pair of edge values it does not trap
/// on, the oracle being 128-bit arithmetic.
#[test]
fn integer_operators_are_exact_at_every_edge_of_every_type() {
    let functions: String = INTEGERS.iter().map(|scalar| operator_functions(*scalar)).collect();
    let mut truths = Vec::new();
    for &scalar in INTEGERS {
        for (name, operator) in operators(scalar) {
            for left in edges(scalar) {
                for right in edges(scalar) {
                    if let Ok(value) = operator_judge(scalar, operator, left, right) {
                        truths.push(format!("{name}_{scalar}({left}, {right}) == ({value})"));
                    }
                }
            }
        }
    }
    assert_eq!(truths_run("integer_operator_edges", &functions, &truths), Vec::<String>::new());
}

/// R-121, R-348: the debug IR of every operator and conversion of every integer type carries no `nsw`, `nuw`, `exact`,
/// `inbounds` or `noundef` a nya check does not stand before, and keeps the shape R-294 and R-315 fix.
#[test]
fn integer_operators_and_conversions_add_no_undefinedness() {
    let mut source = "scope main;\n\n".to_owned();
    for &scalar in INTEGERS {
        source.push_str(&operator_functions(scalar));
        conversion_pairs(scalar).for_each(|target| source.push_str(&conversion_function(scalar, target)));
    }
    let Module { name, symbols, mut functions, entry } =
        program_module(&database_with(source.as_bytes()), "integer_rules");
    // The prelude's functions over 128-bit integers are no such shape, COMPILER_SPEC, and sort ahead of `main`'s.
    functions.retain(|function| symbols.text(function.symbol).starts_with("main."));
    assert!(!functions.is_empty());
    let module = Module { name, symbols, functions, entry };
    assert_eq!(debug_rules_broken(module), Vec::<String>::new());
}

/// The types `source` widens to.
fn conversion_pairs(source: Scalar) -> impl Iterator<Item = Scalar> {
    INTEGERS.iter().copied().filter(move |target| source.widens_to(*target))
}

fn conversion_function(source: Scalar, target: Scalar) -> String {
    format!("const {source}_to_{target} := fn(value: {source}) -> {target} {{\n    return {target}.(value);\n}};\n\n")
}

/// R-044: every widening pair keeps its source's edge values.
#[test]
fn integer_conversions_keep_every_edge_of_every_pair() {
    let (mut functions, mut truths) = (String::new(), Vec::new());
    for &source in INTEGERS {
        for target in conversion_pairs(source) {
            functions.push_str(&conversion_function(source, target));
            truths.extend(edges(source).iter().map(|value| format!("{source}_to_{target}({value}) == ({value})")));
        }
    }
    assert_eq!(truths_run("integer_conversion_edges", &functions, &truths), Vec::<String>::new());
}

/// R-121: for every operator that can trap over every type, the pair of edge values nearest to not trapping ends the
/// program with the operator's kind, line and column and status 101, what it printed before standing ahead.
#[test]
fn integer_operators_trap_with_their_site_past_every_edge_of_every_type() {
    let mut trapped = 0;
    for &scalar in INTEGERS {
        for (name, operator) in operators(scalar) {
            let pairs =
                edges(scalar).into_iter().flat_map(|left| edges(scalar).into_iter().map(move |right| (left, right)));
            let failing = pairs.filter_map(|(left, right)| {
                operator_judge(scalar, operator, left, right).err().map(|kind| (kind, left, right))
            });
            let Some((kind, left, right)) = failing.min_by_key(|(_, left, right)| left.abs() + right.abs()) else {
                continue;
            };
            let source = format!(
                "scope main;\n\n{}const main := fn() {{\n    let value := {name}_{scalar}({left}, {right});\n}};\n",
                operator_functions(scalar)
            );
            let run = source_run(&format!("integer_trap_{name}_{scalar}"), source.as_bytes());
            assert_traps(
                &run,
                source.as_bytes(),
                kind,
                &format!("return left {operator} right"),
                &format!("{operator} "),
            );
            trapped += 1;
        }
    }
    assert_eq!(trapped, 32, "`+`, `-` and `*` over eight types and `/` and `%` over four");
}

/// R-121: a module of more sites than one table holds names each, the first, one of a middle table and the last.
#[test]
fn a_module_of_a_hundred_sites_names_the_one_that_trapped() {
    let functions: String = (0..100)
        .map(|index| format!("const add_{index} := fn(value: u8) -> u8 {{\n    return value + {index};\n}};\n\n"))
        .collect();
    for trapping in [1, 50, 99] {
        let source =
            format!("scope main;\n\n{functions}const main := fn() {{\n    let value := add_{trapping}(255);\n}};\n");
        let run = source_run(&format!("integer_trap_table_{trapping}"), source.as_bytes());
        assert_traps(&run, source.as_bytes(), "overflow", &format!("return value + {trapping};"), "+ ");
    }
}

/// `script` run by `sh` in the directory of the program `name`, built from `source`, which is its `$0`.
fn trap_script_run(name: &str, source: &str, script: &str) -> ProcessOutput {
    let platform = Platform::real();
    let path = source_write(&platform, name, source.as_bytes());
    assert_eq!(cli::run(&arguments(&["build", &path]), &platform), 0, "{name} builds");
    let directory = Path::new(&path).parent().expect("the program has a directory").to_path_buf();
    let command = ProcessCommand {
        program: "/bin/sh".into(),
        arguments: vec!["-c".to_owned(), script.to_owned(), "out/bin/main".to_owned()],
        directory: Some(directory),
        environment: Vec::new(),
    };
    platform.processes.run(&command).expect("sh runs")
}

/// `putchar('h')`, then an overflow at 10:18.
const TRAP_AFTER_OUTPUT: &str = "scope main;\n\n@c_import(.{ library = \"c\" })\n\
    const putchar: fn(byte: s32) -> s32;\n\nconst over := fn(value: u8) -> u8 {\n    return value + 1;\n};\n\n\
    const main := fn() {\n    let first := putchar(104);\n    let value := over(255);\n};\n";

/// R-121: a trap ends the process with 101, never by `SIGPIPE`, whichever of its outputs has lost its reader. The
/// descriptors 3 and 4 open one fifo so that closing 3 leaves 4 a pipe nobody reads before the program starts.
#[test]
fn a_trap_with_a_broken_pipe_for_an_output_still_ends_with_its_status() {
    let broken = "rm -f pipe; mkfifo pipe; exec 3<>pipe 4>pipe 3<&-; ";
    let run = trap_script_run("trap_pipe_output", TRAP_AFTER_OUTPUT, &format!("{broken}\"$0\" >&4; echo $? >status"));
    let line = String::from_utf8(run.stderr).expect("the line is UTF-8");
    assert!(line.starts_with("trap: overflow at ") && line.ends_with(":7:18\n"), "{line:?}");
    let run = trap_script_run("trap_pipe_output", TRAP_AFTER_OUTPUT, "cat status");
    assert_eq!(run.stdout, b"101\n", "standard output is the broken pipe");
    let run = trap_script_run("trap_pipe_error", TRAP_AFTER_OUTPUT, &format!("{broken}\"$0\" 2>&4; echo $?"));
    assert_eq!(String::from_utf8_lossy(&run.stdout), "h101\n", "standard error is the broken pipe");
}

/// A C library's `write` standing in for the real one: with `STUCK` set its first so many calls would block, else its
/// first call is interrupted, its second would block and its third takes one byte; the rest are the kernel's.
const WRITE_SHIM: &str = "#define _GNU_SOURCE\n#include <errno.h>\n#include <stdlib.h>\n#include <sys/syscall.h>\n\
    #include <unistd.h>\nssize_t write(int file, const void *bytes, size_t count) {\n    static int calls;\n    \
    const char *stuck = getenv(\"STUCK\");\n    calls++;\n    \
    if (stuck ? calls <= atoi(stuck) : calls == 2) { errno = EAGAIN; return -1; }\n    \
    if (!stuck && calls == 1) { errno = EINTR; return -1; }\n    \
    return syscall(SYS_write, file, bytes, !stuck && calls == 3 ? 1 : count);\n}\n";

/// R-121: the line comes whole through a `write` that is interrupted, would block and takes a part, and a standard
/// error that never takes a byte holds the process a bounded time, each of its hundred waits followed by a write.
#[test]
fn a_trap_line_survives_an_interrupted_a_blocked_and_a_short_write() {
    let shim = format!("cat >shim.c <<'END'\n{WRITE_SHIM}END\ncc -shared -fPIC -o shim.so shim.c && ");
    let run = trap_script_run("trap_write", TRAP_AFTER_OUTPUT, &format!("{shim}LD_PRELOAD=./shim.so \"$0\""));
    let line = String::from_utf8(run.stderr).expect("the line is UTF-8");
    assert!(line.starts_with("trap: overflow at ") && line.ends_with(":7:18\n"), "{line:?}");
    assert_eq!(run.code, Some(101));
    let run = trap_script_run("trap_write", TRAP_AFTER_OUTPUT, "STUCK=101 LD_PRELOAD=./shim.so \"$0\"");
    assert_eq!((run.code, run.stderr), (Some(101), Vec::new()));
    let run = trap_script_run("trap_write", TRAP_AFTER_OUTPUT, "STUCK=100 LD_PRELOAD=./shim.so \"$0\"");
    assert_eq!((run.code, String::from_utf8(run.stderr)), (Some(101), Ok(line)), "the write after the last wait");
}

/// The unsigned types, each a value that is shifted and a count, R-116.
const UNSIGNED: &[Scalar] = &[Scalar::U8, Scalar::U16, Scalar::U32, Scalar::U64, Scalar::U128];
const SHIFTS: &[(&str, &str)] = &[("shift_left", "<<"), ("shift_right", ">>")];

fn shift_function(name: &str, symbol: &str, value: Scalar, count: Scalar) -> String {
    format!(
        "const {name}_{value}_{count} := fn(value: {value}, count: {count}) -> {value} {{\n    \
         return value {symbol} count;\n}};\n\n"
    )
}

/// R-116: every unsigned type's edge values, set high bits among them, by every count below its width, and by the ends
/// of that range in every other unsigned type, give the bits that stay.
#[test]
fn shifts_keep_the_bits_within_the_width_at_every_edge_and_count() {
    let (mut functions, mut truths) = (String::new(), Vec::new());
    for &scalar in UNSIGNED {
        let maximum = u128::MAX >> (128 - scalar.bits());
        let high = 1u128 << (scalar.bits() - 1);
        for &count_type in UNSIGNED {
            let counts: Vec<u32> =
                if scalar == count_type { (0..scalar.bits()).collect() } else { vec![0, 1, scalar.bits() - 1] };
            for &(name, symbol) in SHIFTS {
                functions.push_str(&shift_function(name, symbol, scalar, count_type));
                for value in [0, 1, u128::from(scalar.bits()), high, high | 1, maximum] {
                    for &count in &counts {
                        let bits = if symbol == "<<" { value << count & maximum } else { value >> count };
                        truths.push(format!("{name}_{scalar}_{count_type}({value}, {count}) == {bits}"));
                    }
                }
            }
        }
    }
    assert_eq!(truths_run("shift_edges", &functions, &truths), Vec::<String>::new());
}

/// R-121: a count at the width traps with kind `shift` at the operator, whatever the count's type.
#[test]
fn shifts_trap_with_their_site_at_the_width_of_every_type() {
    for (&scalar, &count_type) in UNSIGNED.iter().zip(UNSIGNED.iter().rev()) {
        for &(name, symbol) in SHIFTS {
            let source = format!(
                "scope main;\n\n{}const main := fn() {{\n    let value := {name}_{scalar}_{count_type}(1, {});\n}};\n",
                shift_function(name, symbol, scalar, count_type),
                scalar.bits()
            );
            let run = source_run(&format!("shift_trap_{name}_{scalar}"), source.as_bytes());
            let line = format!("return value {symbol} count");
            assert_traps(&run, source.as_bytes(), "shift", &line, &format!("{symbol} "));
        }
    }
}

/// R-121: what a program wrote through C's streams before a trap stands ahead of it.
#[test]
fn a_trap_flushes_what_c_streams_hold() {
    let source = "scope main;\n\n@c_import(.{ library = \"c\" })\nconst putchar: fn(byte: s32) -> s32;\n\n\
        const over := fn(value: u8) -> u8 {\n    return value + 1;\n};\n\n\
        const main := fn() {\n    let first := putchar(104);\n    let second := putchar(105);\n    \
        let value := over(255);\n    let third := putchar(33);\n};\n";
    let run = source_run("integer_trap_flush", source.as_bytes());
    assert_eq!((run.code, run.stdout.as_str()), (101, "hi"));
    assert_eq!(run.stderr, format!("trap: overflow at {}:7:18\n", run.path));
}

#[test]
fn integer_arithmetic_lowers_to_the_exit_code_it_computes() {
    let source = b"scope main;\n\n@c_import(.{ library = \"c\" })\nconst exit: fn(status: s32) -> noreturn;\n\n\
        const twice := fn(value: u8) -> u8 {\n    return value + value;\n};\n\n\
        const main := fn() {\n    exit(s32.(twice(21)));\n};\n";
    let module = program_module(&database_with(source), "lower_exit");
    assert_eq!(module_verify(&module), Ok(()));
    assert_eq!(module_run(module).code, Some(42));
}

#[test]
fn a_trap_site_is_its_operator_offset_in_the_copy_until_the_driver_places_it() {
    let source = "scope main;\n\nconst f := fn(value: u32) -> u64 {\n    return u64.(value + 1) * 2;\n};\n";
    let database = database_with(source.as_bytes());
    let mut module = program_module(&database, "lower_sites");
    let hash = root_function(&module, "f").hash(&module.symbols);
    let start = source.find("const f").expect("f is declared") as u32;
    let lines = LineIndex::new(source.as_bytes());
    module_sites_place(&mut module, "main.nl", |_, offset| {
        let position = lines.position(start + offset);
        (position.line, position.column)
    });
    assert_eq!(module_verify(&module), Ok(()));
    let function = root_function(&module, "f");
    let sites: Vec<(u32, u32)> = function.sites.iter().map(|site| (site.line, site.column)).collect();
    assert_eq!(sites, [(4, 23), (4, 15), (4, 28)], "`+`, the conversion's `.(` and `*`, in the order they run");
    assert_eq!(function.path.map(|path| module.symbols.text(path)).as_deref(), Some("main.nl"));
    assert_eq!(function.hash(&module.symbols), hash, "a site's line is no part of the hash, R-017");
}

const FLOATS: &str = r#"scope main;

const io := scope "std/io";

const report := fn(truth: b8, line: String) {
    if truth { io.println(line); } else { io.println("WRONG"); io.println(line); }
};

const apply := fn(zero: f64, one: f64, small: f32, count: u16, big: s32) {
    let infinity := one / zero;
    report(infinity > 1.0e300 and infinity == infinity, "infinity");
    let nan := zero / zero;
    report(nan != nan and not (nan == nan) and not (nan < one) and not (nan >= one), "nan");
    let negative := -zero;
    report(negative == 0.0 and one / negative == -infinity, "negative zero");
    report(one / -0.0 == -infinity and one / (-(0.0)) == -infinity, "negative zero literal");
    report(one > zero and zero < one and one >= one and zero <= zero, "compare");
    let wide: f64 = small;
    report(wide == 0.10000000149011612, "widened");
    report(f32.(count) * small == 0.3, "converted");
    report(f64.(big) - one * 2.0 == -9.0, "from s32");
    let mut total := small;
    total += 0.25;
    total /= 2.0;
    report(total == 0.175, "assigned");
};

const main := fn() {
    apply(0.0, 1.0, 0.1, 3, -7);
};
"#;

#[test]
fn floats_run_as_ieee_754_and_widen_exactly() {
    let run = source_run("float_operators", FLOATS.as_bytes());
    let lines =
        "infinity\nnan\nnegative zero\nnegative zero literal\ncompare\nwidened\nconverted\nfrom s32\nassigned\n";
    assert_eq!((run.code, run.stdout.as_str()), (0, lines), "{}", run.stderr);
}

/// A chain is flat however long it is, R-269, and nests as a tree in its first operands alone.
#[test]
fn r269_a_chain_of_operators_of_any_length_takes_no_stack_of_the_compiler() {
    let sum = |operand: &str, count: usize| vec![operand; count].join(" + ");
    for count in [2, 5_000, 7_000, 50_000] {
        let source = format!(
            "scope main;\n\nconst io := scope \"std/io\";\n\n\
            const ones := fn(one: u32) -> u32 {{\n    return {};\n}};\n\n\
            const products := fn(two: u64, one: u64) -> u64 {{\n    return {} + one;\n}};\n\n\
            const floats := fn(half: f64) -> f64 {{\n    return {};\n}};\n\n\
            const counted := ones(1);\n\n\
            const main := fn() {{\n    if ones(1) == {count} and products(2, 1) == {} and floats(0.5) == {}.0 {{\n        \
            io.println(\"chains\");\n    }}\n    if counted == {count} {{\n        \
            io.println(\"counted\");\n    }}\n}};\n",
            sum("one", count),
            sum("two * two", count),
            sum("half", count),
            4 * count + 1,
            count / 2,
        );
        let run = source_run("lower_long_chains", source.as_bytes());
        let printed = (run.code, run.stdout.as_str(), run.stderr.as_str());
        assert_eq!(printed, (0, "chains\ncounted\n", ""), "{count} operands");
    }
}

/// An operand that ends its path leaves the operators around it unlowered, and what is lowered after them whole.
#[test]
fn a_chain_ends_at_the_operand_that_does_not_return() {
    let source = "scope main;\n\nconst io := scope \"std/io\";\n\n\
        const pick := fn(a: u32) -> u32 {\n    \
        let sum := a + 1 + (if a == 0 { return 7; } else { a + 2 + a }) + a + 3;\n    return sum + a + 1;\n};\n\n\
        const main := fn() {\n    if pick(0) == 7 and pick(1) == 12 {\n        io.println(\"ok\");\n    }\n};\n";
    let run = source_run("lower_chain_ends", source.as_bytes());
    assert_eq!((run.code, run.stdout.as_str(), run.stderr.as_str()), (0, "ok\n", ""));
}

const WIDENED: &str = r#"scope main;

const io := scope "std/io";

const sum := fn(narrow: s8, wide: s32) -> s32 {
    return wide + narrow;
};

const main := fn() {
    if sum(-58, 100) == 42 {
        io.println("the sign extends");
    }
};
"#;

#[test]
fn a_widened_operand_keeps_its_value() {
    let run = source_run("widened_operand", WIDENED.as_bytes());
    assert_eq!((run.code, run.stdout.as_str()), (0, "the sign extends\n"), "R-031: {}", run.stderr);
}
