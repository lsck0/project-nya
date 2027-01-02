//! A program's modules: which file's holds the entry, which functions each holds, and where their trap sites stand.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use backend::codegen_llvm::{CodegenOptions, modules_generate};
use backend::ir::opcode::Opcode;
use backend::ir::{Module, module_verify};
use backend::lower::{entry_reach, function_hash, module_lower, modules_lower, program_libraries, program_lower};
use frontend::check::FunctionInput;
use frontend::loader::{self, Layout, Library, Loaded};
use fuzz::checkout::std_write;
use harness::jobs::SimulatedExecutor;
use harness::sim::{Faults, Platform, Seed};

use crate::module_run;

pub const ROOT_PATH: &str = "/project/main.nl";
const ROOT: &str = "scope main;

const shapes := scope \"shapes\";

const main := fn() {
    const inner := fn() {
        let side := shapes.side(1);
    };
    inner();
};
";
const SHAPES: &str = "scope shapes;

pub const side := fn(length: u32) -> u32 {
    return length + 1;
};

const main := fn() {};
";
const LIMITS: &str = "scope limits;\n\npub const LIMIT := 1;\n\nconst _ := fn() {};\n\nconst _ := fn() {};\n\n\
    const _ := fn() { const h := fn() -> s32 { return 3; }; };\n\n\
    const _ := fn() { const h := fn() -> s32 { return 3; }; };\n";

/// The program of `files`, the root among them at `ROOT_PATH`, over the checkout's `std/`.
pub fn program_load(files: &[(&str, &str)]) -> Loaded {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    for (path, text) in files {
        platform.files.write(Path::new(path), text.as_bytes()).expect("the simulated file system writes");
    }
    std_write(platform.files.as_ref(), Path::new("/toolchain/std"));
    let layout =
        Layout { library: Library::of_scopes("/toolchain", &["engine", "std"]), project: PathBuf::from("/project") };
    let mut loaded = loader::load(
        &platform,
        &SimulatedExecutor::new(Seed(0)),
        layout,
        Path::new(ROOT_PATH),
        backend::lower::spirv_compile,
    );
    loaded.database.code_hasher_install(function_hash);
    loaded
}

/// The modules `nya build` makes of the program.
fn executable_modules(loaded: &Loaded) -> Vec<Arc<Module>> {
    let root = Path::new(ROOT_PATH);
    modules_lower(loaded, &entry_reach(loaded, root), |path| path.to_string_lossy().into_owned())
}

/// The names of the C libraries the link of `main` takes.
fn libraries_linked(main: &str) -> Vec<String> {
    let loaded = program_load(&[(ROOT_PATH, main)]);
    for &file in loaded.database.files() {
        let (diagnostics, form) = loaded.file_check(file);
        assert!(diagnostics.is_empty() && form.is_none(), "{main}: {diagnostics:?} {form:?}");
    }
    program_libraries(&loaded, &entry_reach(&loaded, Path::new(ROOT_PATH))).into_iter().collect()
}

#[test]
fn a_description_that_two_files_read_is_defined_once() {
    let node = "scope node;\n\nconst meta := scope \"std/meta\";\n\n\
        pub const Left := struct {\n    right: ?*Right;\n};\n\n\
        pub const Right := struct {\n    left: ?*Left;\n};\n\n\
        pub const size := fn() -> u64 {\n    return meta.type_info(Left).size;\n};\n";
    let main = "scope main;\n\nconst meta := scope \"std/meta\";\nconst node := scope \"node\";\n\n\
        const main := fn() {\n    let sum := node.size() + meta.type_info(node.Right).size;\n};\n";
    let loaded = program_load(&[(ROOT_PATH, main), ("/project/node.nl", node)]);
    let modules = executable_modules(&loaded);
    for module in &modules {
        assert_eq!(module_verify(module), Ok(()), "{}", module.name);
    }
    let defined: Vec<String> =
        modules.iter().flat_map(|module| module.constant_items()).map(|item| item.constant).collect();
    for name in ["node.Left", "node.Right"] {
        let of_type = defined.iter().filter(|constant| constant.ends_with(&format!("type_info(...)[{name}]")));
        assert_eq!(of_type.count(), 1, "{name}: {defined:?}");
    }
}

