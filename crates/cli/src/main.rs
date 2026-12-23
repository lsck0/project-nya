//! The nya CLI, R-001: `cli::process_run` on the real platform, with mimalloc as the allocator of this binary alone,
//! COMPILER_SPEC, Dependencies.

use std::process::ExitCode;

use harness::sim::Platform;

#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> ExitCode {
    ExitCode::from(cli::process_run(&Platform::real()))
}
