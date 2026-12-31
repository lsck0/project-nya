//! `nya bind`, R-227, R-304: a C header to the `.ni` interface of its library, once per target of R-012. The linked
//! clang reads the header through `nya_native::clang` into flat tables, one job per target, and this module writes the
//! declarations out of them: whole upstream names, every size and offset clang's own, and nothing left out silently. A
//! declaration no `.ni` can hold is a warning at its name.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::io;
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use frontend::diagnostic::{Code, Diagnostic, FileId, Severity, Span};
use frontend::format::tree_layout;
use frontend::lang::{self, Scalar};
use frontend::loader::{file_read, path_normalize};
use frontend::outline::outline_read;
use frontend::syntax::{TokenKind, parse};
use harness::crash::panic_resume;
use harness::jobs::{Executor, map};
use harness::log::Level;
use harness::meter::{Owner, owner_enter};
use harness::sim::{FileSystem, Platform};
use nya_native::clang::{
    self, C_LIBRARY_HEADERS, Enum, Field, Function, Header, HeaderFile, Macro, MacroKind, NONE, Obstacle, Record,
    Symbol, Text, Type, TypeKind, WRAPPER_PREFIX, header_read,
};
use serde_json::{Map, Value};

/// Clang's own headers, `stdint.h` among them, for a simulated file system that holds them.
pub use nya_native::clang::CLANG_HEADERS;

/// The directory `nya bind` writes under, R-227, and the extension of what it writes.
pub const INTERFACE_DIRECTORY: &str = "vendor";
pub const INTERFACE_EXTENSION: &str = "ni";
/// The extension of the C file that gives the header's inline functions names a linker sees.
pub const WRAPPERS_EXTENSION: &str = "inline.c";
/// The prelude this compiler ships.
const PRELUDE: &str = include_str!("../../../lib/language/core.nl");
/// The name of the directory a `<...>` include resolves against.
const INCLUDE_DIRECTORY: &str = "include";
/// The longest line of a comment the binder writes.
const LINE_WIDTH: usize = 120;
/// Past this alignment no struct crosses a C call by value, R-303.
const VALUE_ALIGN_MAX: u64 = 16;
/// The bits of an `unsigned int`, the unit a bit-field never crosses the end of.
const BITS_UNIT: u64 = 32;
/// The longest type written out: typedefs outside the include root can double one at each step.
const TYPE_BYTES_MAX: usize = 4096;

// ----------------------------------------------------------------------------------------------------------- targets

/// A target of R-012 as clang knows it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Target {
    pub pair: &'static str,
    triple: &'static str,
    /// The C library headers a header may include beside clang's own, `None` where `nya` has none for the target.
    c_library: Option<&'static str>,
}

const fn target(pair: &'static str, triple: &'static str) -> Target {
    Target { pair, triple, c_library: None }
}

/// Every target, in the order that decides between two bindings shared by equally many.
pub const TARGETS: &[Target] = &[
    // temporary(devenv_c_headers): until P8
    Target { c_library: Some(C_LIBRARY_HEADERS), ..target("x86_64-linux", "x86_64-unknown-linux-gnu") },
    target("aarch64-linux", "aarch64-unknown-linux-gnu"),
    target("riscv64-linux", "riscv64-unknown-linux-gnu"),
    target("x86_64-none", "x86_64-unknown-none-elf"),
    target("aarch64-none", "aarch64-unknown-none-elf"),
    target("riscv64-none", "riscv64-unknown-none-elf"),
    target("aarch64-android", "aarch64-unknown-linux-android"),
    target("x86_64-android", "x86_64-unknown-linux-android"),
    target("riscv64-android", "riscv64-unknown-linux-android"),
    target("x86_64-windows", "x86_64-w64-windows-gnu"),
    target("aarch64-windows", "aarch64-w64-windows-gnu"),
    target("wasm64-web", "wasm64-unknown-unknown"),
];

/// What clang's driver spells out of `riscv64-android`'s processor, each extension that another implies too.
const ANDROID_RISCV_FEATURES: &[&str] = &[
    "+m",
    "+a",
    "+f",
    "+d",
    "+c",
    "+b",
    "+v",
    "+zba",
    "+zbb",
    "+zbs",
    "+zve32f",
    "+zve32x",
    "+zve64d",
    "+zve64f",
    "+zve64x",
    "+zvl128b",
    "+zvl32b",
    "+zvl64b",
    "+unaligned-scalar-mem",
    "+unaligned-vector-mem",
];

impl Target {
    /// `clang -cc1`'s arguments for a header whose `<...>` includes resolve against `include_root`: the language a C
    /// compiler reads by default, clang's resource headers and the target's C library, and nothing of the machine's.
    pub fn clang_arguments(&self, include_root: &str) -> Vec<String> {
        let mut arguments: Vec<String> = ["-triple", self.triple, "-fsyntax-only", "-x", "c", "-std=gnu17", "-w"]
            .into_iter()
            .chain(["-ferror-limit", "0", "-fgnuc-version=4.2.1", "-nostdsysteminc", "-I", include_root])
            // Its search for a name like an unknown one takes the square of the name's length.
            .chain(["-internal-isystem", CLANG_HEADERS, "-disable-pragma-debug-crash", "-fno-spell-checking"])
            .map(str::to_owned)
            .collect();
        // What `clang` tells `-cc1` of each target's processor and `char`.
        let (architecture, system) = self.pair.split_once('-').unwrap_or((self.pair, ""));
        let (own, features): (&[&str], &[&str]) = match (architecture, system) {
            ("x86_64", "android") => (&["-target-cpu", "x86-64"], &["+sse4.2", "+popcnt", "+cx16"]),
            ("x86_64", _) => (&["-target-cpu", "x86-64"], &[]),
            ("aarch64", _) => (&["-target-abi", "aapcs"], &["+v8a", "+fp-armv8", "+neon"]),
            ("riscv64", "android") => (&["-target-abi", "lp64d"], ANDROID_RISCV_FEATURES),
            ("riscv64", _) => (&["-target-abi", "lp64d"], &["+m", "+a", "+f", "+d", "+c"]),
            _ => (&["-target-cpu", "generic"], &[]),
        };
        let features = features.iter().flat_map(|name| ["-target-feature", name]);
        arguments.extend(own.iter().copied().chain(features).map(str::to_owned));
        if matches!(architecture, "aarch64" | "riscv64") && system != "windows" {
            arguments.push("-fno-signed-char".to_owned());
        }
        match self.c_library {
            Some(headers) => arguments.extend(["-internal-externc-isystem", headers].map(str::to_owned)),
            None => arguments.push("-ffreestanding".to_owned()),
        }
        arguments
    }
}

// ------------------------------------------------------------------------------------------------------------- files

#[derive(Clone)]
enum Known {
    Missing,
    Directory,
    File(Arc<[u8]>),
}

/// The files of one bind, each read once and shared by every target, so all of them see one state of the disk.
/// `main`, the header itself, alone may be a pipe, as a shell's `<(...)` is.
struct HeaderFiles {
    files: Arc<dyn FileSystem>,
    main: String,
    known: Mutex<Read>,
}

#[derive(Default)]
struct Read {
    paths: BTreeMap<String, Known>,
    /// The first file that exists and did not read.
    failed: Option<(String, io::Error)>,
    bytes: u64,
    cache_hits: u64,
}

impl HeaderFiles {
    fn find(&self, path: &str) -> HeaderFile {
        let mut read = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        let known = match read.paths.get(path) {
            Some(known) => {
                let known = known.clone();
                read.cache_hits += 1;
                known
            }
            None => {
                let is_main = path == self.main;
                let files = self.files.as_ref();
                let bytes = if is_main { files.read(Path::new(path)) } else { file_read(files, Path::new(path)) };
                let known = match bytes {
                    Ok(bytes) => Known::File(bytes.into()),
                    Err(_) if files.read_dir(Path::new(path)).is_ok() => Known::Directory,
                    Err(error) if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => {
                        Known::Missing
                    }
                    Err(error) => {
                        read.failed.get_or_insert((path.to_owned(), error));
                        Known::Missing
                    }
                };
                if let Known::File(bytes) = &known {
                    read.bytes += bytes.len() as u64;
                }
                read.paths.insert(path.to_owned(), known.clone());
                known
            }
        };
        match known {
            Known::Missing => HeaderFile::Missing,
            Known::Directory => HeaderFile::Directory,
            Known::File(bytes) => HeaderFile::File(bytes),
        }
    }
}

// ----------------------------------------------------------------------------------------------------------- results

/// One file under `vendor/`, a `.ni` or the C file beside it, and its text.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Interface {
    pub file_name: String,
    pub text: String,
}

const _: () = assert!(size_of::<Interface>() == 48);

/// A header a diagnostic points into; its `FileId` is its index in `Binding::files`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct HeaderSource {
    pub path: String,
    pub bytes: Arc<[u8]>,
}

const _: () = assert!(size_of::<HeaderSource>() == 40);

/// What `nya bind` made of one header.
#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct Binding {
    /// The interface most targets share first, then one per target that differs, in `TARGETS`' order, each with the C
    /// file of the header's inline functions behind it when there are any; empty when an error stopped the bind.
    pub interfaces: Vec<Interface>,
    pub diagnostics: Vec<Diagnostic>,
    pub files: Vec<HeaderSource>,
    /// What each target binds and leaves out, for `-compiler_dump bind`.
    pub targets: Vec<TargetBinding>,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ItemKind {
    Function,
    Record,
    Enum,
    Alias,
    Constant,
    /// Left out, `TargetBinding::text_of` saying why.
    Skipped,
    /// Left out as a macro that is no constant, R-304, which only the dump tells.
    Valueless,
    /// Written, but not all C says of it, which the text says.
    Changed,
}

impl ItemKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Function => "function",
            Self::Record => "record",
            Self::Enum => "enum",
            Self::Alias => "alias",
            Self::Constant => "constant",
            Self::Skipped | Self::Valueless => "skipped",
            Self::Changed => "changed",
        }
    }
}

/// One C declaration: its place and the bytes of `TargetBinding::text` holding its `.ni` text or why it has none.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Item {
    /// Grows in include order.
    order: u32,
    /// A row of `TargetBinding::paths`, `NONE` for none, and the name's first byte there.
    file: u32,
    offset: u32,
    name_start: u32,
    name_length: u32,
    text_start: u32,
    text_length: u32,
    pub kind: ItemKind,
}

