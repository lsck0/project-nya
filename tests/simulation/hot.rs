//! The simulated `nya watch` session suite: one fixture per rule of R-018, R-019 and R-352, each a session over the
//! simulated platform whose program is the simulated agent link, its threads moved through frames and safe points by
//! the test.

use std::path::Path;
use std::sync::Arc;

use cli::{CrashFrame, PatchedSymbol, Revisions, SlotCall, WatchEvent, WatchEventKind, WatchSession};
use harness::sim::{
    Faults, FileSystem, Platform, RealFileSystem, Seed, SimulatedClock, SimulatedConsole, SimulatedEnvironment,
    SimulatedFileSystem,
};

const STD_PATH: &str = "/toolchain/std";
const STD_SOURCE_DIRECTORY: &str = "std";
const SOURCE_PATH: &str = "/project/main.nl";
const MILLISECOND_NS: u64 = 1_000_000;

/// The watched program: `main`'s loop calls `frame`, which reaches a safe point of its own before it calls `scale` and
/// `step`, so a test can hold a thread inside `frame`'s code at a safe point.
const PROGRAM: &str = "scope main;

const hot := scope \"std/hot\";

const step := fn(count: u32) -> u32 {
    return (count + 1) % 1000;
};

const scale := fn(count: u32) -> u32 {
    return count % 500;
};

const frame := fn(count: u32) -> u32 {
    hot.safe_point();
    return scale(step(count));
};

const main := fn() {
    let mut count: u32 = 0;
    loop limit none {
        count = frame(count);
        hot.safe_point();
    }
};
";

/// A watched program whose loop reads a constant's data.
const CONSTANT_PROGRAM: &str = "scope main;

const hot := scope \"std/hot\";

const GREETING := \"hello\";

const greeting_count := fn() -> u64 {
    return GREETING.count;
};

const main := fn() {
    let mut total: u64 = 0;
    loop limit none {
        total = (total + greeting_count()) % 1000;
        hot.safe_point();
    }
};
";

/// A watched program whose `total` calls `step`, so a changed return type of `step` changes the symbol `total` calls
/// while `total`'s own text stays the same.
const SIGNATURE_PROGRAM: &str = "scope main;

const hot := scope \"std/hot\";

const step := fn(count: u32) -> u32 {
    return (count + 1) % 1000;
};

const total := fn(count: u32) -> u64 {
    hot.safe_point();
    return step(count);
};

const main := fn() {
    let mut sum: u64 = 0;
    loop limit none {
        sum = (sum + total(7)) % 1000;
        hot.safe_point();
    }
};
";

/// A watched program of two files: `main.nl` calls `advance` of `motion.nl`.
const MOTION_MAIN: &str = "scope main;

const hot := scope \"std/hot\";
const motion := scope \"motion\";

const main := fn() {
    let mut count: u32 = 0;
    loop limit none {
        count = motion.advance(count);
        hot.safe_point();
    }
};
";

const MOTION: &str = "scope motion;

pub const advance := fn(count: u32) -> u32 {
    return (count + 1) % 1000;
};
";

const MOTION_PATH: &str = "/project/motion.nl";

/// A watched program whose `step` is declared last, so an edit growing `step` moves no other declaration's lines.
const CRASH_PROGRAM: &str = "scope main;

const hot := scope \"std/hot\";

const frame := fn(count: u32) -> u32 {
    hot.safe_point();
    return step(count);
};

const main := fn() {
    let mut count: u32 = 0;
    loop limit none {
        count = frame(count);
        hot.safe_point();
    }
};

const step := fn(count: u32) -> u32 {
    return (count + 1) % 1000;
};
";

/// `step`'s body in `CRASH_PROGRAM` replaced by one whose `assert` on line 20, column 5, fails for every `count` up
/// to 4999, the zero `frame_enter` passes among them.
const CRASH_STEP_BODY: &str = "let next := count + 1;\n    assert next > 5000;\n    return next % 1000;";

const STEP: &str = "main.step(u32) -> u32";
const STEP_WIDE: &str = "main.step(u32) -> u64";
const STEP_BY: &str = "main.step(u32, u32) -> u32";
const TOTAL: &str = "main.total(u32) -> u64";
const ADVANCE: &str = "motion.advance(u32) -> u32";
const SCALE: &str = "main.scale(u32) -> u32";
const FRAME: &str = "main.frame(u32) -> u32";
const MAIN: &str = "main.main() -> void";
const GREETING: &str = "main.GREETING";

