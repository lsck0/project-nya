//! The inputs of the scaling gate, each an axis that grows by one kind of item and runs through the whole command, on
//! the simulated files and the real executor. A stage's calls are found by the axis whose items reach it.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use backend::codegen_spirv::{Form, shader_generate};
use backend::lower::{function_hash, shader_lower, spirv_compile};
use frontend::loader::{self, Layout, Library};
use fuzz::checkout::std_write;
use fuzz::session::Script;
use harness::jobs::SimulatedExecutor;
use harness::sim::{
    Faults, FileSystem, Platform, ProcessCommand, ProcessOutput, Processes, Seed, SimulatedConsole,
    SimulatedEnvironment,
};

#[path = "../../benches/board_program.rs"]
mod board_program;

/// A program that grows by one kind of item, or a session that grows by one kind of request. `kind` is the key of its
/// rows, `[scaling.<owner>] <kind> = <calls>`. The smaller program holds `count` items and the larger twice as many,
/// and `RunSize::threads` reaches the run only `on_workers`. The queries of a `is_deep` program nest as deep as a row of
/// its items is long, or its first item asks for so many declarations of the prelude that the handles of all workers
/// ask for them at once.
pub struct Axis {
    pub kind: &'static str,
    pub count: u32,
    pub on_workers: bool,
    pub is_deep: bool,
    pub run: fn(RunSize) -> Prepared,
}

/// The size of one run.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct RunSize {
    pub items: u32,
    pub threads: u32,
}

/// A run with all its input made. `work` is counted. `output_size` is asked once it has run, a size of what it gave
/// that grows with the items: an axis whose items reach nothing would measure nothing.
pub struct Prepared {
    pub work: Box<dyn FnOnce() + Send>,
    pub output_size: Box<dyn FnOnce() -> u64 + Send>,
}

pub const AXES: &[Axis] = &[
    Axis { kind: "functions", count: 200, on_workers: true, is_deep: false, run: functions_build },
    Axis { kind: "files", count: 100, on_workers: true, is_deep: false, run: files_build },
    Axis { kind: "instances", count: 200, on_workers: true, is_deep: false, run: instances_build },
    Axis { kind: "held_types", count: 100, on_workers: true, is_deep: true, run: held_types_build },
    Axis { kind: "captures", count: 200, on_workers: true, is_deep: false, run: captures_build },
    Axis { kind: "range_variables", count: 200, on_workers: true, is_deep: false, run: range_variables_build },
    Axis { kind: "range_rows", count: 200, on_workers: false, is_deep: false, run: range_rows_build },
    Axis { kind: "range_levels", count: 60, on_workers: false, is_deep: false, run: range_levels_build },
    Axis { kind: "distinct_numbers", count: 100, on_workers: true, is_deep: true, run: distinct_numbers_build },
    Axis { kind: "context_fields", count: 100, on_workers: true, is_deep: false, run: context_fields_build },
    Axis { kind: "tags", count: 100, on_workers: true, is_deep: false, run: tags_build },
    Axis { kind: "signature_constants", count: 200, on_workers: true, is_deep: false, run: signature_constants_build },
    Axis { kind: "nested_counts", count: 200, on_workers: false, is_deep: true, run: nested_counts_build },
    Axis { kind: "held_generics", count: 200, on_workers: true, is_deep: false, run: held_generics_build },
    Axis { kind: "described_types", count: 200, on_workers: true, is_deep: false, run: described_types_build },
    Axis { kind: "tagged", count: 200, on_workers: true, is_deep: false, run: tagged_build },
    Axis { kind: "shaders", count: 50, on_workers: false, is_deep: false, run: shaders_generate },
    Axis { kind: "errors", count: 200, on_workers: true, is_deep: false, run: errors_check },
    Axis { kind: "headers", count: 200, on_workers: true, is_deep: false, run: header_bind },
    Axis { kind: "requests", count: 200, on_workers: false, is_deep: false, run: requests_serve },
    Axis { kind: "references", count: 100, on_workers: false, is_deep: false, run: references_serve },
    Axis { kind: "renames", count: 100, on_workers: false, is_deep: false, run: rename_serve },
];

