//! The change the gate judges, PROJECT_SPEC, Development: the commit it is measured against, and each of its steps, a
//! commit or the working tree's edits, with the dated Decisions entries it adds. `cargo xtask ci` resolves that commit
//! once, before a step can write to a tracked file, and hands it to every check as `--parent <sha>`; a check run by
//! hand resolves it itself. `cargo xtask budgets` compares `benches/budgets.toml` across each step: a budget loosened,
//! reset or dropped fails unless a dated decision of the step or an earlier one of the change names its row.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

use crate::trace::line_print;
use crate::{BUDGETS_PATH, Failures, PROJECT_SPEC_PATH, toml_parse};

/// What `--parent` says for a change whose commit has no parent.
pub const PARENT_NONE: &str = "none";

/// The trunk as its remote holds it: every commit there was judged before its push.
const LANDED_REF: &str = "refs/remotes/origin/master";

/// The keys of `benches/budgets.toml` that bound a cost: none rises, none is dropped.
const CEILINGS: &[&str] = &["instructions", "lines", "gate_ms", "budget_ms", "target_ms", "survivors"];
/// The keys that bound a rate from below: none falls, none is dropped.
const FLOORS: &[&str] = &["one_mutation_pass_rate"];
/// The key whose 0 means unmeasured, so a first count is no rise and a reset to 0 lifts the gate.
const UNMEASURED_AT_ZERO: &str = "instructions";

// -------------------------------------------------------------------------------------------------------------- git

/// Git's output. It takes no lock it can do without: a `git status` that refreshes the index looks to
/// `crates/cli/build.rs` like a change of the tree, and everything over `cli` builds again.
pub fn git(arguments: &[&str], directory: &Path) -> Result<String, Failures> {
    let output = Command::new("git")
        .arg("--no-optional-locks")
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

/// The commit a change is measured against.
pub struct Parent {
    /// `None` when the change is the repository's first commit.
    pub commit: Option<String>,
    /// Whether the repository has no remote, so that nothing says which commits landed.
    pub remote_missing: bool,
}

/// What a run in a repository without a remote says once.
pub const REMOTE_MISSING_LINE: &str =
    "ci: skip landed no remote is configured, so an earlier commit that has not landed is not judged";

/// The commit the change is measured against. The change is everything the trunk's remote does not hold, committed or
/// not, so its parent is the commit where `HEAD` left the remote. With no commit beyond it, or no remote, that is
/// `HEAD` while a tracked file differs from it, else `HEAD^`. An untracked file alone, a scratch file or a new one not
/// yet added, leaves the last commit in the change, since `HEAD` would hold every committed file against itself. A
/// history that cannot say what landed is an error, never a skip: a shallow clone, a remote never fetched, two
/// histories that share no commit.
pub fn parent_commit(root: &Path) -> Result<Parent, Failures> {
    if git(&["rev-parse", "--is-shallow-repository"], root)?.trim() != "false" {
        let message = "a shallow clone holds no history to judge the change by; run git fetch --unshallow";
        return Err(Failures::one("parent", "git", message));
    }
    let landed = commit_resolve(root, LANDED_REF)?;
    if landed.is_none() && !git(&["remote"], root)?.trim().is_empty() {
        return Err(Failures::one("parent", LANDED_REF, "is missing beside a remote; run git fetch origin"));
    }
    let remote_missing = landed.is_none();
    if let (Some(landed), Some(head)) = (landed, commit_resolve(root, "HEAD")?) {
        let left = merge_base(root, &landed, &head)?;
        if left != head {
            return Ok(Parent { commit: Some(left), remote_missing });
        }
    }
    let dirty = !git(&["status", "--porcelain", "--untracked-files=no"], root)?.trim().is_empty();
    Ok(Parent { commit: commit_resolve(root, if dirty { "HEAD" } else { "HEAD^" })?, remote_missing })
}

/// The last commit both hold; git says nothing when there is none.
fn merge_base(root: &Path, landed: &str, head: &str) -> Result<String, Failures> {
    let output = Command::new("git")
        .args(["merge-base", landed, head])
        .current_dir(root)
        .output()
        .map_err(|error| Failures::one("parent", "git", error))?;
    match output.status.code() {
        Some(0) => Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned()),
        Some(1) => Err(Failures::one("parent", LANDED_REF, "shares no commit with HEAD; fetch the full history")),
        _ => Err(Failures::one("parent", "git_merge-base", String::from_utf8_lossy(&output.stderr).trim())),
    }
}

