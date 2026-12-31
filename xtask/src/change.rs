//! The change the gate judges, PROJECT_SPEC, Development, and `cargo xtask budgets`, which holds it to the budgets it
//! found.
//!
//! In go a checkout and, where the command line names it, the parent commit. A check runs these steps:
//!
//! 1. `Change::from_arguments` reads `--parent <sha>` or finds the parent with `parent_commit`, and lists the unlanded
//!    commits between the two with `change_parts_list`. `cargo xtask ci` finds the parent once, before a step can write
//!    to a tracked file, and hands it to every check.
//! 2. `Change::check` gives the check the files before and after the whole change, with the dated Decisions entries the
//!    change adds, `Decisions::between`.
//! 3. `Change::parts_check` does the same for each unlanded commit, so that a later one hides nothing.
//!
//! `budgets_run` is such a check: `budgets_check` fails a budget of `benches/budgets.toml` that is loosened, reset or
//! dropped, unless a dated decision of the change names its row.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::{Command, Output};

use crate::traceability::line_print;
use crate::{BUDGETS_PATH, Failures, PROJECT_SPEC_PATH, arguments_end, toml_parse};

/// What `--parent` says for a change whose commit has no parent.
pub const PARENT_NONE: &str = "none";
/// The trunk as its remote holds it: every commit there was judged before its push.
pub const LANDED_REF: &str = "refs/remotes/origin/master";
/// What a check of the change says where there is none.
pub const NOTHING_LINE: &str = "ci: skip change, nothing differs from origin/master";
/// What a run in a repository without a remote says once.
pub const REMOTE_MISSING_LINE: &str =
    "ci: skip landed no remote is configured, so an earlier commit that has not landed is not judged";
/// The keys of `benches/budgets.toml` that bound a cost: none rises, none is dropped.
const CEILINGS: &[&str] =
    &["instructions", "instructions_per_byte", "lines", "gate_ms", "budget_ms", "target_ms", "survivors"];
/// The table whose every number bounds the calls to the allocator, R-378: a missing one is 0, so none is added and one
/// that is dropped tightened.
const SCALING_TABLE: &str = "scaling";
/// The keys that bound a rate from below: none falls, none is dropped.
const FLOORS: &[&str] = &["one_mutation_pass_rate", "speedup_8"];
/// The keys whose 0 means unmeasured, so a first count is no rise and a reset to 0 lifts the gate.
const UNMEASURED_AT_ZERO: &[&str] = &["instructions", "instructions_per_byte"];

/// The variables git calls its repository's own, `git rev-parse --local-env-vars`, which point it at another repository,
/// index or configuration than those of the directory it runs in, as a hook's git sets them, and the ref namespace.
pub const GIT_REPOSITORY_VARIABLES: &[&str] = &[
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_CONFIG",
    "GIT_CONFIG_COUNT",
    "GIT_CONFIG_PARAMETERS",
    "GIT_DIR",
    "GIT_GRAFT_FILE",
    "GIT_IMPLICIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_NAMESPACE",
    "GIT_NO_REPLACE_OBJECTS",
    "GIT_OBJECT_DIRECTORY",
    "GIT_PREFIX",
    "GIT_REPLACE_REF_BASE",
    "GIT_SHALLOW_FILE",
    "GIT_WORK_TREE",
];

// ---------------------------------------------------------------------------------------------------------- the change

/// The change against its parent commit.
pub struct Change {
    /// The step that judges it, which its failures name.
    step: String,
    /// The parent's full id, `None` when the change's commit has none.
    pub parent: Option<String>,
    /// What the working tree is judged against: the parent, or `HEAD` where the trunk's remote holds it, since what
    /// landed passed its own gate.
    base: Option<String>,
    /// Whether the trunk's remote holds `HEAD`.
    landed: bool,
    parts: Vec<ChangePart>,
}

/// An unlanded commit against one of its parents, or the edits, `after` `None`, against `HEAD`, the next such commit.
struct ChangePart {
    before: String,
    after: Option<String>,
}

/// The change a command line names, with the arguments left.
pub struct ChangeArguments {
    pub change: Change,
    pub rest: Vec<String>,
}

impl Change {
    /// Takes `--parent <sha|none>` out of `arguments` and gives the change against it, resolving the parent when the
    /// line does not name it.
    pub fn from_arguments(step: &str, arguments: &[String], root: &Path) -> Result<ChangeArguments, Failures> {
        let mut rest = arguments.to_vec();
        let Some(index) = rest.iter().position(|argument| argument == "--parent") else {
            let parent = parent_commit(step, root)?;
            if parent.remote_missing {
                line_print(REMOTE_MISSING_LINE);
            }
            return Ok(ChangeArguments { change: Self::since_parent(step, parent.commit, root)?, rest });
        };
        let named: Vec<String> = rest.drain(index..(index + 2).min(rest.len())).collect();
        let [_, revision] = named.as_slice() else {
            return Err(Failures::one("xtask", step, "--parent needs a commit or none"));
        };
        if revision == PARENT_NONE {
            return Ok(ChangeArguments { change: Self::since_parent(step, None, root)?, rest });
        }
        let parent = commit_resolve(step, root, revision)?
            .ok_or_else(|| Failures::one("xtask", step, format!("--parent {revision} is no commit")))?;
        Ok(ChangeArguments { change: Self::since_parent(step, Some(parent), root)?, rest })
    }

    fn since_parent(step: &str, parent: Option<String>, root: &Path) -> Result<Self, Failures> {
        let head = commit_resolve(step, root, "HEAD")?;
        let landed = head_is_landed(step, root, head.as_deref())?;
        let base = if landed { head.clone() } else { parent.clone() };
        let mut parts = Vec::new();
        if let Some(base) = &base
            && let Some(head) = &head
            && base != head
        {
            parts = change_parts_list(step, root, base, head)?;
        }
        Ok(Self { step: step.to_owned(), parent, base, landed, parts })
    }

