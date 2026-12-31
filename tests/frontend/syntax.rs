//! The lexer and the parser through their public entries, R-122, R-262, R-106, R-269, R-270, R-027, and the missing
//! scope line it reports, N0001; through `nya check`, the lexical structure and the scope line, R-122, R-262, R-238,
//! and the parser's rule that declarations and statements end with `;` unless a block ends them, R-027; the fixity
//! spacing decides, R-257, through programs built and run and `nya check`; where a braceless function literal may
//! stand, R-219.

use std::path::Path;

use frontend::diagnostic::{Applicability, Code, Diagnostic, Edit, FileId, Span};
use frontend::format::print;
use frontend::syntax::{
    NodeKind, SyntaxTree, TokenIndex, TokenKind, Tokens, lex, parse, pattern_names_check, scope_line_missing,
};
use fuzz::grammar::{Agreement, parse_compare};
use harness::sim::Seed;

use crate::check::{
    BODY_EXPRESSION_COLUMN, GEOMETRY_FIELDS, GEOMETRY_PATH, ProgramRun, check_one_error, check_path, check_run,
    diagnostic_edits, edits_apply, function_source, platform_with_std, primary_positions, primary_site, primary_span,
    program_run, report_program, with_main,
};

const HELLO: &[u8] =
    b"scope main;\n\nconst io := scope \"std/io\";\n\nconst main := fn() {\n    io.println(\"hello, world\");\n};\n";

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
        case true: {};
        case false: {};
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

/// The reserved words of R-122: the core's, then `language/core`'s, all but `limit`, which has a test of its own,
/// `r122_limit_is_no_name_anywhere`.
const RESERVED_WORDS: &[&str] = &[
    "scope", "const", "let", "mut", "pub", "fn", "struct", "union", "distinct", "switch", "case", "loop", "break",
    "continue", "return", "defer", "asm", "quote", "requires", "block", "enum", "as", "if", "else", "while", "for",
    "in", "unroll", "and", "or", "not", "is", "with", "tail", "true", "false",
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
fn r122_a_padded_name_is_the_joined_name() {
    let platform = platform_with_std(Seed(0));
    let source = br"scope main;

const Point := struct { x\    _1: u32; second_1: u32; };
const Point.add\   _up := fn(point: Point) -> u32 { return point.x_1 + point.sec\ ond\ _1; };
const main := fn() {
    let position_x: u32 = 1;
    let size\   _x: u32 = 2;
    let point := Point.{ x_1 = position\ _x, second\  _1 = size_x };
    let total: u32 = point.add_up();
};
";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (0, 0), "both spellings are one name: {diagnostics:?}");
    let unknown = b"scope main;\n\nconst a: u32 = to\\   tal;\n";
    let (_, code, diagnostics) = check_run(&platform, unknown);
    errors_on_line_assert("an unknown padded name", code, &diagnostics, 3, Some(16));
    let message = diagnostics[0]["message"].as_str().expect("an error has a message");
    assert!(message.contains("`total`"), "the message prints the joined name: {message}");
    let twice = b"scope main;\n\nconst first_x: u32 = 1;\nconst first\\ _x: u32 = 1;\n";
    let (_, code, diagnostics) = check_run(&platform, twice);
    assert_eq!((code, diagnostics.len()), (1, 1), "one name is declared twice: {diagnostics:?}");
}

#[test]
fn r122_padding_is_spaces_with_the_rest_of_a_name_behind() {
    let platform = platform_with_std(Seed(0));
    let cases = [
        (r"size\_x", "spaces stand behind the `\\` that pads a name"),
        (r"si\ ze\_x", "spaces stand behind the `\\` that pads a name"),
        ("size\\\t_x", "spaces alone pad a name, no tab"),
        ("size\\  \n", "the rest of the name stands behind its padding, on the same line"),
        (r"size\  ", "the rest of the name stands behind its padding, on the same line"),
        (r"a\_b\_c", "spaces stand behind the `\\` that pads a name"),
        (r"a\_b\ c\_d", "spaces stand behind the `\\` that pads a name"),
        (r"re\ turn", "a reserved word and the prefix of a literal take no padding"),
    ];
    for (name, message) in cases {
        let source = format!("scope main;\n\nconst {name}: u32 = 1;\n");
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        errors_on_line_assert(name, code, &diagnostics, 3, Some(7));
        let messages: Vec<_> = diagnostics.iter().map(|error| &error["message"]).collect();
        assert_eq!(messages, [message], "{name:?} is one error that says why");
    }
}

/// A pattern compares with a constant that it names, R-212, and binds a name that is none, whichever way it is padded.
#[test]
fn r122_a_padded_constant_in_a_pattern_is_the_constant() {
    let source = |pattern: &str| {
        format!(
            "scope main;\n\nconst LIMIT_X: u32 = 3;\nconst Point := struct {{ x: u32; y: u32; }};\nconst f := fn(p: \
             Point) -> u32 {{\n    return switch p {{ case .{{ x {pattern}, y = _ }}: 1; case _: 2; }};\n}};\n"
        )
    };
    let platform = platform_with_std(Seed(0));
    for pattern in [r"= LIMIT\ _X", r"= LIM\   IT\ _X", r"= whole @ LIMIT\ _X"] {
        let source = source(pattern);
        let (_, _, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!(diagnostics.len(), 0, "`{pattern}` compares with the constant: {diagnostics:?}");
        assert_eq!(pattern_name_errors(&source), [], "`{pattern}`");
    }
    assert_eq!(pattern_name_errors(&source(r"= LIMIT\ _Y")), [Code::PatternNameInvalid], "no constant has the name");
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
fn r122_limit_is_no_name_anywhere() {
    let platform = platform_with_std(Seed(0));
    let named = [
        ("a constant", "const limit: u32 = 1;"),
        ("a function", "const limit := fn() {};"),
        ("a local", "const main := fn() { let limit: u32 = 1; };"),
        ("a parameter", "const same := fn(limit: u32) -> u32 { return 1; };"),
        ("a field", "const Range := struct { limit: u32; };"),
        ("an operand", "const above := fn(count: u32) -> b8 { return count > limit; };"),
        ("a loop's label", "const main := fn() { loop:limit limit iterations 3 { break; } };"),
    ];
    for (what, declaration) in named {
        let source = format!("scope main;\n\n{declaration}\n");
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        let column = declaration.find("limit").expect("the declaration writes `limit`") as u64 + 1;
        errors_on_line_assert(&format!("`limit` as {what}"), code, &diagnostics, 3, Some(column));
    }
    let clause = b"scope main;\n\nconst main := fn() {\n    let bound: u64 = 3;\n    loop limit iterations bound {\n        break;\n    }\n};\n";
    let (_, code, diagnostics) = check_run(&platform, clause);
    assert_eq!((code, diagnostics.len()), (0, 0), "`limit` opens a loop's clause: {diagnostics:?}");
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

/// The integer literals of R-262 alone, in a constant and, one negated, in a body: each error starts at the first wrong
/// byte, one byte long, and names it; a prefix without digits has none and stands at the whole literal.
#[test]
fn malformed_integer_stands_at_its_first_wrong_byte() {
    let platform = platform_with_std(Seed(0));
    let cases = [
        ("0b12", 3, 1, "`2` is no binary digit"),
        ("0o78", 3, 1, "`8` is no octal digit"),
        ("0xFG", 3, 1, "`G` is no hexadecimal digit"),
        ("12km", 2, 1, "`k` is no decimal digit"),
        ("1__0", 1, 1, "`_` stands only between two digits"),
        ("1_km", 1, 1, "`_` stands only between two digits"),
        ("0km", 1, 1, "`k` is no decimal digit"),
        ("0755", 0, 1, "a decimal literal starts with no `0`; `0o` starts an octal one"),
        ("0x", 0, 2, "`0x` has no digits after its prefix"),
    ];
    for (literal, offset, length, message) in cases {
        for declaration in ["const value: s32 = ", "const f := fn() { let value: s32 = -"] {
            let end = if declaration.contains('{') { "; };" } else { ";" };
            let source = format!("scope main;\n\n{declaration}{literal}{end}\n");
            let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
            assert_eq!((code, diagnostics.len()), (1, 1), "{source}: {diagnostics:?}");
            let span = primary_span(&diagnostics[0]);
            let column = declaration.len() as u64 + 1 + offset;
            let place = ["line", "column", "end_line", "end_column"].map(|field| span[field].as_u64());
            assert_eq!(place, [Some(3), Some(column), Some(3), Some(column + length)], "{source}");
            assert_eq!(diagnostics[0]["message"], message, "{source}");
        }
    }
}

#[test]
fn r262_leading_zero_bare_dots_and_suffixes_are_errors_with_a_fix() {
    let platform = platform_with_std(Seed(0));
    let fixed: &[(&str, &str, &str)] = &[("u32", "5.", "5.0"), ("u8", ".5", "0.5")];
    for (type_name, literal, fix) in fixed {
        let source = format!("scope main;\n\nconst value: {type_name} = {literal};\n");
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((code, diagnostics.len()), (1, 1), "{literal} is one error: {diagnostics:?}");
        assert_eq!(primary_positions(&diagnostics)[0].0, 3, "the error on {literal} is on its line");
        let edited = edits_apply(source.as_bytes(), &diagnostics[0]);
        let expected = format!("scope main;\n\nconst value: {type_name} = {fix};\n");
        assert_eq!(String::from_utf8_lossy(&edited), expected, "the fix of {literal} writes {fix}");
    }
    let readings: &[(&str, &[&str])] =
        &[("0755", &["755", "0o755"]), ("0010", &["10", "0o10"]), ("0089", &["89"]), ("00.5", &["0.5"])];
    for (literal, fixes) in readings {
        let source = format!("scope main;\n\nconst value: u32 = {literal};\n");
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((code, diagnostics.len()), (1, 1), "{literal} is one error: {diagnostics:?}");
        let start = source.find(literal).expect("the literal stands in the source");
        let suggested = |fix: &&str| (start, start + literal.len(), (*fix).to_owned(), "suggested".to_owned());
        let expected: Vec<_> = fixes.iter().map(suggested).collect();
        assert_eq!(diagnostic_edits(&diagnostics[0]), expected, "each reading of {literal} is a fix of its own");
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
    let declarations = "const counts := fn(a: RangeFull, b: RangeFull, values: u32[4], c: RangeFull) -> u64 {\n    \
                        return values[a].count + values[b].count + values[c].count;\n};\n\n";
    let locals = "    let values: u32[4] = .{ 10, 20, 30, 40 };\n    let middle := values[1..3];\n    \
                  let start: u64 = 1;\n    let two: u32 = 2;\n    let three: u32 = 3;\n    let four: u32 = 4;\n    \
                  let last := (1..);\n    let head := (..3);\n    let rest := 2..;\n";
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
        ("values[last].count == 3", "postfix before a closing parenthesis"),
        ("values[head].count == 3", "prefix after an opening parenthesis"),
        ("values[rest].count == 2", "postfix before a semicolon"),
        ("counts(..,..,values,..) == 12", "nullary after a parenthesis, between commas and before a parenthesis"),
    ];
    let (source, expected) = report_program(declarations, locals, cases);
    let run = program_run("r257_fixity", &source);
    assert_eq!(run, ProgramRun { code: 0, stdout: expected, stderr: String::new() });
}

#[test]
fn r257_a_brace_or_a_semicolon_beside_an_operator_is_space() {
    let kinds_of = |statement: &str| {
        let source = body_of_main(statement);
        assert_eq!(parse_compare(source.as_bytes()), Ok(Agreement::Accepted), "{statement}");
        let tree = parse(source.as_bytes(), FileId(0), "main");
        assert!(tree.diagnostics.is_empty(), "{statement}: {:?}", tree.diagnostics);
        tree.kinds
    };
    for (touching, spaced) in [
        ("let a := Pair.{-x, 1};", "let a := Pair.{ -x, 1 };"),
        ("let a := Pair.{1, ..};", "let a := Pair.{ 1, .. };"),
        ("let a := Pair.{..};", "let a := Pair.{ .. };"),
        ("let a := Pair.{b, 2..};", "let a := Pair.{ b, 2.. };"),
        ("let a := do {-x};", "let a := do { -x };"),
        ("let a := do {b();-x};", "let a := do { b(); -x };"),
    ] {
        assert_eq!(kinds_of(touching), kinds_of(spaced), "{touching}");
    }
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
let mut result: u32 = start.ticks;\n    switch maybe {\n        case .some(inner): { result = inner; };\n        \
case .none: { result = start.ticks; };\n    }\n    return result;\n};\n";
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

/// Snippets of LANGUAGE_SPEC's examples, every grammar form of the core: each parses with no error but N0001.
pub const CORPUS: &[&str] = &[
    r#"// std/job.nl
scope job(workers_max: u64 = 8) requires workers_max > 0;

const thread := scope "std/thread";

@opaque
pub const Pool := struct { workers: thread.Thread[workers_max]; };

// an importer
const job := scope "std/job"(.{ workers_max = 32 });
"#,
    r#"const Direction := enum u8 {
    north;
    east;
    south;
    west;
};

const Shape := union {
    circle: Circle;
    rectangle: Rectangle;
    triangle: struct { base: f32; height: f32; };
    point;
};

const Shape.kind_name := fn(shape: Shape) -> String {
    return switch shape {
        case .circle(.{ radius }) if radius < 1: { "dot" };
        case .circle(_): { "circle" };
        case .rectangle(.{ width, height }) if width == height: { "square" };
        case .rectangle(_), .triangle(_): { "polygon" };
        case .point: { "point" };
    };
};
"#,
    r#"pub const Option := union(T: type) {
    none;
    @implicit some: T;
};

pub const type.(?_) := fn(T: type) -> type {
    return Option(T);
};

pub const Option.(_?) := fn(option: Option($T)) -> Branch(T, void) {
    return switch option {
        case .some(value): { .proceed(value) };
        case .none: { .stop(.{}) };
    };
};

const number_parse := fn(digits: String) -> Result(u32, union { empty; not_a_digit: u8; }) {
    if digits.count == 0 {
        return .error(.empty);
    }
    let mut total: u32 = 0;
    for byte in digits.bytes() {
        let .some(digit) := digit_value(byte) else {
            return .error(.not_a_digit(byte));
        };
        total = total * 10 + digit;
    }
    return total;
};
"#,
    r#"const Weighted := struct {};
const Weighted.weight: fn(item: *Self) -> u32;

const Entity.weight := fn(entity: *Entity) -> u32 {
    return entity.health;
};

const weight_max := fn(items: Slice(*$T)) -> u32
requires T: Weighted
{
    return (items |> iter.map(fn(item) item.weight()) |> iter.max()).or(0);
};
"#,
    r#"const Score := distinct u8 requires value <= SCORE_MAX;

const Tank := struct {
    capacity: u32;
    level: u32 = 0;
} requires level <= capacity and (capacity > 0 or level == 0);

let mut health: u32 = HEALTH_MAX requires health <= HEALTH_MAX;
health -= 30;

const clamp := fn(value: s32, low: s32, high: s32) -> clamped: s32
requires low <= high and low <= clamped and clamped <= high
{
    return math.max(low, math.min(value, high));
};

const divide := fn(dividend: u64, divisor: u64) -> (quotient: u64, remainder: u64)
requires divisor > 0 and quotient * divisor + remainder == dividend and remainder < divisor
{
    return (dividend / divisor, dividend % divisor);
};
"#,
    r#"const squares_fill := fn(squares: Slice(*mut u64), first: u64, tally: thread.Mutex(u64)) {
    for index in 0..squares.count {
        squares[index] = (first + index) * (first + index);
    }
    tally.locked(fn[squares](total) { *total += squares.count; });
};

const threads_tour := fn() -> Result(void, error.Error) {
    let tally := thread.Mutex.create(u64, 0)!;
    defer tally.destroy();

    let mut squares: u64[64] = .{};
    let (low, high) := slice.split_at_mut(squares[..], 32);
    thread.group(fn[low, high, tally](workers) -> Result(void, error.Error) {
        workers.spawn(.{ name = "low", context = context.for_thread(.{}) }, fn[low, tally]() {
            squares_fill(low, 0, tally);
        })!;
        workers.spawn(.{ name = "high", context = context.for_thread(.{}) }, fn[high, tally]() {
            squares_fill(high, 32, tally);
        })!;
    })!;
};
"#,
    r#"const build := scope "std/build"; // `build.target` and `build.mode`, R-197

const cycles_read := fn() -> u64 {
    return switch build.target.arch {
        case .x86_64: {
            let (low, high) := asm(.x86_64)[out low: u32 = eax, out high: u32 = edx] { "rdtsc" };
            let high_wide: u64 = high;
            (high_wide << 32) | low
        };
        case .aarch64: {
            asm(.aarch64)[out ticks: u64 = x0] { "mrs x0, cntvct_el0" }
        };
        case _: {
                        context.profiler.now()
        };
    };
};
"#,
    r#"const Expr.evaluate := fn(expr: *Expr) -> f64
limit depth TREE_DEPTH_MAX
{
    return switch *expr {
        case .number(value): { value };
        case .negate(inner): { -inner.evaluate() };
        case .add(.{ left, right }): { left.evaluate() + right.evaluate() };
        case .multiply(.{ left, right }): { left.evaluate() * right.evaluate() };
    };
};

const triangle := fn(count: u64, total: u64) -> u64 {
    if count == 0 {
        return total;
    }
    return tail triangle(count - 1, total + count);
};

let mut remaining: u32 = 10;
while remaining > 0 limit iterations QUEUE_COUNT_MAX {
    remaining -= 1;
}
"#,
    r#"// Trimmed from `language/core`.
pub const Array := struct(T: type, count: u64) {
    items: meta.storage(T, count);
};

pub const Slice := struct(P: type) {
    start: P = meta.dangling(P);
    count: u64 = 0;
};

// Any integer indexes; a negative one fails the bound like one past the end.
pub const Array.(_[_]) := fn(array: *Array($T, $count), index: $I) -> *T
requires I: Integer
{
    let at := convert.checked(u64, index).or(count);
    if at >= count {
        meta.trap(.bounds, f"index {index} past count {count}");
    }
    return meta.element(meta.storage_start(&array.items), at);
};

pub const Array.(_[_]) := fn(array: *mut Array($T, $count), index: $I) -> *mut T
requires I: Integer
{ ... };

@precedence(.range)
pub const (_ .. _) := fn(start: $T, end: T) -> Range(T)
requires T: Addable
{
    return .{ start, end };
};

@precedence(.range)
pub const (_ ..= _) := fn(start: $T, end: T) -> RangeInclusive(T)
requires T: Addable
{
    return .{ start, end };
};
"#,
    r#"for value in &mut fixed {
    *value *= 2;
}

// `GRID` is a constant, yet `for` stays a run time loop; only `unroll for` unrolls.
let mut open_rows: u32 = 0;
for row in GRID {
    for tile in row {
        if tile == '#' {
            continue row;
        }
    }
    open_rows += 1;
}

let mut polls: u32 = 0;
for:outer _ in 0..4 {
    while true limit none {
        polls += 1;
        if polls % 3 == 0 {
            break outer;
        }
    }
}
"#,
    r#"// Trimmed from `language/core`: the walk is what the walked value's `walk` returns, and the loop's label is fresh.
pub const (for _ in _ {_}) := fn($binding: meta.Pattern, walked: $T, $body: meta.LoopBody) -> meta.Code {
    return quote {
        let mut walk := $walked.walk();
        loop limit none {
            switch walk.next() {
                case .some($binding): { $body };
                case .none: { break; };
            }
        }
    };
};

const TreeNode.walk := fn(root: *TreeNode) -> NodeWalk {
    let mut walk: NodeWalk = .{ count = 1 };
    walk.pending[0] = root;
    return walk;
};

for (place, entity) in ROSTER[..] |> iter.enumerate() {
    io.print_fields("place", .{ place, name = entity.name });
}
party.retain(fn(entity) entity.health >= 20);
let nodes := root.walk() |> iter.count();
"#,
    r#"const Price.(_ + _) := fn(left: Price, right: Price) -> Price {
    return .{ cents = left.cents + right.cents };
};

