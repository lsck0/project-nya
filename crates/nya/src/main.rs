//! The nya CLI, R-001: `cli::process_run` on the real platform, with the metadata `build.rs` records and mimalloc as
//! the allocator of this binary alone, COMPILER_SPEC, Dependencies, a reserve behind it for memory the machine refuses,
//! and LLVM's arena prepared for the first part, which only a binary whose Rust allocator is not the C one may do,
//! COMPILER_SPEC, The memory system.

use std::process::ExitCode;

use cli::BuildMetadata;
use harness::jobs::deep_stack_run;
use harness::sim::Platform;
use nya_native::reserve::ReservedAllocator;
use nya_native::{ArenaSettings, SLICES_PER_THREAD, arena_is_refused, arena_prepare};

#[global_allocator]
static ALLOCATOR: ReservedAllocator<mimalloc::MiMalloc> = ReservedAllocator(mimalloc::MiMalloc);

const BUILD: BuildMetadata = BuildMetadata {
    commit: env!("NYA_BUILD_COMMIT"),
    dirty: matches!(env!("NYA_BUILD_DIRTY").as_bytes(), b"true"),
    built: env!("NYA_BUILD_TIMESTAMP"),
    mode: env!("NYA_BUILD_MODE"),
};

/// The words `off`, `protect`, `forget` and `stats` of this variable choose how LLVM's arena runs: `off` leaves LLVM on
/// the system's allocator, `protect` makes a closed slice unreadable, `forget` leaves LLVM's teardown undone, `stats`
/// prints the arena's counters at the end.
const ARENA_VARIABLE: &str = "NYA_LLVM_ARENA";

/// The workers a run will have: `-compiler_threads`, or the host's count, so that each has a slice of the arena.
fn workers_wanted(platform: &Platform) -> usize {
    let arguments = platform.environment.arguments().unwrap_or_default();
    let flag = arguments.windows(2).find(|pair| pair[0] == "-compiler_threads");
    flag.and_then(|pair| pair[1].parse().ok()).unwrap_or_else(|| platform.environment.thread_count())
}

/// The settings for `threads` workers and the calling thread, from the words of `NYA_LLVM_ARENA`, separated by spaces or
/// commas: `off`, `protect`, `forget` and `stats`; `None` where they say off.
fn arena_settings(words: Option<&str>, threads: usize) -> Option<ArenaSettings> {
    let words = words.unwrap_or_default();
    let holds = |word: &str| words.split([' ', ',']).any(|found| found == word);
    let protect = holds("protect");
    let per_thread = if protect { SLICES_PER_THREAD } else { 1 };
    let slices = u32::try_from((threads + 1) * per_thread).unwrap_or(u32::MAX);
    (!holds("off")).then_some(ArenaSettings { slices, protect, forget: holds("forget"), stats: holds("stats") })
}

fn main() -> ExitCode {
    let platform = Platform::real();
    let words = platform.environment.variable(ARENA_VARIABLE);
    if let Some(settings) = arena_settings(words.as_deref(), workers_wanted(&platform)) {
        arena_prepare(settings);
    }
    let exit_code = deep_stack_run(|| cli::process_run(&platform, &BUILD));
    // The build's trace counts a refusal too, `arena.refused`; code generation then ran on the system's allocator.
    if arena_is_refused() {
        let message = b"nya: LLVM's arena could not be turned on, code generation used the system's allocator\n";
        platform.console.error_write(message);
    }
    ExitCode::from(exit_code)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The words of `NYA_LLVM_ARENA` become slices, `protect` doubling them, and `off` leaves the arena out.
    #[test]
    fn the_words_of_the_arena_become_its_settings() {
        assert_eq!(arena_settings(Some("off"), 4), None);
        let settings = arena_settings(Some("protect,stats"), 4).expect("the arena stays on");
        assert_eq!(settings, ArenaSettings { slices: 10, protect: true, forget: false, stats: true });
        assert_eq!(arena_settings(None, 4).map(|found| found.slices), Some(5));
        assert!(arena_settings(Some("forget"), 4).is_some_and(|found| found.forget));
    }
}
