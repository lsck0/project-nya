//! nya IR to SPIR-V through rspirv, R-090 to R-096, R-406: one module of one entry point per `@shader` function, the
//! functions it reaches written once for each set of resources they are handed.
//!
//! A shader comes as the IR LLVM gets for its CPU run and, beside it, what that IR leaves out: what each parameter is
//! bound to, the names, and each function's regions, `regions.rs`. Every region is one SPIR-V construct. An exit SPIR-V
//! has no branch for sets a flag and leaves the nearest construct it may, and each merge on the way tests the flag.
//!
//! An aggregate's value is an address in the IR and SPIR-V's logical addressing has none, so a place is a variable and
//! the steps into it, written as one `OpAccessChain` where it is read. A value used outside the region that computes it
//! goes through a variable, since the flags add paths the IR's dominance knows nothing of; no `OpPhi` is written.
//!
//! The words depend on the shader alone: ids are counted in the order things are met.

mod body;
mod number;
mod regions;
mod words;

use std::fmt;
use std::sync::Arc;

use harness::jobs::{Executor, map};
use harness::log::Level;
use harness::meter::{Owner, owner_enter};
use rspirv::binary::{Assemble, Disassemble};

pub use regions::{BLOCK_NONE, REGION_DEPTH_MAX, Region, RegionKind};

use crate::ir::opcode::{Opcode, TrapKind};
use crate::ir::{Class, IrFunction, Module, SymbolIndex, Type, VerifyError, module_verify};

/// The bytes of one uniform buffer SDL binds, R-406.
pub const UNIFORM_BYTES_MAX: u64 = 4096;
/// The words of the buffer a trapping compute entry reports in, R-091: how many invocations trapped, then of the first
/// one its trap's kind, its site in `ShaderCode::sites`, its global invocation id, and at a site that `is_indexed` the
/// index that failed and the length it failed against.
pub const TRAP_BUFFER_WORDS: [&str; 8] = ["count", "kind", "site", "lane_x", "lane_y", "lane_z", "index", "length"];

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Stage {
    Vertex,
    Fragment,
    Compute,
}

/// What a field of a stage's input or output is, R-092.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mark {
    /// The next location, counted over the fields in order.
    Location,
    /// `@gpu.position`: what a vertex entry gives, and in a fragment entry the pixel's own place.
    Position,
    /// `@gpu.target(n)` of a fragment entry's result.
    Target(u32),
}

const _: () = assert!(size_of::<Mark>() == 8);

/// A `gpu.Texture2D`, or with `is_volume` a `gpu.Texture3D`: `lanes` lanes of `class` a texel, one or four.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Texture {
    pub class: Class,
    pub lanes: u32,
    pub is_volume: bool,
}

/// The texel formats a read-write texture may state, R-092, named as `SDL_GPUTextureFormat` names them: the ones
/// SPIR-V's `Shader` capability has.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum TexelFormat {
    Rgba8Unorm,
    Rgba8Snorm,
    Rgba16Float,
    R32Float,
    Rgba32Float,
    Rgba8Uint,
    Rgba16Uint,
    R32Uint,
    Rgba8Int,
    Rgba16Int,
    R32Int,
}

/// What a parameter of the entry is bound to, its slot counted per kind as SDL's bind calls count it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Binding {
    /// A stage input: one mark for each field of its struct, or one for a scalar or vector.
    Input(Vec<Mark>),
    /// `@gpu.uniform(n)`, a pointer to a value of the type.
    Uniform {
        slot: u32,
        value: Type,
    },
    /// `@gpu.storage(n)`, a slice of the type; `is_written` for `Slice(*mut T)`.
    Storage {
        slot: u32,
        element: Type,
        is_written: bool,
    },
    /// `@gpu.sampler(n)`, a texture with its sampler.
    Sampler {
        slot: u32,
        texture: Texture,
    },
    /// `@gpu.texture(n)`; a format makes it read-write.
    Texture {
        slot: u32,
        texture: Texture,
        format: Option<TexelFormat>,
    },
    /// `@gpu.invocation`, the global invocation id of a compute entry.
    Invocation,
    VertexIndex,
    InstanceIndex,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Parameter {
    pub name: String,
    pub binding: Binding,
}

