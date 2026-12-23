//! `cargo xtask parent`: red on the parent, PROJECT_SPEC, Development. The parent is `HEAD` while the working tree
//! holds the change, else `HEAD^`; it is checked out in a worktree under `target/` and built with the trunk's
//! `CARGO_TARGET_DIR`, so dependencies are not rebuilt. A listed test of the current phase that fails on the change and
//! passes on the parent is a regression. A test the change adds under `tests/` runs against the parent's code, the
//! change's `tests/` and test targets laid over the parent's tree, and one that passes there is vacuous: it fails the
//! run when the change also touches a source outside `tests/`, a fix or feature whose test never failed, and is
//! reported, `ci: vacuous <test>`, when the change touches only tests; a unit test inside a source file changes with
//! its code, so it has no parent to run against. `./ci fast` checks the tests outside the full tier on the development
//! build, `./ci full` every test, the full tier's in release against the parent's own release `nya`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::trace::{
    Mode, TestFunction, TestTarget, arguments_parse, current_phase, line_print, listed_function, rust_files,
    target_is_full, test_paths, test_targets, test_targets_parse, tests_found,
};
use crate::{Failures, ListedTest, requirements_listed_tests, target_directory, toml_parse};

const WORKTREE_PATH: &str = "target/parent";
const PARENT_BIN_PATH: &str = "target/parent-bin/nya";
const NYA_MAIN_PATH: &str = "crates/cli/src/main.rs";
const TESTS_PATH: &str = "tests";
const MANIFEST_PATH: &str = "Cargo.toml";
/// The roots of the sources a test exercises: a change touching a file under one of them is a fix or feature, so a
/// vacuous test it adds fails the run, honesty rule 2.
const SOURCE_ROOTS: &[&str] = &["crates", "std", "xtask", "fuzz", "editors"];

// ---------------------------------------------------------------------------------------------------- classification

/// The tests a mode checks, and how many of the full tier it leaves to `./ci full`.
pub fn tier_filter<Item>(
    mode: Mode,
    targets: &[TestTarget],
    items: Vec<Item>,
    test: impl Fn(&Item) -> &TestFunction,
) -> (Vec<Item>, usize) {
    let before = items.len();
    let kept: Vec<Item> =
        items.into_iter().filter(|item| mode == Mode::Full || !target_is_full(targets, &test(item).target)).collect();
    let left_out = before - kept.len();
    (kept, left_out)
}

/// The listed tests of the current phase that failed in the run, by id with their function, the candidates for a
/// regression; a listed test outside every target is pushed as a failure.
pub fn regressions_select(
    listed: &[ListedTest],
    current: &str,
    failing: &BTreeSet<String>,
    targets: &[TestTarget],
    failures: &mut Failures,
) -> Vec<(String, TestFunction)> {
    let mut selected = Vec::new();
    for test in listed.iter().filter(|test| test.phase == current && failing.contains(&test.id)) {
        match listed_function(targets, test) {
            Ok(function) => selected.push((test.id.clone(), function)),
            Err(message) => failures.push("parent", &test.id, message),
        }
    }
    selected
}

/// The change's tests the parent lacks. A test is added only when no parent test of its target has the last segment of
/// its name and no parent test has its body, so a test renamed, or moved to another file or module, is not added.
pub fn tests_added(
    change: &BTreeMap<TestFunction, String>,
    parent: &BTreeMap<TestFunction, String>,
) -> Vec<TestFunction> {
    let leaf = |test: &TestFunction| test.name.rsplit("::").next().map(str::to_owned).unwrap_or_default();
    let parent_names: BTreeSet<(String, String)> =
        parent.keys().map(|test| (test.target.clone(), leaf(test))).collect();
    let parent_bodies: BTreeSet<&String> = parent.values().collect();
    change
        .iter()
        .filter(|(test, body)| {
            !parent_names.contains(&(test.target.clone(), leaf(test))) && !parent_bodies.contains(body)
        })
        .map(|(test, _)| test.clone())
        .collect()
}

