//! The lexer through its public entry, R-122, R-262, R-106, and the missing scope line it reports, N0001; through
//! `nya check`, the lexical structure and the scope line, R-122, R-262, R-238, and the parser's rule that declarations
//! and statements end with `;` unless a block ends them, R-027; the fixity spacing decides, R-257, through programs
//! built and run and `nya check`.

use std::path::Path;

use frontend::diagnostic::{Applicability, Code, FileId};
use frontend::syntax::{TokenIndex, TokenKind, Tokens, lex, scope_line_missing};
use harness::sim::Seed;

use crate::check::{
    BODY_EXPRESSION_COLUMN, GEOMETRY_FIELDS, GEOMETRY_PATH, ProgramRun, check_one_error, check_path, check_run,
    diagnostic_edits, edits_apply, function_source, platform_with_std, primary_positions, primary_span, program_run,
    report_program,
};

const HELLO: &[u8] =
    b"scope main;\n\nconst io := scope \"std/io\";\n\nconst main := fn() {\n    io.print_line(\"hello, world\");\n};\n";

fn significant_texts(tokens: &Tokens, source: &[u8]) -> Vec<String> {
    tokens
        .items(source)
        .filter(|item| !item.kind.is_trivia() && item.kind != TokenKind::Eof)
        .map(|item| String::from_utf8_lossy(item.text).into_owned())
        .collect()
}

#[test]
fn lex_hello_gives_its_tokens_and_eof() {
    let tokens = lex(HELLO);
    assert_eq!(tokens.kinds.len(), tokens.starts.len());
    assert_eq!(tokens.kinds.last(), Some(&TokenKind::Eof));
    assert_eq!(tokens.starts.last().copied(), Some(HELLO.len() as u32));
    let texts = significant_texts(&tokens, HELLO);
    assert_eq!(&texts[..3], ["scope", "main", ";"]);
    assert!(texts.contains(&"\"hello, world\"".to_owned()), "the string is one token: {texts:?}");
    assert!(!tokens.kinds.iter().any(|kind| kind.is_error()));
}

#[test]
fn lex_keeps_trivia_so_texts_give_source() {
    let source = b"//! file\n/// item\nconst x := 1; // end\n";
    let tokens = lex(source);
    let joined: Vec<u8> = tokens.items(source).flat_map(|item| item.text.to_vec()).collect();
    assert_eq!(joined, source);
    let comments: Vec<TokenKind> = tokens.kinds.iter().copied().filter(|kind| kind.is_trivia()).collect();
    assert!(comments.contains(&TokenKind::FileComment) && comments.contains(&TokenKind::DocComment));
    assert!(comments.contains(&TokenKind::Comment));
}

#[test]
fn lex_numbers_as_one_wide_token_by_r262() {
    let source = b"0x1.8p3 2.5e-3 1_000 12km 0..5 pair.1.2";
    let tokens = lex(source);
    let texts = significant_texts(&tokens, source);
    assert_eq!(texts, ["0x1.8p3", "2.5e-3", "1_000", "12km", "0", "..", "5", "pair", ".", "1", ".", "2"]);
}

#[test]
fn lex_hex_member_call_hex_float_and_member_digit_by_r262() {
    let cases: &[(&[u8], &[&str])] = &[
        (b"0xFF.abs()", &["0xFF", ".", "abs", "(", ")"]),
        (b"0x1.FFFFFEp127", &["0x1.FFFFFEp127"]),
        (b"0x1p-126", &["0x1p-126"]),
        (b"x.0", &["x", ".", "0"]),
    ];
    for (source, expected) in cases {
        assert_eq!(significant_texts(&lex(source), source), *expected, "{}", String::from_utf8_lossy(source));
    }
}

#[test]
fn lex_invalid_bytes_as_error_tokens_without_panic() {
    let source = [0xFF, b'x', 0xC0, b'"', 0xFF, b'"'];
    let tokens = lex(&source);
    assert_eq!(tokens.kinds[0], TokenKind::InvalidUtf8);
    assert_eq!(tokens.kind(TokenIndex(3)), TokenKind::String, "invalid UTF-8 inside a string stays in it");
}

