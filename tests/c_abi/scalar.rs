//! The scalar C ABI differential, R-057: seeded signatures over the integer scalars and `b8`, each called from nya
//! into clang-built C with seeded arguments and its result passed back into C, against the same calls made by a
//! clang-built C caller; both print what the C side received, and both equal the output the test computes.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use fuzz::differential::{clang_link, clang_version_check, object_build, process_run};
use harness::sim::{Platform, Random, Seed, SeededTest, files_remove, seeded_run_parallel};

const SOURCE_NAME: &str = "main.nl";
const OBJECT_NAME: &str = "main.o";
const CALLEE_NAME: &str = "callee.c";
const CALLER_NAME: &str = "caller.c";
const NYA_CALLER_NAME: &str = "nya_caller";
const C_CALLER_NAME: &str = "c_caller";
/// Signatures per case, and parameters per signature: past the eight integer argument registers of `aarch64` and
/// the six of `x86_64`, so arguments on the stack are reached.
const SIGNATURES_MAX: u64 = 4;
const PARAMETERS_MAX: u64 = 10;
/// The share of drawn values taken from a type's edges, per mille.
const EDGE_PER_MILLE: u16 = 500;
const C_HEADERS: &str = "#include <stdbool.h>\n#include <stdint.h>\n#include <stdio.h>\n\n";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Scalar {
    Unsigned(u32),
    Signed(u32),
    Boolean,
}

const SCALARS: &[Scalar] = &[
    Scalar::Unsigned(8),
    Scalar::Unsigned(16),
    Scalar::Unsigned(32),
    Scalar::Unsigned(64),
    Scalar::Signed(8),
    Scalar::Signed(16),
    Scalar::Signed(32),
    Scalar::Signed(64),
    Scalar::Boolean,
];

impl Scalar {
    fn nya(self) -> String {
        match self {
            Self::Unsigned(bits) => format!("u{bits}"),
            Self::Signed(bits) => format!("s{bits}"),
            Self::Boolean => "b8".to_owned(),
        }
    }

    fn c(self) -> String {
        match self {
            Self::Unsigned(bits) => format!("uint{bits}_t"),
            Self::Signed(bits) => format!("int{bits}_t"),
            Self::Boolean => "bool".to_owned(),
        }
    }

    fn minimum(self) -> i128 {
        match self {
            Self::Unsigned(_) | Self::Boolean => 0,
            Self::Signed(bits) => -(1_i128 << (bits - 1)),
        }
    }

    fn maximum(self) -> i128 {
        match self {
            Self::Unsigned(bits) => (1_i128 << bits) - 1,
            Self::Signed(bits) => (1_i128 << (bits - 1)) - 1,
            Self::Boolean => 1,
        }
    }

    /// A value of the type: one of its edges, or its bits drawn whole.
    fn draw(self, random: &mut Random) -> i128 {
        if random.happens(EDGE_PER_MILLE) {
            let edges = [self.minimum(), self.maximum(), 0, 1, self.maximum() / 2, self.minimum() / 2];
            return edges[random.below(edges.len() as u64) as usize].clamp(self.minimum(), self.maximum());
        }
        let word = random.next_u64();
        match self {
            Self::Unsigned(bits) => i128::from(word) & ((1_i128 << bits) - 1),
            Self::Signed(bits) => i128::from((word << (64 - bits)) as i64 >> (64 - bits)),
            Self::Boolean => i128::from(word & 1),
        }
    }

    /// The value in nya: a literal taking the parameter's type, a negative one as a typed subtraction, since P1a has
    /// no prefix `-`.
    fn nya_value(self, value: i128) -> String {
        match self {
            Self::Boolean if value == 0 => "false".to_owned(),
            Self::Boolean => "true".to_owned(),
            _ if value >= 0 => value.to_string(),
            _ => format!("({}.(0) - {}) - 1", self.nya(), -value - 1),
        }
    }

    /// The value in C, cast to its type, a minimum written so no literal overflows.
    fn c_value(self, value: i128) -> String {
        match self {
            Self::Boolean if value == 0 => "false".to_owned(),
            Self::Boolean => "true".to_owned(),
            Self::Unsigned(_) => format!("(({})({value}ULL))", self.c()),
            Self::Signed(_) if value >= 0 => format!("(({})({value}LL))", self.c()),
            Self::Signed(_) => format!("(({})({}LL - 1))", self.c(), value + 1),
        }
    }

