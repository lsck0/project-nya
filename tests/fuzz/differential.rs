//! The process and clang helpers of `crates/fuzz/src/differential.rs`, on the simulated platform, which spawns no
//! process, and with the machine's clang.

use std::path::Path;

use fuzz::differential::{Run, clang_link, clang_version_check, process_run};
use harness::sim::{Faults, Platform, Seed};

const BUDGETS_PATH: &str = "benches/budgets.toml";
const SPAWN_REFUSED: &str = "clang did not run: clang: the simulated platform spawns no process";

fn run(stdout: &[u8], exit_code: Option<i32>, stderr: &[u8]) -> Run {
    Run { stdout: stdout.to_vec(), exit_code, stderr: stderr.to_vec() }
}

#[test]
fn run_succeeded_returns_standard_output_on_exit_0() {
    assert_eq!(run(b"out\n", Some(0), b"warning\n").succeeded(Path::new("p")), Ok(b"out\n".to_vec()));
}

#[test]
fn run_succeeded_names_program_status_and_output_otherwise() {
    let failed = run(b"out ", Some(3), b"err\n").succeeded(Path::new("bin/p"));
    assert_eq!(failed, Err("bin/p exited Some(3): out err\n".to_owned()));
    let signalled = run(b"", None, b"").succeeded(Path::new("p"));
    assert_eq!(signalled, Err("p exited None: ".to_owned()));
}

#[test]
fn run_stderr_first_line_is_the_first_line_or_empty() {
    assert_eq!(
        run(b"", Some(101), b"trap: overflow at a.nl:1:2\nmore\n").stderr_first_line(),
        "trap: overflow at a.nl:1:2"
    );
    assert_eq!(run(b"", Some(0), b"").stderr_first_line(), "");
}

#[test]
fn process_run_and_clang_link_say_why_a_process_did_not_run() {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let refused = process_run(&platform, Path::new("clang"), &["--version".to_owned()], Path::new("/"));
    assert_eq!(refused, Err(SPAWN_REFUSED.to_owned()));
    let linked = clang_link(&platform, &[Path::new("/main.c")], Path::new("/main"), Path::new("/"));
    assert_eq!(linked, Err(SPAWN_REFUSED.to_owned()));
}

#[test]
fn clang_version_check_reads_the_llvm_pin_before_running_clang() {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let missing = clang_version_check(&platform);
    assert_eq!(missing, Err(format!("{BUDGETS_PATH}: {BUDGETS_PATH}: no such file or directory")));
    platform.files.write(Path::new(BUDGETS_PATH), b"[tools]\ntree_sitter = \"0.26.9\"\n").expect("the write succeeds");
    assert_eq!(clang_version_check(&platform), Err(format!("{BUDGETS_PATH} pins no llvm under [tools]")));
    platform.files.write(Path::new(BUDGETS_PATH), b"[tools]\nllvm = \"23.1.7\"\n").expect("the write succeeds");
    assert_eq!(clang_version_check(&platform), Err(SPAWN_REFUSED.to_owned()));
}

#[test]
fn clang_links_and_runs_a_c_program_at_the_pinned_release() {
    let platform = Platform::real();
    assert_eq!(clang_version_check(&platform), Ok(()));
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("differential");
    let source = directory.join("main.c");
    let program =
        "#include <stdio.h>\nint main(void) { fputs(\"out\\n\", stdout); fputs(\"err\\n\", stderr); return 3; }\n";
    platform.files.write(&source, program.as_bytes()).expect("the source writes");
    let executable = directory.join("main");
    assert_eq!(clang_link(&platform, &[&source], &executable, &directory), Ok(()));
    let ran = process_run(&platform, &executable, &[], &directory);
    assert_eq!(ran, Ok(run(b"out\n", Some(3), b"err\n")));
}