const LIBRARY_PATH: &str = "/toolchain";
const PROJECT_PATH: &str = "/project";
const OBJECTS_PATH: &str = "/project/out/cache";
const INTERFACES_PATH: &str = "/project/vendor";
const PROGRAM_PATH: &str = "/project/main.nl";
const HEADER_PATH: &str = "/project/items.h";

fn functions_build(size: RunSize) -> Prepared {
    let call = |index| format!("unit.solutions_count_{index}(.{{ full = 3, columns = 3, rising = 0, falling = 0 }})");
    let main = ["scope main;\n\nconst unit := scope \"unit\";\n", &main_text(size, call)].concat();
    let unit = board_program::unit_text("unit", size.items);
    build_prepare(size, vec![("main.nl".to_owned(), main), ("unit.nl".to_owned(), unit)])
}

/// A file per item, each holding one function, called by `main`.
fn files_build(size: RunSize) -> Prepared {
    let mut main = "scope main;\n\n".to_owned();
    let mut files = Vec::new();
    for index in 0..size.items {
        main.push_str(&format!("const unit_{index} := scope \"unit_{index}\";\n"));
        let text = format!(
            "scope unit_{index};\n\npub const next := fn(value: u32) -> u32 {{\n    return value + {index};\n}};\n"
        );
        files.push((format!("unit_{index}.nl"), text));
    }
    main.push_str(&main_text(size, |index| format!("unit_{index}.next({index})")));
    files.push(("main.nl".to_owned(), main));
    build_prepare(size, files)
}

/// Per item an instance of a generic struct and of a generic function, a constant that a call gives, and a function
/// that holds a form of the prelude and uses the three.
fn instances_build(size: RunSize) -> Prepared {
    let mut main = "scope main;

const Held := struct(T: type) {
    value: T;
};

const hold := fn(value: $T) -> Held(T) {
    return .{ value = value };
};

const twice := fn(value: u32) -> u32 {
    return value * 2;
};
"
    .to_owned();
    main.push_str(&main_text(size, |index| format!("total_{index}(2)")));
    for index in 0..size.items {
        main.push_str(&format!(
            "
const Row{index} := struct {{
    size: u32;
}};

const SIZE_{index}: u32 = twice({index});

const total_{index} := fn(count: u32) -> u32 {{
    let row := hold(Row{index}.{{ size = SIZE_{index} }});
    let mut total := row.value.size;
    for step in 0..count {{
        total = total ^ step;
    }}
    return total;
}};
"
        ));
    }
    build_prepare(size, vec![("main.nl".to_owned(), main)])
}

/// Per item a function whose block captures a local to read and one to write.
fn captures_build(size: RunSize) -> Prepared {
    let mut main = "scope main;\n".to_owned();
    main.push_str(&main_text(size, |index| format!("total_{index}(2)")));
    for index in 0..size.items {
        main.push_str(&format!(
            "
const total_{index} := fn(count: u32) -> u32 {{
    let mut total: u32 = {index};
    let doubled := [count, mut total] {{
        total = total + count;
        total * 2
    }};
    return doubled + total;
}};
"
        ));
    }
    build_prepare(size, vec![("main.nl".to_owned(), main)])
}

/// Per item a function whose loops take the type of their variable from its first use, one from the loop inside it.
fn range_variables_build(size: RunSize) -> Prepared {
    let mut main = "scope main;\n".to_owned();
    main.push_str(&main_text(size, |index| format!("total_{index}(2)")));
    for index in 0..size.items {
        main.push_str(&format!(
            "
const total_{index} := fn(count: u32) -> u32 {{
    let mut total: u32 = count;
    for outer in 0..3 {{
        for inner in 0..3 {{
            let held := inner;
            total = total ^ inner;
            if outer == held {{
                total = total * 2;
            }}
        }}
    }}
    return total;
}};
"
        ));
    }
    build_prepare(size, vec![("main.nl".to_owned(), main)])
}