const STEP_BODY: &str = "return (count + 1) % 1000;";

/// A simulated platform holding the checkout's `std/` at `STD_PATH`, which `NYA_STD` names, its console and its
/// virtual clock returned beside it.
fn platform_with_std(seed: Seed) -> (Platform, Arc<SimulatedConsole>, Arc<SimulatedClock>) {
    let files = SimulatedFileSystem::new(seed, Faults::NONE);
    let clock = files.clock();
    let console = Arc::new(SimulatedConsole::new());
    let environment = SimulatedEnvironment::new(Vec::new(), vec![("NYA_STD".to_owned(), STD_PATH.to_owned())], 1);
    let platform = Platform {
        files: Arc::new(files),
        clock: clock.clone(),
        console: console.clone(),
        environment: Arc::new(environment),
        ..Platform::simulated(seed, Faults::NONE)
    };
    std_copy(&platform, Path::new(STD_SOURCE_DIRECTORY), Path::new(STD_PATH));
    (platform, console, clock)
}

/// Copies the checkout's directory `from` with its subdirectories to `to` on the platform.
fn std_copy(platform: &Platform, from: &Path, to: &Path) {
    let files = RealFileSystem::new();
    for path in files.read_dir(from).expect("std/ lists") {
        let target = to.join(path.file_name().expect("a std entry has a name"));
        if files.read_dir(&path).is_ok() {
            std_copy(platform, &path, &target);
            continue;
        }
        let bytes = files.read(&path).expect("a std file reads");
        platform.files.write(&target, &bytes).expect("the simulated file system writes");
    }
}

/// `nya <command>` over `files`, each a path and its text, in `format`, started on the first file.
fn session_start(
    command: &str,
    files: &[(&str, &str)],
    format: &str,
) -> (WatchSession, Arc<SimulatedConsole>, Arc<SimulatedClock>) {
    let (platform, console, clock) = platform_with_std(Seed(0));
    for (path, text) in files {
        platform.files.write(Path::new(path), text.as_bytes()).expect("the simulated file system writes");
    }
    let arguments = [command, files[0].0, "-format", format].map(str::to_owned);
    (WatchSession::start(&arguments, &platform), console, clock)
}

/// `nya watch` over `source` at `SOURCE_PATH` in `format`, started.
fn watch_start(source: &str, format: &str) -> (WatchSession, Arc<SimulatedConsole>, Arc<SimulatedClock>) {
    session_start("watch", &[(SOURCE_PATH, source)], format)
}

/// `source` with `from` replaced by `to`, `from` standing in it once.
fn edited(source: &str, from: &str, to: &str) -> String {
    assert_eq!(source.matches(from).count(), 1, "the edit's text `{from}` stands once in the program");
    source.replacen(from, to, 1)
}

fn save(session: &mut WatchSession, source: &str) {
    session.save(Path::new(SOURCE_PATH), source.as_bytes());
}

fn patched(symbol: &str, line: u32) -> PatchedSymbol {
    PatchedSymbol { symbol: symbol.to_owned(), file: SOURCE_PATH.to_owned(), line }
}

/// The session's events from index `from` on.
fn events_since(session: &WatchSession, from: usize) -> Vec<WatchEvent> {
    session.events()[from..].to_vec()
}

fn kinds(events: &[WatchEvent]) -> Vec<(WatchEventKind, u32)> {
    events.iter().map(|event| (event.kind, event.revision)).collect()
}

/// The events named `event` of the console's JSON lines from byte `from` on.
fn console_events(console: &SimulatedConsole, from: usize, event: &str) -> Vec<serde_json::Value> {
    String::from_utf8_lossy(&console.output()[from..])
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|value| value["event"] == event)
        .collect()
}

/// The console's lines from byte `from` on.
fn lines_since(console: &SimulatedConsole, from: usize) -> Vec<String> {
    let output = console.output();
    std::str::from_utf8(&output[from..]).expect("the output is UTF-8").lines().map(str::to_owned).collect()
}

