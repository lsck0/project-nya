//! `benches/hot_reload`, R-016: a real `nya watch` session of one body edit, reporting the rebuild to the ORC
//! hand-off, the save's first inotify event to the patch pending in the agent, and pending to the swap at the next
//! safe point, its watcher included. The `divan` bench times whole sessions; `-wall` prints the fastest of a few
//! sessions as `wall session <ns>`, the row `[bench.hot_reload]` of `benches/budgets.toml` reads, and each of the three
//! times' fastest as `wall session.<time> <ns>`, or `open session <phase>` while `nya watch` has not landed.

mod watch_session;

use std::path::Path;

use divan::Bencher;
use harness::NotSupported;
use harness::sim::{Clock, Console, Environment, RealClock, RealConsole, RealEnvironment};

use watch_session::{
    GENERATION_PROGRAM, HotReloadTimes, OUTPUT_BEFORE, Save, hot_reload_times, program, watch_session,
};

const WALL_FLAG: &str = "-wall";
const WALL_RUNS: usize = 3;
const SESSION_DIRECTORY: &str = "target/benches/hot_reload";

/// One session of one save, `generation` edited from 1 to 2: its wall time and its hot reload times.
fn session_times() -> (u64, HotReloadTimes) {
    let clock = RealClock::new();
    let start_ns = clock.now_ns();
    let session = watch_session(
        Path::new(SESSION_DIRECTORY),
        &program(GENERATION_PROGRAM, 1),
        vec![Save { after_output: OUTPUT_BEFORE, probe: None, text: program(GENERATION_PROGRAM, 2) }],
    );
    let session_ns = clock.now_ns().saturating_sub(start_ns);
    assert_eq!(session.exit_code, 0, "nya watch exits with the program's code: {:?}", session.events);
    match hot_reload_times(&session.events) {
        Ok(times) => (session_ns, times),
        Err(reason) => panic!("the session reports no hot reload times: {reason}"),
    }
}

#[divan::bench(sample_count = 5, sample_size = 1)]
fn session(bencher: Bencher) {
    bencher.bench(session_times);
}

/// The fastest of `WALL_RUNS` sessions, and of each time, after one to warm up.
fn wall_print() {
    let mut text = String::new();
    match std::panic::catch_unwind(session_times) {
        Err(payload) => match payload.downcast_ref::<NotSupported>() {
            Some(NotSupported(phase)) => text.push_str(&format!("open session {phase}\n")),
            None => std::panic::resume_unwind(payload),
        },
        Ok(_) => {
            let runs: Vec<(u64, HotReloadTimes)> = (0..WALL_RUNS).map(|_| session_times()).collect();
            let fastest = |time: fn(&(u64, HotReloadTimes)) -> u64| runs.iter().map(time).min().unwrap_or_default();
            text.push_str(&format!("wall session {}\n", fastest(|(session_ns, _)| *session_ns)));
            text.push_str(&format!("wall session.rebuild {}\n", fastest(|(_, times)| times.rebuild_ns)));
            text.push_str(&format!(
                "wall session.save_to_pending {}\n",
                fastest(|(_, times)| times.save_to_pending_ns)
            ));
            text.push_str(&format!(
                "wall session.pending_to_swap {}\n",
                fastest(|(_, times)| times.pending_to_swap_ns)
            ));
        }
    }
    RealConsole::new().output_write(text.as_bytes());
}

fn main() {
    let arguments = RealEnvironment::new().arguments().unwrap_or_default();
    if arguments.iter().any(|argument| argument == WALL_FLAG) {
        wall_print();
    } else {
        divan::main();
    }
}