    /// Runs `check` over the texts of `paths` before and after, a missing file an empty text, and whether the dated
    /// Decisions entries added between the two name a word. The whole change, its base against the working tree as its
    /// files stand, is judged always, and each part of it beside that. Gives whether nothing differs from the trunk's
    /// remote, so that nothing was judged.
    pub fn check(
        &self,
        root: &Path,
        paths: &[&str],
        check: impl Fn(&[String], &[String], &dyn Fn(&str) -> bool) -> Result<(), Failures>,
    ) -> Result<bool, Failures> {
        let Some(base) = &self.base else { return Ok(false) };
        let decided = Decisions::between(&self.step, root, base, None)?;
        let before = self.files_in_commit_or_tree(root, paths, Some(base))?;
        let after = self.files_in_commit_or_tree(root, paths, None)?;
        if self.landed && before == after && !tracked_files_differ(&self.step, root)? {
            return Ok(true);
        }
        let mut failures = check(&before, &after, &|name| decided.names(name)).err().unwrap_or_default();
        let hidden = self.parts_check(root, paths, &failures.lines, check)?;
        failures.lines.extend(hidden);
        failures.into_result().map(|()| false)
    }

    /// The failures of each unlanded commit and of the edits that `whole`, those of the whole change, does not hold,
    /// each naming its commit. They are judged by their own entries and those of the commits before that the tree still
    /// holds, only for what a later one hides from the whole: a gate test frozen in one and rewritten in the next is
    /// new to both.
    fn parts_check(
        &self,
        root: &Path,
        paths: &[&str],
        whole: &[String],
        check: impl Fn(&[String], &[String], &dyn Fn(&str) -> bool) -> Result<(), Failures>,
    ) -> Result<Vec<String>, Failures> {
        let entries_at = |revision: Option<&str>| -> Result<String, Failures> {
            let specification = file_in_commit_or_tree(&self.step, root, revision, PROJECT_SPEC_PATH)?;
            Ok(dated_entries(&specification.unwrap_or_default()))
        };
        let entries_now = entries_at(None)?;
        let mut decided_so_far = Vec::new();
        let mut hidden = Vec::new();
        for part in &self.parts {
            let before = part.before.as_str();
            let after = part.after.as_deref();
            let entries_before = entries_at(Some(before))?;
            let decisions = Decisions::between(&self.step, root, before, after)?;
            decided_so_far.push(PartDecisions { decisions, entries_before });
            let texts_before = self.files_in_commit_or_tree(root, paths, Some(before))?;
            let texts_after = self.files_in_commit_or_tree(root, paths, after)?;
            if texts_before == texts_after {
                continue;
            }
            let decides = |name: &str| decided_so_far.iter().any(|part| part.still_names(name, &entries_now));
            let failures = check(&texts_before, &texts_after, &decides).err().unwrap_or_default();
            let place = after.map_or("the working tree", |commit| &commit[..12]);
            for line in failures.lines.iter().filter(|line| !whole.contains(line)) {
                hidden.push(format!("{line}, in {place}"));
            }
        }
        Ok(hidden)
    }

    /// The texts of `paths` at the revision, or in the working tree without one, a missing file an empty text.
    fn files_in_commit_or_tree(
        &self,
        root: &Path,
        paths: &[&str],
        revision: Option<&str>,
    ) -> Result<Vec<String>, Failures> {
        let mut texts = Vec::new();
        for path in paths {
            texts.push(file_in_commit_or_tree(&self.step, root, revision, path)?.unwrap_or_default());
        }
        Ok(texts)
    }
}

/// The commit a change is measured against.
pub struct Parent {
    /// `None` when the change is the repository's first commit.
    pub commit: Option<String>,
    /// Whether the repository has no remote, so that nothing says which commits landed.
    pub remote_missing: bool,
}

/// The commit the change is measured against. The change is everything the trunk's remote does not hold, committed or
/// not, so its parent is the commit where `HEAD` left the remote. With no commit beyond it, or no remote, that is
/// `HEAD` while a tracked file differs from it, else `HEAD^`. An untracked file alone, a scratch file or a new one not
/// yet added, leaves the last commit in the change, since `HEAD` would hold every committed file against itself. A
/// history that cannot say what landed is an error, never a skip: a shallow clone, a remote never fetched, two
/// histories that share no commit.
pub fn parent_commit(step: &str, root: &Path) -> Result<Parent, Failures> {
    if git(step, &["rev-parse", "--is-shallow-repository"], root)?.trim() != "false" {
        let message = "a shallow clone holds no history to judge the change by; run git fetch --unshallow";
        return Err(Failures::one(step, "git", message));
    }
    let landed = commit_resolve(step, root, LANDED_REF)?;
    if landed.is_none() && !git(step, &["remote"], root)?.trim().is_empty() {
        return Err(Failures::one(step, LANDED_REF, "is missing beside a remote; run git fetch origin"));
    }
    let remote_missing = landed.is_none();
    if let Some(landed) = landed
        && let Some(head) = commit_resolve(step, root, "HEAD")?
    {
        let left = merge_base(step, root, &landed, &head)?;
        if left != head {
            return Ok(Parent { commit: Some(left), remote_missing });
        }
    }
    let revision = if tracked_files_differ(step, root)? { "HEAD" } else { "HEAD^" };
    Ok(Parent { commit: commit_resolve(step, root, revision)?, remote_missing })
}

/// Whether a tracked file differs from `HEAD`.
fn tracked_files_differ(step: &str, root: &Path) -> Result<bool, Failures> {
    let status = git(step, &["status", "--porcelain", "--untracked-files=no"], root)?;
    Ok(!status.trim().is_empty())
}

/// Whether the trunk's remote holds `head`.
fn head_is_landed(step: &str, root: &Path, head: Option<&str>) -> Result<bool, Failures> {
    let Some(landed) = commit_resolve(step, root, LANDED_REF)? else { return Ok(false) };
    let Some(head) = head else { return Ok(false) };
    Ok(merge_base(step, root, &landed, head)? == head)
}

/// The unlanded commits, oldest first, and the edits, each against each of its parents: a merge that keeps one side
/// takes back what the other tightened.
fn change_parts_list(step: &str, root: &Path, parent: &str, head: &str) -> Result<Vec<ChangePart>, Failures> {
    let mut parts = Vec::new();
    let arguments = ["rev-list", "--reverse", "--topo-order", "--parents", head, &format!("^{parent}")];
    for line in git(step, &arguments, root)?.lines() {
        let mut ids = line.split(' ').map(str::to_owned);
        let after = ids.next();
        parts.extend(ids.map(|before| ChangePart { before, after: after.clone() }));
    }
    parts.push(ChangePart { before: head.to_owned(), after: None });
    Ok(parts)
}

