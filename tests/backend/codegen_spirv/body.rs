//! `crates/backend/src/codegen_spirv/body.rs` over shaders built as IR: the shaders of `examples/image/image.nl` read back
//! by `spirv-val` for Vulkan 1.0, naga and SPIRV-Cross, R-094, their picture and `std/gpu`'s functions on a device, what
//! each rule refuses, and the module's shape, R-090 to R-096, R-406. The files beside it use its readers and its device.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use backend::codegen_spirv::{
    BLOCK_NONE, Binding, Builtin, Form, Mark, Parameter, Pipeline, Region, RegionKind, Shader, ShaderCode, ShaderError,
    Stage, TRAP_BUFFER_WORDS, TexelFormat, Texture, VertexAttribute, pipeline, shader_generate,
};
use backend::ir::opcode::{Opcode, TrapKind};
use backend::ir::{Class, FunctionBuilder, Module, SymbolIndex, SymbolKind, Symbols, Type};
use harness::sim::{Platform, ProcessCommand, Random, SeededTest, seeded_run};

use fuzz::generate_shader::{
    F32, F32X2, F32X4, U32, U32X3, float, image_fragment, image_vertex, lane_read, lanes_join, naga_accepts,
    slice_element, slice_layout, texture_layout,
};

use crate::BUILD_DIRECTORY;
use crate::device::{device_run, runner_build};

/// Runs a tool of the devenv over a module; its output, or what it says is wrong with the module.
fn tool_run(platform: &Platform, program: &str, arguments: &[&str], module: &Path) -> Result<String, String> {
    let mut arguments: Vec<String> = arguments.iter().map(|argument| (*argument).to_owned()).collect();
    arguments.push(module.to_string_lossy().into_owned());
    let command =
        ProcessCommand { program: PathBuf::from(program), arguments, directory: None, environment: Vec::new() };
    let output = platform.processes.run(&command).expect("the devenv has the tool");
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    if output.code == Some(0) {
        return Ok(text(&output.stdout));
    }
    Err(format!("`{program}`: {}{}", text(&output.stdout), text(&output.stderr)))
}

/// Every reader R-094 names takes the shader: `spirv-val` for Vulkan 1.0, SPIRV-Cross back to Vulkan's GLSL, and
/// naga to WGSL from the module whose textures stand apart from their samplers. Returns the WGSL.
pub fn readers_take(name: &str, shader: &Shader) -> Result<String, String> {
    let platform = Platform::real();
    let directory = Path::new(BUILD_DIRECTORY).join("spirv");
    let mut wgsl = String::new();
    for (form, suffix) in [(Form::Combined, "sdl"), (Form::Separate, "wgsl")] {
        let code = shader_generate(shader, form).map_err(|error| error.to_string())?;
        let path = directory.join(format!("{name}.{suffix}.spv"));
        platform.files.write(&path, &code.bytes()).map_err(|error| error.to_string())?;
        let named = |error: String| format!("{name} as {suffix}, {}: {error}", path.display());
        tool_run(&platform, "spirv-val", &["--target-env", "vulkan1.0"], &path).map_err(named)?;
        if form == Form::Combined {
            tool_run(&platform, "spirv-cross", &["--vulkan-semantics"], &path).map_err(named)?;
            continue;
        }
        wgsl = naga_accepts(&code.bytes()).map_err(named)?;
    }
    Ok(wgsl)
}

#[test]
fn the_image_shaders_pass_every_reader() {
    for (name, shader) in [("image_vertex", image_vertex()), ("image_fragment", image_fragment())] {
        let wgsl = readers_take(name, &shader).unwrap_or_else(|error| panic!("{error}"));
        assert!(wgsl.contains("uv"), "the WGSL keeps nya's names, R-094:\n{wgsl}");
    }
}

/// A device may fuse and rearrange float operations, so a depth pass and a colour pass that compute one position by the
/// same expressions agree in its bits only where it is invariant.
#[test]
fn a_vertex_entrys_position_is_invariant() {
    let code = shader_generate(&image_vertex(), Form::Combined).expect("the image's vertex entry is a shader");
    let decorated = |decoration: &str| -> Vec<&str> {
        let rows = code.text.lines().map(str::trim).filter(|line| line.starts_with("OpDecorate"));
        rows.filter(|line| line.ends_with(decoration)).filter_map(|line| line.split_whitespace().nth(1)).collect()
    };
    let positions = decorated(" BuiltIn Position");
    assert_eq!(positions.len(), 1, "a vertex entry returns one position:\n{}", code.text);
    assert_eq!(decorated(" Invariant"), positions, "the position alone is invariant");

    let wgsl = readers_take("image_vertex_invariant", &image_vertex()).unwrap_or_else(|error| panic!("{error}"));
    assert!(wgsl.contains("@builtin(position) @invariant"), "{wgsl}");
}

const LIBRARY_RUNS: SeededTest = SeededTest {
    target: "backend",
    name: "codegen_spirv::body::the_librarys_functions_give_the_cpus_results_on_a_device",
    seeds_full: 8,
};
fn spirv_directory() -> PathBuf {
    Path::new(BUILD_DIRECTORY).join("spirv")
}

/// The device's runner, one program for each test.
pub(super) fn runner(platform: &Platform, name: &str) -> PathBuf {
    runner_build(platform, &spirv_directory().join(name))
}

fn shader_write(platform: &Platform, name: &str, code: &ShaderCode) -> String {
    let path = spirv_directory().join(name);
    platform.files.write(&path, &code.bytes()).expect("the module writes");
    path.to_string_lossy().into_owned()
}

/// Writes what the runner reads; the file's path.
pub(super) fn bytes_write(platform: &Platform, name: &str, bytes: &[u8]) -> String {
    let path = spirv_directory().join(name);
    platform.files.write(&path, bytes).expect("the file writes");
    path.to_string_lossy().into_owned()
}

pub(super) fn words_bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

fn floats_bytes(floats: &[f32]) -> Vec<u8> {
    floats.iter().flat_map(|float| float.to_le_bytes()).collect()
}

/// The runner's words for a read-write storage buffer of `size` bytes.
pub(super) fn written(size: usize) -> Vec<String> {
    vec!["write".to_owned(), size.to_string()]
}

