//! One `.nl` and one `.expected` per diagnostic code under `tests/diagnostics/`, rendered `-format human` without
//! colour, R-145. `NYA_BLESS=1 cargo test --test diagnostics` rewrites every `.expected` from the current output.
//! P2's runners check every golden on a platform holding the toolchain's `std/`, each `.expected` rendered from it,
//! and under `-format json` each golden's diagnostics carrying their spans, edits and source, R-141. A golden whose
//! code needs a failing read, N0002, has a `<code>.read_fails` beside it naming one path a line, each of whose reads
//! gives `EIO` in P2's runners. Beside them the one-mutation suite of R-309, the measure of "as good as Rust's", R-140.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use frontend::diagnostic::{CODES, Code, LineIndex, Position};
use frontend::syntax::{TokenKind, lex};
use fuzz::checkout::std_write;
use harness::sim::{
    FailingReads, Faults, FileSystem, Platform, Random, ReadFailure, RealFileSystem, Seed, SeededTest,
    SimulatedConsole, SimulatedEnvironment, seeds_pick,
};
use serde_json::Value;

const GOLDEN_DIRECTORY: &str = "tests/diagnostics";
const FIRST_CODE: &str = "N0001";
/// The extension of a golden's list of paths whose reads fail.
const READ_FAILS_EXTENSION: &str = "read_fails";
/// Where P2's runners place the checkout's `std/`, under `NYA_LIB`.
const STD_PATH: &str = "/toolchain/std";
/// The `lib/` it stands in.
const LIBRARY_PATH: &str = "/toolchain";

fn golden_render(path: &Path, source: &[u8]) -> Vec<u8> {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..Platform::simulated(Seed(0), Faults::NONE) };
    platform.files.write(path, source).expect("the simulated file system writes");
    let path_text = path.to_string_lossy().into_owned();
    cli::run(&["check".to_owned(), path_text, "-format".to_owned(), "human".to_owned()], &platform);
    console.output()
}

/// The paths a golden's `.read_fails` names, each failing with `EIO`; none without one.
fn golden_read_fails(path: &Path) -> Vec<(PathBuf, ReadFailure)> {
    let Ok(list) = RealFileSystem::new().read(&path.with_extension(READ_FAILS_EXTENSION)) else { return Vec::new() };
    String::from_utf8_lossy(&list)
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| (PathBuf::from(line), ReadFailure::Error))
        .collect()
}

/// `nya check <path> -format <format>` over a golden on a simulated platform holding the checkout's `std/` at
/// `STD_PATH`, `NYA_LIB` naming it, the golden's `.read_fails` honoured: the console's output and the fault-free
/// file system the run read, which holds every file a span may name.
fn golden_check(path: &Path, source: &[u8], format: &str) -> (Vec<u8>, Arc<dyn FileSystem>) {
    let console = Arc::new(SimulatedConsole::new());
    let environment = SimulatedEnvironment::new(Vec::new(), vec![("NYA_LIB".to_owned(), LIBRARY_PATH.to_owned())], 1);
    let platform = Platform {
        console: console.clone(),
        environment: Arc::new(environment),
        ..Platform::simulated(Seed(0), Faults::NONE)
    };
    std_write(platform.files.as_ref(), Path::new(STD_PATH));
    platform.files.write(path, source).expect("the simulated file system writes");
    let files = platform.files.clone();
    let failing = golden_read_fails(path);
    let platform = Platform { files: Arc::new(FailingReads { inner: files.clone(), failing }), ..platform };
    let path_text = path.to_string_lossy().into_owned();
    cli::run(&["check".to_owned(), path_text, "-format".to_owned(), format.to_owned()], &platform);
    (console.output(), files)
}

/// Every golden source under `GOLDEN_DIRECTORY`.
fn golden_sources() -> Vec<PathBuf> {
    RealFileSystem::new()
        .read_dir(Path::new(GOLDEN_DIRECTORY))
        .expect("tests/diagnostics lists")
        .into_iter()
        .filter(|path| path.extension().is_some_and(|extension| extension == "nl"))
        .collect()
}

