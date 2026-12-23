//! The fuzz targets of `crates/fuzz/src/targets.rs`, each over inputs at the edges of its property.

use std::panic::catch_unwind;
use std::path::Path;

use super::oracle::platform_with_std;
use fuzz::fuzz::{MutationRun, mutation_run};
use fuzz::model::first_light_case;
use fuzz::targets::Plant;
use fuzz::targets::{OverloadVerdict, Resolution};
use harness::sim::{FileSystem, Platform, Random, RealFileSystem, Seed, SeededTest, ci_budget, seeded_run, seeds_pick};

const HELLO_PATH: &str = "examples/hello/main.nl";
const PARSE_DIFFERENTIAL_SEED: Seed = Seed(0x7061_7273);
/// The directories whose every `.nl` file the grammar holds to, R-007, seeding the mutated half of the differential.
const GRAMMAR_GROUND: &[&str] = &["std", "examples"];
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
    b"scope main;\n\nconst io := scope \"std/io\";\n\nconst main := fn() {\n    io.print_line(\"hello, world\");\n};\n",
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

/// Seeds at the edges: none, the zero seed with every function count, the all-ones seed, and one byte short of a seed.
const CODEGEN_INPUTS: &[&[u8]] =
    &[b"", &[0; 9], &[0, 0, 0, 0, 0, 0, 0, 0, 7], &[0xff; 9], &[0xff; 16], &[1, 2, 3, 4, 5, 6, 7]];

#[test]
fn codegen_target_holds_on_edge_inputs() {
    for input in CODEGEN_INPUTS {
        fuzz::targets::codegen(input);
    }
}

/// Every count byte up to twice the most functions, so the count's wrap is crossed once.
const CODEGEN_COUNT_BYTES: u8 = 16;

#[test]
fn codegen_target_holds_over_every_function_count() {
    for count in 0..CODEGEN_COUNT_BYTES {
        fuzz::targets::codegen(&[0x5a, 0xa5, 0x3c, 0xc3, 0x0f, 0xf0, 0x69, 0x96, count]);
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

/// Inputs fuzzing found: a `requires` after a `limit`, which stored the clauses out of source order; form operands
/// touching, which spacing turned into words; a token running to the end or a line break at the edge of a statement
/// kept as written; a `:` touching a comment; a number before a member `.` and a digit; an empty list item; a blank
/// line after a `|>`; and inputs a review found: `not` before a symbol, a symbol before a comment where a list gains
/// its comma, a field `1.2` after a spaced member `.`, a function returning a function type, a `;` after a block.
#[test]
fn parse_target_holds_on_found_inputs() {
    let found: [&[u8]; 18] = [
        b"scope main;\nconst f := fn() limit depth 8 requires x {};\n",
        b"scope main;\nf a'c';\n",
        b"unroll aunion'c'true1isis;",
        b"scope main;\nf a 'c'0xff;\n",
        b"\"unterminated",
        b"scope main;\nconst x := 1 2 ;\n}  ",
        b"let|>:=-@lang:// note",
        b"__case@limit\xfflimit\r\n[/// note",
        b"scope main;\nconst a := 888. 731;\n",
        b"const 0x1.8p3pair.1.2;",
        b"scope main;\nconst x := f(items!, ,);\n",
        b"scope main;\nconst x := f(a |>\n\nb, c, entity_health_threshold, entity_health_threshold, total, x);\n",
        b"scope main;\nconst x := not !b;\n",
        b"scope main;\nlet v := values[1..// the rest\n];\n",
        b"scope main;\nlet p := pair. 1.2;\n",
        b"scope main;\nconst f := fn(n: u32) -> fn(x: u32) { return g; };\n",
        b"scope main;\nconst f := fn() { {}; if a {}; };\n",
        b"scope my-file;\nconst a := 1;\n",
    ];
    for input in found {
        fuzz::targets::parse(input);
    }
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

/// The `fuzz-smoke` finding of the `check` target: `std/core.nl` itself as the checked root, which reaches a later
/// phase's not supported yet, the one panic the target lets pass.
#[test]
fn check_target_takes_std_core_as_its_root() {
    let core = RealFileSystem::new().read(Path::new("std/core.nl")).expect("std/core.nl reads");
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
     case .one(n) if n > 3 and let .pair(p) := u and p.right == 2 { p.left }\n        case .one(n) { n }\n        \
     case .pair(p) { block:b { switch flag { case true { break b p.left; } case false {} } 1 } }\n        \
     case .none { return 0; }\n    };\n};\n",
    "scope main;\nconst f := fn(count: u8) -> s32 {\n    let mut total: s32 = 0;\n    loop:rows limit iterations count {\n        \
     total = total + 1;\n        loop {\n            switch total {\n                case 1, -2 { continue rows; }\n                \
     case n if n > 9 { break rows; }\n                case _ { break; }\n            }\n        }\n    }\n    return total;\n};\n",
    "scope main;\nconst P := struct { left: u32; right: u8; };\nconst f := fn(flag: b8) -> P {\n    \
     let p: P = switch flag { case true { .{ left = 1, right = 2 } } case _ { return .{ left = 0, right = 0 }; } };\n    \
     block:early { switch flag { case true { break early; } case false { loop limit none {} } } }\n    return p;\n};\n",
    // Values where a pattern, a bound and a jump's value stand, which the checker reads another way than a place's.
    "scope main;\nconst P := struct { at: *u8; to: *mut u8; byte: u8; };\nconst same := fn(at: *u8) -> *u8 { return at; };\n\
     const f := fn(p: P, v: u8, at: *u8) -> u8 {\n    switch v { case (at) { return 1; } case _ {} }\n    \
     switch v { case p.at { return 1; } case p.byte {} case (same(at)) {} case _ if let (at) := v {} case _ {} }\n    \
     return switch v { case (p.to) { 5 } case _ if let -1 := v { 6 } case _ { 7 } };\n};\n",
    "scope main;\n@c_import const exit: fn(status: s32) -> noreturn;\nconst same := fn(x: u64) -> u64 { return x; };\n\
     const f := fn(flag: b8) -> u64 {\n    loop limit iterations ({ 3 }) { break; }\n    \
     loop limit iterations (switch flag { case true { 3 } case false { 4 } }) { break; }\n    \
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

/// Programs of names: imports, scope patterns, aliases, members of types, cycles through two files and shadowing.
const NAME_SOURCES: &[&str] = &[
    "scope main;\nconst .{ Side, area = measure } := scope \"parts\";\nconst parts := scope \"parts\";\n\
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
fn check_target_holds_over_mutated_control_flow() {
    check_mutations(Seed(0x666c_6f77), CONTROL_SOURCES);
}
