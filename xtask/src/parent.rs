//! `cargo xtask parent`: red on the parent, PROJECT_SPEC, Development. It runs tests on the commit before the change,
//! to tell a regression from a test that was red already, and a test that proves something from one that does not.
//!
//! The parent is the change's, as `parent_commit` finds it. `ParentComparison::tests_compare` runs these steps:
//!
//! 1. With `--tier full` alone, `change_full_tier_run` runs the full tier's listed tests on the change; otherwise
//!    `cargo xtask ci` names those that failed.
//! 2. `candidates_select` picks the listed tests that failed and the tests the change adds under `tests/`.
//! 3. `worktree_prepare` checks the parent out under `target/`, and `workspace_nya_build` builds its `nya` where a test
//!    runs it, both into a target directory of the parent's own.
//! 4. `regressions_find` runs each failed test on the parent, in the build it failed in. One that passes there is a
//!    regression, of whatever phase, unless a dated Decisions entry the change adds names it. After `cargo xtask ci
//!    fast` a test that the parent's list marks `slow_while_open` too is left out: it was red there or stopped, and it
//!    may run for minutes.
//! 5. `vacuous_tests_find` lays the change's `tests/` over the parent with `change_tests_overlay` and runs the added
//!    tests. One that passes there is vacuous: a failure when the change also touches a source outside `tests/`, a fix
//!    or feature whose test never failed, and else only the line `ci: vacuous <test>`.
//!
//! `cargo xtask ci fast` checks the tests outside the full tier on the development build. `cargo xtask ci full` checks
//! every test, each build's with the parent's own `nya` of that build. `cargo xtask parent --tier full`
//! checks the full tier alone, which a landing on `cargo xtask ci fast` has not run, on the development build and with
//! the fast budgets.
//!
//! What it cannot see: a unit test inside a source file changes with its code, so it has no parent to run against. One
//! tree is judged against one commit: a test that an unlanded commit turned green and a later one broke is red on the
//! parent, so only the mark that a run gave its row, `passes`, makes it fail; and at `origin/master` itself only the
//! last commit's tests are judged, not those of a commit pushed with it.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use crate::change::{Change, Decisions, file_in_commit, git};
use crate::ci::{
    ALONE_LIMIT, SHUTTLE_FLAGS, TOGETHER_LIMIT, environment_enter, nya_build_arguments, stderr_lines_last,
    tests_packages,
};
use crate::traceability::{
    FailingTests, Mode, TestFunction, TestTarget, arguments_parse, line_print, listed_function, manifest_names,
    rust_files, target_is_full, target_runs_in_release, test_paths, test_targets, test_targets_parse, tests_found,
};
use crate::{
    Failures, ListedTest, REQUIREMENTS_PATH, SlowMark, file_read, listed_tests_parse, requirements_listed_tests,
    target_directory, toml_parse,
};

const WORKTREE_PATH: &str = "target/parent";
/// Where the parent is built, under the target directory. Cargo names what it builds by a package's path in its
/// workspace and takes a source older than that for built, so in one directory each tree would be given the other's
/// code.
const PARENT_TARGET: &str = "parent-build";
const TESTS_PATH: &str = "tests";
const MANIFEST_PATH: &str = "Cargo.toml";
/// The roots of the sources a test exercises: a change touching a file under one of them is a fix or feature, so a
/// vacuous test it adds fails the run, honesty rule 2.
const SOURCE_ROOTS: &[&str] = &["crates", "lib", "xtask", "fuzz", "editors"];
/// How long the tests of a target may take together, and one alone.
const LIMITS: [&str; 2] = [TOGETHER_LIMIT, ALONE_LIMIT];

// ------------------------------------------------------------------------------------------------------ the comparison

/// `cargo xtask parent [--parent <commit>]` with `--mode <fast|full> [--failing <id>...]`, as the gate calls it,
/// or `--tier full`, which whoever lands runs.
pub fn parent_run(arguments: &[String]) -> Result<ExitCode, Failures> {
    let root = Path::new(".");
    let arguments = Change::from_arguments("parent", arguments, root)?;
    let mut tests = Tests::FullTier;
    let mut failing = FailingTests::default();
    if arguments.rest == ["--tier", "full"] {
        if let Some(code) = environment_enter()? {
            return Ok(code);
        }
    } else {
        let run = arguments_parse("parent", &arguments.rest)?;
        tests = Tests::Of(run.mode);
        failing = run.failing;
    }
    let Some(parent) = arguments.change.parent else {
        line_print("ci: skip parent the change has no parent commit");
        return Ok(ExitCode::SUCCESS);
    };
    let directory = std::env::current_dir().map_err(|error| Failures::one("parent", "directory", error))?;
    let manifest = toml_parse(MANIFEST_PATH, &file_read(MANIFEST_PATH)?)?;
    let judged = ParentComparison {
        root,
        target: &directory.join(target_directory()),
        tests,
        failing: &failing,
        listed: &requirements_listed_tests()?,
        targets: &test_targets()?,
        paths: &test_paths("parent")?,
        shuttle: &manifest_names(&manifest, "shuttle"),
        alone: &manifest_names(&manifest, "alone"),
        limits: LIMITS,
    };
    let mut failures = Failures::default();
    match judged.tests_compare(&parent, &mut failures) {
        Ok(lines) => lines.iter().for_each(|line| line_print(line)),
        // What was found before the run broke off is said too.
        Err(broken) => failures.lines.extend(broken.lines),
    }
    failures.into_result().map(|()| ExitCode::SUCCESS)
}

/// The tests a run judges: those `cargo xtask ci fast` or `cargo xtask ci full` ran, or the full tier alone, on the
/// development build and with the fast budgets, which this command then runs on the change itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tests {
    Of(Mode),
    FullTier,
}

/// A run's change: its tree, what its tests are and how the run ended them.
#[derive(Clone, Copy)]
struct ParentComparison<'a> {
    root: &'a Path,
    /// The change's target directory, absolute, which holds the parent's.
    target: &'a Path,
    tests: Tests,
    /// The listed tests that failed on the change, those `cargo xtask ci` ran.
    failing: &'a FailingTests,
    listed: &'a [ListedTest],
    targets: &'a [TestTarget],
    /// The files under `tests/`.
    paths: &'a [String],
    /// The listed tests that exist only under `--cfg shuttle`.
    shuttle: &'a [String],
    alone: &'a [String],
    limits: [&'a str; 2],
}

/// A listed test that failed on the change in one build, with its function on the parent.
#[derive(Debug, PartialEq, Eq)]
pub struct FailedTest {
    id: String,
    function: TestFunction,
    in_release: bool,
}

/// The tests a run compares with the parent.
struct Candidates {
    regressions: Vec<FailedTest>,
    added: Vec<TestFunction>,
    /// The functions of the listed shuttle tests.
    shuttle: BTreeSet<TestFunction>,
    /// How many another command checks.
    left_out: usize,
    /// The failed tests that the parent's list marks `slow_while_open` too, by id, which do not run there.
    slow_on_parent: Vec<String>,
}

