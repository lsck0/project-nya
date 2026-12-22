//! Holds the version rule of COMPILER_SPEC, Dependencies: the facade builds only over LLVM 23.1.7 exactly, read from
//! the devenv's `$LLVM_SYS_231_PREFIX/bin/llvm-config`, never from `PATH`.

#![allow(clippy::disallowed_methods, clippy::disallowed_types, clippy::disallowed_macros)]

use std::path::{Path, PathBuf};
use std::process::Command;

const LLVM_VERSION: &str = "23.1.7";
const PREFIX_VARIABLE: &str = "LLVM_SYS_231_PREFIX";

/// The version `llvm-config --version` prints, or why it printed none.
fn llvm_version_found(llvm_config: &Path) -> Result<String, String> {
    let output = Command::new(llvm_config)
        .arg("--version")
        .output()
        .map_err(|error| format!("{} did not run: {error}", llvm_config.display()))?;
    if !output.status.success() {
        return Err(format!("{} --version failed", llvm_config.display()));
    }
    String::from_utf8(output.stdout)
        .map(|text| text.trim().to_owned())
        .map_err(|_| format!("{} --version printed no UTF-8", llvm_config.display()))
}

fn main() {
    println!("cargo::rerun-if-env-changed={PREFIX_VARIABLE}");
    let Some(prefix) = std::env::var_os(PREFIX_VARIABLE).filter(|prefix| !prefix.is_empty()) else {
        eprintln!("{PREFIX_VARIABLE} unset: enter the devenv, devenv shell");
        std::process::exit(1);
    };
    let llvm_config = PathBuf::from(prefix).join("bin").join("llvm-config");
    let found = llvm_version_found(&llvm_config).unwrap_or_else(|reason| format!("none ({reason})"));
    if found != LLVM_VERSION {
        eprintln!("LLVM {found} found, {LLVM_VERSION} required: the devenv's LLVM, PROJECT_SPEC Week 1");
        std::process::exit(1);
    }
}
