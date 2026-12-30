//! The fuzz targets of `crates/fuzz/src/targets.rs`, each over inputs at the edges of its property.

use std::panic::catch_unwind;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use super::oracle::platform_with_std;
use frontend::database::Database;
use fuzz::checkout::std_reached;
use fuzz::checkout::std_sources;
use fuzz::fuzz::{MutationRun, mutation_run};
use fuzz::generate::{GenerateOptions, program_generate};
use fuzz::model::first_light_case;
use fuzz::targets::Plant;
use fuzz::targets::{OverloadVerdict, Resolution};
use harness::sim::{FileSystem, Platform, Random, RealFileSystem, Seed, SeededTest, ci_budget, seeded_run, seeds_pick};

const HELLO_PATH: &str = "examples/hello/main.nl";
const PARSE_DIFFERENTIAL_SEED: Seed = Seed(0x7061_7273);
/// The directories whose every `.nl` file the grammar holds to, R-007, seeding the mutated half of the differential.
const GRAMMAR_GROUND: &[&str] = &["lib/std", "lib/language", EXAMPLES_DIRECTORY];
const EXAMPLES_DIRECTORY: &str = "examples";
/// Generated programs that seed the mutated half of the parser differential beside the grammar's ground.
const PARSE_DIFFERENTIAL_GENERATED_CORPUS: u64 = 64;
const PARSE_DIFFERENTIAL_INPUT_NS_LIMIT: u64 = 10_000_000_000;
/// The bytes of one `overload` input, enough choices for a set and an expression of 8 nodes.
const OVERLOAD_INPUT_BYTES: u64 = 256;
/// The seeds over which the target must reach both outcomes, a solution and an error.
const OVERLOAD_OUTCOME_SEEDS: u64 = 1_000;
/// The most nodes a generated overload expression holds, P2's harness column.
const OVERLOAD_NODES_MAX: u32 = 8;
const SEEDED_INPUT_LENGTH_MAX: u64 = 1024;
/// The longest input the seeded drivers give a target.
const INPUT_LENGTH_MAX: u64 = 256;
/// The bytes of one return-type `overload` input, enough choices for a set and an expression of 8 nodes.
const RETURN_TYPE_INPUT_BYTES: u64 = 256;
/// The most nodes a generated return-type overload expression holds, the `overload` row's bound.
const RETURN_TYPE_NODES_MAX: u32 = 8;
/// The seeds over which a flipped two-pass choice must be reported.
const RETURN_TYPE_FLIP_SEEDS: u64 = 1_000;

const LEX_INPUTS: &[&[u8]] = &[
    b"",
    b"scope main;\n",
    b"scope main;\n\nconst io := scope \"std/io\";\n\nconst main := fn() {\n    io.println(\"hello, world\");\n};\n",
    b"\"unterminated",
    b"'a\nb",
    b"\xff\xfe\x80",
    b"// a comment without a newline",
    b"0x 0b2 1e 1.5e10 99999999999999999999999999999",
    b"\0\r\n\t\xef\xbb\xbf",
    b"[..] [1..=3] a...b :> :=",
];

#[test]
fn lex_target_holds_on_edge_inputs() {
    for input in LEX_INPUTS {
        fuzz::targets::lex(input);
    }
}

#[test]
fn lex_target_holds_on_every_single_byte() {
    for byte in 0..=u8::MAX {
        fuzz::targets::lex(&[byte]);
        fuzz::targets::lex(&[b'a', byte, b'"', byte]);
    }
}

#[test]
fn lex_target_holds_over_every_prefix_of_hello() {
    let hello = RealFileSystem::new().read(Path::new(HELLO_PATH)).expect("hello reads");
    for end in 0..=hello.len() {
        fuzz::targets::lex(&hello[..end]);
    }
}

/// The `render` target's shape bytes: where the sources split, what the diagnostic holds, then its texts and spans.
const RENDER_SHAPES: &[[u8; 16]] = &[
    [0; 16],
    [0xff; 16],
    [128, 0b0111_1100, 0, 0, 0, 255, 10, 1, 0, 255, 0, 64, 128, 0, 10, 20],
    [128, 0b0111_1101, 200, 1, 40, 41, 10, 0, 1, 90, 200, 64, 128, 1, 0, 255],
    [255, 0b0110_1110, 9, 0, 250, 255, 10, 2, 0, 0, 200, 250, 128, 0, 255, 255],
    [60, 0b0101_1000, 90, 0, 0, 0, 10, 0, 100, 200, 210, 220, 255, 0, 30, 90],
];
const RENDER_MUTATIONS: u64 = 20_000;
const RENDER_INPUT_NS_LIMIT: u64 = 10_000_000_000;

#[test]
fn render_target_holds_on_edge_and_mutated_inputs() {
    fuzz::targets::render(b"");
    let mut corpus = Vec::new();
    for shape in RENDER_SHAPES {
        for source in LEX_INPUTS.iter().chain([&"\u{1b}[31m\u{202e}\u{9b}2J\n\t\u{e9}\r\n".as_bytes()]) {
            let input = [shape.as_slice(), source].concat();
            fuzz::targets::render(&input);
            corpus.push(input);
        }
    }
    let run = MutationRun {
        seed: Seed(0x7265_6e64),
        inputs: RENDER_MUTATIONS,
        corpus,
        input_ns_limit: RENDER_INPUT_NS_LIMIT,
    };
    let report = mutation_run(fuzz::targets::render, &run, Platform::real().clock.as_ref());
    let messages: Vec<&str> = report.findings.iter().map(|finding| finding.message.as_str()).collect();
    assert!(messages.is_empty(), "the render target panicked: {messages:?}");
}

const INCREMENTAL_EDITS: &[(&[u8], &[u8])] = &[
    (b"", b""),
    (b"", b"scope main;\nconst x := 1;\n"),
    (b"scope main;\nconst x := 1;\n", b""),
    (b"scope main;\nconst f := fn() { return 1; };\n", b"scope main;\nconst f := fn() { return 2; };\n"),
    (b"scope main;\nconst f := fn() {};\n", b"scope main;\n\n// moved\nconst f := fn() {};\n"),
    (b"scope main;\nconst f := fn(a: u8) {};\n", b"scope main;\nconst f := fn(a: u16) {};\n"),
    (b"scope main;\nconst x := 1;\nconst x := 2;\n", b"scope main;\nconst x := 2;\n"),
    (b"scope main;\nconst f := fn() {\n", b"scope main;\nconst f := fn() {\n};\n"),
    (
        b"scope main;\nconst f := fn() { const g := fn() { return 1; }; { const g := fn() {}; } };\n",
        b"scope main;\nconst f := fn() { const g := fn() { return 2; };\n{ const h := 1; const g := fn() {}; } };\n",
    ),
    (b"\xff\xfe", b"scope main;\n@c_import(.{})\nconst g: fn() -> s32;\n"),
];

/// The target's input of an edit: the split byte, then both texts, so the split lands between them.
fn incremental_input(before: &[u8], after: &[u8]) -> Option<Vec<u8>> {
    let total = before.len() + after.len();
    (0..=u8::MAX).find(|&split| usize::from(split) * total / usize::from(u8::MAX) == before.len()).map(|split| {
        let mut input = vec![split];
        input.extend_from_slice(before);
        input.extend_from_slice(after);
        input
    })
}

#[test]
fn incremental_target_holds_on_edge_edits() {
    fuzz::targets::incremental_edit(b"");
    for (before, after) in INCREMENTAL_EDITS {
        for (old, new) in [(before, after), (after, before)] {
            match incremental_input(old, new) {
                Some(input) => fuzz::targets::incremental_edit(&input),
                None => panic!("no split byte reaches {old:?} | {new:?}"),
            }
        }
    }
}

#[test]
fn incremental_target_holds_over_every_split_of_hello() {
    let hello = RealFileSystem::new().read(Path::new(HELLO_PATH)).expect("hello reads");
    for split in 0..=u8::MAX {
        let mut input = vec![split];
        input.extend_from_slice(&hello);
        input.extend_from_slice(&hello);
        fuzz::targets::incremental_edit(&input);
    }
}

const INCREMENTAL_MUTATIONS: u64 = 20_000;
const INCREMENTAL_INPUT_NS_LIMIT: u64 = 10_000_000_000;

#[test]
fn incremental_target_holds_over_mutated_edits() {
    let corpus = INCREMENTAL_EDITS.iter().filter_map(|(before, after)| incremental_input(before, after)).collect();
    let run = MutationRun {
        seed: Seed(0x696e_6372),
        inputs: INCREMENTAL_MUTATIONS,
        corpus,
        input_ns_limit: INCREMENTAL_INPUT_NS_LIMIT,
    };
    let report = mutation_run(fuzz::targets::incremental_edit, &run, Platform::real().clock.as_ref());
    let messages: Vec<&str> = report.findings.iter().map(|finding| finding.message.as_str()).collect();
    assert!(messages.is_empty(), "the incremental_edit target panicked: {messages:?}");
}

/// Files at the edges of what the outline's pass knows: each has an outline that agrees with its tree, or none.
const OUTLINE_INPUTS: &[&str] = &[
    "",
    "scope outlined;",
    "scope outlined;\nconst x := 1",
    "scope outlined;\nconst .{ a } := scope \"std/io\";\n",
    "scope outlined;\nconst a := scope \"std/io\"; const b := a.println; const c := (a.x); const d: u8 = a.x;\n",
    "scope outlined;\nconst a := scope \"std/io\".println;\n",
    "scope outlined;\nconst f := fn() { const inner := scope \"std/io\"; }; const g := fn() -> u8 { return 1; }();\n",
    "scope outlined;\n@lang(.x) pub const T.( _ [ _ ] ) := fn(a: T) {}; const T . (_[_]) := fn(b: T) {};\n",
    "scope outlined;\nconst (_ // _) := fn(a: T) {};\n",
    "scope outlined;\nconst ( _) := fn(a: T) {}; const (raise _) := fn(a: T) {};\n",
    "scope outlined;\nconst ((a . b)) := fn(a: T) {};\n",
    "scope outlined;\nconst text := \"; } \\\" \"; const byte := ';'; const raw := raw\"\\\"; // ; }\nconst x := 1;\n",
    "scope outlined;\nconst S := struct(T: type) { a: T = 1; } requires T is .x; const f: fn(a: u8) -> u8;\n",
    "scope outlined;\nconst x: u8[3] = .{ 1, 2, 3 }; const y := if a == b { 1 } else { 2 };\n",
    "scope outlined;\nconst f := fn() { ) };\n",
    "scope outlined;\nconst si\\  ze := 1; pub const T.a\\ b := fn() { let c\\ d := 2; }; const size_x := si\\ ze;\n",
    "scope outlined;\n@single const x := 1;\n",
    "scope outlined;\nconst a := f(1, // outside the scope\n    \"message\");\n",
    "scope outlined;\nconst a := // no scope\n    \"message\"; const b := scope // no path\n    \"std/io\";\n",
    "scope outlined;\n@intrinsic(\"copy\") pub const T.f: fn(value: $T) -> T requires T != b1; const g: b8 = a == b;\n",
    "scope outlined;\npub const Sum := pub distinct(T: type) T; const Own := distinct u8;\n",
    "scope outlined;\nconst T.a := b; const (_ <+> _) := join; const plain := join;\n",
    "scope outlined;\nconst origin := struct { x: u8; }.{ x = 1 };\n",
    "scope outlined;\nconst same := struct { x: u8; } == struct { x: u8; }; const f := fn() { } == fn() { };\n",
    "scope outlined;\nconst a := scope \"std/\\u{69}o\";\nconst b := scope \"\\u{std/io\";\n",
];

