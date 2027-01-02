//! A checked program's modules: which functions each file's module holds, the entry among them, and where their trap
//! sites stand.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use frontend::check::{Entry, Implementation};
use frontend::constant::ConstantData;
use frontend::database::{Database, Declaration, DeclarationKind, Instance, SourceFile, instance_index, name_text};
use frontend::loader::{self, Layout, Loaded};
use harness::meter::{Owner, owner_enter};

use super::{NamedConstant, NamedConstants, SiteFiles, module_lower_with_constants};
use crate::ir::Module;

/// The root file's declaration the program enters, `main := fn()` with a body, whatever its body holds.
fn entry_declaration(loaded: &Loaded, root: &Path) -> Option<Declaration> {
    let database = &loaded.database;
    let file = database.file(root).expect("the root file that checked is loaded");
    match database.entry_find(file) {
        Entry::Starts(declaration) => Some(declaration),
        Entry::WaitsFor(..) | Entry::Missing(..) => None,
    }
}

/// The modules of every function of the program, called or not: what `nya check -compiler_dump codegen` shows and the
/// differential runs compare.
pub fn program_lower(loaded: &Loaded, root: &Path, path_shown: impl Fn(&Path) -> String) -> Vec<Arc<Module>> {
    let _owner = owner_enter(Owner::Lower);
    let mut reached = instances_reach(&loaded.database, functions_declared(&loaded.database));
    reached.entry = entry_declaration(loaded, root);
    modules_lower(loaded, &reached, path_shown)
}

/// One module per scope that has a function to lower, a file and it under each set of arguments, in load order, its
/// functions in source order and after them the instances the walk placed in it, `InstancesReached`; the root file's
/// module carries the entry, if `reached` holds one. Each function's `function_code` is asked first, so the trace
/// counts the query the build loop keys on, COMPILER_SPEC, Salsa. A trap names its file by what `path_shown` gives its
/// path.
///
/// Over `entry_reach` it gives what an executable is made of, R-014: no object then names a C function that never runs,
/// whose library is no part of the link, R-403.
pub fn modules_lower(
    loaded: &Loaded,
    reached: &InstancesReached,
    path_shown: impl Fn(&Path) -> String,
) -> Vec<Arc<Module>> {
    let _owner = owner_enter(Owner::Lower);
    let database = &loaded.database;
    let mut site_files = SiteFiles::new(database, path_shown);
    let context = reached.context_start(database);
    let mut modules = Vec::new();
    for file in scopes_loaded(loaded) {
        let mut inputs = Vec::new();
        let mut declarations = Vec::new();
        let mut entry = None;
        for instance in file_instances(database, file, reached) {
            if database.instance_code(instance).is_none() {
                instance_assert_checked(database, instance);
                continue;
            }
            let Some(input) = database.instance_input(instance) else { continue };
            let declaration = instance.declaration(database);
            if reached.entry == Some(declaration) {
                entry = Some(inputs.len() as u32);
            }
            inputs.push(input);
            declarations.push(declaration);
        }
        if inputs.is_empty() {
            continue;
        }
        let name = scope_module_name(database, file);
        let constants = reached.constants.iter().filter(|placed| placed.file == file).map(|placed| placed.instance);
        let mut constants = constants_read(database, constants);
        constants.context = context.clone().filter(|_| entry.is_some());
        let mut module = module_lower_with_constants(&name, &inputs, &constants, entry);
        site_files.sites_place(&mut module, &declarations);
        modules.push(Arc::new(module));
    }
    modules
}

/// The constants that a module defines, whose values the check has given: one without is a mistake of `std`.
fn constants_read<Constants>(database: &Database, constants: Constants) -> NamedConstants
where
    Constants: Iterator<Item = Instance>,
{
    let mut read = NamedConstants::default();
    for constant in constants {
        let start = text_offset(&read.text);
        database.instance_symbol_write(constant, &mut read.text);
        let data = database.constant_data(constant);
        let data = data.unwrap_or_else(|| panic!("`{}` has no value", &read.text[start as usize..]));
        read.rows.push(NamedConstant { symbol: [start, text_offset(&read.text)], data });
    }
    read
}

fn text_offset(text: &str) -> u32 {
    u32::try_from(text.len()).expect("the symbols of a module's constants take under 4 GiB")
}