#[test]
fn scope_line_missing_reports_n0001_whose_fix_inserts_the_stem() {
    let source = b"//! doc\nconst x := 1;\n";
    let tokens = lex(source);
    let diagnostic = scope_line_missing(&tokens, source, FileId(0), "N0001").expect("the scope line is missing");
    assert_eq!(diagnostic.code, Code::MissingScopeLine);
    let edit = &diagnostic.edits[0];
    assert_eq!(
        (edit.applicability, edit.span.start, edit.text.as_str()),
        (Applicability::Certain, 8, "scope N0001;\n\n")
    );
    assert!(scope_line_missing(&lex(HELLO), HELLO, FileId(0), "main").is_none());
}

#[test]
fn r027_declarations_and_statements_end_with_semicolon_unless_a_block_ends_them() {
    let platform = platform_with_std(Seed(0));
    platform.files.write(Path::new(GEOMETRY_PATH), GEOMETRY_FIELDS).expect("the simulated file system writes");
    let ended = br#"scope main;

const LIMIT: u32 = 3;

const Pair := struct {
    left: u32;
    right: u32;
};

const Shape := union {
    circle: u32;
    empty;
};

const geometry := scope "geometry";

const main := fn() {
    let mut count: u32 = 0;
    switch count == LIMIT {
        case true {}
        case false {}
    }
    loop limit iterations 3 {
        break;
    }
    block:done {
        break done;
    }
    {
        count = 1;
    }
};
"#;
    let (_, code, diagnostics) = check_run(&platform, ended);
    assert_eq!(
        (code, diagnostics.len()),
        (0, 0),
        "every declaration ends with `;`, block statements need none: {diagnostics:?}"
    );
    let unended: &[(&[u8], &str, &str)] = &[
        (b"scope main;\n\nconst LIMIT: u32 = 3 const NEXT: u32 = 4;\n", "const LIMIT", "a number"),
        (
            b"scope main;\n\nconst Pair := struct { left: u32; right: u32; } const NEXT: u32 = 4;\n",
            "const Pair",
            "a struct",
        ),
        (
            b"scope main;\n\nconst Shape := union { circle: u32; empty; } const NEXT: u32 = 4;\n",
            "const Shape",
            "a union",
        ),
        (
            b"scope main;\n\nconst geometry := scope \"geometry\" const NEXT: u32 = 4;\n",
            "const geometry",
            "a scope import",
        ),
        (b"scope main;\n\nconst main := fn() {} const NEXT: u32 = 4;\n", "const main", "a function with its body"),
        (b"scope main;\n\nconst Pair := struct { left: u32; right: u32 };\n", "const Pair", "a struct field"),
        (
            b"scope main;\n\nconst main := fn() {\n    let count: u32 = 0 let other: u32 = 1;\n};\n",
            "let count",
            "a statement",
        ),
    ];
    for (source, needle, what) in unended {
        check_one_error(&platform, source, needle, &format!("{what} without its `;`"));
    }
}

/// The reserved words of R-122: the core's, then `std/core`'s, all but `limit`, which R-270 reads as a variable
/// where it leads no form.
const RESERVED_WORDS: &[&str] = &[
    "scope", "const", "let", "mut", "pub", "fn", "struct", "union", "distinct", "switch", "case", "loop", "break",
    "continue", "return", "defer", "asm", "quote", "requires", "block", "enum", "if", "else", "while", "for", "in",
    "unroll", "and", "or", "not", "is", "with", "tail", "true", "false",
];

/// Asserts a check that exits 1 with its every error on `line`, one of them at `column` when one is given.
fn errors_on_line_assert(case: &str, code: u8, diagnostics: &[serde_json::Value], line: u64, column: Option<u64>) {
    let positions = primary_positions(diagnostics);
    assert_eq!(code, 1, "{case} exits 1: {diagnostics:?}");
    assert!(!positions.is_empty() && positions.iter().all(|&(at, _)| at == line), "{case}: {positions:?}");
    if let Some(column) = column {
        assert!(positions.contains(&(line, column)), "{case} has an error at {line}:{column}: {positions:?}");
    }
}

