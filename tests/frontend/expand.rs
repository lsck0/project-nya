//! Templates and their expansion: lazy, eager, block, pattern, loop body and limit operands, R-268; hygiene by scope
//! sets with the syntax parameters `current_loop`, `break` and `continue`, R-271; each expanded token's origin, R-273;
//! the short circuit of the boolean operators `and` and `or` in a built program, R-101; the prelude's control flow,
//! `language/core` templates expanded over the core `switch` and `loop`: `if`, `while`, `for`, `and`, `or`, `if let`
//! and `while let`, R-275; loops named by their variable or label, R-230; guards, R-276; and the `limit` a `while`
//! hands its `loop`, R-067. A test that builds and runs a program drives `cli::run` on the real platform; one that
//! checks drives it on the simulated platform. The template expansion differential, the evidence R-271 holds a built-in
//! rule to, runs generated programs written with the templates beside their core expansion, held to one exit code,
//! output and trap, and finds a planted expansion bug; its edge corpus is a template form beside its core twin written
//! by hand in the `switch` and `loop` the template expands to, R-268, R-275, both held to one output: `if` and `else
//! if`, `while` with and without `limit`, `and` and `or`, `if let` with its let-chain, `while let`, `for` over a range,
//! and the labelled `for:`, R-230, whose twin names its loops through the core's labelled blocks, R-284, the core's
//! spelling of a labelled `loop` being unstated. Expansions keep the identity of the form they came from: an error
//! inside one names the form as written, at the use, with no note showing the prelude's expansion and one showing a
//! user operator's, R-272. The pipe of `language/core`, R-218: a step is a plain call with the piped value first.
//!
//! P5's gate for expansion: prefixed literals over compile time functions and macros, R-195; `f"..."` and its hole
//! options, R-209, R-281; user macros built with `quote`, R-255, R-267; the `requires` of prelude operators, R-268;
//! `nya query expand`, R-272; re-expansion to depth 64 and the bounds macros run in, R-274; `unroll for`, R-275; and
//! the `(.{ _ })` hooks, R-280. The language server's side of R-255, R-272, R-274 and R-345 is `tests/lsp/`. An
//! expansion that needs itself to be computed is the one real cycle, an error naming each step, reported once and alike
//! under any schedule, R-198.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use fuzz::targets::{Plant, expansion_compare};
use harness::sim::{FileSystem, Platform, Random, RealFileSystem, Seed, SeededTest, SimulatedConsole, seeded_run};
use serde_json::Value;

use super::check::{
    CORE_PATH, LIBRARY_PATH, MAIN, ProgramRun, check_run, codes_and_lines, platform_with_std, primary_of, primary_site,
    program, program_path, program_run, project_check, with_main,
};
use crate::build_loop::{PROJECT, files_write, message, nya_json};

/// Words of the core forms the prelude's `if`, `if let` and `for` expand to, which the tests' sources never write, so
/// a span or note holding one shows an expansion.
const EXPANSION_WORDS: &[&str] = &["switch", "case", "loop", "break", "next()"];

fn collapsed(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// One error at the use of `form` on `line`, its message naming the form, no span inside `std/` and no span or note
/// showing an expansion.
fn form_error_assert(source: &[u8], form: &str, line: u64) {
    let written = String::from_utf8_lossy(source);
    assert!(EXPANSION_WORDS.iter().all(|word| !written.contains(word)), "the source writes no expansion word");
    let platform = platform_with_std(Seed(0));
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (1, 1), "one error inside `{form}`: {diagnostics:?}");
    let diagnostic = &diagnostics[0];
    let message = diagnostic["message"].as_str().expect("a message");
    assert!(message.contains(&format!("`{form}`")), "the message names `{form}` as written: {message}");
    assert_eq!(primary_of(diagnostic)["line"].as_u64(), Some(line), "the error is at the use: {diagnostic}");
    for span in diagnostic["spans"].as_array().expect("spans") {
        let file = span["file"].as_str().expect("a span names its file");
        assert!(!file.starts_with(LIBRARY_PATH), "no span points into the prelude's template: {span}");
        let text = span["text"].as_str().expect("a span's text");
        assert!(EXPANSION_WORDS.iter().all(|word| !text.contains(word)), "no span shows an expansion: {span}");
    }
    for note in diagnostic["notes"].as_array().expect("notes") {
        let text = note["text"].as_str().expect("a note's text");
        assert!(
            EXPANSION_WORDS.iter().all(|word| !text.contains(word)),
            "no note shows the prelude's expansion: {note}"
        );
    }
}

#[test]
fn r272_error_inside_for_names_the_for_at_the_use() {
    let source = b"scope main;\n\nconst Point := struct {\n    x: s32;\n    y: s32;\n};\n\nconst sum := fn(point: Point) -> s32 {\n    let mut total: s32 = 0;\n    for coordinate in point {\n        total = total + coordinate;\n    }\n    return total;\n};\n";
    form_error_assert(source, "for", 10);
}

#[test]
fn r272_error_inside_if_let_names_the_if_let_at_the_use() {
    let source = b"scope main;\n\nconst io := scope \"std/io\";\n\nconst report := fn(count: u32) {\n    if let .some(value) := count {\n        io.println(\"some\");\n    } else {\n        io.println(\"none\");\n    }\n};\n";
    form_error_assert(source, "if let", 6);
}

#[test]
fn r272_error_inside_if_names_the_if_at_the_use() {
    let source = b"scope main;\n\nconst io := scope \"std/io\";\n\nconst report := fn(count: u32) {\n    if count {\n        io.println(\"some\");\n    }\n};\n";
    form_error_assert(source, "if", 6);
}

#[test]
fn r272_error_inside_a_user_operator_is_at_the_use_with_its_expansion() {
    let platform = platform_with_std(Seed(0));
    let source = b"scope main;\n\nconst meta := scope \"std/meta\";\n\nconst Price := struct {\n    cents: s64;\n};\n\nconst Price.(_ + _) := fn(left: Price, $right: meta.Code) -> meta.Code {\n    return quote { Price.{ cents = $left.cents + $right } };\n};\n\nconst raised := fn(price: Price) -> Price {\n    return price + true;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (1, 1), "one error inside the operator's expansion: {diagnostics:?}");
    let primary = primary_of(&diagnostics[0]);
    assert_eq!(primary["line"].as_u64(), Some(14), "the error is at the use: {primary}");
    assert_eq!(primary["text"], "price + true", "the use as written: {primary}");
    let message = diagnostics[0]["message"].as_str().expect("a message");
    assert!(
        message.contains("`+`") || message.contains("`Price.(_ + _)`"),
        "the message names the user's operator as written: {message}"
    );
    let notes = diagnostics[0]["notes"].as_array().expect("notes");
    let expansion = notes
        .iter()
        .filter(|note| collapsed(note["text"].as_str().unwrap_or_default()).contains("price.cents + true"))
        .count();
    assert_eq!(expansion, 1, "one note shows the user operator's expansion: {notes:?}");
}

/// Where the checks of these tests write their source on the simulated platform.
const SOURCE_PATH: &str = "/project/main.nl";
const DUMP_EXPANSIONS: &str = "expansions";
const TRACE_PATH: &str = "/project/out/trace.json";
const INPUT_LENGTH_MAX: u64 = 256;

/// The words of the prelude's control flow forms, none of which reaches the core, R-275.
const TEMPLATE_WORDS: [&str; 6] = ["if", "else", "while", "for", "and", "or"];

/// The status `std`'s default crash handler ends a trapped process with, R-121.
const TRAP_STATUS: u8 = 101;

/// A run that exits 0 having printed `stdout` and nothing to standard error.
fn passed(stdout: &str) -> ProgramRun {
    ProgramRun { code: 0, stdout: stdout.to_owned(), stderr: String::new() }
}

/// The 1-based line and column of the first `needle` in `source`.
pub fn position(source: &str, needle: &str) -> (u64, u64) {
    let start = source.find(needle).unwrap_or_else(|| panic!("`{needle}` stands in the source"));
    let before = &source[..start];
    let line_start = before.rfind('\n').map_or(0, |newline| newline + 1);
    (before.matches('\n').count() as u64 + 1, (start - line_start) as u64 + 1)
}

/// The errors `nya check` reports over `source` on the simulated platform, and its exit code.
pub fn check_errors(source: &str) -> (u8, Vec<Value>) {
    check_errors_beside(source, &[])
}

/// The line and column of a diagnostic's primary span.
pub fn primary_position(diagnostic: &serde_json::Value) -> (Option<u64>, Option<u64>) {
    let span = &diagnostic["spans"][0];
    (span["line"].as_u64(), span["column"].as_u64())
}

#[test]
fn r268_lazy_operand_runs_only_where_spliced() {
    let source = r#"scope main;

const io := scope "std/io";

const noisy := fn(answer: b8) -> b8 {
    io.println("evaluated");
    return answer;
};

const main := fn() {
    let yes: b8 = true;
    let no: b8 = false;
    if no and noisy(true) {
        io.println("and taken");
    }
    if yes or noisy(true) {
        io.println("or taken");
    }
    if yes and noisy(false) {
        io.println("both taken");
    }
};
"#;
    let run = program_run("r268_lazy", source);
    assert_eq!(run, passed("or taken\nevaluated\n"), "a `meta.Code` right operand runs only when needed");
}

#[test]
fn r268_eager_operand_runs_once() {
    let source = r#"scope main;

const io := scope "std/io";

const noisy := fn(answer: b8) -> b8 {
    io.println("evaluated");
    return answer;
};

const counted := fn(count: u32) -> Range(u32) {
    io.println("counted");
    return 0..count;
};

const main := fn() {
    let yes: b8 = true;
    let three: u32 = 3;
    if noisy(true) {
        io.println("if taken");
    }
    if noisy(true) and yes {
        io.println("and taken");
    }
    if noisy(false) or yes {
        io.println("or taken");
    }
    for index in counted(three) {
        io.println("pass");
    }
};
"#;
    let run = program_run("r268_eager", source);
    let expected = "evaluated\nif taken\nevaluated\nand taken\nevaluated\nor taken\ncounted\npass\npass\npass\n";
    let message = "`if`'s condition, the left operand of `and` and `or` and `for`'s range each run once, R-101, R-275";
    assert_eq!(run, passed(expected), "{message}");
}

#[test]
fn r268_pattern_operand_binds_in_body() {
    let source = r#"scope main;

const io := scope "std/io";

const main := fn() {
    let found: ?u32 = .some(7);
    if let .some(seven) := found {
        if seven == 7 {
            io.println("if let bound seven");
        }
    }
    let three: u32 = 3;
    let mut steps: Range(u32) = 0..three;
    let mut total: u32 = 0;
    while let .some(index) := steps.next() {
        total = total + index;
    }
    if total == 3 {
        io.println("while let bound each index");
    }
    let mut kept: u32 = 0;
    for round in 0..three {
        let mut choice: ?u32 = .some(round);
        if round == 1 {
            choice = .none;
        }
        let .some(value) := choice else {
            continue;
        };
        kept = kept + value;
    }
    if kept == 2 {
        io.println("let else bound the rest");
    }
};
"#;
    let run = program_run("r268_pattern", source);
    let expected = "if let bound seven\nwhile let bound each index\nlet else bound the rest\n";
    assert_eq!(run, passed(expected), "a `meta.Pattern` operand binds its names where the template splices it");
}

#[test]
fn r268_block_operand_return_leaves_enclosing_function() {
    let source = r#"scope main;

const io := scope "std/io";

const classify := fn(value: u32) -> u32 {
    let small: u32 = 10;
    if value < small {
        return 1;
    }
    for index in 0..value {
        if index == small {
            return 2;
        }
    }
    return 3;
};

const main := fn() {
    let five: u32 = 5;
    let twenty: u32 = 20;
    if classify(five) == 1 {
        io.println("returned from the if");
    }
    if classify(twenty) == 2 {
        io.println("returned from the for");
    }
};
"#;
    let run = program_run("r268_block_return", source);
    let expected = "returned from the if\nreturned from the for\n";
    assert_eq!(run, passed(expected), "a block operand is spliced, never a closure");
}

#[test]
fn r268_place_operand_walks_the_array_not_a_copy() {
    let source = r#"scope main;

const io := scope "std/io";

const main := fn() {
    let mut values: u32[3] = .{ 1, 2, 3 };
    let mut total: u32 = 0;
    for value in values {
        if value == 1 {
            values[2] = 7;
        }
        total = total + value;
    }
    if total == 10 {
        io.println("walked the array");
    }
    if total == 6 {
        io.println("walked a copy");
    }
};
"#;
    let run = program_run("r268_place", source);
    assert_eq!(run, passed("walked the array\n"), "the walk sees the write made during it");
}

#[test]
fn r268_limit_operand_bounds_the_template_loop() {
    let template = r#"scope main;

const io := scope "std/io";

const main := fn() {
    let wanted: u32 = WANTED;
    let mut count: u32 = 0;
    while count < wanted limit iterations 3 {
        count = count + 1;
        io.println("pass");
    }
};
"#;
    let within = program_run("r268_limit_within", &template.replace("WANTED", "3"));
    assert_eq!(within, passed("pass\npass\npass\n"), "a body run 3 times passes `limit iterations 3`");
    let past_source = template.replace("WANTED", "4");
    let past = program_run("r268_limit_past", &past_source);
    let (line, column) = position(&past_source, "while");
    let site = program_path("r268_limit_past");
    let trapped = ProgramRun {
        code: TRAP_STATUS,
        stdout: "pass\npass\npass\npass\n".to_owned(),
        stderr: format!("trap: limit at {}:{line}:{column}\n", site.display()),
    };
    assert_eq!(past, trapped, "the 4th back edge traps with kind `limit` at the `while` word, R-121");
}

/// A `limit` clause is no value, R-067: the operand behind the word `limit` of a form is a `meta.Limit`, and one stands
/// in a quote as the whole clause of `limit $bound`, R-275.
#[test]
fn a_limit_operand_is_a_clause_wherever_a_template_writes_it() {
    const HOLE: u64 = 4;
    const QUOTE: u64 = 7;
    let taken = "const (often _ limit _ {_}) := fn($times: meta.Code, $bound: meta.Limit, $body: meta.LoopBody)";
    let as_code = taken.replace("$bound: meta.Limit", "$bound: meta.Code");
    let as_value = taken.replace("$bound: meta.Limit", "bound: u64");
    let within = taken.replace("_ limit _", "_ within _");
    for (template, clause, used, line) in [
        (taken, "limit $bound", "limit iterations 5", None),
        (taken, "limit $bound", "limit none", None),
        (&as_code, "limit $bound", "limit iterations 5", Some(HOLE)),
        (&as_code, "limit iterations $bound", "limit iterations 5", Some(HOLE)),
        (&as_value, "limit iterations $bound", "limit iterations 5", Some(HOLE)),
        (&within, "limit $bound", "within 5", Some(HOLE)),
        (taken, "limit iterations $bound", "limit iterations 5", Some(QUOTE)),
        (taken, "limit iterations left + $bound", "limit iterations 5", Some(QUOTE)),
    ] {
        let source = format!(
            "scope main;\nconst meta := scope \"std/meta\";\n\n{template} -> meta.Code {{\n    return quote {{\n        \
             let mut left: u64 = $times;\n        loop {clause} {{\n            if left == 0 {{\n                \
             break;\n            }}\n            left -= 1;\n            $body;\n        }}\n    }};\n}};\n\n\
             const main := fn() {{\n    let mut count: u32 = 0;\n    often 3 {used} {{\n        count += 1;\n    }}\n}};\n"
        );
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        let expected: Vec<(String, u64)> = line.iter().map(|&line| ("N0039".to_owned(), line)).collect();
        let found = codes_and_lines(&diagnostics);
        assert_eq!((code, found), (u8::from(line.is_some()), expected), "{template} {clause}: {diagnostics:?}");
    }
}

