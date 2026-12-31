//! Shaders end to end, R-090 to R-097: each program here is built and run by `cli::run` on the real platform, its
//! `main` writing what `std/gpu` computed at compile time into files beside it. Every SPIR-V module goes through
//! `spirv-val` and `spirv-cross`, tools of the devenv, and through naga inside `nya`: `gpu.wgsl` reads and validates the
//! module with the linked `naga` crate, so a program that writes its WGSL built only when naga accepted it. A shader's
//! CPU and compile time runs print what the wrap rule gives. A changed shader under `nya watch`, R-097, runs `NYA_BIN`
//! beside the test.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use backend::codegen_spirv::TRAP_BUFFER_WORDS;
use harness::sim::{Child, Platform, ProcessCommand, SimulatedConsole};

#[path = "device.rs"]
mod device;

use device::{device_run, runner_build};

const CASES_DIRECTORY: &str = "target/shaders";
/// Where the examples and the engine's renderer live, every `@shader` entry of which R-094 holds to the subset.
const EXAMPLES_DIRECTORY: &str = "examples";
const RENDERER_SCOPES: &[&str] = &["engine/render2d", "engine/render3d"];
const SPIRV_MAGIC: u32 = 0x0723_0203;
/// The SPIR-V version Vulkan 1.0 takes, 1.0.
const SPIRV_VERSION_VULKAN_1_0: u32 = 0x0001_0000;
const OP_NAME: u16 = 5;
const OP_MEMORY_MODEL: u16 = 14;
const OP_ENTRY_POINT: u16 = 15;
const OP_EXECUTION_MODE: u16 = 16;
const OP_CAPABILITY: u16 = 17;
const OP_DECORATE: u16 = 71;
const OP_MEMBER_DECORATE: u16 = 72;
const OP_EXTENSION: u16 = 10;
const OP_LOOP_MERGE: u16 = 246;
const OP_SELECTION_MERGE: u16 = 247;
/// The fixed subset's capabilities, R-094: `Shader` alone, `Matrix` implied by it; a capability joins this list only
/// with its test here in `spirv-val`, naga and SPIRV-Cross.
const CAPABILITIES_SUBSET: &[u32] = &[1];
/// The capabilities an entry stating `requires gpu.int64` adds, R-091: `Float64` and `Int64`.
const CAPABILITIES_INT64: &[u32] = &[10, 11];
/// The capability a module that asks a texture's size declares, R-094: `ImageQuery`, and the instructions that ask.
const CAPABILITY_IMAGE_QUERY: u32 = 50;
const OP_IMAGE_QUERIES: &[u16] = &[103, 104, 106];
const ADDRESSING_LOGICAL: u32 = 0;
/// The memory model of R-094, `GLSL450`.
const MEMORY_MODEL_GLSL450: u32 = 1;
const DECORATION_ROW_MAJOR: u32 = 4;
const DECORATION_BINDING: u32 = 33;
const DECORATION_DESCRIPTOR_SET: u32 = 34;
const EXECUTION_MODE_LOCAL_SIZE: u32 = 17;

/// The real platform with its console captured.
fn platform_real_captured() -> (Platform, Arc<SimulatedConsole>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..Platform::real() };
    (platform, console)
}

/// The absolute directory of the case `name`, which its program writes into.
fn case_directory(platform: &Platform, name: &str) -> PathBuf {
    platform.environment.current_directory().expect("the working directory reads").join(CASES_DIRECTORY).join(name)
}

/// Writes `source` as `<case>/main.nl`, `{directory}` replaced by the case's absolute directory, runs it with
/// `nya run -format json` and returns the directory and the program's standard output.
fn case_run(name: &str, source: &str) -> (PathBuf, String) {
    let (platform, console) = platform_real_captured();
    let directory = case_directory(&platform, name);
    let source = source.replace("{directory}", &directory.display().to_string());
    let path = directory.join("main.nl");
    platform.files.write(&path, source.as_bytes()).expect("the case's source is written");
    let arguments = ["run".to_owned(), path.display().to_string(), "-format".to_owned(), "json".to_owned()];
    let code = cli::run(&arguments, &platform);
    let events: Vec<serde_json::Value> = String::from_utf8(console.output())
        .expect("json lines are UTF-8")
        .lines()
        .map(|line| serde_json::from_str(line).expect("every line is one JSON event"))
        .collect();
    assert_eq!(code, 0, "nya run {name}: {events:?}");
    let output = events
        .iter()
        .filter(|event| event["event"] == "output" && event["stream"] == "stdout")
        .filter_map(|event| event["text"].as_str())
        .collect();
    (directory, output)
}

