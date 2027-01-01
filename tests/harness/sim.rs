//! Seeds, their draws, the simulated platform's faults and the seed picking of `crates/harness/src/sim.rs`.

use std::io;
use std::panic::catch_unwind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use harness::jobs::{ThreadExecutor, map};
use harness::log::Level;
use harness::memory::{Span, current_replace, scratch_with};
use harness::sim::{
    Clock, Console, DIRECTORY_DEPTH_MAX, DISK_FULL_CODE, DirectoryEntry, Entropy, EntryKind, FaultFired, FaultKind,
    Faults, FileSystem, GATE_INPUT_FACTOR, GATE_SEED_FACTOR, KEPT_SEEDS, KeptSeed, Platform, ProcessCommand,
    ProcessOutput, ProcessStream, Processes, Random, RealClock, RealEnvironment, RealFileSystem, RealProcesses,
    Replacement, SIMULATED_CURRENT_DIRECTORY, ScheduledEnd, Seed, SeededTest, SimulatedClock, SimulatedConsole,
    SimulatedEntropy, SimulatedEnvironment, SimulatedFileSystem, SimulatedProcesses, StreamReceiver, StreamedRun,
    ci_budget, ci_full, ci_gate, directories_sync, directory_copy, directory_files, draw_hash, file_replace,
    files_remove, files_replace, seeded_run, seeded_run_parallel, seeds_order, seeds_pick, wall_time_clause_runs,
};
use harness::trace::{SessionOptions, chrome_counter_total, session_begin};

/// Where the tests of real processes write.
const PROCESS_DIRECTORY: &str = "target/harness/processes";
const FAULT_FILE_PATH: &str = "/project/main.nl";
/// `FAULT_FILE_PATH`'s.
const FAULT_DIRECTORY: &str = "/project";
const FAULT_FILE: &[u8] = b"scope main;\nconst main := fn() {};\n";
const FAULT_READ_COUNT: usize = 1000;

/// A read's length, or its error's kind and OS code.
type ReadOutcome = Result<usize, (io::ErrorKind, Option<i32>)>;

fn variables(pairs: &[(&str, &str)]) -> SimulatedEnvironment {
    let variables = pairs.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect();
    SimulatedEnvironment::new(Vec::new(), variables, 1)
}

/// The outcome of each of `FAULT_READ_COUNT` reads under `seed` inside a trace session, where a read is a fault point,
/// and the virtual time they took.
fn fault_reads(seed: Seed, faults: Faults) -> (Vec<ReadOutcome>, u64) {
    let files = SimulatedFileSystem::new(seed, faults);
    files.write(Path::new(FAULT_FILE_PATH), FAULT_FILE).expect("the simulated file system writes");
    let session = session_begin(SessionOptions { clock: files.clock(), fault_probe: None, log_level: Level::Error });
    let outcomes = (0..FAULT_READ_COUNT)
        .map(|_| match files.read(Path::new(FAULT_FILE_PATH)) {
            Ok(bytes) => Ok(bytes.len()),
            Err(error) => Err((error.kind(), error.raw_os_error())),
        })
        .collect();
    session.end();
    (outcomes, files.clock().now_ns())
}

/// Runs `script` in a shell with `argument` as its `$0`, streamed, and gives its exit code.
fn shell_stream(script: &str, argument: &Path, receive: &mut StreamReceiver<'_>) -> Option<i32> {
    let argument = argument.to_str().expect("the path is UTF-8");
    let arguments = ["-c", script, argument].map(str::to_owned).to_vec();
    let command = ProcessCommand { program: "sh".into(), arguments, directory: None, environment: Vec::new() };
    let run = StreamedRun { are_own: [false; 2], has_input: true, started: &mut || {}, receive };
    RealProcesses {}.run_streamed(&command, run).expect("the shell starts")
}

/// `name` among the tests' files, which does not exist.
fn process_file(files: &RealFileSystem, name: &str) -> PathBuf {
    let path = Path::new(PROCESS_DIRECTORY).join(name);
    files.write(&path, b"").expect("the file writes");
    files.remove_file(&path).expect("the file is removed");
    path
}

/// Runs `script` as `shell_stream` does, beside another process that it leaves running, which holds both its streams
/// open until the test lets it go, or gives up after a minute. Fails where the stream ends no earlier than that one.
fn left_running_stream(script: &str, name: &str, receive: &mut StreamReceiver<'_>) -> Option<i32> {
    let files = RealFileSystem::new();
    let released = process_file(&files, name);
    let given_up = process_file(&files, &format!("{name}.given_up"));
    let left_running = "{ for _ in $(seq 600); do [ -e \"$0\" ] && exit; sleep 0.1; done; : > \"$0.given_up\"; } &";
    let code = shell_stream(&format!("{left_running} {script}"), &released, receive);
    let is_waited_for = files.exists(&given_up);
    files.write(&released, b"").expect("the process is let go");
    assert!(!is_waited_for, "the process it left running ended first");
    code
}

/// A process that leaves another one running ends when it ends itself, with everything it wrote.
#[test]
fn a_streamed_process_ends_when_it_does_and_not_with_what_it_left_running() {
    const LINE_COUNT: usize = 40_000;
    let (mut output, mut error) = (Vec::new(), Vec::new());
    let script = format!("seq {LINE_COUNT}; echo said >&2; exit 7");
    let code = left_running_stream(&script, "left", &mut |stream, bytes| {
        match stream {
            ProcessStream::Output => output.extend_from_slice(bytes),
            ProcessStream::Error => error.extend_from_slice(bytes),
        }
        true
    });
    assert_eq!(code, Some(7));
    let lines: String = (1..=LINE_COUNT).map(|line| format!("{line}\n")).collect();
    assert!(output == lines.as_bytes(), "{} bytes of {}", output.len(), lines.len());
    assert_eq!(String::from_utf8_lossy(&error), "said\n");
}

/// `dd` makes its standard output non-blocking and fills the pipe, again until the reader has read what it can, and the
/// shell ends while the receiver is still at the first bytes, so the end of the stream finds no room at once.
#[test]
fn a_streamed_process_ends_that_left_its_full_pipe_non_blocking() {
    const RECEIVER_LATE_NS: u64 = 200_000_000;
    let files = RealFileSystem::new();
    let written = process_file(&files, "full.written");
    let clock = RealClock::new();
    let mut output_bytes = 0;
    let script = "for _ in 1 2 3 4 5; do dd if=/dev/zero bs=65536 count=64 oflag=nonblock 2>/dev/null; sleep 0.05; done; \
         : > \"$0.written\"; exit 7";
    let code = left_running_stream(script, "full", &mut |_, bytes| {
        if output_bytes == 0 {
            while !files.exists(&written) {
                std::hint::spin_loop();
            }
            let written_ns = clock.now_ns();
            while clock.now_ns() - written_ns < RECEIVER_LATE_NS {
                std::hint::spin_loop();
            }
        }
        output_bytes += bytes.len();
        bytes.iter().all(|byte| *byte == 0)
    });
    assert_eq!(code, Some(7));
    assert!(output_bytes >= 65536, "a full pipe arrives, {output_bytes} bytes");
}

/// The published outputs of splitmix64 from the state 1234567, by Vigna's `splitmix64.c`.
#[test]
fn draw_hash_of_step_0_matches_the_reference_vectors_of_splitmix64() {
    let expected = [
        6_457_827_717_110_365_317,
        3_203_168_211_198_807_973,
        9_817_491_932_198_370_423,
        4_593_380_528_125_082_431,
        16_408_922_859_458_223_821,
    ];
    assert_eq!([0, 1, 2, 3, 4].map(|draw| draw_hash(Seed(1_234_567), 0, draw)), expected);
}

/// Computed apart from this code, in Python over whole integers, from the definition: the output function of splitmix64
/// over the seed, xored with the mixed step, plus the draw's share.
#[test]
fn draw_hash_of_later_steps_matches_reference_vectors() {
    let expected = [0x4aec_0230_0ed3_0946, 0x9fc2_96a2_996d_8d93, 0xe91f_7c92_ad60_b297];
    assert_eq!([0, 1, 2].map(|draw| draw_hash(Seed(1_234_567), 1, draw)), expected);
    assert_eq!(draw_hash(Seed(0), 2, 0), 0x46b7_3e79_f0c3_7c00);
    assert_eq!(draw_hash(Seed(u64::MAX), u64::MAX, u64::MAX), 0xe67d_5604_028e_83b9);
}

#[test]
fn random_draws_the_hash_of_its_seed_step_and_draw() {
    let mut random = Random::from_seed(Seed(9));
    for step in 0..4 {
        for draw in 0..8 {
            assert_eq!(random.next_u64(), draw_hash(Seed(9), step, draw), "step {step}, draw {draw}");
        }
        random.step_next();
    }
}

/// What a stateful generator cannot give: a step that draws more leaves the steps after it as they were.
#[test]
fn random_draw_added_to_a_step_leaves_the_next_step_as_it_was() {
    let next_step = |draws_before: usize| {
        let mut random = Random::from_seed(Seed(4));
        for _ in 0..draws_before {
            random.next_u64();
        }
        random.step_next();
        [random.next_u64(), random.next_u64()]
    };
    assert_eq!(next_step(3), next_step(5));
}

/// Neighbouring seeds, steps and draws, as every test uses them, share no draw.
#[test]
fn draw_hash_of_neighbours_differs() {
    let mut draws = Vec::new();
    for seed in 0..32 {
        for step in 0..32 {
            draws.extend((0..32).map(|draw| draw_hash(Seed(seed), step, draw)));
        }
    }
    let count = draws.len();
    draws.sort_unstable();
    draws.dedup();
    assert_eq!(draws.len(), count);
}

#[test]
fn random_below_is_roughly_uniform() {
    let mut random = Random::from_seed(Seed(3));
    let mut counts = [0_u32; 10];
    for _ in 0..100_000 {
        counts[random.below(10) as usize] += 1;
    }
    assert!(counts.iter().all(|count| (9_000..11_000).contains(count)), "{counts:?}");
}

