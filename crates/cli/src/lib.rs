//! The `nya` command: `cli::run` over the platform of `harness::sim`, which `main.rs`, `nya-sim` and the tests call.

use harness::not_supported;
use harness::sim::Platform;

/// Runs one command line, without the program name, and returns its exit code, R-337.
pub fn run(_arguments: &[String], _platform: &Platform) -> u8 {
    not_supported("P0")
}