#[test]
fn r018_body_edit_patches_only_that_function_with_its_file_and_line() {
    let (mut session, console, _) = watch_start(PROGRAM, "json");
    let running = session.revisions().running;
    let seen = session.events().len();
    let printed = console.output().len();
    save(&mut session, &edited(PROGRAM, STEP_BODY, "return (count + 2) % 1000;"));
    session.safe_point("main");
    let events = events_since(&session, seen);
    let revision = running + 1;
    assert_eq!(kinds(&events), [(WatchEventKind::Pending, revision), (WatchEventKind::Applied, revision)]);
    assert_eq!(events[1].symbols, [patched(STEP, 5)], "only the edited function is patched, named with file and line");
    assert_eq!(session.call(STEP), SlotCall::Code { revision }, "the slot runs the new code");
    assert_eq!(session.call(SCALE), SlotCall::Code { revision: running }, "an unchanged function keeps its code");
    let printed_events = console_events(&console, printed, "watch");
    let printed_kinds: Vec<(&serde_json::Value, &serde_json::Value)> =
        printed_events.iter().map(|event| (&event["kind"], &event["revision"])).collect();
    assert_eq!(
        printed_kinds,
        [
            (&serde_json::json!("pending"), &serde_json::json!(revision)),
            (&serde_json::json!("applied"), &serde_json::json!(revision))
        ],
        "the console carries the pending and the applied event: {printed_events:?}"
    );
    for event in &printed_events {
        assert_eq!(event["nya"], 1, "each event is under the versioned envelope: {event}");
        assert_eq!(
            event["symbols"],
            serde_json::json!([{ "symbol": STEP, "file": SOURCE_PATH, "line": 5 }]),
            "each event prints the patched name with its file and line: {event}"
        );
        assert_eq!((&event["caller"], &event["threads"]), (&serde_json::Value::Null, &serde_json::Value::Null));
    }
    assert_eq!(
        printed_events[1]["time_ms"].as_f64(),
        Some(events[1].milliseconds as f64),
        "the printed time is the event's"
    );
}

/// Under `nya watch -format <format>`, a body edit of `step` applied: the lines naming `STEP` beside its `file:line`.
fn lines_naming_the_patched_step(format: &str) -> Vec<String> {
    let (mut session, console, _) = watch_start(PROGRAM, format);
    let printed = console.output().len();
    save(&mut session, &edited(PROGRAM, STEP_BODY, "return (count + 2) % 1000;"));
    session.safe_point("main");
    let location = format!("{SOURCE_PATH}:5");
    lines_since(&console, printed).into_iter().filter(|line| line.contains(STEP) && line.contains(&location)).collect()
}

#[test]
fn r018_short_lines_name_each_patched_symbol_with_its_file_and_line() {
    let lines = lines_naming_the_patched_step("short");
    assert_eq!(lines.len(), 2, "the pending and the applied line each name `{STEP}` beside its line: {lines:?}");
}

#[test]
fn r018_human_lines_name_each_patched_symbol_with_its_file_and_line() {
    let lines = lines_naming_the_patched_step("human");
    assert_eq!(lines.len(), 2, "the pending and the applied line each name `{STEP}` beside its line: {lines:?}");
}

#[test]
fn r018_run_never_patches() {
    let (mut session, console, _) = session_start("run", &[(SOURCE_PATH, PROGRAM)], "json");
    let running = session.revisions().running;
    let seen = session.events().len();
    let printed = console.output().len();
    save(&mut session, &edited(PROGRAM, STEP_BODY, "return (count + 2) % 1000;"));
    session.safe_point("main");
    session.poll();
    assert_eq!(events_since(&session, seen), [], "`nya run` writes no patch event");
    assert_eq!(console_events(&console, printed, "watch"), Vec::<serde_json::Value>::new());
    assert_eq!(session.revisions().running, running, "the program `nya run` started keeps running");
    assert_eq!(session.call(STEP), SlotCall::Code { revision: running }, "the slot keeps the code it was built with");
}

#[test]
fn r018_query_against_the_watched_program_says_running_and_source_while_rejected() {
    let (mut session, console, _) = watch_start(PROGRAM, "short");
    let running = session.revisions().running;
    save(&mut session, &edited(PROGRAM, STEP_BODY, "return \"text\";"));
    session.safe_point("main");
    let printed = console.output().len();
    let code = session.command(&["query", "symbols", "step", "-format", "short"].map(str::to_owned));
    assert_eq!(code, 0, "the query answers");
    let marker = format!("running {running}, source {}", running + 1);
    let lines = lines_since(&console, printed);
    assert!(
        lines.iter().any(|line| line.contains(&marker)),
        "`nya query` against the watched program says `{marker}` while the revision is rejected: {lines:?}"
    );
}