    /// The C statement printing `expression` of the type as one space and its decimal value.
    fn c_print(self, expression: &str) -> String {
        match self {
            Self::Unsigned(_) => format!("printf(\" %llu\", (unsigned long long)({expression}));"),
            Self::Signed(_) => format!("printf(\" %lld\", (long long)({expression}));"),
            Self::Boolean => format!("printf(\" %d\", (int)({expression}));"),
        }
    }
}

struct Signature {
    parameters: Vec<Scalar>,
    result: Scalar,
}

/// One call of a signature: its arguments and the value the C callee returns.
struct Call {
    signature: Signature,
    arguments: Vec<i128>,
    returned: i128,
}

fn scalar_draw(random: &mut Random) -> Scalar {
    SCALARS[random.below(SCALARS.len() as u64) as usize]
}

fn calls_draw(seed: Seed) -> Vec<Call> {
    let mut random = Random::from_seed(seed);
    let count = 1 + random.below(SIGNATURES_MAX);
    (0..count)
        .map(|_| {
            let parameter_count = random.below(PARAMETERS_MAX + 1);
            let parameters: Vec<Scalar> = (0..parameter_count).map(|_| scalar_draw(&mut random)).collect();
            let result = scalar_draw(&mut random);
            let arguments = parameters.iter().map(|parameter| parameter.draw(&mut random)).collect();
            let returned = result.draw(&mut random);
            Call { signature: Signature { parameters, result }, arguments, returned }
        })
        .collect()
}

fn results_used(calls: &[Call]) -> Vec<Scalar> {
    SCALARS.iter().copied().filter(|scalar| calls.iter().any(|call| call.signature.result == *scalar)).collect()
}

fn nya_program(calls: &[Call]) -> String {
    let mut text = "scope main;\n\n".to_owned();
    for scalar in results_used(calls) {
        let name = scalar.nya();
        writeln!(text, "@c_import const echo_{name}: fn(value: {name}) -> s32;").expect("a String writes");
    }
    for (index, call) in calls.iter().enumerate() {
        let parameters: Vec<String> = call
            .signature
            .parameters
            .iter()
            .enumerate()
            .map(|(position, parameter)| format!("p{position}: {}", parameter.nya()))
            .collect();
        let result = call.signature.result.nya();
        writeln!(text, "@c_import const callee_{index}: fn({}) -> {result};", parameters.join(", "))
            .expect("a String writes");
    }
    text.push_str("\nconst main := fn() {\n");
    for (index, call) in calls.iter().enumerate() {
        let arguments: Vec<String> = call
            .signature
            .parameters
            .iter()
            .zip(&call.arguments)
            .map(|(parameter, argument)| parameter.nya_value(*argument))
            .collect();
        let result = call.signature.result.nya();
        writeln!(text, "    let returned_{index} := callee_{index}({});", arguments.join(", "))
            .expect("a String writes");
        writeln!(text, "    let echoed_{index} := echo_{result}(returned_{index});").expect("a String writes");
    }
    text.push_str("};\n");
    text
}

/// Every echo's and callee's prototype, which both C files share.
fn c_prototypes(calls: &[Call]) -> String {
    let mut text = String::new();
    for scalar in SCALARS {
        writeln!(text, "int32_t echo_{}({} value);", scalar.nya(), scalar.c()).expect("a String writes");
    }
    for (index, call) in calls.iter().enumerate() {
        let parameters: Vec<String> = call
            .signature
            .parameters
            .iter()
            .enumerate()
            .map(|(position, parameter)| format!("{} p{position}", parameter.c()))
            .collect();
        let parameters = if parameters.is_empty() { "void".to_owned() } else { parameters.join(", ") };
        writeln!(text, "{} callee_{index}({parameters});", call.signature.result.c()).expect("a String writes");
    }
    text
}

/// The clang-built callees: each prints its name and every argument it received, then returns its drawn value; each
/// echo prints the value passed back.
fn c_callees(calls: &[Call]) -> String {
    let mut text = format!("{C_HEADERS}{}\n", c_prototypes(calls));
    for scalar in SCALARS {
        let name = scalar.nya();
        writeln!(
            text,
            "int32_t echo_{name}({} value) {{\n    printf(\"echo_{name}\");\n    {}\n    printf(\"\\n\");\n    return 0;\n}}\n",
            scalar.c(),
            scalar.c_print("value")
        )
        .expect("a String writes");
    }
    for (index, call) in calls.iter().enumerate() {
        let parameters: Vec<String> = call
            .signature
            .parameters
            .iter()
            .enumerate()
            .map(|(position, parameter)| format!("{} p{position}", parameter.c()))
            .collect();
        let parameters = if parameters.is_empty() { "void".to_owned() } else { parameters.join(", ") };
        writeln!(text, "{} callee_{index}({parameters}) {{", call.signature.result.c()).expect("a String writes");
        writeln!(text, "    printf(\"callee_{index}\");").expect("a String writes");
        for (position, parameter) in call.signature.parameters.iter().enumerate() {
            writeln!(text, "    {}", parameter.c_print(&format!("p{position}"))).expect("a String writes");
        }
        writeln!(text, "    printf(\"\\n\");\n    return {};\n}}\n", call.signature.result.c_value(call.returned))
            .expect("a String writes");
    }
    text
}

