//! What reads a change with the tools `typos`, `gitleaks` and `rustfmt`, each of them building nothing: the gate over
//! the tree and the unlanded commits, and git's `pre-commit` hook over the files as they are staged.
//!
//! 1. `typos_run` holds the tree's spelling with `misspellings_find`.
//! 2. `gitleaks_run` looks for a secret with `secrets_find`, in every unlanded commit and in the edits.
//! 3. `hook_run` enters the devenv for its tools, lists what is staged, writes it out as staged with `StagedFiles` and
//!    judges it with `staged_check`: `formatting_check`, then the two of the steps before.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Output, Stdio};

use crate::change::{LANDED_REF, REMOTE_MISSING_LINE, commit_resolve};
use crate::ci::{MANIFEST_PATH, environment_enter};
use crate::commands::command_usage;
use crate::traceability::line_print;
use crate::{Failures, arguments_end, toml_parse};

const HOOK_STEP: &str = "hook";
const TYPOS_STEP: &str = "typos";
const GITLEAKS_STEP: &str = "gitleaks";
const PRE_COMMIT: &str = "pre-commit";
const TYPOS_CONFIG_PATH: &str = ".typos.toml";
const RUSTFMT_CONFIG_PATH: &str = ".rustfmt.toml";
const STAGED_ARGUMENTS: &[&str] = &["diff", "--cached", "--name-only", "--diff-filter=ACMRT", "-z"];
const COMMIT_LENGTH_SHOWN: usize = 9;

// ------------------------------------------------------------------------------------------------------------ the gate

/// `typos` fails each misspelled word of the tree that `.typos.toml` does not allow.
pub fn typos_run(arguments: &[String]) -> Result<(), Failures> {
    arguments_end(TYPOS_STEP, arguments)?;
    let root = Path::new(".");
    misspellings_find(root, root)?.into_result()
}

/// `gitleaks` fails each secret in an unlanded commit, one a later commit takes out again among them, and in the edits
/// of the tracked files.
pub fn gitleaks_run(arguments: &[String]) -> Result<(), Failures> {
    arguments_end(GITLEAKS_STEP, arguments)?;
    unlanded_secrets_find(Path::new("."))?.into_result()
}

fn unlanded_secrets_find(root: &Path) -> Result<Failures, Failures> {
    let mut failures = secrets_find(root, &["--staged"])?;
    failures.lines.extend(secrets_find(root, &["--pre-commit"])?.lines);
    if commit_resolve(GITLEAKS_STEP, root, LANDED_REF)?.is_none() {
        line_print(REMOTE_MISSING_LINE);
        return Ok(failures);
    }
    let unlanded = format!("--log-opts={LANDED_REF}..HEAD");
    failures.lines.extend(secrets_find(root, &[&unlanded])?.lines);
    Ok(failures)
}

// ----------------------------------------------------------------------------------------------------------- the tools

/// The misspelled words of the files below `directory`, under the rules of `root`.
fn misspellings_find(root: &Path, directory: &Path) -> Result<Failures, Failures> {
    let config = fs::canonicalize(root.join(TYPOS_CONFIG_PATH));
    let config = config.map_err(|error| Failures::one(TYPOS_STEP, TYPOS_CONFIG_PATH, error))?;
    let mut command = Command::new("typos");
    command.arg("--config").arg(config).args(["--hidden", "--format", "brief", "--color", "never"]);
    if directory != root {
        // The files stand in a directory that git ignores.
        command.arg("--no-ignore");
    }
    let output = output_read(TYPOS_STEP, command.arg(".").current_dir(directory))?;
    let mut failures = Failures::default();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let Some((place, message)) = line.split_once(": error: ") else { continue };
        failures.push(TYPOS_STEP, place.strip_prefix("./").unwrap_or(place), message);
    }
    tool_failure_add(TYPOS_STEP, &output, &mut failures);
    Ok(failures)
}

/// The secrets `gitleaks git` finds in what `scope`, its own argument, names.
fn secrets_find(root: &Path, scope: &[&str]) -> Result<Failures, Failures> {
    let mut command = Command::new("gitleaks");
    command.arg("git").args(scope).args(["--redact", "--no-banner", "--log-level", "error"]);
    command.args(["--report-format", "json", "--report-path", "-"]);
    let output = output_read(GITLEAKS_STEP, command.current_dir(root))?;
    let mut failures = Failures::default();
    let report = serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap_or_default();
    for finding in report.as_array().into_iter().flatten() {
        let text = |name: &str| finding[name].as_str().unwrap_or_default();
        let place = format!("{}:{}", text("File"), finding["StartLine"]);
        let commit = text("Commit").get(..COMMIT_LENGTH_SHOWN).unwrap_or("the edits");
        failures.push(GITLEAKS_STEP, place, format!("holds a secret by the rule {}, in {commit}", text("RuleID")));
    }
    tool_failure_add(GITLEAKS_STEP, &output, &mut failures);
    Ok(failures)
}

