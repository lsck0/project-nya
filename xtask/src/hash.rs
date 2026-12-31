//! `cargo xtask hash`: the frozen gate tests, PROJECT_SPEC, Development.
//!
//! Without a flag `hash_run` prints the hash of each listed test, and with `--write` it writes them. Under `--check`:
//!
//! 1. `frozen_check` compares the frozen hashes in `benches/budgets.toml` with the tests of the working tree.
//! 2. `frozen_change_check` compares both files, and the golden cases that pass, with those of the parent.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use syn::spanned::Spanned;

use crate::change::{Change, NOTHING_LINE};
use crate::{
    BUDGETS_PATH, Failures, ListedTest, REQUIREMENTS_PATH, arguments_end, file_read, listed_tests_parse, passes,
    requirements_listed_tests, section_value_set, stdout_write, toml_parse, traceability,
};

const FROZEN_PATHS: &[&str] = &[REQUIREMENTS_PATH, BUDGETS_PATH, passes::GOLDEN_PASSING_PATH];

/// `hash` prints each listed test's hash, `hash --check [--parent <sha|none>]` compares them with the frozen ones in
/// `benches/budgets.toml` and those across the change, `hash --write` stores them there.
pub fn hash_run(arguments: &[String]) -> Result<(), Failures> {
    let tests = requirements_listed_tests()?;
    let Some((flag, rest)) = arguments.split_first() else { return hashes_print(&tests) };
    match flag.as_str() {
        "--check" => {
            let arguments = Change::from_arguments("hash", rest, Path::new("."))?;
            arguments_end("hash", &arguments.rest)?;
            hash_check(tests, &arguments.change)
        }
        "--write" => hash_write(&tests),
        _ => arguments_end("hash", arguments),
    }
}

fn hashes_print(tests: &[ListedTest]) -> Result<(), Failures> {
    let mut sources = TestSources::default();
    for test in tests {
        stdout_write("hash", &format!("\"{}\" = \"{}\"\n", test.id, sources.hash(test)?))?;
    }
    Ok(())
}

fn hash_check(tests: Vec<ListedTest>, change: &Change) -> Result<(), Failures> {
    let budgets = toml_parse(BUDGETS_PATH, &file_read(BUDGETS_PATH)?)?;
    let now = FrozenGate { tests, budgets, golden_passing: String::new() };
    let mut sources = TestSources::default();
    let mut failures = frozen_check(&now, |test| sources.hash(test));
    let judged = change.check(Path::new("."), FROZEN_PATHS, |before, after, decides| {
        frozen_change_check(&FrozenGate::parse(before)?, &FrozenGate::parse(after)?, decides).into_result()
    });
    match judged {
        Ok(true) => traceability::line_print(NOTHING_LINE),
        Ok(false) => {}
        Err(judged) => failures.lines.extend(judged.lines),
    }
    failures.into_result()
}

/// A `requirements.toml`'s tests with the `budgets.toml` freezing them, and the text of a `passing.txt`.
struct FrozenGate {
    tests: Vec<ListedTest>,
    budgets: toml::Table,
    golden_passing: String,
}

impl FrozenGate {
    /// The gate two files' texts hold, `FROZEN_PATHS`' order.
    fn parse(texts: &[String]) -> Result<Self, Failures> {
        Ok(Self {
            tests: listed_tests_parse(&texts[0])?,
            budgets: toml_parse(BUDGETS_PATH, &texts[1])?,
            golden_passing: texts[2].clone(),
        })
    }
}

/// The frozen gate tests of the working tree against their sources: each listed test has its current hash under its
/// phase, and no hash stands for a test its phase does not list.
fn frozen_check(now: &FrozenGate, mut hash_of: impl FnMut(&ListedTest) -> Result<String, Failures>) -> Failures {
    let mut failures = Failures::default();
    for test in &now.tests {
        let current = match hash_of(test) {
            Ok(current) => current,
            Err(test_failures) => {
                failures.lines.extend(test_failures.lines);
                continue;
            }
        };
        match budgets_gate_hash(&now.budgets, &test.phase, &test.id) {
            None => {
                let message = format!("has no hash under [gate.{}.tests] in {BUDGETS_PATH}", test.phase);
                failures.push("frozen", &test.id, message);
            }
            Some(stored) if stored != current => {
                failures.push("frozen", &test.id, "changed: a gate test changes only with a dated decision");
            }
            Some(_) => {}
        }
    }
    unlisted_hashes_push(now, &mut failures);
    failures
}