/// `nya check -compiler_dump expansions -compiler_trace out/trace.json -format json` over `source` on the simulated
/// platform, which must check: the platform, holding `std` and the trace, and the dump's events, one per expanded token.
fn expansion_tokens(source: &str) -> (Platform, Vec<serde_json::Value>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform_with_std(Seed(0)) };
    platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
    let line =
        ["check", SOURCE_PATH, "-compiler_dump", DUMP_EXPANSIONS, "-compiler_trace", TRACE_PATH, "-format", "json"];
    let arguments = line.map(str::to_owned);
    assert_eq!(cli::run(&arguments, &platform), 0, "the program checks: {source}");
    let tokens = String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|event| event["event"] == "dump" && event["stage"] == DUMP_EXPANSIONS)
        .collect();
    (platform, tokens)
}

/// Whether `text` is a name: a letter or `_` first, then letters, digits and `_`, and neither `_` nor `mut`.
fn is_name(text: &str) -> bool {
    text.starts_with(|first: char| first.is_ascii_alphabetic() || first == '_')
        && text.chars().all(|character| character.is_ascii_alphanumeric() || character == '_')
        && !matches!(text, "_" | "mut")
}

/// The names the template tokens of an expansion dump bind, each once: the name after `let` or `let mut`, a `case`
/// pattern's bare name, and a tag's one payload name, as `x` in `case .some(x)` or `let .some(x)`.
fn template_bound_names(tokens: &[serde_json::Value]) -> Vec<String> {
    let texts: Vec<&str> = tokens.iter().map(|token| token["text"].as_str().unwrap_or_default()).collect();
    let mut names: Vec<String> = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        let text = texts[index];
        let before = |back: usize| index.checked_sub(back).map(|at| texts[at]);
        let after = texts.get(index + 1).copied();
        let after_let = before(1) == Some("let") || (before(1) == Some("mut") && before(2) == Some("let"));
        let case_name = before(1) == Some("case") && after == Some("{");
        let tag_opens = matches!(before(4), Some("case" | "let" | "," | "("));
        let payload = before(1) == Some("(") && before(3) == Some(".") && tag_opens && matches!(after, Some(")" | ","));
        let bound = after_let || case_name || payload;
        if token["origin"] == "template" && is_name(text) && bound && !names.iter().any(|name| name == text) {
            names.push(text.to_owned());
        }
    }
    names
}

#[test]
fn r271_template_local_never_captures_caller_name() {
    let probe = r#"scope main;

const main := fn() {
    let two: u32 = 2;
    let mut total: u32 = 0;
    for index in 0..two {
        total = total + index;
    }
};
"#;
    let (_, tokens) = expansion_tokens(probe);
    let names = template_bound_names(&tokens);
    assert!(!names.is_empty(), "the `for` template keeps its walk in a local of its own, R-059: {tokens:?}");
    let caller_names = ["io", "main", "caller_two", "caller_total", "caller_index"];
    let clash = names.iter().find(|name| caller_names.contains(&name.as_str()));
    assert_eq!(clash, None, "the program's own names differ from the template's {names:?}");
    let declarations: String = names.iter().map(|name| format!("    let {name}: u32 = 7;\n")).collect();
    let sum: String = names.iter().map(|name| format!(" + {name}")).collect();
    let expected = 14 * names.len();
    let source = format!(
        "scope main;\n\nconst io := scope \"std/io\";\n\nconst main := fn() {{\n{declarations}    let caller_two: u32 = \
         2;\n    let mut caller_total: u32 = 0;\n    for caller_index in 0..caller_two {{\n        caller_total = \
         caller_total{sum};\n    }}\n    if caller_total == {expected} {{\n        io.println(\"the caller's \
         names\");\n    }}\n}};\n"
    );
    let run = program_run("r271_for_local", &source);
    let message = format!("the `for` template's locals {names:?} never shadow the body's names");
    assert_eq!(run, passed("the caller's names\n"), "{message}");
}

/// The dump names an operand as the name it is, where it stands, R-273.
#[test]
fn r122_a_padded_operand_of_an_expansion_is_dumped_joined() {
    let source =
        "scope main;\n\nconst main := fn() {\n    let is_ready := true;\n    if is\\   _ready { return; }\n};\n";
    let (_, tokens) = expansion_tokens(source);
    let operand = tokens.iter().find(|token| token["text"] == "is_ready").expect("the operand is dumped");
    assert_eq!((&operand["line"], &operand["column"]), (&serde_json::json!(5), &serde_json::json!(8)));
}

#[test]
fn r271_attachment_found_at_expansion_site() {
    let source = r#"scope main;

const io := scope "std/io";

const u32.walk := fn(count: u32) -> Range(u32) {
    return 0..count;
};

const main := fn() {
    let three: u32 = 3;
    let mut total: u32 = 0;
    for value in three {
        total = total + value;
    }
    if total == 3 {
        io.println("walked the count");
    }
};
"#;
    let run = program_run("r271_attachment", source);
    let message =
        "`$walked.walk()` finds the `u32.walk` only the user's scope attaches, never language/core's scope alone";
    assert_eq!(run, passed("walked the count\n"), "{message}");
}

#[test]
fn r271_bare_break_and_continue_act_on_the_for() {
    let source = r#"scope main;

const io := scope "std/io";

const main := fn() {
    let three: u32 = 3;
    let mut rounds: u32 = 0;
    while rounds < three {
        rounds = rounds + 1;
        for index in 0..three {
            if index == 1 {
                break;
            }
            io.println("inner");
        }
        io.println("outer");
    }
    for row in 0..three {
        for column in 0..three {
            if column == 1 {
                break;
            }
            io.println("cell");
        }
        io.println("row");
    }
    for index in 0..three {
        if index == 0 {
            continue;
        }
        io.println("after continue");
    }
};
"#;
    let run = program_run("r271_break_for", source);
    let expected = "inner\nouter\ninner\nouter\ninner\nouter\ncell\nrow\ncell\nrow\ncell\nrow\nafter continue\nafter \
                    continue\n";
    let message = "a `break` or `continue` in a `for` body acts on that `for`, a `for` in a `for` included";
    assert_eq!(run, passed(expected), "{message}");
}

#[test]
fn r271_break_in_code_operand_reaches_caller_loop() {
    let source = r#"scope main;

const io := scope "std/io";

const main := fn() {
    let two: u32 = 2;
    let three: u32 = 3;
    for round in 0..three {
        let mut steps: u32 = 0;
        while (if round == 1 { break; } else { steps < two }) {
            steps = steps + 1;
            io.println("step");
        }
        io.println("round end");
    }
    io.println("after the for");
};
"#;
    let run = program_run("r271_break_code", source);
    let expected = "step\nstep\nround end\nafter the for\n";
    let message = "a `break` in `while`'s `meta.Code` condition leaves the caller's `for`, never the `while`'s loop";
    assert_eq!(run, passed(expected), "{message}");
}

#[test]
fn r271_continue_in_loop_body_operand_acts_on_template_loop() {
    let source = r#"scope main;

const io := scope "std/io";

const main := fn() {
    let two: u32 = 2;
    let three: u32 = 3;
    let mut rounds: u32 = 0;
    while rounds < two {
        rounds = rounds + 1;
        let mut steps: u32 = 0;
        while steps < three {
            steps = steps + 1;
            if steps == 2 {
                continue;
            }
            io.println("step");
        }
        io.println("round");
    }
};
"#;
    let run = program_run("r271_continue_loop_body", source);
    let expected = "step\nstep\nround\nstep\nstep\nround\n";
    let message = "a bare `continue` in the inner `while`'s `meta.LoopBody` acts on that `while`'s own loop";
    assert_eq!(run, passed(expected), "{message}");
}

#[test]
fn r271_fn_resets_current_loop() {
    let source = r#"scope main;

const main := fn() {
    let three: u32 = 3;
    for index in 0..three {
        const leave := fn() {
            break;
        };
        if index == 1 {
            leave();
        }
    }
};
"#;
    let (code, errors) = check_errors(source);
    assert_eq!((code, errors.len()), (1, 1), "a `break` inside a `fn` has no loop: {errors:?}");
    let (line, column) = position(source, "break;");
    assert_eq!(primary_position(&errors[0]), (Some(line), Some(column)), "the error is at the `break`");
    let outside = r#"scope main;

const main := fn() {
    break;
};
"#;
    let (_, control) = check_errors(outside);
    assert_eq!(control.len(), 1, "a `break` outside any loop is one error: {control:?}");
    let identity = |diagnostic: &serde_json::Value| (diagnostic["code"].clone(), diagnostic["message"].clone());
    assert_eq!(identity(&errors[0]), identity(&control[0]), "the error is a `break` outside any loop");
}

#[test]
fn r271_user_label_stays_lexical_across_expansions() {
    let source = r#"scope main;

const io := scope "std/io";

const main := fn() {
    let three: u32 = 3;
    for row in 0..three {
        for column in 0..three {
            if column == 1 {
                continue row;
            }
            io.println("cell");
        }
        io.println("row end");
    }
    let mut pending: u32 = 2;
    while:retry pending > 0 {
        pending = pending - 1;
        for index in 0..three {
            if index == 0 {
                break retry;
            }
        }
        io.println("after the for");
    }
};
"#;
    let run = program_run("r271_label", source);
    assert_eq!(run, passed("cell\ncell\ncell\n"), "`continue row` and `break retry` reach the loops they name");
}

#[test]
fn r271_hygiene_alpha_equivalent_under_caller_renames() {
    let test = SeededTest {
        target: "frontend",
        name: "expand::r271_hygiene_alpha_equivalent_under_caller_renames",
        seeds_full: 10_000,
    };
    seeded_run(&test, |seed| {
        let mut random = Random::from_seed(seed);
        let length = random.below(INPUT_LENGTH_MAX + 1);
        let bytes: Vec<u8> = (0..length).map(|_| random.next_u64().to_le_bytes()[0]).collect();
        std::panic::catch_unwind(|| fuzz::targets::hygiene(&bytes)).map_err(|_| format!("input {bytes:?}"))
    });
}

#[test]
fn r273_operand_tokens_keep_user_spans() {
    let header = "scope main;\n\nconst io := scope \"std/io\";\n\nconst main := fn() {\n    let ready: b8 = true;\n    let three: u32 = 3;\n";
    let cases = [
        ("if missing_flag {\n        io.println(\"then\");\n    }\n", "missing_flag"),
        ("if ready {\n        io.println(missing_text);\n    }\n", "missing_text"),
        ("for index in 0..three {\n        io.println(missing_text);\n    }\n", "missing_text"),
        ("if ready and missing_flag {\n        io.println(\"both\");\n    }\n", "missing_flag"),
    ];
    for (statement, name) in cases {
        let source = format!("{header}    {statement}}};\n");
        let (code, errors) = check_errors(&source);
        assert_eq!((code, errors.len()), (1, 1), "one error in {statement:?}: {errors:?}");
        let (line, column) = position(&source, name);
        assert_eq!(primary_position(&errors[0]), (Some(line), Some(column)), "at the user's `{name}`: {statement:?}");
    }
}

/// An expanded token's text, line and column.
type TokenSpan = (String, u64, u64);

/// The text of `source` from the 1-based `line` and `column` to the end of that line.
fn text_from(source: &[u8], line: u64, column: u64) -> Option<&[u8]> {
    let line_text = source.split(|&byte| byte == b'\n').nth(usize::try_from(line).ok()?.checked_sub(1)?)?;
    line_text.get(usize::try_from(column).ok()?.checked_sub(1)?..)
}

#[test]
fn r273_template_tokens_keep_definition_span_and_expansion() {
    let source = r#"scope main;

const io := scope "std/io";

const main := fn() {
    let ready: b8 = true;
    if ready {
        io.println("ready");
    }
    if ready {
        io.println("again");
    }
};
"#;
    let (platform, tokens) = expansion_tokens(source);
    let core_path = Path::new(CORE_PATH);
    let core = platform.files.read(core_path).expect("language/core.nl reads");
    let (first_if, _) = position(source, "if ready");
    let (last_brace, _) = position(source, "    }\n};");
    let mut operands: Vec<TokenSpan> = Vec::new();
    let mut expansions: Vec<(u64, Vec<TokenSpan>)> = Vec::new();
    for token in &tokens {
        let text = token["text"].as_str().expect("a token has its text").to_owned();
        let (line, column) = (token["line"].as_u64(), token["column"].as_u64());
        let (Some(line), Some(column)) = (line, column) else { panic!("a token has its line and column: {token}") };
        match token["origin"].as_str() {
            Some("operand") => {
                assert_eq!(token["path"], SOURCE_PATH, "an operand's token keeps the user's file: {token}");
                assert!((first_if..=last_brace).contains(&line), "an operand's token is in an `if`: {token}");
                let at = text_from(source.as_bytes(), line, column).expect("the user's span is in the file");
                assert!(at.starts_with(text.as_bytes()), "the user's span holds the token: {token}");
                operands.push((text, line, column));
            }
            Some("template") => {
                assert_eq!(token["path"], core_path.to_string_lossy().as_ref(), "the definition's file: {token}");
                let at = text_from(&core, line, column).expect("the definition's span is in language/core.nl");
                assert!(at.starts_with(text.as_bytes()), "the definition's span holds the token: {token}");
                let expansion = token["expansion"].as_u64().expect("a template's token names its expansion");
                match expansions.iter_mut().find(|(id, _)| *id == expansion) {
                    Some((_, spans)) => spans.push((text, line, column)),
                    None => expansions.push((expansion, vec![(text, line, column)])),
                }
            }
            _ => panic!("a token's origin is `operand` or `template`: {token}"),
        }
    }
    let needles =
        ["ready {\n        io.println(\"ready\")", "ready {\n        io.println(\"again\")", "\"ready\"", "\"again\""];
    for needle in needles {
        let (line, column) = position(source, needle);
        let text = needle.split([' ', '(']).next().expect("a needle has a first token");
        let found = operands
            .iter()
            .any(|(token, at_line, at_column)| token == text && (*at_line, *at_column) == (line, column));
        assert!(found, "the operand `{text}` at {line}:{column} keeps its span: {operands:?}");
    }
    assert_eq!(expansions.len(), 2, "each `if` is its own expansion, one id per use: {expansions:?}");
    assert_eq!(expansions[0].1, expansions[1].1, "both copy one definition's tokens");
    assert!(expansions[0].1.iter().any(|(text, _, _)| text == "switch"), "`if` becomes a `switch`: {expansions:?}");
}

/// The expander's counters a check of `source` ends with, `expand.expansions`, `expand.copies` and
/// `expand.copy_hits`, each the last running total of its `C` events in the trace and 0 when it has none, and the
/// number of distinct expansion ids its dump names.
fn interning(source: &str) -> ([u64; 3], usize) {
    let (platform, tokens) = expansion_tokens(source);
    let trace: serde_json::Value =
        serde_json::from_slice(&platform.files.read(Path::new(TRACE_PATH)).expect("the trace is written"))
            .expect("the trace is JSON");
    let events = trace["traceEvents"].as_array().expect("the trace holds traceEvents");
    let total = |name: &str| {
        events
            .iter()
            .filter(|event| event["ph"] == "C" && event["name"] == name)
            .filter_map(|event| event["args"]["value"].as_u64())
            .next_back()
            .unwrap_or(0)
    };
    let counters = ["expand.expansions", "expand.copies", "expand.copy_hits"].map(total);
    let mut ids: Vec<u64> = tokens.iter().filter_map(|token| token["expansion"].as_u64()).collect();
    ids.sort_unstable();
    ids.dedup();
    (counters, ids.len())
}

