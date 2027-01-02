//! The fields of a context, R-200: their defaults, `with` over one, and what `nya check` lists of them.

use std::path::Path;
use std::sync::Arc;

use harness::sim::{Platform, Seed, SimulatedConsole};

use super::super::check::{SOURCE_PATH, platform_with_std};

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