fn outline_corpus() -> Vec<Vec<u8>> {
    let std = std_sources().map(|(_, source)| source.to_vec());
    OUTLINE_INPUTS.iter().map(|text| text.as_bytes().to_vec()).chain(std).collect()
}

#[test]
fn outline_target_holds_on_edges_and_std() {
    for input in outline_corpus() {
        fuzz::targets::outline(&input);
    }
}

const OUTLINE_MUTATIONS: u64 = 5_000;
const OUTLINE_INPUT_NS_LIMIT: u64 = 10_000_000_000;

#[test]
fn outline_target_holds_over_mutations() {
    let run = MutationRun {
        seed: Seed(0x6f75_746c),
        inputs: OUTLINE_MUTATIONS,
        corpus: outline_corpus(),
        input_ns_limit: OUTLINE_INPUT_NS_LIMIT,
    };
    let report = mutation_run(fuzz::targets::outline, &run, Platform::real().clock.as_ref());
    let messages: Vec<&str> = report.findings.iter().map(|finding| finding.message.as_str()).collect();
    assert!(messages.is_empty(), "the outline target panicked: {messages:?}");
}

/// Seeds at the edges: none, the zero seed with every function count, the all-ones seed, and one byte short of a seed.
const CODEGEN_INPUTS: &[&[u8]] =
    &[b"", &[0; 9], &[0, 0, 0, 0, 0, 0, 0, 0, 7], &[0xff; 9], &[0xff; 16], &[1, 2, 3, 4, 5, 6, 7]];

#[test]
fn codegen_target_holds_on_edge_inputs() {
    for input in CODEGEN_INPUTS {
        fuzz::targets::codegen(input);
        fuzz::targets::shader(input);
    }
}

/// Every count byte up to twice the most functions, so the count's wrap is crossed once.
const CODEGEN_COUNT_BYTES: u8 = 16;

#[test]
fn codegen_target_holds_for_every_target_row() {
    for seed in 0..32u8 {
        for row in 0..backend::codegen_llvm::TARGETS.len() as u8 {
            fuzz::targets::codegen(&[seed, 0xa5, 0x3c, 0xc3, 0x0f, 0xf0, 0x69, 0x96, 7, row]);
        }
    }
}

#[test]
fn codegen_target_holds_over_every_function_count() {
    for count in 0..CODEGEN_COUNT_BYTES {
        fuzz::targets::codegen(&[0x5a, 0xa5, 0x3c, 0xc3, 0x0f, 0xf0, 0x69, 0x96, count]);
    }
}

/// The `shader` target over seeded inputs, every depth of regions with and without traps.
#[test]
fn shader_target_holds_over_every_shape() {
    let test = SeededTest { target: "fuzz", name: "targets::shader_target_holds_over_every_shape", seeds_full: 100 };
    seeded_run(&test, |seed| {
        for shape in [seed.0 as u8 % 5, 0x80 | (seed.0 as u8 % 5)] {
            fuzz::targets::shader(&[seed.0.to_le_bytes().as_slice(), &[shape]].concat());
        }
        Ok(())
    });
}
/// A whole header and each cut of one, whose errors are clang's and never a panic.
#[test]
fn bind_target_holds_over_every_cut() {
    for cut in 0..=u8::MAX {
        fuzz::targets::bind(&[0x5a, 0xa5, 0x3c, 0xc3, 0x0f, 0xf0, 0x69, cut / 16, cut]);
    }
}
/// The `interpret` target over seeded inputs, each a generator seed's 8 bytes little endian, R-042, R-347: its
/// differential holds on each and it never panics.
#[test]
fn r042_interpret_target_holds_on_seeded_inputs() {
    let test = harness::sim::SeededTest {
        target: "fuzz",
        name: "targets::r042_interpret_target_holds_on_seeded_inputs",
        seeds_full: 1_000,
    };
    harness::sim::seeded_run(&test, |seed| {
        let input = seed.0.to_le_bytes();
        catch_unwind(|| fuzz::targets::interpret(&input)).map_err(|_| format!("input {input:?}"))
    });
}

#[test]
fn parse_target_holds_on_edge_inputs() {
    for input in LEX_INPUTS {
        fuzz::targets::parse(input);
    }
    let deep = [
        format!("scope main;\nconst x := {}1{};\n", "f(".repeat(300), ")".repeat(300)),
        format!("scope main;\nconst x := a{};\n", ".b".repeat(5000)),
        format!("scope main;\n{}{}", "{".repeat(300), "}".repeat(299)),
        "scope main;\nconst x := 0XffP3 + f(a,\n// note\nb);\n".to_owned(),
    ];
    for input in deep {
        fuzz::targets::parse(input.as_bytes());
    }
}

const REGRESSIONS_DIRECTORY: &str = "tests/regressions";

/// A fuzz target a directory of `REGRESSIONS_DIRECTORY` may be named for.
struct RegressionTarget {
    name: &'static str,
    run: fn(&[u8]),
}

const REGRESSION_TARGETS: &[RegressionTarget] = &[
    RegressionTarget { name: "bind", run: fuzz::targets::bind },
    RegressionTarget { name: "canonical_encoding", run: fuzz::targets::canonical_encoding },
    RegressionTarget { name: "check", run: fuzz::targets::check },
    RegressionTarget { name: "codegen", run: fuzz::targets::codegen },
    RegressionTarget { name: "expand", run: fuzz::targets::expand },
    RegressionTarget { name: "fold", run: fuzz::targets::fold },
    RegressionTarget { name: "incremental_edit", run: fuzz::targets::incremental_edit },
    RegressionTarget { name: "interpret_body", run: fuzz::targets::interpret_body },
    RegressionTarget { name: "language_item", run: fuzz::targets::language_item },
    RegressionTarget { name: "language_server", run: fuzz::targets::language_server },
    RegressionTarget { name: "lex", run: fuzz::targets::lex },
    RegressionTarget { name: "memory", run: fuzz::targets::memory },
    RegressionTarget { name: "outline", run: fuzz::targets::outline },
    RegressionTarget {
        name: "overload",
        run: |bytes| {
            fuzz::targets::overload(bytes);
        },
    },
    RegressionTarget { name: "parse", run: fuzz::targets::parse },
    RegressionTarget { name: "parse_differential", run: fuzz::targets::parse_differential },
    RegressionTarget { name: "query", run: fuzz::targets::query },
    RegressionTarget { name: "render", run: fuzz::targets::render },
    RegressionTarget { name: "serialize_constant", run: fuzz::targets::serialize_constant },
    RegressionTarget { name: "shader", run: fuzz::targets::shader },
];