/// What the bodies that run reach, without the sides that never run, R-197, and the function the root file's module
/// enters, `None` where the program is entered elsewhere. `constants` are those that code or the value of another
/// constant names by its symbol, each once, in the module of the function from which the walk met it first.
pub struct InstancesReached {
    /// The instances with arguments and the functions of outlined files, in the order the walk reached them. An
    /// instance with arguments stands with the function that reached it first, so a function the walk never meets moves
    /// none of them to another module.
    placed: Vec<PlacedInstance>,
    constants: Vec<PlacedInstance>,
    /// Every instance a body that runs names and the functions the walk started from, by `instance_index`.
    reached: BTreeSet<u32>,
    entry: Option<Declaration>,
}

/// An instance and the file whose module holds its code.
#[derive(Clone, Copy)]
struct PlacedInstance {
    instance: Instance,
    file: SourceFile,
}

const _: () = assert!(size_of::<PlacedInstance>() == 12);

impl InstancesReached {
    fn holds(&self, instance: Instance) -> bool {
        self.reached.contains(&instance_index(instance))
    }

    /// What the program's context starts as, R-200; `None` where no body that runs names `context`.
    pub(super) fn context_start(&self, database: &Database) -> Option<Arc<ConstantData>> {
        let context = Instance::of(database, database.language_item("context")?);
        if !self.holds(context) {
            return None;
        }
        Some(database.constant_data(context).expect("a body that lowers names a context that starts as something"))
    }
}

/// The functions of the files' scopes, called or not.
fn functions_declared(database: &Database) -> Vec<Instance> {
    let mut functions = Vec::new();
    for file in database.scopes_lowered().into_iter().filter(|&file| !database.is_outlined(file)) {
        let summary = database.file_summary(file);
        for (entry, &declaration) in summary.entries.iter().zip(&summary.declarations) {
            if entry.kind == DeclarationKind::Function {
                functions.push(Instance::of(database, declaration));
            }
        }
    }
    functions
}

/// The scopes whose functions lower, R-229: each file in load order, then it under each set of arguments.
fn scopes_loaded(loaded: &Loaded) -> Vec<SourceFile> {
    let database = &loaded.database;
    let mut scopes = Vec::with_capacity(loaded.files.len());
    for loaded_file in &loaded.files {
        let file = loaded_file.file;
        scopes.extend(Some(file).filter(|&file| database.has_every_parameter(file)));
        scopes.extend(database.file_instances(file));
    }
    scopes
}

/// What the program's entry reaches; nothing where the root file declares none.
pub fn entry_reach(loaded: &Loaded, root: &Path) -> InstancesReached {
    let _owner = owner_enter(Owner::Lower);
    let database = &loaded.database;
    let entry = entry_declaration(loaded, root);
    let start = entry.map(|entry| Instance::of(database, entry));
    InstancesReached { entry, ..instances_reach(database, start.into_iter().collect()) }
}

/// Follows the bodies that run from `functions`, one function's whole reach before the next one's. A constant is
/// followed where a body names it, since its value may hold a function, and so is each constant its value names.
pub(super) fn instances_reach(database: &Database, functions: Vec<Instance>) -> InstancesReached {
    let mut placed = Vec::new();
    let mut constants = Vec::new();
    let mut named = BTreeSet::new();
    let mut reached = BTreeSet::new();
    let mut waiting = Vec::new();
    for function in functions {
        if !reached.insert(instance_index(function)) {
            continue;
        }
        let file = function.declaration(database).file(database);
        let start = PlacedInstance { instance: function, file };
        if !function.arguments(database).is_empty() || database.is_outlined(file) {
            placed.push(start);
        }
        waiting.push(start);
        while let Some(caller) = waiting.pop() {
            let constants_named = database.constants_named(caller.instance);
            for &constant in constants_named.iter().filter(|&&constant| named.insert(instance_index(constant))) {
                constants.push(PlacedInstance { instance: constant, file: caller.file });
            }
            let live = database.instance_live(caller.instance);
            for &callee in live.callees.iter().chain(&constants_named) {
                if !reached.insert(instance_index(callee)) {
                    continue;
                }
                let is_generic = !callee.arguments(database).is_empty();
                let declared_in = callee.declaration(database).file(database);
                let is_constant = database.is_constant(callee);
                // A constant has no code, so what its value holds stands with the function that reads it.
                let file = if is_generic || is_constant { caller.file } else { declared_in };
                let instance = PlacedInstance { instance: callee, file };
                if !is_constant && (is_generic || database.is_outlined(declared_in)) {
                    placed.push(instance);
                }
                waiting.push(instance);
            }
        }
    }
    InstancesReached { placed, constants, reached, entry: None }
}