/// The clang-built caller making the nya program's calls in its order.
fn c_caller(calls: &[Call]) -> String {
    let mut text = format!("{C_HEADERS}{}\nint main(void) {{\n", c_prototypes(calls));
    for (index, call) in calls.iter().enumerate() {
        let arguments: Vec<String> = call
            .signature
            .parameters
            .iter()
            .zip(&call.arguments)
            .map(|(parameter, argument)| parameter.c_value(*argument))
            .collect();
        let result = call.signature.result;
        writeln!(text, "    {} returned_{index} = callee_{index}({});", result.c(), arguments.join(", "))
            .expect("a String writes");
        writeln!(text, "    echo_{}(returned_{index});", result.nya()).expect("a String writes");
    }
    text.push_str("    return 0;\n}\n");
    text
}

/// What the callees print for the calls: each callee's arguments as received, then the value passed back.
fn expected_output(calls: &[Call]) -> String {
    let mut text = String::new();
    for (index, call) in calls.iter().enumerate() {
        text.push_str(&format!("callee_{index}"));
        for argument in &call.arguments {
            text.push_str(&format!(" {argument}"));
        }
        text.push('\n');
        writeln!(text, "echo_{} {}", call.signature.result.nya(), call.returned).expect("a String writes");
    }
    text
}

/// Runs `program` in `directory` to exit 0: its standard output, or why it did not run or exit 0.
fn output_run(platform: &Platform, program: &Path, directory: &Path) -> Result<String, String> {
    let stdout = process_run(platform, program, &[], directory)?.succeeded(program)?;
    Ok(String::from_utf8_lossy(&stdout).into_owned())
}

fn write(platform: &Platform, path: &Path, text: &str) -> Result<(), String> {
    platform.files.write(path, text.as_bytes()).map_err(|error| format!("{} does not write: {error}", path.display()))
}

fn scalar_case(platform: &Platform, directory: &Path, seed: Seed) -> Result<(), String> {
    let calls = calls_draw(seed);
    let expected = expected_output(&calls);
    let source_path = directory.join(SOURCE_NAME);
    let callee_path = directory.join(CALLEE_NAME);
    let caller_path = directory.join(CALLER_NAME);
    write(platform, &source_path, &nya_program(&calls))?;
    write(platform, &callee_path, &c_callees(&calls))?;
    write(platform, &caller_path, &c_caller(&calls))?;
    let c_caller_path = directory.join(C_CALLER_NAME);
    clang_link(platform, &[&callee_path, &caller_path], &c_caller_path, directory)?;
    let c_output = output_run(platform, &c_caller_path, directory)?;
    if c_output != expected {
        return Err(format!("the C caller printed {c_output:?}, the expected {expected:?}"));
    }
    let object_path = directory.join(OBJECT_NAME);
    object_build(platform, &source_path, None, &object_path)?;
    let nya_caller_path = directory.join(NYA_CALLER_NAME);
    clang_link(platform, &[&callee_path, &object_path], &nya_caller_path, directory)?;
    let nya_output = output_run(platform, &nya_caller_path, directory)?;
    if nya_output != c_output {
        return Err(format!("the nya caller printed {nya_output:?}, the C caller {c_output:?}"));
    }
    Ok(())
}

#[test]
fn r057_scalar_c_signatures_agree_with_clang_built_c_both_ways() {
    let platform = Platform::real();
    clang_version_check(&platform).unwrap_or_else(|error| panic!("{error}"));
    let directory: PathBuf = Path::new(env!("CARGO_TARGET_TMPDIR")).join("c_abi").join("scalar");
    let test = SeededTest {
        target: "c_abi",
        name: "r057_scalar_c_signatures_agree_with_clang_built_c_both_ways",
        seeds_full: 1000,
    };
    seeded_run_parallel(&test, move |seed| {
        let case_directory = directory.join(format!("seed_{}", seed.0));
        scalar_case(&platform, &case_directory, seed)?;
        // A failing seed's files stay for whoever looks into it.
        files_remove(platform.files.as_ref(), &case_directory).map_err(|error| format!("its files stay: {error}"))
    });
}