fn commit_resolve(root: &Path, revision: &str) -> Result<Option<String>, Failures> {
    let output = Command::new("git")
        .args(["rev-parse", "--verify", "--quiet", &format!("{revision}^{{commit}}")])
        .current_dir(root)
        .output()
        .map_err(|error| Failures::one("parent", "git", error))?;
    Ok(output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned()))
}

/// The text of `path` at `commit`, `None` when the commit does not hold it.
pub fn file_at(root: &Path, commit: &str, path: &str) -> Result<Option<String>, Failures> {
    if git(&["ls-tree", "--name-only", commit, "--", path], root)?.trim().is_empty() {
        return Ok(None);
    }
    git(&["show", &format!("{commit}:{path}")], root).map(Some)
}

// ----------------------------------------------------------------------------------------------------------- change

/// The change against its parent commit.
pub struct Change {
    /// The parent's full id, `None` when the change's commit has none.
    pub parent: Option<String>,
    steps: Vec<Step>,
}

/// A commit of the change against its first parent, or the working tree, `after` `None`, against `HEAD`.
struct Step {
    before: String,
    after: Option<String>,
}

/// The tree without a file, which the first commit is measured against.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// The steps from the parent to the working tree, oldest first. A clean tree at the trunk's remote does not say which
/// commits were pushed together, and its last commit's entry may stand in the one before, so there every commit of the
/// history is a step.
fn steps_list(root: &Path, parent: &str) -> Result<Vec<Step>, Failures> {
    let Some(head) = commit_resolve(root, "HEAD")? else { return Ok(Vec::new()) };
    let mut steps = Vec::new();
    if head != parent {
        let landed = match commit_resolve(root, LANDED_REF)? {
            Some(landed) => merge_base(root, &landed, &head)? == head,
            None => false,
        };
        let before_change = format!("^{parent}");
        let mut arguments = vec!["rev-list", "--reverse", "--topo-order", "--parents", &head];
        if !landed {
            arguments.push(&before_change);
        }
        for line in git(&arguments, root)?.lines() {
            let mut ids = line.split(' ').map(str::to_owned);
            let after = ids.next();
            steps.push(Step { before: ids.next().unwrap_or_else(|| EMPTY_TREE.to_owned()), after });
        }
    }
    steps.push(Step { before: head, after: None });
    Ok(steps)
}

impl Change {
    /// Takes `--parent <sha|none>` out of `arguments` and gives the change against it, resolving the parent when the
    /// line does not name it, with the arguments left.
    pub fn take(command: &str, arguments: &[String], root: &Path) -> Result<(Self, Vec<String>), Failures> {
        let mut rest = arguments.to_vec();
        let Some(index) = rest.iter().position(|argument| argument == "--parent") else {
            let parent = parent_commit(root)?;
            if parent.remote_missing {
                line_print(REMOTE_MISSING_LINE);
            }
            return Ok((Self::against(parent.commit, root)?, rest));
        };
        let named: Vec<String> = rest.drain(index..(index + 2).min(rest.len())).collect();
        let [_, revision] = named.as_slice() else {
            return Err(Failures::one("xtask", command, "--parent needs a commit or none"));
        };
        if revision == PARENT_NONE {
            return Ok((Self::against(None, root)?, rest));
        }
        let parent = commit_resolve(root, revision)?
            .ok_or_else(|| Failures::one("xtask", command, format!("--parent {revision} is no commit")))?;
        Ok((Self::against(Some(parent), root)?, rest))
    }

    fn against(parent: Option<String>, root: &Path) -> Result<Self, Failures> {
        let steps = parent.as_deref().map_or(Ok(Vec::new()), |parent| steps_list(root, parent))?;
        Ok(Self { parent, steps })
    }