#[test]
fn r271_prelude_expansions_interned_by_template_and_shape() {
    let header = "scope main;\n\nconst io := scope \"std/io\";\n\nconst main := fn() {\n    let ready: b8 = true;\n";
    let same = "    if ready {\n        io.println(\"ready\");\n    }\n";
    let other =
        "    if ready {\n        io.println(\"ready\");\n    } else {\n        io.println(\"waiting\");\n    }\n";
    let program = |statements: &[&str]| format!("{header}{}}};\n", statements.concat());
    let (base, base_ids) = interning(&program(&[]));
    let (one, one_ids) = interning(&program(&[same]));
    let (two, two_ids) = interning(&program(&[same, same]));
    let (three, three_ids) = interning(&program(&[same, same, other]));
    for [expansions, copies, hits] in [base, one, two, three] {
        assert_eq!(
            expansions,
            copies + hits,
            "each use makes a copy or shares one: {base:?} {one:?} {two:?} {three:?}"
        );
    }
    let added = |after: [u64; 3], before: [u64; 3]| [0, 1, 2].map(|at| after[at].wrapping_sub(before[at]));
    let [first_use, _, _] = added(one, base);
    assert_eq!(first_use, 1, "the first `if` is one use: {base:?} {one:?}");
    assert_eq!(added(two, one), [1, 0, 1], "a second `if` of the first's shape shares its copy: {one:?} {two:?}");
    let [other_use, _, _] = added(three, two);
    assert_eq!(other_use, 1, "an `if` of another shape is one use more: {two:?} {three:?}");
    let message = "each use keeps its own expansion id, R-273, while uses of one shape share a copy";
    assert_eq!((base_ids, one_ids, two_ids, three_ids), (0, 1, 2, 3), "{message}");
}

#[test]
fn r101_and_or_run_their_right_operand_only_when_needed() {
    let source = "scope main;\n\n@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;\n\n\
const noisy := fn(value: b8) -> b8 {\n    write(1, \"right\\n\", 6);\n    return value;\n};\n\n\
const report := fn(value: b8) {\n    switch value {\n        case true: { write(1, \"true\\n\", 5); };\n        \
case false: { write(1, \"false\\n\", 6); };\n    }\n};\n\n\
const main := fn() {\n    report(false and noisy(true));\n    report(true and noisy(false));\n    \
report(true and noisy(true));\n    report(true or noisy(false));\n    report(false or noisy(true));\n    \
report(false or noisy(false));\n    report(noisy(true) and noisy(false));\n    report(not false);\n    \
report(not true);\n    report(not noisy(false));\n};\n";
    let expected = "false\n\
right\nfalse\n\
right\ntrue\n\
true\n\
right\ntrue\n\
right\nfalse\n\
right\nright\nfalse\n\
true\n\
false\n\
right\ntrue\n";
    let run = program_run("r101_short_circuit", source);
    assert_eq!(run, ProgramRun { code: 0, stdout: expected.to_owned(), stderr: String::new() });
}
/// Every JSON event of `nya check <path> -format json` with `flags` after it, and the exit code.
fn checked_events(platform: &Platform, path: &str, flags: &[&str]) -> (u8, Vec<serde_json::Value>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    let mut arguments: Vec<String> = ["check", path, "-format", "json"].map(str::to_owned).to_vec();
    arguments.extend(flags.iter().map(|flag| (*flag).to_owned()));
    let code = cli::run(&arguments, &platform);
    let events = String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .collect();
    (code, events)
}

/// The function bodies `-compiler_dump expand` prints for `source` on the simulated platform, each as its stable
/// symbol and its body after every expansion, and the exit code.
fn expanded_bodies(source: &str) -> (u8, Vec<(String, String)>) {
    let platform = platform_with_std(Seed(0));
    platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
    let (code, events) = checked_events(&platform, SOURCE_PATH, &["-compiler_dump", "expand"]);
    let bodies = events
        .iter()
        .filter(|event| event["event"] == "dump" && event["stage"] == "expand")
        .map(|event| {
            let field = |name: &str| event[name].as_str().unwrap_or_default().to_owned();
            (field("function"), field("text"))
        })
        .collect();
    (code, bodies)
}

/// The body of the one function whose stable symbol, R-025, is `name` followed by its signature.
fn body_of<'bodies>(bodies: &'bodies [(String, String)], name: &str) -> &'bodies str {
    let prefix = format!("{name}(");
    let found: Vec<&str> =
        bodies.iter().filter(|(function, _)| function.starts_with(&prefix)).map(|(_, text)| text.as_str()).collect();
    assert_eq!(found.len(), 1, "one expanded body of `{name}` in {bodies:?}");
    found[0]
}

/// How often `word` stands as a whole word in `text`, an identifier holding it not counted.
fn word_count(text: &str, word: &str) -> usize {
    text.split(|character: char| !(character.is_alphanumeric() || character == '_'))
        .filter(|part| *part == word)
        .count()
}

/// The tokens of `text`: each identifier or keyword whole, each other character but whitespace alone, a string
/// literal's contents dropped so a word inside one is never read as code.
fn tokens(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        if character.is_alphanumeric() || character == '_' {
            let mut word = character.to_string();
            while let Some(next) = characters.next_if(|next| next.is_alphanumeric() || *next == '_') {
                word.push(next);
            }
            found.push(word);
        } else if character == '"' {
            let mut escaped = false;
            for inner in characters.by_ref() {
                if inner == '"' && !escaped {
                    break;
                }
                escaped = inner == '\\' && !escaped;
            }
            found.push("\"\"".to_owned());
        } else if !character.is_whitespace() {
            found.push(character.to_string());
        }
    }
    found
}

/// Whether the `if` at `index` of `tokens` opens a `switch` arm's guard, R-276: walking back over balanced brackets,
/// the first `case` comes before any: `{`, `;` or `};` that closes the statement.
fn opens_guard(tokens: &[String], index: usize) -> bool {
    let mut depth = 0_u32;
    for token in tokens[..index].iter().rev() {
        match token.as_str() {
            "}" | ")" | "]" => depth += 1,
            "{" | "(" | "[" if depth > 0 => depth -= 1,
            "{" | "(" | "[" | ";" => return false,
            "case" if depth == 0 => return true,
            _ => {}
        }
    }
    false
}

/// Every word of the prelude's control flow left in `text`, R-275, each with the token it stands at: `if` counts only
/// outside a `switch` arm's guard and `and` only outside a guard's top level, R-276, as both are words of the core
/// `switch`'s guard grammar there, and the `(_ and _)` inside a guard's parentheses is still the template.
fn template_words_left(text: &str) -> Vec<(usize, String)> {
    let tokens = tokens(text);
    let mut left = Vec::new();
    let mut guard: Option<u32> = None;
    for (index, token) in tokens.iter().enumerate() {
        if let Some(depth) = guard.as_mut() {
            match token.as_str() {
                "(" | "[" | "{" if *depth > 0 || token != "{" => {
                    *depth += 1;
                    continue;
                }
                ")" | "]" | "}" if *depth > 0 => {
                    *depth -= 1;
                    continue;
                }
                "{" => guard = None,
                "and" if *depth == 0 => continue,
                _ => {}
            }
        }
        if token == "if" && opens_guard(&tokens, index) {
            guard = Some(0);
            continue;
        }
        if TEMPLATE_WORDS.contains(&token.as_str()) {
            left.push((index, token.clone()));
        }
    }
    left
}

/// The kind, the path, the line and the column of the first line of `stderr` when it is the default handler's
/// `trap: <kind> at path:line:column`, R-121.
fn trap_site(stderr: &str) -> Option<(String, String, u64, u64)> {
    let line = stderr.lines().next()?;
    let (kind, site) = line.strip_prefix("trap: ")?.split_once(" at ")?;
    let mut parts = site.rsplitn(3, ':');
    let column = parts.next()?.parse::<u64>().ok()?;
    let line_number = parts.next()?.parse::<u64>().ok()?;
    let path = parts.next()?;
    Some((kind.to_owned(), path.to_owned(), line_number, column))
}

const IF_ELSE: &str = r#"scope main;

const io := scope "std/io";

const probe := fn(result: b8) -> b8 {
    io.println("probe");
    return result;
};

const classify := fn(value: u32) {
    if value < 10 {
        io.println("small");
    } else if value < 100 {
        io.println("medium");
    } else {
        io.println("large");
    }
};

const main := fn() {
    classify(3);
    classify(42);
    classify(500);
    if probe(true) {
        io.println("then");
    }
    if probe(false) {
        io.println("wrong");
    } else {
        io.println("else");
    }
};
"#;

#[test]
fn r275_if_else_if_and_else_branch_on_a_condition_run_once() {
    let run = program_run("r275_if_else", IF_ELSE);
    let stdout = "small\nmedium\nlarge\nprobe\nthen\nprobe\nelse\n".to_owned();
    let expected = ProgramRun { code: 0, stdout, stderr: String::new() };
    assert_eq!(run, expected, "`else if` is an `if` in the other arm, and `if` runs its condition once");
}

const LAZY_OPERANDS: &str = r#"scope main;

const io := scope "std/io";

const probe := fn(result: b8) -> b8 {
    io.println("probe");
    return result;
};

const main := fn() {
    let mut index: u32 = 0;
    while index < 3 and probe(true) {
        io.println("body");
        index = index + 1;
    }
    if false and probe(true) {
        io.println("wrong");
    } else {
        io.println("and skipped");
    }
    if true or probe(false) {
        io.println("or skipped");
    }
    if true and probe(false) {
        io.println("wrong");
    } else {
        io.println("and ran");
    }
    if false or probe(true) {
        io.println("or ran");
    }
};
"#;

#[test]
fn r275_while_condition_runs_every_iteration_and_the_right_of_and_or_is_lazy() {
    let run = program_run("r275_lazy_operands", LAZY_OPERANDS);
    let stdout = "probe\nbody\nprobe\nbody\nprobe\nbody\nand skipped\nor skipped\nprobe\nand ran\nprobe\nor ran\n";
    let expected = ProgramRun { code: 0, stdout: stdout.to_owned(), stderr: String::new() };
    assert_eq!(run, expected, "`while` reruns its condition, and `and` and `or` run the right only when needed");
}

const IF_LET_WHILE_LET: &str = r#"scope main;

const io := scope "std/io";

const Reading := union {
    value: u32;
    missing;
};

const reading_at := fn(index: u32) -> Reading {
    if index < 3 {
        return .value(index * 4);
    }
    return .missing;
};

const main := fn() {
    let mut index: u32 = 0;
    while let .value(level) := reading_at(index) {
        if level > 3 {
            io.println("high");
        } else {
            io.println("low");
        }
        index = index + 1;
    }
    if let .value(level) := reading_at(1) and level > 3 {
        io.println("chained");
    } else {
        io.println("wrong");
    }
    if let .value(level) := reading_at(0) and level > 3 {
        io.println("wrong");
    } else {
        io.println("guard failed");
    }
    if let .value(_) := reading_at(7) {
        io.println("wrong");
    } else {
        io.println("missing");
    }
};
"#;

#[test]
fn r275_if_let_its_let_chain_and_while_let_match_through_switch() {
    let run = program_run("r275_if_let_while_let", IF_LET_WHILE_LET);
    let stdout = "low\nhigh\nhigh\nchained\nguard failed\nmissing\n".to_owned();
    let expected = ProgramRun { code: 0, stdout, stderr: String::new() };
    assert_eq!(run, expected, "`while let` loops while the pattern matches, `if let ... and` takes the arm's guard");
}

const GUARD_LOWERING: &str = r#"scope main;

const Reading := union {
    value: u32;
    missing;
};

const reading_at := fn(index: u32) -> Reading {
    if index < 3 {
        return .value(index * 4);
    }
    return .missing;
};

const chained := fn(index: u32) -> u32 {
    let mut found: u32 = 0;
    if let .value(level) := reading_at(index) and level > 3 {
        found = level;
    } else {
        found = 1;
    }
    return found;
};

const banded := fn(reading: Reading) -> u32 {
    let mut found: u32 = 0;
    switch reading {
        case .value(level) if level > 1 and (level < 9 and level != 5): {
            found = level;
        };
        case .value(_): {};
        case .missing: {};
    }
    return found;
};
"#;

#[test]
fn r275_if_let_and_lowers_to_one_guarded_arm_whose_top_level_and_stays_core() {
    let (code, bodies) = expanded_bodies(GUARD_LOWERING);
    assert_eq!(code, 0, "the program checks: {bodies:?}");
    let chained = body_of(&bodies, "main.chained");
    assert_eq!(word_count(chained, "switch"), 1, "`if let ... and ... else` is one `switch`: {chained}");
    let arm = "case .value(level) if level > 3: {";
    assert_eq!(chained.matches(arm).count(), 1, "the chain's `and` is the arm's guard, `{arm}`: {chained}");
    assert_eq!(word_count(chained, "and"), 0, "the chain's `and` became the guard's `if`: {chained}");
    let banded = body_of(&bodies, "main.banded");
    let guard = "case .value(level) if level > 1 and ";
    assert_eq!(banded.matches(guard).count(), 1, "the guard's top-level `and` stays a core guard word: {banded}");
    assert_eq!(word_count(banded, "and"), 1, "the parenthesized `and` expands, the top-level one stays: {banded}");
    assert_eq!(word_count(banded, "switch"), 2, "the parenthesized `and` is a `switch` inside the guard: {banded}");
}

const FOR_RANGE: &str = r#"scope main;

const io := scope "std/io";

const main := fn() {
    let count: u32 = 4;
    for index in 0..count {
        if index == 1 {
            continue;
        }
        if index == 3 {
            break;
        }
        io.println("visit");
    }
    io.println("left");
};
"#;

#[test]
fn r275_for_walks_a_range_with_continue_and_break() {
    let run = program_run("r275_for_range", FOR_RANGE);
    let expected = ProgramRun { code: 0, stdout: "visit\nvisit\nleft\n".to_owned(), stderr: String::new() };
    assert_eq!(run, expected, "`for` walks `0..4`, skipping 1 by `continue` and leaving at 3 by `break`");
}

const FOR_CONSTANT_RANGE: &str = r#"scope main;

const io := scope "std/io";

const ROUNDS: u32 = 10000000;

const main := fn() {
    let mut count: u32 = 0;
    for _ in 0..ROUNDS {
        count = count + 1;
    }
    if count == ROUNDS {
        io.println("all rounds");
    }
};
"#;

#[test]
fn r275_for_over_a_constant_range_stays_one_run_time_loop() {
    let (code, bodies) = expanded_bodies(FOR_CONSTANT_RANGE);
    assert_eq!(code, 0, "the program checks: {bodies:?}");
    let main = body_of(&bodies, "main.main");
    assert_eq!(word_count(main, "loop"), 1, "the `for` over `0..ROUNDS` is one core `loop`: {main}");
    assert_eq!(main.matches("count = count + 1").count(), 1, "the body is copied once, never unrolled: {main}");
    let run = program_run("r275_for_constant_range", FOR_CONSTANT_RANGE);
    let expected = ProgramRun { code: 0, stdout: "all rounds\n".to_owned(), stderr: String::new() };
    assert_eq!(run, expected, "the loop runs its ten million rounds at run time");
}

const CORE_FORMS: &str = r#"scope main;

const Reading := union {
    value: u32;
    missing;
};

const reading_at := fn(index: u32) -> Reading {
    if index < 3 {
        return .value(index);
    }
    return .missing;
};

const main := fn() {
    let mut total: u32 = 0;
    let count: u32 = 4;
    for index in 0..count {
        if index == 1 or index == 2 {
            continue;
        } else if index > 2 and total > 0 {
            break;
        } else {
            total = total + index;
        }
    }
    while total < 10 limit iterations 20 {
        total = total + 1;
    }
    while total > 5 {
        total = total - 1;
    }
    if let .value(level) := reading_at(1) {
        total = total + level;
    }
    let mut index: u32 = 0;
    while let .value(level) := reading_at(index) {
        total = total + level;
        index = index + 1;
    }
};
"#;

