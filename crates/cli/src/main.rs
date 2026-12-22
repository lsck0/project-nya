//! The nya CLI, R-001: reads its arguments through `Environment` and runs them through `cli::run` on the real platform,
//! with mimalloc as the allocator of this binary alone, COMPILER_SPEC, Dependencies.

use std::process::ExitCode;

use harness::sim::Platform;

#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> ExitCode {
    harness::crash::hook_install();
    let platform = Platform::real();
    let arguments = match platform.environment.arguments() {
        Ok(arguments) => arguments,
        Err(error) => {
            platform.console.error_write(format!("nya: {error}\n").as_bytes());
            return ExitCode::from(cli::EXIT_USAGE);
        }
    };
    ExitCode::from(cli::run(&arguments, &platform))
}
