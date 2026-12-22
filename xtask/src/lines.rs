//! `cargo xtask lines`: each component's code lines against its budget, COMPILER_SPEC, Line budgets. A line is code
//! when it holds a character outside comments and whitespace, as `tokei` counts; a Rust item compiled only under
//! `cfg(test)` does not count. The budgets and each component's paths are the `[component.<name>]` rows of
//! `benches/budgets.toml`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::io::{Read as _, Write as _};
use std::path::Path;
use std::process::{Command, Stdio};

use syn::visit::Visit;

use crate::{BUDGETS_PATH, Failures};

const STEP: &str = "lines";

/// The trees Line budgets counts, each with the languages counted there.
const COUNTED_ROOTS: &[(&str, &[Language])] =
    &[("crates", &[Language::Rust, Language::C]), ("editors/nvim", &[Language::Lua, Language::Query])];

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

fn language_of(path: &str) -> Option<Language> {
    let (_, extension) = path.rsplit_once('.')?;
    let language = match extension {
        "rs" => Language::Rust,
        "c" | "cc" | "cpp" | "cxx" | "h" | "hh" | "hpp" | "hxx" => Language::C,
        "lua" => Language::Lua,
        "scm" => Language::Query,
        _ => return None,
    };
    let (_, languages) = COUNTED_ROOTS.iter().find(|(root, _)| path_is_under(path, root))?;
    let excluded = EXCLUDED_ROOTS.iter().any(|root| path_is_under(path, root));
    (languages.contains(&language) && !excluded).then_some(language)
}

fn path_is_under(path: &str, root: &str) -> bool {
    path.strip_prefix(root).is_some_and(|rest| rest.starts_with('/'))
}

// ------------------------------------------------------------------------------------------------------- code lines

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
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

/// The level of a Lua long bracket opening at `rest`, `[` or `]`, then `=` repeated, then the same bracket again.
fn long_bracket_level(rest: &[u8], bracket: u8) -> Option<usize> {
    if rest.first() != Some(&bracket) {
        return None;
    }
    let level = rest[1..].iter().take_while(|byte| **byte == b'=').count();
    (rest.get(1 + level) == Some(&bracket)).then_some(level)
}

/// A Rust raw string's opening at `rest`, `r`, `br` or `cr`, hashes and a quote: its hash count and its length.
fn rust_raw_string_opening(rest: &[u8]) -> Option<(usize, usize)> {
    let mut length = usize::from(matches!(rest.first(), Some(b'b' | b'c')));
    if rest.get(length) != Some(&b'r') {
        return None;
    }
    length += 1;
    let hashes = rest[length..].iter().take_while(|byte| **byte == b'#').count();
    length += hashes;
    (rest.get(length) == Some(&b'"')).then_some((hashes, length + 1))
}