    /// Runs `check` over the texts of `paths` before and after each step that touches one, a missing file an empty
    /// text, and whether a dated Decisions entry that the step or an earlier one adds names a word. An entry added
    /// later excuses nothing: a commit that has not landed can still take it in.
    pub fn steps_check(
        &self,
        root: &Path,
        paths: &[&str],
        check: impl Fn(&[String], &[String], &dyn Fn(&str) -> bool) -> Result<(), Failures>,
    ) -> Result<(), Failures> {
        let mut failures = Failures::default();
        let mut decisions = Vec::new();
        for step in &self.steps {
            let revisions: Vec<&str> = [step.before.as_str()].into_iter().chain(step.after.as_deref()).collect();
            let diff = |options: &[&str], paths: &[&str]| {
                let fixed = ["diff", "--no-color", "--no-ext-diff"];
                git(&[fixed.as_slice(), options, &revisions, &["--"], paths].concat(), root)
            };
            decisions.extend(decisions_added(&diff(&[], &[PROJECT_SPEC_PATH])?));
            if diff(&["--name-only"], paths)?.is_empty() {
                continue;
            }
            let texts = |revision: Option<&str>| -> Result<Vec<String>, Failures> {
                paths.iter().map(|path| Ok(text_at(root, revision, path)?.unwrap_or_default())).collect()
            };
            let (before, after) = (texts(Some(&step.before))?, texts(step.after.as_deref())?);
            let decides = |name: &str| decisions.iter().any(|entry| names(entry, name));
            let Err(step_failures) = check(&before, &after, &decides) else { continue };
            let place = step.after.as_ref().map(|commit| format!(", in {}", &commit[..12])).unwrap_or_default();
            failures.lines.extend(step_failures.lines.into_iter().map(|line| line + &place));
        }
        failures.into_result()
    }
}

/// The text of `path` at the revision, or in the working tree without one.
fn text_at(root: &Path, revision: Option<&str>, path: &str) -> Result<Option<String>, Failures> {
    if let Some(revision) = revision {
        return file_at(root, revision, path);
    }
    match std::fs::read_to_string(root.join(path)) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Failures::one("read", path, error)),
    }
}

/// Whether `text` holds `name` with no identifier character on either side, so `stage.lex` is not named by
/// `stage.lexer`.
pub fn names(text: &str, name: &str) -> bool {
    let identifier = |character: char| character.is_alphanumeric() || character == '_';
    text.match_indices(name)
        .any(|(start, _)| !text[..start].ends_with(identifier) && !text[start + name.len()..].starts_with(identifier))
}