#[test]
fn r275_the_prelude_control_flow_expands_to_switch_and_loop_alone() {
    let (code, bodies) = expanded_bodies(CORE_FORMS);
    assert_eq!(code, 0, "the program checks: {bodies:?}");
    for (function, text) in &bodies {
        let left = template_words_left(text);
        assert_eq!(left, Vec::new(), "a template's word never reaches the core outside a guard: {function}: {text}");
    }
    let main = body_of(&bodies, "main.main");
    assert_eq!(word_count(main, "loop"), 4, "the `for`, the two `while`s and the `while let` are four loops: {main}");
    assert!(word_count(main, "switch") > 0, "the branches are core `switch`es: {main}");
    let reading_at = body_of(&bodies, "main.reading_at");
    assert_eq!(word_count(reading_at, "loop"), 0, "an `if` adds no loop: {reading_at}");
    assert_eq!(word_count(reading_at, "switch"), 1, "the one `if` is one `switch`: {reading_at}");
}

#[test]
fn r275_while_takes_a_lazy_condition_and_a_loop_body() {
    let files = RealFileSystem::new();
    let mut sources = Vec::new();
    if files.exists(Path::new("lib/language/core.nl")) {
        sources.push(files.read(Path::new("lib/language/core.nl")).expect("language/core.nl reads"));
    }
    for path in files.read_dir(Path::new("lib/language/core")).unwrap_or_default() {
        sources.push(files.read(&path).expect("a language/core file reads"));
    }
    let text: Vec<String> = sources.iter().map(|source| String::from_utf8_lossy(source).into_owned()).collect();
    let words = text.join("\n").split_whitespace().collect::<Vec<_>>().join(" ");
    let declaration = "(while _ {_}) := fn($condition: meta.Code, $body: meta.LoopBody) -> meta.Code";
    assert_eq!(words.matches(declaration).count(), 1, "`language/core` declares `{declaration}` once");
}

#[test]
fn r275_an_expansion_that_needs_itself_is_one_cycle_error() {
    let platform = platform_with_std(Seed(0));
    let cycle = b"scope main;\n\nconst meta := scope \"std/meta\";\n\nconst (ping {_}) := fn($body: meta.Code) -> meta.Code {\n    return quote { pong { $body } };\n};\n\nconst (pong {_}) := fn($body: meta.Code) -> meta.Code {\n    return quote { ping { $body } };\n};\n\nconst main := fn() {\n    ping {}\n};\n";
    let (_, code, diagnostics) = check_run(&platform, cycle);
    assert_eq!((code, diagnostics.len()), (1, 1), "`ping` expands to `pong` and `pong` to `ping`: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"], "error");
    let message = diagnostics[0]["message"].as_str().unwrap_or_default();
    assert!(message.contains("ping") && message.contains("pong"), "the cycle error names each step: {message}");
    let spans = diagnostics[0]["spans"].as_array().expect("the error has spans");
    let lines: Vec<u64> = spans.iter().filter_map(|span| span["line"].as_u64()).collect();
    assert_eq!(lines, [6, 10], "the error is at `ping`'s use of `pong`, then at `pong`'s of `ping`, R-198");
    for seed in 1..16 {
        let (_, code, scheduled) = check_run(&platform_with_std(Seed(seed)), cycle);
        assert_eq!((code, &scheduled), (1, &diagnostics), "schedule seed {seed} starts the cycle at the same step");
    }
    let path = program_path("r275_expansion_cycle");
    let real = Platform::real();
    real.files.write(&path, cycle).expect("the program writes");
    let path = path.to_string_lossy().into_owned();
    let threaded = |threads: &str| -> Vec<serde_json::Value> {
        let (_, events) = checked_events(&real, &path, &["-compiler_threads", threads]);
        events.into_iter().filter(|event| event["event"] == "diagnostic").collect()
    };
    let one = threaded("1");
    assert_eq!(one.len(), 1, "one cycle, one error: {one:?}");
    for threads in ["2", "4", "8"] {
        assert_eq!(threaded(threads), one, "{threads} threads start the cycle at the step one thread does");
    }
}

const LOOP_VARIABLE_NAMES: &str = r#"scope main;

const io := scope "std/io";

const main := fn() {
    let rows: u32 = 3;
    let columns: u32 = 3;
    for row in 0..rows {
        for column in 0..columns {
            if column > row {
                continue row;
            }
            if row == 2 and column == 1 {
                break row;
            }
            io.println("cell");
        }
        io.println("row end");
    }
    io.println("done");
};
"#;

#[test]
fn r230_break_and_continue_name_a_for_by_its_loop_variable() {
    let run = program_run("r230_loop_variable_names", LOOP_VARIABLE_NAMES);
    let stdout = "cell\ncell\ncell\ncell\ndone\n".to_owned();
    let expected = ProgramRun { code: 0, stdout, stderr: String::new() };
    assert_eq!(run, expected, "`continue row;` and `break row;` act on the outer `for`, skipping its `row end`");
}

const LABELS: &str = r#"scope main;

const io := scope "std/io";

const main := fn() {
    let rounds: u32 = 4;
    let mut polls: u32 = 0;
    for:outer _ in 0..rounds {
        while true limit iterations 10 {
            polls = polls + 1;
            io.println("poll");
            if polls == 2 {
                continue outer;
            }
            if polls == 3 {
                break outer;
            }
        }
    }
    io.println("outer left");
    let columns: u32 = 3;
    let mut pending: u32 = 3;
    while:retry pending > 0 limit iterations 8 {
        pending = pending - 1;
        for _ in 0..columns {
            if pending == 1 {
                continue retry;
            }
            if pending == 0 {
                break retry;
            }
            io.println("attempt");
            break;
        }
        io.println("retry end");
    }
    let mut drained: u32 = 2;
    while:drain true {
        drained = drained - 1;
        if drained == 0 {
            break drain;
        }
        io.println("drain");
    }
    io.println("done");
};
"#;

#[test]
fn r230_labelled_for_and_while_are_named_by_their_label() {
    let run = program_run("r230_labels", LABELS);
    let stdout = "poll\npoll\npoll\nouter left\nattempt\nretry end\ndrain\ndone\n".to_owned();
    let expected = ProgramRun { code: 0, stdout, stderr: String::new() };
    assert_eq!(run, expected, "`for:outer`, `while:retry ... limit` and `while:drain` are left and continued by label");
}

const LABELLED_WHILE_LET: &str = r#"scope main;

const io := scope "std/io";

const Job := union {
    number: u32;
    none;
};

const job_at := fn(index: u32) -> Job {
    if index < 6 {
        return .number(index);
    }
    return .none;
};

const main := fn() {
    let mut index: u32 = 0;
    while:jobs let .number(job) := job_at(index) {
        index = index + 1;
        let mut attempts: u32 = 0;
        while attempts < 3 {
            attempts = attempts + 1;
            if job == 1 {
                continue jobs;
            }
            if job == 4 {
                break jobs;
            }
        }
        io.println("job done");
    }
    let mut again: u32 = 0;
    while:guarded let .number(job) := job_at(again) and job < 3 {
        again = again + 1;
        loop {
            if job == 0 {
                continue guarded;
            }
            break;
        }
        io.println("guarded");
    }
    let mut taken: u32 = 0;
    while:bounded let .number(job) := job_at(taken) limit iterations 8 {
        taken = taken + 1;
        if job == 1 {
            break bounded;
        }
        io.println("bounded");
    }
    let mut last: u32 = 0;
    while:both let .number(job) := job_at(last) and job < 5 limit iterations 8 {
        last = last + 1;
        if job < 4 {
            continue both;
        }
        io.println("both");
    }
};
"#;

#[test]
fn r230_a_labelled_while_let_is_named_by_its_label() {
    let run = program_run("r230_labelled_while_let", LABELLED_WHILE_LET);
    let stdout = "job done\njob done\njob done\nguarded\nguarded\nbounded\nboth\n".to_owned();
    let expected = ProgramRun { code: 0, stdout, stderr: String::new() };
    assert_eq!(run, expected, "`while:jobs let` is left and continued by its label, from an inner loop too");
}

#[test]
fn r230_a_name_no_enclosing_loop_carries_is_an_error() {
    let platform = platform_with_std(Seed(0));
    let named = b"scope main;\n\nconst count_open := fn(rows: u32) -> u32 {\n    let mut open: u32 = 0;\n    for:scan row in 0..rows {\n        if row == 2 {\n            continue row;\n        }\n        if row == 3 {\n            break scan;\n        }\n        open = open + 1;\n    }\n    return open;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, named);
    assert_eq!((code, diagnostics.len()), (0, 0), "a `for` answers to its variable and its label: {diagnostics:?}");
    let unknown = b"scope main;\n\nconst count_open := fn(rows: u32) -> u32 {\n    let mut open: u32 = 0;\n    for row in 0..rows {\n        if row == 2 {\n            continue cell;\n        }\n        open = open + 1;\n    }\n    return open;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, unknown);
    assert_eq!((code, diagnostics.len()), (1, 1), "`continue cell;` names no enclosing loop: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"], "error");
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(7), "the error is at the `continue`");
    let unlabelled = b"scope main;\n\nconst drain := fn(start: u32) -> u32 {\n    let mut pending: u32 = start;\n    while pending > 0 limit iterations 8 {\n        pending = pending - 1;\n        if pending == 1 {\n            break pending;\n        }\n    }\n    return pending;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, unlabelled);
    assert_eq!((code, diagnostics.len()), (1, 1), "a `while` has no loop variable to be named by: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"], "error");
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(8), "the error is at the `break`");
}

#[test]
fn r230_a_tuple_binding_labels_nothing() {
    let platform = platform_with_std(Seed(0));
    let labelled = b"scope main;\n\nconst count_unequal := fn(pairs: Slice(*(u32, u32))) -> u32 {\n    let mut total: u32 = 0;\n    for:pair (low, high) in pairs {\n        if low == high {\n            continue pair;\n        }\n        total = total + 1;\n    }\n    return total;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, labelled);
    assert_eq!((code, diagnostics.len()), (0, 0), "a tuple binding's `for` answers to its label: {diagnostics:?}");
    let named = b"scope main;\n\nconst count_unequal := fn(pairs: Slice(*(u32, u32))) -> u32 {\n    let mut total: u32 = 0;\n    for (low, high) in pairs {\n        if low == high {\n            continue low;\n        }\n        total = total + 1;\n    }\n    return total;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, named);
    assert_eq!((code, diagnostics.len()), (1, 1), "`low` of `(low, high)` names no loop: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"], "error");
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(7), "the error is at the `continue`");
}

const GUARDS: &str = r#"scope main;

const io := scope "std/io";

const Reading := union {
    value: u32;
    missing;
};

const describe := fn(reading: Reading) {
    switch reading {
        case .value(level) if level != 0 and 12 / level > 3: {
            io.println("steep");
        };
        case .value(level) if (level > 4 and level < 8) and level != 6: {
            io.println("band");
        };
        case .value(_): {
            io.println("flat");
        };
        case .missing: {
            io.println("missing");
        };
    }
};

const main := fn() {
    describe(.value(0));
    describe(.value(2));
    describe(.value(5));
    describe(.value(6));
    describe(.value(12));
    describe(.missing);
    let found: Reading = .value(2000);
    if let .value(port) := found and port > 1024 {
        io.println("high port");
    }
};
"#;

#[test]
fn r276_guard_conditions_join_with_and_left_to_right_and_short_circuit() {
    let run = program_run("r276_guards", GUARDS);
    let stdout = "flat\nsteep\nband\nflat\nflat\nmissing\nhigh port\n".to_owned();
    let expected = ProgramRun { code: 0, stdout, stderr: String::new() };
    assert_eq!(run, expected, "a failed guard tries the next arm, and `level != 0` keeps `12 / level` from running");
}

#[test]
fn r276_a_guard_that_is_not_a_condition_is_an_error() {
    let platform = platform_with_std(Seed(0));
    let guarded = b"scope main;\n\nconst Reading := union {\n    value: u32;\n    missing;\n};\n\nconst level_of := fn(reading: Reading) -> u32 {\n    let mut found: u32 = 0;\n    switch reading {\n        case .value(level) if level > 3 and level < 9: {\n            found = level;\n        };\n        case .value(_): {};\n        case .missing: {};\n    }\n    return found;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, guarded);
    assert_eq!((code, diagnostics.len()), (0, 0), "conditions joined by `and` guard an arm: {diagnostics:?}");
    let integer = b"scope main;\n\nconst Reading := union {\n    value: u32;\n    missing;\n};\n\nconst level_of := fn(reading: Reading) -> u32 {\n    let mut found: u32 = 0;\n    switch reading {\n        case .value(level) if level: {\n            found = level;\n        };\n        case .value(_): {};\n        case .missing: {};\n    }\n    return found;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, integer);
    assert_eq!((code, diagnostics.len()), (1, 1), "a `u32` is no guard condition: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"], "error");
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(11), "the error is at the guard");
}

#[test]
fn r276_a_guard_is_ignored_by_the_coverage_check() {
    let platform = platform_with_std(Seed(0));
    let guarded = b"scope main;\n\nconst Reading := union {\n    value: u32;\n    missing;\n};\n\nconst level_of := fn(reading: Reading) -> u32 {\n    let mut found: u32 = 0;\n    switch reading {\n        case .value(level) if level > 3: {\n            found = 1;\n        };\n        case .value(level) if level <= 3: {};\n        case .missing: {};\n    }\n    return found;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, guarded);
    assert_eq!((code, diagnostics.len()), (1, 1), "two guarded `.value` arms cover no `.value`: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"], "error");
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(10), "the error is at the `switch`");
    let message = diagnostics[0]["message"].as_str().unwrap_or_default();
    assert!(message.contains(".value"), "the error names the variant left uncovered: {message}");
}

const WHILE_LIMIT: &str = r#"scope main;

const io := scope "std/io";

const TICKS_MAX: u32 = 3;

const run_down := fn(start: u32) {
    let mut remaining: u32 = start;
    while remaining > 0 limit iterations TICKS_MAX {
        remaining = remaining - 1;
        io.println("tick");
    }
    io.println("passed");
};

const main := fn() {
    run_down(3);
    run_down(4);
};
"#;

#[test]
fn r067_while_limit_passes_n_iterations_and_traps_at_the_next() {
    let name = "r067_while_limit";
    let run = program_run(name, WHILE_LIMIT);
    let stdout = "tick\ntick\ntick\npassed\ntick\ntick\ntick\ntick\n".to_owned();
    assert_eq!((run.code, run.stdout), (TRAP_STATUS, stdout), "three runs pass, the fourth back edge traps");
    let (kind, path, line, column) = trap_site(&run.stderr).unwrap_or_else(|| panic!("a trap line: {:?}", run.stderr));
    assert_eq!(kind, "limit");
    assert!(path.ends_with(&format!("{name}/main.nl")), "the trap names the program: {path}");
    assert_eq!(
        (line, column),
        (9, 5),
        "R-121: the trap's site is the `while` word, which stands for the `loop` it expands to"
    );
}

const LOOP_LIMIT_CONTINUE: &str = r#"scope main;

const io := scope "std/io";

const spin := fn(rounds: u32) {
    let mut passes: u32 = 0;
    loop limit iterations 2 {
        passes = passes + 1;
        io.println("pass");
        if passes < rounds {
            continue;
        }
        break;
    }
};

const main := fn() {
    spin(3);
    io.println("spun");
    spin(4);
    io.println("wrong");
};
"#;

