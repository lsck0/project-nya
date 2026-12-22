//! The backend's tests, one part per source file of `crates/backend`, and `crates/nya_native` through them, since only
//! `crates/backend` calls it. Hello's IR and the IR generator are `fuzz::generate_ir`'s, shared with the bench.

mod codegen_llvm;
mod ir;
mod link;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use backend::codegen_llvm::{CodegenOptions, Object, module_generate};
use backend::ir::{FunctionBuilder, Module, SymbolKind, Symbols, Type, Value};
use backend::link::executable_link;
use harness::sim::{Platform, ProcessCommand, ProcessOutput};

pub const HELLO_OUTPUT: &[u8] = b"hello, world\n";
/// Where the tests that link write, under the build's own directory.
pub const BUILD_DIRECTORY: &str = "target/backend_tests";

/// A module whose entry runs `body` and then calls C's `exit` with the `s32` it returns, so a test reads a computed
/// value from the exit code; `body` gets the builder and the `exit` symbol's address is made for it.
pub fn exit_module(name: &str, body: impl FnOnce(&mut FunctionBuilder, &mut Symbols) -> Value) -> Module {
    let mut symbols = Symbols::default();
    let main = symbols.add(SymbolKind::Function, format!("{name}.main").as_bytes());
    let exit = symbols.add(SymbolKind::CFunction, b"exit");
    let mut builder = FunctionBuilder::new(main, &[], Type::VOID);
    let status = body(&mut builder, &mut symbols);
    let exit_address = builder.address(exit);
    builder.call_c(exit_address, Type::VOID, &[status]);
    builder.return_value(None);
    Module { name: name.to_owned(), symbols, functions: vec![builder.finish()], entry: Some(0) }
}

/// Generates `module`, links it under `BUILD_DIRECTORY/<name>` with the real `cc` and runs it through `Processes`.
pub fn module_run(module: Module) -> ProcessOutput {
    let platform = Platform::real();
    let name = module.name.clone();
    let object = module_generate(&Arc::new(module), &CodegenOptions::host()).expect("the module generates");
    let executable = executable_build(&platform, &name, &[object]);
    platform
        .processes
        .run(&ProcessCommand { program: executable, arguments: Vec::new(), directory: None, environment: Vec::new() })
        .expect("the executable runs")
}

/// Links `objects` into `BUILD_DIRECTORY/<name>/<name>` and returns its path.
pub fn executable_build(platform: &Platform, name: &str, objects: &[Object]) -> PathBuf {
    let directory = Path::new(BUILD_DIRECTORY).join(name);
    let executable = directory.join(name);
    executable_link(platform, objects, &directory.join("objects"), &executable).expect("the objects link");
    executable
}
