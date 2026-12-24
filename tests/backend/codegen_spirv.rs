//! `crates/backend/src/codegen_spirv.rs`: what `nya check` reports about `@shader` entries, R-091, the `@gpu` marks,
//! R-092, the compile time values of `std/gpu`, R-093, and `std/check`'s overflow check in shader bodies, R-095. Every
//! program checks on the simulated platform over the checkout's `std/`, `std/gpu/` among its directories.

use std::path::Path;
use std::sync::Arc;

use harness::sim::{Faults, FileSystem, Platform, RealFileSystem, Seed, SimulatedConsole, SimulatedEnvironment};

pub mod body;
mod number;
mod regions;
mod words;

const STD_PATH: &str = "/toolchain/std";
/// The `lib/` it stands in.
const LIBRARY_PATH: &str = "/toolchain";
const STD_SOURCE_DIRECTORY: &str = "lib/std";
const SOURCE_PATH: &str = "/project/main.nl";

/// Copies the real directory `source` into the simulated `target`, its subdirectories included.
fn directory_copy(real: &RealFileSystem, platform: &Platform, source: &Path, target: &Path) {
    for path in real.read_dir(source).expect("a std directory lists") {
        let name = path.file_name().expect("a std entry has a name");
        if real.read_dir(&path).is_ok() {
            directory_copy(real, platform, &path, &target.join(name));
        } else {
            let bytes = real.read(&path).expect("a std file reads");
            platform.files.write(&target.join(name), &bytes).expect("the simulated file system writes");
        }
    }
}

/// A simulated platform holding the checkout's whole `std/` at `STD_PATH`, under `NYA_LIB`.
fn platform_with_std() -> Platform {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let environment = SimulatedEnvironment::new(Vec::new(), vec![("NYA_LIB".to_owned(), LIBRARY_PATH.to_owned())], 1);
    let platform = Platform { environment: Arc::new(environment), ..platform };
    directory_copy(&RealFileSystem::new(), &platform, Path::new(STD_SOURCE_DIRECTORY), Path::new(STD_PATH));
    platform
}

/// `nya <command> SOURCE_PATH <flags> -format json` over `source`: the exit code and every diagnostic.
fn diagnostics_run(command: &str, flags: &[&str], source: &str) -> (u8, Vec<serde_json::Value>) {
    let platform = platform_with_std();
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform };
    platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
    let mut arguments = vec![command.to_owned(), SOURCE_PATH.to_owned()];
    arguments.extend(flags.iter().map(|flag| (*flag).to_owned()));
    arguments.extend(["-format".to_owned(), "json".to_owned()]);
    let code = cli::run(&arguments, &platform);
    let diagnostics = String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|event| event["event"] == "diagnostic")
        .collect();
    (code, diagnostics)
}

/// `diagnostics_run`'s errors only, warnings left out, since an import only a mark reads may warn.
fn errors_run(command: &str, flags: &[&str], source: &str) -> (u8, Vec<serde_json::Value>) {
    let (code, diagnostics) = diagnostics_run(command, flags, source);
    (code, diagnostics.into_iter().filter(|diagnostic| diagnostic["severity"] == "error").collect())
}

fn check_errors(source: &str) -> (u8, Vec<serde_json::Value>) {
    errors_run("check", &[], source)
}

/// A diagnostic's message and notes, where a call path is named.
fn diagnostic_text(diagnostic: &serde_json::Value) -> String {
    format!("{} {}", diagnostic["message"].as_str().unwrap_or_default(), diagnostic["notes"])
}

/// Whether `text` names `path` in order, entry first.
fn names_path(text: &str, path: &[&str]) -> bool {
    let mut from = 0;
    for name in path {
        let Some(found) = text[from..].find(name) else {
            return false;
        };
        from += found + name.len();
    }
    true
}

