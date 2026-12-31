//! `crates/backend/src/lower/shader.rs`: entries written in nya, lowered to a `Shader` and compiled. The image
//! program's vertex entry draws the picture on a device as the one built by hand does, and every form of control flow
//! gives a module each reader takes, R-090, R-094.

use std::path::{Path, PathBuf};

use backend::codegen_spirv::{self, Binding, Mark, RegionKind, Shader, Stage, shader_generate};
use backend::ir::SymbolKind;
use backend::lower::{function_hash, program_lower, shader_lower, spirv_compile};
use frontend::database::{Instance, SourceText};
use frontend::loader::{self, Layout, Library};
use fuzz::checkout::std_write;
use fuzz::generate_shader::image_fragment;
use harness::jobs::SimulatedExecutor;
use harness::sim::{Faults, Platform, Seed};

use crate::codegen_spirv::body::{picture_assert_drawn, readers_take};

const ROOT_PATH: &str = "/project/main.nl";

/// A program over the checkout's `std/` and its binding of SDL.
pub fn program_load(source: &str) -> loader::Loaded {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    std_write(platform.files.as_ref(), Path::new("/toolchain/std"));
    let binding = Platform::real().files.read(Path::new("lib/bindings/sdl.ni")).expect("the binding reads");
    platform.files.write(Path::new("/toolchain/bindings/sdl.ni"), &binding).expect("the simulated file system writes");
    platform.files.write(Path::new(ROOT_PATH), source.as_bytes()).expect("the simulated file system writes");
    let layout = Layout { library: Library::of_scopes("/toolchain", &["std"]), project: PathBuf::from("/project") };
    let mut loaded =
        loader::load(&platform, &SimulatedExecutor::new(Seed(0)), layout, Path::new(ROOT_PATH), spirv_compile);
    loaded.database.code_hasher_install(function_hash);
    loaded
}

/// The shader of the root file's declaration `name`, `None` when it is no entry or has errors.
pub fn declaration_lower(program: &loader::Loaded, name: &str) -> Option<Shader> {
    let database = &program.database;
    let mut files = database.files().iter().copied();
    let root = files.find(|&file| database.path(file) == Path::new(ROOT_PATH)).expect("the program has its root file");
    let mut declarations = database.declarations(root).into_iter();
    let named = declarations.find(|&declaration| database.declaration_key(declaration).name == name);
    let named = named.unwrap_or_else(|| panic!("the program declares `{name}`"));
    let input = database.shader_input(named)?;
    let places = database.shader_places(&input);
    Some(shader_lower(input, Some(&places)))
}

/// The entry `name` of a program that checks.
fn entry_lower(source: &str, name: &str) -> Shader {
    let program = program_load(source);
    let database = &program.database;
    for &file in database.files() {
        let diagnostics = database.file_check_diagnostics(file);
        assert!(diagnostics.is_empty(), "{}: {diagnostics:?}", database.path(file).display());
    }
    declaration_lower(&program, name).unwrap_or_else(|| panic!("`{name}` is an entry"))
}

const IMAGE_VERTEX: &str = "scope main;

const gpu := scope \"std/gpu\";

const Corner := struct {
    position: f32x2;
};

const Varying := struct {
    @gpu.position position: f32x4;
    uv: f32x2;
};

@shader(.vertex)
const picture_vertex := fn(corner: Corner) -> Varying {
    let x := corner.position.x;
    let y := corner.position.y;
    return .{ position = .{ x, y, 0, 1 }, uv = .{ 0.5 + 0.5 * x, 0.5 - 0.5 * y } };
};
";

#[test]
fn the_image_vertex_entry_in_nya_draws_the_picture_on_a_device() {
    let vertex = entry_lower(IMAGE_VERTEX, "picture_vertex");
    assert_eq!((vertex.name.as_str(), vertex.stage), ("picture_vertex", Stage::Vertex));
    assert_eq!(vertex.parameters[0].binding, Binding::Input(vec![Mark::Location]));
    assert_eq!(vertex.result, [Mark::Position, Mark::Location]);
    let wgsl = readers_take("nya_image_vertex", &vertex).unwrap_or_else(|error| panic!("{error}"));
    for name in ["Corner", "Varying", "uv"] {
        assert!(wgsl.contains(name), "the shader keeps the name `{name}`, R-094:\n{wgsl}");
    }
    picture_assert_drawn("nya_image", &vertex, &image_fragment());
}

/// One vertex entry whose helper is `body`, from a `u32` to a `u32`.
fn helper_program(body: &str) -> String {
    format!(
        "scope main;

const gpu := scope \"std/gpu\";

const mixed := fn(value: u32) -> u32 {{
{body}}};

@shader(.vertex)
const entry := fn(@gpu.vertex_index vertex: u32) -> @gpu.position f32x4 {{
    let placed := mixed(vertex);
    return if placed > 3 {{ .{{ 0, 0, 0, 1 }} }} else {{ .{{ 1, 0, 0, 1 }} }};
}};
"
    )
}