const Price.(_ * _) := fn(price: Price, count: s64) -> Price {
    return .{ cents = price.cents * count };
};

const (_ * _) := fn(count: s64, price: Price) -> Price {
    return price * count;
};

const (_ in _) := fn(value: $T, span: *Span(T)) -> b8
requires T: Ordered
{
    return value >= span.start and value < span.end;
};

total += 3 * price;
slice.sort_by(releases[..], (_ < _));
"#,
    r#"const Board.(_[_]) := fn(board: *Board, cell: Cell) -> Tile {
    return board.tiles[cell.row][cell.column];
};

const Board.(_[_] = _) := fn(board: *mut Board, cell: Cell, tile: Tile) {
    board.tiles[cell.row][cell.column] = tile;
};

board[.{ row = 1, column = 2 }] = .wall;
"#,
    r#"// Trimmed from `language/core`. `{_}` is a block operand; `meta.Code` is lazy, spliced where the template places it.
// `else _` takes a block or another `if`, so `else if` chains and `else 2` fails the build.
pub const (if _ {_} else _) := fn(condition: b8, $then: meta.Code, $otherwise: meta.Code) -> meta.Code
requires (otherwise.kind == .block or otherwise.word == "if")
{
    return quote { switch $condition { case true: { $then }; case false: { $otherwise }; } };
};

// The right side is lazy, so it runs only when the left is true.
@precedence(.and)
pub const (_ and _) := fn(left: b8, $right: meta.Code) -> meta.Code {
    return quote { switch $left { case true: { $right }; case false: { false }; } };
};
"#,
    r#"// Trimmed from `language/core`.
pub const PRECEDENCE := meta.precedence_groups(.{
    .multiply = .{ higher_than = .{ .add } },
    .add = .{ higher_than = .{ .shift } },
    .shift = .{ higher_than = .{ .range } },
    .range = .{ higher_than = .{ .annotation }, associativity = .none },
    .annotation = .{ higher_than = .{ .pipe } },
    .pipe = .{ higher_than = .{ .compare } },
    .compare = .{ higher_than = .{ .equal }, associativity = .none },
    .equal = .{ higher_than = .{ .test }, associativity = .none },
    .test = .{ higher_than = .{ .not } },
    .bit_and = .{ higher_than = .{ .bit_xor } },
    .bit_xor = .{ higher_than = .{ .bit_or } },
    .bit_or = .{ higher_than = .{ .not } },
    .not = .{ higher_than = .{ .and, .or } },
    .and = .{},
    .or = .{},
});

// Close within a relative and an absolute tolerance, as Python's `math.isclose`, so `~=` holds near zero and at scale.
@precedence(.compare)
const f32.(_ ~= _) := fn(left: f32, right: f32) -> b8 {
    return math.close(left, right);
};

let close := 0.1 + 0.2 ~= 0.3;
let empty := xs |> iter.count() == 0;
let lines := (rows |> iter.collect(memory))!;
let first := x!.bytes();
x = -1;
"#,
    r#"#context.State
const TourState := struct {
    clicks: u32 = 0;
    best_score: u32 = 0;
};

#context.Field.{ name = "counters" }
const Counters := struct {
    frames: u64 = 0;
};

const click := fn() {
    context.state.clicks += 1;
};

with context.allocator = memory {
    let mut socket := Socket.create(3);
    defer socket.close();
}
"#,
    r#"const Bounds := struct {
    minimum: f32;
    maximum: f32;
};

const Settings := struct {
    #Bounds.{ minimum = 0, maximum = 1 }
    volume: f32 = 0.8;

    fullscreen: b8 = false;
};

#Command.{ name = "quit" }
const command_quit := fn() -> noreturn {
    process.exit(0);
};

const COMMANDS := meta.tagged(Command);
"#,
    r#"const Settings.clamp := fn(settings: *mut Settings) {
    unroll for field in meta.fields(Settings) {
        if let .some(range) := meta.tag_find(field, Bounds) {
            let value := meta.field_get(*settings, field);
            meta.field_set(settings, field, math.clamp(value, range.minimum..=range.maximum));
        }
    }
};

const debugging_tour := fn() {
    let distance: f32 = 4.5;
    let visible := distance < 10;
    debug.print(meta.locals());
    io.print_fields("debugging", .{ function = meta.function().name, module = meta.module().name, visible });
};
"#,
    r#"scope build;

const .{ build, iter, meta } := scope "std";

const LAYERS: String[_] = .{ "std", "base", "simulation", "game" };

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = "game", root = "src/main.nl" });
    build.grant(builder, "src/game", .{ "std/file", "std/thread" });
    build.grant(builder, "src/simulation", .{});
    for message in build.messages(builder, game) {
        switch message {
            case .linked(artifact): { build.copy_file(builder, artifact.path, "dist/game"); };
            case _: {};
        }
    }
};