#[test]
fn simulated_file_system_faults_replay_per_seed() {
    for seed in 0..20 {
        let first = fault_reads(Seed(seed), Faults::STANDARD);
        let second = fault_reads(Seed(seed), Faults::STANDARD);
        assert_eq!(first, second, "seed {seed} read two ways");
    }
    assert_ne!(fault_reads(Seed(1), Faults::STANDARD), fault_reads(Seed(2), Faults::STANDARD));
}

#[test]
fn simulated_file_system_reseeded_draws_the_faults_of_its_new_seed() {
    let reseeded = |platform_seed: Seed, seed: Seed| {
        let platform = Platform::simulated(platform_seed, Faults::STANDARD);
        platform.files.write(Path::new(FAULT_FILE_PATH), FAULT_FILE).expect("the simulated file system writes");
        platform.faults.reseed(seed);
        let session =
            session_begin(SessionOptions { clock: platform.clock.clone(), fault_probe: None, log_level: Level::Error });
        let outcomes: Vec<ReadOutcome> = (0..FAULT_READ_COUNT)
            .map(|_| match platform.files.read(Path::new(FAULT_FILE_PATH)) {
                Ok(bytes) => Ok(bytes.len()),
                Err(error) => Err((error.kind(), error.raw_os_error())),
            })
            .collect();
        session.end();
        outcomes
    };
    assert_eq!(reseeded(Seed(1), Seed(7)), reseeded(Seed(7), Seed(7)), "the platform's own seed no longer draws");
    assert_ne!(reseeded(Seed(1), Seed(7)), reseeded(Seed(1), Seed(8)));
}

/// The units a platform's memory gives one by one before it refuses, at most 1,100, inside a trace session, where a
/// take is a fault point.
fn memory_units_given(platform: &Platform) -> usize {
    let session =
        session_begin(SessionOptions { clock: platform.clock.clone(), fault_probe: None, log_level: Level::Error });
    let spans: Vec<Span> = (0..1_100).map_while(|_| platform.memory.try_take(1).ok()).collect();
    session.end();
    spans.len()
}

#[test]
fn simulated_memory_ends_at_a_seeded_ceiling_in_some_runs() {
    let simulated = |seed: u64| Platform::simulated(Seed(seed), Faults::STANDARD);
    let given = |seed: u64| memory_units_given(&simulated(seed));
    let runs: Vec<usize> = (0..1_000).map(given).collect();
    let refused: Vec<(u64, usize)> = (0..).zip(runs).filter(|&(_, units)| units < 1_100).collect();
    assert!((2..40).contains(&refused.len()), "10 of 1,000 runs meet a ceiling, not {refused:?}");
    assert_ne!(refused[0].1, refused[1].1, "a ceiling is drawn too");
    let (seed, units) = refused[0];
    let platform = simulated(seed);
    assert_eq!(memory_units_given(&platform), units, "the seed replays it");
    let fired = [FaultFired { kind: FaultKind::MemoryCeiling, at: PathBuf::new() }];
    assert_eq!(platform.faults.fired(), fired, "the refused take is named as the others are");
    assert!(platform.memory.try_take(1_100).is_ok(), "a take outside a trace session is no fault point");
    platform.faults.rates_set(Faults::NONE);
    assert_eq!(memory_units_given(&platform), 1_100, "a window of faults that closed");
    let reseeded = simulated(seed + 1);
    reseeded.faults.reseed(Seed(seed));
    assert_eq!(memory_units_given(&reseeded), units, "a platform given the seed later meets it too");
}

/// Whether the first scope of scratch in the platform's memory is refused inside a trace session.
fn scratch_refused(platform: &Platform) -> bool {
    let _entered = current_replace(Some(&platform.memory));
    let session =
        session_begin(SessionOptions { clock: platform.clock.clone(), fault_probe: None, log_level: Level::Error });
    let is_refused = catch_unwind(|| scratch_with(|_| ())).is_err();
    session.end();
    is_refused
}

#[test]
fn a_platform_used_before_its_reseed_refuses_the_scratch_that_its_seed_refuses() {
    let simulated = |seed: u64| Platform::simulated(Seed(seed), Faults::NONE.with(FaultKind::MemoryCeiling, 1000));
    let seed = (0..1_000).find(|&seed| scratch_refused(&simulated(seed)));
    let seed = seed.expect("a seed draws a ceiling below a thread's scratch");
    let platform = simulated(seed + 1);
    assert!(!scratch_refused(&platform));
    platform.faults.reseed(Seed(seed));
    assert!(scratch_refused(&platform), "the span the thread kept is asked for again");
    platform.faults.reseed(Seed(seed + 1));
    assert!(!scratch_refused(&platform), "the thread goes on");
}

#[test]
fn a_real_platforms_memory_maps_nothing_before_its_first_take() {
    let platform = Platform::real();
    assert_eq!(platform.memory.counts().reservations, 0);
    let _span = platform.memory.take(1);
    assert_eq!(platform.memory.counts().reservations, 1);
}

#[test]
fn simulated_file_system_injects_every_fault_kind() {
    let (outcomes, delay_ns) = fault_reads(Seed(5), Faults::STANDARD);
    let count = |wanted: &dyn Fn(&ReadOutcome) -> bool| outcomes.iter().filter(|outcome| wanted(outcome)).count();
    let whole = count(&|outcome| *outcome == Ok(FAULT_FILE.len()));
    let missing = count(&|outcome| matches!(outcome, Err((io::ErrorKind::NotFound, _))));
    let error = count(&|outcome| matches!(outcome, Err((_, Some(5)))));
    let short = count(&|outcome| matches!(outcome, Err((io::ErrorKind::UnexpectedEof, _))));
    assert_eq!(whole + missing + error + short, FAULT_READ_COUNT);
    for (kind, found) in [("missing", missing), ("EIO", error), ("short", short)] {
        assert!(found > 0, "no {kind} read in {FAULT_READ_COUNT}");
    }
    assert!(whole > FAULT_READ_COUNT * 9 / 10);
    assert!(delay_ns > 0, "no slow read advanced the virtual clock");
}

/// Every fault kind, each certain at its probe point.
const CERTAIN_FAULTS: &[(FaultKind, Faults)] = &[
    (FaultKind::ReadSlow, Faults::NONE.with(FaultKind::ReadSlow, 1000)),
    (FaultKind::ReadError, Faults::NONE.with(FaultKind::ReadError, 1000)),
    (FaultKind::ReadShort, Faults::NONE.with(FaultKind::ReadShort, 1000)),
    (FaultKind::FileMissing, Faults::NONE.with(FaultKind::FileMissing, 1000)),
    (FaultKind::ListError, Faults::NONE.with(FaultKind::ListError, 1000)),
    (FaultKind::OutputError, Faults::NONE.with(FaultKind::OutputError, 1000)),
    (FaultKind::WriteError, Faults::NONE.with(FaultKind::WriteError, 1000)),
    (FaultKind::WriteTorn, Faults::NONE.with(FaultKind::WriteTorn, 1000)),
    (FaultKind::DiskFull, Faults::NONE.with(FaultKind::DiskFull, 1000)),
    (FaultKind::RenameError, Faults::NONE.with(FaultKind::RenameError, 1000)),
    (FaultKind::SyncError, Faults::NONE.with(FaultKind::SyncError, 1000)),
    (FaultKind::SyncLost, Faults::NONE.with(FaultKind::SyncLost, 1000)),
    (FaultKind::ClockJump, Faults::NONE.with(FaultKind::ClockJump, 1000)),
    (FaultKind::SpawnError, Faults::NONE.with(FaultKind::SpawnError, 1000)),
    (FaultKind::ProcessEnd, Faults::NONE.with(FaultKind::ProcessEnd, 1000)),
    (FaultKind::PowerLoss, Faults::NONE.with(FaultKind::PowerLoss, 1000)),
    (FaultKind::MemoryCeiling, Faults::NONE.with(FaultKind::MemoryCeiling, 1000)),
];
const MOVED_PATH: &str = "/project/moved.nl";

/// A platform of `seed` and `faults` holding `FAULT_FILE`, on whose disk every program runs and ends with 0.
fn platform_faulted(seed: Seed, faults: Faults) -> Platform {
    let platform = Platform::simulated(seed, faults);
    platform.files.write(Path::new(FAULT_FILE_PATH), FAULT_FILE).expect("the simulated file system writes");
    let script = |_: &ProcessCommand| Ok(ProcessOutput { code: Some(0), stdout: Vec::new(), stderr: Vec::new() });
    let processes = SimulatedProcesses::scripted(platform.faults.clone(), Box::new(script));
    Platform { processes: Arc::new(processes), ..platform }
}

/// Runs `work` inside a trace session, where every operation is a probe point, and gives what it logged.
fn session_logged<Work>(platform: &Platform, work: Work) -> Vec<String>
where
    Work: FnOnce(),
{
    let session =
        session_begin(SessionOptions { clock: platform.clock.clone(), fault_probe: None, log_level: Level::Info });
    work();
    session.end().log_lines(usize::MAX)
}

/// One operation of every kind that is a probe point. The units taken are more than any ceiling of the memory.
fn every_operation_run(platform: &Platform) {
    let (path, moved) = (Path::new(FAULT_FILE_PATH), Path::new(MOVED_PATH));
    let _read = platform.files.read(path);
    let _listed = platform.files.read_dir(Path::new(FAULT_DIRECTORY));
    let _written = platform.files.write(path, FAULT_FILE);
    let _synced = platform.files.write_synced(path, FAULT_FILE);
    let _name_synced = platform.files.directory_sync(Path::new(FAULT_DIRECTORY));
    let _renamed = platform.files.rename(path, moved);
    platform.console.output_write(b"output");
    let _ran = platform.processes.run(&ProcessCommand {
        program: PathBuf::from("/bin/linker"),
        arguments: Vec::new(),
        directory: None,
        environment: Vec::new(),
    });
    let _taken = platform.memory.try_take(1_024);
}

