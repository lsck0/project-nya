//! `tests/syntax/exposition.nl`, every legal form of the language, and the files beside it, R-004: each declaration is
//! read alone and is refused exactly as far as the mark above it says, so a form that lands and one that breaks both
//! fail a test here.

use std::collections::BTreeSet;
use std::fmt::Write;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use frontend::diagnostic::FileId;
use frontend::format::format;
use frontend::syntax::{NodeIndex, NodeKind, SyntaxTree, TokenIndex, TokenKind, Tokens, lex, parse};
use fuzz::grammar::{Agreement, parse_compare};
use harness::sim::{FileSystem, Platform, RealFileSystem, Seed, SimulatedConsole};

use crate::check::platform_with_std;

const DIRECTORY: &str = "tests/syntax";
const MARKED_FILES: [&str; 3] = ["exposition.nl", "scope_line.nl", "interface.ni"];
const PHASES: [&str; 15] =
    ["P0", "P1a", "P1b", "P2", "P3", "P4", "P5", "P6", "P7", "P8", "P9", "P10", "P11", "P12", "P13"];

/// How far the compiler takes a declaration today, as the mark above it says.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Standing {
    Checked,
    NotChecked,
    NotParsed,
}

/// A declaration of a file with the comments above it but its mark, the lines it stands on and
/// the phase of its mark, empty without one. `phase_named` is the phase of the first form that the checker stops at,
/// which a mark states where the declaration holds forms of several, `// not checked yet: P6, P3 first`.
struct Declared {
    line_first: usize,
    line_count: usize,
    standing: Standing,
    phase: String,
    phase_named: String,
    text: String,
}

/// The names that the first declaration of `source` gives: its own, the last of a path behind its `.`, or each of its
/// pattern.
fn names_given(source: &str, stem: &str) -> BTreeSet<String> {
    let tree = parse(source.as_bytes(), FileId(0), stem);
    let declarations = (0..tree.count()).map(NodeIndex).filter(|&node| tree.kind(node) == NodeKind::Declaration);
    let name = declarations.min_by_key(|&node| tree.main_token(node).0).and_then(|node| tree.slot(node, 0));
    let Some(name) = name else { return BTreeSet::new() };
    let is_path = tree.kind(name) == NodeKind::Member;
    let first = if is_path { tree.last_token(name) } else { tree.main_token(name) };
    names_held(&tree.tokens, source, first.0..tree.last_token(name).0 + 1)
}

/// The names among `held`, a padded one joined and a member with the `.` before it.
fn names_held(tokens: &Tokens, source: &str, held: Range<u32>) -> BTreeSet<String> {
    let names = held.map(TokenIndex).filter(|&token| tokens.kind(token) == TokenKind::Identifier);
    let texts = names.map(|token| {
        let is_member = token.0 > 0 && tokens.kind(TokenIndex(token.0 - 1)) == TokenKind::Dot;
        let name = String::from_utf8_lossy(tokens.text(token, source.as_bytes()));
        format!("{}{name}", if is_member { "." } else { "" })
    });
    texts.filter(|name| name != "_").collect()
}

/// A file of `DIRECTORY` as its first lines, up to the marks of the scope line, and its declarations.
struct Exposition {
    name: &'static str,
    head: String,
    declared: Vec<Declared>,
}

impl Exposition {
    fn read(name: &'static str) -> Self {
        Self::split(name, &file_read(name))
    }

    /// Splits the file by its lines, since the parser cannot read every declaration: one ends at the first line that is
    /// not indented and ends in a `;`.
    fn split(name: &'static str, source: &str) -> Self {
        let scope_line = source.find("\nscope ").expect("the file has a scope line");
        let head_end = source[scope_line..].find("\n\n").expect("a blank line follows the scope line") + scope_line + 2;
        let head = source[..head_end].to_owned();
        let mut declared = Vec::new();
        let mut open: Option<Declared> = None;
        for (index, line) in source.lines().enumerate().skip(head.lines().count()) {
            if line.is_empty() && open.is_none() {
                continue;
            }
            let current = open.get_or_insert_with(|| Declared {
                line_first: index,
                line_count: 0,
                standing: Standing::Checked,
                phase: String::new(),
                phase_named: String::new(),
                text: String::new(),
            });
            current.line_count += 1;
            if let Some(phase) = line.strip_prefix("// not yet: ") {
                current.standing = Standing::NotParsed;
                current.phase = phase.to_owned();
            } else if let Some(phase) = line.strip_prefix("// not checked yet: ") {
                current.standing = Standing::NotChecked;
                let phases = phase.strip_suffix(" first").and_then(|phases| phases.split_once(", "));
                let (phase, phase_named) = phases.unwrap_or((phase, phase));
                (current.phase, current.phase_named) = (phase.to_owned(), phase_named.to_owned());
            } else {
                current.text.push_str(line);
                current.text.push('\n');
            }
            if !line.starts_with([' ', '/']) && line.ends_with(';') {
                declared.extend(open.take());
            }
        }
        assert!(open.is_none(), "{name} ends with a declaration");
        Self { name, head, declared }
    }