// ----------------------------------------------------------------------------------------------------------- decisions

/// What a part of the change decides, and the dated entries that stood before it.
struct PartDecisions {
    decisions: Decisions,
    entries_before: String,
}

impl PartDecisions {
    /// Whether the part names the word and `entries_now`, the tree's, still does: an entry taken out again once it was
    /// used decides nothing, so the tree has to name the word more often than what stood before the entry did.
    fn still_names(&self, name: &str, entries_now: &str) -> bool {
        self.decisions.names(name)
            && word_count_in_text(entries_now, name) > word_count_in_text(&self.entries_before, name)
    }
}

/// What a change adds to the dated Decisions entries, whole ones and lines of one that stood before, and what it takes
/// out of the file.
pub struct Decisions {
    added: String,
    removed: String,
}

impl Decisions {
    /// Between a commit and another, or the working tree without one.
    pub fn between(step: &str, root: &Path, before: &str, after: Option<&str>) -> Result<Self, Failures> {
        // Every line of the file as context, so that an added line shows the entry it stands in.
        let options = ["diff", "--no-color", "--no-ext-diff", "--no-textconv", "--unified=1000000000", before];
        let path = ["--", PROJECT_SPEC_PATH];
        let arguments: Vec<&str> = options.into_iter().chain(after).chain(path).collect();
        git(step, &arguments, root).map(|diff| Self::parse(&diff))
    }

    /// An entry is a line `- YYYY-MM-DD, ...` with the lines indented under it.
    fn parse(diff: &str) -> Self {
        let mut added = String::new();
        let mut removed = String::new();
        let mut dated = false;
        // Neither the header, whose `+++` is no added line, nor `\ No newline at end of file`.
        let lines = diff.lines().skip_while(|line| !line.starts_with("@@")).skip(1);
        for line in lines.filter(|line| !line.starts_with('\\')) {
            if let Some(line) = line.strip_prefix('-') {
                removed.extend([line, "\n"]);
                continue;
            }
            let text = line.get(1..).unwrap_or_default();
            dated = entry_continues(text, dated);
            if dated && line.starts_with('+') {
                added.extend([text, "\n"]);
            }
        }
        Self { added, removed }
    }

    /// Whether the entries name the word anew: a line written again with the word it held decides nothing.
    pub fn names(&self, name: &str) -> bool {
        word_count_in_text(&self.added, name) > word_count_in_text(&self.removed, name)
    }
}

/// The dated entries of a whole file, as `Decisions::parse` takes them out of a diff.
fn dated_entries(text: &str) -> String {
    let mut dated = false;
    let mut entries = String::new();
    for line in text.lines() {
        dated = entry_continues(line, dated);
        if dated {
            entries.extend([line, "\n"]);
        }
    }
    entries
}

/// Whether a line belongs to a dated entry, `dated` saying whether the line before it does.
fn entry_continues(line: &str, dated: bool) -> bool {
    match line.strip_prefix("- ") {
        Some(entry) => date_leads(entry),
        None => dated && line.starts_with("  "),
    }
}

/// Whether `text` starts with `YYYY-MM-DD,`.
fn date_leads(text: &str) -> bool {
    let shape = b"dddd-dd-dd,";
    text.len() > shape.len()
        && text.bytes().zip(shape).all(|(byte, expected)| match expected {
            b'd' => byte.is_ascii_digit(),
            _ => byte == *expected,
        })
}

/// Whether `text` holds `name` with no identifier character on either side, so `stage.lex` is not named by
/// `stage.lexer`.
pub fn text_names_word(text: &str, name: &str) -> bool {
    word_count_in_text(text, name) > 0
}

fn word_count_in_text(text: &str, name: &str) -> usize {
    let continues_word = |character: char| character.is_alphanumeric() || character == '_';
    let mut count = 0;
    for (start, _) in text.match_indices(name) {
        let before = &text[..start];
        let after = &text[start + name.len()..];
        if !before.ends_with(continues_word) && !after.starts_with(continues_word) {
            count += 1;
        }
    }
    count
}

// ------------------------------------------------------------------------------------------------------------- budgets

/// `budgets [--parent <sha|none>]`.
pub fn budgets_run(arguments: &[String]) -> Result<(), Failures> {
    let root = Path::new(".");
    let arguments = Change::from_arguments("budgets", arguments, root)?;
    arguments_end("budgets", &arguments.rest)?;
    if budgets_change_check(&arguments.change, root)? {
        line_print(NOTHING_LINE);
    }
    Ok(())
}

fn budgets_change_check(change: &Change, root: &Path) -> Result<bool, Failures> {
    change.check(root, &[BUDGETS_PATH], |before, after, decides| {
        let before = toml_parse(BUDGETS_PATH, &before[0])?;
        let after = toml_parse(BUDGETS_PATH, &after[0])?;
        budgets_check(&before, &after, decides).into_result()
    })
}

/// Fails every budget `parent` holds that `now` loosens, and every scaling row it adds, that `decides` does not name.
fn budgets_check(parent: &toml::Table, now: &toml::Table, decides: impl Fn(&str) -> bool) -> Failures {
    let mut budgets_before = BTreeMap::new();
    budgets_collect("", parent, &mut budgets_before);
    let mut budgets_now = BTreeMap::new();
    budgets_collect("", now, &mut budgets_now);
    let mut failures = Failures::default();
    let places: BTreeSet<&BudgetPlace> = budgets_before.keys().chain(budgets_now.keys()).collect();
    for place in places {
        let BudgetPlace { row, key } = place;
        let before = budgets_before.get(place).copied();
        let now = budgets_now.get(place).copied();
        let loosened = match before {
            _ if row_is_scaling(row) => scaling_loosened(before, now),
            Some(before) => budget_loosened(key, before, now),
            None => None,
        };
        let Some(how) = loosened else { continue };
        // A table that is itself one row, `[diagnostics]`, is too common a word to name it by.
        let name = if row.contains('.') { row } else { key };
        if !decides(name) {
            failures.push("budgets", row, format!("{key} {how} without a dated Decisions entry naming {name}"));
        }
    }
    failures
}

/// A budget's place: its row's dotted name and its key.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct BudgetPlace {
    row: String,
    key: String,
}

