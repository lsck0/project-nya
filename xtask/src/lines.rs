//! `cargo xtask lines`: each component's code lines against its budget, COMPILER_SPEC, Line budgets. A line is code
//! when it holds a character outside comments and whitespace, as `tokei` counts; a Rust item compiled only under
//! `cfg(test)` does not count.
//!
//! `lines_run` runs these steps:
//!
//! 1. `commit_sources_read` reads the parent commit's sources, so that a changed count is reported.
//! 2. `components_parse` reads the `[component.<name>]` rows of `benches/budgets.toml`: a budget and the paths it
//!    covers.
//! 3. `tree_sources_read` reads the working tree's sources.
//! 4. `component_lines_count` counts each component, the parent's too: `rust_sources_parse` parses the Rust files,
//!    `test_only_modules_find` finds the files only tests load, `component_holding_path` names a file's component, and
//!    `code_lines_count` counts its lines, which `lines_with_code` reads token by token.
//! 5. `lines_report` prints the counts and fails each one over its budget.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::io::{Read as _, Write as _};
use std::path::Path;
use std::process::Stdio;

use syn::visit::Visit;

use crate::change::{Change, git, git_command};
use crate::{BUDGETS_PATH, Failures, arguments_end, stdout_write};

const STEP: &str = "lines";

/// A tree Line budgets counts, with the languages counted there.
struct CountedRoot {
    path: &'static str,
    languages: &'static [Language],
}

