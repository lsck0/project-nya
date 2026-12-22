//! The query-counter invariant of R-381 over every query, counted from the trace's query spans of language server
//! sessions on the simulated platform: a body edit executes no query outside the edited body's instance and its
//! file's per-file queries and `declaration_syntax`, no whole-program query, `body_check` once and
//! `declaration_signature` never, and an inserted line above a declaration executes none of its queries past
//! `declaration_syntax`. Beside it, the one database the language server and `nya check` share, R-003. Whether a body
//! edit's `function_code` is counted in `nya lsp`, whose check-only path lowers nothing, waits on the designer, TODO.md,
//! Questions.

mod session;

use std::collections::{BTreeMap, BTreeSet};

use harness::sim::{Platform, Seed};
use session::{
    MAIN_PATH, PAST_DECLARATION_SYNTAX, QUERIES, Reported, Session, body_edit_executions, check_run, executions,
    executions_added, lsp_session, platform_with,
};

const SHAPES_PATH: &str = "/project/shapes.nl";
const MAIN: &str = "scope main;

const shapes := scope \"shapes\";

/// The sum of two counts.
const add := fn(left: u32, right: u32) -> u32 {
    return left + right;
};

/// The sum of three counts, an overload of `add` by its parameters.
const add := fn(left: u32, right: u32, extra: u32) -> u32 {
    return left + right + extra;
};

const scale := fn(value: u32) -> u32 {
    let doubled := add(value, value);
    return doubled;
};

const label := fn() -> u32 {
    return \"label\";
};

const LIMIT := 64;

const total := fn() -> u32 {
    return shapes.side(add(scale(LIMIT), 2, 3));
};
";
const SHAPES: &str = "scope shapes;

pub const side := fn(length: u32) -> u32 {
    return length;
};
";
/// `main.nl`'s declarations: the import `shapes`, both `add`s, `scale`, `label`, `LIMIT` and `total`.
const MAIN_DECLARATIONS: i64 = 7;
/// The line, counted from 1, of the one error of `MAIN`: a `String` returned as a `u32`.
const MAIN_ERROR_LINE: u64 = 21;
const BODY_EDIT_FROM: &str = "return left + right;";
const BODY_EDIT_TO: &str = "return right + left;";
const INSERTED_LINE_AFTER: &str = "scope main;\n";
const INSERTED_LINE: &str = "scope main;\n\n// a line inserted above every declaration\n";
/// The queries both `nya check` and the language server ask of a program, R-003.
const SHARED_QUERIES: &[&str] =
    &["file_parse", "file_summary", "declaration_syntax", "signature_syntax", "declaration_signature", "body_check"];

fn platform() -> Platform {
    platform_with(Seed(0), &[(MAIN_PATH, MAIN), (SHAPES_PATH, SHAPES)])
}

/// A session opening `MAIN` and changing it to `edited` once, and the session stopping after the open: the second's
/// executions are the open's, so the difference is the edit's.
fn edit_sessions(edited: &str) -> (Session, Session) {
    let opened = lsp_session(&platform(), MAIN, &[], &[]);
    let changed = lsp_session(&platform(), MAIN, &[edited.to_owned()], &[]);
    assert_eq!((opened.code, changed.code), (0, 0), "both sessions shut down cleanly");
    (opened, changed)
}

/// The open revision's one error, at `label`'s return.
fn open_error(opened: &Session) -> &Vec<Reported> {
    let error = opened.published.get(&1).expect("the open revision's diagnostics are published");
    assert_eq!(error.len(), 1, "the open revision has the one error of `label`: {error:?}");
    assert_eq!(error[0].2, MAIN_ERROR_LINE, "the error is at `label`'s return");
    error
}

#[test]
fn r381_body_edit_executes_one_body_check_and_no_signature() {
    let (opened, edited) = edit_sessions(&MAIN.replacen(BODY_EDIT_FROM, BODY_EDIT_TO, 1));
    let error = open_error(&opened);
    assert_eq!(edited.published.get(&2), Some(error), "the body edit leaves the diagnostics as they were");
    let expected = body_edit_executions(MAIN_DECLARATIONS);
    let counted: Vec<&'static str> = expected.keys().copied().collect();
    let added = executions_added(&opened.events, &edited.events, &counted);
    assert_eq!(added, expected, "the body edit executes only its own body's queries");
}

#[test]
fn r381_inserted_line_executes_no_query_past_declaration_syntax() {
    let (opened, edited) = edit_sessions(&MAIN.replacen(INSERTED_LINE_AFTER, INSERTED_LINE, 1));
    let before = open_error(&opened);
    let after = edited.published.get(&2).expect("the edited revision's diagnostics are published");
    let moved: Vec<Reported> =
        before.iter().map(|(code, message, line)| (code.clone(), message.clone(), line + 2)).collect();
    assert_eq!(after, &moved, "the error moves down by the two inserted lines, its body never checked again");
    let mut counted = PAST_DECLARATION_SYNTAX.to_vec();
    counted.extend(["file_parse", "file_summary", "declaration_syntax"]);
    let mut expected: BTreeMap<&'static str, i64> = PAST_DECLARATION_SYNTAX.iter().map(|&query| (query, 0)).collect();
    expected.extend([("file_parse", 1), ("file_summary", 1), ("declaration_syntax", MAIN_DECLARATIONS)]);
    let added = executions_added(&opened.events, &edited.events, &counted);
    assert_eq!(added, expected, "an inserted line executes nothing past declaration_syntax");
}

#[test]
fn r003_language_server_and_check_share_queries_and_diagnostics() {
    let opened = lsp_session(&platform(), MAIN, &[], &[]);
    assert_eq!(opened.code, 0, "the session shuts down cleanly");
    let (code, checked, check_events) = check_run(&platform(), MAIN_PATH, &[]);
    assert_eq!(code, 1, "nya check fails on the one error");
    assert_eq!(checked.len(), 1, "nya check reports the one error of `label`: {checked:?}");
    assert_eq!(checked[0].2, MAIN_ERROR_LINE, "the error is at `label`'s return");
    assert_eq!(opened.published.get(&1), Some(&checked), "the server publishes what nya check reports");
    let ran = |executions: BTreeMap<&'static str, usize>| -> BTreeSet<&'static str> {
        QUERIES.iter().copied().filter(|query| executions[query] > 0).collect()
    };
    let server_ran = ran(executions(&opened.events));
    assert_eq!(server_ran, ran(executions(&check_events)), "the server and nya check execute the same queries");
    for query in SHARED_QUERIES {
        assert!(server_ran.contains(query), "{query} runs in both: {server_ran:?}");
    }
}