/// Every input a fuzz target failed on once, `tests/regressions/<target>/<what it is>.input`, through its target again.
#[test]
fn targets_hold_on_every_regression_input() {
    let files = RealFileSystem::new();
    let mut failures = Vec::new();
    for directory in files.read_dir(Path::new(REGRESSIONS_DIRECTORY)).expect("the regressions list") {
        // A file beside the directories is a reduced program, which its own golden test runs.
        let Ok(inputs) = files.read_dir(&directory) else { continue };
        let name = directory.file_name().and_then(|name| name.to_str()).expect("a directory has a name");
        let target = REGRESSION_TARGETS.iter().find(|target| target.name == name);
        let target = target.unwrap_or_else(|| panic!("{} is named for no fuzz target", directory.display()));
        for path in inputs {
            let input = files.read(&path).unwrap_or_else(|error| panic!("{} reads: {error}", path.display()));
            if let Err(payload) = catch_unwind(|| (target.run)(&input)) {
                let message = harness::sim::panic_message(payload.as_ref()).unwrap_or("no message").to_owned();
                failures.push(format!("{}: {message}", path.display()));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A target without a row would refuse the directory of its first regression.
#[test]
fn regression_targets_name_every_wrapped_fuzz_target() {
    let wrappers = RealFileSystem::new().read_dir(Path::new("fuzz/fuzz_targets")).expect("the wrappers list");
    let mut wrapped: Vec<&str> = (wrappers.iter())
        .map(|path| path.file_stem().and_then(|name| name.to_str()).expect("a wrapper has a name"))
        .collect();
    let mut named: Vec<&str> = REGRESSION_TARGETS.iter().map(|target| target.name).collect();
    named.sort_unstable();
    wrapped.sort_unstable();
    assert_eq!(named, wrapped);
}

#[test]
fn parse_target_holds_on_every_single_byte_and_every_prefix_of_hello() {
    for byte in 0..=u8::MAX {
        fuzz::targets::parse(&[byte]);
        fuzz::targets::parse(&[b's', b'c', byte, b'(', byte]);
    }
    let hello = RealFileSystem::new().read(Path::new(HELLO_PATH)).expect("hello reads");
    for end in 0..=hello.len() {
        fuzz::targets::parse(&hello[..end]);
    }
}

#[test]
fn language_item_target_holds_at_every_scalar_bound() {
    for scalar in 0..10u8 {
        for power in [0u8, 7, 8, 15, 16, 31, 32, 63, 64, 127] {
            for form in [2u8, 3, 2 | 4, 3 | 4, 2 | 32 | 4, 3 | 32 | 4] {
                fuzz::targets::language_item(&[scalar, form, power]);
            }
        }
        fuzz::targets::language_item(&[scalar]);
        fuzz::targets::language_item(&[scalar, 1, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]);
    }
    fuzz::targets::language_item(b"");
}

const CHECK_INPUTS: &[&[u8]] = &[
    b"",
    b"scope main;\n",
    b"scope main;\nconst add := fn(a: u32, b: u32) -> u32 {\n    return a + b + 1;\n};\n",
    b"scope main;\nconst f := fn(x: u64) -> u8 {\n    return u8.(x);\n};\n",
    b"scope main;\nconst f := fn() -> u8 {\n    return 300;\n};\n",
    b"scope main;\nconst f := fn() { let x := missing; };\n",
    b"scope main;\n@lang(.void) const v := struct {};\n",
    b"scope main;\nconst LIMIT := 7;\nconst f := fn() -> u16 { return LIMIT; };\n",
    b"scope main;\nconst f := fn() -> String { return \"a\\q\"; };\n",
    b"scope main;\nconst f := fn() { if 1 { } };\n",
    // A file that does not parse reports no missing name, so a type or a callee's type is the silent error type.
    b"scope main;\nconst f := fn(a: Missing) {};\nconst broken := ;\n",
    b"scope main;\nconst f := fn() -> Missing { return 1; };\nconst broken := ;\n",
    b"scope main;\nconst S := struct { a: Missing; };\nconst f := fn(s: S) {};\nconst broken := ;\n",
    b"scope main;\nconst f := fn(a: Missing) {};\nconst g := fn() { f(1); };\nconst broken := ;\n",
    b"scope main;\nconst f := fn() {};\nconst f := fn() {};\nconst broken := ;\n",
    b"scope main;\nconst f := fn() {}; const f := fn() {};\n",
    b"scope main;\nconst P := struct { x: u32; }; const u32.(_) := fn(a: P) -> u32 { return a.x; }; const u32.(_) := fn(a: P) -> u32 { return a.x; };\n",
    b"scope main;\nconst _ := fn() {}; const _ := fn() {};\n",
    b"scope main;\nconst x: x.T = 3;\n",
    b"scope main;\nconst f := fn(x: PRECEDENCE.T) {};\n",
    b"scope main;\nconst P := struct { x: U; };\nconst U := union { a; };\nconst f := fn(p: *P) {};\n",
    b"scope main;\nconst S := struct { s: S; };\nconst f := fn(x: S) {};\n",
    b"scope main;\n@c_import(.{ symbol = \"llvm.trap\" }) const t: fn(x: s32) -> s32;\nconst h := fn() -> s32 { return t(3); };\n",
    b"scope main;\n@c_import(.{ symbol = \"main.h() -> s32\" }) const t: fn() -> s32;\nconst h := fn() -> s32 { return t(); };\n",
    b"scope main;\nconst x: x.T = y;\n",
    b"scope main;\nconst f := fn() -> u8 { return @a 0; };\n",
    b"scope main;\nconst f := fn() { let x := @a 1; };\n",
    b"scope main;\nconst f := fn(x: u8) { f((a: 3)); f((a: 3,)); };\n",
    b"scope main;\nconst f := fn() -> u8 { return 3;; };\n",
    b"scope main;\nconst f := fn(x: f.T) {};\n",
    b"scope main;\nconst g := fn(x: s32) -> s33 { return x; };\nconst h := fn() -> s32 { return g(3); };\n",
    b"scope main;\nconst S := struct { x: u0; };\nconst h := fn(s: S) {};\n",
    b"scope main;\nconst main := fn() { let x := @trace(\"a\") { 1 }; };\n",
    b"scope main;\nconst f := fn() -> u8 { return @trace(\"a\") { 0 }; };\n",
    b"scope main;\nconst f := fn() -> @must_use u8 { return 1; };\n",
    b"scope main;\nconst g: fn(x: u8) -> u8;\nconst g := fn(x: u8) -> u8 { return x; };\n",
    b"scope main;\nconst h := fn() -> s32;\nconst main := fn() {};\n",
    b"scope main;\nconst h := fn() -> s32;\nconst f := fn() -> s32 { return h(); };\n",
    b"scope main;\nconst h := fn(x) missing;\nconst main := fn() missing;\n",
    b"scope main;\n@c_import(.{ symbol = \"\" }) const abs: fn(x: s32) -> s32;\nconst h := fn() -> s32 { return abs(3); };\n",
    b"scope main;\n@c_import(.{ symbol = \"a\\0b\" }) const abs: fn(x: s32) -> s32;\nconst h := fn() -> s32 { return abs(3); };\n",
    b"scope main;\nconst io := scope \"std/io\";\nconst main := fn() { io.println(5); };\n",
    b"scope main;\nconst a: u8 = 3",
    b"scope main;\nconst a: u8 = 1;;\n",
    b"scope main;\nconst f := fn() { ; };\n",
    // The table of precedence groups waits for a later phase, though no declaration here holds an operator chain.
    b"scope main;\nconst meta := scope \"std/meta\";\nconst GROUPS := meta.precedence_groups(.{ .bridge = .{ lower_than = .{ .bit_and }, higher_than = .{ .add } } });\n",
    b"scope main;\nconst .{ meta } := scope \"std/meta\";\nconst GROUPS := meta.precedence_groups(.{});\n",
    // A chain that does not fold, and one in every place of a declaration that holds one, a body's function among them.
    b"scope main;\nconst f := fn(a: u32) -> u32 { return a*&a; };\n",
    b"scope main;\nconst (_ <+> _) := fn(left: u32, right: u32) -> u32 { return left; };\nconst f := fn(a: u32) -> u32 { return a <+> a <+> a; };\n",
    b"scope main;\n@precedence(.missing) const (_ <+> _) := fn(left: u32, right: u32) -> u32 { return left; };\nconst f := fn(a: u32) -> u32 { return a <+> a <+> a; };\n",
    b"scope main;\nconst f := fn(a: u32 = 1 + 2) -> u32 { return a; };\n",
    b"scope main;\nconst f := fn(a: u32)\nrequires a > 0\n{\n};\n",
    b"scope main;\nconst h: fn(a: u32 = 1 + 2) -> u32;\n",
    b"scope main;\nconst f := fn(a: u32) { while a < 3 limit 4 + 5 { } };\n",
    b"scope main;\nconst f := fn() -> u32 {\n    const LIMIT := 1 + 2;\n    const inner := fn(a: u32) -> u32 { return a + LIMIT; };\n    const plain := fn(a: u32) -> u32 { return a; };\n    return inner(plain(3));\n};\n",
];

#[test]
fn check_target_holds_on_edge_inputs() {
    for input in CHECK_INPUTS {
        fuzz::targets::check(input);
    }
}

#[test]
fn check_target_holds_over_every_prefix_of_hello() {
    let hello = RealFileSystem::new().read(Path::new(HELLO_PATH)).expect("hello reads");
    for end in 0..=hello.len() {
        fuzz::targets::check(&hello[..end]);
    }
}

/// Programs whose names stand in a body's own functions, are written through an alias or are bound by a scope pattern.
const QUERY_INPUTS: &[&[u8]] = &[
    b"scope main;\nconst helper := fn(x: u32) -> u32 { return x; };\nconst outer := fn(x: u32) -> u32 {\n    const LIMIT := 7;\n    const inner := fn(y: u32) -> u32 {\n        const deep := fn(z: u32) -> u32 { return helper(z); };\n        return deep(y) + LIMIT;\n    };\n    return helper(inner(x));\n};\n",
    b"scope main;\nconst Pair := struct { v: u32; };\nconst Q := Pair;\nconst Q.doubled := fn(q: Q) -> u32 { return q.v; };\nconst helper := fn(x: u32) -> u32 { return x; };\nconst again := helper;\nconst f := fn(p: Q) -> u32 {\n    const near := again;\n    let made := Q.{ v = near(p.v) };\n    return again(made.v) + Q.doubled(p);\n};\n",
    b"scope main;\nconst .{ println as say, print } := scope \"std/io\";\nconst main := fn() { say(\"a\"); print(\"b\"); };\n",
];

#[test]
fn query_target_holds_on_edge_inputs() {
    for input in CHECK_INPUTS.iter().chain(QUERY_INPUTS) {
        fuzz::targets::query(input);
    }
}

#[test]
fn query_target_holds_over_line_prefixes_of_hello() {
    let hello = RealFileSystem::new().read(Path::new(HELLO_PATH)).expect("hello reads");
    fuzz::targets::query(&hello);
    for (end, _) in hello.iter().enumerate().filter(|(_, byte)| **byte == b'\n') {
        fuzz::targets::query(&hello[..end]);
    }
}

/// Arrays, slices, ranges, generics and a walk, whose instances the target lowers as well.
const INDEXING_INPUT: &str = "scope main;
const meta := scope \"std/meta\";
const Pair := struct(T: type) { first: T; second: T; };
const sum := fn(values: Slice(*$T), pair: Pair(T)) -> T requires T: Integer {
    let mut total: T = pair.first;
    let mut walk := values.walk();
    loop limit none {
        switch walk.next() { case .some(value): { total = total + *value; }; case .none: { break; }; }
    }
    return total;
};
const main := fn() {
    let mut values: s32[2] = meta.storage_literal(s32[2], .{ items = meta.storage_literal(meta.storage(s32, 2), .{ 1, 2 }) });
    values[0] = values[1];
    let last := &mut values[1];
    let total := sum(values[0..1], Pair(s32).{ first = 1, second = 2 });
    let mut flags: b1[2] = meta.storage_literal(b1[2], .{ items = meta.storage_literal(meta.storage(b1, 2), .{ true, false }) });
    flags[1] = flags[0];
};
";

/// The program cut after each word, and each word taken out of it.
#[test]
fn check_target_holds_over_cut_and_gapped_indexing_programs() {
    let words: Vec<&str> = INDEXING_INPUT.split_inclusive(' ').collect();
    for index in 0..=words.len() {
        fuzz::targets::check(words[..index].concat().as_bytes());
        let mut gapped = words.clone();
        if index < gapped.len() {
            gapped.remove(index);
        }
        fuzz::targets::check(gapped.concat().as_bytes());
    }
}

/// The `.nl` files under `directory`, sorted, leaving out a project's generated `out/`.
fn nl_sources(files: &RealFileSystem, directory: &Path, found: &mut Vec<Vec<u8>>) {
    for path in files.read_dir(directory).unwrap_or_else(|error| panic!("{} lists: {error}", directory.display())) {
        if path.extension().is_some_and(|extension| extension == "nl") {
            found.push(files.read(&path).unwrap_or_else(|error| panic!("{} reads: {error}", path.display())));
        } else if path.file_name().is_some_and(|name| name != "out") && files.read_dir(&path).is_ok() {
            nl_sources(files, &path, found);
        }
    }
}

/// Small programs with what the ground's few files hold little of: word operators, prefix operators beside them,
/// pointers, literals, casts, marks, calls and constants.
const SMALL_PROGRAMS: &[&[u8]] = &[
    b"scope main;\nconst f := fn(p: *u32, q: *mut *mut u32) -> b8 { return not *p == 1 and a or not -b < ~c; };\n",
    b"scope main;\nconst f := fn(p: *mut u32) { let q := &mut *p; *q = *p + 1; g(q, &p.x, not *q); };\n",
    b"scope main;\nconst add := fn(a: u32, b: u32) -> u32 {\n    return a + b + 1;\n};\nconst two := add;\n",
    b"scope main;\nconst LIMIT := 7;\nconst wide := fn(x: u8) -> u64 { let y: u8 = LIMIT; return u64.(y) * u64.(x); };\n",
    b"scope main;\nconst S := struct { x: u32; p: *mut u8; };\nconst g := fn(s: *S) -> u32 { return s.x; };\n",
    b"scope main;\n@c_import(.{ symbol = \"abs\" })\nconst abs: fn(x: s32) -> s32;\nconst h := fn() -> s32 { return abs(-3); };\n",
    b"scope main;\nconst io := scope \"std/io\";\nconst main := fn() { io.println(\"hi\"); let mut n: s16 = -4; n = n - 1; };\n",
    b"scope main;\nconst f := fn(x: u8) -> @must_use u8 { @trace(\"f\") { f(x); } return @trace(\"a\") { x }; };\n",
];

/// Files whose imports set parameters: scopes whose arguments read each other, in a circle and without one, and a file
/// that imports itself under ever new arguments through a constant, a function, a type, its clause and a default. The
/// last names what a file of `std/` binds by a pattern over such an import.
const SCOPE_PROGRAMS: &[&[u8]] = &[
    b"scope main;\nconst a := scope \"parts\"(.{ count = 3 });\nconst c := scope \"parts\"(.{ count = a.total + 1 });\nconst main := fn() { let last := c.counted(); };\n",
    b"scope main;\nconst a := scope \"parts\"(.{ count = c.total });\nconst c := scope \"parts\"(.{ count = a.total });\n",
    b"scope main;\nconst a := scope \"parts\"(.{ count = c.counted() });\nconst c := scope \"parts\"(.{ wide = a.other });\n",
    b"scope main;\nconst a := scope \"parts\"(.{ count = b });\nconst b := c.total + 1;\nconst c := scope \"parts\"(.{ count = a.total });\n",
    b"scope main;\nconst main := fn() {\n    const a := scope \"parts\"(.{ count = c.total });\n    const c := scope \"parts\"(.{ count = a.total });\n    let unread := a.total;\n};\n",
    b"scope main(n: u64 = 1);\nconst s := scope \"main\"(.{ n = n + 1 });\npub const v: u64 = if n == 300 { 0 } else { s.v };\n",
    b"scope main(n: u64 = 1);\nconst s := scope \"main\"(.{ n = n + 1 });\npub const f := fn() -> u64 { return s.f(); };\n",
    b"scope main(n: u64 = 1);\nconst s := scope \"main\"(.{ n = n + 1 });\npub const T := struct { inner: ?*s.T; };\n",
    b"scope main(n: u64 = 1) requires s.v > 0;\nconst s := scope \"main\"(.{ n = n + 1 });\npub const v: u64 = n;\n",
    b"scope main(n: u64 = 1, m: u64 = s.v);\nconst s := scope \"main\"(.{ n = n + 1, m = 4 });\npub const v: u64 = n;\n",
    b"scope main(k: u64 = 5) requires mk() < 9;\nconst meta := scope \"std/meta\";\nconst s := scope \"main\"(.{ k = 3 });\npub const mk := fn() -> meta.Code { return quote { s.mk() }; };\n",
    b"scope main(k: u64 = 5) requires mk() < 9;\nconst meta := scope \"std/meta\";\nconst s := scope \"main\"(.{ k = 3 });\npub const v: u64 = k;\npub const mk := fn() -> meta.Code { return quote { s.v }; };\n",
    b"scope main(n: u64 = 2);\nconst .{ v as bound } := scope \"main\"(.{ n = if 0 == 1 { 0 } else { bound } });\npub const v: u64 = 0;\npub const f := fn() -> u64 { return bound; };\n",
    b"scope main;\nconst base := scope \"std/accounts/base\";\nconst read := base.Store;\nconst main := fn() { let query: ?*base.Query = .none; };\n",
    b"scope main(n: u64 = 2) requires f() < 9;\nconst .{ v as bound } := scope \"main\"(.{ n = n + 1 });\npub const w: u64 = bound;\npub const f := fn() -> u64 { return w; };\n",
    b"scope main(n: u64 = 2, k: u64 = 1, j: u64 = n);\nconst meta := scope \"std/meta\";\nconst s1 := scope \"main\"(.{ k = if bound == 1 { 4 } else { 2 } });\nconst .{ v as bound } := scope \"main\"(.{ j = j + 1 });\npub const v: u64 = s1.read();\npub const read := fn() -> meta.Code { return quote { 1 }; };\n",
];

/// The mutator's corpus: every source file the grammar holds to and the small programs.
fn mutation_corpus() -> Vec<Vec<u8>> {
    let files = RealFileSystem::new();
    let mut corpus = Vec::new();
    for directory in GRAMMAR_GROUND {
        nl_sources(&files, Path::new(directory), &mut corpus);
    }
    assert!(!corpus.is_empty(), "the ground holds source files");
    corpus.extend(SMALL_PROGRAMS.iter().map(|program| program.to_vec()));
    corpus
}

/// The corpus of a target that checks: the programs of `examples/` and the small ones, and of `std/` what they reach,
/// since the rest of the library waits for later phases and would lower nothing.
fn checked_corpus() -> Vec<Vec<u8>> {
    let mut programs = Vec::new();
    nl_sources(&RealFileSystem::new(), Path::new(EXAMPLES_DIRECTORY), &mut programs);
    assert!(!programs.is_empty(), "examples/ holds programs");
    programs.extend(SMALL_PROGRAMS.iter().map(|program| program.to_vec()));
    let sources: Vec<&[u8]> = programs.iter().map(Vec::as_slice).collect();
    let mut corpus: Vec<Vec<u8>> = std_reached(&sources).iter().map(|(_, text)| text.to_vec()).collect();
    corpus.append(&mut programs);
    corpus.extend(SCOPE_PROGRAMS.iter().map(|program| program.to_vec()));
    corpus
}

const MUTATED_SEED: Seed = Seed(0x6d75_7473);
const MUTATED_INPUT_NS_LIMIT: u64 = 10_000_000_000;
/// The mutations each target takes at `./ci full`, by what one input of it costs.
const MUTATED_LEX_INPUTS: u64 = 1_000_000;
const MUTATED_PARSE_INPUTS: u64 = 100_000;
const MUTATED_CHECK_INPUTS: u64 = 10_000;
const MUTATED_DIFFERENTIAL_INPUTS: u64 = 100_000;

/// Runs `target` over `inputs` mutations of `corpus` and fails on each finding, naming its input.
fn mutated_run(name: &str, target: fn(&[u8]), corpus: Vec<Vec<u8>>, inputs: u64) -> u64 {
    let platform = Platform::real();
    let inputs = ci_budget(inputs, platform.environment.as_ref());
    let run = MutationRun { seed: MUTATED_SEED, inputs, corpus, input_ns_limit: MUTATED_INPUT_NS_LIMIT };
    let report = mutation_run(target, &run, platform.clock.as_ref());
    assert_eq!(report.inputs, inputs);
    let findings: Vec<String> = report
        .findings
        .iter()
        .take(8)
        .map(|finding| format!("{}: {:?}", finding.message, String::from_utf8_lossy(&finding.input)))
        .collect();
    assert!(findings.is_empty(), "{} findings of the {name} target:\n{}", report.findings.len(), findings.join("\n"));
    inputs
}

#[test]
fn lex_target_holds_over_mutated_sources() {
    mutated_run("lex", fuzz::targets::lex, mutation_corpus(), MUTATED_LEX_INPUTS);
}

#[test]
fn parse_target_holds_over_mutated_sources() {
    mutated_run("parse", fuzz::targets::parse, mutation_corpus(), MUTATED_PARSE_INPUTS);
}

#[test]
fn parse_differential_target_holds_over_mutated_sources() {
    mutated_run(
        "parse_differential",
        fuzz::targets::parse_differential,
        mutation_corpus(),
        MUTATED_DIFFERENTIAL_INPUTS,
    );
}

/// Of `check`'s mutated inputs, one in this many at least lowers a function, so a run over inputs that all fail to
/// parse, or all wait for a later phase, fails, and so does one whose checker or lowering gave up on every body.
const CHECK_LOWERED_SHARE: u64 = 200;

#[test]
fn check_target_holds_over_scopes_that_read_each_other_under_arguments() {
    for program in SCOPE_PROGRAMS {
        fuzz::targets::check(program);
    }
}

#[test]
fn check_target_holds_over_mutated_sources() {
    static LOWERED: AtomicU64 = AtomicU64::new(0);
    let target = |bytes: &[u8]| {
        if fuzz::targets::check_reach_from(bytes, Database::function_input).lowered > 0 {
            LOWERED.fetch_add(1, Ordering::Relaxed);
        }
    };
    let inputs = mutated_run("check", target, checked_corpus(), MUTATED_CHECK_INPUTS);
    let lowered = LOWERED.load(Ordering::Relaxed);
    assert!(lowered * CHECK_LOWERED_SHARE >= inputs, "{lowered} of {inputs} inputs lower a function");
}

/// Of `check`'s generated programs, one in this many at least lowers a function.
const CHECK_GENERATED_LOWERED_SHARE: u64 = 2;

/// The structured half of `check`'s inputs: programs of P1a's core, valid by construction.
#[test]
fn check_target_holds_over_generated_programs() {
    let test =
        SeededTest { target: "fuzz", name: "targets::check_target_holds_over_generated_programs", seeds_full: 10_000 };
    let mut lowered: u64 = 0;
    seeded_run(&test, |seed| {
        let source = program_generate(seed, &GenerateOptions::STANDARD).source;
        let reach = catch_unwind(|| fuzz::targets::check_reach_from(&source, Database::function_input))
            .map_err(|_| format!("the target panics on:\n{}", String::from_utf8_lossy(&source)))?;
        if reach.declarations == 0 {
            return Err(format!("a generated program does not parse:\n{}", String::from_utf8_lossy(&source)));
        }
        lowered += u64::from(reach.lowered > 0);
        Ok(())
    });
    let programs = seeds_pick(&test, Platform::real().environment.as_ref()).len() as u64;
    // A replay runs its one seed, which may be a program that lowers nothing.
    if programs > 1 {
        assert!(lowered * CHECK_GENERATED_LOWERED_SHARE >= programs, "{lowered} of {programs} programs lower");
    }
}

/// A declaration that waits for a later phase leaves out itself alone: the one beside it is still judged and lowered,
/// and a struct is judged and lowers nothing.
#[test]
fn check_target_judges_what_stands_beside_a_later_phase() {
    let source = b"scope main;\nconst f := fn() {\n    let _ := 1;\n};\nconst g := fn() -> u8 { return 1; };\n\
        const S := struct { x: u8; };\n";
    let reach = fuzz::targets::check_reach_from(source, Database::function_input);
    assert_eq!((reach.declarations, reach.judged, reach.lowered), (3, 2, 1));
    assert_eq!(
        fuzz::targets::check_reach_from(
            b"scope main;\nconst f := fn() -> u8 { return 3;; };\n",
            Database::function_input
        )
        .declarations,
        0
    );
    let scope = b"scope main;\nconst s := scope { pub const T := struct { x: u8; }; };\nconst f := fn(x: s.T) {};\n";
    let reach = fuzz::targets::check_reach_from(scope, Database::function_input);
    assert_eq!((reach.declarations, reach.judged), (2, 0), "a scope literal is a scope, though not supported yet");
}

/// What uses a declaration in error in another file has no error of its own and no input; the other file reports it.
/// The functions of `std/math` ask for shapes that `language/core` lacks, an account's `id` gives `orm.Id` an argument
/// that it does not take, a checkpoint counts in a type that `std/c` lacks, `NONE` is a maximum that `u32` lacks and
/// `SubjectType` another name of nothing.
#[test]
fn check_target_takes_what_uses_a_declaration_in_error_in_another_file() {
    let uses = [
        ("math", "const keep := fn(first: f32, second: f32) -> f32 { return other.min(first, second); };"),
        ("db/connection", "const keep := fn(answer: other.CheckpointAnswer) {};"),
        (
            "db/connection",
            "const Held := struct { answer: other.CheckpointAnswer; };\nconst keep := fn(held: Held) {};",
        ),
        ("accounts/model", "const keep := fn(account: *other.Account) {};"),
        ("accounts/model", "const read := fn(account: *other.Account) { let id := account.id; };"),
        (
            "db/connection",
            "const meta := scope \"std/meta\";\n\
             const next := fn(first: *other.CheckpointAnswer) -> *other.CheckpointAnswer {\n\
             return meta.element(first, 1); };",
        ),
        ("db/connection", "const none := fn() { let answers := Slice(*other.CheckpointAnswer).{}; };"),
        ("geometry/spatial/search", "const read := fn() -> u32 { return other.NONE; };"),
        ("geometry/spatial/search", "const read := fn() { let none := other.NONE; };"),
        (
            "geometry/spatial/search",
            "const Held := struct { bytes: u8[other.NONE]; };\nconst keep := fn(held: Held) {};",
        ),
        ("permission/index", "const keep := fn(subject: other.SubjectType) {};"),
    ];
    for (scope, used) in uses {
        let source = format!("scope main;\nconst other := scope \"std/{scope}\";\n{used}\n");
        let reach = fuzz::targets::check_reach_from(source.as_bytes(), Database::function_input);
        let declarations = 1 + used.matches("const ").count() as u32;
        assert_eq!((reach.declarations, reach.judged), (declarations, declarations), "{used}");
    }
    for source in [&include_bytes!("../../lib/std/rect.nl")[..], include_bytes!("../../lib/std/geometry/tile.nl")] {
        fuzz::targets::check(source);
    }
}

/// An error in what a file imports excuses only what uses it: the input of a function beside it is still due.
#[test]
fn check_target_finds_a_planted_missing_input_beside_a_file_in_error() {
    let source = b"scope main;\nconst math := scope \"std/math\";\n\
        const near := fn(first: f32, second: f32) -> f32 { return math.min(first, second); };\n\
        const own := fn(value: u8) -> u8 { return value; };\n";
    assert_eq!(fuzz::targets::check_reach_from(source, Database::function_input).judged, 3);
    let planted = catch_unwind(|| fuzz::targets::check_reach_from(source, |_, _| None));
    let message = planted.expect_err("the function that uses nothing in error has no input");
    let message = message.downcast_ref::<String>().expect("the assertion's own message");
    assert_eq!(message, "`own` checked and has no input to lower: None");
}

/// A type past the largest size, R-330, has no layout, so a function over it has no input and none is due.
#[test]
fn check_target_takes_a_type_too_large() {
    let mut source = "scope main;\nconst T0 := struct { a: u64; };\n".to_owned();
    for index in 1..60 {
        let half = index - 1;
        source.push_str(&format!("const T{index} := struct {{ a: T{half}; b: T{half}; }};\n"));
    }
    source.push_str("const f := fn(value: T59) -> u8 { return 1; };\n");
    assert_eq!(fuzz::targets::check_reach_from(source.as_bytes(), Database::function_input).lowered, 0);
}

/// A declaration on a cycle that another one reports, R-198, has no error of its own and no input.
#[test]
fn check_target_takes_a_cycle_that_another_declaration_reports() {
    // The function without a body has a refused one, since its signature needs itself.
    fuzz::targets::check(
        b"scope main;\n@c_import const a_read: fn(list: *u8[size]) -> u64;\nconst LIST: u8[2] = .{ 1, 2 };\n\
          const size := a_read(&LIST);\n",
    );
    // `f` and `h` are both on the cycle and one of them reports it.
    fuzz::targets::check(
        b"scope main;\nconst h := fn() -> u64 {\n    let list: u8[N] = .{ 1, 2 };\n    return 2;\n};\n\
          const f := fn() -> u64 {\n    let list: u8[N] = .{ 1, 2 };\n    return h();\n};\nconst N: u64 = f();\n",
    );
}

/// A function that reads a constant without a value has no error of its own and no input, R-070.
#[test]
fn check_target_takes_a_function_that_reads_a_constant_without_a_value() {
    fuzz::targets::check(
        b"scope main;\nconst zero := fn() -> u64 {\n    return 0;\n};\nconst N: u64 = 1 / zero();\n\
          const g := fn() -> u64 {\n    return N;\n};\n",
    );
    fuzz::targets::check(
        b"scope main;\nconst f := fn() -> u64 {\n    let list: u8[N] = .{ 1, 2 };\n    return 2;\n};\n\
          const N: u64 = f();\nconst g := fn() -> u64 {\n    return N;\n};\n",
    );
    // The one that counts by the constant, and is no part of its cycle, has a body in error without a word.
    fuzz::targets::check(
        b"scope main;\nconst h := fn() -> u64 {\n    let list: u8[N] = .{ 1, 2 };\n    return 2;\n};\n\
          const N: u64 = 1 / zero();\nconst zero := fn() -> u64 {\n    return 0;\n};\n",
    );
    // An operand of `noreturn` waits for a later phase, and with it the constant that would run it.
    fuzz::targets::check(
        b"scope main;\nconst fail := fn() -> noreturn {\n    loop {}\n};\nconst f := fn() -> u64 {\n    \
          let v: f32x4 = .{ 0.0, 1.0, 0.0, 0.0 };\n    let never := v + fail();\n    return 2;\n};\n\
          const N: u64 = f();\nconst g := fn() -> u64 {\n    return N;\n};\n",
    );
    fuzz::targets::check(
        b"scope main;\nconst run := fn(step: fn() -> u64) -> u64 {\n    return step();\n};\n\
          const f := fn() -> u64 {\n    return run(fn() -> u64 {\n        let list: u8[N] = .{ 1, 2 };\n        \
          return 2;\n    });\n};\nconst N: u64 = f();\nconst g := fn() -> u64 {\n    return N;\n};\n",
    );
}

/// A function that checked and has no input to lower is a finding, and one that calls a function in error is none.
#[test]
fn check_target_finds_a_planted_missing_input() {
    let planted = |source: &'static [u8]| {
        catch_unwind(move || fuzz::targets::check_reach_from(source, |_, _| None)).map(|reach| reach.lowered)
    };
    assert!(planted(b"scope main;\nconst f := fn() -> u8 { return 1; };\n").is_err());
    let caller = b"scope main;\nconst g := fn() -> s33 { return 1; };\nconst f := fn() { g(); };\n";
    assert_eq!(planted(caller).ok(), Some(0));
    assert_eq!(planted(b"scope main;\nconst S := struct { x: u8; };\n").ok(), Some(0));
}

/// Under libFuzzer, whose panic hook aborts, `check`'s wrapper keeps the hook from a later phase's not supported yet
/// and from no other panic.
#[test]
fn a_later_phase_unwinds_past_the_hook_the_check_wrapper_finds() {
    static HOOKED: AtomicU64 = AtomicU64::new(0);
    let thread = std::thread::current().id();
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if std::thread::current().id() == thread {
            HOOKED.fetch_add(1, Ordering::Relaxed);
        } else {
            previous(info);
        }
    }));
    fuzz::targets::not_supported_unwinds();
    fuzz::targets::check(b"scope main;\nconst f := fn() {\n    loop {\n        break;\n    }\n};\n");
    assert_eq!(HOOKED.load(Ordering::Relaxed), 0, "the hook saw a later phase");
    assert!(catch_unwind(|| panic!("a finding")).is_err());
    assert_eq!(HOOKED.load(Ordering::Relaxed), 1, "the hook missed a finding");
}