const _: () = assert!(size_of::<Parameter>() == 48);

/// The name of a struct and of its fields: the layout `value_type` of the function `function`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct StructName {
    pub function: u32,
    pub value_type: Type,
    pub name: String,
    pub fields: Vec<String>,
}

const _: () = assert!(size_of::<StructName>() == 56);

/// A function that is one SPIR-V instruction in a shader: an intrinsic of `std/gpu`, or of the shader arm of a function
/// of `std/math`, which chooses it in its own source.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Builtin {
    /// `(texture, at) -> texel`, in a fragment entry.
    Sample,
    /// `(texture, at, level) -> texel`.
    SampleLevel,
    /// `(texture, at) -> f32x4`, the four texels a linear sample would mix, of a texture with one lane.
    Gather,
    /// `(texture, at, level) -> texel`, or `(texture, at) -> texel` of a read-write texture, which has one level. What
    /// lies outside is any value: `std/gpu` checks it first, R-091.
    Load,
    /// `(texture, at, texel)`, of a read-write texture.
    Store,
    /// `(texture, level) -> size`, or `(texture) -> size` of a read-write texture.
    Size,
    /// `(texture) -> u32`, how many levels a sampled or read-only texture has.
    LevelCount,
    DerivativeX,
    DerivativeY,
    DerivativeWidth,
    Discard,
    Absolute,
    SquareRoot,
    Sine,
    Cosine,
    Tangent,
    Arcsine,
    Arccosine,
    Arctangent,
    Arctangent2,
    SineHyperbolic,
    CosineHyperbolic,
    TangentHyperbolic,
    Exponential,
    Exponential2,
    Logarithm,
    Logarithm2,
    Power,
    Floor,
    Ceil,
    Truncate,
    RoundEven,
}

/// One `@shader` entry and all it reaches.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Shader {
    pub module: Arc<Module>,
    /// The entry's index in the module's functions.
    pub entry: u32,
    /// The entry's name as the program writes it, the module's `OpEntryPoint`.
    pub name: String,
    pub stage: Stage,
    /// `@gpu.workgroup`, zeros outside compute.
    pub workgroup: [u32; 3],
    /// What each of the entry's parameters is bound to, in order.
    pub parameters: Vec<Parameter>,
    /// The marks of the entry's result, as `Binding::Input` has them.
    pub result: Vec<Mark>,
    pub names: Vec<StructName>,
    pub builtins: Vec<(SymbolIndex, Builtin)>,
    /// Each function's regions by the function's index, one around another before it.
    pub regions: Vec<Vec<Region>>,
    /// The entry states `requires gpu.int64`, R-091.
    pub is_wide: bool,
    /// Whether the module names the file, line and column of each check, `debug` and `dev`, so a frame debugger shows
    /// the source.
    pub has_lines: bool,
}

/// How a sampled texture is declared.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Form {
    /// One combined image sampler, what SDL's GPU API binds.
    Combined,
    /// A texture and a sampler, two bindings, what WGSL has: the module naga translates.
    Separate,
}

/// What a slot of `ShaderInfo::bindings` binds, R-096.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum BindingKind {
    Sampler,
    StorageTexture,
    StorageBuffer,
    ReadwriteStorageTexture,
    ReadwriteStorageBuffer,
    UniformBuffer,
    /// The buffer of R-091 a trapping compute entry reports in, the last read-write storage buffer.
    Trap,
}

/// What `gpu.shader_info` gives, R-096, but for the entry's name.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ShaderInfo {
    pub stage: Stage,
    pub sampler_count: u32,
    pub storage_texture_count: u32,
    pub storage_buffer_count: u32,
    pub uniform_buffer_count: u32,
    pub readwrite_storage_texture_count: u32,
    pub readwrite_storage_buffer_count: u32,
    pub workgroup: [u32; 3],
    /// Each kind's slots in order, the kinds in the order of `BindingKind`.
    pub bindings: Vec<(BindingKind, u32)>,
}

