//! The build loop from outside, whose source comes with P5: a program as a directory that `nya build` drives through
//! `build.nl`, or a single file for every target but `none`, R-008; `build.nl`'s `Builder` requests, R-078, R-197; the
//! build's message loop, R-260: what a subscription delivers, once each and in the canonical order under every
//! schedule, generated scopes and the importer they leave pending, rounds and their limit, what a handler may and may
//! not do, its requests, the journal, the step budget, one executable's stream beside another's, and the loop in the
//! language server; the generated scope's import edge, R-021; the checks the loop runs, through `nya check`: tag
//! checks, R-175, `@check` functions, R-246, their diagnostics, R-245, the reads only they may make, R-244, R-248, and a
//! scope a `build.nl` handler adds, R-243; only the root's `build.nl` runs, and a vendored package's `Builder`
//! requests carry their package and need the root's grant to run a process or to write outside `out/`, R-307. The
//! helpers the scope, interface and header block tests share.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError};

use fuzz::session::crash_absent_assert;
use harness::log::Level;
use harness::sim::{Platform, ProcessCommand, Seed, SimulatedClock, SimulatedConsole};
use harness::trace::{SessionOptions, session_begin};
use lsp_server::{Connection, Message, Notification, Request};
use serde_json::{Value, json};

use super::check::{SOURCE_PATH, check_existing as check_path, check_one_error, check_run};
use super::loader::{ENGINE_URL, PHYSICS_FIRST, Project, check_at, naming, project, read, root_importing, tree, write};
use super::meta::{checks_clean, diagnostic_position, platform_with_files, source_position};
use crate::check::{platform_with_std, primary_span};
use crate::lines::line_of;
use crate::{case_write, nya, word};