/// Whether a changed path lies under a source root, outside `tests/`.
pub fn sources_changed(paths: &[String]) -> bool {
    paths.iter().any(|path| SOURCE_ROOTS.iter().any(|root| Path::new(path).starts_with(root)))
}

/// Fails each regression, a candidate that passed on the parent, and each vacuous test, an added one that passed
/// there, when the change touches sources; a change of tests alone gets the report line of each vacuous test, which
/// honesty rule 2 prints without failing the run.
pub fn verdicts_push(
    parent: &str,
    regressions: &[(String, TestFunction)],
    regressions_passed: &BTreeSet<TestFunction>,
    added: &[TestFunction],
    added_passed: &BTreeSet<TestFunction>,
    sources_changed: bool,
    failures: &mut Failures,
) -> Vec<String> {
    for (id, _) in regressions.iter().filter(|(_, test)| regressions_passed.contains(test)) {
        failures.push("parent", id, format!("passes on the parent {parent} and fails on the change"));
    }
    let vacuous = added.iter().filter(|test| added_passed.contains(test));
    if sources_changed {
        for test in vacuous {
            let message = format!("is vacuous, passing on the parent {parent}, and the change touches sources");
            failures.push("parent", test, message);
        }
        return Vec::new();
    }
    vacuous.map(|test| format!("ci: vacuous {test} passes on the parent {parent}")).collect()
}

/// The names `cargo test` reported as `ok` in its output.
pub fn passed_names(stdout: &str) -> BTreeSet<String> {
    stdout.lines().filter_map(|line| line.strip_prefix("test ")?.strip_suffix(" ... ok")).map(str::to_owned).collect()
}

// ----------------------------------------------------------------------------------------------------------- trees

fn git(arguments: &[&str], directory: &Path) -> Result<String, Failures> {
    let output = Command::new("git")
        .args(arguments)
        .current_dir(directory)
        .output()
        .map_err(|error| Failures::one("parent", "git", error))?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr).lines().next().unwrap_or_default().to_owned();
        return Err(Failures::one("parent", format!("git_{}", arguments.first().unwrap_or(&"")), message));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The commit the change is measured against: `HEAD` while the working tree differs from it, else `HEAD^`; `None`
/// only when that commit does not exist. A failing `git status` is an error, never a skip.
fn parent_commit(root: &Path) -> Result<Option<String>, Failures> {
    let dirty = !git(&["status", "--porcelain"], root)?.trim().is_empty();
    let revision = if dirty { "HEAD^{commit}" } else { "HEAD^^{commit}" };
    let output = Command::new("git")
        .args(["rev-parse", "--verify", "--quiet", revision])
        .current_dir(root)
        .output()
        .map_err(|error| Failures::one("parent", "git", error))?;
    Ok(output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned()))
}

/// The tests of the parent commit, read through `git show`, with the parent's own targets and their body hashes.
fn parent_tests(root: &Path, parent: &str) -> Result<BTreeMap<TestFunction, String>, Failures> {
    let show = |path: &str| git(&["show", &format!("{parent}:{path}")], root).ok();
    let Some(manifest) = show(MANIFEST_PATH).and_then(|text| text.parse::<toml::Table>().ok()) else {
        return Ok(BTreeMap::new());
    };
    let targets = test_targets_parse(&manifest).unwrap_or_default();
    let listing = git(&["ls-tree", "-r", "--name-only", "-z", parent, "--", TESTS_PATH], root)?;
    let paths: Vec<String> = listing.split('\0').filter(|path| !path.is_empty()).map(str::to_owned).collect();
    Ok(tests_found(&targets, &rust_files(&paths, show)))
}

