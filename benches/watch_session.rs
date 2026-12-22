//! A real `nya watch` session with an editor beside it, shared by `benches/hot_reload.rs` and `tests/backend/hot.rs`,
//! and the hot reload times `benches/hot_reload` reports from its events: the rebuild to the ORC hand-off, the save's
//! first inotify event to the patch pending in the agent, and pending to the swap at the next safe point, R-016.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use harness::jobs::{ThreadExecutor, map};
use harness::sim::{Clock, FileSystem, Platform, RealClock, RealFileSystem, SimulatedConsole};
use serde_json::Value;

/// How long the editor waits for the program's next output before it fails the session.
const OUTPUT_WAIT_NS_MAX: u64 = 60_000_000_000;
const NANOSECONDS_PER_MILLISECOND: f64 = 1_000_000.0;
/// The exit code of a usage error, a command a later phase brings among them, R-337.
const EXIT_USAGE: u8 = 2;
const PHASES: &[&str] =
    &["P0", "P1a", "P1b", "P2", "P3", "P4", "P5", "P6", "P7", "P8", "P9", "P10", "P11", "P12", "P13"];

/// A program printing `generation 1` until `generation()` returns 2, then `generation 2`, and returning; every pass
/// of its loop is a safe point. `{generation}` is the value `generation` returns, line 6 its declaration. The loop is
/// bounded by `PASSES_MAX`, seconds of passes on any host, so a patch that never applies traps with kind `limit`,
/// R-067, and ends the session with a failure, never a hang.
pub const GENERATION_PROGRAM: &str = "scope main;

const io := scope \"std/io\";
const hot := scope \"std/hot\";

const generation := fn() -> u32 {
    return {generation};
};