#[test]
fn a_library_only_an_instance_of_a_generic_function_calls_is_linked() {
    let program = "scope main;\n\n@c_import(.{ library = \"c\" }) const abs: fn(value: s32) -> s32;\n\n\
        const size := fn(value: $T) -> s32 {\n    return abs(3);\n};\n\nconst main := fn() {\n    CALL\n};\n";
    assert_eq!(libraries_linked(&program.replace("CALL", "let held := size(true);")), ["c"]);
    assert_eq!(libraries_linked(&program.replace("CALL", "")), Vec::<String>::new(), "no instance, no library");
}

#[test]
fn a_library_only_a_reached_function_of_std_calls_is_linked() {
    let program = "scope main;\n\nconst io := scope \"std/io\";\n\nconst main := fn() {\n    CALL\n};\n";
    assert_eq!(libraries_linked(&program.replace("CALL", "io.println(\"hello\");")), ["c"]);
    assert_eq!(libraries_linked(&program.replace("CALL", "")), Vec::<String>::new(), "std/io is imported alone");
    let dead = "if false {\n        let held := fn() { io.println(\"hello\"); };\n        held();\n    }";
    assert_eq!(libraries_linked(&program.replace("CALL", dead)), Vec::<String>::new(), "R-197");
}

#[test]
fn a_library_only_a_side_that_never_runs_calls_is_not_linked() {
    let program = "scope main;\n\nconst IS_THERE := VALUE;\n\n\
        @c_import(.{ library = \"c\" }) const abs: fn(value: s32) -> s32;\n\n\
        const main := fn() {\n    if IS_THERE {\n        let held := abs(3);\n    }\n};\n";
    assert_eq!(libraries_linked(&program.replace("VALUE", "true")), ["c"]);
    assert_eq!(libraries_linked(&program.replace("VALUE", "false")), Vec::<String>::new(), "R-197");
}

#[test]
fn r403_a_library_only_a_function_main_never_reaches_calls_is_not_linked() {
    let program = "scope main;\n\n@c_import(.{ library = \"c\" }) const abs: fn(value: s32) -> s32;\n\n\
        const inner := fn() -> s32 {\n    return abs(3);\n};\n\n\
        const outer := fn() -> s32 {\n    return inner();\n};\n\nconst main := fn() {\n    CALL\n};\n";
    assert_eq!(libraries_linked(&program.replace("CALL", "let held := outer();")), ["c"], "through another function");
    assert_eq!(libraries_linked(&program.replace("CALL", "")), Vec::<String>::new());
}

#[test]
fn r403_a_library_only_a_function_of_another_file_calls_is_linked_where_main_reaches_it() {
    let shapes = "scope shapes;\n\n@c_import(.{ library = \"c\" }) const abs: fn(value: s32) -> s32;\n\n\
        pub const side := fn() -> s32 {\n    return abs(3);\n};\n\nconst main := fn() {\n    let held := side();\n};\n";
    let root = "scope main;\n\nconst shapes := scope \"shapes\";\n\nconst main := fn() {\n    CALL\n};\n";
    for (call, linked) in [("let held := shapes.side();", vec!["c".to_owned()]), ("", Vec::new())] {
        let loaded = program_load(&[(ROOT_PATH, &root.replace("CALL", call)), ("/project/shapes.nl", shapes)]);
        let reached = entry_reach(&loaded, Path::new(ROOT_PATH));
        let libraries: Vec<String> = program_libraries(&loaded, &reached).into_iter().collect();
        assert_eq!(libraries, linked, "the `main` of another file is no entry");
    }
}

