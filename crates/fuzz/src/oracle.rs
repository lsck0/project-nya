//! The oracle of `engine/oracle/`, R-191, from P3, PROJECT_SPEC, How a module moves: for each ported file
//! `engine/oracle/pins.nc` pins, the commit of the C nyangine it was ported from, built in a worktree of the C
//! repository by the clang linked in the `nya` executable the run names, with `-ffp-contract=off`, R-013, beside the
//! file's probe in nya; each seed's outputs compare as typed values and bit patterns, through the interpreter first
//! and the LLVM build after it. A moved C head never changes a result, since only the pinned commit builds.

use std::path::{Path, PathBuf};

use harness::sim::Platform;

use crate::executors::Executor;

/// Where one oracle run reads and writes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct OracleOptions<'a> {
    /// The `nya` executable whose linked clang builds each C twin and which builds each probe.
    pub nya: &'a Path,
    /// The C nyangine's repository, whose pinned commits are built in worktrees.
    pub nyangine_repository: &'a Path,
    /// `engine/oracle/pins.nc`: each ported file and the C commit it was ported from.
    pub pins_path: &'a Path,
    /// Where the worktrees, the C twins and the probes' builds go.
    pub work_directory: &'a Path,
}

/// One executor's comparison of a probe with its C twin.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ExecutorReport {
    pub executor: Executor,
    /// The seeds whose typed outputs differed from the C twin's, ascending; empty when every seed agreed.
    pub seeds_disagreeing: Vec<u64>,
}

/// One probe's run: the ported file, the commit it compared against and what each executor gave.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ProbeReport {
    /// The ported C file, relative to the C repository's root.
    pub file: String,
    /// The full commit the C twin was built from, the one `pins.nc` pins.
    pub commit: String,
    /// The executable whose linked clang built the C twin, `options.nya`.
    pub compiler: PathBuf,
    /// The clang command line the C twin was built with, one argument per element, the compiler's name first.
    pub compile_arguments: Vec<String>,
    /// The first line of the `--version` text of the clang that built the C twin.
    pub clang_version: String,
    /// The seeds compared.
    pub seeds: u64,
    /// The executors in the order they ran.
    pub executors: Vec<ExecutorReport>,
}

/// Runs every probe `options.pins_path` pins against its C twin; a report per probe, or why the oracle did not run.
pub fn oracle_run(_platform: &Platform, _options: &OracleOptions) -> Result<Vec<ProbeReport>, String> {
    Err("not supported yet: P3".to_owned())
}
