//! Arrays, slices and ranges, and the errors of each.

use std::path::Path;

use harness::sim::{Platform, Seed};

use crate::lines::line_of;

use super::super::check::{
    NUMBERS, assert_checks, assert_one_error_at, check_run, codes_and_lines, container_check, line_containing,
    platform_with_std, with_meta,
};
use super::super::outline::{MAIN_PATH, program_load};
use super::generics::assert_prints_ok;

/// Checks a `main` of `body` over `NUMBERS` and `declarations`.
pub(super) fn body_check(platform: &Platform, declarations: &str, body: &str) -> (u8, Vec<serde_json::Value>) {
    let source = with_meta(&format!("{NUMBERS}\n{declarations}const main := fn() {{\n{body}}};\n"));
    let (_, code, diagnostics) = check_run(platform, source.as_bytes());
    (code, diagnostics)
}

/// Asserts each statement is one error of its code.
pub(super) fn assert_refused(declarations: &str, refused: &[(&str, &str)]) {
    let platform = platform_with_std(Seed(0));
    for (code, statements) in refused {
        let (exit, diagnostics) = body_check(&platform, declarations, &format!("{statements}\n"));
        let codes: Vec<String> = codes_and_lines(&diagnostics).into_iter().map(|(code, _)| code).collect();
        assert_eq!((exit, codes), (1, vec![(*code).to_owned()]), "{statements}: {diagnostics:?}");
    }
}

#[test]
fn an_array_is_read_written_sliced_and_counted() {
    let platform = platform_with_std(Seed(0));
    let body = "    let mut values: s32[4] = numbers();
    let index: u8 = 1;
    let first: s32 = values[0];
    values[index] = first;
    let reading: Slice(*s32) = values[1..3];
    let writing: Slice(*mut s32) = values[..];
    let through: *mut s32 = &mut writing[index];
    let element: *s32 = &values[2];
    let count: u64 = values.count;
    let held: u64 = reading.count;
";
    let (code, diagnostics) = body_check(&platform, "", body);
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
}

#[test]
fn a_write_through_an_immutable_array_is_one_error() {
    assert_refused(
        "",
        &[
            ("N0034", "    let values: s32[4] = numbers(); values[0] = 1;"),
            ("N0034", "    let values: s32[4] = numbers(); let held := &mut values[0];"),
        ],
    );
}

/// A block that ended at a refused call has the error's type, so what takes its value says nothing more, R-380.
#[test]
fn an_index_that_ended_at_a_refused_call_is_one_error() {
    let refused = [
        "unknown(); 0",
        "let held := unknown(); 0",
        "{ unknown(); 0 }",
        "switch 1 { case 1: { unknown(); 0 }; case _: { return; }; }",
    ];
    let reading = |block| format!("    let values: s32[4] = numbers(); let read := values[{{ {block} }}];");
    let statements = refused.map(reading);
    assert_refused("", &statements.each_ref().map(|statement| ("N0008", statement.as_str())));
    let stop = "const stop := fn(code: s32) -> noreturn { loop limit none {} };\n\n";
    assert_refused(stop, &[("N0009", &reading("stop(true); 0"))]);
}

/// A path that ended at a refused call says nothing of the others, whose missing `return` is an error of its own, R-142.
#[test]
fn a_refused_call_on_one_path_hides_no_missing_return_of_another() {
    let bodies = [
        "switch given { case 1: { unknown(); }; case _: {}; }",
        "switch given { case 1: { let held := unknown(); }; case _: {}; } let after: u8 = 2;",
        "loop limit none { switch given { case 1: { break; }; case _: { unknown(); }; } }",
        "let held: b8 = switch given { case 1: { unknown(); true }; case _: { true }; };",
    ];
    let platform = platform_with_std(Seed(0));
    for body in bodies {
        let answer = format!("const answer := fn(given: u8) -> u8 {{ {body} }};\n\n");
        let (code, diagnostics) = body_check(&platform, &answer, "");
        let mut codes: Vec<String> = codes_and_lines(&diagnostics).into_iter().map(|(code, _)| code).collect();
        codes.sort();
        assert_eq!((code, codes), (1, vec!["N0008".to_owned(), "N0016".to_owned()]), "{body}: {diagnostics:?}");
    }
}