/// What the module of `file` lowers, those that lower to nothing among them: the functions of the file that are
/// reached, then the instances the walk placed in it. An outlined file's own functions are among the placed.
fn file_instances(database: &Database, file: SourceFile, reached: &InstancesReached) -> Vec<Instance> {
    let own = if database.is_outlined(file) { Vec::new() } else { database.declarations(file) };
    let own = own.into_iter().map(|declaration| Instance::of(database, declaration));
    let own_reached = own.filter(|&instance| reached.holds(instance));
    let placed = reached.placed.iter().filter(|placed| placed.file == file).map(|placed| placed.instance);
    own_reached.chain(placed).collect()
}

/// The C libraries the functions `reached` call into, R-057, by the name their `@c_import` states: what the link of
/// `modules_lower`'s modules takes, R-403. A call on a side that never runs, R-197, or in a function the entry never
/// reaches adds none.
pub fn program_libraries(loaded: &Loaded, reached: &InstancesReached) -> BTreeSet<String> {
    let _owner = owner_enter(Owner::Lower);
    let database = &loaded.database;
    let mut libraries = BTreeSet::new();
    for instance in scopes_loaded(loaded).into_iter().flat_map(|file| file_instances(database, file, reached)) {
        if database.instance_code(instance).is_none() {
            continue;
        }
        for &callee in &database.instance_live(instance).callees {
            let signature = database.declaration_signature(callee.declaration(database));
            let Some(function) = signature.function() else { continue };
            if let Implementation::CImport { library, .. } = &function.implementation {
                libraries.insert(name_text(database, *library).to_owned());
            }
        }
    }
    libraries
}

/// The longest module name: a file name of 255 bytes, the most a file system takes, less `.<part>.o` of a split
/// module's object, whose number has at most 8 digits for the `u32` functions a module counts.
const MODULE_NAME_BYTES_MAX: usize = 255 - ".12345678.o".len();
/// `-h` and the 32 hexadecimal digits that end the name of a path too long for one.
const MODULE_NAME_HASH_BYTES: usize = 2 + 32;

/// Panics on an instance of a generic function that the program reaches and that did not check: a program's own was
/// reported before anything lowers, and a `std` one is a mistake of `std`, never of the program, R-337.
fn instance_assert_checked(database: &Database, instance: Instance) {
    if let Some(diagnostic) = database.instance_check(instance).diagnostics.first() {
        panic!("`{}` does not check: {}", database.instance_symbol(instance), diagnostic.message);
    }
}

/// The module name of the file at `path`, its object's file name, in the letters, digits, `_` and `-` a module name
/// takes: its path under the project root without `.nl`, `--` for each `/`, and `-` with two hexadecimal digits for any
/// other byte; a file in the toolchain's `lib/` opens with the name of its folder there and `-_`, `std-_` or
/// `bindings-_`, and one not ending in `.nl` ends in `-_`. No two paths share a name, `a/b.nl` giving `a--b` and
/// `a-b.nl` `a-2db`. One over `MODULE_NAME_BYTES_MAX` keeps its start, cut between two bytes of the path, then `-h`,
/// which no shorter name holds there, and the 128-bit hash of all of it.
pub fn module_name(layout: &Layout, path: &Path) -> String {
    module_name_under(layout, path, "")
}

/// The module name of a scope: its file's and, under arguments, `-s` and the 128-bit hash of what its symbols write of
/// them, which no path gives.
fn scope_module_name(database: &Database, file: SourceFile) -> String {
    module_name_under(database.layout(), database.path(file), &database.arguments_symbol(file))
}

fn module_name_under(layout: &Layout, path: &Path, arguments: &str) -> String {
    let library = &layout.library;
    let mut name = String::new();
    let relative = if let Some(shipped) = library.scope_path(path) {
        shipped.scope.bytes().for_each(|byte| module_name_byte_push(&mut name, byte));
        name.push_str("-_");
        shipped.relative
    } else if let Ok(relative) = path.strip_prefix(library.bindings()) {
        name.push_str(&format!("{}-_", loader::BINDINGS_DIRECTORY));
        relative
    } else {
        path.strip_prefix(&layout.project).unwrap_or(path)
    };
    let mut start_bytes = name.len();
    let bytes = relative.as_os_str().as_encoded_bytes();
    let stem = bytes.strip_suffix(b".nl");
    for &byte in stem.unwrap_or(bytes) {
        module_name_byte_push(&mut name, byte);
        if name.len() <= MODULE_NAME_BYTES_MAX - MODULE_NAME_HASH_BYTES {
            start_bytes = name.len();
        }
    }
    if stem.is_none() {
        name.push_str("-_");
    }
    if !arguments.is_empty() {
        name.push_str(&format!("-s{:032x}", xxhash_rust::xxh3::xxh3_128(arguments.as_bytes())));
    }
    if name.len() > MODULE_NAME_BYTES_MAX {
        let hash = xxhash_rust::xxh3::xxh3_128(name.as_bytes());
        name.truncate(start_bytes);
        name.push_str(&format!("-h{hash:032x}"));
    }
    name
}