/// Dispatches one group of `code`; what its written resources hold after it, the trap buffer behind the other buffers.
pub(super) fn compute_run(
    platform: &Platform,
    program: &Path,
    (name, entry): (&str, &str),
    code: &ShaderCode,
    resources: &[Vec<String>],
) -> Result<Vec<u8>, String> {
    let output = spirv_directory().join(format!("{name}.out"));
    let mut arguments = vec![
        "compute".to_owned(),
        shader_write(platform, &format!("{name}.spv"), code),
        entry.to_owned(),
        code.info.workgroup[0].to_string(),
        output.to_string_lossy().into_owned(),
    ];
    arguments.extend(resources.iter().flatten().cloned());
    if !code.sites.is_empty() {
        arguments.extend(written(4 * TRAP_BUFFER_WORDS.len()));
    }
    device_run(platform, program, arguments, &output)
}

/// The step a filter's place between two texels snaps to on the device, 2^-`subTexelPrecisionBits` of the way.
fn filter_step(platform: &Platform, program: &Path) -> f32 {
    let output = program.with_extension("limits");
    let arguments = vec!["limits".to_owned(), output.to_string_lossy().into_owned()];
    let bytes = device_run(platform, program, arguments, &output).unwrap_or_else(|error| panic!("{error}"));
    let bits = u32::from_le_bytes(bytes.try_into().expect("the limit is one word"));
    1.0 / (1u32 << bits) as f32
}

/// Draws the square; the target's bytes.
pub fn draw_run(
    platform: &Platform,
    name: &str,
    shaders: [&Shader; 2],
    (side, picture): (usize, &str),
    corners: &str,
) -> Vec<u8> {
    let program = runner(platform, &format!("run_{name}"));
    let output = spirv_directory().join(name);
    let mut arguments = vec!["draw".to_owned()];
    for (shader, stage) in shaders.into_iter().zip(["vertex", "fragment"]) {
        let code = shader_generate(shader, Form::Combined).unwrap_or_else(|error| panic!("{error}"));
        arguments.push(shader_write(platform, &format!("{name}.{stage}.spv"), &code));
        arguments.push(shader.name.clone());
    }
    let output_word = output.to_string_lossy().into_owned();
    arguments.extend([side.to_string(), picture.to_owned(), output_word, corners.to_owned()]);
    device_run(platform, &program, arguments, &output).unwrap_or_else(|error| panic!("{error}"))
}

/// The project's end goal without its window: the two shaders of `examples/image/image.nl` draw a picture into a target
/// of its size, upright and opaque, through SDL's GPU API.
#[test]
fn the_image_shaders_draw_the_picture_on_a_device() {
    picture_assert_drawn("drawn", &image_vertex(), &image_fragment());
}

/// The two shaders of the image program draw a picture upright and opaque.
pub fn picture_assert_drawn(name: &str, vertex: &Shader, fragment: &Shader) {
    const SIDE: usize = 16;
    let platform = Platform::real();
    let mut picture: Vec<u8> = Vec::with_capacity(4 * SIDE * SIDE);
    for row in 0..SIDE {
        for column in 0..SIDE {
            picture.extend([(16 * row) as u8, (16 * column) as u8, (row * column) as u8, 128]);
        }
    }
    let read = bytes_write(&platform, &format!("{name}.picture"), &picture);
    let drawn = draw_run(&platform, name, [vertex, fragment], (SIDE, &read), "attribute");
    for alpha in picture.iter_mut().skip(3).step_by(4) {
        *alpha = 255;
    }
    assert_eq!(drawn, picture);
}

// ------------------------------------------------------------------------------------------ resources and builtins

/// A shader of one function under construction: its parameters' types and bindings, and the builtins it may call.
pub(super) struct Draft {
    symbols: Symbols,
    symbol: SymbolIndex,
    builtins: Vec<(SymbolIndex, Builtin)>,
    parameters: Vec<Parameter>,
    types: Vec<Type>,
}

impl Draft {
    pub(super) fn new() -> Self {
        let mut symbols = Symbols::default();
        let symbol = symbols.add(SymbolKind::Function, b"draft.entry");
        Self { symbols, symbol, builtins: Vec::new(), parameters: Vec::new(), types: Vec::new() }
    }

    pub(super) fn parameter(mut self, name: &str, value_type: Type, binding: Binding) -> Self {
        self.parameters.push(Parameter { name: name.to_owned(), binding });
        self.types.push(value_type);
        self
    }

    fn builtin(&mut self, builtin: Builtin) -> SymbolIndex {
        if let Some((symbol, _)) = self.builtins.iter().find(|(_, known)| *known == builtin) {
            return *symbol;
        }
        let symbol = self.symbols.add(SymbolKind::Function, format!("gpu.{builtin:?}").as_bytes());
        self.builtins.push((symbol, builtin));
        symbol
    }

    /// The shader whose entry has `layouts` as its layouts 0 on and `body` as its one block.
    pub(super) fn finish(
        mut self,
        stage: Stage,
        (result_type, result): (Type, Vec<Mark>),
        layouts: impl Fn(&mut FunctionBuilder),
        body: impl FnOnce(&mut Self, &mut FunctionBuilder),
    ) -> Shader {
        let mut builder = FunctionBuilder::new(self.symbol, &self.types, result_type);
        layouts(&mut builder);
        body(&mut self, &mut builder);
        let functions = vec![builder.finish()];
        Shader {
            module: Arc::new(Module { name: "draft".to_owned(), symbols: self.symbols, functions, entry: None }),
            entry: 0,
            name: "entry".to_owned(),
            stage,
            workgroup: if stage == Stage::Compute { [4, 4, 1] } else { [0; 3] },
            parameters: self.parameters,
            result,
            names: Vec::new(),
            builtins: self.builtins,
            regions: vec![Vec::new()],
            is_wide: false,
            has_lines: true,
        }
    }
}

pub(super) const PLAIN: fn(&mut FunctionBuilder) = |_| {};
const VOLUME: Texture = Texture { class: Class::F32, lanes: 4, is_volume: true };
const COLORS: Texture = Texture { class: Class::F32, lanes: 4, is_volume: false };
const DEPTHS: Texture = Texture { class: Class::F32, lanes: 1, is_volume: false };
pub(super) const POINTER: Type = Type::class(Class::Pointer);