/// The paths the change touches against the parent: tracked files that differ from it and untracked ones.
fn changed_paths(root: &Path, parent: &str) -> Result<Vec<String>, Failures> {
    let tracked = git(&["diff", "--name-only", "-z", parent], root)?;
    let untracked = git(&["ls-files", "--others", "--exclude-standard", "-z"], root)?;
    Ok(tracked.split('\0').chain(untracked.split('\0')).filter(|path| !path.is_empty()).map(str::to_owned).collect())
}

/// Checks the parent out at `target/parent` of the root, adding the worktree or resetting the one there.
fn worktree_prepare(root: &Path, parent: &str) -> Result<PathBuf, Failures> {
    let worktree = root.join(WORKTREE_PATH);
    let registered = worktree.join(".git").is_file()
        && git(&["rev-parse", "--show-toplevel"], &worktree)
            .ok()
            .zip(fs::canonicalize(&worktree).ok())
            .is_some_and(|(top, path)| Path::new(top.trim()) == path);
    if registered {
        git(&["checkout", "--quiet", "--force", "--detach", parent], &worktree)?;
        git(&["clean", "--quiet", "-fdx"], &worktree)?;
    } else {
        if worktree.exists() {
            fs::remove_dir_all(&worktree).map_err(|error| Failures::one("parent", WORKTREE_PATH, error))?;
        }
        git(&["worktree", "prune"], root)?;
        git(&["worktree", "add", "--quiet", "--force", "--detach", WORKTREE_PATH, parent], root)?;
    }
    Ok(worktree)
}

/// Lays the change's `tests/` and test targets over the parent's tree, so its tests run against the parent's code.
fn change_tests_overlay(root: &Path, worktree: &Path, paths: &[String]) -> Result<(), Failures> {
    let io = |path: &Path| {
        let location = path.display().to_string();
        move |error| Failures::one("parent", location, error)
    };
    let tests = worktree.join(TESTS_PATH);
    if tests.exists() {
        fs::remove_dir_all(&tests).map_err(io(&tests))?;
    }
    for path in paths {
        let destination = worktree.join(path);
        if let Some(directory) = destination.parent() {
            fs::create_dir_all(directory).map_err(io(directory))?;
        }
        fs::copy(root.join(path), &destination).map_err(io(&destination))?;
    }
    let change_manifest = root.join(MANIFEST_PATH);
    let change_text = fs::read_to_string(&change_manifest).map_err(io(&change_manifest))?;
    let change = toml_parse(MANIFEST_PATH, &change_text)?;
    let parent_manifest = worktree.join(MANIFEST_PATH);
    let text = fs::read_to_string(&parent_manifest).map_err(io(&parent_manifest))?;
    let mut manifest = toml_parse(MANIFEST_PATH, &text)?;
    if let Some(targets) = change.get("test") {
        manifest.insert("test".to_owned(), targets.clone());
    }
    fs::write(&parent_manifest, manifest.to_string()).map_err(io(&parent_manifest))
}

struct Cargo<'a> {
    directory: &'a Path,
    target: &'a Path,
    mode: Mode,
    nya: Option<&'a Path>,
}