#[test]
fn r122_identifiers_are_ascii_letters_digits_and_underscores() {
    let platform = platform_with_std(Seed(0));
    let names = b"scope main;\n\nconst _hidden: u32 = 1;\nconst count_2: u32 = 2;\nconst Reading_Total: u32 = 3;\n";
    let (_, code, diagnostics) = check_run(&platform, names);
    assert_eq!((code, diagnostics.len()), (0, 0), "ASCII names check: {diagnostics:?}");
    let accented = "scope main;\n\nconst caf\u{e9}: u32 = 1;\n";
    let (_, code, diagnostics) = check_run(&platform, accented.as_bytes());
    errors_on_line_assert("a non-ASCII letter in a name", code, &diagnostics, 3, Some(10));
    let greek = "scope main;\n\nconst \u{3b1}lpha: u32 = 1;\n";
    let (_, code, diagnostics) = check_run(&platform, greek.as_bytes());
    errors_on_line_assert("a name opening with a non-ASCII letter", code, &diagnostics, 3, Some(7));
}

#[test]
fn r122_reserved_words_are_no_names_and_limit_words_are() {
    let platform = platform_with_std(Seed(0));
    for word in RESERVED_WORDS {
        let source = format!("scope main;\n\nconst {word}: u32 = 1;\n");
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        errors_on_line_assert(&format!("`{word}` as a name"), code, &diagnostics, 3, None);
    }
    let words = b"scope main;\n\nconst iterations: u32 = 1;\nconst calls: u32 = 2;\nconst iffy: u32 = 3;\n";
    let (_, code, diagnostics) = check_run(&platform, words);
    assert_eq!((code, diagnostics.len()), (0, 0), "`iterations`, `calls` and `iffy` are names: {diagnostics:?}");
}

#[test]
fn r122_comments_run_to_the_line_end_and_none_is_a_block() {
    let platform = platform_with_std(Seed(0));
    let commented =
        b"//! The file.\n// Above the scope line.\nscope main;\n\n/// The count.\nconst count: u32 = 1; // \
trailing /* not a block */\n// A line of its own. */\n";
    let (_, code, diagnostics) = check_run(&platform, commented);
    assert_eq!((code, diagnostics.len()), (0, 0), "line comments check: {diagnostics:?}");
    let block = b"scope main;\n\n/* a block */\nconst count: u32 = 1;\n";
    let (_, code, diagnostics) = check_run(&platform, block);
    errors_on_line_assert("a block comment", code, &diagnostics, 3, None);
}

#[test]
fn r262_malformed_number_is_an_error_at_its_first_wrong_byte() {
    let platform = platform_with_std(Seed(0));
    let declaration = "const value: u32 = ";
    let literal_column = declaration.len() as u64 + 1;
    let malformed: &[(&str, u64)] = &[
        ("12km", 2),
        ("1.5f32", 3),
        ("0b102", 4),
        ("0o78", 3),
        ("0xFG", 3),
        ("1__000", 1),
        ("1_", 1),
        ("0x_FF", 2),
        ("12_e3", 2),
    ];
    for (literal, wrong) in malformed {
        let source = format!("scope main;\n\n{declaration}{literal};\n");
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((code, diagnostics.len()), (1, 1), "{literal} is one error: {diagnostics:?}");
        let span = primary_span(&diagnostics[0]);
        let wrong_column = literal_column + wrong;
        assert_eq!(
            (span["line"].as_u64(), span["column"].as_u64()),
            (Some(3), Some(wrong_column)),
            "the error on {literal} starts at its first wrong byte: {span}"
        );
        let byte = char::from(literal.as_bytes()[*wrong as usize]);
        let message = diagnostics[0]["message"].as_str().expect("a message");
        assert!(
            message.contains(&format!("`{byte}`")),
            "the error on {literal} names its wrong byte `{byte}`: {message}"
        );
    }
}