pub(super) fn refusal(shader: &Shader) -> String {
    match shader_generate(shader, Form::Combined) {
        Err(ShaderError::Refused { rule, .. }) => rule,
        other => panic!("the shader is refused by a rule, not {other:?}"),
    }
}

/// A vertex entry as a mesh has it: a matrix in a uniform, SDL's set for each resource, both counters.
#[test]
fn a_mesh_vertex_reads_its_uniform_matrix_and_counters() {
    let uniform = Binding::Uniform { slot: 0, value: Type::layout(1) };
    let offsets = Binding::Storage { slot: 0, element: F32X4, is_written: false };
    let shader = Draft::new()
        .parameter("position", F32X4, Binding::Input(vec![Mark::Location]))
        .parameter("camera", POINTER, uniform)
        .parameter("offsets", Type::layout(2), offsets)
        .parameter("vertex", U32, Binding::VertexIndex)
        .parameter("instance", U32, Binding::InstanceIndex)
        .finish(
            Stage::Vertex,
            (F32X4, vec![Mark::Position]),
            |builder| {
                let matrix = builder.layout_add(64, 16, &[(0, F32X4), (16, F32X4), (32, F32X4), (48, F32X4)]);
                builder.layout_add(80, 16, &[(0, matrix), (64, F32)]);
                slice_layout(builder);
            },
            |_, builder| {
                let matrix = builder.field(Type::layout(1), builder.parameter(1), 0);
                let position = builder.parameter(0);
                let counters = builder.binary(Opcode::AddWrap, U32, builder.parameter(3), builder.parameter(4));
                let mut sum = {
                    let place = slice_element(builder, Type::layout(2), F32X4, builder.parameter(2), counters);
                    builder.load(F32X4, place)
                };
                for column in 0..4 {
                    let place = builder.field(Type::layout(0), matrix, column);
                    let lanes = builder.load(F32X4, place);
                    let lane = lane_read(builder, F32X4, position, column);
                    let factor = lanes_join(builder, Class::F32, &[lane; 4]);
                    let product = builder.binary(Opcode::FloatMultiply, F32X4, lanes, factor);
                    sum = builder.binary(Opcode::FloatAdd, F32X4, sum, product);
                }
                builder.return_value(Some(sum));
            },
        );
    readers_take("mesh_vertex", &shader).unwrap_or_else(|error| panic!("{error}"));
    let code = shader_generate(&shader, Form::Combined).unwrap_or_else(|error| panic!("{error}"));
    let decorated = |line: &str| assert!(code.text.contains(line), "no `{line}` in\n{}", code.text);
    decorated("Capability Shader");
    decorated("BuiltIn VertexIndex");
    decorated("BuiltIn InstanceIndex");
    decorated("DescriptorSet 0");
    decorated("DescriptorSet 1");
    assert!(!code.text.contains("RowMajor"), "a matrix is stored by columns, R-372");
    assert_eq!((code.info.uniform_buffer_count, code.info.storage_buffer_count), (1, 1));
}

/// Every builtin of a fragment entry in one shader, its texture's two lane counts among them.
#[test]
fn a_fragment_entry_has_every_builtin() {
    let mut shader = Draft::new()
        .parameter("uv", F32X2, Binding::Input(vec![Mark::Location]))
        .parameter("colors", Type::layout(0), Binding::Sampler { slot: 0, texture: COLORS })
        .parameter("depths", Type::layout(0), Binding::Sampler { slot: 1, texture: DEPTHS })
        .parameter("volume", Type::layout(0), Binding::Sampler { slot: 2, texture: VOLUME });
    let unary = [
        Builtin::DerivativeX,
        Builtin::DerivativeY,
        Builtin::DerivativeWidth,
        Builtin::Absolute,
        Builtin::SquareRoot,
        Builtin::Sine,
        Builtin::Cosine,
        Builtin::Tangent,
        Builtin::Arcsine,
        Builtin::Arccosine,
        Builtin::Arctangent,
        Builtin::SineHyperbolic,
        Builtin::CosineHyperbolic,
        Builtin::TangentHyperbolic,
        Builtin::Exponential,
        Builtin::Exponential2,
        Builtin::Logarithm,
        Builtin::Logarithm2,
        Builtin::Floor,
        Builtin::Ceil,
        Builtin::Truncate,
        Builtin::RoundEven,
    ];
    let symbols: Vec<SymbolIndex> = unary.iter().map(|builtin| shader.builtin(*builtin)).collect();
    let shader = shader.finish(
        Stage::Fragment,
        (F32X4, vec![Mark::Target(0)]),
        |builder| {
            texture_layout(builder);
        },
        |draft, builder| {
            let [uv, colors, depths, volume] = [0, 1, 2, 3].map(|index| builder.parameter(index));
            let mut x = lane_read(builder, F32X2, uv, 0);
            for symbol in symbols {
                x = builder.call(symbol, F32, &[x]);
            }
            for two in [Builtin::Power, Builtin::Arctangent2] {
                x = builder.call(draft.builtin(two), F32, &[x, x]);
            }
            let zero = builder.integer(Class::U32, 0);
            let sampled = builder.call(draft.builtin(Builtin::Sample), F32X4, &[colors, uv]);
            // One function of the IR has one type, so the depth's builtins have names of their own.
            let depth_sample = draft.symbols.add(SymbolKind::Function, b"gpu.depth_sample");
            draft.builtins.push((depth_sample, Builtin::SampleLevel));
            let depth = builder.call(depth_sample, F32, &[depths, uv, x]);
            let four = builder.call(draft.builtin(Builtin::Gather), F32X4, &[depths, uv]);
            let size = builder.call(draft.builtin(Builtin::Size), Type::vector(Class::U32, 2), &[colors, zero]);
            let levels = builder.call(draft.builtin(Builtin::LevelCount), U32, &[colors]);
            let texel = builder.call(draft.builtin(Builtin::Load), F32X4, &[colors, size, levels]);
            let y = lane_read(builder, F32X2, uv, 1);
            let inside = lanes_join(builder, Class::F32, &[x, y, depth]);
            let volume_sample = draft.symbols.add(SymbolKind::Function, b"gpu.volume_sample");
            draft.builtins.push((volume_sample, Builtin::Sample));
            let fog = builder.call(volume_sample, F32X4, &[volume, inside]);
            let mut sum = sampled;
            for part in [four, texel, fog] {
                sum = builder.binary(Opcode::FloatAdd, F32X4, sum, part);
            }
            builder.return_value(Some(sum));
        },
    );
    readers_take("builtins", &shader).unwrap_or_else(|error| panic!("{error}"));
}

