//! What a failed test of a gate's run said: its panic beside the failure, and all of its output in a file.
//!
//! 1. `failed_tests_read` takes each failed test and what it printed out of what `cargo test` wrote.
//! 2. `reason_lines` picks the lines that say why it failed.
//! 3. `output_keep` writes the whole output to a file under `target/`, whose path the gate prints.

use std::fs;
use std::path::Path;

use crate::ci::{TARGET_LINE, result_line_parse};

const OUTPUT_PATH: &str = "target/ci-failed";

/// `target` is the executable that ran it, without cargo's hash, and `output` is empty where nothing it said is known.
pub struct FailedTest {
    pub target: String,
    pub name: String,
    pub output: String,
}

/// The tests that failed in the processes of one `cargo test`, in order. libtest prints every result of a process
/// first, then a `---- <name> stdout ----` block for each failed test, then the names of them all under `failures:`.
pub fn failed_tests_read(stdout: &str) -> Vec<FailedTest> {
    let mut failed: Vec<FailedTest> = Vec::new();
    let mut target = String::new();
    let mut block_test: Option<usize> = None;
    let mut lines = stdout.lines().peekable();
    while let Some(line) = lines.next() {
        if let Some(started) = line.strip_prefix(TARGET_LINE) {
            target = started_target_name(started).to_owned();
            block_test = None;
            continue;
        }
        if let Some(name) = block_header_parse(line)
            && let Some(index) = failed.iter().rposition(|test| test.name == name)
        {
            block_test = Some(index);
            continue;
        }
        let names_follow = lines.peek().is_some_and(|next| next.starts_with("    "));
        if line == "failures:" && names_follow {
            block_test = None;
            continue;
        }
        // A result inside a block is one the test itself printed, of a test run it started.
        if let Some(index) = block_test {
            failed[index].output.push_str(line);
            failed[index].output.push('\n');
            continue;
        }
        if let Some(result) = result_line_parse(line)
            && !result.passed
        {
            failed.push(FailedTest { target: target.clone(), name: result.name.to_owned(), output: String::new() });
        }
    }
    failed
}

/// The name of the executable in `<package> <executable>-<hash>`.
fn started_target_name(started: &str) -> &str {
    let executable = started.rsplit(' ').next().unwrap_or(started);
    executable.rsplit_once('-').map_or(executable, |(name, _hash)| name)
}

fn block_header_parse(line: &str) -> Option<&str> {
    line.strip_prefix("---- ")?.strip_suffix(" stdout ----")
}

/// The first `count` lines of the test's own panic, its place in front, without the backtrace; of another thread's
/// where its own did not panic, and the last lines it wrote where none did.
pub fn reason_lines(test: &FailedTest, count: usize) -> Vec<&str> {
    let lines: Vec<&str> = test.output.lines().filter(|line| !line.trim().is_empty()).collect();
    let own_thread = format!("thread '{}' ", test.name);
    let is_panic = |line: &&str| line.starts_with("thread '") && line.contains(" panicked at ");
    let own_panic = lines.iter().rposition(|line| is_panic(line) && line.starts_with(&own_thread));
    let Some(panic) = own_panic.or_else(|| lines.iter().rposition(is_panic)) else {
        return lines[lines.len().saturating_sub(count)..].to_vec();
    };
    let panic_ends =
        |line: &str| line == "stack backtrace:" || line == "failures:" || line.starts_with("note: run with ");
    lines[panic..].iter().copied().take_while(|line| !panic_ends(line)).take(count).collect()
}

/// Writes what the test printed to a file of its own, which the next failure of the same test replaces, and gives its
/// path from the root.
pub fn output_keep(root: &Path, step: &str, test: &FailedTest) -> std::io::Result<String> {
    let path = format!("{OUTPUT_PATH}/{step}-{}-{}.txt", test.target, test.name.replace("::", "-"));
    fs::create_dir_all(root.join(OUTPUT_PATH))?;
    fs::write(root.join(&path), &test.output)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failed_test(output: &str) -> FailedTest {
        FailedTest { target: "t".to_owned(), name: "a::b".to_owned(), output: output.to_owned() }
    }

    #[test]
    fn failed_tests_read_gives_each_process_its_own_blocks() {
        let stdout = "ci: ran one t-0a\ntest a ... FAILED\ntest b ... ok\ntest c ... FAILED\n\nfailures:\n\n\
                      ---- a stdout ----\ninner run\ntest d ... FAILED\nfailures:\n\n\n---- c stdout ----\nfrom c\n\n\
                      \nfailures:\n    a\n    c\n\ntest result: FAILED.\n\
                      ci: ran two u-v-0b\ntest a ... FAILED\nfailures:\n\n---- a stdout ----\nsecond\n\nfailures:\n    a\n";
        let read: Vec<[String; 3]> =
            failed_tests_read(stdout).into_iter().map(|test| [test.target, test.name, test.output]).collect();
        let expected = [
            ["t", "a", "inner run\ntest d ... FAILED\nfailures:\n\n\n"],
            ["t", "c", "from c\n\n\n"],
            ["u-v", "a", "second\n\n"],
        ];
        assert_eq!(read, expected.map(|test| test.map(str::to_owned)));
    }

    #[test]
    fn reason_lines_prefer_the_tests_own_panic() {
        let output = "thread 'a::b' (1) panicked at x.rs:1:2:\nleft\n\nright\nnote: run with `RUST_BACKTRACE=1`\n\
                      thread 'worker' (2) panicked at y.rs:3:4:\nlater\nstack backtrace:\n   0: main\n";
        let own = failed_test(output);
        assert_eq!(reason_lines(&own, 12), ["thread 'a::b' (1) panicked at x.rs:1:2:", "left", "right"]);
        assert_eq!(reason_lines(&own, 1).len(), 1);
        let other = FailedTest { name: "c".to_owned(), ..own };
        assert_eq!(reason_lines(&other, 12), ["thread 'worker' (2) panicked at y.rs:3:4:", "later"]);
        assert_eq!(reason_lines(&failed_test("one\ntwo\nthree\n"), 2), ["two", "three"]);
        assert!(reason_lines(&failed_test(""), 2).is_empty());
    }
}