/// Asserts the check fails with every error at the entry's `line`, and exactly one of them naming the violation
/// `violation` and the call path `path` in order, entry first; a path reaching a second violation on its way may
/// give its own error at the entry.
fn assert_violation_at_entry(source: &str, line: u64, violation: &str, path: &[&str]) {
    let (code, errors) = check_errors(source);
    assert_eq!(code, 1, "the check fails: {errors:?}");
    assert!(!errors.is_empty(), "the violation is an error");
    for error in &errors {
        assert_eq!(error["spans"][0]["line"].as_u64(), Some(line), "every error is at the entry: {errors:?}");
    }
    let naming = errors
        .iter()
        .map(diagnostic_text)
        .filter(|text| text.to_lowercase().contains(violation) && names_path(text, path))
        .count();
    assert_eq!(naming, 1, "one error names {violation} and the path {path:?}: {errors:?}");
}

const RECURSION: &str = "scope main;

const gpu := scope \"std/gpu\";

const countdown := fn(value: u32) -> u32 {
    if value == 0 {
        return 0;
    }
    return countdown(value - 1);
};

const spread := fn(value: u32) -> u32 {
    return countdown(value) + 1;
};

@shader(.compute) const fill := fn(@gpu.storage(0) data: Slice(*mut u32), @gpu.invocation id: u32x3) {
    data[id.x] = spread(id.x);
};
";

#[test]
fn r091_recursion_reached_from_a_shader_is_an_error_at_the_entry_naming_the_path() {
    assert_violation_at_entry(RECURSION, 16, "recursion", &["fill", "spread", "countdown"]);
}

const REGISTRY: &str = "scope main;

const gpu := scope \"std/gpu\";
const registry := scope \"std/registry\";

const doubled := fn(value: u32) -> u32 {
    return value * 2;
};