impl ParentComparison<'_> {
    /// Judges the change against the parent commit and gives the report lines that are no failure.
    fn tests_compare(&self, parent: &str, failures: &mut Failures) -> Result<Vec<String>, Failures> {
        let change = Cargo {
            tree: "the change",
            directory: self.root,
            target: self.target,
            mode: if let Tests::Of(mode) = self.tests { mode } else { Mode::Fast },
            nya: None,
            limits: self.limits,
            alone: self.alone,
            in_release: false,
            archives: &self.target.join("archives"),
            shuttle: false,
        };
        let failing = match self.tests {
            Tests::Of(_) => self.failing.clone(),
            Tests::FullTier => {
                FailingTests { in_debug: self.change_full_tier_run(change, failures)?, ..FailingTests::default() }
            }
        };
        let candidates = self.candidates_select(parent, &failing, failures)?;
        let mut lines = Vec::new();
        if candidates.left_out > 0 {
            let left = match self.tests {
                Tests::Of(_) => "tests of the full tier, which cargo xtask ci full checks",
                Tests::FullTier => "added tests, which cargo xtask ci checks",
            };
            lines.push(format!("ci: skip parent {} {left}", candidates.left_out));
        }
        lines.extend(
            candidates.slow_on_parent.iter().map(|id| format!("ci: skip parent {id} is slow_while_open there")),
        );
        let Candidates { regressions, added, .. } = &candidates;
        if regressions.is_empty() && added.is_empty() {
            return Ok(lines);
        }

        let worktree = worktree_prepare(self.root, parent)?;
        let parent_target = self.target.join(PARENT_TARGET);
        let on_parent = Cargo { tree: "the parent", directory: &worktree, target: &parent_target, ..change };
        // Both executables come before any test: the added tests run in a tree that the overlay has changed.
        let mut nya_by_build = [None, None];
        for in_release in [false, true] {
            let failed = regressions.iter().filter(|test| test.in_release == in_release).map(|test| &test.function);
            let added = added.iter().filter(|function| self.added_runs_in_release(function) == in_release);
            if failed.chain(added).any(|function| target_runs_in_release(self.targets, &function.target)) {
                nya_by_build[usize::from(in_release)] = Some(Cargo { in_release, ..on_parent }.workspace_nya_build()?);
            }
        }
        for in_release in [false, true] {
            let nya = nya_by_build[usize::from(in_release)].as_deref();
            let on_parent = Cargo { nya, in_release, ..on_parent };
            lines.extend(self.regressions_find(parent, regressions, on_parent, failures)?);
        }
        if !added.is_empty() {
            change_tests_overlay(self.root, &worktree, self.paths)?;
            let mut passed = BTreeSet::new();
            for in_release in [false, true] {
                let nya = nya_by_build[usize::from(in_release)].as_deref();
                let on_parent = Cargo { nya, in_release, ..on_parent };
                passed.extend(self.added_tests_run(&candidates, on_parent, failures)?);
            }
            let sources_changed = sources_changed(&changed_paths(self.root, parent)?);
            lines.extend(vacuous_tests_report(commit_short(parent), added, &passed, sources_changed, failures));
        }
        Ok(lines)
    }

    /// The build of the parent's code that an added test has to fail in: under `full` the release of a target that
    /// runs in both.
    fn added_runs_in_release(&self, test: &TestFunction) -> bool {
        self.tests == Tests::Of(Mode::Full) && target_runs_in_release(self.targets, &test.target)
    }

    /// Runs the listed tests of the full tier on the change and gives those that failed, by id.
    fn change_full_tier_run(&self, change: Cargo, failures: &mut Failures) -> Result<BTreeSet<String>, Failures> {
        let mut functions_by_id: BTreeMap<&String, TestFunction> = BTreeMap::new();
        for test in self.listed.iter().filter(|test| !self.shuttle.contains(&test.id)) {
            let Ok(function) = listed_function(self.targets, test) else { continue };
            if target_is_full(self.targets, &function.target) {
                functions_by_id.insert(&test.id, function);
            }
        }
        let nya = change.nya_build(&nya_build_arguments(change.in_release, self.targets))?;
        let functions: Vec<&TestFunction> = functions_by_id.values().collect();
        let passed = Cargo { nya: Some(&nya), ..change }.tests_run(&functions, true, failures)?;
        let failed = functions_by_id.into_iter().filter(|(_, function)| !passed.contains(function));
        Ok(failed.map(|(id, _)| id.clone()).collect())
    }

    /// The tests the run compares with the parent.
    fn candidates_select(
        &self,
        parent: &str,
        failing: &FailingTests,
        failures: &mut Failures,
    ) -> Result<Candidates, Failures> {
        let Self { root, tests, targets, .. } = *self;
        let parent_found = parent_tests(root, parent)?;
        let parent_listed = parent_listed_tests(root, parent)?;
        let change_files = rust_files(self.paths, |path| fs::read_to_string(root.join(path)).ok());
        let change_found = tests_found(targets, &change_files);
        let compared = ComparedTests { change: &change_found, parent: &parent_found };
        moved_marks_check(self.listed, &parent_listed, targets, compared, failures);
        let regressions = regressions_select(self.listed, failing, targets, compared, failures);
        let added = tests_added(&change_found, &parent_found);
        let found = regressions.len() + added.len();

        let mut regressions = tier_tests_keep(tests, targets, regressions, |test| &test.function);
        let mut added = tier_tests_keep(tests, targets, added, |function| function);
        let shuttle_tests = self.listed.iter().filter(|test| self.shuttle.contains(&test.id));
        let shuttle: BTreeSet<TestFunction> =
            shuttle_tests.filter_map(|test| listed_function(targets, test).ok()).collect();
        // The shuttle tests run under `cargo xtask ci full` alone, whatever their target's tier.
        if tests != Tests::Of(Mode::Full) {
            regressions.retain(|test| !self.shuttle.contains(&test.id));
            added.retain(|function| !shuttle.contains(function));
        }
        let left_out = found - regressions.len() - added.len();
        let mut slow_on_parent = Vec::new();
        if tests == Tests::Of(Mode::Fast) {
            let is_open = |test: &&ListedTest| test.slow_mark == Some(SlowMark::WhileOpen);
            let marked: BTreeSet<&String> = parent_listed.iter().filter(is_open).map(|test| &test.id).collect();
            regressions.retain(|test| !marked.contains(&test.id));
            slow_on_parent.extend(marked.into_iter().filter(|id| failing.contains(id)).cloned());
        }
        Ok(Candidates { regressions, added, shuttle, left_out, slow_on_parent })
    }

    /// Runs the tests that failed in one build on the parent's own tree in the same build.
    fn regressions_find(
        &self,
        parent: &str,
        regressions: &[FailedTest],
        on_parent: Cargo,
        failures: &mut Failures,
    ) -> Result<Vec<String>, Failures> {
        let of_build = |test: &&FailedTest| test.in_release == on_parent.in_release;
        let regressions: Vec<&FailedTest> = regressions.iter().filter(of_build).collect();
        let mut passed = BTreeSet::new();
        for shuttle in [false, true] {
            let candidates = regressions.iter().filter(|test| self.shuttle.contains(&test.id) == shuttle);
            let functions: Vec<&TestFunction> = candidates.map(|test| &test.function).collect();
            passed.extend(Cargo { shuttle, ..on_parent }.tests_run(&functions, false, failures)?);
        }
        let decisions = Decisions::between("parent", self.root, parent, None)?;
        Ok(regressions_report(commit_short(parent), &regressions, &passed, |name| decisions.names(name), failures))
    }

    /// The added tests of one build that pass over the parent's code.
    fn added_tests_run(
        &self,
        candidates: &Candidates,
        on_parent: Cargo,
        failures: &mut Failures,
    ) -> Result<BTreeSet<TestFunction>, Failures> {
        let Candidates { added, shuttle: shuttle_tests, .. } = candidates;
        let added = added.iter().filter(|function| self.added_runs_in_release(function) == on_parent.in_release);
        let mut passed = BTreeSet::new();
        for shuttle in [false, true] {
            let functions: Vec<&TestFunction> =
                added.clone().filter(|function| shuttle_tests.contains(function) == shuttle).collect();
            passed.extend(Cargo { shuttle, ..on_parent }.tests_run(&functions, true, failures)?);
        }
        Ok(passed)
    }
}

fn commit_short(commit: &str) -> &str {
    &commit[..commit.len().min(12)]
}

// ---------------------------------------------------------------------------------------------------------- candidates