/// Runs `program` with `arguments` on the real platform and asserts it exits 0.
fn tool_passes(program: &str, arguments: &[String]) -> Vec<u8> {
    let platform = Platform::real();
    let command = ProcessCommand {
        program: PathBuf::from(program),
        arguments: arguments.to_vec(),
        directory: None,
        environment: Vec::new(),
    };
    let output = platform.processes.run(&command).unwrap_or_else(|error| panic!("{program} runs: {error}"));
    assert_eq!(
        output.code,
        Some(0),
        "{program} {arguments:?}: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

fn file_read(path: &Path) -> Vec<u8> {
    Platform::real().files.read(path).unwrap_or_else(|error| panic!("{} reads: {error}", path.display()))
}

/// A SPIR-V module: its header's version and its instructions as opcode and operand words.
struct SpirvModule {
    version: u32,
    instructions: Vec<(u16, Vec<u32>)>,
}

impl SpirvModule {
    fn parse(bytes: &[u8]) -> Self {
        assert_eq!(bytes.len() % 4, 0, "a SPIR-V module is whole words");
        let words: Vec<u32> = bytes.as_chunks::<4>().0.iter().map(|word| u32::from_le_bytes(*word)).collect();
        assert!(words.len() >= 5, "a SPIR-V module holds its five header words");
        assert_eq!(words[0], SPIRV_MAGIC, "the module is little-endian SPIR-V");
        let mut instructions = Vec::new();
        let mut at = 5;
        while at < words.len() {
            let count = (words[at] >> 16) as usize;
            let opcode = (words[at] & 0xffff) as u16;
            assert!(count >= 1 && at + count <= words.len(), "instruction at word {at} fits the module");
            instructions.push((opcode, words[at + 1..at + count].to_vec()));
            at += count;
        }
        Self { version: words[1], instructions }
    }

    fn operands(&self, opcode: u16) -> impl Iterator<Item = &Vec<u32>> {
        self.instructions.iter().filter(move |(code, _)| *code == opcode).map(|(_, operands)| operands)
    }

    fn count(&self, opcode: u16) -> usize {
        self.operands(opcode).count()
    }
}

/// Asserts the fixed subset of R-094: SPIR-V 1.0 without an extension, the `Shader` capability and none outside the
/// subset, `ImageQuery` only where a texture's size is asked, the capabilities of `requires gpu.int64` only where
/// `int64` holds, logical addressing with the `GLSL450` memory model, and no row-major matrix.
fn assert_fixed_subset(name: &str, module: &SpirvModule, int64: bool) {
    assert_eq!(module.version, SPIRV_VERSION_VULKAN_1_0, "{name}: the version Vulkan 1.0 takes");
    assert_eq!(module.count(OP_EXTENSION), 0, "{name}: no extension");
    let capabilities: Vec<u32> = module.operands(OP_CAPABILITY).map(|operands| operands[0]).collect();
    assert!(capabilities.contains(&CAPABILITIES_SUBSET[0]), "{name}: the Shader capability: {capabilities:?}");
    let asks_size = OP_IMAGE_QUERIES.iter().any(|opcode| module.count(*opcode) > 0);
    for capability in &capabilities {
        let allowed = CAPABILITIES_SUBSET.contains(capability)
            || (*capability == CAPABILITY_IMAGE_QUERY && asks_size)
            || (int64 && CAPABILITIES_INT64.contains(capability));
        assert!(allowed, "{name}: capability {capability} is outside the subset: {capabilities:?}");
    }
    let models: Vec<&Vec<u32>> = module.operands(OP_MEMORY_MODEL).collect();
    assert_eq!(
        models,
        vec![&vec![ADDRESSING_LOGICAL, MEMORY_MODEL_GLSL450]],
        "{name}: one memory model, logical addressing under GLSL450"
    );
    let row_major = module
        .operands(OP_DECORATE)
        .filter(|operands| operands.get(1) == Some(&DECORATION_ROW_MAJOR))
        .count()
        + module.operands(OP_MEMBER_DECORATE).filter(|operands| operands.get(2) == Some(&DECORATION_ROW_MAJOR)).count();
    assert_eq!(row_major, 0, "{name}: column-major matrices only");
}

fn spirv_val_passes(path: &Path) {
    tool_passes("spirv-val", &["--target-env".to_owned(), "vulkan1.0".to_owned(), path.display().to_string()]);
}

/// `spirv-cross` reads the module back as Vulkan's GLSL, a second reader beside `spirv-val`.
fn spirv_cross_reads(path: &Path) {
    let text = tool_passes("spirv-cross", &["--vulkan-semantics".to_owned(), path.display().to_string()]);
    assert!(!text.is_empty(), "{}: spirv-cross writes the entry back", path.display());
}

/// Asserts the module at `<stem>.spv` is the fixed subset, `int64` when its entry states `requires gpu.int64`, passes
/// `spirv-val` and SPIRV-Cross, and that naga inside `nya` accepted it: the program wrote its WGSL to `<stem>.wgsl`.
fn assert_consumers_pass(directory: &Path, stem: &str, int64: bool) {
    let path = directory.join(format!("{stem}.spv"));
    assert_fixed_subset(stem, &SpirvModule::parse(&file_read(&path)), int64);
    spirv_val_passes(&path);
    spirv_cross_reads(&path);
    let translation = file_read(&directory.join(format!("{stem}.wgsl")));
    assert!(!translation.is_empty(), "{stem}: the WGSL translation holds the entry");
}

/// The `main` lines writing `entry`'s SPIR-V and WGSL beside the source as `<stem>.spv` and `.wgsl`, `std/gpu` imported
/// as `gpu`. `gpu.spirv` gives `Slice(*u8)`, R-093, and `gpu.wgsl` gives `String`, R-094.
fn translations_write(gpu: &str, entry: &str, stem: &str) -> String {
    format!(
        "    assert(shader_bytes_write(\"{{directory}}/{stem}.spv\", {gpu}.spirv({entry})) is .value(_));
    assert(shader_text_write(\"{{directory}}/{stem}.wgsl\", {gpu}.wgsl({entry})) is .value(_));
"
    )
}

/// The two writers `translations_write` calls, over `std/file` imported as `shader_file`.
const WRITERS: &str = "
const shader_bytes_write := fn(path: String, bytes: Slice(*u8)) -> Result(void, shader_file.Error) {
    let mut output := shader_file.File.create(path)!;
    defer output.close();
    return output.write(bytes);
};

const shader_text_write := fn(path: String, text: String) -> Result(void, shader_file.Error) {
    let mut output := shader_file.File.create(path)!;
    defer output.close();
    return output.write(text);
};
";

/// A compute entry whose body holds a `loop`, a labelled block left from inside a `switch` in that loop, a `defer`,
/// a `?` in a function it calls and an early `return`; `main` writes its SPIR-V and WGSL beside the source and
/// runs it on the CPU over lanes 0 to 4 of a four element buffer, lane 4 returning early.
fn regions() -> String {
    format!(
        "scope main;

const shader_file := scope \"std/file\";
const gpu := scope \"std/gpu\";
const io := scope \"std/io\";

const halve := fn(value: u32) -> ?u32 {{
    if value % 2 == 1 {{
        return .none;
    }}
    return value / 2;
}};

const quarter := fn(value: u32) -> ?u32 {{
    let half := halve(value)?;
    return halve(half);
}};

@shader(.compute)
const fill := fn(@gpu.storage(0) data: Slice(*mut u32), @gpu.invocation id: u32x3) {{
    let index := id.x;
    if index >= data.count {{
        return;
    }}
    let mut total: u32 = 0;
    defer data[index] = total;
    block:search {{
        let mut step: u32 = 0;
        loop {{
            switch step % 3 {{
                case 0: {{
                    total += quarter(index + step).or(1);
                }};
                case 1: {{
                    total += 2;
                }};
                case _: {{
                    if total > 15 {{
                        break search;
                    }}
                }};
            }}
            step += 1;
            if step == 16 {{
                break search;
            }}
        }}
    }}
}};
{WRITERS}
const main := fn() {{
{translations}    let mut values: u32[4] = .{{ 0, 0, 0, 0 }};
    let mut lane: u32 = 0;
    while lane < 5 {{
        fill(values[..], .{{ lane, 0, 0 }});
        lane += 1;
    }}
    io.println(f\"{{values[0]}} {{values[1]}} {{values[2]}} {{values[3]}}\");
}};
",
        translations = translations_write("gpu", "fill", "fill")
    )
}

/// A vertex and a fragment entry over a column of `f32x4x4`, `main` writing each one's SPIR-V and WGSL.
fn mesh() -> String {
    format!(
        "scope main;

const shader_file := scope \"std/file\";
const gpu := scope \"std/gpu\";

@gpu.layout(.std140)
const Camera := struct {{
    view_projection: f32x4x4;
}};

const Vertex := struct {{
    position: f32x3;
    normal: f32x3;
    color: f32x3;
}};

const VertexOut := struct {{
    @gpu.position position: f32x4;
    normal: f32x3;
    color: f32x3;
}};

@shader(.vertex)
const mesh_vertex := fn(vertex: Vertex, @gpu.uniform(0) camera: *Camera) -> VertexOut {{
    let position: f32x4 = .{{ vertex.position, 1 }};
    return .{{ position = camera.view_projection * position, normal = vertex.normal, color = vertex.color }};
}};

@shader(.fragment)
const mesh_fragment := fn(input: VertexOut) -> @gpu.target(0) f32x4 {{
    return .{{ input.color, 1 }};
}};

const MESH_PIPELINE := gpu.pipeline(.{{ vertex = mesh_vertex, fragment = mesh_fragment }});
{WRITERS}
const main := fn() {{
{vertex}{fragment}}};
",
        vertex = translations_write("gpu", "mesh_vertex", "mesh_vertex"),
        fragment = translations_write("gpu", "mesh_fragment", "mesh_fragment")
    )
}

#[test]
fn r090_compute_shader_with_regions_lowers_to_structured_spirv_passing_spirv_val() {
    let (directory, output) = case_run("regions_structured", &regions());
    spirv_val_passes(&directory.join("fill.spv"));
    assert_eq!(
        output, "16 19 16 17\n",
        "lanes 0, 2 and 3 leave the labelled block from the switch at step 14, lane 1 at step 16, each through the \
         defer; lane 4 returns before it and writes nothing"
    );
}

/// A compute entry adding `region` to a body of no region, `main` writing its SPIR-V as `count.spv`.
fn counted(region: &str) -> String {
    format!(
        "scope main;

const shader_file := scope \"std/file\";
const gpu := scope \"std/gpu\";

@shader(.compute)
const count_up := fn(@gpu.storage(0) data: Slice(*mut u32), @gpu.invocation id: u32x3) {{
    let mut total: u32 = id.x;
{region}    data[id.x] = total;
}};
{WRITERS}
const main := fn() {{
    assert(shader_bytes_write(\"{{directory}}/count.spv\", gpu.spirv(count_up)) is .value(_));
}};
"
    )
}

/// The `OpLoopMerge` and `OpSelectionMerge` counts of `count_up` holding `region`.
fn merges(name: &str, region: &str) -> (usize, usize) {
    let (directory, _) = case_run(name, &counted(region));
    let module = SpirvModule::parse(&file_read(&directory.join("count.spv")));
    (module.count(OP_LOOP_MERGE), module.count(OP_SELECTION_MERGE))
}

#[test]
fn r090_each_region_is_one_spirv_construct_with_its_merge_block() {
    let (loops, selections) = merges("count_none", "");
    let regions = [
        ("count_if", "    if total > 3 {\n        total += 1;\n    }\n", (0, 1)),
        (
            "count_switch",
            "    switch total % 3 {\n        case 0: {\n            total += 1;\n        };\n        case _: {\n            \
             total += 2;\n        };\n    }\n",
            (0, 1),
        ),
    ];
    for (name, region, added) in regions {
        let (with_loops, with_selections) = merges(name, region);
        assert_eq!((with_loops, with_selections), (loops + added.0, selections + added.1), "{name}: one construct");
    }
    // The loop's `break` sits in an `if`, which valid SPIR-V may lower to a branch to the loop's merge block with no
    // selection construct, so only the loop's own construct is counted.
    let (with_loops, _) = merges(
        "count_loop",
        "    loop {\n        total += 1;\n        if total > 8 {\n            break;\n        }\n    }\n",
    );
    assert_eq!(with_loops, loops + 1, "count_loop: the loop is one construct");
    for (name, region) in
        [("count_block", "    block:outer {\n        total += 1;\n    }\n"), ("count_defer", "    defer total += 1;\n")]
    {
        let (with_loops, with_selections) = merges(name, region);
        assert_eq!(with_loops + with_selections, loops + selections + 1, "{name}: the region is one construct");
    }
}

#[test]
fn r093_spirv_constant_is_the_entry_module_as_bytes() {
    let source = format!("{}\nconst FILL_SPIRV: Slice(*u8) = gpu.spirv(fill);\n", regions()).replace(
        "const main := fn() {\n",
        "const main := fn() {\n    io.println(f\"{FILL_SPIRV.count % 4} {FILL_SPIRV[0]} {FILL_SPIRV[1]} \
         {FILL_SPIRV[2]} {FILL_SPIRV[3]}\");\n",
    );
    let (directory, output) = case_run("spirv_constant", &source);
    assert_eq!(output, "0 3 2 35 7\n16 19 16 17\n", "whole words, the magic number first, little-endian");
    let written = file_read(&directory.join("fill.spv"));
    assert_eq!(&written[..4], &[3, 2, 35, 7], "the file holds the same module");
}

#[test]
fn r094_spirv_is_the_fixed_subset_and_passes_spirv_val_naga_and_spirv_cross() {
    let (regions, _) = case_run("regions_subset", &regions());
    assert_consumers_pass(&regions, "fill", false);
    let (mesh, _) = case_run("mesh_subset", &mesh());
    assert_consumers_pass(&mesh, "mesh_vertex", false);
    assert_consumers_pass(&mesh, "mesh_fragment", false);
}

#[test]
fn r094_wgsl_translates_at_compile_time_keeping_nya_names() {
    let (directory, _) = case_run("regions_translated", &regions());
    let wgsl = String::from_utf8(file_read(&directory.join("fill.wgsl"))).expect("WGSL is UTF-8");
    assert!(wgsl.contains("fn fill("), "the WGSL entry keeps its nya name: {wgsl}");
    assert!(wgsl.contains("data"), "the WGSL storage buffer keeps its nya name: {wgsl}");
}

/// Every `@shader` entry in `source`: the constant each `@shader(` mark stands before, and whether its declaration
/// states `requires gpu.int64` on the line after its signature, R-091.
fn shader_entries(source: &str) -> Vec<(String, bool)> {
    source
        .match_indices("@shader(")
        .filter_map(|(at, _)| {
            let declaration = &source[at..];
            let name_start = declaration.find("const ")? + "const ".len();
            let name: String = declaration[name_start..]
                .chars()
                .take_while(|character| character.is_ascii_alphanumeric() || *character == '_')
                .collect();
            let declaration_end = declaration.find("\n};").unwrap_or(declaration.len());
            Some((name, declaration[..declaration_end].contains("\nrequires gpu.int64\n")))
        })
        .collect()
}

/// Every `.nl` file under `directory`, its subdirectories included, sorted; none when it does not exist.
fn sources_under(directory: &Path) -> Vec<PathBuf> {
    let files = Platform::real().files;
    let Ok(entries) = files.read_dir(directory) else {
        return Vec::new();
    };
    let mut sources = Vec::new();
    for path in entries {
        if files.read_dir(&path).is_ok() {
            sources.extend(sources_under(&path));
        } else if path.extension().is_some_and(|extension| extension == "nl") {
            sources.push(path);
        }
    }
    sources.sort();
    sources
}

#[test]
fn r094_every_example_shader_passes_spirv_val_naga_and_spirv_cross() {
    let mut checked = 0;
    for (index, path) in sources_under(Path::new(EXAMPLES_DIRECTORY)).iter().enumerate() {
        let source = String::from_utf8(file_read(path)).expect("an example is UTF-8");
        let entries = shader_entries(&source);
        if entries.is_empty() {
            continue;
        }
        let writes: String = entries.iter().map(|(entry, _)| translations_write("shader_gpu", entry, entry)).collect();
        let (scope_line, body) = source.split_once('\n').expect("an example opens with its scope line");
        let driver = format!(
            "{scope_line}\nconst shader_file := scope \"std/file\";\nconst shader_gpu := scope \"std/gpu\";\n{}\n{WRITERS}\nconst main := fn() {{\n{writes}}};\n",
            body.replacen("const main := fn(", "const example_main := fn(", 1)
        );
        let (directory, _) = case_run(&format!("example_{index}"), &driver);
        for (entry, int64) in &entries {
            assert_consumers_pass(&directory, entry, *int64);
            checked += 1;
        }
    }
    assert!(checked > 0, "examples/ holds @shader entries, overview.nl's among them");
}

/// The engine's renderer, P12, held as the examples are: `engine/render2d` and `engine/render3d` hold the renderer's `@shader`
/// entries, every one of which passes, so a renderer without shaders fails rather than passes vacuously.
#[test]
fn r094_every_renderer_shader_passes_spirv_val_naga_and_spirv_cross() {
    for scope in RENDERER_SCOPES {
        let alias = scope.rsplit('/').next().expect("a scope path has a last segment");
        let entries: Vec<(String, bool)> = sources_under(Path::new(scope))
            .iter()
            .flat_map(|path| shader_entries(&String::from_utf8(file_read(path)).expect("std is UTF-8")))
            .collect();
        assert!(!entries.is_empty(), "{scope} holds the renderer's @shader entries");
        let writes: String =
            entries.iter().map(|(entry, _)| translations_write("gpu", &format!("{alias}.{entry}"), entry)).collect();
        let driver = format!(
            "scope main;\n\nconst shader_file := scope \"std/file\";\nconst gpu := scope \"std/gpu\";\nconst {alias} := \
             scope \"{scope}\";\n{WRITERS}\nconst main := fn() {{\n{writes}}};\n"
        );
        let (directory, _) = case_run(&format!("renderer_{alias}"), &driver);
        for (entry, int64) in &entries {
            assert_consumers_pass(&directory, entry, *int64);
        }
    }
}

/// A compute entry of a 64-lane workgroup, `main` writing its SPIR-V.
fn workgroup() -> String {
    format!(
        "scope main;

const shader_file := scope \"std/file\";
const gpu := scope \"std/gpu\";

@shader(.compute)
@gpu.workgroup(64)
const fill := fn(@gpu.storage(0) data: Slice(*mut u32), @gpu.invocation id: u32x3) {{
    data[id.x] = id.x;
}};
{WRITERS}
const main := fn() {{
    assert(shader_bytes_write(\"{{directory}}/fill.spv\", gpu.spirv(fill)) is .value(_));
}};
"
    )
}

#[test]
fn r092_gpu_workgroup_is_the_entry_local_size() {
    let (directory, _) = case_run("workgroup", &workgroup());
    let module = SpirvModule::parse(&file_read(&directory.join("fill.spv")));
    let entries: Vec<u32> = module.operands(OP_ENTRY_POINT).map(|operands| operands[1]).collect();
    assert_eq!(entries.len(), 1, "one entry point");
    let local_sizes: Vec<&Vec<u32>> = module
        .operands(OP_EXECUTION_MODE)
        .filter(|operands| operands.get(1) == Some(&EXECUTION_MODE_LOCAL_SIZE))
        .collect();
    assert_eq!(local_sizes, vec![&vec![entries[0], EXECUTION_MODE_LOCAL_SIZE, 64, 1, 1]], "LocalSize 64 1 1");
}

/// A vertex entry over two uniform buffers and one storage buffer, `main` printing its shader info's counts and
/// writing its SPIR-V as `lit_vertex.spv`. No operation in it can trap, so the module binds no GPU error buffer of
/// R-091 and the counts are the program's resources alone.
fn shader_info() -> String {
    format!(
        "scope main;

const shader_file := scope \"std/file\";
const gpu := scope \"std/gpu\";
const io := scope \"std/io\";

@gpu.layout(.std140)
const Camera := struct {{
    view_projection: f32x4x4;
}};

@gpu.layout(.std140)
const Tint := struct {{
    scale: f32x4;
}};

@gpu.layout(.std430)
const Light := struct {{
    offset: f32x4;
}};

const Vertex := struct {{
    position: f32x3;
}};

const VertexOut := struct {{
    @gpu.position position: f32x4;
}};

@shader(.vertex)
const lit_vertex := fn(vertex: Vertex, @gpu.uniform(0) camera: *Camera, @gpu.uniform(1) tint: *Tint, @gpu.storage(0) light: *Light) -> VertexOut {{
    let position: f32x4 = .{{ vertex.position, 1 }};
    return .{{ position = camera.view_projection * position * tint.scale + light.offset }};
}};

const LIT_VERTEX_INFO := gpu.shader_info(lit_vertex);
{WRITERS}
const main := fn() {{
    io.println(f\"{{LIT_VERTEX_INFO.uniform_buffer_count}} {{LIT_VERTEX_INFO.storage_buffer_count}} \
{{LIT_VERTEX_INFO.sampler_count}} {{LIT_VERTEX_INFO.storage_texture_count}}\");
    assert(shader_bytes_write(\"{{directory}}/lit_vertex.spv\", gpu.spirv(lit_vertex)) is .value(_));
}};
"
    )
}

/// The `(descriptor set, binding)` of the variable `OpName` names `name` in `module`.
fn binding_of(module: &SpirvModule, name: &str) -> (u32, u32) {
    let named: Vec<u32> = module
        .operands(OP_NAME)
        .filter(|operands| {
            let bytes: Vec<u8> = operands[1..].iter().flat_map(|word| word.to_le_bytes()).collect();
            bytes.split(|byte| *byte == 0).next() == Some(name.as_bytes())
        })
        .map(|operands| operands[0])
        .collect();
    let decoration = |id: u32, kind: u32| {
        module
            .operands(OP_DECORATE)
            .find(|operands| operands[0] == id && operands.get(1) == Some(&kind))
            .and_then(|operands| operands.get(2).copied())
    };
    let bound: Vec<(u32, u32)> = named
        .iter()
        .filter_map(|id| Some((decoration(*id, DECORATION_DESCRIPTOR_SET)?, decoration(*id, DECORATION_BINDING)?)))
        .collect();
    assert_eq!(bound.len(), 1, "one bound variable is named {name}: {bound:?}");
    bound[0]
}

#[test]
fn r096_shader_info_gives_resource_counts_and_bindings_at_compile_time() {
    let (directory, output) = case_run("shader_info", &shader_info());
    assert_eq!(output, "2 1 0 0\n", "two uniform buffers, one storage buffer, no sampler and no storage texture");
    let module = SpirvModule::parse(&file_read(&directory.join("lit_vertex.spv")));
    assert_eq!(
        [binding_of(&module, "light"), binding_of(&module, "camera"), binding_of(&module, "tint")],
        [(0, 0), (1, 0), (1, 1)],
        "SDL_GPU's vertex bindings: storage buffers in set 0 by their slot, uniform buffers in set 1 by theirs"
    );
}

// ------------------------------------------------------------------------------------------------------ on a device

/// Runs `run.c`'s `command` over the files of a case on Mesa's software device; what it writes.
fn case_device_run(directory: &Path, command: &str, arguments: &[String]) -> Vec<u8> {
    let platform = Platform::real();
    let program = runner_build(&platform, &directory.join("run"));
    let output = directory.join(format!("{command}.out"));
    let mut words = vec![command.to_owned()];
    for argument in arguments {
        words.push(argument.replace("{output}", &output.display().to_string()));
    }
    device_run(&platform, &program, words, &output).unwrap_or_else(|error| panic!("{error}"))
}

/// Dispatches one group of `threads` of the entry `fill` of a case, whose module is `fill.spv`; the words its read-write
/// buffer of `word_count` holds after it, then the trap buffer's.
fn fill_on_device(directory: &Path, threads: u32, read: Option<&str>, word_count: usize) -> (Vec<u32>, Vec<u32>) {
    let path = |name: &str| directory.join(name).display().to_string();
    let mut arguments = vec![path("fill.spv"), "fill".to_owned(), threads.to_string(), "{output}".to_owned()];
    if let Some(read) = read {
        arguments.extend(["read".to_owned(), path(read)]);
    }
    for words in [word_count, TRAP_BUFFER_WORDS.len()] {
        arguments.extend(["write".to_owned(), (4 * words).to_string()]);
    }
    let mut written = words_of(&case_device_run(directory, "compute", &arguments));
    let report = written.split_off(word_count);
    (written, report)
}

fn words_of(bytes: &[u8]) -> Vec<u32> {
    bytes.as_chunks::<4>().0.iter().map(|word| u32::from_le_bytes(*word)).collect()
}

const ARITHMETIC_CASES: usize = 9;
const ARITHMETIC_RESULTS: usize = 4;
const QUOTIENT: usize = 3;

/// Whether a device may give `device` where the CPU gives `cpu`, the bounds of COMPILER_SPEC, The SPIR-V backend: a
/// sum, a difference and a product are either neighbour of the exact result, a quotient lies within 2.5 units in the
/// last place beside the half the CPU's rounding takes, and a subnormal operand or result may count as zero.
fn is_result_allowed(result: usize, device: f32, cpu: f32, operands: [f32; 2]) -> bool {
    let floats_max = if result == QUOTIENT { 3 } else { 1 };
    let is_near = |expected: f32| device.to_bits().abs_diff(expected.to_bits()) <= floats_max;
    if is_near(cpu) || (cpu.is_subnormal() && device == 0.0) {
        return true;
    }
    let flushed = operands.map(|operand| if operand.is_subnormal() { 0.0 } else { operand });
    let [left, right] = flushed;
    flushed != operands && is_near([left + right, left - right, left * right, left / right][result])
}

/// A compute entry giving the sum, difference, product and quotient of each pair it reads; `main` writes its SPIR-V, the
/// pairs and what its CPU run gives. One product and one operand are subnormal.
fn arithmetic() -> String {
    format!(
        "scope main;

const shader_file := scope \"std/file\";
const gpu := scope \"std/gpu\";
const meta := scope \"std/meta\";

@shader(.compute)
@gpu.workgroup({ARITHMETIC_CASES})
const fill := fn(@gpu.storage(0) pairs: Slice(*f32), @gpu.storage(0) results: Slice(*mut f32), @gpu.invocation id: u32x3) {{
    let left := pairs[id.x * 2];
    let right := pairs[id.x * 2 + 1];
    results[id.x * 4] = left + right;
    results[id.x * 4 + 1] = left - right;
    results[id.x * 4 + 2] = left * right;
    results[id.x * 4 + 3] = left / right;
}};
{WRITERS}
const main := fn() {{
    let pairs: f32[18] = .{{
        1.1, 2.7, 0.1, 0.2, 16777216, 1, -3.3, 7.7, 1e-20, 1e-19, 1e30, 3, 0.333333, -0.75, 123456.7, 0.000987,
        0x1p-130, 1.5,
    }};
    let mut results: f32[36] = .{{}};
    let mut lane: u32 = 0;
    while lane < {ARITHMETIC_CASES} {{
        fill(pairs[..], results[..], .{{ lane, 0, 0 }});
        lane += 1;
    }}
    assert(shader_bytes_write(\"{{directory}}/fill.spv\", gpu.spirv(fill)) is .value(_));
    assert(shader_bytes_write(\"{{directory}}/pairs\", meta.bytes(&pairs)) is .value(_));
    assert(shader_bytes_write(\"{{directory}}/results\", meta.bytes(&results)) is .value(_));
}};
"
    )
}

#[test]
fn r090_a_compute_entrys_arithmetic_on_a_device_is_its_cpu_runs_within_the_bounds() {
    let (directory, _) = case_run("arithmetic", &arithmetic());
    let on_cpu = words_of(&file_read(&directory.join("results")));
    assert_eq!(on_cpu.len(), ARITHMETIC_CASES * ARITHMETIC_RESULTS, "the CPU run writes every result");
    let (on_device, report) = fill_on_device(&directory, ARITHMETIC_CASES as u32, Some("pairs"), on_cpu.len());
    assert_eq!(report[0], 0, "no invocation traps: {report:?}");
    let operands = words_of(&file_read(&directory.join("pairs"))).into_iter().map(f32::from_bits).collect::<Vec<f32>>();
    for (index, (device, cpu)) in on_device.into_iter().zip(on_cpu).enumerate() {
        let (case, result) = (index / ARITHMETIC_RESULTS, index % ARITHMETIC_RESULTS);
        let (device, cpu) = (f32::from_bits(device), f32::from_bits(cpu));
        let operands = [operands[2 * case], operands[2 * case + 1]];
        assert!(
            is_result_allowed(result, device, cpu, operands),
            "case {case}, result {result} of {operands:?}: the device gives {device}, the CPU {cpu}"
        );
    }
}

#[test]
fn r090_an_entry_with_every_region_on_a_device_gives_its_cpu_runs_values() {
    let source = regions().replacen("@shader(.compute)\n", "@shader(.compute)\n@gpu.workgroup(5)\n", 1);
    let (directory, output) = case_run("regions_on_a_device", &source);
    let on_cpu: Vec<u32> = output.split_whitespace().map(|word| word.parse().expect("a number")).collect();
    let (on_device, report) = fill_on_device(&directory, 5, None, on_cpu.len());
    assert_eq!((on_device, report[0]), (on_cpu, 0), "the values of the CPU run, and no trap");
}

/// Five invocations write a buffer of four elements, so the last one's index is past the end. `main` writes the entry's
/// SPIR-V, and once `trap` holds the device's report, prints what `gpu.trap_read` makes of it.
fn past_the_end() -> String {
    format!(
        "scope main;

const shader_file := scope \"std/file\";
const gpu := scope \"std/gpu\";
const io := scope \"std/io\";

@shader(.compute)
@gpu.workgroup(5)
const fill := fn(@gpu.storage(0) data: Slice(*mut u32), @gpu.invocation id: u32x3) {{
    data[id.x] = id.x + 1;
}};
{WRITERS}
const main := fn() {{
    assert(shader_bytes_write(\"{{directory}}/fill.spv\", gpu.spirv(fill)) is .value(_));
    let report := shader_file.read_all(\"{{directory}}/trap\", context.allocator).or(.{{}});
    if report.count == 0 {{
        return;
    }}
    if let .some(trap) := gpu.trap_read(fill, report) {{
        io.println(f\"{{trap.kind == .bounds}} {{trap.function}} {{trap.count}}\");
        io.println(f\"{{trap.lane.x}} {{trap.lane.y}} {{trap.lane.z}} {{trap.index.or(0)}} {{trap.length.or(0)}}\");
    }}
}};
"
    )
}

#[test]
fn r091_a_trap_on_a_device_is_read_back_by_the_program() {
    const CASE: &str = "past_the_end";
    let platform = Platform::real();
    let trap_path = case_directory(&platform, CASE).join("trap");
    platform.files.write(&trap_path, b"").expect("the report of an earlier run is emptied");
    let (directory, _) = case_run(CASE, &past_the_end());
    let (written, report) = fill_on_device(&directory, 5, None, 4);
    assert_eq!(written, [1, 2, 3, 4], "the other invocations write");
    let report_bytes: Vec<u8> = report.iter().flat_map(|word| word.to_le_bytes()).collect();
    platform.files.write(&trap_path, &report_bytes).expect("the device's report is written");
    let (_, output) = case_run(CASE, &past_the_end());
    assert_eq!(output, "true fill 1\n4 0 0 4 4\n", "one bounds trap, its lane, its index and the length");
}

const DRAWN_SIDE: usize = 16;

/// A pipeline that colours a square by where each pixel lies in it. `main` writes both modules and, for each pixel, the
/// colour of the CPU run at its centre, where the interpolated position is the one the vertex entry gives there.
fn colours() -> String {
    format!(
        "scope main;

const shader_file := scope \"std/file\";
const gpu := scope \"std/gpu\";
const meta := scope \"std/meta\";

const Corner := struct {{
    position: f32x2;
}};

const Varying := struct {{
    @gpu.position position: f32x4;
    uv: f32x2;
}};

@shader(.vertex)
const cover := fn(corner: Corner) -> Varying {{
    let x := corner.position.x;
    let y := corner.position.y;
    return .{{ position = .{{ x, y, 0, 1 }}, uv = .{{ 0.5 + 0.5 * x, 0.5 - 0.5 * y }} }};
}};

@shader(.fragment)
const paint := fn(varying: Varying) -> @gpu.target(0) f32x4 {{
    return .{{ varying.uv.x, varying.uv.y, varying.uv.x * varying.uv.y, 1 }};
}};

const PIPELINE := gpu.pipeline(.{{ vertex = cover, fragment = paint }});
{WRITERS}
const main := fn() {{
    let mut pixels: f32x4[256] = .{{}};
    let mut index: u32 = 0;
    let mut y: f32 = 0.9375;
    while y > -1 {{
        let mut x: f32 = -0.9375;
        while x < 1 {{
            pixels[index] = paint(cover(.{{ position = .{{ x, y }} }}));
            index += 1;
            x += 0.125;
        }}
        y -= 0.125;
    }}
    assert(shader_bytes_write(\"{{directory}}/cover.spv\", gpu.spirv(cover)) is .value(_));
    assert(shader_bytes_write(\"{{directory}}/paint.spv\", gpu.spirv(paint)) is .value(_));
    assert(shader_bytes_write(\"{{directory}}/pixels\", meta.bytes(&pixels)) is .value(_));
}};
"
    )
}

#[test]
fn r406_a_pipeline_draws_on_a_device_what_its_cpu_run_gives() {
    let (directory, _) = case_run("colours", &colours());
    let on_cpu = words_of(&file_read(&directory.join("pixels")));
    assert_eq!(on_cpu.len(), 4 * DRAWN_SIDE * DRAWN_SIDE, "the CPU run gives every pixel its four channels");
    let path = |name: &str| directory.join(name).display().to_string();
    let side = DRAWN_SIDE.to_string();
    let words = [&path("cover.spv"), "cover", &path("paint.spv"), "paint", &side, "-", "{output}", "attribute"];
    let drawn = case_device_run(&directory, "draw", &words.map(str::to_owned));
    assert_eq!(drawn.len(), on_cpu.len(), "a byte for each channel");
    for (index, (byte, channel)) in drawn.into_iter().zip(on_cpu).enumerate() {
        // The target rounds a channel to one of 256 steps, so one step either way is what interpolation may cost.
        let expected = f32::from_bits(channel) * 255.0;
        let distance = (f32::from(byte) - expected).abs();
        assert!(distance <= 1.0, "channel {index}: the device draws {byte}, the CPU run gives {expected}");
    }
}

/// The word `run.c` takes for the stage of a module's one entry, by its execution model.
fn stage_of(module: &SpirvModule) -> &'static str {
    match module.operands(OP_ENTRY_POINT).next().map(|operands| operands[0]) {
        Some(0) => "vertex",
        Some(4) => "fragment",
        Some(5) => "compute",
        model => panic!("no stage of SDL's: {model:?}"),
    }
}

/// SDL takes each shader of `examples/` with the counts `gpu.shader_info` gives, `requires gpu.int64` left out as R-406
/// leaves it.
#[test]
fn r406_sdl_creates_every_example_shader_from_its_spirv_and_its_info() {
    let mut created = 0;
    for (index, path) in sources_under(Path::new(EXAMPLES_DIRECTORY)).iter().enumerate() {
        let source = String::from_utf8(file_read(path)).expect("an example is UTF-8");
        let mut entries = shader_entries(&source);
        entries.retain(|(_, int64)| !int64);
        if entries.is_empty() {
            continue;
        }
        let mut writes = String::new();
        for (number, (entry, _)) in entries.iter().enumerate() {
            writes.push_str(&translations_write("shader_gpu", entry, entry));
            writes.push_str(&format!(
                "    let info_{number} := shader_gpu.shader_info({entry});
    shader_io.println(f\"info {{info_{number}.sampler_count}} {{info_{number}.storage_texture_count}} \
{{info_{number}.storage_buffer_count}} {{info_{number}.uniform_buffer_count}} \
{{info_{number}.readwrite_storage_texture_count}} {{info_{number}.readwrite_storage_buffer_count}} \
{{info_{number}.workgroup[0]}} {{info_{number}.workgroup[1]}} {{info_{number}.workgroup[2]}}\");
"
            ));
        }
        let (scope_line, body) = source.split_once('\n').expect("an example opens with its scope line");
        let body = body.replacen("const main := fn(", "const example_main := fn(", 1);
        let imports = "const shader_file := scope \"std/file\";
const shader_gpu := scope \"std/gpu\";
const shader_io := scope \"std/io\";";
        let driver = format!("{scope_line}\n{imports}\n{body}\n{WRITERS}\nconst main := fn() {{\n{writes}}};\n");
        let (directory, output) = case_run(&format!("created_{index}"), &driver);
        let infos: Vec<&str> = output.lines().filter_map(|line| line.strip_prefix("info ")).collect();
        assert_eq!(infos.len(), entries.len(), "{}: one line for each entry: {output}", path.display());
        for ((entry, _), info) in entries.iter().zip(infos) {
            let module = directory.join(format!("{entry}.spv"));
            let stage = stage_of(&SpirvModule::parse(&file_read(&module)));
            let mut words = [stage, &module.display().to_string(), entry, "{output}"].map(str::to_owned).to_vec();
            words.extend(info.split_whitespace().map(str::to_owned));
            assert_eq!(case_device_run(&directory, "create", &words), b"1", "{entry} of {}", path.display());
            created += 1;
        }
    }
    assert!(created > 0, "examples/ holds @shader entries, overview.nl's among them");
}

/// A fragment entry over two `s32` operands: their sum, WGSL's quotient and remainder, and their doubling, run on
/// the CPU with its uniform from an argument and at compile time.
const WRAP: &str = "scope main;

const gpu := scope \"std/gpu\";
const io := scope \"std/io\";
const math := scope \"std/math\";

@gpu.layout(.std140)
const Operands := struct {
    left: s32;
    right: s32;
};

@shader(.fragment)
const wrap_fragment := fn(@gpu.uniform(0) operands: *Operands) -> @gpu.target(0) s32x4 {
    let left := operands.left;
    let right := operands.right;
    return .{ left + right, math.div_truncate(left, right), math.rem_truncate(left, right), left * 2 };
};

const OVERFLOW: Operands = .{ left = s32.maximum, right = 1 };
const AT_COMPILE_TIME := wrap_fragment(&OVERFLOW);

const lanes_print := fn(lanes: s32x4) {
    io.println(f\"{lanes.x} {lanes.y} {lanes.z} {lanes.w}\");
};

const main := fn() {
    let overflow: Operands = .{ left = s32.maximum, right = 1 };
    let by_zero: Operands = .{ left = 7, right = 0 };
    let minimum: Operands = .{ left = s32.minimum, right = -1 };
    lanes_print(wrap_fragment(&overflow));
    lanes_print(wrap_fragment(&by_zero));
    lanes_print(wrap_fragment(&minimum));
    lanes_print(AT_COMPILE_TIME);
};
";

#[test]
fn r095_shader_arithmetic_wraps_and_divides_as_wgsl_on_the_cpu_and_at_compile_time() {
    let (_, output) = case_run("wrap", WRAP);
    assert_eq!(
        output, "-2147483648 2147483647 0 -2\n7 7 0 14\n2147483647 -2147483648 0 0\n-2147483648 2147483647 0 -2\n",
        "the sum and the doubling wrap, a division by zero or of the minimum by -1 gives the left operand and remainder 0"
    );
}

/// Three `@gpu.layout` structs whose offsets and sizes `meta.type_info` gives on the CPU, R-225, each field stored and
/// read back, the scalar in a three-lane field's tail stored before it and after it, and the one without padding,
/// `Weights430`, Plain by R-331, also viewed as its bytes.
const LAYOUT: &str = "scope main;

const gpu := scope \"std/gpu\";
const io := scope \"std/io\";
const meta := scope \"std/meta\";

@gpu.layout(.std140)
const Light := struct {
    direction: f32x3;
    intensity: f32;
    color: f32x3;
};

@gpu.layout(.std140)
const Weights140 := struct {
    weights: f32x4[2];
    bias: f32;
};

@gpu.layout(.std430)
const Weights430 := struct {
    weights: f32[2];
    bias: f32;
};

const Direction := distinct f32x3;

@gpu.layout(.std140)
const Named := struct {
    direction: Direction;
    intensity: f32;
};

const NAMED := meta.type_info(Named);
const LIGHT := meta.type_info(Light);
const WIDE := meta.type_info(Weights140);
const TIGHT := meta.type_info(Weights430);

const main := fn() {
    io.println(f\"{LIGHT.size} {LIGHT.fields[0].offset} {LIGHT.fields[1].offset} {LIGHT.fields[2].offset}\");
    io.println(f\"{WIDE.size} {WIDE.fields[0].offset} {WIDE.fields[1].offset}\");
    let mut light: Light = .{ direction = .{ 1, 2, 3 }, intensity = 4, color = .{ 5, 6, 7 } };
    light.direction = .{ 8, 9, 10 };
    io.println(f\"{light.direction.x} {light.direction.z} {light.intensity} {light.color.x} {light.color.z}\");
    light.intensity = 11;
    io.println(f\"{light.direction.z} {light.intensity} {light.color.x}\");
    let mut wide: Weights140 = .{ weights = .{ .{ 1, 2, 3, 4 }, .{ 5, 6, 7, 8 } }, bias = 9 };
    wide.weights[1] = .{ 10, 11, 12, 13 };
    io.println(f\"{wide.weights[0].x} {wide.weights[0].w} {wide.weights[1].x} {wide.weights[1].w} {wide.bias}\");
    let tight: Weights430 = .{ weights = .{ 0, 0 }, bias = 1.0 };
    let tight_bytes := meta.bytes(&tight);
    io.println(f\"{TIGHT.size} {TIGHT.fields[0].offset} {TIGHT.fields[1].offset} {tight_bytes.count} {tight_bytes[11]}\");
    io.println(f\"{NAMED.size} {NAMED.fields[0].offset} {NAMED.fields[1].offset}\");
};
";

#[test]
fn r092_gpu_layout_gives_std140_and_std430_offsets_on_the_cpu() {
    let (_, output) = case_run("layout", LAYOUT);
    assert_eq!(
        output,
        "32 0 12 16\n48 0 32\n8.0 10.0 4.0 5.0 7.0\n10.0 11.0 5.0\n1.0 4.0 10.0 13.0 9.0\n12 0 8 12 63\n16 0 12\n",
        "intensity packs into direction's tail at 12 and color starts at 16, the std140 struct rounded to 16; f32x4[2] \
         steps by 16, so bias sits at 32 in 48 bytes; a store to direction leaves intensity and one to intensity \
         leaves both its neighbours; std430 strides f32[2] by 4, bias at 8 in 12 padless bytes whose last is 1.0's \
         high byte; a distinct type is laid out as the type it names"
    );
}

/// Checks `source`, which is refused, and returns its errors.
fn check_errors(name: &str, source: &str) -> Vec<serde_json::Value> {
    let (platform, console) = platform_real_captured();
    let path = case_directory(&platform, name).join("main.nl");
    platform.files.write(&path, source.as_bytes()).expect("the case's source is written");
    let arguments = ["check".to_owned(), path.display().to_string(), "-format".to_owned(), "json".to_owned()];
    assert_eq!(cli::run(&arguments, &platform), 1, "{name} is refused");
    let output = String::from_utf8(console.output()).expect("json lines are UTF-8");
    let events: Vec<serde_json::Value> =
        output.lines().map(|line| serde_json::from_str(line).expect("every line is one JSON event")).collect();
    session_errors(&events).into_iter().cloned().collect()
}

/// A field whose elements std140 puts further apart than the CPU does is refused at the field, the diagnostic naming
/// elements that stand 16 bytes apart on both, R-092.
#[test]
fn r092_an_array_std140_would_spread_is_an_error_at_the_field() {
    for field in ["f32[2]", "u32[4]", "f32x2[2]", "f32x2x2", "Pair"] {
        let source = format!(
            "scope main;\n\nconst gpu := scope \"std/gpu\";\n\n@gpu.layout(.std140)\npub const Weights := struct {{\n    \
             weights: {field};\n    bias: f32;\n}};\n\npub const Pair := distinct f32[2];\n\npub const bias := fn(weights: Weights) -> f32 {{\n    \
             return weights.bias;\n}};\n\nconst main := fn() {{}};\n"
        );
        let errors = check_errors("layout_spread", &source);
        assert_eq!(errors.len(), 1, "{field}: one diagnostic: {errors:?}");
        assert_eq!(errors[0]["spans"][0]["line"].as_u64(), Some(7), "{field}: at the field: {errors:?}");
        assert!(errors[0].to_string().contains("f32x4"), "{field}: names elements that work: {errors:?}");
    }
}

/// `&` of a three-lane field with a scalar in its tail is an error at the operator, since a store through the pointer
/// would write over the scalar, R-092; the field without one behind it has an address.
#[test]
fn r092_a_packed_three_lane_field_has_no_address() {
    let source = "scope main;

const gpu := scope \"std/gpu\";

@gpu.layout(.std140)
pub const Light := struct {
    direction: f32x3;
    intensity: f32;
    color: f32x3;
};

pub const place := fn(light: *mut Light) -> *mut f32x3 {
    _ = &mut light.color;
    return &mut light.direction;
};

const main := fn() {};
";
    let errors = check_errors("layout_address", source);
    assert_eq!(errors.len(), 1, "one diagnostic: {errors:?}");
    assert_eq!(errors[0]["spans"][0]["line"].as_u64(), Some(14), "at the operator: {errors:?}");
    assert_eq!(errors[0]["spans"][0]["column"].as_u64(), Some(12), "at the operator: {errors:?}");
}

/// A vertex and a fragment entry joined by `gpu.pipeline`, the fragment's SPIR-V and WGSL embedded as
/// constants, and `shader_print` printing their counts and a fingerprint of the SPIR-V's bytes: `{fragment_input}`
/// is the type of the fragment input's `color` and `{fragment_body}` the fragment's body, `{main}` the `main` and
/// `{hot_import}` the `std/hot` import its safe point needs, empty for a `main` without one, since an unused import is
/// an error, R-124.
const HOT_SHADER: &str = "scope main;

const gpu := scope \"std/gpu\";
{hot_import}const io := scope \"std/io\";

const FRAMES_PER_LINE: u64 = 1_048_576;

@gpu.layout(.std140)
const Camera := struct {
    view_projection: f32x4x4;
};

const Vertex := struct {
    position: f32x3;
    color: f32x3;
};

const VertexOut := struct {
    @gpu.position position: f32x4;
    color: f32x3;
};

const FragmentIn := struct {
    @gpu.position position: f32x4;
    color: {fragment_input};
};

@shader(.vertex)
const mesh_vertex := fn(vertex: Vertex, @gpu.uniform(0) camera: *Camera) -> VertexOut {
    let position: f32x4 = .{ vertex.position, 1 };
    return .{ position = camera.view_projection * position, color = vertex.color };
};

@shader(.fragment)
const mesh_fragment := fn(input: FragmentIn) -> @gpu.target(0) f32x4 {
{fragment_body}
};

const MESH_PIPELINE := gpu.pipeline(.{ vertex = mesh_vertex, fragment = mesh_fragment });
const FRAGMENT_SPIRV := gpu.spirv(mesh_fragment);
const FRAGMENT_WGSL := gpu.wgsl(mesh_fragment);

/// Each byte weighted by its position, so a module of the same size but other bytes gives another value.
const fingerprint := fn(bytes: Slice(*u8)) -> u64 {
    let mut total: u64 = 0;
    for index in 0..bytes.count {
        total += (index + 1) * bytes[index];
    }
    return total;
};

const shader_print := fn(frames: u64) {
    io.println(f\"shader {FRAGMENT_SPIRV.count} {fingerprint(FRAGMENT_SPIRV)} {FRAGMENT_WGSL.count} \
frame {frames}\");
};

{main}";

const HOT_BODY_FIRST: &str = "    return .{ input.color, 1 };";
const HOT_BODY_SECOND: &str = "    return .{ input.color.z, input.color.y, input.color.x, 0.25 };";
const HOT_MAIN_WATCHED: &str = "const main := fn() {
    let mut frames: u64 = 0;
    while true limit none {
        frames += 1;
        if frames % FRAMES_PER_LINE == 0 {
            shader_print(frames);
        }
        hot.safe_point();
    }
};
";
const HOT_MAIN_ONCE: &str = "const main := fn() {
    shader_print(0);
};
";

fn hot_shader(fragment_input: &str, fragment_body: &str, main: &str) -> String {
    let hot_import = if main.contains("hot.safe_point()") { "const hot := scope \"std/hot\";\n" } else { "" };
    HOT_SHADER
        .replace("{hot_import}", hot_import)
        .replace("{fragment_input}", fragment_input)
        .replace("{fragment_body}", fragment_body)
        .replace("{main}", main)
}

/// A `shader_print` line without its frame count and anything a rejected revision appends: the shader's counts and
/// fingerprint.
fn shader_part(line: &str) -> String {
    line.split(" frame ").next().expect("a shader line holds its frame count").to_owned()
}

/// What a fresh `nya run` of the program with `fragment_body` prints for its shader, the values a patch must hand on.
fn shader_fresh(name: &str, fragment_body: &str) -> String {
    let (_, output) = case_run(name, &hot_shader("f32x3", fragment_body, HOT_MAIN_ONCE));
    shader_part(output.trim_end())
}

/// `nya watch` over a program, `NYA_BIN` started beside the test, its JSON events read as they come and the program's
/// standard output joined.
struct WatchSession {
    child: Box<dyn Child>,
    /// What the session wrote past its last whole line.
    unread: Vec<u8>,
    events: Vec<serde_json::Value>,
    stdout: String,
}

impl WatchSession {
    fn start(platform: &Platform, path: &Path) -> Self {
        let program = platform
            .environment
            .variable("NYA_BIN")
            .expect("NYA_BIN is unset: `cargo xtask test shaders` builds nya and sets it");
        let command = ProcessCommand {
            program: PathBuf::from(program),
            arguments: ["watch", &path.display().to_string(), "-format", "json"].map(str::to_owned).to_vec(),
            directory: None,
            environment: Vec::new(),
        };
        let child = platform.processes.spawn(&command).expect("nya watch starts");
        Self { child, unread: Vec::new(), events: Vec::new(), stdout: String::new() }
    }

    fn event_read(&mut self) {
        let line = loop {
            if let Some(end) = self.unread.iter().position(|byte| *byte == b'\n') {
                break self.unread.drain(..=end).collect::<Vec<u8>>();
            }
            let mut buffer = [0; 4096];
            let count = self.child.read(&mut buffer).expect("nya watch writes");
            assert!(count > 0, "nya watch keeps running");
            self.unread.extend_from_slice(&buffer[..count]);
        };
        let event: serde_json::Value = serde_json::from_slice(&line).expect("every line is one JSON event");
        if event["event"] == "output" && event["stream"] == "stdout" {
            self.stdout.push_str(event["text"].as_str().expect("an output event has text"));
        }
        self.events.push(event);
    }

    /// The first whole line of the program's output from byte `from` on that starts with `prefix`, and the byte after
    /// it.
    fn line_from(&mut self, from: usize, prefix: &str) -> (String, usize) {
        loop {
            let mut offset = from;
            for line in self.stdout[from..].split_inclusive('\n') {
                offset += line.len();
                if line.ends_with('\n') && line.starts_with(prefix) {
                    return (line.trim_end().to_owned(), offset);
                }
            }
            self.event_read();
        }
    }

    /// The first `watch` event of `kind`, R-018, from index `from` on, the index after it and the output's length when
    /// it came, so a line from that byte on was printed after it.
    fn watch_event_from(&mut self, from: usize, kind: &str) -> (serde_json::Value, usize, usize) {
        let mut index = from;
        loop {
            while index < self.events.len() {
                index += 1;
                let event = &self.events[index - 1];
                if event["event"] == "watch" && event["kind"] == kind {
                    let offset = self.events[..index]
                        .iter()
                        .filter(|event| event["event"] == "output" && event["stream"] == "stdout")
                        .filter_map(|event| event["text"].as_str())
                        .map(str::len)
                        .sum();
                    return (event.clone(), index, offset);
                }
            }
            self.event_read();
        }
    }

    fn end(mut self) {
        self.child.kill().expect("nya watch ends");
    }
}

/// Starts `nya watch` over the program with `HOT_BODY_FIRST` and waits for its first shader line: the platform, the
/// source's path, the session and the shader part of that line.
fn hot_running(name: &str) -> (Platform, PathBuf, WatchSession, String) {
    let platform = Platform::real();
    let path = case_directory(&platform, name).join("main.nl");
    let source = hot_shader("f32x3", HOT_BODY_FIRST, HOT_MAIN_WATCHED);
    platform.files.write(&path, source.as_bytes()).expect("the watched source is written");
    let mut session = WatchSession::start(&platform, &path);
    let (line, _) = session.line_from(0, "shader ");
    (platform, path, session, shader_part(&line))
}

#[test]
fn r097_changed_shader_hands_the_program_its_new_spirv_and_translations() {
    let first_fresh = shader_fresh("hot_first_fresh", HOT_BODY_FIRST);
    let second_fresh = shader_fresh("hot_second_fresh", HOT_BODY_SECOND);
    assert_ne!(first_fresh, second_fresh, "the edit changes the fragment's module");
    let (platform, path, mut session, first) = hot_running("hot_changed");
    assert_eq!(first, first_fresh, "the watched program starts with the module a fresh build gives");
    let events_before = session.events.len();
    let source = hot_shader("f32x3", HOT_BODY_SECOND, HOT_MAIN_WATCHED);
    platform.files.write(&path, source.as_bytes()).expect("the edit is saved");
    let (applied, _, offset) = session.watch_event_from(events_before, "applied");
    let (line, _) = session.line_from(offset, "shader ");
    session.end();
    assert_eq!(
        shader_part(&line),
        second_fresh,
        "after {applied} the program holds the new SPIR-V and WGSL, as a fresh build of the edit gives them"
    );
}

#[test]
fn r097_pipeline_failing_validation_keeps_the_old_one_and_prints_the_diagnostic() {
    let (platform, path, mut session, first) = hot_running("hot_rejected");
    let events_before = session.events.len();
    let source = hot_shader("f32x4", HOT_BODY_SECOND, HOT_MAIN_WATCHED);
    let pipeline_line = source
        .lines()
        .position(|line| line.starts_with("const MESH_PIPELINE"))
        .expect("the program holds its pipeline") as u64
        + 1;
    platform.files.write(&path, source.as_bytes()).expect("the edit is saved");
    let (rejected, _, offset) = session.watch_event_from(events_before, "rejected");
    let (line, offset) = session.line_from(offset, "shader ");
    let (later, _) = session.line_from(offset, "shader ");
    let events = std::mem::take(&mut session.events);
    session.end();
    let errors = session_errors(&events[events_before..]);
    assert_eq!(errors.len(), 1, "the failed pipeline is one diagnostic, printed: {errors:?}");
    assert_eq!(errors[0]["spans"][0]["line"].as_u64(), Some(pipeline_line), "at the pipeline: {errors:?}");
    let text = format!("{} {}", errors[0]["message"].as_str().unwrap_or_default(), errors[0]["notes"]);
    assert!(text.contains("color"), "the diagnostic names the field the stages disagree on: {text}");
    assert_eq!(
        (shader_part(&line), shader_part(&later)),
        (first.clone(), first),
        "after {rejected} the old pipeline's shaders keep running"
    );
    assert!(
        !events[events_before..].iter().any(|event| event["event"] == "watch" && event["kind"] == "applied"),
        "the failed edit patches nothing"
    );
}

/// The error diagnostics among `events`.
fn session_errors(events: &[serde_json::Value]) -> Vec<&serde_json::Value> {
    events.iter().filter(|event| event["event"] == "diagnostic" && event["severity"] == "error").collect()
}
