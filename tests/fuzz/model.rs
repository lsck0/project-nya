//! The generator's typed model and its C twin, R-346: two oracles outside the checker, the nya build held to both on
//! `first_light`-shaped seeds, and the two planted lowering bugs that differential must find, PROJECT_SPEC, P1a.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use fuzz::differential::{PlantedBug, Run, clang_link, clang_version_check, object_build, process_run};
use fuzz::model::{ExpectedRun, ModelCase, first_light_case, trap_per_mille};
use harness::sim::{
    FileSystem, Platform, RealFileSystem, Seed, SeededTest, SimulatedConsole, seeded_run, wall_time_clause_runs,
};

const SOURCE_NAME: &str = "main.nl";
const TWIN_NAME: &str = "main.c";
const TWIN_EXECUTABLE_NAME: &str = "twin";
const BUILD_EXECUTABLE_PATH: &str = "out/bin/main";
const OBJECT_NAME: &str = "object.o";
const OBJECT_EXECUTABLE_NAME: &str = "object";
/// R-121's default handler ends a trapping process with this status.
const TRAP_EXIT_CODE: i32 = 101;
/// The `first_light`-shaped seeds P1a's exit criterion runs, R-346, and the seeds a planted bug is searched over.
const FIRST_LIGHT_SEEDS: u64 = 10_000;
const FIRST_LIGHT_SEEDS_NIGHTLY: u64 = 100_000;
/// The words of P1a's core the generated programs hold together, as `first_light_case` names them: structs,
/// functions, calls, `switch`, `loop`, places through `meta.element`, and `@c_import` calls.
const FIRST_LIGHT_CORE_WORDS: &[&str] = &["struct", "fn", "switch", "loop", "element", "c_import"];
/// How far the observed trap count may lie from the set rate's, in standard deviations of the binomial count.
const TRAP_TOLERANCE_DEVIATIONS: f64 = 4.0;
/// Each planted bug is found within 5 s, PROJECT_SPEC, P1a.
const PLANTED_FOUND_NS_MAX: u64 = 5_000_000_000;
/// The oracle's crate source root; its sources, the generator's tree and the model that evaluates it, with the
/// directories of their submodules; the modules of the crate it may reach; the crates that check or build nya.
const ORACLE_CRATE_ROOT: &str = "crates/fuzz/src";
const ORACLE_SOURCES: &[&str] = &["crates/fuzz/src/generate.rs", "crates/fuzz/src/model.rs"];
const ORACLE_DIRECTORIES: &[&str] = &["crates/fuzz/src/generate", "crates/fuzz/src/model"];
const ORACLE_MODULES: &[&str] = &["generate", "model"];
const CHECKER_CRATES: &[&str] = &["frontend", "backend", "cli"];

/// The parts of a run the differential compares: its standard output, its exit status, and the kind a trapping run
/// names on its first line of standard error, `trap: <kind>` in the twin's form and `trap: <kind> at ...` in the
/// build's.
fn outcome(run: &Run) -> (&[u8], Option<i32>, Option<String>) {
    let trap_line = run.stderr_first_line();
    let kind = (run.exit_code == Some(TRAP_EXIT_CODE))
        .then(|| trap_line.strip_prefix("trap: ").map(|rest| rest.split(" at ").next().unwrap_or(rest).to_owned()))
        .flatten();
    (&run.stdout, run.exit_code, kind)
}

/// A directory of its own for one test's cases under the test target's scratch directory.
fn case_directory(test: &str) -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join("model").join(test)
}

/// Builds the case's C twin with clang and runs it.
fn twin_run(platform: &Platform, directory: &Path, case: &ModelCase) -> Result<Run, String> {
    let twin_path = directory.join(TWIN_NAME);
    platform.files.write(&twin_path, &case.c_twin).map_err(|error| format!("the twin does not write: {error}"))?;
    let executable = directory.join(TWIN_EXECUTABLE_NAME);
    clang_link(platform, &[&twin_path], &executable, directory)?;
    process_run(platform, &executable, &[], directory)
}