#[test]
fn r007_parse_differential_accepts_alike_on_generated_and_mutated_source() {
    let test = SeededTest {
        target: "fuzz",
        name: "r007_parse_differential_accepts_alike_on_generated_and_mutated_source",
        seeds_full: 10_000,
    };
    seeded_run(&test, |seed| {
        fuzz::targets::parse_differential(&first_light_case(seed).source);
        Ok(())
    });
    let platform = Platform::real();
    let inputs = ci_budget(1_000_000, platform.environment.as_ref());
    let files = RealFileSystem::new();
    let mut corpus = Vec::new();
    for directory in GRAMMAR_GROUND {
        nl_sources(&files, Path::new(directory), &mut corpus);
    }
    corpus.extend((0..PARSE_DIFFERENTIAL_GENERATED_CORPUS).map(|seed| first_light_case(Seed(seed)).source));
    let run = MutationRun {
        seed: PARSE_DIFFERENTIAL_SEED,
        inputs,
        corpus,
        input_ns_limit: PARSE_DIFFERENTIAL_INPUT_NS_LIMIT,
    };
    let report = mutation_run(fuzz::targets::parse_differential, &run, platform.clock.as_ref());
    assert_eq!(report.inputs, inputs);
    let messages: Vec<&str> = report.findings.iter().map(|finding| finding.message.as_str()).collect();
    assert!(messages.is_empty(), "the hand parser and tree-sitter disagree: {messages:?}");
}