impl Item {
    /// Whether its text stands in the interface.
    fn is_written(&self) -> bool {
        !matches!(self.kind, ItemKind::Skipped | ItemKind::Valueless | ItemKind::Changed)
    }
}

const _: () = assert!(size_of::<Item>() == 32);

/// An error of clang's; `path` is empty where it names no file.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct HeaderError {
    pub path: String,
    pub offset: u32,
    pub message: String,
}

const _: () = assert!(size_of::<HeaderError>() == 56);

/// One target's binding as rows in declaration order.
#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct TargetBinding {
    pub pair: &'static str,
    text: String,
    paths: Vec<String>,
    pub items: Vec<Item>,
    /// The C definitions the inline functions are imported through, a line each.
    wrappers: String,
    /// The target is not bound when there is one.
    pub errors: Vec<HeaderError>,
}

const _: () = assert!(size_of::<TargetBinding>() == 136);

impl TargetBinding {
    pub fn name_of(&self, item: &Item) -> &str {
        &self.text[item.name_start as usize..][..item.name_length as usize]
    }

    pub fn text_of(&self, item: &Item) -> &str {
        &self.text[item.text_start as usize..][..item.text_length as usize]
    }

    /// The row's `dump` event fields and its line.
    pub fn dump(&self, item: &Item) -> (Map<String, Value>, String) {
        let fields = [
            ("target", self.pair),
            ("kind", item.kind.name()),
            ("name", self.name_of(item)),
            ("text", self.text_of(item).trim_end()),
        ];
        let line = fields.map(|(_, value)| value.replace('\n', " ")).join(" ");
        (fields.map(|(name, value)| (name.to_owned(), value.into())).into_iter().collect(), line)
    }

    fn text_add(&mut self, text: &str) -> (u32, u32) {
        let start = self.text.len() as u32;
        self.text.push_str(text);
        (start, text.len() as u32)
    }

    fn item_add(&mut self, symbol: Symbol, name: &str, kind: ItemKind, text: &str) {
        let (name_start, name_length) = self.text_add(name);
        let (text_start, text_length) = self.text_add(text);
        let Symbol { order, file, offset, .. } = symbol;
        self.items.push(Item { order, file, offset, name_start, name_length, text_start, text_length, kind });
    }

    /// The interface's declarations, a blank line around each of more than one line.
    fn body(&self) -> String {
        let mut body = String::new();
        let mut was_long = true;
        for item in self.items.iter().filter(|item| item.is_written()) {
            let text = self.text_of(item);
            let is_long = text.lines().nth(1).is_some();
            if is_long || was_long {
                body.push('\n');
            }
            body.push_str(text);
            was_long = is_long;
        }
        body
    }
}

/// Why nothing was bound before clang ran.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum BindError {
    /// The header's stem, or the name given for it, is the name of no `.ni` file, R-306.
    Name(String),
    /// A path clang cannot be given.
    Path(String),
}

impl std::fmt::Display for BindError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Name(stem) => {
                write!(
                    formatter,
                    "`{stem}` names no scope, which is a lowercase letter or `_`, then those and digits, no word \
                    of the language and no name that Windows reserves: `-name` gives another"
                )
            }
            Self::Path(path) => write!(formatter, "`{path}` is no path an `#include` can hold"),
        }
    }
}

impl std::error::Error for BindError {}

/// Whether Windows takes `name` for a device, R-306.
fn is_reserved_by_windows(name: &str) -> bool {
    let port = name.strip_prefix("com").or_else(|| name.strip_prefix("lpt"));
    matches!(name, "con" | "prn" | "aux" | "nul") || port.is_some_and(|port| matches!(port.as_bytes(), [b'1'..=b'9']))
}

/// The scope a header's binding states: the name given for it, else its file stem in lowercase, R-306.
fn scope_name(header: &Path, named: Option<&str>) -> Result<String, BindError> {
    let stem = match named {
        Some(name) => name.to_owned(),
        None => header.file_stem().unwrap_or_default().to_string_lossy().to_ascii_lowercase(),
    };
    let is_name = stem.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
        && !stem.starts_with(|first: char| first.is_ascii_digit())
        && !stem.is_empty()
        && !is_reserved_by_windows(&stem)
        && TokenKind::keyword(stem.as_bytes()).is_none();
    if is_name { Ok(stem) } else { Err(BindError::Name(stem)) }
}

/// The directory a `<...>` include resolves against: the nearest above the header named `include`, else its own, R-304.
fn include_root(header: &Path) -> &Path {
    let own = header.parent().unwrap_or(Path::new("/"));
    own.ancestors().find(|directory| directory.ends_with(INCLUDE_DIRECTORY)).unwrap_or(own)
}

/// Binds the header at the absolute path `header` for every target of R-012, as the scope of its stem.
pub fn header_bind(platform: &Platform, executor: &dyn Executor, header: &Path) -> Result<Binding, BindError> {
    header_bind_as(platform, executor, NamedHeader { path: header, name: None })
}

/// The absolute path of a header, and the scope to bind it as where that is not its stem.
pub struct NamedHeader<'header> {
    pub path: &'header Path,
    pub name: Option<&'header str>,
}

/// `header_bind` as the scope that is named.
pub fn header_bind_as(
    platform: &Platform,
    executor: &dyn Executor,
    NamedHeader { path: header, name: named }: NamedHeader<'_>,
) -> Result<Binding, BindError> {
    let _owner = owner_enter(Owner::Bind);
    let _span = harness::probe!("bind");
    // As clang names each file it asks for.
    let header = &path_normalize(platform.files.as_ref(), Path::new("/"), header);
    let stem = scope_name(header, named)?;
    let path_text = |path: &Path| match path.to_str() {
        Some(text) if !text.contains(['"', '\n', '\0']) => Ok(text.to_owned()),
        _ => Err(BindError::Path(path.display().to_string())),
    };
    let path = path_text(header)?;
    let root = path_text(include_root(header))?;
    let files = Arc::new(HeaderFiles { files: platform.files.clone(), main: path.clone(), known: Mutex::default() });
    let work = {
        let (files, path, root, stem) = (files.clone(), path.clone(), root, stem.clone());
        Arc::new(move |target: Target| target_bind(&target, &files, &path, &root, &stem))
    };
    let targets: Vec<TargetBinding> = map(executor, TARGETS.to_vec(), work)
        .into_iter()
        .map(|bound| bound.unwrap_or_else(|record| panic_resume(record)))
        .collect();
    let mut read = files.known.lock().unwrap_or_else(PoisonError::into_inner);
    harness::counter!("bind.targets", targets.len() as u64);
    harness::counter!("bind.bytes", read.bytes);
    harness::counter!("bind.cache_hits", read.cache_hits);
    let mut findings = Findings { read: &read.paths, binding: Binding::default(), seen: BTreeSet::new() };
    if let Some((failed, error)) = &read.failed {
        let file = findings.file_find(failed);
        findings.binding.diagnostics.push(Diagnostic::read_failed(file, failed, error));
        return Ok(findings.binding);
    }
    findings.targets_report(&targets, &path);
    let mut binding = findings.binding;
    read.paths.clear();
    drop(read);
    binding.interfaces = interfaces_write(&targets, &NamedHeader { path: header, name: named }, &stem);
    binding.targets = targets;
    Ok(binding)
}

/// Collects the targets' findings as diagnostics, one per place and message.
struct Findings<'read> {
    read: &'read BTreeMap<String, Known>,
    binding: Binding,
    seen: BTreeSet<(FileId, u32, String)>,
}

impl Findings<'_> {
    fn file_find(&mut self, path: &str) -> FileId {
        let files = &mut self.binding.files;
        let index = files.iter().position(|file| file.path == path).unwrap_or_else(|| {
            let bytes = match self.read.get(path) {
                Some(Known::File(bytes)) => bytes.clone(),
                _ => Arc::default(),
            };
            files.push(HeaderSource { path: path.to_owned(), bytes });
            files.len() - 1
        });
        FileId(index as u32)
    }

    fn add(&mut self, path: &str, offset: u32, diagnostic: Diagnostic, label: &str) {
        let file = self.file_find(path);
        if !self.seen.insert((file, offset, diagnostic.message.clone())) {
            return;
        }
        let bytes = &self.binding.files[file.0 as usize].bytes;
        let rest = bytes.get(offset as usize..).unwrap_or_default();
        let length = rest.iter().take_while(|byte| byte.is_ascii_alphanumeric() || **byte == b'_').count() as u32;
        self.binding.diagnostics.push(diagnostic.with_primary(Span::new(file, offset, offset + length), label));
    }

    fn header_error_add(&mut self, error: &HeaderError, header: &str, diagnostic: Diagnostic) {
        let path = if error.path.is_empty() { header } else { &error.path };
        self.add(path, error.offset, diagnostic, "clang stops here");
    }

    /// A header that compiles for no target is clang's errors; one that compiles for some is a warning naming the
    /// targets it does not and clang's first error there, and one per declaration left out of the others.
    fn targets_report(&mut self, targets: &[TargetBinding], header: &str) {
        let is_bound = targets.iter().any(|target| target.errors.is_empty());
        if !is_bound {
            for error in targets.iter().flat_map(|target| &target.errors) {
                self.header_error_add(error, header, Diagnostic::error(Code::HeaderInvalid, &error.message));
            }
        }
        let mut failed: BTreeMap<&HeaderError, Vec<&str>> = BTreeMap::new();
        for target in targets.iter().filter(|_| is_bound) {
            if let Some(error) = target.errors.first() {
                failed.entry(error).or_default().push(target.pair);
            }
        }
        for (error, pairs) in failed {
            let pairs = pairs.join(", ");
            let message = format!("the header does not compile for {pairs}: {}", error.message);
            let diagnostic = Diagnostic::new(Severity::Warning, Code::HeaderInvalid, message)
                .with_note(format!("the interface leaves out {pairs}"));
            self.header_error_add(error, header, diagnostic);
        }
        for target in targets {
            for item in &target.items {
                let (what, label) = match item.kind {
                    ItemKind::Skipped => ("not bound", "left out of the interface"),
                    ItemKind::Changed => ("bound, but not as C has it", "the interface says less"),
                    _ => continue,
                };
                let Some(path) = target.paths.get(item.file as usize) else { continue };
                let message = format!("`{}` is {what}: {}", target.name_of(item), target.text_of(item));
                self.add(
                    path,
                    item.offset,
                    Diagnostic::new(Severity::Warning, Code::DeclarationUnbound, message),
                    label,
                );
            }
        }
    }
}