#[test]
fn r197_an_executable_s_modules_hold_what_main_reaches_and_a_check_s_every_function() {
    let shapes = "scope shapes;\n\npub const side := fn() -> s32 {\n    return 3;\n};\n";
    let root = "scope main;\n\nconst shapes := scope \"shapes\";\n\nconst unused := fn() -> s32 {\n    \
        return shapes.side();\n};\n\nconst used := fn() -> s32 {\n    return 1;\n};\n\n\
        const main := fn() {\n    let held := used();\n};\n";
    let loaded = program_load(&[(ROOT_PATH, root), ("/project/shapes.nl", shapes)]);
    let own = |modules: &[Arc<Module>]| -> Vec<String> {
        let own = modules.iter().filter(|module| ["main", "shapes"].contains(&module.name.as_str()));
        own.flat_map(|module| module.functions.iter().map(|function| module.symbols.text(function.symbol))).collect()
    };
    let shown = |path: &Path| path.to_string_lossy().into_owned();
    let executable = executable_modules(&loaded);
    assert_eq!(own(&executable), ["main.used() -> s32", "main.main() -> void"]);
    assert_eq!(own(&program_lower(&loaded, Path::new(ROOT_PATH), shown)).len(), 4);
}

/// An instance stands in the module of the function that reaches it first from `main`, so a function nothing calls, in
/// the same file or in one before it, changes no object: not its bytes, and not which module holds what.
#[test]
fn r197_a_function_nothing_calls_moves_no_instance_to_another_module() {
    let root = "scope main;\n\nconst early := scope \"early\";\n\nconst shared := scope \"shared\";\n\n\
        const main := fn() {\n    early.draw();\n    let first := shared.size(true);\n    \
        let second := shared.size(1);\n};\n";
    let early = "scope early;\n\nconst shared := scope \"shared\";\n\npub const draw := fn() {};\n";
    let shared = "scope shared;\n\npub const size := fn(value: $T) -> s32 {\n    return 3;\n};\n";
    let uncalled = "\nconst uncalled := fn() -> s32 {\n    return shared.size(1) + shared.size(true);\n};\n";
    let built = |root: &str, early: &str| {
        let files = [(ROOT_PATH, root), ("/project/early.nl", early), ("/project/shared.nl", shared)];
        let modules = executable_modules(&program_load(&files));
        let main = modules.iter().find(|module| module.name == "main").expect("`main` lowers");
        let symbols = main.functions.iter().map(|function| main.symbols.text(function.symbol));
        assert_eq!(symbols.filter(|symbol| symbol.starts_with("shared.size")).count(), 2, "`main` reaches both first");
        let objects = modules_generate(&SimulatedExecutor::new(Seed(0)), modules, &CodegenOptions::host());
        let objects = objects.into_iter().map(|object| object.expect("the module generates"));
        objects.map(|object| (object.name, object.bytes)).collect::<Vec<_>>()
    };
    let without = built(root, early);
    assert!(built(root, &format!("{early}{uncalled}")) == without, "uncalled in a file before `main.nl`");
    assert!(built(&format!("{root}{uncalled}"), early) == without, "uncalled in `main.nl`");
}

/// Each way a body that runs holds a function, R-197: `held` is lowered with it, and alone nothing lowers it.
#[test]
fn r197_a_function_is_reached_by_a_call_a_defer_and_a_value() {
    let program = "scope main;\n\nconst held := fn(value: s32) -> s32 {\n    return value;\n};\n\n\
        const TABLE: (fn(value: s32) -> s32)[1] = .{ held };\n\n\
        const run := fn(step: fn(value: s32) -> s32) -> s32 {\n    return step(1);\n};\n\n\
        const Holder := struct {\n    step: fn(value: s32) -> s32;\n};\n\n\
        const HOLDER: Holder = .{ step = held };\n\nconst main := fn() {\n    BODY\n};\n";
    let holds = |body: &str| {
        let loaded = program_load(&[(ROOT_PATH, &program.replace("BODY", body))]);
        for &file in loaded.database.files() {
            let (diagnostics, form) = loaded.file_check(file);
            assert!(diagnostics.is_empty() && form.is_none(), "{body}: {diagnostics:?} {form:?}");
        }
        let modules = executable_modules(&loaded);
        let mut functions = modules
            .iter()
            .flat_map(|module| module.functions.iter().map(|function| module.symbols.text(function.symbol)));
        functions.any(|symbol| symbol.starts_with("main.held("))
    };
    for body in [
        "let called := held(1);",
        "let passed := run(held);",
        "defer {\n        let called := held(1);\n    }",
        "let step := held;",
        "let step := TABLE[0];",
        "let holder := HOLDER;",
        "let called := run(fn(value: s32) -> s32 { return held(value); });",
    ] {
        assert!(holds(body), "{body}");
    }
    for body in ["", "if false {\n        let called := held(1);\n    }"] {
        assert!(!holds(body), "{body}");
    }
}