/// A compute entry writes a texture whose format its mark names, reads one without a sampler, and takes a uniform.
#[test]
fn a_compute_entry_writes_a_texture() {
    let picture = Binding::Texture { slot: 0, texture: COLORS, format: None };
    let written = Binding::Texture { slot: 0, texture: COLORS, format: Some(TexelFormat::Rgba16Float) };
    let shader = Draft::new()
        .parameter("at", U32X3, Binding::Invocation)
        .parameter("picture", Type::layout(0), picture)
        .parameter("written", POINTER, written)
        .parameter("tint", POINTER, Binding::Uniform { slot: 0, value: F32X4 })
        .finish(
            Stage::Compute,
            (Type::VOID, Vec::new()),
            |builder| {
                texture_layout(builder);
            },
            |draft, builder| {
                let [x, y] = [0, 1].map(|lane| lane_read(builder, U32X3, builder.parameter(0), lane));
                let at = lanes_join(builder, Class::U32, &[x, y]);
                let zero = builder.integer(Class::U32, 0);
                let texel = builder.call(draft.builtin(Builtin::Load), F32X4, &[builder.parameter(1), at, zero]);
                let tint = builder.load(F32X4, builder.parameter(3));
                let tinted = builder.binary(Opcode::FloatMultiply, F32X4, texel, tint);
                builder.call(draft.builtin(Builtin::Store), Type::VOID, &[builder.parameter(2), at, tinted]);
                builder.return_value(None);
            },
        );
    readers_take("texture_write", &shader).unwrap_or_else(|error| panic!("{error}"));
    let code = shader_generate(&shader, Form::Combined).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(code.info.workgroup, [4, 4, 1]);
    assert!(code.text.contains("LocalSize 4 4 1"), "{}", code.text);
}

/// A shader that breaks a rule is refused by its text, at the entry, R-091, R-092, R-406.
#[test]
fn what_no_shader_may_do_is_refused() {
    let slotted = |slots: &[u32]| {
        let mut draft = Draft::new();
        for slot in slots {
            draft = draft.parameter("light", POINTER, Binding::Uniform { slot: *slot, value: F32X4 });
        }
        let gives = (Type::VOID, Vec::new());
        draft.finish(Stage::Compute, gives, PLAIN, |_, builder| builder.return_value(None))
    };
    let has = |shader: &Shader, text: &str| {
        let rule = refusal(shader);
        assert!(rule.contains(text), "`{rule}` says nothing of `{text}`");
    };
    has(&slotted(&[1]), "leaves a gap before it");
    has(&slotted(&[0, 0]), "is taken twice");
    has(&slotted(&[0, 1, 2, 3, 4]), "one more than the 4 uniform buffers");

    let large = Draft::new().parameter("table", POINTER, Binding::Uniform { slot: 0, value: Type::layout(0) }).finish(
        Stage::Compute,
        (Type::VOID, Vec::new()),
        |builder| {
            builder.layout_add(4112, 16, &[(0, F32X4)]);
        },
        |_, builder| builder.return_value(None),
    );
    has(&large, "at most 4096");

    let single = |stage: Stage, body: &dyn Fn(&mut Draft, &mut FunctionBuilder)| {
        let gives = if stage == Stage::Vertex { (F32X4, vec![Mark::Position]) } else { (Type::VOID, Vec::new()) };
        Draft::new().finish(stage, gives, PLAIN, |draft, builder| {
            body(draft, builder);
            let result = (stage == Stage::Vertex).then(|| builder.vector(Class::F32, &[0; 4]));
            builder.return_value(result);
        })
    };
    let recursive = single(Stage::Compute, &|draft, builder| {
        builder.call(draft.symbol, Type::VOID, &[]);
    });
    has(&recursive, "calls itself");
    let wide = single(Stage::Compute, &|_, builder| {
        let one = builder.integer(Class::F64, u128::from(1f64.to_bits()));
        builder.binary(Opcode::FloatAdd, Type::class(Class::F64), one, one);
    });
    has(&wide, "gpu.int64");
    let derivative = single(Stage::Vertex, &|draft, builder| {
        let one = float(builder, 1.0);
        builder.call(draft.builtin(Builtin::DerivativeX), F32, &[one]);
    });
    has(&derivative, "only a fragment entry");
    let imported = single(Stage::Compute, &|draft, builder| {
        let exit = draft.symbols.add(SymbolKind::CFunction, b"exit");
        let exit = builder.address(exit);
        let zero = builder.integer(Class::S32, 0);
        builder.call_c(exit, Type::VOID, &[zero]);
    });
    has(&imported, "no function value");

    let written = Binding::Storage { slot: 0, element: U32, is_written: true };
    let fragment = Draft::new().parameter("cells", Type::layout(0), written).finish(
        Stage::Fragment,
        (F32X4, vec![Mark::Target(0)]),
        |builder| {
            slice_layout(builder);
        },
        |_, builder| {
            let result = builder.vector(Class::F32, &[0; 4]);
            builder.return_value(Some(result));
        },
    );
    has(&fragment, "only a compute entry");

    let reread = |format: TexelFormat, texture: Texture, names_level: bool| {
        let written = Binding::Texture { slot: 0, texture, format: Some(format) };
        Draft::new().parameter("cells", POINTER, written).finish(
            Stage::Compute,
            (Type::VOID, Vec::new()),
            PLAIN,
            |draft, builder| {
                let zero = builder.integer(Class::U32, 0);
                let at = lanes_join(builder, Class::U32, &[zero; 2]);
                let texel = if texture.lanes == 1 { F32 } else { F32X4 };
                let arguments = [builder.parameter(0), at, zero];
                let arguments = &arguments[..if names_level { 3 } else { 2 }];
                builder.call(draft.builtin(Builtin::Load), texel, arguments);
                builder.return_value(None);
            },
        )
    };
    has(&reread(TexelFormat::Rgba16Float, COLORS, false), "only `.r32_float`, `.r32_uint` and `.r32_int`");
    has(&reread(TexelFormat::R32Float, DEPTHS, true), "one level");
    readers_take("texture_reread", &reread(TexelFormat::R32Float, DEPTHS, false))
        .unwrap_or_else(|error| panic!("{error}"));
}