#[test]
fn r145_runner_reads_every_golden() {
    let platform = Platform::real();
    let bless = platform.environment.variable("NYA_BLESS").is_some_and(|value| value == "1");
    let files = RealFileSystem::new();
    let sources: Vec<PathBuf> = files
        .read_dir(Path::new(GOLDEN_DIRECTORY))
        .expect("tests/diagnostics lists")
        .into_iter()
        .filter(|path| path.extension().is_some_and(|extension| extension == "nl"))
        .collect();
    assert!(
        sources.iter().any(|path| path.file_stem().is_some_and(|stem| stem == FIRST_CODE)),
        "{FIRST_CODE}, the missing scope line, has its golden"
    );
    let mut differences = Vec::new();
    for source_path in &sources {
        let source = files.read(source_path).expect("the golden source reads");
        let rendered = golden_render(source_path, &source);
        assert!(!rendered.is_empty(), "{} renders a diagnostic", source_path.display());
        let expected_path = source_path.with_extension("expected");
        if bless {
            files.write(&expected_path, &rendered).expect("the expected output writes");
            continue;
        }
        let expected = files.read(&expected_path).unwrap_or_default();
        if expected != rendered {
            differences.push(format!(
                "{}:\n--- expected\n{}--- rendered\n{}",
                source_path.display(),
                String::from_utf8_lossy(&expected),
                String::from_utf8_lossy(&rendered)
            ));
        }
    }
    assert!(differences.is_empty(), "goldens differ:\n{}", differences.join("\n"));
}

/// The codes a rendering reports, in order, each from an `error[N0001]: ` or `warning[N0001]: ` line.
fn codes_rendered(rendered: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(rendered)
        .lines()
        .filter_map(|line| line.strip_prefix("error[").or_else(|| line.strip_prefix("warning[")))
        .filter_map(|rest| rest.split_once("]: "))
        .map(|(code, _)| code.to_owned())
        .collect()
}

/// A golden is one mistake and reports the code it is named after, once and alone, R-145, R-380, so a blessed
/// `.expected` never holds a read error or a missing prelude in its place: held for every golden with the toolchain's
/// `std/` and its `.read_fails`. The half without them is for goldens that reach no prelude item and have no
/// `.read_fails`, which every golden so far is; the first other one waits for the question on `golden_render` in
/// `TODO.md`. Rendered here rather than read, so a run that blesses fails too.
#[test]
fn goldens_report_their_own_code_alone_with_and_without_std() {
    for source_path in golden_sources() {
        let source = RealFileSystem::new().read(&source_path).expect("the golden source reads");
        let code = source_path.file_stem().expect("a golden has a name").to_string_lossy().into_owned();
        let bare = golden_render(&source_path, &source);
        let (with_std, _) = golden_check(&source_path, &source, "human");
        for rendered in [&bare, &with_std] {
            let text = String::from_utf8_lossy(rendered);
            assert_eq!(codes_rendered(rendered), [code.as_str()], "{}:\n{text}", source_path.display());
            assert!(!text.contains("R-"), "{} names a requirement id, R-140:\n{text}", source_path.display());
        }
        assert_eq!(String::from_utf8_lossy(&bare), String::from_utf8_lossy(&with_std), "{}", source_path.display());
    }
}

#[test]
fn r145_every_code_has_golden() {
    let files = RealFileSystem::new();
    assert_eq!(CODES.first().map(|entry| entry.code), Some(Code::MissingScopeLine), "the table opens with N0001");
    assert_eq!(Code::MissingScopeLine.to_string(), FIRST_CODE);
    let mut previous = 0;
    for entry in CODES {
        let name = entry.code.to_string();
        assert!(
            name.len() == 5 && name.starts_with('N') && name[1..].bytes().all(|byte| byte.is_ascii_digit()),
            "a code is `N` and four digits: {name}"
        );
        assert!(entry.code.number() > previous, "{name} follows N{previous:04} in order of first use");
        previous = entry.code.number();
        assert!(!entry.summary.is_empty(), "{name} has its one-line summary");
        let source_path = Path::new(GOLDEN_DIRECTORY).join(format!("{name}.nl"));
        assert!(files.exists(&source_path), "{name} has its golden source {}", source_path.display());
        let expected = files.read(&source_path.with_extension("expected")).expect("the golden's expected output reads");
        let expected = String::from_utf8(expected).expect("the expected output is UTF-8");
        assert!(
            expected.starts_with(&format!("error[{name}]: ")) || expected.starts_with(&format!("warning[{name}]: ")),
            "{name}'s golden renders {name} first: {expected}"
        );
        assert!(!expected.contains('\u{1b}'), "{name}'s golden is rendered without colour");
    }
    for path in files.read_dir(Path::new(GOLDEN_DIRECTORY)).expect("tests/diagnostics lists") {
        let stem = path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
        assert!(
            CODES.iter().any(|entry| entry.code.to_string() == stem),
            "{} names a code of the table in crates/frontend/src/diagnostic.rs",
            path.display()
        );
    }
}

