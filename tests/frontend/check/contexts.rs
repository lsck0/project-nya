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
    let environment: u64 = context.environment;
    let whole: u64 = context;
    let nothing := context.nothing;
    context.hash_key = (1, 2);
};
";
    let errors = errors_of(source);
    let expected = [("N0009", 4), ("N0009", 5), ("N0020", 6)].map(|(code, line)| (code.to_owned(), line));
    assert_eq!(errors, expected, "the environment, the whole context and a field it lacks");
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
fn a_field_of_the_context_may_start_as_a_pointer_to_a_constant_that_the_compiler_writes() {
    let declarations = "const meta := scope \"std/meta\";

const Shape := struct { side: u32; };

#context.State
const Game := struct { described: *meta.TypeInfo = meta.type_info(Shape); };

";
    let cases = [
        ("context.state.described.name == \"main.Shape\"", "the name of the described type"),
        ("context.state.described.fields[0].type_info.size == 4", "a constant that the first one names"),
    ];
    cases_hold("context_of_a_description", declarations, "", &cases);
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

/// What `nya check` says of a program whose function, which nothing calls, names a field of the context.
fn field_answer(field: &str) -> String {
    let source = format!("scope main;\n\nconst unused := fn() {{ let field := context.{field}; }};\n");
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform_with_std(Seed(0)) };
    platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
    let code = cli::run(&["check", SOURCE_PATH, "-format", "short"].map(str::to_owned), &platform);
    assert_ne!(code, 0, "{field} is refused");
    let said = [console.error(), console.output()].concat();
    String::from_utf8_lossy(&said).trim_end().to_owned()
}

#[test]
fn a_body_that_names_a_field_which_only_the_start_of_std_fills_waits_for_its_phase() {
    for field in ["environment", "random", "hash_key"] {
        let answer = field_answer(field);
        assert!(answer.contains("not supported yet: P5, `unused`"), "{field}, whose type checks: {answer}");
    }
    let refused_types = [("files", "P9, `struct", "file.nl"), ("threads", "P9, `struct", "thread.nl")];
    for (field, later_form, file) in refused_types {
        let answer = field_answer(field);
        let is_told = answer.contains(&format!("not supported yet: {later_form}")) && answer.contains(file);
        assert!(is_told, "{field}, whose type waits for {later_form} in {file}: {answer}");
    }
    for (field, file) in [("allocator", "allocation.nl"), ("temporary", "allocation.nl"), ("errors", "error.nl")] {
        let answer = field_answer(field);
        assert!(
            answer.contains(&format!("std/{file}:")),
            "{field} is refused for what stands behind its type: {answer}"
        );
    }
}

#[test]
fn a_tagged_struct_that_holds_the_context_by_value_is_an_error_that_it_needs_itself() {
    let field_tag = "#context.Field.{ name = \"me\" }";
    let held = [
        (field_tag, "c: contexts.Context;"),
        (field_tag, "c: contexts.Context[2];"),
        (field_tag, "h: Holder;"),
        (field_tag, "h: (u8, Holder);"),
        ("#context.State", "c: ?contexts.Context = .none;"),
        ("#context.State", "c: contexts.Context = .{};"),
    ];
    for (tag, member) in held {
        let source = format!(
            "scope main;\n\nconst contexts := scope \"std/context\";\n\n{tag}\nconst Me := struct {{ {member} }};\n\n\
             const Holder := struct {{ c: contexts.Context; }};\n\nconst main := fn() {{ let a := 1; }};\n"
        );
        assert_eq!(errors_of(&source), [("N0041".to_owned(), 5)], "{tag} {member}");
        let used = source.replace("let a := 1;", "let whole := *context;");
        assert_eq!(errors_of(&used), [("N0041".to_owned(), 5)], "{tag} {member}, in a program that copies it");
    }
}