/// A helper's body and the kinds of region it has.
struct Form {
    name: &'static str,
    body: &'static str,
    regions: &'static [RegionKind],
}

const FORMS: &[Form] = &[
    Form {
        name: "early_return",
        body: "    if value > 9 {
        return 1;
    }
    return value + 2;
",
        regions: &[RegionKind::If],
    },
    Form {
        name: "loop_left_early",
        body: "    let mut left := value;
    let mut sum: u32 = 0;
    loop limit iterations 100 {
        if left == 0 {
            break;
        }
        left -= 1;
        if left % 3 == 0 {
            continue;
        }
        if sum > 40 {
            return sum;
        }
        sum += left;
    }
    return sum;
",
        regions: &[RegionKind::Loop, RegionKind::If],
    },
    Form {
        name: "labelled_block",
        body: "    let found: u32 = block:outer {
        loop {
            if value > 7 {
                break outer 5;
            }
            break;
        }
        value * 2
    };
    return found;
",
        regions: &[RegionKind::Block, RegionKind::Loop, RegionKind::If],
    },
    Form {
        name: "guarded_switch",
        body: "    return switch value {
        case 0, 1: { 4 };
        case 2 if value + 1 > 7: { 5 };
        case _ if value > 60: { 6 };
        case _: { value };
    };
",
        regions: &[RegionKind::Block, RegionKind::Switch, RegionKind::If],
    },
    Form {
        name: "tuple_switch",
        body: "    return switch (value % 3, value > 4) {
        case (0, true), (1, false): { 4 };
        case (2, _): { 5 };
        case (_, true): { 6 };
        case (_, false): { value };
    };
",
        regions: &[RegionKind::Block, RegionKind::Switch, RegionKind::If],
    },
    Form {
        name: "arm_shared_by_binding_patterns",
        body: "    return switch (value % 3, value % 5) {
        case (0, other), (other, 0) if other > 1: { other };
        case (1, 1), (2, 2): { 9 };
        case (left, right): { left + right };
    };
",
        regions: &[RegionKind::Block, RegionKind::Switch, RegionKind::If],
    },
    Form {
        name: "payload_switch",
        body: "    let mut found: ?u32 = .none;
    if value > 4 {
        found = .some(value);
    }
    return switch found {
        case .some(7): { 1 };
        case .some(other): { other };
        case .none: { 2 };
    };
",
        regions: &[RegionKind::Switch, RegionKind::If],
    },
    Form {
        name: "deferred",
        body: "    let mut count := value;
    {
        defer count += 1;
        if count > 4 {
            return count;
        }
        count *= 2;
    }
    return count;
",
        regions: &[RegionKind::If],
    },
];

#[test]
fn every_form_of_control_flow_gives_a_module_the_readers_take() {
    for form in FORMS {
        let shader = entry_lower(&helper_program(form.body), "entry");
        assert_eq!(shader.parameters[0].binding, Binding::VertexIndex);
        assert_eq!(shader.result, [Mark::Position]);
        let kinds: Vec<RegionKind> = shader.regions.iter().flatten().map(|region| region.kind).collect();
        for kind in form.regions {
            assert!(kinds.contains(kind), "{} has a {kind:?}: {:?}", form.name, shader.regions);
        }
        readers_take(form.name, &shader).unwrap_or_else(|error| panic!("{error}\n{:?}", shader.regions));
    }
}

/// The input of a shader's functions is built without symbols, which no later step would miss: each has its own, R-025.
#[test]
fn each_function_of_a_shader_has_its_symbol() {
    let shader = entry_lower(&helper_program("    return value;\n"), "entry");
    let count = shader.module.functions.len() as u32;
    let names: Vec<String> =
        (0..count).map(|index| String::from_utf8_lossy(shader.module.function_name(index)).into_owned()).collect();
    assert_eq!(names, ["main.entry(u32) -> f32x4", "main.mixed(u32) -> u32"]);
}

