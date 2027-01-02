//! The capture list of a block, R-066: which locals the block sees, which it writes and what is wrong with a list.

use std::sync::Arc;

use frontend::diagnostic::Code;
use harness::sim::{Platform, Seed, SimulatedConsole};

use super::super::check::{check_run, platform_with_std};
use super::calls::checked;

/// Checks a statement at line 11 of a body with a parameter, a `let`, a `let mut` and constants around it.
fn statement_checked(statement: &str) -> Vec<(String, u64)> {
    let source = format!(
        "scope main;

const bound: u32 = 9;

const Pair := struct {{ left: u32; }};

const double := fn(value: u32) -> u32 {{ return value * 2; }};

const f := fn(count: u32, pair: Pair, writing: *mut Pair) -> u32 {{
    let step: u32 = 2; let mut total: u32 = 0; const local_bound: u32 = 5; let function := double;
    {statement}
    return total + step;
}};
"
    );
    checked(&source)
}

#[test]
fn a_capture_block_sees_its_list_and_constants() {
    for statement in [
        "[count, mut total] { total = count + bound + local_bound; }",
        "[] { let own: u32 = bound; double(own); }",
        "[total] { let read: u32 = total; }",
        "[pair, function] { function(pair.left); }",
        "[writing] { writing.left = 1; }",
        "[mut total] { [mut total] { total = 1; } [total] { let read: u32 = total; } }",
        "[count] { let mut inner: u32 = count; { inner = 3; } [mut inner] { inner = 4; } }",
        // What the block does not see it does not shadow, R-210.
        "[] { let mut total: u32 = 1; total = 2; let step: u32 = 3; }",
        "[] { const step: u32 = 3; let read: u32 = step; }",
        "{ total = count; }",
        "let summed: u32 = [count, step] { count + step };",
        "total = [count] { double(count) };",
        "[count] { return count; }",
        "defer [mut total] { total = 1; }",
    ] {
        assert_eq!(statement_checked(statement), [], "{statement}");
    }
    assert_eq!(statement_checked("[count] { } total = count + step;"), [], "the names around it are back after it");
}

/// Each mistake is one error, at its line.
#[test]
fn a_capture_block_that_reaches_past_its_list_is_one_error() {
    for (statement, code) in [
        ("[count] { let read: u32 = step; }", Code::NameUnknown),
        ("[count] { total = count; }", Code::NameUnknown),
        ("[] { let read: u32 = pair.left; }", Code::NameUnknown),
        ("[] { function(bound); }", Code::NameUnknown),
        ("[count] { [step] { let read: u32 = step; } }", Code::NameUnknown),
        ("[total] { total = 1; }", Code::PlaceInvalid),
        ("[total] { let pointer := &mut total; }", Code::PlaceInvalid),
        ("[total] { [mut total] { total = 1; } }", Code::PlaceInvalid),
        ("[mut step] { step = 1; }", Code::PlaceInvalid),
        ("[mut count] { count = 1; }", Code::PlaceInvalid),
        ("[missing] { let read: u32 = missing; }", Code::NameUnknown),
        ("[bound] { let read: u32 = 1; }", Code::NameUnknown),
        ("[count, count] { let read: u32 = count; }", Code::NameTaken),
        ("[mut total] { let total: u32 = 1; }", Code::NameTaken),
        ("let read: u32 = [count] { double(count); };", Code::BlockValueInvalid),
    ] {
        assert_eq!(statement_checked(statement), [(code.to_string(), 11)], "{statement}");
    }
}

#[test]
fn r053_a_literal_sees_only_its_capture_list_and_writes_only_mut_captures() {
    let apply = "scope main;\n\nconst apply := fn(value: u32, $transform: fn(item: u32) -> u32) -> u32 {\n    return transform(value);\n};\n\n";
    let uncaptured = format!(
        "{apply}const shifted := fn(value: u32) -> u32 {{\n    let offset: u32 = 4;\n    return apply(value, fn(item) item + offset);\n}};\n"
    );
    assert_eq!(crate::check_source(uncaptured.as_bytes()).error_lines(), [9], "`offset` is not in the capture list");
    let captured = format!(
        "{apply}const shifted := fn(value: u32) -> u32 {{\n    let offset: u32 = 4;\n    return apply(value, fn[offset](item) item + offset);\n}};\n"
    );
    let outcome = crate::check_source(captured.as_bytes());
    assert_eq!((outcome.code, outcome.error_lines()), (0, vec![]), "a captured local is seen");
    let read_only = format!(
        "{apply}const counted := fn(value: u32) -> u32 {{\n    let mut calls: u32 = 0;\n    calls += 1;\n    let result := apply(value, fn[calls](item) {{ calls += 1; return item; }});\n    return result + calls;\n}};\n"
    );
    assert_eq!(crate::check_source(read_only.as_bytes()).error_lines(), [10], "a capture without `mut` is read-only");
    let writable = format!(
        "{apply}const counted := fn(value: u32) -> u32 {{\n    let mut calls: u32 = 0;\n    calls += 1;\n    let result := apply(value, fn[mut calls](item) {{ calls += 1; return item; }});\n    return result + calls;\n}};\n"
    );
    let outcome = crate::check_source(writable.as_bytes());
    assert_eq!((outcome.code, outcome.error_lines()), (0, vec![]), "a `mut` capture may be written");
}