/// The dated Decisions entries a diff adds, each its added line `- YYYY-MM-DD, ...` joined with the added lines
/// indented under it, so an entry names a function on any of its lines.
fn decisions_added(diff: &str) -> Vec<String> {
    let mut entries: Vec<String> = Vec::new();
    let mut open = false;
    for line in diff.lines() {
        let dated = line.strip_prefix("+- ").filter(|added| date_leads(added));
        if let Some(added) = dated {
            entries.push(added.to_owned());
            open = true;
        } else if let (true, Some(continued), Some(entry)) = (open, line.strip_prefix("+  "), entries.last_mut()) {
            entry.push(' ');
            entry.push_str(continued.trim_start());
        } else {
            open = false;
        }
    }
    entries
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

// ---------------------------------------------------------------------------------------------------------- budgets

/// Every number of the table whose key is a budget's, by its row's dotted name and its key.
fn budgets_collect(row: &str, table: &toml::Table, budgets: &mut BTreeMap<(String, String), f64>) {
    for (key, value) in table {
        let number = value.as_float().or_else(|| value.as_integer().map(|integer| integer as f64));
        if let Some(inner) = value.as_table() {
            let name = if row.is_empty() { key.clone() } else { format!("{row}.{key}") };
            budgets_collect(&name, inner, budgets);
        } else if let Some(number) = number
            && (CEILINGS.contains(&key.as_str()) || FLOORS.contains(&key.as_str()))
        {
            budgets.insert((row.to_owned(), key.clone()), number);
        }
    }
}

/// How `now` loosens the budget `key` that stood at `before`, `None` when it does not.
fn budget_loosened(key: &str, before: f64, now: Option<f64>) -> Option<String> {
    let unmeasured = |value: f64| key == UNMEASURED_AT_ZERO && value == 0.0;
    match now {
        _ if unmeasured(before) => None,
        None => Some(format!("dropped, {before} on the parent")),
        Some(now) if unmeasured(now) => Some(format!("reset from {before} to 0")),
        Some(now) if FLOORS.contains(&key) => (now < before).then(|| format!("lowered from {before} to {now}")),
        Some(now) => (now > before).then(|| format!("raised from {before} to {now}")),
    }
}

/// Fails every budget `parent` holds that `now` loosens and `decides` does not name.
fn budgets_check(parent: &toml::Table, now: &toml::Table, decides: impl Fn(&str) -> bool) -> Failures {
    let collect = |table| {
        let mut budgets = BTreeMap::new();
        budgets_collect("", table, &mut budgets);
        budgets
    };
    let now = collect(now);
    let mut failures = Failures::default();
    for ((row, key), before) in collect(parent) {
        let current = now.get(&(row.clone(), key.clone())).copied();
        // A table that is itself one row, `[diagnostics]`, is too common a word to name it by.
        let name = if row.contains('.') { &row } else { &key };
        if let Some(how) = budget_loosened(&key, before, current)
            && !decides(name)
        {
            failures.push("budgets", &row, format!("{key} {how} without a dated Decisions entry naming {name}"));
        }
    }
    failures
}

/// `budgets [--parent <sha|none>]`.
pub fn budgets_run(arguments: &[String]) -> Result<(), Failures> {
    let root = Path::new(".");
    let (change, rest) = Change::take("budgets", arguments, root)?;
    if let Some(argument) = rest.first() {
        return Err(Failures::one("xtask", "budgets", format!("unknown argument {argument}")));
    }
    budgets_steps_check(&change, root)
}

fn budgets_steps_check(change: &Change, root: &Path) -> Result<(), Failures> {
    change.steps_check(root, &[BUDGETS_PATH], |before, after, decides| {
        let [before, after] = [before, after].map(|texts| toml_parse(BUDGETS_PATH, &texts[0]));
        budgets_check(&before?, &after?, decides).into_result()
    })
}

/// A scratch repository under the workspace's `target/`, removed when dropped.
#[cfg(test)]
pub mod scratch {
    use std::fs;
    use std::path::PathBuf;

    use super::*;

    pub struct Scratch(pub PathBuf);

    impl Scratch {
        /// A fresh repository holding no commit.
        pub fn new(name: &str) -> Self {
            let root = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../target/xtask-tests")
                .join(format!("{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(&root).expect("the scratch directory is made");
            let scratch = Self(root);
            scratch.git(&["init", "--quiet", "--initial-branch=master", "--template="]);
            // The calls under test read the user's configuration; the repository's own keeps its hooks from them.
            scratch.git(&["config", "core.hooksPath", "/dev/null"]);
            scratch
        }

        pub fn git(&self, arguments: &[&str]) {
            git_in(&self.0, arguments);
        }

        pub fn commit(&self, message: &str) -> String {
            self.git(&["add", "--all"]);
            self.git(&["commit", "--quiet", "--message", message]);
            git(&["rev-parse", "HEAD"], &self.0).map(|sha| sha.trim().to_owned()).unwrap_or_default()
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
            // The shared directory goes once no other scratch repository is left in it.
            if let Some(parent) = self.0.parent() {
                let _ = fs::remove_dir(parent);
            }
        }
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
}

#[cfg(test)]
mod tests {
    use super::scratch::{Scratch, write};
    use super::*;

    #[test]
    fn decisions_added_joins_each_dated_entry_with_its_lines() {
        let diff = "@@ -1,2 +1,7 @@\n context\n+- 2026-12-22, the gates, by the designer: `first_test`,\n\
                    +  `second_test` and\n+    `third_test`.\n+- not dated `fourth_test`\n+  `fifth_test`\n\
                    - 2026-01-01, removed `sixth_test`\n+  `seventh_test`\n+- 2026 lines `eighth_test`\n";
        let entries = decisions_added(diff);
        assert_eq!(entries, ["2026-12-22, the gates, by the designer: `first_test`, `second_test` and `third_test`."]);
    }

    #[test]
    fn names_takes_whole_words_only() {
        assert!(names("raises `stage.lex`.", "stage.lex"));
        assert!(names("stage.lexer and stage.lex", "stage.lex"));
        for text in ["raises stage.lexer", "raises substage.lex", "raises stage.lex_fast", ""] {
            assert!(!names(text, "stage.lex"), "{text}");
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
        let Ok((given, rest)) = Change::take("hash", &arguments, root) else { panic!("the parent is given") };
        assert_eq!((given.parent.as_deref(), rest), (Some(first.as_str()), vec!["--check".to_owned()]));
        assert_eq!(given.steps.len(), 2, "the commit and the edit");
        let Ok((resolved, _)) = Change::take("hash", &[], root) else { panic!("the parent resolves") };
        assert_eq!((resolved.parent.as_deref(), resolved.steps.len()), (Some(second.as_str()), 1));

        for (arguments, message) in [
            (vec!["--parent"], "ci: FAIL xtask hash --parent needs a commit or none"),
            (vec!["--parent", "absent"], "ci: FAIL xtask hash --parent absent is no commit"),
        ] {
            let arguments: Vec<String> = arguments.into_iter().map(str::to_owned).collect();
            let Err(failures) = Change::take("hash", &arguments, root) else { panic!("{arguments:?} is refused") };
            assert_eq!(failures.lines, [message]);
        }
        let Ok((none, _)) = Change::take("hash", &["--parent".to_owned(), "none".to_owned()], root) else {
            panic!("none is a parent")
        };
        assert!(none.parent.is_none() && none.steps.is_empty());
    }

    /// The parent, a failure its message.
    fn parent(root: &Path) -> Result<Option<String>, String> {
        parent_commit(root).map(|parent| parent.commit).map_err(|failures| failures.lines.join("\n"))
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
        assert!(matches!(file_at(root, &first, "file").as_ref().map(Option::as_deref), Ok(Some("1\n"))));
        assert!(matches!(file_at(root, &first, "absent"), Ok(None)));
        assert!(parent(&root.join("absent")).is_err(), "git fails outside a tree");
    }

    /// The index holds a file's old times once it is written again with the same text, which `git status` corrects.
    #[test]
    fn parent_commit_leaves_the_index_as_it_is() {
        let scratch = Scratch::new("parent-index");
        let root = &scratch.0;
        write(root, "file", "1\n");
        scratch.commit("first");
        std::thread::sleep(std::time::Duration::from_millis(20));
        write(root, "file", "1\n");
        let index = || std::fs::read(root.join(".git/index")).expect("the index reads");
        let before = index();
        assert_eq!(parent(root), Ok(None));
        assert!(index() == before, "a build that watches the index would start again");
        scratch.git(&["status", "--porcelain"]);
        assert!(index() != before, "git status alone writes it");
    }

    /// A history that does not say what landed ends the run; a repository without a remote says what it leaves out.
    #[test]
    fn parent_commit_fails_where_the_history_cannot_say_what_landed() {
        let scratch = Scratch::new("parent-history");
        let root = &scratch.0;
        write(root, "file", "1\n");
        scratch.commit("first");
        assert!(matches!(parent_commit(root), Ok(Parent { remote_missing: true, .. })));
        scratch.git(&["remote", "add", "origin", "."]);
        let missing = "ci: FAIL parent refs/remotes/origin/master is missing beside a remote; run git fetch origin";
        assert_eq!(parent(root), Err(missing.to_owned()));
        scratch.git(&["update-ref", LANDED_REF, "HEAD"]);
        assert!(matches!(parent_commit(root), Ok(Parent { remote_missing: false, .. })));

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
        let (change, _) = Change::take("budgets", &[], root).unwrap_or_else(|failures| panic!("{:?}", failures.lines));
        let failures = budgets_steps_check(&change, root).err().unwrap_or_default();
        let shared = " without a dated Decisions entry naming stage.parse";
        failures
            .lines
            .iter()
            .map(|line| line.replace("ci: FAIL budgets stage.parse instructions ", "").replace(shared, ""))
            .collect()
    }

    fn parse_budget(root: &Path, instructions: u32) {
        write(root, BUDGETS_PATH, &format!("[stage.parse]\ninstructions = {instructions}\n"));
    }

    fn entry_add(root: &Path) {
        write(root, PROJECT_SPEC_PATH, "## Decisions\n- 2026-12-23, `stage.parse` rises.\n");
    }

    #[test]
    fn steps_check_judges_each_unlanded_commit_and_the_edits_beyond() {
        let scratch = Scratch::new("steps");
        let root = &scratch.0;
        write(root, PROJECT_SPEC_PATH, "## Decisions\n");
        scratch.commit("base");
        scratch.git(&["update-ref", LANDED_REF, "HEAD"]);
        parse_budget(root, 50);
        scratch.commit("frozen in the change itself");
        parse_budget(root, 60);
        assert_eq!(loosened(root), ["raised from 50 to 60"], "an edit");
        parse_budget(root, 500);
        let raise = scratch.commit("raised");
        let raised = [format!("raised from 50 to 500, in {}", &raise[..12])];
        assert_eq!(loosened(root), raised, "a commit");
        entry_add(root);
        assert_eq!(loosened(root), raised, "a later entry excuses nothing");
        scratch.git(&["add", "--all"]);
        scratch.git(&["commit", "--quiet", "--amend", "--message", "raised"]);
        assert!(loosened(root).is_empty(), "the entry of the commit itself");
        parse_budget(root, 600);
        assert!(loosened(root).is_empty(), "the entry of an earlier unlanded commit");
        scratch.commit("raised again");
        std::fs::remove_file(root.join(BUDGETS_PATH)).expect("the budgets are there");
        assert!(loosened(root).is_empty(), "the entry names the row a missing file drops");
        scratch.git(&["update-ref", LANDED_REF, "HEAD"]);
        assert_eq!(loosened(root), ["dropped, 600 on the parent"], "a landed entry excuses no later change");
    }

    /// A clean tree at the remote says of every commit what the change said of it before its push.
    #[test]
    fn steps_check_says_the_same_before_and_after_the_push() {
        for entry_first in [true, false] {
            let scratch = Scratch::new(&format!("steps-push-{entry_first}"));
            let root = &scratch.0;
            write(root, PROJECT_SPEC_PATH, "## Decisions\n");
            parse_budget(root, 50);
            scratch.commit("base");
            scratch.git(&["update-ref", LANDED_REF, "HEAD"]);
            if entry_first {
                entry_add(root)
            } else {
                parse_budget(root, 500)
            }
            scratch.commit("first of the push");
            if entry_first {
                parse_budget(root, 500)
            } else {
                write(root, "file", "")
            }
            scratch.commit("last of the push");
            let before = loosened(root);
            assert_eq!(before.is_empty(), entry_first, "{before:?}");
            scratch.git(&["update-ref", LANDED_REF, "HEAD"]);
            assert_eq!(loosened(root), before);
        }
    }

    #[test]
    fn budgets_check_fails_a_loosened_budget_without_its_decision() {
        let table = |text: &str| text.parse::<toml::Table>().expect("the budgets parse");
        let parent = table(
            "[stage.lex]\ninstructions = 100\n[stage.load]\ninstructions = 100\n[stage.parse]\ninstructions = 100\n\
             [bench.hot]\ninstructions = 0\n[component.cli]\nlines = 10\n[component.ir]\nlines = 10\n\
             [speed.warm]\nbudget_ms = 5\n[speed.hot]\ngate_ms = 8\n[mutants.frontend]\nsurvivors = 0.1\n\
             [diagnostics]\none_mutation_pass_rate = 0.9\nrename_candidate_rate = 0.0\n[gate.P0]\ncpu_hours = 2\n",
        );
        let same = budgets_check(&parent, &parent, |_| false);
        assert!(same.lines.is_empty(), "{:?}", same.lines);
        let now = table(
            "[stage.lex]\ninstructions = 150\n[stage.load]\ninstructions = 0\n[stage.parse]\ninstructions = 90\n\
             [bench.hot]\ninstructions = 700\n[component.cli]\nlines = 11\n[component.ir]\nlines = 9\n\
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
            ]
        );
    }
}