/// Builds the case's program with `nya build` and runs the executable.
fn build_run(platform: &Platform, directory: &Path, case: &ModelCase) -> Result<Run, String> {
    let source_path = directory.join(SOURCE_NAME);
    platform.files.write(&source_path, &case.source).map_err(|error| format!("the source does not write: {error}"))?;
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    let arguments = vec!["build".to_owned(), source_path.to_string_lossy().into_owned()];
    let code = cli::run(&arguments, &platform);
    if code != 0 {
        let printed = String::from_utf8_lossy(&console.error()).into_owned();
        return Err(format!("nya build exited {code}: {printed}"));
    }
    process_run(&platform, &directory.join(BUILD_EXECUTABLE_PATH), &[], directory)
}

/// Builds the case's program to an object, with `planted` in its lowering when given, links it with clang and runs it.
fn object_run(
    platform: &Platform,
    directory: &Path,
    case: &ModelCase,
    planted: Option<PlantedBug>,
) -> Result<Run, String> {
    let source_path = directory.join(SOURCE_NAME);
    platform.files.write(&source_path, &case.source).map_err(|error| format!("the source does not write: {error}"))?;
    let object_path = directory.join(OBJECT_NAME);
    object_build(platform, &source_path, planted, &object_path)?;
    let executable = directory.join(OBJECT_EXECUTABLE_NAME);
    clang_link(platform, &[&object_path], &executable, directory)?;
    process_run(platform, &executable, &[], directory)
}

/// Whether `run` does what the model expects: its standard output, then exit 0 when `main` returns, or the trap's
/// status with a first line of standard error that `trap_line_agrees` accepts for the kind.
fn run_agrees(expected: &ExpectedRun, run: &Run, trap_line_agrees: fn(&str, &str) -> bool) -> Result<(), String> {
    if run.stdout != expected.stdout {
        return Err(format!(
            "stdout {:?}, the model's {:?}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&expected.stdout)
        ));
    }
    let trap_line = run.stderr_first_line();
    match expected.trap {
        None if run.exit_code == Some(0) => Ok(()),
        None => Err(format!("exit {:?} where the model's run returns from main", run.exit_code)),
        Some(kind) if run.exit_code == Some(TRAP_EXIT_CODE) && trap_line_agrees(&trap_line, kind) => Ok(()),
        Some(kind) => Err(format!("exit {:?} and `{}` where the model traps with {kind}", run.exit_code, trap_line)),
    }
}

/// The nya build's trap line is R-121's `trap: <kind> at path:line:column`.
fn build_trap_line_agrees(line: &str, kind: &str) -> bool {
    line.starts_with(&format!("trap: {kind} at "))
}

/// The twin's trap line is `trap: <kind>`, as `ModelCase::c_twin` states.
fn twin_trap_line_agrees(line: &str, kind: &str) -> bool {
    line == format!("trap: {kind}")
}

/// The words of a nya source by the lexer, an attribute's `@` dropped.
fn source_words(source: &[u8]) -> Vec<String> {
    let tokens = frontend::syntax::lex(source);
    tokens.items(source).map(|item| String::from_utf8_lossy(item.text).trim_start_matches('@').to_owned()).collect()
}

/// Whether `traps` of `programs` lies within the tolerance of the set rate's count.
fn trap_count_agrees(traps: u64, programs: u64, per_mille: u16) -> bool {
    let share = f64::from(per_mille) / 1000.0;
    let expected = share * programs as f64;
    let deviation = (expected * (1.0 - share)).sqrt();
    (traps as f64 - expected).abs() <= TRAP_TOLERANCE_DEVIATIONS * deviation + 1.0
}

