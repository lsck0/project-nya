//! Seeds, the generator, the simulated platform's faults and the seed picking of `crates/harness/src/sim.rs`.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use harness::log::Level;
use harness::sim::{
    CiMode, Clock, Console, Faults, FileSystem, GATE_BUDGET_FACTOR, Platform, ProcessCommand, Random, Seed, SeededTest,
    SimulatedConsole, SimulatedEnvironment, SimulatedFileSystem, ci_budget, ci_full, ci_gate, ci_mode, directory_copy, seeded_run,
    seeds_pick,
    splitmix64_next, wall_time_clause_runs,
};
use harness::trace::{SessionOptions, session_begin};

const FAULT_FILE_PATH: &str = "/project/main.nl";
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

#[test]
fn random_xoshiro256_star_star_matches_reference_vectors() {
    let mut random = Random::from_state([1, 2, 3, 4]);
    let outputs: Vec<u64> = (0..4).map(|_| random.next_u64()).collect();
    assert_eq!(outputs, [11_520, 0, 1_509_978_240, 1_215_971_899_390_074_240]);
}

#[test]
fn random_from_seed_seeds_through_splitmix64() {
    let mut state = 0;
    let words = [0; 4].map(|_| splitmix64_next(&mut state));
    assert_eq!(words[0], 0xe220_a839_7b1d_cdaf, "splitmix64's first output from 0");
    let mut expected = Random::from_state(words);
    let mut from_seed = Random::from_seed(Seed(0));
    for _ in 0..16 {
        assert_eq!(from_seed.next_u64(), expected.next_u64());
    }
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
        platform.fault_points_reseed(seed);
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
fn ci_mode_reads_both_modes_as_the_fixed_budget() {
    for pairs in [&[][..], &[("NYA_CI", "fast")], &[("NYA_CI", "full")]] {
        assert_eq!(ci_mode(&variables(pairs)), CiMode::Full, "{pairs:?}");
    }
}

#[test]
fn ci_mode_and_ci_full_refuse_the_removed_modes() {
    for removed in ["sample", "nightly", ""] {
        let environment = variables(&[("NYA_CI", removed)]);
        let outcomes = [
            std::panic::catch_unwind(|| ci_mode(&environment)).map(|_| ()),
            std::panic::catch_unwind(|| ci_full(&environment)).map(|_| ()),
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
    let test = SeededTest { target: "harness", name: "seeds_pick_case", seeds_full: 1000, seeds_nightly: 5000 };
    let budget: Vec<Seed> = (0..1000).map(Seed).collect();
    assert_eq!(seeds_pick(&test, &variables(&[])), budget);
    assert_eq!(seeds_pick(&test, &variables(&[("NYA_CI", "fast")])), budget);
    assert_eq!(seeds_pick(&test, &variables(&[("NYA_CI", "full")])), budget);
    assert_eq!(seeds_pick(&test, &variables(&[("NYA_SEED", "42"), ("NYA_CI", "full")])), [Seed(42)]);
    assert_eq!(seeds_pick(&test, &variables(&[("NYA_SEED", "0x10")])), [Seed(16)]);
    let gate: Vec<Seed> = (0..1000 * GATE_BUDGET_FACTOR).map(Seed).collect();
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
        let budget = if gate { 1_000_000 * GATE_BUDGET_FACTOR } else { 1_000_000 };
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
    let test = SeededTest { target: "harness", name: "seeded_run_case", seeds_full: 3, seeds_nightly: 3 };
    let outcome = std::panic::catch_unwind(|| seeded_run(&test, |seed| Err(format!("case {} fails", seed.0))));
    let payload = outcome.expect_err("a failing case panics");
    let message = payload.downcast_ref::<String>().expect("the panic carries its message");
    assert!(message.contains("fails"), "{message}");
    assert!(message.contains("cargo test --test harness seeded_run_case"), "{message}");
    assert!(message.contains("NYA_SEED="), "{message}");
}