#[test]
fn r145_every_golden_renders_its_expected_with_std() {
    let files = RealFileSystem::new();
    let sources = golden_sources();
    assert_eq!(sources.len(), CODES.len(), "one golden source per code");
    let mut differences = Vec::new();
    for source_path in &sources {
        let source = files.read(source_path).expect("the golden source reads");
        let (rendered, _) = golden_check(source_path, &source, "human");
        let expected = files.read(&source_path.with_extension("expected")).expect("the golden's expected output reads");
        if expected != rendered {
            differences.push(format!(
                "{}:\n--- expected\n{}--- rendered\n{}",
                source_path.display(),
                String::from_utf8_lossy(&expected),
                String::from_utf8_lossy(&rendered)
            ));
        }
    }
    assert!(differences.is_empty(), "goldens differ:\n{}", differences.join("\n"));
}

/// The `diagnostic` events of `nya check -format json` over a golden, and the file system the run read.
fn golden_json(path: &Path, source: &[u8]) -> (Vec<serde_json::Value>, Arc<dyn FileSystem>) {
    let (output, files) = golden_check(path, source, "json");
    let diagnostics = String::from_utf8_lossy(&output)
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).expect("one JSON event a line"))
        .filter(|event| event["event"] == "diagnostic")
        .collect();
    (diagnostics, files)
}

/// A span's byte range, its lines and columns with their ends, from 1, columns in bytes, and the text it covers,
/// against the bytes of the file it names, which `files` holds: the golden's own or one of `std/`.
fn span_assert(span: &serde_json::Value, files: &dyn FileSystem) {
    let file = span["file"].as_str().expect("a span names its file");
    let source = files.read(Path::new(file)).unwrap_or_else(|error| panic!("{file}, which a span names: {error}"));
    let lines = LineIndex::new(&source);
    let start = span["byte_start"].as_u64().expect("a span's byte start");
    let end = span["byte_end"].as_u64().expect("a span's byte end");
    assert!(start <= end && end <= source.len() as u64, "{span}");
    let field = |name: &str| u32::try_from(span[name].as_u64().expect("a span's line or column")).expect("fits u32");
    let start_position = Position { line: field("line"), column: field("column") };
    let end_position = Position { line: field("end_line"), column: field("end_column") };
    assert_eq!(start_position, lines.position(start as u32), "the start's line and column: {span}");
    assert_eq!(end_position, lines.position(end as u32), "the end's line and column: {span}");
    let text = span["text"].as_str().expect("a span carries its text");
    assert_eq!(text.as_bytes(), &source[start as usize..end as usize], "the text is the span's bytes: {span}");
}

#[test]
fn r141_golden_diagnostics_carry_spans_edits_and_source() {
    let files = RealFileSystem::new();
    let sources = golden_sources();
    assert_eq!(sources.len(), CODES.len(), "one golden source per code");
    for source_path in &sources {
        let source = files.read(source_path).expect("the golden source reads");
        let path = source_path.to_string_lossy().into_owned();
        let (diagnostics, read) = golden_json(source_path, &source);
        let stem = source_path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
        assert!(diagnostics.iter().any(|diagnostic| diagnostic["code"] == stem), "{path} gives {stem}");
        for diagnostic in &diagnostics {
            let spans = diagnostic["spans"].as_array().expect("a diagnostic carries spans");
            assert_eq!(spans.iter().filter(|span| span["primary"] == true).count(), 1, "one primary: {diagnostic}");
            for span in spans {
                span_assert(span, read.as_ref());
            }
            for edit in diagnostic["edits"].as_array().expect("a diagnostic carries edits") {
                let applicability = edit["applicability"].as_str().expect("an edit's applicability");
                assert!(["certain", "suggested"].contains(&applicability), "{edit}");
                span_assert(&edit["span"], read.as_ref());
                assert!(edit["text"].is_string(), "an edit carries its text: {edit}");
            }
            assert_eq!(diagnostic["source"], "compiler", "every golden diagnostic is the compiler's: {diagnostic}");
        }
    }
}