/// Each probe point draws at a step of its own: whether the run's `n`th operation meets a fault is one draw of step `n`,
/// so a draw added to an operation leaves every later operation as it was.
#[test]
fn each_operation_draws_its_fault_at_the_next_step() {
    type Operation = fn(&Platform, &Path);
    const OPERATIONS: u64 = 64;
    const STREAMS: u64 = 8;
    const STEP_DRAWS: u64 = 16;
    let path = Path::new(FAULT_FILE_PATH);
    let operations: [(FaultKind, Operation); 5] = [
        (FaultKind::ReadError, |platform, path| drop(platform.files.read(path))),
        (FaultKind::ListError, |platform, _| drop(platform.files.read_dir(Path::new(FAULT_DIRECTORY)))),
        (FaultKind::WriteError, |platform, path| drop(platform.files.write(path, FAULT_FILE))),
        // A console that lost its output draws no more, so each write has its own.
        (FaultKind::OutputError, |platform, _| {
            SimulatedConsole::with_fault_points(platform.faults.clone()).output_write(b"output");
        }),
        (FaultKind::SpawnError, |platform, path| {
            drop(platform.processes.run(&ProcessCommand {
                program: path.to_path_buf(),
                arguments: Vec::new(),
                directory: None,
                environment: Vec::new(),
            }));
        }),
    ];
    let seed = Seed(5);
    for (kind, operation) in operations {
        let platform = platform_faulted(seed, Faults::NONE.with(kind, 500));
        let mut has_failed = Vec::new();
        session_logged(&platform, || {
            for _ in 0..OPERATIONS {
                let fired_before = platform.faults.fired().len();
                operation(&platform, path);
                has_failed.push(platform.faults.fired().len() > fired_before);
            }
        });
        let drawn_by = |stream: u64, draw: u64| {
            let step_fails = |step| draw_hash(seed.stream(stream), step, draw) % 1000 < 500;
            (1..=OPERATIONS).map(step_fails).eq(has_failed.iter().copied())
        };
        let is_drawn_by_step = (0..STREAMS).any(|stream| (0..STEP_DRAWS).any(|draw| drawn_by(stream, draw)));
        assert!(is_drawn_by_step, "{kind:?} is no one draw of each operation's step: {has_failed:?}");
    }
}

/// `random_draw_added_to_a_step_leaves_the_next_step_as_it_was` for the entropy: a longer fill moves no later one.
#[test]
fn entropy_fill_draws_at_the_next_step() {
    let second_fill = |first_length: usize| {
        let entropy = SimulatedEntropy::new(Seed(5));
        entropy.fill(&mut vec![0; first_length]);
        let mut bytes = [0; 16];
        entropy.fill(&mut bytes);
        bytes
    };
    assert_eq!(second_fill(8), second_fill(64));
}

#[test]
fn fault_table_fires_every_kind_and_names_it_in_the_history_and_the_log() {
    for (kind, faults) in CERTAIN_FAULTS {
        let platform = platform_faulted(Seed(1), *faults);
        let logged = session_logged(&platform, || every_operation_run(&platform));
        let fired = platform.faults.fired();
        assert!(!fired.is_empty(), "{kind:?} never fired");
        assert!(fired.iter().all(|fault| fault.kind == *kind), "{kind:?} alone may fire: {fired:?}");
        let named = format!("{kind:?} {}", fired[0].at.display());
        assert!(logged.iter().any(|line| line.contains(&named)), "{named:?} stands in no line of {logged:?}");
    }
}

#[test]
fn fault_table_fires_alike_for_one_seed() {
    let rates = Faults::STANDARD.with(FaultKind::ProcessEnd, 2);
    let fired = |seed: u64| {
        let platform = platform_faulted(Seed(seed), rates);
        session_logged(&platform, || (0..200).for_each(|_| every_operation_run(&platform)));
        platform.faults.fired()
    };
    for seed in 0..10 {
        assert_eq!(fired(seed), fired(seed), "seed {seed} fired two ways");
    }
    assert_ne!(fired(1), fired(2));
}

/// Another kind's rate moves no draw, so a seed keeps its faults while the table grows.
#[test]
fn fault_rate_of_one_kind_leaves_when_the_others_fire() {
    let writes_torn = |syncs_lost: u16| -> Vec<usize> {
        let faults = Faults::NONE.with(FaultKind::WriteTorn, 100).with(FaultKind::SyncLost, syncs_lost);
        let platform = platform_faulted(Seed(6), faults);
        let mut torn = Vec::new();
        session_logged(&platform, || {
            for index in 0..500 {
                if platform.files.write(Path::new(FAULT_FILE_PATH), FAULT_FILE).is_err() {
                    torn.push(index);
                }
                platform.files.directory_sync(Path::new(FAULT_DIRECTORY)).expect("a sync that lies reports success");
            }
        });
        torn
    };
    let alone = writes_torn(0);
    assert!(!alone.is_empty(), "no write was torn");
    assert_eq!(writes_torn(500), alone);
}

/// A name and bytes the process synced outlast every power loss; those it did not may be gone, cut or whole, and each
/// of the three happens.
#[test]
fn power_loss_keeps_what_was_synced_and_may_cut_what_was_not() {
    let (synced, unsynced) = (Path::new("/project/synced/a.nl"), Path::new("/project/unsynced/b.nl"));
    let mut lengths_seen = Vec::new();
    for seed in 0..60 {
        let platform = platform_faulted(Seed(seed), Faults::NONE);
        platform.faults.end_schedule(ScheduledEnd { change: 4, power_loss: true });
        session_logged(&platform, || {
            platform.files.write_synced(synced, FAULT_FILE).expect("no fault is drawn");
            platform.files.directory_sync(Path::new("/project/synced")).expect("no fault is drawn");
            platform.files.write(unsynced, FAULT_FILE).expect("no fault is drawn");
            assert!(
                platform.files.write(Path::new(FAULT_FILE_PATH), b"").is_err(),
                "the power goes at the fifth change"
            );
        });
        assert_eq!(platform.files.read(synced).expect("the synced file stays"), FAULT_FILE, "seed {seed}");
        let left = platform.files.read(unsynced).ok();
        assert!(left.iter().all(|bytes| FAULT_FILE.starts_with(bytes)), "seed {seed} left {left:?}");
        lengths_seen.push(left.map(|bytes| bytes.len()));
    }
    let has_cut = lengths_seen.iter().flatten().any(|length| (1..FAULT_FILE.len()).contains(length));
    for (outcome, seen) in [
        ("gone", lengths_seen.contains(&None)),
        ("empty", lengths_seen.contains(&Some(0))),
        ("cut", has_cut),
        ("whole", lengths_seen.contains(&Some(FAULT_FILE.len()))),
    ] {
        assert!(seen, "no seed left the file {outcome}: {lengths_seen:?}");
    }
}

/// The bytes a lying sync said were safe go with the power, as on a disk that acknowledges from its cache.
#[test]
fn sync_that_lies_leaves_the_file_to_the_power_loss() {
    let faults = Faults::NONE.with(FaultKind::SyncLost, 1000);
    let lost = (0..60).filter(|&seed| {
        let platform = platform_faulted(Seed(seed), faults);
        let path = Path::new(MOVED_PATH);
        platform.faults.end_schedule(ScheduledEnd { change: 3, power_loss: true });
        session_logged(&platform, || {
            platform.files.write_synced(path, FAULT_FILE).expect("the sync reports success");
            platform.files.directory_sync(Path::new(FAULT_DIRECTORY)).expect("the sync reports success");
            assert!(platform.files.write(Path::new(FAULT_FILE_PATH), b"").is_err());
        });
        platform.files.read(path).ok().as_deref() != Some(FAULT_FILE)
    });
    assert!(lost.count() > 0, "every seed kept what no sync wrote");
}

#[test]
fn ended_process_changes_nothing_until_its_restart() {
    let platform = platform_faulted(Seed(2), Faults::NONE);
    let (path, moved) = (Path::new(FAULT_FILE_PATH), Path::new(MOVED_PATH));
    platform.faults.end_schedule(ScheduledEnd { change: 0, power_loss: false });
    session_logged(&platform, || {
        assert!(platform.files.write(moved, FAULT_FILE).is_err(), "the process ends at its first change");
        let torn = platform.files.exists(moved);
        assert!(platform.faults.is_ended());
        assert!(platform.files.read(path).is_err());
        assert!(platform.files.write(path, b"later").is_err());
        assert!(platform.files.remove_file(path).is_err());
        platform.console.output_write(b"later");
        assert_eq!(platform.files.exists(moved), torn);
    });
    assert_eq!(platform.files.read(path).expect("the file stands"), FAULT_FILE);
    platform.faults.restart();
    session_logged(&platform, || {
        platform.files.write(path, b"later").expect("the next process writes");
    });
    assert_eq!(platform.files.read(path).expect("the file stands"), b"later");
}

#[test]
fn full_disk_refuses_every_write_until_a_file_is_removed() {
    let faults = Faults::NONE.with(FaultKind::DiskFull, 1000);
    let platform = platform_faulted(Seed(3), faults);
    let (path, moved) = (Path::new(FAULT_FILE_PATH), Path::new(MOVED_PATH));
    session_logged(&platform, || {
        let code = |result: io::Result<()>| result.err().and_then(|error| error.raw_os_error());
        assert_eq!(code(platform.files.write(moved, FAULT_FILE)), Some(DISK_FULL_CODE));
        platform.faults.rates_set(Faults::NONE);
        assert_eq!(code(platform.files.write(moved, FAULT_FILE)), Some(DISK_FULL_CODE), "the disk is still full");
        platform.files.remove_file(path).expect("a removal needs no room");
        platform.files.write(moved, FAULT_FILE).expect("the removal made room");
    });
}

