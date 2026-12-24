//! A checked program's modules: which functions each file's module holds, the entry among them, and where their trap
//! sites stand.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use frontend::check::Implementation;
use frontend::database::{Database, Declaration, name_text};
use frontend::diagnostic::LineIndex;
use frontend::loader::{self, Layout, Loaded};

use super::{module_lower, module_sites_place};
use crate::ir::Module;

/// The function the root file's module enters, until the `root` item lands at P5.
const ROOT_FUNCTION: &str = "main";

/// Whether the declaration is the function a program enters, `main := fn()` with a body, whatever its body holds.
fn is_entry(database: &Database, declaration: Declaration) -> bool {
    declaration.owner(database).is_none()
        && database.declaration_key(declaration).name == ROOT_FUNCTION
        && database.declaration_signature(declaration).function().is_some_and(|function| {
            let result = function.result.as_named(database);
            function.implementation == Implementation::Body
                && function.parameters.is_empty()
                && result.is_some_and(|result| Some(result) == database.language_items().void)
        })
}

/// Whether the root file declares the program's entry.
pub fn entry_declared(loaded: &Loaded, root: &Path) -> bool {
    let database = &loaded.database;
    let file = database.file(root).expect("the root file that checked is loaded");
    database.file_summary(file).declarations.iter().any(|&declaration| is_entry(database, declaration))
}

/// One module per file that declares a function to lower, in load order, its functions in source order; the root
/// file's module carries the entry, its `main`. Each function's `function_code` is asked first, so the trace counts
/// the query the build loop keys on, COMPILER_SPEC, Salsa. A trap names its file by what `path_shown` gives its path.
pub fn program_lower(loaded: &Loaded, root: &Path, path_shown: impl Fn(&Path) -> String) -> Vec<Arc<Module>> {
    let database = &loaded.database;
    let mut modules = Vec::new();
    for loaded_file in &loaded.files {
        let file = loaded_file.file;
        let mut inputs = Vec::new();
        let mut starts = Vec::new();
        let mut entry = None;
        for declaration in database.declarations(file) {
            if database.function_code(declaration).is_none() {
                continue;
            }
            let Some(input) = database.function_input(declaration) else { continue };
            if database.path(file) == root && entry.is_none() && is_entry(database, declaration) {
                entry = Some(inputs.len() as u32);
            }
            inputs.push(input);
            starts.push(database.declaration_start(declaration).expect("a lowered declaration stands in its file"));
        }
        if inputs.is_empty() {
            continue;
        }
        let name = module_name(database.layout(), database.path(file));
        let mut module = module_lower(&name, &inputs, entry);
        let lines = LineIndex::new(database.text(file).bytes());
        module_sites_place(&mut module, &path_shown(database.path(file)), |function, offset| {
            let position = lines.position(starts[function] + offset);
            (position.line, position.column)
        });
        modules.push(Arc::new(module));
    }
    modules
}

/// The C libraries the lowered functions call into, R-057, by the name their `@c_import` states: what the link takes,
/// R-403, since an object names the C symbols of every function in it.
pub fn program_libraries(loaded: &Loaded) -> BTreeSet<String> {
    let database = &loaded.database;
    let mut libraries = BTreeSet::new();
    for declaration in loaded.files.iter().flat_map(|loaded_file| database.declarations(loaded_file.file)) {
        if database.function_code(declaration).is_none() {
            continue;
        }
        for &callee in &database.body_check(declaration).callees {
            let signature = database.declaration_signature(callee);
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

/// The module name of the file at `path`, its object's file name, in the letters, digits, `_` and `-` a module name
/// takes: its path under the project root without `.nl`, `--` for each `/`, and `-` with two hexadecimal digits for any
/// other byte; a file of the toolchain's `std/` opens with `std-_`, one of its `bindings/` with `bindings-_`, and one
/// not ending in `.nl` ends in `-_`. No two paths share a name, `a/b.nl` giving `a--b` and `a-b.nl` `a-2db`. One over
/// `MODULE_NAME_BYTES_MAX` keeps its start, cut between two bytes of the path, then `-h`, which no shorter name holds
/// there, and the 128-bit hash of all of it.
fn module_name(layout: &Layout, path: &Path) -> String {
    let (mut name, relative) = if let Ok(relative) = path.strip_prefix(&layout.std) {
        (format!("{}-_", loader::STD_DIRECTORY), relative)
    } else if let Ok(relative) = path.strip_prefix(layout.bindings()) {
        (format!("{}-_", loader::BINDINGS_DIRECTORY), relative)
    } else {
        (String::new(), path.strip_prefix(&layout.project).unwrap_or(path))
    };
    let mut start_bytes = name.len();
    let bytes = relative.as_os_str().as_encoded_bytes();
    let stem = bytes.strip_suffix(b".nl");
    for &byte in stem.unwrap_or(bytes) {
        match byte {
            b'/' => name.push_str("--"),
            b'_' | b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' => name.push(char::from(byte)),
            _ => name.push_str(&format!("-{byte:02x}")),
        }
        if name.len() <= MODULE_NAME_BYTES_MAX - MODULE_NAME_HASH_BYTES {
            start_bytes = name.len();
        }
    }
    if stem.is_none() {
        name.push_str("-_");
    }
    if name.len() > MODULE_NAME_BYTES_MAX {
        let hash = xxhash_rust::xxh3::xxh3_128(name.as_bytes());
        name.truncate(start_bytes);
        name.push_str(&format!("-h{hash:032x}"));
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_names_are_valid_and_tell_every_path_apart() {
        let layout = Layout { std: "/toolchain/std".into(), project: "/project".into() };
        let name = |path: &str| module_name(&layout, Path::new(path));
        assert_eq!(name("/project/main.nl"), "main");
        assert_eq!(name("/project/a/b.nl"), "a--b");
        assert_eq!(name("/project/a-b.nl"), "a-2db");
        assert_eq!(name("/toolchain/std/io.nl"), "std-_io");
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
            "/toolchain/std/io.nl",
            "/elsewhere/io.nl",
        ];
        let names: std::collections::BTreeSet<String> = paths.iter().map(|path| name(path)).collect();
        assert_eq!(names.len(), paths.len(), "{names:?}");
        let valid = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-');
        assert!(names.iter().all(|name| name.bytes().all(valid)), "{names:?}");
    }

    #[test]
    fn a_module_name_too_long_for_a_file_keeps_its_start_and_ends_in_a_hash() {
        let layout = Layout { std: "/toolchain/std".into(), project: "/project".into() };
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
