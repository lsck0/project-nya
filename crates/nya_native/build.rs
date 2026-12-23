//! What each feature of the crate builds over. `llvm` holds the version rule of COMPILER_SPEC, Dependencies: the facade
//! builds only over LLVM 23.1.7 exactly, read from the devenv's `$LLVM_SYS_231_PREFIX/bin/llvm-config`, never from
//! `PATH`. `tree_sitter` builds the grammar of R-007 for the parser differential: the pinned `tree-sitter generate`
//! writes `editors/tree-sitter-nya/src/`, never committed, when it is missing, older than `grammar.js` or stamped by
//! another CLI version, and `cc` compiles its `parser.c` into this crate. `signal` compiles the signal handler's C
//! half, `src/signal.c`. `clang` compiles the C++ shims over the same prefix's clang and links its shared library,
//! COMPILER_SPEC, Dependencies.

#![allow(clippy::disallowed_methods, clippy::disallowed_types, clippy::disallowed_macros)]

#[cfg(feature = "llvm")]
mod llvm {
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

    /// Checks the version and returns the prefix.
    pub fn version_check() -> PathBuf {
        println!("cargo::rerun-if-env-changed={PREFIX_VARIABLE}");
        let Some(prefix) = std::env::var_os(PREFIX_VARIABLE).filter(|prefix| !prefix.is_empty()) else {
            eprintln!("{PREFIX_VARIABLE} unset: enter the devenv, devenv shell");
            std::process::exit(1);
        };
        let prefix = PathBuf::from(prefix);
        let llvm_config = prefix.join("bin").join("llvm-config");
        let found = llvm_version_found(&llvm_config).unwrap_or_else(|reason| format!("none ({reason})"));
        if found != LLVM_VERSION {
            eprintln!("LLVM {found} found, {LLVM_VERSION} required: the devenv's LLVM, PROJECT_SPEC Week 1");
            std::process::exit(1);
        }
        prefix
    }
}

#[cfg(feature = "clang")]
mod clang {
    use std::path::Path;

    const SHIM_PATHS: [&str; 2] = ["src/c_abi.cpp", "src/clang.cpp"];
    /// Where a clang of major version 23 keeps its resource headers under its prefix.
    const RESOURCE_HEADERS: &str = "lib/clang/23/include";
    /// The C library headers the devenv gives, `devenv.nix`.
    const C_LIBRARY_VARIABLE: &str = "NYA_C_LIBRARY_HEADERS";

    /// Compiles the shims, links clang and records the header directories `clang.rs` names.
    pub fn shim_build(prefix: &Path) -> Result<(), String> {
        for path in SHIM_PATHS {
            println!("cargo::rerun-if-changed={path}");
        }
        println!("cargo::rerun-if-env-changed={C_LIBRARY_VARIABLE}");
        let c_library = std::env::var(C_LIBRARY_VARIABLE)
            .map_err(|_| format!("{C_LIBRARY_VARIABLE} unset: enter the devenv, devenv shell"))?;
        println!("cargo::rustc-env=NYA_CLANG_HEADERS={}", prefix.join(RESOURCE_HEADERS).display());
        println!("cargo::rustc-env={C_LIBRARY_VARIABLE}={c_library}");
        cc::Build::new()
            .cpp(true)
            .compiler("clang++")
            .std("c++17")
            // LLVM's own headers warn under the default set.
            .flag("-isystem")
            .flag(prefix.join("include"))
            // The debug information of clang's headers alone is hundreds of megabytes.
            .debug(false)
            .opt_level(2)
            .files(SHIM_PATHS)
            .try_compile("nya-clang")
            .map_err(|error| format!("the clang shims do not compile: {error}"))?;
        println!("cargo::rustc-link-search=native={}", prefix.join("lib").display());
        println!("cargo::rustc-link-lib=dylib=clang-cpp");
        Ok(())
    }
}

#[cfg(feature = "tree_sitter")]
mod grammar {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::SystemTime;

    const GRAMMAR_DIRECTORY: &str = "../../editors/tree-sitter-nya";
    const BUDGETS_PATH: &str = "../../benches/budgets.toml";
    const TOOLS_HEADER: &str = "[tools]";
    /// The `[tools]` key of `benches/budgets.toml` that pins the CLI.
    const TOOL_KEY: &str = "tree_sitter";
    const PROGRAM_NAME: &str = "tree-sitter";
    const PARSER_PATH: &str = "src/parser.c";
    /// The file beside the generated parser naming the CLI version that generated it.
    const STAMP_PATH: &str = "src/tree-sitter-version";

    fn modified(path: &Path) -> Result<SystemTime, String> {
        fs::metadata(path)
            .and_then(|metadata| metadata.modified())
            .map_err(|error| format!("{} has no modification time: {error}", path.display()))
    }