/// The `overload` input of `seed`: up to `OVERLOAD_INPUT_BYTES` seeded bytes.
fn overload_input(seed: Seed) -> Vec<u8> {
    let mut random = Random::from_seed(seed);
    let length = random.below(OVERLOAD_INPUT_BYTES + 1);
    (0..length).map(|_| random.next_u64().to_le_bytes()[0]).collect()
}

/// A two-pass resolver flipping one choice: the first call node's next candidate, a solution where it erred, an error
/// where it chose nothing.
fn choice_flip(resolution: Resolution) -> Resolution {
    match resolution {
        Resolution::Solution { mut choice } if !choice.is_empty() => {
            choice[0] = choice[0].wrapping_add(1);
            Resolution::Solution { choice }
        }
        Resolution::Solution { .. } => Resolution::Error,
        Resolution::Error => Resolution::Solution { choice: vec![0] },
    }
}

/// The target's agreed resolution over `input`, equal to the comparison's, and a flipped choice reported as a
/// disagreement.
fn overload_case(input: &[u8]) -> Result<Resolution, String> {
    let agreed = fuzz::targets::overload(input).two_pass;
    let compared = fuzz::targets::overload_compare(input, |resolution| resolution).map(|verdict| verdict.two_pass);
    if compared.as_ref() != Ok(&agreed) {
        return Err(format!("the target agreed on {agreed:?}, its comparison gave {compared:?}"));
    }
    if let Ok(flipped) = fuzz::targets::overload_compare(input, choice_flip) {
        return Err(format!("a flipped choice of {agreed:?} passed as {flipped:?}"));
    }
    Ok(agreed)
}

#[test]
fn r346_overload_brute_force_and_two_pass_agree_for_100k_seeds() {
    let test = SeededTest::new("fuzz", "r346_overload_brute_force_and_two_pass_agree_for_100k_seeds", 100_000);
    seeded_run(&test, |seed| overload_case(&overload_input(seed)).map(|_| ()));
}

#[test]
fn r346_overload_target_reaches_a_solution_and_an_error() {
    let mut solutions = 0;
    let mut errors = 0;
    for seed in 0..OVERLOAD_OUTCOME_SEEDS {
        match overload_case(&overload_input(Seed(seed))) {
            Ok(Resolution::Solution { .. }) => solutions += 1,
            Ok(Resolution::Error) => errors += 1,
            Err(message) => panic!("seed {seed}: {message}"),
        }
    }
    assert!(
        solutions > 0 && errors > 0,
        "{solutions} solutions and {errors} errors over {OVERLOAD_OUTCOME_SEEDS} seeds"
    );
}