/// A check of the entry or of what it calls, R-091: in a compute entry a report's `site` is its index in
/// `ShaderCode::sites`, and in the others it is a place that may drop a vertex or a pixel.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ShaderSite {
    pub function: String,
    pub kind: TrapKind,
    /// Whether the report holds the failing index and length: a `bounds` check of one integer against another.
    pub is_indexed: bool,
    /// What an `assert`, a `requires` or a `meta.trap` says, empty for the others.
    pub message: String,
    pub path: String,
    pub line: u32,
    pub column: u32,
}

const _: () = assert!(size_of::<ShaderSite>() == 88);

/// One shader, compiled.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ShaderCode {
    pub words: Vec<u32>,
    pub info: ShaderInfo,
    pub sites: Vec<ShaderSite>,
    /// The module's disassembly.
    pub text: String,
}

impl ShaderCode {
    /// The value of `gpu.spirv`, R-093: the words in little-endian order.
    pub fn bytes(&self) -> Vec<u8> {
        self.words.iter().flat_map(|word| word.to_le_bytes()).collect()
    }

    /// What `-compiler_dump spirv` prints of the entry `name`, R-378: the module's disassembly, one item a line.
    pub fn dump_fields(&self, name: &str) -> impl Iterator<Item = serde_json::Map<String, serde_json::Value>> {
        self.text.lines().enumerate().map(move |(index, line)| {
            let fields = [("shader", name.into()), ("index", index.into()), ("text", line.into())];
            fields.map(|(key, value): (&str, serde_json::Value)| (key.to_owned(), value)).into_iter().collect()
        })
    }
}

/// A shader SPIR-V or SDL's GPU API cannot take, R-091, R-406. A refusal's `path` names the functions from the entry to
/// the one that breaks the rule.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ShaderError {
    /// The IR verifier rejected the module, an internal error.
    Invalid(VerifyError),
    Refused {
        /// The functions from the entry to the one that breaks the rule.
        path: Vec<String>,
        function: u32,
        /// The instruction that breaks it.
        instruction: Option<(u32, Opcode)>,
        /// Its site's offset in its function's declaration, R-121.
        offset: Option<u32>,
        rule: String,
    },
    /// The shader's job panicked; its message, through the crash funnel.
    Crashed { name: String, message: String },
}

impl ShaderError {
    fn entry(shader: &Shader, rule: impl Into<String>) -> Self {
        Self::Refused {
            path: vec![shader.name.clone()],
            function: shader.entry,
            instruction: None,
            offset: None,
            rule: rule.into(),
        }
    }
}

impl fmt::Display for ShaderError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(error) => write!(formatter, "{error}"),
            Self::Refused { path, instruction, rule, .. } => {
                write!(formatter, "shader `{}`", path.join(" -> "))?;
                if let Some((index, opcode)) = instruction {
                    write!(formatter, ", instruction {index} `{opcode}`")?;
                }
                write!(formatter, ": {rule}")
            }
            Self::Crashed { name, message } => write!(formatter, "shader `{name}` panicked: {message}"),
        }
    }
}

impl std::error::Error for ShaderError {}

/// Compiles every shader, one job of `jobs::map` each, in the order given.
pub fn shaders_generate(
    executor: &dyn Executor,
    shaders: Vec<Arc<Shader>>,
    form: Form,
) -> Vec<Result<ShaderCode, ShaderError>> {
    let _owner = owner_enter(Owner::Codegen);
    let names: Vec<String> = shaders.iter().map(|shader| shader.name.clone()).collect();
    let work = Arc::new(move |shader: Arc<Shader>| shader_generate(&shader, form));
    map(executor, shaders, work)
        .into_iter()
        .zip(names)
        .map(|(result, name)| result.unwrap_or_else(|crash| Err(ShaderError::Crashed { name, message: crash.message })))
        .collect()
}