/// The interface most targets share and one per target that differs, R-304.
fn interfaces_write(targets: &[TargetBinding], header: &NamedHeader<'_>, stem: &str) -> Vec<Interface> {
    let mut groups: Vec<((String, &str), Vec<&'static str>)> = Vec::new();
    for target in targets.iter().filter(|target| target.errors.is_empty()) {
        let body = (target.body(), target.wrappers.as_str());
        match groups.iter_mut().find(|(known, _)| *known == body) {
            Some((_, pairs)) => pairs.push(target.pair),
            None => groups.push((body, vec![target.pair])),
        }
    }
    // The first of the largest groups.
    let Some(common) = (0..groups.len()).rev().max_by_key(|&index| groups[index].1.len()) else { return Vec::new() };
    let included = header.path.strip_prefix(include_root(header.path)).unwrap_or(header.path).to_string_lossy();
    let mut command = format!("nya bind {}", header.path.file_name().unwrap_or_default().to_string_lossy());
    if let Some(name) = header.name {
        command = format!("{command} -name {name}");
    }
    let mut interfaces = Vec::new();
    let mut write = |name: &str, (body, wrappers): &(String, &str), pairs: &[&str]| {
        let origin = format!("Written by `{command}`, never by hand, for {}.", pairs.join(", "));
        let text = interface_format(&format!("{}scope {stem};\n{body}", comment_wrap("//!", &origin)), stem);
        interfaces.push(Interface { file_name: format!("{name}.{INTERFACE_EXTENSION}"), text });
        if !wrappers.is_empty() {
            let origin = format!("{origin} The header's inline functions, each under a name a linker sees.");
            let text = format!("{}#include \"{included}\"\n\n{wrappers}", comment_wrap("//", &origin));
            interfaces.push(Interface { file_name: format!("{name}.{WRAPPERS_EXTENSION}"), text });
        }
    };
    write(stem, &groups[common].0, &groups[common].1);
    for target in targets {
        for (binding, pairs) in groups.iter().enumerate().filter(|(index, _)| *index != common).map(|(_, group)| group)
        {
            if pairs.contains(&target.pair) {
                write(&format!("{stem}.{}", target.pair), binding, &[target.pair]);
            }
        }
    }
    interfaces
}

/// `text` as the lines of a comment, each opened by `mark`.
fn comment_wrap(mark: &str, text: &str) -> String {
    let mut lines = String::new();
    let mut line = mark.to_owned();
    for word in text.split(' ') {
        if line.len() + 1 + word.len() > LINE_WIDTH {
            lines.push_str(&line);
            lines.push('\n');
            line = mark.to_owned();
        }
        line.push(' ');
        line.push_str(word);
    }
    lines + &line + "\n"
}

/// The interface in the one style of R-004. The binder writes only what the grammar takes, so a refusal is its own bug.
fn interface_format(text: &str, stem: &str) -> String {
    let tree = parse(text.as_bytes(), FileId(0), stem);
    let formatted = tree_layout(&tree, text.as_bytes(), stem)
        .unwrap_or_else(|refusal| panic!("the interface of `{stem}` does not format: {refusal:?}\n{text}"));
    String::from_utf8(formatted).unwrap_or_else(|error| panic!("the interface of `{stem}` is not UTF-8: {error}"))
}

fn target_bind(target: &Target, files: &HeaderFiles, path: &str, root: &str, stem: &str) -> TargetBinding {
    let header = {
        let _span = harness::probe!("bind.read");
        header_read(path, root, &target.clang_arguments(root), &|path| files.find(path))
    };
    let file_path = |file: u32| header.files.get(file as usize).map_or("", |&path| header.text(path));
    let errors: Vec<HeaderError> = header
        .findings
        .iter()
        .map(|finding| HeaderError {
            path: file_path(finding.file).to_owned(),
            offset: finding.offset,
            message: header.text(finding.message).to_owned(),
        })
        .collect();
    let mut bound = TargetBinding { pair: target.pair, errors, ..TargetBinding::default() };
    if !bound.errors.is_empty() {
        harness::log!(
            Level::Info,
            "bind.target_failed",
            text = &format!("{}: {}", target.pair, bound.errors[0].message)
        );
        return bound;
    }
    let _span = harness::probe!("bind.write");
    bound.paths = (0..header.files.len()).map(|file| file_path(file as u32).to_owned()).collect();
    Writer::new(&header, stem, bound).write()
}

// ----------------------------------------------------------------------------------------------------------- writing

/// What a bound declaration needs of a record.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Reach {
    None,
    /// Only pointers to it, so its name is enough.
    Pointer,
    Value,
}

const _: () = assert!(size_of::<Reach>() == 1);

/// Why a type or a declaration has no `.ni` form.
type Unbound = String;

const WIDE_VALUE_REASON: &str = "its enum names a value of more than 64 bits";

struct Writer<'header> {
    header: &'header Header,
    library: &'header str,
    /// The scope's name of each function, typedef and constant, by its C name.
    ordinary_names: BTreeMap<&'header str, String>,
    /// The `.ni` name of each record, field, enum and enumerator, by row.
    record_names: Vec<String>,
    field_names: Vec<String>,
    enum_names: Vec<String>,
    enumerator_names: Vec<String>,
    /// The record whose field gave an unnamed record its name, else `NONE`.
    record_owners: Vec<u32>,
    record_reach: Vec<Reach>,
    enum_reached: Vec<bool>,
    /// The type behind every typedef of each type, and the flags of each on the way there.
    canonical_types: Vec<(u32, u8)>,
    /// The flags of the parts each type is written with, a bound typedef's being its own to tell.
    part_flags: Vec<u8>,
    /// Each type as the interface writes it.
    type_texts: Vec<Result<String, Unbound>>,
    /// By record: why its fields are written as bytes, whether C passes it by value by more than the interface tells
    /// of it or of one it holds, and whether `.{}` builds it.
    record_unplaced: Vec<Option<Unbound>>,
    record_is_untold: Vec<bool>,
    record_has_zero: Vec<bool>,
    /// The scope's declarations so far, by name.
    taken: BTreeMap<String, String>,
    bound: TargetBinding,
}

/// The fixed type a C library typedef stands for: its width is its meaning, whatever C type a target spells it with.
fn fixed_type(name: &str) -> Option<&'static str> {
    Some(match name {
        "int8_t" => "s8",
        "int16_t" => "s16",
        "int32_t" => "s32",
        "int64_t" | "intmax_t" | "intptr_t" | "ptrdiff_t" | "ssize_t" => "s64",
        "uint8_t" => "u8",
        "uint16_t" => "u16",
        "uint32_t" => "u32",
        "uint64_t" | "uintmax_t" | "uintptr_t" | "size_t" => "u64",
        _ => return None,
    })
}

/// A C scalar's type, R-304: C's number types are `language/core`'s own.
fn scalar_type(kind: TypeKind) -> Option<&'static str> {
    Some(match kind {
        TypeKind::Void => "void",
        TypeKind::Bool => "b8",
        TypeKind::Char => "c_char",
        TypeKind::SignedChar => "c_schar",
        TypeKind::UnsignedChar => "c_uchar",
        TypeKind::Short => "c_short",
        TypeKind::UnsignedShort => "c_ushort",
        TypeKind::Int => "c_int",
        TypeKind::UnsignedInt => "c_uint",
        TypeKind::Long => "c_long",
        TypeKind::UnsignedLong => "c_ulong",
        TypeKind::LongLong => "c_longlong",
        TypeKind::UnsignedLongLong => "c_ulonglong",
        TypeKind::Int128 => "s128",
        TypeKind::UnsignedInt128 => "u128",
        TypeKind::Float16 => "f16",
        TypeKind::Float => "c_float",
        TypeKind::Double => "c_double",
        TypeKind::LongDouble => "c_longdouble",
        _ => return None,
    })
}

/// Whether an array of the type, or a pointer to it, is one of bytes, `u8`.
fn is_byte(kind: TypeKind) -> bool {
    matches!(kind, TypeKind::Char | TypeKind::UnsignedChar)
}

fn is_signed(kind: TypeKind) -> bool {
    use TypeKind::{Int, Int128, Long, LongLong, Short, SignedChar};
    matches!(kind, SignedChar | Short | Int | Long | LongLong | Int128)
}

/// The nya number of each C type that every target of R-012 gives the same width.
const SHARED_TYPES: &[(TypeKind, &str)] = &[
    (TypeKind::SignedChar, "s8"),
    (TypeKind::UnsignedChar, "u8"),
    (TypeKind::Short, "s16"),
    (TypeKind::UnsignedShort, "u16"),
    (TypeKind::Int, "s32"),
    (TypeKind::UnsignedInt, "u32"),
    (TypeKind::LongLong, "s64"),
    (TypeKind::UnsignedLongLong, "u64"),
    (TypeKind::Float16, "f16"),
    (TypeKind::Float, "f32"),
    (TypeKind::Double, "f64"),
];

fn shared_type(kind: TypeKind) -> Option<&'static str> {
    SHARED_TYPES.iter().find_map(|&(shared, name)| (shared == kind).then_some(name))
}

/// The integer that backs an enum, `None` for one only declared. It is no C type of the target's, which backs no enum,
/// and a byte for C's `_Bool`, which is no integer to nya, R-037.
fn enum_integer(enumeration: &Enum) -> Option<&'static str> {
    let (signed, unsigned) = match enumeration.integer_bits {
        8 => ("s8", "u8"),
        16 => ("s16", "u16"),
        32 => ("s32", "u32"),
        64 => ("s64", "u64"),
        128 => ("s128", "u128"),
        _ => return None,
    };
    Some(if enumeration.is_signed { signed } else { unsigned })
}

/// An integer's two's complement bits as its literal.
fn integer_literal(bits: u64, signed: bool) -> String {
    if signed { (bits as i64).to_string() } else { bits.to_string() }
}

/// Why no `@c_import` reaches a function or a variable, whatever its type is.
fn obstacle_reason(obstacle: Obstacle) -> Option<&'static str> {
    Some(match obstacle {
        Obstacle::None => return None,
        Obstacle::InlineVariadic => "it is inline and variadic, so nothing can call it on",
        Obstacle::InlineUnnamed => "it is inline, and C has no name for a type it takes or gives",
        Obstacle::InlineUncallable => "it is inline, and C refuses the call that an import needs",
        Obstacle::Bodiless => "it is `static` without a body, so no library has it",
        Obstacle::Overloaded => "C overloads it, and the first declaration has the name",
        Obstacle::ThreadLocal => "each thread has its own of it, and an import has one address",
    })
}