    fn stem(&self) -> &str {
        self.name.split('.').next().unwrap_or_default()
    }

    /// The file with this declaration alone.
    fn alone(&self, declared: &Declared) -> String {
        format!("{}{}", self.head, declared.text)
    }

    /// The file with every declaration without a mark, those at `also` beside them, each on its own lines.
    fn checked_with(&self, also: &BTreeSet<usize>) -> String {
        let mut source = self.head.clone();
        let mut lines = source.lines().count();
        for (index, declared) in self.declared.iter().enumerate() {
            if declared.standing != Standing::Checked && !also.contains(&index) {
                continue;
            }
            let text_lines = declared.text.lines().count();
            let line = declared.line_first + declared.line_count - text_lines;
            source.push_str(&"\n".repeat(line - lines));
            source.push_str(&declared.text);
            lines = line + text_lines;
        }
        source
    }

    /// The declaration at `index` with those under a mark that it needs, by the names it holds and they give.
    fn needed(&self, index: usize) -> BTreeSet<usize> {
        let mut needed = BTreeSet::from([index]);
        let mut open = vec![index];
        while let Some(needing) = open.pop() {
            let text = &self.declared[needing].text;
            let tokens = lex(text.as_bytes());
            let held = names_held(&tokens, text, 0..tokens.count());
            for (other, declared) in self.declared.iter().enumerate() {
                let is_marked = declared.standing == Standing::NotChecked;
                let is_needed = is_marked && !names_given(&self.alone(declared), self.stem()).is_disjoint(&held);
                if is_needed && needed.insert(other) {
                    open.push(other);
                }
            }
        }
        needed
    }
}

fn file_read(name: &str) -> String {
    checkout_read(&Path::new(DIRECTORY).join(name))
}