/// Compiles one shader.
pub fn shader_generate(shader: &Shader, form: Form) -> Result<ShaderCode, ShaderError> {
    let _owner = owner_enter(Owner::Codegen);
    let function_count = shader.module.functions.len() as u64;
    let _span = harness::probe!("spirv", function_count);
    module_verify(&shader.module).map_err(ShaderError::Invalid)?;
    let slots = Slots::new(shader).map_err(|rule| ShaderError::entry(shader, rule))?;
    let (module, sites, traps) = body::module_write(shader, form, &slots)?;
    let words = module.assemble();
    let word_count = words.len() as u64;
    harness::log!(Level::Debug, "spirv.module", function_count, word_count);
    harness::counter!("spirv.modules", 1);
    harness::counter!("spirv.words", word_count);
    Ok(ShaderCode { words, info: slots.info(shader, traps), sites, text: module.disassemble() })
}

/// How many slots of each kind the entry takes, each kind within SDL's, R-406.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Slots {
    sampled: u32,
    textures: u32,
    buffers: u32,
    written_textures: u32,
    written_buffers: u32,
    uniforms: u32,
}

/// The most slots of each kind SDL has for one stage, `SDL_gpu.h`, in the order of `Slots`.
const SLOTS_MAX: [(u32, &str); 6] = [
    (16, "sampled textures"),
    (8, "storage textures"),
    (8, "storage buffers"),
    (8, "read-write textures"),
    (8, "read-write buffers"),
    (4, "uniform buffers"),
];
const WRITTEN_BUFFERS_MAX: u32 = SLOTS_MAX[4].0;

impl Slots {
    fn new(shader: &Shader) -> Result<Self, String> {
        let entry = entry_function(shader)?;
        if entry.parameters().len() != shader.parameters.len() {
            return Err("a parameter of the entry is bound to nothing".to_owned());
        }
        if shader.regions.len() != shader.module.functions.len() {
            return Err("a function of the shader comes without its regions".to_owned());
        }
        let is_compute = shader.stage == Stage::Compute;
        if is_compute == shader.workgroup.contains(&0) {
            return Err("a compute entry states its workgroup size, and no other entry does".to_owned());
        }
        let mut slots: [Vec<(u32, &str)>; 6] = Default::default();
        for parameter in &shader.parameters {
            let (kind, slot) = match &parameter.binding {
                Binding::Sampler { slot, .. } => (0, *slot),
                Binding::Texture { slot, format: None, .. } => (1, *slot),
                Binding::Storage { slot, is_written: false, .. } => (2, *slot),
                Binding::Texture { slot, format: Some(_), .. } => (3, *slot),
                Binding::Storage { slot, is_written: true, .. } => (4, *slot),
                Binding::Uniform { slot, value } => {
                    let size = entry.size_align(*value).map_or(0, |(size, _)| size);
                    if size > UNIFORM_BYTES_MAX {
                        return Err(format!(
                            "`{}` takes {size} bytes and SDL binds a uniform of at most {UNIFORM_BYTES_MAX}",
                            parameter.name
                        ));
                    }
                    (5, *slot)
                }
                Binding::Input(_) | Binding::Invocation | Binding::VertexIndex | Binding::InstanceIndex => continue,
            };
            if !is_compute && matches!(kind, 3 | 4) {
                return Err(format!("`{}` is written, which only a compute entry may", parameter.name));
            }
            slots[kind].push((slot, &parameter.name));
        }
        for (kind, (most, kind_name)) in slots.iter_mut().zip(SLOTS_MAX) {
            kind.sort_unstable();
            for (expected, (slot, name)) in kind.iter().enumerate() {
                if *slot != expected as u32 {
                    let fault = if (*slot as usize) < expected { "is taken twice" } else { "leaves a gap before it" };
                    return Err(format!("slot {slot} of `{name}` {fault}"));
                }
                if *slot >= most {
                    return Err(format!("`{name}` is one more than the {most} {kind_name} SDL binds"));
                }
            }
        }
        let [sampled, textures, buffers, written_textures, written_buffers, uniforms] =
            slots.map(|kind| kind.len() as u32);
        Ok(Self { sampled, textures, buffers, written_textures, written_buffers, uniforms })
    }