    /// The CLI version `benches/budgets.toml [tools]` pins, read from its `tree_sitter = "<version>"` line, since the
    /// `toml` crate is no dependency of this crate, COMPILER_SPEC, Dependencies.
    fn version_pinned(manifest: &Path) -> Result<String, String> {
        let path = manifest.join(BUDGETS_PATH);
        let text = fs::read_to_string(&path).map_err(|error| format!("{} does not read: {error}", path.display()))?;
        let mut section = "";
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                section = line;
            } else if section == TOOLS_HEADER
                && let Some((key, value)) = line.split_once('=')
                && key.trim() == TOOL_KEY
            {
                let quoted = value.split_once('#').map_or(value, |(before, _)| before).trim();
                return quoted
                    .strip_prefix('"')
                    .and_then(|rest| rest.strip_suffix('"'))
                    .map(str::to_owned)
                    .ok_or_else(|| format!("{} pins {TOOL_KEY} as `{quoted}`, not a quoted version", path.display()));
            }
        }
        Err(format!("{} pins no {TOOL_KEY} under {TOOLS_HEADER}", path.display()))
    }

    /// The `tree-sitter` executable the first directory of `PATH` holding one names.
    fn program_find() -> Result<PathBuf, String> {
        let path = std::env::var_os("PATH").ok_or_else(|| format!("PATH is unset, so no {PROGRAM_NAME} runs"))?;
        std::env::split_paths(&path)
            .map(|directory| directory.join(PROGRAM_NAME))
            .find(|candidate| candidate.is_file())
            .ok_or_else(|| format!("no {PROGRAM_NAME} on PATH"))
    }

    fn tree_sitter(program: &Path, arguments: &[&str], directory: &Path) -> Result<String, String> {
        let output = Command::new(program)
            .args(arguments)
            .current_dir(directory)
            .output()
            .map_err(|error| format!("{} {} did not run: {error}", program.display(), arguments.join(" ")))?;
        if !output.status.success() {
            return Err(format!(
                "{} {} failed: {}",
                program.display(),
                arguments.join(" "),
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    /// Fails unless `program` is the pinned version, which it returns.
    fn version_check(manifest: &Path, program: &Path, grammar: &Path) -> Result<String, String> {
        let pinned = version_pinned(manifest)?;
        let printed = tree_sitter(program, &["--version"], grammar)?;
        if printed.split_whitespace().nth(1) != Some(pinned.as_str()) {
            return Err(format!(
                "{} prints `{}`, and benches/budgets.toml pins {pinned}",
                program.display(),
                printed.trim()
            ));
        }
        Ok(pinned)
    }

    /// Whether `src/parser.c` is missing, older than `grammar.js`, or stamped by a version other than `pinned`.
    fn parser_stale(grammar: &Path, pinned: &str) -> Result<bool, String> {
        let parser = grammar.join(PARSER_PATH);
        if !parser.exists() || modified(&parser)? < modified(&grammar.join("grammar.js"))? {
            return Ok(true);
        }
        Ok(fs::read_to_string(grammar.join(STAMP_PATH)).map_or(true, |stamp| stamp.trim() != pinned))
    }

    /// Runs `tree-sitter generate` with the pinned CLI when the generated parser is stale, and stamps its version.
    fn parser_generate(manifest: &Path, grammar: &Path) -> Result<(), String> {
        let program = program_find()?;
        println!("cargo::rerun-if-changed={}", program.display());
        let pinned = version_check(manifest, &program, grammar)?;
        if !parser_stale(grammar, &pinned)? {
            return Ok(());
        }
        tree_sitter(&program, &["generate"], grammar)?;
        let stamp = grammar.join(STAMP_PATH);
        fs::write(&stamp, format!("{pinned}\n")).map_err(|error| format!("{} does not write: {error}", stamp.display()))
    }

    /// Generates the grammar's parser when it is stale and compiles its `parser.c` into this crate.
    pub fn parser_build() -> Result<(), String> {
        let manifest =
            PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").map_err(|error| format!("no manifest: {error}"))?);
        let grammar = manifest.join(GRAMMAR_DIRECTORY);
        // Only inputs: the script writes `src/` itself, so watching it would rerun the script and recompile `parser.c`
        // after every generate. A new pin comes with a new CLI binary, which `parser_generate` watches.
        println!("cargo::rerun-if-env-changed=PATH");
        println!("cargo::rerun-if-changed={}", grammar.join("grammar.js").display());
        parser_generate(&manifest, &grammar)?;
        let source = grammar.join("src");
        cc::Build::new()
            .include(&source)
            .file(source.join("parser.c"))
            .std("c11")
            .warnings(false)
            .try_compile("tree-sitter-nya")
            .map_err(|error| format!("parser.c does not compile: {error}"))
    }
}

#[cfg(feature = "signal")]
mod signal {
    const SOURCE: &str = "src/signal.c";

    /// Compiles the handler, optimized in every profile: the devenv's cc defines _FORTIFY_SOURCE, which -O0 refuses.
    pub fn handler_build() -> Result<(), String> {
        println!("cargo::rerun-if-changed={SOURCE}");
        cc::Build::new()
            .opt_level(2)
            .file(SOURCE)
            .warnings_into_errors(true)
            .try_compile("nya_signal")
            .map_err(|error| format!("{SOURCE} does not compile: {error}"))
    }
}

fn main() -> Result<(), String> {
    // Without a feature there is nothing to build, and no directive would rerun the script on every source change.
    println!("cargo::rerun-if-changed=build.rs");
    #[cfg(all(feature = "llvm", not(feature = "clang")))]
    llvm::version_check();
    #[cfg(feature = "signal")]
    signal::handler_build()?;
    #[cfg(feature = "clang")]
    clang::shim_build(&llvm::version_check())?;
    #[cfg(feature = "tree_sitter")]
    grammar::parser_build()?;
    Ok(())
}