#[test]
fn r262_leading_zero_bare_dots_and_suffixes_are_errors_with_a_fix() {
    let platform = platform_with_std(Seed(0));
    let fixed: &[(&str, &str, &str)] = &[("u32", "0755", "0o755"), ("u32", "5.", "5.0"), ("u8", ".5", "0.5")];
    for (type_name, literal, fix) in fixed {
        let source = format!("scope main;\n\nconst value: {type_name} = {literal};\n");
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((code, diagnostics.len()), (1, 1), "{literal} is one error: {diagnostics:?}");
        assert_eq!(primary_positions(&diagnostics)[0].0, 3, "the error on {literal} is on its line");
        let edited = edits_apply(source.as_bytes(), &diagnostics[0]);
        let expected = format!("scope main;\n\nconst value: {type_name} = {fix};\n");
        assert_eq!(String::from_utf8_lossy(&edited), expected, "the fix of {literal} writes {fix}");
    }
    let (_, code, diagnostics) =
        check_run(&platform, b"scope main;\n\nconst mode: u32 = 0o755;\nconst five: u32 = 5.0;\n");
    assert_eq!((code, diagnostics.len()), (0, 0), "the fixed spellings check: {diagnostics:?}");
    let suffixed: &[(&str, &str)] = &[("12km", ".(12)"), ("1.5f32", ".(1.5)")];
    for (literal, conversion) in suffixed {
        let source = format!("scope main;\n\nconst value: u32 = {literal};\n");
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((code, diagnostics.len()), (1, 1), "{literal} is one error: {diagnostics:?}");
        let edits = diagnostics[0]["edits"].as_array().expect("a diagnostic carries its edits");
        assert!(
            edits.iter().any(|edit| edit["text"].as_str().is_some_and(|text| text.contains(conversion))),
            "the fix of {literal} writes a conversion `T{conversion}`: {edits:?}"
        );
    }
}

const TALLY_PATH: &str = "/project/tally.nl";

#[test]
fn r238_only_comments_stand_above_the_scope_line() {
    let platform = platform_with_std(Seed(0));
    let commented = b"//! The tally.\n// A note.\n\nscope tally;\n\nconst count: u32 = 1;\n";
    let (code, diagnostics) = check_path(&platform, TALLY_PATH, commented);
    assert_eq!((code, diagnostics.len()), (0, 0), "`//!` and `//` stand above the scope line: {diagnostics:?}");
    let documented = b"/// The tally.\nscope tally;\n\nconst count: u32 = 1;\n";
    let (code, diagnostics) = check_path(&platform, TALLY_PATH, documented);
    errors_on_line_assert("`///` above the scope line", code, &diagnostics, 1, Some(1));
    let above: &[&[u8]] = &[
        b"const count: u32 = 1;\n",
        b"const count: u32 = 1;\nscope tally;\n",
        b"@single\nscope tally;\n\nconst count: u32 = 1;\n",
    ];
    for source in above {
        let (code, diagnostics) = check_path(&platform, TALLY_PATH, source);
        let case = String::from_utf8_lossy(source);
        assert_eq!(code, 1, "{case:?} is an error: {diagnostics:?}");
        let first = primary_positions(&diagnostics).iter().position(|&position| position == (1, 1));
        let first = first.unwrap_or_else(|| panic!("{case:?}: an error is at what stands first: {diagnostics:?}"));
        let edited = edits_apply(source, &diagnostics[first]);
        assert!(edited.starts_with(b"scope tally;\n"), "{case:?}: the fix inserts `scope tally;` first");
    }
    let missing = b"// A note.\nconst count: u32 = 1;\n";
    let (code, diagnostics) = check_path(&platform, TALLY_PATH, missing);
    assert_eq!((code, diagnostics.len()), (1, 1), "a missing scope line is one error: {diagnostics:?}");
    assert_eq!(primary_positions(&diagnostics), [(2, 1)], "the error is at the first declaration");
    let edited = edits_apply(missing, &diagnostics[0]);
    assert!(edited.starts_with(b"// A note.\nscope tally;\n"), "the fix goes below the comments");
    let (code, diagnostics) = check_path(&platform, TALLY_PATH, &edited);
    assert_eq!((code, diagnostics.len()), (0, 0), "the fixed file checks: {diagnostics:?}");
}

#[test]
fn r238_the_file_is_its_scope_body_and_its_name_binds_nothing_inside() {
    let platform = platform_with_std(Seed(0));
    let body = b"scope tally;\n\nconst count: u32 = 1;\n\nconst total := fn() -> u32 {\n    return count;\n};\n";
    let (code, diagnostics) = check_path(&platform, TALLY_PATH, body);
    assert_eq!((code, diagnostics.len()), (0, 0), "the file's declarations are its scope's: {diagnostics:?}");
    let named = b"scope tally;\n\nconst count: u32 = 1;\n\nconst total := fn() -> u32 {\n    return tally.count;\n};\n";
    let (code, diagnostics) = check_path(&platform, TALLY_PATH, named);
    assert_eq!((code, diagnostics.len()), (1, 1), "`tally` names nothing in tally.nl: {diagnostics:?}");
    assert_eq!(primary_positions(&diagnostics), [(6, 12)], "the error is at `tally`");
}