#[test]
fn simulated_file_system_outside_a_session_draws_no_fault() {
    let files = SimulatedFileSystem::new(Seed(5), Faults::STANDARD);
    files.write(Path::new(FAULT_FILE_PATH), FAULT_FILE).expect("the simulated file system writes");
    for _ in 0..FAULT_READ_COUNT {
        assert_eq!(files.read(Path::new(FAULT_FILE_PATH)).expect("a read outside a session never faults"), FAULT_FILE);
    }
    assert_eq!(files.clock().now_ns(), 0, "no slow read outside a session");
}

#[test]
fn simulated_file_system_read_outside_a_session_leaves_the_fault_draws() {
    let outcomes = |outside_reads: usize| -> Vec<bool> {
        let faults = Faults::NONE.with(FaultKind::ReadError, 300);
        let files = SimulatedFileSystem::new(Seed(3), faults);
        files.write(Path::new(FAULT_FILE_PATH), FAULT_FILE).expect("the simulated file system writes");
        for _ in 0..outside_reads {
            files.read(Path::new(FAULT_FILE_PATH)).expect("a read outside a session never faults");
        }
        let session =
            session_begin(SessionOptions { clock: files.clock(), fault_probe: None, log_level: Level::Error });
        let outcomes = (0..FAULT_READ_COUNT).map(|_| files.read(Path::new(FAULT_FILE_PATH)).is_ok()).collect();
        session.end();
        outcomes
    };
    let reference = outcomes(0);
    assert!(reference.contains(&false), "the seed injects a failing read");
    for outside_reads in [1, 7] {
        assert_eq!(outcomes(outside_reads), reference, "{outside_reads} reads outside the session moved its faults");
    }
}

#[test]
fn simulated_file_system_without_faults_reads_what_it_wrote() {
    let (outcomes, delay_ns) = fault_reads(Seed(5), Faults::NONE);
    assert!(outcomes.iter().all(|outcome| *outcome == Ok(FAULT_FILE.len())));
    assert_eq!(delay_ns, 0);
}

#[test]
fn simulated_file_system_lists_directories_sorted() {
    let files = SimulatedFileSystem::new(Seed(0), Faults::NONE);
    for path in ["/p/b.nl", "/p/a/x.nl", "/p/a/y.nl", "/p.nl", "/q/c.nl"] {
        files.write(Path::new(path), b"").expect("the write succeeds");
    }
    let entries = files.read_dir(Path::new("/p")).expect("/p is a directory");
    assert_eq!(entries, [PathBuf::from("/p/a"), PathBuf::from("/p/b.nl")]);
    assert!(files.exists(Path::new("/p/a")));
    assert!(!files.exists(Path::new("/p/c.nl")));
    assert_eq!(files.read_dir(Path::new("/r")).map_err(|error| error.kind()), Err(io::ErrorKind::NotFound));
    assert!(files.write(Path::new("/p/b.nl/z"), b"").is_err(), "a file is no directory");
    files.remove_file(Path::new("/p/b.nl")).expect("the file is removed");
    assert!(!files.exists(Path::new("/p/b.nl")));
    assert_eq!(files.remove_file(Path::new("/p/b.nl")).map_err(|error| error.kind()), Err(io::ErrorKind::NotFound));
}

/// A read, a listing and `canonicalize` follow a symbolic link, to a file, to a directory and relative to its own
/// directory; `is_symlink` and `remove_file` mean the link itself; a loop is an error.
#[test]
fn file_systems_follow_symbolic_links() {
    let directory = PathBuf::from("target/harness_symlink");
    let real = RealFileSystem::new();
    for name in ["in/file", "in/up", "in/loop", "in/directory", "out/data/kept"] {
        let _absent = real.remove_file(&directory.join(name));
    }
    let simulated = SimulatedFileSystem::new(Seed(0), Faults::NONE);
    for (files, root) in [(&real as &dyn FileSystem, directory.as_path()), (&simulated, Path::new("/p"))] {
        let kept = root.join("out/data/kept");
        files.write(&kept, b"kept").expect("the file writes");
        let link = |target: &str, name: &str| {
            files.symlink(Path::new(target), &root.join(name)).expect("the link is made");
        };
        link("../out/data/kept", "in/file");
        link("../out/data", "in/directory");
        link("loop", "in/loop");
        let canonical = files.canonicalize(&kept).expect("the file exists");
        for name in ["in/file", "in/directory/kept", "in/directory/../data/kept"] {
            assert_eq!(files.read(&root.join(name)).ok(), Some(b"kept".to_vec()), "{name}");
            assert_eq!(files.canonicalize(&root.join(name)).ok().as_ref(), Some(&canonical), "{name}");
        }
        assert_eq!(files.read_dir(&root.join("in/directory")).ok(), Some(vec![root.join("in/directory/kept")]));
        let listed = files.read_dir(&root.join("in")).expect("the directory of links lists");
        assert_eq!(listed, ["directory", "file", "loop"].map(|name| root.join("in").join(name)));
        for (parent, name, kind) in [("in", "loop", EntryKind::Symlink), ("out", "data", EntryKind::Directory)] {
            let entry = DirectoryEntry { path: root.join(parent).join(name), kind };
            assert_eq!(files.entry_kind(&entry.path), Some(kind), "{name}");
            assert_eq!(files.entries(&root.join(parent)).expect("the directory lists").pop(), Some(entry));
        }
        assert_eq!(files.entry_kind(&kept), Some(EntryKind::File));
        assert_eq!(files.entry_kind(&root.join("absent")), None);
        let mut bytes = b"of the file before".to_vec();
        files.read_into(&kept, &mut bytes).expect("the file reads");
        assert_eq!(bytes, b"kept");
        assert!(files.is_symlink(&root.join("in/file")) && !files.is_symlink(&root.join("in/directory/kept")));
        assert!(files.read(&root.join("in/loop")).is_err(), "a link to itself leads nowhere");
        files.remove_file(&root.join("in/file")).expect("the link is removed");
        assert!(files.exists(&kept) && !files.is_symlink(&root.join("in/file")), "the link alone is gone");
    }
}

/// `rename` moves a file in one step onto its target, replacing a file there, on the simulated and the real file
/// system alike; a missing source, a directory target and a file standing in for a directory are errors that move
/// nothing.
#[test]
fn file_systems_rename_onto_a_target_and_refuse_what_cannot_move() {
    let directory = PathBuf::from("target/harness_rename");
    let real = RealFileSystem::new();
    // Without its directories, which `files_remove` would leave, so that the first write and the first rename of every
    // run meet a missing one.
    let removed = Platform::real().processes.run(&ProcessCommand {
        program: "rm".into(),
        arguments: vec!["-rf".to_owned(), directory.to_string_lossy().into_owned()],
        directory: None,
        environment: Vec::new(),
    });
    assert!(removed.is_ok_and(|output| output.code == Some(0)), "the last run's directory is removed");
    assert!(!real.exists(&directory));
    let simulated = SimulatedFileSystem::new(Seed(0), Faults::NONE);
    for (files, root) in [(&real as &dyn FileSystem, directory.as_path()), (&simulated, Path::new("/p"))] {
        let (from, to) = (root.join("cache/main.link"), root.join("bin/main"));
        files.write(&from, b"new").expect("the source writes");
        files.rename(&from, &to).expect("the rename creates the target's directory");
        assert_eq!((files.exists(&from), files.read(&to).ok()), (false, Some(b"new".to_vec())));
        files.write(&from, b"newer").expect("the source writes again");
        files.rename(&from, &to).expect("the rename replaces the target");
        assert_eq!(files.read(&to).ok(), Some(b"newer".to_vec()));
        let missing = files.rename(&from, &to).map_err(|error| error.kind());
        assert_eq!(missing, Err(io::ErrorKind::NotFound), "a missing source moves nothing");
        assert_eq!(files.read(&to).ok(), Some(b"newer".to_vec()));
        files.write(&from, b"a").expect("the source writes");
        assert!(files.rename(&from, &root.join("bin")).is_err(), "a directory is no target");
        assert!(files.rename(&from, &to.join("below")).is_err(), "a file is no directory");
        assert_eq!(files.read(&from).ok(), Some(b"a".to_vec()), "a refused rename keeps its source");
        files.remove_file(&from).expect("the source is removed");
    }
    // The error is that of making the directory, which the linker's report prints, never that of the first try.
    let below_file = directory.join("bin/main/below");
    assert_eq!(real.write(&below_file, b"").map_err(|error| error.kind()), Err(io::ErrorKind::AlreadyExists));
}