#[test]
fn r346_model_c_twin_and_build_agree_on_10k_first_light_seeds() {
    let platform = Platform::real();
    clang_version_check(&platform).unwrap_or_else(|error| panic!("{error}"));
    let directory = case_directory("agree");
    let mut traps = 0_u64;
    let mut programs = 0_u64;
    let mut printing = 0_u64;
    let mut words: Vec<String> = Vec::new();
    let test = SeededTest {
        target: "fuzz",
        name: "r346_model_c_twin_and_build_agree_on_10k_first_light_seeds",
        seeds_full: FIRST_LIGHT_SEEDS,
        seeds_nightly: FIRST_LIGHT_SEEDS_NIGHTLY,
    };
    seeded_run(&test, |seed| {
        let case = first_light_case(seed);
        let twin = twin_run(&platform, &directory, &case)?;
        run_agrees(&case.expected, &twin, twin_trap_line_agrees).map_err(|error| format!("the C twin: {error}"))?;
        let build = build_run(&platform, &directory, &case)?;
        run_agrees(&case.expected, &build, build_trap_line_agrees)
            .map_err(|error| format!("the nya build: {error}"))?;
        programs += 1;
        traps += u64::from(case.expected.trap.is_some());
        printing += u64::from(!case.expected.stdout.is_empty());
        words.extend(source_words(&case.source));
        Ok(())
    });
    if programs > 1 {
        for word in FIRST_LIGHT_CORE_WORDS {
            assert!(words.iter().any(|text| text == word), "no program of {programs} holds `{word}`");
        }
        assert!(printing > 0, "no program of {programs} prints: the differential compares no output");
        assert!(traps < programs - traps, "{traps} of {programs} programs trap: most do not run to their end");
        let per_mille = trap_per_mille();
        assert!(per_mille > 0 && per_mille < 500, "the set rate is {per_mille} per mille, not within 1 to 499");
        if programs >= FIRST_LIGHT_SEEDS {
            assert!(traps > 0, "no program of {programs} traps: the model plants no trap");
        }
        assert!(
            trap_count_agrees(traps, programs, per_mille),
            "{traps} of {programs} programs trap, away from the set rate of {per_mille} per mille"
        );
    }
}

/// Builds seeds from 0 with `bug` planted until the build disagrees with the model; on that seed the unplanted build
/// and the C twin agree with the model and the planted build disagrees with the twin, within 5 s and the gate's 10k
/// seeds.
fn planted_bug_found(bug: PlantedBug, name: &str) {
    let platform = Platform::real();
    clang_version_check(&platform).unwrap_or_else(|error| panic!("{error}"));
    let directory = case_directory(name);
    let start_ns = platform.clock.now_ns();
    let found = (0..FIRST_LIGHT_SEEDS).map(Seed).find_map(|seed| {
        let case = first_light_case(seed);
        let planted = object_run(&platform, &directory, &case, Some(bug))
            .unwrap_or_else(|error| panic!("seed {}: the planted build failed: {error}", seed.0));
        if run_agrees(&case.expected, &planted, build_trap_line_agrees).is_ok() {
            return None;
        }
        let clean = object_run(&platform, &directory, &case, None)
            .unwrap_or_else(|error| panic!("seed {}: the unplanted build failed: {error}", seed.0));
        run_agrees(&case.expected, &clean, build_trap_line_agrees)
            .unwrap_or_else(|error| panic!("seed {}: the unplanted build disagrees with the model: {error}", seed.0));
        let twin = twin_run(&platform, &directory, &case).unwrap_or_else(|error| panic!("seed {}: {error}", seed.0));
        run_agrees(&case.expected, &twin, twin_trap_line_agrees)
            .unwrap_or_else(|error| panic!("seed {}: the model and the C twin disagree: {error}", seed.0));
        assert_ne!(outcome(&planted), outcome(&twin), "seed {}: the planted build agrees with the C twin", seed.0);
        Some((seed, platform.clock.now_ns() - start_ns))
    });
    let (seed, found_ns) = found.unwrap_or_else(|| panic!("{bug:?} is not found in {FIRST_LIGHT_SEEDS} seeds"));
    if wall_time_clause_runs(name, &platform) {
        assert!(found_ns <= PLANTED_FOUND_NS_MAX, "{bug:?} took {found_ns} ns to find, at seed {}", seed.0);
    }
}

