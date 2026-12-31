//! The tests of `crates/cli`, one module per source file: `commands.rs`'s table through `cli::run`, and the `nya`
//! executable of `main.rs` through `$NYA_BIN`.

mod bind_command;
mod commands;
mod executable;
mod fix_command;
mod format_command;
mod passed_tests;
#[path = "../process.rs"]
mod process;
mod queries;
mod test_command;