/// A relative path names the file below the current directory in every call, on the simulated and the real file system
/// alike: what one spelling writes, moves or removes the other sees, one through `..` too, `read_dir` joins its entries
/// onto the path as given, and the empty path names nothing.
#[test]
fn file_systems_resolve_a_relative_path_against_the_current_directory() {
    let directory = Path::new("target/harness_relative");
    let real = RealFileSystem::new();
    files_remove(&real, directory).expect("the last run's files are removed");
    let checkout = Platform::real().environment.current_directory().expect("the current directory reads");
    let simulated = SimulatedFileSystem::new(Seed(0), Faults::NONE);
    let current = PathBuf::from(SIMULATED_CURRENT_DIRECTORY);
    for (files, current) in [(&real as &dyn FileSystem, checkout), (&simulated, current)] {
        let absolute_directory = current.join(directory);
        let name = current.file_name().expect("the current directory has a name");
        let through_parent = Path::new("..").join(name).join(directory);
        let (absolute, parent) = (absolute_directory.as_path(), through_parent.as_path());
        for (near, far) in [(directory, absolute), (absolute, directory), (parent, absolute), (directory, parent)] {
            files.write(&near.join("a.nl"), b"a").expect("the file writes");
            files.write(&near.join("sub/b.nl"), b"b").expect("the nested file writes");
            assert_eq!(files.read(&far.join("a.nl")).ok(), Some(b"a".to_vec()), "{}", far.display());
            assert!(files.exists(&far.join("a.nl")) && files.exists(&far.join("sub")), "{}", far.display());
            assert_eq!(files.read_dir(far).ok(), Some(vec![far.join("a.nl"), far.join("sub")]));
            assert!(files.write(&far.join("sub"), b"").is_err(), "a directory is no file");
            assert!(files.write(&far.join("a.nl/below"), b"").is_err(), "a file is no directory");
            files.rename(&near.join("a.nl"), &far.join("a.nl")).expect("a rename onto itself keeps the file");
            files.rename(&near.join("a.nl"), &far.join("c.nl")).expect("the file moves");
            assert_eq!(files.read(&near.join("c.nl")).ok(), Some(b"a".to_vec()));
            assert!(!files.exists(&far.join("a.nl")), "the source is gone under both paths");
            files.remove_file(&far.join("c.nl")).expect("the file is removed");
            files.remove_file(&far.join("sub/b.nl")).expect("the nested file is removed");
            assert!(!files.exists(&near.join("c.nl")) && !files.exists(&near.join("sub/b.nl")));
        }
        files.write(&directory.join("a.nl"), b"a").expect("the file writes");
        let entries = files.read_dir(Path::new(".")).expect("the current directory lists");
        assert!(entries.contains(&PathBuf::from("./target")), "{entries:?}");
        let above_root = Path::new("/../..").join(absolute_directory.strip_prefix("/").expect("an absolute path"));
        assert_eq!(files.read(&above_root.join("a.nl")).ok(), Some(b"a".to_vec()), "the root is its own parent");
        let empty = Path::new("");
        assert!(!files.exists(empty), "the empty path names nothing");
        let refusals = [
            files.read(empty).map(|_| ()),
            files.write(empty, b""),
            files.read_dir(empty).map(|_| ()),
            files.rename(&directory.join("a.nl"), empty),
            files.rename(empty, &directory.join("a.nl")),
            files.remove_file(empty),
        ];
        for refusal in refusals {
            assert_eq!(refusal.map_err(|error| error.kind()), Err(io::ErrorKind::NotFound));
        }
        files.remove_file(&directory.join("a.nl")).expect("a refused rename keeps its source");
    }
}

/// Replaces the file at `path`, which holds `before`, by `after`.
fn file_replaced(files: &dyn FileSystem, path: &Path, [before, after]: [&[u8]; 2]) -> io::Result<PathBuf> {
    let replacement = Replacement { path: path.to_path_buf(), before: before.to_vec(), after: after.to_vec() };
    file_replace(files, &replacement).map_err(|failed| failed.error)
}

/// `file_replace` gives a file its new contents and leaves nothing beside it on the simulated and the real file system
/// alike; what cannot be replaced stays as it was, a missing file missing.
#[test]
fn file_systems_replace_a_file_and_leave_nothing_beside_it() {
    let real = RealFileSystem::new();
    let simulated = SimulatedFileSystem::new(Seed(0), Faults::NONE);
    let directories = [Path::new("target/harness_replace"), Path::new("/p")];
    for (files, root) in [&real as &dyn FileSystem, &simulated].into_iter().zip(directories) {
        let path = root.join("main.nl");
        files.write(&path, b"old").expect("the file writes");
        file_replaced(files, &path, [b"old", b"new"]).expect("the file is replaced");
        assert_eq!(files.read(&path).ok(), Some(b"new".to_vec()));
        assert_eq!(files.read_dir(root).ok(), Some(vec![path.clone()]));
        assert!(file_replaced(files, Path::new("/"), [b"old", b"new"]).is_err(), "a directory is no file");
        files.remove_file(&path).expect("the file is removed");
        let missing = file_replaced(files, &path, [b"old", b"new"]).map_err(|error| error.kind());
        assert_eq!(missing, Err(io::ErrorKind::NotFound), "a missing file is not replaced");
        assert!(!files.exists(&path), "nor is it created");
        // The hidden file writes and the directory does not read.
        let beside = root.with_file_name("harness_replace_held");
        let (directory, held) = (beside.join("held"), beside.join("held/main.nl"));
        files.write(&held, b"old").expect("the held file writes");
        assert!(
            file_replaced(files, &directory, [b"old", b"new"]).is_err(),
            "a directory holding a file is not replaced"
        );
        assert_eq!(files.read(&held).ok(), Some(b"old".to_vec()), "a refused replace leaves its target");
        assert_eq!(files.read_dir(&beside).ok(), Some(vec![directory]), "the hidden file is removed");
        files.remove_file(&held).expect("the held file is removed");
    }
}

/// What the real file system syncs, by the counters it adds up: each file once, through the handle that wrote it, and a
/// directory only when asked, once for all its files. One that no sync reaches, as `/proc` or one that does not list, is
/// logged and refuses nothing.
#[cfg(unix)]
#[test]
fn real_file_system_syncs_each_file_and_each_directory_once() {
    const FILES: usize = 6;
    let root = &Path::new(env!("CARGO_TARGET_TMPDIR")).join("syncs_counted");
    let files: Arc<dyn FileSystem> = Arc::new(RealFileSystem::new());
    let paths: Vec<PathBuf> = (0..FILES).map(|index| root.join(format!("{}/{index}.nl", index % 2))).collect();
    for path in &paths {
        files.write(path, b"old").expect("the file writes");
    }
    // What `work` syncs, files and directories, and how often it logs a directory it cannot.
    let synced = |work: &dyn Fn()| {
        let clock = Arc::new(SimulatedClock::new());
        let session = session_begin(SessionOptions { clock, fault_probe: None, log_level: Level::Warn });
        work();
        let trace = session.end();
        let json = serde_json::from_str(&trace.chrome_json("test", Seed(0))).expect("the trace is JSON");
        let total = |counter| chrome_counter_total(&json, counter).unwrap_or(0) as usize;
        let logged = trace.log_lines(usize::MAX);
        let refused = logged.iter().filter(|line| line.contains("files.directory_not_synced")).count();
        [total("files.synced"), total("files.directories_synced"), refused]
    };
    let replaced = synced(&|| {
        for path in &paths {
            file_replaced(files.as_ref(), path, [b"old", b"new"]).expect("the file is replaced");
        }
    });
    assert_eq!(replaced, [FILES, 0, 0]);
    assert_eq!(synced(&|| directories_sync(files.as_ref(), paths.iter()).expect("both directories sync")), [0, 2, 0]);
    let replacements: Vec<_> = paths
        .iter()
        .map(|path| Replacement { path: path.clone(), before: b"new".to_vec(), after: b"later".to_vec() })
        .collect();
    let replacements = Arc::new(replacements);
    let all_replaced =
        synced(&|| files_replace(&files, &ThreadExecutor::new(2), &replacements).expect("every file is replaced"));
    assert_eq!(all_replaced, [2 * FILES, 4, 0], "the old texts are synced too, their names before the first rename");
    let mode_set = |mode: &str| {
        let changed = Platform::real().processes.run(&ProcessCommand {
            program: PathBuf::from("chmod"),
            arguments: vec![mode.into(), root.join("0").to_string_lossy().into_owned()],
            directory: None,
            environment: Vec::new(),
        });
        assert_eq!(changed.map(|output| output.code).ok(), Some(Some(0)), "the directory is the test's");
    };
    mode_set("300");
    let written = synced(&|| {
        file_replaced(files.as_ref(), &paths[0], [b"later", b"last"])
            .expect("a directory that does not list takes a new text");
        directories_sync(files.as_ref(), paths[..1].iter()).expect("nor is its sync an error");
    });
    mode_set("700");
    let is_listed_by_root = written == [1, 1, 0];
    assert!(is_listed_by_root || written == [1, 0, 1], "{written:?}");
    assert_eq!(files.read(&paths[0]).ok(), Some(b"last".to_vec()));
    assert_eq!(synced(&|| files.directory_sync(Path::new("/proc")).expect("a refused sync is no error")), [0, 0, 1]);
    files_remove(files.as_ref(), root).expect("the files are removed");
}

/// A kept old text stands beside its file until someone takes it, so each staged file gets a name that no file has, for
/// one file staged again and for a file of the same directory alike.
#[test]
fn file_systems_stage_over_no_file_beside() {
    let real = RealFileSystem::new();
    let simulated = SimulatedFileSystem::new(Seed(0), Faults::NONE);
    let directories = [&Path::new(env!("CARGO_TARGET_TMPDIR")).join("stage_beside"), Path::new("/p")];
    for (files, directory) in [&real as &dyn FileSystem, &simulated].into_iter().zip(directories) {
        let paths = [directory.join("a.nl"), directory.join("b.nl")];
        for path in &paths {
            files.write(path, b"old").expect("the file writes");
        }
        let staged: Vec<PathBuf> = (0..64_usize)
            .map(|count| files.replace_stage(&paths[count % 2], &[count as u8]).expect("the file stages").beside)
            .collect();
        let kept = (0..64_u8).zip(&staged).filter(|(count, beside)| files.read(beside).ok() == Some(vec![*count]));
        let kept = kept.count();
        let inside = staged.iter().filter(|beside| beside.parent().is_some_and(|parent| parent.ends_with(directory)));
        let inside = inside.count();
        files_remove(files, directory).expect("the files are removed");
        assert_eq!((kept, inside), (64, 64), "each stands whole in the directory of its file: {staged:?}");
    }
}

