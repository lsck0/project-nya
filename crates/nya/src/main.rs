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
/// commas: `off`, `protect`, `forget` and `stats`; `None` where they say off, and any other word as the error.
fn arena_settings(words: Option<&str>, threads: usize) -> Result<Option<ArenaSettings>, &str> {
    let mut is_off = false;
    let mut settings = ArenaSettings { slices: 0, protect: false, forget: false, stats: false };
    for word in words.unwrap_or_default().split([' ', ',']).filter(|word| !word.is_empty()) {
        match word {
            "off" => is_off = true,
            "protect" => settings.protect = true,
            "forget" => settings.forget = true,
            "stats" => settings.stats = true,
            unknown => return Err(unknown),
        }
    }
    let per_thread = if settings.protect { SLICES_PER_THREAD } else { 1 };
    settings.slices = u32::try_from((threads + 1) * per_thread).unwrap_or(u32::MAX);
    Ok((!is_off).then_some(settings))
}

fn main() -> ExitCode {
    let platform = Platform::real();
    let words = platform.environment.variable(ARENA_VARIABLE);
    match arena_settings(words.as_deref(), workers_wanted(&platform)) {
        Ok(Some(settings)) => arena_prepare(settings),
        Ok(None) => {}
        Err(word) => {
            let taken = "it takes off, protect, forget and stats";
            platform.console.error_write(format!("nya: {ARENA_VARIABLE} has no word `{word}`: {taken}\n").as_bytes());
            return ExitCode::from(cli::EXIT_USAGE);
        }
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
        let plain = ArenaSettings { slices: 5, protect: false, forget: false, stats: false };
        assert_eq!(arena_settings(None, 4), Ok(Some(plain)));
        assert_eq!(arena_settings(Some("off"), 4), Ok(None));
        let protected = ArenaSettings { slices: 10, protect: true, stats: true, ..plain };
        assert_eq!(arena_settings(Some("protect, stats"), 4), Ok(Some(protected)));
        assert_eq!(arena_settings(Some("forget"), 4), Ok(Some(ArenaSettings { forget: true, ..plain })));
        assert_eq!(arena_settings(Some("stats protct"), 4), Err("protct"));
    }
}