#[test]
fn r067_loop_limit_counts_continue_as_a_back_edge() {
    let name = "r067_loop_limit_continue";
    let run = program_run(name, LOOP_LIMIT_CONTINUE);
    let stdout = "pass\npass\npass\nspun\npass\npass\npass\n".to_owned();
    assert_eq!((run.code, run.stdout), (TRAP_STATUS, stdout), "two `continue`s pass, the third traps");
    let (kind, path, line, column) = trap_site(&run.stderr).unwrap_or_else(|| panic!("a trap line: {:?}", run.stderr));
    assert_eq!(kind, "limit");
    assert!(path.ends_with(&format!("{name}/main.nl")), "the trap names the program: {path}");
    assert_eq!((line, column), (7, 5), "R-121: the trap's site is the `loop` word");
}

const LIMIT_NONE: &str = r#"scope main;

const io := scope "std/io";

const main := fn() {
    let rounds: u32 = 1000000;
    let mut index: u32 = 0;
    while index < rounds {
        index = index + 1;
    }
    let mut other: u32 = 0;
    while other < rounds limit none {
        other = other + 1;
    }
    let mut spins: u32 = 0;
    loop {
        spins = spins + 1;
        if spins == rounds {
            break;
        }
    }
    io.println("unbounded");
};
"#;

#[test]
fn r067_while_without_limit_hands_limit_none() {
    let (code, bodies) = expanded_bodies(LIMIT_NONE);
    assert_eq!(code, 0, "the program checks: {bodies:?}");
    let main = body_of(&bodies, "main.main");
    assert_eq!(word_count(main, "loop"), 3, "the two `while`s and the `loop` are three core loops: {main}");
    let handed = main.matches("loop limit none {").count();
    assert_eq!(handed, 2, "the bare `while` hands `limit none` to its `loop`, as the `limit none` one does: {main}");
    let run = program_run("r067_limit_none", LIMIT_NONE);
    let expected = ProgramRun { code: 0, stdout: "unbounded\n".to_owned(), stderr: String::new() };
    assert_eq!(run, expected, "a bare `while`, `limit none` and a bare `loop` bound nothing");
}

/// The bytes the generator draws one differential program from.
const GENERATED_INPUT_LENGTH: u64 = 256;
/// Seeds the planted expansion bug must be found within.
const PLANTED_SEED_BUDGET: u64 = 100;

/// The generator's input for one seed: `GENERATED_INPUT_LENGTH` bytes from the seed's stream.
fn generated_input(seed: Seed) -> Vec<u8> {
    let mut random = Random::from_seed(seed);
    (0..GENERATED_INPUT_LENGTH).map(|_| random.next_u64().to_le_bytes()[0]).collect()
}

#[test]
fn r271_generated_template_programs_run_as_their_core_expansion_for_1k_seeds() {
    let test = SeededTest {
        target: "frontend",
        name: "r271_generated_template_programs_run_as_their_core_expansion_for_1k_seeds",
        seeds_full: 1000,
    };
    seeded_run(&test, |seed| match expansion_compare(&generated_input(seed), None)? {
        0 => Err("the generated program uses no template".to_owned()),
        _ => Ok(()),
    });
}

#[test]
fn r271_differential_finds_a_planted_eager_and() {
    let found = (0..PLANTED_SEED_BUDGET).find(|&seed| {
        let input = generated_input(Seed(seed));
        expansion_compare(&input, Some(Plant::ExpansionAndEager)).is_err()
            && matches!(expansion_compare(&input, None), Ok(uses) if uses > 0)
    });
    assert!(found.is_some(), "an `and` running its right operand eagerly is found within {PLANTED_SEED_BUDGET} seeds");
}

/// Runs the template form and its core twin, and holds both to exit 0, `stdout` exactly and no standard error.
fn differential(name: &str, template: &str, core: &str, stdout: &str) {
    let expected = ProgramRun { code: 0, stdout: stdout.to_owned(), stderr: String::new() };
    assert_eq!(program_run(&format!("{name}_core"), core), expected, "the core twin of {name} runs");
    assert_eq!(program_run(&format!("{name}_template"), template), expected, "the template form of {name} runs");
}

const IF_TEMPLATE: &str = r#"scope main;

const io := scope "std/io";

const condition := fn(label: String, result: b8) -> b8 {
    io.println(label);
    return result;
};

const classify := fn(value: u32) {
    if condition("small?", value < 10) {
        io.println("small");
    } else if condition("medium?", value < 100) {
        io.println("medium");
    } else {
        io.println("large");
    }
    if condition("answer?", value == 42) {
        io.println("answer");
    }
};

const main := fn() {
    classify(3);
    classify(42);
    classify(500);
};
"#;

const IF_CORE: &str = r#"scope main;

const io := scope "std/io";

const condition := fn(label: String, result: b8) -> b8 {
    io.println(label);
    return result;
};

const classify := fn(value: u32) {
    switch condition("small?", value < 10) {
        case true: {
            io.println("small");
        };
        case false: {
            switch condition("medium?", value < 100) {
                case true: {
                    io.println("medium");
                };
                case false: {
                    io.println("large");
                };
            }
        };
    }
    switch condition("answer?", value == 42) {
        case true: {
            io.println("answer");
        };
        case false: {};
    }
};

const main := fn() {
    classify(3);
    classify(42);
    classify(500);
};
"#;

#[test]
fn r271_if_else_chain_runs_each_condition_once_as_its_switch_expansion() {
    differential(
        "if_else",
        IF_TEMPLATE,
        IF_CORE,
        "small?\nsmall\nanswer?\n\
         small?\nmedium?\nmedium\nanswer?\nanswer\n\
         small?\nmedium?\nlarge\nanswer?\n",
    );
}

const WHILE_TEMPLATE: &str = r#"scope main;

const io := scope "std/io";

const condition := fn(label: String, result: b8) -> b8 {
    io.println(label);
    return result;
};

const main := fn() {
    let mut count: u32 = 0;
    while condition("count?", count < 3) {
        io.println("tick");
        count = count + 1;
    }
    let mut rounds: u32 = 0;
    while condition("rounds?", rounds < 2) limit iterations 2 {
        io.println("round");
        rounds = rounds + 1;
    }
    io.println("done");
};
"#;

const WHILE_CORE: &str = r#"scope main;

const io := scope "std/io";

const condition := fn(label: String, result: b8) -> b8 {
    io.println(label);
    return result;
};

const main := fn() {
    let mut count: u32 = 0;
    loop {
        switch condition("count?", count < 3) {
            case true: {};
            case false: {
                break;
            };
        }
        io.println("tick");
        count = count + 1;
    }
    let mut rounds: u32 = 0;
    loop limit iterations 2 {
        switch condition("rounds?", rounds < 2) {
            case true: {};
            case false: {
                break;
            };
        }
        io.println("round");
        rounds = rounds + 1;
    }
    io.println("done");
};
"#;

#[test]
fn r271_while_runs_its_condition_every_iteration_as_its_loop_expansion() {
    differential(
        "while",
        WHILE_TEMPLATE,
        WHILE_CORE,
        "count?\ntick\ncount?\ntick\ncount?\ntick\ncount?\n\
         rounds?\nround\nrounds?\nround\nrounds?\n\
         done\n",
    );
}

const AND_OR_TEMPLATE: &str = r#"scope main;

const io := scope "std/io";

const noisy := fn(value: b8) -> b8 {
    io.println("right evaluated");
    return value;
};

const both := fn(left: b8, right: b8) {
    if left and noisy(right) {
        io.println("and true");
    } else {
        io.println("and false");
    }
};

const either := fn(left: b8, right: b8) {
    if left or noisy(right) {
        io.println("or true");
    } else {
        io.println("or false");
    }
};

const main := fn() {
    both(false, true);
    both(true, false);
    both(true, true);
    either(true, false);
    either(false, true);
    either(false, false);
};
"#;

const AND_OR_CORE: &str = r#"scope main;

const io := scope "std/io";

const noisy := fn(value: b8) -> b8 {
    io.println("right evaluated");
    return value;
};

const both := fn(left: b8, right: b8) {
    let condition := switch left {
        case true: {
            noisy(right)
        };
        case false: {
            false
        };
    };
    switch condition {
        case true: {
            io.println("and true");
        };
        case false: {
            io.println("and false");
        };
    }
};

const either := fn(left: b8, right: b8) {
    let condition := switch left {
        case true: {
            true
        };
        case false: {
            noisy(right)
        };
    };
    switch condition {
        case true: {
            io.println("or true");
        };
        case false: {
            io.println("or false");
        };
    }
};

const main := fn() {
    both(false, true);
    both(true, false);
    both(true, true);
    either(true, false);
    either(false, true);
    either(false, false);
};
"#;

#[test]
fn r271_and_or_run_their_right_operand_as_their_switch_expansion() {
    differential(
        "and_or",
        AND_OR_TEMPLATE,
        AND_OR_CORE,
        "and false\nright evaluated\nand false\nright evaluated\nand true\n\
         or true\nright evaluated\nor true\nright evaluated\nor false\n",
    );
}

const FOR_TEMPLATE: &str = r#"scope main;

const io := scope "std/io";

const main := fn() {
    for value in 0..6 {
        if value == 1 {
            continue;
        }
        if value == 4 {
            break;
        }
        io.println("step");
    }
    for _ in 0..2 {
        io.println("pass");
    }
    io.println("after");
};
"#;

const FOR_CORE: &str = r#"scope main;

const io := scope "std/io";

const main := fn() {
    let mut values := (0..6).walk();
    loop {
        switch values.next() {
            case .some(value): {
                switch value == 1 {
                    case true: {
                        continue;
                    };
                    case false: {};
                }
                switch value == 4 {
                    case true: {
                        break;
                    };
                    case false: {};
                }
                io.println("step");
            };
            case .none: {
                break;
            };
        }
    }
    let mut passes := (0..2).walk();
    loop {
        switch passes.next() {
            case .some(_): {
                io.println("pass");
            };
            case .none: {
                break;
            };
        }
    }
    io.println("after");
};
"#;

#[test]
fn r271_for_over_range_with_break_and_continue_runs_as_its_walk_loop_expansion() {
    differential("for_range", FOR_TEMPLATE, FOR_CORE, "step\nstep\nstep\npass\npass\nafter\n");
}

const IF_LET_TEMPLATE: &str = r#"scope main;

const io := scope "std/io";

const lookup := fn(label: String, found: ?u32) -> ?u32 {
    io.println(label);
    return found;
};

const main := fn() {
    if let .some(port) := lookup("high?", .some(8080)) and port > 1024 {
        io.println("high port");
    } else {
        io.println("no high port");
    }
    if let .some(port) := lookup("low?", .some(80)) and port > 1024 {
        io.println("high port");
    } else {
        io.println("no high port");
    }
    if let .some(_) := lookup("none?", .none) {
        io.println("some port");
    } else {
        io.println("no port");
    }
};
"#;

const IF_LET_CORE: &str = r#"scope main;

const io := scope "std/io";

const lookup := fn(label: String, found: ?u32) -> ?u32 {
    io.println(label);
    return found;
};

const main := fn() {
    switch lookup("high?", .some(8080)) {
        case .some(port) if port > 1024: {
            io.println("high port");
        };
        case _: {
            io.println("no high port");
        };
    }
    switch lookup("low?", .some(80)) {
        case .some(port) if port > 1024: {
            io.println("high port");
        };
        case _: {
            io.println("no high port");
        };
    }
    switch lookup("none?", .none) {
        case .some(_): {
            io.println("some port");
        };
        case _: {
            io.println("no port");
        };
    }
};
"#;

#[test]
fn r271_if_let_chain_runs_its_value_once_as_its_guarded_switch_expansion() {
    differential("if_let", IF_LET_TEMPLATE, IF_LET_CORE, "high?\nhigh port\nlow?\nno high port\nnone?\nno port\n");
}

const WHILE_LET_TEMPLATE: &str = r#"scope main;

const io := scope "std/io";

const pending := fn(remaining: u32) -> ?u32 {
    io.println("next?");
    if remaining > 0 {
        return .some(remaining);
    }
    return .none;
};

const main := fn() {
    let mut remaining: u32 = 3;
    while let .some(count) := pending(remaining) {
        if count == 2 {
            io.println("two");
        } else {
            io.println("other");
        }
        remaining = remaining - 1;
    }
    io.println("done");
};
"#;

const WHILE_LET_CORE: &str = r#"scope main;

const io := scope "std/io";

const pending := fn(remaining: u32) -> ?u32 {
    io.println("next?");
    switch remaining > 0 {
        case true: {
            return .some(remaining);
        };
        case false: {};
    }
    return .none;
};

const main := fn() {
    let mut remaining: u32 = 3;
    loop {
        switch pending(remaining) {
            case .some(count): {
                switch count == 2 {
                    case true: {
                        io.println("two");
                    };
                    case false: {
                        io.println("other");
                    };
                }
                remaining = remaining - 1;
            };
            case _: {
                break;
            };
        }
    }
    io.println("done");
};
"#;

#[test]
fn r271_while_let_matches_every_iteration_as_its_loop_switch_expansion() {
    differential(
        "while_let",
        WHILE_LET_TEMPLATE,
        WHILE_LET_CORE,
        "next?\nother\nnext?\ntwo\nnext?\nother\nnext?\ndone\n",
    );
}

const FOR_LABEL_TEMPLATE: &str = r#"scope main;

const io := scope "std/io";

const main := fn() {
    let mut rows: s32 = 0;
    for:outer _ in 0..4 {
        rows = rows + 1;
        for cell in 0..2 {
            if rows == 3 {
                break outer;
            }
            if cell == rows {
                continue outer;
            }
            io.println("cell");
        }
        io.println("row end");
    }
    io.println("after");
};
"#;

const FOR_LABEL_CORE: &str = r#"scope main;

const io := scope "std/io";

const main := fn() {
    let mut rows: s32 = 0;
    block:outer {
        let mut row_walk := (0..4).walk();
        loop {
            switch row_walk.next() {
                case .some(_): {
                    block:outer_row {
                        rows = rows + 1;
                        let mut cell_walk := (0..2).walk();
                        loop {
                            switch cell_walk.next() {
                                case .some(cell): {
                                    switch rows == 3 {
                                        case true: {
                                            break outer;
                                        };
                                        case false: {};
                                    }
                                    switch cell == rows {
                                        case true: {
                                            break outer_row;
                                        };
                                        case false: {};
                                    }
                                    io.println("cell");
                                };
                                case .none: {
                                    break;
                                };
                            }
                        }
                        io.println("row end");
                    }
                };
                case .none: {
                    break;
                };
            }
        }
    }
    io.println("after");
};
"#;

#[test]
fn r271_labelled_for_continues_and_breaks_its_outer_loop_as_its_walk_loop_expansion() {
    differential("for_label", FOR_LABEL_TEMPLATE, FOR_LABEL_CORE, "cell\ncell\ncell\nrow end\nafter\n");
}

// ------------------------------------------------------------------------------------------------------ P5's gate

const PROGRAM_DIRECTORY: &str = "target/frontend/expand";
const EXPANSION_DEPTH_MAX: usize = 64;

/// What `nya run -format json` gave for one program: the exit code its summary names and the program's standard
/// output and standard error.
#[derive(PartialEq, Debug)]
pub struct ExpandRun {
    pub exit_code: Option<u64>,
    pub stdout: String,
    pub stderr: String,
}

/// The directory `program_run` writes the program `name` to.
fn program_directory(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(PROGRAM_DIRECTORY).join(name)
}

/// Writes `source` as `main.nl` into `target/frontend/expand/<name>/` and runs it through `cli::run` on the real
/// platform, a single file program.
pub fn expand_run(name: &str, source: &str) -> ExpandRun {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..crate::process::platform_limited() };
    let directory = program_directory(name);
    let path = directory.join("main.nl");
    platform.files.write(&path, source.as_bytes()).expect("the program writes");
    let arguments = ["run", &path.to_string_lossy(), "-format", "json"].map(str::to_owned);
    cli::run(&arguments, &platform);
    let events: Vec<Value> = String::from_utf8_lossy(&console.output())
        .lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|_| panic!("every line is one JSON event: {line}")))
        .collect();
    let stream = |name: &str| -> String {
        events
            .iter()
            .filter(|event| event["event"] == "output" && event["stream"] == name)
            .filter_map(|event| event["text"].as_str())
            .collect()
    };
    let exit_code =
        events.last().filter(|event| event["event"] == "summary").and_then(|event| event["exit_code"].as_u64());
    ExpandRun { exit_code, stdout: stream("stdout"), stderr: stream("stderr") }
}