const BUDGETS_PATH: &str = "benches/budgets.toml";
const MUTATION_SOURCE_PATH: &str = "/project/main.nl";
const MUTATION_SEEDS: u64 = 10_000;
/// The failing cases a run below its budget lists, each replayable by its seed.
const FAILING_CASES_SHOWN: usize = 16;

/// The valid programs the suite mutates. Each checks without a diagnostic, and every call with two arguments passes two
/// types that convert to neither, so a swap is always an error.
const MUTATION_CORPUS: &[&str] = &[
    "scope main;\n\nconst Point := struct {\n    x: u32;\n    y: u32;\n};\n\nconst Label := struct {\n    code: u64;\n};\n\n\
const point_make := fn(x: u32, y: u32) -> Point {\n    return .{ x = x, y = y };\n};\n\n\
const label_of := fn(point: Point, offset: u64) -> Label {\n    let code: u64 = u64.(point.x) + offset;\n    return .{ code = code };\n};\n\n\
const labelled := fn(first: u32, offset: u64) -> Label {\n    let point := point_make(first, first);\n    return label_of(point, offset);\n};\n",
    "scope main;\n\nconst Account := struct {\n    balance: u64;\n    owner: u32;\n};\n\n\
const deposit := fn(account: Account, amount: u64) -> Account {\n    let balance: u64 = account.balance + amount;\n    return .{ balance = balance, owner = account.owner };\n};\n\n\
const owner_of := fn(account: Account) -> u32 {\n    return account.owner;\n};\n\n\
const opened := fn(owner: u32, amount: u64) -> u32 {\n    let empty := Account.{ balance = 0, owner = owner };\n    let funded := deposit(empty, amount);\n    return owner_of(funded);\n};\n",
    "scope main;\n\nconst Meters := struct {\n    value: u32;\n};\n\nconst Seconds := struct {\n    value: u64;\n};\n\n\
const measure := fn(distance: Meters) -> u32 {\n    return distance.value;\n};\n\n\
const measure := fn(duration: Seconds) -> u64 {\n    return duration.value;\n};\n\n\
const speed := fn(distance: Meters, duration: Seconds) -> u64 {\n    let meters: u64 = u64.(measure(distance));\n    return meters / measure(duration);\n};\n\n\
const report := fn(length: u32, time: u64) -> u64 {\n    let distance := Meters.{ value = length };\n    let duration := Seconds.{ value = time };\n    return speed(distance, duration);\n};\n",
];

/// The type a changed conversion `T.(x)` names instead of its own: `b8`, no integer, so no integer converts to it,
/// R-044, and the one error stands at the conversion whose type changed.
const MUTATION_TYPE: &str = "b8";

/// The four mutations of R-309.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum MutationKind {
    Rename,
    TokenDeleted,
    ArgumentsSwapped,
    TypeChanged,
}

const MUTATION_KINDS: &[MutationKind] =
    &[MutationKind::Rename, MutationKind::TokenDeleted, MutationKind::ArgumentsSwapped, MutationKind::TypeChanged];

/// The edit R-141 names for a mutation.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Fix {
    /// A certain one, a misspelt name's and a missing `;`'s or `mut`'s.
    Certain,
    /// A suggested `;`, where the statement goes on on the same line and may lack an operator or a comma instead.
    SemicolonSuggested,
    None,
}

/// One mutated program: its source, the bytes the mutation wrote, a deletion's being empty at its offset, the fix R-141
/// names for it, and for a rename the name it misspelt.
struct Mutant {
    kind: MutationKind,
    source: String,
    mutated: std::ops::Range<usize>,
    fix: Fix,
    original_name: Option<String>,
}

/// A significant token: its kind, its byte range and its text.
struct Token {
    kind: TokenKind,
    range: std::ops::Range<usize>,
    text: String,
}