@check
const layering_check := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
        return (meta.imports(checked)
        |> iter.filter(fn(edge) layer_index(edge.target) > layer_index(edge.source))
        |> iter.map(fn(edge) meta.Diagnostic.error(edge.location, "import of a higher layer"))
        |> iter.collect(meta.arena())).or(.{});
};
"#,
    r#"// A callback looked up by name becomes a registry: a name read from a save file or the console picks the function.
const EFFECTS: registry.Entry(fn(entity: *mut Entity))[_] = .{
    .{ name = "heal", function = heal },
    .{ name = "poison", function = poison },
};

const effect_apply := fn(name: String, entity: *mut Entity) {
    if let .some(effect) := EFFECTS[..].find(name) {
        effect.function(entity);
    }
};
"#,
    r#"#test(.{ cases = 2000, seed = 0x6D61696C626F78 })
const mailbox_is_a_bounded_queue := fn(operations: Operation[OPERATIONS]) {
    let mut queue: Mailbox(u64, MAILBOX_CAPACITY) = .{};
    let mut model: u64[OPERATIONS] = .{};
    let mut model_head: u64 = 0;
    let mut model_count: u64 = 0;
    for operation in operations {
        switch operation {
            case .push(message): {
                let is_pushed := queue.push(message) is .value(_);
                assert is_pushed == (model_count < MAILBOX_CAPACITY);
                if is_pushed {
                    model[model_head + model_count] = message;
                    model_count += 1;
                }
            };
            case .pop: {
                if let .some(message) := queue.pop() {
                    assert message == model[model_head];
                    model_head += 1;
                    model_count -= 1;
                } else {
                    assert model_count == 0;
                }
            };
        }
        assert queue.count == model_count;
    }
};
"#,
    r#"@gpu.layout(.std140)
const Camera := struct {
    view_projection: f32x4x4;
};

@shader(.vertex)
const mesh_vertex := fn(vertex: Vertex, @gpu.uniform(0) camera: *Camera) -> VertexOut {
    let position: f32x4 = .{ vertex.position, 1 };
    return .{ position = camera.view_projection * position, normal = vertex.normal, color = vertex.color };
};

// Compiled while compiling, every result a constant.
const MESH_VERTEX_SPIRV := gpu.spirv(mesh_vertex);
const MESH_VERTEX_INFO := gpu.shader_info(mesh_vertex);
"#,
    r#"// A route is a function tagged with its method and path, checked against its parameters while compiling.
#http.Route.{ method = .get, path = "/todos/{id}", response = Todo, statuses = .{ .ok, .not_found } }
const todo_get := fn(exchange: *mut http.Exchange, id: TodoId) -> Result(http.Status, error.Error) {
    let .some(row) := todo_store().todos.find(exchange.memory, id)! else {
        return exchange.problem(.not_found, "no todo has that id");
    };
    let answered := row.as_todo();
    exchange.response.json(&answered)!;
    return .ok;
};

// Two routes on one method and path fail the build, and dispatch is a `switch` with a direct call per handler.
const ROUTES := meta.tagged_in(meta.module(), http.Route);
const TODOS_ROUTER := http.router("todos", ROUTES);
"#,
];

#[test]
fn parse_hello_gives_a_scope_line_and_two_declarations() {
    let tree = parse(HELLO, FileId(0), "main");
    assert!(tree.diagnostics.is_empty(), "{:?}", tree.diagnostics);
    let kinds: Vec<NodeKind> = tree.children(SyntaxTree::ROOT).map(|node| tree.kind(node)).collect();
    assert_eq!(kinds, [NodeKind::ScopeLine, NodeKind::Declaration, NodeKind::Declaration]);
    assert_eq!(print(&tree, HELLO).as_deref(), Ok(HELLO));
    let items = tree.items(HELLO);
    assert_eq!(items.len() as u32, tree.count() - 1, "every node but the root is one item");
    assert!(items.iter().any(|item| item.kind == NodeKind::Call && item.text == b"io"));
}

/// The stem of the file a snippet would be, the name its scope line states, R-238, else `main`.
pub fn stem_stated(snippet: &str) -> &str {
    let line = snippet.lines().map(str::trim).find(|line| !line.is_empty() && !line.starts_with("//")).unwrap_or("");
    let name = line.strip_prefix("scope ").unwrap_or("");
    let end =
        name.find(|character: char| !(character.is_ascii_alphanumeric() || character == '_')).unwrap_or(name.len());
    if end == 0 { "main" } else { &name[..end] }
}

/// The snippets that are statements of a body, which a file's scope does not hold, R-210.
const CORPUS_BODIES: &[usize] = &[4, 7, 9, 10, 11, 12, 14, 15];

#[test]
fn parse_spec_corpus_without_errors_and_print_it_back() {
    for (index, snippet) in CORPUS.iter().enumerate() {
        let body = CORPUS_BODIES.contains(&index).then(|| format!("const body := fn() {{\n{snippet}}};\n"));
        let snippet = body.as_deref().unwrap_or(snippet);
        let tree = parse(snippet.as_bytes(), FileId(0), stem_stated(snippet));
        let errors: Vec<String> = tree
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code != Code::MissingScopeLine)
            .map(|diagnostic| diagnostic.message.clone())
            .collect();
        assert!(errors.is_empty(), "snippet {index}: {errors:?}");
        assert!(!tree.kinds.contains(&NodeKind::Error), "snippet {index} has an error node");
        assert_eq!(print(&tree, snippet.as_bytes()).as_deref(), Ok(snippet.as_bytes()), "snippet {index}");
    }
}

#[test]
fn parse_reports_the_missing_scope_line_through_its_tree() {
    let tree = parse(b"//! doc\nconst x := 1;\n", FileId(0), "lonely");
    let codes: Vec<Code> = tree.diagnostics.iter().map(|diagnostic| diagnostic.code).collect();
    assert_eq!(codes, [Code::MissingScopeLine]);
    assert_eq!(tree.diagnostics[0].edits[0].text, "scope lonely;\n\n");
}

#[test]
fn parse_never_fails_and_keeps_every_byte() {
    let inputs: [&[u8]; 6] = [b"", b"\xff\xfe", b"scope", b"}{)(][", b"scope main;\nconst x := fn( {\n", b"\"open"];
    for input in inputs {
        let tree = parse(input, FileId(0), "main");
        assert_eq!(print(&tree, input).as_deref(), Ok(input));
        let eof = tree.tokens.count() - 1;
        assert!(tree.last_token.iter().skip(1).all(|&last| last < eof), "no node covers Eof in {input:?}");
    }
}

#[test]
fn parse_reports_nesting_past_256_levels_once_and_prints_it_back() {
    let fits = format!("scope main;\nconst x := a{};\n", ".b".repeat(256));
    assert!(parse(fits.as_bytes(), FileId(0), "main").diagnostics.is_empty(), "256 members are 256 levels");
    for depth in [257, 5000] {
        for body in [
            format!("a{}", ".b".repeat(depth)),
            format!("f{}", "()".repeat(depth)),
            format!("{}1{}", "(".repeat(depth), ")".repeat(depth)),
        ] {
            let source = format!("scope main;\nconst x := {body};\nconst y := 1;\n");
            let tree = parse(source.as_bytes(), FileId(0), "main");
            let codes: Vec<Code> = tree.diagnostics.iter().map(|diagnostic| diagnostic.code).collect();
            assert_eq!(codes, [Code::NestingTooDeep], "{depth} levels of {:?}", &body[..4]);
            assert_eq!(print(&tree, source.as_bytes()).as_deref(), Ok(source.as_bytes()));
            assert_eq!(tree.children(SyntaxTree::ROOT).count(), 3, "the scope line and both declarations stay");
        }
    }
}

#[test]
fn parse_keeps_the_next_line_after_a_missing_semicolon() {
    let source = b"scope main;\nconst a := 1 b\nconst c := 2;\n";
    let tree = parse(source, FileId(0), "main");
    let codes: Vec<Code> = tree.diagnostics.iter().map(|diagnostic| diagnostic.code).collect();
    assert_eq!(codes, [Code::UnexpectedToken]);
    let after = Span::new(FileId(0), 24, 24);
    let diagnostic = &tree.diagnostics[0];
    assert_eq!(diagnostic.primary().map(|label| label.span), Some(after), "the error stands where the `;` goes");
    let kinds: Vec<NodeKind> = tree.children(SyntaxTree::ROOT).map(|node| tree.kind(node)).collect();
    assert_eq!(kinds, [NodeKind::ScopeLine, NodeKind::Declaration, NodeKind::Error, NodeKind::Declaration]);
}

/// R-141: a `;` is certainly what is missing where the line, the block or the file ends; where the statement goes on on
/// the same line an operator or a comma may be, and `nya fix` would write another program.
#[test]
fn parse_offers_a_missing_semicolon_as_certain_only_where_the_statement_ends() {
    let cases = [
        ("let a := 1", "\nlet c := 2;\n", Applicability::Certain),
        ("let a := 1", " // c\nlet c := 2;\n", Applicability::Certain),
        ("let a := 1", "", Applicability::Certain),
        ("const f := fn() { return 1", " };\n", Applicability::Certain),
        ("const x := 1", " 2;\n", Applicability::Suggested),
        ("const x := f(a)", " b;\n", Applicability::Suggested),
        ("const f := fn() {\n    return count", ");\n};\n", Applicability::Suggested),
    ];
    for (before, rest, applicability) in cases {
        let start = format!("scope main;\n{before}");
        let source = format!("{start}{rest}");
        let tree = parse(source.as_bytes(), FileId(0), "main");
        let after = Span::new(FileId(0), start.len() as u32, start.len() as u32);
        let edits: Vec<_> = tree
            .diagnostics
            .iter()
            .flat_map(|diagnostic| &diagnostic.edits)
            .map(|edit| (edit.applicability, edit.span, edit.text.as_str()))
            .collect();
        assert_eq!(edits, [(applicability, after, ";")], "{source:?}");
    }
}

/// R-122: a `limit` that a statement goes on with, or that no word of a clause follows, is one error at that word, and
/// no `;` is offered, R-141.
#[test]
fn parse_reports_a_limit_a_statement_goes_on_with_as_reserved() {
    let cases = [
        "const f := fn() {\n    return count limit;\n};\n",
        "const f := fn() {\n    let a := count limit;\n    go();\n};\n",
        "const x := 1 limit;\nconst y := 2;\n",
        "const f := fn() {\n    loop limit { break; }\n};\n",
    ];
    for rest in cases {
        let source = format!("scope main;\n{rest}");
        let tree = parse(source.as_bytes(), FileId(0), "main");
        let start = source.find("limit").expect("the case writes `limit`") as u32;
        let reported: Vec<_> = tree
            .diagnostics
            .iter()
            .map(|diagnostic| (diagnostic.code, diagnostic.primary().map(|label| label.span), diagnostic.edits.len()))
            .collect();
        let expected = (Code::UnexpectedToken, Some(Span::new(FileId(0), start, start + 5)), 0);
        assert_eq!(reported, [expected], "{source:?}");
        assert!(tree.diagnostics[0].message.starts_with("`limit` is a reserved word"), "{source:?}");
    }
    let source = b"scope main;\nconst f := fn() {\n    loop limit 8 { break; }\n};\n";
    let tree = parse(source, FileId(0), "main");
    let messages: Vec<&str> = tree.diagnostics.iter().map(|diagnostic| diagnostic.message.as_str()).collect();
    assert_eq!(messages, ["expected `depth`, `calls`, `iterations` or `none`, found `8`"], "the clause lacks its word");
}

#[test]
fn parse_reports_a_scope_line_below_a_declaration_once() {
    let source = b"// c\nconst a := 1;\nscope main;\n";
    let tree = parse(source, FileId(0), "main");
    let codes: Vec<Code> = tree.diagnostics.iter().map(|diagnostic| diagnostic.code).collect();
    assert_eq!(codes, [Code::MissingScopeLine]);
    let kinds: Vec<NodeKind> = tree.children(SyntaxTree::ROOT).map(|node| tree.kind(node)).collect();
    assert_eq!(kinds, [NodeKind::Declaration, NodeKind::ScopeLine]);
    assert!(frontend::format::format(source, FileId(0), "main").is_ok(), "the file still formats");
}

/// The source with every `certain` edit of every diagnostic applied, the last edit first.
fn certain_edits_apply(source: &[u8], tree: &SyntaxTree) -> Vec<u8> {
    let edits = tree.diagnostics.iter().flat_map(|diagnostic| &diagnostic.edits);
    edits_applied(source, edits.filter(|edit| edit.applicability == Applicability::Certain).cloned().collect())
}

