//! The program `crates/fuzz/src/kept.rs` keeps from input to input, held to one loaded for each input alone, and its
//! two kinds of finding.

use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use frontend::loader::Loaded;
use fuzz::checkout::std_sources;
use fuzz::kept::{kept_run, std_run};
use fuzz::targets::supported_run;
use harness::log::Level;
use harness::sim::{Faults, Platform, Seed, panic_message};
use harness::trace::{EventKind, SessionOptions, session_begin};

const INPUT_PATH: &str = "/project/main.nl";

/// Inputs whose imports come, go and come back, with an input no parser reads and a later phase's import between them.
const INPUTS: &[&str] = &[
    "scope main;\n\nconst io := scope \"std/io\";\n\nconst main := fn() {\n    io.println(\"hello\");\n};\n",
    "scope main;\n\nconst main := fn() -> u32 { return 1; };\n",
    "scope main;\n\nconst main := fn() -> u32 { return true; };\n",
    "\u{1}{{{",
    "",
    "scope main;\n\nconst package := scope \"github.com/lsck0/sdl\";\n",
    "scope main;\n\nconst missing := scope \"std/no_such_file\";\n",
    "scope main;\n\nconst parts := scope \"parts\";\nconst wide := fn() -> u32 { return parts.Side.LIMIT; };\n",
    "scope main;\n\nconst io := scope \"std/io\";\n\nconst main := fn() {\n    io.println(\"again\");\n};\n",
];

/// The files the loaded program holds and every diagnostic of the input's own, `None` where the load met a later phase.
fn program_describe(loaded: Option<&Loaded>) -> Option<(Vec<String>, String)> {
    let loaded = loaded?;
    let database = &loaded.database;
    let paths = database.files().iter().map(|&file| database.path(file).display().to_string()).collect();
    let input = database.file(Path::new(INPUT_PATH)).expect("the program holds its input");
    Some((paths, format!("{:?}", loaded.diagnostics(input))))
}

fn panic_text(work: impl FnOnce()) -> Option<String> {
    let payload = catch_unwind(AssertUnwindSafe(work)).err()?;
    Some(panic_message(payload.as_ref()).unwrap_or_default().to_owned())
}

#[test]
fn a_kept_program_answers_as_one_loaded_for_the_input_alone() {
    for (index, input) in INPUTS.iter().enumerate() {
        let kept = kept_run("kept", input.as_bytes(), program_describe);
        let alone: &'static str = format!("alone {index}").leak();
        assert_eq!(kept, kept_run(alone, input.as_bytes(), program_describe), "{input}");
    }
}

/// Checks the input over the kept program of `target`, as the target `check` does.
fn input_check(target: &'static str, input: &[u8]) {
    kept_run(target, input, |loaded| {
        let database = &loaded.expect("the imports of the input load").database;
        let file = database.file(Path::new(INPUT_PATH)).expect("the program holds its input");
        supported_run(|| database.file_check_diagnostics(file));
    });
}

/// How many declarations of files read by their outlines are parsed for the input over the kept program of `target`.
fn declarations_parsed(target: &'static str, input: &[u8]) -> usize {
    let clock = Platform::simulated(Seed(0), Faults::NONE).clock;
    let session = session_begin(SessionOptions { clock, fault_probe: None, log_level: Level::Error });
    input_check(target, input);
    let trace = session.end();
    let begun = trace.events.iter().filter(|event| event.kind == EventKind::SpanBegin);
    begun.filter(|event| trace.name(event) == "statement_parse").count()
}

/// The first input pays for what it alone names of `std/`: what every program reads of it was parsed before.
#[test]
fn the_first_input_after_std_run_parses_few_declarations_of_std() {
    let (_, input) =
        std_sources().find(|(path, _)| *path == Path::new("std/http/rules.nl")).expect("the file is in std/");
    let alone = declarations_parsed("first input", input);
    std_run(|source| input_check("input after std", source));
    let after = declarations_parsed("input after std", input);
    assert!(after * 10 < alone, "{after} declarations after std_run, {alone} without it");
}

#[test]
fn a_fault_of_the_input_is_told_as_its_own() {
    let runs = Cell::new(0);
    let fault = |loaded: Option<&Loaded>| {
        runs.set(runs.get() + 1);
        assert!(loaded.is_none(), "the input's fault");
    };
    let message = panic_text(|| kept_run("input fault", INPUTS[1].as_bytes(), fault));
    assert_eq!(message.as_deref(), Some("the input's fault"));
    assert_eq!(runs.get(), 2, "it ran again over a program of its own");
}

/// The planted fault stands for one of the incremental database: it shows over the kept program alone.
#[test]
fn a_fault_that_needs_the_inputs_before_is_told_as_one_of_the_database() {
    let has_run = Cell::new(false);
    let fault = |_: Option<&Loaded>| assert!(has_run.replace(true), "the kept program's fault");
    let message = panic_text(|| kept_run("state fault", INPUTS[1].as_bytes(), fault)).unwrap_or_default();
    assert!(message.starts_with("the input fails only after the inputs before it"), "{message}");
    assert!(message.contains("the kept program's fault"), "{message}");
    kept_run("state fault", INPUTS[1].as_bytes(), |loaded| assert!(loaded.is_some(), "the next input runs"));
}
