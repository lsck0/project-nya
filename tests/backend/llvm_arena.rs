//! LLVM's arena, `crates/nya_native/src/llvm_arena.rs`, as the binaries that do not ask for it see it: this one names no
//! symbol of `llvm_arena.cpp`, so its `malloc` is glibc's and every part runs on the system's allocator, which keeps the
//! benches and tests that count instructions as they were. What the arena does is tested where it is linked: the unit
//! tests of `nya_native` and the real `nya` in `tests/determinism.rs`, R-378.

use harness::sim::{Platform, ProcessCommand};
use nya_native::{ArenaCounts, ArenaPart, ArenaSettings, arena_counters_take, arena_enable};

/// Set in the process the test starts of itself: the counters are the process's, and another test's build takes them.
const CHILD_VARIABLE: &str = "NYA_ARENA_TEST_CHILD";
const TEST_NAME: &str = "llvm_arena::a_binary_that_does_not_name_the_arena_does_not_have_it";

/// A binary that links `nya_native` and does not name the arena's table has none: it cannot be turned on, opens no part
/// and counts the refusal alone.
#[test]
fn a_binary_that_does_not_name_the_arena_does_not_have_it() {
    let platform = Platform::real();
    if platform.environment.variable(CHILD_VARIABLE).is_none() {
        let command = ProcessCommand {
            program: platform.environment.executable_path().expect("the test has a path"),
            arguments: ["--exact", TEST_NAME, "--test-threads=1"].map(str::to_owned).into(),
            directory: None,
            environment: vec![(CHILD_VARIABLE.to_owned(), "1".to_owned())],
        };
        let output = platform.processes.run(&command).expect("the test runs itself");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert_eq!(output.code, Some(0), "{stdout}");
        assert!(stdout.contains("1 passed"), "the child ran another test: {stdout}");
        return;
    }
    let settings = ArenaSettings { slices: 4, protect: true, forget: false, stats: false };
    assert!(!arena_enable(settings), "this binary linked the arena");
    assert!(ArenaPart::open().is_none());
    let counts = ArenaCounts { refused: 1, ..ArenaCounts::default() };
    assert_eq!(arena_counters_take(), counts, "another counter of the arena moved");
}