const TRANSFORMS: registry.Entry(fn(value: u32) -> u32)[_] = .{
    .{ name = \"doubled\", function = doubled },
};

const transformed := fn(value: u32) -> u32 {
    return TRANSFORMS[0].function(value);
};

@shader(.compute) const fill := fn(@gpu.storage(0) data: Slice(*mut u32), @gpu.invocation id: u32x3) {
    data[id.x] = transformed(id.x);
};
";

#[test]
fn r091_registry_callback_reached_from_a_shader_is_an_error_at_the_entry_naming_the_path() {
    assert_violation_at_entry(REGISTRY, 18, "registry", &["fill", "transformed"]);
}

const C_IMPORT: &str = "scope main;

const gpu := scope \"std/gpu\";

@c_import const abs: fn(value: s32) -> s32;

const magnitude := fn(value: s32) -> s32 {
    return abs(value);
};

@shader(.compute) const fill := fn(@gpu.storage(0) data: Slice(*mut s32), @gpu.invocation id: u32x3) {
    data[id.x] = magnitude(data[id.x]);
};
";

#[test]
fn r091_c_import_reached_from_a_shader_is_an_error_at_the_entry_naming_the_path() {
    assert_violation_at_entry(C_IMPORT, 11, "@c_import", &["fill", "magnitude", "abs"]);
}

const ALLOCATION: &str = "scope main;

const gpu := scope \"std/gpu\";

const collected := fn(value: u32) -> u32 {
    let mut values: u32[] = .{};
    _ = values.push(value);
    return value;
};

@shader(.compute) const fill := fn(@gpu.storage(0) data: Slice(*mut u32), @gpu.invocation id: u32x3) {
    data[id.x] = collected(id.x);
};
";

#[test]
fn r091_allocation_reached_from_a_shader_is_an_error_at_the_entry_naming_the_path() {
    assert_violation_at_entry(ALLOCATION, 11, "allocation", &["fill", "collected"]);
}

const LOCAL_POINTER: &str = "scope main;

const gpu := scope \"std/gpu\";

const bumped := fn(value: u32) -> u32 {
    let mut local := value;
    let target := &mut local;
    *target += 1;
    return local;
};

@shader(.compute) const fill := fn(@gpu.storage(0) data: Slice(*mut u32), @gpu.invocation id: u32x3) {
    data[id.x] = bumped(id.x);
};
";

#[test]
fn r091_pointer_to_a_local_in_a_shader_is_an_error_at_the_entry_naming_the_path() {
    assert_violation_at_entry(LOCAL_POINTER, 12, "pointer", &["fill", "bumped"]);
}

const CONTEXT: &str = "scope main;

const gpu := scope \"std/gpu\";

const seeded := fn(value: u32) -> u32 {
    let allocator := context.allocator;
    return value;
};

@shader(.compute) const fill := fn(@gpu.storage(0) data: Slice(*mut u32), @gpu.invocation id: u32x3) {
    data[id.x] = seeded(id.x);
};
";

#[test]
fn r091_context_reached_from_a_shader_is_an_error_at_the_entry_naming_the_path() {
    assert_violation_at_entry(CONTEXT, 10, "context", &["fill", "seeded"]);
}

/// A compute entry over a storage buffer of `element`, stating `requires gpu.int64` when `int64` holds.
fn wide_shader(element: &str, int64: bool) -> String {
    let requires = if int64 { "requires gpu.int64\n" } else { "" };
    format!(
        "scope main;

const gpu := scope \"std/gpu\";

@shader(.compute) const fill := fn(@gpu.storage(0) data: Slice(*mut {element}), @gpu.invocation id: u32x3)
{requires}{{
    data[id.x] = data[id.x] * 2;
}};
"
    )
}

#[test]
fn r091_64_bit_scalars_in_a_shader_need_requires_gpu_int64() {
    for element in ["u64", "s64", "f64"] {
        let (code, errors) = check_errors(&wide_shader(element, false));
        assert_eq!((code, errors.len()), (1, 1), "{element} in a shader is one error: {errors:?}");
        assert_eq!(errors[0]["spans"][0]["line"].as_u64(), Some(5), "the error is at the entry: {errors:?}");
        let text = diagnostic_text(&errors[0]);
        assert!(text.contains("fill") && text.contains(element), "the error names the entry and {element}: {text}");
        let (code, errors) = check_errors(&wide_shader(element, true));
        assert_eq!((code, errors.len()), (0, 0), "{element} under `requires gpu.int64` checks: {errors:?}");
    }
}

#[test]
fn r091_requires_gpu_int64_is_an_error_when_building_for_wasm64_web() {
    let source = format!(
        "{}\nconst main := fn() {{\n    let spirv := gpu.spirv(fill);\n    assert spirv.count > 0;\n}};\n",
        wide_shader("u64", true)
    );
    let (code, errors) = errors_run("build", &["-target", "wasm64-web"], &source);
    assert_eq!((code, errors.len()), (1, 1), "a 64-bit shader for wasm64-web is one error: {errors:?}");
    assert_eq!(errors[0]["spans"][0]["line"].as_u64(), Some(5), "the error is at the entry: {errors:?}");
    let text = diagnostic_text(&errors[0]);
    for name in ["fill", "gpu.int64", "wasm64-web"] {
        assert!(text.contains(name), "the error names {name}: {text}");
    }
}

/// Line 3 of a program whose function is a shader entry when `shader` holds: the `std/gpu` import its marks read, or
/// for the CPU twin a comment, since an unused import is an error, R-124.
fn gpu_import(shader: bool) -> &'static str {
    if shader { "const gpu := scope \"std/gpu\";" } else { "// The CPU twin imports nothing." }
}

/// A function taking a slice and filling it counting in `u32`, a `@shader(.compute)` entry when `shader` holds and a
/// CPU function otherwise; line 6 reads the count into a `u32`.
fn counts_32(shader: bool) -> String {
    let head = if shader {
        "@shader(.compute) const fill := fn(@gpu.storage(0) data: Slice(*mut u32), @gpu.invocation id: u32x3) {"
    } else {
        "const fill := fn(data: Slice(*mut u32), id: u32x3) {"
    };
    let import = gpu_import(shader);
    format!(
        "scope main;

{import}

{head}
    let count: u32 = data.count;
    for index in 0..count {{
        let slot: u32 = index;
        data[slot] = count - slot + id.x;
    }}
}};
"
    )
}

