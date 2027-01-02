//! The fields of a context, R-200: their defaults, `with` over one, and what `nya check` lists of them.

use std::path::Path;
use std::sync::Arc;

use harness::sim::{Platform, Seed, SimulatedConsole};

use super::super::check::{SOURCE_PATH, check_run, platform_with_std, primary_positions};

#[test]
fn r200_a_tagged_context_field_starts_from_its_defaults_and_with_replaces_it_in_place_for_its_block() {
    let source = b"scope main;

const io := scope \"std/io\";

#context.Field.{ name = \"counters\" }
const Counters := struct {
    frames: u64 = 5;
};

const tick := fn() {
    context.counters.frames += 1;
};

const report := fn() {
    io.println(f\"{context.counters.frames}\");
};

const each := fn(visit: fn(item: u64)) {
    visit(100);
};

const main := fn() {
    tick();
    tick();
    report();
    let stored := context;
    let offset: u64 = 1;
    with context.counters = .{ frames = 40 } {
        report();
        each(fn[offset](item) { io.println(f\"{context.counters.frames + item + offset}\"); });
        io.println(f\"{stored.counters.frames}\");
    }
    report();
};
";
    let outcome = crate::run_source("r200_context_field", source, &[]);
    assert_eq!((outcome.code, outcome.stdout.as_str()), (0, "7\n40\n141\n40\n7\n"), "{:?}", outcome.errors());
}

#[test]
fn r200_check_context_lists_the_context_fields_each_function_and_its_callees_reach() {
    let source = b"scope main;

const io := scope \"std/io\";

#context.Field.{ name = \"counters\" }
const Counters := struct {
    frames: u64 = 5;
};

const tick := fn() {
    context.counters.frames += 1;
};

const report := fn() {
    io.println(f\"{context.counters.frames}\");
};

const quiet := fn(value: u64) -> u64 {
    return value + 1;
};

const main := fn() {
    tick();
    report();
    _ = quiet(1);
};
";
    let platform = platform_with_std(Seed(0));
    platform.files.write(Path::new(SOURCE_PATH), source).expect("the simulated file system writes");
    let console = Arc::new(SimulatedConsole::new());
    let session = Platform { console: console.clone(), ..platform };
    let arguments = ["query", "context", "-format", "short"].map(str::to_owned);
    assert_eq!(cli::run(&arguments, &session), 0, "the program checks");
    let output = String::from_utf8_lossy(&console.output()).into_owned();
    let line_of = |symbol: &str| {
        output.lines().find(|line| line.contains(symbol)).unwrap_or_else(|| panic!("{symbol} is listed: {output}"))
    };
    for symbol in ["main.tick() -> void", "main.report() -> void", "main.main() -> void"] {
        assert!(line_of(symbol).contains("counters"), "{symbol} reaches `context.counters`: {output}");
    }
    let quiet = output.lines().filter(|line| line.contains("main.quiet(u64) -> u64"));
    assert!(quiet.into_iter().all(|line| !line.contains("counters")), "`quiet` reaches no context field: {output}");
}

#[test]
fn r200_the_context_environment_holds_the_program_arguments() {
    let source = b"scope main;

const io := scope \"std/io\";

const main := fn() {
    let arguments := context.environment.arguments;
    io.println(f\"{arguments.count}\");
    io.println(arguments[1]);
};
";
    let outcome = crate::run_source("r200_environment", source, &["first", "second"]);
    assert_eq!((outcome.code, outcome.stdout.as_str()), (0, "2\nsecond\n"), "{:?}", outcome.errors());
}

#[test]
fn r200_the_context_environment_holds_the_program_name_executable_working_directory_and_process_id() {
    let source = b"scope main;

const io := scope \"std/io\";

const main := fn() {
    let environment := context.environment;
    io.println(environment.program);
    io.println(environment.executable);
    io.println(environment.working_directory);
    if environment.process_id != 0 {
        io.println(\"a process\");
    }
};
";
    let platform = harness::sim::Platform::real();
    let current = platform.environment.current_directory().expect("the test's working directory");
    let directory = current.join(crate::case_write(&platform, "r200_environment_start", &[("main.nl", source)]));
    let executable = directory.join("out/bin/main");
    if platform.files.exists(&executable) {
        platform.files.remove_file(&executable).expect("the last executable is removed");
    }
    let built = crate::nya(&platform, &["build", crate::word(&directory.join("main.nl"))]);
    assert_eq!(built.code, 0, "nya build: {:?}", built.errors());
    let output = platform
        .processes
        .run(&harness::sim::ProcessCommand {
            program: std::path::PathBuf::from("./out/bin/main"),
            arguments: vec!["first".to_owned()],
            directory: Some(directory.clone()),
            environment: Vec::new(),
        })
        .expect("the executable starts under a relative name");
    let expected = format!(
        "./out/bin/main\n{executable}\n{working_directory}\na process\n",
        executable = crate::word(&executable),
        working_directory = crate::word(&directory)
    );
    assert_eq!((output.code, String::from_utf8_lossy(&output.stdout).into_owned()), (Some(0), expected));
}

#[test]
fn r200_with_restores_the_field_when_its_block_is_left_by_return() {
    let source = b"scope main;

const io := scope \"std/io\";

#context.Field.{ name = \"counters\" }
const Counters := struct {
    frames: u64 = 5;
};

const peek := fn() -> u64 {
    with context.counters = .{ frames = 90 } {
        if context.counters.frames == 90 {
            return context.counters.frames;
        }
    }
    return 0;
};

const main := fn() {
    io.println(f\"{peek()}\");
    io.println(f\"{context.counters.frames}\");
};
";
    let outcome = crate::run_source("r200_with_return", source, &[]);
    assert_eq!((outcome.code, outcome.stdout.as_str()), (0, "90\n5\n"), "{:?}", outcome.errors());
}

/// The code and the line of each error that checking `source` beside the checkout's `std/` gives.
fn errors_of(source: &str) -> Vec<(String, u64)> {
    let (_, _, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    let code = |diagnostic: &serde_json::Value| diagnostic["code"].as_str().unwrap_or_default().to_owned();
    diagnostics
        .iter()
        .map(|diagnostic| (code(diagnostic), primary_positions(std::slice::from_ref(diagnostic))[0].0))
        .collect()
}

#[test]
fn a_function_sees_the_context_as_a_mutable_pointer_to_its_type_without_an_import() {
    let source = "scope main;

const main := fn() {
    let allocator: u64 = context.allocator;
    let whole: u64 = context;
    let nothing := context.nothing;
    context.hash_key = (1, 2);
};
";
    let errors = errors_of(source);
    let expected = [("N0009", 4), ("N0009", 5), ("N0020", 6)].map(|(code, line)| (code.to_owned(), line));
    assert_eq!(errors, expected, "the allocator, the whole context and a field it lacks");
}

#[test]
fn a_constant_sees_no_context_and_takes_no_name_from_it() {
    let source = "scope main;

const seed := context.hash_key;

const main := fn() {
    const context := 3;
};
";
    let expected = [("N0017", 3), ("N0030", 6)].map(|(code, line)| (code.to_owned(), line));
    assert_eq!(errors_of(source), expected);
}

#[test]
fn a_tagged_struct_is_a_field_of_the_context_and_a_tag_that_makes_none_is_an_error() {
    let source = "scope main;

const contexts := scope \"std/context\";

#context.Field.{ name = \"counters\" }
const Counters := struct { frames: u64 = 5; };

#context.State
const Game := struct { level: u32 = 1; };

#context.Field.{ name = \"allocator\" }
const Taken := struct { value: u32 = 1; };

#context.Field.{ name = \"lent\" }
const Lent := struct { value: *u32; };

#contexts.Field.{ name = \"renamed\" }
const Renamed := struct { value: u32 = 1; };

#context.Field.{ name = \"generic\" }
const Generic := struct(T: type) { value: u32 = 1; };

const main := fn() {
    let frames: u8 = context.counters.frames;
    let level: u8 = context.state.level;
};
";
    let expected = [("N0017", 11), ("N0009", 14), ("N0017", 17), ("N0017", 20), ("N0009", 24), ("N0009", 25)];
    assert_eq!(errors_of(source), expected.map(|(code, line)| (code.to_owned(), line)));
}

#[test]
fn a_with_replaces_any_place_for_its_block_and_restores_it_however_the_block_ends() {
    let declarations = "const Counters := struct { frames: u64 = 5; seen: u64 = 0; };

const replaced := fn(counters: *mut Counters) -> u64 {
    with counters.frames = counters.frames + 1 {
        counters.seen = counters.frames;
        if counters.frames == 6 { return counters.frames; }
    }
    return 0;
};

";
    let locals = "    let mut counters := Counters.{};
    let returned := replaced(&mut counters);
    let after_return := counters.frames;
    let value := with counters = .{ frames = 40 } { counters.frames + 1 };
";
    let cases = [
        ("returned == 6", "the value inside"),
        ("counters.seen == 6", "a store in the block"),
        ("after_return == 5", "restored by a return"),
        ("value == 41", "the block's value"),
        ("counters.frames == 5", "restored at the block's end"),
    ];
    let (source, expected) = super::super::check::report_program(declarations, locals, &cases);
    let run = super::super::check::program_run("with_over_a_place", &source);
    assert_eq!((run.code, run.stdout), (0, expected), "{}", run.stderr);
}

/// Checks, runs and compares the program that `report_program` makes of the three.
fn cases_hold(name: &str, declarations: &str, locals: &str, cases: &[(&str, &str)]) {
    let (source, expected) = super::super::check::report_program(declarations, locals, cases);
    let run = super::super::check::program_run(name, &source);
    assert_eq!((run.code, run.stdout), (0, expected), "{}", run.stderr);
}

#[test]
fn every_function_of_a_call_reads_and_writes_the_one_context_of_its_thread() {
    let declarations = "const contexts := scope \"std/context\";

#context.Field.{ name = \"counters\" }
const Counters := struct {
    frames: u64 = 5;
    step: fn(value: u64) -> u64 = doubled;
};

#context.State
const Game := struct { level: u32; };

const doubled := fn(value: u64) -> u64 { return value * 2; };

const tick := fn() -> u64 {
    context.counters.frames += 1;
    return context.counters.frames;
};

const sum := fn(held: contexts.Context, more: *contexts.Context) -> u64 {
    return context.counters.frames * 100 + held.counters.frames * 10 + more.counters.frames;
};

const visit := fn(each: fn(item: u64) -> u64) -> u64 { return each(1); };

const replaced := fn() -> u64 {
    with context.counters.frames = 90 {
        if context.counters.frames == 90 { return tick(); }
    }
    return 0;
};

";
    let locals = "    let held := context;
    let zero := held.state.level;
    held.state.level = 3;
    let ticked := tick() * 10 + tick();
    let step := context.counters.step;
    let returned := replaced();
    let offset: u64 = 1;
    let inside := with context.counters.frames = 9 {
        visit(fn[offset](item: u64) -> u64 { return sum(context, context) + item + offset; })
    };
";
    let cases = [
        ("zero == 0", "a field without a default starts as zero"),
        ("context.state.level == 3", "a write through a copied pointer"),
        ("ticked == 67", "a write of a callee"),
        ("step(4) == 8", "a function that the start names"),
        ("returned == 91", "what a callee sees of a `with`"),
        ("context.counters.frames == 7", "restored by a return"),
        ("inside == 1001", "a literal's body, a copy and the pointer"),
    ];
    cases_hold("context_of_one_thread", declarations, locals, &cases);
}

#[test]
fn a_compile_time_context_begins_anew_for_each_evaluation_and_no_call_that_names_it_is_remembered() {
    let declarations = "#context.State
const Game := struct { level: u64 = 1; };

const level_raise := fn(rounds: u64) -> u64 {
    let mut round: u64 = 0;
    loop {
        if round == rounds { break; }
        round += 1;
    }
    context.state.level += 1;
    return context.state.level;
};

const level_raise_around := fn(rounds: u64) -> u64 { return level_raise(rounds); };

const FIRST := level_raise_around(500) * 100 + level_raise_around(500) * 10 + level_raise(500);
const SECOND := level_raise(500);

";
    let cases = [
        ("FIRST == 234", "each call raises it"),
        ("SECOND == 2", "another constant begins anew"),
        ("context.state.level == 1", "the program's own is untouched"),
    ];
    cases_hold("context_of_an_evaluation", declarations, "", &cases);
}

#[test]
fn a_body_that_names_a_field_which_only_the_start_of_std_fills_waits_for_its_phase() {
    for named in ["context.allocator", "context.hash_key", "context.errors"] {
        let source = format!("scope main;\n\nconst main := fn() {{\n    let field := {named};\n}};\n");
        assert_eq!(errors_of(&source), [], "{named} checks");
        let run = super::super::check::program_run("context_field_of_std", &source);
        assert_ne!(run.code, 0, "{named} does not run yet");
    }
}