#[test]
fn a_switch_covers_every_value_once() {
    assert_refused(
        "",
        &[
            ("N0035", "    let one: b8 = true; switch one { case true: {}; }"),
            ("N0035", "    let one: u8 = 1; switch one { case 0: {}; case 1: {}; }"),
            ("N0036", "    let one: u8 = 1; switch one { case 0: {}; case 0: {}; case _: {}; }"),
            ("N0035", "    let mut range := (0..4).walk(); switch range.next() { case .some(value): {}; }"),
        ],
    );
}

/// A call that finds no function reports that alone, whatever types its arguments name.
#[test]
fn types_given_to_an_unknown_function_are_no_error() {
    assert_refused("", &[("N0008", "    let made := absent(u8, Slice(*u8), *u8, u8[4]);")]);
}

/// `..` is a `RangeFull`, which no bounded range is and which never walks, R-278.
#[test]
fn the_full_range_is_a_type_of_its_own() {
    let platform = platform_with_std(Seed(0));
    let (code, diagnostics) = body_check(&platform, "", "    let all: RangeFull = ..;\n");
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
    assert_refused(
        "",
        &[("N0009", "    let all: Range(u64) = ..;"), ("N0008", "    let all := ..;\n    let walk := all.walk();")],
    );
}

/// The rows of a call whose index is a call that writes its own receiver, `depth` levels deep.
fn nested_receiver_rows(depth: usize) -> usize {
    let call = (0..depth).fold("0".to_owned(), |index, _| format!("bags[{index}].next()"));
    let source = with_meta(&format!(
        "const Bag := struct {{\n    size: u64;\n}};\n\nconst Bag.next := fn(bag: *mut Bag) -> u64 {{\n    \
         return bag.size;\n}};\n\nconst work := fn(given: *mut Bag[2]) -> u64 {{\n    let mut bags: Bag[2] = *given;\n    \
         return {call};\n}};\n"
    ));
    let platform = platform_with_std(Seed(0));
    platform.files.write(Path::new(MAIN_PATH), source.as_bytes()).expect("the simulated file system writes");
    let loaded = program_load(&platform);
    let file = loaded.database.file(Path::new(MAIN_PATH)).expect("main is loaded");
    assert_eq!(loaded.database.file_check_diagnostics(file), [], "{source}");
    let main = *loaded.database.file_summary(file).declarations.last().expect("main is declared");
    loaded.database.body_check(main).expressions.len()
}

#[test]
fn a_receiver_inside_another_s_index_is_checked_again_once() {
    let [half, whole] = [8, 16].map(nested_receiver_rows);
    assert!(whole < half * 5, "twice the depth is at most four times the rows: {half} and {whole}");
}

const TILES: &str = "scope main;

const io := scope \"std/io\";

const Board := struct {
    x: u32;
};

";

/// Two index operators whose index types differ are no reading and writing pair, R-278, so the one that takes the index
/// as it is wins, R-186, as it does between two methods. Of a pair the reading one is taken where nothing writes, and an
/// operator that fits exactly in both ways reads.
#[test]
fn an_index_takes_the_exact_operator_and_of_a_pair_the_reading_one() {
    let method = |declared: &str, takes: &str, body: &str| {
        format!("const Board.{declared} := fn({takes} {{\n    {body}\n}};\n\n")
    };
    let (reads, writes) = ("return &board.x;", "return &mut board.x;");
    let unpaired = |declared: &str| {
        method(declared, "board: *Board, index: u32) -> *u32", reads)
            + &method(
                declared,
                "board: *mut Board, index: u8) -> *mut u32",
                &format!("io.println(\"ok\");\n    {writes}"),
            )
    };
    let paired = method("(_[_])", "board: *Board, index: u32) -> *u32", &format!("io.println(\"ok\");\n    {reads}"))
        + &method(
            "(_[_])",
            "board: *mut Board, index: u32) -> *mut u32",
            &format!("io.println(\"wrong\");\n    {writes}"),
        )
        + &method("(_[_])", "board: *mut Board, index: b8) -> *mut u32", writes);
    let slice = "    let mut values: Array(u32, 2) = .{ 1, 2 };\n    let read: Slice(*u32) = values[..];\n";
    for (name, declared, used) in [
        ("operator", unpaired("(_[_])"), "board[key]"),
        ("method", unpaired("at"), "board.at(key)"),
        ("pair_converted", paired.clone(), "board[key]"),
        ("pair_literal", paired, "board[2]"),
    ] {
        let source = format!(
            "{TILES}{declared}const main := fn() {{\n    let mut board := Board.{{ x = 1 }};\n    let key: u8 = 1;\n    \
             let value := {used};\n{slice}}};\n"
        );
        assert_prints_ok(&format!("index_exact_{name}"), &source);
    }
}