fn significant_tokens(source: &str) -> Vec<Token> {
    let tokens = lex(source.as_bytes());
    tokens
        .items(source.as_bytes())
        .filter(|item| !item.kind.is_trivia() && item.kind != TokenKind::Eof)
        .map(|item| Token {
            kind: item.kind,
            range: item.start as usize..item.end as usize,
            text: String::from_utf8_lossy(item.text).into_owned(),
        })
        .collect()
}

fn replaced(source: &str, range: std::ops::Range<usize>, text: &str) -> String {
    format!("{}{text}{}", &source[..range.start], &source[range.end..])
}

/// Every mutant of `kind` the program has, in source order.
fn mutants(source: &str, kind: MutationKind) -> Vec<Mutant> {
    let tokens = significant_tokens(source);
    let identifiers: Vec<&str> =
        tokens.iter().filter(|token| token.kind == TokenKind::Identifier).map(|token| token.text.as_str()).collect();
    let is_declaration = |index: usize| {
        let before = index.checked_sub(1).map(|before| tokens[before].kind);
        let after = tokens.get(index + 1).map(|after| after.kind);
        matches!(before, Some(TokenKind::Const | TokenKind::Let | TokenKind::Mut)) || after == Some(TokenKind::Colon)
    };
    let declared: Vec<&str> = (0..tokens.len())
        .filter(|index| tokens[*index].kind == TokenKind::Identifier && is_declaration(*index))
        .map(|index| tokens[index].text.as_str())
        .collect();
    let mut found = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        match kind {
            MutationKind::Rename
                if token.kind == TokenKind::Identifier
                    && declared.contains(&token.text.as_str())
                    && !is_declaration(index) =>
            {
                let name = &token.text;
                let misspelt = if name.len() > 3 {
                    name[..name.len() - 1].to_owned()
                } else {
                    format!("{name}{}", &name[name.len() - 1..])
                };
                if identifiers.contains(&misspelt.as_str()) || TokenKind::keyword(misspelt.as_bytes()).is_some() {
                    continue;
                }
                let start = token.range.start;
                found.push(Mutant {
                    kind,
                    source: replaced(source, token.range.clone(), &misspelt),
                    mutated: start..start + misspelt.len(),
                    fix: Fix::Certain,
                    original_name: Some(name.clone()),
                });
            }
            MutationKind::TokenDeleted => {
                let start = token.range.start;
                let goes_on = tokens.get(index + 1).is_some_and(|next| {
                    next.kind != TokenKind::BraceClose && !source[token.range.end..next.range.start].contains('\n')
                });
                let fix = match token.kind {
                    TokenKind::Semicolon if goes_on => Fix::SemicolonSuggested,
                    TokenKind::Semicolon | TokenKind::Mut => Fix::Certain,
                    _ => Fix::None,
                };
                found.push(Mutant {
                    kind,
                    source: replaced(source, token.range.clone(), ""),
                    mutated: start..start,
                    fix,
                    original_name: None,
                });
            }
            MutationKind::ArgumentsSwapped if token.kind == TokenKind::Identifier => {
                let shape: Vec<TokenKind> = tokens[index..].iter().take(6).map(|token| token.kind).collect();
                let call = [
                    TokenKind::Identifier,
                    TokenKind::ParenOpen,
                    TokenKind::Identifier,
                    TokenKind::Comma,
                    TokenKind::Identifier,
                    TokenKind::ParenClose,
                ];
                let (first, second) = (&tokens.get(index + 2), &tokens.get(index + 4));
                if shape != call {
                    continue;
                }
                let (Some(first), Some(second)) = (first, second) else { continue };
                if first.text == second.text {
                    continue;
                }
                let swapped = replaced(source, second.range.clone(), &first.text);
                let swapped = replaced(&swapped, first.range.clone(), &second.text);
                found.push(Mutant {
                    kind,
                    source: swapped,
                    mutated: first.range.start..second.range.end,
                    fix: Fix::None,
                    original_name: None,
                });
            }
            MutationKind::TypeChanged if token.kind == TokenKind::Identifier && token.text != MUTATION_TYPE => {
                let conversion = tokens.get(index + 1).map(|dot| dot.kind) == Some(TokenKind::Dot)
                    && tokens.get(index + 2).map(|open| open.kind) == Some(TokenKind::ParenOpen);
                if !conversion {
                    continue;
                }
                let start = token.range.start;
                found.push(Mutant {
                    kind,
                    source: replaced(source, token.range.clone(), MUTATION_TYPE),
                    mutated: start..start + MUTATION_TYPE.len(),
                    fix: Fix::None,
                    original_name: None,
                });
            }
            _ => {}
        }
    }
    found
}