/// A run that exits 0 having printed `stdout` and nothing to standard error.
pub fn expand_passed(stdout: &str) -> ExpandRun {
    ExpandRun { exit_code: Some(0), stdout: stdout.to_owned(), stderr: String::new() }
}

/// `check_errors` with each `(path, text)` of `files` written beside `SOURCE_PATH` first, under the project root
/// `/project`, the simulated working directory.
pub fn check_errors_beside(source: &str, files: &[(&str, &str)]) -> (u8, Vec<Value>) {
    let platform = platform_with_std(Seed(0));
    for (path, text) in files {
        platform.files.write(Path::new(path), text.as_bytes()).expect("the simulated file system writes");
    }
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    (code, diagnostics.into_iter().filter(|diagnostic| diagnostic["severity"] == "error").collect())
}

/// The texts of a diagnostic's notes of `kind`, `note` or `help`, and of its edits when `kind` is `help`.
pub fn note_texts(diagnostic: &Value, kind: &str) -> Vec<String> {
    let notes = diagnostic["notes"].as_array().into_iter().flatten();
    let mut texts: Vec<String> =
        notes.filter(|note| note["kind"] == kind).filter_map(|note| note["text"].as_str()).map(str::to_owned).collect();
    if kind == "help" {
        let edits = diagnostic["edits"].as_array().into_iter().flatten();
        texts.extend(edits.filter_map(|edit| edit["text"].as_str()).map(str::to_owned));
    }
    texts
}

/// Asserts that `source` gives exactly one error, at the first `needle`, and returns it.
fn one_error_at(source: &str, needle: &str, case: &str) -> Value {
    let (code, errors) = check_errors(source);
    assert_eq!((code, errors.len()), (1, 1), "{case} is one error: {errors:?}");
    let (line, column) = position(source, needle);
    assert_eq!(primary_position(&errors[0]), (Some(line), Some(column)), "{case}: the error is at `{needle}`");
    errors.into_iter().next().expect("one error")
}

#[test]
fn r195_prefixed_literal_hands_raw_text_to_compile_time_function() {
    let source = r#"scope main;

const io := scope "std/io";

/// The bytes of `0`, `9` and `A`: a `char` has no arithmetic, R-108, so the digits are compared as `u8`s.
const DIGIT_ZERO: u8 = 48;
const DIGIT_NINE: u8 = 57;
const LETTER_A: u8 = 65;

const base36 := fn($text: String) -> u64 {
    let bytes := text.bytes();
    let mut value: u64 = 0;
    for index in 0..bytes.count {
        let byte: u8 = bytes[index];
        let mut digit: u64 = 0;
        if byte >= DIGIT_ZERO and byte <= DIGIT_NINE {
            digit = u64.(byte - DIGIT_ZERO);
        } else {
            digit = u64.(byte - LETTER_A) + 10;
        }
        value = value * 36 + digit;
    }
    return value;
};

const byte_count := fn($text: String) -> u64 {
    return text.count;
};

const width := fn($text: String) -> type {
    if text == "byte" {
        return u8;
    }
    return u64;
};

const increment := fn(value: u32) -> u32 {
    return value + 1;
};

const named := fn($text: String) -> fn(value: u32) -> u32 {
    return increment;
};

const main := fn() {
    let zz: u64 = base36"ZZ";
    let raw: u64 = byte_count"a\"b\n";
    let small: width"byte" = 255;
    let step := named"increment";
    io.println(f"{zz} {raw}");
    io.println(f"{small} {step(41)}");
};
"#;
    let run = expand_run("r195_raw_text", source);
    let message =
        "`base36\"ZZ\"` is 1295, the raw `a\\\"b\\n` five bytes, and a literal gives a value, a type or a function";
    assert_eq!(run, expand_passed("1295 5\n255 42\n"), "{message}");
    let typed = source.replace("let small: width\"byte\" = 255;", "let small: width\"byte\" = 256;");
    one_error_at(&typed, "256;", "256 into the `u8` that `width\"byte\"` returns");
}

#[test]
fn r195_function_error_points_at_its_byte_in_the_literal() {
    let source = r#"scope main;

const meta := scope "std/meta";

/// The bytes of `0` and `9`, compared as `u8`s since a `char` has no arithmetic, R-108.
const DIGIT_ZERO: u8 = 48;
const DIGIT_NINE: u8 = 57;

const decimal := fn($text: String) -> u64 {
    let bytes := text.bytes();
    let mut value: u64 = 0;
    for index in 0..bytes.count {
        let byte: u8 = bytes[index];
        if byte < DIGIT_ZERO or byte > DIGIT_NINE {
            meta.fail_at(text, index, "not a decimal digit");
        }
        value = value * 10 + u64.(byte - DIGIT_ZERO);
    }
    return value;
};

const parsed := fn() -> u64 {
    return decimal"12x4";
};
"#;
    let error = one_error_at(source, "x4\"", "a byte `decimal` refuses");
    let message = error["message"].as_str().unwrap_or_default();
    assert!(message.contains("not a decimal digit"), "the error is the function's own: {message}");
}

#[test]
fn r195_hole_bound_as_value_never_spliced_as_text() {
    let source = r#"scope main;

const io := scope "std/io";

const main := fn() {
    let brace: String = "} {count";
    let count: u32 = 3;
    io.println(f"{{ {brace} {count}");
};
"#;
    let run = expand_run("r195_hole_value", source);
    assert_eq!(run, expand_passed("{ } {count 3\n"), "`{{{{` is a brace, and a hole's text is a value, never source");
}

#[test]
fn r195_formatter_leaves_literal_text_as_it_is() {
    let source = r#"scope main;

const io := scope "std/io";

const main := fn() {
    let count: u32 = 3;
    io.println(f"sum {count+1}   {  count  :>4}");
};
"#;
    let platform = platform_with_std(Seed(0));
    platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
    let console = Arc::new(SimulatedConsole::new());
    let captured = Platform { console: console.clone(), ..platform.clone() };
    let check = ["format", "-check", SOURCE_PATH].map(str::to_owned);
    assert_eq!(cli::run(&check, &captured), 0, "`nya format -check` finds no difference inside the literal");
    let write = ["format", SOURCE_PATH].map(str::to_owned);
    assert_eq!(cli::run(&write, &captured), 0, "`nya format` formats the file");
    let formatted = platform.files.read(Path::new(SOURCE_PATH)).expect("the file reads");
    assert_eq!(String::from_utf8_lossy(&formatted), source, "the literal's text is kept byte for byte");
    let run = expand_run("r195_format", source);
    assert_eq!(run, expand_passed("sum 4      3\n"), "the holes as written still read as code");
}

#[test]
fn r209_hole_options_format_values() {
    let source = r#"scope main;

const io := scope "std/io";

const main := fn() {
    let ratio: f64 = 3.14159;
    let count: u32 = 42;
    let mask: u32 = 255;
    let width: u32 = 5;
    io.println(f"[{ratio:.2}]");
    io.println(f"[{count:>8}]");
    io.println(f"[{count:<6}]");
    io.println(f"[{count:^6}]");
    io.println(f"[{count:*^6}]");
    io.println(f"[{mask:x}]");
    io.println(f"[{mask:0>8x}]");
    io.println(f"[{count:0>{width}}]");
    io.println(f"[{if count > 10 { \"big\" } else { \"small\" }}]");
};
"#;
    let run = expand_run("r209_options", source);
    let expected = "[3.14]\n[      42]\n[42    ]\n[  42  ]\n[**42**]\n[ff]\n[000000ff]\n[00042]\n[big]\n";
    assert_eq!(run, expand_passed(expected), "precision, fill, align, width, `x`, a width hole and an `if` hole");
}

#[test]
fn r209_default_forms_print_each_scalar() {
    let source = r#"scope main;

const io := scope "std/io";

const main := fn() {
    let negative: s32 = -7;
    let tenth: f32 = 0.1;
    let whole: f64 = 2.0;
    let negative_zero: f64 = -0.0;
    let zero: f64 = 0.0;
    let one: f64 = 1.0;
    let yes: b8 = true;
    let bit: b1 = false;
    let letter: char = 'q';
    let word: String = "plain";
    io.println(f"{negative} {tenth} {whole} {negative_zero}");
    io.println(f"{one / zero} {-one / zero} {zero / zero}");
    io.println(f"{yes} {bit} {letter} {word}");
};
"#;
    let run = expand_run("r209_defaults", source);
    let expected = "-7 0.1 2.0 -0.0\ninf -inf nan\ntrue false q plain\n";
    let message =
        "decimal integers, the shortest float reading back to its bits, booleans, a char and a String's bytes";
    assert_eq!(run, expand_passed(expected), "{message}");
}

#[test]
fn r209_debug_form_quotes_and_reflects() {
    let source = r#"scope main;

const io := scope "std/io";

const Direction := enum u8 {
    north;
    south;
};

const Point := struct {
    x: s32;
    y: s32;
};

const main := fn() {
    let quoted: String = "say \"hi\"\n";
    let tab: char = '\t';
    let heading: Direction = .south;
    let point: Point = .{ x = 1, y = -2 };
    io.println(f"{quoted:?} {tab:?} {heading:?}");
    io.println(f"{point:?} {point}");
};
"#;
    let run = expand_run("r209_debug", source);
    let expected = "\"say \\\"hi\\\"\\n\" '\\t' .south\nPoint.{ x = 1, y = -2 } Point.{ x = 1, y = -2 }\n";
    let message = "`?` quotes with R-106's escapes and reflects, and a bare hole without `format` reflects too";
    assert_eq!(run, expand_passed(expected), "{message}");
}

#[test]
fn r209_print_fields_prints_one_logfmt_line() {
    let source = r#"scope main;

const io := scope "std/io";

const main := fn() {
    let count: u32 = 3;
    let ready: b8 = true;
    io.print_fields("request", .{ count, ready });
};
"#;
    let run = expand_run("r209_print_fields", source);
    assert_eq!((run.exit_code, run.stderr.as_str()), (Some(0), ""), "the program passes quietly: {run:?}");
    let lines: Vec<&str> = run.stdout.lines().collect();
    assert_eq!(lines.len(), 1, "one line: {:?}", run.stdout);
    let line = lines[0];
    let (label, count, ready) = (line.find("request"), line.find("count=3"), line.find("ready=true"));
    let ordered = matches!((label, count, ready), (Some(l), Some(c), Some(r)) if l < c && c < r);
    assert!(ordered, "the label, then `count=3` and `ready=true` in field order: {line}");
}

#[test]
fn r209_option_not_fitting_its_value_fails_at_its_byte() {
    let source = r#"scope main;

const io := scope "std/io";

const main := fn() {
    let ready: b8 = true;
    io.println(f"state {ready:x}");
};
"#;
    one_error_at(source, "x}", "`x` on a `b8`");
}

#[test]
fn r209_variadic_values_keep_their_types_and_pass_on_whole() {
    let source = r#"scope main;

const io := scope "std/io";

const describe := fn(values: ..$Values) {
    unroll for value in values {
        io.println(f"{value}");
    }
};

const forward := fn(values: ..$Values) {
    describe(..values);
};

const main := fn() {
    let count: u32 = 7;
    forward(count, "seven", true, 2.5);
};
"#;
    let run = expand_run("r209_variadic", source);
    let message = "`..$Values` keeps each value's type through `..values`, and `unroll for` walks them";
    assert_eq!(run, expand_passed("7\nseven\ntrue\n2.5\n"), "{message}");
}

#[test]
fn r281_hole_is_typed_tree_and_quote_splices_into_it() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const shout := fn($value: meta.Code) -> meta.Code {
    let label: String = "value";
    return quote {
        io.println(f"{$label}: {$value}")
    };
};

const main := fn() {
    let two: u32 = 2;
    shout(two + 1);
    let line: String = f"{two} items";
    io.println(line);
};
"#;
    let run = expand_run("r281_quote_hole", source);
    assert_eq!(
        run,
        expand_passed("value: 3\n2 items\n"),
        "`$` splices into a hole, and `f\"...\"` alone is a `String`"
    );
}

#[test]
fn r281_error_in_a_hole_points_into_the_literal() {
    let source = r#"scope main;

const io := scope "std/io";

const main := fn() {
    let count: u32 = 2;
    io.println(f"total {count} {missing}");
};
"#;
    one_error_at(source, "missing", "an unknown name in a hole");
}

#[test]
fn r255_macro_expands_where_it_stands_and_helpers_return_trees() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const twice := fn($part: meta.Code) -> meta.Code {
    return quote {
        $part;
        $part;
    };
};

const four_times := fn($part: meta.Code) -> meta.Code {
    let doubled := twice(part);
    return quote {
        $doubled;
        $doubled;
    };
};

const repeated := fn($count: u64, $part: meta.Code) -> meta.Code {
    let mut code := meta.Code.empty(.statements);
    for index in 0..count {
        code.append(quote {
            $part;
        });
    }
    return code;
};

const main := fn() {
    four_times(io.println("four"));
    repeated(2, io.println("two"));
};
"#;
    let run = expand_run("r255_helpers", source);
    let message = "`twice` inside `four_times` returns its tree, and an accumulator appends one copy per pass";
    assert_eq!(run, expand_passed("four\nfour\nfour\nfour\ntwo\ntwo\n"), "{message}");
}

#[test]
fn r255_names_in_a_quote_never_capture_caller_names() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const traced := fn($value: meta.Code) -> meta.Code {
    let label: String = "traced";
    return quote {
        let hidden: u32 = 100;
        io.println(f"{$label} {$value} {hidden}")
    };
};

const main := fn() {
    let hidden: u32 = 1;
    traced(hidden + 1);
    io.println(f"{hidden}");
};
"#;
    let run = expand_run("r255_hygiene", source);
    assert_eq!(run, expand_passed("traced 2 100\n1\n"), "the quote's `hidden` and the caller's are two names");
}

#[test]
fn r255_free_name_in_a_quote_resolves_where_the_macro_is_defined() {
    let macros = r#"scope macros;

const meta := scope "std/meta";

const GREETING: u32 = 7;

pub const greet := fn() -> meta.Code {
    return quote {
        GREETING
    };
};
"#;
    let caller = |returned: &str| {
        format!(
            "scope main;\n\nconst macros := scope \"macros\";\n\nconst GREETING: String = \"from main\";\n\nconst \
             greeting := fn() -> {returned} {{\n    return macros.greet();\n}};\n"
        )
    };
    let files = [("/project/macros.nl", macros)];
    let (code, errors) = check_errors_beside(&caller("u32"), &files);
    assert_eq!((code, errors.len()), (0, 0), "`GREETING` in the quote is the macro file's `u32`: {errors:?}");
    let as_caller = caller("String");
    let (code, errors) = check_errors_beside(&as_caller, &files);
    assert_eq!((code, errors.len()), (1, 1), "the caller's `String` `GREETING` is never the one read: {errors:?}");
    let (line, column) = position(&as_caller, "macros.greet()");
    assert_eq!(primary_position(&errors[0]), (Some(line), Some(column)), "the error names the call as written");
}

#[test]
fn r255_spliced_name_binds_in_the_caller() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const bump := fn($target: meta.Code) -> meta.Code {
    return quote {
        $target = $target + 1
    };
};

const main := fn() {
    let mut count: u32 = 1;
    bump(count);
    bump(count);
    io.println(f"{count}");
};
"#;
    let run = expand_run("r255_spliced_name", source);
    assert_eq!(run, expand_passed("3\n"), "the spliced `count` is the caller's, so each expansion writes it");
}

