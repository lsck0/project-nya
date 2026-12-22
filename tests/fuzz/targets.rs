//! The fuzz targets of `crates/fuzz/src/targets.rs`, each over inputs at the edges of its property.

use std::panic::catch_unwind;
use std::path::Path;

use fuzz::fuzz::{MutationRun, mutation_run};
use fuzz::model::first_light_case;
use harness::crash::NotSupported;
use harness::sim::{CiMode, FileSystem, Platform, RealFileSystem, Seed, SeededTest, ci_mode, seeded_run};

const HELLO_PATH: &str = "examples/hello/main.nl";
const PARSE_DIFFERENTIAL_SEED: Seed = Seed(0x7061_7273);
/// The directories whose every `.nl` file the grammar holds to, R-007, seeding the mutated half of the differential.
const GRAMMAR_GROUND: &[&str] = &["std", "examples"];
/// Generated programs that seed the mutated half of the parser differential beside the grammar's ground.
const PARSE_DIFFERENTIAL_GENERATED_CORPUS: u64 = 64;
const PARSE_DIFFERENTIAL_INPUT_NS_LIMIT: u64 = 10_000_000_000;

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

#[test]
fn language_item_target_is_not_supported_until_week_4() {
    let payload = catch_unwind(|| fuzz::targets::language_item(b"")).err();
    let phase = payload.as_ref().and_then(|payload| payload.downcast_ref::<NotSupported>());
    assert_eq!(phase, Some(&NotSupported("P0")));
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
        seeds_nightly: 100_000,
    };
    seeded_run(&test, |seed| {
        fuzz::targets::parse_differential(&first_light_case(seed).source);
        Ok(())
    });
    let platform = Platform::real();
    let inputs = match ci_mode(platform.environment.as_ref()) {
        CiMode::Sample => 100_000,
        CiMode::Full => 1_000_000,
        CiMode::Nightly => 10_000_000,
    };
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