    fn info(&self, shader: &Shader, traps: bool) -> ShaderInfo {
        let reports = traps && shader.stage == Stage::Compute;
        let slots = |kind: BindingKind, count: u32| (0..count).map(move |slot| (kind, slot));
        let bindings = slots(BindingKind::Sampler, self.sampled)
            .chain(slots(BindingKind::StorageTexture, self.textures))
            .chain(slots(BindingKind::StorageBuffer, self.buffers))
            .chain(slots(BindingKind::ReadwriteStorageTexture, self.written_textures))
            .chain(slots(BindingKind::ReadwriteStorageBuffer, self.written_buffers))
            .chain(slots(BindingKind::UniformBuffer, self.uniforms))
            .chain(reports.then_some((BindingKind::Trap, self.written_buffers)))
            .collect();
        ShaderInfo {
            stage: shader.stage,
            sampler_count: self.sampled,
            storage_texture_count: self.textures,
            storage_buffer_count: self.buffers,
            uniform_buffer_count: self.uniforms,
            readwrite_storage_texture_count: self.written_textures,
            readwrite_storage_buffer_count: self.written_buffers + u32::from(reports),
            workgroup: shader.workgroup,
            bindings,
        }
    }
}

fn entry_function(shader: &Shader) -> Result<&IrFunction, String> {
    let entry = shader.module.functions.get(shader.entry as usize);
    entry.ok_or_else(|| "the entry is no function of its module".to_owned())
}

/// The name `SDL_GPUVertexElementFormat` has for a field of the type, R-093.
fn vertex_format(class: Class, lanes: u32) -> Option<&'static str> {
    Some(match (class, lanes) {
        (Class::S32, 1) => "int",
        (Class::S32, 2) => "int2",
        (Class::S32, 3) => "int3",
        (Class::S32, 4) => "int4",
        (Class::U32, 1) => "uint",
        (Class::U32, 2) => "uint2",
        (Class::U32, 3) => "uint3",
        (Class::U32, 4) => "uint4",
        (Class::F16, 2) => "half2",
        (Class::F16, 4) => "half4",
        (Class::F32, 1) => "float",
        (Class::F32, 2) => "float2",
        (Class::F32, 3) => "float3",
        (Class::F32, 4) => "float4",
        (Class::S8, 2) => "byte2",
        (Class::S8, 4) => "byte4",
        (Class::U8, 2) => "ubyte2",
        (Class::U8, 4) => "ubyte4",
        (Class::S16, 2) => "short2",
        (Class::S16, 4) => "short4",
        (Class::U16, 2) => "ushort2",
        (Class::U16, 4) => "ushort4",
        _ => return None,
    })
}

/// One vertex attribute as SDL's pipeline takes it, R-093.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct VertexAttribute {
    pub location: u32,
    pub format: &'static str,
    pub offset: u32,
}

const _: () = assert!(size_of::<VertexAttribute>() == 24);

/// What `gpu.pipeline` gives, R-093.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Pipeline {
    pub vertex_attributes: Vec<VertexAttribute>,
    pub vertex_pitch: u32,
    pub color_target_count: u32,
}

/// One field of a stage's input or output: its mark, name, type and offset.
struct StageField {
    mark: Mark,
    name: String,
    class: Class,
    lanes: u32,
    offset: u64,
}

const _: () = assert!(size_of::<StageField>() == 48);

