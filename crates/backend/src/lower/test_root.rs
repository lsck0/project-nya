//! What the executable of `nya test` is made of, R-009, in place of a program's own entry.
//!
//! 1. `tests_reach` follows the bodies from every test, and from the functions that ask a returned value whether it is
//!    a failure.
//! 2. `modules_lower` gives the modules of what they reach, as it does for a build.
//! 3. `test_root_lower` gives the root's own module of one function: it takes the number of a test, calls that test and
//!    returns how it ended, `TEST_PASSED` or `TEST_FAILED`. The C `main` takes the number from the command line, so each
//!    test runs in a process of its own and one that traps ends no other. After the call it writes the line that the
//!    command line gives it, since a test that ends its process by itself chooses the status and has not passed.
// temporary(test_root): until P7

use std::sync::Arc;

use frontend::check::{TestFunction, TestResult};
use frontend::database::{Database, Instance};
use frontend::loader::Loaded;
use harness::meter::{Owner, owner_enter};

use super::program::{InstancesReached, instances_reach};
use super::{LayoutParts, SymbolTable, ir_type, layouts_each};
use crate::ir::opcode::Opcode;
use crate::ir::{Class, FunctionBuilder, Module, SymbolKind, Type};

/// The status of a test that returned and is no failure.
pub const TEST_PASSED: u8 = 0;
/// The status of a test that returned a failure.
pub const TEST_FAILED: u8 = 1;
/// What the root returns for a number that no test has.
const TEST_UNKNOWN: u8 = 2;

/// The root's symbol, which no path spells.
const ROOT_SYMBOL: &str = "test root";
/// The root's module, a name `module_name` gives no file, since two hexadecimal digits follow each of its `-`.
const ROOT_MODULE: &str = "-test_root";

/// What the tests of a program reach.
pub fn tests_reach(loaded: &Loaded, tests: &[TestFunction]) -> InstancesReached {
    let _owner = owner_enter(Owner::Lower);
    let database = &loaded.database;
    let called = tests.iter().map(|test| Instance::of(database, test.declaration));
    let asked = tests.iter().filter_map(|test| match test.result {
        TestResult::MayFail(asked) => Some(asked),
        TestResult::Nothing | TestResult::TakesArguments | TestResult::Wrong => None,
    });
    instances_reach(database, called.chain(asked).collect())
}

/// The root's module, the one with an entry, over what `tests_reach` gives. The number of a test is its place in
/// `tests`.
pub fn test_root_lower(database: &Database, tests: &[TestFunction], reached: &InstancesReached) -> Arc<Module> {
    let _owner = owner_enter(Owner::Lower);
    let _span = harness::probe!("lower.test_root", tests.len() as u64);
    let context = reached.context_start(database);
    let mut symbols = SymbolTable::default();
    let status = Type::class(Class::U32);
    let symbol = symbols.add(SymbolKind::Function, ROOT_SYMBOL.as_bytes());
    let mut root = RootFunction { database, symbols, builder: FunctionBuilder::new(symbol, &[status], status) };
    let unknown = root.builder.label();
    let mut calls = Vec::with_capacity(tests.len());
    calls.extend(tests.iter().map(|_| root.builder.label()));
    let mut cases = Vec::with_capacity(tests.len());
    cases.extend(calls.iter().enumerate().map(|(number, call)| (number as u128, call.block())));
    let number = root.builder.parameter(0);
    root.builder.switch_without_arguments(number, unknown.block(), &cases);
    for (test, call) in tests.iter().zip(calls) {
        root.builder.label_begin(call, &[]);
        root.test_call(test);
    }
    root.builder.label_begin(unknown, &[]);
    root.status_return(TEST_UNKNOWN);
    let functions = vec![root.builder.finish()];
    root.symbols.symbols.context = context.map(|data| root.symbols.add_constant(&data));
    Arc::new(Module { name: ROOT_MODULE.to_owned(), symbols: root.symbols.symbols, functions, entry: Some(0) })
}

/// The root's function while it is written.
struct RootFunction<'db> {
    database: &'db Database,
    symbols: SymbolTable,
    builder: FunctionBuilder,
}

impl RootFunction<'_> {
    /// Calls the test in the block begun last and returns how it ended.
    fn test_call(&mut self, test: &TestFunction) {
        let database = self.database;
        let callee = self.symbols.add(SymbolKind::Function, database.function_symbol(test.declaration).as_bytes());
        let TestResult::MayFail(asked) = test.result else {
            self.builder.call(callee, Type::VOID, &[]);
            self.status_return(TEST_PASSED);
            return;
        };
        let is_failure = self.symbols.add(SymbolKind::Function, database.instance_symbol(asked).as_bytes());
        let input = database.function_input(test.declaration).expect("a test that checked lowers");
        let builder = &mut self.builder;
        let layouts = layouts_each(&input, |layout: LayoutParts| layout.add_to(builder));
        let returned_type = ir_type(input.result, &layouts);
        let returned = builder.call(callee, returned_type, &[]);
        let place = builder.local(returned_type);
        match returned_type.as_layout() {
            Some(_) => builder.copy(returned_type, place, returned),
            None => builder.store(returned_type, place, returned),
        }
        let answer = builder.call(is_failure, Type::class(Class::B8), &[place]);
        let no = builder.integer(Class::B8, 0);
        let has_failed = builder.compare(Opcode::NotEqual, answer, no);
        let [failed, passed] = [builder.label(), builder.label()];
        builder.branch(has_failed, (failed.block(), &[]), (passed.block(), &[]));
        builder.label_begin(failed, &[]);
        self.status_return(TEST_FAILED);
        self.builder.label_begin(passed, &[]);
        self.status_return(TEST_PASSED);
    }

    fn status_return(&mut self, status: u8) {
        let status = self.builder.integer(Class::U32, u128::from(status));
        self.builder.return_value(Some(status));
    }
}