#[test]
fn r091_a_shader_counts_and_indexes_in_u32_where_the_cpu_counts_in_u64() {
    let (code, errors) = check_errors(&counts_32(true));
    assert_eq!((code, errors.len()), (0, 0), "a bound slice's count, a range and an index are u32: {errors:?}");
    let (code, errors) = check_errors(&counts_32(false));
    assert_eq!((code, errors.len()), (1, 1), "on the CPU the count is u64, narrowed only by a call: {errors:?}");
    assert_eq!(errors[0]["spans"][0]["line"].as_u64(), Some(6), "the error is at the count: {errors:?}");
}

const FILL: &str = "scope main;

const gpu := scope \"std/gpu\";

@shader(.compute) const fill := fn(@gpu.storage(0) data: Slice(*mut u32), @gpu.invocation id: u32x3) {
    data[id.x] = id.x;
};
";

#[test]
fn r093_spirv_is_a_compile_time_slice_of_bytes() {
    let source = format!("{FILL}\nconst FILL_SPIRV: Slice(*u8) = gpu.spirv(fill);\n");
    let (code, errors) = check_errors(&source);
    assert_eq!((code, errors.len()), (0, 0), "gpu.spirv gives a constant Slice(*u8): {errors:?}");
    let source = format!("{FILL}\nconst FILL_SPIRV: Slice(*u32) = gpu.spirv(fill);\n");
    let (code, errors) = check_errors(&source);
    assert_eq!((code, errors.len()), (1, 1), "gpu.spirv gives bytes, not words: {errors:?}");
    assert_eq!(errors[0]["spans"][0]["line"].as_u64(), Some(9), "the error is at the constant: {errors:?}");
}

/// A vertex and a fragment entry, the fragment's input field `color` of type `fragment_color`, and their pipeline on
/// line 30.
fn pipeline_program(fragment_color: &str) -> String {
    format!(
        "scope main;

const gpu := scope \"std/gpu\";

@gpu.layout(.std140)
const Camera := struct {{
    view_projection: f32x4x4;
}};

const Vertex := struct {{
    position: f32x3;
    color: f32x3;
}};

const VertexOut := struct {{
    @gpu.position position: f32x4;
    color: f32x3;
}};

const FragmentIn := struct {{
    @gpu.position position: f32x4;
    color: {fragment_color};
}};

@shader(.vertex) const mesh_vertex := fn(vertex: Vertex, @gpu.uniform(0) camera: *Camera) -> VertexOut {{
    let position: f32x4 = .{{ vertex.position, 1 }};
    return .{{ position = camera.view_projection * position, color = vertex.color }};
}};
@shader(.fragment) const mesh_fragment := fn(input: FragmentIn) -> @gpu.target(0) f32x4 {{ return .{{ 1, 1, 1, 1 }}; }};
const MESH_PIPELINE := gpu.pipeline(.{{ vertex = mesh_vertex, fragment = mesh_fragment }});
"
    )
}

#[test]
fn r093_pipeline_checks_the_vertex_output_is_the_fragment_input_field_by_field() {
    let (code, errors) = check_errors(&pipeline_program("f32x3"));
    assert_eq!((code, errors.len()), (0, 0), "the vertex output is the fragment input: {errors:?}");
    let (code, errors) = check_errors(&pipeline_program("f32x4"));
    assert_eq!((code, errors.len()), (1, 1), "a field of another type is one error: {errors:?}");
    assert_eq!(errors[0]["spans"][0]["line"].as_u64(), Some(30), "the error is at the pipeline: {errors:?}");
    let text = diagnostic_text(&errors[0]);
    assert!(text.contains("color"), "the error names the field: {text}");
}

