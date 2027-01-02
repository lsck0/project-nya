//! `cargo xtask hash`: the frozen gate tests, PROJECT_SPEC, Development.
//!
//! Without a flag `hash_run` prints the hash of each listed test, and with `--write` it writes them. Under `--check`:
//!
//! 1. `frozen_check` compares the hash in each row of `tests/requirements.toml` with the test of the working tree.
//! 2. `misplaced_hashes_find` fails a list of hashes in `benches/budgets.toml`, where nothing reads them.
//! 3. `frozen_change_check` compares the rows, and the golden cases that pass, with those of the parent.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use syn::spanned::Spanned;

use crate::change::{Change, NOTHING_LINE};
use crate::{
    BUDGETS_PATH, Failures, ListedTest, REQUIREMENTS_PATH, arguments_end, file_read, listed_tests_parse, passes,
    requirements_listed_tests, stdout_write, toml_parse, traceability,
};

const FROZEN_PATHS: &[&str] = &[REQUIREMENTS_PATH, passes::GOLDEN_PASSING_PATH];

/// `hash` prints each listed test's hash, `hash --check [--parent <sha|none>]` compares them with the frozen ones in
/// `tests/requirements.toml` and those across the change, `hash --write` stores them there.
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
    let mut sources = TestSources::default();
    let mut failures = frozen_check(&tests, |test| sources.hash(test));
    failures.lines.extend(misplaced_hashes_find(&toml_parse(BUDGETS_PATH, &file_read(BUDGETS_PATH)?)?).lines);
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

/// A `requirements.toml`'s tests and the text of a `passing.txt`.
struct FrozenGate {
    tests: Vec<ListedTest>,
    golden_passing: String,
}

impl FrozenGate {
    /// The gate two files' texts hold, `FROZEN_PATHS`' order.
    fn parse(texts: &[String]) -> Result<Self, Failures> {
        Ok(Self { tests: listed_tests_parse(&texts[0])?, golden_passing: texts[1].clone() })
    }
}

/// The frozen gate tests of the working tree against their sources: each listed test has its current hash in each of
/// its rows.
fn frozen_check<HashOf>(tests: &[ListedTest], mut hash_of: HashOf) -> Failures
where
    HashOf: FnMut(&ListedTest) -> Result<String, Failures>,
{
    let mut failures = Failures::default();
    for test in tests {
        let current = match hash_of(test) {
            Ok(current) => current,
            Err(test_failures) => {
                failures.lines.extend(test_failures.lines);
                continue;
            }
        };
        match &test.hash {
            None => {
                let message = format!("does not have one hash in all of its rows in {REQUIREMENTS_PATH}");
                failures.push("frozen", &test.id, message);
            }
            Some(stored) if *stored != current => {
                failures.push("frozen", &test.id, "changed: a gate test changes only with a dated decision");
            }
            Some(_) => {}
        }
    }
    failures
}

/// Fails each `[gate.<phase>.tests]` of a `budgets.toml`: the hashes stood there once, and a merge can bring them back.
fn misplaced_hashes_find(budgets: &toml::Table) -> Failures {
    let mut failures = Failures::default();
    let gates = budgets.get("gate").and_then(toml::Value::as_table);
    for (phase, gate) in gates.into_iter().flatten() {
        if gate.get("tests").is_some() {
            let message = format!("holds [gate.{phase}.tests]: a hash stands in its test's row of {REQUIREMENTS_PATH}");
            failures.push("frozen", BUDGETS_PATH, message);
        }
    }
    failures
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
        if let Some(change) = frozen_test_change(before, after)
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
        if before.hash.is_none() {
            continue;
        }
        let found = arrived.iter().position(|after| after.function == before.function && after.hash == before.hash);
        if let Some(index) = found {
            moved.insert(before.id.clone(), arrived.swap_remove(index));
        }
    }
    moved
}