/// The fields of a stage input or output, each a scalar or vector and so one location.
fn stage_fields(shader: &Shader, value_type: Type, marks: &[Mark]) -> Result<Vec<StageField>, String> {
    let entry = entry_function(shader)?;
    let mark = |index: usize| marks.get(index).copied().unwrap_or(Mark::Location);
    if let Some((class, lanes)) = value_type.as_lanes() {
        return Ok(vec![StageField { mark: mark(0), name: String::new(), class, lanes, offset: 0 }]);
    }
    let layout = entry.layout(value_type).ok_or("a type names no layout of its function")?;
    let names = shader.names.iter().find(|name| name.function == shader.entry && name.value_type == value_type);
    (0..layout.field_count)
        .map(|index| {
            let field = entry.field(layout, index).ok_or("a layout's field lies outside `extra`")?;
            let name = names.and_then(|names| names.fields.get(index as usize)).cloned().unwrap_or_default();
            let (class, lanes) = field.field_type.as_lanes().ok_or_else(|| {
                format!("field `{name}` holds an aggregate, and a stage gives and takes scalars and vectors")
            })?;
            Ok(StageField { mark: mark(index as usize), name, class, lanes, offset: field.offset })
        })
        .collect()
}

/// The type and fields of the entry's stage input, `void` and none without one.
fn stage_input(shader: &Shader) -> Result<(Type, Vec<StageField>), String> {
    let entry = entry_function(shader)?;
    for (parameter, word) in shader.parameters.iter().zip(entry.parameters()) {
        if let Binding::Input(marks) = &parameter.binding {
            return Ok((Type(*word), stage_fields(shader, Type(*word), marks)?));
        }
    }
    Ok((Type::VOID, Vec::new()))
}

/// Joins a vertex and a fragment entry, R-093: what one gives and the other takes agree field by field.
pub fn pipeline(vertex: &Shader, fragment: &Shader) -> Result<Pipeline, ShaderError> {
    pipeline_join(vertex, fragment).map_err(|rule| ShaderError::entry(vertex, rule))
}

fn pipeline_join(vertex: &Shader, fragment: &Shader) -> Result<Pipeline, String> {
    if vertex.stage != Stage::Vertex || fragment.stage != Stage::Fragment {
        return Err("a pipeline joins a vertex entry and a fragment entry".to_owned());
    }
    let entry = entry_function(vertex)?;
    let given = stage_fields(vertex, entry.result, &vertex.result)?;
    let (taken_type, taken) = stage_input(fragment)?;
    let is_same = |(left, right): (&StageField, &StageField)| {
        (left.mark, &left.name, left.class, left.lanes) == (right.mark, &right.name, right.class, right.lanes)
    };
    let differing = given.iter().zip(&taken).position(|pair| !is_same(pair));
    let differing = differing.or((given.len() != taken.len()).then_some(given.len().min(taken.len())));
    if let Some(index) = differing.filter(|_| !taken_type.is_void()) {
        let field = |fields: &[StageField]| match fields.get(index) {
            Some(field) => format!("`{}: {}x{}`", field.name, field.class.name(), field.lanes),
            None => "nothing".to_owned(),
        };
        let (given, taken) = (field(&given), field(&taken));
        return Err(format!("field {index} given is {given} and `{}` takes {taken}", fragment.name));
    }
    let (vertex_type, fields) = stage_input(vertex)?;
    let vertex_attributes: Result<Vec<VertexAttribute>, String> = fields
        .iter()
        .enumerate()
        .map(|(location, field)| {
            let format = vertex_format(field.class, field.lanes).ok_or_else(|| {
                format!("SDL has no vertex format for `{}: {}x{}`", field.name, field.class.name(), field.lanes)
            })?;
            Ok(VertexAttribute { location: location as u32, format, offset: field.offset as u32 })
        })
        .collect();
    let targets = fragment.result.iter().filter(|mark| matches!(mark, Mark::Target(_)));
    Ok(Pipeline {
        vertex_attributes: vertex_attributes?,
        vertex_pitch: entry.size_align(vertex_type).map_or(0, |(size, _)| size as u32),
        color_target_count: targets.count() as u32,
    })
}