#[test]
fn r346_planted_signed_less_as_unsigned_compare_found_within_5_s() {
    planted_bug_found(
        PlantedBug::SignedLessAsUnsignedCompare,
        "r346_planted_signed_less_as_unsigned_compare_found_within_5_s",
    );
}

#[test]
fn r346_planted_unsigned_subtraction_signed_overflow_check_found_within_5_s() {
    planted_bug_found(
        PlantedBug::UnsignedSubtractionSignedOverflowCheck,
        "r346_planted_unsigned_subtraction_signed_overflow_check_found_within_5_s",
    );
}

/// The text of `source` with its comments, line and block, and the contents of its string and character literals
/// removed, so only code names a path; a lifetime's `'` stays.
fn code_text(source: &str) -> String {
    let characters: Vec<char> = source.chars().collect();
    let mut code = String::with_capacity(source.len());
    let mut at = 0;
    while at < characters.len() {
        let character = characters[at];
        let next = characters.get(at + 1).copied();
        let word_before = |index: usize| index > 0 && is_word_character(characters[index - 1]);
        let raw_prefix = !word_before(at) || (characters[at - 1] == 'b' && !word_before(at - 1));
        if character == '/' && next == Some('/') {
            while at < characters.len() && characters[at] != '\n' {
                at += 1;
            }
        } else if character == '/' && next == Some('*') {
            let mut depth = 0_usize;
            while at < characters.len() {
                match (characters[at], characters.get(at + 1).copied()) {
                    ('/', Some('*')) => (depth, at) = (depth + 1, at + 2),
                    ('*', Some('/')) => (depth, at) = (depth - 1, at + 2),
                    _ => at += 1,
                }
                if depth == 0 {
                    break;
                }
            }
            code.push(' ');
        } else if character == 'r' && raw_prefix && matches!(next, Some('"' | '#')) {
            let hashes = characters[at + 1..].iter().take_while(|character| **character == '#').count();
            if characters.get(at + 1 + hashes) == Some(&'"') {
                let closing: Vec<char> = std::iter::once('"').chain(std::iter::repeat_n('#', hashes)).collect();
                at += 2 + hashes;
                while at < characters.len() && !characters[at..].starts_with(&closing) {
                    at += 1;
                }
                at += closing.len();
                code.push_str("\"\"");
            } else {
                code.push(character);
                at += 1;
            }
        } else if character == '"' {
            at += 1;
            while at < characters.len() && characters[at] != '"' {
                at += if characters[at] == '\\' { 2 } else { 1 };
            }
            at += 1;
            code.push_str("\"\"");
        } else if character == '\'' && (next == Some('\\') || characters.get(at + 2) == Some(&'\'')) {
            at += 1;
            while at < characters.len() && characters[at] != '\'' {
                at += if characters[at] == '\\' { 2 } else { 1 };
            }
            at += 1;
            code.push_str("''");
        } else {
            code.push(character);
            at += 1;
        }
    }
    code
}