const COUNTED_ROOTS: &[CountedRoot] = &[
    CountedRoot { path: "crates", languages: &[Language::Rust, Language::C] },
    CountedRoot { path: "editors/nvim", languages: &[Language::Lua, Language::Query] },
];
/// Inside a counted tree yet outside the budget.
const EXCLUDED_ROOTS: &[&str] = &["editors/nvim/test"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Language {
    Rust,
    /// C and C++, sources and headers.
    C,
    Lua,
    /// Tree-sitter queries.
    Query,
}

/// A counted source file, its path relative to the root with `/` between names.
struct Source {
    path: String,
    text: String,
}

// --------------------------------------------------------------------------------------------------------- the command

/// `lines [--parent <sha|none>]` counts each component's code lines, fails each one past its budget and reports each
/// change against the parent.
pub fn lines_run(arguments: &[String]) -> Result<(), Failures> {
    let arguments = Change::from_arguments(STEP, arguments, Path::new("."))?;
    arguments_end(STEP, &arguments.rest)?;
    let parent = arguments.change.parent.as_deref().map(commit_sources_read).transpose();
    let parent_sources = parent.as_ref().ok().and_then(Option::as_deref);
    let mut failures = Failures::default();
    let report = lines_check(Path::new("."), parent_sources, &mut failures);
    if let Err(parent_failures) = parent {
        failures.lines.extend(parent_failures.lines);
    }
    stdout_write("xtask", &report)?;
    failures.into_result()
}

/// The report of the tree at `root` against its `benches/budgets.toml`, the counts compared with `parent`'s.
fn lines_check(root: &Path, parent: Option<&[Source]>, failures: &mut Failures) -> String {
    let components = fs::read_to_string(root.join(BUDGETS_PATH))
        .map_err(|error| Failures::one(STEP, BUDGETS_PATH, error))
        .and_then(|text| components_parse(&text));
    let components = match components {
        Ok(components) => components,
        Err(components_failures) => {
            failures.lines.extend(components_failures.lines);
            return String::new();
        }
    };
    let sources = tree_sources_read(root, failures);
    lines_report(&components, &sources, parent, failures)
}

/// The report of `cargo xtask lines`: a line per component, and a `ci: lines` line for each component whose count
/// differs from `parent`'s; with a failure for each component past its budget.
fn lines_report(
    components: &[Component],
    sources: &[Source],
    parent: Option<&[Source]>,
    failures: &mut Failures,
) -> String {
    let counts = component_lines_count(components, sources, failures);
    // What fails to count on the parent is the parent's gate's to report.
    let parent_counts = parent.map(|parent| component_lines_count(components, parent, &mut Failures::default()));
    let mut report = String::new();
    for (index, component) in components.iter().enumerate() {
        let name = &component.name;
        let budget = component.budget;
        let count = counts[index];
        // Writing to a String cannot fail.
        let _ = writeln!(report, "lines {name} {count} of {budget}");
        if let Some(parent_counts) = &parent_counts
            && parent_counts[index] != count
        {
            let _ = writeln!(report, "ci: lines {name} {} to {count} of {budget}", parent_counts[index]);
        }
        if count > budget {
            failures.push(STEP, name, format!("{count} over {budget}"));
        }
    }
    report
}

/// Each component's code lines over `sources`, with a failure for each source that does not parse or belongs to no
/// one component.
fn component_lines_count(components: &[Component], sources: &[Source], failures: &mut Failures) -> Vec<usize> {
    let parsed = rust_sources_parse(sources, failures);
    let test_modules = test_only_modules_find(sources, &parsed);
    let mut counts = vec![0; components.len()];
    for (index, source) in sources.iter().enumerate() {
        let Some(language) = counted_language(&source.path) else { continue };
        let items = parsed[index].as_ref().map(|source| &source.items);
        // It has failed already.
        let is_unparsed = language == Language::Rust && items.is_none();
        // A test-only module or file counts nowhere and needs no component.
        let is_test_only = items.is_some_and(|items| items.test_only_file || test_modules.contains(&index));
        if is_unparsed || is_test_only {
            continue;
        }
        match component_holding_path(components, &source.path) {
            Ok(component) => {
                let test_lines = items.map_or(&[][..], |items| &items.test_lines);
                counts[component] += code_lines_count(language, &source.text, test_lines);
            }
            Err(message) => failures.push(STEP, &source.path, message),
        }
    }
    counts
}

// ---------------------------------------------------------------------------------------------------------- components

/// One `[component.<name>]` row: its budget and the globs of the paths it holds, `**` any number of directories and
/// `*` any part of one name.
struct Component {
    name: String,
    budget: usize,
    paths: Vec<String>,
}

/// The `[component.<name>]` rows of `text`, in the order the file writes them.
fn components_parse(text: &str) -> Result<Vec<Component>, Failures> {
    let table = crate::toml_parse(BUDGETS_PATH, text)?;
    let Some(rows) = table.get("component").and_then(toml::Value::as_table).filter(|rows| !rows.is_empty()) else {
        return Err(Failures::one(STEP, BUDGETS_PATH, "has no [component.<name>] rows"));
    };
    let mut failures = Failures::default();
    let mut components = Vec::new();
    for (name, row) in rows {
        let Some(component) = component_parse(name, row) else {
            failures.push(STEP, format!("component.{name}"), "needs lines, a count, and paths, a list of globs");
            continue;
        };
        for path in component.paths.iter().filter(|path| !glob_is_counted(path)) {
            let message = format!("path {path} is outside what Line budgets counts");
            failures.push(STEP, format!("component.{name}"), message);
        }
        components.push(component);
    }
    // The order decides which row takes a crate's unnamed `build.rs` and `src/lib.rs`, so each row needs a header line
    // to be found at.
    for Component { name, .. } in &components {
        if component_header_line(text, name).is_none() {
            let message = format!("needs its own [component.{name}] header, not a dotted or quoted key");
            failures.push(STEP, format!("component.{name}"), message);
        }
    }
    failures.into_result()?;
    components.sort_by_cached_key(|component| component_header_line(text, &component.name));
    Ok(components)
}

fn component_parse(name: &str, row: &toml::Value) -> Option<Component> {
    let budget = usize::try_from(row.get("lines")?.as_integer()?).ok()?;
    let mut paths = Vec::new();
    for path in row.get("paths")?.as_array()? {
        paths.push(path.as_str()?.to_owned());
    }
    Some(Component { name: name.to_owned(), budget, paths })
}

/// The line of `text` a component's header stands at; one written in a comment or a value is no header.
fn component_header_line(text: &str, name: &str) -> Option<usize> {
    let header = format!("[component.{name}]");
    text.lines().position(|line| crate::table_header_is(line) && line.trim_start().starts_with(&header))
}

/// Whether a glob names paths under a counted tree and outside the excluded ones.
fn glob_is_counted(glob: &str) -> bool {
    COUNTED_ROOTS.iter().any(|root| path_is_under(glob, root.path)) && !path_is_excluded(glob)
}

/// The component holding `path`: the one row that names it whole, else the one whose globs match it, or, for a crate's
/// `build.rs` or crate root `src/lib.rs` that no row names, the first row naming a path of its crate.
fn component_holding_path(components: &[Component], path: &str) -> Result<usize, String> {
    let names_path = |component: &Component| component.paths.iter().any(|named| named == path);
    let mut naming = (0..components.len()).filter(|index| names_path(&components[*index]));
    if let (Some(index), None) = (naming.next(), naming.next()) {
        return Ok(index);
    }
    let holds_path = |component: &Component| component.paths.iter().any(|glob| glob_matches(glob, path));
    let matching: Vec<usize> = (0..components.len()).filter(|index| holds_path(&components[*index])).collect();
    match matching.as_slice() {
        [index] => Ok(*index),
        [first, second, ..] => {
            Err(format!("is in components {} and {}", components[*first].name, components[*second].name))
        }
        [] => component_of_crate(components, path).ok_or_else(|| "belongs to no component".to_owned()),
    }
}

pub fn glob_matches(glob: &str, path: &str) -> bool {
    fn segments_match(glob: &[&str], path: &[&str]) -> bool {
        match glob.split_first() {
            None => path.is_empty(),
            Some((&"**", glob_rest)) => (0..=path.len()).any(|skipped| segments_match(glob_rest, &path[skipped..])),
            Some((segment_glob, glob_rest)) => path.split_first().is_some_and(|(segment, path_rest)| {
                name_matches(segment_glob.as_bytes(), segment.as_bytes()) && segments_match(glob_rest, path_rest)
            }),
        }
    }
    fn name_matches(glob: &[u8], name: &[u8]) -> bool {
        match glob.split_first() {
            None => name.is_empty(),
            Some((b'*', glob_rest)) => (0..=name.len()).any(|skipped| name_matches(glob_rest, &name[skipped..])),
            Some((byte, glob_rest)) => {
                name.split_first().is_some_and(|(first, name_rest)| first == byte && name_matches(glob_rest, name_rest))
            }
        }
    }
    segments_match(&glob.split('/').collect::<Vec<_>>(), &path.split('/').collect::<Vec<_>>())
}

/// The first row naming a path of the crate whose `build.rs` or `src/lib.rs` is `path`.
fn component_of_crate(components: &[Component], path: &str) -> Option<usize> {
    let (crate_name, file) = path.strip_prefix("crates/")?.split_once('/')?;
    if !matches!(file, "build.rs" | "src/lib.rs") {
        return None;
    }
    let crate_root = format!("crates/{crate_name}/");
    components.iter().position(|component| component.paths.iter().any(|glob| glob.starts_with(&crate_root)))
}

// ----------------------------------------------------------------------------------------------------- counted sources

/// The language `path` is counted in, `None` for a path Line budgets does not count.
fn counted_language(path: &str) -> Option<Language> {
    let (_, extension) = path.rsplit_once('.')?;
    let language = match extension {
        "rs" => Language::Rust,
        "c" | "cc" | "cpp" | "cxx" | "h" | "hh" | "hpp" | "hxx" => Language::C,
        "lua" => Language::Lua,
        "scm" => Language::Query,
        _ => return None,
    };
    let root = COUNTED_ROOTS.iter().find(|root| path_is_under(path, root.path))?;
    (root.languages.contains(&language) && !path_is_excluded(path)).then_some(language)
}

fn path_is_excluded(path: &str) -> bool {
    EXCLUDED_ROOTS.iter().any(|root| path_is_under(path, root))
}

fn path_is_under(path: &str, root: &str) -> bool {
    path.strip_prefix(root).is_some_and(|rest| rest.starts_with('/'))
}

/// Every counted source under `root`, sorted by path.
fn tree_sources_read(root: &Path, failures: &mut Failures) -> Vec<Source> {
    let mut sources = Vec::new();
    for counted_root in COUNTED_ROOTS {
        if root.join(counted_root.path).is_dir() {
            directory_sources_read(root, counted_root.path, &mut sources, failures);
        }
    }
    sources.sort_by(|left, right| left.path.cmp(&right.path));
    sources
}

fn directory_sources_read(root: &Path, relative: &str, sources: &mut Vec<Source>, failures: &mut Failures) {
    let entries = match fs::read_dir(root.join(relative)) {
        Ok(entries) => entries,
        Err(error) => return failures.push(STEP, relative, error),
    };
    for entry in entries {
        match entry {
            Ok(entry) => entry_sources_read(root, relative, &entry, sources, failures),
            Err(error) => failures.push(STEP, relative, error),
        }
    }
}

fn entry_sources_read(
    root: &Path,
    relative: &str,
    entry: &fs::DirEntry,
    sources: &mut Vec<Source>,
    failures: &mut Failures,
) {
    let name = entry.file_name();
    let Some(name) = name.to_str() else {
        return failures.push(STEP, relative, format!("holds {name:?}, a name that is not UTF-8"));
    };
    let path = format!("{relative}/{name}");
    let full_path = root.join(&path);
    let kind = match entry.file_type() {
        Ok(kind) => kind,
        Err(error) => return failures.push(STEP, &path, error),
    };
    if kind.is_dir() {
        if EXCLUDED_ROOTS.contains(&path.as_str()) {
            return;
        }
        if full_path.join(".git").exists() {
            return failures.push(STEP, &path, "is a nested git repository, whose sources HEAD does not hold");
        }
        return directory_sources_read(root, &path, sources, failures);
    }
    let is_counted = counted_language(&path).is_some();
    if kind.is_symlink() && (is_counted || full_path.is_dir()) {
        return failures.push(STEP, &path, "is a symbolic link; only regular files and directories are counted");
    }
    if kind.is_file() && is_counted {
        match fs::read_to_string(&full_path) {
            Ok(text) => sources.push(Source { path, text }),
            Err(error) => failures.push(STEP, &path, error),
        }
    }
}

fn commit_sources_read(commit: &str) -> Result<Vec<Source>, Failures> {
    let mut arguments = vec!["ls-tree", "-r", "-z", commit, "--"];
    arguments.extend(COUNTED_ROOTS.iter().map(|root| root.path));
    let listing = git(STEP, &arguments, Path::new("."))?;
    let paths = commit_listing_paths(&listing).map_err(|message| Failures::one(STEP, "git ls-tree", message))?;
    let objects = commit_objects_read(commit, &paths)?;
    commit_objects_parse(paths, &objects).map_err(|message| Failures::one(STEP, "git cat-file", message))
}

/// The counted paths of `git ls-tree -r -z <commit>`'s output, `<mode> <type> <object>\t<path>\0` each: regular files
/// only, as the walk counts, so a symbolic link or a submodule is left to the walk to refuse.
fn commit_listing_paths(listing: &str) -> Result<Vec<String>, String> {
    let mut paths = Vec::new();
    for entry in listing.split('\0').filter(|entry| !entry.is_empty()) {
        let malformed = || format!("prints {entry:?}, which is no tree entry");
        let (object, path) = entry.split_once('\t').ok_or_else(malformed)?;
        let (mode, _) = object.split_once(' ').ok_or_else(malformed)?;
        if matches!(mode, "100644" | "100755") && counted_language(path).is_some() {
            paths.push(path.to_owned());
        }
    }
    Ok(paths)
}

/// `git cat-file --batch`'s output for each of `paths` at `commit`; the child is waited on whatever fails.
fn commit_objects_read(commit: &str, paths: &[String]) -> Result<Vec<u8>, Failures> {
    let failure = |message: String| Failures::one(STEP, "git cat-file", message);
    let mut batch = git_command(Path::new("."))
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| failure(error.to_string()))?;
    let requests: String = paths.iter().map(|path| format!("{commit}:{path}\n")).collect();
    let input = batch.stdin.take();
    let stdout = batch.stdout.take();
    let mut output = Vec::new();
    // The requests are written while the objects are read, so neither pipe fills and stalls the other; the input
    // closes when its writer ends, which ends the output.
    let transfer = std::thread::scope(|scope| {
        let writer = scope.spawn(move || match input {
            Some(mut input) => input.write_all(requests.as_bytes()).map_err(|error| format!("takes no input: {error}")),
            None => Err("has no input pipe".to_owned()),
        });
        let read = match stdout {
            Some(mut stdout) => stdout.read_to_end(&mut output).map(drop).map_err(|error| format!("output: {error}")),
            None => Err("has no output pipe".to_owned()),
        };
        let written = writer.join().unwrap_or_else(|_| Err("input writer panicked".to_owned()));
        written.and(read)
    });
    let status = batch.wait().map_err(|error| failure(format!("is not waited on: {error}")))?;
    transfer.map_err(failure)?;
    if !status.success() {
        return Err(failure(format!("exits with {status}")));
    }
    Ok(output)
}