impl Cargo<'_> {
    fn run(&self, arguments: &[&str]) -> Result<std::process::Output, Failures> {
        let mut command = Command::new("cargo");
        command
            .args(arguments)
            .current_dir(self.directory)
            .env("CARGO_TARGET_DIR", self.target)
            .env("NYA_CI", self.mode.name());
        // Without a parent `nya`, the change's own binary that `./ci` exported must not stand in for it.
        match self.nya {
            Some(nya) => command.env("NYA_BIN", nya),
            None => command.env_remove("NYA_BIN"),
        };
        command.output().map_err(|error| Failures::one("parent", "cargo", error))
    }

    fn nya_release_build(&self) -> Result<(), Failures> {
        let output = self.run(&["build", "--release", "--package", "cli", "--bin", "nya"])?;
        if output.status.success() {
            return Ok(());
        }
        Err(Failures::one("parent", self.directory.display(), "cargo build --release --package cli --bin nya failed"))
    }

    /// Runs the tests, one `cargo test` per target, the full tier's in release under `./ci full`, and returns those
    /// that passed. A test the tree cannot build or does not have is red there.
    fn tests_run(&self, tests: &[&TestFunction], targets: &[TestTarget]) -> Result<BTreeSet<TestFunction>, Failures> {
        let mut groups: BTreeMap<&str, Vec<&TestFunction>> = BTreeMap::new();
        for test in tests {
            groups.entry(test.target.as_str()).or_default().push(test);
        }
        let mut passed = BTreeSet::new();
        for (target, tests) in groups {
            let mut arguments = vec!["test", "--package", "nya-tests", "--test", target];
            if self.mode == Mode::Full && target_is_full(targets, target) {
                arguments.push("--release");
            }
            arguments.extend(["--", "--exact"]);
            arguments.extend(tests.iter().map(|test| test.name.as_str()));
            let names = passed_names(&String::from_utf8_lossy(&self.run(&arguments)?.stdout));
            passed.extend(tests.into_iter().filter(|test| names.contains(&test.name)).cloned());
        }
        Ok(passed)
    }
}

/// Builds the parent's release `nya` and keeps it apart, then rebuilds the change's, since both land at the shared
/// target directory's `release/nya`.
fn parent_nya_build(parent: &Cargo, change: &Cargo) -> Result<Option<PathBuf>, Failures> {
    if !parent.directory.join(NYA_MAIN_PATH).exists() {
        return Ok(None);
    }
    let io = |error| Failures::one("parent", PARENT_BIN_PATH, error);
    parent.nya_release_build()?;
    let kept = PathBuf::from(PARENT_BIN_PATH);
    if let Some(directory) = kept.parent() {
        fs::create_dir_all(directory).map_err(io)?;
    }
    fs::copy(parent.target.join("release").join("nya"), &kept).map_err(io)?;
    change.nya_release_build()?;
    Ok(Some(fs::canonicalize(&kept).map_err(io)?))
}