/// The source with the edits applied, the last first.
fn edits_applied(source: &[u8], mut edits: Vec<Edit>) -> Vec<u8> {
    edits.sort_by_key(|edit| (edit.span.start, edit.span.end));
    let mut fixed = source.to_vec();
    for edit in edits.iter().rev() {
        fixed.splice(edit.span.start as usize..edit.span.end as usize, edit.text.bytes());
    }
    fixed
}

#[test]
fn n0001_moves_a_scope_line_standing_below_so_the_fixed_file_parses_clean() {
    let cases: [(&[u8], &[u8]); 6] = [
        (b"@single\nscope g1;\n", b"scope g1;\n@single\n"),
        (b"const a := 1;\nscope g1;\n", b"scope g1;\nconst a := 1;\n"),
        (b"// c\nconst a := 1;\n\nscope g1;\n@single\n", b"// c\nscope g1;\n@single\nconst a := 1;\n\n"),
        (b"const a := 1; scope g1;\n", b"scope g1;\nconst a := 1; \n"),
        (b"const f := fn() {\n    scope g1;\n};\n", b"scope g1;\nconst f := fn() {\n};\n"),
        (b"const a := 1;\nscope g1(n: u32);", b"scope g1(n: u32);\nconst a := 1;\n"),
    ];
    for (source, expected) in cases {
        let tree = parse(source, FileId(0), "g1");
        let codes: Vec<Code> = tree.diagnostics.iter().map(|diagnostic| diagnostic.code).collect();
        assert_eq!(codes, [Code::MissingScopeLine], "{}", String::from_utf8_lossy(source));
        let fixed = certain_edits_apply(source, &tree);
        assert_eq!(String::from_utf8_lossy(&fixed), String::from_utf8_lossy(expected));
        let reparsed = parse(&fixed, FileId(0), "g1");
        assert!(reparsed.diagnostics.is_empty(), "{:?} after fixing {source:?}", reparsed.diagnostics);
    }
}

#[test]
fn n0001_inserts_only_a_suggested_line_when_a_scope_line_below_cannot_move() {
    let source = b"@mark(1)\nscope g1;\n";
    let tree = parse(source, FileId(0), "g1");
    let missing = tree.diagnostics.iter().find(|diagnostic| diagnostic.code == Code::MissingScopeLine);
    let edits = &missing.expect("N0001 reports the file").edits;
    assert_eq!(edits.len(), 1);
    assert_eq!((edits[0].applicability, edits[0].text.as_str()), (Applicability::Suggested, "scope g1;\n\n"));
}

#[test]
fn parse_leaves_a_scope_name_other_than_the_stem_to_std_check() {
    let tree = parse(b"scope wrong;\n", FileId(0), "t");
    assert!(tree.diagnostics.is_empty(), "R-238 makes the stated name a `std/check` check, not the parser's");
    let kinds: Vec<NodeKind> = tree.children(SyntaxTree::ROOT).map(|node| tree.kind(node)).collect();
    assert_eq!(kinds, [NodeKind::ScopeLine]);
}

#[test]
fn parse_reports_doc_comments_above_the_scope_line_once_with_a_fix_each() {
    let tree = parse(b"/// one\n// plain\n/// two\n//! file\nscope t;\n", FileId(0), "t");
    let codes: Vec<Code> = tree.diagnostics.iter().map(|diagnostic| diagnostic.code).collect();
    assert_eq!(codes, [Code::DocCommentAboveScopeLine]);
    let edits: Vec<(u32, u32, &str)> =
        tree.diagnostics[0].edits.iter().map(|edit| (edit.span.start, edit.span.end, edit.text.as_str())).collect();
    assert_eq!(edits, [(0, 3, "//!"), (17, 20, "//!")]);
    assert!(parse(b"//! file\n// plain\nscope t;\n", FileId(0), "t").diagnostics.is_empty());
    let missing = parse(b"/// one\nconst x := 1;\n", FileId(0), "t");
    let codes: Vec<Code> = missing.diagnostics.iter().map(|diagnostic| diagnostic.code).collect();
    assert_eq!(codes, [Code::MissingScopeLine], "N0001 alone reports a file without its scope line");
}

#[test]
fn parse_reports_a_requires_after_a_limit_and_keeps_the_tree_whole() {
    let source = b"scope main;\nconst f := fn() limit depth 8 requires x {};\n";
    let tree = parse(source, FileId(0), "main");
    let codes: Vec<Code> = tree.diagnostics.iter().map(|diagnostic| diagnostic.code).collect();
    assert_eq!(codes, [Code::UnexpectedToken]);
    assert_eq!(print(&tree, source).as_deref(), Ok(&source[..]));
    let ordered = b"scope main;\nconst f := fn() requires x limit depth 8 {};\n";
    assert!(parse(ordered, FileId(0), "main").diagnostics.is_empty());
}

#[test]
fn parse_refuses_a_bare_or_in_every_clause_and_puts_its_entry_in_parentheses() {
    let cases = [
        ("const f := fn(a: u32) requires a > 0 or a == b {};", "const f := fn(a: u32) requires (a > 0 or a == b) {};"),
        ("const f: fn(a: u32) requires a > 0 or b;", "const f: fn(a: u32) requires (a > 0 or b);"),
        (
            "const f := fn(a: $T) requires T: Numeric or T == b8 or T == u8 {};",
            "const f := fn(a: $T) requires (T: Numeric or T == b8 or T == u8) {};",
        ),
        (
            "const S := struct { a: u32; } requires a < 9 and a > 0 or a == 3;",
            "const S := struct { a: u32; } requires a < 9 and (a > 0 or a == 3);",
        ),
        (
            "const D := distinct u8 requires a or b and c or d;",
            "const D := distinct u8 requires (a or b) and (c or d);",
        ),
        ("const f := fn() { let x := g() requires a or b; };", "const f := fn() { let x := g() requires (a or b); };"),
    ];
    for (written, expected) in cases {
        let source = format!("scope main;\n{written}\n");
        let tree = parse(source.as_bytes(), FileId(0), "main");
        assert!(!tree.diagnostics.is_empty(), "{written}");
        for diagnostic in &tree.diagnostics {
            assert_eq!(diagnostic.code, Code::UnexpectedToken, "{written}");
            assert_eq!(diagnostic.message, "an `or` in a `requires` clause needs parentheses", "{written}");
            let span = diagnostic.primary().expect("a place").span;
            assert_eq!(&source[span.start as usize..span.end as usize], "or", "{written}");
            assert!(diagnostic.edits.iter().all(|edit| edit.applicability == Applicability::Suggested), "{written}");
        }
        let edits: Vec<_> = tree.diagnostics.iter().flat_map(|diagnostic| diagnostic.edits.clone()).collect();
        let fixed = edits_applied(source.as_bytes(), edits);
        assert_eq!(String::from_utf8_lossy(&fixed), format!("scope main;\n{expected}\n"));
        assert_eq!(parse(&fixed, FileId(0), "main").diagnostics, [], "{expected}");
    }
    let scope_line = parse(b"scope main(n: u64 = 8) requires n > 1 or n == 0;\n", FileId(0), "main");
    assert_eq!(scope_line.diagnostics.len(), 1, "{:?}", scope_line.diagnostics);
}

#[test]
fn parse_takes_a_membership_test_in_a_clause_alone() {
    for value in ["(T: Numeric)", "(T: Numeric or T == b8)", "(T == b8 or T: Numeric)"] {
        let clause = format!("scope main;\nconst f := fn(a: $T) requires {value} {{}};\n");
        assert_eq!(parse(clause.as_bytes(), FileId(0), "main").diagnostics, [], "{value}");
        let source = format!("scope main;\nconst x := {value};\n");
        assert!(!parse(source.as_bytes(), FileId(0), "main").diagnostics.is_empty(), "{value}");
    }
}

#[test]
fn parse_refuses_another_value_s_fields_in_a_struct_literal() {
    for literal in [".{ health = 3, ..base }", "Player.{ ..base, health = 3 }", ".{ health = 3, ..team.first() }"] {
        let source = format!("scope main;\nconst f := fn(base: Player) {{ let enemy: Player = {literal}; }};\n");
        let tree = parse(source.as_bytes(), FileId(0), "main");
        let [diagnostic] = tree.diagnostics.as_slice() else { panic!("{literal}: {:?}", tree.diagnostics) };
        assert_eq!(diagnostic.code, Code::UnexpectedToken);
        assert_eq!(diagnostic.message, "a struct literal takes no fields from another value");
        let span = diagnostic.primary().map(|label| label.span).expect("a primary label");
        assert!(source[span.start as usize..span.end as usize].starts_with(".."), "{literal}: {span:?}");
        assert!(diagnostic.notes.iter().any(|note| note.text.contains("`let mut`")), "{literal}: {diagnostic:?}");
        assert_eq!(print(&tree, source.as_bytes()).as_deref(), Ok(source.as_bytes()));
    }
    let ranges = b"scope main;\nconst f := fn() { let ends: RangeTo(u64)[2] = .{ ..3, ..count }; };\n";
    assert!(parse(ranges, FileId(0), "main").diagnostics.is_empty(), "positional items are ranges, R-278");
    for pattern in [".{ x = 3, .. }", ".{ x = 3, .., }", ".{ .., x = 3 }", ".{ .. }", ".some(.{ x = 3, .. })"] {
        for statement in [format!("switch p {{ case {pattern}: {{ }}; }}"), format!("if let {pattern} := p {{ }}")] {
            let source = format!("scope main;\nconst f := fn(p: Point) {{ {statement} }};\n");
            let tree = parse(source.as_bytes(), FileId(0), "main");
            assert!(
                tree.diagnostics.is_empty(),
                "`..` alone is a pattern's rest, R-212: {source}: {:?}",
                tree.diagnostics
            );
        }
    }
}

#[test]
fn parse_reports_touching_form_operands_and_empty_list_items() {
    for source in
        [&b"scope main;\nf a'c';\n"[..], b"scope main;\nconst x := f(a, ,);\n", b"scope main;\nconst x := f(,);\n"]
    {
        let tree = parse(source, FileId(0), "main");
        let codes: Vec<Code> = tree.diagnostics.iter().map(|diagnostic| diagnostic.code).collect();
        assert_eq!(codes, [Code::UnexpectedToken], "{:?}", String::from_utf8_lossy(source));
        assert_eq!(print(&tree, source).as_deref(), Ok(source));
    }
    assert!(
        parse(b"scope main;\nconst g := fn() { f a 'c'; };\n", FileId(0), "main").diagnostics.is_empty(),
        "spaced, `a` is a word"
    );
}

/// A free `>>-` over a step, a call taking a step first, a function returning one, and a file-scope braceless step
/// with its types stated, lines 1 to 16, then `main` from line 18.
const LITERAL_PLACES: &[&str] = &[
    "scope main;",
    "",
    "@precedence(.add)",
    "const (_ >>- _) := fn(value: u32, step: fn(value: u32) -> u32) -> u32 {",
    "    return step(value);",
    "};",
    "",
    "const combine := fn(step: fn(value: u32) -> u32, value: u32) -> u32 {",
    "    return step(value);",
    "};",
    "",
    "const twice := fn() -> fn(value: u32) -> u32 {",
    "    return fn(value) value * 2;",
    "};",
    "",
    "const increment := fn(value: u32) value + 1;",
];