#[test]
fn a_tagged_struct_that_holds_itself_or_a_pointer_to_the_context_has_no_error_of_the_context() {
    let source = "scope main;

const contexts := scope \"std/context\";

#context.Field.{ name = \"ring\" }
const Ring := struct { ring: Ring; };

#context.Field.{ name = \"around\" }
const Around := struct { ring: Ring; };

#context.State
const Game := struct { around: ?*contexts.Context = .none; };
";
    assert_eq!(errors_of(source), [("N0041".to_owned(), 6)]);
}

#[test]
fn a_with_keeps_what_its_new_value_writes_to_the_place() {
    let declarations = "const Counters := struct { frames: u64 = 5; };

const raise := fn(counters: *mut Counters) -> u64 {
    counters.frames += 2;
    return 40;
};

const refused := fn(counters: *mut Counters) -> u64 {
    with counters.frames = (block:value { counters.frames = 8; return 1; }) { }
    return 0;
};

";
    let locals = "    let mut counters := Counters.{};
    let inside := with counters.frames = raise(&mut counters) { counters.frames };
    let after := counters.frames;
    let left := refused(&mut counters);
";
    let cases = [
        ("inside == 40", "the new value inside"),
        ("after == 7", "what the new value wrote is back"),
        ("left == 1", "left before the block"),
        ("counters.frames == 8", "nothing to restore"),
    ];
    cases_hold("with_whose_value_writes", declarations, locals, &cases);
}

#[test]
fn a_with_restores_its_place_when_break_continue_a_label_or_an_error_leaves_it() {
    let declarations = "const Counters := struct { frames: u64 = 5; };

const Failure := union { code: u8; };

const fail := fn() -> Result(u64, Failure) { return .error(.code(3)); };

const failing := fn(counters: *mut Counters) -> Result(u64, Failure) {
    with counters.frames = 90 {
        let value := fail()!;
        return value;
    }
};

";
    let locals = "    let mut counters := Counters.{};
    let mut rounds: u64 = 0;
    let mut seen: u64 = 0;
    loop limit iterations 10 {
        rounds += 1;
        if rounds == 4 { break; }
        with counters.frames = 10 * rounds {
            seen += counters.frames;
            if rounds == 1 { continue; }
            if rounds == 3 { break; }
        }
        seen += counters.frames;
    }
    let after_loop := counters.frames;
    let labelled := block:outer {
        with counters.frames = 70 {
            with counters.frames = counters.frames + 1 {
                seen += counters.frames;
                break outer counters.frames;
            }
        }
        0
    };
    let after_label := counters.frames;
    let nested := with counters.frames = 2 {
        let inner := with counters.frames = 3 { counters.frames };
        inner * 10 + counters.frames
    };
    let failed := switch failing(&mut counters) { case .value(_): { false }; case .error(_): { true }; };
";
    let cases = [
        ("rounds == 3", "left by a break"),
        ("seen == 136", "what each block saw"),
        ("after_loop == 5", "restored by continue and break"),
        ("labelled == 71", "the value of the labelled block"),
        ("after_label == 5", "both restored by a break out of two"),
        ("nested == 32", "the outer value is back after the inner block"),
        ("failed", "left by an error"),
        ("counters.frames == 5", "restored by an error"),
    ];
    cases_hold("with_left_early", declarations, locals, &cases);
}

#[test]
fn a_trap_within_a_with_ends_the_program_there() {
    let (source, _) = super::super::check::report_program(
        "#context.State\nconst Game := struct { level: u64 = 1; };\n\n",
        "    let zero := context.state.level - 1;\n    report(true, \"before\\n\", 7);\n    \
         with context.state.level = 2 { context.state.level = context.state.level / zero; }\n",
        &[("true", "after")],
    );
    let run = super::super::check::program_run("with_left_by_a_trap", &source);
    assert_ne!(run.code, 0, "the division traps");
    assert_eq!(run.stdout, "before\n", "{}", run.stderr);
}
