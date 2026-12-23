//! The nya CLI, R-001: `cli::process_run` on the real platform, with the metadata `build.rs` records and mimalloc as
//! the allocator of this binary alone, COMPILER_SPEC, Dependencies.

use std::process::ExitCode;

use cli::BuildMetadata;
use harness::sim::Platform;

#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

const BUILD: BuildMetadata = BuildMetadata {
    commit: env!("NYA_BUILD_COMMIT"),
    dirty: matches!(env!("NYA_BUILD_DIRTY").as_bytes(), b"true"),
    built: env!("NYA_BUILD_TIMESTAMP"),
    mode: env!("NYA_BUILD_MODE"),
};

fn main() -> ExitCode {
    ExitCode::from(cli::process_run(&Platform::real(), &BUILD))
}