#[test]
fn r018_constant_edit_patches_the_constant() {
    let (mut session, _, _) = watch_start(CONSTANT_PROGRAM, "json");
    let running = session.revisions().running;
    let seen = session.events().len();
    save(&mut session, &edited(CONSTANT_PROGRAM, "\"hello\";", "\"hello, nya\";"));
    session.safe_point("main");
    let events = events_since(&session, seen);
    let revision = running + 1;
    assert_eq!(kinds(&events), [(WatchEventKind::Pending, revision), (WatchEventKind::Applied, revision)]);
    assert!(
        events[1].symbols.contains(&patched(GREETING, 5)),
        "the changed constant is patched, named with file and line: {:?}",
        events[1].symbols
    );
}

#[test]
fn r018_changed_signature_patches_the_function_and_every_caller_in_one_revision() {
    let (mut session, _, _) = watch_start(SIGNATURE_PROGRAM, "json");
    let running = session.revisions().running;
    let seen = session.events().len();
    save(
        &mut session,
        &edited(SIGNATURE_PROGRAM, "const step := fn(count: u32) -> u32 {", "const step := fn(count: u32) -> u64 {"),
    );
    session.safe_point("main");
    let events = events_since(&session, seen);
    let revision = running + 1;
    assert_eq!(kinds(&events), [(WatchEventKind::Pending, revision), (WatchEventKind::Applied, revision)]);
    assert_eq!(
        events[1].symbols,
        [patched(STEP_WIDE, 5), patched(TOTAL, 9)],
        "the new signature and its caller, whose text did not change, are patched in one revision, in source order"
    );
    assert_eq!(session.call(TOTAL), SlotCall::Code { revision });
    assert_eq!(session.call(STEP_WIDE), SlotCall::Code { revision });
    assert_eq!(
        session.call(STEP),
        SlotCall::Trap { kind: "hole".to_owned(), symbol: STEP.to_owned(), revision },
        "the old signature is a symbol the revision removed, its slot the `hole` stub"
    );
}

#[test]
fn r018_edit_to_another_project_file_patches_its_function_with_that_file_and_line() {
    let (mut session, _, _) = session_start("watch", &[(SOURCE_PATH, MOTION_MAIN), (MOTION_PATH, MOTION)], "json");
    let running = session.revisions().running;
    let seen = session.events().len();
    let changed = edited(MOTION, "return (count + 1) % 1000;", "return (count + 2) % 1000;");
    session.save(Path::new(MOTION_PATH), changed.as_bytes());
    session.safe_point("main");
    let events = events_since(&session, seen);
    let revision = running + 1;
    assert_eq!(kinds(&events), [(WatchEventKind::Pending, revision), (WatchEventKind::Applied, revision)]);
    let advance = PatchedSymbol { symbol: ADVANCE.to_owned(), file: MOTION_PATH.to_owned(), line: 3 };
    assert_eq!(
        events[0].symbols,
        std::slice::from_ref(&advance),
        "the pending event names the imported file's function"
    );
    assert_eq!(events[1].symbols, [advance], "only the edited file's function is patched, with that file and line");
    assert_eq!(session.call(ADVANCE), SlotCall::Code { revision });
}

#[test]
fn r018_live_old_caller_frame_refuses_the_signature_revision_naming_the_caller() {
    let (mut session, _, _) = watch_start(PROGRAM, "json");
    let running = session.revisions().running;
    session.frame_enter("main", FRAME);
    let seen = session.events().len();
    let widened = edited(
        PROGRAM,
        "const step := fn(count: u32) -> u32 {\n    return (count + 1) % 1000;",
        "const step := fn(count: u32, by: u32) -> u32 {\n    return (count + by) % 1000;",
    );
    save(&mut session, &edited(&widened, "scale(step(count))", "scale(step(count, 1))"));
    session.safe_point("main");
    let events = events_since(&session, seen);
    let revision = running + 1;
    assert_eq!(
        kinds(&events),
        [(WatchEventKind::Pending, revision), (WatchEventKind::Rejected, revision)],
        "the revision is refused, not applied, while `frame`'s old code runs"
    );
    assert_eq!(events[0].caller, None, "the pending event names no caller");
    assert_eq!(events[1].caller.as_deref(), Some(FRAME), "the refusal names the caller");
    let would_patch = [patched(STEP_BY, 5), patched(FRAME, 13)];
    assert_eq!(events[0].symbols, would_patch, "the pending event names what the revision patches");
    assert_eq!(events[1].symbols, would_patch, "the refusal names what the revision would have patched");
    assert_eq!(session.revisions().running, running, "the old program keeps running");
    assert_eq!(session.call(FRAME), SlotCall::Code { revision: running });
    assert_eq!(session.call(STEP), SlotCall::Code { revision: running });
}