/// A C++ raw string's opening at `rest`, `R"`, its delimiter and `(`: the delimiter's offset and length, and the
/// opening's length.
fn c_raw_string_opening(rest: &[u8]) -> Option<(usize, usize, usize)> {
    let prefix =
        [&b"u8R\""[..], b"uR\"", b"UR\"", b"LR\"", b"R\""].into_iter().find(|prefix| rest.starts_with(prefix))?;
    let delimiter = &rest[prefix.len()..];
    let length = delimiter.iter().position(|byte| *byte == b'(')?;
    let valid = length <= 16
        && !delimiter[..length].iter().any(|byte| byte.is_ascii_whitespace() || matches!(byte, b')' | b'\\'));
    valid.then_some((prefix.len(), length, prefix.len() + length + 1))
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

/// The step from `Code` at `index`, past any comment opening: the next state and how many bytes it consumes.
fn code_step(language: Language, text: &str, index: usize) -> (State, usize) {
    let bytes = text.as_bytes();
    let rest = &bytes[index..];
    let quoted = State::Quoted { quote: rest[0], escaped: false };
    match (language, rest[0]) {
        (_, b'"') => (quoted, 1),
        (Language::C | Language::Lua, b'\'') => (quoted, 1),
        (Language::Rust, b'\'') => {
            if rest.get(1) == Some(&b'\\') {
                return (quoted, 1);
            }
            let width = text[index + 1..].chars().next().filter(|next| *next != '\n').map_or(0, char::len_utf8);
            // A character literal is closed after one character; otherwise the quote starts a lifetime or a label.
            if width > 0 && rest.get(1 + width) == Some(&b'\'') { (State::Code, 2 + width) } else { (State::Code, 1) }
        }
        (Language::C, byte) if byte.is_ascii_digit() => (State::Code, c_number_length(rest)),
        (Language::Lua, b'[') => match long_bracket_level(rest, b'[') {
            Some(level) => (State::LongString { level }, level + 2),
            None => (State::Code, 1),
        },
        (_, byte) if byte.is_ascii_alphabetic() || byte == b'_' => {
            if language == Language::Rust
                && let Some((hashes, length)) = rust_raw_string_opening(rest)
            {
                return (State::RawRust { hashes }, length);
            }
            if language == Language::C
                && let Some((offset, delimiter_length, length)) = c_raw_string_opening(rest)
            {
                return (State::RawC { delimiter_start: index + offset, delimiter_length }, length);
            }
            (State::Code, rest.iter().take_while(|byte| byte.is_ascii_alphanumeric() || **byte == b'_').count())
        }
        _ => (State::Code, 1),
    }
}

/// A comment opening at `rest`: the comment's state and the opening's length.
fn comment_opening(language: Language, rest: &[u8]) -> Option<(State, usize)> {
    match language {
        Language::Rust | Language::C if rest.starts_with(b"//") => Some((State::LineComment, 2)),
        Language::Rust | Language::C if rest.starts_with(b"/*") => Some((State::BlockComment { depth: 1 }, 2)),
        Language::Lua if rest.starts_with(b"--") => Some(match long_bracket_level(&rest[2..], b'[') {
            Some(level) => (State::LongComment { level }, level + 4),
            None => (State::LineComment, 2),
        }),
        Language::Query if rest.starts_with(b";") => Some((State::LineComment, 1)),
        _ => None,
    }
}

/// Whether each line of `text` holds code: a character outside comments and whitespace, string contents included. A
/// Rust string spans lines; a C or Lua string ends at a newline no backslash escapes, as an unclosed one does.
fn code_lines_mark(language: Language, text: &str) -> Vec<bool> {
    let bytes = text.as_bytes();
    let mut lines = Vec::new();
    let mut line_has_code = false;
    let mut state = State::Code;
    let mut index = 0;
    while let Some(&byte) = bytes.get(index) {
        if byte == b'\n' {
            lines.push(line_has_code);
            line_has_code = false;
            state = match state {
                State::LineComment => State::Code,
                State::Quoted { quote, escaped } if escaped || !matches!(language, Language::C | Language::Lua) => {
                    State::Quoted { quote, escaped: false }
                }
                State::Quoted { .. } => State::Code,
                other => other,
            };
            index += 1;
            continue;
        }
        let rest = &bytes[index..];
        let code = !byte.is_ascii_whitespace();
        let (next, length, is_code) = match state {
            State::Code => match comment_opening(language, rest) {
                Some((comment, length)) => (comment, length, false),
                None => {
                    let (next, length) = code_step(language, text, index);
                    (next, length, code)
                }
            },
            State::LineComment => (state, 1, false),
            State::BlockComment { depth } => {
                if language == Language::Rust && rest.starts_with(b"/*") {
                    (State::BlockComment { depth: depth + 1 }, 2, false)
                } else if rest.starts_with(b"*/") {
                    (if depth == 1 { State::Code } else { State::BlockComment { depth: depth - 1 } }, 2, false)
                } else {
                    (state, 1, false)
                }
            }
            State::LongComment { level } => match long_bracket_level(rest, b']') {
                Some(found) if found == level => (State::Code, level + 2, false),
                _ => (state, 1, false),
            },
            State::LongString { level } => match long_bracket_level(rest, b']') {
                Some(found) if found == level => (State::Code, level + 2, true),
                _ => (state, 1, code),
            },
            State::Quoted { quote, escaped: true } => (State::Quoted { quote, escaped: false }, 1, code),
            State::Quoted { quote, escaped: false } if byte == b'\\' => {
                (State::Quoted { quote, escaped: true }, 1, true)
            }
            State::Quoted { quote, escaped: false } if byte == quote => (State::Code, 1, true),
            State::Quoted { .. } => (state, 1, code),
            State::RawRust { hashes } => {
                let closed =
                    byte == b'"' && rest[1..].iter().take(hashes).filter(|byte| **byte == b'#').count() == hashes;
                if closed { (State::Code, 1 + hashes, true) } else { (state, 1, code) }
            }
            State::RawC { delimiter_start, delimiter_length } => {
                let delimiter = &bytes[delimiter_start..delimiter_start + delimiter_length];
                let closed =
                    byte == b')' && rest[1..].starts_with(delimiter) && rest.get(1 + delimiter_length) == Some(&b'"');
                if closed { (State::Code, delimiter_length + 2, true) } else { (state, 1, code) }
            }
        };
        line_has_code |= is_code;
        state = next;
        index += length;
    }
    if bytes.last().is_some_and(|byte| *byte != b'\n') {
        lines.push(line_has_code);
    }
    lines
}

// ---------------------------------------------------------------------------------------------------------- cfg(test)

/// Whether `predicate`, the argument of a `cfg`, holds only when `test` does.
fn predicate_is_test_only(predicate: &syn::Meta) -> bool {
    let arguments = |list: &syn::MetaList| {
        list.parse_args_with(syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated).ok()
    };
    match predicate {
        syn::Meta::Path(path) => path.is_ident("test"),
        syn::Meta::List(list) if list.path.is_ident("all") => {
            arguments(list).is_some_and(|arguments| arguments.iter().any(predicate_is_test_only))
        }
        syn::Meta::List(list) if list.path.is_ident("any") => arguments(list)
            .is_some_and(|arguments| !arguments.is_empty() && arguments.iter().all(predicate_is_test_only)),
        _ => false,
    }
}

fn attribute_is_test_only(attribute: &syn::Attribute) -> bool {
    attribute.path().is_ident("cfg")
        && attribute.parse_args::<syn::Meta>().is_ok_and(|predicate| predicate_is_test_only(&predicate))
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
    attributes.iter().find(|attribute| attribute.path().is_ident("path")).and_then(|attribute| match &attribute.meta {
        syn::Meta::NameValue(syn::MetaNameValue {
            value: syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(path), .. }),
            ..
        }) => Some(path.value()),
        _ => None,
    })
}

