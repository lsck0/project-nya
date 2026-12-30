//! Cycles entered from several real threads, R-198: whichever thread enters a cycle at whichever of its members, each
//! query gives what one thread gives, for every query of the database that has a `cycle_result`. The simulated executor
//! runs one job at a time, so its seeds change where a cycle is entered and never what waits for what.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use frontend::database::{Database, Declaration, Instance, declaration_name, supported};
use frontend::interpret::Code;
use fuzz::checkout::library_path;
use fuzz::generate_body::database_with;
use harness::jobs::{ThreadExecutor, map};
use harness::sim::{FileSystem, RealFileSystem};

const THREADS: usize = 8;
/// How often the threads enter each program, each time a new database whose cycles nothing has met.
const RUNS: usize = 60;

/// A program for each query that a cycle may enter, by the name of the query that its members have in common.
const PROGRAMS: &[(&str, &str)] = &[
    (
        "constant_value",
        "const ZULU: u64 = yankee();\nconst yankee := fn() -> u64 { return ALPHA + 1; };\nconst ALPHA: u64 = ZULU * 2;\n\
         const user := fn() -> u64 { return ALPHA + ZULU; };\n",
    ),
    ("constant_body", "const A := B;\nconst B := C;\nconst C := A;\nconst user := fn() -> u64 { return B; };\n"),
    (
        "declaration_signature and constant_count_value",
        "const Crate := struct { counts: u64[COUNT]; };\nconst COUNT: u64 = count_of(1);\n\
         const count_of := fn(value: u64) -> u64 {\n    if value == 5 { let counts := &held().counts; }\n    \
         return value;\n};\n\
         const held := fn() -> *Crate { return held(); };\n",
    ),
    (
        "declaration_layout",
        "const First := struct { second: Second; };\nconst Second := struct { third: Third; };\n\
         const Third := struct { first: First; };\nconst user := fn(value: *First) -> *Second { return &value.second; };\n",
    ),
    (
        "body_check and function_bytecode",
        "const SIZE: u64 = size_of();\nconst size_of := fn() -> u64 { let held := other(); return held; };\n\
         const other := fn() -> u64 { let sizes: *u64[SIZE] = sizes_of(); return 1; };\n\
         const sizes_of := fn() -> *u64[SIZE] { return sizes_of(); };\n",
    ),
    (
        "declaration_lowers",
        "const pick := fn(value: u64) -> u64 { return value; };\n\
         const pick := fn(value: u64[COUNT]) -> u64 { return 1; };\nconst COUNT: u64 = pick(3);\n\
         const user := fn() -> u64 { return pick(4); };\n",
    ),
    (
        "shape_requirement",
        "const Crate := struct { weight: u64; };\nconst Crate.sum: fn(value: *Self, counts: u64[COUNT]) -> u64;\n\
         const COUNT: u64 = count_of();\n\
         const count_of := fn() -> u64 { let crated := Crate.{ weight = 1 }; return 3; };\n\
         const other := fn() -> u64 { let crated := Crate.{ weight = 1 }; return crated.weight; };\n",
    ),
    (
        "variant_order of a union",
        "const Choice := union { one: u64[COUNT]; two: u64[1]; three: u64; four: u64; };\n\
         const COUNT: u64 = count_of();\nconst count_of := fn() -> u64 {\n    let choice: Choice = .{ three = 1 };\n    \
         switch choice { case .three(value): { return value; }; case _: { return 3; }; }\n};\n\
         const other := fn(choice: Choice) -> u64 {\n    \
         switch choice { case .four(value): { return value; }; case _: { return 0; }; }\n};\n",
    ),
    (
        "variant_order of an enum",
        "const Level := enum u64 { low; middle = MIDDLE; high; };\nconst MIDDLE: u64 = middle_of(.high);\n\
         const middle_of := fn(level: Level) -> u64 {\n    \
         switch level { case .high: { return 4; }; case _: { return 3; }; }\n};\n\
         const other := fn(level: Level) -> u64 {\n    \
         switch level { case .low: { return 1; }; case _: { return 0; }; }\n};\n",
    ),
];

/// The program in a database that no query of the checker has read.
fn database_new(program: &str) -> (Database, Vec<Declaration>) {
    let read = |name: &str| {
        RealFileSystem::new().read(&Path::new("lib").join(library_path(name))).expect("the file of std reads")
    };
    let source = format!("scope main;\n\n{program}\nconst main := fn() {{}};\n");
    let database = database_with(&source, &[("core.nl", &read("core.nl")), ("meta.nl", &read("meta.nl"))]);
    let declarations = database.declarations(database.files()[0]);
    (database, declarations)
}

/// A question to one member of a cycle. The answers are text, since a type's number depends on who asked first.
type Ask = fn(&Database, Declaration) -> String;

