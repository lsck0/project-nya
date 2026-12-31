//! `cargo xtask commits`: the form of every commit `origin/master` does not hold, PROJECT_SPEC, Development.
//!
//! 1. `unlanded_commits_read` lists the commits with their parents and messages.
//! 2. `message_problems` judges a message: its subject with `subject_problem`, then whatever follows it.
//!
//! `--message <file>` judges the message in the file instead, which git's hook `commit-msg` hands over before there is a
//! commit; `message_without_comments` drops what git wrote into it.

use std::path::Path;

use crate::change::{LANDED_REF, REMOTE_MISSING_LINE, commit_resolve, git};
use crate::traceability::line_print;
use crate::{Failures, arguments_end, file_read, phase_index};

const STEP: &str = "commits";
const MESSAGE_FLAG: &str = "--message";
const FORM: &str = "`type(scope): summary`";
const COMMIT_TYPES: &[&str] = &["feat", "fix", "perf", "refactor", "docs", "test", "build", "ci", "chore", "revert"];
const UNFINISHED: &str = "wip";
/// The trailers that may follow a subject, neither of them one that closes an issue.
const REFERENCE_TRAILERS: &[&str] = &["Refs: ", "Spec: "];
/// How a tool signs its work, in lower case.
const ATTRIBUTIONS: &[&str] = &["co-authored-by", "generated with", "claude-session", "anthropic.com"];
/// Separate the fields of a commit and the commits in git's output, which no message holds.
const FIELD_END: char = '\u{1f}';
const COMMIT_END: char = '\u{1e}';
const COMMIT_FORMAT: &str = "--format=%H%x1f%P%x1f%B%x1e";
const ID_LENGTH_SHOWN: usize = 9;
/// The line under which git shows the diff in the file of a verbose commit's message.
const SCISSORS: &str = "# ------------------------ >8 ------------------------";

struct Commit {
    id: String,
    parent_count: usize,
    message: String,
}

// ------------------------------------------------------------------------------------------------------------ commits

/// `commits [--message <file>]` fails every unlanded commit out of form, or the one message.
pub fn commits_run(arguments: &[String]) -> Result<(), Failures> {
    if let [flag, path] = arguments
        && flag == MESSAGE_FLAG
    {
        return message_check("message", &message_without_comments(&file_read(path)?)).into_result();
    }
    arguments_end(STEP, arguments)?;
    let root = Path::new(".");
    if commit_resolve(STEP, root, LANDED_REF)?.is_none() && git(STEP, &["remote"], root)?.trim().is_empty() {
        line_print(REMOTE_MISSING_LINE);
        return Ok(());
    }
    commits_check(&unlanded_commits_read(root)?).into_result()
}

fn unlanded_commits_read(root: &Path) -> Result<Vec<Commit>, Failures> {
    let range = format!("{LANDED_REF}..HEAD");
    let output = git(STEP, &["log", "--reverse", COMMIT_FORMAT, &range], root)?;
    let mut commits = Vec::new();
    for record in output.split(COMMIT_END).map(str::trim_start).filter(|record| !record.is_empty()) {
        let mut fields = record.splitn(3, FIELD_END);
        let (Some(id), Some(parents), Some(message)) = (fields.next(), fields.next(), fields.next()) else {
            return Err(Failures::one(STEP, "git_log", "prints a commit without its three fields"));
        };
        let parent_count = parents.split_whitespace().count();
        commits.push(Commit { id: id.to_owned(), parent_count, message: message.to_owned() });
    }
    Ok(commits)
}

fn commits_check(commits: &[Commit]) -> Failures {
    let mut failures = Failures::default();
    for commit in commits {
        let id = commit.id.get(..ID_LENGTH_SHOWN).unwrap_or(&commit.id);
        if commit.parent_count > 1 {
            failures.push(STEP, id, "is a merge: rebase onto origin/master instead");
            continue;
        }
        failures.lines.extend(message_check(id, &commit.message).lines);
    }
    failures
}

// -------------------------------------------------------------------------------------------------------- the message

fn message_check(place: &str, message: &str) -> Failures {
    let mut failures = Failures::default();
    for problem in message_problems(message) {
        failures.push(STEP, place, problem);
    }
    failures
}

fn message_without_comments(text: &str) -> String {
    let written = text.lines().take_while(|line| *line != SCISSORS).filter(|line| !line.starts_with('#'));
    written.collect::<Vec<&str>>().join("\n")
}

fn message_problems(message: &str) -> Vec<String> {
    let mut lines = message.trim().lines();
    let subject = lines.next().unwrap_or_default();
    let mut problems: Vec<String> = subject_problem(subject).into_iter().collect();
    if let Some(line) = lines.find(|line| !line.is_empty() && !reference_trailer_is(line)) {
        problems.push(format!("has a body, {line:?}: only a trailer `Refs: ` or `Spec: ` may follow the subject"));
    }
    let lowered = message.to_lowercase();
    if let Some(attribution) = ATTRIBUTIONS.iter().find(|attribution| lowered.contains(**attribution)) {
        problems.push(format!("is signed by a tool, {attribution:?}"));
    }
    problems
}

fn reference_trailer_is(line: &str) -> bool {
    REFERENCE_TRAILERS.iter().any(|trailer| line.strip_prefix(trailer).is_some_and(|value| !value.trim().is_empty()))
}