/// A file name holds 255 bytes, so a file of the longest name is replaced as any other, and both file systems refuse a
/// longer one, of a file or of a directory, wherever a path has it.
#[test]
fn file_systems_replace_the_longest_file_name_and_refuse_a_longer_one() {
    let real = RealFileSystem::new();
    let simulated = SimulatedFileSystem::new(Seed(0), Faults::NONE);
    let directories = [&Path::new(env!("CARGO_TARGET_TMPDIR")).join("longest_name"), Path::new("/p")];
    for (files, directory) in [&real as &dyn FileSystem, &simulated].into_iter().zip(directories) {
        let longest = directory.join("n".repeat(255));
        files.write(&longest, b"old").expect("the longest name writes");
        file_replaced(files, &longest, [b"old", b"new"]).expect("the longest name is replaced");
        assert_eq!(files.read(&longest).ok(), Some(b"new".to_vec()));
        assert_eq!(files.read_dir(directory).ok(), Some(vec![longest.clone()]), "nothing stays beside it");
        for name in ["n".repeat(256), "\u{e9}".repeat(128)] {
            let long = directory.join(name);
            let refusals = [
                files.read(&long).map(|_| ()),
                files.write(&long, b"new"),
                files.write(&long.join("a.nl"), b"new"),
                files.read_dir(&long).map(|_| ()),
                files.remove_file(&long),
                files.rename(&longest, &long),
                files.rename(&long, &longest),
                file_replaced(files, &long, [b"old", b"new"]).map(drop),
                files.canonicalize(&long).map(|_| ()),
            ];
            for (index, refusal) in refusals.into_iter().enumerate() {
                assert_eq!(refusal.map_err(|error| error.kind()), Err(io::ErrorKind::InvalidFilename), "call {index}");
            }
            assert!(!files.exists(&long));
        }
        files_remove(files, directory).expect("the files are removed");
    }
}

/// Every path of one file has one canonical path, on the simulated and the real file system alike, and a path that
/// reaches nothing has none.
#[test]
fn file_systems_canonicalize_every_path_of_a_file_to_one() {
    let root = Platform::real()
        .environment
        .current_directory()
        .expect("the current directory")
        .join("target/harness_canonicalize");
    let real = RealFileSystem::new();
    let simulated = SimulatedFileSystem::new(Seed(0), Faults::NONE);
    for files in [&real as &dyn FileSystem, &simulated] {
        files.write(&root.join("game/main.nl"), b"").expect("the file writes");
        let file = files.canonicalize(&root.join("game/main.nl")).expect("the file has a canonical path");
        for path in ["game/./main.nl", "game/../game/main.nl", "../harness_canonicalize/game/main.nl"] {
            assert_eq!(files.canonicalize(&root.join(path)).ok().as_ref(), Some(&file), "{path}");
        }
        assert_eq!(files.canonicalize(&root.join("game/..")).ok().as_deref(), file.ancestors().nth(2));
        for path in ["gone.nl", "gone/../game/main.nl", "game/main.nl/../main.nl"] {
            assert!(files.canonicalize(&root.join(path)).is_err(), "{path} reaches nothing");
        }
        files.remove_file(&file).expect("the file is removed");
    }
}

#[test]
fn simulated_console_reads_its_input_in_pieces_to_its_end() {
    let console = SimulatedConsole::with_input(b"hello".to_vec());
    let mut buffer = [0; 3];
    assert_eq!((console.input_read(&mut buffer).ok(), &buffer), (Some(3), b"hel"));
    assert_eq!((console.input_read(&mut buffer).ok(), &buffer[..2]), (Some(2), &b"lo"[..]));
    assert_eq!(console.input_read(&mut buffer).ok(), Some(0));
}

#[test]
fn directory_copy_copies_every_file_under_the_directory() {
    let from = SimulatedFileSystem::new(Seed(0), Faults::NONE);
    for (path, bytes) in [("/p/b.nl", b"b" as &[u8]), ("/p/a/x.nl", b"x"), ("/p/a/y/z.nl", b"z"), ("/q/c.nl", b"c")] {
        from.write(Path::new(path), bytes).expect("the write succeeds");
    }
    let to = SimulatedFileSystem::new(Seed(1), Faults::NONE);
    directory_copy(&from, Path::new("/p"), &to, Path::new("/t")).expect("the copy succeeds");
    assert_eq!(to.read_dir(Path::new("/t")).expect("/t lists"), [PathBuf::from("/t/a"), PathBuf::from("/t/b.nl")]);
    assert_eq!(to.read(Path::new("/t/b.nl")).expect("b reads"), b"b");
    assert_eq!(to.read(Path::new("/t/a/x.nl")).expect("x reads"), b"x");
    assert_eq!(to.read(Path::new("/t/a/y/z.nl")).expect("z reads"), b"z");
    assert!(!to.exists(Path::new("/t/c.nl")), "a file outside the directory is not copied");
    let missing = directory_copy(&from, Path::new("/r"), &to, Path::new("/t")).map_err(|error| error.kind());
    assert_eq!(missing, Err(io::ErrorKind::NotFound));
}

#[test]
fn directory_files_lists_every_file_under_the_directory_depth_first() {
    let files = SimulatedFileSystem::new(Seed(0), Faults::NONE);
    for (path, bytes) in [("/p/b.nl", b"b" as &[u8]), ("/p/a/x.nl", b"x"), ("/p/a/y/z.nl", b"z"), ("/q/c.nl", b"c")] {
        files.write(Path::new(path), bytes).expect("the write succeeds");
    }
    let listed = directory_files(&files, Path::new("/p")).expect("/p lists");
    let expected: Vec<PathBuf> = ["/p/a/x.nl", "/p/a/y/z.nl", "/p/b.nl"].iter().map(PathBuf::from).collect();
    assert_eq!(listed, expected);
    let missing = directory_files(&files, Path::new("/r")).map_err(|error| error.kind());
    assert_eq!(missing, Err(io::ErrorKind::NotFound));
}

/// The simulated files `/p/d/d/.../x.nl`, as many directories under `/p` as `depth`.
fn nested_files(depth: usize) -> SimulatedFileSystem {
    let files = SimulatedFileSystem::new(Seed(0), Faults::NONE);
    files.write(Path::new(&format!("/p{}/x.nl", "/d".repeat(depth))), b"x").expect("the write succeeds");
    files
}

#[test]
fn a_tree_nested_past_the_bound_is_an_error_in_every_walk() {
    let below = DIRECTORY_DEPTH_MAX as usize - 1;
    let files = nested_files(below);
    assert_eq!(directory_files(&files, Path::new("/p")).expect("the deepest tree lists").len(), 1);

    let files = nested_files(below + 1);
    let walks = [
        directory_files(&files, Path::new("/p")).map(|_| ()),
        directory_copy(&files, Path::new("/p"), &files, Path::new("/t")),
        files_remove(&files, Path::new("/p")),
    ];
    for walk in walks {
        let error = walk.expect_err("a deeper one does not").to_string();
        assert!(error.contains("nests more than 256 directories"), "{error}");
    }
    assert!(!files.exists(Path::new("/t")), "a copy that fails wrote nothing");
}

#[test]
fn simulated_platform_is_seeded_and_closed() {
    let platform = Platform::simulated(Seed(9), Faults::NONE);
    let again = Platform::simulated(Seed(9), Faults::NONE);
    let mut first = [0; 20];
    let mut second = [0; 20];
    platform.entropy.fill(&mut first);
    again.entropy.fill(&mut second);
    assert_eq!(first, second);
    assert_eq!(platform.clock.now_ns(), 0);
    assert_eq!(platform.environment.thread_count(), 1);
    assert_eq!(platform.environment.variable("PATH"), None);
    let spawned = platform.processes.run(&ProcessCommand {
        program: "cc".into(),
        arguments: Vec::new(),
        directory: None,
        environment: Vec::new(),
    });
    assert!(spawned.is_err(), "the simulated platform spawns no process");
}

/// The programs of a test crash on purpose, so they leave no core dump: the shell started here runs under the one limit
/// at which no collector hears of a crash, 0 where the machine allows none, and still ends by its signal.
#[cfg(target_os = "linux")]
#[test]
fn a_program_of_a_test_leaves_no_core_dump_and_ends_by_its_signal() {
    let script = "while read -r a b c d soft hard e; do [ \"$a $b\" = 'Max core' ] && echo \"$soft $hard\"; done \
                  < /proc/self/limits; kill -ILL $$";
    let command = crate::process::core_limited(&ProcessCommand {
        program: "/bin/sh".into(),
        arguments: vec!["-c".to_owned(), script.to_owned()],
        directory: None,
        environment: Vec::new(),
    });
    let output = Platform::real().processes.run(&command).expect("the shell starts");
    let limits = String::from_utf8(output.stdout).expect("the limits are text");
    assert!(["1 1", "0 0"].contains(&limits.trim()), "the soft and the hard limit: {limits}");
    assert_eq!(output.code, None, "the shell ends by its signal");
}

#[test]
fn simulated_console_captures_both_streams() {
    let console = SimulatedConsole::new();
    console.output_write(b"out ");
    console.error_write(b"error");
    console.output_write(b"put");
    assert_eq!(console.output(), b"out put");
    assert_eq!(console.error(), b"error");
    assert!(!console.output_is_terminal());
}

#[test]
fn ci_full_and_ci_gate_refuse_the_removed_modes() {
    for removed in ["sample", "nightly", ""] {
        let environment = variables(&[("NYA_CI", removed)]);
        let outcomes = [
            std::panic::catch_unwind(|| ci_full(&environment)).map(|_| ()),
            std::panic::catch_unwind(|| ci_gate(&environment)).map(|_| ()),
        ];
        for outcome in outcomes {
            let payload = outcome.expect_err("a value other than fast and full panics");
            let message = payload.downcast_ref::<String>().expect("the panic carries its message");
            assert_eq!(message, &format!("NYA_CI is `{removed}`, and it is one of fast and full"));
        }
    }
}

#[test]
fn ci_full_reads_only_full() {
    for (pairs, full) in [(&[][..], false), (&[("NYA_CI", "fast")], false), (&[("NYA_CI", "full")], true)] {
        assert_eq!(ci_full(&variables(pairs)), full, "{pairs:?}");
    }
}

