//! The `gungraun` instruction-count gate of `benches/hot_reload`, R-016: one `nya watch` session of one body edit on
//! the hot reload simulation, its virtual clock and seeded executor keeping the count the same on every run, at one
//! thread. gungraun's `main!` reads `std::env::args` and reports through `eprintln!`, so this file lifts those two
//! lists, COMPILER_SPEC, Deterministic simulation with seeds and faults.
#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_macros,
    reason = "gungraun's `main!` reads the arguments and prints by itself"
)]

#[allow(dead_code, reason = "the gate runs the simulated session, never the real one the module also holds")]
mod watch_session;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use fuzz::checkout::std_reached;
use gungraun::{library_benchmark, library_benchmark_group, main};
use harness::sim::{
    AgentFaults, Faults, Platform, ProgramModel, Seed, SimulatedConsole, SimulatedEnvironment, SimulatedSave,
};

use watch_session::{GENERATION_PROGRAM, program};

const SEED: Seed = Seed(0x686f_7472);
const ENTRY_PATH: &str = "/bench/main.nl";
const STD_PATH: &str = "/toolchain/std";
/// The `lib/` it stands in.
const LIBRARY_PATH: &str = "/toolchain";
const SAVE_NS: u64 = 100_000_000;
const EXIT_NS: u64 = 300_000_000;
const SAFE_POINT_INTERVAL_NS: u64 = 1_000_000;

/// The simulated session's platform, built while gungraun sets the bench up, outside the counted instructions.
fn session_platform() -> Platform {
    let simulated = ProgramModel {
        safe_point_intervals_ns: vec![Some(SAFE_POINT_INTERVAL_NS)],
        calls: vec!["main.generation() -> u32".to_owned()],
        exit_at_ns: EXIT_NS,
        exit_code: 0,
    };
    let save = SimulatedSave {
        at_ns: SAVE_NS,
        path: PathBuf::from(ENTRY_PATH),
        text: program(GENERATION_PROGRAM, 2).into_bytes(),
    };
    let platform = Platform::simulated_watch(SEED, Faults::NONE, simulated, AgentFaults::default(), vec![save]);
    let environment = SimulatedEnvironment::new(Vec::new(), vec![("NYA_LIB".to_owned(), LIBRARY_PATH.to_owned())], 1);
    let platform =
        Platform { console: Arc::new(SimulatedConsole::new()), environment: Arc::new(environment), ..platform };
    let source = program(GENERATION_PROGRAM, 1);
    for (path, bytes) in std_reached(&[source.as_bytes()]) {
        platform.files.write(&Path::new(STD_PATH).join(path), bytes).expect("the std file is written");
    }
    platform.files.write(Path::new(ENTRY_PATH), source.as_bytes()).expect("written");
    platform
}

// The bench id `session` of the library benchmark `input` in the group `hot_reload`, as `cargo xtask bench` finds the
// row `[bench.hot_reload]`'s `hot_reload::session`.
#[library_benchmark]
#[bench::session(session_platform())]
fn input(platform: Platform) {
    let arguments = ["watch", ENTRY_PATH, "-format", "json", "-compiler_threads", "1"].map(str::to_owned);
    assert_eq!(cli::run(&arguments, &platform), 0, "the simulated session exits with the program's code");
}

library_benchmark_group!(name = hot_reload, benchmarks = [input]);

main!(library_benchmark_groups = hot_reload);
