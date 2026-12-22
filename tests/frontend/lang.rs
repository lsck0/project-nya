//! Language items: found by their `@lang` mark, checked against their rows, their native mirrors held to an oracle.

use harness::sim::{Random, Seed, SeededTest, seeded_run};

use super::check::{check_run, platform_with_std};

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