#[test]
fn r277_array_and_slice_types_are_std_core_types() {
    let platform = platform_with_std(Seed(0));
    let types = with_meta(&format!(
        "{NUMBERS}const Reading := struct {{
    sensor: u32;
    value: s64;
}};

const sum := fn(values: Slice(*s32)) -> s32 {{
    let mut total: s32 = 0;
    for index in 0..values.count {{
        total = total + values[index];
    }}
    return total;
}};

const clear := fn(values: Slice(*mut s32)) {{
    for index in 0..values.count {{
        values[index] = 0;
    }}
}};

const last := fn(values: *s32[4]) -> s32 {{
    return values[3];
}};

const rows := fn(grid: *u8[3][4]) -> u8[4] {{
    return grid[2];
}};

const columns := fn(grid: *(u8[3])[4]) -> u8[3] {{
    return grid[3];
}};

const deepest := fn(cube: *u8[1][2][3][4]) -> u8 {{
    return cube[0][1][2][3];
}};

const named := fn(readings: Array(Reading, 2)) -> Reading[2] {{
    return readings;
}};

const main := fn() {{
    let mut values: s32[4] = numbers();
    let same: Array(s32, 4) = values;
    let count: u64 = values.count;
    let total := sum(values[..]);
    clear(values[..]);
    let ending := last(&values);
}};
"
    ));
    assert_checks(
        &platform,
        types.as_bytes(),
        "`T[N]`, `Array`, `Slice`, nesting and `.count` as language/core declares them",
    );
    let narrow_count = with_meta(&format!(
        "{NUMBERS}const main := fn() {{
    let values: s32[4] = numbers();
    let count: u32 = values.count;
}};
"
    ));
    assert_one_error_at(
        &platform,
        narrow_count.as_bytes(),
        line_containing(&narrow_count, "let count: u32"),
        "an array's `count` is its `u64` parameter",
    );
    let row_order = with_meta(
        "const rows := fn(grid: *u8[3][4]) -> u8[3] {
    return grid[2];
};
",
    );
    assert_one_error_at(
        &platform,
        row_order.as_bytes(),
        line_containing(&row_order, "return grid[2];"),
        "`u8[3][4]` is three rows of four",
    );
    let pointers = with_meta(&format!(
        "{NUMBERS}const last := fn(values: (*s32)[4]) -> s32 {{
    return values[3];
}};

const main := fn() {{
    let values: s32[4] = numbers();
    let ending := last(&values);
}};
"
    ));
    assert_one_error_at(
        &platform,
        pointers.as_bytes(),
        line_containing(&pointers, "last(&values)"),
        "`(*s32)[4]` is four pointers, not a pointer to four",
    );
    let fifth = with_meta(
        "const deepest := fn(cube: *u8[1][2][3][4][5]) -> u8 {
    return 0;
};
",
    );
    assert_one_error_at(
        &platform,
        fifth.as_bytes(),
        line_containing(&fifth, "u8[1][2][3][4][5]"),
        "a fifth index is an error",
    );
    let reading_slice = with_meta(
        "const clear := fn(values: Slice(*s32)) {
    values[0] = 0;
};
",
    );
    assert_one_error_at(
        &platform,
        reading_slice.as_bytes(),
        line_containing(&reading_slice, "values[0] = 0;"),
        "a `Slice(*T)` only reads",
    );
    let parameter_field = with_meta(
        "const Counted := struct(T: type, count: u64) {
    first: T;
    count: u64;
};
",
    );
    assert_one_error_at(
        &platform,
        parameter_field.as_bytes(),
        line_containing(&parameter_field, "    count: u64;"),
        "a field named like a type parameter",
    );
    let not_pointer = with_meta(
        "const sum := fn(values: Slice(s32)) -> s32 {
    return 0;
};
",
    );
    let line = line_containing(&not_pointer, "Slice(s32)");
    assert_one_error_at(&platform, not_pointer.as_bytes(), line, "`Slice(P)` requires `meta.kind(P) is .pointer`");
}