/// The first rule `subject` breaks, `None` when it keeps them all.
fn subject_problem(subject: &str) -> Option<String> {
    let of_form = || format!("{subject:?} is not of the form {FORM}");
    let Some((head, summary)) = subject.split_once(": ") else { return Some(of_form()) };
    let Some((commit_type, scope)) = head.strip_suffix('!').unwrap_or(head).split_once('(') else {
        return Some(of_form());
    };
    let Some(scope) = scope.strip_suffix(')') else { return Some(of_form()) };
    if !COMMIT_TYPES.contains(&commit_type) {
        return Some(format!("{subject:?} has the type {commit_type:?}, not one of {}", COMMIT_TYPES.join(", ")));
    }
    if !scope_is_module(scope) {
        return Some(format!("{subject:?} has the scope {scope:?}, not the name of one module"));
    }
    summary_problem(summary).map(|problem| format!("{subject:?} {problem}"))
}

/// One lowercase name. A phase says when the work was done and not where.
fn scope_is_module(scope: &str) -> bool {
    let is_name = scope.starts_with(|first: char| first.is_ascii_lowercase())
        && scope
            .chars()
            .all(|character| character.is_ascii_lowercase() || character.is_ascii_digit() || "_-".contains(character));
    is_name && scope != UNFINISHED && phase_index(&scope.replacen('p', "P", 1)).is_none()
}

fn summary_problem(summary: &str) -> Option<String> {
    if summary.is_empty() || summary.trim() != summary {
        return Some("has no summary, or space around it".to_owned());
    }
    if !summary.is_ascii() {
        return Some("is not ASCII".to_owned());
    }
    if summary.starts_with(|first: char| first.is_ascii_uppercase()) {
        return Some("starts its summary in upper case".to_owned());
    }
    if summary.ends_with('.') {
        return Some("ends in a period".to_owned());
    }
    let words = summary.split(|character: char| !character.is_ascii_alphanumeric());
    words.into_iter().any(|word| word == UNFINISHED).then(|| format!("says {UNFINISHED}: squash it into its change"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::change::scratch::Scratch;

    #[test]
    fn message_problems_finds_each_broken_rule_of_the_form() {
        for (message, problem) in [
            ("style(assets): draw the banner", "has the type \"style\""),
            ("wip(check): hold the rest", "has the type \"wip\""),
            ("initial commit", "is not of the form"),
            ("fix: leave the scope out", "is not of the form"),
            ("fix(lsp,cli): hold two modules", "has the scope \"lsp,cli\""),
            ("test(p10): hold a phase", "has the scope \"p10\""),
            ("test(p1a): hold a phase", "has the scope \"p1a\""),
            ("fix(wip): hold", "has the scope \"wip\""),
            ("fix(Check): hold", "has the scope \"Check\""),
            ("fix(check): Hold", "starts its summary in upper case"),
            ("fix(check): hold.", "ends in a period"),
            ("fix(check): hold it, wip", "says wip"),
            ("fix(check): hold \u{2192} it", "is not ASCII"),
            ("fix(check): hold\n\nThe story of the change.", "has a body"),
            ("fix(check): hold\n\nCloses: #12", "has a body"),
            ("fix(check): hold\n\nRefs: #12\n\nCo-Authored-By: a tool <a@b>", "is signed by a tool"),
        ] {
            let problems = message_problems(message);
            assert!(problems.iter().any(|found| found.contains(problem)), "{message:?}: {problems:?}");
        }
    }

    #[test]
    fn message_problems_leaves_a_message_of_the_form() {
        for message in [
            "fix(check): leave a call to the overload that converts",
            "feat(cli)!: name the target with -target\n",
            "perf(nya_native): keep one arena\n\nRefs: #12\n",
            "build(dev-shell): pin wipe 1.0",
        ] {
            assert_eq!(message_problems(message), Vec::<String>::new(), "{message:?}");
        }
    }

    #[test]
    fn message_without_comments_drops_what_git_writes_itself() {
        let text = format!("fix(check): hold\n# Please enter the message\n{SCISSORS}\ndiff --git a/a b/a\n");
        assert_eq!(message_without_comments(&text), "fix(check): hold");
    }

    #[test]
    fn commits_check_judges_the_unlanded_commits_and_a_merge() {
        let scratch = Scratch::new("commits");
        scratch.git(&["commit", "--quiet", "--allow-empty", "--message", "landed out of form"]);
        scratch.git(&["update-ref", LANDED_REF, "HEAD"]);
        scratch.git(&["branch", "side"]);
        scratch.git(&["commit", "--quiet", "--allow-empty", "--message", "fix(check): hold"]);
        scratch.git(&["commit", "--quiet", "--allow-empty", "--message", "wip"]);
        scratch.git(&["switch", "--quiet", "side"]);
        scratch.git(&["commit", "--quiet", "--allow-empty", "--message", "docs(todo): hold"]);
        scratch.git(&["merge", "--quiet", "--message", "fix(check): merge", "master"]);
        let Ok(commits) = unlanded_commits_read(&scratch.0) else { panic!("the commits read") };
        assert_eq!(commits.len(), 4);
        let failures = commits_check(&commits).lines;
        assert_eq!(failures.len(), 2, "{failures:?}");
        assert!(failures.iter().any(|line| line.contains("\"wip\" is not of the form")), "{failures:?}");
        assert!(failures.iter().any(|line| line.contains("is a merge")), "{failures:?}");
    }
}