/// A simulated platform holding the checkout's `std/` at `STD_PATH`, under `NYA_LIB`.
fn platform_with_std() -> Platform {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let environment = SimulatedEnvironment::new(Vec::new(), vec![("NYA_LIB".to_owned(), LIBRARY_PATH.to_owned())], 1);
    let platform = Platform { environment: Arc::new(environment), ..platform };
    std_write(platform.files.as_ref(), Path::new(STD_PATH));
    platform
}

/// `nya check -format json` over `source`: the exit code and the diagnostic events.
fn checked(platform: &Platform, source: &str) -> (u8, Vec<Value>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    platform.files.write(Path::new(MUTATION_SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
    let arguments = ["check", MUTATION_SOURCE_PATH, "-format", "json"].map(str::to_owned);
    let code = cli::run(&arguments, &platform);
    let diagnostics = String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|event| event["event"] == "diagnostic")
        .collect();
    (code, diagnostics)
}

/// `source` with every `certain` edit of `diagnostic` applied, last first; `None` when it has none.
fn certain_fix(source: &str, diagnostic: &Value) -> Option<String> {
    let mut edits: Vec<(usize, usize, &str)> = diagnostic["edits"]
        .as_array()?
        .iter()
        .filter(|edit| edit["applicability"] == "certain")
        .filter_map(|edit| {
            let start = edit["span"]["byte_start"].as_u64()? as usize;
            let end = edit["span"]["byte_end"].as_u64()? as usize;
            Some((start, end, edit["text"].as_str()?))
        })
        .collect();
    if edits.is_empty() {
        return None;
    }
    edits.sort_by_key(|edit| std::cmp::Reverse(edit.0));
    let mut fixed = source.to_owned();
    for (start, end, text) in edits {
        if end > fixed.len() || start > end {
            return None;
        }
        fixed = replaced(&fixed, start..end, text);
    }
    Some(fixed)
}

/// Whether the diagnostic suggests the missing `;`, R-309.
fn semicolon_suggested(diagnostic: &Value) -> bool {
    let suggests = |edit: &Value| edit["applicability"] == "suggested" && edit["text"] == ";";
    diagnostic["edits"].as_array().is_some_and(|edits| edits.iter().any(suggests))
}

/// Whether the mutant passes R-309: one diagnostic, its primary span over the mutated bytes, and its certain fix, which
/// a mutant R-141 names one for must have, restoring a program that checks; one whose `;` R-141 only suggests carries
/// that edit.
fn mutant_passes(platform: &Platform, mutant: &Mutant) -> bool {
    let (_, diagnostics) = checked(platform, &mutant.source);
    let [diagnostic] = diagnostics.as_slice() else { return false };
    let primary = diagnostic["spans"].as_array().and_then(|spans| spans.iter().find(|span| span["primary"] == true));
    let Some(primary) = primary else { return false };
    let (Some(start), Some(end)) = (primary["byte_start"].as_u64(), primary["byte_end"].as_u64()) else { return false };
    let (start, end) = (start as usize, end as usize);
    let overlaps = if mutant.mutated.is_empty() {
        start <= mutant.mutated.start && mutant.mutated.start <= end
    } else {
        start < mutant.mutated.end && mutant.mutated.start < end
    };
    if !overlaps {
        return false;
    }
    if mutant.fix == Fix::SemicolonSuggested {
        return semicolon_suggested(diagnostic);
    }
    match certain_fix(&mutant.source, diagnostic) {
        Some(fixed) => checked(platform, &fixed) == (0, Vec::new()),
        None => mutant.fix == Fix::None,
    }
}

/// Whether a rename's diagnostic names the original among its candidates, R-140.
fn rename_candidate_held(platform: &Platform, mutant: &Mutant) -> bool {
    let (_, diagnostics) = checked(platform, &mutant.source);
    let Some(original) = &mutant.original_name else { return false };
    diagnostics.iter().any(|diagnostic| {
        let notes = diagnostic["notes"].to_string();
        let edits = diagnostic["edits"].to_string();
        notes.contains(&format!("`{original}`")) || edits.contains(&format!("\"text\":\"{original}\""))
    })
}

/// Case `seed` of the suite, drawn from its own stream so `NYA_SEED` replays it alone: a corpus program, a mutation
/// kind it has a mutant of, and one of those mutants.
fn mutant_draw(seed: Seed) -> Mutant {
    let mut random = Random::from_seed(seed);
    let program = MUTATION_CORPUS[random.below(MUTATION_CORPUS.len() as u64) as usize];
    loop {
        let mut drawn = mutants(program, MUTATION_KINDS[random.below(MUTATION_KINDS.len() as u64) as usize]);
        if !drawn.is_empty() {
            return drawn.swap_remove(random.below(drawn.len() as u64) as usize);
        }
    }
}

/// A rate row of `[diagnostics]` in `benches/budgets.toml`.
fn diagnostics_budget(budgets: &toml::Table, row: &str) -> f64 {
    budgets
        .get("diagnostics")
        .and_then(|diagnostics| diagnostics.get(row))
        .and_then(toml::Value::as_float)
        .unwrap_or_else(|| panic!("budgets.toml has [diagnostics] {row}, R-309"))
}

#[test]
fn r309_one_mutation_suite_meets_its_budgeted_pass_rate() {
    let budgets: toml::Table = RealFileSystem::new()
        .read(Path::new(BUDGETS_PATH))
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .and_then(|text| text.parse().ok())
        .expect("benches/budgets.toml parses");
    let rate_budget = diagnostics_budget(&budgets, "one_mutation_pass_rate");
    let candidate_recorded = diagnostics_budget(&budgets, "rename_candidate_rate");
    let platform = platform_with_std();
    for program in MUTATION_CORPUS {
        assert_eq!(checked(&platform, program), (0, Vec::new()), "the corpus program checks:\n{program}");
    }
    let test = SeededTest::new("diagnostics", "r309_one_mutation_suite_meets_its_budgeted_pass_rate", MUTATION_SEEDS);
    let real = Platform::real();
    let seeds = seeds_pick(&test, real.environment.as_ref());
    if let [seed] = seeds.as_slice()
        && real.environment.variable("NYA_SEED").is_some()
    {
        let mutant = mutant_draw(*seed);
        let (code, diagnostics) = checked(&platform, &mutant.source);
        assert!(
            mutant_passes(&platform, &mutant),
            "case {} fails R-309: a {:?} at {:?} exits {code} with {diagnostics:?}\n{}",
            seed.0,
            mutant.kind,
            mutant.mutated,
            mutant.source
        );
        return;
    }
    let (mut passed, mut renames, mut candidates_held) = (0u64, 0u64, 0u64);
    let mut kinds_seen = Vec::new();
    let mut failing = Vec::new();
    for seed in &seeds {
        let mutant = mutant_draw(*seed);
        if !kinds_seen.contains(&mutant.kind) {
            kinds_seen.push(mutant.kind);
        }
        if mutant_passes(&platform, &mutant) {
            passed += 1;
        } else if failing.len() < FAILING_CASES_SHOWN {
            failing.push(seed.0);
        }
        if mutant.kind == MutationKind::Rename {
            renames += 1;
            candidates_held += u64::from(rename_candidate_held(&platform, &mutant));
        }
    }
    assert_eq!(kinds_seen.len(), MUTATION_KINDS.len(), "every mutation kind was drawn: {kinds_seen:?}");
    let rate = passed as f64 / seeds.len() as f64;
    let candidate_rate = candidates_held as f64 / renames.max(1) as f64;
    real.console.output_write(
        format!(
            "ci: rate diagnostics one_mutation_pass_rate {rate:.4} budget {rate_budget}\n\
             ci: rate diagnostics rename_candidate_rate {candidate_rate:.4} recorded {candidate_recorded}\n"
        )
        .as_bytes(),
    );
    assert!(
        rate >= rate_budget,
        "the one-mutation pass rate {rate:.4} is under its budget {rate_budget}; failing cases, each replayed by \
         NYA_SEED=<n> cargo test --test diagnostics {}: {failing:?}",
        test.name
    );
}