const main := fn() {
    let mut printed: u32 = 0;
    loop limit iterations PASSES_MAX {
        hot.safe_point();
        let current := generation();
        if current != printed {
            printed = current;
            if current == 1 {
                io.print_line(\"generation 1\");
            }
            if current == 2 {
                io.print_line(\"generation 2\");
                break;
            }
        }
    }
};

const PASSES_MAX := 2000000000;
";

/// What the program prints before its edit.
pub const OUTPUT_BEFORE: &str = "generation 1\n";

/// `template` with `{generation}` replaced by `generation`.
pub fn program(template: &str, generation: u32) -> String {
    template.replace("{generation}", &generation.to_string())
}

/// Something the editor does against the session before a save, given the project's directory.
pub type Probe = fn(&Path) -> Result<(), String>;

/// One save of a session: once the program has printed `after_output`, `probe` runs, then `text` replaces the entry.
pub struct Save {
    pub after_output: &'static str,
    pub probe: Option<Probe>,
    pub text: String,
}

pub struct Session {
    pub exit_code: u8,
    pub events: Vec<Value>,
}

fn console_events(console: &SimulatedConsole) -> Vec<Value> {
    String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .collect()
}

enum Role {
    Watch,
    Editor,
}

enum RoleOutcome {
    Watch(u8),
    Editor(Result<(), String>),
}

/// Waits until the program has printed `text`, or fails once `nya watch` has ended or the wait passed its limit.
fn output_wait(console: &SimulatedConsole, ended: &AtomicBool, text: &str) -> Result<(), String> {
    let clock = RealClock::new();
    let start_ns = clock.now_ns();
    loop {
        let printed = console_events(console).iter().any(|event| event["event"] == "output" && event["text"] == text);
        if printed {
            return Ok(());
        }
        if ended.load(Ordering::Acquire) {
            return Err(format!("nya watch ended before the program printed {text:?}"));
        }
        if clock.now_ns().saturating_sub(start_ns) > OUTPUT_WAIT_NS_MAX {
            return Err(format!("the program did not print {text:?} within 60 s"));
        }
        std::thread::yield_now();
    }
}

/// `nya watch <directory>/main.nl -format json` over the real platform with `text` as the entry, and an editor beside
/// it making `saves` in order, each once the program has printed what it waits for.
pub fn watch_session(directory: &Path, text: &str, saves: Vec<Save>) -> Session {
    let directory = directory.to_path_buf();
    let entry: PathBuf = directory.join("main.nl");
    RealFileSystem::new().write(&entry, text.as_bytes()).expect("the entry is written");
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..Platform::real() };
    let ended = Arc::new(AtomicBool::new(false));
    let editor_console = console.clone();
    let entry_text = entry.to_string_lossy().into_owned();
    let saves = Arc::new(saves);
    let work = Arc::new(move |role: Role| match role {
        Role::Watch => {
            let arguments = ["watch", entry_text.as_str(), "-format", "json"].map(str::to_owned);
            let code = cli::run(&arguments, &platform);
            ended.store(true, Ordering::Release);
            RoleOutcome::Watch(code)
        }
        Role::Editor => RoleOutcome::Editor(saves.iter().try_for_each(|save| {
            output_wait(&editor_console, &ended, save.after_output)?;
            if let Some(probe) = save.probe {
                probe(&directory)?;
            }
            RealFileSystem::new()
                .write(&directory.join("main.nl"), save.text.as_bytes())
                .map_err(|error| format!("the save was not written: {error}"))
        })),
    });
    let mut exit_code = None;
    let mut editor = None;
    for outcome in map(&ThreadExecutor::new(2), vec![Role::Watch, Role::Editor], work) {
        match outcome.expect("neither the session nor the editor panics") {
            RoleOutcome::Watch(code) => exit_code = Some(code),
            RoleOutcome::Editor(result) => editor = Some(result),
        }
    }
    let exit_code = exit_code.expect("the watch role ran");
    not_supported_raise(exit_code, &String::from_utf8_lossy(&console.error()));
    editor.expect("the editor role ran").expect("the editor made every save");
    Session { exit_code, events: console_events(&console) }
}

/// `nya watch`'s usage exit naming a later phase, `nya watch: not supported yet: P<n>`, raised again as
/// `harness::not_supported` of that phase, so a caller reports the session open, never a failed editor.
fn not_supported_raise(exit_code: u8, error: &str) {
    if exit_code != EXIT_USAGE {
        return;
    }
    let phase =
        PHASES.iter().find(|phase| error.lines().any(|line| line == format!("nya watch: not supported yet: {phase}")));
    if let Some(phase) = phase {
        harness::not_supported(phase);
    }
}

/// What `benches/hot_reload` reports of one revision, R-016, from the fields of its `watch` events, COMPILER_SPEC, Hot
/// reload (compiler side): the `pending` event's `rebuild_ms` and `time_ms`, from the save to the patch pending, and the
/// `applied` event's `time_ms`, the wait for the safe point.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct HotReloadTimes {
    pub rebuild_ns: u64,
    pub save_to_pending_ns: u64,
    pub pending_to_swap_ns: u64,
}

/// The times of a session's one revision, or what its events lack.
pub fn hot_reload_times(events: &[Value]) -> Result<HotReloadTimes, String> {
    let watch = |kind: &str| {
        events
            .iter()
            .find(|event| event["event"] == "watch" && event["kind"] == kind)
            .ok_or_else(|| format!("the session has no `{kind}` event: {events:?}"))
    };
    let nanoseconds = |event: &Value, field: &str| {
        event[field]
            .as_f64()
            .filter(|milliseconds| *milliseconds >= 0.0)
            .map(|milliseconds| (milliseconds * NANOSECONDS_PER_MILLISECOND).round() as u64)
            .ok_or_else(|| format!("the `{}` event has no `{field}`: {event}", event["kind"]))
    };
    let (pending, applied) = (watch("pending")?, watch("applied")?);
    Ok(HotReloadTimes {
        rebuild_ns: nanoseconds(pending, "rebuild_ms")?,
        save_to_pending_ns: nanoseconds(pending, "time_ms")?,
        pending_to_swap_ns: nanoseconds(applied, "time_ms")?,
    })
}