#[test]
fn r053_a_literal_with_captures_stands_only_as_a_call_argument() {
    let source = b"scope main;

const apply := fn(value: u32, $transform: fn(item: u32) -> u32) -> u32 {
    return transform(value);
};

const scaled := fn(value: u32) -> u32 {
    let factor: u32 = 3;
    let scale := fn[factor](item: u32) -> u32 { return item * factor; };
    return apply(value, fn[factor](item) item * factor);
};
";
    let outcome = crate::check_source(source);
    assert_eq!(
        (outcome.code, outcome.error_lines()),
        (1, vec![9]),
        "a capturing literal bound by `let`: {:?}",
        outcome.errors()
    );
}

#[test]
fn r053_a_constants_literal_captures_nothing_and_sees_constants_only() {
    let source = |body: &str| {
        format!(
            "scope main;\n\nconst apply := fn(value: u32, $transform: fn(item: u32) -> u32) -> u32 {{\n    return transform(value);\n}};\n\nconst bound: u32 = 4;\n\nconst shifted := fn(value: u32) -> u32 {{\n    let offset: u32 = 4;\n    const add := fn(item: u32) -> u32 {{ return item + {body}; }};\n    return apply(value, add) + offset;\n}};\n"
        )
    };
    let local = crate::check_source(source("offset").as_bytes());
    assert_eq!(
        (local.code, local.error_lines()),
        (1, vec![11]),
        "a constant's literal reads the enclosing local `offset`: {:?}",
        local.errors()
    );
    let constant = crate::check_source(source("bound").as_bytes());
    assert_eq!(
        (constant.code, constant.error_lines()),
        (0, vec![]),
        "a constant's literal reads a constant: {:?}",
        constant.errors()
    );
}