/// A zero past what the lowering writes as a constant for the host, a lane by a literal and by a variable index, a
/// matrix's column by a constant of a declared type, a function passed to a `$` parameter, whose call is direct, R-053,
/// and an array of copies of a declared default: none counts by a `u64`, which no shader holds, R-091.
#[test]
fn a_large_zero_indexed_lanes_and_a_filled_array_give_a_module_the_readers_take() {
    let head = "const gpu := scope \"std/gpu\";";
    let types = "const meta := scope \"std/meta\";

const Bones := struct { root: f32x4x4; hip: f32x4x4; knee: f32x4x4; foot: f32x4x4; toe: f32x4x4; };
const Cell := struct { weight: u32 = 7; };
const COLUMN: u32 = 1;
const COLUMN_SIGNED: s32 = 1;
const applied := fn($step: fn(n: u32) -> u32, value: u32) -> u32 { return step(value); };";
    let column_read = |index: &str| {
        format!(
            "    let square: f32x2x2 = .{{ 1, 2, 3, 4 }};\n    return if square[{index}].x > 1 {{ value }} else {{ 1 }};\n"
        )
    };
    let (column, column_signed) = (column_read("COLUMN"), column_read("COLUMN_SIGNED"));
    for (name, body) in [
        ("large_zero", "    let bones := meta.zero(Bones);\n    return if bones.toe[0].x > 0 { value } else { 1 };\n"),
        ("indexed_lanes", "    let lanes: u32x4 = .{ value, 1, 2, 3 };\n    return lanes[0] + lanes[value % 4];\n"),
        ("column_by_a_u32_constant", &column),
        ("column_by_an_s32_constant", &column_signed),
        ("function_known_at_compile_time", "    return applied(fn(n: u32) -> u32 { return n + 1; }, value);\n"),
        ("filled_array", "    let mut cells := meta.default(Cell[3]);\n    return value;\n"),
    ] {
        let program = helper_program(body).replacen(head, &format!("{head}\n{types}"), 1);
        let shader = entry_lower(&program, "entry");
        readers_take(name, &shader).unwrap_or_else(|error| panic!("{name}: {error}"));
    }
}

/// R-330: an option over a niche is its payload alone, so what tells `none` is read where it was written. Two members at
/// one offset, a niche beside the payload that holds it, are two places in a shader, and `spirv-val` takes them.
#[test]
fn an_option_over_a_niche_is_one_member_in_a_shader() {
    let head = "const gpu := scope \"std/gpu\";";
    let types = "@niche(9) const Slot := distinct u32;
@niche(9) const Key := struct { index: u32; };
const slot_find := fn(value: u32) -> ?Slot { if value > 2 { return .none; } return Slot.(value); };
const key_find := fn(value: u32) -> ?Key { if value > 2 { return .none; } return Key.{ index = value }; };
const letter_find := fn(value: u32) -> ?char { if value > 2 { return .none; } return 'a'; };";
    for (name, body) in [
        ("niche_of_a_distinct", "return switch slot_find(value) { case .some(found): u32.(found); case .none: 7; };\n"),
        ("niche_of_a_struct", "return switch key_find(value) { case .some(found): found.index; case .none: 7; };\n"),
        ("niche_of_a_char", "return switch letter_find(value) { case .some(_): 1; case .none: 7; };\n"),
    ] {
        let program = helper_program(body).replacen(head, &format!("{head}\n{types}"), 1);
        let shader = entry_lower(&program, "entry");
        let code = shader_generate(&shader, codegen_spirv::Form::Combined);
        let code = code.unwrap_or_else(|error| panic!("{name}: {error}"));
        let structs: Vec<&str> = code.text.lines().filter(|line| line.contains("OpTypeStruct")).collect();
        let member_count =
            |line: &str| line.split("OpTypeStruct").nth(1).map_or(0, |ids| ids.split_whitespace().count());
        assert!(!structs.is_empty(), "{name} holds the option in a struct:\n{}", code.text);
        assert!(structs.iter().all(|line| member_count(line) == 1), "{name}: {structs:?}");
        readers_take(name, &shader).unwrap_or_else(|error| panic!("{name}: {error}"));
    }
}

/// What the lowering is not given: an entry whose marks have an error, one that reaches what no shader may, R-091, and
/// a function that is no entry.
#[test]
fn an_entry_with_an_error_gives_no_shader() {
    let programs = [
        "@shader(.vertex)
const entry := fn(@gpu.uniform(0) camera: Camera) -> @gpu.position f32x4 {
    return camera.offset;
};",
        "@shader(.vertex)
const entry := fn(@gpu.uniform(0) camera: *Camera, @gpu.uniform(0) other: *Camera) -> @gpu.position f32x4 {
    return camera.offset;
};",
        "const again := fn(value: u32) -> u32 { return again(value); };

@shader(.vertex)
const entry := fn(@gpu.vertex_index vertex: u32) -> @gpu.position f32x4 {
    return if again(vertex) > 0 { .{ 0, 0, 0, 1 } } else { .{ 1, 0, 0, 1 } };
};",
        "const entry := fn(camera: Camera) -> f32x4 {
    return camera.offset;
};",
    ];
    for program in programs {
        let head = "scope main;\n\nconst gpu := scope \"std/gpu\";\n\nconst Camera := struct { offset: f32x4; };\n\n";
        let loaded = program_load(&format!("{head}{program}\n"));
        assert!(declaration_lower(&loaded, "entry").is_none(), "{program}");
    }
}