fn checkout_read(path: &Path) -> String {
    let bytes = RealFileSystem::new().read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    String::from_utf8(bytes).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// What a command said and its exit code.
struct Told {
    code: u8,
    text: String,
}

/// `nya <command>` over `source` as the project's file `name`.
fn command_run(platform: &Platform, command: &str, file: (&str, &str)) -> Told {
    let (name, source) = file;
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    let path = format!("/project/{name}");
    platform.files.write(Path::new(&path), source.as_bytes()).expect("the simulated file system writes");
    let code = cli::run(&[command, &path, "-format", "short"].map(str::to_owned), &platform);
    let text = [console.output(), console.error()].concat();
    Told { code, text: String::from_utf8_lossy(&text).into_owned() }
}

fn errors_of(tree: &SyntaxTree) -> Vec<&str> {
    tree.diagnostics.iter().map(|diagnostic| diagnostic.message.as_str()).collect()
}

/// Why `source`, a legal program, is not read by the parser or not left alone by the formatter.
fn as_written_check(source: &str, stem: &str) -> Result<SyntaxTree, String> {
    let tree = parse(source.as_bytes(), FileId(0), stem);
    if !tree.diagnostics.is_empty() {
        return Err(format!("the parser refuses it: {:?}", errors_of(&tree)));
    }
    let formatted = format(source.as_bytes(), FileId(0), stem).map_err(|refusal| refusal.to_string())?;
    if formatted != source.as_bytes() {
        return Err(format!("`nya format` writes\n{}", String::from_utf8_lossy(&formatted)));
    }
    Ok(tree)
}

/// Why the two parsers do not both read the declaration as its mark says, or the formatter changes it.
fn parsers_check(file: &Exposition, declared: &Declared) -> Result<(), String> {
    let source = file.alone(declared);
    let is_parsed = declared.standing != Standing::NotParsed;
    if is_parsed {
        as_written_check(&source, file.stem())?;
    } else if parse(source.as_bytes(), FileId(0), file.stem()).diagnostics.is_empty() {
        return Err(format!("it parses, though its mark says not before {}", declared.phase));
    }
    // The comparison reads a file called `main`.
    let named_main = source.replacen(&format!("scope {}", file.stem()), "scope main", 1);
    let agreement = parse_compare(named_main.as_bytes())?;
    let expected = if is_parsed { Agreement::Accepted } else { Agreement::Refused };
    if agreement != expected {
        return Err(format!("the grammar of R-007 gives {agreement:?}, where {expected:?} is due"));
    }
    Ok(())
}

/// Fails with each declaration that `check` finds something wrong with, by its file and line.
fn each_declared_assert<Check>(check: Check)
where
    Check: Fn(&Exposition, usize) -> Result<(), String>,
{
    let mut wrong = String::new();
    for name in MARKED_FILES {
        let file = Exposition::read(name);
        for index in 0..file.declared.len() {
            if let Err(problem) = check(&file, index) {
                let line = file.declared[index].line_first + 1;
                writeln!(wrong, "{DIRECTORY}/{name}:{line}: {problem}").expect("a string takes text");
            }
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

#[test]
fn r004_each_form_of_the_exposition_parses_and_formats_as_its_mark_says() {
    each_declared_assert(|file, index| parsers_check(file, &file.declared[index]));
}

#[test]
fn r004_the_exposition_checks_clean_without_its_marked_forms_and_each_of_them_is_refused() {
    let platform = platform_with_std(Seed(0));
    for name in MARKED_FILES {
        let file = Exposition::read(name);
        let told = command_run(&platform, "check", (name, &file.checked_with(&BTreeSet::new())));
        assert_eq!((told.code, told.text.as_str()), (0, ""), "{name} without the declarations under a mark");
    }
    each_declared_assert(|file, index| {
        let declared = &file.declared[index];
        if declared.standing != Standing::NotChecked {
            return Ok(());
        }
        let told = command_run(&platform, "check", (file.name, &file.checked_with(&file.needed(index))));
        mark_compare(file, declared, &told)
    });
}

/// Why the mark of a declaration is wrong by what `nya check` said of it: it checks, or a form in it waits for another
/// phase than the mark names. What a declaration beside it or a mistake stops says nothing of its phase.
fn mark_compare(file: &Exposition, declared: &Declared, told: &Told) -> Result<(), String> {
    if told.code == 0 {
        return Err(format!("it checks, though its mark says not before {}", declared.phase));
    }
    let Some((_, waiting)) = told.text.split_once("not supported yet: ") else { return Ok(()) };
    let named = waiting.split(',').next().unwrap_or_default().trim();
    let place = waiting.rsplit_once(&format!("/{}:", file.name)).map(|(_, place)| place);
    let line = place.and_then(|place| place.split(':').next()?.parse::<usize>().ok());
    let lines = declared.line_first + 1..=declared.line_first + declared.line_count;
    if line.is_some_and(|line| !lines.contains(&line)) || named == declared.phase_named {
        return Ok(());
    }
    Err(format!("its mark says {}, and the checker names {named}: {}", declared.phase_named, told.text.trim()))
}

/// The start of a declaration of the file that waits for P3.
const HALVES: &str = "const vector_literals := fn() {";

/// A mark that is wrong is seen: one above a declaration that checks, and one that names another phase than the checker.
#[test]
fn r004_a_wrong_mark_of_the_exposition_is_refused() {
    let platform = platform_with_std(Seed(0));
    let compared = |declaration: &str, standing: &str| {
        let mark = format!("// not checked yet: {standing}\n{declaration}");
        let unmarked =
            file_read("exposition.nl").replace(&format!("// not checked yet: P3\n{declaration}"), declaration);
        let source = unmarked.replacen(declaration, &mark, 1);
        let file = Exposition::split("exposition.nl", &source);
        let is_planted = |declared: &Declared| declared.text.contains(declaration);
        let index = file.declared.iter().position(is_planted).expect("the file holds the declaration");
        let told = command_run(&platform, "check", (file.name, &file.checked_with(&file.needed(index))));
        mark_compare(&file, &file.declared[index], &told)
    };
    let checks = compared("const BOOLEAN_TRUE := true;", "P5").expect_err("the declaration checks");
    assert_eq!(checks, "it checks, though its mark says not before P5");
    let expected = "its mark says P5, and the checker names P3";
    for standing in ["P5", "P6, P5 first"] {
        let other = compared(HALVES, standing).expect_err("an `f16` is P3's");
        assert!(other.starts_with(expected), "{other}");
    }
    assert_eq!(compared(HALVES, "P6, P3 first"), Ok(()));
}

#[test]
fn r004_no_mark_of_the_exposition_names_a_finished_phase() {
    let state = checkout_read(Path::new("docs/TODO.md"));
    let phase = state.lines().find_map(|line| line.strip_prefix("phase: ")).expect("its header names the phase");
    let position = |phase: &str| PHASES.iter().position(|known| *known == phase);
    let current = position(phase).expect("the header names a phase of the plan");
    each_declared_assert(|file, index| {
        let declared = &file.declared[index];
        if declared.standing == Standing::Checked || position(&declared.phase).is_some_and(|marked| marked >= current) {
            return Ok(());
        }
        Err(format!("`{}` is no phase from {phase} on", declared.phase))
    });
}

#[test]
fn r004_the_exposition_shows_every_kind_of_node_and_every_word_and_symbol() {
    let mut nodes = BTreeSet::from([NodeKind::Error.name()]);
    let mut tokens = BTreeSet::new();
    let mut shown = BTreeSet::new();
    for name in MARKED_FILES {
        let file = Exposition::read(name);
        for declared in file.declared.iter().filter(|declared| declared.standing != Standing::NotParsed) {
            let source = file.alone(declared);
            let tree = parse(source.as_bytes(), FileId(0), file.stem());
            nodes.extend(tree.kinds.iter().map(|kind| kind.name()));
            tokens.extend((0..tree.tokens.count()).map(|token| tree.tokens.kind(TokenIndex(token)).name()));
            shown.extend((0..tree.count()).filter_map(|node| variant_shown(&tree, NodeIndex(node))));
            let is_padded =
                |token| tree.tokens.written(token, source.as_bytes()) != tree.tokens.text(token, source.as_bytes());
            shown.extend((0..tree.tokens.count()).any(|token| is_padded(TokenIndex(token))).then_some("a padded name"));
        }
    }
    let nodes_missing: Vec<&str> =
        NodeKind::ALL.iter().map(|kind| kind.name()).filter(|name| !nodes.contains(name)).collect();
    let legal = TokenKind::ALL.iter().filter(|kind| !kind.is_error());
    let tokens_missing: Vec<&str> = legal.map(|kind| kind.name()).filter(|name| !tokens.contains(name)).collect();
    assert_eq!((nodes_missing, tokens_missing), (Vec::new(), Vec::new()), "no file of {DIRECTORY} shows these kinds");
    let variants = ["a padded name", "a scope line with parameters", "the short `case`", "the short `if`"];
    assert_eq!(Vec::from_iter(shown), variants);
}

/// The form with a kind of its own part that a node shows, where its kind alone does not tell.
fn variant_shown(tree: &SyntaxTree, node: NodeIndex) -> Option<&'static str> {
    let kind = tree.kind(node);
    if kind == NodeKind::ScopeLine && tree.slot(node, 1).is_some() {
        return Some("a scope line with parameters");
    }
    let has_short_body = tree.children(node).any(|child| tree.is_short_body(child));
    let short_form = match kind == NodeKind::Case {
        true => "the short `case`",
        false => "the short `if`",
    };
    (has_short_body && matches!(kind, NodeKind::Case | NodeKind::Form)).then_some(short_form)
}

#[test]
fn r102_format_rewrites_each_other_legal_spelling_to_the_one_form() {
    let formatted = format(file_read("spellings.nl").as_bytes(), FileId(0), "spellings").expect("the file formats");
    let expected = file_read("spellings.formatted");
    assert_eq!(String::from_utf8_lossy(&formatted), expected);
    as_written_check(&expected, "spellings").expect("the one form stays");
    for name in ["spellings.nl", "spellings.formatted"] {
        let source = file_read(name);
        let told = command_run(&platform_with_std(Seed(0)), "check", ("spellings.nl", &source));
        assert_eq!((told.code, told.text.as_str()), (0, ""), "{name}");
        let named_main = source.replacen("scope spellings", "scope main", 1);
        assert_eq!(parse_compare(named_main.as_bytes()), Ok(Agreement::Accepted), "{name}");
    }
}

/// `.nc` and `.ns` files hold nya's own syntax. No command reads one before P8, which then has to be tested here.
#[test]
fn r004_configuration_and_serialization_files_hold_the_syntax_of_the_language() {
    // Its helpers are a `let` where a scope has `const` alone, R-410.
    let configuration = format!("scope main;\n\n{}", file_read("configuration.nc")).replace("\nlet ", "\nconst ");
    as_written_check(&configuration, "main").expect("a configuration is nya source below its scope line");
    assert_eq!(parse_compare(configuration.as_bytes()), Ok(Agreement::Accepted));
    let serialization = file_read("serialization.ns");
    let (_, value) = serialization.split_once('\n').expect("the first line is the header");
    // A redacted value is the one word that nya itself lacks.
    let value = value.trim_end().replace("<redacted>", "\"redacted\"");
    let constant = format!("scope main;\n\nconst value := Value{value};\n");
    assert_eq!(errors_of(&parse(constant.as_bytes(), FileId(0), "main")), Vec::<&str>::new());
    assert_eq!(parse_compare(constant.as_bytes()), Ok(Agreement::Accepted));
    let platform = platform_with_std(Seed(0));
    for name in ["configuration.nc", "serialization.ns"] {
        let told = command_run(&platform, "format", (name, &file_read(name)));
        assert_eq!(told.code, 2, "{name}: {}", told.text);
    }
}