/// `T[_]` takes `N` from its literal, a list through `Array`'s `(.{ _ })` hook, R-280, so it checks from P5, where the
/// hooks land.
#[test]
fn r277_an_inferred_length_takes_its_count_from_the_literal() {
    let platform = platform_with_std(Seed(0));
    let inferred = with_meta(
        "const last := fn(values: *s32[4]) -> s32 {
    return values[3];
};

const main := fn() {
    let values: s32[_] = .{ 1, 2, 3, 4 };
    let count: u64 = values.count;
    let ending := last(&values);
};
",
    );
    assert_checks(&platform, inferred.as_bytes(), "`s32[_]` takes its count 4 from the literal and is an `s32[4]`");
    let other_count = with_meta(
        "const last := fn(values: *s32[3]) -> s32 {
    return values[2];
};

const main := fn() {
    let values: s32[_] = .{ 1, 2, 3, 4 };
    let ending := last(&values);
};
",
    );
    assert_one_error_at(
        &platform,
        other_count.as_bytes(),
        line_containing(&other_count, "last(&values)"),
        "`s32[_]` from a literal of four is no `s32[3]`",
    );
}

#[test]
fn r277_question_type_is_option_and_a_postfix_binds_tighter_than_a_prefix() {
    let platform = platform_with_std(Seed(0));
    let optional = with_meta(&format!(
        "{NUMBERS}const main := fn() {{
    let maybe: ?s32[4] = .some(numbers());
    let same: Option(s32[4]) = maybe;
    let none: ?s32[4] = .none;
}};
"
    ));
    assert_checks(&platform, optional.as_bytes(), "`?s32[4]` is `Option(s32[4])`");
    let prefix_first = with_meta(&format!(
        "{NUMBERS}const main := fn() {{
    let maybe: ?s32[4] = .some(numbers());
    let other: (?s32)[4] = maybe;
}};
"
    ));
    let line = line_containing(&prefix_first, "let other");
    assert_one_error_at(&platform, prefix_first.as_bytes(), line, "`?s32[4]` is an optional array, not `(?s32)[4]`");
}

/// The 8 bits of a `b1[8]`, every one `false`, built through `meta.storage_literal`, R-280.
const FLAGS: &str = "const flags_clear := fn() -> b1[8] {
    return meta.storage_literal(b1[8], .{ items = meta.storage_literal(meta.storage(b1, 8), .{ false, false, false, false, false, false, false, false }) });
};

";

#[test]
fn r277_a_bit_array_is_packed_read_and_written_by_value_with_no_slice() {
    let platform = platform_with_std(Seed(0));
    let packed = with_meta(&format!(
        "{FLAGS}const main := fn() {{
    let mut flags: b1[8] = flags_clear();
    flags[3] = true;
    let one: b1 = flags[3];
    let count: u64 = flags.count;
}};
"
    ));
    assert_checks(&platform, packed.as_bytes(), "`b1[8]` reads a `b1` by index and writes one through `(_[_] = _)`");
    let sliced = with_meta(&format!(
        "{FLAGS}const main := fn() {{
    let flags: b1[8] = flags_clear();
    let view := flags[..];
}};
"
    ));
    let line = line_containing(&sliced, "flags[..]");
    assert_one_error_at(&platform, sliced.as_bytes(), line, "`Array(b1, N)` has no `Slice`");
    let addressed = with_meta(&format!(
        "{FLAGS}const main := fn() {{
    let flags: b1[8] = flags_clear();
    let bit := &flags[3];
}};
"
    ));
    let line = line_containing(&addressed, "&flags[3]");
    assert_one_error_at(&platform, addressed.as_bytes(), line, "a bit of `b1[8]` is a value, never a place");
    let started = with_meta(&format!(
        "{FLAGS}const main := fn() {{
    let flags: b1[8] = flags_clear();
    let start := meta.storage_start(&flags.items);
}};
"
    ));
    let line = line_containing(&started, "meta.storage_start");
    assert_one_error_at(&platform, started.as_bytes(), line, "`meta.storage(b1, count)` has no `meta.storage_start`");
}