/// An out-of-line module a file declares: the files it may load, each with its own module directory, in the order rustc
/// tries them, and whether it is compiled only under `cfg(test)`.
#[derive(Clone)]
struct ModuleDeclaration {
    candidates: Vec<(String, ModuleDirectory)>,
    test_only: bool,
}

/// One Rust file's syntax as Line budgets reads it: whether its inner `cfg` compiles the whole file only under `test`,
/// the first and last line, 1-based, of every item, associated item and foreign item compiled only under `cfg(test)`,
/// and the out-of-line modules it declares.
struct RustItems {
    test_only_file: bool,
    directory: ModuleDirectory,
    inside_test: bool,
    test_lines: Vec<(usize, usize)>,
    modules: Vec<ModuleDeclaration>,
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
            self.test_lines.push((span.start().line, span.end().line));
        }
        let outer = self.inside_test;
        self.inside_test |= test_only;
        visit(self);
        self.inside_test = outer;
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
            let candidates = match path {
                Some(path) => {
                    let file = path_join(&self.directory.directory, &path);
                    let directory = file.rsplit_once('/').map_or("", |(directory, _)| directory).to_owned();
                    vec![(file, ModuleDirectory { directory, relative: None })]
                }
                None => {
                    let parent = self.directory.modules_directory();
                    let own_directory = path_join(&parent, &name);
                    vec![
                        (
                            path_join(&parent, &format!("{name}.rs")),
                            ModuleDirectory { directory: parent, relative: Some(name) },
                        ),
                        (
                            path_join(&own_directory, "mod.rs"),
                            ModuleDirectory { directory: own_directory, relative: None },
                        ),
                    ]
                }
            };
            self.modules.push(ModuleDeclaration { candidates, test_only: self.inside_test });
            return;
        }
        let directory = path_join(&self.directory.modules_directory(), path.as_deref().unwrap_or(&name));
        let outer = std::mem::replace(&mut self.directory, ModuleDirectory { directory, relative: None });
        syn::visit::visit_item_mod(self, module);
        self.directory = outer;
    }
}