/// A pipeline of the image's two shaders says what SDL asks of its vertex input, and one whose stages differ in a
/// field is refused, R-093.
#[test]
fn a_pipeline_joins_two_stages_that_agree() {
    let (vertex, fragment) = (image_vertex(), image_fragment());
    let joined = pipeline(&vertex, &fragment).unwrap_or_else(|error| panic!("{error}"));
    let position = VertexAttribute { location: 0, format: "float2", offset: 0 };
    assert_eq!(joined, Pipeline { vertex_attributes: vec![position], vertex_pitch: 8, color_target_count: 1 });
    let mut other = fragment;
    let counted = Draft::new().parameter("vertex", U32, Binding::VertexIndex).finish(
        Stage::Vertex,
        (F32X4, vec![Mark::Position]),
        PLAIN,
        |_, builder| {
            let corner = builder.vector(Class::F32, &[0; 4]);
            builder.return_value(Some(corner));
        },
    );
    let blank = Draft::new().finish(Stage::Fragment, (F32X4, vec![Mark::Target(0)]), PLAIN, |_, builder| {
        let black = builder.vector(Class::F32, &[0; 4]);
        builder.return_value(Some(black));
    });
    let joined = pipeline(&counted, &blank).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(joined, Pipeline { vertex_attributes: Vec::new(), vertex_pitch: 0, color_target_count: 1 });
    let varying = other.names.iter_mut().find(|name| name.name == "Varying").expect("the input has a name");
    varying.fields[1] = "at".to_owned();
    let error = pipeline(&vertex, &other).expect_err("the stages name one field apart").to_string();
    assert!(error.contains("`uv: f32x2`") && error.contains("`at: f32x2`"), "{error}");
}

// ------------------------------------------------------------------------------------------ std/gpu on a device

/// A texture of `f32x4` or `f32` texels with the arithmetic of the CPU's half of `std/gpu.nl`, which the device's
/// results are held against until the checker compiles that file.
struct Texels {
    size: [usize; 3],
    lanes: usize,
    values: Vec<f32>,
}

impl Texels {
    fn random(random: &mut Random, size: [usize; 3], lanes: usize) -> Self {
        let count = size.iter().product::<usize>() * lanes;
        let values = (0..count).map(|_| random.below(u64::from(TEXEL_MAX) + 1) as f32).collect();
        Self { size, lanes, values }
    }

    fn load(&self, [x, y, z]: [usize; 3], lane: usize) -> f32 {
        self.values[((z * self.size[1] + y) * self.size[0] + x) * self.lanes + lane]
    }

    /// `between` of `std/gpu.nl`: the two texels next to a coordinate, and how far from the first it lies.
    fn between(at: f32, count: usize) -> (usize, usize, f32) {
        let last = (count - 1) as f32;
        let place = at * count as f32 - 0.5;
        let floor = place.floor();
        let (low, high) = (floor.clamp(0.0, last), (floor + 1.0).clamp(0.0, last));
        (low as usize, high as usize, if low == high { 0.0 } else { place - floor })
    }

    fn sample(&self, at: [f32; 3], lane: usize) -> f32 {
        let [x, y, z] = [0, 1, 2].map(|axis| Self::between(at[axis], self.size[axis]));
        let mix = |low: f32, high: f32, share: f32| low + (high - low) * share;
        let row = |y: usize, z: usize| mix(self.load([x.0, y, z], lane), self.load([x.1, y, z], lane), x.2);
        let layer = |z: usize| mix(row(y.0, z), row(y.1, z), y.2);
        mix(layer(z.0), layer(z.1), z.2)
    }

    fn gather(&self, at: [f32; 3]) -> [f32; 4] {
        let [x, y] = [0, 1].map(|axis| Self::between(at[axis], self.size[axis]));
        [(x.0, y.1), (x.1, y.1), (x.1, y.0), (x.0, y.0)].map(|(x, y)| self.load([x, y, 0], 0))
    }

    /// Whether `at` lies further than `step` from where the four texels `gather` gives change.
    fn is_gather_certain(&self, at: [f32; 3], step: f32) -> bool {
        [0, 1].into_iter().all(|axis| {
            let place = at[axis] * self.size[axis] as f32 - 0.5;
            (place - place.round()).abs() > step
        })
    }

    /// The runner's words for the texture behind a sampler.
    fn sampled(&self, platform: &Platform, name: &str) -> Vec<String> {
        let format = if self.lanes == 4 { "rgba32" } else { "r32" };
        let file = bytes_write(platform, name, &floats_bytes(&self.values));
        let mut words = vec!["sampled".to_owned(), format.to_owned()];
        words.extend(self.size.iter().map(usize::to_string));
        words.push(file);
        words
    }
}

/// `f32x4`s each invocation of `library_shader` writes: a row for each function it calls.
const LIBRARY_ROWS: usize = 7;
const LIBRARY_THREADS: usize = 64;
/// The texels of the test hold whole numbers from 0 to this.
const TEXEL_MAX: u8 = 255;
const COLORS_SIZE: [usize; 3] = [5, 3, 1];
const IMAGE_SIDE: usize = 8;