/// Per item, in one function, a block whose loop compares its variable with what the block before gave and gives on what
/// it read before the first use, which is checked again by itself and never with the items before it.
fn range_rows_build(size: RunSize) -> Prepared {
    let mut main = "scope main;\nconst same := fn(value: $T) -> T { return value; };\n".to_owned();
    main.push_str(&main_text(RunSize { items: 1, ..size }, |_| "total(2)".to_owned()));
    main.push_str("\nconst total := fn(count: u32) -> u32 {\n    let found_0: u32 = count;\n");
    for index in 1..=size.items {
        let before = index - 1;
        main.push_str(&format!(
            "    let found_{index} := block:search {{
        for step in 1..4 {{
            let held := same(step);
            if step == found_{before} {{
                break search held;
            }}
        }}
        found_{before}
    }};
"
        ));
    }
    main.push_str(&format!("    return found_{};\n}};\n", size.items));
    build_prepare(size, vec![("main.nl".to_owned(), main)])
}

/// Per item a loop inside the one before, whose variable takes its type behind the loops inside it and from what the loop
/// around it gave on, whose own variable is as late.
fn range_levels_build(size: RunSize) -> Prepared {
    let mut main = "scope main;\nconst same := fn(value: $T) -> T { return value; };\n".to_owned();
    main.push_str(&main_text(RunSize { items: 1, ..size }, |_| "levels(2)".to_owned()));
    main.push_str("\nconst levels := fn(count: u32) -> u32 {\n    let mut total: u32 = count;\n");
    for index in 0..size.items {
        main.push_str(&format!("    for step_{index} in 0..1 {{\n        let held_{index} := same(step_{index});\n"));
    }
    for index in (0..size.items).rev() {
        let around = if index == 0 { "total".to_owned() } else { format!("held_{}", index - 1) };
        main.push_str(&format!(
            "        if step_{index} == {around} {{\n            total = total * 2;\n        }}\n    }}\n"
        ));
    }
    main.push_str("    return total;\n};\n");
    build_prepare(size, vec![("main.nl".to_owned(), main)])
}

/// Per item a distinct integer that shifts, indexes and ends a range, and a constant that is a pattern.
fn distinct_numbers_build(size: RunSize) -> Prepared {
    let mut main = "scope main;\n".to_owned();
    main.push_str(&main_text(size, |index| format!("total_{index}(2)")));
    for index in 0..size.items {
        main.push_str(&format!(
            "
const Count{index} := distinct u32;
const LIMIT_{index}: u32 = {index};

const total_{index} := fn(count: Count{index}) -> u32 {{
    let values: u32[4] = .{{ 1, 2, 3, 4 }};
    let mut total: u32 = values[count] + u32.(count << 1);
    for step in 0..count {{
        total = total ^ u32.(step);
    }}
    return switch total {{
        case LIMIT_{index}: 0;
        case other: other;
    }};
}};
"
        ));
    }
    build_prepare(size, vec![("main.nl".to_owned(), main)])
}

/// `std/context` without the fields that it declares, whose types are most of `std`.
const EMPTY_CONTEXT: &str = "scope context;

@lang(.context) pub const Context := struct {};
pub const Field := struct { name: String; };
pub const State := struct {};
";

/// Per item a struct that a tag makes a field of the context, and `main` reads the field.
fn context_fields_build(size: RunSize) -> Prepared {
    let mut main = "scope main;\n".to_owned();
    for index in 0..size.items {
        main.push_str(&format!(
            "\n#context.Field.{{ name = \"field_{index}\" }}\nconst Field_{index} := struct {{ value: u32 = {index}; }};\n"
        ));
    }
    main.push_str(&main_text(size, |index| format!("context.field_{index}.value")));
    let context = Path::new(LIBRARY_PATH).join("std/context.nl").display().to_string();
    build_prepare(size, vec![("main.nl".to_owned(), main), (context, EMPTY_CONTEXT.to_owned())])
}