/// The bytes of the program's constant `MODULE`, a `Slice(*u8)`.
fn module_constant(program: &loader::Loaded) -> Vec<u8> {
    let database = &program.database;
    let file = database.file(Path::new(ROOT_PATH)).expect("the program has its root file");
    assert_eq!(database.file_check_diagnostics(file), []);
    let mut declarations = database.declarations(file).into_iter();
    let module = declarations.find(|&declaration| database.declaration_key(declaration).name == "MODULE");
    let evaluation = database.constant_value(Instance::of(database, module.expect("the program declares it")));
    let value = evaluation.outcome.as_ref().expect("the constant has a value");
    let [pointer] = value.objects()[0].pointers.as_slice() else { panic!("a slice holds one pointer") };
    value.objects()[pointer.object as usize].bytes.clone()
}

/// R-093: the constant follows an edit of the entry and of what it calls, in the database that held the old one.
/// A line above them changes nothing, R-381, whatever the mode: every one compiles by `spirv_compile`.
#[test]
fn an_edited_entry_changes_the_constant_of_its_spirv() {
    let written = format!("{}\nconst MODULE := gpu.spirv(entry);\n", helper_program("    return value + 2;\n"));
    let mut program = program_load(&written);
    let before = module_constant(&program);
    let mut edit = |text: String| {
        program.database.apply_edit(&[PathBuf::from(ROOT_PATH)], vec![SourceText::read(text.into_bytes())]);
        module_constant(&program)
    };
    let helper_edited = edit(written.replace("value + 2", "value * 5"));
    assert_ne!(helper_edited, before);
    assert_ne!(edit(written.replace("placed > 3", "placed < 3")), before);
    assert_eq!(edit(written.replace("const mixed", "// a line above\n\nconst mixed")), before);
    assert_eq!(edit(written), before);
}

/// Vulkan reads a module as words, so its bytes stand at a multiple of four, held by a constant or by a function.
#[test]
fn a_module_stands_at_a_multiple_of_four() {
    let source = format!(
        "{}\nconst MODULE := gpu.spirv(entry);\n\nconst main := fn() {{\n    let held := MODULE;\n    \
         let own := gpu.spirv(entry);\n}};\n",
        helper_program("    return value + 2;\n")
    );
    let program = program_load(&source);
    let bytes = module_constant(&program);
    let modules = program_lower(&program, Path::new(ROOT_PATH), |path| path.to_string_lossy().into_owned());
    let mut blocks_count = 0;
    for module in &modules {
        for index in 0..u32::try_from(module.symbols.entries.len()).expect("few symbols") {
            let Some(data) = module.symbols.data(backend::ir::SymbolIndex(index)) else { continue };
            if data.bytes == bytes {
                assert!(data.align >= 4, "aligned to {}", data.align);
                blocks_count += 1;
            }
        }
        let is_text = |bytes: &[u8]| bytes.starts_with(&[3, 2, 35, 7]);
        let mut texts = module.symbols.entries.iter().filter(|symbol| symbol.kind == SymbolKind::Text);
        assert!(!texts.any(|&symbol| is_text(module.symbols.symbol_bytes(symbol))), "a module is no text");
    }
    assert_eq!(blocks_count, 1, "the constant and the function share one block");
}

/// A module that names lines names a file by its path from the project, R-094, so the bytes hold no directory of the
/// machine. The one `gpu.spirv` gives names none, or a line above the entry would change it, R-381.
#[test]
fn a_module_names_its_file_from_the_project_or_not_at_all() {
    let program = program_load(&helper_program("    return 9 / value;\n"));
    let database = &program.database;
    let file = database.file(Path::new(ROOT_PATH)).expect("the program has its root file");
    let mut declarations = database.declarations(file).into_iter();
    let entry = declarations.find(|&declaration| database.declaration_key(declaration).name == "entry");
    let input = database.shader_input(entry.expect("the program declares it")).expect("the entry checks");
    let places = database.shader_places(&input);
    let holds = |module: &[u8], text: &[u8]| module.windows(text.len()).any(|bytes| bytes == text);
    let with_lines = shader_lower(input.clone(), Some(&places));
    let with_lines = shader_generate(&with_lines, codegen_spirv::Form::Combined).expect("the entry compiles").bytes();
    assert!(holds(&with_lines, b"main.nl"));
    assert!(!holds(&with_lines, b"project"));
    let taken = spirv_compile(input).expect("the entry compiles");
    assert!(!holds(&taken, b"main.nl"));
}