#[test]
fn r277_shorthand_names_dynamic_array_without_import() {
    let platform = platform_with_std(Seed(0));
    let unimported = b"scope main;\n\nconst total := fn(values: *u32[]) -> u32 {\n    let mut sum: u32 = 0;\n    for value in values.items {\n        sum = sum + value;\n    }\n    return sum;\n};\n\nconst caller := fn() -> u32 {\n    let values: u32[] = .{};\n    return total(&values);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, unimported);
    assert_eq!((code, diagnostics.len()), (0, 0), "`u32[]` needs no import of std/list: {diagnostics:?}");
    let same = b"scope main;\n\nconst list := scope \"std/list\";\n\nconst same := fn(values: list.DynamicArray(u32)) -> u32[] {\n    return values;\n};\n\nconst nothing := fn() -> ?u32[] {\n    return .none;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, same);
    assert_eq!((code, diagnostics.len()), (0, 0), "`u32[]` is `list.DynamicArray(u32)`: {diagnostics:?}");
    let other = "scope main;\n\nconst list := scope \"std/list\";\n\nconst other := fn(values: list.Fixed(u32, 4)) -> u32[] {\n    return values;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, other.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "`u32[]` is no `list.Fixed(u32, 4)`: {diagnostics:?}");
    let span = &diagnostics[0]["spans"][0];
    assert_eq!((span["line"].as_u64(), span["column"].as_u64()), (Some(6), Some(12)), "the error is at `values`");
}

/// The scores table of R-193: a family declaring a reading `(_[_])` that returns `?u32` and the assignment shape.
const SCORES: &str = r#"scope main;

const Scores := struct {
    names: String[4] = .{};
    values: u32[4] = .{};
    count: u64 = 0;
};

const Scores.(_[_]) := fn(scores: *Scores, name: String) -> ?u32 {
    for index in 0..scores.count {
        if scores.names[index] == name {
            return scores.values[index];
        }
    }
    return .none;
};

const Scores.(_[_] = _) := fn(scores: *mut Scores, name: String, value: u32) {
    for index in 0..scores.count {
        if scores.names[index] == name {
            scores.values[index] = value;
            return;
        }
    }
    scores.names[scores.count] = name;
    scores.values[scores.count] = value;
    scores.count += 1;
};

const Catalog := struct {
    first: Scores = .{};
};

const Catalog.(_[_]) := fn(catalog: *Catalog, name: String) -> ?Scores {
    if name == "red" {
        return catalog.first;
    }
    return .none;
};
"#;

#[test]
fn r193_index_is_what_the_operator_returns_and_an_option_in_an_assignment_chain_is_no_place() {
    let option = format!(
        "{SCORES}\nconst lookup := fn(scores: *Scores) -> ?u32 {{\n    let found: ?u32 = scores[\"ada\"];\n    return found;\n}};\n"
    );
    let (code, diagnostics) = container_check(&option);
    assert_eq!(
        (code, diagnostics.len()),
        (0, 0),
        "`scores[\"ada\"]` is the `?u32` its `(_[_])` returns: {diagnostics:?}"
    );

    let unwrapped = format!(
        "{SCORES}\nconst lookup := fn(scores: *Scores) -> u32 {{\n    let found: u32 = scores[\"ada\"];\n    return found;\n}};\n"
    );
    let (code, diagnostics) = container_check(&unwrapped);
    assert_eq!((code, diagnostics.len()), (1, 1), "a `?u32` index is no `u32`: {diagnostics:?}");
    assert_eq!(
        diagnostics[0]["spans"][0]["line"].as_u64(),
        Some(line_of(unwrapped.as_bytes(), "let found: u32")),
        "the error is at the binding: {diagnostics:?}"
    );

    let chained =
        format!("{SCORES}\nconst store := fn(catalog: *mut Catalog) {{\n    catalog[\"red\"][\"ada\"] = 1;\n}};\n");
    let (code, diagnostics) = container_check(&chained);
    assert_eq!(
        (code, diagnostics.len()),
        (1, 1),
        "an `Option` left of the assignment shape is one error: {diagnostics:?}"
    );
    assert_eq!(
        diagnostics[0]["spans"][0]["line"].as_u64(),
        Some(line_of(chained.as_bytes(), "catalog[\"red\"][\"ada\"] = 1;")),
        "the error is at the assignment: {diagnostics:?}"
    );
    let message = diagnostics[0]["message"].as_str().expect("a diagnostic has a message");
    assert!(
        message.contains("`catalog[\"red\"]` is `?Scores`, not a place"),
        "the error names the option and the place it is not: {message}"
    );
}