/// Per item a struct under a tag of the program's own type, in a program that never names `context`, and `main` reads a
/// value of the struct.
fn tags_build(size: RunSize) -> Prepared {
    let mut main = "scope main;\n\nconst Own := struct { name: String; };\n".to_owned();
    for index in 0..size.items {
        main.push_str(&format!(
            "\n#Own.{{ name = \"field_{index}\" }}\nconst Tagged_{index} := struct {{ value: u32 = {index}; }};\n"
        ));
    }
    main.push_str(&main_text(size, |index| format!("Tagged_{index}.{{}}.value")));
    build_prepare(size, vec![("main.nl".to_owned(), main)])
}

/// Per item a function whose signature reads a constant, which is evaluated before any body is checked.
fn signature_constants_build(size: RunSize) -> Prepared {
    let mut main = "scope main;

const one := fn(value: u64) -> u64 {
    return 1 + value - value;
};
"
    .to_owned();
    main.push_str(&main_text(size, |index| format!("first_{index}(.{{ {index} }})")));
    for index in 0..size.items {
        main.push_str(&format!(
            "
const COUNT_{index} := one({index});

const first_{index} := fn(values: u32[COUNT_{index}]) -> u32 {{
    return values[0];
}};
"
        ));
    }
    build_prepare(size, vec![("main.nl".to_owned(), main)])
}

/// Per item a constant whose function holds an array of the next constant's length and names a type that leads to the
/// types of all items after it, so that each evaluation stands in the one before.
fn nested_counts_build(size: RunSize) -> Prepared {
    let mut main = "scope main;

const meta := scope \"std/meta\";
"
    .to_owned();
    for index in 0..size.items {
        let next = index + 1;
        main.push_str(&format!(
            "
const COUNT_{index}: u64 = counted_{index}();

const counted_{index} := fn() -> u64 {{
    let size: u64 = meta.size_of(*Row_{index});
    let bytes: u8[COUNT_{next}] = .{{}};
    if size != 8 {{
        return 0;
    }}
    return bytes.count;
}};

const Row_{index} := struct {{
    next: ?*Row_{next};
    value: u8;
}};
"
        ));
    }
    let last = size.items;
    main.push_str(&format!("\nconst COUNT_{last}: u64 = 1;\n\nconst Row_{last} := struct {{\n    value: u8;\n}};\n"));
    main.push_str(&main_text(size, |index| format!("COUNT_{index}")).replace("sum: u32", "sum: u64"));
    build_prepare(size, vec![("main.nl".to_owned(), main)])
}

/// Per item a struct in one circle of all of them, and a function that reads the description of its own and so refers
/// to all the others.
fn described_types_build(size: RunSize) -> Prepared {
    let mut main = "scope main;\n\nconst meta := scope \"std/meta\";\n".to_owned();
    for index in 0..size.items {
        let next = (index + 1) % size.items;
        main.push_str(&format!(
            "
const Row_{index} := struct {{
    next: ?*Row_{next};
    value: u32;
}};

const size_{index} := fn() -> u64 {{
    return meta.type_info(Row_{index}).size;
}};
"
        ));
    }
    main.push_str(&main_text(size, |index| format!("size_{index}()")).replace("sum: u32", "sum: u64"));
    build_prepare(size, vec![("main.nl".to_owned(), main)])
}

/// Per item a function with a tag, listed by one constant.
fn tagged_build(size: RunSize) -> Prepared {
    let mut main = "scope main;

const meta := scope \"std/meta\";

const Command := struct {
    order: u32;
};

const COMMANDS := meta.tagged(Command);
"
    .to_owned();
    for index in 0..size.items {
        main.push_str(&format!(
            "\n#Command.{{ order = {index} }}\nconst command_{index} := fn(count: u32) -> u32 {{\n    return count;\n}};\n"
        ));
    }
    main.push_str(&main_text(size, |index| format!("COMMANDS[{index}].tag.order")));
    build_prepare(size, vec![("main.nl".to_owned(), main)])
}