#[test]
fn r255_quote_of_several_statements_is_a_hygienic_block_valued_by_its_last() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const doubled_plus_one := fn($value: meta.Code) -> meta.Code {
    return quote {
        let twice: u32 = $value * 2;
        twice + 1
    };
};

const main := fn() {
    let twice: u32 = 100;
    let three: u32 = 3;
    let result: u32 = doubled_plus_one(three);
    io.println(f"{result} {twice}");
};
"#;
    let run = expand_run("r255_block_value", source);
    let message = "the block's value is its last statement's, and its `twice` never touches the caller's";
    assert_eq!(run, expand_passed("7 100\n"), "{message}");
}

#[test]
fn r255_expression_parameter_places_its_tree() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const squared := fn(value: meta.Expression) -> meta.Code {
    return quote {
        $value * $value
    };
};

const next := fn(counter: *mut u32) -> u32 {
    *counter = *counter + 1;
    return *counter;
};

const main := fn() {
    let mut counter: u32 = 0;
    let product: u32 = squared(next(&mut counter));
    io.println(f"{product} {counter}");
};
"#;
    let run = expand_run("r255_expression_tree", source);
    let message = "`$value` places the argument's tree twice, so `next` runs twice, 1 * 2, never its value squared";
    assert_eq!(run, expand_passed("2 2\n"), "{message}");
}

#[test]
fn r255_name_built_with_meta_name_binds_in_the_caller() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const add_to_count := fn($amount: u32) -> meta.Code {
    let target := meta.name("count");
    return quote {
        $target = $target + $amount
    };
};

const main := fn() {
    let mut count: u32 = 1;
    add_to_count(4);
    io.println(f"{count}");
};
"#;
    let run = expand_run("r255_built_name", source);
    assert_eq!(run, expand_passed("5\n"), "`meta.name(\"count\")` is the caller's `count`, which the expansion writes");
}

#[test]
fn r255_macro_with_several_outputs_returns_a_scope_the_caller_binds() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const bounds_derive := fn($base: u32) -> scope {
    return meta.scope_make(.{ ("low", base), ("high", base + 10) });
};

const bounds := bounds_derive(5);

const main := fn() {
    io.println(f"{bounds.low} {bounds.high}");
};
"#;
    let run = expand_run("r255_scope_make", source);
    assert_eq!(
        run,
        expand_passed("5 15\n"),
        "the caller binds the scope `meta.scope_make` built and reads both outputs"
    );
}

#[test]
fn r255_quote_reaches_caller_locals_only_through_arguments() {
    let source = r#"scope main;

const meta := scope "std/meta";

const peek := fn() -> meta.Code {
    return quote {
        secret + 1
    };
};

const leaked := fn() -> u32 {
    let secret: u32 = 1;
    return peek();
};
"#;
    let error = one_error_at(source, "peek();", "a quote naming a local of its caller");
    let mut texts = note_texts(&error, "note");
    texts.push(error["message"].as_str().unwrap_or_default().to_owned());
    assert!(texts.iter().any(|text| text.contains("secret")), "the error names `secret`: {texts:?}");
}

#[test]
fn r255_splice_of_the_wrong_kind_is_an_error_at_the_splice() {
    let source = r#"scope main;

const meta := scope "std/meta";

const typed := fn($value: meta.Code) -> meta.Code {
    return quote {
        let held: $value = 1;
        held
    };
};

const used := fn() -> u32 {
    return typed(1 + 2);
};
"#;
    one_error_at(source, "$value = 1", "an expression spliced where a type stands");
}

#[test]
fn r255_error_in_an_expansion_names_the_call_with_a_note() {
    let source = r#"scope main;

const meta := scope "std/meta";

const doubled := fn($value: meta.Code) -> meta.Code {
    return quote {
        $value + $value
    };
};

const both := fn() -> String {
    let word: String = "nya";
    return doubled(word);
};
"#;
    let error = one_error_at(source, "doubled(word)", "`+` over two `String`s in an expansion");
    let notes = note_texts(&error, "note");
    assert!(notes.iter().any(|note| note.contains("word + word")), "a note shows the expansion: {notes:?}");
}

#[test]
fn r255_kinds_checked_at_the_splice_and_code_only_at_compile_time() {
    let wrong_kind = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const arms_built := fn() -> meta.Code {
    let mut arms := meta.Code.empty(.arms);
    arms.append(quote {
        io.println("not an arm");
    });
    return arms;
};

const main := fn() {
    arms_built();
};
"#;
    one_error_at(wrong_kind, "arms.append", "statements appended to an `.arms` accumulator");
    let run_time = r#"scope main;

const meta := scope "std/meta";

const main := fn() {
    let code := meta.Code.empty(.statements);
};
"#;
    let (code, errors) = check_errors(run_time);
    assert_eq!((code, errors.len()), (1, 1), "a `meta.Code` in a run time local is one error: {errors:?}");
    let (line, _) = position(run_time, "let code");
    assert_eq!(primary_position(&errors[0]).0, Some(line), "the error is at the local");
}

#[test]
fn r255_macros_and_literal_functions_are_never_overloaded() {
    let macros = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const shout := fn($value: meta.Code) -> meta.Code {
    return quote {
        io.println("code")
    };
};

const shout := fn($count: u64) -> meta.Code {
    return quote {
        io.println("count")
    };
};
"#;
    let (code, errors) = check_errors(macros);
    assert_eq!((code, errors.len()), (1, 1), "a second `shout` returning `meta.Code` is one error: {errors:?}");
    let second = macros.rfind("const shout").expect("two declarations");
    let (line, _) = position(&macros[second..], "const shout");
    let line = line + macros[..second].matches('\n').count() as u64;
    assert_eq!(primary_position(&errors[0]).0, Some(line), "the error is at the second declaration");
    let literals = r#"scope main;

const word := fn($text: String) -> u64 {
    return text.count;
};

const word := fn(value: u32) -> u64 {
    return value;
};

const counted := fn() -> u64 {
    return word"abc";
};
"#;
    let (code, errors) = check_errors(literals);
    let message = "`word` overloaded by type, `String` against `u32`, is one error: R-255's, never an ambiguity";
    assert_eq!((code, errors.len()), (1, 1), "{message}: {errors:?}");
    let (line, column) = position(literals, "word\"abc\"");
    assert_eq!(primary_position(&errors[0]), (Some(line), Some(column)), "the error is at the literal");
    let text = errors[0]["message"].as_str().unwrap_or_default();
    let message = "the error says a compile time literal function is never overloaded and names `word`";
    assert!(text.contains("word") && text.contains("overload") && text.contains("literal"), "{message}: {text}");
}

#[test]
fn r267_quote_and_user_macro_run_compile_time_code() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const sum_to := fn($count: u64) -> meta.Code {
    let mut total: u64 = 0;
    for index in 0..count + 1 {
        total = total + index;
    }
    return quote {
        $total
    };
};

const main := fn() {
    let total: u64 = sum_to(10);
    io.println(f"{total}");
};
"#;
    let run = expand_run("r267_macro", source);
    assert_eq!(run, expand_passed("55\n"), "the macro's loop runs at compile time and `quote` places its result");
}

#[test]
fn r268_prelude_operator_requires_fails_at_the_form() {
    let source = r#"scope main;

const io := scope "std/io";

const Lone := struct {
    value: u32;
};

const main := fn() {
    let lone: Lone = .{ value = 1 };
    for item in lone {
        io.println("never");
    }
};
"#;
    let error = one_error_at(source, "for item", "a `for` over a type with no `walk`");
    let message = error["message"].as_str().unwrap_or_default();
    assert!(message.contains("walk"), "the error names what `for` requires: {message}");
}

#[test]
fn r268_user_operator_running_code_evaluates_its_eager_operand_once() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const (report _ {_}) := fn(value: u32, $after: meta.Code) -> meta.Code {
    let label: String = "value";
    return quote {
        io.println(f"{$label} {$value}");
        io.println(f"{$label} {$value}");
        $after;
    };
};

const next := fn(counter: *mut u32) -> u32 {
    *counter = *counter + 1;
    return *counter;
};

const main := fn() {
    let mut counter: u32 = 0;
    report next(&mut counter) {
        io.println(f"calls {counter}");
    }
};
"#;
    let run = expand_run("r268_user_operator", source);
    let message = "the operator's body runs code before its `quote`, and `$value`, spliced twice, is one evaluation";
    assert_eq!(run, expand_passed("value 1\nvalue 1\ncalls 1\n"), "{message}");
}

/// Every string anywhere in `value`.
fn strings_in(value: &Value, found: &mut Vec<String>) {
    match value {
        Value::String(text) => found.push(text.clone()),
        Value::Array(items) => items.iter().for_each(|item| strings_in(item, found)),
        Value::Object(fields) => fields.values().for_each(|field| strings_in(field, found)),
        _ => {}
    }
}

/// A span's file, line and column.
type SpanAt = (String, u64, u64);

/// Every span in R-336's form anywhere in `value`, as its file, line and column.
fn spans_in(value: &Value, found: &mut Vec<SpanAt>) {
    match value {
        Value::Array(items) => items.iter().for_each(|item| spans_in(item, found)),
        Value::Object(fields) => {
            if let (Some(file), Some(line), Some(column)) =
                (value["file"].as_str(), value["line"].as_u64(), value["column"].as_u64())
            {
                found.push((file.to_owned(), line, column));
            }
            fields.values().for_each(|field| spans_in(field, found));
        }
        _ => {}
    }
}

/// `nya query expand -at <SOURCE_PATH:line:column> -format json` over `source` on the simulated platform: the exit
/// code, every string and every span of its events before the summary, and whether exactly one summary ends them.
fn query_expand(source: &str, at: (u64, u64)) -> (u8, Vec<String>, Vec<SpanAt>, bool) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform_with_std(Seed(0)) };
    platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
    let location = format!("{SOURCE_PATH}:{}:{}", at.0, at.1);
    let arguments = ["query", "expand", "-at", &location, "-format", "json"].map(str::to_owned);
    let code = cli::run(&arguments, &platform);
    let events: Vec<Value> = String::from_utf8_lossy(&console.output())
        .lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|_| panic!("every line is one JSON event: {line}")))
        .collect();
    let summaries = events.iter().filter(|event| event["event"] == "summary").count();
    let summary_last = summaries == 1 && events.last().is_some_and(|event| event["event"] == "summary");
    let (mut strings, mut spans) = (Vec::new(), Vec::new());
    for event in events.iter().filter(|event| event["event"] != "summary") {
        strings_in(event, &mut strings);
        spans_in(event, &mut spans);
    }
    (code, strings, spans, summary_last)
}

#[test]
fn r272_query_expand_shows_the_expansion_with_its_spans() {
    let source = r#"scope main;

const meta := scope "std/meta";

const doubled := fn($value: meta.Code) -> meta.Code {
    return quote {
        $value + $value
    };
};

const four := fn() -> u32 {
    let two: u32 = 2;
    let mut total: u32 = doubled(two);
    for index in 0..two {
        total = total + index;
    }
    return total;
};
"#;
    let (code, strings, spans, summary_last) = query_expand(source, position(source, "doubled(two)"));
    assert_eq!((code, summary_last), (0, true), "the query answers and ends in one summary");
    assert!(strings.iter().any(|text| text.contains("two + two")), "the answer holds the expansion: {strings:?}");
    let operand = position(source, "two);");
    let plus = position(source, "+ $value");
    let has = |(line, column): (u64, u64)| {
        spans.iter().any(|span| (span.0.as_str(), span.1, span.2) == (SOURCE_PATH, line, column))
    };
    assert!(has(operand), "the operand keeps the user's span {operand:?}: {spans:?}");
    assert!(has(plus), "the quote's `+` keeps the definition's span {plus:?}: {spans:?}");
    let (code, strings, spans, summary_last) = query_expand(source, position(source, "for index"));
    assert_eq!((code, summary_last), (0, true), "a prelude form's expansion answers too");
    assert!(strings.iter().any(|text| text.contains("walk")), "`for` expands over `walk`: {strings:?}");
    let core = CORE_PATH;
    assert!(spans.iter().any(|span| span.0 == core), "the template's tokens keep language/core.nl's spans: {spans:?}");
}

#[test]
fn r274_expansion_reexpands_to_depth_64_then_errors_with_its_chain() {
    let template = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const nest := fn($depth: u64) -> meta.Code {
    if depth == 1 {
        return quote {
            1
        };
    }
    let inner: u64 = depth - 1;
    return quote {
        nest($inner) + 1
    };
};

const main := fn() {
    let nested: u64 = nest(DEPTH);
    io.println(f"{nested}");
};
"#;
    let deepest = template.replace("DEPTH", &EXPANSION_DEPTH_MAX.to_string());
    let run = expand_run("r274_depth_64", &deepest);
    let message = "`nest(64)` is 64 nested expansions, each holding the next call, the last `1`";
    assert_eq!(run, expand_passed(&format!("{EXPANSION_DEPTH_MAX}\n")), "{message}");
    let past = EXPANSION_DEPTH_MAX + 1;
    let deep = template.replace("DEPTH", &past.to_string());
    let error = one_error_at(&deep, &format!("nest({past})"), "an expansion past depth 64");
    let notes = note_texts(&error, "note");
    let chain: Vec<usize> = notes.iter().filter_map(|note| nest_argument(note)).collect();
    let outermost_first: Vec<usize> = (1..=past).rev().collect();
    let innermost_first: Vec<usize> = (1..=past).collect();
    let message =
        "the chain names each use of `nest` once in order, the 64 expanded, 65 to 2, and the refused `nest(1)`";
    assert!(chain == outermost_first || chain == innermost_first, "{message}: {notes:?}");
}

/// The argument of the first `nest(<n>)` a note shows.
fn nest_argument(note: &str) -> Option<usize> {
    let start = note.find("nest(")? + "nest(".len();
    let digits: String = note[start..].chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

#[test]
fn r274_macro_reaching_c_import_is_error_at_the_call() {
    let source = r#"scope main;

const meta := scope "std/meta";

@c_import const getpid: fn() -> s32;

const pid_baked := fn() -> meta.Code {
    let pid := getpid();
    return quote {
        $pid
    };
};

const pid := fn() -> s32 {
    return pid_baked();
};
"#;
    let error = one_error_at(source, "pid_baked();", "a macro reaching `@c_import`");
    let mut texts = note_texts(&error, "note");
    texts.push(error["message"].as_str().unwrap_or_default().to_owned());
    assert!(texts.iter().any(|text| text.contains("getpid")), "the error names the call path: {texts:?}");
}

#[test]
fn r274_macro_with_an_effect_is_error_at_the_call() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const noisy := fn() -> meta.Code {
    io.println("at compile time");
    return quote {
        1
    };
};

const one := fn() -> u32 {
    return noisy();
};
"#;
    one_error_at(source, "noisy();", "a macro printing, an effect compile time code never has, R-078");
}

#[test]
fn r275_unroll_for_checks_each_copy_for_its_element() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const Settings := struct {
    width: u32;
    title: String;
    ratio: f64;
};

const STEPS: u32[4] = .{ 1, 2, 3, 4 };

const main := fn() {
    let settings: Settings = .{ width = 640, title = "nya", ratio = 1.5 };
    unroll for field in meta.fields(Settings) {
        io.println(f"{field.name} = {meta.field_get(settings, field)}");
    }
    unroll for step in STEPS {
        if step == 2 {
            continue;
        }
        if step == 4 {
            break;
        }
        io.println(f"step {step}");
    }
    io.println("after");
};
"#;
    let run = expand_run("r275_unroll", source);
    let expected = "width = 640\ntitle = nya\nratio = 1.5\nstep 1\nstep 3\nafter\n";
    let message = "each copy meets its field's own type; `continue` leaves one copy and `break` leaves them all";
    assert_eq!(run, expand_passed(expected), "{message}");
}