/// The tests of the parent commit, read through `git show`, with the parent's own targets and their body hashes.
fn parent_tests(root: &Path, parent: &str) -> Result<BTreeMap<TestFunction, String>, Failures> {
    let Some(manifest) = file_in_commit("parent", root, parent, MANIFEST_PATH)? else { return Ok(BTreeMap::new()) };
    let manifest = toml_parse(MANIFEST_PATH, &manifest)?;
    let targets = test_targets_parse(&manifest).unwrap_or_default();
    let listing = git("parent", &["ls-tree", "-r", "--name-only", "-z", parent, "--", TESTS_PATH], root)?;
    let paths = listed_paths(&listing);
    let text_of = |path: &str| git("parent", &["show", &format!("{parent}:{path}")], root).ok();
    Ok(tests_found(&targets, &rust_files(&paths, text_of)))
}

/// The tests that the parent's own list holds.
fn parent_listed_tests(root: &Path, parent: &str) -> Result<Vec<ListedTest>, Failures> {
    let text = file_in_commit("parent", root, parent, REQUIREMENTS_PATH)?;
    listed_tests_parse(&text.unwrap_or_default())
}

/// The test functions of both trees, each with the hash of its body.
#[derive(Clone, Copy)]
pub struct ComparedTests<'a> {
    pub change: &'a BTreeMap<TestFunction, String>,
    pub parent: &'a BTreeMap<TestFunction, String>,
}

/// The listed tests that failed in the run, the candidates for a regression, once for each build they failed in; one
/// the parent lacks is red there, and one outside every target is pushed as a failure.
pub fn regressions_select(
    listed: &[ListedTest],
    failing: &FailingTests,
    targets: &[TestTarget],
    compared: ComparedTests,
    failures: &mut Failures,
) -> Vec<FailedTest> {
    let mut selected = Vec::new();
    for test in listed.iter().filter(|test| failing.contains(&test.id)) {
        let function = match listed_function(targets, test) {
            Ok(function) => function,
            Err(message) => {
                failures.push("parent", &test.id, message);
                continue;
            }
        };
        let Some(function) = test_on_parent_find(&function, compared) else { continue };
        for in_release in [false, true] {
            if failing.of_build(in_release).contains(&test.id) {
                selected.push(FailedTest { id: test.id.clone(), function: function.clone(), in_release });
            }
        }
    }
    selected
}

/// Fails the row of a test that moved or was renamed and has a lesser mark than before, or none. The entry that names
/// the old test, which a rename needs, would else let a test that passed once break in the same change.
fn moved_marks_check(
    listed: &[ListedTest],
    parent_listed: &[ListedTest],
    targets: &[TestTarget],
    compared: ComparedTests,
    failures: &mut Failures,
) {
    let ids: BTreeSet<&String> = listed.iter().map(|test| &test.id).collect();
    let mut gone = BTreeMap::new();
    for test in parent_listed.iter().filter(|test| test.passed.is_held() && !ids.contains(&test.id)) {
        // A target that the change has not is that of a test which moved with its file.
        for function in compared.parent.keys().filter(|function| test_name_last_part(function) == test.function) {
            let is_its_own = listed_function(targets, test).map_or(true, |own| own == *function);
            if is_its_own {
                gone.insert(function.clone(), test);
            }
        }
    }
    let parent_ids: BTreeSet<&String> = parent_listed.iter().map(|test| &test.id).collect();
    for test in listed.iter().filter(|test| !parent_ids.contains(&test.id)) {
        let Ok(function) = listed_function(targets, test) else { continue };
        let Some(before) = test_on_parent_find(&function, compared).and_then(|before| gone.get(&before)) else {
            continue;
        };
        if test.passed < before.passed {
            let ListedTest { id, passed, .. } = before;
            let message = format!("passed as {id}, so its row takes along `passed = {}`", passed.value());
            failures.push("parent", &test.id, message);
        }
    }
}

/// The parent's test of the same name, or the one that has moved since, or the one renamed, which has the same body; its
/// own target's before another's.
fn test_on_parent_find(test: &TestFunction, compared: ComparedTests) -> Option<TestFunction> {
    let ComparedTests { change, parent } = compared;
    if parent.contains_key(test) {
        return Some(test.clone());
    }
    let moved = parent.keys().filter(|function| test_name_last_part(function) == test_name_last_part(test));
    let moved = moved.min_by_key(|function| function.target != test.target);
    if moved.is_some() {
        return moved.cloned();
    }
    let body = change.get(test)?;
    let renamed = parent.iter().filter(|(_, parent_body)| *parent_body == body).map(|(function, _)| function);
    renamed.min_by_key(|function| function.target != test.target).cloned()
}

/// The last segment of a test's name, which a move to another file or module keeps.
fn test_name_last_part(test: &TestFunction) -> &str {
    test.name.rsplit("::").next().unwrap_or_default()
}

/// The change's tests the parent lacks. A test is added only when no parent test of its target has the last segment of
/// its name and no parent test has its body, so a test renamed, or moved to another file or module, is not added.
pub fn tests_added(
    change: &BTreeMap<TestFunction, String>,
    parent: &BTreeMap<TestFunction, String>,
) -> Vec<TestFunction> {
    let without_modules =
        |test: &TestFunction| TestFunction { target: test.target.clone(), name: test_name_last_part(test).to_owned() };
    let parent_names: BTreeSet<TestFunction> = parent.keys().map(without_modules).collect();
    let parent_bodies: BTreeSet<&String> = parent.values().collect();
    let mut added = Vec::new();
    for (test, body) in change {
        let body_is_known = parent_bodies.contains(body);
        let name_is_known = parent_names.contains(&without_modules(test));
        if !body_is_known && !name_is_known {
            added.push(test.clone());
        }
    }
    added
}

/// The tests of the tiers a run judges.
pub fn tier_tests_keep<Item>(
    tests: Tests,
    targets: &[TestTarget],
    items: Vec<Item>,
    test: impl Fn(&Item) -> &TestFunction,
) -> Vec<Item> {
    let is_judged = |item: &Item| {
        let in_full_tier = target_is_full(targets, &test(item).target);
        match tests {
            Tests::Of(Mode::Full) => true,
            Tests::Of(Mode::Fast) => !in_full_tier,
            Tests::FullTier => in_full_tier,
        }
    };
    items.into_iter().filter(is_judged).collect()
}

// --------------------------------------------------------------------------------------------------- the parent's tree

/// Checks the parent out at `target/parent` of the root, adding the worktree or resetting the one there.
fn worktree_prepare(root: &Path, parent: &str) -> Result<PathBuf, Failures> {
    let worktree = root.join(WORKTREE_PATH);
    if worktree_is_registered(&worktree) {
        git("parent", &["checkout", "--quiet", "--force", "--detach", parent], &worktree)?;
        git("parent", &["clean", "--quiet", "-fdx"], &worktree)?;
        return Ok(worktree);
    }
    if worktree.exists() {
        fs::remove_dir_all(&worktree).map_err(|error| Failures::one("parent", WORKTREE_PATH, error))?;
    }
    git("parent", &["worktree", "prune"], root)?;
    git("parent", &["worktree", "add", "--quiet", "--force", "--detach", WORKTREE_PATH, parent], root)?;
    Ok(worktree)
}

/// Whether git takes the directory for a worktree of its own, and not for a part of the checkout around it.
fn worktree_is_registered(worktree: &Path) -> bool {
    if !worktree.join(".git").is_file() {
        return false;
    }
    let Ok(top) = git("parent", &["rev-parse", "--show-toplevel"], worktree) else { return false };
    let Ok(path) = fs::canonicalize(worktree) else { return false };
    Path::new(top.trim()) == path
}

/// The builds of `nya` that `cargo xtask same` compares, by absolute path.
pub struct NyaPair {
    pub parent: PathBuf,
    pub change: PathBuf,
}