/// Why no import can state the symbol a declaration has in its library, R-057.
fn symbol_check(link_name: &str) -> Result<(), Unbound> {
    lang::c_symbol_problem(link_name)
        .map_or(Ok(()), |problem| Err(format!("no import has its symbol, `{link_name}`: {problem}")))
}

/// A C name as an identifier of R-122: a reserved word takes a `_`, any other name is itself. A `_` alone names
/// nothing in nya.
fn identifier(name: &str) -> Result<String, Unbound> {
    if name == "_" || !name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_') {
        return Err("its name is no identifier of nya's".to_owned());
    }
    Ok(if TokenKind::keyword(name.as_bytes()).is_some() { format!("{name}_") } else { name.to_owned() })
}

/// The names the prelude declares for every file, R-258, without those of its operators and members.
static PRELUDE_NAMES: LazyLock<BTreeSet<&str>> = LazyLock::new(|| {
    let outline = outline_read(PRELUDE.as_bytes()).expect("the prelude has an outline");
    let named = outline.entries.iter().filter(|entry| entry.public && !entry.operator);
    let unowned = named.filter(|entry| entry.owner_end == entry.name[0]);
    unowned.map(|entry| &PRELUDE[entry.name[0] as usize..entry.name[1] as usize]).collect()
});

/// Whether every file sees the name already, the language's own or the prelude's, so no scope declares it, R-210. An
/// interface has `bits` beside them, R-304.
fn is_name_of_every_file(name: &str) -> bool {
    lang::is_type_name(name) || PRELUDE_NAMES.contains(name) || name == "bits"
}

/// A C name as one of the scope's: `identifier`, and a name of every file takes a `_` as a reserved word does.
fn scope_identifier(name: &str) -> Result<String, Unbound> {
    let own = identifier(name)?;
    Ok(if is_name_of_every_file(&own) { own + "_" } else { own })
}

/// A C name as one of an enum's values: `identifier`, and `from_value`, which every enum has, takes a `_`, R-037.
fn enumerator_identifier(name: &str) -> Result<String, Unbound> {
    let own = identifier(name)?;
    Ok(if own == "from_value" { own + "_" } else { own })
}

/// `name`, or with as many `_` behind it as make it none of `given`, which it joins.
fn name_free(given: &mut BTreeSet<String>, mut name: String) -> String {
    while !given.insert(name.clone()) {
        name.push('_');
    }
    name
}

/// Distinct names for distinct C names, `spell` giving each its own; one that C and nya spell alike keeps it before
/// any other gets it, and one nya cannot spell is empty.
fn names_settle(
    names: &[&str],
    given: &mut BTreeSet<String>,
    spell: fn(&str) -> Result<String, Unbound>,
) -> Vec<String> {
    let mut settled: Vec<String> = names.iter().map(|name| spell(name).unwrap_or_default()).collect();
    for is_kept in [true, false] {
        for (own, name) in settled.iter_mut().zip(names).filter(|(_, name)| !name.is_empty()) {
            // The second round finds a kept name again, so what C wrote decides, not what the first round left.
            if !own.is_empty() && spell(name).is_ok_and(|spelled| spelled == **name) == is_kept {
                *own = name_free(given, std::mem::take(own));
            }
        }
    }
    settled
}

fn string_literal(bytes: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?;
    let mut literal = String::from("\"");
    for character in text.chars() {
        match character {
            '"' => literal.push_str("\\\""),
            '\\' => literal.push_str("\\\\"),
            '\n' => literal.push_str("\\n"),
            '\t' => literal.push_str("\\t"),
            '\0' => literal.push_str("\\0"),
            _ if character.is_control() => {
                let _ = write!(literal, "\\u{{{:X}}}", character as u32);
            }
            _ => literal.push(character),
        }
    }
    literal.push('"');
    Some(literal)
}

impl<'header> Writer<'header> {
    fn new(header: &'header Header, library: &'header str, bound: TargetBinding) -> Self {
        Self {
            header,
            library,
            ordinary_names: BTreeMap::new(),
            record_names: Vec::with_capacity(header.records.len()),
            field_names: Vec::with_capacity(header.fields.len()),
            enum_names: Vec::with_capacity(header.enums.len()),
            enumerator_names: Vec::with_capacity(header.enumerators.len()),
            record_owners: vec![NONE; header.records.len()],
            record_reach: vec![Reach::None; header.records.len()],
            enum_reached: vec![false; header.enums.len()],
            canonical_types: Vec::with_capacity(header.types.len()),
            part_flags: Vec::with_capacity(header.types.len()),
            type_texts: Vec::with_capacity(header.types.len()),
            record_unplaced: vec![None; header.records.len()],
            record_is_untold: vec![false; header.records.len()],
            record_has_zero: vec![true; header.records.len()],
            taken: BTreeMap::new(),
            bound,
        }
    }

    fn write(mut self) -> TargetBinding {
        self.types_follow();
        self.names_give();
        self.reach_mark();
        self.layouts_settle();
        let header = self.header;
        for (index, record) in header.records.iter().enumerate() {
            if self.record_reach[index] != Reach::None && !self.is_owner_unplaced(index) {
                self.record_write(index, record);
            }
        }
        for (index, enumeration) in header.enums.iter().enumerate() {
            if self.enum_reached[index] {
                self.enum_write(index, enumeration);
            }
        }
        for alias in header.aliases.iter().filter(|alias| alias.symbol.is_bound) {
            self.alias_write(alias);
        }
        for function in &header.functions {
            self.function_write(function);
        }
        for constant in &header.macros {
            self.macro_write(constant);
        }
        // The rows of each table are in declaration order, so equal places keep theirs.
        self.bound.items.sort_by_key(|item| item.order);
        let of_kind = |is_kind: fn(&Item) -> bool| self.bound.items.iter().filter(|item| is_kind(item)).count() as u64;
        let declarations = of_kind(Item::is_written);
        let skipped = of_kind(|item| matches!(item.kind, ItemKind::Skipped | ItemKind::Valueless));
        harness::counter!("bind.declarations", declarations);
        harness::counter!("bind.skipped", skipped);
        harness::log!(Level::Info, "bind.target", declarations, skipped);
        self.bound
    }

    fn type_of(&self, id: u32) -> Type {
        self.header.types[id as usize]
    }

    /// The type behind every typedef, with the type itself.
    fn canonical(&self, id: u32) -> Type {
        self.type_of(self.canonical_types[id as usize].0)
    }

    /// Follows each type to the one behind its typedefs. A type's parts stand before it in the table, so one pass over
    /// it finds them done, however deep a header nests them.
    fn types_follow(&mut self) {
        let header = self.header;
        for (id, found) in header.types.iter().enumerate() {
            let own = found.flags();
            let part = |id: u32| self.part_flags[id as usize];
            let (parts, behind) = match found.kind {
                TypeKind::Alias => {
                    let alias = &header.aliases[found.first as usize];
                    let (behind, flags) = self.canonical_types[alias.type_id as usize];
                    (if alias.symbol.is_bound { 0 } else { part(alias.type_id) }, (behind, own | flags))
                }
                TypeKind::Pointer => (part(found.first), (id as u32, own)),
                TypeKind::Array | TypeKind::FlexibleArray => {
                    (part(found.first), (id as u32, own | self.canonical_types[found.first as usize].1))
                }
                TypeKind::Function => {
                    let parameters = &header.type_lists[found.second as usize..][..found.count as usize];
                    (parameters.iter().fold(part(found.first), |flags, &id| flags | part(id)), (id as u32, own))
                }
                _ => (0, (id as u32, own)),
            };
            self.part_flags.push(own | parts);
            self.canonical_types.push(behind);
        }
    }

    /// The type behind every typedef the interface does not name.
    fn unaliased(&self, id: u32) -> Type {
        let mut found = self.type_of(id);
        while found.kind == TypeKind::Alias {
            let alias = &self.header.aliases[found.first as usize];
            if alias.symbol.is_bound || fixed_type(self.header.text(alias.symbol.name)).is_some() {
                break;
            }
            found = self.type_of(alias.type_id);
        }
        found
    }