/// A function that a body declares is lowered where a body that runs reaches it, a literal and a named one alike.
#[test]
fn a_function_declared_on_a_side_that_never_runs_is_not_lowered() {
    let program = "scope main;\n\nconst IS_THERE := VALUE;\n\n\
        @c_import(.{ library = \"c\" }) const abs: fn(value: s32) -> s32;\n\n\
        const run := fn(step: fn() -> s32) -> s32 {\n    return step();\n};\n\n\
        const size := fn(value: $T) -> s32 {\n    return abs(3);\n};\n\n\
        const TABLE: (fn() -> s32)[1] = .{ fn() -> s32 { return HELD; } };\n\n\
        const main := fn() {\n    if IS_THERE {\n        SIDE\n    }\n};\n";
    let sides = [
        ("a literal", "let held := run(fn() -> s32 { return abs(3); });", "1"),
        ("a named function", "const inner := fn() -> s32 { return abs(3); };\n        let held := inner();", "1"),
        (
            "a named function that a literal reaches",
            "const inner := fn() -> s32 { return abs(3); };\n        \
             let held := run(fn() -> s32 { return inner(); });",
            "1",
        ),
        ("a generic function that a literal calls", "let held := run(fn() -> s32 { return size(true); });", "1"),
        ("a literal in a constant", "let held := run(TABLE[0]);", "abs(3)"),
    ];
    for (declared, side, held) in sides {
        let program = program.replace("SIDE", side).replace("HELD", held);
        assert_eq!(libraries_linked(&program.replace("VALUE", "true")), ["c"], "{declared}");
        assert_eq!(libraries_linked(&program.replace("VALUE", "false")), Vec::<String>::new(), "{declared}, R-197");
    }
}

#[test]
fn the_root_s_own_main_is_the_entry_and_a_file_without_a_function_has_no_module() {
    let root = ROOT.replacen("\n\n", "\n\nconst limits := scope \"limits\";\n", 1);
    let files = [(ROOT_PATH, root.as_str()), ("/project/shapes.nl", SHAPES), ("/project/limits.nl", LIMITS)];
    let loaded = program_load(&files);
    let modules = program_lower(&loaded, Path::new(ROOT_PATH), |path| path.to_string_lossy().into_owned());
    let mut entries = Vec::new();
    for module in &modules {
        assert_eq!(module_verify(module), Ok(()), "{}", module.name);
        assert_ne!(module.name, "limits", "constants and functions nothing can name lower to nothing");
        let entry = module.entry.map(|entry| module.symbols.text(module.functions[entry as usize].symbol));
        entries.extend(entry.map(|symbol| (module.name.clone(), symbol)));
    }
    assert_eq!(entries, [("main".to_owned(), "main.main() -> void".to_owned())]);
    let shapes = modules.iter().find(|module| module.name == "shapes").expect("shapes lowers");
    let sites: Vec<_> = shapes.functions.iter().flat_map(|function| &function.sites).collect();
    assert_eq!(sites.len(), 1, "the addition's overflow check");
    assert_eq!((sites[0].line, sites[0].column), (4, 19), "R-121: the `+` in its file");
}