/// The sources compiled only as test-only modules, declared under `cfg(test)` directly or through their own modules:
/// indices into `sources`, whose Rust files `parsed` holds, those that parse, in the same order.
fn test_module_sources(sources: &[Source], parsed: &[Option<(syn::File, RustItems)>]) -> BTreeSet<usize> {
    let index_of: BTreeMap<&str, usize> =
        sources.iter().enumerate().map(|(index, source)| (source.path.as_str(), index)).collect();
    let mut pending: Vec<ModuleDeclaration> = parsed
        .iter()
        .flatten()
        .flat_map(|(_, items)| items.modules.iter().filter(|module| module.test_only).cloned())
        .collect();
    let mut test_modules = BTreeSet::new();
    while let Some(module) = pending.pop() {
        // A module file outside the counted sources holds nothing to leave out.
        let Some((index, directory)) = module
            .candidates
            .into_iter()
            .find_map(|(path, directory)| index_of.get(path.as_str()).map(|index| (*index, directory)))
        else {
            continue;
        };
        if test_modules.insert(index)
            && let Some((file, _)) = &parsed[index]
        {
            pending.extend(RustItems::collect(file, directory, true).modules);
        }
    }
    test_modules
}

/// The code lines of one source, Line budgets' count, less the lines `test_lines` names.
fn code_lines_count(language: Language, text: &str, test_lines: &[(usize, usize)]) -> usize {
    let mut lines = code_lines_mark(language, text);
    for (first, last) in test_lines {
        let range = first.saturating_sub(1).min(lines.len())..(*last).min(lines.len());
        lines[range].fill(false);
    }
    lines.into_iter().filter(|code| *code).count()
}

// -------------------------------------------------------------------------------------------------------- components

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
        let budget = row.get("lines").and_then(toml::Value::as_integer).and_then(|lines| usize::try_from(lines).ok());
        let paths: Option<Vec<String>> = row
            .get("paths")
            .and_then(toml::Value::as_array)
            .and_then(|paths| paths.iter().map(|path| path.as_str().map(str::to_owned)).collect());
        let (Some(budget), Some(paths)) = (budget, paths) else {
            failures.push(STEP, format!("component.{name}"), "needs lines, a count, and paths, a list of globs");
            continue;
        };
        for path in paths.iter().filter(|path| !counted_glob(path)) {
            failures.push(
                STEP,
                format!("component.{name}"),
                format!("path {path} is outside what Line budgets counts"),
            );
        }
        components.push(Component { name: name.clone(), budget, paths });
    }
    // The order decides which row takes a crate's unnamed `build.rs` and `src/lib.rs`, so each row needs a header line
    // to be found at; a header written in a comment or a value is no header.
    let lines: Vec<&str> = text.lines().collect();
    let mut positioned = Vec::new();
    for component in components {
        let header = format!("[component.{}]", component.name);
        match lines.iter().position(|line| crate::table_header_is(line) && line.trim_start().starts_with(&header)) {
            Some(position) => positioned.push((position, component)),
            None => failures.push(
                STEP,
                format!("component.{}", component.name),
                format!("needs its own [component.{}] header, not a dotted or quoted key", component.name),
            ),
        }
    }
    failures.into_result()?;
    positioned.sort_by_key(|(position, _)| *position);
    Ok(positioned.into_iter().map(|(_, component)| component).collect())
}

/// Whether a glob names paths under a counted tree and outside the excluded ones.
fn counted_glob(glob: &str) -> bool {
    COUNTED_ROOTS.iter().any(|(root, _)| path_is_under(glob, root))
        && !EXCLUDED_ROOTS.iter().any(|root| path_is_under(glob, root))
}