#[test]
fn r219_braceless_literal_stands_only_as_argument_assigned_value_or_return() {
    let platform = platform_with_std(Seed(0));
    let placed = with_main(
        LITERAL_PLACES,
        &[
            "    let next := combine(fn(value) value + 1, 4);",
            "    let step: fn(value: u32) -> u32 = fn(value) value + 1;",
            "    let piped := 3 >>- (fn(value) value + 1);",
            "    let braced := 3 >>- fn(value) { return value + 1; };",
            "    let doubled := combine(twice(), 4);",
            "    let inc := fn(value: u32) value + 1;",
            "    let incremented: u32 = increment(inc(4));",
        ],
    );
    let (_, code, diagnostics) = check_run(&platform, placed.as_bytes());
    assert_eq!(
        (code, diagnostics.len()),
        (0, 0),
        "argument, `=`, `:=` in a body and at file scope, `return`, parenthesised, braced: {diagnostics:?}"
    );
    let operand = with_main(LITERAL_PLACES, &["    let piped := 3 >>- fn(value) value + 1;"]);
    let (_, code, diagnostics) = check_run(&platform, operand.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "a bare operand literal is parenthesised: {diagnostics:?}");
    let (line, column, text) = primary_site(&diagnostics[0]);
    assert_eq!((line, column, text.as_str()), (19, 24, "fn(value) value + 1"), "the error is at the literal");
    let arrow = with_main(LITERAL_PLACES, &["    let next := combine(fn(value: u32) -> u32 value + 1, 4);"]);
    let (_, code, diagnostics) = check_run(&platform, arrow.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "`->` never meets a bare body: {diagnostics:?}");
    let (line, column, text) = primary_site(&diagnostics[0]);
    assert_eq!((line, column, text.as_str()), (19, 47, "value"), "the error is at the bare body after `-> u32`");
    let unreturned = with_main(LITERAL_PLACES, &["    let next := combine(fn(value) { value + 1 }, 4);"]);
    let (_, code, diagnostics) = check_run(&platform, unreturned.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "a braced body ends in `return`: {diagnostics:?}");
    let (line, column, text) = primary_site(&diagnostics[0]);
    assert_eq!((line, column, text.as_str()), (19, 37, "value + 1"), "the error is at the bare value, R-143");
}

/// The kinds of the tree's nodes in source order, each indented by its depth below the root.
fn tree_shape(source: &[u8]) -> String {
    let tree = parse(source, FileId(0), "main");
    assert!(tree.diagnostics.is_empty(), "{:?}: {:?}", String::from_utf8_lossy(source), tree.diagnostics);
    assert_eq!(print(&tree, source).as_deref(), Ok(source));
    let items = tree.items(source);
    items.iter().map(|item| format!("{}{}\n", "  ".repeat(item.depth as usize), item.kind.name())).collect()
}

/// A diagnostic's code, its primary span's start and its edits.
type Problem = (Code, u32, Vec<(Applicability, String)>);

fn problems(source: &[u8]) -> Vec<Problem> {
    let tree = parse(source, FileId(0), "main");
    assert_eq!(print(&tree, source).as_deref(), Ok(source));
    let start = |diagnostic: &frontend::diagnostic::Diagnostic| {
        diagnostic.labels.iter().find(|label| label.primary).map_or(u32::MAX, |label| label.span.start)
    };
    tree.diagnostics
        .iter()
        .map(|diagnostic| {
            let edits = diagnostic.edits.iter().map(|edit| (edit.applicability, edit.text.clone())).collect();
            (diagnostic.code, start(diagnostic), edits)
        })
        .collect()
}

/// R-270: a `{` at depth zero ends a function type's result, so the block is the outer function's body.
#[test]
fn parse_gives_the_block_after_a_returned_function_type_to_the_outer_function() {
    for result in ["fn(x: u32) -> u32", "fn(x: u32)", "?fn(x: u32) -> u32", "made: fn(x: u32)", "fn() -> fn()"] {
        let source = format!("scope main;\nconst adder := fn(n: u32) -> {result} {{ return f; }};\n");
        let shape = tree_shape(source.as_bytes());
        let blocks: Vec<&str> = shape.lines().filter(|line| line.trim_start() == "block").collect();
        assert_eq!(blocks, ["    block"], "the block is the outer function's own child for {result}:\n{shape}");
    }
    for result in ["fn(x: u32) -> u32", "fn(x: u32)", "?fn(x: u32) -> u32", "made: fn(x: u32)", "fn() -> fn()"] {
        for (clause, kind) in [("requires n > 0", "requires"), ("limit depth 8", "limit")] {
            let source = format!("scope main;\nconst f := fn(n: u32) -> {result} {clause} {{ return g; }};\n");
            let shape = tree_shape(source.as_bytes());
            let own: Vec<&str> = shape.lines().filter_map(|line| line.strip_prefix("    ")).collect();
            let own: Vec<&&str> = own.iter().filter(|line| [kind, "block"].contains(&line.trim_start())).collect();
            assert_eq!(own, [&kind, &"block"], "R-240: `{clause}` is the outer function's after {result}:\n{shape}");
        }
    }
    let value = tree_shape(b"scope main;\nconst f := fn() { return fn(x: u32) -> u32 { return x; }; };\n");
    assert_eq!(value.matches("block").count(), 2, "a function in a value keeps its body:\n{value}");
}

/// R-027, R-142: nya has no empty statement. Each `;` after a statement that ends in a block is an error of its own,
/// whatever failed inside the blocks, and one pass of the certain edits parses clean where nothing else failed. A `;`
/// that keeps the next name off the form, R-270, becomes a line break.
#[test]
fn parse_reports_every_semicolon_after_a_block_and_the_errors_inside_it() {
    let cases = [
        ("const f := fn() { if a { {}$ }$ go(); };", "const f := fn() { if a { {} }\n go(); };"),
        ("loop { if a { b(); }$ if c { d(); }$ }$", "loop { if a { b(); } if c { d(); } }"),
        ("if a { }$$ go();", "if a { }\n go();"),
        ("if a { }$ with b { }", "if a { }\n with b { }"),
        ("if a { }$\ngo();", "if a { }\ngo();"),
        ("if a { }$ else { }", "if a { } else { }"),
        ("if a { }$$ else { }", "if a { } else { }"),
        ("if a { }$ else { }$ else { }$", "if a { } else { } else { }"),
        ("if a { }$ else { }$ go();", "if a { } else { }\n go();"),
        ("if a { }$ else loop { }$ go();", "if a { } else loop { }\n go();"),
        ("defer if a { }$ else { }", "defer if a { } else { }"),
        ("if a { }$ else if b { }$ else { c(); }", "if a { } else if b { } else { c(); }"),
        ("if a { }\n$ go();", "if a { }\n go();"),
        ("{ }$ go();", "{ } go();"),
        ("switch x { case _: { }; }$ go();", "switch x { case _: { }; } go();"),
        ("loop { break; }$ go();", "loop { break; } go();"),
        ("block:done { break done; }$ go();", "block:done { break done; } go();"),
        ("[x] { go(); }$ go();", "[x] { go(); } go();"),
        ("@trace { go(); }$ go();", "@trace { go(); } go();"),
        ("defer { if a { }$ }$", "defer { if a { } }"),
    ];
    for (marked, expected) in cases {
        let (source, wrong) = marks_take(marked);
        let found = problems(source.as_bytes());
        assert_eq!(found.iter().map(|problem| problem.1).collect::<Vec<u32>>(), wrong, "{source:?}");
        let fixed = certain_edits_apply(source.as_bytes(), &parse(source.as_bytes(), FileId(0), "main"));
        assert_eq!(String::from_utf8_lossy(&fixed), marks_take(expected).0);
        assert_eq!(problems(&fixed), [], "{expected:?} parses clean");
        assert!(frontend::format::format(source.as_bytes(), FileId(0), "main").is_ok(), "{source:?} formats");
    }
    // The first of each is another error, inside a block or before the statement's last one.
    for marked in [
        "if a { let b $1; }$",
        "if a { let b $1; c(); }$",
        "if (1 $2) { c(); }$",
        "if a { } else if b { let c $1; }$",
        "block ${ go(); }$",
        "if a { if b { } else x = ${ 1 }; }$",
        "if a { }$\n$else { }",
        "x = if a { 1 }; $else { 2 }",
        "defer x = if a { 1 } else if b { 2 }; $else { 3 }",
        "let x := if a { 1 }; $else { 2 }",
    ] {
        let (source, wrong) = marks_take(marked);
        let found: Vec<u32> = problems(source.as_bytes()).iter().map(|problem| problem.1).collect();
        assert_eq!(found, wrong, "{source:?}");
    }
}

#[test]
fn parse_reports_a_statement_no_scope_holds_once_and_never_beside_the_lexers_error() {
    for (text, expected) in [
        ("let x := 1;", Code::UnexpectedToken),
        ("go();", Code::UnexpectedToken),
        ("@inline é\nconst f := fn() {};", Code::InvalidToken),
        ("cönst f := fn() {};", Code::InvalidToken),
    ] {
        let source = format!("scope main;\n{text}\n");
        let found: Vec<Code> = problems(source.as_bytes()).iter().map(|problem| problem.0).collect();
        assert_eq!(found, [expected], "{source:?}");
    }
}

/// `marked` as the body of a function in a file, and where its reported tokens start: a `$` after a `}` or a `$` stands
/// for a `;`, and any other only before the token.
fn marks_take(marked: &str) -> (String, Vec<u32>) {
    let mut source = "scope main;\nconst body := fn() {\n".to_owned();
    let mut starts = Vec::new();
    for part in marked.split_inclusive('$') {
        let text = part.trim_end_matches('$');
        source.push_str(text);
        if text.len() < part.len() {
            starts.push(source.len() as u32);
            if text.is_empty() || text.trim_end().ends_with('}') {
                source.push(';');
            }
        }
    }
    source.push_str("\n};\n");
    (source, starts)
}

/// R-142: a form may take a block only because the operand before it failed, `else (x = { 1 })` with its parentheses
/// left out, so the `;` after it is no second error and no certain edit deletes it.
#[test]
fn parse_reports_no_semicolon_after_a_block_a_failed_operand_left() {
    let cases: [(&[u8], Code, &str); 5] = [
        (b"if a { } else y limit depth N + { 1 };", Code::UnexpectedToken, "{ 1 }"),
        (b"if let x := { 1 };", Code::UnexpectedToken, "{ 1 }"),
        (b"if a { } else x = { 1 };", Code::UnexpectedToken, "{ 1 }"),
        (b"if a { } else x = \x01 { 1 };", Code::InvalidToken, "\x01"),
        (b"if a { } else if b { } else x = { 1 };", Code::UnexpectedToken, "{ 1 }"),
    ];
    for (statement, code, wrong) in cases {
        let statement = String::from_utf8_lossy(statement);
        let source = format!("scope main;\nconst f := fn() {{ {statement} go(); }};\n");
        let at = source.find(wrong).unwrap_or(0) as u32;
        let tree = parse(source.as_bytes(), FileId(0), "main");
        let found: Vec<(Code, u32)> =
            problems(source.as_bytes()).into_iter().map(|(code, start, _)| (code, start)).collect();
        assert_eq!(found, [(code, at)], "{statement:?}");
        assert_eq!(certain_edits_apply(source.as_bytes(), &tree), source.as_bytes(), "{statement:?}");
        let calls = tree.kinds.iter().filter(|&&kind| kind == NodeKind::Call).count();
        assert_eq!(calls, 1, "the next statement of {statement:?} survives");
    }
}

/// R-141: the missing `;` of a scope line is certain only where the line ends and suggested before a declaration; a
/// name with anything else after it is mistyped, so no edit cuts it and the rest of its line is no statement.
#[test]
fn n0001_ends_the_scope_line_certainly_only_where_its_line_ends() {
    let edit = |applicability| vec![(applicability, ";".to_owned())];
    for source in ["scope main", "scope main\nconst x := 1;\n", "scope main // note\nconst x := 1;\n", "scope main\n"] {
        let expected = vec![(Code::MissingScopeLine, 0, edit(Applicability::Certain))];
        assert_eq!(problems(source.as_bytes()), expected, "{source:?}");
    }
    let mistyped = ["scope my-file;\nconst x := 1;\n", "scope my.file;\n", "scope my file;\n"];
    let joined = ("scope main const x := 1;\n", edit(Applicability::Suggested));
    for (source, edits) in mistyped.map(|source| (source, Vec::new())).into_iter().chain([joined]) {
        let expected = vec![(Code::MissingScopeLine, 0, edits)];
        assert_eq!(problems(source.as_bytes()), expected, "{source:?}");
        assert!(frontend::format::format(source.as_bytes(), FileId(0), "main").is_ok(), "{source:?} formats");
    }
    let tree = parse(b"scope main const x := 1;\nconst y := 2;\n", FileId(0), "main");
    let kinds: Vec<NodeKind> = tree.children(SyntaxTree::ROOT).map(|node| tree.kind(node)).collect();
    assert_eq!(kinds, [NodeKind::ScopeLine, NodeKind::Declaration, NodeKind::Declaration], "a declaration stays one");
}