    fn fields(&self, record: &Record) -> &'header [Field] {
        &self.header.fields[record.fields_start as usize..][..record.fields_count as usize]
    }

    /// Whether a record is unnamed and the one whose field holds it is written as bytes, so that nothing names it.
    fn is_owner_unplaced(&self, index: usize) -> bool {
        let owner = self.record_owners[index];
        owner != NONE && (self.record_unplaced[owner as usize].is_some() || self.is_owner_unplaced(owner as usize))
    }

    // ------------------------------------------------------------------------------------------------------- names

    /// Settles every name before anything is written, so that whatever refers to a declaration refers to it alone. C
    /// keeps tags apart from other names and a nya scope does not, so a tag whose name something else has takes its
    /// keyword in front, `struct_stat`; an anonymous record takes the names of its owner and its field; and a name that
    /// is taken still gets a `_`.
    fn names_give(&mut self) {
        let header = self.header;
        let mut ordinary: BTreeSet<&str> =
            header.functions.iter().map(|function| header.text(function.symbol.name)).collect();
        for enumeration in header.enums.iter().filter(|row| row.is_anonymous) {
            ordinary.extend(self.enumerators(enumeration).iter().map(|row| header.text(row.name)));
        }
        let is_constant = |kind| matches!(kind, MacroKind::Integer | MacroKind::Float | MacroKind::String);
        ordinary
            .extend(header.macros.iter().filter(|row| is_constant(row.kind)).map(|row| header.text(row.symbol.name)));
        for alias in &header.aliases {
            let name = header.text(alias.symbol.name);
            let target = self.type_of(alias.type_id);
            let own_tag = match target.kind {
                TypeKind::Record => Some(header.records[target.first as usize].symbol.name),
                TypeKind::Enum => Some(header.enums[target.first as usize].symbol.name),
                _ => None,
            };
            if alias.symbol.is_bound && own_tag.is_none_or(|tag| header.text(tag) != name) {
                ordinary.insert(name);
            }
        }
        let mut given = BTreeSet::new();
        let ordinary: Vec<&str> = ordinary.into_iter().collect();
        let settled = names_settle(&ordinary, &mut given, scope_identifier);
        self.ordinary_names = ordinary.into_iter().zip(settled).collect();
        let mut tag_name = |keyword: &str, name: Text, is_anonymous: bool, index: usize| {
            let name = header.text(name);
            let own = if self.ordinary_names.contains_key(name) { &format!("{keyword}_{name}") } else { name };
            match scope_identifier(own) {
                _ if is_anonymous => String::new(),
                Ok(own) => name_free(&mut given, own),
                Err(_) => name_free(&mut given, format!("{keyword}_{index}")),
            }
        };
        for (index, row) in header.enums.iter().enumerate() {
            self.enum_names.push(tag_name("enum", row.symbol.name, row.is_anonymous, index));
            let names: Vec<&str> = self.enumerators(row).iter().map(|row| header.text(row.name)).collect();
            self.enumerator_names.extend(names_settle(&names, &mut BTreeSet::new(), enumerator_identifier));
        }
        for (index, row) in header.records.iter().enumerate() {
            let keyword = if row.is_union { "union" } else { "struct" };
            self.record_names.push(tag_name(keyword, row.symbol.name, row.is_anonymous, index));
        }
        for row in &header.aliases {
            self.anonymous_name(row.type_id, &format!("{}_record", header.text(row.symbol.name)), NONE, &mut given);
        }
        // The fields' rows stand in their records' order, and a record before those its fields name first, so an owner
        // has its name by its turn.
        // C finds the members of an unnamed member as its owner's own, and so does `@c_promoted`, so all of them share
        // one set, the marked fields' own names among them.
        let mut roots: Vec<u32> = (0..header.records.len() as u32).collect();
        let mut members: BTreeMap<u32, BTreeSet<String>> = BTreeMap::new();
        for (index, record) in header.records.iter().enumerate() {
            let fields = self.fields(record);
            let names: Vec<&str> = fields.iter().map(|field| header.text(field.name)).collect();
            let mut own = members.remove(&roots[index]).unwrap_or_default();
            let settled = names_settle(&names, &mut own, identifier);
            for (position, (field, mut name)) in fields.iter().zip(settled).enumerate() {
                if self.is_promoted(field) {
                    roots[self.canonical(field.type_id).first as usize] = roots[index];
                    name = name_free(&mut own, format!("anonymous_{position}"));
                } else if name.is_empty() {
                    let kind = if field.bits != NONE { "padding" } else { "unspelled" };
                    name = name_free(&mut own, format!("{kind}_{position}"));
                }
                let owned = format!("{}_{name}", self.record_names[index]);
                self.anonymous_name(field.type_id, &owned, index as u32, &mut given);
                self.field_names.push(name);
            }
            members.insert(roots[index], own);
        }
        for (index, name) in self.record_names.iter_mut().enumerate().filter(|(_, name)| name.is_empty()) {
            *name = name_free(&mut given, format!("record_{index}"));
        }
    }

    /// Whether a field is an unnamed struct or union, whose members C finds as the outer one's own.
    fn is_promoted(&self, field: &Field) -> bool {
        field.name.length == 0 && field.bits == NONE && self.canonical(field.type_id).kind == TypeKind::Record
    }

    /// Gives `name` to the unnamed record a type of a field of `owner` holds or points to.
    fn anonymous_name(&mut self, id: u32, name: &str, owner: u32, given: &mut BTreeSet<String>) {
        let mut found = self.type_of(id);
        while matches!(found.kind, TypeKind::Pointer | TypeKind::Array | TypeKind::FlexibleArray) {
            found = self.type_of(found.first);
        }
        if found.kind == TypeKind::Record && self.record_names[found.first as usize].is_empty() {
            let name = scope_identifier(name).unwrap_or_else(|_| format!("record_{}", found.first));
            self.record_names[found.first as usize] = name_free(given, name);
            self.record_owners[found.first as usize] = owner;
        }
    }

    /// The scope's name of a function, a typedef or a constant.
    fn ordinary_name(&self, written: &str) -> Result<String, Unbound> {
        let settled = self.ordinary_names.get(written).filter(|name| !name.is_empty());
        settled.map_or_else(|| scope_identifier(written), |name| Ok(name.clone()))
    }

    // ------------------------------------------------------------------------------------------------------- reach

    /// Marks what the bound declarations reach: every record and enum of the include root, and behind them those of
    /// other headers, whole where a value of one is held and by name alone behind a pointer, R-304.
    fn reach_mark(&mut self) {
        let header = self.header;
        let mut pending: Vec<(u32, bool)> = Vec::new();
        for (index, record) in header.records.iter().enumerate().filter(|(_, record)| record.symbol.is_bound) {
            self.record_reach_mark(index, record, true, &mut pending);
        }
        for (index, enumeration) in header.enums.iter().enumerate() {
            self.enum_reached[index] = enumeration.symbol.is_bound;
        }
        pending.extend(header.aliases.iter().filter(|alias| alias.symbol.is_bound).map(|alias| (alias.type_id, true)));
        pending.extend(header.functions.iter().map(|function| (function.type_id, true)));
        let mut seen = vec![[false; 2]; header.types.len()];
        while let Some((id, is_value)) = pending.pop() {
            if std::mem::replace(&mut seen[id as usize][usize::from(is_value)], true) {
                continue;
            }
            let found = self.type_of(id);
            match found.kind {
                TypeKind::Pointer => pending.push((found.first, false)),
                TypeKind::Array | TypeKind::FlexibleArray | TypeKind::Vector => pending.push((found.first, is_value)),
                TypeKind::Function => {
                    let parameters = &header.type_lists[found.second as usize..][..found.count as usize];
                    pending.extend(parameters.iter().chain([&found.first]).map(|&part| (part, true)));
                }
                TypeKind::Record => {
                    let record = &header.records[found.first as usize];
                    self.record_reach_mark(found.first as usize, record, is_value, &mut pending);
                }
                TypeKind::Enum => self.enum_reached[found.first as usize] = true,
                TypeKind::Alias => {
                    let alias = &header.aliases[found.first as usize];
                    // A bound typedef is a declaration of its own, and a fixed type needs nothing behind it.
                    if !alias.symbol.is_bound && fixed_type(header.text(alias.symbol.name)).is_none() {
                        pending.push((alias.type_id, is_value));
                    }
                }
                _ => {}
            }
        }
    }

    fn record_reach_mark(&mut self, index: usize, record: &Record, is_value: bool, pending: &mut Vec<(u32, bool)>) {
        let reach = if is_value { Reach::Value } else { Reach::Pointer };
        if self.record_reach[index] >= reach || self.is_argument_list(record) {
            return;
        }
        self.record_reach[index] = reach;
        if is_value {
            pending.extend(self.fields(record).iter().map(|field| (field.type_id, true)));
        }
    }

    // ------------------------------------------------------------------------------------------------------- types

    /// A type as the interface writes it.
    fn type_text(&self, id: u32) -> Result<String, Unbound> {
        self.type_texts[id as usize].clone()
    }

    /// Writes every type and settles which records are bytes. The two hang together, since a function type that passes
    /// bytes by value has no form and a record that points to such a function is bytes in turn, even one passed itself,
    /// so both run again until no further record is. A type's parts stand before it, and a record's turn is the last of
    /// its fields' types, so one pass settles what a header declares in order.
    fn layouts_settle(&mut self) {
        let header = self.header;
        let fields = |index: usize| self.fields(&header.records[index]).iter();
        let mut turns: Vec<(u32, usize)> = (0..header.records.len())
            .filter_map(|index| Some((fields(index).map(|field| field.type_id).max()?, index)))
            .collect();
        turns.sort_unstable();
        let mut is_changed = true;
        while is_changed {
            is_changed = false;
            self.type_texts.clear();
            let mut turns = turns.iter().peekable();
            for id in 0..header.types.len() as u32 {
                let text = self.type_write(id).and_then(|text| {
                    let is_short = text.len() <= TYPE_BYTES_MAX;
                    if is_short { Ok(text) } else { Err("its type is too long to write out".to_owned()) }
                });
                self.type_texts.push(text);
                while let Some(&(_, index)) = turns.next_if(|turn| turn.0 == id) {
                    is_changed |= self.record_settle(index);
                }
            }
        }
        let mut is_changed = true;
        while is_changed {
            is_changed = false;
            for (index, record) in header.records.iter().enumerate() {
                let has_zero = |field: &Field| {
                    self.type_of(field.type_id).kind == TypeKind::FlexibleArray
                        || field.bits != NONE
                        || self.zero_literal(field.type_id).is_some()
                };
                let has_all = || !record.is_union && self.fields(record).iter().all(has_zero);
                if self.record_has_zero[index] && self.record_unplaced[index].is_none() && !has_all() {
                    self.record_has_zero[index] = false;
                    is_changed = true;
                }
            }
        }
    }

    /// Whether a record turns out to be bytes, or not to be passed by value, that was not before.
    fn record_settle(&mut self, index: usize) -> bool {
        let record = &self.header.records[index];
        let is_new = self.record_unplaced[index].is_none();
        if is_new {
            self.record_unplaced[index] = self.unplaced_find(record);
        }
        // Clang passes a record with an array of no length, an unnamed bit-field or the attribute `transparent_union`
        // otherwise than one with the same offsets and without it.
        let is_untold = self.record_unplaced[index].is_some()
            || record.is_transparent
            || self.fields(record).iter().any(|field| {
                let held = self.element(field.type_id);
                (field.bits != NONE && field.name.length == 0)
                    || held.kind == TypeKind::FlexibleArray
                    || (held.kind == TypeKind::Record && self.record_is_untold[held.first as usize])
            });
        let was = std::mem::replace(&mut self.record_is_untold[index], is_untold);
        (is_new && self.record_unplaced[index].is_some()) || was != is_untold
    }

    /// The type behind every typedef and array.
    fn element(&self, id: u32) -> Type {
        let mut found = self.canonical(id);
        while found.kind == TypeKind::Array {
            found = self.canonical(found.first);
        }
        found
    }

    fn type_write(&self, id: u32) -> Result<String, Unbound> {
        let header = self.header;
        let found = self.type_of(id);
        let shared = shared_type(found.kind).filter(|_| found.has(Type::SIZE));
        if let Some(name) = shared.or_else(|| scalar_type(found.kind)) {
            return Ok(name.to_owned());
        }
        match found.kind {
            TypeKind::Pointer => self.pointer_text(found.first),
            TypeKind::Array => {
                let mut sizes = String::new();
                let mut element = id;
                // Sizes stand in index order, as C writes them.
                while let array = self.unaliased(element)
                    && array.kind == TypeKind::Array
                {
                    if array.count == 0 {
                        return Err("it holds an array of no elements".to_owned());
                    }
                    let _ = write!(sizes, "[{}]", array.count);
                    element = array.first;
                }
                let own = self.type_text(element)?;
                // Bytes, as behind a pointer.
                let element = if is_byte(self.canonical(element).kind) { "u8".to_owned() } else { own };
                Ok(if element.starts_with('?') { format!("({element}){sizes}") } else { element + &sizes })
            }
            TypeKind::Vector => {
                let element = self.type_text(found.first)?;
                // `int64_t` is a `long` on some targets, whose own text is the fixed type.
                let fixed = Scalar::from_name(&element).map(Scalar::name);
                match fixed.or_else(|| shared_type(self.canonical(found.first).kind)) {
                    Some(lane) if matches!(found.count, 2 | 4 | 8 | 16) => Ok(format!("{lane}x{}", found.count)),
                    _ => Err(format!("it holds a vector of {} `{element}`", found.count)),
                }
            }
            TypeKind::Function => self.function_text(found, None),
            TypeKind::Record if self.is_argument_list(&header.records[found.first as usize]) => {
                Err("nya has no `va_list`".to_owned())
            }
            TypeKind::Record => Ok(self.record_names[found.first as usize].clone()),
            TypeKind::Enum => {
                let enumeration = &header.enums[found.first as usize];
                if enumeration.is_anonymous {
                    enum_integer(enumeration).map(str::to_owned).ok_or_else(|| "its enum is only declared".to_owned())
                } else if enumeration.is_wide {
                    Err(WIDE_VALUE_REASON.to_owned())
                } else {
                    Ok(self.enum_names[found.first as usize].clone())
                }
            }
            TypeKind::Alias => {
                let alias = &header.aliases[found.first as usize];
                let name = header.text(alias.symbol.name);
                if name.trim_start_matches('_').ends_with("va_list") {
                    return Err(format!("nya has no `{name}`"));
                }
                if alias.symbol.is_bound {
                    return self.alias_text(alias).map(|(own, _)| own);
                }
                fixed_type(name).map_or_else(|| self.type_text(alias.type_id), |fixed| Ok(fixed.to_owned()))
            }
            TypeKind::FlexibleArray => Err("it holds an array without a length".to_owned()),
            _ => Err(format!("nya has no type for C's `{}`", header.text(found.text()))),
        }
    }

    /// A bound typedef's name and its type, which it is bound only with. One that names its own tag, or a type as nya
    /// does, `typedef uint8_t u8;`, is that type.
    fn alias_text(&self, alias: &clang::Alias) -> Result<(String, String), Unbound> {
        let name = self.header.text(alias.symbol.name);
        // A header's own `typedef unsigned char u8;` means nya's `u8`.
        if shared_type(self.canonical(alias.type_id).kind) == Some(name) {
            return Ok((name.to_owned(), name.to_owned()));
        }
        let target = self.type_text(alias.type_id)?;
        let is_type = target == name || !self.ordinary_names.contains_key(name);
        Ok(if is_type { (target.clone(), target) } else { (self.ordinary_name(name)?, target) })
    }

    /// Whether a record is the one clang's own `va_list` is made of on some targets.
    fn is_argument_list(&self, record: &Record) -> bool {
        record.symbol.file == NONE && self.header.text(record.symbol.name).starts_with("__va_list")
    }

    /// C never says whether a pointer may be null, so each may, R-254. `void *` points to bytes, and so do `char *`,
    /// as a string literal and a C string of `std/text` do, R-106, and `unsigned char *`; an array of either holds them.
    fn pointer_text(&self, pointee: u32) -> Result<String, Unbound> {
        let behind = self.canonical(pointee).kind;
        let flags = self.canonical_types[pointee as usize].1;
        let own = self.type_text(pointee)?;
        if flags & Type::UNDERALIGNED != 0 {
            return Err(format!("it points to a `{own}` that C aligns less than its type"));
        }
        if behind == TypeKind::Function {
            return Ok(format!("?c_fn({own})"));
        }
        let target = if behind == TypeKind::Void || is_byte(behind) { "u8" } else { &own };
        Ok(format!("?*{}{target}", if flags & Type::CONST != 0 { "" } else { "mut " }))
    }

    /// A signature, its parameters named by the declaration's rows, else by position.
    fn function_text(&self, function: Type, names: Option<&[Text]>) -> Result<String, Unbound> {
        if function.has(Type::FOREIGN_CONVENTION) {
            return Err("it is called by another convention than C's".to_owned());
        }
        if function.has(Type::VARIADIC) && names.is_none() {
            return Err("it points to a variadic function".to_owned());
        }
        let types = &self.header.type_lists[function.second as usize..][..function.count as usize];
        let mut text = String::from("fn(");
        let mut taken = BTreeSet::new();
        for (index, &id) in types.iter().enumerate() {
            let named = names.and_then(|names| names.get(index)).map_or("", |&name| self.header.text(name));
            let mut name = identifier(named).unwrap_or_default();
            if name.is_empty() || taken.contains(&name) {
                name = format!("argument_{index}");
            }
            while !taken.insert(name.clone()) {
                name.push('_');
            }
            self.value_check(id)?;
            let separator = if index == 0 { "" } else { ", " };
            let _ = write!(text, "{separator}{name}: {}", self.type_text(id)?);
        }
        text.push(')');
        if self.canonical(function.first).kind != TypeKind::Void {
            self.value_check(function.first)?;
            let _ = write!(text, " -> {}", self.type_text(function.first)?);
        }
        Ok(text)
    }

    /// Whether a type may cross a call by value, R-303.
    fn value_check(&self, id: u32) -> Result<(), Unbound> {
        let found = self.canonical(id);
        if found.kind != TypeKind::Record {
            return Ok(());
        }
        let record = &self.header.records[found.first as usize];
        if record.align_bytes > VALUE_ALIGN_MAX {
            return Err(format!("it passes a struct aligned to {} bytes by value", record.align_bytes));
        }
        if self.is_argument_list(record) {
            return Err("nya has no `va_list`".to_owned());
        }
        if self.record_is_opaque(found.first as usize) {
            return Err("it passes a struct without fields by value".to_owned());
        }
        if self.record_is_untold[found.first as usize] {
            return Err("it passes a struct by value that C passes by more than its interface tells".to_owned());
        }
        Ok(())
    }

    // ----------------------------------------------------------------------------------------------------- records

    /// Whether a record is bound by its name alone: the header gives no fields, or none is needed.
    fn record_is_opaque(&self, index: usize) -> bool {
        let record = &self.header.records[index];
        !record.is_complete || self.record_reach[index] != Reach::Value || record.size_bytes == 0
    }

    /// Why a record's fields cannot be written so that C's rules put them where clang does.
    fn unplaced_find(&self, record: &Record) -> Option<Unbound> {
        if record.is_irregular {
            return Some("an attribute or a zero-width bit-field moves its fields".to_owned());
        }
        let fields = self.fields(record);
        for field in fields.iter().filter(|field| self.type_of(field.type_id).kind != TypeKind::FlexibleArray) {
            if let Err(reason) = self.field_type(field) {
                return Some(format!("`{}`: {reason}", self.header.text(field.name)));
            }
        }
        let has_bits = fields.iter().any(|field| field.bits != NONE);
        let align = fields.iter().map(|field| u64::from(field.align_bytes)).max().unwrap_or(1).max(1);
        if align > record.align_bytes {
            return Some("it is aligned less than its fields".to_owned());
        }
        // In bits: the end of what lies so far, the largest member of a union, and the end of the unit Windows gives a
        // run of bit-fields whole, which every other target ends at the last bit's byte.
        let (mut end, mut largest, mut unit_end) = (0u64, 0u64, 0u64);
        let is_windows = self.bound.pair.ends_with("windows");
        for field in fields {
            let name = self.header.text(field.name);
            if record.is_union {
                (end, unit_end) = (0, 0);
            }
            let start = if field.bits == NONE {
                let start = end.max(unit_end).next_multiple_of(u64::from(field.align_bytes.max(1)) * 8);
                unit_end = 0;
                end = start + field.size_bytes * 8;
                start
            } else {
                if self.canonical(field.type_id).kind != TypeKind::UnsignedInt {
                    return Some(format!("`{name}` is a bit-field of another type than `unsigned int`"));
                }
                let bits = u64::from(field.bits);
                let does_fit = if is_windows {
                    unit_end != 0 && end + bits <= unit_end
                } else {
                    end % BITS_UNIT + bits <= BITS_UNIT
                };
                let start = if does_fit { end } else { end.max(unit_end).next_multiple_of(BITS_UNIT) };
                if is_windows {
                    unit_end = start - start % BITS_UNIT + BITS_UNIT;
                }
                end = start + bits;
                start
            };
            if field.offset_bits != start {
                return Some(format!("`{name}` is not where C's rules put it"));
            }
            largest = largest.max(end).max(unit_end);
        }
        let size = largest.next_multiple_of(record.align_bytes.max(1) * 8) / 8;
        let has_size = size == record.size_bytes && (!has_bits || record.align_bytes >= BITS_UNIT / 8);
        (!has_size).then(|| "it ends elsewhere than C's rules end it".to_owned())
    }

    fn field_type(&self, field: &Field) -> Result<String, Unbound> {
        if field.bits != NONE {
            return Ok(format!("bits({})", field.bits));
        }
        let found = self.canonical(field.type_id);
        if found.kind == TypeKind::Record && self.record_is_opaque(found.first as usize) {
            return Err("it holds a struct without fields".to_owned());
        }
        self.type_text(field.type_id)
    }

    /// The literal of a type's zero, `None` where it has none: a union, or an enum naming no zero.
    fn zero_literal(&self, id: u32) -> Option<String> {
        let found = self.canonical(id);
        match found.kind {
            TypeKind::Bool => Some("false".to_owned()),
            TypeKind::Float16 | TypeKind::Float | TypeKind::Double => Some("0.0".to_owned()),
            TypeKind::Pointer => Some(".none".to_owned()),
            // Of any length, R-304, but only where its element has a zero of its own.
            TypeKind::Array => match self.element(id) {
                element if element.kind == TypeKind::Record => self.record_has_zero[element.first as usize],
                element if element.kind == TypeKind::Enum => {
                    let enumeration = &self.header.enums[element.first as usize];
                    enumeration.is_anonymous || self.enumerator_named(enumeration, 0).is_some()
                }
                element => element.kind != TypeKind::LongDouble,
            }
            .then(|| ".{}".to_owned()),
            TypeKind::Record => self.record_has_zero[found.first as usize].then(|| ".{}".to_owned()),
            TypeKind::Enum => {
                let enumeration = &self.header.enums[found.first as usize];
                if enumeration.is_anonymous {
                    return Some("0".to_owned());
                }
                self.enumerator_named(enumeration, 0).map(|name| format!(".{name}"))
            }
            // nya has no literal of its format.
            TypeKind::LongDouble => None,
            kind => scalar_type(kind).filter(|name| *name != "void").map(|_| "0".to_owned()),
        }
    }

    fn record_write(&mut self, index: usize, record: &Record) {
        let name = self.record_names[index].clone();
        if !record.is_anonymous {
            self.name_tell(record.symbol, self.header.text(record.symbol.name), &name);
        }
        if self.record_is_opaque(index) {
            return self.opaque_write(record.symbol, &name, ItemKind::Record);
        }
        let fields = self.fields(record);
        // An array without a length is not written, so what it aligns is `@align`'s to say.
        let written = fields.iter().filter(|field| self.type_of(field.type_id).kind != TypeKind::FlexibleArray);
        let natural = written.map(|field| u64::from(field.align_bytes)).max().unwrap_or(1);
        let unplaced = self.record_unplaced[index].clone();
        let align = record.align_bytes;
        let mut text = String::new();
        if align != if unplaced.is_some() { 1 } else { natural } {
            let _ = writeln!(text, "@align({align})");
        }
        let (mark, keyword) =
            if record.is_union && unplaced.is_none() { ("@c_union", "union") } else { ("@c_layout", "struct") };
        let _ = writeln!(text, "{mark}\npub const {name} := {keyword} {{");
        if let Some(reason) = unplaced {
            let _ = writeln!(text, "    bytes: u8[{}] = .{{}};", record.size_bytes);
            self.tell(record.symbol, &name, ItemKind::Changed, &format!("its fields are bytes, since {reason}"));
        } else {
            for (position, field) in fields.iter().enumerate() {
                let field_name = self.field_names[record.fields_start as usize + position].clone();
                let written = self.header.text(field.name);
                if self.type_of(field.type_id).kind == TypeKind::FlexibleArray {
                    let path = format!("{name}.{field_name}");
                    self.skip(record.symbol, &path, "it is an array without a length");
                    continue;
                }
                if !written.is_empty() {
                    self.name_tell(record.symbol, &format!("{name}.{written}"), &field_name);
                }
                self.flags_tell(
                    record.symbol,
                    &format!("{name}.{field_name}"),
                    self.part_flags[field.type_id as usize],
                );
                let default = if field.bits == NONE { self.zero_literal(field.type_id) } else { Some("0".to_owned()) };
                let default = default.filter(|_| !record.is_union);
                let default = default.map(|zero| format!(" = {zero}")).unwrap_or_default();
                // `unplaced_find` has asked each field for its type.
                let field_type = self.field_type(field).unwrap_or_default();
                let held = self.canonical(field.type_id).first as usize;
                let is_promoted = self.is_promoted(field) && self.record_unplaced[held].is_none();
                let mark = if is_promoted { "@c_promoted " } else { "" };
                // On the field and not the struct, since a C call by value can tell the two apart.
                let align = if field.align_bytes > field.type_align_bytes {
                    format!("@align({}) ", field.align_bytes)
                } else {
                    String::new()
                };
                let _ = writeln!(text, "    {align}{mark}{field_name}: {field_type}{default};");
            }
        }
        text.push_str("};\n");
        self.add(record.symbol, &name, ItemKind::Record, &text);
    }

    fn opaque_write(&mut self, symbol: Symbol, name: &str, kind: ItemKind) {
        self.add(symbol, name, kind, &format!("@opaque\npub const {name} := struct {{}};\n"));
    }

    // ------------------------------------------------------------------------------------------------------- enums

    /// The name an enum's value has first.
    fn enumerator_named(&self, enumeration: &Enum, value: u64) -> Option<&str> {
        let names = &self.enumerator_names[enumeration.enumerators_start as usize..];
        let mut named = self.enumerators(enumeration).iter().zip(names).filter(|(_, name)| !name.is_empty());
        named.find(|(enumerator, _)| enumerator.value == value).map(|(_, name)| name.as_str())
    }

    fn enumerators(&self, enumeration: &Enum) -> &'header [clang::Enumerator] {
        &self.header.enumerators[enumeration.enumerators_start as usize..][..enumeration.enumerators_count as usize]
    }

    /// An enum is open over clang's integer type, since C lets it hold any value of it, with upstream's whole names. A
    /// second name of one value is a constant attached to the enum, and an enum without a name is its constants.
    fn enum_write(&mut self, index: usize, enumeration: &Enum) {
        let name = self.enum_names[index].clone();
        let Some(integer) = enum_integer(enumeration) else {
            self.name_tell(enumeration.symbol, self.header.text(enumeration.symbol.name), &name);
            return self.opaque_write(enumeration.symbol, &name, ItemKind::Enum);
        };
        let signed = enumeration.is_signed;
        let enumerators = self.enumerators(enumeration);
        if enumeration.is_wide {
            if !enumeration.is_anonymous {
                return self.skip(enumeration.symbol, &name, WIDE_VALUE_REASON);
            }
            for enumerator in enumerators {
                self.skip(enumeration.symbol, self.header.text(enumerator.name), WIDE_VALUE_REASON);
            }
            return;
        }
        if enumeration.is_anonymous {
            // C gives each `int`, or the enum's integer where one does not fit it.
            let fits = |value: u64| if signed { i32::try_from(value as i64).is_ok() } else { value <= i32::MAX as u64 };
            let constant = if enumerators.iter().all(|row| fits(row.value)) { "c_int" } else { integer };
            for enumerator in enumerators {
                let value = integer_literal(enumerator.value, signed);
                self.constant_write(enumeration.symbol, self.header.text(enumerator.name), Some(constant), &value);
            }
            return;
        }
        self.name_tell(enumeration.symbol, self.header.text(enumeration.symbol.name), &name);
        let mut text = format!("pub const {name} := enum open {integer} {{\n");
        let mut second = String::new();
        let mut told = Vec::new();
        for (index, enumerator) in enumerators.iter().enumerate() {
            let own = self.enumerator_names[enumeration.enumerators_start as usize + index].as_str();
            if own.is_empty() {
                self.skip(enumeration.symbol, self.header.text(enumerator.name), "its name is no identifier of nya's");
                continue;
            }
            let written = self.header.text(enumerator.name);
            // The `_` of R-304 behind a reserved word or `from_value` is the rule's, so only a clash is told.
            let is_spelled_by_rule = enumerator_identifier(written).is_ok_and(|spelled| spelled == own);
            if !is_spelled_by_rule {
                told.push((format!("{name}.{written}"), own.to_owned()));
            }
            match self.enumerator_named(enumeration, enumerator.value) {
                Some(first) if first != own => {
                    let _ = writeln!(second, "pub const {name}.{own}: {name} = .{first};");
                }
                _ => {
                    let _ = writeln!(text, "    {own} = {};", integer_literal(enumerator.value, signed));
                }
            }
        }
        text.push_str("};\n");
        self.add(enumeration.symbol, &name, ItemKind::Enum, &(text + &second));
        for (shown, own) in told {
            self.name_tell(enumeration.symbol, &shown, &own);
        }
    }

    // -------------------------------------------------------------------------------- typedefs, functions, constants

    fn add(&mut self, symbol: Symbol, name: &str, kind: ItemKind, text: &str) {
        self.taken.insert(name.to_owned(), text.to_owned());
        self.bound.item_add(symbol, name, kind, text);
    }

    fn skip(&mut self, symbol: Symbol, name: &str, reason: &str) {
        self.tell(symbol, name, ItemKind::Skipped, reason);
    }

    fn tell(&mut self, symbol: Symbol, name: &str, kind: ItemKind, reason: &str) {
        self.bound.item_add(symbol, name, kind, reason);
        harness::log!(Level::Debug, "bind.skipped", text = &format!("{name}: {reason}"));
    }

    /// Tells of a name that is neither C's nor what R-304 makes of it: a `_` behind a word of nya's, a tag's keyword in
    /// front. `shown` is the declaration's C name, a member's behind its owner's.
    fn name_tell(&mut self, symbol: Symbol, shown: &str, name: &str) {
        let written = shown.rsplit('.').next().unwrap_or(shown);
        let reason = match (identifier(written), scope_identifier(written)) {
            (Ok(own), Ok(scoped)) => {
                let tag = name.split_once('_').filter(|(keyword, _)| matches!(*keyword, "struct" | "union" | "enum"));
                if name == own || name == scoped || tag.is_some_and(|(_, tag)| tag == written) {
                    return;
                }
                "another declaration has its name in nya"
            }
            _ => "nya cannot spell its name",
        };
        self.tell(symbol, shown, ItemKind::Changed, &format!("{reason}, so it is `{name}`"));
    }

    /// Tells what the flags of a declaration's type say that no type of nya's does.
    fn flags_tell(&mut self, symbol: Symbol, name: &str, flags: u8) {
        for (flag, reason) in [
            (Type::VOLATILE, "nya has no `volatile` type, and `std/mmio` reads and writes such memory"),
            (Type::UNPROTOTYPED, "C declares a function without its parameters, `f()`, so no call is checked"),
            (Type::UNDERALIGNED, "an attribute aligns it otherwise than its type, which an alias does not say"),
        ] {
            if flags & flag != 0 {
                self.tell(symbol, name, ItemKind::Changed, reason);
            }
        }
    }

    fn alias_write(&mut self, alias: &clang::Alias) {
        let written = self.header.text(alias.symbol.name);
        let alias_flags = if alias.is_misaligned() { Type::UNDERALIGNED } else { 0 };
        match self.alias_text(alias) {
            // `typedef struct Name { ... } Name;` is the record itself.
            Ok((name, target)) if name == target => {}
            Ok((name, target)) => {
                self.add(alias.symbol, &name, ItemKind::Alias, &format!("pub const {name} := {target};\n"));
                self.name_tell(alias.symbol, written, &name);
                self.flags_tell(alias.symbol, written, self.part_flags[alias.type_id as usize] | alias_flags);
            }
            Err(reason) => self.skip(alias.symbol, written, &reason),
        }
    }

    fn function_write(&mut self, function: &Function) {
        let header = self.header;
        let written = header.text(function.symbol.name);
        if let Some(reason) = obstacle_reason(function.obstacle) {
            return self.skip(function.symbol, written, reason);
        }
        if function.is_variable {
            return self.variable_write(function, written);
        }
        let wrapper = header.text(function.wrapper);
        let link_name = self.link_name(function);
        let signature = self.canonical(function.type_id);
        let names = &header.parameters[function.parameters_start as usize..][..function.parameters_count as usize];
        let symbol_found = if function.is_local { Ok(()) } else { symbol_check(link_name) };
        let (name, mut text) = match symbol_found
            .and_then(|()| self.ordinary_name(written))
            .and_then(|name| Ok((name, self.function_text(signature, Some(names))?)))
        {
            Ok(bound) => bound,
            Err(reason) => return self.skip(function.symbol, written, &reason),
        };
        let is_void = self.canonical(signature.first).kind == TypeKind::Void;
        if function.is_noreturn && is_void {
            text.push_str(" -> noreturn");
        }
        let mut options = format!("library = \"{}\"", self.library);
        if function.is_local {
            let _ = write!(options, ", symbol = \"{WRAPPER_PREFIX}{written}\"");
            let _ = writeln!(self.bound.wrappers, "{wrapper}");
        } else if link_name != name {
            let _ = write!(options, ", symbol = \"{link_name}\"");
        }
        if signature.has(Type::VARIADIC) {
            options.push_str(", variadic = true");
        }
        let mut declaration = String::new();
        let parameters = &header.type_lists[signature.second as usize..][..signature.count as usize];
        let has_wide = parameters
            .iter()
            .chain([&signature.first])
            .any(|&id| matches!(self.canonical(id).kind, TypeKind::Int128 | TypeKind::UnsignedInt128));
        if has_wide {
            declaration.push_str("/// ABI-safe only with C that clang built.\n");
        }
        let _ = writeln!(declaration, "@c_import(.{{ {options} }})\npub const {name}: {text};");
        self.add(function.symbol, &name, ItemKind::Function, &declaration);
        self.name_tell(function.symbol, written, &name);
        if function.is_noreturn && !is_void {
            let reason = "it never returns, and `noreturn` would hide the type C gives it";
            self.tell(function.symbol, written, ItemKind::Changed, reason);
        }
        // A body says itself that it takes nothing.
        let told = if function.is_local { !Type::UNPROTOTYPED } else { !0 };
        self.flags_tell(function.symbol, written, self.part_flags[function.type_id as usize] & told);
    }

    /// The symbol a declaration has in its library. Clang marks one the object file takes as it is by a leading `\x01`.
    fn link_name(&self, function: &Function) -> &'header str {
        self.header.text(function.link_name).trim_start_matches('\u{1}')
    }

    /// A variable C never writes is imported as a function is, a typed constant without a value.
    fn variable_write(&mut self, variable: &Function, written: &str) {
        if variable.is_local || !variable.is_constant {
            let reason = "it is a variable, and only one that is `extern` and `const` is imported";
            return self.skip(variable.symbol, written, reason);
        }
        let link_name = self.link_name(variable);
        match symbol_check(link_name)
            .and_then(|()| self.ordinary_name(written))
            .and_then(|name| Ok((name, self.type_text(variable.type_id)?)))
        {
            Ok((name, constant_type)) => {
                let symbol = if link_name == name { String::new() } else { format!(", symbol = \"{link_name}\"") };
                let text = format!(
                    "@c_import(.{{ library = \"{}\"{symbol} }})\npub const {name}: {constant_type};\n",
                    self.library
                );
                self.add(variable.symbol, &name, ItemKind::Constant, &text);
                self.name_tell(variable.symbol, written, &name);
                self.flags_tell(variable.symbol, written, self.part_flags[variable.type_id as usize]);
            }
            Err(reason) => self.skip(variable.symbol, written, &reason),
        }
    }

    /// A constant, or a macro over a declaration of its name, `#define FIRST FIRST`, which says it again or is left out.
    /// Without a type it is untyped, R-261, and takes the one of each place it stands in.
    fn constant_write(&mut self, symbol: Symbol, written: &str, constant_type: Option<&str>, value: &str) {
        let name = match self.ordinary_name(written) {
            Ok(name) => name,
            Err(reason) => return self.skip(symbol, written, &reason),
        };
        let text = match constant_type {
            Some(constant_type) => format!("pub const {name}: {constant_type} = {value};\n"),
            None => format!("pub const {name} := {value};\n"),
        };
        match self.taken.get(&name).map(|taken| *taken == text) {
            None => {
                self.add(symbol, &name, ItemKind::Constant, &text);
                self.name_tell(symbol, written, &name);
            }
            Some(true) => {}
            Some(false) => {
                self.tell(symbol, written, ItemKind::Changed, "the macro over the declaration of its name is left out");
            }
        }
    }

    fn macro_write(&mut self, found: &Macro) {
        let written = self.header.text(found.symbol.name);
        let bound = match found.kind {
            MacroKind::FunctionLike if self.ordinary_name(written).is_ok_and(|name| self.taken.contains_key(&name)) => {
                let reason = "the function-like macro over the declaration of its name is left out";
                return self.tell(found.symbol, written, ItemKind::Changed, reason);
            }
            MacroKind::FunctionLike => return self.skip(found.symbol, written, "it is a function-like macro"),
            MacroKind::Unevaluated => {
                let reason = "clang evaluates it to no constant";
                return self.tell(found.symbol, written, ItemKind::Valueless, reason);
            }
            MacroKind::Oversized => return self.skip(found.symbol, written, self.header.text(found.text)),
            MacroKind::Formless => None,
            MacroKind::String => {
                string_literal(self.header.bytes(found.text)).map(|literal| ("*u8".to_owned(), literal))
            }
            MacroKind::Integer => self.macro_integer(found),
            MacroKind::Float if self.canonical(found.type_id).kind == TypeKind::LongDouble => None,
            MacroKind::Float => {
                let number = f64::from_bits(found.bits);
                // The shortest digits that read back as the value: in its own width, or untyped in an `f64` too, where
                // C's `0.1f` is no `0.1`.
                let literal = match self.canonical(found.type_id).kind {
                    TypeKind::Float if !found.is_of_literals_alone => format!("{:?}", number as f32),
                    _ => format!("{number:?}"),
                };
                self.type_text(found.type_id).ok().map(|constant| (constant, literal))
            }
        };
        // A value of literals alone is no declaration with a C type, but `UINT64_C` states one.
        let is_untyped = found.is_of_literals_alone && found.fixed_bits != 64;
        match bound {
            Some((constant_type, value)) => {
                let constant_type = (!is_untyped).then_some(constant_type.as_str());
                self.constant_write(found.symbol, written, constant_type, &value);
            }
            None => self.skip(found.symbol, written, "nya has no literal for its value"),
        }
    }

    fn macro_integer(&self, found: &Macro) -> Option<(String, String)> {
        let canonical = self.canonical(found.type_id);
        let own = self.type_text(found.type_id).ok()?;
        if canonical.kind == TypeKind::Bool {
            return Some((own, (found.bits != 0).to_string()));
        }
        if canonical.kind == TypeKind::Enum {
            let enumeration = &self.header.enums[canonical.first as usize];
            if !enumeration.is_anonymous
                && let Some(name) = self.enumerator_named(enumeration, found.bits)
            {
                return Some((own, format!(".{name}")));
            }
            let integer = enum_integer(enumeration)?;
            return Some((integer.to_owned(), integer_literal(found.bits, enumeration.is_signed)));
        }
        let signed = is_signed(canonical.kind) || (canonical.kind == TypeKind::Char && found.bits as i64 <= 0);
        // `UINT64_C(1)` is a `uint64_t` whichever of C's long types the target's suffix gives it.
        let own = match (found.fixed_bits, canonical.kind) {
            (64, TypeKind::Long | TypeKind::LongLong) => "s64".to_owned(),
            (64, TypeKind::UnsignedLong | TypeKind::UnsignedLongLong) => "u64".to_owned(),
            _ => own,
        };
        Some((own, integer_literal(found.bits, signed)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_header_names_its_scope_and_root() {
        assert_eq!(scope_name(Path::new("/c/SDL.h"), None), Ok("sdl".to_owned()));
        assert_eq!(scope_name(Path::new("/c/a-b.h"), Some("a_b")), Ok("a_b".to_owned()));
        for refused in ["/c/9p.h", "/c/a-b.h", "/c/struct.h", "/c/CON.h", "/c/lpt9.h"] {
            assert!(scope_name(Path::new(refused), None).is_err(), "{refused} names no scope");
        }
        assert_eq!(scope_name(Path::new("/c/com0.h"), None), Ok("com0".to_owned()));
        assert_eq!(include_root(Path::new("/c/include/SDL3/SDL.h")), Path::new("/c/include"));
        assert_eq!(include_root(Path::new("/c/src/lua.h")), Path::new("/c/src"));
    }

    #[test]
    fn names_and_literals_are_nyas() {
        assert_eq!(identifier("in"), Ok("in_".to_owned()));
        assert_eq!(identifier("SDL_Init"), Ok("SDL_Init".to_owned()));
        assert!(identifier("a$b").is_err());
        assert_eq!(string_literal(b"a\"\\\n\x01"), Some("\"a\\\"\\\\\\n\\u{1}\"".to_owned()));
        assert_eq!(string_literal(b"\xff"), None);
        assert_eq!(integer_literal(u64::MAX, true), "-1");
        assert_eq!(integer_literal(u64::MAX, false), "18446744073709551615");
    }

    #[test]
    fn a_comment_wraps_at_the_line_width() {
        let wrapped = comment_wrap("//!", &"word ".repeat(60));
        assert!(wrapped.lines().count() > 1 && wrapped.lines().all(|line| line.starts_with("//!")));
        assert!(wrapped.lines().all(|line| line.len() <= LINE_WIDTH));
    }
}