/// What happened to a frozen test of `parent` that is `after` in `now`; `None` when it stands as it was.
fn frozen_test_change(before: &ListedTest, after: Option<&ListedTest>) -> Option<String> {
    let Some(after) = after else { return Some("dropped".to_owned()) };
    if after.phase != before.phase {
        return Some(format!("retagged {} to {}", before.phase, after.phase));
    }
    if after.passed < before.passed {
        return Some("no longer marked as before with what passed".to_owned());
    }
    let is_rehashed = before.hash.is_some() && after.hash != before.hash;
    is_rehashed.then(|| "rehashed".to_owned())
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

fn hash_write(tests: &[ListedTest]) -> Result<(), Failures> {
    let mut sources = TestSources::default();
    let mut hashes = BTreeMap::new();
    for test in tests {
        hashes.insert(test.id.as_str(), sources.hash(test)?);
    }
    let text = passes::requirements_hash_set(&file_read(REQUIREMENTS_PATH)?, &hashes);
    fs::write(REQUIREMENTS_PATH, text).map_err(|error| Failures::one("frozen", REQUIREMENTS_PATH, error))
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
            .map(|(index, (id, phase, hash))| {
                let row = format!("{{ test = \"{id}\", phase = \"{phase}\", hash = \"{hash}\" }}");
                format!("[R-{index:03}]\ntests = [{row}]\n")
            })
            .collect();
        let Ok(tests) = listed_tests_parse(&listed) else { panic!("the rows parse") };
        FrozenGate { tests, golden_passing: String::new() }
    }

    /// The failures of `now`, its sources hashing as its rows say, against `parent`, without their common prefix.
    fn frozen_lines(now: &FrozenGate, parent: &FrozenGate, decided: &str) -> Vec<String> {
        let hash_of =
            |test: &ListedTest| test.hash.clone().ok_or_else(|| Failures::one("frozen", &test.id, "is not hashed"));
        let mut failures = frozen_check(&now.tests, hash_of);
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
    fn frozen_check_fails_a_test_without_one_hash_in_all_of_its_rows() {
        let row = |hash: &str| format!("tests = [{{ test = \"tests/a.rs::one\", phase = \"P0\"{hash} }}]\n");
        let checked = |first: &str, second: &str| {
            let text = format!("[R-001]\n{}[R-002]\n{}", row(first), row(second));
            let Ok(tests) = listed_tests_parse(&text) else { panic!("the rows parse") };
            frozen_check(&tests, |_| Ok("1".to_owned())).lines
        };
        let hash = ", hash = \"1\"";
        let other = ", hash = \"2\"";
        let split = "ci: FAIL frozen tests/a.rs::one does not have one hash in all of its rows in \
                     tests/requirements.toml";
        let changed = "ci: FAIL frozen tests/a.rs::one changed: a gate test changes only with a dated decision";
        assert!(checked(hash, hash).is_empty());
        for (first, second) in [("", ""), (hash, ""), ("", hash), (hash, other), (other, hash)] {
            assert_eq!(checked(first, second), [split], "{first} {second}");
        }
        assert_eq!(checked(other, other), [changed]);
    }

    #[test]
    fn misplaced_hashes_find_fails_each_list_of_hashes_in_the_budgets() {
        let found = |text: &str| misplaced_hashes_find(&text.parse().expect("the budgets parse")).lines;
        assert!(found("[gate.P0]\ncpu_hours = 2\n").is_empty());
        assert!(found("").is_empty());
        let line = "ci: FAIL frozen benches/budgets.toml holds [gate.P5.tests]: a hash stands in its test's row of \
                    tests/requirements.toml";
        assert_eq!(found("[gate.P0]\ncpu_hours = 2\n[gate.P5.tests]\n\"tests/a.rs::one\" = \"1\"\n"), [line]);
    }

    /// A row that loses its hash loses what froze its test, so the parent's holds it.
    #[test]
    fn frozen_check_needs_a_decision_for_a_hash_taken_out() {
        let parent = gate(&[("tests/a.rs::one", "P0", "1")]);
        let mut now = gate(&[("tests/a.rs::one", "P0", "1")]);
        now.tests[0].hash = None;
        let rehashed = "ci: FAIL frozen tests/a.rs::one rehashed without a dated Decisions entry naming it";
        assert_eq!(frozen_change_check(&parent, &now, |_| false).lines, [rehashed]);
        assert!(frozen_change_check(&parent, &now, |function| function == "one").lines.is_empty());
    }

    /// Every hash of the project's own file written again as it stands leaves the file as it stands, and one changed
    /// and changed back too.
    #[test]
    fn requirements_hash_set_gives_the_projects_own_file_back() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(REQUIREMENTS_PATH);
        let text = fs::read_to_string(path).expect("the requirements read");
        let Ok(tests) = listed_tests_parse(&text) else { panic!("the requirements parse") };
        let hashes: BTreeMap<&str, String> =
            tests.iter().filter_map(|test| Some((test.id.as_str(), test.hash.clone()?))).collect();
        assert_eq!(hashes.len(), tests.len());
        assert!(passes::requirements_hash_set(&text, &hashes) == text);
        let zeros = hashes.keys().map(|id| (*id, "0".to_owned())).collect();
        let changed = passes::requirements_hash_set(&text, &zeros);
        let Ok(rehashed) = listed_tests_parse(&changed) else { panic!("the changed requirements parse") };
        assert!(rehashed.iter().all(|test| test.hash.as_deref() == Some("0")));
        assert!(passes::requirements_hash_set(&changed, &hashes) == text);
    }
}
