//! Language items: found by their `@lang` mark, checked against their rows, their native mirrors held to an oracle.

use std::path::Path;

use harness::sim::{Random, Seed, SeededTest, seeded_run};

use super::check::{STD_PATH, assert_one_error, check_run, platform_with_std, project_check_on};

const INPUT_LENGTH_MAX: u64 = 64;

#[test]
fn r401_language_item_mirror_equals_oracle() {
    let test = SeededTest {
        target: "frontend",
        name: "lang::r401_language_item_mirror_equals_oracle",
        seeds_full: 10_000,
        seeds_nightly: 1_000_000,
    };
    seeded_run(&test, |seed| {
        let mut random = Random::from_seed(seed);
        let length = random.below(INPUT_LENGTH_MAX + 1);
        let bytes: Vec<u8> = (0..length).map(|_| random.next_u64().to_le_bytes()[0]).collect();
        std::panic::catch_unwind(|| fuzz::targets::language_item(&bytes)).map_err(|_| format!("input {bytes:?}"))
    });
}

#[test]
fn r401_lang_items_found_by_mark_and_only_in_std() {
    let hello = b"scope main;\n\nconst io := scope \"std/io\";\n\nconst main := fn() {\n    io.print_line(\"hello, world\");\n};\n";
    let (platform, code, diagnostics) = check_run(&platform_with_std(Seed(0)), hello);
    assert_eq!((code, diagnostics.len()), (0, 0), "hello reaches void, noreturn and String by their marks");
    let outside = b"scope main;\n\n@lang(.void)\nconst nothing := struct {};\n";
    let (_, code, diagnostics) = check_run(&platform, outside);
    assert_eq!((code, diagnostics.len()), (1, 1), "a @lang mark outside std is one error");
    let span = &diagnostics[0]["spans"][0];
    assert_eq!((span["line"].as_u64(), span["column"].as_u64()), (Some(3), Some(1)), "the error is at the mark");
    let decoy = b"scope main;\n\nconst io := scope \"std/io\";\n\nconst String := struct {\n    length: u8;\n};\n\nconst main := fn() {\n    io.print_line(\"hello, world\");\n};\n";
    let (_, code, diagnostics) = check_run(&platform, decoy);
    assert_eq!((code, diagnostics.len()), (0, 0), "a literal is the marked String, never a decoy: {diagnostics:?}");
}

const PROBE_FILE: &str = "probe.nl";
const PROBE_USE: &str = "scope main;\n\nconst probe := scope \"std/probe\";\n\nconst main := fn() {\n    let value := probe.combine(1, 2);\n};\n";

/// `std/probe.nl` holding `declaration` under the name `combine`.
fn probe_source(declaration: &str) -> String {
    format!("scope probe;\n\n{declaration}\n")
}

/// `nya check` over `PROBE_USE` with `std/probe.nl` holding `probe`.
fn probe_check(probe: &str) -> (u8, Vec<serde_json::Value>) {
    let platform = platform_with_std(Seed(0));
    let path = Path::new(STD_PATH).join(PROBE_FILE);
    platform.files.write(&path, probe.as_bytes()).expect("the simulated file system writes");
    project_check_on(&platform, &[("main.nl", PROBE_USE)])
}

#[test]
fn r247_intrinsic_is_declared_only_in_std_under_a_listed_name_and_signature() {
    let listed = probe_source("@intrinsic(\"u32.add_wrap\") pub const combine: fn(left: u32, right: u32) -> u32;");
    let (code, diagnostics) = probe_check(&listed);
    assert_eq!((code, diagnostics.len()), (0, 0), "a listed name with its row's signature: {diagnostics:?}");
    let cases = [
        ("@intrinsic(\"u32.frobnicate\") pub const combine: fn(left: u32, right: u32) -> u32;", "an unlisted name"),
        (
            "@intrinsic(\"u32.add\") pub const combine: fn(left: u8, right: u8) -> u8;",
            "a signature its row does not give",
        ),
    ];
    for (declaration, why) in cases {
        let probe = probe_source(declaration);
        let files = [("main.nl", PROBE_USE), (PROBE_FILE, probe.as_str())];
        assert_one_error(probe_check(&probe), &files, PROBE_FILE, "@intrinsic", why);
    }
    let outside = "scope main;\n\n@intrinsic(\"u32.add\") const plus: fn(left: u32, right: u32) -> u32;\n\nconst main := fn() {\n    let value := plus(1, 2);\n};\n";
    let platform = platform_with_std(Seed(0));
    let files = [("main.nl", outside)];
    assert_one_error(project_check_on(&platform, &files), &files, "main.nl", "@intrinsic", "an intrinsic outside std");
}

#[test]
fn r401_native_widen_and_relations_keep_their_laws_on_generated_types() {
    let test = SeededTest::new(
        "frontend",
        "lang::r401_native_widen_and_relations_keep_their_laws_on_generated_types",
        1_000_000,
    );
    let (mut seeds, mut pairs, mut subtype_pairs) = (0u64, 0u64, 0u64);
    seeded_run(&test, |seed| {
        let mut random = Random::from_seed(seed);
        let length = random.below(INPUT_LENGTH_MAX + 1);
        let bytes: Vec<u8> = (0..length).map(|_| random.next_u64().to_le_bytes()[0]).collect();
        let laws = fuzz::targets::implicit_relations(&bytes);
        seeds += 1;
        pairs += u64::from(laws.pairs);
        subtype_pairs += u64::from(laws.subtype_pairs);
        if laws.pairs == 0 || laws.subtype_pairs > laws.pairs {
            return Err(format!("input {bytes:?} related {} pairs, {} by subtype", laws.pairs, laws.subtype_pairs));
        }
        match (laws.subtype_without_converts.is_empty(), laws.widen_twice_differs.is_empty()) {
            (true, true) => Ok(()),
            _ => Err(format!(
                "input {bytes:?}: subtype without converts {:?}, widen twice differs {:?}",
                laws.subtype_without_converts, laws.widen_twice_differs
            )),
        }
    });
    assert!(
        seeds == 1 || (0 < subtype_pairs && subtype_pairs < pairs),
        "over every seed, a replay of one aside, the generated pairs reach both relations: {subtype_pairs} of {pairs} by subtype"
    );
}