const ASKS: &[Ask] = &[
    |database, declaration| {
        let signature = database.declaration_signature(declaration);
        format!("signature {} {:?}", signature.is_cyclic, signature.diagnostics)
    },
    |database, declaration| {
        let body = database.body_check(declaration);
        format!("body {} {:?}", body.is_clean(), body.diagnostics)
    },
    // The signature, the layout and the rows of the body.
    |database, declaration| database.declaration_item(declaration).1,
    |database, declaration| match database.function_bytecode(Instance::of(database, declaration)) {
        Code::Bytecode(bytecode) => {
            let mut text = "bytecode\n".to_owned();
            bytecode.describe_into(&mut text);
            text
        }
        code @ (Code::Constant(_) | Code::Foreign | Code::Broken | Code::Awaits(_) | Code::Unevaluated) => {
            format!("bytecode {code:?}")
        }
    },
    // Only a constant with a type of its own is evaluated.
    |database, declaration| {
        let written = format!("const {}: u64 = ", declaration_name(database, declaration));
        let source = database.text(database.files()[0]);
        if !String::from_utf8_lossy(source.bytes()).contains(&written) {
            return "no value".to_owned();
        }
        format!("value {:?}", database.constant_value(Instance::of(database, declaration)))
    },
    |database, declaration| format!("lowers {}", database.function_input(declaration).is_some()),
    |database, declaration| format!("errors {:?}", database.declaration_diagnostics(declaration)),
];

/// The answer without the numbers of instances, which stand in the order in which they were asked for.
fn numbers_drop(answer: &str) -> String {
    let mut parts = answer.split("Instance(Id(");
    let mut kept = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        kept.push_str("Instance");
        kept.push_str(part.trim_start_matches(|digit: char| digit.is_ascii_hexdigit()).trim_start_matches("))"));
    }
    kept
}

/// What a member answers to each question, asked from the `first` on, in the order of the questions.
fn answers(database: &Database, declaration: Declaration, first: usize) -> Vec<String> {
    let mut answers = vec![String::new(); ASKS.len()];
    for step in 0..ASKS.len() {
        let index = (first + step) % ASKS.len();
        let answer = supported(|| ASKS[index](database, declaration)).unwrap_or_else(|form| format!("{form:?}"));
        answers[index] = numbers_drop(&answer);
    }
    answers
}

/// What every member answers, asked on this thread from the `first` member on, and the check of the file.
fn answers_of_all(database: &Database, declarations: &[Declaration], first: usize) -> Vec<Vec<String>> {
    let mut all = vec![Vec::new(); declarations.len()];
    for step in 0..declarations.len() {
        let index = (first + step) % declarations.len();
        all[index] = answers(database, declarations[index], first + step);
    }
    let root = database.files()[0];
    all.push(vec![format!("{:?}", database.file_check(root))]);
    all
}

/// Each member and each question comes first once: the answers never follow the entry.
#[test]
fn a_cycle_gives_one_answer_wherever_one_thread_enters_it() {
    for (query, program) in PROGRAMS {
        let (database, declarations) = database_new(program);
        let expected = answers_of_all(&database, &declarations, 0);
        assert!(expected.last().is_some_and(|found| found[0].contains("NeedsItself")), "{query}: {expected:?}");
        for first in 1..declarations.len() * ASKS.len() {
            let (database, declarations) = database_new(program);
            let found = answers_of_all(&database, &declarations, first);
            assert_eq!(found, expected, "{query} entered at {first}");
        }
    }
}

#[test]
fn a_cycle_gives_one_answer_when_eight_threads_enter_it() {
    let executor = ThreadExecutor::new(THREADS);
    for (query, program) in PROGRAMS {
        let (database, declarations) = database_new(program);
        let expected = answers_of_all(&database, &declarations, 0);
        for run in 0..RUNS {
            let (database, declarations) = database_new(program);
            let waiting = Arc::new(AtomicUsize::new(0));
            let entries: Vec<(usize, Database)> = (0..THREADS).map(|turn| (turn, database.clone())).collect();
            let members = Arc::new(declarations.clone());
            let enter = move |(turn, database): (usize, Database)| {
                // Every thread is awake before one asks: the queries are over in less time than it takes to wake one.
                waiting.fetch_add(1, Ordering::AcqRel);
                while waiting.load(Ordering::Acquire) < THREADS {
                    std::thread::yield_now();
                }
                let member = (turn + run) % members.len();
                (member, answers(&database, members[member], run / members.len() + turn % 2))
            };
            for entered in map(&executor, entries, Arc::new(enter)) {
                let (member, found) = entered.unwrap_or_else(|record| panic!("{query}, run {run}: {record:?}"));
                assert_eq!(found, expected[member], "{query}, run {run}, to the thread that entered at {member}");
            }
            assert_eq!(answers_of_all(&database, &declarations, 0), expected, "{query}, run {run}, once all ended");
        }
    }
}