/// Every `@gpu` mark of R-092 in one program: a layout, a position, a uniform, a target, a storage buffer, an
/// invocation and a workgroup; `marks_program(".position")` spells the position mark as given.
fn marks_program(position: &str) -> String {
    format!(
        "scope main;

const gpu := scope \"std/gpu\";

@gpu.layout(.std140)
const Camera := struct {{
    view_projection: f32x4x4;
}};

const VertexOut := struct {{
    @gpu{position} position: f32x4;
}};

@shader(.vertex) const mesh_vertex := fn(@gpu.uniform(0) camera: *Camera) -> VertexOut {{
    let origin: f32x4 = .{{ 0, 0, 0, 1 }};
    return .{{ position = camera.view_projection * origin }};
}};

@shader(.fragment) const mesh_fragment := fn(input: VertexOut) -> @gpu.target(0) f32x4 {{ return .{{ 1, 1, 1, 1 }}; }};

@shader(.compute)
@gpu.workgroup(64)
const fill := fn(@gpu.storage(0) data: Slice(*mut u32), @gpu.invocation id: u32x3) {{
    data[id.x] = id.x;
}};
"
    )
}

#[test]
fn r092_the_seven_gpu_marks_are_compiler_marks_and_a_misspelt_one_is_undefined() {
    let (code, errors) = check_errors(&marks_program(".position"));
    assert_eq!((code, errors.len()), (0, 0), "the seven @gpu marks check: {errors:?}");
    let (code, errors) = check_errors(&marks_program(".positon"));
    assert_eq!((code, errors.len()), (1, 1), "a misspelt @gpu mark is one error: {errors:?}");
    assert_eq!(errors[0]["spans"][0]["line"].as_u64(), Some(11), "the error is at the mark: {errors:?}");
    let text = diagnostic_text(&errors[0]);
    assert!(text.contains("positon"), "the error names the misspelt mark: {text}");
}

/// A function adding two `s32` read from a buffer on line 8, `left + right` at columns 15 to 26 with the `+` at 20: a
/// `@shader(.compute)` entry when `shader` holds, a CPU function otherwise.
fn sum_32(shader: bool) -> String {
    let head = if shader {
        "@shader(.compute) const fill := fn(@gpu.storage(0) data: Slice(*mut s32), @gpu.invocation id: u32x3) {"
    } else {
        "const fill := fn(data: Slice(*mut s32), id: u32x3) {"
    };
    let import = gpu_import(shader);
    format!(
        "scope main;

{import}

{head}
    let left: s32 = data[id.x];
    let right: s32 = data[id.x + 1];
    data[2] = left + right;
}};
"
    )
}

/// The diagnostics other than errors whose first span lies on line 8 within `left + right`, columns 15 to 26, and
/// covers its `+` at column 20, `end_column` being past the span's last character.
fn sum_flags(diagnostics: &[serde_json::Value]) -> usize {
    diagnostics
        .iter()
        .filter(|diagnostic| diagnostic["severity"] != "error")
        .filter(|diagnostic| {
            let span = &diagnostic["spans"][0];
            let field = |key: &str| span[key].as_u64();
            let (Some(column), Some(end_column)) = (field("column"), field("end_column")) else {
                return false;
            };
            field("line") == Some(8)
                && field("end_line") == Some(8)
                && (15..=20).contains(&column)
                && (21..=27).contains(&end_column)
        })
        .count()
}

#[test]
fn r095_std_check_flags_overflow_sensitive_code_in_a_shader_body() {
    let (_, diagnostics) = diagnostics_run("check", &[], &sum_32(true));
    assert_eq!(sum_flags(&diagnostics), 1, "the wrapping s32 sum in a shader is flagged: {diagnostics:?}");
    let (_, diagnostics) = diagnostics_run("check", &[], &sum_32(false));
    assert_eq!(sum_flags(&diagnostics), 0, "the trapping sum on the CPU is not: {diagnostics:?}");
}