#[test]
fn r346_overload_target_holds_on_edge_inputs() {
    let inputs: [&[u8]; 4] = [b"", &[0; 256], &[0xff; 256], b"scope main;\n"];
    for input in inputs {
        if let Err(message) = overload_case(input) {
            panic!("{input:?}: {message}");
        }
    }
}

/// Which shapes a run of the `overload` target generated: an agreed solution, an agreed error, an expression of
/// `OVERLOAD_NODES_MAX` nodes, a widening join, a literal class deciding a node and a conversion-tier pick.
#[derive(Default, PartialEq, Eq, Debug)]
struct Coverage {
    solution: bool,
    error: bool,
    nodes_max: bool,
    widening: bool,
    literal_class: bool,
    conversion_tier: bool,
}

impl Coverage {
    fn every() -> Self {
        Self {
            solution: true,
            error: true,
            nodes_max: true,
            widening: true,
            literal_class: true,
            conversion_tier: true,
        }
    }

    fn record(&mut self, verdict: &OverloadVerdict) {
        match verdict.two_pass {
            Resolution::Solution { .. } => self.solution = true,
            Resolution::Error => self.error = true,
        }
        self.nodes_max |= verdict.nodes == OVERLOAD_NODES_MAX;
        self.widening |= verdict.widening;
        self.literal_class |= verdict.literal_class;
        self.conversion_tier |= verdict.conversion_tier;
    }
}

#[test]
fn r346_brute_force_and_two_pass_resolvers_agree_for_100k_seeds() {
    let test = SeededTest::new("fuzz", "r346_brute_force_and_two_pass_resolvers_agree_for_100k_seeds", 100_000);
    let mut covered = Coverage::default();
    seeded_run(&test, |seed| {
        let mut random = Random::from_seed(seed);
        let bytes: Vec<u8> = (0..OVERLOAD_INPUT_BYTES).map(|_| random.next_u64().to_le_bytes()[0]).collect();
        let verdict = fuzz::targets::overload(&bytes);
        if verdict.brute_force != verdict.two_pass {
            return Err(format!(
                "the brute force gives {:?}, the two-pass resolver {:?}",
                verdict.brute_force, verdict.two_pass
            ));
        }
        if !(1..=OVERLOAD_NODES_MAX).contains(&verdict.nodes) {
            return Err(format!("an expression of {} nodes, outside 1 to {OVERLOAD_NODES_MAX}", verdict.nodes));
        }
        covered.record(&verdict);
        Ok(())
    });
    let all = seeds_pick(&test, Platform::real().environment.as_ref()).len() as u64 == test.seeds_full;
    if all {
        assert_eq!(covered, Coverage::every(), "the run generates every shape the brute force covers");
    }
}

/// The input of one seed: up to `SEEDED_INPUT_LENGTH_MAX` bytes from the seed's stream.
fn seeded_input(seed: Seed) -> Vec<u8> {
    let mut random = Random::from_seed(seed);
    let length = random.below(SEEDED_INPUT_LENGTH_MAX + 1);
    (0..length).map(|_| random.next_u64().to_le_bytes()[0]).collect()
}

/// Seeds a planted bug must be found within, a tenth of the gate's budget.
const PLANTED_SEED_BUDGET: u64 = 1000;

/// A comparison of `bytes` with `plant` put into the side it checks: the count it compared, or how the sides differ.
type Compare = fn(&[u8], Option<Plant>) -> Result<u64, String>;

/// Runs `compare` over the gate's seeds, unplanted: each seed compares at least one item and finds no difference.
fn compared_run(name: &'static str, compare: Compare) {
    let test = SeededTest { target: "fuzz", name, seeds_full: 10_000 };
    seeded_run(&test, |seed| match compare(&seeded_input(seed), None)? {
        0 => Err("compared nothing".to_owned()),
        _ => Ok(()),
    });
}

/// The first seed below `PLANTED_SEED_BUDGET` whose comparison with `plant` reports a difference while the same
/// input without it compares clean, so the plant alone is what the target found.
fn planted_found(compare: Compare, plant: Plant) -> Option<u64> {
    (0..PLANTED_SEED_BUDGET).find(|&seed| {
        let input = seeded_input(Seed(seed));
        compare(&input, Some(plant)).is_err() && matches!(compare(&input, None), Ok(count) if count > 0)
    })
}

#[test]
fn r269_fold_target_equals_precedence_climbing_for_10k_seeds() {
    compared_run("r269_fold_target_equals_precedence_climbing_for_10k_seeds", fuzz::targets::fold_compare);
}

#[test]
fn r269_fold_target_finds_a_planted_associativity_flip() {
    let found = planted_found(fuzz::targets::fold_compare, Plant::FoldAssociativityFlipped);
    assert!(found.is_some(), "a fold reading associativity reversed is found within {PLANTED_SEED_BUDGET} seeds");
}

#[test]
fn r269_fold_target_finds_a_planted_dropped_group_edge() {
    let found = planted_found(fuzz::targets::fold_compare, Plant::FoldGroupEdgeDropped);
    assert!(found.is_some(), "a fold dropping a group edge is found within {PLANTED_SEED_BUDGET} seeds");
}

#[test]
fn r271_hygiene_target_alpha_equivalent_under_caller_renames_for_10k_seeds() {
    compared_run(
        "r271_hygiene_target_alpha_equivalent_under_caller_renames_for_10k_seeds",
        fuzz::targets::hygiene_compare,
    );
}

#[test]
fn r271_hygiene_target_finds_a_planted_capture_of_a_caller_name() {
    let found = planted_found(fuzz::targets::hygiene_compare, Plant::HygieneCallerCaptures);
    assert!(found.is_some(), "a resolver capturing a caller's name is found within {PLANTED_SEED_BUDGET} seeds");
}

/// The planted lowering bugs' program: a `defer` in a loop body left by `continue` and by its end, so its scope has
/// cleanup edges, checked `add`s, and blocks a branch joins.
const PLANTED_SOURCE: &[u8] = b"scope planted;

const record := fn(digits: *mut u64, digit: u64) {
    *digits = *digits * 10 + digit;
};

const result := fn() -> u64 {
    let mut digits: u64 = 0;
    let count: u64 = 3;
    for index in 0..count {
        defer record(&mut digits, 1);
        if index == 1 {
            continue;
        }
        record(&mut digits, index + 2);
    }
    return digits + 1;
};
";

#[test]
fn r347_planted_lowering_bugs_are_caught_by_the_verifier_before_the_differential() {
    use backend::ir::opcode::Opcode;
    use fuzz::executors::LoweringBug;
    use fuzz::targets::{DifferentialFinding, interpret_source};

    assert_eq!(interpret_source(PLANTED_SOURCE, None), Ok(()), "the program unplanted passes the differential");
    // Each bug with the word of R-347's check its rule names, and the opcode of the instruction it names, if one.
    let bugs = [
        (LoweringBug::CleanupEdgeDropped, "cleanup edge", None),
        (LoweringBug::AddMistyped, "type", Some(Opcode::Add)),
        (LoweringBug::TerminatorDropped, "terminator", None),
        (LoweringBug::InstructionUsesItself, "domina", None),
        (LoweringBug::BlockArgumentMismatched, "block argument", None),
    ];
    for (bug, word, opcode) in bugs {
        match interpret_source(PLANTED_SOURCE, Some(bug)) {
            Err(DifferentialFinding::Verifier(error)) => {
                assert_eq!(error.function, "planted.result", "{bug:?}: the error names the planted function: {error}");
                assert!(error.rule.contains(word), "{bug:?}: the rule names `{word}`: {error}");
                if let Some(opcode) = opcode {
                    assert_eq!(error.instruction.map(|(_, named)| named), Some(opcode), "{bug:?}: {error}");
                }
            }
            other => panic!("{bug:?} is caught by the IR verifier before the differential runs, got {other:?}"),
        }
    }
}

#[test]
fn r347_verifier_catches_a_planted_bug_on_the_generator_target_before_codegen() {
    use backend::codegen_llvm::CodegenError;
    use fuzz::executors::LoweringBug;
    use fuzz::targets::{codegen, codegen_planted};

    for seed in 0..16u64 {
        // The generator's seed, then one function, as the `codegen` target reads its input.
        let mut input = seed.to_le_bytes().to_vec();
        input.push(0);
        codegen(&input);
        match codegen_planted(&input, LoweringBug::TerminatorDropped) {
            Err(CodegenError::Invalid(error)) => {
                assert_eq!(error.module, "generated", "seed {seed}: {error}");
                assert_eq!(error.function, "generated.f0", "seed {seed}: the planted function: {error}");
                assert!(error.rule.contains("terminator"), "seed {seed}: the rule names `terminator`: {error}");
            }
            other => panic!("seed {seed}: the IR verifier rejects the planted module before LLVM, got {other:?}"),
        }
    }
}

/// Seeded inputs of up to `INPUT_LENGTH_MAX` bytes through a fuzz target, each failure naming its input.
fn target_seeded(test: &SeededTest, target: fn(&[u8])) {
    seeded_run(test, |seed| {
        let mut random = Random::from_seed(seed);
        let length = random.below(INPUT_LENGTH_MAX + 1);
        let bytes: Vec<u8> = (0..length).map(|_| random.next_u64().to_le_bytes()[0]).collect();
        catch_unwind(|| target(&bytes)).map_err(|_| format!("input {bytes:?}"))
    });
}

#[test]
fn r290_constant_serializer_round_trips_byte_equal_across_thread_counts() {
    let test = SeededTest {
        target: "fuzz",
        name: "targets::r290_constant_serializer_round_trips_byte_equal_across_thread_counts",
        seeds_full: 10_000,
    };
    target_seeded(&test, fuzz::targets::serialize_constant);
}

#[test]
fn r289_canonical_encoding_target_holds_on_seeded_inputs() {
    let test = SeededTest {
        target: "fuzz",
        name: "targets::r289_canonical_encoding_target_holds_on_seeded_inputs",
        seeds_full: 10_000,
    };
    target_seeded(&test, fuzz::targets::canonical_encoding);
}

/// The longest input a seed of the memo identity test draws.
const MEMO_INPUT_LENGTH_MAX: u64 = 256;

#[test]
fn r071_memo_on_off_and_evicted_give_equal_identities_constants_and_diagnostics() {
    let test = SeededTest::new(
        "fuzz",
        "targets::r071_memo_on_off_and_evicted_give_equal_identities_constants_and_diagnostics",
        10_000,
    );
    seeded_run(&test, |seed| {
        let mut random = Random::from_seed(seed);
        let length = random.below(MEMO_INPUT_LENGTH_MAX + 1);
        let bytes: Vec<u8> = (0..length).map(|_| random.next_u64().to_le_bytes()[0]).collect();
        catch_unwind(|| fuzz::targets::memo_identity(&bytes)).map_err(|_| format!("input {bytes:?}"))
    });
}

/// The input of a seeded target run: the seed's 8 bytes, little endian, as the generator's seed, then
/// `SEEDED_INPUT_TAIL` bytes drawn from it for the target's own choices.
const SEEDED_INPUT_TAIL: usize = 24;