#[test]
fn seeds_pick_runs_the_fixed_budget_or_nya_seed() {
    let test = SeededTest { target: "harness", name: "seeds_pick_case", seeds_full: 1000 };
    let budget: Vec<Seed> = (0..1000).map(Seed).collect();
    assert_eq!(seeds_pick(&test, &variables(&[])), budget);
    assert_eq!(seeds_pick(&test, &variables(&[("NYA_CI", "fast")])), budget);
    assert_eq!(seeds_pick(&test, &variables(&[("NYA_CI", "full")])), budget);
    assert_eq!(seeds_pick(&test, &variables(&[("NYA_SEED", "42"), ("NYA_CI", "full")])), [Seed(42)]);
    assert_eq!(seeds_pick(&test, &variables(&[("NYA_SEED", "0x10")])), [Seed(16)]);
    let gate: Vec<Seed> = (0..1000 * GATE_SEED_FACTOR).map(Seed).collect();
    assert_eq!(seeds_pick(&test, &variables(&[("NYA_CI", "full"), ("NYA_GATE", "1")])), gate);
    assert_eq!(seeds_pick(&test, &variables(&[("NYA_SEED", "7"), ("NYA_CI", "full"), ("NYA_GATE", "1")])), [Seed(7)]);
}

#[test]
fn ci_gate_reads_full_with_nya_gate_and_multiplies_the_budget() {
    let cases = [
        (&[][..], false),
        (&[("NYA_GATE", "1")], false),
        (&[("NYA_CI", "fast"), ("NYA_GATE", "1")], false),
        (&[("NYA_CI", "full")], false),
        (&[("NYA_CI", "full"), ("NYA_GATE", "0")], false),
        (&[("NYA_CI", "full"), ("NYA_GATE", "1")], true),
    ];
    for (pairs, gate) in cases {
        let environment = variables(pairs);
        assert_eq!(ci_gate(&environment), gate, "{pairs:?}");
        let budget = if gate { 1_000_000 * GATE_INPUT_FACTOR } else { 1_000_000 };
        assert_eq!(ci_budget(1_000_000, &environment), budget, "{pairs:?}");
    }
    assert_eq!(ci_budget(u64::MAX, &variables(&[("NYA_CI", "full"), ("NYA_GATE", "1")])), u64::MAX);
}

#[test]
fn wall_time_clause_runs_only_in_full_on_the_reference_machine() {
    let cases = [
        (&[][..], false),
        (&[("NYA_CI", "fast")], false),
        (&[("NYA_CI", "fast"), ("NYA_REFERENCE", "1")], false),
        (&[("NYA_CI", "full")], false),
        (&[("NYA_CI", "full"), ("NYA_REFERENCE", "0")], false),
        (&[("NYA_CI", "full"), ("NYA_REFERENCE", "1")], true),
    ];
    for (pairs, runs) in cases {
        let mut platform = Platform::simulated(Seed(1), Faults::NONE);
        let console = Arc::new(SimulatedConsole::new());
        platform.environment = Arc::new(variables(pairs));
        platform.console = console.clone();
        assert_eq!(wall_time_clause_runs("clause", &platform), runs, "{pairs:?}");
        let skipped: &[u8] = if runs { b"" } else { b"ci: skip clause wall time\n" };
        assert_eq!(console.output(), skipped, "{pairs:?}");
    }
}

#[test]
fn seeded_run_panics_with_the_replay_line() {
    let test = SeededTest { target: "harness", name: "seeded_run_case", seeds_full: 3 };
    let outcome = std::panic::catch_unwind(|| seeded_run(&test, |seed| Err(format!("case {} fails", seed.0))));
    let payload = outcome.expect_err("a failing case panics");
    let message = payload.downcast_ref::<String>().expect("the panic carries its message");
    assert!(message.contains("fails"), "{message}");
    assert!(message.contains("cargo test --test harness seeded_run_case"), "{message}");
    assert!(message.contains("NYA_SEED="), "{message}");
}

#[test]
fn seeds_order_puts_the_kept_seeds_of_the_test_first_and_each_once() {
    let kept = |test, seed| KeptSeed { target: "harness", test, seed: Seed(seed), found: "a lost write" };
    let rows = [kept("seeds_order_case", 4242), kept("another_case", 3), kept("seeds_order_case", 1)];
    let test = SeededTest { target: "harness", name: "seeds_order_case", seeds_full: 4 };
    assert_eq!(seeds_order(&rows, &test, 4), [4242, 1, 0, 2, 3].map(Seed));
    let elsewhere = SeededTest { target: "fuzz", name: "seeds_order_case", seeds_full: 2 };
    assert_eq!(seeds_order(&rows, &elsewhere, 2), [0, 1].map(Seed));
}

/// A row whose test was renamed or removed would run nowhere and tell nobody.
#[test]
fn kept_seeds_each_name_a_seeded_test() {
    let files = RealFileSystem::new();
    for KeptSeed { target, test, seed, .. } in KEPT_SEEDS {
        let directory = PathBuf::from("tests").join(target);
        let sources = match directory_files(&files, &directory) {
            Ok(sources) => sources,
            Err(_) => vec![directory.with_extension("rs")],
        };
        let named = format!("\"{test}\"");
        let holds = |path: &PathBuf| {
            let source = files.read(path).unwrap_or_else(|error| panic!("{} reads: {error}", path.display()));
            String::from_utf8_lossy(&source).contains(&named)
        };
        assert!(sources.iter().any(holds), "seed {} is kept for {target} {test}, which is no test", seed.0);
    }
}

/// The text `run` panics with.
fn panic_text<Run>(run: Run) -> String
where
    Run: FnOnce() + std::panic::UnwindSafe,
{
    let payload = std::panic::catch_unwind(run).expect_err("the run panics");
    payload.downcast_ref::<String>().expect("the panic carries its message").clone()
}

#[test]
fn seeded_run_names_every_failed_seed_of_its_range() {
    let test = SeededTest { target: "harness", name: "seeded_run_case", seeds_full: 200 };
    let mut judged = 0;
    let told = panic_text(std::panic::AssertUnwindSafe(|| {
        seeded_run(&test, |seed| {
            judged += 1;
            if seed.0 % 60 == 7 { Err("the case fails".to_owned()) } else { Ok(()) }
        });
    }));
    assert_eq!(judged, 200, "a failed seed ends the range");
    assert!(told.contains("\n4 of 200 seeds failed: 7 67 127 187\n"), "{told}");
    let all_failed = panic_text(|| seeded_run(&test, |_| Err("the case fails".to_owned())));
    assert!(all_failed.contains("\n65 of 65 seeds failed: 0 1 2 "), "it counts the seeds it ran: {all_failed}");
    assert!(all_failed.contains(" 63 and more\n"), "{all_failed}");
}

/// The case of seed 1 fails after two sessions: the failure names the build, the last session's log lines and one trace
/// of both, which carries the build and the seed.
#[test]
fn seeded_run_tells_the_build_the_log_and_the_trace_of_a_failed_case() {
    let test = SeededTest { target: "harness", name: "seeded_run_traced_case", seeds_full: 3 };
    let session_logged = |text: &str| {
        let session = session_begin(SessionOptions {
            clock: Arc::new(SimulatedClock::new()),
            fault_probe: None,
            log_level: Level::Info,
        });
        harness::log!(Level::Info, "seeded_run.test", text = text);
        drop(session.end());
    };
    let case = |seed: Seed| {
        session_logged(&format!("first of {}", seed.0));
        session_logged(&format!("second of {}", seed.0));
        if seed.0 == 1 { Err("the case fails".to_owned()) } else { Ok(()) }
    };
    let told = panic_text(|| seeded_run(&test, case));
    let build = told.lines().find_map(|line| line.strip_prefix("build: ")).expect("the failure names its build");
    assert!(build.starts_with("nya commit "), "{told}");
    assert!(told.ends_with("\nlog: info seeded_run.test: second of 1"), "{told}");
    let path = told.lines().find_map(|line| line.strip_prefix("trace: ")).expect("the failure names its trace");
    let files = RealFileSystem::new();
    let trace = files.read(Path::new(path)).expect("the trace is written");
    files.remove_file(Path::new(path)).expect("the test's trace is removed");
    let trace: serde_json::Value = serde_json::from_slice(&trace).expect("the trace is JSON");
    assert_eq!(trace["otherData"], serde_json::json!({ "build": build, "seed": 1 }));
    let texts: Vec<(u64, &str)> = trace["traceEvents"]
        .as_array()
        .expect("a traceEvents array")
        .iter()
        .map(|event| (event["pid"].as_u64().expect("a process"), event["args"]["text"].as_str().expect("a text")))
        .collect();
    assert_eq!(texts, [(1, "first of 1"), (2, "second of 1")]);
}

/// Late seeds fail first and one ends without a message, yet the lowest failing seed is the one told, as one by one.
#[test]
fn seeded_run_parallel_tells_the_lowest_failing_seed() {
    let test = SeededTest { target: "harness", name: "seeded_run_case", seeds_full: 200 };
    let case = |seed: Seed| match seed.0 {
        150 => harness::not_supported("P9"),
        170 => panic!("case 170 panics"),
        40 | 41 | 199 => Err(format!("case {} fails", seed.0)),
        _ => Ok(()),
    };
    for _ in 0..20 {
        let one_by_one = std::panic::catch_unwind(|| seeded_run(&test, case)).expect_err("seed 40 fails");
        let parallel = std::panic::catch_unwind(|| seeded_run_parallel(&test, case)).expect_err("seed 40 fails");
        let told = parallel.downcast_ref::<String>().expect("the panic carries its message");
        assert_eq!(one_by_one.downcast_ref::<String>(), Some(told));
        assert!(told.starts_with("seed 40 failed: case 40 fails\nNYA_SEED=40 "), "{told}");
    }
}