/// Per item a struct that holds an instance of the first of 24 generic types, each of which holds the next.
fn held_generics_build(size: RunSize) -> Prepared {
    const LINKS: usize = 24;
    let mut main = "scope main;\n\nconst meta := scope \"std/meta\";\n".to_owned();
    for link in 0..LINKS {
        let next = link + 1;
        main.push_str(&format!("\nconst Link_{link} := struct(T: type) {{\n    next: Link_{next}(T);\n}};\n"));
    }
    main.push_str(&format!("\nconst Link_{LINKS} := struct(T: type) {{\n    value: T;\n}};\n"));
    for index in 0..size.items {
        main.push_str(&format!("\nconst Holder_{index} := struct {{\n    link: Link_0(u32);\n}};\n"));
    }
    main.push_str(&main_text(size, |index| format!("meta.size_of(Holder_{index})")).replace("sum: u32", "sum: u64"));
    build_prepare(size, vec![("main.nl".to_owned(), main)])
}

/// Per item a generic type that holds the next one by value over its own argument, in one row of all items.
fn held_types_build(size: RunSize) -> Prepared {
    let last = size.items;
    let mut main = "scope main;\n".to_owned();
    for index in 0..last {
        let next = index + 1;
        main.push_str(&format!(
            "\nconst Row_{index} := struct(T: type) {{\n    value: T;\n    next: Row_{next}(T);\n}};\n"
        ));
    }
    main.push_str(&format!("\nconst Row_{last} := struct(T: type) {{\n    value: T;\n}};\n\n"));
    main.push_str("const first := fn(row: Row_0(u32)) -> u32 {\n    return row.value;\n};\n\n");
    main.push_str(&main_text(size, |index| format!("{index}")));
    build_prepare(size, vec![("main.nl".to_owned(), main)])
}

/// Per item a vertex entry, checked, lowered and written as SPIR-V by the calls a build will make: no command reaches
/// an entry before `gpu.spirv` is a constant, P10.
fn shaders_generate(size: RunSize) -> Prepared {
    let mut main = "scope main;

const gpu := scope \"std/gpu\";

const Corner := struct {
    position: f32x2;
};

const Varying := struct {
    @gpu.position position: f32x4;
    uv: f32x2;
};
"
    .to_owned();
    for index in 0..size.items {
        main.push_str(&format!(
            "
@shader(.vertex)
const place_{index} := fn(corner: Corner) -> Varying {{
    let x := corner.position.x;
    let y := corner.position.y;
    return .{{ position = .{{ x, y, {index}, 1 }}, uv = .{{ 0.5 + 0.5 * x, 0.5 - 0.5 * y }} }};
}};
"
        ));
    }
    let platform = platform_write(vec![("main.nl".to_owned(), main)]);
    // The compiler owns the marks, R-092. The library's own file imports half of it, which no item adds.
    platform.files.write(&Path::new(LIBRARY_PATH).join("std/gpu.nl"), b"scope gpu;\n").expect("the scope writes");
    let written = Arc::new(AtomicU64::new(0));
    let output_size = written.clone();
    let work = move || {
        let library = Library::of_scopes(LIBRARY_PATH, &["std"]);
        let layout = Layout { library, project: PathBuf::from(PROJECT_PATH) };
        let executor = SimulatedExecutor::new(Seed(0));
        let mut loaded = loader::load(&platform, &executor, layout, Path::new(PROGRAM_PATH), spirv_compile);
        loaded.database.code_hasher_install(function_hash);
        let database = &loaded.database;
        let mut files = database.files().iter().copied();
        let root = files.find(|&file| database.path(file) == Path::new(PROGRAM_PATH)).expect("the program is loaded");
        let diagnostics = database.file_check_diagnostics(root);
        assert!(diagnostics.is_empty(), "the shaders check: {diagnostics:?}");
        for declaration in database.declarations(root) {
            let Some(input) = database.shader_input(declaration) else { continue };
            let places = database.shader_places(&input);
            let shader = shader_lower(input, Some(&places));
            let code = shader_generate(&shader, Form::Combined).expect("the entry is a shader");
            written.fetch_add(code.words.len() as u64, Ordering::Relaxed);
        }
    };
    Prepared { work: Box::new(work), output_size: Box::new(move || output_size.load(Ordering::Relaxed)) }
}