/// Fails each hash that stands under a phase whose tests do not hold its test.
fn unlisted_hashes_push(now: &FrozenGate, failures: &mut Failures) {
    let phase_of: BTreeMap<&str, &str> = now.tests.iter().map(|test| (test.id.as_str(), test.phase.as_str())).collect();
    let Some(gates) = now.budgets.get("gate").and_then(toml::Value::as_table) else { return };
    for (phase, gate) in gates {
        let Some(hashes) = gate.get("tests").and_then(toml::Value::as_table) else { continue };
        for id in hashes.keys() {
            if phase_of.get(id.as_str()) != Some(&phase.as_str()) {
                let message = format!(
                    "is hashed under [gate.{phase}.tests], and {REQUIREMENTS_PATH} lists no {phase} test of it"
                );
                failures.push("frozen", id, message);
            }
        }
    }
}

/// A test of `parent` that `now` drops, retags, rehashes or no longer marks passed carries a dated decision naming it,
/// and so does a golden case it no longer lists, or lists with another text. A test that moved to another file is judged
/// where it stands now.
fn frozen_change_check(parent: &FrozenGate, now: &FrozenGate, decides: impl Fn(&str) -> bool) -> Failures {
    let mut failures = Failures::default();
    let listed: BTreeMap<&str, &ListedTest> = now.tests.iter().map(|test| (test.id.as_str(), test)).collect();
    let mut moved = moved_tests_find(parent, now);
    for before in &parent.tests {
        let after = listed.get(before.id.as_str()).copied().or_else(|| moved.remove(before.id.as_str()));
        if let Some(change) = frozen_test_change(parent, now, before, after)
            && !decides(&before.function)
        {
            failures.push("frozen", &before.id, format!("{change} without a dated Decisions entry naming it"));
        }
    }
    let passing = passes::golden_hashes(&now.golden_passing);
    for (case, hash) in passes::golden_hashes(&parent.golden_passing) {
        let change = match passing.get(case) {
            None => "dropped from",
            Some(hash_now) if *hash_now != hash => "rehashed in",
            Some(_) => continue,
        };
        if !decides(case) {
            let path = passes::GOLDEN_PASSING_PATH;
            failures.push("frozen", case, format!("{change} {path} without a dated Decisions entry naming it"));
        }
    }
    failures
}

/// The tests of `parent` that `now` lists under another path, by their id in `parent`: the function keeps its name and
/// its hash, and each new row stands for one test.
fn moved_tests_find<'now>(parent: &FrozenGate, now: &'now FrozenGate) -> BTreeMap<String, &'now ListedTest> {
    let ids_before: BTreeSet<&str> = parent.tests.iter().map(|test| test.id.as_str()).collect();
    let ids_now: BTreeSet<&str> = now.tests.iter().map(|test| test.id.as_str()).collect();
    let mut arrived: Vec<&ListedTest> =
        now.tests.iter().filter(|test| !ids_before.contains(test.id.as_str())).collect();
    let mut moved = BTreeMap::new();
    for before in parent.tests.iter().filter(|test| !ids_now.contains(test.id.as_str())) {
        let Some(hash) = budgets_gate_hash(&parent.budgets, &before.phase, &before.id) else { continue };
        let found = arrived.iter().position(|after| {
            after.function == before.function
                && budgets_gate_hash(&now.budgets, &after.phase, &after.id).as_ref() == Some(&hash)
        });
        if let Some(index) = found {
            moved.insert(before.id.clone(), arrived.swap_remove(index));
        }
    }
    moved
}

/// What happened to a frozen test of `parent` that is `after` in `now`; `None` when it stands as it was.
fn frozen_test_change(
    parent: &FrozenGate,
    now: &FrozenGate,
    before: &ListedTest,
    after: Option<&ListedTest>,
) -> Option<String> {
    let Some(after) = after else { return Some("dropped".to_owned()) };
    if after.phase != before.phase {
        return Some(format!("retagged {} to {}", before.phase, after.phase));
    }
    if after.passed < before.passed {
        return Some("no longer marked as before with what passed".to_owned());
    }
    let hash_before = budgets_gate_hash(&parent.budgets, &before.phase, &before.id)?;
    let hash_after = budgets_gate_hash(&now.budgets, &after.phase, &after.id);
    (hash_after != Some(hash_before)).then(|| "rehashed".to_owned())
}

/// A test file's text and its syntax.
struct TestSource {
    text: String,
    file: syn::File,
}