/// Builds the parent's `nya` and the change's with the same features, the one executable, and copies both to
/// `directory`, so that a build beside the comparison replaces neither. The profile is that of the tests: it keeps the
/// assertions of a development build, builds what changed alone and runs several times as fast.
pub fn nya_pair_build(root: &Path, parent: &str, directory: &Path) -> Result<NyaPair, Failures> {
    let worktree = worktree_prepare(root, parent)?;
    let target = &root.join(crate::target_directory());
    let change = Cargo {
        tree: "the change",
        directory: root,
        target,
        mode: Mode::Fast,
        nya: None,
        limits: LIMITS,
        alone: &[],
        in_release: false,
        archives: &target.join("archives"),
        shuttle: false,
    };
    let parent_target = target.join(PARENT_TARGET);
    let on_parent = Cargo { tree: "the parent", directory: &worktree, target: &parent_target, ..change };
    let built_copy = |cargo: &Cargo, name: &str| {
        let copy = directory.join(name);
        let built = cargo.workspace_nya_build()?;
        fs::copy(built, &copy).map_err(|error| path_failure(&copy, &error))?;
        Ok(copy)
    };
    Ok(NyaPair { parent: built_copy(&on_parent, "parent-nya")?, change: built_copy(&change, "change-nya")? })
}

/// Lays the change's `tests/` and test targets over the parent's tree, so its tests run against the parent's code.
fn change_tests_overlay(root: &Path, worktree: &Path, paths: &[String]) -> Result<(), Failures> {
    let tests = worktree.join(TESTS_PATH);
    if tests.exists() {
        fs::remove_dir_all(&tests).map_err(|error| path_failure(&tests, &error))?;
    }
    for path in paths {
        let destination = worktree.join(path);
        if let Some(directory) = destination.parent() {
            fs::create_dir_all(directory).map_err(|error| path_failure(directory, &error))?;
        }
        fs::copy(root.join(path), &destination).map_err(|error| path_failure(&destination, &error))?;
    }
    let change_manifest = manifest_read(&root.join(MANIFEST_PATH))?;
    let parent_path = worktree.join(MANIFEST_PATH);
    let mut parent_manifest = manifest_read(&parent_path)?;
    if let Some(targets) = change_manifest.get("test") {
        parent_manifest.insert("test".to_owned(), targets.clone());
    }
    fs::write(&parent_path, parent_manifest.to_string()).map_err(|error| path_failure(&parent_path, &error))
}

fn manifest_read(path: &Path) -> Result<toml::Table, Failures> {
    let text = fs::read_to_string(path).map_err(|error| path_failure(path, &error))?;
    toml_parse(MANIFEST_PATH, &text)
}

fn path_failure(path: &Path, error: &std::io::Error) -> Failures {
    Failures::one("parent", path.display(), error)
}

// ------------------------------------------------------------------------------------------------------------ verdicts

/// Fails each regression, a candidate that passed on the parent, giving its report line where a decision names it.
pub fn regressions_report(
    parent: &str,
    regressions: &[&FailedTest],
    passed: &BTreeSet<TestFunction>,
    decides: impl Fn(&str) -> bool,
    failures: &mut Failures,
) -> Vec<String> {
    let mut decided = Vec::new();
    for test in regressions.iter().filter(|test| passed.contains(&test.function)) {
        let id = &test.id;
        let build = if test.in_release { " in release" } else { "" };
        let how = format!("passes on the parent {parent} and fails on the change{build}");
        if decides(id.rsplit("::").next().unwrap_or_default()) {
            decided.push(format!("ci: decided {id} {how}"));
        } else {
            failures.push("parent", id, format!("{how} without a dated Decisions entry naming it"));
        }
    }
    decided
}

/// Fails each vacuous test, an added one that passed on the parent, when the change touches sources; a change of tests
/// alone gets the report line of each, which honesty rule 2 prints without failing the run.
pub fn vacuous_tests_report(
    parent: &str,
    added: &[TestFunction],
    added_passed: &BTreeSet<TestFunction>,
    sources_changed: bool,
    failures: &mut Failures,
) -> Vec<String> {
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

/// The paths the change touches against the parent: tracked files that differ from it and untracked ones.
pub fn changed_paths(root: &Path, parent: &str) -> Result<Vec<String>, Failures> {
    let tracked = git("parent", &["diff", "--name-only", "-z", parent], root)?;
    let untracked = git("parent", &["ls-files", "--others", "--exclude-standard", "-z"], root)?;
    Ok([listed_paths(&tracked), listed_paths(&untracked)].concat())
}

/// The paths of git's output under `-z`.
fn listed_paths(listing: &str) -> Vec<String> {
    listing.split('\0').filter(|path| !path.is_empty()).map(str::to_owned).collect()
}

/// Whether a changed path lies under a source root, outside `tests/`.
pub fn sources_changed(paths: &[String]) -> bool {
    paths.iter().any(|path| SOURCE_ROOTS.iter().any(|root| Path::new(path).starts_with(root)))
}

// --------------------------------------------------------------------------------------------------------------- cargo

#[derive(Clone, Copy)]
struct Cargo<'a> {
    /// Whose tree it is, for a failure.
    tree: &'static str,
    directory: &'a Path,
    target: &'a Path,
    mode: Mode,
    nya: Option<&'a Path>,
    limits: [&'a str; 2],
    /// The targets whose tests never run together, `[package.metadata.ci] alone`.
    alone: &'a [String],
    in_release: bool,
    archives: &'a Path,
    /// Whether it builds under `--cfg shuttle`, in release into a target directory of its own, as the gate does.
    shuttle: bool,
}

impl Cargo<'_> {
    /// Runs the tests, one `cargo test` per target, one test at a time where `alone` names it, and returns those that
    /// passed. A test that fails or ends its process is red there. One without a result among the others runs alone,
    /// and what gives no verdict then either fails: a test that runs out of time or that the build left out, and a
    /// target of the parent's own that does not build, though it passed its gate. Under `overlaid`, the change's tests
    /// over the parent's code, one left out or not built is red.
    fn tests_run(
        &self,
        tests: &[&TestFunction],
        overlaid: bool,
        failures: &mut Failures,
    ) -> Result<BTreeSet<TestFunction>, Failures> {
        let mut tests_by_target: BTreeMap<&str, Vec<&TestFunction>> = BTreeMap::new();
        for test in tests {
            tests_by_target.entry(test.target.as_str()).or_default().push(test);
        }
        let mut passed = BTreeSet::new();
        for (target, tests) in tests_by_target {
            passed.extend(self.target_tests_run(target, &tests, overlaid, failures)?);
        }
        Ok(passed)
    }

    /// The tests of one target that passed.
    fn target_tests_run(
        &self,
        target: &str,
        tests: &[&TestFunction],
        overlaid: bool,
        failures: &mut Failures,
    ) -> Result<Vec<TestFunction>, Failures> {
        let in_release = self.shuttle || self.in_release;
        let mut command = [&["test"], tests_packages(in_release), &["--test", target]].concat();
        if in_release {
            command.push("--release");
        }
        let build = self.cargo_output(&[command.as_slice(), &["--no-run"]].concat())?;
        if !build.status.success() {
            if !overlaid {
                failures.push("parent", target, "does not build on the parent, so no regression shows");
                failures.lines.extend(stderr_lines_last("parent", &String::from_utf8_lossy(&build.stderr)));
            }
            return Ok(Vec::new());
        }
        command.extend(["--", "--exact"]);
        if self.alone.iter().any(|name| name == target) {
            command.extend(["--test-threads", "1"]);
        }
        let names: Vec<&str> = tests.iter().map(|test| test.name.as_str()).collect();
        let [together_limit, _] = self.limits;
        let stdout = self.cargo_stdout_limited(together_limit, &[command.as_slice(), &names].concat())?;
        let mut results = results_read(&stdout.unwrap_or_default());
        let mut passed = Vec::new();
        for test in tests {
            if !results.contains_key(&test.name) {
                results.extend(self.test_run_alone(test, &command, overlaid, failures)?);
            }
            if results.get(&test.name) == Some(&true) {
                passed.push((*test).clone());
            }
        }
        Ok(passed)
    }

    /// The results of running one test by itself, none when it ran out of time.
    fn test_run_alone(
        &self,
        test: &TestFunction,
        command: &[&str],
        overlaid: bool,
        failures: &mut Failures,
    ) -> Result<BTreeMap<String, bool>, Failures> {
        let [_, limit] = self.limits;
        let Some(stdout) = self.cargo_stdout_limited(limit, &[command, &[test.name.as_str()]].concat())? else {
            failures.push("parent", test, format!("did not end within {limit} on {}", self.tree));
            return Ok(BTreeMap::new());
        };
        let results = results_read(&stdout);
        let ended = stdout.lines().any(|line| line.starts_with("test result: "));
        if ended && !overlaid && !results.contains_key(&test.name) {
            failures.push("parent", test, "has no result on the parent, so no regression shows");
        }
        Ok(results)
    }

    /// By the executable's name alone: the parent may hold it in another package than the change does.
    fn workspace_nya_build(&self) -> Result<PathBuf, Failures> {
        let profile = if self.in_release { "release" } else { "test" };
        self.nya_build(&["build", "--profile", profile, "--workspace", "--bin", "nya"])
    }

    fn nya_build(&self, arguments: &[&str]) -> Result<PathBuf, Failures> {
        let output = self.cargo_output(arguments)?;
        if output.status.success() {
            let directory = if self.in_release { "release" } else { "debug" };
            return Ok(self.target.join(directory).join("nya"));
        }
        let mut failures = Failures::one("parent", self.directory.display(), "cargo build --bin nya failed");
        failures.lines.extend(stderr_lines_last("parent", &String::from_utf8_lossy(&output.stderr)));
        Err(failures)
    }

    /// `cargo`, a build without a limit, since it may wait for another's lock.
    fn cargo_output(&self, arguments: &[&str]) -> Result<std::process::Output, Failures> {
        self.command_run(Command::new("cargo").args(arguments))
    }

    /// The standard output of `cargo` running built tests, killed with every process it started past the limit: a test
    /// that hangs on the change may hang here too. `None` when it was.
    fn cargo_stdout_limited(&self, limit: &str, arguments: &[&str]) -> Result<Option<String>, Failures> {
        let mut command = Command::new("timeout");
        command.args(["--kill-after", "10s", limit, "cargo"]).args(arguments);
        let output = self.command_run(&mut command)?;
        // `timeout`'s own codes, the second when it had to kill; cargo ends with 101 whatever ended the test.
        if matches!(output.status.code(), None | Some(124 | 137)) {
            return Ok(None);
        }
        Ok(Some(String::from_utf8_lossy(&output.stdout).into_owned()))
    }

    fn command_run(&self, command: &mut Command) -> Result<std::process::Output, Failures> {
        command.current_dir(self.directory).env("CARGO_TARGET_DIR", self.target).env("NYA_CI", self.mode.name());
        // The parent's executable would find none beside itself.
        command.env("NYA_ARCHIVES", self.archives);
        if self.shuttle {
            command.env("RUSTFLAGS", SHUTTLE_FLAGS).env("CARGO_TARGET_DIR", self.target.join("shuttle"));
        }
        // Without a parent `nya`, the change's own binary that `cargo xtask ci` exported must not stand in for it.
        match self.nya {
            Some(nya) => command.env("NYA_BIN", nya),
            None => command.env_remove("NYA_BIN"),
        };
        command.output().map_err(|error| Failures::one("parent", "cargo", error))
    }
}