/// Adds one byte of a path to a module name.
fn module_name_byte_push(name: &mut String, byte: u8) {
    match byte {
        b'/' => name.push_str("--"),
        b'_' | b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' => name.push(char::from(byte)),
        _ => name.push_str(&format!("-{byte:02x}")),
    }
}

#[cfg(test)]
mod tests {
    use frontend::loader::Library;

    use super::*;

    #[test]
    fn module_names_are_valid_and_tell_every_path_apart() {
        let layout =
            Layout { library: Library::of_scopes("/toolchain", &["engine", "std"]), project: "/project".into() };
        let name = |path: &str| module_name(&layout, Path::new(path));
        assert_eq!(name("/project/main.nl"), "main");
        assert_eq!(name("/project/a/b.nl"), "a--b");
        assert_eq!(name("/project/a-b.nl"), "a-2db");
        assert_eq!(name("/toolchain/std/io.nl"), "std-_io");
        assert_eq!(name("/toolchain/engine/window.nl"), "engine-_window");
        let paths = [
            "/project/a/b.nl",
            "/project/a-b.nl",
            "/project/a.b.nl",
            "/project/a--b.nl",
            "/project/a-2db.nl",
            "/project/a_b.nl",
            "/project/a b.nl",
            "/project/\u{e9}.nl",
            "/project/main",
            "/project/main.nl",
            "/project/std/io.nl",
            "/project/std-_io.nl",
            "/project/engine/io.nl",
            "/toolchain/std/io.nl",
            "/toolchain/engine/io.nl",
            "/elsewhere/io.nl",
        ];
        let names: std::collections::BTreeSet<String> = paths.iter().map(|path| name(path)).collect();
        assert_eq!(names.len(), paths.len(), "{names:?}");
        let valid = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-');
        assert!(names.iter().all(|name| name.bytes().all(valid)), "{names:?}");
    }

    #[test]
    fn a_module_name_too_long_for_a_file_keeps_its_start_and_ends_in_a_hash() {
        let layout =
            Layout { library: Library::of_scopes("/toolchain", &["engine", "std"]), project: "/project".into() };
        let name = |stem: &str| module_name(&layout, Path::new(&format!("/project/{stem}.nl")));
        let longest = "a".repeat(MODULE_NAME_BYTES_MAX);
        assert_eq!(name(&longest), longest, "a name that fits stays as it is");
        let start_bytes = MODULE_NAME_BYTES_MAX - MODULE_NAME_HASH_BYTES;
        let mut names = std::collections::BTreeSet::new();
        // Each escape met by the cut at each of its bytes, and paths that differ only past it.
        for letters in 0..4 {
            for unit in ["\u{e9}", "/b", "-", "b"] {
                for end in ["", "a", "b", "-", "/a"] {
                    let stem = format!("{}{}{end}", "a".repeat(letters), unit.repeat(MODULE_NAME_BYTES_MAX + 1));
                    let found = name(&stem);
                    assert!(found.len() <= MODULE_NAME_BYTES_MAX && found.len() > start_bytes, "{found}");
                    let (start, hash) = found.rsplit_once("-h").expect("a cut name ends in its hash");
                    assert_eq!(hash.len(), 32, "{found}");
                    let whole = [&["-c3", "-a9", "--", "-2d", "a", "b"][..]].concat();
                    let mut rest = start;
                    while let Some(next) = whole.iter().find_map(|escape| rest.strip_prefix(escape)) {
                        rest = next;
                    }
                    assert_eq!(rest, "", "{found} is cut inside an escape");
                    assert!(names.insert(found), "{stem} shares its name");
                }
            }
        }
        // What a cut name spells is another path's text too, and that path's name differs, since `-` is escaped.
        let cut = name(&"b".repeat(MODULE_NAME_BYTES_MAX + 1));
        assert_ne!(name(&cut), cut);
        let part = format!("{cut}.{:08}.o", 0);
        assert!(part.len() <= 255, "a part's object has a file's name: {part}");
    }
}