fn seeded_target_input(seed: Seed) -> Vec<u8> {
    let mut random = Random::from_seed(seed);
    let mut input = seed.0.to_le_bytes().to_vec();
    input.extend((0..SEEDED_INPUT_TAIL).map(|_| random.next_u64() as u8));
    input
}

/// Runs `target` over the inputs of `test`'s seeds; a target's panic fails the seed with its replay line.
fn target_seeded_input(test: &SeededTest, target: fn(&[u8])) {
    seeded_run(test, |seed| {
        target(&seeded_target_input(seed));
        Ok(())
    });
}

/// Native and interpreted macros and hot ordinary compile time functions return the same tree and value over
/// generated inputs and random helper edits, R-274, R-345.
#[test]
fn r274_macro_native_equals_the_interpreter_under_helper_edits() {
    let test = SeededTest::new("fuzz", "targets::r274_macro_native_equals_the_interpreter_under_helper_edits", 1_000);
    target_seeded_input(&test, fuzz::targets::macro_native);
}

/// The return-type `overload` input of `seed`: `RETURN_TYPE_INPUT_BYTES` seeded bytes.
fn return_type_input(seed: Seed) -> Vec<u8> {
    let mut random = Random::from_seed(seed);
    (0..RETURN_TYPE_INPUT_BYTES).map(|_| random.next_u64().to_le_bytes()[0]).collect()
}

/// A two-pass resolver flipping one choice: the first call node's next candidate, a solution where it erred, an error
/// where it chose nothing.
fn return_type_choice_flip(resolution: Resolution) -> Resolution {
    match resolution {
        Resolution::Solution { mut choice } if !choice.is_empty() => {
            choice[0] = choice[0].wrapping_add(1);
            Resolution::Solution { choice }
        }
        Resolution::Solution { .. } => Resolution::Error,
        Resolution::Error => Resolution::Solution { choice: vec![0] },
    }
}

/// Which shapes a run of the return-type half generated: an agreed solution, an agreed error, an expression of
/// `RETURN_TYPE_NODES_MAX` nodes, candidates differing only in their return type, an expected-type hole deciding a
/// node and a hole without an expected type.
#[derive(Default, PartialEq, Eq, Debug)]
struct ReturnTypeCoverage {
    solution: bool,
    error: bool,
    nodes_max: bool,
    return_type_only: bool,
    expected_type_hole: bool,
    hole_missing: bool,
}

impl ReturnTypeCoverage {
    fn every() -> Self {
        Self {
            solution: true,
            error: true,
            nodes_max: true,
            return_type_only: true,
            expected_type_hole: true,
            hole_missing: true,
        }
    }

    fn record(&mut self, verdict: &OverloadVerdict) {
        match verdict.two_pass {
            Resolution::Solution { .. } => self.solution = true,
            Resolution::Error => self.error = true,
        }
        self.nodes_max |= verdict.nodes == RETURN_TYPE_NODES_MAX;
        self.return_type_only |= verdict.return_type_only;
        self.expected_type_hole |= verdict.expected_type_hole;
        self.hole_missing |= verdict.hole_missing;
    }
}

#[test]
fn r282_return_type_overloads_brute_force_and_two_pass_agree_for_100k_seeds() {
    let test =
        SeededTest::new("fuzz", "r282_return_type_overloads_brute_force_and_two_pass_agree_for_100k_seeds", 100_000);
    let mut covered = ReturnTypeCoverage::default();
    seeded_run(&test, |seed| {
        let verdict = fuzz::targets::overload(&return_type_input(seed));
        if verdict.brute_force != verdict.two_pass {
            return Err(format!(
                "the brute force gives {:?}, the two-pass resolver {:?}",
                verdict.brute_force, verdict.two_pass
            ));
        }
        if !(1..=RETURN_TYPE_NODES_MAX).contains(&verdict.nodes) {
            return Err(format!("an expression of {} nodes, outside 1 to {RETURN_TYPE_NODES_MAX}", verdict.nodes));
        }
        covered.record(&verdict);
        Ok(())
    });
    assert_eq!(covered, ReturnTypeCoverage::every(), "the seeds reach every shape of return-type overloading");
}

#[test]
fn r186_overload_target_reports_a_flipped_return_type_choice() {
    for seed in 0..RETURN_TYPE_FLIP_SEEDS {
        let input = return_type_input(Seed(seed));
        let agreed = fuzz::targets::overload_compare(&input, |resolution| resolution)
            .unwrap_or_else(|disagreement| panic!("seed {seed}: {disagreement}"));
        assert_eq!(agreed, fuzz::targets::overload(&input), "seed {seed}: the target is its comparison");
        let flipped = fuzz::targets::overload_compare(&input, return_type_choice_flip);
        assert!(flipped.is_err(), "seed {seed}: a flipped choice of {:?} passed as {flipped:?}", agreed.two_pass);
    }
}

/// The `fuzz-smoke` finding of the `check` target: `language/core.nl` itself as the checked root, which reaches a later
/// phase's not supported yet, the one panic the target lets pass.
#[test]
fn check_target_takes_std_core_as_its_root() {
    let core = RealFileSystem::new().read(Path::new("lib/language/core.nl")).expect("language/core.nl reads");
    fuzz::targets::check(&core);
}

/// Programs of calls and of functions declared in bodies, which the mutations break at every piece.
const CALL_SOURCES: &[&str] = &[
    "scope main;\nconst f := fn(value: u32, text: String) -> String {\n    const g := fn(value: u32) -> u32 {\n        \
     const LIMIT: u32 = 2;\n        return h(value + LIMIT);\n    };\n    const h := fn(value: u32) -> u32 {\n        \
     return g(value);\n    };\n    return f(g(value), text);\n};\n",
    "scope main;\nconst E := struct {};\nconst P := struct { left: E; right: u8; };\nconst f := fn(a: E, p: P) -> P {\n    \
     { const g := fn(p: P) -> E { return p.left; }; let e := g(p); }\n    return f(p.left, p);\n};\n",
    "scope main;\n@c_import const exit: fn(status: s32) -> noreturn;\nconst f := fn() -> noreturn {\n    (exit)(1);\n};\n\
     const main := fn() { f(); };\n",
];

/// Programs of `switch`, loops, labelled blocks and guards, as statements and as values.
const CONTROL_SOURCES: &[&str] = &[
    "scope main;\nconst P := struct { left: u32; right: u8; };\nconst U := union { one: u32; pair: P; none; };\n\
     const f := fn(u: U, flag: b8) -> u32 {\n    return switch u {\n        \
     case .one(n) if n > 3 and let .pair(p) := u and p.right == 2: { p.left };\n        case .one(n): { n };\n        \
     case .pair(p): { block:b { switch flag { case true: { break b p.left; }; case false: {}; } 1 } };\n        \
     case .none: { return 0; };\n    };\n};\n",
    "scope main;\nconst f := fn(count: u8) -> s32 {\n    let mut total: s32 = 0;\n    loop:rows limit iterations count {\n        \
     total = total + 1;\n        loop {\n            switch total {\n                case 1, -2: { continue rows; };\n                \
     case n if n > 9: { break rows; };\n                case _: { break; };\n            }\n        }\n    }\n    return total;\n};\n",
    "scope main;\nconst P := struct { left: u32; right: u8; };\nconst f := fn(flag: b8) -> P {\n    \
     let p: P = switch flag { case true: { .{ left = 1, right = 2 } }; case _: { return .{ left = 0, right = 0 }; }; };\n    \
     block:early { switch flag { case true: { break early; }; case false: { loop limit none {} }; } }\n    return p;\n};\n",
    // Values where a pattern, a bound and a jump's value stand, which the checker reads another way than a place's.
    "scope main;\nconst P := struct { at: *u8; to: *mut u8; byte: u8; };\nconst same := fn(at: *u8) -> *u8 { return at; };\n\
     const f := fn(p: P, v: u8, at: *u8) -> u8 {\n    switch v { case (at): { return 1; }; case _: {}; }\n    \
     switch v { case p.at: { return 1; }; case p.byte: {}; case (same(at)): {}; case _ if let (at) := v: {}; case _: {}; }\n    \
     return switch v { case (p.to): { 5 }; case _ if let -1 := v: { 6 }; case _: { 7 }; };\n};\n",
    "scope main;\n@c_import const exit: fn(status: s32) -> noreturn;\nconst same := fn(x: u64) -> u64 { return x; };\n\
     const f := fn(flag: b8) -> u64 {\n    loop limit iterations ({ 3 }) { break; }\n    \
     loop limit iterations (switch flag { case true: { 3 }; case false: { 4 }; }) { break; }\n    \
     let x: u64 = loop:a { break a 4; };\n    let y: u64 = block:a { break a same(exit(1)); };\n};\n",
];
/// Programs of literals, writes, addresses, pointer reads and `meta.element`, values without bytes among them.
const PLACE_SOURCES: &[&str] = &[
    "scope main;\nconst E := struct {};\nconst P := struct { left: u32; none: E; right: u8; };\n\
     const L := struct { first: P; next: *mut P; };\nconst U := union { one: u32; line: L; none; empty: E; };\n\
     const f := fn(line: *mut L, u: U) -> u32 {\n    let mut copy: L = line;\n    copy.first = .{ right = 1, none = .{}, left = 2 };\n    \
     line.next.left = copy.first.left;\n    let inner := &mut line.first;\n    *inner = P.{ left = 3, none = .{}, right = 4 };\n    \
     let mut v: U = .line(copy);\n    v = .one(inner.left);\n    v = .empty(.{});\n    v = .none;\n    return line.first.left;\n};\n",
    "scope main;\nconst meta := scope \"std/meta\";\nconst LIMIT: u32 = 3;\nconst P := struct { left: u32; right: u8; };\n\
     const f := fn(p: *P, w: *mut P) -> u32 {\n    let bound := &LIMIT;\n    let both: **P = &p;\n    let held: *P = *both;\n    \
     meta.element(w, 1).left = held.left + bound;\n    let read: u32 = *&LIMIT;\n    let right := &mut meta.element(w, 0).right;\n    \
     *right = 5;\n    let whole: P = meta.element(p, 0);\n    return whole.left + *bound;\n};\n",
    // Places reached through a call that never returns, with values the place would have typed.
    "scope main;\nconst meta := scope \"std/meta\";\nconst P := struct { x: u32; };\n@c_import const stop: fn() -> noreturn;\n\
     const f := fn() {\n    *stop() = 1;\n};\nconst g := fn() {\n    stop().x = 2;\n};\nconst h := fn() {\n    \
     meta.element(stop(), 1).x = 3;\n};\nconst i := fn() {\n    stop() = P.{ x = 4 };\n};\n",
];
/// Operators without an operand, one mistake a program, so none hides behind another's diagnostic.
const PLACE_ERROR_SOURCES: &[&str] = &[
    "scope main;\nconst f := fn(a: u32) {\n    let mut b: u32 = a + &;\n};\n",
    "scope main;\nconst f := fn(a: u32) {\n    let mut b: u32 = a;\n    b = *;\n};\n",
    "scope main;\nconst f := fn(a: u32) {\n    let mut b: u32 = a;\n    b = a +;\n};\n",
    "scope main;\nconst f := fn(a: u32) {\n    = a;\n};\n",
    "scope main;\nconst P := struct { x: u32; };\nconst f := fn() {\n    let p: P = .{ x = & };\n};\n",
];
const CHECK_MUTATIONS: u64 = 2_000;