fn output_read(step: &str, command: &mut Command) -> Result<Output, Failures> {
    let program = command.get_program().to_string_lossy().into_owned();
    command.output().map_err(|error| Failures::one(step, program, format!("does not start: {error}")))
}

/// A tool that failed and named no finding could not work.
fn tool_failure_add(step: &str, output: &Output, failures: &mut Failures) {
    if output.status.success() || !failures.lines.is_empty() {
        return;
    }
    let printed = String::from_utf8_lossy(&output.stderr).into_owned();
    let message = printed.lines().find(|line| !line.trim().is_empty()).unwrap_or("says nothing").to_owned();
    failures.push(step, "failed", message);
}

// ------------------------------------------------------------------------------------------------------------ the hook

/// `hook pre-commit` fails what the commit about to be made would bring in.
pub fn hook_run(arguments: &[String]) -> Result<ExitCode, Failures> {
    if arguments != [PRE_COMMIT] {
        return Err(Failures::one("xtask", HOOK_STEP, command_usage(HOOK_STEP)));
    }
    if let Some(code) = environment_enter()? {
        return Ok(code);
    }
    staged_check(Path::new("."))?.into_result()?;
    Ok(ExitCode::SUCCESS)
}

/// Judges the files as staged, whatever has been edited in the working tree since. Git hands the hook its index in the
/// environment, which every command here inherits: `git commit --only` makes an index of its own.
fn staged_check(root: &Path) -> Result<Failures, Failures> {
    let staged = StagedFiles::write(root)?;
    let mut failures = Failures::default();
    for path in staged.paths.iter().filter(|path| path.ends_with(".rs")) {
        failures.lines.extend(formatting_check(root, &staged.directory, path)?.lines);
    }
    failures.lines.extend(misspellings_find(root, &staged.directory)?.lines);
    failures.lines.extend(secrets_find(root, &["--staged"])?.lines);
    Ok(failures)
}

/// The staged files, written out below `target/` for as long as this lives.
struct StagedFiles {
    directory: PathBuf,
    paths: Vec<String>,
}

impl StagedFiles {
    fn write(root: &Path) -> Result<Self, Failures> {
        let listed = output_read(HOOK_STEP, Command::new("git").args(STAGED_ARGUMENTS).current_dir(root))?;
        let mut failures = Failures::default();
        tool_failure_add(HOOK_STEP, &listed, &mut failures);
        failures.into_result()?;
        let names = String::from_utf8_lossy(&listed.stdout).into_owned();
        let paths = names.split('\0').filter(|name| !name.is_empty()).map(str::to_owned).collect();

        let name = format!("target/hook-{}", std::process::id());
        let staged = Self { directory: root.join(&name), paths };
        fs::create_dir_all(&staged.directory).map_err(|error| Failures::one(HOOK_STEP, &name, error))?;
        let mut checkout = Command::new("git");
        checkout.args(["checkout-index", "-z", "--stdin", &format!("--prefix={name}/")]).current_dir(root);
        let output = output_with_input(HOOK_STEP, &mut checkout, &listed.stdout)?;
        let mut failures = Failures::default();
        tool_failure_add(HOOK_STEP, &output, &mut failures);
        failures.into_result().map(|()| staged)
    }
}