#[test]
fn r257_spacing_decides_fixity_of_ranges_and_unspaced_runs_are_infix() {
    let declarations = "const counts := fn(values: u32[4], first: Range(u64), second: Range(u64)) -> u64 {\n    \
                        return values[first].count + values[second].count;\n};\n\n";
    let locals = "    let values: u32[4] = .{ 10, 20, 30, 40 };\n    let middle := values[1..3];\n    \
                  let start: u64 = 1;\n    let two: u32 = 2;\n    let three: u32 = 3;\n    let four: u32 = 4;\n    \
                  let tail := (1..);\n    let head := (..3);\n    let rest := 2..;\n";
    let cases: &[(&str, &str)] = &[
        ("values[1..].count == 3", "postfix before a bracket"),
        ("values[..3].count == 3", "prefix after a bracket"),
        ("values[1..3].count == 2", "infix touching both sides"),
        ("values[1 .. 3].count == 2", "infix spaced on both sides"),
        ("values[..].count == 4", "nullary between brackets"),
        ("middle[0] == 20", "the infix slice starts at its start"),
        ("values[start+1..].count == 2", "unspaced infix inside a postfix operand"),
        ("(two+three*four) == 14", "unspaced infix chain"),
        ("(four-two) == 2", "one run, one subtraction"),
        ("(two*three) == 6", "one run, one multiplication"),
        ("values[tail].count == 3", "postfix before a closing parenthesis"),
        ("values[head].count == 3", "prefix after an opening parenthesis"),
        ("values[rest].count == 2", "postfix before a semicolon"),
        ("values[(..)].count == 4", "nullary between parentheses"),
        ("counts(values,..,..) == 8", "nullary after a comma, before a comma and before a parenthesis"),
    ];
    let (source, expected) = report_program(declarations, locals, cases);
    let run = program_run("r257_fixity", &source);
    assert_eq!(run, ProgramRun { code: 0, stdout: expected, stderr: String::new() });
}

#[test]
fn r257_a_symbol_run_is_one_token_resolved_by_its_whole_name() {
    let platform = platform_with_std(Seed(0));
    let inclusive = function_source("", "RangeInclusive(u8)", "0..=255");
    let (_, code, diagnostics) = check_run(&platform, inclusive.as_bytes());
    assert_eq!(
        (code, diagnostics.len()),
        (0, 0),
        "`..=` is one run, `.` joining after a leading `..`: {diagnostics:?}"
    );
    let unknown =
        "scope main;\n\nconst value := fn() -> s32 {\n    let mut x: s32 = 0;\n    x=-1;\n    return x;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, unknown.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "`=-` names no operator, one error: {diagnostics:?}");
    let span = primary_span(&diagnostics[0]);
    assert_eq!((span["line"].as_u64(), span["column"].as_u64()), (Some(5), Some(6)), "the error is at the run: {span}");
    let edits = diagnostic_edits(&diagnostics[0]);
    assert!(!edits.is_empty(), "the error carries its fix: {diagnostics:?}");
    assert!(edits.iter().all(|(_, _, _, applicability)| applicability == "certain"), "the fix applies: {edits:?}");
    let fixed = String::from_utf8(edits_apply(unknown.as_bytes(), &diagnostics[0])).expect("UTF-8");
    assert_eq!(fixed, unknown.replace("x=-1;", "x = -1;"), "the fix inserts the spaces");
    let misplaced: &[(&str, &str)] = &[("left +right", "a prefix `+`"), ("left+ right", "a postfix `+`")];
    for (expression, case) in misplaced {
        let source = function_source("left: u32, right: u32", "u32", expression);
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!(
            (code, diagnostics.len()),
            (1, 1),
            "`{expression}` reads {case}, which no scope declares: {diagnostics:?}"
        );
        let span = primary_span(&diagnostics[0]);
        let run = expression.find('+').expect("the run") as u64;
        assert_eq!(
            (span["line"].as_u64(), span["column"].as_u64(), span["text"].as_str()),
            (Some(4), Some(BODY_EXPRESSION_COLUMN + run), Some("+")),
            "the error on `{expression}` is at the run `+`: {span}"
        );
    }
    let expression = "start-.ticks";
    let source = function_source("start: u32", "u32", expression);
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    assert_eq!(
        (code, diagnostics.len()),
        (1, 1),
        "`-` followed by `.` is a postfix `-`, which no scope declares, one error: {diagnostics:?}"
    );
    let span = primary_span(&diagnostics[0]);
    let run = expression.find('-').expect("the run") as u64;
    assert_eq!(
        (span["line"].as_u64(), span["column"].as_u64(), span["text"].as_str()),
        (Some(4), Some(BODY_EXPRESSION_COLUMN + run), Some("-")),
        "the error is at the run `-`, the `.` staying out of it: {span}"
    );
}