#[test]
fn r018_failed_compile_patches_nothing_and_prints_the_diagnostics() {
    let (mut session, console, _) = watch_start(PROGRAM, "json");
    let running = session.revisions().running;
    let seen = session.events().len();
    let printed = console.output().len();
    save(&mut session, &edited(PROGRAM, STEP_BODY, "return \"text\";"));
    session.safe_point("main");
    let events = events_since(&session, seen);
    assert_eq!(kinds(&events), [(WatchEventKind::Rejected, running + 1)], "a failed save patches nothing");
    assert_eq!(events[0].caller, None, "rejected for its diagnostics, not for a caller");
    assert_eq!(events[0].symbols, [], "a save that fails to check names no symbol");
    let diagnostics = console_events(&console, printed, "diagnostic");
    assert_eq!(diagnostics.len(), 1, "the type error prints: {diagnostics:?}");
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(6), "the error is at the return");
    assert_eq!(session.revisions(), Revisions { running, source: running + 1 }, "the old program keeps running");
    assert_eq!(session.call(STEP), SlotCall::Code { revision: running });
}

#[test]
fn r018_rejected_revision_marks_every_line_with_running_and_source() {
    let (mut session, console, _) = watch_start(PROGRAM, "short");
    let running = session.revisions().running;
    let printed = console.output().len();
    save(&mut session, &edited(PROGRAM, STEP_BODY, "return \"text\";"));
    session.safe_point("main");
    let marker = format!("running {running}, source {}", running + 1);
    let output = console.output();
    let lines: Vec<&str> = std::str::from_utf8(&output[printed..]).expect("the output is UTF-8").lines().collect();
    assert!(!lines.is_empty(), "the rejected save prints its diagnostics");
    for line in &lines {
        assert!(line.contains(&marker), "a line printed while the revision is rejected carries `{marker}`: {line}");
    }
    save(&mut session, &edited(PROGRAM, STEP_BODY, "return (count + 2) % 1000;"));
    session.safe_point("main");
    assert_eq!(session.revisions(), Revisions { running: running + 2, source: running + 2 });
    let applied = console.output().len();
    save(&mut session, &edited(PROGRAM, STEP_BODY, "return (count + 3) % 1000;"));
    session.safe_point("main");
    let after = lines_since(&console, applied);
    assert!(!after.is_empty(), "the next save prints its events");
    assert!(
        after.iter().all(|line| !line.contains("running ")),
        "with no revision rejected, the lines carry no mark: {after:?}"
    );
}

#[test]
fn r018_deleted_function_slot_traps_with_kind_hole_naming_symbol_and_revision() {
    let (mut session, _, _) = watch_start(PROGRAM, "json");
    let running = session.revisions().running;
    let seen = session.events().len();
    let without_scale = edited(PROGRAM, "const scale := fn(count: u32) -> u32 {\n    return count % 500;\n};\n\n", "");
    save(&mut session, &edited(&without_scale, "scale(step(count))", "step(count)"));
    session.safe_point("main");
    let events = events_since(&session, seen);
    let revision = running + 1;
    assert_eq!(kinds(&events), [(WatchEventKind::Pending, revision), (WatchEventKind::Applied, revision)]);
    assert!(events[1].symbols.contains(&patched(FRAME, 9)), "the edited caller is patched: {:?}", events[1].symbols);
    assert_eq!(
        session.call(SCALE),
        SlotCall::Trap { kind: "hole".to_owned(), symbol: SCALE.to_owned(), revision },
        "the deleted function's slot points at a stub trapping with kind `hole`"
    );
}