pub fn parent_run(arguments: &[String]) -> Result<(), Failures> {
    let arguments = arguments_parse("parent", arguments)?;
    let root = Path::new(".");
    let Some(parent) = parent_commit(root)? else {
        line_print("ci: skip parent the change has no parent commit");
        return Ok(());
    };
    let short = &parent[..parent.len().min(12)];
    let current = current_phase()?;
    let targets = test_targets()?;
    let mut failures = Failures::default();
    let listed = requirements_listed_tests()?;
    let regressions = regressions_select(&listed, &current, &arguments.failing, &targets, &mut failures);
    let paths = test_paths()?;
    let change_found = tests_found(&targets, &rust_files(&paths, |path| fs::read_to_string(path).ok()));
    let added = tests_added(&change_found, &parent_tests(root, &parent)?);
    let (regressions, regressions_left) = tier_filter(arguments.mode, &targets, regressions, |(_, test)| test);
    let (added, added_left) = tier_filter(arguments.mode, &targets, added, |test| test);
    if regressions_left + added_left > 0 {
        let count = regressions_left + added_left;
        line_print(&format!("ci: skip parent {count} tests of the full tier, which ./ci full checks"));
    }
    if regressions.is_empty() && added.is_empty() {
        return failures.into_result();
    }

    let worktree = worktree_prepare(root, &parent)?;
    let current_directory = std::env::current_dir().map_err(|error| Failures::one("parent", "directory", error))?;
    let target = current_directory.join(target_directory());
    let change = Cargo { directory: root, target: &target, mode: arguments.mode, nya: None };
    let mut on_parent = Cargo { directory: &worktree, target: &target, mode: arguments.mode, nya: None };
    let checked = || regressions.iter().map(|(_, test)| test).chain(&added);
    let full_tier = checked().any(|test| target_is_full(&targets, &test.target));
    let nya = if arguments.mode == Mode::Full && full_tier { parent_nya_build(&on_parent, &change)? } else { None };
    on_parent.nya = nya.as_deref();

    let regressed: Vec<&TestFunction> = regressions.iter().map(|(_, test)| test).collect();
    let regressions_passed = on_parent.tests_run(&regressed, &targets)?;
    let mut added_passed = BTreeSet::new();
    let mut sources = false;
    if !added.is_empty() {
        change_tests_overlay(root, &worktree, &paths)?;
        added_passed = on_parent.tests_run(&added.iter().collect::<Vec<_>>(), &targets)?;
        sources = sources_changed(&changed_paths(root, &parent)?);
    }
    let verdicts =
        verdicts_push(short, &regressions, &regressions_passed, &added, &added_passed, sources, &mut failures);
    for line in verdicts {
        line_print(&line);
    }
    failures.into_result()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn function(target: &str, name: &str) -> TestFunction {
        TestFunction { target: target.to_owned(), name: name.to_owned() }
    }

    fn targets() -> Vec<TestTarget> {
        vec![
            TestTarget { name: "cli".into(), path: "tests/cli/main.rs".into(), full: false },
            TestTarget { name: "simulation".into(), path: "tests/simulation/main.rs".into(), full: true },
        ]
    }

    fn listed(id: &str, phase: &str) -> ListedTest {
        let (path, name) = id.split_once("::").expect("a test id has a path");
        ListedTest { id: id.to_owned(), path: path.to_owned(), function: name.to_owned(), phase: phase.to_owned() }
    }

    fn found(tests: &[(&str, &str, &str)]) -> BTreeMap<TestFunction, String> {
        tests.iter().map(|(target, name, body)| (function(target, name), (*body).to_owned())).collect()
    }

    #[test]
    fn tier_filter_leaves_the_full_tier_to_full_mode() {
        let tests = vec![function("cli", "commands::new"), function("simulation", "schedule"), function("cli", "b")];
        let (fast, left_out) = tier_filter(Mode::Fast, &targets(), tests.clone(), |test| test);
        assert_eq!((fast, left_out), (vec![function("cli", "commands::new"), function("cli", "b")], 1));
        let (full, left_out) = tier_filter(Mode::Full, &targets(), tests.clone(), |test| test);
        assert_eq!((full, left_out), (tests, 0));
    }

    #[test]
    fn passed_names_reads_only_ok_lines() {
        let stdout = "running 3 tests\ntest a ... ok\ntest b::c ... FAILED\ntest d ... ignored\ntest e::f ... ok\n";
        assert_eq!(passed_names(stdout).into_iter().collect::<Vec<_>>(), ["a", "e::f"]);
    }

    #[test]
    fn regressions_select_takes_the_current_phase_failing_tests() {
        let listed = [
            listed("tests/cli/commands.rs::r010_now_failing", "P0"),
            listed("tests/cli/commands.rs::r010_now_passing", "P0"),
            listed("tests/cli/commands.rs::r020_later_failing", "P1a"),
            listed("tests/examples.rs::r030_outside", "P0"),
        ];
        let failing: BTreeSet<String> = [
            "tests/cli/commands.rs::r010_now_failing",
            "tests/cli/commands.rs::r020_later_failing",
            "tests/examples.rs::r030_outside",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        let mut failures = Failures::default();
        let selected = regressions_select(&listed, "P0", &failing, &targets(), &mut failures);
        assert_eq!(
            selected,
            [("tests/cli/commands.rs::r010_now_failing".to_owned(), function("cli", "commands::r010_now_failing"))]
        );
        assert_eq!(
            failures.lines,
            ["ci: FAIL parent tests/examples.rs::r030_outside its file belongs to no [[test]] target of Cargo.toml"]
        );
    }

    #[test]
    fn tests_added_ignores_renamed_and_moved_tests() {
        let parent =
            found(&[("cli", "commands::kept", "1"), ("cli", "commands::old_name", "2"), ("cli", "a::moved", "3")]);
        let change = found(&[
            ("cli", "commands::kept", "1"),
            ("cli", "commands::new_name", "2"),
            ("cli", "b::moved", "3x"),
            ("simulation", "moved", "4"),
            ("cli", "commands::fresh", "5"),
        ]);
        assert_eq!(
            tests_added(&change, &parent),
            [function("cli", "commands::fresh"), function("simulation", "moved")]
        );
    }

    #[test]
    fn verdicts_push_fails_regressions_and_reports_vacuous_tests() {
        let regressions = [
            ("tests/cli/commands.rs::r010_a".to_owned(), function("cli", "commands::r010_a")),
            ("tests/cli/commands.rs::r010_b".to_owned(), function("cli", "commands::r010_b")),
        ];
        let added = [function("cli", "commands::fresh"), function("cli", "commands::red")];
        let regressions_passed = BTreeSet::from([function("cli", "commands::r010_a")]);
        let added_passed = BTreeSet::from([function("cli", "commands::fresh")]);
        let regression =
            "ci: FAIL parent tests/cli/commands.rs::r010_a passes on the parent abc123 and fails on the change";
        let mut failures = Failures::default();
        let vacuous =
            verdicts_push("abc123", &regressions, &regressions_passed, &added, &added_passed, false, &mut failures);
        assert_eq!(failures.lines, [regression]);
        assert_eq!(vacuous, ["ci: vacuous cli::commands::fresh passes on the parent abc123"]);
        let mut failures = Failures::default();
        let vacuous =
            verdicts_push("abc123", &regressions, &regressions_passed, &added, &added_passed, true, &mut failures);
        let fresh = "ci: FAIL parent cli::commands::fresh is vacuous, passing on the parent abc123, and the change \
                     touches sources";
        assert_eq!(failures.lines, [regression, fresh]);
        assert!(vacuous.is_empty(), "{vacuous:?}");
    }

    #[test]
    fn sources_changed_reads_only_paths_under_a_source_root() {
        let paths = |list: &[&str]| list.iter().map(|path| (*path).to_owned()).collect::<Vec<_>>();
        assert!(!sources_changed(&paths(&[])));
        assert!(!sources_changed(&paths(&["tests/lex.rs", "docs/PROJECT_SPEC.md", "TODO.md", "benches/budgets.toml"])));
        assert!(!sources_changed(&paths(&["cratesque/lib.rs", "tests/crates/lib.rs"])));
        for source in ["crates/frontend/src/syntax.rs", "std/io.nl", "xtask/src/parent.rs", "fuzz/Cargo.toml"] {
            assert!(sources_changed(&paths(&["tests/lex.rs", source])), "{source}");
        }
    }

    /// A scratch repository under the workspace's `target/`, removed when dropped.
    struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
            // The shared directory goes once no other scratch repository is left in it.
            if let Some(parent) = self.0.parent() {
                let _ = fs::remove_dir(parent);
            }
        }
    }

    fn scratch_git(root: &Path, arguments: &[&str]) {
        let status = Command::new("git")
            .args(["-c", "user.name=xtask", "-c", "user.email=xtask@localhost", "-c", "commit.gpgsign=false"])
            .args(arguments)
            .current_dir(root)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .expect("git runs");
        assert!(status.success(), "git {arguments:?} fails");
    }

    fn scratch_write(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        fs::create_dir_all(path.parent().expect("a file has a directory")).expect("the directory is made");
        fs::write(path, text).expect("the file is written");
    }

    #[test]
    fn parent_commit_worktree_and_overlay_follow_the_change() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../target/xtask-tests")
            .join(format!("parent-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("the scratch directory is made");
        let scratch = Scratch(root.clone());
        let manifest = |name: &str| {
            format!("[package]\nname = \"scratch\"\n\n[[test]]\nname = \"{name}\"\npath = \"tests/{name}.rs\"\n")
        };
        scratch_git(&root, &["init", "--quiet", "--initial-branch=master", "--template="]);
        // The calls under test read the user's configuration; the repository's own keeps its hooks from them.
        scratch_git(&root, &["config", "core.hooksPath", "/dev/null"]);
        scratch_write(&root, ".gitignore", "target/\n");
        scratch_write(&root, MANIFEST_PATH, &manifest("first"));
        scratch_write(&root, "tests/first.rs", "#[test]\nfn one() {}\n");
        scratch_git(&root, &["add", "--all"]);
        scratch_git(&root, &["commit", "--quiet", "--message", "first"]);
        let Ok(None) = parent_commit(&root) else { panic!("a lone commit has no parent") };
        let first = git(&["rev-parse", "HEAD"], &root).map(|sha| sha.trim().to_owned()).unwrap_or_default();

        scratch_write(&root, MANIFEST_PATH, &manifest("second"));
        scratch_write(&root, "tests/second.rs", "#[test]\nfn two() { assert!(true); }\n");
        let Ok(Some(dirty)) = parent_commit(&root) else { panic!("a dirty tree has HEAD as its parent") };
        assert_eq!(dirty, first);
        scratch_git(&root, &["add", "--all"]);
        scratch_git(&root, &["commit", "--quiet", "--message", "second"]);
        let Ok(Some(clean)) = parent_commit(&root) else { panic!("a clean tree has HEAD^ as its parent") };
        assert_eq!(clean, first);

        let Ok(parent_found) = parent_tests(&root, &first) else { panic!("the parent's tests read") };
        assert_eq!(parent_found.keys().cloned().collect::<Vec<_>>(), [function("first", "one")]);

        for _ in 0..2 {
            let Ok(worktree) = worktree_prepare(&root, &first) else { panic!("the worktree is prepared") };
            assert_eq!(worktree, root.join(WORKTREE_PATH));
            assert!(worktree.join("tests/first.rs").is_file() && !worktree.join("tests/second.rs").exists());
            assert!(!worktree.join("stray.txt").exists(), "a reset worktree is cleaned");
            let paths = ["tests/second.rs".to_owned()];
            let Ok(()) = change_tests_overlay(&root, &worktree, &paths) else { panic!("the overlay is laid") };
            assert!(worktree.join("tests/second.rs").is_file() && !worktree.join("tests/first.rs").exists());
            let text = fs::read_to_string(worktree.join(MANIFEST_PATH)).expect("the manifest reads");
            assert!(text.contains("second") && !text.contains("first"), "{text}");
            let Ok(head) = git(&["rev-parse", "HEAD"], &worktree) else { panic!("the worktree has a HEAD") };
            assert_eq!(head.trim(), first);
            scratch_write(&worktree, "stray.txt", "left by a run");
        }

        fs::remove_dir_all(root.join("target")).expect("the worktree is removed");
        let Err(failures) = parent_commit(&root.join("absent")) else { panic!("git status fails outside a tree") };
        assert_eq!(failures.lines.len(), 1);
        drop(scratch);
    }

    /// `crates/cli/build.rs` runs again for every move of the checked out branch, loose or packed, logged or not, from
    /// this worktree or another, and never for another ref: a fetch or another worktree's commit must not compile `cli`
    /// and every bench again.
    #[test]
    fn cli_build_script_watches_no_ref_but_the_checked_out_branch() {
        let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let root = checkout.join("target/xtask-tests").join(format!("build-script-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("the scratch directory is made");
        let scratch = Scratch(root.clone());
        let script = root.join("build-script");
        let compiled = Command::new("rustc")
            .args(["--edition", "2024", "-C", "linker=clang", "-C", "link-arg=-fuse-ld=mold", "-o"])
            .args([&script, &checkout.join("crates/cli/build.rs")])
            .status();
        assert!(compiled.is_ok_and(|status| status.success()), "the build script compiles");
        // What cargo compares: each path of git's the script names and when it was last written.
        let watched = |tree: &Path| {
            let mut run = Command::new(&script);
            for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
                run.env_remove(name);
            }
            let run = run.current_dir(tree).env("PROFILE", "debug").output().expect("it runs");
            assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
            let printed = String::from_utf8_lossy(&run.stdout).into_owned();
            let paths = printed.lines().filter_map(|line| line.strip_prefix("cargo::rerun-if-changed="));
            let paths = paths.filter(|path| path.contains("/.git/")).map(PathBuf::from);
            let written = |path: &Path| fs::metadata(path).and_then(|metadata| metadata.modified());
            paths.map(|path| (written(&path).expect("cargo takes a missing path as changed"), path)).collect::<Vec<_>>()
        };
        for (format, logged) in [("files", "true"), ("files", "false"), ("reftable", "true")] {
            let main = root.join(format!("{format}-{logged}"));
            fs::create_dir_all(&main).expect("the repository's directory is made");
            let format = format!("--ref-format={format}");
            scratch_git(&main, &["init", "--quiet", "--initial-branch=trunk", "--template=", &format]);
            scratch_git(&main, &["config", "core.hooksPath", "/dev/null"]);
            scratch_git(&main, &["config", "core.logAllRefUpdates", logged]);
            scratch_write(&main, "file", "");
            scratch_git(&main, &["add", "--all"]);
            for message in ["first", "second", "third", "fourth"] {
                scratch_git(&main, &["commit", "--quiet", "--allow-empty", "--message", message]);
            }
            let linked = root.join(format!("{format}-{logged}-linked"));
            let linked_name = linked.to_str().expect("a UTF-8 path").to_owned();
            scratch_git(&main, &["worktree", "add", "--quiet", "-b", "side", &linked_name]);
            for (tree, other, branch) in [(&main, &linked, "refs/heads/trunk"), (&linked, &main, "refs/heads/side")] {
                let moves: [(&Path, &[&str]); 7] = [
                    (tree, &["commit", "--quiet", "--allow-empty", "--message", "loose"]),
                    (other, &["update-ref", branch, "HEAD~1"]),
                    (tree, &["reset", "--quiet", "--soft", "HEAD~1"]),
                    (tree, &["commit", "--quiet", "--allow-empty", "--message", "packed"]),
                    (tree, &["commit", "--quiet", "--amend", "--allow-empty", "--message", "amended"]),
                    (tree, &["checkout", "--quiet", "--detach"]),
                    (tree, &["commit", "--quiet", "--allow-empty", "--message", "detached"]),
                ];
                for (index, (from, arguments)) in moves.into_iter().enumerate() {
                    // The first move finds a loose branch, each later one a packed branch.
                    if index > 0 {
                        scratch_git(&main, &["pack-refs", "--all"]);
                    }
                    let before = watched(tree);
                    scratch_git(from, arguments);
                    let written = |(time, path): &(std::time::SystemTime, PathBuf)| {
                        fs::metadata(path).and_then(|now| now.modified()).map_or(true, |now| now != *time)
                    };
                    assert!(before.iter().any(written), "{format} {logged} {arguments:?} writes none of {before:?}");
                }
                scratch_git(tree, &["checkout", "--quiet", branch.trim_start_matches("refs/heads/")]);
            }
            if format == "--ref-format=files" && logged == "true" {
                for packed in [false, true] {
                    if packed {
                        scratch_git(&main, &["pack-refs", "--all"]);
                    }
                    let before = watched(&main);
                    scratch_git(&linked, &["commit", "--quiet", "--allow-empty", "--message", "elsewhere"]);
                    scratch_git(&main, &["update-ref", "refs/remotes/origin/trunk", "HEAD"]);
                    scratch_git(&main, &["update-ref", "refs/tags/tag", "HEAD"]);
                    assert_eq!(watched(&main), before, "another ref's move writes a watched file, packed {packed}");
                }
            }
        }
        drop(scratch);
    }
}