/// Every number of the table whose key is a budget's.
fn budgets_collect(row: &str, table: &toml::Table, budgets: &mut BTreeMap<BudgetPlace, f64>) {
    for (key, value) in table {
        if let Some(inner) = value.as_table() {
            let name = if row.is_empty() { key.clone() } else { format!("{row}.{key}") };
            budgets_collect(&name, inner, budgets);
            continue;
        }
        let is_budget = row_is_scaling(row) || CEILINGS.contains(&key.as_str()) || FLOORS.contains(&key.as_str());
        let number = value.as_float().or_else(|| value.as_integer().map(|integer| integer as f64));
        if is_budget && let Some(number) = number {
            budgets.insert(BudgetPlace { row: row.to_owned(), key: key.clone() }, number);
        }
    }
}

fn row_is_scaling(row: &str) -> bool {
    row.split('.').next() == Some(SCALING_TABLE)
}

/// How `now` loosens a row of allocator calls, 0 where there is none, `None` when it does not.
fn scaling_loosened(before: Option<f64>, now: Option<f64>) -> Option<String> {
    let now = now?;
    match before {
        Some(before) => (now > before).then(|| format!("raised from {before} to {now}")),
        None => (now > 0.0).then(|| format!("added at {now}")),
    }
}

/// How `now` loosens the budget `key` that stood at `before`, `None` when it does not.
fn budget_loosened(key: &str, before: f64, now: Option<f64>) -> Option<String> {
    let is_unmeasured = |value: f64| UNMEASURED_AT_ZERO.contains(&key) && value == 0.0;
    if is_unmeasured(before) {
        return None;
    }
    let Some(now) = now else { return Some(format!("dropped, {before} on the parent")) };
    if is_unmeasured(now) {
        return Some(format!("reset from {before} to 0"));
    }
    if FLOORS.contains(&key) {
        return (now < before).then(|| format!("lowered from {before} to {now}"));
    }
    (now > before).then(|| format!("raised from {before} to {now}"))
}

// ----------------------------------------------------------------------------------------------------------------- git

/// Git over the repository of `directory`, whatever repository the caller's environment names.
pub fn git_command(directory: &Path) -> Command {
    let mut command = Command::new("git");
    command.current_dir(directory);
    for name in GIT_REPOSITORY_VARIABLES {
        command.env_remove(name);
    }
    command
}

/// What git printed and how it ended. It takes no lock it can do without: a `git status` that refreshes the index looks
/// to `crates/nya/build.rs` like a change of the tree, and `nya` links again.
fn git_output(step: &str, arguments: &[&str], directory: &Path) -> Result<Output, Failures> {
    let mut command = git_command(directory);
    command.arg("--no-optional-locks").args(arguments);
    command.output().map_err(|error| Failures::one(step, "git", error))
}

/// Git's output, a failure under the name of the step that asks.
pub fn git(step: &str, arguments: &[&str], directory: &Path) -> Result<String, Failures> {
    let output = git_output(step, arguments, directory)?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr).lines().next().unwrap_or_default().to_owned();
        return Err(Failures::one(step, format!("git_{}", arguments.first().unwrap_or(&"")), message));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The last commit both hold; git says nothing when there is none.
fn merge_base(step: &str, root: &Path, landed: &str, head: &str) -> Result<String, Failures> {
    let output = git_output(step, &["merge-base", landed, head], root)?;
    match output.status.code() {
        Some(0) => Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned()),
        Some(1) => Err(Failures::one(step, LANDED_REF, "shares no commit with HEAD; fetch the full history")),
        _ => Err(Failures::one(step, "git_merge-base", String::from_utf8_lossy(&output.stderr).trim())),
    }
}

pub fn commit_resolve(step: &str, root: &Path, revision: &str) -> Result<Option<String>, Failures> {
    let output = git_output(step, &["rev-parse", "--verify", "--quiet", &format!("{revision}^{{commit}}")], root)?;
    Ok(output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned()))
}

/// The text of `path` at `commit`, `None` when the commit does not hold it.
pub fn file_in_commit(step: &str, root: &Path, commit: &str, path: &str) -> Result<Option<String>, Failures> {
    if git(step, &["ls-tree", "--name-only", commit, "--", path], root)?.trim().is_empty() {
        return Ok(None);
    }
    git(step, &["show", &format!("{commit}:{path}")], root).map(Some)
}

/// The text of `path` at the revision, or in the working tree without one.
fn file_in_commit_or_tree(
    step: &str,
    root: &Path,
    revision: Option<&str>,
    path: &str,
) -> Result<Option<String>, Failures> {
    if let Some(revision) = revision {
        return file_in_commit(step, root, revision, path);
    }
    match std::fs::read_to_string(root.join(path)) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Failures::one("read", path, error)),
    }
}

/// A scratch repository under the workspace's `target/`, removed when dropped.
#[cfg(test)]
pub mod scratch {
    use std::fs;
    use std::io::Write;
    use std::path::PathBuf;
    use std::process::Stdio;

    use super::*;

    pub struct Scratch(pub PathBuf);

    impl Scratch {
        /// A fresh repository holding no commit.
        pub fn new(name: &str) -> Self {
            let scratch = Self(directory_create(name));
            scratch.git(&["init", "--quiet", "--initial-branch=master", "--template="]);
            // The calls under test read the user's configuration; the repository's own keeps its hooks from them.
            scratch.git(&["config", "core.hooksPath", "/dev/null"]);
            scratch
        }

        pub fn path(&self) -> &Path {
            &self.0
        }

        pub fn git(&self, arguments: &[&str]) {
            git_in(&self.0, arguments);
        }

        pub fn commit(&self, message: &str) -> String {
            self.git(&["add", "--all"]);
            self.git(&["commit", "--quiet", "--message", message]);
            git("parent", &["rev-parse", "HEAD"], &self.0).map(|sha| sha.trim().to_owned()).unwrap_or_default()
        }
    }