#[test]
fn r053_captures_read_and_write_the_callers_locals_through_dollar_and_closure_parameters() {
    let source = b"scope main;

const io := scope \"std/io\";

const each_compile_time := fn($visit: fn(item: u32)) {
    visit(1);
    visit(2);
};

const each_run_time := fn(visit: fn(item: u32)) {
    visit(10);
    visit(20);
};

const main := fn() {
    let step: u32 = 3;
    let mut total: u32 = 0;
    each_compile_time(fn[step, mut total](item) { total += item * step; });
    io.println(f\"{total}\");
    each_run_time(fn[mut total](item) { total += item; });
    io.println(f\"{total}\");
    each_run_time(fn[step](item) { io.println(f\"{step + item}\"); });
};
";
    let outcome = crate::run_source("r053_captures", source, &[]);
    assert_eq!((outcome.code, outcome.stdout.as_str()), (0, "9\n39\n13\n23\n"), "{:?}", outcome.errors());
}

#[test]
fn r066_a_capture_block_sees_only_its_list_and_constants_and_writes_only_mut_captures() {
    let block = |list: &str| {
        format!(
            "scope main;\n\nconst bound: u64 = 10;\n\nconst summed := fn(count: u64) -> u64 {{\n    let mut total: u64 = 0;\n    let step: u64 = 2;\n    {list} {{\n        total += count * step + bound;\n    }}\n    return total;\n}};\n"
        )
    };
    let unlisted = crate::check_source(block("[count, mut total]").as_bytes());
    assert_eq!((unlisted.code, unlisted.error_lines()), (1, vec![9]), "`step` is not listed: {:?}", unlisted.errors());
    let read_only = crate::check_source(block("[count, total, step]").as_bytes());
    assert_eq!((read_only.code, read_only.error_lines()), (1, vec![9]), "`total` is listed without `mut`");
    let listed = crate::check_source(block("[count, mut total, step]").as_bytes());
    assert_eq!((listed.code, listed.error_lines()), (0, vec![]), "listed locals and a constant: {:?}", listed.errors());
    let bare = crate::check_source(block("").as_bytes());
    assert_eq!((bare.code, bare.error_lines()), (0, vec![]), "a bare block sees every local: {:?}", bare.errors());
}

#[test]
fn r066_a_capture_block_has_its_last_value_and_return_break_and_continue_act_on_the_enclosing_function_and_loop() {
    let source = b"scope main;

const io := scope \"std/io\";

const first_square_above := fn(threshold: u64) -> u64 {
    let count: u64 = 10;
    for index in 0..count {
        [index, threshold] {
            if index * index > threshold {
                return index;
            }
        }
    }
    return 0;
};

const steps_before := fn(stop: u64) -> u64 {
    let count: u64 = 10;
    let mut taken: u64 = 0;
    for index in 0..count {
        [index, stop, mut taken] {
            if index == stop {
                break;
            }
            taken += 1;
        }
    }
    return taken;
};

const odd_sum := fn(count: u64) -> u64 {
    let mut total: u64 = 0;
    for index in 0..count {
        [index, mut total] {
            if index % 2 == 0 {
                continue;
            }
            total += index;
        }
    }
    return total;
};

const main := fn() {
    let count: u64 = 4;
    let mut total: u64 = 0;
    let doubled := [count, mut total] {
        for index in 0..count {
            total += index;
        }
        total * 2
    };
    io.println(f\"{total} {doubled}\");
    io.println(f\"{first_square_above(10)} {steps_before(3)} {odd_sum(6)}\");
};
";
    let outcome = crate::run_source("r066_capture_block", source, &[]);
    assert_eq!((outcome.code, outcome.stdout.as_str()), (0, "6 12\n4 3 9\n"), "{:?}", outcome.errors());
}

/// A capture block free of `return`, `break` and `continue` at lines 4 to 6, zero based, and one holding a `return` at
/// lines 11 to 15.
const EXTRACTED: &str = "scope main;\n\nconst summed := fn(count: u64) -> u64 {\n    let mut total: u64 = 0;\n    [count, mut total] {\n        total += count * 2;\n    }\n    return total;\n};\n\nconst found := fn(count: u64) -> u64 {\n    [count] {\n        if count > 3 {\n            return count;\n        }\n    }\n    return 0;\n};\n";
const EXTRACTED_URI: &str = "file:///project/main.nl";

#[test]
fn r066_the_language_server_moves_a_capture_block_without_control_flow_out_into_a_function() {
    let platform = platform_with_std(Seed(0));
    let (_, code, diagnostics) = check_run(&platform, EXTRACTED.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "both capture blocks check: {diagnostics:?}");
    let range = |first: u32, last: u32| serde_json::json!({"start": {"line": first, "character": 4}, "end": {"line": last, "character": 5}});
    let messages = [
        serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"processId": null, "rootUri": "file:///project", "capabilities": {}}}),
        serde_json::json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}),
        serde_json::json!({"jsonrpc": "2.0", "method": "textDocument/didOpen", "params": {"textDocument": {"uri": EXTRACTED_URI, "languageId": "nya", "version": 1, "text": EXTRACTED}}}),
        serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "textDocument/codeAction", "params": {"textDocument": {"uri": EXTRACTED_URI}, "range": range(4, 6), "context": {"diagnostics": []}}}),
        serde_json::json!({"jsonrpc": "2.0", "id": 3, "method": "textDocument/codeAction", "params": {"textDocument": {"uri": EXTRACTED_URI}, "range": range(11, 15), "context": {"diagnostics": []}}}),
        serde_json::json!({"jsonrpc": "2.0", "id": 4, "method": "shutdown"}),
        serde_json::json!({"jsonrpc": "2.0", "method": "exit"}),
    ];
    let input: Vec<u8> = messages.iter().flat_map(crate::lsp_frame).collect();
    let console = Arc::new(SimulatedConsole::with_input(input));
    let session = Platform { console: console.clone(), ..platform };
    assert_eq!(cli::run(&["lsp".to_owned()], &session), 0, "the session ends with `shutdown` and `exit`");
    let replies = crate::lsp_messages(&console.output());
    // The texts an answer's actions insert into the open file, one entry per action that declares a function.
    let extractions = |id: u64| -> Vec<String> {
        let reply = replies.iter().find(|message| message["id"] == id).expect("the code action request is answered");
        let actions = reply["result"].as_array().unwrap_or_else(|| panic!("the reply lists code actions: {reply}"));
        actions
            .iter()
            .map(|action| {
                let edits = action["edit"]["changes"][EXTRACTED_URI].as_array().cloned().unwrap_or_default();
                edits.iter().filter_map(|edit| edit["newText"].as_str()).collect::<Vec<_>>().concat()
            })
            .filter(|text| text.contains(":= fn("))
            .collect()
    };
    let offered = extractions(2);
    assert_eq!(offered.len(), 1, "one extraction is offered for the block without control flow: {offered:?}");
    assert!(
        offered[0].contains("fn(count: u64, total: *mut u64)"),
        "each capture becomes a parameter, the `mut` one a `*mut`: {offered:?}"
    );
    assert_eq!(extractions(3), Vec::<String>::new(), "a block holding `return` is not offered");
}