/// The sources of the listed tests by path, each read and parsed once: the tests are a hundred times the files.
#[derive(Default)]
struct TestSources {
    by_path: BTreeMap<String, TestSource>,
}

impl TestSources {
    fn hash(&mut self, test: &ListedTest) -> Result<String, Failures> {
        if !self.by_path.contains_key(&test.path) {
            let text = file_read(&test.path)?;
            let file = syn::parse_file(&text).map_err(|error| Failures::one("frozen", &test.id, error))?;
            self.by_path.insert(test.path.clone(), TestSource { text, file });
        }
        test_hash(test, &self.by_path[&test.path])
    }
}

fn test_hash(test: &ListedTest, source: &TestSource) -> Result<String, Failures> {
    let function = source.file.items.iter().find_map(|item| match item {
        syn::Item::Fn(function) if function.sig.ident == test.function => Some(function),
        _ => None,
    });
    let Some(function) = function else {
        return Err(Failures::one("frozen", &test.id, "the listed test function does not exist"));
    };
    item_tokens_hash(&source.text, &source.file, function).map_err(|error| Failures::one("frozen", &test.id, error))
}

/// The xxh3-128 of a function item's tokens: its source text re-lexed, so comments and whitespace drop out and doc
/// comments stay as attributes. The spans index the text `syn` parsed, past a byte order mark and a shebang line.
fn item_tokens_hash(text: &str, file: &syn::File, item: &syn::ItemFn) -> Result<String, String> {
    let source = traceability::text_parsed(text, file)
        .and_then(|parsed| parsed.get(item.span().byte_range()))
        .ok_or_else(|| "its span does not index the parsed text".to_owned())?;
    let tokens = source.parse::<proc_macro2::TokenStream>().map_err(|error| error.to_string())?;
    Ok(format!("{:032x}", xxhash_rust::xxh3::xxh3_128(tokens.to_string().as_bytes())))
}

fn budgets_gate_hash(budgets: &toml::Table, phase: &str, id: &str) -> Option<String> {
    budgets.get("gate")?.get(phase)?.get("tests")?.get(id)?.as_str().map(str::to_owned)
}

fn hash_write(tests: &[ListedTest]) -> Result<(), Failures> {
    let mut text = if Path::new(BUDGETS_PATH).exists() { file_read(BUDGETS_PATH)? } else { String::new() };
    let mut sources = TestSources::default();
    for test in tests {
        text = budgets_text_hash_set(&text, &test.phase, &test.id, &sources.hash(test)?);
    }
    fs::write(BUDGETS_PATH, text).map_err(|error| Failures::one("frozen", BUDGETS_PATH, error))
}

/// Sets `"<id>" = "<hash>"` under `[gate.<phase>.tests]`, a new section at the end when there is none.
pub fn budgets_text_hash_set(text: &str, phase: &str, id: &str, hash: &str) -> String {
    let header = format!("[gate.{phase}.tests]");
    let key = format!("\"{id}\"");
    let value = format!("\"{hash}\"");
    section_value_set(text, &header, &key, &value).unwrap_or_else(|| {
        let line_end = if text.is_empty() || text.ends_with('\n') { "" } else { "\n" };
        let blank = if text.is_empty() || text.ends_with("\n\n") { "" } else { "\n" };
        format!("{text}{line_end}{blank}{header}\n{key} = {value}\n")
    })
}

#[cfg(test)]
mod tests {
    use crate::PassMark;

    use super::*;

    #[test]
    fn item_tokens_hash_is_the_same_behind_a_byte_order_mark_or_shebang() {
        let body = "#[test]\nfn a() { assert_eq!(\"\u{e9}\u{e9}\", \"\u{e9}\u{e9}\"); }\n";
        let hash = |text: String| {
            let file = syn::parse_file(&text).expect("the test source parses");
            let syn::Item::Fn(function) = &file.items[0] else { panic!("the first item is the function") };
            item_tokens_hash(&text, &file, function)
        };
        let plain = hash(body.to_owned());
        assert!(plain.is_ok());
        assert_eq!(hash(format!("\u{feff}{body}")), plain);
        assert_eq!(hash(format!("#!/usr/bin/env run\n{body}")), plain);
        assert_eq!(hash(format!("\u{feff}#!/usr/bin/env run\n{body}")), plain);
    }