/// A compute entry that calls what `std/gpu.nl` lowers to in every function a compute entry may call.
fn library_shader() -> Shader {
    let storage = |is_written| Binding::Storage { slot: 0, element: F32X4, is_written };
    let image = Binding::Texture { slot: 0, texture: DEPTHS, format: Some(TexelFormat::R32Float) };
    let mut shader = Draft::new()
        .parameter("invocation", U32X3, Binding::Invocation)
        .parameter("places", Type::layout(1), storage(false))
        .parameter("results", Type::layout(1), storage(true))
        .parameter("colors", Type::layout(0), Binding::Sampler { slot: 0, texture: COLORS })
        .parameter("depths", Type::layout(0), Binding::Sampler { slot: 1, texture: DEPTHS })
        .parameter("volume", Type::layout(0), Binding::Sampler { slot: 2, texture: VOLUME })
        .parameter("image", POINTER, image)
        .finish(
            Stage::Compute,
            (Type::VOID, Vec::new()),
            |builder| {
                texture_layout(builder);
                slice_layout(builder);
            },
            library_body,
        );
    shader.workgroup = [LIBRARY_THREADS as u32, 1, 1];
    shader
}

fn library_body(draft: &mut Draft, builder: &mut FunctionBuilder) {
    let pair = Type::vector(Class::U32, 2);
    // One function of the IR has one type, so a builtin called with another type has a name of its own.
    let mut other = |name: &str, builtin| {
        let symbol = draft.symbols.add(SymbolKind::Function, name.as_bytes());
        draft.builtins.push((symbol, builtin));
        symbol
    };
    let [invocation, places, results, colors, depths, volume, image] =
        [0, 1, 2, 3, 4, 5, 6].map(|index| builder.parameter(index));
    let slice = Type::layout(1);
    let number = lane_read(builder, U32X3, invocation, 0);
    let place = slice_element(builder, slice, F32X4, places, number);
    let place = builder.load(F32X4, place);
    let [x, y, z, w] = [0, 1, 2, 3].map(|lane| lane_read(builder, F32X4, place, lane));
    let flat = lanes_join(builder, Class::F32, &[x, y]);
    let deep = lanes_join(builder, Class::F32, &[x, y, z]);
    let (zero, none) = (builder.integer(Class::U32, 0), float(builder, 0.0));
    let float_of = |builder: &mut FunctionBuilder, value| builder.unary(Opcode::ConvertRound, F32, value);
    let texel_of = |builder: &mut FunctionBuilder, width: usize, height: usize| {
        let [width, height] = [width, height].map(|side| builder.integer(Class::U32, side as u128));
        let column = builder.binary(Opcode::Remainder, U32, number, width);
        let row = builder.binary(Opcode::Divide, U32, number, width);
        let row = builder.binary(Opcode::Remainder, U32, row, height);
        lanes_join(builder, Class::U32, &[column, row])
    };

    let mut rows = vec![builder.call(other("sample_level", Builtin::SampleLevel), F32X4, &[colors, flat, none])];
    rows.push(builder.call(other("gather", Builtin::Gather), F32X4, &[depths, flat]));
    rows.push(builder.call(other("volume_level", Builtin::SampleLevel), F32X4, &[volume, deep, none]));
    let at = texel_of(builder, COLORS_SIZE[0], COLORS_SIZE[1]);
    rows.push(builder.call(other("load", Builtin::Load), F32X4, &[colors, at, zero]));

    let size = builder.call(other("size", Builtin::Size), pair, &[colors, zero]);
    let image_size = builder.call(other("image_size", Builtin::Size), pair, &[image]);
    let levels = builder.call(other("level_count", Builtin::LevelCount), U32, &[colors]);
    let sizes = [lane_read(builder, pair, size, 0), lane_read(builder, pair, size, 1), levels];
    let sizes = [sizes[0], sizes[1], sizes[2], lane_read(builder, pair, image_size, 1)];
    let sizes = sizes.map(|size| float_of(builder, size));
    rows.push(lanes_join(builder, Class::F32, &sizes));

    // `ubyte4_norm_pack` and `ubyte4_norm_unpack`.
    let round = other("round_even", Builtin::RoundEven);
    let (one, bytes, mask) = (float(builder, 1.0), float(builder, 255.0), builder.integer(Class::U32, 0xff));
    let mut word = zero;
    for (index, share) in [x, y, z, w].into_iter().enumerate() {
        // The clamp to 0 to 1 without a branch: the share where it lies inside, and 1 from there on.
        let [above, below, over] = [
            builder.compare(Opcode::CompareGreater, share, none),
            builder.compare(Opcode::CompareLess, share, one),
            builder.compare(Opcode::CompareGreaterEqual, share, one),
        ]
        .map(|holds| {
            let bit = builder.unary(Opcode::Convert, U32, holds);
            float_of(builder, bit)
        });
        let inside = builder.binary(Opcode::FloatMultiply, F32, above, below);
        let share = builder.binary(Opcode::FloatMultiply, F32, share, inside);
        let share = builder.binary(Opcode::FloatAdd, F32, share, over);
        let share = builder.binary(Opcode::FloatMultiply, F32, share, bytes);
        let share = builder.call(round, F32, &[share]);
        let byte = builder.unary(Opcode::ConvertSaturate, U32, share);
        let shift = builder.integer(Class::U32, 8 * index as u128);
        let byte = builder.binary(Opcode::ShiftLeft, U32, byte, shift);
        word = builder.binary(Opcode::BitOr, U32, word, byte);
    }
    let unpacked = [0u128, 8, 16, 24].map(|shift| {
        let shift = builder.integer(Class::U32, shift);
        let byte = builder.binary(Opcode::ShiftRight, U32, word, shift);
        let byte = builder.binary(Opcode::BitAnd, U32, byte, mask);
        float_of(builder, byte)
    });
    rows.push(lanes_join(builder, Class::F32, &unpacked));
    let share = builder.binary(Opcode::FloatDivide, F32, unpacked[0], bytes);
    rows.push(lanes_join(builder, Class::F32, &[share, none, none, one]));
    assert_eq!(rows.len(), LIBRARY_ROWS);

    let at = texel_of(builder, IMAGE_SIDE, IMAGE_SIDE);
    let held = builder.call(other("image_load", Builtin::Load), F32, &[image, at]);
    let doubled = builder.binary(Opcode::FloatAdd, F32, held, held);
    let counted = float_of(builder, number);
    let stored = builder.binary(Opcode::FloatAdd, F32, doubled, counted);
    builder.call(other("image_store", Builtin::Store), Type::VOID, &[image, at, stored]);

    let rows_each = builder.integer(Class::U32, LIBRARY_ROWS as u128);
    let first = builder.binary(Opcode::MultiplyWrap, U32, number, rows_each);
    for (index, row) in rows.into_iter().enumerate() {
        let index = builder.integer(Class::U32, index as u128);
        let index = builder.binary(Opcode::AddWrap, U32, first, index);
        let place = slice_element(builder, slice, F32X4, results, index);
        builder.store(F32X4, place, row);
    }
    builder.return_value(None);
}