/// The kept seed runs first and fails, and every lower one ends without a message: the kept one is told.
#[test]
fn seeded_runs_tell_a_kept_seed_before_a_lower_one_that_is_not_supported() {
    let KeptSeed { target, test: name, seed: kept, .. } = KEPT_SEEDS[0];
    let test = SeededTest { target, name, seeds_full: 200 };
    let case = move |seed: Seed| {
        if seed == kept { Err("the old failure is back".to_owned()) } else { harness::not_supported("P9") }
    };
    let told = [panic_text(|| seeded_run(&test, case)), panic_text(|| seeded_run_parallel(&test, case))];
    for told in told {
        assert!(told.starts_with(&format!("seed {} failed: the old failure is back\n", kept.0)), "{told}");
        assert!(told.contains(&format!("seeds failed: {} 0 1 2 ", kept.0)), "{told}");
    }
}

#[test]
fn seeded_run_parallel_runs_every_seed_once() {
    let test = SeededTest { target: "harness", name: "seeded_run_case", seeds_full: 200 };
    let seen = Arc::new(Mutex::new(Vec::new()));
    let case_seen = seen.clone();
    seeded_run_parallel(&test, move |seed| {
        case_seen.lock().expect("no case panics").push(seed.0);
        Ok(())
    });
    let mut seen = seen.lock().expect("no case panics").clone();
    seen.sort_unstable();
    let seeds: Vec<u64> = seeds_pick(&test, &RealEnvironment::new()).into_iter().map(|seed| seed.0).collect();
    assert_eq!(seen, seeds);
}

#[test]
fn files_remove_empties_a_tree_and_leaves_what_is_beside_it() {
    let files = SimulatedFileSystem::new(Seed(0), Faults::NONE);
    for path in ["/project/out/a.o", "/project/out/cache/b.o", "/project/out/cache/deep/c.o", "/project/main.nl"] {
        files.write(Path::new(path), b"bytes").expect("the simulated file system writes");
    }
    files_remove(&files, Path::new("/project/out")).expect("the tree is removed");
    assert!(!files.exists(Path::new("/project/out")), "a file under out/ is left");
    assert!(files.exists(Path::new("/project/main.nl")), "a file beside out/ is removed");
    files_remove(&files, Path::new("/project/missing")).expect("a missing directory holds nothing to remove");
}

const WATCH_DIRECTORY: &str = "target/harness_tests/watch";
const WATCH_POLL_DIRECTORY: &str = "target/harness_tests/watch_poll";
/// How long a save may take to arrive as a change: the 1 ms window, or the 1 s poll, well inside on any host.
const WATCH_CHANGE_WAIT_NS: u64 = 5_000_000_000;
/// How long the watch stays quiet after a change for that change to have been one batch.
const WATCH_QUIET_NS: u64 = 100_000_000;
/// Two saves this far apart are two changes under the 1 ms window, whose fold takes about 1.3 ms, and one under a
/// window of 2 ms or more.
const WATCH_SAVE_GAP_NS: u64 = 2_000_000;
/// R-016's debounce window.
const WATCH_WINDOW_NS: u64 = 1_000_000;
/// A polled save arrives within about the poll's second; the idle reference machine allows half a second over it.
const WATCH_POLL_ARRIVAL_NS_MAX: u64 = 1_500_000_000;

/// The changes a save raised: the first within `WATCH_CHANGE_WAIT_NS`, then every one until the watch is quiet for
/// `WATCH_QUIET_NS`. Empty when none arrived.
fn watch_drain(watch: &mut dyn harness::sim::Watch) -> Vec<Vec<PathBuf>> {
    let mut changes = Vec::new();
    let mut wait_ns = WATCH_CHANGE_WAIT_NS;
    while let Some(change) = watch.next(wait_ns).expect("the watch runs") {
        changes.push(change);
        wait_ns = WATCH_QUIET_NS;
    }
    changes
}

/// A save rewriting `file` in place, and the changes it raised: at least one, each naming the file alone.
fn save_in_place(files: &dyn FileSystem, watch: &mut dyn harness::sim::Watch, file: &Path, text: &str) {
    files.write(file, text.as_bytes()).expect("the save is written");
    let changes = watch_drain(watch);
    assert!(!changes.is_empty(), "the save {text:?} arrives as a change");
    for change in &changes {
        assert_eq!(change, &[file.to_path_buf()], "a change of the save {text:?} names the saved file alone");
    }
}

#[test]
fn r016_watcher_folds_each_save_into_one_change_and_watches_on() {
    let platform = Platform::real();
    let root = platform.environment.current_directory().expect("the current directory reads");
    let directory = root.join(WATCH_DIRECTORY);
    let file = directory.join("main.nl");
    let temporary = directory.join("main.nl.save");
    let nested = directory.join("nested").join("inner.nl");
    let files = harness::sim::RealFileSystem::new();
    files.write(&file, b"scope main;\n").expect("the watched file is written");
    files.write(&nested, b"scope inner;\n").expect("the nested file is written");
    let mut watch = files.watch(std::slice::from_ref(&directory), None).expect("the directory is watched");
    assert!(!watch.polling(), "inotify watches the directory, no polling");
    assert_eq!(watch.window_ns(), WATCH_WINDOW_NS, "notify-debouncer-full folds events in a 1 ms window");
    for save in 0..3 {
        save_in_place(&files, watch.as_mut(), &file, &format!("scope main;\n// save {save}\n"));
    }
    files.write(&temporary, b"scope main;\n// renamed save\n").expect("the save's temporary file is written");
    files.rename(&temporary, &file).expect("the temporary file replaces the saved one");
    let changes = watch_drain(watch.as_mut());
    assert!(changes.iter().flatten().any(|path| path == &file), "the rename save arrives naming the file: {changes:?}");
    for change in &changes {
        assert!(
            change.iter().all(|path| path == &file || path == &temporary),
            "a change of the rename save names only the file and its temporary: {changes:?}"
        );
    }
    save_in_place(&files, watch.as_mut(), &file, "scope main;\n// after the rename\n");
    files.write(&nested, b"scope inner;\n// edited\n").expect("the nested save is written");
    assert_eq!(watch.next(WATCH_QUIET_NS).expect("the watch runs"), None, "a directory is watched non-recursively");
    if wall_time_clause_runs("r016_watcher_folds_each_save_into_one_change_and_watches_on", &platform) {
        files.write(&file, b"scope main;\n// one batch\n").expect("the save is written");
        assert_eq!(watch_drain(watch.as_mut()), [vec![file.clone()]], "one save is one change under the 1 ms window");
        files.write(&file, b"scope main;\n// first\n").expect("the first save is written");
        let written_ns = platform.clock.now_ns();
        while platform.clock.now_ns().saturating_sub(written_ns) < WATCH_SAVE_GAP_NS {
            std::hint::spin_loop();
        }
        files.write(&file, b"scope main;\n// second\n").expect("the second save is written");
        assert_eq!(
            watch_drain(watch.as_mut()),
            [vec![file.clone()], vec![file.clone()]],
            "two saves 2 ms apart are two changes under the 1 ms window"
        );
    }
}

#[test]
fn r016_watcher_polls_every_second_once_the_inotify_watch_limit_is_reached() {
    let platform = Platform::real();
    let root = platform.environment.current_directory().expect("the current directory reads");
    let directory = root.join(WATCH_POLL_DIRECTORY);
    let file = directory.join("main.nl");
    let files = harness::sim::RealFileSystem::new();
    files.write(&file, b"scope main;\n").expect("the watched file is written");
    let mut watch = files.watch(std::slice::from_ref(&directory), Some(0)).expect("the directory is polled");
    assert!(watch.polling(), "with no inotify watch left the watcher polls, and says so");
    let saved_ns = platform.clock.now_ns();
    save_in_place(&files, watch.as_mut(), &file, "scope main;\n// a polled save, longer than the first\n");
    let arrival_ns = platform.clock.now_ns().saturating_sub(saved_ns);
    assert!(watch.polling(), "the watch keeps polling");
    save_in_place(&files, watch.as_mut(), &file, "scope main;\n// the next polled save\n");
    if wall_time_clause_runs("r016_watcher_polls_every_second_once_the_inotify_watch_limit_is_reached", &platform) {
        assert!(arrival_ns < WATCH_POLL_ARRIVAL_NS_MAX, "a polled save arrives within about a second: {arrival_ns} ns");
    }
}

/// Two takers of one lock never hold it at once, and what a file system locks for one path leaves another free.
#[test]
fn a_file_lock_has_one_holder_until_it_is_dropped() {
    const LOCK_PATH: &str = "target/harness_lock/one.lock";
    const TAKER_COUNT: usize = 4;
    const TURN_COUNT: usize = 50;
    let real: Arc<dyn FileSystem> = Arc::new(RealFileSystem::new());
    let simulated: Arc<dyn FileSystem> = Arc::new(SimulatedFileSystem::new(Seed(0), Faults::NONE));
    for files in [real, simulated] {
        let held = files.lock(Path::new(LOCK_PATH)).expect("the lock is taken");
        drop(files.lock(Path::new("target/harness_lock/other.lock")).expect("another path's lock is free"));
        drop(held);
        let is_held = AtomicBool::new(false);
        let turns_take = move |()| {
            (0..TURN_COUNT).all(|_| {
                let lock = files.lock(Path::new(LOCK_PATH)).expect("the lock is taken once it is free");
                let is_alone = !is_held.swap(true, Ordering::SeqCst);
                std::thread::yield_now();
                is_held.store(false, Ordering::SeqCst);
                drop(lock);
                is_alone
            })
        };
        let alone = map(&ThreadExecutor::new(TAKER_COUNT), vec![(); TAKER_COUNT], Arc::new(turns_take));
        assert!(alone.iter().all(|taker| matches!(taker, Ok(true))), "two held one lock at once: {alone:?}");
    }
}