/// R-122, R-238: `///` documents the declaration below, so the scope line goes above it, below `//!` and `//`.
#[test]
fn n0001_puts_the_scope_line_above_the_doc_comment_of_the_declaration_below() {
    let cases: [(&str, &str); 7] = [
        ("/// Adds.\npub const add: u32 = 1;\n", "scope main;\n\n/// Adds.\npub const add: u32 = 1;\n"),
        (
            "//! File.\n// Note.\n/// A.\n/// B.\nconst a := 1;\n",
            "//! File.\n// Note.\nscope main;\n\n/// A.\n/// B.\nconst a := 1;\n",
        ),
        ("/// A.\n// Note.\n/// B.\nconst a := 1;\n", "scope main;\n\n/// A.\n// Note.\n/// B.\nconst a := 1;\n"),
        ("/// A.\n// Note.\nconst a := 1;\n", "scope main;\n\n/// A.\n// Note.\nconst a := 1;\n"),
        ("/// A.\nconst a := 1;\nscope main;\n", "scope main;\n/// A.\nconst a := 1;\n"),
        ("//! File.\n/// A.\n@single\nscope main;\n", "//! File.\nscope main;\n/// A.\n@single\n"),
        ("/// Of nothing yet.\n", "scope main;\n\n/// Of nothing yet.\n"),
    ];
    for (source, expected) in cases {
        let tree = parse(source.as_bytes(), FileId(0), "main");
        let codes: Vec<Code> = tree.diagnostics.iter().map(|diagnostic| diagnostic.code).collect();
        assert_eq!(codes, [Code::MissingScopeLine], "{source:?}");
        let fixed = certain_edits_apply(source.as_bytes(), &tree);
        assert_eq!(String::from_utf8_lossy(&fixed), expected);
        assert_eq!(problems(&fixed), [], "{expected:?} parses clean");
    }
}

/// R-257, R-122, R-262: `:` leads a run only when a symbol character touches it, and a comment holds none; after a
/// member `.` only a decimal integer lexes, whatever trivia stands between them.
#[test]
fn lex_a_colon_and_a_member_digit_beside_trivia_as_themselves() {
    let source = b"scope m;\nconst a:// the count\n u32 = 1;";
    assert_eq!(problems(source), []);
    let tokens = lex(source);
    assert!(tokens.kinds.contains(&TokenKind::Colon) && tokens.kinds.contains(&TokenKind::Comment));
    let run = b"a :>// c\nb :/ c";
    assert_eq!(significant_texts(&lex(run), run), ["a", ":>", "b", ":/", "c"], "a run still ends at the comment");
    for source in ["pair. 1.2", "pair.\n1.2", "pair. // first\n 1.2", "pair . 1.2"] {
        let texts = significant_texts(&lex(source.as_bytes()), source.as_bytes());
        let expected: &[&str] =
            if source.starts_with("pair.") { &["pair", ".", "1", ".", "2"] } else { &["pair", ".", "1.2"] };
        assert_eq!(texts, expected, "{source:?}");
    }
    let shape = tree_shape(b"scope main;\nconst p := pair. 1.2;\n");
    assert_eq!(shape.matches("member").count(), 2, "two fields:\n{shape}");
}

/// R-270: inside a form only the listed reserved words open a nested form, and `with` is none of them.
#[test]
fn parse_reads_with_inside_a_form_as_its_word_whatever_stands_before_it() {
    for (operand, kind) in [("path", "identifier"), ("\"x\"", "string"), ("f(x)", "call")] {
        let shape =
            tree_shape(format!("scope main;\nconst x := open {operand} with options {{ go(); }};\n").as_bytes());
        assert_eq!(shape.matches("form\n").count(), 1, "one form after {operand}:\n{shape}");
        let elements: Vec<&str> =
            shape.lines().filter_map(|line| line.strip_prefix("    ")).filter(|line| !line.starts_with(' ')).collect();
        assert_eq!(elements, ["word", kind, "word", "identifier", "block"], "{shape}");
    }
    let shape = tree_shape(b"scope main;\nconst x := if a { b(); } else with x { c(); };\n");
    assert_eq!(shape.matches("form\n").count(), 1, "{shape}");
    let shape = tree_shape(b"scope main;\nconst x := if a { with x { c(); } };\n");
    assert_eq!(shape.matches("form\n").count(), 2, "a form in a block is no part of the outer one:\n{shape}");
}

/// R-270, R-141, R-142: a name on the line of a form's closing `}` goes on with the form, so an assignment there is one
/// error, a line break its certain fix where the form is a statement and no fix where it is a value or assigns itself.
#[test]
fn parse_reports_an_assignment_on_the_line_of_a_form_s_block_once() {
    let body = |statements: &str| format!("scope main;\nconst body := fn() {{\n{statements}\n}};\n");
    let statements = [
        ("if a { b }$ c = 1;", "if a { b }\n c = 1;"),
        ("if a { b } else if d { e }$ c += 1;", "if a { b } else if d { e }\n c += 1;"),
        ("defer if a { b }$ c = 1;", "defer if a { b }\n c = 1;"),
        ("loop { if a { b }$ c = if d { 1 } else { 2 }; }", "loop { if a { b }\n c = if d { 1 } else { 2 }; }"),
    ];
    for (marked, expected) in statements {
        let source = body(&marked.replace('$', ""));
        let name = body("").len() - "\n};\n".len() + marked.find('$').unwrap_or(0) + 1;
        let fix = vec![(Applicability::Certain, "\n".to_owned())];
        assert_eq!(problems(source.as_bytes()), [(Code::UnexpectedToken, name as u32, fix)], "{source:?}");
        let fixed = certain_edits_apply(source.as_bytes(), &parse(source.as_bytes(), FileId(0), "main"));
        let expected = body(&expected.replace("\n c", " \nc"));
        assert_eq!(String::from_utf8_lossy(&fixed), expected);
        assert_eq!(problems(&fixed), [], "{expected:?} parses clean");
    }
    for text in [
        "let x := if a { 1 } else { 2 } c = 3;",
        "let p := P.{ a = if x { 1 } else { 2 } b = 2 };",
        "x = if a { 1 } c = 3;",
        "g(if a { 1 } c = 3);",
        "with x = 1 { b } y = 2 { c }",
        "retry { a(); } catch(e) { b(); }",
        "if a { b } c.d();",
    ] {
        let found = problems(body(text).as_bytes());
        assert_eq!(found.len(), 1, "{text:?}: {found:?}");
        assert!(found[0].2.iter().all(|edit| edit.0 != Applicability::Certain), "{text:?}: {found:?}");
    }
}

/// The certain edits of every error of `source` applied, each error `PatternNameInvalid` on its own.
fn pattern_names_fixed(source: &str) -> String {
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!(code, 1, "{source} reports its names: {diagnostics:?}");
    let mut text = source.as_bytes().to_vec();
    // A name around the pattern that the program declares nowhere is an error of its own.
    let undeclared = Code::NameUnknown.to_string();
    for diagnostic in diagnostics.iter().rev().filter(|diagnostic| diagnostic["code"] != undeclared) {
        assert_eq!(diagnostic["code"], Code::PatternNameInvalid.to_string(), "{source}: {diagnostic}");
        assert!(diagnostic_edits(diagnostic).iter().all(|edit| edit.3 == "certain"), "{source}: {diagnostic}");
        text = edits_apply(&text, diagnostic);
    }
    String::from_utf8(text).expect("a fix keeps UTF-8")
}

/// The syntax errors of `source`, the pattern names among them; what a later phase checks is not asked.
fn pattern_name_errors(source: &str) -> Vec<Code> {
    let tree = parse(source.as_bytes(), FileId(0), "main");
    let names = pattern_names_check(&tree, source.as_bytes(), FileId(0));
    tree.diagnostics.iter().chain(&names).map(|diagnostic| diagnostic.code).collect()
}

/// What `pattern_names_check` says of `source`, which parses.
fn pattern_name_diagnostics(source: &str) -> Vec<Diagnostic> {
    let tree = parse(source.as_bytes(), FileId(0), "main");
    assert_eq!(tree.diagnostics.len(), 0, "{source}: {:?}", tree.diagnostics);
    pattern_names_check(&tree, source.as_bytes(), FileId(0))
}

/// Every place a pattern stands in, R-212, as a statement around `{}` of a function that is given `shape`.
const PATTERN_PLACES: &[&str] = &[
    "let {} := size;",
    "let mut {} := size;",
    "let {} := size else { return; };",
    "const {} := geometry;",
    "switch shape { case {}: { }; case .point: { }; }",
    "switch shape { case .circle({}), .disc({}): { }; case .point: { }; }",
    "switch shape { case .some(entry) if let {} := port.entry and ready: { }; case _: { }; }",
    "if let {} := next() { }",
    "while let {} := next() { }",
    "for {} in sizes { }",
    "unroll for {} in sizes { }",
    "let tested := shape is {} and true;",
    "let area := fn({}: Size) -> u32 { return 1; };",
    "let ({}, rest) := pair;",
    "let area := fn({}) size;",
    "run(fn() { let {} := size; });",
    "let .some(.some({})) := size else { return; };",
];

#[test]
fn a_new_name_in_a_pattern_is_written_with_as() {
    for place in PATTERN_PLACES {
        let program = |pattern: &str| {
            format!(
                "scope main;\n\nconst Circle := struct {{ width: u32; }};\n\n\
                 const Shape := union {{ circle: Circle; disc: Circle; some: Circle; point; }};\n\n\
                 const draw := fn(shape: Shape) {{\n    {}\n}};\n",
                place.replace("{}", pattern)
            )
        };
        let renamed = program(".{ width as w, height, inner = .{ depth as d, .. } }");
        assert_eq!(pattern_name_errors(&renamed), [], "{renamed}");
        let old = program(".{ width = w, height = height, inner = .{ depth=d, .. } }");
        assert_eq!(pattern_names_fixed(&old), renamed, "{place}");
    }
}

#[test]
fn an_equal_sign_in_a_pattern_matches_what_is_inside_the_field() {
    let source = r#"scope main(depth: u32 = 3);

const LIMIT: u32 = 4;
const .{ println as say, HOME } := scope "std/io";

const main := fn() {
    const near: u32 = 1;
    switch point {
        case .{ x = 3, y = _ }: { };
        case .{ x = LIMIT, y = near }: { };
        case .{ x = HOME, y = depth }: { };
        case .{ x = 0..LIMIT, y = .open(name) }: { };
        case .{ x = (left, right), y = geometry.ORIGIN }: { };
        case .{ x = true, y = -1 }: { };
    }
    let built := Point.{ x = near, y = other };
    let moved := move(.{ x = other, y = other });
};
"#;
    assert_eq!(pattern_name_errors(source), []);
}

#[test]
fn a_constant_matches_after_the_equal_sign_only_where_it_is_seen() {
    let source = "scope main;\n\nconst io := scope \"std/io\";\n\nconst Point := struct { x: u32; };\n\n\
                  const first := fn() {\n    const near: u32 = 1;\n};\n\nconst second := fn(point: Point) {\n    \
                  switch point { case .{ x = near }: { }; }\n    const .{ println = near } := io;\n};\n";
    // `near` is `first`'s constant, and `second`'s only once its own pattern binds it, which no `=` does.
    let fixed = pattern_names_fixed(source);
    assert!(fixed.contains("const .{ println as near } := io;"), "{fixed}");
}

#[test]
fn as_names_nothing_but_a_new_name() {
    let program = |statement: &str| format!("scope main;\n\nconst main := fn() {{\n    {statement}\n}};\n");
    let fixes = [
        ("let .{ width as _, height } := size;", "let .{ width = _, height } := size;"),
        ("let .{ width as width, height } := size;", "let .{ width, height } := size;"),
        ("let .{ width = // wide\n        w } := size;", "let .{ width as // wide\n        w } := size;"),
    ];
    for (old, new) in fixes {
        assert_eq!(pattern_names_fixed(&program(old)), program(new), "{old}");
    }
    // No mark, pattern or path stands after `as`, a field is renamed or taken apart, and `as` is no name.
    for statement in [
        "let .{ width as mut w } := size;",
        "let .{ inner as .{ depth } } := size;",
        "let .{ inner as i = .{ depth } } := size;",
        "let .{ inner.depth as d } := size;",
        "let (width as w, height) := size;",
        "let as: u32 = 1;",
        "let x := width as w;",
    ] {
        assert!(pattern_name_errors(&program(statement)).contains(&Code::UnexpectedToken), "{statement}");
    }
    assert_eq!(pattern_name_errors(&program("let number := meta.Number.as(u32);")), [], "a word after `.` is a name");
}