#[test]
fn r078_builder_requests_are_carried_out_after_main_returns_in_order() {
    let build = b"scope build;

const .{ build } := scope \"std\";

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = \"game\", root = \"src/main.nl\" });
    build.copy_file(builder, \"data/first.txt\", \"out/gen/copied.txt\");
    build.copy_file(builder, \"out/gen/copied.txt\", \"out/gen/copied_again.txt\");
    build.copy_file(builder, \"data/second.txt\", \"out/gen/copied.txt\");
    for message in build.messages(builder, game) {
        switch message {
            case .linked(artifact): {
                build.copy_file(builder, artifact.path, \"dist/game\");
            };
            case _: {};
        }
    }
};
";
    let program = b"scope main;\n\nconst main := fn() {};\n";
    let platform = Platform::real();
    let directory = case_write(
        &platform,
        "r078_requests",
        &[("build.nl", build), ("src/main.nl", program), ("data/first.txt", b"first"), ("data/second.txt", b"second")],
    );
    for written in ["out/gen/copied.txt", "out/gen/copied_again.txt", "dist/game", "out/bin/game"] {
        let path = directory.join(written);
        if platform.files.exists(&path) {
            platform.files.remove_file(&path).expect("the last build's file is removed");
        }
    }
    let outcome = nya(&platform, &["build", word(&directory)]);
    assert_eq!(outcome.code, 0, "nya build: {:?}", outcome.errors());
    let read =
        |path: &str| platform.files.read(&directory.join(Path::new(path))).expect("the requested file is written");
    assert_eq!(read("out/gen/copied_again.txt"), b"first", "the second request ran after the first");
    assert_eq!(read("out/gen/copied.txt"), b"second", "the third request ran after the second");
    // `nya` writes the executable only after `.linked`, R-260, and `out/bin/game` was removed before the build, so
    // the `.linked` handler's copy finds the executable only when it is carried out after `main` returns.
    let executable = read("out/bin/game");
    assert!(!executable.is_empty(), "the executable is written");
    assert!(read("dist/game") == executable, "the `.linked` request ran after `main` returned, past the write");
}

#[test]
fn r197_build_nl_reads_the_mode_of_the_program_it_builds_as_builder_mode() {
    let build = b"scope build;

const .{ build, meta, text } := scope \"std\";
const default := scope \"std/build/default\";

const main := fn(builder: *mut build.Builder) {
    default.line_read(builder);
    let game := build.add_executable(builder, .{ name = \"game\", root = \"src/main.nl\" });
    for message in build.messages(builder, game) {
        switch message {
            case .file(file): {
                if text.ends_with(file.path, \"main.nl\") and builder.mode == .release {
                    build.report(builder, meta.Diagnostic.error(file.span, \"a release build\"));
                }
            };
            case _: {};
        }
    }
};
";
    let program = b"scope main;\n\nconst main := fn() {};\n";
    let platform = Platform::real();
    let directory = case_write(&platform, "r197_builder_mode", &[("build.nl", build), ("src/main.nl", program)]);
    let debug = nya(&platform, &["build", word(&directory), "debug"]);
    assert_eq!((debug.code, debug.errors()), (0, vec![]), "a debug build reports nothing");
    let release = nya(&platform, &["build", word(&directory), "release"]);
    let messages: Vec<String> = release.errors().into_iter().map(|(message, _)| message).collect();
    assert_eq!((release.code, messages), (1, vec!["a release build".to_owned()]), "a release build reports once");
}

#[test]
fn r078_build_nl_writing_a_file_itself_is_an_error_at_the_call() {
    let build = b"scope build;

const .{ build, file } := scope \"std\";

const main := fn(builder: *mut build.Builder) {
    build.add_executable(builder, .{ name = \"game\", root = \"src/main.nl\" });
    _ = file.File.create(\"out/gen/direct.txt\");
};
";
    let program = b"scope main;\n\nconst main := fn() {};\n";
    let platform = Platform::real();
    let directory = case_write(&platform, "r078_direct_write", &[("build.nl", build), ("src/main.nl", program)]);
    let written = directory.join("out/gen/direct.txt");
    if platform.files.exists(&written) {
        platform.files.remove_file(&written).expect("the last build's file is removed");
    }
    let outcome = nya(&platform, &["build", word(&directory)]);
    assert_eq!((outcome.code, outcome.error_lines()), (1, vec![7]), "a direct write: {:?}", outcome.errors());
    assert!(!platform.files.exists(&written), "build.nl wrote a file outside a `Builder` request");
}

#[test]
fn r197_a_constant_build_nl_and_the_program_share_is_evaluated_for_each_under_its_own_mode() {
    let build = b"scope build;

const .{ build } := scope \"std\";
const default := scope \"std/build/default\";
const shared := scope \"shared\";

const main := fn(builder: *mut build.Builder) {
    default.line_read(builder);
    build.add_executable(builder, .{ name = \"game\", root = \"src/main.nl\" });
    if build.mode == .release {
        build.copy_file(builder, \"data/yes.txt\", \"out/gen/metaprogram_release.txt\");
    } else {
        build.copy_file(builder, \"data/no.txt\", \"out/gen/metaprogram_release.txt\");
    }
    if shared.release_build {
        build.copy_file(builder, \"data/yes.txt\", \"out/gen/shared_release.txt\");
    } else {
        build.copy_file(builder, \"data/no.txt\", \"out/gen/shared_release.txt\");
    }
};
";
    let shared = b"scope shared;

const build := scope \"std/build\";

pub const release_build: b8 = build.mode == .release;
";
    let program = b"scope main;

const io := scope \"std/io\";
const shared := scope \"shared\";

const main := fn() {
    if shared.release_build {
        io.println(\"yes\");
    } else {
        io.println(\"no\");
    }
};
";
    let platform = Platform::real();
    let directory = case_write(
        &platform,
        "r197_shared_constant",
        &[
            ("build.nl", build),
            ("shared.nl", shared),
            ("src/main.nl", program),
            ("data/yes.txt", b"yes\n"),
            ("data/no.txt", b"no\n"),
        ],
    );
    let executable = directory.join("out/bin/game");
    let metaprogram = directory.join("out/gen/metaprogram_release.txt");
    let shared_in_build = directory.join("out/gen/shared_release.txt");
    // Per kind, what build.nl's own `build.mode` and its view of the shared constant gave, and what the program printed.
    let mut runs = Vec::new();
    for (mode, printed) in [("debug", "no\n"), ("release", "yes\n")] {
        for path in [&executable, &metaprogram, &shared_in_build] {
            if platform.files.exists(path) {
                platform.files.remove_file(path).expect("the last build's file is removed");
            }
        }
        let built = nya(&platform, &["build", word(&directory), mode]);
        assert_eq!((built.code, built.errors()), (0, vec![]), "nya build {mode}");
        let output = platform
            .processes
            .run(&ProcessCommand {
                program: executable.clone(),
                arguments: Vec::new(),
                directory: None,
                environment: Vec::new(),
            })
            .expect("the game starts");
        let program_saw = String::from_utf8_lossy(&output.stdout).into_owned();
        assert_eq!((output.code, program_saw.as_str()), (Some(0), printed), "the program's constant, {mode}");
        let metaprogram_mode = platform.files.read(&metaprogram).expect("build.nl's mode request ran");
        let build_saw = platform.files.read(&shared_in_build).expect("build.nl's constant request ran");
        assert_eq!(build_saw, metaprogram_mode, "in build.nl the shared constant follows build.nl's own mode, {mode}");
        runs.push((metaprogram_mode, program_saw.into_bytes()));
    }
    assert_eq!(
        runs[0].0, runs[1].0,
        "build.nl's own `build.mode` is its run's, never the one of the program it builds"
    );
    assert!(
        runs.iter().any(|(build_saw, program_saw)| build_saw != program_saw),
        "under one of the two modes the shared constant has two values, one evaluation for each: {runs:?}"
    );
}

#[test]
fn r078_build_nl_starting_a_process_itself_is_an_error_at_the_call_and_runs_nothing() {
    let platform = Platform::real();
    let current = platform.environment.current_directory().expect("the test's working directory");
    let program: &[u8] = b"scope main;\n\nconst main := fn() {};\n";
    let directory = current.join(case_write(&platform, "r078_direct_process", &[("src/main.nl", program)]));
    let started = directory.join("out/gen/started.txt");
    if platform.files.exists(&started) {
        platform.files.remove_file(&started).expect("the last build's file is removed");
    }
    let build = format!(
        "scope build;

const .{{ build, process }} := scope \"std\";

const main := fn(builder: *mut build.Builder) {{
    build.add_executable(builder, .{{ name = \"game\", root = \"src/main.nl\" }});
    _ = process.run(.{{ \"touch\", \"{started}\" }});
}};
",
        started = word(&started)
    );
    case_write(&platform, "r078_direct_process", &[("build.nl", build.as_bytes())]);
    let outcome = nya(&platform, &["build", word(&directory)]);
    assert_eq!((outcome.code, outcome.error_lines()), (1, vec![7]), "a direct process: {:?}", outcome.errors());
    assert!(!platform.files.exists(&started), "build.nl started a process outside a `Builder` request");
}

#[test]
fn r078_a_run_request_is_carried_out_after_main_returns_after_the_requests_before_it() {
    let platform = Platform::real();
    let current = platform.environment.current_directory().expect("the test's working directory");
    let program: &[u8] = b"scope main;\n\nconst main := fn() {};\n";
    let directory = current.join(case_write(
        &platform,
        "r078_run_request",
        &[("src/main.nl", program), ("data/first.txt", b"first")],
    ));
    let (copied, ran) = (directory.join("out/gen/copied.txt"), directory.join("out/gen/ran.txt"));
    for path in [&copied, &ran] {
        if platform.files.exists(path) {
            platform.files.remove_file(path).expect("the last build's file is removed");
        }
    }
    let build = format!(
        "scope build;

const .{{ build }} := scope \"std\";

const main := fn(builder: *mut build.Builder) {{
    build.add_executable(builder, .{{ name = \"game\", root = \"src/main.nl\" }});
    build.copy_file(builder, \"data/first.txt\", \"out/gen/copied.txt\");
    build.request_run(builder, .{{ \"cp\", \"{copied}\", \"{ran}\" }});
}};
",
        copied = word(&copied),
        ran = word(&ran)
    );
    case_write(&platform, "r078_run_request", &[("build.nl", build.as_bytes())]);
    let outcome = nya(&platform, &["build", word(&directory)]);
    assert_eq!((outcome.code, outcome.errors()), (0, vec![]), "nya build");
    let ran_bytes = platform.files.read(&ran).expect("the run request was carried out");
    assert_eq!(ran_bytes, b"first", "the process ran after the copy requested before it");
}
const PROJECT_PATH: &str = "/project";
const PROGRAM_MAIN_PATH: &str = "/project/src/main.nl";

/// A diagnostic's file, line and column and its severity and message, `error: <message>`.
type Located<'a> = (Option<&'a str>, Option<u64>, Option<u64>, String);

/// The file, line and column of each diagnostic's primary span with its severity and message, in output order.
fn positions_and_messages(diagnostics: &[serde_json::Value]) -> Vec<Located<'_>> {
    diagnostics
        .iter()
        .map(|diagnostic| {
            let (file, line, column) = diagnostic_position(diagnostic);
            let severity = diagnostic["severity"].as_str().unwrap_or("none");
            let message = diagnostic["message"].as_str().unwrap_or("none");
            (file, line, column, format!("{severity}: {message}"))
        })
        .collect()
}

/// `nya check` over `/project/main.nl` holding `source` exits 1 with exactly the errors `expected`, each the needle
/// whose first byte the error's span starts at and its message, in output order.
fn errors_at(platform: &Platform, source: &str, expected: &[(&str, &str)], what: &str) {
    let (_, code, diagnostics) = check_run(platform, source.as_bytes());
    let found = positions_and_messages(&diagnostics);
    let wanted: Vec<_> = expected
        .iter()
        .map(|(needle, message)| {
            let (line, column) = source_position(source, needle);
            (Some(SOURCE_PATH), Some(line), Some(column), format!("error: {message}"))
        })
        .collect();
    assert_eq!((code, found), (1, wanted), "{what}");
}

const COMMAND_CHECKED: &str = "scope main;

const meta := scope \"std/meta\";

const Command := struct {
    name: String;
};

const Command.check := fn(command: *Command, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    if command.name.count == 0 {
        return meta.arena().copy(.{ meta.Diagnostic.error(target.span, \"a command needs a name\") });
    }
    return .{};
};

#Command.{ name = \"quit\" } const command_quit := fn() {};

#Command.{ name = \"\" } const command_blank := fn() {};

#Command.{ name = \"\" } const command_empty := fn() {};
";

#[test]
fn r175_tag_check_runs_once_per_tagged_declaration() {
    let platform = platform_with_files(&[]);
    let (_, code, diagnostics) = check_run(&platform, COMMAND_CHECKED.as_bytes());
    let lines: Vec<_> = positions_and_messages(&diagnostics)
        .into_iter()
        .map(|(file, line, _, message)| (file, line, message))
        .collect();
    let expected: Vec<_> = ["const command_blank", "const command_empty"]
        .iter()
        .map(|needle| {
            (
                Some(SOURCE_PATH),
                Some(line_of(COMMAND_CHECKED.as_bytes(), needle)),
                "error: a command needs a name".to_owned(),
            )
        })
        .collect();
    assert_eq!((code, lines), (1, expected), "the check runs on each tagged declaration, failing the two blank names");
    let named = COMMAND_CHECKED
        .replace("name = \"\" } const command_blank", "name = \"blank\" } const command_blank")
        .replace("name = \"\" } const command_empty", "name = \"empty\" } const command_empty");
    checks_clean(&platform, &named, "every command named, the check finds nothing");
}

const PROGRAM_BUILD_PATH: &str = "/project/build.nl";
const PROGRAM_BUILD: &str = "scope build;

const .{ build, meta } := scope \"std\";

const twice := fn(value: u32) -> u32 {
    return value * 2;
};

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = \"game\", root = \"src/main.nl\", round_limit = 4 });
    let mut added := false;
    for message in build.messages(builder, game) {
        switch message {
            case .checked: {
                if not added {
                    build.add_scope(builder, \"generated/helpers\", meta.scope_make(.{ (\"twice\", twice) }));
                    added = true;
                }
            };
            case _: {};
        }
    }
};
";
const PROGRAM_MAIN: &str = "scope main;

const helpers := scope \"generated/helpers\";

const main := fn() {
    let doubled: u32 = helpers.twice(21);
};
";

#[test]
fn r243_build_loop_adds_a_constructed_scope_the_program_imports() {
    let platform = platform_with_files(&[(PROGRAM_BUILD_PATH, PROGRAM_BUILD), (PROGRAM_MAIN_PATH, PROGRAM_MAIN)]);
    let (code, diagnostics) = check_path(&platform, PROJECT_PATH);
    assert_eq!((code, diagnostics.len()), (0, 0), "the scope added at `.checked` opens a round: {diagnostics:?}");
    let at_file = PROGRAM_BUILD.replace("case .checked:", "case .file(_):");
    platform.files.write(Path::new(PROGRAM_BUILD_PATH), at_file.as_bytes()).expect("the simulated file system writes");
    let (code, diagnostics) = check_path(&platform, PROJECT_PATH);
    assert_eq!((code, diagnostics.len()), (0, 0), "the scope added at the first `.file`: {diagnostics:?}");
    let missing = PROGRAM_MAIN.replace("helpers.twice(21)", "helpers.thrice(21)");
    platform.files.write(Path::new(PROGRAM_MAIN_PATH), missing.as_bytes()).expect("the simulated file system writes");
    let (code, diagnostics) = check_path(&platform, PROJECT_PATH);
    assert_eq!((code, diagnostics.len()), (1, 1), "the added scope holds only its entries: {diagnostics:?}");
    let (file, line, _) = diagnostic_position(&diagnostics[0]);
    let expected = line_of(missing.as_bytes(), "helpers.thrice(21)");
    assert_eq!((file, line), (Some(PROGRAM_MAIN_PATH), Some(expected)), "the error is at the call");
}

/// `@check` functions walking bodies' expressions: one reports each call of `sum` typed `u32` in `widen` at its span,
/// one each `u8` a widening converts to `u32`, the argument `byte`, one each `*u32` a pointer read converts to `u32`,
/// the argument `slot`, and one each `u32` an `@implicit` wrap converts to `?u32`, the returned `amount`.
const BODY_READ: &str = "scope main;

const .{ iter, meta } := scope \"std\";

const sum := fn(left: u32, right: u32) -> u32 {
    return left + right;
};

const widen := fn(byte: u8) -> u32 {
    return sum(byte, 2);
};

const pointed := fn(slot: *u32) -> u32 {
    return sum(slot, 1);
};

const wrapped := fn(amount: u32) -> ?u32 {
    return amount;
};

const sum_call := fn(expression: meta.Expression) -> b8 {
    if let .some(callee) := expression.callee {
        return callee.name == \"sum\" and meta.same(expression.type, u32);
    }
    return false;
};

const widened := fn(expression: meta.Expression) -> b8 {
    if let .some(target) := expression.converted_to {
        return meta.same(expression.type, u8) and meta.same(target, u32);
    }
    return false;
};

const pointer_read := fn(expression: meta.Expression) -> b8 {
    if let .some(target) := expression.converted_to {
        return meta.same(expression.type, *u32) and meta.same(target, u32);
    }
    return false;
};

const option_wrapped := fn(expression: meta.Expression) -> b8 {
    if let .some(target) := expression.converted_to {
        return meta.same(expression.type, u32) and meta.same(target, ?u32);
    }
    return false;
};

@check
const calls_read := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let found := meta.body(widen).expressions
        |> iter.filter(sum_call)
        |> iter.map(fn(expression) meta.Diagnostic.error(expression.span, \"a call of sum typed u32\"))
        |> iter.collect(meta.arena());
    return found.or(.{});
};

@check
const widenings_read := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let found := meta.body(widen).expressions
        |> iter.filter(widened)
        |> iter.map(fn(expression) meta.Diagnostic.error(expression.span, \"a u8 widened to u32\"))
        |> iter.collect(meta.arena());
    return found.or(.{});
};

@check
const pointer_reads_read := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let found := meta.body(pointed).expressions
        |> iter.filter(pointer_read)
        |> iter.map(fn(expression) meta.Diagnostic.error(expression.span, \"a *u32 read as u32\"))
        |> iter.collect(meta.arena());
    return found.or(.{});
};

@check
const wraps_read := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let found := meta.body(wrapped).expressions
        |> iter.filter(option_wrapped)
        |> iter.map(fn(expression) meta.Diagnostic.error(expression.span, \"a u32 wrapped as ?u32\"))
        |> iter.collect(meta.arena());
    return found.or(.{});
};
";

/// A tag check reading `meta.body`: it reports at each tagged declaration whether `widen`'s body is one statement.
const BODY_TAG_CHECKED: &str = "scope main;

const meta := scope \"std/meta\";

const sum := fn(left: u32, right: u32) -> u32 {
    return left + right;
};

const widen := fn(byte: u8) -> u32 {
    return sum(byte, 2);
};

const Lean := struct {};

const Lean.check := fn(lean: *Lean, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    if meta.body(widen).statements.count == 1 {
        return meta.arena().copy(.{ meta.Diagnostic.error(target.span, \"one statement in widen\") });
    }
    return meta.arena().copy(.{ meta.Diagnostic.error(target.span, \"another count of statements in widen\") });
};

#Lean.{} const leaned := fn() {};
";

/// A `build.nl` handler reading `meta.body(twice)` at `.checked`: it adds the scope `src/main.nl` imports only when
/// that body is one statement.
const BODY_HANDLER_BUILD: &str = "scope build;

const .{ build, meta } := scope \"std\";

const twice := fn(value: u32) -> u32 {
    return value * 2;
};

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = \"game\", root = \"src/main.nl\", round_limit = 4 });
    let mut added := false;
    for message in build.messages(builder, game) {
        switch message {
            case .checked: {
                if not added and meta.body(twice).statements.count == 1 {
                    build.add_scope(builder, \"generated/helpers\", meta.scope_make(.{ (\"twice\", twice) }));
                    added = true;
                }
            };
            case _: {};
        }
    }
};
";

#[test]
fn r244_body_is_read_only_from_checks_and_handlers() {
    let platform = platform_with_files(&[]);
    errors_at(
        &platform,
        BODY_READ,
        &[
            ("sum(byte, 2)", "a call of sum typed u32"),
            ("byte, 2)", "a u8 widened to u32"),
            ("slot, 1)", "a *u32 read as u32"),
            ("amount;", "a u32 wrapped as ?u32"),
        ],
        "a `@check` reads each expression's type, span, callee and converted type",
    );
    errors_at_lines(
        &platform,
        BODY_TAG_CHECKED,
        &["#Lean.{} const leaned"],
        "one statement in widen",
        "a tag check reads a body's statements",
    );
    let handled = platform_with_files(&[(PROGRAM_BUILD_PATH, BODY_HANDLER_BUILD), (PROGRAM_MAIN_PATH, PROGRAM_MAIN)]);
    let (code, diagnostics) = check_path(&handled, PROJECT_PATH);
    assert_eq!((code, diagnostics.len()), (0, 0), "a handler reads a body's statements: {diagnostics:?}");
    let unadded = BODY_HANDLER_BUILD.replacen("statements.count == 1", "statements.count == 2", 1);
    handled.files.write(Path::new(PROGRAM_BUILD_PATH), unadded.as_bytes()).expect("the simulated file system writes");
    let (code, diagnostics) = check_path(&handled, PROJECT_PATH);
    let located: Vec<_> = diagnostics.iter().map(diagnostic_position).map(|(file, line, _)| (file, line)).collect();
    let import = line_of(PROGRAM_MAIN.as_bytes(), "const helpers := scope");
    assert_eq!(
        (code, located),
        (1, vec![(Some(PROGRAM_MAIN_PATH), Some(import))]),
        "no handler adds the scope, the missing-import error at the import: {diagnostics:?}"
    );
    let constant = "scope main;\n\nconst meta := scope \"std/meta\";\n\nconst sum := fn(left: u32, right: u32) -> u32 {\n    \
                    return left + right;\n};\n\nconst SUM_BODY := meta.body(sum);\n";
    check_one_error(&platform, constant.as_bytes(), "const SUM_BODY", "a constant never reads a body");
}

const USES_CHECKED: &str = "scope main;

const meta := scope \"std/meta\";

const Retired := struct {
    replacement: String;
};

const Retired.check := fn(retired: *Retired, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    let uses := meta.uses(target);
    if uses.count != 2 {
        return meta.arena().copy(.{ meta.Diagnostic.error(target.span, \"two uses expected\") });
    }
    return meta.arena().copy(.{
        meta.Diagnostic.error(uses[0].span, \"a retired function\"),
        meta.Diagnostic.error(uses[1].span, \"a retired function\")
    });
};

#Retired.{ replacement = \"total\" } const sum := fn(left: u32, right: u32) -> u32 {
    return left + right;
};

const first := fn() -> u32 {
    return sum(1, 2);
};

const second := fn() -> u32 {
    return sum(3, 4);
};
";

const STRING_CHECKED: &str = "scope main;

const meta := scope \"std/meta\";

const short_name := fn($text: String) -> u64 {
    if text.count > 2 {
        meta.fail_at(text, 2, \"a name holds at most two bytes\");
    }
    return text.count;
};

const narrow := fn($text: String) -> u64 {
    if text.count > 3 {
        meta.fail_at_value(text[1..], \"longer than three bytes\");
    }
    return text.count;
};

const SHORT := short_name(\"ab\");
const LONG := short_name(\"abcd\");
const NARROW := narrow(\"xyz\");
const WIDE := narrow(\"wxyz\");
";

#[test]
fn r245_check_diagnostics_point_at_uses_and_string_bytes() {
    let platform = platform_with_files(&[]);
    errors_at(
        &platform,
        USES_CHECKED,
        &[("sum(1, 2)", "a retired function"), ("sum(3, 4)", "a retired function")],
        "a tag check reports at each use of its target",
    );
    let (_, code, diagnostics) = check_run(&platform, STRING_CHECKED.as_bytes());
    let (long_line, long_column) = source_position(STRING_CHECKED, "\"abcd\"");
    let (wide_line, wide_column) = source_position(STRING_CHECKED, "\"wxyz\"");
    let expected = vec![
        (Some(SOURCE_PATH), Some(long_line), Some(long_column + 3), "error: a name holds at most two bytes".to_owned()),
        (Some(SOURCE_PATH), Some(wide_line), Some(wide_column + 2), "error: longer than three bytes".to_owned()),
    ];
    assert_eq!(
        (code, positions_and_messages(&diagnostics)),
        (1, expected),
        "`meta.fail_at` fails at the third byte of `abcd`, `meta.fail_at_value` at the first byte of the view `xyz`"
    );
    let constant = "scope main;\n\nconst meta := scope \"std/meta\";\n\nconst sum := fn(left: u32, right: u32) -> u32 {\n    \
                    return left + right;\n};\n\nconst SUM_USES := meta.uses(sum);\n";
    check_one_error(
        &platform,
        constant.as_bytes(),
        "const SUM_USES",
        "a constant never reads the uses of a declaration",
    );
}

const WARNED: &str = "scope main;

const .{ iter, meta } := scope \"std\";

const sum := fn(left: u32, right: u32) -> u32 {
    return left + right;
};

const total := fn(left: u32, right: u32) -> u32 {
    return left + right;
};

const first := fn() -> u32 {
    return sum(1, 2);
};

@check
const sum_warned := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let found := checked.calls(sum)
        |> iter.map(fn(call) -> meta.Diagnostic {
            let edit: meta.Edit = .{ applicability = .certain, span = call.span, text = \"total(1, 2)\" };
            return .{
                severity = .warning,
                code = \"P0001\",
                message = \"prefer total\",
                spans = .{ call.span },
                edits = .{ edit },
            };
        })
        |> iter.collect(meta.arena());
    return found.or(.{});
};
";

/// `WARNED` once `nya fix` applied its one certain edit.
fn warned_fixed() -> String {
    let fixed = WARNED.replacen("return sum(1, 2);", "return total(1, 2);", 1);
    assert_ne!(fixed, WARNED, "the fix rewrites the call");
    fixed
}

/// A `@check` reading `checked.declarations`: one error at each declaration named `sum` or `total`.
const DECLARATIONS_CHECKED: &str = "scope main;

const .{ iter, meta } := scope \"std\";

const sum := fn(left: u32, right: u32) -> u32 {
    return left + right;
};

const total := fn(left: u32, right: u32) -> u32 {
    return left + right;
};

@check
const declarations_read := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let found := checked.declarations
        |> iter.filter(fn(declaration) declaration.name == \"sum\" or declaration.name == \"total\")
        |> iter.map(fn(declaration) meta.Diagnostic.error(declaration.span, \"a declaration of the program\"))
        |> iter.collect(meta.arena());
    return found.or(.{});
};
";

#[test]
fn r245_check_diagnostic_carries_its_severity_code_spans_and_edits() {
    let platform = platform_with_files(&[]);
    let (_, code, diagnostics) = check_run(&platform, WARNED.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 1), "one warning fails nothing: {diagnostics:?}");
    let diagnostic = &diagnostics[0];
    let fields = (&diagnostic["severity"], &diagnostic["code"], &diagnostic["message"], &diagnostic["source"]);
    assert_eq!(
        fields,
        (&"warning".into(), &"P0001".into(), &"prefer total".into(), &"project".into()),
        "the event carries the check's severity, code and message, written by the project"
    );
    let (line, column) = source_position(WARNED, "sum(1, 2)");
    assert_eq!(diagnostic_position(diagnostic), (Some(SOURCE_PATH), Some(line), Some(column)), "at the call");
    let edits = diagnostic["edits"].as_array().expect("a diagnostic lists its edits");
    assert_eq!(edits.len(), 1, "one edit: {edits:?}");
    let edit = (&edits[0]["applicability"], &edits[0]["text"], &edits[0]["span"]["line"], &edits[0]["span"]["column"]);
    assert_eq!(
        edit,
        (&"certain".into(), &"total(1, 2)".into(), &line.into(), &column.into()),
        "the edit replaces the call"
    );
    let code = cli::run(&["fix", SOURCE_PATH].map(str::to_owned), &platform);
    let fixed = platform.files.read(Path::new(SOURCE_PATH)).expect("the fixed file reads");
    assert_eq!((code, String::from_utf8_lossy(&fixed).into_owned()), (0, warned_fixed()), "`nya fix` applies the edit");
    checks_clean(&platform, &warned_fixed(), "the fixed program calls `total`, and the check finds nothing");
    errors_at_lines(
        &platform,
        DECLARATIONS_CHECKED,
        &["const sum :=", "const total :="],
        "a declaration of the program",
        "`checked.declarations` reads the program's declarations",
    );
}

const LEGACY_CHECKED: &str = "scope main;

const meta := scope \"std/meta\";

const legacy := fn() -> u32 {
    return 1;
};

const first := fn() -> u32 {
    return legacy();
};

const second := fn() -> u32 {
    return legacy() + 1;
};

@check
const legacy_check := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let calls := checked.calls(legacy);
    if calls.count != 2 {
        return meta.arena().copy(.{ meta.Diagnostic.error(calls[0].span, \"two calls expected\") });
    }
    return meta.arena().copy(.{
        meta.Diagnostic.error(calls[0].span, \"legacy is retired\"),
        meta.Diagnostic.error(calls[1].span, \"legacy is retired\")
    });
};
";
const LEGACY_HELPERS_PATH: &str = "/project/helpers.nl";
const LEGACY_HELPERS: &str = "scope helpers;

pub const legacy := fn() -> u32 {
    return 1;
};
";
const LEGACY_POLICY_PATH: &str = "/project/policy.nl";
const LEGACY_POLICY: &str = "scope policy;

const meta := scope \"std/meta\";
const helpers := scope \"helpers\";

@check
const legacy_check := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let calls := checked.calls(helpers.legacy);
    if calls.count != 2 {
        return meta.arena().copy(.{ meta.Diagnostic.error(calls[0].span, \"two calls expected\") });
    }
    return meta.arena().copy(.{
        meta.Diagnostic.error(calls[0].span, \"legacy is retired\"),
        meta.Diagnostic.error(calls[1].span, \"legacy is retired\")
    });
};
";
const LEGACY_MAIN: &str = "scope main;

const helpers := scope \"helpers\";
const policy := scope \"policy\";

const first := fn() -> u32 {
    return helpers.legacy();
};

const second := fn() -> u32 {
    return helpers.legacy() + 1;
};
";

const EDGES_CHECKED: &str = "scope main;

const .{ iter, meta } := scope \"std\";
const helpers := scope \"helpers\";
const shapes := scope \"shapes\";

const total := fn() -> u32 {
    return helpers.area() + shapes.side();
};

@check
const edges_check := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let found := meta.imports(checked)
        |> iter.filter(fn(edge) edge.source.name == \"main\" and (edge.target.name == \"helpers\" or edge.target.name == \"shapes\"))
        |> iter.map(fn(edge) meta.Diagnostic.error(edge.location, \"an import edge of main\"))
        |> iter.collect(meta.arena());
    return found.or(.{});
};
";

/// The lines of `needles` in `source`, each holding one error of `message` in `/project/main.nl`, in that order.
fn errors_at_lines(platform: &Platform, source: &str, needles: &[&str], message: &str, what: &str) {
    let (_, code, diagnostics) = check_run(platform, source.as_bytes());
    let found: Vec<_> = positions_and_messages(&diagnostics)
        .into_iter()
        .map(|(file, line, _, message)| (file, line, message))
        .collect();
    let wanted: Vec<_> = needles
        .iter()
        .map(|needle| (Some(SOURCE_PATH), Some(line_of(source.as_bytes(), needle)), format!("error: {message}")))
        .collect();
    assert_eq!((code, found), (1, wanted), "{what}");
}

#[test]
fn r246_imports_of_checked_list_each_edge_with_source_target_and_location() {
    let platform = platform_with_files(&[(FILES_HELPERS_PATH, FILES_HELPERS), (FILES_SHAPES_PATH, FILES_SHAPES)]);
    errors_at_lines(
        &platform,
        EDGES_CHECKED,
        &["const helpers := scope", "const shapes := scope"],
        "an import edge of main",
        "one error at the location of each edge from `main` to a project scope",
    );
}

const EXECUTABLES_BUILD_PATH: &str = "/project/build.nl";
const EXECUTABLES_BUILD: &str = "scope build;

const .{ build, iter, meta } := scope \"std\";

const main := fn(builder: *mut build.Builder) {
    _ = build.add_executable(builder, .{ name = \"game\", root = \"game.nl\" });
    _ = build.add_executable(builder, .{ name = \"tool\", root = \"tool.nl\" });
};

@check
const helpers_retired := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let found := meta.imports(checked)
        |> iter.filter(fn(edge) edge.target.name == \"helpers\")
        |> iter.map(fn(edge) meta.Diagnostic.error(edge.location, \"helpers is retired\"))
        |> iter.collect(meta.arena());
    return found.or(.{});
};
";
const EXECUTABLES_POLICY_PATH: &str = "/project/policy.nl";
const EXECUTABLES_HELPERS_PATH: &str = "/project/helpers.nl";
const EXECUTABLES_HELPERS: &str = "scope helpers;

pub const area := fn() -> u32 {
    return 12;
};
";
const EXECUTABLES_GAME_PATH: &str = "/project/game.nl";
const EXECUTABLES_GAME: &str = "scope game;

const helpers := scope \"helpers\";

const main := fn() {
    let area: u32 = helpers.area();
};
";
const EXECUTABLES_TOOL_PATH: &str = "/project/tool.nl";
const EXECUTABLES_TOOL: &str = "scope tool;

const io := scope \"std/io\";
const helpers := scope \"helpers\";

const main := fn() {
    let area: u32 = helpers.area();
    io.println(\"tool\");
};
";

/// A `build.nl` registering an unmarked check function through `build.add_check`, which `std/build` does not declare.
const ADD_CHECK_BUILD: &str = "scope build;

const .{ build, meta } := scope \"std\";

const nothing_found := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    return .{};
};

const main := fn(builder: *mut build.Builder) {
    _ = build.add_executable(builder, .{ name = \"game\", root = \"game.nl\" });
    build.add_check(builder, nothing_found);
};
";

/// `nya check` over the project: its exit code and each diagnostic's file, line and message, sorted.
fn project_errors(platform: &Platform) -> (u8, Vec<(String, u64, String)>) {
    let (code, diagnostics) = check_path(platform, PROJECT_PATH);
    let mut found: Vec<_> = positions_and_messages(&diagnostics)
        .into_iter()
        .map(|(file, line, _, message)| (file.unwrap_or("none").to_owned(), line.unwrap_or(0), message))
        .collect();
    found.sort();
    (code, found)
}

#[test]
fn r246_build_check_runs_over_every_executable_and_build_has_no_add_check() {
    let platform = platform_with_files(&[
        (EXECUTABLES_BUILD_PATH, EXECUTABLES_BUILD),
        (EXECUTABLES_HELPERS_PATH, EXECUTABLES_HELPERS),
        (EXECUTABLES_GAME_PATH, EXECUTABLES_GAME),
        (EXECUTABLES_TOOL_PATH, EXECUTABLES_TOOL),
    ]);
    let import_line = |source: &str| line_of(source.as_bytes(), "const helpers := scope");
    let expected = vec![
        (EXECUTABLES_GAME_PATH.to_owned(), import_line(EXECUTABLES_GAME), "error: helpers is retired".to_owned()),
        (EXECUTABLES_TOOL_PATH.to_owned(), import_line(EXECUTABLES_TOOL), "error: helpers is retired".to_owned()),
    ];
    assert_eq!(project_errors(&platform), (1, expected.clone()), "a `@check` build.nl declares runs over both");
    let check_start = EXECUTABLES_BUILD.find("@check").expect("build.nl declares the check");
    let policy =
        format!("scope policy;\n\nconst .{{ iter, meta }} := scope \"std\";\n\n{}", &EXECUTABLES_BUILD[check_start..]);
    let importing = format!(
        "{}const policy := scope \"policy\";\n",
        EXECUTABLES_BUILD[..check_start].replacen("const .{ build, iter, meta }", "const .{ build }", 1)
    );
    platform
        .files
        .write(Path::new(EXECUTABLES_POLICY_PATH), policy.as_bytes())
        .expect("the simulated file system writes");
    platform
        .files
        .write(Path::new(EXECUTABLES_BUILD_PATH), importing.as_bytes())
        .expect("the simulated file system writes");
    assert_eq!(project_errors(&platform), (1, expected), "a `@check` build.nl imports runs over both");
    let platform = platform_with_files(&[
        (EXECUTABLES_BUILD_PATH, ADD_CHECK_BUILD),
        (EXECUTABLES_HELPERS_PATH, EXECUTABLES_HELPERS),
        (EXECUTABLES_GAME_PATH, EXECUTABLES_GAME),
        (EXECUTABLES_TOOL_PATH, EXECUTABLES_TOOL),
    ]);
    let (code, found) = project_errors(&platform);
    let located: Vec<_> = found.iter().map(|(file, line, _)| (file.as_str(), *line)).collect();
    let line = line_of(ADD_CHECK_BUILD.as_bytes(), "build.add_check");
    assert_eq!((code, located), (1, vec![(EXECUTABLES_BUILD_PATH, line)]), "`build.add_check` is undefined: {found:?}");
    assert!(found[0].2.starts_with("error: "), "an error: {found:?}");
}

#[test]
fn r246_check_functions_run_in_every_build_importing_their_scope() {
    let platform = platform_with_files(&[]);
    errors_at(
        &platform,
        LEGACY_CHECKED,
        &[("legacy();", "legacy is retired"), ("legacy() + 1;", "legacy is retired")],
        "a single file's `@check` runs over its calls",
    );
    let platform = platform_with_files(&[(LEGACY_HELPERS_PATH, LEGACY_HELPERS), (LEGACY_POLICY_PATH, LEGACY_POLICY)]);
    errors_at(
        &platform,
        LEGACY_MAIN,
        &[("helpers.legacy();", "legacy is retired"), ("helpers.legacy() + 1;", "legacy is retired")],
        "an imported scope's `@check` runs over the program",
    );
    let unimported = LEGACY_MAIN.replace("const policy := scope \"policy\";\n", "");
    checks_clean(&platform, &unimported, "a `@check` in a scope the program does not import never runs");
}

const FILES_HELPERS_PATH: &str = "/project/helpers.nl";
const FILES_HELPERS: &str = "scope helpers;

pub const area := fn() -> u32 {
    return 12;
};
";
const FILES_SHAPES_PATH: &str = "/project/shapes.nl";
const FILES_SHAPES: &str = "scope shapes;

pub const side := fn() -> u32 {
    return 3;
};
";
const FILES_CHECKED: &str = "scope main;

const meta := scope \"std/meta\";
const helpers := scope \"helpers\";
const shapes := scope \"shapes\";

const total := fn() -> u32 {
    return helpers.area() + shapes.side();
};

@check
const files_count := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let span := checked.calls(helpers.area)[0].span;
    if meta.files().count == 3 {
        return meta.arena().copy(.{ meta.Diagnostic.error(span, \"three project files\") });
    }
    return meta.arena().copy(.{ meta.Diagnostic.error(span, \"another count of project files\") });
};
";

#[test]
fn r248_files_are_read_only_from_checks_and_list_the_project() {
    let platform = platform_with_files(&[(FILES_HELPERS_PATH, FILES_HELPERS), (FILES_SHAPES_PATH, FILES_SHAPES)]);
    errors_at(&platform, FILES_CHECKED, &[("helpers.area()", "three project files")], "a `@check` lists the files");
    let constant = "scope main;\n\nconst meta := scope \"std/meta\";\n\nconst FILES := meta.files();\n";
    check_one_error(&platform, constant.as_bytes(), "const FILES", "a constant never lists the files");
}

const LOOP_TAGS_PATH: &str = "/project/tags.nl";
const LOOP_TAGS: &str = "scope tags;

pub const Command := struct {
    name: String;
};
";
const LOOP_MAIN_PATH: &str = "/project/main.nl";
const LOOP_MAIN: &str = "scope main;

const meta := scope \"std/meta\";
const tags := scope \"tags\";

#tags.Command.{ name = \"start\" } const command_start := fn() {};

const main := fn() {
    command_start();
};

@check
const commands_counted := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let span := checked.calls(command_start)[0].span;
    if meta.tagged(tags.Command).count == 2 {
        return meta.arena().copy(.{ meta.Diagnostic.error(span, \"two tagged commands\") });
    }
    return meta.arena().copy(.{ meta.Diagnostic.error(span, \"another count of tagged commands\") });
};
";
/// A `build.nl` adding a scope holding a tagged function at the first `.file`, before any `.checked`.
const LOOP_ADDING_BUILD: &str = "scope build;

const .{ build, meta } := scope \"std\";
const tags := scope \"tags\";

#tags.Command.{ name = \"extra\" } const command_extra := fn() {};

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = \"game\", root = \"main.nl\" });
    let mut added := false;
    for message in build.messages(builder, game) {
        switch message {
            case .file(_): {
                if not added {
                    build.add_scope(builder, \"generated/commands\", meta.scope_make(.{ (\"extra\", command_extra) }));
                    added = true;
                }
            };
            case _: {};
        }
    }
};
";

#[test]
fn r175_tagged_collects_the_tags_of_a_scope_the_build_loop_adds() {
    let platform = platform_with_files(&[
        (EXECUTABLES_BUILD_PATH, LOOP_ADDING_BUILD),
        (LOOP_TAGS_PATH, LOOP_TAGS),
        (LOOP_MAIN_PATH, LOOP_MAIN),
    ]);
    let line = line_of(LOOP_MAIN.as_bytes(), "command_start();");
    let expected = vec![(LOOP_MAIN_PATH.to_owned(), line, "error: two tagged commands".to_owned())];
    assert_eq!(project_errors(&platform), (1, expected), "the set holds `main.nl`'s tag and the added scope's");
}

/// A `build.nl` reading `meta.tagged(tags.Command)` at the first `.checked` and adding there a scope holding a function
/// tagged `tags.Command`, delivered in the second round: the stale-set error of R-260.
const LOOP_STALE_BUILD: &str = "scope build;

const .{ build, meta } := scope \"std\";
const tags := scope \"tags\";

#tags.Command.{ name = \"late\" } const command_late := fn() {};

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = \"game\", root = \"main.nl\", round_limit = 2 });
    let mut added := false;
    for message in build.messages(builder, game) {
        switch message {
            case .checked: {
                if not added and meta.tagged(tags.Command).count > 0 {
                    build.add_scope(builder, \"generated/late\", meta.scope_make(.{ (\"late\", command_late) }));
                    added = true;
                }
            };
            case _: {};
        }
    }
};
";
const LOOP_STALE_MAIN: &str = "scope main;

const tags := scope \"tags\";

#tags.Command.{ name = \"start\" } const command_start := fn() {};

const main := fn() {
    command_start();
};
";

#[test]
fn r175_a_tagged_scope_added_after_its_set_was_read_is_the_stale_set_error() {
    let platform = platform_with_files(&[
        (EXECUTABLES_BUILD_PATH, LOOP_STALE_BUILD),
        (LOOP_TAGS_PATH, LOOP_TAGS),
        (LOOP_MAIN_PATH, LOOP_STALE_MAIN),
    ]);
    let (code, diagnostics) = check_path(&platform, PROJECT_PATH);
    assert_eq!((code, diagnostics.len()), (1, 1), "one error: {diagnostics:?}");
    let diagnostic = &diagnostics[0];
    let mut spans: Vec<_> = diagnostic["spans"]
        .as_array()
        .expect("a diagnostic carries its spans")
        .iter()
        .map(|span| (span["line"].as_u64(), span["file"].as_str(), span["primary"].as_bool()))
        .collect();
    spans.sort_unstable();
    let added = line_of(LOOP_STALE_BUILD.as_bytes(), "build.add_scope(");
    let reader = line_of(LOOP_STALE_BUILD.as_bytes(), "meta.tagged(tags.Command)");
    let build = Some(EXECUTABLES_BUILD_PATH);
    assert_eq!(
        (&diagnostic["severity"], spans),
        (&"error".into(), vec![(Some(reader), build, Some(false)), (Some(added), build, Some(true))]),
        "the error stands at the scope's `build.add_scope`, the reader its second span: {diagnostics:?}"
    );
    let message = diagnostic["message"].as_str().expect("a diagnostic has a message");
    let named: Vec<_> = ["Command", "generated/late"].into_iter().filter(|name| message.contains(name)).collect();
    assert_eq!(named, ["Command", "generated/late"], "the message names the tag and the scope: {message}");
}
/// The simulated project's root, the simulated current directory.
pub const PROJECT: &str = "/project";
/// Where the cases that link through the system's `cc` write their projects, one directory each.
const REAL_DIRECTORY: &str = "target/frontend_tests/build_loop";

/// Writes each `(path, text)` of `files` under `root`.
pub fn files_write(platform: &Platform, root: &Path, files: &[(&str, &str)]) {
    for (path, text) in files {
        platform.files.write(&root.join(path), text.as_bytes()).expect("the file system writes");
    }
}

/// `nya <words> -format json`: the exit code and the diagnostic events, in output order.
pub fn nya_json(platform: &Platform, words: &[&str]) -> (u8, Vec<serde_json::Value>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    let mut arguments: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
    arguments.extend(["-format".to_owned(), "json".to_owned()]);
    let code = cli::run(&arguments, &platform);
    let diagnostics = String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|event| event["event"] == "diagnostic")
        .collect();
    (code, diagnostics)
}

/// `nya check /project/main.nl` on a simulated platform holding `std/` and `files` under `/project`.
pub fn project_check(files: &[(&str, &str)]) -> (u8, Vec<serde_json::Value>) {
    let platform = platform_with_std(Seed(0));
    files_write(&platform, Path::new(PROJECT), files);
    nya_json(&platform, &["check", "/project/main.nl"])
}

/// `nya build /project -compiler_seed <seed>` on a simulated platform holding `std/` and `files` under `/project`.
pub fn project_build(files: &[(&str, &str)], seed: Seed) -> (u8, Vec<serde_json::Value>) {
    let platform = platform_with_std(seed);
    files_write(&platform, Path::new(PROJECT), files);
    nya_json(&platform, &["build", PROJECT, "-compiler_seed", &seed.0.to_string()])
}

/// The file and line of a diagnostic's primary span.
pub fn primary_place(diagnostic: &serde_json::Value) -> (String, u64) {
    let span = primary_span(diagnostic);
    let file = span["file"].as_str().expect("a span names its file").to_owned();
    (file, span["line"].as_u64().expect("a span has its line"))
}

/// A diagnostic's message.
pub fn message(diagnostic: &serde_json::Value) -> &str {
    diagnostic["message"].as_str().expect("a diagnostic has its message")
}

/// Removes every file under `path`, leaving its directories, so no earlier run's `out/` or `dist/` is read.
fn directory_clear(platform: &Platform, path: &Path) {
    let Ok(entries) = platform.files.read_dir(path) else {
        return;
    };
    for entry in entries {
        if platform.files.read_dir(&entry).is_ok() {
            directory_clear(platform, &entry);
        } else {
            platform.files.remove_file(&entry).expect("an old file is removed");
        }
    }
}

/// A project of `files` in a directory of its own under `target/`, emptied first, for a case that links.
pub fn real_project(platform: &Platform, case: &str, files: &[(&str, &str)]) -> PathBuf {
    let current = platform.environment.current_directory().expect("the current directory reads");
    let root = current.join(REAL_DIRECTORY).join(case);
    directory_clear(platform, &root);
    files_write(platform, &root, files);
    root
}

// --------------------------------------------------------------------------------------------------------- R-008

const EXIT_PROGRAM: &str = r#"scope main;

@c_import(.{ library = "c" })
const exit: fn(status: s32);

const main := fn() {
    exit(42);
};
"#;

const EXIT_BUILD: &str = r#"scope build;

const build := scope "std/build";

const main := fn(builder: *mut build.Builder) {
    build.add_executable(builder, .{ name = "game", root = "src/main.nl" });
    build.grant(builder, "src/main.nl", .{ "c/c" });
};
"#;

#[test]
fn r008_directory_with_build_nl_is_built_by_running_it() {
    let platform = Platform::real();
    let root = real_project(&platform, "r008_build", &[("build.nl", EXIT_BUILD), ("src/main.nl", EXIT_PROGRAM)]);
    let root_text = root.to_str().expect("the path is UTF-8");
    let (code, diagnostics) = nya_json(&platform, &["build", root_text]);
    assert_eq!((code, diagnostics.len()), (0, 0), "nya build runs build.nl's main: {diagnostics:?}");
    let executable = root.join("out").join("bin").join("game");
    let command =
        ProcessCommand { program: executable, arguments: Vec::new(), directory: None, environment: Vec::new() };
    let output = platform.processes.run(&command).expect("the executable build.nl added runs");
    assert_eq!(output.code, Some(42), "the executable is built from the root build.nl names");
}

#[test]
fn r008_build_nl_opens_with_its_scope_line() {
    let unscoped = EXIT_BUILD.replacen("scope build;\n\n", "", 1);
    let (code, diagnostics) = project_build(&[("build.nl", &unscoped), ("src/main.nl", EXIT_PROGRAM)], Seed(0));
    assert_eq!((code, diagnostics.len()), (1, 1), "a build.nl without its scope line is one error: {diagnostics:?}");
    assert_eq!(diagnostics[0]["code"], "N0001");
    assert_eq!(primary_place(&diagnostics[0]), ("/project/build.nl".to_owned(), 1), "at build.nl's first line");
    let edits = diagnostics[0]["edits"].as_array().expect("a diagnostic carries its edits");
    assert_eq!(edits.len(), 1, "one fix: {edits:?}");
    assert_eq!(edits[0]["text"], "scope build;\n\n", "the fix inserts `scope build;`");
    let span = &edits[0]["span"];
    assert_eq!((span["byte_start"].as_u64(), span["byte_end"].as_u64()), (Some(0), Some(0)), "at the file's start");
}

#[test]
fn r008_build_nl_entry_is_main_over_a_builder() {
    for entry in ["fn() {}", "fn(count: u32) {}"] {
        let build_source = format!("scope build;\n\nconst main := {entry};\n");
        let (code, diagnostics) = project_build(&[("build.nl", &build_source), ("src/main.nl", EXIT_PROGRAM)], Seed(0));
        assert_eq!((code, diagnostics.len()), (1, 1), "`main := {entry}` takes no builder: {diagnostics:?}");
        assert_eq!(primary_place(&diagnostics[0]), ("/project/build.nl".to_owned(), 3), "at the entry");
    }
}

#[test]
fn r008_build_nl_entry_has_every_program_s_entry_name() {
    let renamed = EXIT_BUILD.replace("const main := fn(builder", "const run := fn(builder");
    let (code, diagnostics) = project_build(&[("build.nl", &renamed), ("src/main.nl", EXIT_PROGRAM)], Seed(0));
    assert_eq!((code, diagnostics.len()), (1, 1), "a build.nl without `main` is one error: {diagnostics:?}");
    assert_eq!(primary_place(&diagnostics[0]).0, "/project/build.nl", "the error is in build.nl: {diagnostics:?}");
    assert!(message(&diagnostics[0]).contains("main"), "it names the entry `main`: {diagnostics:?}");
}

const HELLO: &str = r#"scope hello;

const io := scope "std/io";

const main := fn() {
    io.println("hello, world");
};
"#;

#[test]
fn r008_single_file_cannot_target_none() {
    for target in ["x86_64-none", "aarch64-none", "riscv64-none"] {
        let platform = platform_with_std(Seed(0));
        files_write(&platform, Path::new(PROJECT), &[("hello.nl", HELLO)]);
        let (code, diagnostics) = nya_json(&platform, &["build", "/project/hello.nl", "-target", target]);
        assert_eq!((code, diagnostics.len()), (1, 1), "a single file for {target} is one error: {diagnostics:?}");
        let text = message(&diagnostics[0]);
        assert!(
            text.contains("build.nl") && text.contains("entry") && text.contains("layout"),
            "it says only build.nl states {target}'s entry and memory layout: {text}"
        );
    }
}

// --------------------------------------------------------------------------------------------------------- R-260

/// The tag the loop's log labels declarations by, since a handler reads a declaration's tags.
const PROBE: &str = r#"scope probe;

pub const Probe := struct {
    label: String;
};
"#;

/// The root imports `shapes` before `probe`, and `shapes` reaches `units` first, so the depth-first walk is main,
/// shapes, units, probe: neither the path order nor the breadth-first one. `helper` carries no tag.
const ORDER_MAIN: &str = r#"scope main;

const shapes := scope "src/shapes";
const probe := scope "src/probe";

#probe.Probe.{ label = "main.zeta" }
const zeta := fn() -> u32 {
    return shapes.area(2, helper());
};

const helper := fn() -> u32 {
    return 3;
};

#probe.Probe.{ label = "main.alpha" }
const main := fn() {
    let size := zeta();
};
"#;

const ORDER_SHAPES: &str = r#"scope shapes;

const units := scope "src/units";
const probe := scope "src/probe";

#probe.Probe.{ label = "shapes.area" }
pub const area := fn(width: u32, height: u32) -> u32 {
    return units.scale(width * height);
};
"#;

const ORDER_UNITS: &str = r#"scope units;

const probe := scope "src/probe";

#probe.Probe.{ label = "units.scale" }
pub const scale := fn(value: u32) -> u32 {
    return value * 100;
};
"#;

/// Logs each `.file`, tagged `.declaration` and `.checked` it subscribed to, and reports the log at `.checked`, an
/// error, so the build stops before it links.
const ORDER_BUILD: &str = r#"scope build;

const build := scope "std/build";
const meta := scope "std/meta";
const text := scope "std/text";
const probe := scope "src/probe";

/// The log entry of a project file, empty for any other.
const file_entry := fn(path: String) -> String {
    if text.ends_with(path, "src/main.nl") {
        return "file main;";
    }
    if text.ends_with(path, "src/shapes.nl") {
        return "file shapes;";
    }
    if text.ends_with(path, "src/units.nl") {
        return "file units;";
    }
    if text.ends_with(path, "src/probe.nl") {
        return "file probe;";
    }
    return "";
};

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = "game", root = "src/main.nl" });
    let wanted: build.Subscription = .{ kinds = .{ .file, .declaration, .checked }, tags = .{ probe.Probe } };
    let mut log: String = "";
    let mut last_file: ?meta.Span = .none;
    for message in build.messages(builder, game, wanted) {
        switch message {
            case .file(file): {
                log = f"{log}{file_entry(file.path)}";
                last_file = .some(file.span);
            };
            case .declaration(declaration): {
                if let .some(tag) := meta.tag_find(declaration, probe.Probe) {
                    log = f"{log}declaration {tag.label};";
                }
            };
            case .checked: {
                log = f"{log}checked;";
                if let .some(span) := last_file {
                    build.report(builder, meta.Diagnostic.error(span, log));
                }
            };
            case _: {};
        }
    }
};
"#;

const ORDER_LOG: &str = "file main;file shapes;file units;file probe;declaration main.zeta;declaration main.alpha;\
declaration shapes.area;declaration units.scale;checked;";

fn order_files(build_source: &str) -> [(&str, &str); 5] {
    [
        ("build.nl", build_source),
        ("src/main.nl", ORDER_MAIN),
        ("src/shapes.nl", ORDER_SHAPES),
        ("src/units.nl", ORDER_UNITS),
        ("src/probe.nl", PROBE),
    ]
}

/// The one message the loop reported, its log, after checking it is the build's one diagnostic.
fn reported_log(code: u8, diagnostics: &[serde_json::Value]) -> String {
    assert_eq!((code, diagnostics.len()), (1, 1), "the log is the build's one diagnostic, an error: {diagnostics:?}");
    message(&diagnostics[0]).to_owned()
}

/// The schedule seeds a stream is compared over, P5's exit criteria.
const SCHEDULE_SEEDS: u64 = 100;

/// Checks that the build of `files` reports `expected` as its one log under each of 100 schedule seeds, at 1 to 4
/// compiler threads, so the stream is a function of the source alone, never of the schedule or the thread count.
fn log_under_every_schedule(files: &[(&str, &str)], expected: &str, why: &str) {
    for seed in 0..SCHEDULE_SEEDS {
        let platform = platform_with_std(Seed(seed));
        files_write(&platform, Path::new(PROJECT), files);
        let (seed_text, threads) = (seed.to_string(), (1 + seed % 4).to_string());
        let words = ["build", PROJECT, "-compiler_seed", &seed_text, "-compiler_threads", &threads];
        let (code, diagnostics) = nya_json(&platform, &words);
        assert_eq!(
            reported_log(code, &diagnostics),
            expected,
            "{why}, -compiler_seed {seed} -compiler_threads {threads}"
        );
    }
}

#[test]
fn r260_subscribed_messages_arrive_once_each_in_canonical_order() {
    log_under_every_schedule(
        &order_files(ORDER_BUILD),
        ORDER_LOG,
        "files depth first, declarations by file then source",
    );
}

/// Logs every message `build.messages` delivers without a subscription; at `.linked` copies the executable to `dist/`
/// under its size and hash, and at `.complete` under the log and the outcome's success, requests carried out after
/// `main` returns.
const DEFAULT_BUILD: &str = r#"scope build;

const build := scope "std/build";
const text := scope "std/text";

/// The log entry of a project file, empty for any other.
const file_entry := fn(path: String) -> String {
    if text.ends_with(path, "src/main.nl") {
        return "file-main_";
    }
    if text.ends_with(path, "src/shapes.nl") {
        return "file-shapes_";
    }
    if text.ends_with(path, "src/units.nl") {
        return "file-units_";
    }
    if text.ends_with(path, "src/probe.nl") {
        return "file-probe_";
    }
    return "";
};

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = "game", root = "src/main.nl" });
    let mut log: String = "";
    let mut executable: String = "";
    for message in build.messages(builder, game) {
        switch message {
            case .file(file): {
                log = f"{log}{file_entry(file.path)}";
            };
            case .declaration(declaration): {
                log = f"{log}declaration_";
            };
            case .diagnostic(diagnostic): {
                log = f"{log}diagnostic_";
            };
            case .checked: {
                log = f"{log}checked_";
            };
            case .linked(artifact): {
                log = f"{log}linked_";
                executable = artifact.path;
                build.copy_file(builder, artifact.path, f"dist/size_{artifact.size}_hash_{artifact.hash}");
            };
            case .complete(outcome): {
                if outcome.success {
                    log = f"{log}success_";
                }
                build.copy_file(builder, executable, f"dist/{log}complete");
            };
            case _: {};
        }
    }
};
"#;

/// `units.nl` with a recursive function stating no `limit depth`, which checks with one warning, R-067.
const RECURSIVE_UNITS: &str = r#"scope units;

const probe := scope "src/probe";

#probe.Probe.{ label = "units.scale" }
pub const scale := fn(value: u32) -> u32 {
    return value * 100;
};

pub const countdown := fn(value: u32) -> u32 {
    if value == 0 {
        return 0;
    }
    return countdown(value - 1);
};
"#;

#[test]
fn r260_default_subscription_is_files_checked_linked_and_complete() {
    let platform = Platform::real();
    let mut files = order_files(DEFAULT_BUILD);
    files[3] = ("src/units.nl", RECURSIVE_UNITS);
    let root = real_project(&platform, "r260_default", &files);
    let (code, diagnostics) = nya_json(&platform, &["build", root.to_str().expect("the path is UTF-8")]);
    assert_eq!((code, diagnostics.len()), (0, 1), "the build succeeds with checking's one warning: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"], "warning", "the unbounded recursion warns: {diagnostics:?}");
    let units = root.join("src").join("units.nl").display().to_string();
    assert_eq!(primary_place(&diagnostics[0]).0, units, "the warning is units.nl's: {diagnostics:?}");
    let copies = platform.files.read_dir(&root.join("dist")).expect("the loop's copy requests wrote dist/");
    let mut names: Vec<String> =
        copies.iter().map(|path| path.file_name().expect("a copy has a name").to_string_lossy().into_owned()).collect();
    names.sort_unstable();
    let executable = platform.files.read(&root.join("out").join("bin").join("game")).expect("the executable");
    let identity = format!("size_{}_hash_{}", executable.len(), xxhash_rust::xxh3::xxh3_128(&executable));
    assert_eq!(
        names,
        ["file-main_file-shapes_file-units_file-probe_checked_linked_success_complete".to_owned(), identity],
        "no declaration and no diagnostic, then .linked with the executable's size and xxh3-128, then a successful \
         .complete last"
    );
    for copy in &copies {
        assert_eq!(platform.files.read(copy).expect("a copy reads"), executable, ".linked names the executable");
    }
}

/// `user` imports a generated path and `main` reaches it before `late`, whose `.file` message adds the scope.
const PENDING_MAIN: &str = r#"scope main;

const user := scope "src/user";
const late := scope "src/late";

const main := fn() {
    let total := user.call() + late.value();
};
"#;

const PENDING_USER: &str = r#"scope user;

const bindings := scope "generated/bindings";

pub const call := fn() -> u32 {
    return bindings.answer();
};
"#;

const PENDING_LATE: &str = r#"scope late;

pub const value := fn() -> u32 {
    return 1;
};
"#;

/// Adds `generated/bindings` at `late.nl`'s `.file` message, logs `.file` and `.checked`, and reports the log at the
/// second `.checked`.
const PENDING_BUILD: &str = r#"scope build;

const build := scope "std/build";
const meta := scope "std/meta";
const text := scope "std/text";

/// The generated scope's one function.
const answer := fn() -> u32 {
    return 42;
};

/// The log entry of a project file, empty for any other.
const file_entry := fn(path: String) -> String {
    if text.ends_with(path, "src/main.nl") {
        return "file main;";
    }
    if text.ends_with(path, "src/user.nl") {
        return "file user;";
    }
    if text.ends_with(path, "src/late.nl") {
        return "file late;";
    }
    return "";
};

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = "game", root = "src/main.nl", round_limit = 4 });
    let wanted: build.Subscription = .{ kinds = .{ .file, .checked } };
    let mut log: String = "";
    let mut checked_count: u32 = 0;
    let mut last_file: ?meta.Span = .none;
    for message in build.messages(builder, game, wanted) {
        switch message {
            case .file(file): {
                log = f"{log}{file_entry(file.path)}";
                last_file = .some(file.span);
                if text.ends_with(file.path, "src/late.nl") {
                    build.add_scope(builder, "generated/bindings", meta.scope_make(.{ ("answer", answer) }));
                }
            };
            case .checked: {
                log = f"{log}checked;";
                checked_count += 1;
                if checked_count == 2 {
                    if let .some(span) := last_file {
                        build.report(builder, meta.Diagnostic.error(span, log));
                    }
                }
            };
            case _: {};
        }
    }
};
"#;

/// Adds `generated/bindings` at `late.nl`'s `.file` message and reports nothing.
const GENERATED_BUILD: &str = r#"scope build;

const build := scope "std/build";
const meta := scope "std/meta";
const text := scope "std/text";

/// The generated scope's one function.
const answer := fn() -> u32 {
    return 42;
};

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = "game", root = "src/main.nl", round_limit = 4 });
    for message in build.messages(builder, game) {
        switch message {
            case .file(file): {
                if text.ends_with(file.path, "src/late.nl") {
                    build.add_scope(builder, "generated/bindings", meta.scope_make(.{ ("answer", answer) }));
                }
            };
            case _: {};
        }
    }
};
"#;

fn pending_files<'a>(build_source: &'a str, user: &'a str) -> [(&'a str, &'a str); 4] {
    [("build.nl", build_source), ("src/main.nl", PENDING_MAIN), ("src/user.nl", user), ("src/late.nl", PENDING_LATE)]
}

const PENDING_LOG: &str = "file main;file late;checked;file user;checked;";

#[test]
fn r260_late_generated_import_leaves_its_importer_pending_to_the_next_round() {
    let files = pending_files(PENDING_BUILD, PENDING_USER);
    log_under_every_schedule(&files, PENDING_LOG, "user.nl arrives in the round after the scope's, never hung");
}

#[test]
fn r021_generated_scope_import_resolves_after_its_handler_runs() {
    let user_mistyped = PENDING_USER
        .replace("    return bindings.answer();", "    let word: String = bindings.answer();\n    return 0;");
    let (code, diagnostics) = project_build(&pending_files(GENERATED_BUILD, &user_mistyped), Seed(0));
    assert_eq!((code, diagnostics.len()), (1, 1), "the import resolved and its use is checked: {diagnostics:?}");
    let line = line_of(user_mistyped.as_bytes(), "bindings.answer()");
    assert_eq!(primary_place(&diagnostics[0]), ("/project/src/user.nl".to_owned(), line), "a u32 for a String");
}

/// Adds `generated/extra` at the first `.checked`, which starts a second round, under a `round_limit` of 1.
const EXTRA_BUILD: &str = r#"scope build;

const build := scope "std/build";
const meta := scope "std/meta";

/// The generated scope's one function.
const answer := fn() -> u32 {
    return 42;
};

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = "game", root = "src/main.nl", round_limit = 1 });
    let mut checked_count: u32 = 0;
    for message in build.messages(builder, game) {
        switch message {
            case .checked: {
                checked_count += 1;
                if checked_count == 1 {
                    build.add_scope(builder, "generated/extra", meta.scope_make(.{ ("answer", answer) }));
                }
            };
            case _: {};
        }
    }
};
"#;

/// Checks that the build of `files` has one error, naming `scope`, at `build.nl`'s `build.add_scope(` line.
fn round_error_names_its_scope(files: &[(&str, &str)], scope: &str, why: &str) {
    let (code, diagnostics) = project_build(files, Seed(0));
    assert_eq!((code, diagnostics.len()), (1, 1), "{why} is one error: {diagnostics:?}");
    assert!(message(&diagnostics[0]).contains(scope), "it names the scope that opened the round: {diagnostics:?}");
    let build_source = files.iter().find(|(path, _)| *path == "build.nl").expect("the fixture has build.nl").1;
    let line = line_of(build_source.as_bytes(), "build.add_scope(");
    assert_eq!(primary_place(&diagnostics[0]), ("/project/build.nl".to_owned(), line), "at the add: {diagnostics:?}");
}

#[test]
fn r260_a_round_past_the_round_limit_is_an_error_naming_its_scopes() {
    round_error_names_its_scope(&order_files(EXTRA_BUILD), "generated/extra", "a second round past `round_limit = 1`");
}

#[test]
fn r260_a_second_round_without_a_round_limit_is_an_error_naming_its_scopes() {
    let unlimited = EXTRA_BUILD.replace(", round_limit = 1", "");
    round_error_names_its_scope(&order_files(&unlimited), "generated/extra", "a second round without `round_limit`");
}

#[test]
fn r260_a_scope_a_file_imports_needs_a_round_limit() {
    let unlimited = GENERATED_BUILD.replace(", round_limit = 4", "");
    assert_ne!(unlimited, GENERATED_BUILD, "the limit is gone");
    let files = pending_files(&unlimited, PENDING_USER);
    round_error_names_its_scope(&files, "generated/bindings", "a pending file's round without `round_limit`");
}

#[test]
fn r260_a_round_that_only_delivers_pending_files_counts_against_the_limit() {
    let one_round = GENERATED_BUILD.replace("round_limit = 4", "round_limit = 1");
    assert_ne!(one_round, GENERATED_BUILD, "the limit is 1");
    let files = pending_files(&one_round, PENDING_USER);
    round_error_names_its_scope(&files, "generated/bindings", "user.nl's round past `round_limit = 1`");
}

/// Adds `generated/bindings` at `main.nl`'s `.file` message and again at `late.nl`'s.
const TWICE_BUILD: &str = r#"scope build;

const build := scope "std/build";
const meta := scope "std/meta";
const text := scope "std/text";

/// The first generated scope's function.
const answer := fn() -> u32 {
    return 42;
};

/// The second generated scope's function.
const other_answer := fn() -> u32 {
    return 43;
};

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = "game", root = "src/main.nl", round_limit = 4 });
    for message in build.messages(builder, game) {
        switch message {
            case .file(file): {
                if text.ends_with(file.path, "src/main.nl") {
                    build.add_scope(builder, "generated/bindings", meta.scope_make(.{ ("answer", answer) }));
                }
                if text.ends_with(file.path, "src/late.nl") {
                    build.add_scope(builder, "generated/bindings", meta.scope_make(.{ ("answer", other_answer) }));
                }
            };
            case _: {};
        }
    }
};
"#;

#[test]
fn r260_a_second_add_of_one_path_is_an_error_naming_both_messages() {
    let (code, diagnostics) = project_build(&pending_files(TWICE_BUILD, PENDING_USER), Seed(0));
    assert_eq!((code, diagnostics.len()), (1, 1), "a second add of one path is one error: {diagnostics:?}");
    let spans = diagnostics[0]["spans"].as_array().expect("a diagnostic carries its spans");
    let build_lines: BTreeSet<u64> = spans
        .iter()
        .filter(|span| span["file"] == "/project/build.nl")
        .map(|span| span["line"].as_u64().expect("a span has its line"))
        .collect();
    let adds = BTreeSet::from([
        line_of(TWICE_BUILD.as_bytes(), "(\"answer\", answer)"),
        line_of(TWICE_BUILD.as_bytes(), "(\"answer\", other_answer)"),
    ]);
    assert_eq!(build_lines, adds, "the error names the add at each message: {spans:?}");
    let text = message(&diagnostics[0]);
    assert!(
        text.contains("src/main.nl") && text.contains("src/late.nl"),
        "it names both messages, main.nl's and late.nl's `.file`: {text}"
    );
}

#[test]
fn r260_pending_import_no_handler_adds_is_the_missing_import_error() {
    let user_missing = PENDING_USER.replace("generated/bindings", "generated/missing");
    let (code, diagnostics) = project_build(&pending_files(GENERATED_BUILD, &user_missing), Seed(0));
    assert_eq!((code, diagnostics.len()), (1, 1), "the import no round added is one error: {diagnostics:?}");
    let line = line_of(user_missing.as_bytes(), "\"generated/missing\"");
    assert_eq!(primary_place(&diagnostics[0]), ("/project/src/user.nl".to_owned(), line), "at the import");
    assert!(message(&diagnostics[0]).contains("generated/missing"), "it names the path: {diagnostics:?}");
}

/// Grants at `.checked`, after the first `build.messages` call froze the options and grants.
const FROZEN_BUILD: &str = r#"scope build;

const build := scope "std/build";

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = "game", root = "src/main.nl" });
    for message in build.messages(builder, game) {
        switch message {
            case .checked: {
                build.grant(builder, "src", .{});
            };
            case _: {};
        }
    }
};
"#;

#[test]
fn r260_options_and_grants_freeze_at_the_first_messages_call() {
    let (code, diagnostics) = project_build(&order_files(FROZEN_BUILD), Seed(0));
    assert_eq!((code, diagnostics.len()), (1, 1), "a grant inside the loop is one error: {diagnostics:?}");
    let line = line_of(FROZEN_BUILD.as_bytes(), "build.grant(");
    assert_eq!(primary_place(&diagnostics[0]), ("/project/build.nl".to_owned(), line), "at the late grant");
}

/// Copies the executable over a source file of the build at `.linked`.
const SOURCE_WRITE_BUILD: &str = r#"scope build;

const build := scope "std/build";

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = "game", root = "src/main.nl" });
    for message in build.messages(builder, game) {
        switch message {
            case .linked(artifact): {
                build.copy_file(builder, artifact.path, "src/shapes.nl");
            };
            case _: {};
        }
    }
};
"#;

#[test]
fn r260_a_request_may_not_write_a_file_the_build_reads() {
    let platform = Platform::real();
    let root = real_project(&platform, "r260_source_write", &order_files(SOURCE_WRITE_BUILD));
    let (code, diagnostics) = nya_json(&platform, &["build", root.to_str().expect("the path is UTF-8")]);
    assert_eq!((code, diagnostics.len()), (1, 1), "a request writing a source is one error: {diagnostics:?}");
    assert!(message(&diagnostics[0]).contains("src/shapes.nl"), "it names the file: {diagnostics:?}");
    let shapes = platform.files.read(&root.join("src").join("shapes.nl")).expect("shapes.nl reads");
    assert_eq!(shapes, ORDER_SHAPES.as_bytes(), "the source is left as written");
}

// ------------------------------------------------------------------------------------------- R-260, message order

/// Two errors on one line of `main.nl`, one on another, and one in `shapes.nl`, the file walked after it.
const DIAGNOSED_MAIN: &str = r#"scope main;

const shapes := scope "src/shapes";

const main := fn() {
    let size := shapes.area(2, 3) + first_missing;
};

const other := fn() -> u32 {
    return second_missing + third_missing;
};
"#;

const DIAGNOSED_SHAPES: &str = r#"scope shapes;

pub const area := fn(width: u32, height: u32) -> u32 {
    return width * height * area_missing;
};
"#;

/// Logs each `.diagnostic` message's text and reports the log at `.checked`.
const DIAGNOSTIC_BUILD: &str = r#"scope build;

const build := scope "std/build";
const meta := scope "std/meta";

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = "game", root = "src/main.nl" });
    let wanted: build.Subscription = .{ kinds = .{ .file, .diagnostic, .checked } };
    let mut log: String = "order:";
    let mut last_file: ?meta.Span = .none;
    for message in build.messages(builder, game, wanted) {
        switch message {
            case .file(file): {
                last_file = .some(file.span);
            };
            case .diagnostic(diagnostic): {
                log = f"{log}{diagnostic.message};";
            };
            case .checked: {
                if let .some(span) := last_file {
                    build.report(builder, meta.Diagnostic.error(span, log));
                }
            };
            case _: {};
        }
    }
};
"#;

#[test]
fn r260_diagnostic_messages_arrive_by_file_line_and_column() {
    let files = [("build.nl", DIAGNOSTIC_BUILD), ("src/main.nl", DIAGNOSED_MAIN), ("src/shapes.nl", DIAGNOSED_SHAPES)];
    let (code, diagnostics) = project_build(&files, Seed(0));
    assert_eq!((code, diagnostics.len()), (1, 5), "four checking errors and the log: {diagnostics:?}");
    let (logs, checked): (Vec<&Value>, Vec<&Value>) =
        diagnostics.iter().partition(|diagnostic| message(diagnostic).starts_with("order:"));
    assert_eq!(logs.len(), 1, "one log: {diagnostics:?}");
    let file_order = ["/project/src/main.nl", "/project/src/shapes.nl"];
    let mut placed: Vec<(usize, u64, u64, &str)> = checked
        .iter()
        .map(|diagnostic| {
            let span = primary_span(diagnostic);
            let file = span["file"].as_str().expect("a span names its file");
            let index = file_order.iter().position(|path| *path == file).expect("an error in a project file");
            let line = span["line"].as_u64().expect("a span has its line");
            (index, line, span["column"].as_u64().expect("a span has its column"), message(diagnostic))
        })
        .collect();
    placed.sort_unstable();
    let lines: Vec<(usize, u64)> = placed.iter().map(|&(file, line, _, _)| (file, line)).collect();
    let main_line = line_of(DIAGNOSED_MAIN.as_bytes(), "first_missing");
    let other_line = line_of(DIAGNOSED_MAIN.as_bytes(), "second_missing");
    let shapes_line = line_of(DIAGNOSED_SHAPES.as_bytes(), "area_missing");
    assert_eq!(lines, [(0, main_line), (0, other_line), (0, other_line), (1, shapes_line)], "{placed:?}");
    let expected: String = placed.iter().map(|&(_, _, _, text)| format!("{text};")).collect();
    assert_eq!(message(logs[0]), format!("order:{expected}"), "by file, line and column");
}

/// Two users of one generic function and of one generic struct, each instantiating both at another type.
const INSTANCES_MAIN: &str = r#"scope main;

const pair_probe := fn(value: $T) -> T {
    return value;
};

const Boxed := struct(T: type) {
    value: T;
};

const first_probe := fn() -> u32 {
    let count: u32 = 3;
    let boxed: Boxed(u32) = .{ value = count };
    return pair_probe(boxed.value);
};

const second_probe := fn() -> u8 {
    let small: u8 = 4;
    let boxed: Boxed(u8) = .{ value = small };
    return pair_probe(boxed.value);
};

const main := fn() {
    let total := first_probe() + u32.(second_probe());
};
"#;

/// Logs the stable symbol of each declaration named `pair_probe` or `Boxed`, the generic's and its instances', and
/// reports the log at `.checked`.
const INSTANCES_BUILD: &str = r#"scope build;

const build := scope "std/build";
const meta := scope "std/meta";

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = "game", root = "src/main.nl" });
    let wanted: build.Subscription = .{ kinds = .{ .file, .declaration, .checked } };
    let mut log: String = "";
    let mut last_file: ?meta.Span = .none;
    for message in build.messages(builder, game, wanted) {
        switch message {
            case .file(file): {
                last_file = .some(file.span);
            };
            case .declaration(declaration): {
                if declaration.name == "pair_probe" or declaration.name == "Boxed" {
                    log = f"{log}{declaration.symbol};";
                }
            };
            case .checked: {
                if let .some(span) := last_file {
                    build.report(builder, meta.Diagnostic.error(span, log));
                }
            };
            case _: {};
        }
    }
};
"#;

/// The logged stable symbols of `main_source`'s build.
fn instance_log(main_source: &str) -> Vec<String> {
    let (code, diagnostics) = project_build(&[("build.nl", INSTANCES_BUILD), ("src/main.nl", main_source)], Seed(0));
    let log = reported_log(code, &diagnostics);
    log.split_terminator(';').map(str::to_owned).collect()
}

#[test]
fn r260_generic_instances_and_constructed_types_arrive_after_the_files_by_stable_symbol() {
    let first_user = "const first_probe := fn() -> u32 {\n    let count: u32 = 3;\n    let boxed: Boxed(u32) = .{ value = count };\n    return pair_probe(boxed.value);\n};\n\n";
    let first_below = INSTANCES_MAIN.replacen(first_user, "", 1).replacen(
        "const main := fn()",
        &format!("{first_user}const main := fn()"),
        1,
    );
    assert_ne!(first_below, INSTANCES_MAIN, "the users swap places");
    let written = instance_log(INSTANCES_MAIN);
    let swapped = instance_log(&first_below);
    assert_eq!(written[2..], swapped[2..], "the instances' order is never the order of their uses");
    for (log, why) in [(written, "as written"), (swapped, "users swapped")] {
        assert_eq!(
            log.len(),
            6,
            "the two generics in source order, then two constructed types and two instances: {log:?}"
        );
        assert!(log[0].starts_with("src.main.pair_probe("), "the generic function first, {why}: {log:?}");
        assert!(log[1].starts_with("src.main.Boxed"), "the generic struct second, {why}: {log:?}");
        let instances = &log[2..];
        let mut by_symbol = instances.to_vec();
        by_symbol.sort_unstable();
        assert_eq!(instances, by_symbol, "instances and constructed types by stable symbol, {why}: {log:?}");
        let kinds: Vec<bool> = instances.iter().map(|symbol| symbol.starts_with("src.main.Boxed")).collect();
        assert_eq!(kinds, [true, true, false, false], "`Boxed` sorts before `pair_probe`, {why}: {log:?}");
        assert!(instances[2].starts_with("src.main.pair_probe(u32) -> u32"), "the u32 instance: {log:?}");
        assert!(instances[3].starts_with("src.main.pair_probe(u8) -> u8"), "the u8 instance: {log:?}");
    }
}

/// Adds `generated/early` at `main.nl`'s `.file` message, before `.checked`, and logs files, the generated
/// declarations and `.checked`.
const EARLY_BUILD: &str = r#"scope build;

const build := scope "std/build";
const meta := scope "std/meta";
const text := scope "std/text";

/// The generated scope's one function.
const answer := fn() -> u32 {
    return 42;
};

/// The log entry of a project file, empty for any other.
const file_entry := fn(path: String) -> String {
    if text.ends_with(path, "src/main.nl") {
        return "file main;";
    }
    if text.ends_with(path, "src/shapes.nl") {
        return "file shapes;";
    }
    if text.ends_with(path, "src/units.nl") {
        return "file units;";
    }
    if text.ends_with(path, "src/probe.nl") {
        return "file probe;";
    }
    return "";
};

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = "game", root = "src/main.nl" });
    let wanted: build.Subscription = .{ kinds = .{ .file, .declaration, .checked } };
    let mut log: String = "";
    let mut last_file: ?meta.Span = .none;
    for message in build.messages(builder, game, wanted) {
        switch message {
            case .file(file): {
                log = f"{log}{file_entry(file.path)}";
                last_file = .some(file.span);
                if text.ends_with(file.path, "src/main.nl") {
                    build.add_scope(builder, "generated/early", meta.scope_make(.{ ("early_generated", answer) }));
                }
            };
            case .declaration(declaration): {
                if text.ends_with(declaration.name, "_generated") {
                    log = f"{log}declaration {declaration.name};";
                }
            };
            case .checked: {
                log = f"{log}checked;";
                if let .some(span) := last_file {
                    build.report(builder, meta.Diagnostic.error(span, log));
                }
            };
            case _: {};
        }
    }
};
"#;

#[test]
fn r260_scope_added_before_checked_arrives_right_after_the_message_that_added_it() {
    let (code, diagnostics) = project_build(&order_files(EARLY_BUILD), Seed(0));
    assert_eq!(
        reported_log(code, &diagnostics),
        "file main;declaration early_generated;file shapes;file units;file probe;checked;",
        "the scope's declarations follow main.nl's .file, and .checked waits for them"
    );
}

/// Adds `generated/first` at the first `.checked` and `generated/second` at the second, logs the generated
/// declarations and each `.checked`, and reports the log at every later `.checked`.
const ROUNDS_BUILD: &str = r#"scope build;

const build := scope "std/build";
const meta := scope "std/meta";
const text := scope "std/text";

/// The generated scope's one function.
const answer := fn() -> u32 {
    return 42;
};

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = "game", root = "src/main.nl", round_limit = 4 });
    let wanted: build.Subscription = .{ kinds = .{ .file, .declaration, .checked } };
    let mut log: String = "";
    let mut checked_count: u32 = 0;
    let mut last_file: ?meta.Span = .none;
    for message in build.messages(builder, game, wanted) {
        switch message {
            case .file(file): {
                last_file = .some(file.span);
            };
            case .declaration(declaration): {
                if text.ends_with(declaration.name, "_generated") {
                    log = f"{log}declaration {declaration.name};";
                }
            };
            case .checked: {
                log = f"{log}checked;";
                checked_count += 1;
                if checked_count == 1 {
                    build.add_scope(builder, "generated/first", meta.scope_make(.{ ("first_generated", answer) }));
                }
                if checked_count == 2 {
                    build.add_scope(builder, "generated/second", meta.scope_make(.{ ("second_generated", answer) }));
                }
                if checked_count >= 3 {
                    if let .some(span) := last_file {
                        build.report(builder, meta.Diagnostic.error(span, log));
                    }
                }
            };
            case _: {};
        }
    }
};
"#;

#[test]
fn r260_scope_added_at_checked_starts_a_round_and_rounds_end_when_one_adds_none() {
    log_under_every_schedule(
        &order_files(ROUNDS_BUILD),
        "checked;declaration first_generated;checked;declaration second_generated;checked;",
        "each added scope's round: its declarations, then a new .checked, and no round after one that adds none",
    );
}

/// Warns at `main.nl`'s `.file`, fails at `.checked`, and reports at `.linked` and at `.complete` with its success and
/// the counts.
const OUTCOME_BUILD: &str = r#"scope build;

const build := scope "std/build";
const meta := scope "std/meta";
const text := scope "std/text";

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = "game", root = "src/main.nl" });
    let mut last_file: ?meta.Span = .none;
    for message in build.messages(builder, game) {
        switch message {
            case .file(file): {
                last_file = .some(file.span);
                if text.ends_with(file.path, "src/main.nl") {
                    build.report(builder, meta.Diagnostic.warning(file.span, "first file"));
                }
            };
            case .checked: {
                if let .some(span) := last_file {
                    build.report(builder, meta.Diagnostic.error(span, "checked"));
                }
            };
            case .linked(artifact): {
                if let .some(span) := last_file {
                    build.report(builder, meta.Diagnostic.error(span, "linked"));
                }
            };
            case .complete(outcome): {
                let mut state: String = "failure";
                if outcome.success {
                    state = "success";
                }
                if let .some(span) := last_file {
                    let counts := f"complete {state} {outcome.errors} errors {outcome.warnings} warnings";
                    build.report(builder, meta.Diagnostic.error(span, counts));
                }
            };
            case _: {};
        }
    }
};
"#;

#[test]
fn r260_linked_only_without_an_earlier_error_and_complete_last_with_the_counts() {
    let (code, diagnostics) = project_build(&order_files(OUTCOME_BUILD), Seed(0));
    assert_eq!(code, 1, "the error at .checked fails the build: {diagnostics:?}");
    let mut reported: Vec<(&str, &str)> = diagnostics
        .iter()
        .map(|diagnostic| (diagnostic["severity"].as_str().expect("a severity"), message(diagnostic)))
        .collect();
    reported.sort_unstable();
    assert_eq!(
        reported,
        [("error", "checked"), ("error", "complete failure 1 errors 1 warnings"), ("warning", "first file")],
        "no .linked after an error, and .complete fails counting one error and one warning"
    );
}

// --------------------------------------------------------------------------------------- R-260, pending and stale

#[test]
fn r260_scope_added_only_at_its_importer_s_message_is_the_missing_import_error() {
    let own_message = GENERATED_BUILD.replace("\"src/late.nl\"", "\"src/user.nl\"");
    assert_ne!(own_message, GENERATED_BUILD, "the add waits for user.nl's .file");
    let (code, diagnostics) = project_build(&pending_files(&own_message, PENDING_USER), Seed(0));
    assert_eq!((code, diagnostics.len()), (1, 1), "the pending cycle is one error, never a hang: {diagnostics:?}");
    let line = line_of(PENDING_USER.as_bytes(), "\"generated/bindings\"");
    assert_eq!(primary_place(&diagnostics[0]), ("/project/src/user.nl".to_owned(), line), "at the import");
    assert!(message(&diagnostics[0]).contains("generated/bindings"), "it names the path: {diagnostics:?}");
}

/// Reads `meta.tagged(probe.Probe)` in the first round, adds a plain scope at its `.checked` and, at the second
/// `.checked`, a scope holding a declaration tagged `probe.Probe`.
const STALE_BUILD: &str = r#"scope build;

const build := scope "std/build";
const meta := scope "std/meta";
const probe := scope "src/probe";

/// The plain generated scope's one function.
const answer := fn() -> u32 {
    return 42;
};

/// A scope holding a declaration tagged `probe.Probe`.
const tagged_scope := scope {
    #probe.Probe.{ label = "late" }
    pub const late := fn() -> u32 {
        return 2;
    };
};

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = "game", root = "src/main.nl", round_limit = 4 });
    let wanted: build.Subscription = .{ kinds = .{ .checked } };
    let mut checked_count: u32 = 0;
    let mut probe_count: u64 = 0;
    for message in build.messages(builder, game, wanted) {
        switch message {
            case .checked: {
                checked_count += 1;
                if checked_count == 1 {
                    probe_count = meta.tagged(probe.Probe).count;
                    build.add_scope(builder, "generated/plain", meta.scope_make(.{ ("answer", answer) }));
                }
                if checked_count == 2 {
                    build.add_scope(builder, "generated/late", tagged_scope);
                }
            };
            case _: {};
        }
    }
};
"#;

#[test]
fn r260_a_tagged_set_read_in_an_earlier_round_is_never_stale() {
    let (code, diagnostics) = project_build(&order_files(STALE_BUILD), Seed(0));
    assert_eq!((code, diagnostics.len()), (1, 1), "the stale tagged set is one error: {diagnostics:?}");
    let text = message(&diagnostics[0]);
    assert!(text.contains("Probe") && text.contains("generated/late"), "it names the tag and the scope: {text}");
    let spans = diagnostics[0]["spans"].as_array().expect("a diagnostic carries its spans");
    let reader = line_of(STALE_BUILD.as_bytes(), "meta.tagged(");
    let at_reader =
        spans.iter().any(|span| span["file"] == "/project/build.nl" && span["line"].as_u64() == Some(reader));
    assert!(at_reader, "it names the reader, build.nl line {reader}: {spans:?}");
    let files = order_files(STALE_BUILD);
    let served = lsp_session(&files, Vec::new());
    assert_eq!(served.results, build_results(&files), "nya lsp gives the stale tagged-set error as nya build does");
}

// ---------------------------------------------------------------------------------- R-260, requests and journal

const EMBED_MAIN: &str = r#"scope main;

const file := scope "std/file";

const TABLE := file.embed("table.nc");

const main := fn() {
    let count := TABLE.count;
};
"#;

const EMBED_TABLE: &str = "1, 2, 3\n";

/// Copies the executable over the file `main.nl` embeds at `.linked`.
const EMBED_WRITE_BUILD: &str = r#"scope build;

const build := scope "std/build";

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = "game", root = "src/main.nl" });
    for message in build.messages(builder, game) {
        switch message {
            case .linked(artifact): {
                build.copy_file(builder, artifact.path, "src/table.nc");
            };
            case _: {};
        }
    }
};
"#;

#[test]
fn r260_a_request_may_not_write_a_file_the_build_embeds() {
    let platform = Platform::real();
    let files = [("build.nl", EMBED_WRITE_BUILD), ("src/main.nl", EMBED_MAIN), ("src/table.nc", EMBED_TABLE)];
    let root = real_project(&platform, "r260_embed_write", &files);
    let (code, diagnostics) = nya_json(&platform, &["build", root.to_str().expect("the path is UTF-8")]);
    assert_eq!((code, diagnostics.len()), (1, 1), "a request writing an embedded file is one error: {diagnostics:?}");
    assert!(message(&diagnostics[0]).contains("src/table.nc"), "it names the file: {diagnostics:?}");
    let table = platform.files.read(&root.join("src").join("table.nc")).expect("table.nc reads");
    assert_eq!(table, EMBED_TABLE.as_bytes(), "the embedded file is left as written");
}

/// At `.checked`, before `nya` writes the executable, asks for a copy of it, then stages two sources over one path and
/// copies the staged file: each request runs after `main` returns, in the order it was made.
const REQUESTS_BUILD: &str = r#"scope build;

const build := scope "std/build";

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = "game", root = "src/main.nl" });
    for message in build.messages(builder, game) {
        switch message {
            case .checked: {
                build.copy_file(builder, "out/bin/game", "dist/early");
                build.copy_file(builder, "src/units.nl", "dist/staged");
                build.copy_file(builder, "src/probe.nl", "dist/staged");
                build.copy_file(builder, "dist/staged", "dist/final");
            };
            case _: {};
        }
    }
};
"#;

#[test]
fn r260_builder_requests_are_carried_out_after_main_returns_in_order() {
    let platform = Platform::real();
    let root = real_project(&platform, "r260_requests", &order_files(REQUESTS_BUILD));
    let (code, diagnostics) = nya_json(&platform, &["build", root.to_str().expect("the path is UTF-8")]);
    assert_eq!((code, diagnostics.len()), (0, 0), "the build succeeds: {diagnostics:?}");
    let read = |path: &str| platform.files.read(&root.join(path)).unwrap_or_else(|error| panic!("{path}: {error}"));
    assert_eq!(read("dist/early"), read("out/bin/game"), "the copy asked for at .checked ran after the link");
    assert_eq!(read("dist/staged"), PROBE.as_bytes(), "the second copy over dist/staged ran after the first");
    assert_eq!(read("dist/final"), PROBE.as_bytes(), "the last copy ran last");
}

/// Adds a scope at `src/shapes`, a path a source file holds, at `main.nl`'s `.file` message.
const EXISTING_BUILD: &str = r#"scope build;

const build := scope "std/build";
const meta := scope "std/meta";
const text := scope "std/text";

/// The added scope's one function.
const area := fn(width: u32, height: u32) -> u32 {
    return 0;
};

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = "game", root = "src/main.nl", round_limit = 4 });
    for message in build.messages(builder, game) {
        switch message {
            case .file(file): {
                if text.ends_with(file.path, "src/main.nl") {
                    build.add_scope(builder, "src/shapes", meta.scope_make(.{ ("area", area) }));
                }
            };
            case _: {};
        }
    }
};
"#;

#[test]
fn r260_a_handler_adds_no_declaration_to_an_existing_scope() {
    let (code, diagnostics) = project_build(&order_files(EXISTING_BUILD), Seed(0));
    assert_eq!((code, diagnostics.len()), (1, 1), "an add at a source's path is one error: {diagnostics:?}");
    let line = line_of(EXISTING_BUILD.as_bytes(), "build.add_scope(");
    assert_eq!(primary_place(&diagnostics[0]), ("/project/build.nl".to_owned(), line), "at the add: {diagnostics:?}");
    assert!(message(&diagnostics[0]).contains("src/shapes"), "it names the path: {diagnostics:?}");
}

const INTERFACE_MAIN: &str = r#"scope main;

const physics := scope "src/physics";

const advance := fn(body: *mut physics.Body) {
    physics.step(body, 0.5);
};

const main := fn() {};
"#;

const INTERFACE_NI: &str = r#"scope physics;

pub const Body := struct {
    position: f32[3];
};

@c_import(.{ library = "physics", symbol = "physics_step" })
pub const step: fn(body: *mut Body, seconds: f32);
"#;

#[test]
fn r260_file_messages_arrive_for_ni_files() {
    let files = [
        (
            "build.nl",
            ORDER_BUILD
                .replace("text.ends_with(path, \"src/probe.nl\")", "text.ends_with(path, \"src/physics.ni\")")
                .replace("\"file probe;\"", "\"file physics;\""),
        ),
        ("src/main.nl", INTERFACE_MAIN.to_owned()),
        ("src/physics.ni", INTERFACE_NI.to_owned()),
        ("src/probe.nl", PROBE.to_owned()),
    ];
    let files: Vec<(&str, &str)> = files.iter().map(|(path, text)| (*path, text.as_str())).collect();
    assert!(files[0].1.contains("src/physics.ni"), "the loop logs physics.ni");
    let (code, diagnostics) = project_build(&files, Seed(0));
    assert_eq!(
        reported_log(code, &diagnostics),
        "file main;file physics;checked;",
        "the .ni's .file follows main.nl's"
    );
}

// ----------------------------------------------------------------------------------- R-260, the language server

/// A diagnostic's file, line from 1 and message, in `nya build`'s terms.
type Placed = (String, u64, String);

/// What a `nya lsp` session over a project left: every diagnostic its last publish per file holds, sorted, and how
/// often the build loop's query, `build_loop`, executed.
struct Served {
    results: Vec<Placed>,
    loop_runs: usize,
}

/// `didOpen` of `path` under the project with `text`.
fn opened(path: &str, text: &str) -> Message {
    let uri = format!("file://{PROJECT}/{path}");
    let params = json!({ "textDocument": { "uri": uri, "languageId": "nya", "version": 1, "text": text } });
    Message::Notification(Notification { method: "textDocument/didOpen".to_owned(), params })
}

/// `didChange` of `path` to the whole of `text`, at `version`.
fn changed(path: &str, version: i32, text: &str) -> Message {
    let uri = format!("file://{PROJECT}/{path}");
    let params = json!({ "textDocument": { "uri": uri, "version": version }, "contentChanges": [{ "text": text }] });
    Message::Notification(Notification { method: "textDocument/didChange".to_owned(), params })
}

/// `didSave` of `path`.
fn saved(path: &str) -> Message {
    let params = json!({ "textDocument": { "uri": format!("file://{PROJECT}/{path}") } });
    Message::Notification(Notification { method: "textDocument/didSave".to_owned(), params })
}

/// Runs `nya lsp` over `files` with the trace on: initialize, `build.nl` opened and saved, then `edits`, then
/// shutdown and exit.
fn lsp_session(files: &[(&str, &str)], edits: Vec<Message>) -> Served {
    let platform = platform_with_std(Seed(0));
    files_write(&platform, Path::new(PROJECT), files);
    let build_source = files.iter().find(|(path, _)| *path == "build.nl").expect("the fixture has build.nl").1;
    let request = |id: i32, method: &str, params: Value| {
        Message::Request(Request { id: id.into(), method: method.to_owned(), params })
    };
    let notification =
        |method: &str, params: Value| Message::Notification(Notification { method: method.to_owned(), params });
    let mut script = vec![
        request(0, "initialize", json!({ "processId": null, "rootUri": "file:///project", "capabilities": {} })),
        notification("initialized", json!({})),
        opened("build.nl", build_source),
        saved("build.nl"),
    ];
    script.extend(edits);
    script.extend([request(1, "shutdown", Value::Null), notification("exit", Value::Null)]);
    let (server, client) = Connection::memory();
    for message in script {
        client.sender.send(message).expect("the server's end is open while the script is queued");
    }
    let Connection { sender, receiver } = client;
    drop(sender);
    let trace = session_begin(SessionOptions {
        clock: Arc::new(SimulatedClock::new()),
        fault_probe: None,
        log_level: Level::Error,
    });
    let exit_code = cli::language_server(server, &platform);
    crash_absent_assert(&platform);
    assert_eq!(exit_code, 0, "the server exits 0 after shutdown and exit");
    let trace: Value = serde_json::from_str(&trace.end().chrome_json("build", Seed(0))).expect("the trace is JSON");
    let events = trace["traceEvents"].as_array().expect("the trace has its events");
    let loop_runs = events.iter().filter(|event| event["ph"] == "B" && event["name"] == "build_loop").count();
    let mut published: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for message in receiver.try_iter() {
        if let Message::Notification(notification) = message
            && notification.method == "textDocument/publishDiagnostics"
        {
            let uri = notification.params["uri"].as_str().expect("a publish names its URI").to_owned();
            let diagnostics = notification.params["diagnostics"].as_array().expect("diagnostics").clone();
            published.insert(uri, diagnostics);
        }
    }
    let mut results: Vec<Placed> = published
        .iter()
        .flat_map(|(uri, diagnostics)| {
            let file = uri.strip_prefix("file://").expect("a file URI").to_owned();
            diagnostics.iter().map(move |diagnostic| {
                let line = diagnostic["range"]["start"]["line"].as_u64().expect("a range's line") + 1;
                (file.clone(), line, diagnostic["message"].as_str().expect("a message").to_owned())
            })
        })
        .collect();
    results.sort_unstable();
    Served { results, loop_runs }
}

/// Every diagnostic `nya build` gives for `files`.
fn build_results(files: &[(&str, &str)]) -> Vec<Placed> {
    let (_, diagnostics) = project_build(files, Seed(0));
    placed(&diagnostics)
}

/// Each of `diagnostics` as its file, line and message, sorted.
fn placed(diagnostics: &[Value]) -> Vec<Placed> {
    let mut results: Vec<Placed> = diagnostics
        .iter()
        .map(|diagnostic| {
            let (file, line) = primary_place(diagnostic);
            (file, line, message(diagnostic).to_owned())
        })
        .collect();
    results.sort_unstable();
    results
}

#[test]
fn r260_journal_reproduces_the_generated_scope_without_rerunning_the_loop() {
    let user = PENDING_USER.replace("return bindings.answer();", "return bindings.answer() + 1;");
    let edited = user.replace("+ 1;", "+ 2;");
    let files = pending_files(PENDING_BUILD, &user);
    let served = lsp_session(
        &files,
        vec![opened("src/user.nl", &user), changed("src/user.nl", 2, &edited), saved("src/user.nl")],
    );
    assert_eq!(served.loop_runs, 1, "the body edit the loop never read leaves its journal as it was: no second run");
    assert_eq!(served.results, build_results(&files), "the journal's scope still serves user.nl's import, and its log");
}

#[test]
fn r260_language_server_shows_the_last_journal_s_diagnostics_between_saves() {
    let files = order_files(ORDER_BUILD);
    let relabelled = ORDER_MAIN.replace("main.zeta", "main.omega");
    let served = lsp_session(&files, vec![opened("src/main.nl", ORDER_MAIN), changed("src/main.nl", 2, &relabelled)]);
    assert_eq!(served.loop_runs, 1, "the loop ran on build.nl's save only, never per keystroke");
    assert_eq!(served.results, build_results(&files), "the last journal's log stands until the next save");
}

/// Counts the messages of the default subscription, reading no file's text.
const QUIET_BUILD: &str = r#"scope build;

const build := scope "std/build";

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = "game", root = "src/main.nl" });
    let mut count: u32 = 0;
    for message in build.messages(builder, game) {
        switch message {
            case .file(_): {
                count += 1;
            };
            case _: {};
        }
    }
};
"#;

/// Counts the `.declaration` messages it subscribed to.
const DECLARATIONS_BUILD: &str = r#"scope build;

const build := scope "std/build";

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = "game", root = "src/main.nl" });
    let wanted: build.Subscription = .{ kinds = .{ .declaration, .checked } };
    let mut count: u32 = 0;
    for message in build.messages(builder, game, wanted) {
        switch message {
            case .declaration(declaration): {
                if declaration.name == "pair_probe" {
                    count += 1;
                }
            };
            case _: {};
        }
    }
};
"#;

const GENERIC_MAIN: &str = r#"scope main;

const pair_probe := fn(value: $T) -> T {
    return value;
};

const main := fn() {
    let wide: u32 = 3;
    let tiny: u8 = 4;
    let same := pair_probe(wide);
};
"#;

#[test]
fn r260_a_loop_never_subscribed_to_declarations_never_reruns_for_them() {
    // The edit swaps one four-letter argument for another, so `main.nl` keeps its length and its lines and every
    // `.file` value, path and span, stays as it was: what changes is the instance, `pair_probe(u8)` for `(u32)`.
    let instanced = GENERIC_MAIN.replace("pair_probe(wide)", "pair_probe(tiny)");
    assert_ne!(instanced, GENERIC_MAIN, "the body edit creates the u8 instance");
    assert_eq!(instanced.len(), GENERIC_MAIN.len(), "the edit keeps main.nl's length");
    let edit =
        || vec![opened("src/main.nl", GENERIC_MAIN), changed("src/main.nl", 2, &instanced), saved("src/main.nl")];
    let quiet = lsp_session(&[("build.nl", QUIET_BUILD), ("src/main.nl", GENERIC_MAIN)], edit());
    let subscribed = lsp_session(&[("build.nl", DECLARATIONS_BUILD), ("src/main.nl", GENERIC_MAIN)], edit());
    assert_eq!((quiet.results.len(), subscribed.results.len()), (0, 0), "both programs check clean");
    assert_eq!(quiet.loop_runs, 1, "the default loop consumed no instance, so the new one reruns nothing");
    assert_eq!(subscribed.loop_runs, 2, "the loop subscribed to declarations reruns for the new instance");
}

/// Logs the project's files and every default message, and reports the log at `.complete`.
const LANGUAGE_SERVER_BUILD: &str = r#"scope build;

const build := scope "std/build";
const meta := scope "std/meta";
const text := scope "std/text";

/// The log entry of a project file, empty for any other.
const file_entry := fn(path: String) -> String {
    if text.ends_with(path, "src/main.nl") {
        return "file main;";
    }
    if text.ends_with(path, "src/shapes.nl") {
        return "file shapes;";
    }
    if text.ends_with(path, "src/units.nl") {
        return "file units;";
    }
    if text.ends_with(path, "src/probe.nl") {
        return "file probe;";
    }
    return "";
};

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = "game", root = "src/main.nl" });
    let mut log: String = "";
    let mut last_file: ?meta.Span = .none;
    for message in build.messages(builder, game) {
        switch message {
            case .file(file): {
                log = f"{log}{file_entry(file.path)}";
                last_file = .some(file.span);
            };
            case .checked: {
                log = f"{log}checked;";
            };
            case .linked(artifact): {
                log = f"{log}linked;";
            };
            case .complete(outcome): {
                if let .some(span) := last_file {
                    build.report(builder, meta.Diagnostic.error(span, f"{log}complete;"));
                }
            };
            case _: {};
        }
    }
};
"#;

#[test]
fn r260_language_server_runs_the_loop_on_save_to_checked_then_complete_never_linked() {
    let served = lsp_session(&order_files(LANGUAGE_SERVER_BUILD), Vec::new());
    let results = served.results;
    let messages: Vec<&str> = results.iter().map(|(_, _, text)| text.as_str()).collect();
    assert_eq!(
        messages,
        ["file main;file shapes;file units;file probe;checked;complete;"],
        "the server's loop reaches the last .checked, then .complete, and never .linked: {results:?}"
    );
}

// ------------------------------------------------------------------------------- R-260, streams and the step budget

const TOOL_MAIN: &str = "scope main;\n\nconst main := fn() {};\n";
const TOOL: &str = "scope tool;\n\nconst main := fn() {};\n";

/// Reads `game`'s whole stream before it asks for `tool`'s, and names a copy of `tool` after both logs.
const STREAMS_BUILD: &str = r#"scope build;

const build := scope "std/build";

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = "game", root = "src/main.nl" });
    let tool := build.add_executable(builder, .{ name = "tool", root = "src/tool.nl" });
    let mut first: String = "";
    for message in build.messages(builder, game) {
        switch message {
            case .checked: {
                first = f"{first}checked_";
            };
            case .linked(artifact): {
                first = f"{first}linked_";
            };
            case .complete(outcome): {
                first = f"{first}complete";
            };
            case _: {};
        }
    }
    let mut second: String = "";
    let mut tool_path: String = "";
    for message in build.messages(builder, tool) {
        switch message {
            case .checked: {
                second = f"{second}checked_";
            };
            case .linked(artifact): {
                second = f"{second}linked_";
                tool_path = artifact.path;
            };
            case .complete(outcome): {
                build.copy_file(builder, tool_path, f"dist/{first}_then_{second}complete");
            };
            case _: {};
        }
    }
};
"#;

#[test]
fn r260_one_executable_s_stream_never_waits_on_another_s() {
    let platform = Platform::real();
    let files = [("build.nl", STREAMS_BUILD), ("src/main.nl", TOOL_MAIN), ("src/tool.nl", TOOL)];
    let root = real_project(&platform, "r260_streams", &files);
    let (code, diagnostics) = nya_json(&platform, &["build", root.to_str().expect("the path is UTF-8")]);
    assert_eq!((code, diagnostics.len()), (0, 0), "both executables build: {diagnostics:?}");
    let copies = platform.files.read_dir(&root.join("dist")).expect("the tool loop's copy request wrote dist/");
    let names: Vec<String> =
        copies.iter().map(|path| path.file_name().expect("a copy has a name").to_string_lossy().into_owned()).collect();
    assert_eq!(
        names,
        ["checked_linked_complete_then_checked_linked_complete"],
        "game's stream ran to .complete while tool's was never read, then tool's ran whole"
    );
    for name in ["game", "tool"] {
        assert!(platform.files.read(&root.join("out").join("bin").join(name)).is_ok(), "out/bin/{name} is written");
    }
}

/// Spins without end in the handler of `.checked`.
const SPIN_BUILD: &str = r#"scope build;

const build := scope "std/build";

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = "game", root = "src/main.nl" });
    let wanted: build.Subscription = .{ kinds = .{ .checked } };
    for message in build.messages(builder, game, wanted) {
        switch message {
            case .checked: {
                let running := true;
                let mut spins: u64 = 0;
                while running limit none {
                    spins = spins +% 1;
                }
            };
            case _: {};
        }
    }
};
"#;

#[test]
fn r260_a_handler_past_the_step_budget_fails_alike_cold_warm_and_replayed() {
    let files = order_files(SPIN_BUILD);
    let platform = platform_with_std(Seed(0));
    files_write(&platform, Path::new(PROJECT), &files);
    let build = || {
        let (code, diagnostics) = nya_json(&platform, &["build", PROJECT, "-compiler_seed", "0"]);
        (code, placed(&diagnostics))
    };
    let cold = build();
    assert_eq!((cold.0, cold.1.len()), (1, 1), "the endless handler is one budget error: {cold:?}");
    assert_eq!(cold.1[0].0, "/project/build.nl", "the error is the handler's: {cold:?}");
    assert_eq!(build(), cold, "the warm build charges the steps the journal recorded and fails at the same point");
    let relabelled = ORDER_MAIN.replace("return 3;", "return 4;");
    let edits = vec![opened("src/main.nl", ORDER_MAIN), changed("src/main.nl", 2, &relabelled), saved("src/main.nl")];
    let served = lsp_session(&files, edits);
    assert_eq!(served.results, cold.1, "nya lsp's loop and its replay after a body edit fail as the build does");
}
const ROOT_BUILD_PATH: &str = "/project/build.nl";
const ROOT_MAIN_PATH: &str = "/project/src/main.nl";
const PACKAGE: &str = "example.com/someone/engine";
/// The package's own `build.nl`, which would report an error at every file were it ever run.
const PACKAGE_BUILD: &str = "scope build;\n\nconst .{ build, meta } := scope \"std\";\n\nconst main := fn(builder: *mut build.Builder) {\n    let engine := build.add_executable(builder, .{ name = \"engine\", root = \"physics.nl\" });\n    for message in build.messages(builder, engine) {\n        switch message {\n            case .file(file): { build.report(builder, meta.Diagnostic.error(file.span, \"the package build.nl ran\")); };\n            case _: {};\n        }\n    }\n};\n";
const PACKAGE_INSTALL: &str = "scope install;\n\nconst .{ build } := scope \"std\";\n\npub const copy_to := fn(builder: *mut build.Builder, target: String) {\n    build.copy_file(builder, \"license.txt\", target);\n};\n";
const PACKAGE_TOOLS: &str = "scope tools;\n\nconst .{ build } := scope \"std\";\n\npub const generate := fn(builder: *mut build.Builder) {\n    build.request_run(builder, .{ \"tools/generate\", \"physics.nl\" });\n};\n";
/// A root `build.nl` whose loop reports one error at `src/main.nl`, so a test sees that it ran.
const ROOT_REPORTING: &str = "scope build;\n\nconst .{ build, meta, text } := scope \"std\";\n\nconst main := fn(builder: *mut build.Builder) {\n    let game := build.add_executable(builder, .{ name = \"game\", root = \"src/main.nl\" });\n    for message in build.messages(builder, game) {\n        switch message {\n            case .file(file): {\n                if text.ends_with(file.path, \"src/main.nl\") {\n                    build.report(builder, meta.Diagnostic.error(file.span, \"the root build.nl ran\"));\n                }\n            };\n            case _: {};\n        }\n    }\n};\n";

/// A file the root and the engine both hold at this path with these bytes, so a copy request's target holds them
/// wherever the request's relative source resolves.
const LICENSE_PATH: &str = "license.txt";
const LICENSE: &str = "the license\n";

/// A root `build.nl` importing the engine's scopes `imports`, each under its own name, and running `body`; it adds no
/// executable, so `nya build` runs the loop and carries out its requests and links nothing.
fn root_build(imports: &[&str], body: &str) -> String {
    let mut source = "scope build;\n\nconst .{ build } := scope \"std\";\n".to_owned();
    for name in imports {
        source.push_str(&format!("const {name} := scope \"example.com/someone/engine@v1.0.0/{name}\";\n"));
    }
    source.push_str(&format!("\nconst main := fn(builder: *mut build.Builder) {{\n    {body}\n}};\n"));
    source
}

/// A project whose `src/main.nl` imports the engine, which ships its own `build.nl`, `install.nl` and `tools.nl`.
fn project_with_engine(build: &str) -> Project {
    let project = project(Seed(0), true);
    let files = [
        ("physics.nl", PHYSICS_FIRST),
        ("build.nl", PACKAGE_BUILD),
        ("install.nl", PACKAGE_INSTALL),
        ("tools.nl", PACKAGE_TOOLS),
        (LICENSE_PATH, LICENSE),
    ];
    let commit = project.remote.commit_add(ENGINE_URL, tree(&files));
    project.remote.tag_set(ENGINE_URL, "v1.0.0", commit);
    write(&project.platform, ROOT_MAIN_PATH, &root_importing("example.com/someone/engine@v1.0.0/physics"));
    write(&project.platform, &format!("{PROJECT_PATH}/{LICENSE_PATH}"), LICENSE);
    write(&project.platform, ROOT_BUILD_PATH, build);
    project
}

/// `nya build /project`: the loop runs and its requests are carried out.
fn build_at(project: &Project) -> (u8, Vec<serde_json::Value>) {
    nya_json(&project.platform, &["build", PROJECT_PATH])
}

/// The programs the build asked to run.
fn asked(project: &Project) -> Vec<PathBuf> {
    project.processes.asked.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

#[test]
fn r307_a_vendored_package_s_build_nl_never_runs_on_its_own() {
    let project = project_with_engine(ROOT_REPORTING);
    let (code, diagnostics) = check_at(&project.platform, PROJECT_PATH);
    assert_eq!((code, diagnostics.len()), (1, 1), "only the root build.nl reports: {diagnostics:?}");
    assert_eq!(message(&diagnostics[0]), "the root build.nl ran", "the root's loop ran: {diagnostics:?}");
    assert_eq!(naming(&diagnostics, &["the package build.nl ran"]).len(), 0, "the package's never did");
}

#[test]
fn r307_a_package_request_writing_outside_out_needs_a_root_grant() {
    let copy = "install.copy_to(builder, \"out/copied/license.txt\");";
    let inside = project_with_engine(&root_build(&["install"], copy));
    let (code, diagnostics) = build_at(&inside);
    assert_eq!((code, diagnostics.len()), (0, 0), "a package may write under out/ ungranted: {diagnostics:?}");
    assert_eq!(read(&inside.platform, "/project/out/copied/license.txt").as_deref(), Some(LICENSE), "written");
    let own = project_with_engine(&root_build(&[], "build.copy_file(builder, \"license.txt\", \"dist/license.txt\");"));
    let (code, diagnostics) = build_at(&own);
    assert_eq!((code, diagnostics.len()), (0, 0), "the root's own write outside out/ needs no grant: {diagnostics:?}");
    assert_eq!(read(&own.platform, "/project/dist/license.txt").as_deref(), Some(LICENSE), "written");
    let outside = project_with_engine(&root_build(&["install"], "install.copy_to(builder, \"dist/license.txt\");"));
    let (code, diagnostics) = build_at(&outside);
    assert_eq!((code, diagnostics.len()), (1, 1), "the package's write outside out/ is one error: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"], "error");
    assert_eq!(naming(&diagnostics, &[PACKAGE, "dist/license.txt"]).len(), 1, "naming the package and the request");
    assert_eq!(read(&outside.platform, "/project/dist/license.txt"), None, "the ungranted write is not carried out");
    let granted = project_with_engine(&root_build(
        &["install"],
        "build.grant_requests(builder, \"example.com/someone/engine\", .{ .write });\n    install.copy_to(builder, \"dist/license.txt\");",
    ));
    let (code, diagnostics) = build_at(&granted);
    assert_eq!((code, diagnostics.len()), (0, 0), "the root's grant lets the write pass: {diagnostics:?}");
    assert_eq!(read(&granted.platform, "/project/dist/license.txt").as_deref(), Some(LICENSE), "and it is written");
}

#[test]
fn r307_a_package_request_to_run_a_process_needs_a_root_grant() {
    let ungranted = project_with_engine(&root_build(&["tools"], "tools.generate(builder);"));
    let (code, diagnostics) = build_at(&ungranted);
    assert_eq!((code, diagnostics.len()), (1, 1), "the package's run request is one error: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"], "error");
    assert_eq!(naming(&diagnostics, &[PACKAGE, "tools/generate"]).len(), 1, "naming the package and the request");
    assert_eq!(asked(&ungranted), Vec::<PathBuf>::new(), "the ungranted request ran nothing");
    let granted = project_with_engine(&root_build(
        &["tools"],
        "build.grant_requests(builder, \"example.com/someone/engine\", .{ .run });\n    tools.generate(builder);",
    ));
    let (code, diagnostics) = build_at(&granted);
    assert_eq!((code, diagnostics.len()), (0, 0), "the root's grant lets the run request pass: {diagnostics:?}");
    let ran = asked(&granted);
    assert_eq!(ran.len(), 1, "the granted request ran one process: {ran:?}");
    assert!(ran[0].ends_with("tools/generate"), "the requested program ran: {ran:?}");
}
