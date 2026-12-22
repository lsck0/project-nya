//! The crash funnel, COMPILER_SPEC, The crash funnel: one panic hook and a catch around every command and job lead
//! here, and a report lands in `out/crash/compiler/<hash>.json` with the command, seed, query stack and last 4096
//! events. `not_supported` is the one allowed panic, reported as `not supported yet: P<n>`, exit 2, no report.

use std::path::PathBuf;

use crate::sim::{Platform, Seed};

/// The payload of `not_supported`: the phase that brings what was reached.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct NotSupported(pub &'static str);

/// Ends the current run at something a later phase brings, PROJECT_SPEC, Development.
pub fn not_supported(phase: &'static str) -> ! {
    std::panic::panic_any(NotSupported(phase))
}

/// What a crash report records about the run.
pub struct CrashContext {
    pub command: Vec<String>,
    pub seed: Seed,
    /// The project root, under whose `out/crash/compiler/` the report is written.
    pub root: PathBuf,
}

pub enum Crash {
    NotSupported(&'static str),
    /// A panic: its message and the report written through the platform's files.
    Internal {
        message: String,
        report: PathBuf,
    },
}

/// Installs the one panic hook, in `main`, which keeps a panic's message and location for `catch`.
pub fn hook_install() {
    crate::not_supported("P0")
}

/// Runs `work`, turning a panic into its `Crash` and, but for `NotSupported`, writing its report.
pub fn catch<Output, Work>(_context: &CrashContext, _platform: &Platform, _work: Work) -> Result<Output, Crash>
where
    Work: FnOnce() -> Output + std::panic::UnwindSafe,
{
    crate::not_supported("P0")
}