#[test]
fn a_literal_builds_its_fields_and_renames_none() {
    for statement in [
        "let size := Size.{ width as w };",
        "let size := .some(.{ width as w });",
        "run(fn() { let size := Size.{ width as w }; });",
        "run(fn(size: Size = .{ width as w }) { });",
        "run(struct { size: Size = .{ width as w }; });",
        "with context { let size := Size.{ width as w }; }",
    ] {
        let source = format!("scope main;\n\nconst main := fn() {{\n    {statement}\n}};\n");
        let diagnostics = pattern_name_diagnostics(&source);
        assert_eq!(diagnostics.len(), 1, "{statement}: {diagnostics:?}");
        assert_eq!(diagnostics[0].edits[0].applicability, Applicability::Suggested, "{statement}");
    }
}

/// A type call's arguments build a type wherever the type stands, a parameter without a name included, R-050.
#[test]
fn a_literal_in_a_type_is_no_pattern() {
    for statement in [
        "const Handler := fn(Table(.{ key = u32, name = String })) -> void;",
        "const Handler := fn((Table(.{ key = u32 }), u32)) -> void;",
        "const Handler := fn(table: Table(.{ key = u32 })) -> void;",
        "const run := fn(callback: fn(Ring(.{ size = count })) -> void) { return; };",
        "const Table(.{ key = u32 }).find := fn() { return; };",
        "const Rows[.{ key = u32 }].find := fn() { return; };",
    ] {
        assert_eq!(pattern_name_diagnostics(&format!("scope main;\n\n{statement}\n")).len(), 0, "{statement}");
    }
}

/// A compile time parameter's or an `unroll for`'s name after `=` may be meant as a value, so `nya fix` leaves it
/// alone.
#[test]
fn a_compile_time_name_after_the_equal_sign_gets_a_suggested_fix() {
    let applicabilities = |body: &str| {
        let source = format!("scope main;\n\nconst f := fn($count: u64, p: Point) {{\n    {body}\n}};\n");
        let diagnostics = pattern_name_diagnostics(&source);
        diagnostics.iter().map(|diagnostic| diagnostic.edits[0].applicability).collect::<Vec<_>>()
    };
    let (certain, suggested) = (Applicability::Certain, Applicability::Suggested);
    assert_eq!(applicabilities("switch p { case .{ x = count, .. }: { }; }"), [suggested]);
    assert_eq!(applicabilities("unroll for i in 0..3 { switch p { case .{ x = i, .. }: { }; } }"), [suggested]);
    assert_eq!(applicabilities("unroll for i in 0..3 { } switch p { case .{ x = i, .. }: { }; }"), [certain]);
    for declaration in [
        "const f := fn(s: *mut Stack($T, $capacity), p: P) { switch p { case .{ x = capacity, .. }: { }; } };",
        "const f := fn(s: Array($T, $n)) -> b8 { return s is .{ len = n }; };",
        "const S := struct(count: u64) { x: u32; } requires q is .{ a = count };",
        "const S := struct(count: u64) { x: u32 = switch q { case .{ a = count }: { 1 }; case _: { 2 }; }; };",
        "const U := union(count: u64) { x: u32; } requires q is .{ a = count };",
        "const D := distinct(minimum: P) P requires value is .{ a = minimum };",
    ] {
        let diagnostics = pattern_name_diagnostics(&format!("scope main;\n\n{declaration}\n"));
        assert_eq!(diagnostics.len(), 1, "{declaration}: {diagnostics:?}");
        assert_eq!(diagnostics[0].edits[0].applicability, suggested, "{declaration}");
    }
    assert_eq!(
        applicabilities("const g := fn(s: Array($T, $n)) { }; switch p { case .{ x = n, .. }: { }; }"),
        [certain]
    );
    assert_eq!(applicabilities("for i in 0..3 { switch p { case .{ x = i, .. }: { }; } }"), [certain]);
}

/// `statements` as the body of `main`'s only function.
fn body_of_main(statements: &str) -> String {
    format!("scope main;\n\nconst main := fn() {{\n    {statements}\n}};\n")
}

#[test]
fn r046_an_arm_is_a_pattern_a_colon_one_body_and_a_semicolon() {
    for arms in [
        "case 0: 1; case _: 2;",
        "case 0: return; case 1: break; case _: {};",
        "case 0: x = 1; case 1: go(); case _: { 2 };",
        "case 0: if a { b } else { c }; case _: switch y { case _: 1; };",
        "case 0 if a and let .some(b) := c: b; case 1, 2 ..= 4: .{ d = 1 };",
        "case 0: defer go(); case _: loop { break; };",
        "case true: \"a\"; case _: { go(); };",
    ] {
        let source = body_of_main(&format!("switch x {{ {arms} }}"));
        let tree = parse(source.as_bytes(), FileId(0), "main");
        assert_eq!(tree.diagnostics.len(), 0, "{arms}: {:?}", tree.diagnostics);
        assert_eq!(print(&tree, source.as_bytes()).as_deref(), Ok(source.as_bytes()), "{arms}");
    }
}

/// A missing `:` or `;` is one error, and both of one arm are one, R-046, R-141.
#[test]
fn r046_a_missing_colon_or_semicolon_is_one_error_with_a_certain_fix() {
    for (written, errors, fixed) in [
        ("case 1 { a(); } case _ {}", 2, "case 1: { a(); }; case _: {};"),
        ("case 1 if b { a(); } case _: {};", 1, "case 1 if b: { a(); }; case _: {};"),
        ("case 1: { a(); } case _: {};", 1, "case 1: { a(); }; case _: {};"),
        ("case 1: return case _: {};", 1, "case 1: return; case _: {};"),
        ("case 1: break case 2: continue case _: {};", 2, "case 1: break; case 2: continue; case _: {};"),
        ("case 1 return; case _: {};", 1, "case 1: return; case _: {};"),
        ("case 1: a() case _: b()", 2, "case 1: a(); case _: b();"),
        ("case 1:; case _: {};", 1, "case 1: {}; case _: {};"),
        ("case 1: case _: {};", 1, "case 1: {}; case _: {};"),
        ("case 1: a, case 2: return, case _: {},", 3, "case 1: a; case 2: return; case _: {};"),
        ("case 1: return;; case 2: a = 1;; case _: a();;", 3, "case 1: return; case 2: a = 1; case _: a();"),
        ("case 0 { 1 }, case _ { 2 },", 2, "case 0: { 1 }; case _: { 2 };"),
        ("case 0 1, case _ 2,", 2, "case 0: 1; case _: 2;"),
        ("case 0 if a { 1 }, case _: 2;", 1, "case 0 if a: { 1 }; case _: 2;"),
        ("case 0 return, case _: 2;", 2, "case 0: return; case _: 2;"),
        ("case 0 a = 1, case _: 2;", 2, "case 0: a = 1; case _: 2;"),
        ("case 0 return case _: 2;", 2, "case 0: return; case _: 2;"),
        ("case 0 return;; case _: 2;", 2, "case 0: return; case _: 2;"),
        ("case 0 1;; case _: 2;", 2, "case 0: 1; case _: 2;"),
        // The `:` of a type is not the arm's.
        ("case 0 let a: u32 = 1; case _: 2;", 1, "case 0: let a: u32 = 1; case _: 2;"),
    ] {
        let source = body_of_main(&format!("switch x {{ {written} }}"));
        let tree = parse(source.as_bytes(), FileId(0), "main");
        assert_eq!(tree.diagnostics.len(), errors, "{written}: {:?}", tree.diagnostics);
        assert!(tree.diagnostics.iter().all(|diagnostic| diagnostic.code == Code::UnexpectedToken), "{written}");
        let applied = certain_edits_apply(source.as_bytes(), &tree);
        assert_eq!(String::from_utf8_lossy(&applied), body_of_main(&format!("switch x {{ {fixed} }}")), "{written}");
        assert_eq!(parse(&applied, FileId(0), "main").diagnostics, [], "the fixes of `{written}` leave no error");
    }
    // What is no pattern is one error, and its arm goes on behind it.
    for arm in ["[first, ..]: first", "+: { a(); }", "{ a(); }", "]: 1", "\"a\", [b]: 2"] {
        let source = body_of_main(&format!("switch x {{ case {arm}; case _: {{}}; }}"));
        assert_eq!(problems(source.as_bytes()).len(), 1, "{arm}");
    }
    // Its `:` stands further on, so what comes before it is the mistake, and nothing says how to mend it.
    for (arm, token) in [
        ("case .some (x): x;", "(x)"),
        ("case .some(x) x > 1: x;", "x > 1"),
        ("case .none .some(_): 1;", ".some(_)"),
        ("case 0 1 2: 1;", "1 2"),
        ("case 0 if a b: 1;", "b: 1"),
        ("case 0 { a } b: 1;", "{ a } b"),
        // No name touches the `:`, so it is no label's.
        ("case x loop:1;", "loop:1"),
        // An `and` is missing before a `let`, whose type's `:` is not the arm's either.
        ("case .some(x) if x > 1 let .some(y) := z: y;", "let .some(y)"),
        ("case 0 if a let b := c: 1;", "let b"),
        ("case 0 if let a := b let c := d: 1;", "let c"),
        ("case 0 if a { b } let c := d: 1;", "{ b }"),
        ("case 0 if a let b: u32 = c: 1;", "let b"),
        ("case 0 if a let b: u32 := c: 1;", "let b"),
    ] {
        let source = body_of_main(&format!("switch x {{ {arm} case _: {{}}; }}"));
        let tree = parse(source.as_bytes(), FileId(0), "main");
        assert_eq!(tree.diagnostics.len(), 1, "{arm}: {:?}", tree.diagnostics);
        let start = tree.diagnostics[0].primary().expect("a place").span.start as usize;
        assert_eq!(source[start..].find(token), Some(0), "{arm}: {:?}", tree.diagnostics);
        assert_eq!(tree.diagnostics[0].edits, [], "{arm}");
    }
    // What stands behind the pattern starts no body, so where the arm goes on is not known.
    let source = body_of_main("switch x { case 1; case _: {}; }");
    let found = problems(source.as_bytes());
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].2.iter().all(|edit| edit.0 != Applicability::Certain), "{found:?}");
}

/// The source of a `switch` whose first arm is `pieces`.
fn source_of_arm(pieces: &[&str]) -> String {
    body_of_main(&format!("switch x {{ {} case _: 9; }}", pieces.join(" ")))
}

#[test]
fn r142_one_slip_in_an_arm_is_at_most_one_error_and_its_certain_fix_parses() {
    let slips = [":", ",", ";", "and", "let b := c", "let b: u32 = c", "let .some(b) := c"];
    let arms: [&[&str]; 8] = [
        &["case", "0", ":", "1", ";"],
        &["case", "0", ":", "{ a(); }", ";"],
        &["case", "0", ":", "return", ";"],
        &["case", "0", ",", "1", ":", "a = 1", ";"],
        &["case", "0", ":", "let b: u32 = c", ";"],
        &["case", ".some(y)", "if", "y > 1", ":", "y", ";"],
        &["case", ".some(y)", "if", "let .some(z) := y", "and", "z > 1", ":", "{ z }", ";"],
        &["case", "0", "if", "a", "and", "let .some(b) := c", ":", "b", ";"],
    ];
    let mut sources = Vec::new();
    for arm in arms {
        for place in 2..=arm.len() {
            sources.extend(slips.map(|slip| source_of_arm(&[&arm[..place], &[slip], &arm[place..]].concat())));
        }
        let is_slip = |place: &usize| slips.contains(&arm[*place]);
        sources.extend(
            (2..arm.len()).filter(is_slip).map(|place| source_of_arm(&[&arm[..place], &arm[place + 1..]].concat())),
        );
    }
    slips_check(&sources);
}

