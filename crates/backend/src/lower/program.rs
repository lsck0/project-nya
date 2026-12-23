//! A checked program's modules: which functions each file's module holds, the entry among them, and where their trap
//! sites stand.

use std::path::Path;
use std::sync::Arc;

use frontend::diagnostic::LineIndex;
use frontend::loader::Loaded;

use super::{module_lower, module_sites_place};
use crate::ir::Module;

/// The function the root file's module enters, until the `root` item lands at P5.
const ROOT_FUNCTION: &str = "main";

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
            let returns_void = database.declaration_signature(declaration).function().is_some_and(|function| {
                function.result.as_named(database).is_some_and(|result| Some(result) == database.language_items().void)
            });
            let is_main = declaration.owner(database).is_none()
                && database.declaration_key(declaration).name == ROOT_FUNCTION
                && input.parameters.is_empty()
                && returns_void;
            if database.path(file) == root && is_main && entry.is_none() {
                entry = Some(inputs.len() as u32);
            }
            inputs.push(input);
            starts.push(database.declaration_start(declaration).expect("a lowered declaration stands in its file"));
        }
        if inputs.is_empty() {
            continue;
        }
        let name = module_name(&database.scope_path(file));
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

/// A module's name, which is its object's file name: its scope path with `-` for `.`. A path with a character a module
/// name does not take, or with a `-` of its own, ends in its hash, so `a-b.nl` and `a/b.nl` name two objects.
fn module_name(scope_path: &str) -> String {
    let is_own = |character: char| character.is_ascii_alphanumeric() || matches!(character, '_' | '.');
    let name: String = scope_path
        .chars()
        .map(|character| match character {
            '.' => '-',
            _ if is_own(character) => character,
            _ => '_',
        })
        .collect();
    match scope_path.chars().all(is_own) {
        true => name,
        false => format!("{name}-{:016x}", xxhash_rust::xxh3::xxh3_64(scope_path.as_bytes())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_of_like_paths_name_modules_of_their_own() {
        assert_eq!(module_name("std.io"), "std-io");
        let names = ["a.b", "a-b", "a_b", "a.-b", "a-.b", "\u{e9}"].map(module_name);
        for (index, name) in names.iter().enumerate() {
            assert!(name.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')), "{name}");
            assert!(!names[..index].contains(name), "{name} is named twice");
        }
    }
}