#[test]
fn r018_old_revision_constant_data_stays_mapped_for_the_session() {
    let (mut session, _, _) = watch_start(CONSTANT_PROGRAM, "json");
    let first = session.revisions().running;
    save(&mut session, &edited(CONSTANT_PROGRAM, "\"hello\";", "\"hello, nya\";"));
    session.safe_point("main");
    save(&mut session, &edited(CONSTANT_PROGRAM, "\"hello\";", "\"hello, nya, again\";"));
    session.safe_point("main");
    session.safe_point("main");
    assert_eq!(session.revisions(), Revisions { running: first + 2, source: first + 2 });
    for revision in [first, first + 1, first + 2] {
        assert!(session.constant_mapped(GREETING, revision), "revision {revision}'s constant data stays mapped");
    }
}

#[test]
fn r018_pending_patches_coalesce_and_only_the_newest_applies_at_the_safe_point() {
    let (mut session, _, _) = watch_start(PROGRAM, "json");
    let running = session.revisions().running;
    let seen = session.events().len();
    save(&mut session, &edited(PROGRAM, STEP_BODY, "return (count + 2) % 1000;"));
    save(&mut session, &edited(PROGRAM, STEP_BODY, "return (count + 3) % 1000;"));
    assert_eq!(session.call(STEP), SlotCall::Code { revision: running }, "nothing swaps before a safe point");
    session.safe_point("main");
    let events = events_since(&session, seen);
    assert_eq!(
        kinds(&events),
        [
            (WatchEventKind::Pending, running + 1),
            (WatchEventKind::Pending, running + 2),
            (WatchEventKind::Applied, running + 2)
        ],
        "two pending revisions coalesce into the newest"
    );
    assert_eq!(session.call(STEP), SlotCall::Code { revision: running + 2 });
    assert_eq!(session.revisions(), Revisions { running: running + 2, source: running + 2 });
}

#[test]
fn r019_held_names_the_thread_missing_its_safe_point_after_one_second() {
    let (mut session, _, clock) = watch_start(PROGRAM, "json");
    let running = session.revisions().running;
    session.thread_start("worker 1");
    let seen = session.events().len();
    save(&mut session, &edited(PROGRAM, STEP_BODY, "return (count + 2) % 1000;"));
    session.safe_point("main");
    clock.advance(500 * MILLISECOND_NS);
    session.poll();
    let revision = running + 1;
    assert_eq!(
        kinds(&events_since(&session, seen)),
        [(WatchEventKind::Pending, revision)],
        "the patch waits for the worker's safe point, named only after one second"
    );
    clock.advance(600 * MILLISECOND_NS);
    session.poll();
    let events = events_since(&session, seen);
    assert_eq!(kinds(&events), [(WatchEventKind::Pending, revision), (WatchEventKind::Held, revision)]);
    assert_eq!(events[1].threads, [1], "the held event names the worker, the second thread in start order");
    assert_eq!(events[0].milliseconds, 0, "the build took no time on the simulated clock");
    assert_eq!(events[1].milliseconds, 1100, "the held event carries the milliseconds waited so far");
    session.safe_point("worker 1");
    let events = events_since(&session, seen);
    assert_eq!(kinds(&events[2..]), [(WatchEventKind::Applied, revision)], "the worker's safe point applies it");
    assert_eq!(events[2].milliseconds, 1100, "the applied event carries the milliseconds waited for the safe points");
}

#[test]
fn r352_every_save_starts_a_numbered_revision_and_the_session_keeps_running_and_source() {
    let (mut session, _, _) = watch_start(PROGRAM, "json");
    let first = session.revisions();
    assert_eq!(first.running, first.source, "the first build runs");
    let seen = session.events().len();
    save(&mut session, &edited(PROGRAM, STEP_BODY, "return (count + 2) % 1000;"));
    assert_eq!(session.revisions(), Revisions { running: first.running, source: first.running + 1 });
    session.safe_point("main");
    assert_eq!(session.revisions(), Revisions { running: first.running + 1, source: first.running + 1 });
    save(&mut session, &edited(PROGRAM, STEP_BODY, "return \"text\";"));
    assert_eq!(session.revisions(), Revisions { running: first.running + 1, source: first.running + 2 });
    save(&mut session, &edited(PROGRAM, STEP_BODY, "return (count + 3) % 1000;"));
    session.safe_point("main");
    assert_eq!(session.revisions(), Revisions { running: first.running + 3, source: first.running + 3 });
    assert_eq!(
        kinds(&events_since(&session, seen)),
        [
            (WatchEventKind::Pending, first.running + 1),
            (WatchEventKind::Applied, first.running + 1),
            (WatchEventKind::Rejected, first.running + 2),
            (WatchEventKind::Pending, first.running + 3),
            (WatchEventKind::Applied, first.running + 3)
        ],
        "each save is the next revision, and every event carries its own"
    );
}