#[test]
fn r142_one_slip_in_a_short_if_is_at_most_one_error_and_its_certain_fix_parses() {
    let strays = [":", ",", ";", "and"];
    let behind_colon = ["else { x(); }", "else if d { x(); }", "y();", "let b: u32 = c;"];
    let bodies = ["1", "x + 1", "a = 1", "{ return; }", "{ 1 }", "let b: u32 = c", "if d: return", "switch x { }", ""];
    let guards: [&[&str]; 7] = [
        &["if", "a", ":", "return", ";"],
        &["if", "a == 0", ":", "return .error(.empty)", ";"],
        &["if", "a", "and", "not b", ":", "x()", ";"],
        &["loop { if", "a", ":", "break", "; }"],
        &["if", "let .some(b) := c", ":", "return b", ";"],
        &["if", "a", "and", "let .some(b) := c", "and", "b > 1", ":", "return b", ";"],
        &["switch x { case 0: if", "a", ":", "continue", "; }"],
    ];
    let source_of = |pieces: &[&str]| body_of_main(&format!("say a; {}\n    go();", pieces.join(" ")));
    let mut sources = Vec::new();
    for guard in guards {
        for place in 1..=guard.len() {
            sources.extend(strays.map(|slip| source_of(&[&guard[..place], &[slip], &guard[place..]].concat())));
        }
        let [colon, body, end] = [guard.len() - 3, guard.len() - 2, guard.len() - 1];
        for place in body..=guard.len() {
            // A declaration before the statement of an arm is two mistakes: it does not leave, and the arm has ended.
            let is_one_slip = |slip: &&str| place > body || !guard[0].starts_with("switch") || !slip.starts_with("let");
            let slips = behind_colon.iter().copied().filter(is_one_slip);
            let written = |slip: &'static str| if place == end { slip.trim_end_matches(';') } else { slip };
            sources.extend(slips.map(|slip| source_of(&[&guard[..place], &[written(slip)], &guard[place..]].concat())));
        }
        sources.push(source_of(&[&guard[..colon], &guard[body..]].concat()));
        sources.push(source_of(&[&guard[..end], &[&guard[end][1..]]].concat()));
        sources.push(source_of(&[&guard[..end], &[&guard[end].replace(';', ",")]].concat()));
        sources.extend(bodies.map(|other| source_of(&[&guard[..body], &[other], &guard[end..]].concat())));
    }
    let lines = [
        "if a; if b: return;",
        "if a; b: return;",
        "if a, b: return;",
        "if a; const g := fn(T: type) requires T: Numeric { };",
        "say a, b; if c: return;",
        "if a: return b;; if c: return;",
        "loop { if a; if b: break; }",
        "if a return b: c;",
        "if a return: c;",
        "if a == 0 return .error(.empty): c;",
        "loop { if a break: c; }",
    ];
    sources.extend(lines.map(body_of_main));
    slips_check(&sources);
}

/// Holds that each source with one slip has at most one error, and parses after fixes that are all `certain`.
fn slips_check(sources: &[String]) {
    let mut problems = Vec::new();
    for source in sources {
        let tree = parse(source.as_bytes(), FileId(0), "main");
        let messages: Vec<&str> = tree.diagnostics.iter().map(|diagnostic| diagnostic.message.as_str()).collect();
        if messages.len() > 1 {
            problems.push(format!("{source}{messages:?}"));
        }
        let is_mended = tree.diagnostics.iter().all(|diagnostic| {
            let mut edits = diagnostic.edits.iter();
            edits.len() > 0 && edits.all(|edit| edit.applicability == Applicability::Certain)
        });
        let fixed = certain_edits_apply(source.as_bytes(), &tree);
        if is_mended && !parse(&fixed, FileId(0), "main").diagnostics.is_empty() {
            problems.push(format!("{source}becomes {}", String::from_utf8_lossy(&fixed)));
        }
    }
    assert!(problems.is_empty(), "{} problems: {}", problems.len(), problems.join("\n"));
}

#[test]
fn r212_a_name_for_the_whole_stands_wherever_a_pattern_does() {
    for statement in [
        "switch x { case whole @ .ok(value): {}; case whole @ .a(b), whole @ .c(b): {}; }",
        "switch x { case .some(whole @ .{ width, .. }): {}; case low @ 0 .. 3: {}; case _: {}; }",
        "switch x { case .{ state = whole @ .open(name) }: {}; case (pair @ (a, b), 1): {}; }",
        "let whole @ .{ width, height } := size;",
        "let whole @ .ok(value) := found else { return; };",
        "if let whole @ .some(value) := found { }",
        "while let whole @ .some(value) := found { }",
        "for whole @ (a, b) in pairs { }",
    ] {
        assert_eq!(pattern_name_errors(&body_of_main(statement)), [], "{statement}");
    }
}

#[test]
fn r212_a_name_for_the_whole_over_every_value_is_the_one_name() {
    for (written, fixed) in [
        ("switch x { case whole @ _: {}; }", "switch x { case whole: {}; }"),
        ("switch x { case whole @ other: {}; }", "switch x { case whole: {}; }"),
        ("switch x { case _ @ .ok(a): {}; case _: {}; }", "switch x { case .ok(a): {}; case _: {}; }"),
        ("let found := x is whole @ .ok(_);", "let found := x is .ok(_);"),
    ] {
        let source = body_of_main(written);
        let tree = parse(source.as_bytes(), FileId(0), "main");
        let names = pattern_names_check(&tree, source.as_bytes(), FileId(0));
        let found: Vec<&Diagnostic> = tree.diagnostics.iter().chain(&names).collect();
        assert_eq!(found.len(), 1, "{written}: {found:?}");
        assert_eq!(found[0].code, Code::PatternNameInvalid, "{written}");
        assert!(found[0].edits.iter().all(|edit| edit.applicability == Applicability::Certain), "{written}");
        let applied = edits_applied(source.as_bytes(), found[0].edits.clone());
        assert_eq!(String::from_utf8_lossy(&applied), body_of_main(fixed), "{written}");
    }
    // A constant is matched, so the name beside it says something new.
    let source = "scope main;\n\nconst LIMIT := 3;\n\nconst main := fn() {\n    switch x { case at @ LIMIT: {}; case _: {}; }\n};\n";
    assert_eq!(pattern_name_errors(source), []);
}

/// No mark stands in a pattern, so an `@` behind a name is the whole's, with or without a space, R-073, R-212.
#[test]
fn r212_a_mark_is_no_name_for_the_whole() {
    let source = body_of_main("switch x { case a @ .b: {}; case c @(1, 2): {}; case d@ 3: {}; case e @true: {}; }");
    assert_eq!(pattern_name_errors(&source), []);
    for statement in [
        "switch x { case .some(w @L): {}; case (w @true, b): {}; case .{ x = w @LIMIT }: {}; }",
        "if let .some(w @LIMIT) := x { }",
        "let (w @LIMIT, b) := x;",
        "for (w @LIMIT, b) in x { }",
    ] {
        let source = body_of_main(&format!("const L := 1;\n    const LIMIT := 2;\n    {statement}"));
        assert_eq!(pattern_name_errors(&source), [], "{statement}");
    }
    for statement in ["switch x { case @inline: {}; }", "f(g @trace(\"a\") { x; });"] {
        assert_ne!(pattern_name_errors(&body_of_main(statement)), [], "{statement}");
    }
}

#[test]
fn r275_a_short_if_is_a_condition_a_colon_and_one_statement_that_leaves() {
    for statements in [
        "if a: return; go();",
        "if count == 0: return .error(.empty);",
        "if a and not b: exit(1);",
        "if let .error(e) := result: return .error(e);",
        "if ready and let .some(port) := found.get(0): return port;",
        "if let whole @ .some(_) := f(.{ a = 1 }): return whole;",
        "loop { if a: break; if b: continue; }",
        "loop:outer { if a: break outer; if b: continue outer; }",
        "switch x { case 0: if a: return; case _: { if b: return; }; }",
        "if a { if b: return; } else { if c: return; }",
        "if a: return if b { 1 } else { 2 };",
        "defer { if a: go(); }",
        "defer if a: b();",
        "defer(.error) if a: b();",
        "switch x { case 0: defer if a: b(); case _: {}; }",
        "if ask(n)!: return .value(1);",
        "if a?: return;",
        "if let .some(x) := a!: return x;",
        "if b and a!: return;",
        "if a! and b: return;",
        "retry a until (b); if c: go();",
    ] {
        let source = body_of_main(statements);
        let tree = parse(source.as_bytes(), FileId(0), "main");
        assert_eq!(tree.diagnostics.len(), 0, "{statements}: {:?}", tree.diagnostics);
        assert_eq!(print(&tree, source.as_bytes()).as_deref(), Ok(source.as_bytes()), "{statements}");
    }
}

#[test]
fn r270_a_right_statement_has_no_error_whatever_stands_before_it_on_its_line() {
    let statements = [
        "f a;",
        "say \"one\";",
        "retry a until (b);",
        "a = b;",
        "go(a);",
        "let b: u32 = c;",
        "const g := fn(T: type) requires T: Numeric { };",
        "if a: return;",
        "if let .some(b) := c and d: return b;",
        "if a { b(); }",
        "f a: return;",
        "for a in b { }",
        "loop:l { if a: break l; }",
        "switch x { case 0: f a; case 1 if a!: if b: go(); case _: {}; }",
        "defer f a;",
    ];
    let mut problems = Vec::new();
    for before in statements {
        for middle in statements {
            for behind in statements {
                // A name on the line of a `}` goes on with its form.
                let goes_on = |next: &str| {
                    next.starts_with(['f', 's', 'r', 'a', 'g'])
                        && !["for", "switch"].iter().any(|word| next.starts_with(word))
                };
                if [(before, middle), (middle, behind)].iter().any(|(one, two)| one.ends_with('}') && goes_on(two)) {
                    continue;
                }
                let line = format!("{before} {middle} {behind}");
                for source in [body_of_main(&line), body_of_main(&format!("loop {{ {line} }}"))] {
                    let tree = parse(source.as_bytes(), FileId(0), "main");
                    if let Some(diagnostic) = tree.diagnostics.first() {
                        problems.push(format!("{line}: {}", diagnostic.message));
                    }
                    // The grammar takes a reserved word on the line of a form's `}` for a word of the form.
                    match parse_compare(source.as_bytes()) {
                        Ok(Agreement::Accepted | Agreement::SkippedReservedAfterBlock) => {}
                        other => problems.push(format!("{line}: {other:?}")),
                    }
                }
            }
        }
    }
    assert!(problems.is_empty(), "{} problems: {:#?}", problems.len(), &problems[..problems.len().min(20)]);
}

/// A form with a `:` is one error where its body does not leave, and its fix writes the braces, R-270, R-275.
#[test]
fn r270_a_colon_in_a_form_takes_no_other_body_and_no_else() {
    for (written, fixed) in [
        ("if a: b = 1;", "if a { b = 1; }"),
        ("if a: let b := 1;", "if a { let b := 1; }"),
        ("if a: if b: return;", "if a { if b: return; }"),
        ("if a: b { }", "if a { b { } }"),
        ("if a: b + 1;", "if a { b + 1; }"),
        ("if a: { return; }", "if a { return; }"),
        ("if a: { return; } else { b(); }", "if a { return; } else { b(); }"),
        ("if a: return; else { b(); }", "if a { return; } else { b(); }"),
        ("if a: return;\n    else { b(); }", "if a { return; } else { b(); }"),
        ("if a: return; else if b { c(); }", "if a { return; } else if b { c(); }"),
        ("if a { b(); } else if c: return;", "if a { b(); } else if c { return; }"),
        ("if a: return", "if a: return;"),
        ("if a: return b;;", "if a: return b;"),
        ("if a: return;; if b: return;", "if a: return; if b: return;"),
        ("if a: b = 1; go();", "if a { b = 1; }\n go();"),
        ("if a: switch b { }; go();", "if a { switch b { } }\n go();"),
        ("switch x { case 0: if a: b = 1; }", "switch x { case 0: if a { b = 1; }; }"),
        ("if a return;", "if a: return;"),
        ("if a: return else { b(); }", "if a { return; } else { b(); }"),
        ("if a: return else { b(); };", "if a { return; } else { b(); }"),
        ("if a: { return; };", "if a { return; }"),
    ] {
        let source = body_of_main(written);
        let tree = parse(source.as_bytes(), FileId(0), "main");
        assert_eq!(tree.diagnostics.len(), 1, "{written}: {:?}", tree.diagnostics);
        assert_eq!(tree.diagnostics[0].code, Code::UnexpectedToken, "{written}");
        let applied = certain_edits_apply(source.as_bytes(), &tree);
        assert_eq!(String::from_utf8_lossy(&applied), body_of_main(fixed), "{written}");
        assert_eq!(problems(&applied), [], "{fixed}");
    }
    // Braces would give no value either, nothing stands for what is missing, and a comment would be lost.
    for written in [
        "let x := if a: return 1;",
        "go(if a: return);",
        "if a:",
        "if a:; go();",
        "if a: return; // b\n    else { }",
        "if not a go();",
        "if a\n        return;",
        "loop { if a break; }",
        "if a and, b: return;",
    ] {
        let source = body_of_main(written);
        let found = problems(source.as_bytes());
        assert_eq!(found.len(), 1, "{written}: {found:?}");
        assert!(found[0].2.iter().all(|edit| edit.0 != Applicability::Certain), "{written}: {found:?}");
    }
}
