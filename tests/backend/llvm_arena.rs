//! LLVM's arena, `crates/nya_native/src/llvm_arena.rs`, as the binaries that do not ask for it see it: this one names no
//! symbol of `llvm_arena.cpp`, so its `malloc` is glibc's and every part runs on the system's allocator, which keeps the
//! benches and tests that count instructions as they were. What the arena does is tested where it is linked: the unit
//! tests of `nya_native` and the real `nya` in `tests/determinism.rs`, R-378.

use nya_native::{ArenaCounts, ArenaPart, ArenaSettings, arena_counters_take, arena_enable};

/// A binary that links `nya_native` and does not name the arena's table has none: it cannot be turned on, opens no part
/// and counts nothing.
#[test]
fn a_binary_that_does_not_name_the_arena_does_not_have_it() {
    let settings = ArenaSettings { slices: 4, protect: true, forget: false, stats: false };
    assert!(!arena_enable(settings), "this binary linked the arena");
    assert!(ArenaPart::open().is_none());
    assert_eq!(arena_counters_take(), ArenaCounts::default(), "a counter of the arena moved");
}