fn is_word_character(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

/// A token of code text: a word, the path separator `::`, or any other character.
#[derive(Clone, PartialEq, Debug)]
enum Token {
    Word(String),
    Separator,
    Mark(char),
}

fn tokens(code: &str) -> Vec<Token> {
    let characters: Vec<char> = code.chars().collect();
    let mut found = Vec::new();
    let mut at = 0;
    while at < characters.len() {
        let character = characters[at];
        if is_word_character(character) {
            let length = characters[at..].iter().take_while(|character| is_word_character(**character)).count();
            found.push(Token::Word(characters[at..at + length].iter().collect()));
            at += length;
        } else if character == ':' && characters.get(at + 1) == Some(&':') {
            found.push(Token::Separator);
            at += 2;
        } else {
            if !character.is_whitespace() {
                found.push(Token::Mark(character));
            }
            at += 1;
        }
    }
    found
}

fn is_word(token: Option<&Token>, word: &str) -> bool {
    matches!(token, Some(Token::Word(text)) if text == word)
}

/// The paths of a `use` tree from `at`, each with `prefix` before it and `*` for a glob; leaves `at` past the tree.
fn use_tree(tokens: &[Token], at: &mut usize, prefix: Vec<String>, paths: &mut Vec<Vec<String>>) {
    let mut path = prefix;
    if tokens.get(*at) == Some(&Token::Separator) {
        *at += 1;
    }
    loop {
        match tokens.get(*at) {
            Some(Token::Word(word)) => {
                path.push(word.clone());
                *at += 1;
            }
            Some(Token::Mark('*')) => {
                path.push("*".to_owned());
                *at += 1;
                break;
            }
            Some(Token::Mark('{')) => {
                *at += 1;
                while !matches!(tokens.get(*at), None | Some(Token::Mark('}'))) {
                    use_tree(tokens, at, path.clone(), paths);
                    if tokens.get(*at) == Some(&Token::Mark(',')) {
                        *at += 1;
                    }
                }
                *at += 1;
                return;
            }
            _ => break,
        }
        if tokens.get(*at) == Some(&Token::Separator) {
            *at += 1;
        } else {
            break;
        }
    }
    if is_word(tokens.get(*at), "as") {
        *at += 2;
    }
    paths.push(path);
}

/// Every path the code names: the crate of an `extern crate`, each leaf of a `use` tree, and each path in an
/// expression or a type from its first segment, a word that `::` follows and no `.` or `::` comes before but the
/// leading `::` of an absolute path.
fn code_paths(tokens: &[Token]) -> Vec<Vec<String>> {
    let mut paths = Vec::new();
    let mut at = 0;
    while at < tokens.len() {
        let previous = at.checked_sub(1).and_then(|before| tokens.get(before));
        let before_previous = at.checked_sub(2).and_then(|before| tokens.get(before));
        let absolute =
            previous == Some(&Token::Separator) && !matches!(before_previous, Some(Token::Word(_) | Token::Mark('>')));
        let starts = absolute || !matches!(previous, Some(Token::Separator | Token::Mark('.')));
        if is_word(previous, "extern") && is_word(tokens.get(at), "crate") {
            if let Some(Token::Word(name)) = tokens.get(at + 1) {
                paths.push(vec![name.clone()]);
            }
            at += 2;
            continue;
        }
        if starts && is_word(tokens.get(at), "use") {
            at += 1;
            use_tree(tokens, &mut at, Vec::new(), &mut paths);
            continue;
        }
        if let (true, Some(Token::Word(first)), Some(Token::Separator)) = (starts, tokens.get(at), tokens.get(at + 1)) {
            let mut path = vec![first.clone()];
            at += 2;
            while let Some(Token::Word(word)) = tokens.get(at) {
                path.push(word.clone());
                at += 1;
                if tokens.get(at) != Some(&Token::Separator) {
                    break;
                }
                at += 1;
            }
            paths.push(path);
            continue;
        }
        at += 1;
    }
    paths
}

/// The module path of the oracle source at `path` within its crate: `crates/fuzz/src/generate/types.rs` is
/// `generate::types`.
fn module_path(path: &Path) -> Vec<String> {
    let relative = path.strip_prefix(ORACLE_CRATE_ROOT).unwrap_or(path).with_extension("");
    let mut segments: Vec<String> =
        relative.components().map(|component| component.as_os_str().to_string_lossy().into_owned()).collect();
    if segments.last().is_some_and(|last| last == "mod") {
        segments.pop();
    }
    segments
}

/// Why a path named in the oracle module `module` reaches outside the oracle, if it does: it starts at a crate that
/// checks or builds nya, or it resolves through `crate`, `super` or `self` to a module of the crate other than the
/// generator and the model, a glob over the crate root among them.
fn path_reach(module: &[String], path: &[String]) -> Option<String> {
    let first = path.first()?;
    if CHECKER_CRATES.contains(&first.as_str()) {
        return Some(format!("names `{}`: the oracle reads the compiler it judges", path.join("::")));
    }
    let mut resolved: Vec<String> = match first.as_str() {
        "crate" => Vec::new(),
        "self" | "super" => module.to_vec(),
        _ => return None,
    };
    let mut rest = path.iter().skip(usize::from(first == "crate"));
    let mut segment = rest.next();
    while let Some(word) = segment.filter(|word| *word == "self" || *word == "super") {
        if word == "super" && resolved.pop().is_none() {
            return Some(format!("reaches `{}` past the crate root", path.join("::")));
        }
        segment = rest.next();
    }
    let top = resolved.first().or(segment)?;
    (!ORACLE_MODULES.contains(&top.as_str()))
        .then(|| format!("reaches `{}`, outside the generator and the model", path.join("::")))
}

/// Why the oracle source at `path` reaches outside the oracle, if it does.
fn oracle_reach(path: &Path, source: &str) -> Option<String> {
    let module = module_path(path);
    let reach = code_paths(&tokens(&code_text(source))).iter().find_map(|named| path_reach(&module, named))?;
    Some(format!("{} {reach}", path.display()))
}

/// The oracle's source files: the generator, the model and every file under their submodule directories.
fn oracle_files(files: &dyn FileSystem) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = ORACLE_SOURCES.iter().map(PathBuf::from).collect();
    let mut directories: Vec<PathBuf> =
        ORACLE_DIRECTORIES.iter().map(PathBuf::from).filter(|directory| files.exists(directory)).collect();
    while let Some(directory) = directories.pop() {
        let entries =
            files.read_dir(&directory).unwrap_or_else(|error| panic!("{} lists: {error}", directory.display()));
        for entry in entries {
            match files.read_dir(&entry) {
                Ok(_) => directories.push(entry),
                Err(_) => found.push(entry),
            }
        }
    }
    found
}