/// Every function of `std/gpu.nl` a compute entry may call gives on the device what its CPU half says, coordinates
/// outside 0 to 1 and in the outer half texel included, R-095.
#[test]
fn the_librarys_functions_give_the_cpus_results_on_a_device() {
    let platform = Platform::real();
    let program = runner(&platform, "run_library");
    let shader = library_shader();
    readers_take("library", &shader).unwrap_or_else(|error| panic!("{error}"));
    let code = shader_generate(&shader, Form::Combined).unwrap_or_else(|error| panic!("{error}"));
    let step = filter_step(&platform, &program);
    // COMPILER_SPEC, The SPIR-V backend: a step of the texels' range for each axis mixed, their format being exact.
    let room_per_axis = f32::from(TEXEL_MAX) * step;
    seeded_run(&LIBRARY_RUNS, |seed| {
        let mut random = Random::from_seed(seed);
        let colors = Texels::random(&mut random, COLORS_SIZE, 4);
        let depths = Texels::random(&mut random, [4, 7, 1], 1);
        let volume = Texels::random(&mut random, [3, 4, 5], 4);
        let image = Texels::random(&mut random, [IMAGE_SIDE, IMAGE_SIDE, 1], 1);
        let mut coordinate = || (random.below(1 << 16) as f32 + 0.37) / f32::from(1u16 << 15) - 0.5;
        let places: Vec<f32> = (0..4 * LIBRARY_THREADS).map(|_| coordinate()).collect();

        let read = bytes_write(&platform, "library.places", &floats_bytes(&places));
        let held = bytes_write(&platform, "library.image", &floats_bytes(&image.values));
        let side = IMAGE_SIDE.to_string();
        let result_count = 4 * LIBRARY_ROWS * LIBRARY_THREADS;
        let resources = [
            vec!["read".to_owned(), read],
            written(4 * result_count),
            colors.sampled(&platform, "library.colors"),
            depths.sampled(&platform, "library.depths"),
            volume.sampled(&platform, "library.volume"),
            vec!["image".to_owned(), side.clone(), side, held],
        ];
        let bytes = compute_run(&platform, &program, ("library", &shader.name), &code, &resources)?;
        let floats: Vec<f32> = bytes.as_chunks::<4>().0.iter().map(|word| f32::from_le_bytes(*word)).collect();
        let (results, stored) = floats.split_at(result_count);
        // The trap buffer, when there is one, lies between the results and the image.
        let stored = &stored[stored.len() - image.values.len()..];

        for (number, rows) in results.as_chunks::<{ 4 * LIBRARY_ROWS }>().0.iter().enumerate() {
            let place: [f32; 4] = std::array::from_fn(|lane| places[4 * number + lane]);
            let at = [place[0], place[1], place[2]];
            let near = |row: usize, expected: [f32; 4], room: f32| {
                let given = &rows[4 * row..4 * row + 4];
                let is_near = given.iter().zip(expected).all(|(given, expected)| (given - expected).abs() <= room);
                assert!(is_near, "row {row} at {place:?}: the device gives {given:?} and the CPU {expected:?}");
            };
            near(0, std::array::from_fn(|lane| colors.sample([at[0], at[1], 0.5], lane)), 2.0 * room_per_axis);
            if depths.is_gather_certain(at, step) {
                near(1, depths.gather(at), 0.0);
            }
            near(2, std::array::from_fn(|lane| volume.sample(at, lane)), 3.0 * room_per_axis);
            let texel = [number % COLORS_SIZE[0], number / COLORS_SIZE[0] % COLORS_SIZE[1], 0];
            near(3, std::array::from_fn(|lane| colors.load(texel, lane)), 0.0);
            near(4, [COLORS_SIZE[0] as f32, COLORS_SIZE[1] as f32, 1.0, IMAGE_SIDE as f32], 0.0);
            let packed = place.map(|share| (share.clamp(0.0, 1.0) * 255.0).round_ties_even());
            near(5, packed, 0.0);
            near(6, [packed[0] / 255.0, 0.0, 0.0, 1.0], 1e-6);
        }
        for (number, (stored, held)) in stored.iter().zip(&image.values).enumerate() {
            assert_eq!(*stored, held + held + number as f32, "texel {number} of the read-write texture");
        }
        Ok(())
    });
}