    /// An empty directory of this process under `target/xtask-tests/`.
    pub fn directory_create(name: &str) -> PathBuf {
        let shared = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/xtask-tests");
        let root = shared.join(format!("{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("the scratch directory is made");
        root
    }

    impl Drop for Scratch {
        /// The directory around it stays: another test may be about to make its own there.
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Tests run side by side, so one may begin while another ends.
    #[test]
    fn scratch_directories_come_and_go_side_by_side() {
        std::thread::scope(|scope| {
            for thread in 0..4 {
                scope.spawn(move || {
                    for _ in 0..20_000 {
                        drop(Scratch(directory_create(&format!("side-by-side-{thread}"))));
                    }
                });
            }
        });
    }

    /// Git as no user's configuration or hook changes it, in a repository of a scratch directory.
    pub fn git_in(directory: &Path, arguments: &[&str]) {
        let status = Command::new("git")
            .args(["-c", "user.name=xtask", "-c", "user.email=xtask@localhost", "-c", "commit.gpgsign=false"])
            .args(arguments)
            .current_dir(directory)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .env_remove("GIT_OPTIONAL_LOCKS")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .expect("git runs");
        assert!(status.success(), "git {arguments:?} fails");
    }

    pub fn write(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        fs::create_dir_all(path.parent().expect("a file has a directory")).expect("the directory is made");
        fs::write(path, text).expect("the file is written");
    }

    /// Writes an executable script through a child process. Were it written here, a process another test's thread starts
    /// meanwhile would inherit the open file until its own exec, and the script would not start: "Text file busy".
    pub fn program_write(path: &Path, script: &str) {
        let mut writer = Command::new("sh")
            .args(["-c", "cat > \"$0\" && chmod 755 \"$0\""])
            .arg(path)
            .stdin(Stdio::piped())
            .spawn()
            .expect("sh starts");
        let mut input = writer.stdin.take().expect("its input is piped");
        input.write_all(script.as_bytes()).expect("the script is handed over");
        drop(input);
        assert!(writer.wait().is_ok_and(|status| status.success()), "{} is written", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::scratch::{Scratch, write};
    use super::*;

    #[test]
    fn decisions_are_what_a_diff_adds_to_dated_entries() {
        let diff = "--- a/file\n+++ b/file\n@@ -1,9 +1,12 @@\n ## Decisions\n+outside `heading_test`\n\
                    +- 2026-12-22, the gates, by the designer: `first_test`,\n+  `second_test` and\n+    `third_test`.\n\
                    +- not dated `fourth_test`\n+  `fifth_test`\n - 2026-01-01, stood before\n   as its line did\n\
                    +  and names `sixth_test`,\n-  `seventh_test` once\n\\ No newline at end of file\n+  `seventh_test` twice, `eighth_test`.\n\
                    - 2026-01-02, stood and names `ninth_test`\n \n+  after a blank line `tenth_test`\n";
        let decisions = Decisions::parse(diff);
        for (name, named) in [
            ("first_test", true),
            ("second_test", true),
            ("third_test", true),
            ("sixth_test", true),
            ("eighth_test", true),
            ("heading_test", false),
            ("fourth_test", false),
            ("fifth_test", false),
            ("seventh_test", false),
            ("ninth_test", false),
            ("tenth_test", false),
        ] {
            assert_eq!(decisions.names(name), named, "{name}");
        }
    }

    #[test]
    fn names_takes_whole_words_only() {
        assert!(text_names_word("raises `stage.lex`.", "stage.lex"));
        assert!(text_names_word("stage.lexer and stage.lex", "stage.lex"));
        for text in ["raises stage.lexer", "raises substage.lex", "raises stage.lex_fast", ""] {
            assert!(!text_names_word(text, "stage.lex"), "{text}");
        }
    }

    #[test]
    fn change_keeps_the_parent_it_was_given_once_the_tree_is_dirty() {
        let scratch = Scratch::new("change");
        let root = &scratch.0;
        write(root, BUDGETS_PATH, "");
        let first = scratch.commit("first");
        write(root, BUDGETS_PATH, "\n");
        let second = scratch.commit("second");
        // A step of the gate writes to a tracked file: the parent resolved before it still judges the commit.
        write(root, BUDGETS_PATH, "\n\n");
        let arguments = ["--check", "--parent", &first].map(str::to_owned);
        let Ok(ChangeArguments { change: given, rest }) = Change::from_arguments("hash", &arguments, root) else {
            panic!("the parent is given")
        };
        assert_eq!((given.parent.as_deref(), rest), (Some(first.as_str()), vec!["--check".to_owned()]));
        assert_eq!((given.base.as_deref(), given.parts.len()), (Some(first.as_str()), 2), "the commit and the edit");
        let Ok(resolved) = Change::from_arguments("hash", &[], root) else { panic!("the parent resolves") };
        let resolved = resolved.change;
        assert_eq!((resolved.parent.as_deref(), resolved.parts.len()), (Some(second.as_str()), 0));

        for (arguments, message) in [
            (vec!["--parent"], "ci: FAIL xtask hash --parent needs a commit or none"),
            (vec!["--parent", "absent"], "ci: FAIL xtask hash --parent absent is no commit"),
        ] {
            let arguments: Vec<String> = arguments.into_iter().map(str::to_owned).collect();
            let Err(failures) = Change::from_arguments("hash", &arguments, root) else {
                panic!("{arguments:?} is refused")
            };
            assert_eq!(failures.lines, [message]);
        }
        let Ok(none) = Change::from_arguments("hash", &["--parent".to_owned(), "none".to_owned()], root) else {
            panic!("none is a parent")
        };
        let none = none.change;
        assert!(none.parent.is_none() && none.base.is_none() && none.parts.is_empty());
    }

    /// The parent, a failure its message.
    fn parent(root: &Path) -> Result<Option<String>, String> {
        parent_commit("parent", root).map(|parent| parent.commit).map_err(|failures| failures.lines.join("\n"))
    }

    /// A hook's git exports its repository, and `git status` against its index would move the parent.
    #[test]
    fn git_command_reads_the_repository_of_its_directory_alone() {
        let command = git_command(Path::new("."));
        let removed: Vec<_> = command.get_envs().filter(|(_, value)| value.is_none()).map(|(name, _)| name).collect();
        let Ok(local) = git("parent", &["rev-parse", "--local-env-vars"], Path::new(".")) else {
            panic!("git names its variables")
        };
        assert!(local.lines().any(|name| name == "GIT_INDEX_FILE"), "{local}");
        for name in local.lines() {
            assert!(removed.contains(&std::ffi::OsStr::new(name)), "{name}");
        }
    }

    #[test]
    fn parent_commit_is_head_while_dirty_and_its_parent_once_committed() {
        let scratch = Scratch::new("parent-commit");
        let root = &scratch.0;
        write(root, "file", "1\n");
        let first = scratch.commit("first");
        assert_eq!(parent(root), Ok(None), "a lone commit has no parent");
        write(root, "file", "2\n");
        assert_eq!(parent(root), Ok(Some(first.clone())), "an edit has HEAD as its parent");
        scratch.commit("second");
        assert_eq!(parent(root), Ok(Some(first.clone())), "a clean tree has HEAD^ as its parent");
        write(root, "stray", "1\n");
        assert_eq!(parent(root), Ok(Some(first.clone())), "a stray file is not the change, the commit is");
        assert!(matches!(
            file_in_commit("parent", root, &first, "file").as_ref().map(Option::as_deref),
            Ok(Some("1\n"))
        ));
        assert!(matches!(file_in_commit("parent", root, &first, "absent"), Ok(None)));
        assert!(parent(&root.join("absent")).is_err(), "git fails outside a tree");
    }

    /// The index holds a file's old times once they are set anew, which `git status` corrects.
    #[test]
    fn parent_commit_leaves_the_index_as_it_is() {
        let scratch = Scratch::new("parent-index");
        let root = &scratch.0;
        write(root, "file", "1\n");
        scratch.commit("first");
        // Seconds apart, since git takes times of one second as equal where it is built so.
        let earlier = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        let file = std::fs::File::options().write(true).open(root.join("file")).expect("the file opens");
        file.set_modified(earlier).expect("its time is set");
        let index = || std::fs::read(root.join(".git/index")).expect("the index reads");
        let before = index();
        assert_eq!(parent(root), Ok(None));
        assert!(index() == before, "a build that watches the index would start again");
        scratch.git(&["status", "--porcelain"]);
        assert!(index() != before, "git status alone writes it");
    }

    #[test]
    fn a_git_failure_names_the_step_that_asked() {
        let root = std::env::temp_dir().join(format!("nya-xtask-no-repository-{}", std::process::id()));
        std::fs::create_dir_all(&root).expect("the directory is made");
        // No repository above the directory answers for it either.
        std::fs::write(root.join(".git"), "gitdir: absent\n").expect("the file is written");
        for step in ["lines", "budgets", "hash", "parent"] {
            let Err(failures) = Change::from_arguments(step, &[], &root) else { panic!("{step} has a repository") };
            let start = format!("ci: FAIL {step} git_rev-parse ");
            assert!(failures.lines[0].starts_with(&start), "{:?}", failures.lines);
        }
        for step in ["trace", "ci"] {
            let Err(failures) = git(step, &["ls-files"], &root) else { panic!("{step} has a repository") };
            assert!(failures.lines[0].starts_with(&format!("ci: FAIL {step} git_ls-files ")), "{:?}", failures.lines);
        }
        std::fs::remove_dir_all(&root).expect("the directory is removed");
    }

    /// A history that does not say what landed ends the run; a repository without a remote says what it leaves out.
    #[test]
    fn parent_commit_fails_where_the_history_cannot_say_what_landed() {
        let scratch = Scratch::new("parent-history");
        let root = &scratch.0;
        write(root, "file", "1\n");
        scratch.commit("first");
        assert!(matches!(parent_commit("parent", root), Ok(Parent { remote_missing: true, .. })));
        scratch.git(&["remote", "add", "origin", "."]);
        let missing = "ci: FAIL parent refs/remotes/origin/master is missing beside a remote; run git fetch origin";
        assert_eq!(parent(root), Err(missing.to_owned()));
        scratch.git(&["update-ref", LANDED_REF, "HEAD"]);
        assert!(matches!(parent_commit("parent", root), Ok(Parent { remote_missing: false, .. })));

        write(root, "file", "2\n");
        scratch.commit("second");
        scratch.git(&["update-ref", LANDED_REF, "HEAD"]);
        // A path of its own transport, since git ignores the depth of a local clone.
        let origin = format!("file://{}", std::fs::canonicalize(root).expect("the repository is there").display());
        scratch.git(&["clone", "--quiet", "--depth", "1", &origin, "shallow"]);
        let shallow = "ci: FAIL parent git a shallow clone holds no history to judge the change by; run git fetch \
                       --unshallow";
        assert_eq!(parent(&root.join("shallow")), Err(shallow.to_owned()));

        scratch.git(&["checkout", "--quiet", "--orphan", "unrelated"]);
        scratch.commit("unrelated");
        let unrelated = "ci: FAIL parent refs/remotes/origin/master shares no commit with HEAD; fetch the full history";
        assert_eq!(parent(root), Err(unrelated.to_owned()));
    }

    #[test]
    fn parent_commit_is_where_the_change_left_the_remote() {
        let scratch = Scratch::new("parent-landed");
        let root = &scratch.0;
        let parent = || parent(root).unwrap_or_else(|failure| panic!("{failure}"));
        write(root, "file", "1\n");
        let first = scratch.commit("first");
        write(root, "file", "2\n");
        let landed = scratch.commit("landed");
        scratch.git(&["update-ref", LANDED_REF, "HEAD"]);
        assert_eq!(parent(), Some(first), "a landed commit is measured against its own parent");
        write(root, "file", "3\n");
        assert_eq!(parent().as_ref(), Some(&landed), "an edit on the landed commit is the change");
        scratch.commit("second");
        scratch.git(&["commit", "--quiet", "--allow-empty", "--message", "third"]);
        assert_eq!(parent().as_ref(), Some(&landed), "an unlanded commit under the last is part of the change");
        write(root, "file", "4\n");
        assert_eq!(parent().as_ref(), Some(&landed), "an edit hides no unlanded commit");

        // The remote moves on without the change.
        scratch.git(&["checkout", "--quiet", "--force", "--detach", &landed]);
        write(root, "other", "1\n");
        scratch.commit("another change");
        scratch.git(&["update-ref", LANDED_REF, "HEAD"]);
        scratch.git(&["checkout", "--quiet", "master"]);
        assert_eq!(parent(), Some(landed), "the remote's later commits are not the change");
    }

    /// What `cargo xtask budgets` says of the tree, each line without what all share.
    fn loosened(root: &Path) -> Vec<String> {
        let arguments =
            Change::from_arguments("budgets", &[], root).unwrap_or_else(|failures| panic!("{:?}", failures.lines));
        let said = match budgets_change_check(&arguments.change, root) {
            Ok(nothing) => {
                if nothing {
                    vec![NOTHING_LINE.to_owned()]
                } else {
                    Vec::new()
                }
            }
            Err(failures) => failures.lines,
        };
        let shared = " without a dated Decisions entry naming stage.parse";
        said.iter()
            .map(|line| line.replace("ci: FAIL budgets stage.parse instructions ", "").replace(shared, ""))
            .collect()
    }

    fn parse_budget(root: &Path, instructions: u32) {
        write(root, BUDGETS_PATH, &format!("[stage.parse]\ninstructions = {instructions}\n"));
    }

    fn entry_add(root: &Path) {
        entries_write(root, "- 2026-12-23, `stage.parse` rises.\n");
    }

    fn entries_write(root: &Path, entries: &str) {
        write(root, PROJECT_SPEC_PATH, &format!("## Decisions\n{entries}"));
    }

    /// A repository whose remote holds its one commit, a budget of 100 under the entries.
    fn landed(name: &str, entries: &str) -> Scratch {
        let scratch = Scratch::new(name);
        entries_write(&scratch.0, entries);
        parse_budget(&scratch.0, 100);
        scratch.commit("base");
        land(&scratch);
        scratch
    }

    fn land(scratch: &Scratch) {
        scratch.git(&["update-ref", LANDED_REF, "HEAD"]);
    }

    #[test]
    fn check_judges_the_whole_change_and_what_a_later_commit_hides() {
        let scratch = Scratch::new("change-whole");
        let root = &scratch.0;
        entries_write(root, "");
        scratch.commit("base");
        land(&scratch);
        parse_budget(root, 50);
        scratch.commit("new in the change itself");
        parse_budget(root, 500);
        assert_eq!(loosened(root), ["raised from 50 to 500, in the working tree"], "the next commit");
        let raise = scratch.commit("raised");
        let raised = [format!("raised from 50 to 500, in {}", &raise[..12])];
        assert_eq!(loosened(root), raised, "the budget is new to the whole");
        entry_add(root);
        assert_eq!(loosened(root), raised, "a commit that has not landed can still take its entry in");
        scratch.git(&["add", "--all"]);
        scratch.git(&["commit", "--quiet", "--amend", "--message", "raised"]);
        assert!(loosened(root).is_empty(), "the entry of the commit itself");
        parse_budget(root, 600);
        scratch.commit("raised again");
        assert!(loosened(root).is_empty(), "the entry of an earlier unlanded commit");
        entries_write(root, "- 2026-12-01, another.\n");
        assert_eq!(loosened(root).len(), 2, "an entry taken out once it was used: {:?}", loosened(root));
        scratch.commit("the entry gone");
        assert_eq!(loosened(root).len(), 2, "{:?}", loosened(root));
        scratch.git(&["reset", "--quiet", "--hard", "HEAD^"]);
        land(&scratch);
        assert_eq!(loosened(root), [NOTHING_LINE]);
        parse_budget(root, 700);
        assert_eq!(loosened(root), ["raised from 600 to 700"], "a landed entry excuses no later change");
        std::fs::remove_file(root.join(BUDGETS_PATH)).expect("the budgets are there");
        assert_eq!(loosened(root), ["dropped, 600 on the parent"]);
    }

    /// What landed passed its gate, and nothing mends it: a loosening there fails no later run.
    #[test]
    fn check_never_judges_landed_history_again() {
        let scratch = landed("change-landed", "- 2026-12-21, `stage.parse` rose once.\n");
        let root = &scratch.0;
        parse_budget(root, 900);
        scratch.commit("raised");
        assert_eq!(loosened(root)[0], "raised from 100 to 900", "an old entry excuses nothing before the push");
        land(&scratch);
        assert_eq!(loosened(root), [NOTHING_LINE]);
        write(root, "stray", "");
        assert_eq!(loosened(root), [NOTHING_LINE], "a stray file changes nothing");
        write(root, "file", "");
        scratch.commit("next");
        assert!(loosened(root).is_empty(), "the next change answers for itself");
        write(root, "file", "edited");
        assert!(loosened(root).is_empty());
        land(&scratch);
        assert!(loosened(root).is_empty(), "an edit on the landed commit is judged");
        scratch.git(&["checkout", "--quiet", "--force", "--detach", "HEAD^"]);
        assert_eq!(loosened(root), [NOTHING_LINE], "an older landed commit");
    }

    #[test]
    fn check_counts_a_line_added_to_an_entry_that_stood() {
        let entry = "- 2026-12-21, the budgets,\n  `stage.parse` rose.\n";
        let scratch = landed("change-entry", entry);
        let root = &scratch.0;
        parse_budget(root, 900);
        entries_write(root, "- 2026-12-21, the budgets, `stage.parse`\n  rose.\n");
        assert_eq!(loosened(root), ["raised from 100 to 900"], "the entry wrapped anew says nothing new");
        entries_write(root, &format!("{entry}  Later `stage.parse` rose again.\n"));
        assert!(loosened(root).is_empty());
        scratch.commit("raised");
        assert!(loosened(root).is_empty());
    }

    /// The trunk tightens the budget and the merge keeps the old side, before the trunk's remote holds it and after.
    #[test]
    fn check_fails_a_merge_that_takes_back_what_the_other_side_tightened() {
        let scratch = landed("change-merge", "");
        let root = &scratch.0;
        scratch.git(&["checkout", "--quiet", "-b", "topic"]);
        write(root, "file", "");
        scratch.commit("work");
        scratch.git(&["checkout", "--quiet", "master"]);
        parse_budget(root, 50);
        scratch.commit("tightened");
        land(&scratch);
        scratch.git(&["checkout", "--quiet", "topic"]);
        assert!(loosened(root).is_empty(), "the trunk's later commits are not the change");
        scratch.git(&["merge", "--quiet", "--strategy", "ours", "--message", "merge", "master"]);
        assert_eq!(loosened(root), ["raised from 50 to 100"]);
        parse_budget(root, 50);
        assert_eq!(loosened(root).len(), 1, "the merge itself still says so");
        assert!(loosened(root)[0].starts_with("raised from 50 to 100, in "));
        scratch.git(&["add", "--all"]);
        scratch.git(&["commit", "--quiet", "--amend", "--message", "merge"]);
        assert!(loosened(root).is_empty(), "the merge takes both sides");
    }

    #[test]
    fn check_needs_the_entry_in_the_tree_that_lands() {
        let scratch = landed("change-dropped-entry", "");
        let root = &scratch.0;
        entry_add(root);
        scratch.commit("entry");
        parse_budget(root, 900);
        scratch.commit("raised");
        assert!(loosened(root).is_empty());
        entries_write(root, "");
        assert_eq!(loosened(root), ["raised from 100 to 900"], "an edit takes the entry out");
        scratch.commit("entry dropped");
        assert_eq!(loosened(root), ["raised from 100 to 900"]);
    }

    #[test]
    fn check_takes_no_entry_a_merge_brought_from_the_trunk() {
        let scratch = landed("change-merged-entry", "");
        let root = &scratch.0;
        scratch.git(&["checkout", "--quiet", "-b", "topic"]);
        write(root, "file", "");
        scratch.commit("work");
        scratch.git(&["checkout", "--quiet", "master"]);
        entry_add(root);
        scratch.commit("the trunk's reason");
        land(&scratch);
        scratch.git(&["checkout", "--quiet", "topic"]);
        scratch.git(&["merge", "--quiet", "--message", "merge", "master"]);
        parse_budget(root, 900);
        scratch.commit("raised");
        assert_eq!(loosened(root), ["raised from 100 to 900"]);
    }

    /// `git diff` and `git status` take the index's word that the file is unchanged.
    #[test]
    fn check_reads_the_file_git_is_told_to_overlook() {
        let scratch = landed("change-overlooked", "");
        let root = &scratch.0;
        parse_budget(root, 900);
        scratch.git(&["update-index", "--assume-unchanged", BUDGETS_PATH]);
        assert_eq!(loosened(root), ["raised from 100 to 900"]);
    }

    #[test]
    fn budgets_check_fails_a_loosened_budget_without_its_decision() {
        let table = |text: &str| text.parse::<toml::Table>().expect("the budgets parse");
        let parent = table(
            "[stage.lex]\ninstructions = 100\n[stage.load]\ninstructions = 100\n[stage.parse]\ninstructions = 100\n\
             speedup_8 = 3.6\n[bench.hot]\ninstructions = 0\n[component.cli]\nlines = 10\n[component.ir]\nlines = 10\n\
             [stage.query]\ninstructions_per_byte = 6\n[stage.names]\ninstructions_per_byte = 6\n\
             [speed.warm]\nbudget_ms = 5\n[speed.hot]\ngate_ms = 8\n[mutants.frontend]\nsurvivors = 0.1\n\
             [diagnostics]\none_mutation_pass_rate = 0.9\nrename_candidate_rate = 0.0\n[gate.P0]\ncpu_hours = 2\n",
        );
        let same = budgets_check(&parent, &parent, |_| false);
        assert!(same.lines.is_empty(), "{:?}", same.lines);
        let now = table(
            "[stage.lex]\ninstructions = 150\n[stage.load]\ninstructions = 0\n[stage.parse]\ninstructions = 90\n\
             speedup_8 = 0\n[bench.hot]\ninstructions = 700\n[component.cli]\nlines = 11\n[component.ir]\nlines = 9\n\
             [stage.query]\ninstructions_per_byte = 7\n[stage.names]\ninstructions = 6\n\
             [speed.warm]\nbudget_ms = 6\n[mutants.frontend]\nsurvivors = 0.2\n\
             [diagnostics]\none_mutation_pass_rate = 0.8\nrename_candidate_rate = 0.5\n[gate.P0]\ncpu_hours = 3\n",
        );
        let without = "without a dated Decisions entry naming";
        assert_eq!(
            budgets_check(&parent, &now, |row| row == "component.cli").lines,
            [
                format!(
                    "ci: FAIL budgets diagnostics one_mutation_pass_rate lowered from 0.9 to 0.8 {without} \
                     one_mutation_pass_rate"
                ),
                format!(
                    "ci: FAIL budgets mutants.frontend survivors raised from 0.1 to 0.2 {without} mutants.frontend"
                ),
                format!("ci: FAIL budgets speed.hot gate_ms dropped, 8 on the parent {without} speed.hot"),
                format!("ci: FAIL budgets speed.warm budget_ms raised from 5 to 6 {without} speed.warm"),
                format!("ci: FAIL budgets stage.lex instructions raised from 100 to 150 {without} stage.lex"),
                format!("ci: FAIL budgets stage.load instructions reset from 100 to 0 {without} stage.load"),
                format!(
                    "ci: FAIL budgets stage.names instructions_per_byte dropped, 6 on the parent {without} stage.names"
                ),
                format!("ci: FAIL budgets stage.parse speedup_8 lowered from 3.6 to 0 {without} stage.parse"),
                format!("ci: FAIL budgets stage.query instructions_per_byte raised from 6 to 7 {without} stage.query"),
            ]
        );
    }

    /// A missing row of allocator calls is 0, so one more row is a rise and one less a fall.
    #[test]
    fn budgets_check_holds_every_row_of_allocator_calls() {
        let parse = |text: &str| text.parse::<toml::Table>().expect("the budgets parse");
        let parent = parse(
            "[scaling]\ncalls_fixed_max = 9\n[scaling.load]\nfiles = 5\nerrors = 6\n[scaling.check]\nfiles = 7\n",
        );
        let fallen = parse("[scaling]\ncalls_fixed_max = 8\n[scaling.load]\nfiles = 4\n");
        assert_eq!(budgets_check(&parent, &fallen, |_| false).lines, [""; 0]);
        let grown = parse(
            "[scaling]\ncalls_fixed_max = 10\n[scaling.load]\nfiles = 8\nerrors = 6\nnames = 1\n[scaling.check]\nfiles = 7\n\
             [scaling.lower]\nfiles = 2\n",
        );
        let without = "without a dated Decisions entry naming";
        assert_eq!(
            budgets_check(&parent, &grown, |_| false).lines,
            [
                format!("ci: FAIL budgets scaling calls_fixed_max raised from 9 to 10 {without} calls_fixed_max"),
                format!("ci: FAIL budgets scaling.load files raised from 5 to 8 {without} scaling.load"),
                format!("ci: FAIL budgets scaling.load names added at 1 {without} scaling.load"),
                format!("ci: FAIL budgets scaling.lower files added at 2 {without} scaling.lower"),
            ]
        );
        assert_eq!(budgets_check(&parent, &grown, |_| true).lines, [""; 0]);
    }
}