    fn gate(rows: &[(&str, &str, &str)]) -> FrozenGate {
        let listed: String = rows
            .iter()
            .enumerate()
            .map(|(index, (id, phase, _))| {
                format!("[R-{index:03}]\ntests = [{{ test = \"{id}\", phase = \"{phase}\" }}]\n")
            })
            .collect();
        let Ok(tests) = listed_tests_parse(&listed) else { panic!("the rows parse") };
        let text =
            rows.iter().fold(String::new(), |text, (id, phase, hash)| budgets_text_hash_set(&text, phase, id, hash));
        FrozenGate { tests, budgets: text.parse().expect("the hashes parse"), golden_passing: String::new() }
    }

    /// The failures of `now`, its sources hashing as its budgets say, against `parent`, without their common prefix.
    fn frozen_lines(now: &FrozenGate, parent: &FrozenGate, decided: &str) -> Vec<String> {
        let hash_of = |test: &ListedTest| {
            budgets_gate_hash(&now.budgets, &test.phase, &test.id)
                .ok_or_else(|| Failures::one("frozen", &test.id, "is not hashed"))
        };
        let mut failures = frozen_check(now, hash_of);
        failures.lines.extend(frozen_change_check(parent, now, |function| function == decided).lines);
        failures.lines.iter().map(|line| line.trim_start_matches("ci: FAIL frozen ").to_owned()).collect()
    }

    #[test]
    fn frozen_check_needs_a_decision_for_a_rehash_a_retag_and_a_drop() {
        let parent = gate(&[("tests/a.rs::one", "P0", "1"), ("tests/a.rs::two", "P0", "2")]);
        assert!(frozen_lines(&parent, &parent, "").is_empty());
        let without = "without a dated Decisions entry naming it";
        for (now, change) in [
            (gate(&[("tests/a.rs::one", "P0", "9"), ("tests/a.rs::two", "P0", "2")]), "rehashed"),
            (gate(&[("tests/a.rs::one", "P1a", "9"), ("tests/a.rs::two", "P0", "2")]), "retagged P0 to P1a"),
            (gate(&[("tests/a.rs::two", "P0", "2")]), "dropped"),
        ] {
            assert_eq!(frozen_lines(&now, &parent, ""), [format!("tests/a.rs::one {change} {without}")]);
            assert!(frozen_lines(&now, &parent, "one").is_empty(), "{change} with its decision");
            assert_eq!(frozen_lines(&now, &parent, "two").len(), 1, "{change} with another test's decision");
        }
        let grown =
            gate(&[("tests/a.rs::one", "P0", "1"), ("tests/a.rs::two", "P0", "2"), ("tests/b.rs::x", "P2", "3")]);
        assert!(frozen_lines(&grown, &parent, "").is_empty(), "a later phase adds tests freely");
    }

    /// Marks come from runs, so two branches hold different ones: more of them than the parent's are no change, one less
    /// is.
    #[test]
    fn frozen_check_needs_a_decision_for_a_lost_mark_of_a_pass() {
        let marked = |names: &[&str]| {
            let mut gate = gate(&[("tests/a.rs::one", "P0", "1"), ("tests/a.rs::two", "P2", "2")]);
            for test in gate.tests.iter_mut().filter(|test| names.contains(&test.function.as_str())) {
                test.passed = PassMark::Whole;
            }
            gate
        };
        let lost =
            "tests/a.rs::one no longer marked as before with what passed without a dated Decisions entry naming it";
        for kept in [&["one"][..], &["one", "two"]] {
            assert!(frozen_lines(&marked(kept), &marked(&["one"]), "").is_empty(), "{kept:?}");
        }
        assert_eq!(frozen_lines(&marked(&["two"]), &marked(&["one"]), ""), [lost]);
        assert!(frozen_lines(&marked(&["two"]), &marked(&["one"]), "one").is_empty());
        let mut partly = marked(&["one"]);
        partly.tests[0].passed = PassMark::AllButWallTime;
        assert_eq!(frozen_lines(&partly, &marked(&["one"]), ""), [lost]);
        assert!(frozen_lines(&marked(&["one"]), &partly, "").is_empty());
        let renamed = gate(&[("tests/a.rs::uno", "P0", "1"), ("tests/a.rs::two", "P2", "2")]);
        let dropped = "tests/a.rs::one dropped without a dated Decisions entry naming it";
        assert_eq!(frozen_lines(&renamed, &marked(&["one"]), ""), [dropped]);
    }