/// The sources of `git cat-file --batch`'s output, `<id> blob <size>\n<bytes>\n` for each path in order.
fn commit_objects_parse(paths: Vec<String>, output: &[u8]) -> Result<Vec<Source>, String> {
    let mut sources = Vec::with_capacity(paths.len());
    let mut rest = output;
    for path in paths {
        let malformed = || format!("prints no blob for {path}");
        let header_length = rest.iter().position(|byte| *byte == b'\n').ok_or_else(malformed)?;
        let header = std::str::from_utf8(&rest[..header_length]).map_err(|_| malformed())?;
        let words: Vec<&str> = header.split(' ').collect();
        let [_id, "blob", size] = words.as_slice() else { return Err(malformed()) };
        let size: usize = size.parse().map_err(|_| malformed())?;
        let body = &rest[header_length + 1..];
        let bytes = body.get(..size).ok_or_else(malformed)?;
        if body.get(size) != Some(&b'\n') {
            return Err(malformed());
        }
        let text = String::from_utf8(bytes.to_vec()).map_err(|_| format!("prints {path}, which is not UTF-8"))?;
        sources.push(Source { path, text });
        rest = &body[size + 1..];
    }
    Ok(sources)
}

// ------------------------------------------------------------------------------------------------------ test-only code

/// A Rust source's syntax and what Line budgets reads in it.
struct ParsedSource {
    file: syn::File,
    items: RustItems,
}

/// The Rust sources that parse, in the order of `sources`, with a failure for each that does not.
fn rust_sources_parse(sources: &[Source], failures: &mut Failures) -> Vec<Option<ParsedSource>> {
    let mut parsed = Vec::with_capacity(sources.len());
    for source in sources {
        if counted_language(&source.path) != Some(Language::Rust) {
            parsed.push(None);
            continue;
        }
        parsed.push(match syn::parse_file(&source.text) {
            Ok(file) => {
                let items = RustItems::collect(&file, ModuleDirectory::of_path(&source.path), false);
                Some(ParsedSource { file, items })
            }
            Err(error) => {
                failures.push(STEP, &source.path, format!("does not parse: {error}"));
                None
            }
        });
    }
    parsed
}

/// The sources compiled only as test-only modules, declared under `cfg(test)` directly or through their own modules:
/// indices into `sources`, whose Rust files `parsed` holds, those that parse, in the same order.
fn test_only_modules_find(sources: &[Source], parsed: &[Option<ParsedSource>]) -> BTreeSet<usize> {
    let index_of: BTreeMap<&str, usize> =
        sources.iter().enumerate().map(|(index, source)| (source.path.as_str(), index)).collect();
    let mut pending: Vec<ModuleDeclaration> = Vec::new();
    for source in parsed.iter().flatten() {
        pending.extend(source.items.modules.iter().filter(|module| module.test_only).cloned());
    }
    let mut test_modules = BTreeSet::new();
    while let Some(module) = pending.pop() {
        let loaded = module.candidates.into_iter().find(|file| index_of.contains_key(file.path.as_str()));
        // A module file outside the counted sources holds nothing to leave out.
        let Some(file) = loaded else { continue };
        let index = index_of[file.path.as_str()];
        if test_modules.insert(index)
            && let Some(source) = &parsed[index]
        {
            pending.extend(RustItems::collect(&source.file, file.directory, true).modules);
        }
    }
    test_modules
}

/// One Rust file's syntax as Line budgets reads it.
struct RustItems {
    /// Whether its inner `cfg` compiles the whole file only under `test`.
    test_only_file: bool,
    directory: ModuleDirectory,
    inside_test: bool,
    /// Every item, associated item and foreign item compiled only under `cfg(test)`.
    test_lines: Vec<LineRange>,
    /// The out-of-line modules it declares.
    modules: Vec<ModuleDeclaration>,
}

/// Lines of a file, 1-based, both ends included.
struct LineRange {
    first: usize,
    last: usize,
}

/// A file an out-of-line module may load, with its own module directory.
#[derive(Clone)]
struct ModuleFile {
    path: String,
    directory: ModuleDirectory,
}

/// An out-of-line module a file declares: the files it may load, in the order rustc tries them, and whether it is
/// compiled only under `cfg(test)`.
#[derive(Clone)]
struct ModuleDeclaration {
    candidates: Vec<ModuleFile>,
    test_only: bool,
}

impl RustItems {
    /// The items of `file`, its modules resolved from `directory`; all of them test-only when `inside_test` holds.
    fn collect(file: &syn::File, directory: ModuleDirectory, inside_test: bool) -> Self {
        let test_only_file = inside_test || file.attrs.iter().any(attribute_is_test_only);
        let mut items = Self {
            test_only_file,
            directory,
            inside_test: test_only_file,
            test_lines: Vec::new(),
            modules: Vec::new(),
        };
        items.visit_file(file);
        items
    }

    /// Visits `node` with `visit`, recording its lines when it is the outermost test-only item.
    fn item_visit<Node>(&mut self, node: &Node, visit: impl FnOnce(&mut Self))
    where
        Node: Attributed + syn::spanned::Spanned,
    {
        let test_only = node.attributes().iter().any(attribute_is_test_only);
        if test_only && !self.inside_test {
            let span = node.span();
            self.test_lines.push(LineRange { first: span.start().line, last: span.end().line });
        }
        let outer = self.inside_test;
        self.inside_test |= test_only;
        visit(self);
        self.inside_test = outer;
    }

    /// The files an out-of-line module `name` may load, its `#[path]` alone when it has one.
    fn module_candidates(&self, name: String, path: Option<&str>) -> Vec<ModuleFile> {
        if let Some(path) = path {
            let file = path_join(&self.directory.directory, path);
            let directory = file.rsplit_once('/').map_or("", |(directory, _)| directory).to_owned();
            return vec![ModuleFile { path: file, directory: ModuleDirectory { directory, relative: None } }];
        }
        let parent = self.directory.modules_directory();
        let own_directory = path_join(&parent, &name);
        let named_file = path_join(&parent, &format!("{name}.rs"));
        let mod_file = path_join(&own_directory, "mod.rs");
        vec![
            ModuleFile { path: named_file, directory: ModuleDirectory { directory: parent, relative: Some(name) } },
            ModuleFile { path: mod_file, directory: ModuleDirectory { directory: own_directory, relative: None } },
        ]
    }
}