/// An index outside `std` stands in the function that writes it, R-121: its bounds traps
/// stand in that function and name its own `[`.
#[test]
fn an_index_is_lowered_where_the_program_writes_it() {
    let root = "scope main;

const pick := fn(values: Slice(*s32), index: s32) -> s32 {
    return values[index];
};

const taken := fn(values: Slice(*s32), index: s32) -> Slice(*s32) {
    return values[index..];
};

const main := fn() {};
";
    let loaded = program_load(&[(ROOT_PATH, root)]);
    let modules = program_lower(&loaded, Path::new(ROOT_PATH), |path| path.to_string_lossy().into_owned());
    let mut places = Vec::new();
    for module in &modules {
        assert_eq!(module_verify(module), Ok(()), "{}", module.name);
        for function in &module.functions {
            let symbol = module.symbols.text(function.symbol);
            if !symbol.starts_with("main.") {
                continue;
            }
            let rows = function.instructions.iter().enumerate();
            let traps = rows.filter(|(_, instruction)| matches!(instruction.opcode, Opcode::Check | Opcode::Trap));
            let sites = traps.filter_map(|(index, _)| function.site(index as u32));
            places.extend(sites.map(|site| (symbol.contains("pick"), site.line, site.column)));
        }
    }
    assert_eq!(places, [(true, 4, 18), (false, 8, 18)]);
}

/// A body in the place of its call returns from anywhere in it, runs its own `defer`s before it does, gives a struct
/// as a call does, and stands inside the caller's `defer`.
#[test]
fn a_body_in_the_place_of_its_call_does_what_the_call_does() {
    let root = "scope main;

@c_import const putchar: fn(character: s32) -> s32;

const Pair := struct {
    low: s32;
    high: s32;
};

const digit := fn(value: s32) {
    let printed := putchar(48 + value);
};

const early := fn(value: s32) -> Pair {
    switch value < 3 {
        case true: { return Pair.{ low = value, high = 1 }; };
        case false: {};
    }
    return Pair.{ low = 3, high = 2 };
};

const kept := fn(cell: *mut s32) -> s32 {
    defer *cell = *cell + 1;
    return *cell;
};

const cleared := fn(cell: *mut s32) {
    switch *cell < 5 {
        case true: { return; };
        case false: {};
    }
    *cell = 0;
};

const main := fn() {
    defer digit(9);
    let mut cell: s32 = 4;
    let first := early(2);
    let second := early(7);
    digit(first.low);
    digit(first.high);
    digit(second.low);
    digit(second.high);
    cleared(&mut cell);
    digit(kept(&mut cell));
    digit(cell);
    cleared(&mut cell);
    digit(cell);
};
";
    let loaded = program_load(&[(ROOT_PATH, root)]);
    let database = &loaded.database;
    let file = database.file(Path::new(ROOT_PATH)).expect("the root file is loaded");
    let declared = database.declarations(file).into_iter();
    let mut inputs: Vec<FunctionInput> =
        declared.filter_map(|declaration| database.function_input(declaration)).collect();
    let entry = inputs.iter().position(|input| input.symbol.starts_with("main.main(")).expect("`main` lowers");
    let called = module_lower("called", &inputs, Some(entry as u32));
    let bodies: Vec<Arc<FunctionInput>> = inputs.iter().cloned().map(Arc::new).collect();
    let main = &mut inputs[entry];
    for (index, callee) in main.callees.iter().enumerate() {
        let body = bodies.iter().find(|body| body.symbol == main.callee_symbol(callee));
        main.inlined.extend(body.map(|body| (index as u32, body.clone())));
    }
    assert_eq!(main.inlined.len(), 4, "each function `main` calls stands in it");
    let inlined = module_lower("inlined", &inputs, Some(entry as u32));
    for module in [called, inlined] {
        assert_eq!(module_verify(&module), Ok(()), "{}", module.name);
        let name = module.name.clone();
        let output = module_run(module);
        assert_eq!(String::from_utf8_lossy(&output.stdout), "21324509", "{name}");
    }
}
