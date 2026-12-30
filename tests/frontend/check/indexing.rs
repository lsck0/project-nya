//! Arrays, slices and ranges, and the errors of each.

use std::path::Path;

use harness::sim::{Platform, Seed};

use super::super::check::{NUMBERS, check_run, codes_and_lines, platform_with_std, with_meta};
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
        "switch 1 { case 1 { unknown(); 0 } case _ { return; } }",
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
        "switch given { case 1 { unknown(); } case _ {} }",
        "switch given { case 1 { let held := unknown(); } case _ {} } let after: u8 = 2;",
        "loop limit none { switch given { case 1 { break; } case _ { unknown(); } } }",
        "let held: b8 = switch given { case 1 { unknown(); true } case _ { true } };",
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
            ("N0035", "    let one: b8 = true; switch one { case true {} }"),
            ("N0035", "    let one: u8 = 1; switch one { case 0 {} case 1 {} }"),
            ("N0036", "    let one: u8 = 1; switch one { case 0 {} case 0 {} case _ {} }"),
            ("N0035", "    let mut range := (0..4).walk(); switch range.next() { case .some(value) {} }"),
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
         return bag.size;\n}};\n\nconst main := fn(given: *mut Bag[2]) -> u64 {{\n    let mut bags: Bag[2] = *given;\n    \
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
/// as it is wins, R-186, as it does between two methods.
#[test]
fn an_index_that_only_a_conversion_reads_takes_the_exact_operator() {
    for (name, declared, used) in [("operator", "(_[_])", "board[key]"), ("method", "at", "board.at(key)")] {
        let source = format!(
            "{TILES}const Board.{declared} := fn(board: *Board, index: u32) -> *u32 {{\n    return &board.x;\n}};\n\n\
             const Board.{declared} := fn(board: *mut Board, index: u8) -> *mut u32 {{\n    io.println(\"ok\");\n    \
             return &mut board.x;\n}};\n\nconst main := fn() {{\n    let mut board := Board.{{ x = 1 }};\n    let key: \
             u8 = 1;\n    let value := {used};\n}};\n"
        );
        assert_prints_ok(&format!("index_exact_{name}"), &source);
    }
}

/// Of a pair the reading one is taken where nothing writes, R-278, and an operator that fits exactly in both ways reads.
#[test]
fn an_index_reads_where_a_reading_operator_fits_as_well() {
    for (name, used) in [("converted", "board[key]"), ("literal", "board[2]")] {
        let source = format!(
            "{TILES}const Board.(_[_]) := fn(board: *Board, index: u32) -> *u32 {{\n    io.println(\"ok\");\n    \
             return &board.x;\n}};\n\n\
             const Board.(_[_]) := fn(board: *mut Board, index: u32) -> *mut u32 {{\n    io.println(\"wrong\");\n    \
             return &mut board.x;\n}};\n\n\
             const Board.(_[_]) := fn(board: *mut Board, index: b8) -> *mut u32 {{\n    return &mut board.x;\n}};\n\n\
             const main := fn() {{\n    let mut board := Board.{{ x = 1 }};\n    let key: u8 = 1;\n    let value := \
             {used};\n    let mut values: Array(u32, 2) = .{{ 1, 2 }};\n    let read: Slice(*u32) = values[..];\n}};\n"
        );
        assert_prints_ok(&format!("index_reads_{name}"), &source);
    }
}