/// Per item a function with a mistake of its type and one of a name.
fn errors_check(size: RunSize) -> Prepared {
    let mut main = "scope main;\n\nconst main := fn() {};\n".to_owned();
    for index in 0..size.items {
        main.push_str(&format!(
            "\nconst wrong_{index} := fn() -> u32 {{\n    let ready: b8 = {index};\n    return missing_{index};\n}};\n"
        ));
    }
    command_prepare(CommandInput {
        arguments: arguments_make("check", PROGRAM_PATH, size),
        exit_code: 1,
        files: vec![("main.nl".to_owned(), main)],
        input: Vec::new(),
    })
}

/// A `main` that calls `call` for each item, since a build generates only what `main` reaches.
fn main_text<Call>(size: RunSize, call: Call) -> String
where
    Call: Fn(u32) -> String,
{
    let mut main = "\nconst main := fn() {\n    let mut sum: u32 = 0;\n".to_owned();
    for index in 0..size.items {
        main.push_str(&format!("    sum = sum ^ {};\n", call(index)));
    }
    main.push_str("};\n");
    main
}

/// Per item a struct, a function over it and a macro of a C header.
fn header_bind(size: RunSize) -> Prepared {
    let mut header = String::new();
    for index in 0..size.items {
        header.push_str(&format!(
            "\n#define LIMIT_{index} {index}\nstruct row_{index} {{ unsigned size; float scale; }};\n\
             unsigned row_{index}_size(const struct row_{index} *row);\n"
        ));
    }
    command_prepare(CommandInput {
        arguments: arguments_make("bind", HEADER_PATH, size),
        exit_code: 0,
        files: vec![("items.h".to_owned(), header)],
        input: Vec::new(),
    })
}

/// Per item an edit of an open file and a hover over the name it wrote. The seed makes the server read the whole
/// session first, so that no request cancels another.
fn requests_serve(size: RunSize) -> Prepared {
    let uri = format!("file://{PROGRAM_PATH}");
    let text = |index: u32| format!("scope main;\n\nconst value := {index};\n\nconst main := fn() {{}};\n");
    let mut script = Script::new();
    script.open(&uri, 0, &text(0));
    for index in 1..=size.items {
        script.edit(&uri, i32::try_from(index).expect("few edits"), &text(index - 1), &text(index));
        script.request(
            "textDocument/hover",
            serde_json::json!({ "textDocument": { "uri": uri }, "position": { "line": 2, "character": 7 } }),
        );
    }
    session_prepare(script, vec![("main.nl".to_owned(), text(0))])
}

/// Per item a file of the project that uses the function whose uses one request asks for.
fn references_serve(size: RunSize) -> Prepared {
    project_ask(size, "textDocument/references", serde_json::json!({ "context": { "includeDeclaration": true } }))
}

/// `references_serve`'s project and, for each item, a file in `vendor/` that does not hold the name, which a rename
/// alone reads.
fn rename_serve(size: RunSize) -> Prepared {
    project_ask(size, "textDocument/rename", serde_json::json!({ "newName": "doubled" }))
}

/// One request at the function `twice` of the open `main.nl`, asked with `parameters` beside its place.
fn project_ask(size: RunSize, method: &str, mut parameters: serde_json::Value) -> Prepared {
    let main = "scope main;\n\npub const twice := fn(value: u32) -> u32 {\n    return value;\n};\n";
    let mut files = vec![("main.nl".to_owned(), main.to_owned()), ("build.nl".to_owned(), "scope build;\n".to_owned())];
    for index in 0..size.items {
        files.push((
            format!("user_{index}.nl"),
            format!(
                "scope user_{index};\n\nconst main := scope \"main\";\n\n\
                 const user := fn() -> u32 {{\n    return main.twice({index});\n}};\n"
            ),
        ));
        files.push((
            format!("vendor/made/made_{index}.nl"),
            format!("scope made_{index};\n\nconst main := scope \"main\";\n\nconst made := {index};\n"),
        ));
    }
    let uri = format!("file://{PROGRAM_PATH}");
    parameters["textDocument"] = serde_json::json!({ "uri": uri });
    parameters["position"] = serde_json::json!({ "line": 2, "character": 11 });
    let mut script = Script::new();
    script.open(&uri, 0, main);
    script.request(method, parameters);
    session_prepare(script, files)
}

