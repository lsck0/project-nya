//! The port probes' C twins until P3's oracle takes them over, PROJECT_SPEC, Plan: a nyangine C file ported by R-190's
//! table, built with the devenv's `clang` and `-ffp-contract=off` from the nyangine repository at the commit it was
//! ported from, driven by a C program that writes the bits of its outputs, R-191.

use std::path::Path;

use harness::not_supported;
use harness::sim::Platform;

/// The nyangine repository the probes' C twins build from, PROJECT_SPEC, What exists.
pub const NYANGINE_REPOSITORY: &str = "/home/luca/projects/nyangine";

/// One port probe: the nyangine C file a `std` module was ported from, its commit, and the driver of its C twin.
pub struct Probe<'a> {
    /// The ported file, relative to the nyangine repository.
    pub file: &'a str,
    /// The full nyangine commit the file was ported from, the one its twin builds.
    pub commit: &'a str,
    /// The C source of the driver: it includes the file's header, calls it and writes its outputs' bits to standard
    /// output.
    pub driver: &'a str,
}

/// What one run of a C twin gave: the first line `clang --version` printed, the arguments `clang` compiled the file
/// and the driver with, and the driver's standard output.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TwinRun {
    pub clang_version: String,
    pub compile_arguments: Vec<String>,
    pub stdout: Vec<u8>,
}

/// Builds `probe`'s C twin under `directory` from `NYANGINE_REPOSITORY` at `probe.commit`, the file and the driver
/// compiled with the devenv's `clang` and `-ffp-contract=off`, runs it to its end, and gives its output, or why it did
/// not build or did not exit 0. A compile whose arguments lack `-ffp-contract=off` is an `Err`: the oracle never
/// compares against a build without the flag, R-191.
pub fn twin_run(_platform: &Platform, _probe: &Probe, _directory: &Path) -> Result<TwinRun, String> {
    not_supported("P1b")
}