impl Drop for StagedFiles {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

/// Hands rustfmt the file's text, not its path, from which it would look for the modules the file declares.
fn formatting_check(root: &Path, directory: &Path, path: &str) -> Result<Failures, Failures> {
    let read = |path: PathBuf| fs::read(&path).map_err(|error| Failures::one(HOOK_STEP, path.display(), error));
    let manifest = toml_parse(MANIFEST_PATH, &String::from_utf8_lossy(&read(root.join(MANIFEST_PATH))?))?;
    let edition = manifest.get("workspace").and_then(|workspace| workspace.get("package")?.get("edition")?.as_str());
    let edition = edition.ok_or_else(|| Failures::one(HOOK_STEP, MANIFEST_PATH, "names no edition"))?;
    let text = read(directory.join(path))?;
    let mut failures = Failures::default();
    // Rustfmt asks for a line end in an empty text, though not in an empty file.
    if text.is_empty() {
        return Ok(failures);
    }
    let mut command = Command::new("rustfmt");
    command.args(["--check", "--edition", edition, "--config-path", RUSTFMT_CONFIG_PATH]).current_dir(root);
    let output = output_with_input(HOOK_STEP, &mut command, &text)?;
    // Over a text it is handed, rustfmt prints the difference and still succeeds.
    if output.status.success() && output.stdout.is_empty() {
        return Ok(failures);
    }
    let error = String::from_utf8_lossy(&output.stderr).lines().next().map(str::to_owned);
    failures.push("fmt", path, error.unwrap_or_else(|| "is not formatted".to_owned()));
    Ok(failures)
}

fn output_with_input(step: &str, command: &mut Command, input: &[u8]) -> Result<Output, Failures> {
    let program = command.get_program().to_string_lossy().into_owned();
    let failed = |error: std::io::Error| Failures::one(step, &program, error);
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(failed)?;
    let Some(mut writer) = child.stdin.take() else { return Err(Failures::one(step, &program, "takes no input")) };
    std::thread::scope(|scope| {
        // Beside the reading, so that neither side waits on a full pipe. A program that stops reading says why itself.
        scope.spawn(move || writer.write_all(input));
        child.wait_with_output().map_err(failed)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::change::scratch::{Scratch, write};

    /// A token no service gave out, put together here so that this file holds none.
    fn token_line() -> String {
        format!("token = \"ghp_{}\"\n", "aB3dE6gH9jK2mN5pQ8rS1tU4vW7xY0zA3bC6")
    }

    /// `the`, misspelled here only when it runs.
    fn misspelled_line() -> String {
        format!("t{}h end\n", 'e')
    }

    fn project_create(name: &str) -> Scratch {
        let scratch = Scratch::new(name);
        write(&scratch.0, MANIFEST_PATH, "[workspace.package]\nedition = \"2024\"\n");
        write(&scratch.0, RUSTFMT_CONFIG_PATH, "max_width = 120\n");
        write(&scratch.0, TYPOS_CONFIG_PATH, "[files]\nextend-exclude = [\"tests/**\"]\n");
        write(&scratch.0, ".gitignore", "target/\n");
        scratch.commit("first");
        scratch.git(&["update-ref", LANDED_REF, "HEAD"]);
        scratch
    }

    fn lines(found: Result<Failures, Failures>) -> Vec<String> {
        found.unwrap_or_else(|failures| panic!("the tools work: {:?}", failures.lines)).lines
    }

    #[test]
    fn staged_check_judges_the_files_as_they_are_staged() {
        let scratch = project_create("hook-staged");
        let root = &scratch.0;
        write(root, "src/a.rs", "mod absent;\nfn  a() {}\n");
        write(root, "docs/b.md", &misspelled_line());
        write(root, "tests/c.md", &misspelled_line());
        write(root, "d.toml", &token_line());
        scratch.git(&["add", "--all"]);
        // What is staged goes into the commit, not the repair beside it.
        for path in ["src/a.rs", "docs/b.md", "d.toml"] {
            write(root, path, "");
        }
        let expected = [
            "ci: FAIL fmt src/a.rs is not formatted",
            "ci: FAIL typos docs/b.md:1:1 `teh` should be `the`",
            "ci: FAIL gitleaks d.toml:1 holds a secret by the rule github-pat, in the edits",
        ];
        assert_eq!(lines(staged_check(root)), expected);

        scratch.git(&["add", "--all"]);
        write(root, "docs/b.md", &misspelled_line());
        assert_eq!(lines(staged_check(root)), Vec::<String>::new());
        let left = fs::read_dir(root.join("target")).map(Iterator::count);
        assert_eq!(left.ok(), Some(0), "the files written out are gone");
    }

    #[test]
    fn typos_and_gitleaks_judge_the_tree_and_every_unlanded_commit() {
        let scratch = project_create("hook-tree");
        let root = &scratch.0;
        write(root, "a.md", &misspelled_line());
        write(root, "b.toml", &token_line());
        let commit = scratch.commit("holds a token");
        write(root, "b.toml", "");
        scratch.commit("takes it out again");
        assert_eq!(lines(misspellings_find(root, root)), ["ci: FAIL typos a.md:1:1 `teh` should be `the`"]);
        let place = &commit[..COMMIT_LENGTH_SHOWN];
        let landed = format!("ci: FAIL gitleaks b.toml:1 holds a secret by the rule github-pat, in {place}");
        assert_eq!(lines(unlanded_secrets_find(root)), [landed.as_str()]);
        write(root, "b.toml", &token_line());
        let edited = "ci: FAIL gitleaks b.toml:1 holds a secret by the rule github-pat, in the edits";
        assert_eq!(lines(unlanded_secrets_find(root)), [edited, landed.as_str()]);
    }
}