#[test]
fn r352_events_carry_the_patched_symbols_with_file_and_line_and_the_milliseconds_waited() {
    let (mut session, _, clock) = watch_start(PROGRAM, "json");
    let seen = session.events().len();
    save(&mut session, &edited(PROGRAM, STEP_BODY, "return (count + 2) % 1000;"));
    clock.advance(7 * MILLISECOND_NS);
    session.safe_point("main");
    let events = events_since(&session, seen);
    assert_eq!(events.len(), 2, "one pending and one applied event: {events:?}");
    assert_eq!(events[0].symbols, [patched(STEP, 5)], "the pending event names the patched symbol");
    assert_eq!(events[1].symbols, [patched(STEP, 5)], "the applied event names the patched symbol");
    assert_eq!(events[0].milliseconds, 0, "the pending event carries the build's milliseconds, none on this clock");
    assert_eq!(events[1].milliseconds, 7, "the applied event carries the milliseconds waited for the safe point");
}

/// `nya watch -format short` over `CRASH_PROGRAM` with `step`'s trapping body applied as the next revision, and the
/// main thread entered into `frame` and through it the patched `step`, which traps: the session, its console and the
/// revision that trapped.
fn crash_session() -> (WatchSession, Arc<SimulatedConsole>, u32) {
    let (mut session, console, _) = watch_start(CRASH_PROGRAM, "short");
    let revision = session.revisions().running + 1;
    save(&mut session, &edited(CRASH_PROGRAM, "return (count + 1) % 1000;", CRASH_STEP_BODY));
    session.safe_point("main");
    assert_eq!(session.revisions(), Revisions { running: revision, source: revision }, "the trapping step is applied");
    session.frame_enter("main", FRAME);
    session.frame_enter("main", STEP);
    (session, console, revision)
}

#[test]
fn r352_crash_report_and_its_frames_carry_their_revisions() {
    let (session, _, revision) = crash_session();
    let reports = session.crash_reports().to_vec();
    assert_eq!(reports.len(), 1, "the trap in the patched `step` writes one report: {reports:?}");
    let report = session.crash_report(&reports[0]);
    assert_eq!(report.revision, revision, "the report carries the revision running when it trapped");
    let frame = |function: &str, line: u32, column: u32, revision: u32| CrashFrame {
        function: function.to_owned(),
        file: SOURCE_PATH.to_owned(),
        line,
        column,
        revision,
    };
    assert_eq!(
        report.frames[..2],
        [frame(STEP, 20, 5, revision), frame(FRAME, 7, 12, revision - 1)],
        "the patched `step` traps at its `assert` in the new revision, called from `frame`, whose code is the first build's"
    );
    assert_eq!(
        (report.frames[2].function.as_str(), report.frames[2].revision),
        (MAIN, revision - 1),
        "`main`'s frame, which called `frame`, runs the first build's code"
    );
}

#[test]
fn r352_nya_crash_reads_the_debug_info_of_the_revision_that_trapped() {
    let (mut session, console, _) = crash_session();
    let reports = session.crash_reports().to_vec();
    assert_eq!(reports.len(), 1, "the trap in the patched `step` writes one report: {reports:?}");
    let printed = console.output().len();
    let report = reports[0].to_str().expect("the report path is UTF-8").to_owned();
    assert_eq!(session.command(&["crash", report.as_str(), "-format", "short"].map(str::to_owned)), 0);
    let lines = lines_since(&console, printed);
    let site = format!("{SOURCE_PATH}:20:5 ");
    assert_eq!(
        lines.iter().filter(|line| line.starts_with(&site) && line.contains("step")).count(),
        1,
        "`nya crash` places the trap at the patched revision's `assert`, line 20, where the first build has none: {lines:?}"
    );
}