impl<'ast> Visit<'ast> for RustItems {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        self.item_visit(item, |items| syn::visit::visit_item(items, item));
    }

    fn visit_impl_item(&mut self, item: &'ast syn::ImplItem) {
        self.item_visit(item, |items| syn::visit::visit_impl_item(items, item));
    }

    fn visit_trait_item(&mut self, item: &'ast syn::TraitItem) {
        self.item_visit(item, |items| syn::visit::visit_trait_item(items, item));
    }

    fn visit_foreign_item(&mut self, item: &'ast syn::ForeignItem) {
        self.item_visit(item, |items| syn::visit::visit_foreign_item(items, item));
    }

    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        let name = module.ident.to_string();
        let path = path_attribute(&module.attrs);
        if module.content.is_none() {
            let candidates = self.module_candidates(name, path.as_deref());
            self.modules.push(ModuleDeclaration { candidates, test_only: self.inside_test });
            return;
        }
        let directory = path_join(&self.directory.modules_directory(), path.as_deref().unwrap_or(&name));
        let outer = std::mem::replace(&mut self.directory, ModuleDirectory { directory, relative: None });
        syn::visit::visit_item_mod(self, module);
        self.directory = outer;
    }
}

/// Where a Rust file's out-of-line modules live, as rustc resolves them: the file's module directory, and for a file
/// other than a crate root or a `mod.rs`, its own name, the directory below that one its modules sit in.
#[derive(Clone, PartialEq, Eq, Debug)]
struct ModuleDirectory {
    directory: String,
    relative: Option<String>,
}

impl ModuleDirectory {
    /// The module directory of the source at `path`, taken from its name: `lib.rs`, `main.rs`, `build.rs`, `mod.rs`
    /// and the files of `src/bin/` own their directory, every other file the directory of its own name.
    fn of_path(path: &str) -> Self {
        let (directory, name) = path.rsplit_once('/').unwrap_or(("", path));
        let owns_directory =
            matches!(name, "lib.rs" | "main.rs" | "build.rs" | "mod.rs") || directory.ends_with("src/bin");
        let relative = (!owns_directory).then(|| name.strip_suffix(".rs").unwrap_or(name).to_owned());
        Self { directory: directory.to_owned(), relative }
    }

    /// The directory the modules of this file sit in, the file's own name joined when it has one.
    fn modules_directory(&self) -> String {
        match &self.relative {
            Some(relative) => path_join(&self.directory, relative),
            None => self.directory.clone(),
        }
    }
}

/// `relative` resolved against `directory`, `.` and `..` folded, `/` between names.
fn path_join(directory: &str, relative: &str) -> String {
    let mut names: Vec<&str> = Vec::new();
    for name in directory.split('/').chain(relative.split('/')) {
        match name {
            "" | "." => {}
            ".." => {
                names.pop();
            }
            name => names.push(name),
        }
    }
    names.join("/")
}

/// The value of a `#[path = "..."]` among `attributes`.
fn path_attribute(attributes: &[syn::Attribute]) -> Option<String> {
    let attribute = attributes.iter().find(|attribute| attribute.path().is_ident("path"))?;
    let syn::Meta::NameValue(assignment) = &attribute.meta else { return None };
    let syn::Expr::Lit(literal) = &assignment.value else { return None };
    let syn::Lit::Str(path) = &literal.lit else { return None };
    Some(path.value())
}

fn attribute_is_test_only(attribute: &syn::Attribute) -> bool {
    attribute.path().is_ident("cfg")
        && attribute.parse_args::<syn::Meta>().is_ok_and(|predicate| predicate_is_test_only(&predicate))
}

/// Whether `predicate`, the argument of a `cfg`, holds only when `test` does.
fn predicate_is_test_only(predicate: &syn::Meta) -> bool {
    let list = match predicate {
        syn::Meta::Path(path) => return path.is_ident("test"),
        syn::Meta::List(list) => list,
        syn::Meta::NameValue(_) => return false,
    };
    let parser = syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated;
    let Ok(arguments) = list.parse_args_with(parser) else { return false };
    if list.path.is_ident("all") {
        return arguments.iter().any(predicate_is_test_only);
    }
    list.path.is_ident("any") && !arguments.is_empty() && arguments.iter().all(predicate_is_test_only)
}

/// The outer attributes of an item, an associated item or a foreign item. `Verbatim` and the other variants syn leaves
/// unparsed expose no attributes, so they read as having none.
trait Attributed {
    fn attributes(&self) -> &[syn::Attribute];
}

macro_rules! attributed {
    ($node:ident: $($variant:ident),+) => {
        impl Attributed for syn::$node {
            fn attributes(&self) -> &[syn::Attribute] {
                match self {
                    $(Self::$variant(inner) => &inner.attrs,)+
                    _ => &[],
                }
            }
        }
    };
}

attributed!(
    Item: Const, Enum, ExternCrate, Fn, ForeignMod, Impl, Macro, Mod, Static, Struct, Trait, TraitAlias, Type, Union,
    Use
);

attributed!(ImplItem: Const, Fn, Type, Macro);

attributed!(TraitItem: Const, Fn, Type, Macro);

attributed!(ForeignItem: Fn, Static, Type, Macro);

// ---------------------------------------------------------------------------------------------------------- code lines

/// The code lines of one source, Line budgets' count, less the lines `test_lines` names.
fn code_lines_count(language: Language, text: &str, test_lines: &[LineRange]) -> usize {
    let mut lines = lines_with_code(language, text);
    let count = lines.len();
    for range in test_lines {
        let start = range.first.saturating_sub(1).min(count);
        let end = range.last.min(count);
        lines[start..end].fill(false);
    }
    lines.into_iter().filter(|code| *code).count()
}