#[test]
fn r257_colon_leads_a_run_only_when_a_symbol_character_touches_it() {
    let platform = platform_with_std(Seed(0));
    let expression = "x:>y";
    let source = function_source("x: u32, y: u32", "b8", expression);
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "`:>` is one run naming no operator, one error: {diagnostics:?}");
    let span = primary_span(&diagnostics[0]);
    let run = expression.find(':').expect("the run") as u64;
    assert_eq!(
        (span["line"].as_u64(), span["column"].as_u64()),
        (Some(4), Some(BODY_EXPRESSION_COLUMN + run)),
        "the error is at the run `:>`: {span}"
    );
    let unspaced = "scope main;\n\nconst value := fn(x:u32) -> u32 {\n    let copy:u32 = x;\n    let same:=copy;\n    \
                    return same;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, unspaced.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "`x:u32` annotates and `:=` declares, unspaced: {diagnostics:?}");
}

#[test]
fn r257_a_dot_spaced_on_its_left_starts_an_operand_and_a_touching_one_is_member_access() {
    let platform = platform_with_std(Seed(0));
    let source = "scope main;\n\nconst Clock := struct { ticks: u32; };\n\n\
const value := fn(maybe: Option(u32)) -> u32 {\n    let start: Clock = .{ ticks = 1 };\n    \
let mut result: u32 = start.ticks;\n    switch maybe {\n        case .some(inner) { result = inner; }\n        \
case .none { result = start.ticks; }\n    }\n    return result;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    assert_eq!(
        (code, diagnostics.len()),
        (0, 0),
        "`.{{`, `.some` and `.none` are operands and `start.ticks` a field: {diagnostics:?}"
    );
    let broken: &[(&str, &str)] = &[
        ("start .ticks", "a `.` spaced on its left"),
        ("start\n        .ticks", "a chain broken before `.` onto a new line"),
    ];
    for (expression, case) in broken {
        let source = format!(
            "scope main;\n\nconst Clock := struct {{ ticks: u32; }};\n\nconst value := fn(start: Clock) -> u32 {{\n    \
             return {expression};\n}};\n"
        );
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((code, diagnostics.len()), (1, 1), "{case} starts the operand `.ticks`, one error: {diagnostics:?}");
        let line = 6 + expression.matches('\n').count() as u64;
        let span = primary_span(&diagnostics[0]);
        assert_eq!(span["line"].as_u64(), Some(line), "the error on {case} is at the operand `.ticks`: {span}");
    }
}

#[test]
fn r257_any_word_after_a_dot_is_a_field_name() {
    let platform = platform_with_std(Seed(0));
    let source = "scope main;\n\nconst Clock := struct { ticks: u32; };\n\nconst Game := struct { last: Clock; };\n\n\
const Clock.or := fn(clock: Clock, fallback: u32) -> u32 {\n    return clock.ticks + fallback;\n};\n\n\
const Clock.not := fn(clock: Clock) -> u32 {\n    return clock.ticks;\n};\n\n\
const value := fn(game: Game, now: u32) -> u32 {\n    return game.last.or(now) + game.last.not();\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    assert_eq!(
        (code, diagnostics.len()),
        (0, 0),
        "`or` and `not` after `.` name the attached functions, not the operators: {diagnostics:?}"
    );
    let unattached = source.replace("game.last.not()", "game.last.and()");
    let (_, code, diagnostics) = check_run(&platform, unattached.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "`.and` names a field `Clock` lacks, one error: {diagnostics:?}");
    let span = primary_span(&diagnostics[0]);
    let column = "    return game.last.or(now) + game.last.".len() as u64 + 1;
    assert_eq!(
        (span["line"].as_u64(), span["column"].as_u64()),
        (Some(16), Some(column)),
        "the error is at the field name `and`: {span}"
    );
}