#[test]
fn r346_model_and_generator_read_no_checker() {
    let files = RealFileSystem::new();
    for path in oracle_files(&files) {
        let bytes = files.read(&path).unwrap_or_else(|error| panic!("{} does not read: {error}", path.display()));
        let text = String::from_utf8(bytes).unwrap_or_else(|error| panic!("{} is not UTF-8: {error}", path.display()));
        if let Some(reach) = oracle_reach(&path, &text) {
            panic!("{reach}");
        }
    }
}

#[test]
fn oracle_reach_names_paths_into_the_checker_and_not_words() {
    let generate = Path::new("crates/fuzz/src/generate.rs");
    let types = Path::new("crates/fuzz/src/generate/types.rs");
    let reaching: &[(&Path, &str)] = &[
        (generate, "use frontend::syntax::lex;"),
        (generate, "use {cli, std::fmt};"),
        (generate, "extern crate backend;"),
        (generate, "fn f() { let _ = ::cli::run; }"),
        (generate, "fn f() -> Vec<frontend::Tree> { Vec::new() }"),
        (generate, "use crate::differential::Run;"),
        (generate, "use crate::{model, targets};"),
        (generate, "use super::*;"),
        (generate, "fn f() { super::differential::object_build(); }"),
        (types, "use super::super::targets::lex;"),
        (types, "use crate::fuzz::mutation_run;"),
    ];
    for (path, source) in reaching {
        assert!(oracle_reach(path, source).is_some(), "{source} in {} reaches no checker", path.display());
    }
    let staying: &[(&Path, &str)] = &[
        (generate, "struct Plan { targets: u32, differential: bool, cli: u8 }"),
        (generate, "fn f(targets: &[u32]) -> usize { targets.len() } // frontend::lex reads the same"),
        (generate, "/* use crate::differential; /* nested backend:: */ */ fn f() {}"),
        (generate, "const NOTE: &str = \"frontend::syntax\"; const RAW: &str = r#\"use cli;\"#;"),
        (generate, "fn f<'a>(text: &'a str) -> char { let _ = text; '\\'' }"),
        (generate, "use crate::model::{ExpectedRun, self};"),
        (generate, "use super::model::first_light_case;"),
        (types, "use super::Shape; use super::super::model::trap_per_mille;"),
        (types, "pub(super) fn f() -> crate::generate::Shape { self::g() }"),
    ];
    for (path, source) in staying {
        assert_eq!(oracle_reach(path, source), None, "{source} in {}", path.display());
    }
}
