//! Language items: found by their `@lang` mark, checked against their rows, their native mirrors held to an oracle.

use std::path::Path;

use fuzz::targets::LanguageItemOracle;
use harness::sim::{Platform, Random, Seed, SeededTest, seeded_run};

use super::check::{SOURCE_PATH, STD_PATH, assert_one_error, check_run, platform_with_std, project_check_on};

const INPUT_LENGTH_MAX: u64 = 64;

#[test]
fn r401_language_item_mirror_equals_oracle() {
    let test =
        SeededTest { target: "frontend", name: "lang::r401_language_item_mirror_equals_oracle", seeds_full: 10_000 };
    seeded_run(&test, |seed| {
        let mut random = Random::from_seed(seed);
        let length = random.below(INPUT_LENGTH_MAX + 1);
        let bytes: Vec<u8> = (0..length).map(|_| random.next_u64().to_le_bytes()[0]).collect();
        std::panic::catch_unwind(|| fuzz::targets::language_item(&bytes)).map_err(|_| format!("input {bytes:?}"))
    });
}

#[test]
fn r401_lang_items_found_by_mark_and_only_in_std() {
    let hello = b"scope main;\n\nconst io := scope \"std/io\";\n\nconst main := fn() {\n    io.println(\"hello, world\");\n};\n";
    let (platform, code, diagnostics) = check_run(&platform_with_std(Seed(0)), hello);
    assert_eq!((code, diagnostics.len()), (0, 0), "hello reaches void, noreturn and String by their marks");
    let outside = b"scope main;\n\n@lang(.void)\nconst nothing := struct {};\n";
    let (_, code, diagnostics) = check_run(&platform, outside);
    assert_eq!((code, diagnostics.len()), (1, 1), "a @lang mark outside std is one error");
    let span = &diagnostics[0]["spans"][0];
    assert_eq!((span["line"].as_u64(), span["column"].as_u64()), (Some(3), Some(1)), "the error is at the mark");
    let decoy = b"scope main;\n\nconst io := scope \"std/io\";\n\nconst Text := struct {\n    length: u8;\n};\n\nconst main := fn() {\n    io.println(\"hello, world\");\n};\n";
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

const CORE_FILE: &str = "core.nl";
const PROGRAM_WITHOUT_ITEMS: &[u8] = b"scope main;\n\nconst main := fn() {};\n";

/// A platform whose `std/core.nl` is the checkout's with `mark` taken off its one declaration when `unmark` holds,
/// and `appended` after it, with the line of `appended`'s first line in the edited file.
fn platform_with_core_edited(mark: &str, unmark: bool, appended: &str) -> (Platform, u64) {
    let platform = platform_with_std(Seed(0));
    let path = Path::new(STD_PATH).join(CORE_FILE);
    let core = String::from_utf8(platform.files.read(&path).expect("std/core.nl reads")).expect("std is UTF-8");
    assert_eq!(core.matches(mark).count(), 1, "`std/core.nl` marks exactly one declaration `{mark}`");
    let mut edited = if unmark { core.replacen(mark, "", 1) } else { core };
    if !edited.ends_with('\n') {
        edited.push('\n');
    }
    edited.push('\n');
    let line = edited.bytes().filter(|byte| *byte == b'\n').count() as u64 + 1;
    edited.push_str(appended);
    platform.files.write(&path, edited.as_bytes()).expect("the simulated file system writes");
    (platform, line)
}

/// Checks a program declaring no item over a `std/core.nl` edited as `platform_with_core_edited` does, and asserts
/// one error, at the appended declaration in `std/core.nl`, naming `row`.
fn item_error_at_appended_declaration(mark: &str, unmark: bool, appended: &str, row: &str, case: &str) {
    let (platform, line) = platform_with_core_edited(mark, unmark, appended);
    let (_, code, diagnostics) = check_run(&platform, PROGRAM_WITHOUT_ITEMS);
    assert_eq!((code, diagnostics.len()), (1, 1), "{case} is one error: {diagnostics:?}");
    let span = &diagnostics[0]["spans"][0];
    let core_path = format!("{STD_PATH}/{CORE_FILE}");
    assert_eq!(span["file"].as_str(), Some(core_path.as_str()), "{case}: the error is in std/core.nl");
    assert_eq!(span["line"].as_u64(), Some(line), "{case}: the error is at the declaration");
    let message = diagnostics[0]["message"].as_str().unwrap_or_default();
    assert!(message.contains(row), "{case}: the error names the row `{row}`: {message}");
}

/// `line` without its comment and the contents of its string literals: the code a use of an item stands in.
fn code_of(line: &str) -> String {
    let mut code = String::new();
    let mut in_string = false;
    let mut escaped = false;
    let mut characters = line.chars().peekable();
    while let Some(character) = characters.next() {
        if in_string {
            match (escaped, character) {
                (false, '\\') => escaped = true,
                (false, '"') => in_string = false,
                _ => escaped = false,
            }
            continue;
        }
        if character == '/' && characters.peek() == Some(&'/') {
            break;
        }
        in_string = character == '"';
        code.push(character);
    }
    code
}

/// The 1-based lines of the declaration `@lang(.precedence)` marks in `text`, from the mark to the line closing its
/// literal: the syntax pass reads that literal as data, so no use of an item stands in it.
fn precedence_declaration_lines(text: &str) -> std::ops::Range<u64> {
    let lines: Vec<&str> = text.lines().collect();
    let Some(mark) = lines.iter().position(|line| line.trim_start().starts_with("@lang(.precedence)")) else {
        return 0..0;
    };
    let close = lines[mark..].iter().position(|line| line.starts_with("});")).map_or(mark, |offset| mark + offset);
    mark as u64 + 1..close as u64 + 2
}

/// Whether `code` uses the `option` item: a `?` type, `Option(`, or a `.none` or `.some(` variant.
fn uses_option(code: &str) -> bool {
    let bytes = code.as_bytes();
    let question_type = bytes.windows(2).any(|pair| {
        pair[0] == b'?' && (pair[1] == b'$' || pair[1] == b'(' || pair[1] == b'*' || pair[1].is_ascii_alphabetic())
    });
    let none_variant = code.match_indices(".none").any(|(offset, needle)| {
        bytes.get(offset + needle.len()).is_none_or(|next| !(next.is_ascii_alphanumeric() || *next == b'_'))
    });
    question_type || none_variant || code.contains("Option(") || code.contains(".some(")
}

/// Whether `code` uses the `literal_struct` item: an untyped struct literal `.{`.
fn uses_literal_struct(code: &str) -> bool {
    code.contains(".{")
}

/// Checks `program` over a `std/core.nl` with `mark` taken off, and asserts one error naming `row` where the compiler
/// first needs the item. `std` may need it before the program does, once a `std` signature writes a use of it: the
/// error is then at a line of a `std` file whose code `uses` holds, outside the precedence literal, and otherwise at
/// `program_line` of the program.
fn missing_item_error_at_first_need(mark: &str, program: &[u8], program_line: u64, uses: fn(&str) -> bool, row: &str) {
    let (platform, _) = platform_with_core_edited(mark, true, "");
    let (platform, code, diagnostics) = check_run(&platform, program);
    assert_eq!((code, diagnostics.len()), (1, 1), "a missing `{row}` is one error where first needed: {diagnostics:?}");
    let span = &diagnostics[0]["spans"][0];
    let file = span["file"].as_str().unwrap_or_default();
    let line = span["line"].as_u64().unwrap_or_default();
    if file == SOURCE_PATH {
        assert_eq!(line, program_line, "a missing `{row}` is reported at the program's first use");
    } else {
        assert!(file.starts_with(STD_PATH), "a missing `{row}` is reported in the program or in `std`: {file}");
        let text = String::from_utf8(platform.files.read(Path::new(file)).expect("the span's file reads"))
            .expect("std is UTF-8");
        assert!(!precedence_declaration_lines(&text).contains(&line), "`{file}:{line}` is in the precedence literal");
        let held = text.lines().nth((line as usize).saturating_sub(1)).unwrap_or_default();
        assert!(uses(&code_of(held)), "`{file}:{line}` uses `{row}`: {held}");
    }
    let message = diagnostics[0]["message"].as_str().unwrap_or_default();
    assert!(message.contains(row), "the error names the row `{row}`: {message}");
}

const OPTION_USE: &[u8] = b"scope main;\n\nconst nothing := fn() -> ?u32 {\n    return .none;\n};\n";

#[test]
fn r401_option_item_is_checked_against_its_row_and_missing_where_first_needed() {
    let mark = "@lang(.option)";
    let mistyped = "@lang(.option) pub const Absent := struct(T: type) {\n    some: T;\n};\n";
    item_error_at_appended_declaration(mark, true, mistyped, "option", "an `option` that is a struct");
    let duplicate = "@lang(.option) pub const Maybe := union(T: type) {\n    none;\n    @implicit some: T;\n};\n";
    item_error_at_appended_declaration(mark, false, duplicate, "option", "a second `option`");
    missing_item_error_at_first_need(mark, OPTION_USE, 3, uses_option, "option");
}

#[test]
fn an_option_item_names_none_before_some() {
    let reordered = "@lang(.option) pub const Swapped := union(T: type) {\n    @implicit some: T;\n    none;\n};\n";
    item_error_at_appended_declaration("@lang(.option)", true, reordered, "option", "an `option` with `some` first");
}

#[test]
fn r401_slice_item_is_checked_against_its_row() {
    let mark = "@lang(.slice)";
    let mistyped = "@lang(.slice) pub const Span := struct(P: type) {\n    start: P;\n};\n";
    item_error_at_appended_declaration(mark, true, mistyped, "slice", "a `slice` without `count`");
    let duplicate = "@lang(.slice) pub const View := struct(P: type) {\n    start: P;\n    count: u64;\n};\n";
    item_error_at_appended_declaration(mark, false, duplicate, "slice", "a second `slice`");
}

const LITERAL_STRUCT_USE: &[u8] = b"scope main;\n\nconst Pair := struct {\n    low: u32;\n    high: u32;\n};\n\nconst pair := fn() -> Pair {\n    return .{ low = 1, high = 2 };\n};\n";

#[test]
fn r401_literal_struct_item_is_checked_against_its_row_and_missing_where_first_needed() {
    let mark = "@lang(.literal_struct)";
    let mistyped = "@lang(.literal_struct) pub const literal_decoy := fn() {};\n";
    item_error_at_appended_declaration(mark, true, mistyped, "literal_struct", "a `literal_struct` that is no hook");
    let duplicate = "@lang(.literal_struct) pub const Twin.(.{ _ }) := fn(literal: meta.Literal) -> meta.Code {\n    return meta.storage_literal(Twin, literal);\n};\n\npub const Twin := struct {\n    value: u32;\n};\n";
    item_error_at_appended_declaration(mark, false, duplicate, "literal_struct", "a second `literal_struct`");
    missing_item_error_at_first_need(mark, LITERAL_STRUCT_USE, 9, uses_literal_struct, "literal_struct");
}
#[test]
fn r401_every_mirror_equals_interpreted_std_body() {
    let test = SeededTest::new("frontend", "lang::r401_every_mirror_equals_interpreted_std_body", 10_000);
    seeded_run(&test, |seed| {
        let mut random = Random::from_seed(seed);
        let length = random.below(INPUT_LENGTH_MAX + 1);
        let bytes: Vec<u8> = (0..length).map(|_| random.next_u64().to_le_bytes()[0]).collect();
        std::panic::catch_unwind(|| fuzz::targets::language_item_against(&bytes, LanguageItemOracle::Interpreted))
            .map_err(|_| format!("input {bytes:?}"))
    });
}