/// Whether each line of `text` holds code: a character outside comments and whitespace, string contents included.
fn lines_with_code(language: Language, text: &str) -> Vec<bool> {
    let bytes = text.as_bytes();
    let mut lines = Vec::new();
    let mut line_has_code = false;
    let mut state = LexerState::Code;
    let mut index = 0;
    while let Some(&byte) = bytes.get(index) {
        if byte == b'\n' {
            lines.push(line_has_code);
            line_has_code = false;
            state = state_after_newline(language, state);
            index += 1;
            continue;
        }
        let token = token_in_state(language, text, index, state);
        // A comment's bytes, its opening and closing ones too, are no code.
        let in_comment = state_is_comment(state) || state_is_comment(token.next);
        line_has_code |= !in_comment && !byte.is_ascii_whitespace();
        state = token.next;
        index += token.length;
    }
    if bytes.last().is_some_and(|byte| *byte != b'\n') {
        lines.push(line_has_code);
    }
    lines
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LexerState {
    Code,
    LineComment,
    BlockComment {
        depth: u32,
    },
    /// Lua's `--[==[ ... ]==]`, closed by a bracket of the same level.
    LongComment {
        level: usize,
    },
    Quoted {
        quote: u8,
        escaped: bool,
    },
    RawRust {
        hashes: usize,
    },
    /// C++'s `R"delimiter( ... )delimiter"`, the delimiter a byte range of the text.
    RawC {
        delimiter_start: usize,
        delimiter_length: usize,
    },
    /// Lua's `[==[ ... ]==]`.
    LongString {
        level: usize,
    },
}

/// Some bytes of a text and the state the text is in after them.
struct Token {
    next: LexerState,
    length: usize,
}

fn state_is_comment(state: LexerState) -> bool {
    matches!(state, LexerState::LineComment | LexerState::BlockComment { .. } | LexerState::LongComment { .. })
}

/// A Rust string spans lines; a C or Lua string ends at a newline no backslash escapes, as an unclosed one does.
fn state_after_newline(language: Language, state: LexerState) -> LexerState {
    match state {
        LexerState::LineComment => LexerState::Code,
        LexerState::Quoted { quote, escaped } => {
            let ends = !escaped && matches!(language, Language::C | Language::Lua);
            if ends { LexerState::Code } else { LexerState::Quoted { quote, escaped: false } }
        }
        other => other,
    }
}

/// The token at `index`, no newline, of a text that is in `state` there.
fn token_in_state(language: Language, text: &str, index: usize, state: LexerState) -> Token {
    let bytes = text.as_bytes();
    let rest = &bytes[index..];
    let unchanged = Token { next: state, length: 1 };
    match state {
        LexerState::Code => {
            token_opening_comment(language, rest).unwrap_or_else(|| token_in_code(language, text, index))
        }
        LexerState::LineComment => unchanged,
        LexerState::BlockComment { depth } => token_in_block_comment(language, rest, depth),
        LexerState::LongComment { level } | LexerState::LongString { level } => {
            if long_bracket_level(rest, b']') == Some(level) {
                return Token { next: LexerState::Code, length: level + 2 };
            }
            unchanged
        }
        LexerState::Quoted { quote, escaped } => {
            Token { next: state_after_quoted_byte(rest[0], quote, escaped), length: 1 }
        }
        LexerState::RawRust { hashes } => {
            let hashes_found = rest[1..].iter().take(hashes).take_while(|byte| **byte == b'#').count();
            if rest[0] == b'"' && hashes_found == hashes {
                return Token { next: LexerState::Code, length: 1 + hashes };
            }
            unchanged
        }
        LexerState::RawC { delimiter_start, delimiter_length } => {
            let delimiter = &bytes[delimiter_start..delimiter_start + delimiter_length];
            let after = &rest[1..];
            if rest[0] == b')' && after.starts_with(delimiter) && after.get(delimiter_length) == Some(&b'"') {
                return Token { next: LexerState::Code, length: delimiter_length + 2 };
            }
            unchanged
        }
    }
}

/// A comment opening at `rest`.
fn token_opening_comment(language: Language, rest: &[u8]) -> Option<Token> {
    match language {
        Language::Rust | Language::C if rest.starts_with(b"//") => {
            Some(Token { next: LexerState::LineComment, length: 2 })
        }
        Language::Rust | Language::C if rest.starts_with(b"/*") => {
            Some(Token { next: LexerState::BlockComment { depth: 1 }, length: 2 })
        }
        Language::Lua if rest.starts_with(b"--") => Some(match long_bracket_level(&rest[2..], b'[') {
            Some(level) => Token { next: LexerState::LongComment { level }, length: level + 4 },
            None => Token { next: LexerState::LineComment, length: 2 },
        }),
        Language::Query if rest.starts_with(b";") => Some(Token { next: LexerState::LineComment, length: 1 }),
        _ => None,
    }
}

/// The token of code at `index`, which opens no comment.
fn token_in_code(language: Language, text: &str, index: usize) -> Token {
    let rest = &text.as_bytes()[index..];
    let byte = rest[0];
    if byte == b'"' || byte == b'\'' && matches!(language, Language::C | Language::Lua) {
        return Token { next: LexerState::Quoted { quote: byte, escaped: false }, length: 1 };
    }
    if byte == b'\'' && language == Language::Rust {
        return token_at_rust_quote(&text[index..]);
    }
    if byte.is_ascii_digit() && language == Language::C {
        return Token { next: LexerState::Code, length: c_number_length(rest) };
    }
    if language == Language::Lua
        && let Some(level) = long_bracket_level(rest, b'[')
    {
        return Token { next: LexerState::LongString { level }, length: level + 2 };
    }
    if byte.is_ascii_alphabetic() || byte == b'_' {
        return token_at_word(language, rest, index);
    }
    Token { next: LexerState::Code, length: 1 }
}

/// The token at a Rust `'`: a character literal is closed after one character; otherwise the quote starts a lifetime
/// or a label.
fn token_at_rust_quote(rest: &str) -> Token {
    let bytes = rest.as_bytes();
    if bytes.get(1) == Some(&b'\\') {
        return Token { next: LexerState::Quoted { quote: b'\'', escaped: false }, length: 1 };
    }
    let character = rest[1..].chars().next().filter(|character| *character != '\n');
    let closing = character.map(|character| 1 + character.len_utf8());
    match closing {
        Some(closing) if bytes.get(closing) == Some(&b'\'') => Token { next: LexerState::Code, length: closing + 1 },
        _ => Token { next: LexerState::Code, length: 1 },
    }
}

/// The token at a letter: the opening of a raw string it starts, or else the whole name.
fn token_at_word(language: Language, rest: &[u8], index: usize) -> Token {
    let raw_string = match language {
        Language::Rust => rust_raw_string_opening(rest),
        Language::C => c_raw_string_opening(rest, index),
        Language::Lua | Language::Query => None,
    };
    raw_string.unwrap_or_else(|| {
        let length = rest.iter().take_while(|byte| byte.is_ascii_alphanumeric() || **byte == b'_').count();
        Token { next: LexerState::Code, length }
    })
}

/// A Rust raw string's opening at `rest`: `r`, `br` or `cr`, hashes and a quote.
fn rust_raw_string_opening(rest: &[u8]) -> Option<Token> {
    let prefix_length = usize::from(matches!(rest.first(), Some(b'b' | b'c')));
    if rest.get(prefix_length) != Some(&b'r') {
        return None;
    }
    let after_prefix = &rest[prefix_length + 1..];
    let hashes = after_prefix.iter().take_while(|byte| **byte == b'#').count();
    if after_prefix.get(hashes) != Some(&b'"') {
        return None;
    }
    Some(Token { next: LexerState::RawRust { hashes }, length: prefix_length + 1 + hashes + 1 })
}

/// A C++ raw string's opening at `rest`, which starts at `index` of the text: `R"`, its delimiter and `(`.
fn c_raw_string_opening(rest: &[u8], index: usize) -> Option<Token> {
    let prefixes = [&b"u8R\""[..], b"uR\"", b"UR\"", b"LR\"", b"R\""];
    let prefix = prefixes.into_iter().find(|prefix| rest.starts_with(prefix))?;
    let after_prefix = &rest[prefix.len()..];
    let delimiter_length = after_prefix.iter().position(|byte| *byte == b'(')?;
    let delimiter = &after_prefix[..delimiter_length];
    let is_forbidden = |byte: &u8| byte.is_ascii_whitespace() || matches!(byte, b')' | b'\\');
    if delimiter_length > 16 || delimiter.iter().any(is_forbidden) {
        return None;
    }
    let next = LexerState::RawC { delimiter_start: index + prefix.len(), delimiter_length };
    Some(Token { next, length: prefix.len() + delimiter_length + 1 })
}

/// The length of a C or C++ number at `rest`, its digit separators `'` and exponent signs included, so that no
/// separator opens a character literal.
fn c_number_length(rest: &[u8]) -> usize {
    let mut length = 1;
    while let Some(&byte) = rest.get(length) {
        let separator = byte == b'\'' && rest.get(length + 1).is_some_and(u8::is_ascii_alphanumeric);
        let exponent_sign = matches!(byte, b'+' | b'-') && matches!(rest[length - 1], b'e' | b'E' | b'p' | b'P');
        if !(byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.') || separator || exponent_sign) {
            break;
        }
        length += 1;
    }
    length
}

/// The level of a Lua long bracket opening at `rest`, `[` or `]`, then `=` repeated, then the same bracket again.
fn long_bracket_level(rest: &[u8], bracket: u8) -> Option<usize> {
    if rest.first() != Some(&bracket) {
        return None;
    }
    let level = rest[1..].iter().take_while(|byte| **byte == b'=').count();
    (rest.get(1 + level) == Some(&bracket)).then_some(level)
}

/// Rust alone nests block comments.
fn token_in_block_comment(language: Language, rest: &[u8], depth: u32) -> Token {
    if language == Language::Rust && rest.starts_with(b"/*") {
        return Token { next: LexerState::BlockComment { depth: depth + 1 }, length: 2 };
    }
    if !rest.starts_with(b"*/") {
        return Token { next: LexerState::BlockComment { depth }, length: 1 };
    }
    let next = if depth == 1 { LexerState::Code } else { LexerState::BlockComment { depth: depth - 1 } };
    Token { next, length: 2 }
}

/// The state after one byte of a string.
fn state_after_quoted_byte(byte: u8, quote: u8, escaped: bool) -> LexerState {
    if byte == quote && !escaped {
        return LexerState::Code;
    }
    LexerState::Quoted { quote, escaped: byte == b'\\' && !escaped }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn count(language: Language, text: &str) -> usize {
        if language != Language::Rust {
            return code_lines_count(language, text, &[]);
        }
        let file = syn::parse_file(text).expect("the fixture parses");
        let items = RustItems::collect(&file, ModuleDirectory::of_path("crates/a/src/lib.rs"), false);
        if items.test_only_file {
            return 0;
        }
        code_lines_count(language, text, &items.test_lines)
    }

    /// A fresh tree under `target/xtask-lines/<name>` holding `files`.
    fn fixture(name: &str, files: &[(&str, &str)]) -> PathBuf {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/xtask-lines").join(name);
        if root.exists() {
            fs::remove_dir_all(&root).expect("the old fixture is removed");
        }
        for (path, text) in files {
            let path = root.join(path);
            fs::create_dir_all(path.parent().expect("a fixture file has a directory")).expect("the directory is made");
            fs::write(path, text).expect("the fixture file is written");
        }
        root
    }

    const BUDGETS: &str = "[component.harness]\nlines = 3\npaths = [\"crates/harness/src/**\"]\n";

    #[test]
    fn budget_exceeded_by_one_line_fails_with_one_line() {
        let root = fixture(
            "exceeded",
            &[
                ("benches/budgets.toml", BUDGETS),
                ("crates/harness/src/lib.rs", "//! A crate.\n\npub mod sim;\n"),
                ("crates/harness/src/sim.rs", "/// One.\npub fn one() {\n}\n// two\npub fn two() {}\n"),
            ],
        );
        let mut failures = Failures::default();
        let report = lines_check(&root, None, &mut failures);
        assert_eq!(report, "lines harness 4 of 3\n");
        assert_eq!(failures.lines, ["ci: FAIL lines harness 4 over 3"]);
        fs::remove_dir_all(root).expect("the fixture is removed");
    }

    #[test]
    fn budget_met_exactly_passes() {
        let root = fixture(
            "met",
            &[
                ("benches/budgets.toml", BUDGETS),
                ("crates/harness/src/sim.rs", "pub fn one() {\n}\n\n\n/* gone */\npub fn two() {}\n"),
                ("crates/harness/Cargo.toml", "[package]\nname = \"harness\"\n"),
            ],
        );
        let mut failures = Failures::default();
        let report = lines_check(&root, None, &mut failures);
        assert_eq!(report, "lines harness 3 of 3\n");
        assert!(failures.lines.is_empty(), "{:?}", failures.lines);
        fs::remove_dir_all(root).expect("the fixture is removed");
    }

    #[test]
    fn rust_comments_and_blank_lines_do_not_count() {
        let text = "//! Module.\n\n/// Item.\nfn a() {} // trailing\n   \n/* one\n /* nested */\n still */\n\
                    /* closed */ fn b() {}\n//\tindented\n\t\n";
        assert_eq!(
            lines_with_code(Language::Rust, text),
            [false, false, false, true, false, false, false, false, true, false, false]
        );
    }

    #[test]
    fn rust_strings_hold_no_comments() {
        let text = "const A: &str = \"// not a comment\";\nconst B: &str = r#\"/* \"still\" */\"#;\n\
                    const C: char = '\"';\nconst D: char = '\\'';\nfn e<'a>(x: &'a str) -> &'a str { x }\n\
                    const F: &str = \"one\n// two\n\";\nconst G: &[u8] = br\"\\\";\n// gone\n";
        assert_eq!(count(Language::Rust, text), 9);
    }

    #[test]
    fn rust_cfg_test_items_do_not_count() {
        let text = "fn kept() {}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {}\n}\n\
                    #[cfg(all(test, unix))]\nfn also_test() {}\n#[cfg(not(test))]\nfn not_test() {}\n\
                    #[cfg(any(test, unix))]\nfn any_test() {}\nimpl A {\n    #[cfg(test)]\n    fn helper() {}\n}\n";
        assert_eq!(count(Language::Rust, text), 7);
        assert_eq!(count(Language::Rust, "#![cfg(test)]\nfn a() {}\n"), 0);
    }

    #[test]
    fn rust_that_does_not_parse_fails() {
        let rows = components(BUDGETS);
        let sources = [Source { path: "crates/harness/src/sim.rs".to_owned(), text: "fn (".to_owned() }];
        let mut failures = Failures::default();
        let report = lines_report(&rows, &sources, None, &mut failures);
        assert_eq!(report, "lines harness 0 of 3\n");
        assert_eq!(failures.lines.len(), 1);
        assert!(failures.lines[0].starts_with("ci: FAIL lines crates/harness/src/sim.rs does not parse"));
    }

    #[test]
    fn out_of_line_test_modules_do_not_count() {
        let root = fixture(
            "test_modules",
            &[
                ("benches/budgets.toml", BUDGETS),
                ("crates/harness/src/lib.rs", "pub mod sim;\n#[cfg(test)]\nmod root_tests;\n"),
                (
                    "crates/harness/src/sim.rs",
                    "pub mod kept;\n#[cfg(test)]\nmod tests;\n#[cfg(test)]\n#[path = \"../path_tests.rs\"]\n\
                     mod by_path;\nmod inline {\n    #[cfg(test)]\n    mod nested;\n}\n",
                ),
                ("crates/harness/src/sim/kept.rs", "pub fn kept() {}\n"),
                ("crates/harness/src/sim/tests.rs", "mod helpers;\nfn a() {}\nfn b() {}\n"),
                ("crates/harness/src/sim/tests/helpers.rs", "fn c() {}\n"),
                ("crates/harness/src/sim/inline/nested.rs", "fn d() {}\n"),
                ("crates/harness/path_tests.rs", "fn e() {}\n"),
                ("crates/harness/src/root_tests/mod.rs", "mod deep;\nfn f() {}\n"),
                ("crates/harness/src/root_tests/deep.rs", "fn g() {}\n"),
            ],
        );
        let mut failures = Failures::default();
        let report = lines_check(&root, None, &mut failures);
        // `pub mod sim;` of lib.rs, `pub mod kept;`, `mod inline {` and its `}` of sim.rs, and kept.rs's one line.
        assert_eq!(report, "lines harness 5 of 3\n");
        assert_eq!(failures.lines, ["ci: FAIL lines harness 5 over 3"]);
        fs::remove_dir_all(root).expect("the fixture is removed");
    }

    #[test]
    fn test_only_files_need_no_component() {
        let root = fixture(
            "test_only_file",
            &[
                ("benches/budgets.toml", BUDGETS),
                ("crates/harness/src/sim.rs", "#![cfg(all(test, unix))]\nfn a() {}\n"),
                ("crates/other/src/helpers.rs", "//! Helpers.\n#![cfg(test)]\nfn b() {}\n"),
                ("crates/other/src/kept.rs", "#![cfg(not(test))]\nfn c() {}\n"),
            ],
        );
        let mut failures = Failures::default();
        let report = lines_check(&root, None, &mut failures);
        assert_eq!(report, "lines harness 0 of 3\n");
        assert_eq!(failures.lines, ["ci: FAIL lines crates/other/src/kept.rs belongs to no component"]);
        fs::remove_dir_all(root).expect("the fixture is removed");
    }

    #[test]
    fn module_files_resolve_as_rustc_does() {
        let modules = |path: &str, text: &str| {
            let file = syn::parse_file(text).expect("the fixture parses");
            let items = RustItems::collect(&file, ModuleDirectory::of_path(path), false);
            items.modules.into_iter().map(|module| module.candidates[0].path.clone()).collect::<Vec<_>>()
        };
        assert_eq!(modules("crates/a/src/lib.rs", "mod b;"), ["crates/a/src/b.rs"]);
        assert_eq!(modules("crates/a/src/b.rs", "mod c;"), ["crates/a/src/b/c.rs"]);
        assert_eq!(modules("crates/a/src/b/mod.rs", "mod c;"), ["crates/a/src/b/c.rs"]);
        assert_eq!(modules("crates/a/src/bin/tool.rs", "mod c;"), ["crates/a/src/bin/c.rs"]);
        assert_eq!(modules("crates/a/src/b.rs", "#[path = \"x/y.rs\"] mod c;"), ["crates/a/src/x/y.rs"]);
        assert_eq!(modules("crates/a/src/b.rs", "mod i { mod c; }"), ["crates/a/src/b/i/c.rs"]);
        assert_eq!(modules("crates/a/src/b.rs", "mod i { #[path = \"z.rs\"] mod c; }"), ["crates/a/src/b/i/z.rs"]);
        assert_eq!(modules("crates/a/src/lib.rs", "#[path = \"p\"] mod i { mod c; }"), ["crates/a/src/p/c.rs"]);
    }

    #[test]
    fn c_comments_and_raw_strings() {
        let text = "// a\n/* b\n c */ int x;\nconst char *s = \"/*\";\nconst char *r = R\"x(\n*/ )\" )x\";\n\
                    char q = '\"';\n";
        assert_eq!(lines_with_code(Language::C, text), [false, false, true, true, true, true, true]);
        let numbers = "int n = 1'000'000; // a\n// b\nlong h = 0xFF'FF; /* c */\n/* d */\n\
                       double e = 1.5e+3'0; char u = u8'x';\n// e\n";
        assert_eq!(lines_with_code(Language::C, numbers), [true, false, true, false, true, false]);
        let unclosed = "#error don't\n// a\nchar *s = \"one\\\n// two\";\n";
        assert_eq!(lines_with_code(Language::C, unclosed), [true, false, true, true]);
    }

    #[test]
    fn lua_comments_and_long_strings() {
        let text = "-- a\n--[==[ b\n]] still\n]==] local x = 1\nlocal s = [[\n-- kept\n]]\nlocal t = '--'\n--[[ c ]]\n";
        assert_eq!(lines_with_code(Language::Lua, text), [false, false, false, true, true, true, true, true, false]);
        assert_eq!(lines_with_code(Language::Lua, "local s = 'it\n-- a\n"), [true, false]);
    }

    #[test]
    fn query_comments() {
        let text = "; a\n(identifier) @variable\n\"; kept\" @string ; trailing\n\n";
        assert_eq!(lines_with_code(Language::Query, text), [false, true, true, false]);
    }

    #[test]
    fn counted_paths_follow_line_budgets() {
        assert_eq!(counted_language("crates/harness/src/sim.rs"), Some(Language::Rust));
        assert_eq!(counted_language("crates/nya_native/src/shim.cpp"), Some(Language::C));
        assert_eq!(counted_language("editors/nvim/lua/nya.lua"), Some(Language::Lua));
        assert_eq!(counted_language("editors/nvim/queries/nya/highlights.scm"), Some(Language::Query));
        for path in [
            "editors/nvim/test/run.lua",
            "editors/tree-sitter-nya/queries/highlights.scm",
            "tests/checklist.rs",
            "xtask/src/main.rs",
            "crates/cli/Cargo.toml",
            "crates/cli/src/plugin.lua",
            "editors/nvim/lua/build.rs",
        ] {
            assert_eq!(counted_language(path), None, "{path}");
        }
    }

    #[test]
    fn walk_skips_what_line_budgets_leaves_out() {
        let root = fixture(
            "walk",
            &[
                ("crates/a/src/lib.rs", "fn a() {}\n"),
                ("crates/a/Cargo.toml", "[package]\n"),
                ("editors/nvim/lua/nya.lua", "local a = 1\n"),
                ("editors/nvim/test/run.lua", "local b = 2\n"),
                ("tests/a.rs", "fn t() {}\n"),
                ("std/a.nl", "a := 1;\n"),
            ],
        );
        let mut failures = Failures::default();
        let sources = tree_sources_read(&root, &mut failures);
        let paths: Vec<&str> = sources.iter().map(|source| source.path.as_str()).collect();
        assert_eq!(paths, ["crates/a/src/lib.rs", "editors/nvim/lua/nya.lua"]);
        assert!(failures.lines.is_empty());
        fs::remove_dir_all(root).expect("the fixture is removed");
    }

    #[test]
    fn walk_refuses_symbolic_links_and_nested_repositories() {
        let root = fixture(
            "links",
            &[
                ("crates/a/src/lib.rs", "fn a() {}\n"),
                ("crates/a/Cargo.toml", "[package]\n"),
                ("crates/vendored/.git/HEAD", "ref: refs/heads/master\n"),
                ("crates/vendored/src/lib.rs", "fn v() {}\n"),
            ],
        );
        let link = |target: &str, path: &str| std::os::unix::fs::symlink(target, root.join(path)).expect("linked");
        link("lib.rs", "crates/a/src/linked.rs");
        link("a", "crates/linked_crate");
        link("Cargo.toml", "crates/a/Cargo.linked.toml");
        link("missing.rs", "crates/a/src/broken.rs");
        let mut failures = Failures::default();
        let sources = tree_sources_read(&root, &mut failures);
        let paths: Vec<&str> = sources.iter().map(|source| source.path.as_str()).collect();
        assert_eq!(paths, ["crates/a/src/lib.rs"]);
        let link_failure = |path: &str| {
            format!("ci: FAIL lines {path} is a symbolic link; only regular files and directories are counted")
        };
        let mut lines = failures.lines.clone();
        lines.sort();
        assert_eq!(
            lines,
            [
                link_failure("crates/a/src/broken.rs"),
                link_failure("crates/a/src/linked.rs"),
                link_failure("crates/linked_crate"),
                "ci: FAIL lines crates/vendored is a nested git repository, whose sources HEAD does not hold"
                    .to_owned(),
            ]
        );
        fs::remove_dir_all(root).expect("the fixture is removed");
    }

    #[test]
    fn tree_listing_keeps_regular_files_only() {
        let listing = [
            "100644 blob 1111\tcrates/a/src/lib.rs",
            "100755 blob 2222\tcrates/a/src/run.rs",
            "120000 blob 3333\tcrates/a/src/linked.rs",
            "160000 commit 4444\tcrates/vendored",
            "100644 blob 5555\tcrates/a/Cargo.toml",
            "100644 blob 6666\tcrates/a/src/tab\tname.rs",
        ]
        .map(|entry| format!("{entry}\0"))
        .concat();
        assert_eq!(
            commit_listing_paths(&listing).as_deref(),
            Ok(&["crates/a/src/lib.rs", "crates/a/src/run.rs", "crates/a/src/tab\tname.rs"].map(str::to_owned)[..])
        );
        assert!(commit_listing_paths("crates/a/src/lib.rs\0").is_err());
    }

    #[test]
    fn globs_match_by_name_and_directory() {
        assert!(glob_matches("crates/harness/src/**", "crates/harness/src/sim.rs"));
        assert!(glob_matches("crates/harness/src/**", "crates/harness/src/sim/deep.rs"));
        assert!(!glob_matches("crates/harness/src/**", "crates/harness/build.rs"));
        assert!(glob_matches("crates/cli/src/lib.rs", "crates/cli/src/lib.rs"));
        assert!(!glob_matches("crates/cli/src/lib.rs", "crates/cli/src/lib.rs.bak"));
        assert!(glob_matches("crates/backend/src/codegen_*.rs", "crates/backend/src/codegen_llvm.rs"));
        assert!(!glob_matches("crates/backend/src/codegen_*.rs", "crates/backend/src/ir/codegen_x.rs"));
    }

    fn components(text: &str) -> Vec<Component> {
        components_parse(text).map_err(|failures| failures.lines).expect("the rows parse")
    }

    #[test]
    fn crate_files_no_row_names_go_to_the_first_row_of_their_crate() {
        let rows = components(
            "[component.zeta]\nlines = 1\npaths = [\"crates/cli/src/main.rs\"]\n\
             [component.alpha]\nlines = 1\npaths = [\"crates/cli/src/runner.rs\"]\n",
        );
        assert_eq!(rows[0].name, "zeta");
        assert_eq!(component_holding_path(&rows, "crates/cli/build.rs"), Ok(0));
        assert_eq!(component_holding_path(&rows, "crates/cli/src/lib.rs"), Ok(0));
        assert_eq!(component_holding_path(&rows, "crates/cli/src/runner.rs"), Ok(1));
        assert_eq!(component_holding_path(&rows, "crates/cli/src/other.rs"), Err("belongs to no component".to_owned()));
        assert_eq!(component_holding_path(&rows, "crates/lsp/build.rs"), Err("belongs to no component".to_owned()));
    }

    #[test]
    fn row_order_comes_from_header_lines_only() {
        let rows = components(
            "# moved from [component.alpha]\nnote = \"[component.alpha]\"\n\
             [component.zeta] # before alpha\nlines = 1\npaths = [\"crates/cli/src/main.rs\"]\n\
             [component.alpha]\nlines = 1\npaths = [\"crates/cli/src/runner.rs\"]\n",
        );
        let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, ["zeta", "alpha"]);
        assert_eq!(component_holding_path(&rows, "crates/cli/src/lib.rs"), Ok(0));
    }

    #[test]
    fn a_file_in_two_components_fails() {
        let rows = components(
            "[component.a]\nlines = 9\npaths = [\"crates/a/src/**\"]\n\
             [component.b]\nlines = 9\npaths = [\"crates/a/src/*.rs\"]\n",
        );
        let sources = [Source { path: "crates/a/src/x.rs".to_owned(), text: "fn x() {}\n".to_owned() }];
        let mut failures = Failures::default();
        lines_report(&rows, &sources, None, &mut failures);
        assert_eq!(failures.lines, ["ci: FAIL lines crates/a/src/x.rs is in components a and b"]);
    }

    #[test]
    fn a_file_named_whole_is_in_that_row_and_not_in_a_globs() {
        let rows = components(
            "[component.a]\nlines = 9\npaths = [\"crates/a/src/**\"]\n\
             [component.b]\nlines = 9\npaths = [\"crates/a/src/x.rs\"]\n",
        );
        assert_eq!(component_holding_path(&rows, "crates/a/src/x.rs"), Ok(1));
        assert_eq!(component_holding_path(&rows, "crates/a/src/y.rs"), Ok(0));
    }

    #[test]
    fn malformed_rows_fail() {
        let failures = |text| components_parse(text).err().map(|failures| failures.lines).unwrap_or_default();
        assert_eq!(failures("[stage.lex]\n"), ["ci: FAIL lines benches/budgets.toml has no [component.<name>] rows"]);
        assert_eq!(
            failures("[component.a]\npaths = [\"crates/a/**\"]\n"),
            ["ci: FAIL lines component.a needs lines, a count, and paths, a list of globs"]
        );
        assert_eq!(
            failures("[component.a]\nlines = 1\npaths = [\"tests/a.rs\"]\n"),
            ["ci: FAIL lines component.a path tests/a.rs is outside what Line budgets counts"]
        );
        assert_eq!(
            failures("[component.a]\nlines = 1\npaths = [\"editors/nvim/test/**\"]\n"),
            ["ci: FAIL lines component.a path editors/nvim/test/** is outside what Line budgets counts"]
        );
        for text in [
            "[component]\na.lines = 1\na.paths = [\"crates/a/**\"]\n",
            "component.a.lines = 1\ncomponent.a.paths = [\"crates/a/**\"]\n",
            "[component.\"a\"]\nlines = 1\npaths = [\"crates/a/**\"]\n",
        ] {
            assert_eq!(
                failures(text),
                ["ci: FAIL lines component.a needs its own [component.a] header, not a dotted or quoted key"],
                "{text}"
            );
        }
    }

    #[test]
    fn a_change_against_the_parent_is_reported() {
        let rows = components(BUDGETS);
        let source = |text: &str| Source { path: "crates/harness/src/sim.rs".to_owned(), text: text.to_owned() };
        let parent = [source("fn a() {}\n")];
        let mut failures = Failures::default();
        let sources = [source("fn a() {}\nfn b() {}\n")];
        let report = lines_report(&rows, &sources, Some(&parent), &mut failures);
        assert_eq!(report, "lines harness 2 of 3\nci: lines harness 1 to 2 of 3\n");
        assert!(failures.lines.is_empty());
        let unchanged = lines_report(&rows, &parent, Some(&parent), &mut failures);
        assert_eq!(unchanged, "lines harness 1 of 3\n");
    }

    #[test]
    fn commit_objects_parse_in_order() {
        let output = b"1111 blob 3\nab\n\n2222 blob 0\n\n";
        let sources =
            commit_objects_parse(vec!["crates/a/src/a.rs".to_owned(), "crates/a/src/b.rs".to_owned()], output)
                .expect("the batch output parses");
        assert_eq!(sources[0].text, "ab\n");
        assert_eq!(sources[1].text, "");
        let path = || vec!["crates/a/src/a.rs".to_owned()];
        assert_eq!(
            commit_objects_parse(path(), b"x missing\n").err().as_deref(),
            Some("prints no blob for crates/a/src/a.rs")
        );
        assert!(commit_objects_parse(path(), b"1111 blob 9\nab\n").is_err());
        assert!(commit_objects_parse(path(), b"1111 blob 2\nab").is_err());
        assert!(commit_objects_parse(path(), b"1111 blob 1\n\xff\n").is_err());
    }

    #[test]
    fn the_repository_budgets_hold_every_line_budgets_row() {
        let text = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(BUDGETS_PATH))
            .expect("benches/budgets.toml reads");
        let rows = components(&text);
        let total: usize = rows.iter().filter(|row| row.name != "neovim").map(|row| row.budget).sum();
        assert_eq!(rows.len(), 24);
        assert_eq!(total, 151_157);
    }
}