/// `ddx`, `ddy`, `fwidth` and `discard` over a square whose corners the vertex entry makes of its index, R-091.
#[test]
fn a_fragment_entry_takes_derivatives_and_discards_on_a_device() {
    const SIDE: usize = 16;
    let varying = |builder: &mut FunctionBuilder| {
        builder.layout_add(32, 16, &[(0, F32X4), (16, F32X2)]);
    };
    let vertex = Draft::new().parameter("vertex", U32, Binding::VertexIndex).finish(
        Stage::Vertex,
        (Type::layout(0), vec![Mark::Position, Mark::Location]),
        varying,
        |_, builder| {
            let (one, vertex) = (builder.integer(Class::U32, 1), builder.parameter(0));
            let column = builder.binary(Opcode::BitAnd, U32, vertex, one);
            let row = builder.binary(Opcode::ShiftRight, U32, vertex, one);
            let share = [column, row].map(|corner| builder.unary(Opcode::ConvertRound, F32, corner));
            let (less, zero, unit) = (float(builder, -1.0), float(builder, 0.0), float(builder, 1.0));
            let clip = share.map(|share| {
                let twice = builder.binary(Opcode::FloatAdd, F32, share, share);
                builder.binary(Opcode::FloatAdd, F32, twice, less)
            });
            let position = lanes_join(builder, Class::F32, &[clip[0], clip[1], zero, unit]);
            let uv = lanes_join(builder, Class::F32, &share);
            let result = builder.local(Type::layout(0));
            for (index, (field_type, value)) in [(F32X4, position), (F32X2, uv)].into_iter().enumerate() {
                let place = builder.field(Type::layout(0), result, index as u32);
                builder.store(field_type, place, value);
            }
            let result = builder.load(Type::layout(0), result);
            builder.return_value(Some(result));
        },
    );
    let input = Binding::Input(vec![Mark::Position, Mark::Location]);
    let mut fragment = Draft::new().parameter("input", Type::layout(0), input).finish(
        Stage::Fragment,
        (F32X4, vec![Mark::Target(0)]),
        varying,
        |draft, builder| {
            let uv = builder.field(Type::layout(0), builder.parameter(0), 1);
            let uv = builder.load(F32X2, uv);
            let [across, down] = [0, 1].map(|lane| lane_read(builder, F32X2, uv, lane));
            let both = builder.binary(Opcode::FloatAdd, F32, across, down);
            // A texel is a sixteenth, so these give 102, 51 and 153 of 255.
            let taken = [
                (Builtin::DerivativeX, across, 6.4),
                (Builtin::DerivativeY, down, -3.2),
                (Builtin::DerivativeWidth, both, 4.8),
            ];
            let mut lanes: Vec<_> = taken
                .into_iter()
                .map(|(builtin, value, factor)| {
                    let change = builder.call(draft.builtin(builtin), F32, &[value]);
                    let factor = float(builder, factor);
                    builder.binary(Opcode::FloatMultiply, F32, change, factor)
                })
                .collect();
            lanes.push(float(builder, 1.0));
            let quarter = float(builder, 0.25);
            let is_left = builder.compare(Opcode::CompareLess, across, quarter);
            let (gone, kept) = (builder.label(), builder.label());
            builder.branch(is_left, (gone.block(), &[]), (kept.block(), &[]));
            builder.label_begin(gone, &[]);
            builder.call(draft.builtin(Builtin::Discard), Type::VOID, &[]);
            builder.trap(TrapKind::Unreachable, None);
            builder.label_begin(kept, &[]);
            let color = lanes_join(builder, Class::F32, &lanes);
            builder.return_value(Some(color));
        },
    );
    fragment.regions = vec![vec![Region { kind: RegionKind::If, start: 0, end: 2, merge: 2, again: BLOCK_NONE }]];
    readers_take("derivatives", &fragment).unwrap_or_else(|error| panic!("{error}"));
    let drawn = draw_run(&Platform::real(), "derived", [&vertex, &fragment], (SIDE, "-"), "index");
    for (index, pixel) in drawn.as_chunks::<4>().0.iter().enumerate() {
        let expected = if index % SIDE < SIDE / 4 { drawn[..4].to_vec() } else { vec![102, 51, 153, 255] };
        assert_eq!(pixel.as_slice(), expected, "pixel {} of row {}", index % SIDE, index / SIDE);
    }
    assert_ne!(drawn[..4], [102, 51, 153, 255], "the left quarter is discarded");
}

/// The first trap of a group names its check, its function, the invocation, the index and the length, R-091.
#[test]
fn a_trap_on_a_device_reports_its_index_and_length() {
    const LENGTH: u32 = 12;
    let platform = Platform::real();
    let mut shader = Draft::new()
        .parameter("invocation", U32X3, Binding::Invocation)
        .parameter("cells", Type::layout(0), Binding::Storage { slot: 0, element: U32, is_written: true })
        .finish(
            Stage::Compute,
            (Type::VOID, Vec::new()),
            |builder| {
                slice_layout(builder);
            },
            |_, builder| {
                let number = lane_read(builder, U32X3, builder.parameter(0), 0);
                let three = builder.integer(Class::U32, 3);
                let index = builder.binary(Opcode::MultiplyWrap, U32, number, three);
                let count = builder.field(Type::layout(0), builder.parameter(1), 1);
                let count = builder.load(U32, count);
                builder.site_set(7);
                let is_inside = builder.compare(Opcode::CompareLess, index, count);
                builder.check(is_inside, TrapKind::Bounds, None);
                let place = slice_element(builder, Type::layout(0), U32, builder.parameter(1), index);
                builder.store(U32, place, index);
                builder.return_value(None);
            },
        );
    shader.workgroup = [5, 1, 1];
    let mut module = Module::clone(&shader.module);
    let path = module.symbols.add(SymbolKind::Text, b"examples/cells.nl");
    module.functions[0].sites_place(path, |offset| (offset, offset + 1));
    shader.module = Arc::new(module);
    readers_take("indexed", &shader).unwrap_or_else(|error| panic!("{error}"));
    let code = shader_generate(&shader, Form::Combined).unwrap_or_else(|error| panic!("{error}"));
    assert!(code.text.contains("examples/cells.nl") && code.text.contains("OpLine"), "{}", code.text);
    let program = runner(&platform, "run_indexed");
    let bytes = compute_run(&platform, &program, ("indexed", &shader.name), &code, &[written(4 * LENGTH as usize)])
        .unwrap_or_else(|error| panic!("{error}"));
    let words: Vec<u32> = bytes.as_chunks::<4>().0.iter().map(|word| u32::from_le_bytes(*word)).collect();
    let (cells, report) = words.split_at(LENGTH as usize);
    assert_eq!(cells, [0, 0, 0, 3, 0, 0, 6, 0, 0, 9, 0, 0]);
    assert_eq!(report, [1, TrapKind::Bounds as u32, report[2], 4, 0, 0, 12, LENGTH]);
    let site = &code.sites[report[2] as usize];
    assert_eq!((site.kind, site.is_indexed, site.line, site.column), (TrapKind::Bounds, true, 7, 8));
    assert_eq!((site.function.as_str(), site.path.as_str()), ("draft.entry", "examples/cells.nl"));

    shader.has_lines = false;
    let code = shader_generate(&shader, Form::Combined).unwrap_or_else(|error| panic!("{error}"));
    assert!(!code.text.contains("OpLine"), "a release build names no lines:\n{}", code.text);
}
