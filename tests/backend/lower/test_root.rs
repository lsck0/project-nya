//! The root of `nya test`'s executable, R-009: what it reaches and the module that calls one test by its number.

use std::path::Path;

use backend::ir::module_verify;
use backend::ir::opcode::Opcode;
use backend::lower::{modules_lower, test_root_lower, tests_reach};

use super::program::{ROOT_PATH, program_load};

const TESTED: &str = "scope main;

const Wrong := struct { why: u32; };

const helped := fn() { };

const main := fn() { };

const unused := fn() { };

#test
const calls := fn() { helped(); };

#test
const may_fail := fn() -> Result(void, Wrong) { return .value({}); };
";

#[test]
fn the_root_calls_each_test_and_nothing_else_is_entered() {
    let loaded = program_load(&[(ROOT_PATH, TESTED)]);
    let tests = loaded.database.test_functions();
    let reached = tests_reach(&loaded, &tests);
    let modules = modules_lower(&loaded, &reached, |path: &Path| path.display().to_string());
    assert!(modules.iter().all(|module| module.entry.is_none()), "the program's own `main` is not entered");
    let main = modules.iter().find(|module| module.name == "main").expect("the root file has functions to lower");
    let lowered: Vec<String> = main.functions.iter().map(|function| main.symbols.text(function.symbol)).collect();
    assert!(lowered.iter().any(|symbol| symbol.contains("main.helped()")), "{lowered:?}");
    assert!(!lowered.iter().any(|symbol| symbol.contains("main.unused()")), "{lowered:?}");
    let root = test_root_lower(&loaded.database, &tests, &reached);
    module_verify(&root).expect("the root is valid IR");
    assert_eq!((root.entry, root.functions.len()), (Some(0), 1));
    let calls = root.functions[0].instructions.iter().filter(|instruction| instruction.opcode == Opcode::Call);
    assert_eq!(calls.count(), 3, "each test, and whether the second returned a failure");
}
