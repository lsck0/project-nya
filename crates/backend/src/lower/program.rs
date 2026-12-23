//! A checked program's modules: which functions each file's module holds, the entry among them, and where their trap
//! sites stand.

use std::path::Path;
use std::sync::Arc;

use frontend::check::Implementation;
use frontend::database::{Database, Declaration};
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
/// the query the build loop keys on, COMPILER_SPEC, Salsa.
pub fn program_lower(loaded: &Loaded, root: &Path) -> Vec<Arc<Module>> {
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
        module_sites_place(&mut module, &database.path(file).to_string_lossy(), |function, offset| {
            let position = lines.position(starts[function] + offset);
            (position.line, position.column)
        });
        modules.push(Arc::new(module));
    }
    modules
}

/// The module name of the file at `path`, its object's file name, in the letters, digits, `_` and `-` a module name
/// takes: its path under the project root without `.nl`, `--` for each `/`, and `-` with two hexadecimal digits for any
/// other byte; a file of the toolchain's `std/` opens with `std-_`, and one not ending in `.nl` ends in `-_`. No two
/// paths share a name, `a/b.nl` giving `a--b` and `a-b.nl` `a-2db`.
fn module_name(layout: &Layout, path: &Path) -> String {
    let (mut name, relative) = match path.strip_prefix(&layout.std) {
        Ok(relative) => (format!("{}-_", loader::STD_DIRECTORY), relative),
        Err(_) => (String::new(), path.strip_prefix(&layout.project).unwrap_or(path)),
    };
    let bytes = relative.as_os_str().as_encoded_bytes();
    let stem = bytes.strip_suffix(b".nl");
    for &byte in stem.unwrap_or(bytes) {
        match byte {
            b'/' => name.push_str("--"),
            b'_' | b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' => name.push(char::from(byte)),
            _ => name.push_str(&format!("-{byte:02x}")),
        }
    }
    if stem.is_none() {
        name.push_str("-_");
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
}