fn glob_matches(glob: &str, path: &str) -> bool {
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

/// The component holding `path`: the one row whose globs match it, or, for a crate's `build.rs` or crate root
/// `src/lib.rs` that no row names, the first row naming a path of its crate.
fn component_of(components: &[Component], path: &str) -> Result<usize, String> {
    let matching: Vec<usize> = (0..components.len())
        .filter(|index| components[*index].paths.iter().any(|glob| glob_matches(glob, path)))
        .collect();
    match matching.as_slice() {
        [index] => Ok(*index),
        [first, second, ..] => {
            Err(format!("is in components {} and {}", components[*first].name, components[*second].name))
        }
        [] => {
            let crate_file = path
                .strip_prefix("crates/")
                .and_then(|rest| rest.split_once('/'))
                .filter(|(_, file)| matches!(*file, "build.rs" | "src/lib.rs"));
            crate_file
                .and_then(|(crate_name, _)| {
                    let crate_root = format!("crates/{crate_name}/");
                    components
                        .iter()
                        .position(|component| component.paths.iter().any(|glob| glob.starts_with(&crate_root)))
                })
                .ok_or_else(|| "belongs to no component".to_owned())
        }
    }
}

// ----------------------------------------------------------------------------------------------------------- sources

/// A counted source file, its path relative to the root with `/` between names.
struct Source {
    path: String,
    text: String,
}

fn directory_walk(root: &Path, relative: &str, sources: &mut Vec<Source>, failures: &mut Failures) {
    let entries = match fs::read_dir(root.join(relative)) {
        Ok(entries) => entries,
        Err(error) => {
            failures.push(STEP, relative, error);
            return;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                failures.push(STEP, relative, error);
                continue;
            }
        };
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            failures.push(STEP, relative, format!("holds {:?}, a name that is not UTF-8", entry.file_name()));
            continue;
        };
        let path = format!("{relative}/{name}");
        match entry.file_type() {
            Ok(kind) if kind.is_dir() && EXCLUDED_ROOTS.contains(&path.as_str()) => {}
            Ok(kind) if kind.is_dir() && root.join(&path).join(".git").exists() => {
                failures.push(STEP, &path, "is a nested git repository, whose sources HEAD does not hold");
            }
            Ok(kind) if kind.is_dir() => directory_walk(root, &path, sources, failures),
            Ok(kind) if kind.is_symlink() && (language_of(&path).is_some() || root.join(&path).is_dir()) => {
                failures.push(STEP, &path, "is a symbolic link; only regular files and directories are counted");
            }
            Ok(kind) if kind.is_file() && language_of(&path).is_some() => match fs::read_to_string(root.join(&path)) {
                Ok(text) => sources.push(Source { path, text }),
                Err(error) => failures.push(STEP, &path, error),
            },
            Ok(_) => {}
            Err(error) => failures.push(STEP, &path, error),
        }
    }
}

/// Every counted source under `root`, sorted by path.
fn sources_walk(root: &Path) -> (Vec<Source>, Failures) {
    let mut sources = Vec::new();
    let mut failures = Failures::default();
    for (counted_root, _) in COUNTED_ROOTS {
        if root.join(counted_root).is_dir() {
            directory_walk(root, counted_root, &mut sources, &mut failures);
        }
    }
    sources.sort_by(|left, right| left.path.cmp(&right.path));
    (sources, failures)
}

/// The output of `git <arguments>`, a failure when git does not start.
fn git_output(arguments: &[&str]) -> Result<std::process::Output, Failures> {
    Command::new("git").args(arguments).output().map_err(|error| Failures::one(STEP, "git", error))
}

/// A failure of the git command `command` that exited with `output`.
fn git_failure(command: &str, output: &std::process::Output) -> Failures {
    let message = String::from_utf8_lossy(&output.stderr);
    let message = message.lines().next().unwrap_or("printed nothing");
    Failures::one(STEP, format!("git {command}"), format!("exits with {}: {message}", output.status))
}

/// The counted paths of `git ls-tree -r -z HEAD`'s output, `<mode> <type> <object>\t<path>\0` each: regular files
/// only, as the walk counts, so a symbolic link or a submodule is left to the walk to refuse.
fn head_listing_paths(listing: &str) -> Result<Vec<String>, String> {
    let mut paths = Vec::new();
    for entry in listing.split('\0').filter(|entry| !entry.is_empty()) {
        let Some((mode, path)) = entry.split_once('\t').and_then(|(meta, path)| Some((meta.split_once(' ')?.0, path)))
        else {
            return Err(format!("prints {entry:?}, which is no tree entry"));
        };
        if matches!(mode, "100644" | "100755") && language_of(path).is_some() {
            paths.push(path.to_owned());
        }
    }
    Ok(paths)
}