/// The run of the language server over a client's whole session, in a project of `files`.
fn session_prepare(script: Script, files: Vec<(String, String)>) -> Prepared {
    let seed = ["lsp", "-compiler_seed", "0"].map(str::to_owned);
    command_prepare(CommandInput { arguments: seed.to_vec(), exit_code: 0, files, input: script.frames() })
}

fn build_prepare(size: RunSize, files: Vec<(String, String)>) -> Prepared {
    command_prepare(CommandInput {
        arguments: arguments_make("build", PROGRAM_PATH, size),
        exit_code: 0,
        files,
        input: Vec::new(),
    })
}

fn arguments_make(command: &str, path: &str, size: RunSize) -> Vec<String> {
    [command, path, "-compiler_threads", &size.threads.to_string()].map(str::to_owned).to_vec()
}

/// `files` has each file's path from the project root and its text, and `input` what standard input holds.
struct CommandInput {
    arguments: Vec<String>,
    exit_code: u8,
    files: Vec<(String, String)>,
    input: Vec<u8>,
}

/// The run of `nya` over `CommandInput::files`.
fn command_prepare(command: CommandInput) -> Prepared {
    let CommandInput { arguments, exit_code, files, input } = command;
    let console = Arc::new(SimulatedConsole::with_input(input));
    let platform = Platform { console: console.clone(), ..platform_write(files) };
    let ran = platform.clone();
    let messages = move || {
        let mut messages = console.error();
        messages.extend(console.output());
        messages
    };
    let failure = messages.clone();
    let work = move || {
        let exited = cli::run(&arguments, &platform);
        if exited != exit_code {
            panic!("nya {arguments:?} exits {exited}: {}", String::from_utf8_lossy(&failure()));
        }
    };
    let output_size = move || {
        let written = [OBJECTS_PATH, INTERFACES_PATH]
            .iter()
            .flat_map(|directory| ran.files.read_dir(Path::new(directory)).unwrap_or_default());
        let sizes = written.map(|path| ran.files.read(&path).map_or(0, |bytes| bytes.len() as u64));
        messages().len() as u64 + sizes.sum::<u64>()
    };
    Prepared { work: Box::new(work), output_size: Box::new(output_size) }
}

/// A project of `files` beside the library, in simulated files. The platform says it is real, so that
/// `-compiler_threads` makes its workers. A linker that writes nothing worth reading stands in for the system's.
fn platform_write(files: Vec<(String, String)>) -> Platform {
    let environment = SimulatedEnvironment::new(Vec::new(), vec![("NYA_LIB".to_owned(), LIBRARY_PATH.to_owned())], 1);
    let simulated = Platform::simulated(Seed(0), Faults::NONE);
    let platform = Platform {
        simulated: false,
        environment: Arc::new(environment),
        processes: Arc::new(LinkerStandIn { files: simulated.files.clone() }),
        ..simulated
    };
    std_write(platform.files.as_ref(), &Path::new(LIBRARY_PATH).join("std"));
    for (name, text) in files {
        let path = Path::new(PROJECT_PATH).join(name);
        platform.files.write(&path, text.as_bytes()).expect("the simulated file system writes");
    }
    platform
}

/// A linker that writes an empty executable.
struct LinkerStandIn {
    files: Arc<dyn FileSystem>,
}

impl Processes for LinkerStandIn {
    fn run(&self, command: &ProcessCommand) -> io::Result<ProcessOutput> {
        let output = command.arguments.iter().skip_while(|argument| *argument != "-o").nth(1);
        self.files.write(&PathBuf::from(output.expect("a link names its output")), b"")?;
        Ok(ProcessOutput { code: Some(0), stdout: Vec::new(), stderr: Vec::new() })
    }
}