    /// A path is no part of what a test asks, so a move needs no decision, and what else changes with it does.
    #[test]
    fn frozen_check_follows_a_test_that_moved_to_another_file() {
        let marked = |rows: &[(&str, &str, &str)]| {
            let mut gate = gate(rows);
            gate.tests.iter_mut().for_each(|test| test.passed = PassMark::Whole);
            gate
        };
        let parent = marked(&[("tests/a.rs::one", "P0", "1"), ("tests/a.rs::two", "P0", "2")]);
        let stays = ("tests/a.rs::two", "P0", "2");
        assert!(frozen_lines(&marked(&[("tests/a/b.rs::one", "P0", "1"), stays]), &parent, "").is_empty());
        let without = "without a dated Decisions entry naming it";
        for (now, change) in [
            (marked(&[("tests/a/b.rs::one", "P0", "9"), stays]), "dropped"),
            (marked(&[("tests/a/b.rs::uno", "P0", "1"), stays]), "dropped"),
            (marked(&[("tests/a/b.rs::one", "P2", "1"), stays]), "retagged P0 to P2"),
            (gate(&[("tests/a/b.rs::one", "P0", "1"), stays]), "no longer marked as before with what passed"),
        ] {
            let lines = frozen_lines(&now, &parent, "two");
            assert_eq!(lines, [format!("tests/a.rs::one {change} {without}")]);
        }
        // One row stands for one test: of two alike, one is gone.
        let twice = marked(&[("tests/a.rs::one", "P0", "1"), ("tests/b.rs::one", "P0", "1")]);
        let once = marked(&[("tests/c.rs::one", "P0", "1")]);
        assert_eq!(frozen_lines(&once, &twice, ""), [format!("tests/b.rs::one dropped {without}")]);
    }

    #[test]
    fn frozen_check_needs_a_decision_for_a_golden_case_dropped_or_changed() {
        let listing = |text: &str| FrozenGate { golden_passing: text.to_owned(), ..gate(&[]) };
        let parent = listing("# Cases.\ns01_one aa\ns02_two bb\n");
        assert!(frozen_lines(&listing("s01_one aa\ns02_two bb\ns03_three cc\n"), &parent, "").is_empty());
        let dropped = "s02_two dropped from tests/golden/passing.txt without a dated Decisions entry naming it";
        assert_eq!(frozen_lines(&listing("s01_one aa\n"), &parent, ""), [dropped]);
        assert!(frozen_lines(&listing("s01_one aa\n"), &parent, "s02_two").is_empty());
        let changed = listing("s01_one aa\ns02_two dd\n");
        assert_eq!(frozen_lines(&changed, &parent, ""), [dropped.replace("dropped from", "rehashed in")]);
        assert!(frozen_lines(&changed, &parent, "s02_two").is_empty());
    }

    #[test]
    fn frozen_check_fails_a_hash_its_phase_does_not_list() {
        let mut now = gate(&[("tests/a.rs::one", "P0", "1"), ("tests/a.rs::two", "P0", "2")]);
        let parent = gate(&[("tests/a.rs::one", "P0", "1")]);
        now.tests.retain(|test| test.function != "two");
        assert_eq!(
            frozen_lines(&now, &parent, ""),
            ["tests/a.rs::two is hashed under [gate.P0.tests], and tests/requirements.toml lists no P0 test of it"]
        );
    }

    /// Every hash of the project's own file written again as it stands leaves the file as it stands, and one changed
    /// and changed back too.
    #[test]
    fn budgets_text_hash_set_gives_the_projects_own_file_back() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(BUDGETS_PATH);
        let text = fs::read_to_string(path).expect("the budgets read");
        let budgets: toml::Table = text.parse().expect("the budgets parse");
        let mut hashes = Vec::new();
        for (phase, gate) in budgets["gate"].as_table().expect("the gates are a table") {
            let tests = gate.get("tests").and_then(toml::Value::as_table).into_iter().flatten();
            hashes.extend(tests.filter_map(|(id, hash)| Some((phase, id, hash.as_str()?))));
        }
        assert!(hashes.len() > 1000, "{}", hashes.len());
        let same = |set: &dyn Fn(&str) -> String| {
            hashes
                .iter()
                .fold(text.clone(), |text, (phase, id, hash)| budgets_text_hash_set(&text, phase, id, &set(hash)))
        };
        assert!(same(&str::to_owned) == text);
        let changed = same(&|_| "0".to_owned());
        assert!(changed != text && changed.matches("gitleaks:allow").count() == text.matches("gitleaks:allow").count());
        let back = hashes.iter().fold(changed, |text, (phase, id, hash)| budgets_text_hash_set(&text, phase, id, hash));
        assert!(back == text);
    }
}