#[test]
fn r280_hook_builds_literals_and_never_reenters() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const Tally := struct {
    total: u32;
};

const Tally.bumped := fn(tally: Tally) -> Tally {
    let mut made := tally;
    made.total = made.total + 100;
    return made;
};

const Tally.(.{ _ }) := fn($literal: meta.Literal) -> meta.Code {
    return quote {
        Tally.bumped(meta.storage_literal(Tally, $literal))
    };
};

const main := fn() {
    let first: Tally = .{ total = 1 };
    let second := Tally.{ total = 2 }.total;
    io.println(f"{first.total} {second}");
};
"#;
    let run = expand_run("r280_hook", source);
    let message = "`.{ }` and `T.{ }` build through the hook, and `meta.storage_literal` never calls it again";
    assert_eq!(run, expand_passed("101 102\n"), "{message}");
}

#[test]
fn r280_prelude_hooks_repeat_defaults_and_build_empty_slices() {
    let source = r#"scope main;

const io := scope "std/io";

const Cell := struct {
    value: u32 = 7;
};

const main := fn() {
    let cells: Cell[3] = .{};
    let none: Slice(*u32) = .{};
    let writing: Slice(*mut u32) = .{};
    let constant: Slice(*u32) = .{ 1, 2, 3 };
    io.println(f"{cells[0].value} {cells[2].value} {none.count} {writing.count}");
    io.println(f"{constant.count} {constant[0]} {constant[1]} {constant[2]}");
};
"#;
    let run = expand_run("r280_prelude_hooks", source);
    let message = "`Array`'s `.{}` repeats the element's default, `Slice`'s is empty, writing or not, and a list is a \
                   constant array";
    assert_eq!(run, expand_passed("7 7 0 0\n3 1 2 3\n"), "{message}");
}

#[test]
fn r280_run_time_list_for_a_slice_errors_with_help() {
    let header = r#"scope main;

const total := fn(values: Slice(*u32)) -> u32 {
    let mut sum: u32 = 0;
    for value in values {
        sum = sum + value;
    }
    return sum;
};
"#;
    let pair = format!("{header}\nconst pair := fn(first: u32) -> u32 {{\n    return total(.{{ first, 4 }});\n}};\n");
    let error = one_error_at(&pair, ".{ first, 4 }", "a list holding a run time value where a slice is expected");
    let help = note_texts(&error, "help");
    assert!(help.iter().any(|text| text.contains("[..]")), "the help slices a local array: {help:?}");
    let single = format!("{header}\nconst single := fn(first: u32) -> u32 {{\n    return total(.{{ first }});\n}};\n");
    let error = one_error_at(&single, ".{ first }", "a one-value list of a run time value where a slice is expected");
    let help = note_texts(&error, "help");
    assert!(help.iter().any(|text| text.contains("slice.of_one(&first)")), "the help writes `slice.of_one`: {help:?}");
}

/// The schedule seeds the cycle's text is compared over.
const SCHEDULE_SEEDS: u64 = 100;

/// `SIZE`'s value needs the expansion of `sized()`, and computing that expansion reads `SIZE`.
const EXPANSION_CYCLE: &str = r#"scope main;

const meta := scope "std/meta";

const sized := fn() -> meta.Code {
    let base: u32 = SIZE;
    return quote { $base + 1 };
};

const SIZE: u32 = sized();

const run := fn() -> u32 {
    return SIZE;
};
"#;

/// `nya check /project/main.nl -compiler_seed <seed>` over `source`.
fn check_seeded(source: &str, seed: Seed) -> (u8, Vec<serde_json::Value>) {
    let platform = platform_with_std(seed);
    files_write(&platform, Path::new(PROJECT), &[("main.nl", source)]);
    nya_json(&platform, &["check", "/project/main.nl", "-compiler_seed", &seed.0.to_string()])
}

#[test]
fn r198_expansion_needing_itself_is_one_cycle_error_naming_each_step() {
    let (code, cycle) = check_seeded(EXPANSION_CYCLE, Seed(0));
    assert_eq!((code, cycle.len()), (1, 1), "the cycle is one error: {cycle:?}");
    assert_eq!(cycle[0]["severity"], "error");
    let text = message(&cycle[0]);
    assert!(text.contains("SIZE") && text.contains("sized"), "the error names the constant and the expansion: {text}");
    let broken = EXPANSION_CYCLE.replace("let base: u32 = SIZE;", "let base: u32 = 41;");
    let (code, diagnostics) = check_seeded(&broken, Seed(0));
    assert_eq!((code, diagnostics.len()), (0, 0), "an expansion that never reads `SIZE` is no cycle: {diagnostics:?}");
    for seed in 1..SCHEDULE_SEEDS {
        let (code, seeded) = check_seeded(EXPANSION_CYCLE, Seed(seed));
        assert_eq!(
            (code, &seeded),
            (1, &cycle),
            "nya check /project/main.nl -compiler_seed {seed} gives the same error"
        );
    }
}
// ------------------------------------------------------------------------------- P6's pipe, R-218

/// Four steps over `u32`, the last giving a `b8`, lines 1 to 17, then `main` from line 19.
const STEPS: &[&str] = &[
    "scope main;",
    "",
    "const add := fn(left: u32, right: u32) -> u32 {",
    "    return left + right;",
    "};",
    "",
    "const flagged := fn(value: u32, flag: b8) -> u32 {",
    "    return value;",
    "};",
    "",
    "const double := fn(value: u32) -> u32 {",
    "    return value * 2;",
    "};",
    "",
    "const is_big := fn(value: u32) -> b8 {",
    "    return value > 4;",
    "};",
];

/// After `STEPS`, a step giving a `?u32` and a library operator in `annotation`, the group above `pipe`, lines 18 to 29.
const GROUPED: &[&str] = &[
    "",
    "const half := fn(value: u32) -> ?u32 {",
    "    if value % 2 == 1 {",
    "        return .none;",
    "    }",
    "    return value / 2;",
    "};",
    "",
    "@precedence(.annotation)",
    "const (_ :> _) := fn(value: u32, width: u32) -> u32 {",
    "    return value * width;",
    "};",
];

/// `Meter` and two functions attached to it, lines 1 to 13, then `main` from line 15.
const METER: &[&str] = &[
    "scope main;",
    "",
    "const Meter := struct {",
    "    value: u32;",
    "};",
    "",
    "const Meter.read := fn(meter: Meter) -> u32 {",
    "    return meter.value;",
    "};",
    "",
    "const Meter.scaled := fn(meter: Meter, factor: u32) -> u32 {",
    "    return meter.value * factor;",
    "};",
];

#[test]
fn r218_pipe_passes_the_value_as_the_first_argument_of_its_step() {
    let platform = platform_with_std(Seed(0));
    let piped = with_main(
        STEPS,
        &[
            "    let sum: u32 = 3 |> add(4);",
            "    let tagged: u32 = 3 |> flagged(true);",
            "    let doubled: u32 = 3 |> double;",
            "    let chained: u32 = 3 |> add(4) |> double |> add(1);",
        ],
    );
    let (_, code, diagnostics) = check_run(&platform, piped.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "`a |> f(x)` is `f(a, x)`, `a |> f` is `f(a)`: {diagnostics:?}");
    let literal_step = with_main(STEPS, &["    let sum: u32 = 3 |> 4;"]);
    let (_, code, diagnostics) = check_run(&platform, literal_step.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "a step is a call, a name or a path: {diagnostics:?}");
    let (line, column, text) = primary_site(&diagnostics[0]);
    assert_eq!((line, column, text.as_str()), (20, 25, "4"), "the error is at the step");
}

#[test]
fn r218_pipe_binds_in_its_group_and_is_std_core_symbol_alone() {
    let platform = platform_with_std(Seed(0));
    let mut declarations = STEPS.to_vec();
    declarations.extend(GROUPED);
    let grouped = with_main(
        &declarations,
        &[
            "    let empty: b8 = 3 |> double() == 0;",
            "    let big: b8 = 2 * 3 |> is_big;",
            "    let wide: b8 = 3 :> 2 |> is_big;",
            "    if let .some(half_value) := 4 |> half() {",
            "        let same: u32 = half_value;",
            "    }",
        ],
    );
    let (_, code, diagnostics) = check_run(&platform, grouped.as_bytes());
    assert_eq!(
        (code, diagnostics.len()),
        (0, 0),
        "`(3 |> double()) == 0`, `(2 * 3) |> is_big`, never `2 * is_big(3)`; `(3 :> 2) |> is_big`, never \
         `3 :> is_big(2)`; `if let` matches the pipe's `?u32`: {diagnostics:?}"
    );
    let redeclared = program(&[
        "scope main;",
        "",
        "@precedence(.pipe)",
        "const (_ |> _) := fn(value: u32, step: u32) -> u32 {",
        "    return value;",
        "};",
    ]);
    let (_, code, diagnostics) = check_run(&platform, &redeclared);
    assert_eq!((code, diagnostics.len()), (1, 1), "only `language/core` declares `|>`: {diagnostics:?}");
    let (line, column, text) = primary_site(&diagnostics[0]);
    assert_eq!((line, column, text.as_str()), (4, 7, "(_ |> _)"), "the error is at the declared symbol");
}

#[test]
fn r218_pipe_step_takes_postfix_operators_and_unwraps_whole() {
    let platform = platform_with_std(Seed(0));
    let mut lines = vec![
        "scope main;",
        "",
        "const half := fn(value: u32) -> ?u32 {",
        "    if value % 2 == 1 {",
        "        return .none;",
        "    }",
        "    return value / 2;",
        "};",
        "",
        "const parse := fn(value: u32) -> Result(u32, union { odd; }) {",
        "    if value % 2 == 1 {",
        "        return .error(.odd);",
        "    }",
        "    return value / 2;",
        "};",
        "",
        "const eighth := fn(value: u32) -> Result(u32, union { odd; }) {",
        "    let halved := (value |> parse())!;",
        "    return halved |> parse()!;",
        "};",
        "",
        "const quarter := fn(value: u32) -> ?u32 {",
    ];
    let mut propagated = lines.clone();
    propagated.extend(["    let halved := value |> half?;", "    return halved |> half()?;", "};"]);
    let (_, code, diagnostics) = check_run(&platform, &program(&propagated));
    assert_eq!((code, diagnostics.len()), (0, 0), "`a |> f?` is `f(a)?`, `(a |> f())!` unwraps: {diagnostics:?}");
    lines.extend(["    let halved: u32 = value |> half;", "    return halved;", "};"]);
    let (_, code, diagnostics) = check_run(&platform, &program(&lines));
    assert_eq!((code, diagnostics.len()), (1, 1), "without `?` the step gives a `?u32`: {diagnostics:?}");
    let (line, column, text) = primary_site(&diagnostics[0]);
    assert_eq!((line, column, text.as_str()), (23, 23, "value |> half"), "the error is at the pipeline");
}

#[test]
fn r218_pipe_into_an_attached_function_is_the_call_where_its_type_is_declared() {
    let platform = platform_with_std(Seed(0));
    let attached = with_main(
        METER,
        &[
            "    let meter: Meter = .{ value = 3 };",
            "    let read: u32 = meter |> Meter.read;",
            "    let scaled: u32 = meter |> Meter.scaled(2);",
            "    let same: u32 = meter.read();",
        ],
    );
    let (_, code, diagnostics) = check_run(&platform, attached.as_bytes());
    assert_eq!(
        (code, diagnostics.len()),
        (0, 0),
        "`meter |> Meter.read` is `Meter.read(meter)`, `meter.read()`'s call: {diagnostics:?}"
    );
    let mistyped = with_main(METER, &["    let count: u32 = 3;", "    let read: u32 = count |> Meter.read;"]);
    let (_, code, diagnostics) = check_run(&platform, mistyped.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "a `u32` is no `Meter` receiver: {diagnostics:?}");
    let (line, column, text) = primary_site(&diagnostics[0]);
    assert_eq!((line, column, text.as_str()), (17, 21, "count"), "the error is at the piped value as written");
}

/// `Meter` and `Meter.read` exported from the scope `units`, the file `units.nl` beside `main.nl`.
const UNITS: &str = r#"scope units;

pub const Meter := struct {
    value: u32;
};

pub const Meter.read := fn(meter: Meter) -> u32 {
    return meter.value;
};
"#;

/// `main.nl` importing `Meter` from `units`, lines 1 to 3, then `main` from line 5, its statements from line 6.
fn units_main(statements: &[&str]) -> String {
    with_main(&["scope main;", "", "const .{ Meter } := scope \"units\";"], statements)
}

#[test]
fn r218_pipe_into_an_attached_function_of_an_imported_type_is_its_declaring_modules_call() {
    let attached = units_main(&[
        "    let meter: Meter = .{ value = 3 };",
        "    let read: u32 = meter |> Meter.read;",
        "    let same: u32 = meter.read();",
    ]);
    let (code, diagnostics) = project_check(&[(MAIN, attached.as_str()), ("units.nl", UNITS)]);
    assert_eq!(
        (code, diagnostics.len()),
        (0, 0),
        "`meter |> Meter.read` from the importing file is `units`'s `Meter.read(meter)`: {diagnostics:?}"
    );
    let mistyped = units_main(&["    let count: u32 = 3;", "    let read: u32 = count |> Meter.read;"]);
    let (code, diagnostics) = project_check(&[(MAIN, mistyped.as_str()), ("units.nl", UNITS)]);
    assert_eq!((code, diagnostics.len()), (1, 1), "a `u32` is no `Meter` receiver: {diagnostics:?}");
    let (line, column, text) = primary_site(&diagnostics[0]);
    assert_eq!((line, column, text.as_str()), (7, 21, "count"), "the error is at the piped value as written");
}

/// `nya query definition -at <location> -format json` over `source` at `/project/main.nl`: the exit code and every span
/// the answer holds, as its file, line and column.
fn definition_spans(platform: &Platform, source: &[u8], line: u64, column: u64) -> (u8, Vec<(String, u64, u64)>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    platform.files.write(Path::new(SOURCE_PATH), source).expect("the simulated file system writes");
    let location = format!("{SOURCE_PATH}:{line}:{column}");
    let arguments = ["query", "definition", "-at", &location, "-format", "json"].map(str::to_owned);
    let code = cli::run(&arguments, &platform);
    let mut pending: Vec<serde_json::Value> = String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|event| event["event"] != "summary")
        .collect();
    let mut spans = Vec::new();
    while let Some(value) = pending.pop() {
        if let (Some(file), Some(line), Some(column)) =
            (value["file"].as_str(), value["line"].as_u64(), value["column"].as_u64())
        {
            spans.push((file.to_owned(), line, column));
        }
        match value {
            serde_json::Value::Object(fields) => pending.extend(fields.into_iter().map(|(_, field)| field)),
            serde_json::Value::Array(items) => pending.extend(items),
            _ => {}
        }
    }
    (code, spans)
}

#[test]
fn r218_pipe_step_is_a_plain_call_go_to_definition_sees() {
    let platform = platform_with_std(Seed(0));
    let statement = "    let doubled: u32 = 3 |> double;";
    let source = with_main(STEPS, &[statement]);
    let step_column = statement.find("double;").expect("the step is in the statement") + 1;
    let step_column = u64::try_from(step_column).expect("a column fits u64");
    let (code, spans) = definition_spans(&platform, source.as_bytes(), 20, step_column);
    assert_eq!(code, 0, "the query answers: {spans:?}");
    assert!(
        spans.contains(&(SOURCE_PATH.to_owned(), 11, 7)),
        "the step `double` leads to `const double` at 11:7: {spans:?}"
    );
    assert!(
        spans.iter().all(|(file, line, _)| file == SOURCE_PATH && (*line == 11 || *line == 20)),
        "only the declaration and the use, never `language/core`'s `|>`: {spans:?}"
    );
}