/// Programs of values: floats and their conversions, list literals, vectors and matrices, deferred statements, and
/// the zero, default and bytes of a type.
const VALUE_SOURCES: &[&str] = &[
    "scope main;\nconst LIMIT: f32 = 0.5;\nconst f := fn(a: f64, b: f32) -> f64 {\n    let mut sum: f64 = b;\n    \
     sum += a * 2.5 / -b;\n    if sum < a or sum != sum { return -0.0; }\n    \
     return if b >= LIMIT { sum } else { f64.(b) };\n};\n",
    "scope main;\nconst P := struct { x: u32 = 3; y: f32; };\nconst f := fn(at: u64, k: f32) -> f32 {\n    \
     let list: f32[3] = .{ 1, k, 2.5 };\n    let nested: P[2] = .{ .{ y = k }, .{ x = 1, y = 2 } };\n    \
     let empty: u32[4] = .{};\n    let name: String = .{};\n    let held: ?u32 = .{};\n    \
     return list[at] + nested[1].y;\n};\n",
    "scope main;\nconst f := fn(v: f32x4, p: f32x2, m: f32x3x3, s: s32x4, k: f32, at: u64) -> f32 {\n    \
     let mut w: f32x4 = .{ p, k, 1 };\n    w.zw = p.yx;\n    w[at] = v.x;\n    let turned := (m * 2 + m) * v.xyz;\n    \
     let same := v == w and s + 1 != s;\n    let columns: f32x2x2 = .{ p, .{ 1, k } };\n    \
     return if same { turned.z } else { columns[1].y - w.wzyx.x };\n};\n",
    "scope main;\nconst note := fn(log: *mut u64, value: u64) { *log = *log + value; };\n\
     const f := fn(log: *mut u64, n: u64) -> ?u64 {\n    defer note(log, 1);\n    defer(.error) note(log, 2);\n    \
     defer(.success) { note(log, 3); }\n    loop:outer {\n        defer note(log, n);\n        \
     if n > 3 { break outer; }\n        if n == 2 { return .none; }\n        continue;\n    }\n    return .some(n);\n};\n",
    "scope main;\nconst meta := scope \"std/meta\";\nconst P := struct { x: u32 = 3; y: f32 = 1; };\n\
     const f := fn(at: u64) -> u8 {\n    let mut value: P = meta.zero(P);\n    let bytes := meta.bytes_mut(&mut value);\n    \
     bytes[at] = 1;\n    let list := meta.default(P[4]);\n    let absent := meta.default(?P);\n    \
     let size := meta.size_of(P) + meta.align_of(f32x4);\n    return meta.bytes(&list)[size];\n};\n",
    "scope main;\nconst HOUR := 60 * 60;\nconst RATIO: f32 = 0.1 + 0.2 * -1;\nconst double := fn(n: u32) -> u32 { return n * 2; };\n\
     const SHIFT: u32 = double(HOUR) - 1;\nconst P := struct { x: u32 = double(4); list: Slice(*u32) = .{ 1, 2 }; };\n\
     const TABLE: P[2] = .{ .{}, .{ x = SHIFT } };\nconst SECOND: *P = &TABLE[1];\n\
     const f := fn(at: u64) -> u32 {\n    const STEP: u32 = TABLE[1].x;\n    let values: Slice(*u32) = .{ STEP, HOUR };\n    \
     return *values.start + TABLE[at].x + SECOND.x;\n};\n",
];

/// Programs of names: imports, scope patterns, aliases, members of types, cycles through two files and shadowing.
const NAME_SOURCES: &[&str] = &[
    "scope main;\nconst .{ Side, area as measure } := scope \"parts\";\nconst parts := scope \"parts\";\n\
     pub const back := parts.back;\nconst f := fn(side: Side) -> u32 { return measure(side) + parts.Side.LIMIT; };\n",
    "scope main;\nconst .{ io = .{ print } } := scope \"std\";\nconst A := struct { b: *B; };\nconst B := A;\n\
     const A.ONE := TWO;\nconst TWO: u8 = A.ONE;\npub const back := 3;\nconst g := fn() { print(\"a\"); };\n",
    "scope main;\npub const back: u8 = LIMIT;\nconst LIMIT := 7;\nconst f := fn(value: u8) -> u8 {\n    \
     const LOW := back;\n    let value := LOW;\n    { let value := value; }\n    return value;\n};\n",
];

#[test]
fn check_target_holds_over_mutated_names_of_two_files() {
    check_mutations(Seed(0x6e61_6d65), NAME_SOURCES);
}

/// The check target takes `sources` and seeded mutations of them without a panic.
fn check_mutations(seed: Seed, sources: &[&str]) {
    let run = MutationRun {
        seed,
        inputs: CHECK_MUTATIONS,
        corpus: sources.iter().map(|source| source.as_bytes().to_vec()).collect(),
        input_ns_limit: INCREMENTAL_INPUT_NS_LIMIT,
    };
    for source in sources {
        fuzz::targets::check(source.as_bytes());
    }
    let report = mutation_run(fuzz::targets::check, &run, Platform::real().clock.as_ref());
    let found: Vec<(String, &str)> = (report.findings.iter())
        .map(|finding| (String::from_utf8_lossy(&finding.input).into_owned(), finding.message.as_str()))
        .collect();
    assert!(found.is_empty(), "the check target panicked: {found:?}");
}

/// A source in error reaches neither the checker's own checks nor the lowering, and the target says nothing of it.
#[test]
fn check_sources_are_programs_that_check() {
    for source in [CALL_SOURCES, PLACE_SOURCES].concat() {
        let platform = platform_with_std(Seed(0));
        let path = "/project/main.nl";
        platform.files.write(Path::new(path), source.as_bytes()).expect("the simulated file system writes");
        assert_eq!(cli::run(&["check", path].map(str::to_owned), &platform), 0, "{source}");
    }
}

#[test]
fn check_target_holds_over_mutated_calls_and_body_functions() {
    check_mutations(Seed(0x6361_6c6c), CALL_SOURCES);
}

#[test]
fn check_target_holds_over_mutated_places() {
    check_mutations(Seed(0x706c_6163), &[PLACE_SOURCES, PLACE_ERROR_SOURCES].concat());
}

#[test]
fn check_target_holds_over_mutated_values() {
    check_mutations(Seed(0x7661_6c75), VALUE_SOURCES);
}

#[test]
fn check_target_holds_over_mutated_control_flow() {
    check_mutations(Seed(0x666c_6f77), CONTROL_SOURCES);
}

/// Each input runs two sessions over `std/`.
const LANGUAGE_SERVER_MUTATIONS: u64 = 500;
const LANGUAGE_SERVER_INPUT_NS_LIMIT: u64 = 60_000_000_000;
const LANGUAGE_SERVER_EDITS: &[(&str, &str)] = &[
    ("", ""),
    ("", "scope main;\n"),
    ("scope main;\nconst f := fn() -> u8 { return 1; };\n", "scope main;\nconst f := fn() -> u8 { return true; };\n"),
    ("// \u{e4}\u{1d11e}\nscope main;\n", "// \u{e4}x\u{1d11e}\nscope main;\n"),
    ("scope main;\r\nconst x := 1;\r\n", "scope main;\r\n\r\nconst x := 1;\r\n"),
    ("scope main;\rconst x := 1;\r", "scope main;\nconst x := 1;\r"),
    ("scope main;\nconst x := 1\n", "scope main;\nconst x := 1;\n"),
    ("scope main;\nconst io := scope \"std/io\";\n", "scope main;\nconst io := scope \"std/oi\";\n"),
    ("scope main;\nconst all := scope \"std\";\n", "scope main;\nconst all := scope \"a.b/c\";\n"),
    ("scope main;\nconst S := struct { a: u8; };\n", "scope main;\nconst S := enum { a; };\n"),
];

#[test]
fn language_server_target_holds_on_edge_edits() {
    fuzz::targets::language_server(b"");
    for (before, after) in LANGUAGE_SERVER_EDITS {
        fuzz::targets::language_server_edits(&[before, after, before], Seed(0));
    }
}

#[test]
fn language_server_target_holds_over_mutated_sources() {
    let hello = RealFileSystem::new().read(Path::new(HELLO_PATH)).expect("hello reads");
    let edits = LANGUAGE_SERVER_EDITS.iter();
    let mut corpus: Vec<Vec<u8>> =
        edits.filter_map(|(before, after)| incremental_input(before.as_bytes(), after.as_bytes())).collect();
    corpus.extend(incremental_input(&hello, &hello[..hello.len() / 2]));
    let run = MutationRun {
        seed: Seed(0x6c73_7000),
        inputs: LANGUAGE_SERVER_MUTATIONS,
        corpus,
        input_ns_limit: LANGUAGE_SERVER_INPUT_NS_LIMIT,
    };
    let report = mutation_run(fuzz::targets::language_server, &run, Platform::real().clock.as_ref());
    let messages: Vec<&str> = report.findings.iter().map(|finding| finding.message.as_str()).collect();
    assert!(messages.is_empty(), "the language_server target panicked: {messages:?}");
}

const MEMORY_MUTATIONS: u64 = 2_000;
const MEMORY_INPUT_NS_LIMIT: u64 = 10_000_000_000;

/// Steps in and out of nested scopes, growth of an outer column among them, answers kept, cloned and dropped.
const MEMORY_INPUTS: &[&[u8]] = &[
    b"",
    &[1, 0, 200, 3, 3, 1, 1, 255, 3, 0, 255, 3, 8, 0, 9, 0, 1, 90, 3, 8, 0, 4, 0],
    &[0, 4, 3, 0, 20, 1, 0, 4, 255, 3, 255, 3, 1, 5, 0, 6, 1, 4, 0, 0, 0, 0, 2, 6, 0, 6, 0],
    &[2, 7, 255, 3, 7, 255, 3, 7, 1, 0, 4, 0, 0, 9, 0, 0, 8, 0, 255, 3, 2, 17, 0, 0, 1, 0],
];

#[test]
fn memory_target_holds_over_mutated_steps() {
    MEMORY_INPUTS.iter().for_each(|input| fuzz::targets::memory(input));
    let mut random = Random::from_seed(Seed(0x6d65_6d6f));
    let mut corpus: Vec<Vec<u8>> = MEMORY_INPUTS.iter().map(|input| input.to_vec()).collect();
    corpus.extend((0..32).map(|_| {
        let bytes = (0..INPUT_LENGTH_MAX).map(|_| random.next_u64().to_le_bytes()[0]);
        bytes.collect::<Vec<u8>>()
    }));
    let run = MutationRun {
        seed: Seed(0x6d65_6d30),
        inputs: MEMORY_MUTATIONS,
        corpus,
        input_ns_limit: MEMORY_INPUT_NS_LIMIT,
    };
    let report = mutation_run(fuzz::targets::memory, &run, Platform::real().clock.as_ref());
    let messages: Vec<&str> = report.findings.iter().map(|finding| finding.message.as_str()).collect();
    assert!(messages.is_empty(), "the memory target panicked: {messages:?}");
}