/// Every counted source of the `HEAD` commit, or `None` outside a repository or before its first commit.
fn sources_head() -> Result<Option<Vec<Source>>, Failures> {
    if !git_output(&["rev-parse", "--git-dir"])?.status.success() {
        return Ok(None);
    }
    let head = git_output(&["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])?;
    match head.status.code() {
        Some(0) => {}
        // `--verify --quiet` exits with 1, printing nothing, when the name resolves to no commit.
        Some(1) => return Ok(None),
        _ => return Err(git_failure("rev-parse", &head)),
    }
    let roots: Vec<&str> = COUNTED_ROOTS.iter().map(|(root, _)| *root).collect();
    let listing = git_output(&[&["ls-tree", "-r", "-z", "HEAD", "--"][..], &roots].concat())?;
    if !listing.status.success() {
        return Err(git_failure("ls-tree", &listing));
    }
    let listing = String::from_utf8(listing.stdout)
        .map_err(|_| Failures::one(STEP, "git ls-tree", "prints a path that is not UTF-8"))?;
    let paths = head_listing_paths(&listing).map_err(|message| Failures::one(STEP, "git ls-tree", message))?;
    let objects = head_objects_read(&paths)?;
    head_objects_parse(paths, &objects).map(Some).map_err(|message| Failures::one(STEP, "git cat-file", message))
}

/// `git cat-file --batch`'s output for each of `paths` at `HEAD`; the child is waited on whatever fails.
fn head_objects_read(paths: &[String]) -> Result<Vec<u8>, Failures> {
    let failure = |message: String| Failures::one(STEP, "git cat-file", message);
    let mut batch = Command::new("git")
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| failure(error.to_string()))?;
    let requests: String = paths.iter().map(|path| format!("HEAD:{path}\n")).collect();
    let (input, stdout) = (batch.stdin.take(), batch.stdout.take());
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
fn head_objects_parse(paths: Vec<String>, mut output: &[u8]) -> Result<Vec<Source>, String> {
    let mut sources = Vec::with_capacity(paths.len());
    for path in paths {
        let malformed = || format!("prints no blob for {path}");
        let header_end = output.iter().position(|byte| *byte == b'\n').ok_or_else(malformed)?;
        let header = std::str::from_utf8(&output[..header_end]).map_err(|_| malformed())?;
        let size: usize = match header.split(' ').collect::<Vec<_>>().as_slice() {
            [_, "blob", size] => size.parse().map_err(|_| malformed())?,
            _ => return Err(malformed()),
        };
        let body = output.get(header_end + 1..header_end + 1 + size).ok_or_else(malformed)?;
        if output.get(header_end + 1 + size) != Some(&b'\n') {
            return Err(malformed());
        }
        let text = String::from_utf8(body.to_vec()).map_err(|_| format!("prints {path}, which is not UTF-8"))?;
        sources.push(Source { path, text });
        output = &output[header_end + 2 + size..];
    }
    Ok(sources)
}

// ------------------------------------------------------------------------------------------------------------ report

/// Each component's code lines over `sources`, with a failure for each source that does not parse or belongs to no
/// one component.
fn components_count(components: &[Component], sources: &[Source]) -> (Vec<usize>, Failures) {
    let mut failures = Failures::default();
    let parsed: Vec<Option<(syn::File, RustItems)>> = sources
        .iter()
        .map(|source| {
            if language_of(&source.path) != Some(Language::Rust) {
                return None;
            }
            match syn::parse_file(&source.text) {
                Ok(file) => {
                    let items = RustItems::collect(&file, ModuleDirectory::of_path(&source.path), false);
                    Some((file, items))
                }
                Err(error) => {
                    failures.push(STEP, &source.path, format!("does not parse: {error}"));
                    None
                }
            }
        })
        .collect();
    let test_modules = test_module_sources(sources, &parsed);
    let mut counts = vec![0; components.len()];
    for (index, source) in sources.iter().enumerate() {
        let Some(language) = language_of(&source.path) else {
            continue;
        };
        // A source that does not parse has failed already; a test-only module or file counts nowhere and needs no
        // component.
        let test_only = match &parsed[index] {
            Some((_, items)) => items.test_only_file || test_modules.contains(&index),
            None => language == Language::Rust,
        };
        if test_only {
            continue;
        }
        let component = match component_of(components, &source.path) {
            Ok(component) => component,
            Err(message) => {
                failures.push(STEP, &source.path, message);
                continue;
            }
        };
        let test_lines = parsed[index].as_ref().map_or(&[][..], |(_, items)| &items.test_lines);
        counts[component] += code_lines_count(language, &source.text, test_lines);
    }
    (counts, failures)
}

/// The report of `cargo xtask lines`: a line per component, and a `ci: lines` line for each component whose count
/// differs from `head`'s; with a failure for each component past its budget.
fn lines_report(components: &[Component], sources: &[Source], head: Option<&[Source]>) -> (String, Failures) {
    let (counts, mut failures) = components_count(components, sources);
    let head_counts = head.map(|head| components_count(components, head).0);
    let mut report = String::new();
    for (index, component) in components.iter().enumerate() {
        let (name, budget, count) = (&component.name, component.budget, counts[index]);
        // Writing to a String cannot fail.
        let _ = writeln!(report, "lines {name} {count} of {budget}");
        if let Some(before) =
            head_counts.as_ref().map(|head_counts| head_counts[index]).filter(|before| *before != count)
        {
            let _ = writeln!(report, "ci: lines {name} {before} to {count} of {budget}");
        }
        if count > budget {
            failures.push(STEP, name, format!("{count} over {budget}"));
        }
    }
    (report, failures)
}

/// The report and failures of the tree at `root` against its `benches/budgets.toml`, the counts compared with `head`'s.
fn lines_check(root: &Path, head: Option<&[Source]>) -> (String, Failures) {
    let components = fs::read_to_string(root.join(BUDGETS_PATH))
        .map_err(|error| Failures::one(STEP, BUDGETS_PATH, error))
        .and_then(|text| components_parse(&text));
    let components = match components {
        Ok(components) => components,
        Err(failures) => return (String::new(), failures),
    };
    let (sources, mut failures) = sources_walk(root);
    let (report, report_failures) = lines_report(&components, &sources, head);
    failures.lines.extend(report_failures.lines);
    (report, failures)
}

/// `lines` counts each component's code lines, fails each one past its budget and reports each change against `HEAD`.
pub fn lines_run(arguments: &[String]) -> Result<(), Failures> {
    if let Some(argument) = arguments.first() {
        return Err(Failures::one("xtask", STEP, format!("unknown argument {argument}")));
    }
    let (head, head_failures) = match sources_head() {
        Ok(head) => (head, Failures::default()),
        Err(failures) => (None, failures),
    };
    let (report, mut failures) = lines_check(Path::new("."), head.as_deref());
    failures.lines.extend(head_failures.lines);
    std::io::stdout().lock().write_all(report.as_bytes()).map_err(|error| Failures::one("xtask", "stdout", error))?;
    failures.into_result()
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
        let (report, failures) = lines_check(&root, None);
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
        let (report, failures) = lines_check(&root, None);
        assert_eq!(report, "lines harness 3 of 3\n");
        assert!(failures.lines.is_empty(), "{:?}", failures.lines);
        fs::remove_dir_all(root).expect("the fixture is removed");
    }

    #[test]
    fn rust_comments_and_blank_lines_do_not_count() {
        let text = "//! Module.\n\n/// Item.\nfn a() {} // trailing\n   \n/* one\n /* nested */\n still */\n\
                    /* closed */ fn b() {}\n//\tindented\n\t\n";
        assert_eq!(
            code_lines_mark(Language::Rust, text),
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
        let (report, failures) = lines_report(&rows, &sources, None);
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
        let (report, failures) = lines_check(&root, None);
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
        let (report, failures) = lines_check(&root, None);
        assert_eq!(report, "lines harness 0 of 3\n");
        assert_eq!(failures.lines, ["ci: FAIL lines crates/other/src/kept.rs belongs to no component"]);
        fs::remove_dir_all(root).expect("the fixture is removed");
    }

    #[test]
    fn module_files_resolve_as_rustc_does() {
        let modules = |path: &str, text: &str| {
            let file = syn::parse_file(text).expect("the fixture parses");
            let items = RustItems::collect(&file, ModuleDirectory::of_path(path), false);
            items.modules.into_iter().map(|module| module.candidates[0].0.clone()).collect::<Vec<_>>()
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
        assert_eq!(code_lines_mark(Language::C, text), [false, false, true, true, true, true, true]);
        let numbers = "int n = 1'000'000; // a\n// b\nlong h = 0xFF'FF; /* c */\n/* d */\n\
                       double e = 1.5e+3'0; char u = u8'x';\n// e\n";
        assert_eq!(code_lines_mark(Language::C, numbers), [true, false, true, false, true, false]);
        let unclosed = "#error don't\n// a\nchar *s = \"one\\\n// two\";\n";
        assert_eq!(code_lines_mark(Language::C, unclosed), [true, false, true, true]);
    }

    #[test]
    fn lua_comments_and_long_strings() {
        let text = "-- a\n--[==[ b\n]] still\n]==] local x = 1\nlocal s = [[\n-- kept\n]]\nlocal t = '--'\n--[[ c ]]\n";
        assert_eq!(code_lines_mark(Language::Lua, text), [false, false, false, true, true, true, true, true, false]);
        assert_eq!(code_lines_mark(Language::Lua, "local s = 'it\n-- a\n"), [true, false]);
    }

    #[test]
    fn query_comments() {
        let text = "; a\n(identifier) @variable\n\"; kept\" @string ; trailing\n\n";
        assert_eq!(code_lines_mark(Language::Query, text), [false, true, true, false]);
    }

    #[test]
    fn counted_paths_follow_line_budgets() {
        assert_eq!(language_of("crates/harness/src/sim.rs"), Some(Language::Rust));
        assert_eq!(language_of("crates/nya_native/src/shim.cpp"), Some(Language::C));
        assert_eq!(language_of("editors/nvim/lua/nya.lua"), Some(Language::Lua));
        assert_eq!(language_of("editors/nvim/queries/nya/highlights.scm"), Some(Language::Query));
        for path in [
            "editors/nvim/test/run.lua",
            "editors/tree-sitter-nya/queries/highlights.scm",
            "tests/checklist.rs",
            "xtask/src/main.rs",
            "crates/cli/Cargo.toml",
            "crates/cli/src/plugin.lua",
            "editors/nvim/lua/build.rs",
        ] {
            assert_eq!(language_of(path), None, "{path}");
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
        let (sources, failures) = sources_walk(&root);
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
        let (sources, failures) = sources_walk(&root);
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
    fn head_listing_keeps_regular_files_only() {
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
            head_listing_paths(&listing).as_deref(),
            Ok(&["crates/a/src/lib.rs", "crates/a/src/run.rs", "crates/a/src/tab\tname.rs"].map(str::to_owned)[..])
        );
        assert!(head_listing_paths("crates/a/src/lib.rs\0").is_err());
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
        assert_eq!(component_of(&rows, "crates/cli/build.rs"), Ok(0));
        assert_eq!(component_of(&rows, "crates/cli/src/lib.rs"), Ok(0));
        assert_eq!(component_of(&rows, "crates/cli/src/runner.rs"), Ok(1));
        assert_eq!(component_of(&rows, "crates/cli/src/other.rs"), Err("belongs to no component".to_owned()));
        assert_eq!(component_of(&rows, "crates/lsp/build.rs"), Err("belongs to no component".to_owned()));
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
        assert_eq!(component_of(&rows, "crates/cli/src/lib.rs"), Ok(0));
    }

    #[test]
    fn a_file_in_two_components_fails() {
        let rows = components(
            "[component.a]\nlines = 9\npaths = [\"crates/a/src/**\"]\n\
             [component.b]\nlines = 9\npaths = [\"crates/a/src/x.rs\"]\n",
        );
        let sources = [Source { path: "crates/a/src/x.rs".to_owned(), text: "fn x() {}\n".to_owned() }];
        let (_, failures) = lines_report(&rows, &sources, None);
        assert_eq!(failures.lines, ["ci: FAIL lines crates/a/src/x.rs is in components a and b"]);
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
    fn a_change_against_head_is_reported() {
        let rows = components(BUDGETS);
        let source = |text: &str| Source { path: "crates/harness/src/sim.rs".to_owned(), text: text.to_owned() };
        let head = [source("fn a() {}\n")];
        let (report, failures) = lines_report(&rows, &[source("fn a() {}\nfn b() {}\n")], Some(&head));
        assert_eq!(report, "lines harness 2 of 3\nci: lines harness 1 to 2 of 3\n");
        assert!(failures.lines.is_empty());
        let (unchanged, _) = lines_report(&rows, &head, Some(&head));
        assert_eq!(unchanged, "lines harness 1 of 3\n");
    }

    #[test]
    fn head_objects_parse_in_order() {
        let output = b"1111 blob 3\nab\n\n2222 blob 0\n\n";
        let sources = head_objects_parse(vec!["crates/a/src/a.rs".to_owned(), "crates/a/src/b.rs".to_owned()], output)
            .expect("the batch output parses");
        assert_eq!(sources[0].text, "ab\n");
        assert_eq!(sources[1].text, "");
        let path = || vec!["crates/a/src/a.rs".to_owned()];
        assert_eq!(
            head_objects_parse(path(), b"x missing\n").err().as_deref(),
            Some("prints no blob for crates/a/src/a.rs")
        );
        assert!(head_objects_parse(path(), b"1111 blob 9\nab\n").is_err());
        assert!(head_objects_parse(path(), b"1111 blob 2\nab").is_err());
        assert!(head_objects_parse(path(), b"1111 blob 1\n\xff\n").is_err());
    }

    #[test]
    fn the_repository_budgets_hold_every_line_budgets_row() {
        let text = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(BUDGETS_PATH))
            .expect("benches/budgets.toml reads");
        let rows = components(&text);
        let total: usize = rows.iter().filter(|row| row.name != "neovim").map(|row| row.budget).sum();
        assert_eq!(rows.len(), 24);
        assert_eq!(total, 143_500);
    }
}