/// Whether each test `cargo test` gave a result for passed. A test run alone has its name printed before it runs, so
/// what it writes to the console itself, a `ci: skip` line, stands between its name and its result.
pub fn results_read(stdout: &str) -> BTreeMap<String, bool> {
    let mut results = BTreeMap::new();
    let mut running = None;
    for line in stdout.lines() {
        let mut result = line;
        if let Some((name, rest)) = line.strip_prefix("test ").and_then(|test| test.split_once(" ... ")) {
            running = Some(name.strip_suffix(" - should panic").unwrap_or(name));
            result = rest;
        }
        if matches!(result, "ok" | "FAILED")
            && let Some(name) = running.take()
        {
            results.insert(name.to_owned(), result == "ok");
        }
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PassMark;
    use crate::change::scratch::{Scratch, directory_create, git_in, write};
    use crate::traceability::Tier;

    fn failed(id: &str, name: &str) -> FailedTest {
        FailedTest { id: id.to_owned(), function: function("cli", name), in_release: false }
    }

    fn function(target: &str, name: &str) -> TestFunction {
        TestFunction { target: target.to_owned(), name: name.to_owned() }
    }

    fn targets() -> Vec<TestTarget> {
        vec![
            TestTarget { name: "cli".into(), path: "tests/cli/main.rs".into(), tier: Tier::Both },
            TestTarget { name: "simulation".into(), path: "tests/simulation/main.rs".into(), tier: Tier::Full },
        ]
    }

    fn listed(id: &str, phase: &str) -> ListedTest {
        let (path, name) = id.split_once("::").expect("a test id has a path");
        ListedTest {
            id: id.to_owned(),
            path: path.to_owned(),
            function: name.to_owned(),
            phase: phase.to_owned(),
            hash: None,
            slow_mark: None,
            passed: PassMark::Nothing,
        }
    }

    fn found(tests: &[(&str, &str, &str)]) -> BTreeMap<TestFunction, String> {
        tests.iter().map(|(target, name, body)| (function(target, name), (*body).to_owned())).collect()
    }

    #[test]
    fn tier_tests_keep_leaves_the_full_tier_to_full_mode() {
        let tests = vec![function("cli", "commands::new"), function("simulation", "schedule"), function("cli", "b")];
        let fast = tier_tests_keep(Tests::Of(Mode::Fast), &targets(), tests.clone(), |test| test);
        assert_eq!(fast, [function("cli", "commands::new"), function("cli", "b")]);
        let full = tier_tests_keep(Tests::Of(Mode::Full), &targets(), tests.clone(), |test| test);
        assert_eq!(full, tests);
        let alone = tier_tests_keep(Tests::FullTier, &targets(), tests, |test| test);
        assert_eq!(alone, [function("simulation", "schedule")]);
    }

    #[test]
    fn results_read_takes_a_result_and_nothing_else() {
        let read = |stdout: &str| results_read(stdout).into_iter().collect::<Vec<_>>();
        let stdout = "running 3 tests\ntest a ... ok\ntest b::c ... FAILED\ntest d ... ignored\ntest e::f ... ok\n\
                      test g - should panic ... ok\n";
        let expected = [("a", true), ("b::c", false), ("e::f", true), ("g", true)];
        assert_eq!(read(stdout), expected.map(|(name, passed)| (name.to_owned(), passed)));
        let alone = "running 1 test\ntest a ... ci: skip a wall time\nok\n\ntest result: ok. 1 passed\n";
        assert_eq!(read(alone), [("a".to_owned(), true)]);
        let failed = "running 1 test\ntest a ... ci: skip a wall time\nFAILED\n\nfailures:\n";
        assert_eq!(read(failed), [("a".to_owned(), false)]);
        assert_eq!(read("running 1 test\ntest a ... "), []);
    }

    #[test]
    fn regressions_select_takes_the_failing_tests_of_every_phase_the_parent_has() {
        let listed = [
            listed("tests/cli/commands.rs::r010_now_failing", "P0"),
            listed("tests/cli/commands.rs::r010_now_passing", "P0"),
            listed("tests/cli/commands.rs::r020_later_failing", "P1a"),
            listed("tests/cli/commands.rs::r021_moved_failing", "P2"),
            listed("tests/cli/commands.rs::r022_new_failing", "P2"),
            listed("tests/cli/commands.rs::r023_renamed_failing", "P2"),
            listed("tests/examples.rs::r030_outside", "P0"),
        ];
        let in_debug: BTreeSet<String> = [
            "tests/cli/commands.rs::r010_now_failing",
            "tests/cli/commands.rs::r020_later_failing",
            "tests/cli/commands.rs::r021_moved_failing",
            "tests/cli/commands.rs::r022_new_failing",
            "tests/cli/commands.rs::r023_renamed_failing",
            "tests/examples.rs::r030_outside",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        let in_release = BTreeSet::from(["tests/cli/commands.rs::r020_later_failing".to_owned()]);
        let failing = FailingTests { in_debug, in_release };
        let parent = found(&[
            ("cli", "commands::r010_now_failing", "1"),
            ("cli", "commands::r020_later_failing", "2"),
            ("simulation", "r021_moved_failing", "3"),
            ("cli", "queries::r021_moved_failing", "3"),
            ("simulation", "r023_old_name", "4"),
            ("cli", "queries::r023_old_name", "4"),
        ]);
        let change =
            found(&[("cli", "commands::r022_new_failing", "5"), ("cli", "commands::r023_renamed_failing", "4")]);
        let compared = ComparedTests { change: &change, parent: &parent };
        let mut failures = Failures::default();
        let selected = regressions_select(&listed, &failing, &targets(), compared, &mut failures);
        assert_eq!(
            selected,
            [
                failed("tests/cli/commands.rs::r010_now_failing", "commands::r010_now_failing"),
                failed("tests/cli/commands.rs::r020_later_failing", "commands::r020_later_failing"),
                FailedTest {
                    in_release: true,
                    ..failed("tests/cli/commands.rs::r020_later_failing", "commands::r020_later_failing")
                },
                failed("tests/cli/commands.rs::r021_moved_failing", "queries::r021_moved_failing"),
                failed("tests/cli/commands.rs::r023_renamed_failing", "queries::r023_old_name"),
            ]
        );
        assert_eq!(
            failures.lines,
            ["ci: FAIL parent tests/examples.rs::r030_outside its file belongs to no [[test]] target of Cargo.toml"]
        );
    }

    #[test]
    fn a_test_that_moved_or_was_renamed_takes_its_mark_along() {
        let marked = |id: &str| ListedTest { passed: PassMark::Whole, ..listed(id, "P2") };
        let [moved_from, renamed_from] = ["tests/cli/a.rs::r1_moved", "tests/cli/a.rs::r2_old"];
        let [moved, renamed] = ["tests/cli/b.rs::r1_moved", "tests/cli/a.rs::r2_new"];
        let parent_listed = [marked(moved_from), marked(renamed_from), listed("tests/cli/a.rs::r3_open", "P2")];
        let parent = found(&[("cli", "a::r1_moved", "1"), ("cli", "a::r2_old", "2"), ("cli", "a::r3_open", "3")]);
        let change = found(&[
            ("cli", "b::r1_moved", "1x"),
            ("cli", "a::r2_new", "2"),
            ("cli", "b::r3_open", "3"),
            ("cli", "a::r4_fresh", "4"),
        ]);
        let judged = |rows: [ListedTest; 2]| {
            let others = ["tests/cli/b.rs::r3_open", "tests/cli/a.rs::r4_fresh"].map(|id| listed(id, "P2"));
            let rows: Vec<ListedTest> = rows.into_iter().chain(others).collect();
            let compared = ComparedTests { change: &change, parent: &parent };
            let mut failures = Failures::default();
            moved_marks_check(&rows, &parent_listed, &targets(), compared, &mut failures);
            failures.lines
        };
        let lost = |id: &str, before: &str| {
            format!("ci: FAIL parent {id} passed as {before}, so its row takes along `passed = true`")
        };
        let unmarked = [moved, renamed].map(|id| listed(id, "P2"));
        assert_eq!(judged(unmarked), [lost(moved, moved_from), lost(renamed, renamed_from)]);
        let partly = |id: &str| ListedTest { passed: PassMark::AllButWallTime, ..listed(id, "P2") };
        assert_eq!(judged([marked(moved), partly(renamed)]), [lost(renamed, renamed_from)]);
        assert!(judged([marked(moved), marked(renamed)]).is_empty());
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
    fn regressions_report_fails_what_no_decision_names() {
        let regressions = ["r010_a", "r010_b", "r010_c"]
            .map(|name| failed(&format!("tests/cli/commands.rs::{name}"), &format!("commands::{name}")));
        let passed = BTreeSet::from([function("cli", "commands::r010_a"), function("cli", "commands::r010_c")]);
        let mut failures = Failures::default();
        let decided =
            regressions_report("abc123", &regressions.each_ref(), &passed, |name| name == "r010_c", &mut failures);
        let how = "passes on the parent abc123 and fails on the change";
        assert_eq!(
            failures.lines,
            [format!("ci: FAIL parent tests/cli/commands.rs::r010_a {how} without a dated Decisions entry naming it")]
        );
        assert_eq!(decided, [format!("ci: decided tests/cli/commands.rs::r010_c {how}")]);
    }

    #[test]
    fn vacuous_tests_report_fails_only_beside_a_change_of_sources() {
        let added = [function("cli", "commands::fresh"), function("cli", "commands::red")];
        let passed = BTreeSet::from([function("cli", "commands::fresh")]);
        let mut failures = Failures::default();
        let vacuous = vacuous_tests_report("abc123", &added, &passed, false, &mut failures);
        assert!(failures.lines.is_empty(), "{:?}", failures.lines);
        assert_eq!(vacuous, ["ci: vacuous cli::commands::fresh passes on the parent abc123"]);
        let vacuous = vacuous_tests_report("abc123", &added, &passed, true, &mut failures);
        let fresh = "ci: FAIL parent cli::commands::fresh is vacuous, passing on the parent abc123, and the change \
                     touches sources";
        assert_eq!(failures.lines, [fresh]);
        assert!(vacuous.is_empty(), "{vacuous:?}");
    }

    /// A whole judgement with a real cargo: a source edit breaks listed tests of open phases, beside one that is red
    /// on both sides and one that ends the test process on both.
    #[test]
    fn a_listed_test_of_any_phase_that_the_change_breaks_fails() {
        let scratch = Scratch::new("parent-regression");
        let root = &scratch.0;
        let manifest = "[package]\nname = \"nya-tests\"\nedition = \"2024\"\n\n[workspace]\n\n[lib]\npath = \"lib.rs\"\n\n\
                        [[test]]\nname = \"cli\"\npath = \"tests/cli.rs\"\n\n\
                        [[test]]\nname = \"other\"\npath = \"tests/other.rs\"\n";
        let test = |name: &str, body: &str| format!("#[test]\nfn {name}() {{ {body} }}\n");
        let holds = "assert!(nya_tests::holds());";
        let moved = test("r5_moved", holds);
        let tests = [
            test("r1_later", holds),
            test("r2_open", "panic!();"),
            test("r3_dies", "std::process::abort();"),
            test("r4_decided", holds),
            format!("#[cfg(shuttle)]\n{}", test("r6_shuttle", holds)),
            format!("#[cfg(any())]\n{}", test("r7_left_out", holds)),
        ]
        .concat();
        let limited = crate::process::core_limit_words();
        if !limited.is_empty() {
            write(root, ".cargo/config.toml", &format!("[target.'cfg(all())']\nrunner = {limited:?}\n"));
        }
        write(root, ".gitignore", "target/\n");
        write(root, MANIFEST_PATH, manifest);
        write(root, "lib.rs", "pub fn holds() -> bool { true }\n");
        write(root, "tests/cli.rs", &tests);
        write(root, "tests/other.rs", &moved);
        write(root, crate::PROJECT_SPEC_PATH, "- 2026-12-01, one.\n");
        let parent = scratch.commit("first");
        write(root, "lib.rs", "pub fn holds() -> bool { false }\n");
        write(root, "tests/cli.rs", &format!("{tests}{moved}"));
        write(root, "tests/other.rs", "");
        write(root, crate::PROJECT_SPEC_PATH, "- 2026-12-01, one.\n- 2026-12-02, `r4_decided` waits for P2.\n");

        let listed = [
            ("r1_later", "P1a"),
            ("r2_open", "P0"),
            ("r3_dies", "P2"),
            ("r4_decided", "P1a"),
            ("r5_moved", "P13"),
            ("r6_shuttle", "P4"),
            ("r7_left_out", "P4"),
        ]
        .map(|(name, phase)| listed(&format!("tests/cli.rs::{name}"), phase));
        let targets = test_targets_parse(&toml_parse(MANIFEST_PATH, manifest).unwrap_or_default());
        let shuttle = ["tests/cli.rs::r6_shuttle".to_owned()];
        let judged = ParentComparison {
            root,
            target: &root.join("target/build"),
            tests: Tests::Of(Mode::Full),
            failing: &FailingTests {
                in_debug: listed.iter().map(|test| test.id.clone()).filter(|id| !shuttle.contains(id)).collect(),
                in_release: shuttle.iter().cloned().collect(),
            },
            listed: &listed,
            targets: &targets.unwrap_or_default(),
            paths: &["tests/cli.rs".to_owned(), "tests/other.rs".to_owned()],
            shuttle: &shuttle,
            alone: &["other".to_owned()],
            limits: LIMITS,
        };
        let against = |judged: &ParentComparison, parent: &str| {
            let mut failures = Failures::default();
            let lines =
                judged.tests_compare(parent, &mut failures).unwrap_or_else(|failures| panic!("{:?}", failures.lines));
            (lines, failures.lines)
        };
        let how = |parent: &str| format!("passes on the parent {} and fails on the change", &parent[..12]);
        let broke = |parent: &str, name: &str| {
            let build = if name == "r6_shuttle" { " in release" } else { "" };
            let how = how(parent) + build;
            format!("ci: FAIL parent tests/cli.rs::{name} {how} without a dated Decisions entry naming it")
        };
        let no_result = "ci: FAIL parent cli::r7_left_out has no result on the parent, so no regression shows";
        let (lines, failures) = against(&judged, &parent);
        let failed = ["r1_later", "r5_moved", "r6_shuttle"].map(|name| broke(&parent, name));
        assert_eq!(failures, [&[no_result.to_owned()], failed.as_slice()].concat());
        assert_eq!(lines, [format!("ci: decided tests/cli.rs::r4_decided {}", how(&parent))]);

        // `fast` takes the parent's word for a test it marks slow and `full` runs it. A mark the change adds counts for
        // nothing: the test must still be red there.
        let marked =
            "[R-1]\ntests = [{ test = \"tests/cli.rs::r1_later\", phase = \"P1a\", slow_while_open = true }]\n";
        let fast = ParentComparison { tests: Tests::Of(Mode::Fast), ..judged };
        write(root, REQUIREMENTS_PATH, marked);
        assert!(against(&fast, &parent).1.contains(&broke(&parent, "r1_later")));
        write(root, "lib.rs", "pub fn holds() -> bool { true }\n");
        let marks = scratch.commit("marks");
        write(root, "lib.rs", "pub fn holds() -> bool { false }\n");
        let (lines, failures) = against(&fast, &marks);
        assert!(lines.contains(&"ci: skip parent tests/cli.rs::r1_later is slow_while_open there".to_owned()));
        assert!(!failures.contains(&broke(&marks, "r1_later")), "{failures:?}");
        assert!(failures.contains(&broke(&marks, "r5_moved")), "{failures:?}");
        assert!(against(&judged, &marks).1.contains(&broke(&marks, "r1_later")));

        // No verdict is no red one: a run that ran out of time fails, and each other test is still asked. No
        // process starts within a microsecond, where a quick one ends within milliseconds.
        let (_, failures) = against(&ParentComparison { limits: ["0.000001s"; 2], ..judged }, &parent);
        assert_eq!(failures.len(), listed.len(), "{failures:?}");
        assert!(
            failures.iter().all(|line| line.ends_with(" did not end within 0.000001s on the parent")),
            "{failures:?}"
        );

        // Nor is a target of the parent that does not build, and what the other targets show is said beside it.
        write(root, "lib.rs", "pub fn holds() -> bool { true }\n");
        write(root, "tests/cli.rs", &tests);
        write(root, "tests/other.rs", &format!("{moved}fn broken() {{ nothing(); }}\n"));
        let broken = scratch.commit("second");
        let (_, failures) = against(&judged, &broken);
        let unbuilt = "ci: FAIL parent other does not build on the parent, so no regression shows";
        assert_eq!(failures[..2], [no_result, unbuilt]);
        let mut told = failures.iter().filter(|line| line.starts_with("ci: stderr parent: "));
        assert!(told.any(|line| line.contains("cannot find function `nothing`")), "{failures:?}");
        for name in ["r1_later", "r6_shuttle"] {
            assert!(failures.contains(&broke(&broken, name)), "{failures:?}");
        }
    }

    /// The full tier alone finds what fails on the change by itself, each tree's tests with that tree's own `nya`.
    #[test]
    fn the_full_tier_is_judged_without_a_run_before_it() {
        let scratch = Scratch::new("parent-tier");
        let root = &scratch.0;
        let manifest = "[package]\nname = \"nya-tests\"\nedition = \"2024\"\nautotests = false\n\n\
                        [workspace]\nmembers = [\"nya\"]\n\n[package.metadata.ci]\nfull = [\"cli\"]\n\n\
                        [lib]\npath = \"lib.rs\"\n\n[[test]]\nname = \"cli\"\npath = \"tests/cli.rs\"\n\n\
                        [[test]]\nname = \"other\"\npath = \"tests/other.rs\"\n";
        let spawns = |name: &str| {
            let run = "std::process::Command::new(std::env::var(\"NYA_BIN\").unwrap()).status().unwrap().success()";
            format!("#[test]\nfn {name}() {{ assert!({run}); }}\n")
        };
        write(root, ".gitignore", "target/\n");
        write(root, MANIFEST_PATH, manifest);
        write(root, "lib.rs", "");
        write(root, "nya/Cargo.toml", "[package]\nname = \"nya\"\nedition = \"2024\"\n");
        write(root, "nya/src/main.rs", "fn main() {}\n");
        write(root, "tests/cli.rs", &(spawns("r1_lost") + "#[test]\nfn r2_open() { panic!(); }\n"));
        write(root, "tests/other.rs", "#[test]\nfn r3_fast() {}\n");
        write(root, crate::PROJECT_SPEC_PATH, "");
        let parent = scratch.commit("first");
        write(root, "nya/src/main.rs", "fn main() { std::process::exit(1); }\n");
        write(root, "tests/other.rs", "#[test]\nfn r3_fast() { panic!(); }\n");

        let ids = ["tests/cli.rs::r1_lost", "tests/cli.rs::r2_open", "tests/other.rs::r3_fast"];
        let judged = ParentComparison {
            root,
            target: &root.join("target/build"),
            tests: Tests::FullTier,
            failing: &FailingTests::default(),
            listed: &ids.map(|id| listed(id, "P4")),
            targets: &test_targets_parse(&toml_parse(MANIFEST_PATH, manifest).unwrap_or_default()).unwrap_or_default(),
            paths: &["tests/cli.rs".to_owned(), "tests/other.rs".to_owned()],
            shuttle: &[],
            alone: &["cli".to_owned()],
            limits: LIMITS,
        };
        let mut failures = Failures::default();
        let lines =
            judged.tests_compare(&parent, &mut failures).unwrap_or_else(|failures| panic!("{:?}", failures.lines));
        let how = format!("passes on the parent {} and fails on the change", &parent[..12]);
        let lost = format!("ci: FAIL parent {} {how} without a dated Decisions entry naming it", ids[0]);
        assert_eq!((failures.lines, lines), (vec![lost], Vec::new()));
    }

    /// A target of both builds under `full`: a fault of the development build alone is found though the release passes
    /// on both sides, and a test that was red on that build before is no regression though the parent's release passes
    /// it.
    #[test]
    fn a_failure_is_judged_in_the_build_it_happened_in() {
        let scratch = Scratch::new("parent-builds");
        let root = &scratch.0;
        let manifest = "[package]\nname = \"nya-tests\"\nedition = \"2024\"\nautotests = false\n\n\
                        [workspace]\nmembers = [\"nya\"]\n\n[package.metadata.ci]\nboth = [\"cli\"]\n\n\
                        [lib]\npath = \"lib.rs\"\n\n[[test]]\nname = \"cli\"\npath = \"tests/cli.rs\"\n";
        let tests = "#[test]\nfn r1_broke() { assert!(nya_tests::holds()); }\n\
                     #[test]\nfn r2_open() { assert!(!cfg!(debug_assertions)); }\n";
        write(root, ".gitignore", "target/\n");
        write(root, MANIFEST_PATH, manifest);
        write(root, "lib.rs", "pub fn holds() -> bool { true }\n");
        write(root, "nya/Cargo.toml", "[package]\nname = \"nya\"\nedition = \"2024\"\n");
        write(root, "nya/src/main.rs", "fn main() {}\n");
        write(root, "tests/cli.rs", tests);
        write(root, crate::PROJECT_SPEC_PATH, "");
        let parent = scratch.commit("first");
        write(root, "lib.rs", "pub fn holds() -> bool { !cfg!(debug_assertions) }\n");

        let ids = ["tests/cli.rs::r1_broke", "tests/cli.rs::r2_open"];
        let in_debug = ids.map(str::to_owned).into();
        let judged = ParentComparison {
            root,
            target: &root.join("target/build"),
            tests: Tests::Of(Mode::Full),
            failing: &FailingTests { in_debug, ..FailingTests::default() },
            listed: &ids.map(|id| listed(id, "P4")),
            targets: &test_targets_parse(&toml_parse(MANIFEST_PATH, manifest).unwrap_or_default()).unwrap_or_default(),
            paths: &["tests/cli.rs".to_owned()],
            shuttle: &[],
            alone: &[],
            limits: LIMITS,
        };
        let mut failures = Failures::default();
        let lines =
            judged.tests_compare(&parent, &mut failures).unwrap_or_else(|failures| panic!("{:?}", failures.lines));
        let how = format!("passes on the parent {} and fails on the change", &parent[..12]);
        let broke = format!("ci: FAIL parent {} {how} without a dated Decisions entry naming it", ids[0]);
        assert_eq!((failures.lines, lines), (vec![broke], Vec::new()));
    }

    #[test]
    fn sources_changed_reads_only_paths_under_a_source_root() {
        let paths = |list: &[&str]| list.iter().map(|path| (*path).to_owned()).collect::<Vec<_>>();
        assert!(!sources_changed(&paths(&[])));
        assert!(!sources_changed(&paths(&[
            "tests/lex.rs",
            "docs/PROJECT_SPEC.md",
            "docs/TODO.md",
            "benches/budgets.toml"
        ])));
        assert!(!sources_changed(&paths(&["cratesque/lib.rs", "tests/crates/lib.rs"])));
        for source in ["crates/frontend/src/syntax.rs", "lib/std/io.nl", "xtask/src/parent.rs", "fuzz/Cargo.toml"] {
            assert!(sources_changed(&paths(&["tests/lex.rs", source])), "{source}");
        }
    }

    #[test]
    fn worktree_and_overlay_follow_the_change() {
        let scratch = Scratch::new("parent");
        let root = &scratch.0;
        let manifest = |name: &str| {
            format!("[package]\nname = \"scratch\"\n\n[[test]]\nname = \"{name}\"\npath = \"tests/{name}.rs\"\n")
        };
        write(root, ".gitignore", "target/\n");
        write(root, MANIFEST_PATH, &manifest("first"));
        write(root, "tests/first.rs", "#[test]\nfn one() {}\n");
        let first = scratch.commit("first");
        write(root, MANIFEST_PATH, &manifest("second"));
        write(root, "tests/second.rs", "#[test]\nfn two() { assert!(true); }\n");
        scratch.commit("second");

        let Ok(parent_found) = parent_tests(root, &first) else { panic!("the parent's tests read") };
        assert_eq!(parent_found.keys().cloned().collect::<Vec<_>>(), [function("first", "one")]);

        for _ in 0..2 {
            let Ok(worktree) = worktree_prepare(root, &first) else { panic!("the worktree is prepared") };
            assert_eq!(worktree, root.join(WORKTREE_PATH));
            assert!(worktree.join("tests/first.rs").is_file() && !worktree.join("tests/second.rs").exists());
            assert!(!worktree.join("stray.txt").exists(), "a reset worktree is cleaned");
            let paths = ["tests/second.rs".to_owned()];
            let Ok(()) = change_tests_overlay(root, &worktree, &paths) else { panic!("the overlay is laid") };
            assert!(worktree.join("tests/second.rs").is_file() && !worktree.join("tests/first.rs").exists());
            let text = fs::read_to_string(worktree.join(MANIFEST_PATH)).expect("the manifest reads");
            assert!(text.contains("second") && !text.contains("first"), "{text}");
            let Ok(head) = git("parent", &["rev-parse", "HEAD"], &worktree) else { panic!("the worktree has a HEAD") };
            assert_eq!(head.trim(), first);
            write(&worktree, "stray.txt", "left by a run");
        }
        fs::remove_dir_all(root.join("target")).expect("the worktree is removed");
    }

    /// `crates/nya/build.rs` runs again for every move of the checked out branch, loose or packed, logged or not, from
    /// this worktree or another, and never for another ref: a fetch or another worktree's commit must not link `nya`
    /// again.
    #[test]
    fn nya_build_script_watches_no_ref_but_the_checked_out_branch() {
        let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let root = directory_create("build-script");
        let scratch = Scratch(root.clone());
        let script = root.join("build-script");
        let compiled = Command::new("rustc")
            .args(["--edition", "2024", "-C", "linker=clang", "-C", "link-arg=-fuse-ld=mold", "-o"])
            .args([&script, &checkout.join("crates/nya/build.rs")])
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
            git_in(&main, &["init", "--quiet", "--initial-branch=trunk", "--template=", &format]);
            git_in(&main, &["config", "core.hooksPath", "/dev/null"]);
            git_in(&main, &["config", "core.logAllRefUpdates", logged]);
            write(&main, "file", "");
            git_in(&main, &["add", "--all"]);
            for message in ["first", "second", "third", "fourth"] {
                git_in(&main, &["commit", "--quiet", "--allow-empty", "--message", message]);
            }
            let linked = root.join(format!("{format}-{logged}-linked"));
            let linked_name = linked.to_str().expect("a UTF-8 path").to_owned();
            git_in(&main, &["worktree", "add", "--quiet", "-b", "side", &linked_name]);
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
                        git_in(&main, &["pack-refs", "--all"]);
                    }
                    let before = watched(tree);
                    git_in(from, arguments);
                    let written = |(time, path): &(std::time::SystemTime, PathBuf)| {
                        fs::metadata(path).and_then(|now| now.modified()).map_or(true, |now| now != *time)
                    };
                    assert!(before.iter().any(written), "{format} {logged} {arguments:?} writes none of {before:?}");
                }
                git_in(tree, &["checkout", "--quiet", branch.trim_start_matches("refs/heads/")]);
            }
            if format == "--ref-format=files" && logged == "true" {
                for packed in [false, true] {
                    if packed {
                        git_in(&main, &["pack-refs", "--all"]);
                    }
                    let before = watched(&main);
                    git_in(&linked, &["commit", "--quiet", "--allow-empty", "--message", "elsewhere"]);
                    git_in(&main, &["update-ref", "refs/remotes/origin/trunk", "HEAD"]);
                    git_in(&main, &["update-ref", "refs/tags/tag", "HEAD"]);
                    assert_eq!(watched(&main), before, "another ref's move writes a watched file, packed {packed}");
                }
            }
        }
        drop(scratch);
    }
}
