//! The functions of a shader: the entry with its stage inputs, outputs and resources, each function's regions as
//! structured control flow, its places, its calls and its traps.

use std::collections::{BTreeMap, BTreeSet};

use rspirv::dr;
use rspirv::spirv::{
    BuiltIn, Capability, Decoration, Dim, ExecutionMode, ExecutionModel, FunctionControl, GlslStd450Op, ImageFormat,
    ImageOperands, LoopControl, Op, SelectionControl, StorageClass,
};

use super::regions::{NODE_NONE, RegionKind, Target, Tree};
use super::words::{Shape, Words, id, literal};
use super::{
    Binding, Builtin, Form, Mark, Shader, ShaderError, ShaderSite, Slots, Stage, StructName, TRAP_BUFFER_WORDS,
    TexelFormat, Texture, WRITTEN_BUFFERS_MAX, entry_function,
};
use crate::ir::opcode::{Opcode, TrapKind};
use crate::ir::{Block, CLEANUP_NONE, Class, Edge, Instruction, IrFunction, SymbolIndex, Type, Value};

/// The deepest call chain of a shader; the emitter recurses once per level.
const CALL_DEPTH_MAX: usize = 100;
/// SPIR-V's `Device` scope, one for every invocation of a dispatch.
const SCOPE_DEVICE: u32 = 1;

pub(super) type Rule<Output> = Result<Output, String>;

/// What a resource parameter of the entry became.
struct Resource {
    name: String,
    variable: u32,
    sampler: Option<u32>,
    kind: ResourceKind,
}

const _: () = assert!(size_of::<Resource>() == 48);

#[derive(Clone, Copy, PartialEq, Eq)]
enum ResourceKind {
    Uniform,
    List { shape: u32, is_written: bool },
    Texture { texture: Texture, binding: TextureBinding, format: Option<TexelFormat> },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TextureBinding {
    Sampled,
    Fetched,
    Written,
}

/// One step into a variable: an id valid all over the function, or an index the function computes.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Step {
    Id(u32),
    Index(Value),
}

const _: () = assert!(size_of::<Step>() == 8);

#[derive(Clone, PartialEq, Eq, Debug)]
struct Memory {
    variable: u32,
    storage: StorageClass,
    /// The resource it lies in, whose types have offsets.
    resource: Option<u32>,
    steps: Vec<Step>,
    shape: u32,
}

const _: () = assert!(size_of::<Memory>() == 48);

/// What a `ptr` of the IR stands for.
#[derive(Clone, PartialEq, Eq, Debug)]
enum Place {
    Memory(Memory),
    /// A slice parameter, its `start` field, its `count` field, and the pointer its `start` holds.
    List(u32),
    ListStart(u32),
    ListCount(u32),
    Elements(u32),
    Texture(u32),
    /// A slot that holds one of the places above.
    Slot(u32),
}

/// How a function takes one argument, part of what tells its copies apart.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Argument {
    Value,
    List(u32),
    Elements(u32),
    Texture(u32),
    /// Memory of a resource: the constant steps, `None` where the caller passes the index.
    Memory {
        resource: u32,
        steps: Vec<Option<u32>>,
        shape: u32,
    },
}

const _: () = assert!(size_of::<Argument>() == 32);

type CopyKey = (u32, Vec<Argument>);

#[derive(Clone, Copy)]
struct Written {
    function: u32,
    traps: bool,
}

/// A value the function computed: its id, the region it stands in, where, and the variable that carries it out.
#[derive(Clone, Copy)]
struct Definition {
    id: u32,
    type_id: u32,
    node: u32,
    block: u32,
    after: u32,
    carrier: Option<u32>,
}

/// A stage input or output variable of one location.
struct StageVariable {
    variable: u32,
    type_id: u32,
}

const _: () = assert!(size_of::<StageVariable>() == 8);

/// A scalar or vector of a stage's input or output, before its variable stands, with the name of its field where the
/// input or output is a struct.
struct StagePart {
    shape: u32,
    mark: Mark,
    field_name: Option<String>,
}

const _: () = assert!(size_of::<StagePart>() == 40);

/// A field that holds bytes, by the name the program gives it, `None` for one of a type it does not name.
struct NamedMember {
    name: Option<String>,
    value_type: Type,
    offset: u64,
}

const _: () = assert!(size_of::<NamedMember>() == 40);

/// The function being written.
struct Body<'shader> {
    function: &'shader IrFunction,
    index: u32,
    is_entry: bool,
    tree: Tree,
    context: u32,
    blocks: Vec<dr::Block>,
    is_open: bool,
    variables: Vec<dr::Instruction>,
    /// Instructions to stand before the one at an index of a block, by block, index and order.
    insertions: Vec<(u32, u32, dr::Instruction)>,
    labels: Vec<u32>,
    merges: Vec<u32>,
    continues: Vec<u32>,
    entered: Vec<bool>,
    /// Per region, the exits that stop at its merge on their way: the region they leave and whether they continue it.
    landings: Vec<BTreeSet<(u32, bool)>>,
    flags: BTreeMap<(u32, bool), u32>,
    definitions: BTreeMap<Value, Definition>,
    /// The 64-bit values a shader without 64-bit integers holds in 32, since they are indices.
    narrowed: BTreeSet<Value>,
    places: BTreeMap<Value, Place>,
    slots: Vec<Option<Place>>,
    arguments: BTreeMap<u32, u32>,
    result_type: u32,
    traps: bool,
    /// What the bounds check being written holds against each other.
    indexed: Option<(u32, u32)>,
}

pub(super) struct Emitter<'shader> {
    shader: &'shader Shader,
    form: Form,
    pub words: Words,
    glsl: Option<u32>,
    resources: Vec<Resource>,
    outputs: Vec<StageVariable>,
    interface: Vec<u32>,
    invocation: Option<u32>,
    trap_buffer: Option<u32>,
    trap_writer: Option<u32>,
    trapped: Option<u32>,
    /// The id of each file `OpLine` names, by its path.
    files: BTreeMap<String, u32>,
    sites: Vec<ShaderSite>,
    written: BTreeMap<CopyKey, Written>,
    /// The functions being written, from the entry on, and the instruction each stands at.
    path: Vec<(u32, Option<u32>)>,
    shapes: BTreeMap<(u32, u32), u32>,
    constants: BTreeMap<(u32, Vec<u8>), u32>,
    slots: Slots,
    body: Body<'shader>,
}

type ModuleWritten = (dr::Module, Vec<ShaderSite>, bool);

/// Writes the shader's module, the sites its traps report and whether it has any.
pub(super) fn module_write(shader: &Shader, form: Form, slots: &Slots) -> Result<ModuleWritten, ShaderError> {
    let entry = entry_function(shader).map_err(|rule| ShaderError::entry(shader, rule))?;
    let mut emitter = Emitter {
        shader,
        form,
        words: Words::new(shader.is_wide),
        glsl: None,
        resources: Vec::new(),
        outputs: Vec::new(),
        interface: Vec::new(),
        invocation: None,
        trap_buffer: None,
        trap_writer: None,
        trapped: None,
        files: BTreeMap::new(),
        sites: Vec::new(),
        written: BTreeMap::new(),
        path: Vec::new(),
        shapes: BTreeMap::new(),
        constants: BTreeMap::new(),
        slots: *slots,
        body: Body::empty(entry),
    };
    match emitter.module() {
        Ok(traps) => Ok((emitter.words.finish(), emitter.sites, traps)),
        Err(rule) => Err(emitter.refused(rule)),
    }
}

impl<'shader> Body<'shader> {
    fn empty(function: &'shader IrFunction) -> Self {
        Self {
            function,
            index: 0,
            is_entry: false,
            tree: Tree::default(),
            context: NODE_NONE,
            blocks: Vec::new(),
            is_open: false,
            variables: Vec::new(),
            insertions: Vec::new(),
            labels: Vec::new(),
            merges: Vec::new(),
            continues: Vec::new(),
            entered: Vec::new(),
            landings: Vec::new(),
            flags: BTreeMap::new(),
            definitions: BTreeMap::new(),
            narrowed: BTreeSet::new(),
            places: BTreeMap::new(),
            slots: Vec::new(),
            arguments: BTreeMap::new(),
            result_type: 0,
            traps: false,
            indexed: None,
        }
    }
}

impl<'shader> Emitter<'shader> {
    fn refused(&self, rule: String) -> ShaderError {
        let functions = &self.shader.module.functions;
        let name = |index: u32| {
            if index == self.shader.entry { self.shader.name.clone() } else { self.function_name(index) }
        };
        let last = self.path.last().and_then(|(function, at)| Some((functions.get(*function as usize)?, (*at)?)));
        let instruction = last.and_then(|(function, at)| Some((at, function.instruction(at)?.opcode)));
        ShaderError::Refused {
            path: if self.path.is_empty() {
                vec![self.shader.name.clone()]
            } else {
                self.path.iter().map(|(function, _)| name(*function)).collect()
            },
            function: self.path.last().map_or(self.shader.entry, |(function, _)| *function),
            instruction,
            offset: last.and_then(|(function, at)| function.site(at)).map(|site| site.offset),
            rule,
        }
    }

    fn function_name(&self, index: u32) -> String {
        String::from_utf8_lossy(self.shader.module.function_name(index)).into_owned()
    }

    // --------------------------------------------------------------------------------------------- instructions

    fn push(&mut self, instruction: dr::Instruction) {
        match self.body.blocks.last_mut() {
            Some(block) if self.body.is_open => block.instructions.push(instruction),
            _ => panic!("a shader instruction stands in no block"),
        }
    }

    pub fn op(&mut self, opcode: Op, type_id: u32, operands: Vec<dr::Operand>) -> u32 {
        let result = self.words.id_new();
        self.push(dr::Instruction::new(opcode, Some(type_id), Some(result), operands));
        result
    }

    pub fn op_ids(&mut self, opcode: Op, type_id: u32, operands: &[u32]) -> u32 {
        self.op(opcode, type_id, operands.iter().map(|word| id(*word)).collect())
    }

    fn effect(&mut self, opcode: Op, operands: Vec<dr::Operand>) {
        self.push(dr::Instruction::new(opcode, None, None, operands));
    }

    fn effect_ids(&mut self, opcode: Op, operands: &[u32]) {
        self.effect(opcode, operands.iter().map(|word| id(*word)).collect());
    }

    pub fn glsl(&mut self, operation: GlslStd450Op, type_id: u32, operands: &[u32]) -> u32 {
        let set = match self.glsl {
            Some(set) => set,
            None => {
                let set = self.words.id_new();
                let name = vec![dr::Operand::LiteralString("GLSL.std.450".to_owned())];
                self.words.module.ext_inst_imports.push(dr::Instruction::new(Op::ExtInstImport, None, Some(set), name));
                self.glsl = Some(set);
                set
            }
        };
        let mut words = vec![id(set), dr::Operand::LiteralExtInstInteger(operation as u32)];
        words.extend(operands.iter().map(|word| id(*word)));
        self.op(Op::ExtInst, type_id, words)
    }

    fn label_begin(&mut self, label: u32) {
        assert!(!self.body.is_open, "a block begins in another");
        let label = dr::Instruction::new(Op::Label, None, Some(label), Vec::new());
        self.body.blocks.push(dr::Block { label: Some(label), instructions: Vec::new() });
        self.body.is_open = true;
    }

    /// Writes the block's last instruction.
    fn close(&mut self, opcode: Op, operands: Vec<dr::Operand>) {
        self.effect(opcode, operands);
        self.body.is_open = false;
    }

    fn jump(&mut self, label: u32) {
        self.close(Op::Branch, vec![id(label)]);
    }

    fn choose(&mut self, condition: u32, then: u32, otherwise: u32) {
        self.close(Op::BranchConditional, vec![id(condition), id(then), id(otherwise)]);
    }

    fn selection_merge(&mut self, merge: u32) {
        self.effect(Op::SelectionMerge, vec![id(merge), dr::Operand::SelectionControl(SelectionControl::NONE)]);
    }

    fn position(&self) -> (u32, u32) {
        let block = self.body.blocks.len() as u32 - 1;
        (block, self.body.blocks[block as usize].instructions.len() as u32)
    }

    fn store_ids(&mut self, pointer: u32, value: u32) {
        self.effect_ids(Op::Store, &[pointer, value]);
    }

    /// A variable of the function, which SPIR-V wants at its start.
    fn variable_new(&mut self, type_id: u32, name: &str) -> u32 {
        let pointer = self.words.pointer_type(StorageClass::Function, type_id);
        let variable = self.words.id_new();
        let operands = vec![dr::Operand::StorageClass(StorageClass::Function)];
        self.body.variables.push(dr::Instruction::new(Op::Variable, Some(pointer), Some(variable), operands));
        if !name.is_empty() {
            self.words.name(variable, name);
        }
        variable
    }

    fn flag_store(&mut self, flag: u32, value: bool) -> Rule<()> {
        let value = self.words.constant(Class::B1, u128::from(value))?;
        self.store_ids(flag, value);
        Ok(())
    }

    // --------------------------------------------------------------------------------------------------- module

    fn module(&mut self) -> Rule<bool> {
        let shader = self.shader;
        for name in &shader.names {
            let shape = self.shape(name.function, name.value_type)?;
            let function = &shader.module.functions[name.function as usize];
            let layout = function.layout(name.value_type).ok_or("a type names no layout of its function")?;
            let is_member = |index: usize| Words::member_index(function, layout, index as u32).is_some();
            let fields = name.fields.iter().enumerate().filter(|(index, _)| is_member(*index));
            let members = fields.map(|(_, field)| field.clone()).collect();
            self.words.names.entry(shape).or_insert((name.name.clone(), members));
        }
        let entry = shader.entry;
        self.path.push((entry, None));
        let Written { function, traps } = self.entry_write()?;
        self.path.pop();
        let model = match shader.stage {
            Stage::Vertex => ExecutionModel::Vertex,
            Stage::Fragment => ExecutionModel::Fragment,
            Stage::Compute => ExecutionModel::GLCompute,
        };
        let mut operands =
            vec![dr::Operand::ExecutionModel(model), id(function), dr::Operand::LiteralString(shader.name.clone())];
        operands.extend(self.interface.iter().map(|variable| id(*variable)));
        self.words.module.entry_points.push(dr::Instruction::new(Op::EntryPoint, None, None, operands));
        let mode = match shader.stage {
            Stage::Vertex => None,
            Stage::Fragment => Some(vec![dr::Operand::ExecutionMode(ExecutionMode::OriginUpperLeft)]),
            Stage::Compute => {
                let mut operands = vec![dr::Operand::ExecutionMode(ExecutionMode::LocalSize)];
                operands.extend(shader.workgroup.iter().map(|size| literal(*size)));
                Some(operands)
            }
        };
        if let Some(mut mode) = mode {
            mode.insert(0, id(function));
            self.words.module.execution_modes.push(dr::Instruction::new(Op::ExecutionMode, None, None, mode));
        }
        Ok(traps)
    }

    fn shape(&mut self, function: u32, value_type: Type) -> Rule<u32> {
        if let Some(found) = self.shapes.get(&(function, value_type.0)) {
            return Ok(*found);
        }
        let ir = self.shader.module.functions.get(function as usize).ok_or("a name stands for no function")?;
        let shape = self.words.shape_of(ir, value_type)?;
        self.shapes.insert((function, value_type.0), shape);
        Ok(shape)
    }

    fn shape_here(&mut self, value_type: Type) -> Rule<u32> {
        self.shape(self.body.index, value_type)
    }

    /// The descriptor set and binding SDL gives a resource, COMPILER_SPEC, The SPIR-V backend.
    fn binding_of(&self, binding: &Binding) -> (u32, u32) {
        let slots = &self.slots;
        // Beside its sampler, a texture of the separate form takes two.
        let sampled = if self.form == Form::Separate { slots.sampled * 2 } else { slots.sampled };
        let (resources, uniforms) = match self.shader.stage {
            Stage::Vertex => (0, 1),
            Stage::Fragment => (2, 3),
            Stage::Compute => (0, 2),
        };
        match binding {
            Binding::Sampler { slot, .. } if self.form == Form::Separate => (resources, slot * 2),
            Binding::Sampler { slot, .. } => (resources, *slot),
            Binding::Texture { slot, format: None, .. } => (resources, sampled + slot),
            Binding::Storage { slot, is_written: false, .. } => (resources, sampled + slots.textures + slot),
            Binding::Texture { slot, format: Some(_), .. } => (1, *slot),
            Binding::Storage { slot, is_written: true, .. } => (1, slots.written_textures + slot),
            Binding::Uniform { slot, .. } => (uniforms, *slot),
            Binding::Input(_) | Binding::Invocation | Binding::VertexIndex | Binding::InstanceIndex => (0, 0),
        }
    }

    fn resource_variable(&mut self, storage: StorageClass, type_id: u32, name: &str, at: (u32, u32)) -> u32 {
        let variable = self.words.variable(storage, type_id, None, name);
        self.words.decorate(variable, Decoration::DescriptorSet, &[literal(at.0)]);
        self.words.decorate(variable, Decoration::Binding, &[literal(at.1)]);
        variable
    }

    fn texture_type(&mut self, texture: Texture, format: Option<TexelFormat>) -> Rule<u32> {
        if !matches!(texture.lanes, 1 | 4) || !matches!(texture.class, Class::F32 | Class::U32 | Class::S32) {
            return Err(format!(
                "a texture of `{}x{}`: a texel is one or four lanes of f32, u32 or s32",
                texture.class.name(),
                texture.lanes
            ));
        }
        let (format, format_class) = match format {
            None => (ImageFormat::Unknown, texture.class),
            Some(TexelFormat::Rgba8Unorm) => (ImageFormat::Rgba8, Class::F32),
            Some(TexelFormat::Rgba8Snorm) => (ImageFormat::Rgba8Snorm, Class::F32),
            Some(TexelFormat::Rgba16Float) => (ImageFormat::Rgba16f, Class::F32),
            Some(TexelFormat::R32Float) => (ImageFormat::R32f, Class::F32),
            Some(TexelFormat::Rgba32Float) => (ImageFormat::Rgba32f, Class::F32),
            Some(TexelFormat::Rgba8Uint) => (ImageFormat::Rgba8ui, Class::U32),
            Some(TexelFormat::Rgba16Uint) => (ImageFormat::Rgba16ui, Class::U32),
            Some(TexelFormat::R32Uint) => (ImageFormat::R32ui, Class::U32),
            Some(TexelFormat::Rgba8Int) => (ImageFormat::Rgba8i, Class::S32),
            Some(TexelFormat::Rgba16Int) => (ImageFormat::Rgba16i, Class::S32),
            Some(TexelFormat::R32Int) => (ImageFormat::R32i, Class::S32),
        };
        if format_class != texture.class {
            return Err(format!(
                "a texture of `{}` states a format of `{}`",
                texture.class.name(),
                format_class.name()
            ));
        }
        let sampled = self.words.class_type(texture.class)?;
        let dimensions = if texture.is_volume { Dim::Dim3D } else { Dim::Dim2D };
        let use_word = if format == ImageFormat::Unknown { 1 } else { 2 };
        let key = vec![sampled, dimensions as u32, use_word, format as u32];
        let operands = vec![
            id(sampled),
            dr::Operand::Dim(dimensions),
            literal(0),
            literal(0),
            literal(0),
            literal(use_word),
            dr::Operand::ImageFormat(format),
        ];
        Ok(self.words.global(Op::TypeImage, None, key, operands))
    }

    fn sampled_type(&mut self, image: u32) -> u32 {
        self.words.global(Op::TypeSampledImage, None, vec![image], vec![id(image)])
    }

    /// Declares what the entry's parameter is bound to and gives the place or value its IR reads.
    fn resource_declare(&mut self, name: &str, binding: &Binding) -> Rule<Place> {
        let at = self.binding_of(binding);
        let index = self.resources.len() as u32;
        let (variable, sampler, kind, place) = match binding {
            Binding::Uniform { value, .. } => {
                self.uniform_check(*value, name)?;
                let shape = self.shape_here(*value)?;
                let block = self.words.block_type(shape, false, Decoration::Block, false)?;
                let variable = self.resource_variable(StorageClass::Uniform, block, name, at);
                let zero = self.words.unsigned(0);
                let memory = Memory {
                    variable,
                    storage: StorageClass::Uniform,
                    resource: Some(index),
                    steps: vec![Step::Id(zero)],
                    shape,
                };
                (variable, None, ResourceKind::Uniform, Place::Memory(memory))
            }
            Binding::Storage { element, is_written, .. } => {
                let shape = self.shape_here(*element)?;
                let block = self.words.block_type(shape, true, Decoration::BufferBlock, !is_written)?;
                let variable = self.resource_variable(StorageClass::Uniform, block, name, at);
                (variable, None, ResourceKind::List { shape, is_written: *is_written }, Place::List(index))
            }
            Binding::Sampler { texture, .. } => {
                let image = self.texture_type(*texture, None)?;
                let kind = ResourceKind::Texture { texture: *texture, binding: TextureBinding::Sampled, format: None };
                if self.form == Form::Combined {
                    let combined = self.sampled_type(image);
                    let variable = self.resource_variable(StorageClass::UniformConstant, combined, name, at);
                    (variable, None, kind, Place::Texture(index))
                } else {
                    let variable = self.resource_variable(StorageClass::UniformConstant, image, name, at);
                    let sampler = self.words.global(Op::TypeSampler, None, Vec::new(), Vec::new());
                    let sampler_name = format!("{name}_sampler");
                    let next = (at.0, at.1 + 1);
                    let sampler = self.resource_variable(StorageClass::UniformConstant, sampler, &sampler_name, next);
                    (variable, Some(sampler), kind, Place::Texture(index))
                }
            }
            Binding::Texture { texture, format, .. } => {
                let image = self.texture_type(*texture, *format)?;
                let variable = self.resource_variable(StorageClass::UniformConstant, image, name, at);
                let binding = if format.is_some() { TextureBinding::Written } else { TextureBinding::Fetched };
                let kind = ResourceKind::Texture { texture: *texture, binding, format: *format };
                (variable, None, kind, Place::Texture(index))
            }
            Binding::Input(_) | Binding::Invocation | Binding::VertexIndex | Binding::InstanceIndex => {
                return Err(format!("`{name}` is a stage input and no resource"));
            }
        };
        self.resources.push(Resource { name: name.to_owned(), variable, sampler, kind });
        Ok(place)
    }

    /// Holds what stands at `path`, a uniform or a field of one, to the rules of its memory. Vulkan 1.0 lays a uniform
    /// out by std140, whose arrays step by 16 bytes and whose structs are aligned to 16.
    fn uniform_check(&mut self, value_type: Type, path: &str) -> Rule<()> {
        let shape = self.shape_here(value_type)?;
        let (class, stride) = match self.words.shapes[shape as usize] {
            Shape::Lanes(class, _) => (Some(class), None),
            Shape::Array { stride, .. } => (None, Some(stride)),
            Shape::Struct { .. } => (None, None),
        };
        if let Some(class) = class {
            if class.is_boolean() || class.bits() < 32 {
                return Err(format!(
                    "`{path}` is a `{}`, and a buffer holds none: read a `u32`, whose bytes `gpu.ubyte4_norm_unpack` \
                     gives",
                    class.name()
                ));
            }
            return Ok(());
        }
        if let Some(stride) = stride.filter(|stride| stride % 16 != 0) {
            return Err(format!(
                "`{path}` holds an array or matrix whose elements stand {stride} bytes apart, and a uniform's stand a \
                 multiple of 16 apart: make them `f32x4[n]`, `u32x4[n]` or `s32x4[n]`"
            ));
        }
        for member in self.members_named(value_type)? {
            // An element has its array's name, and so have the items of a `T[n]`, whose field no program writes.
            let member_shape = self.shape_here(member.value_type)?;
            let is_items = matches!(self.words.shapes[member_shape as usize], Shape::Array { .. });
            let member_path = match member.name {
                Some(name) if stride.is_none() && !is_items => format!("{path}.{name}"),
                _ => path.to_owned(),
            };
            let offset = member.offset;
            if stride.is_none() && member.value_type.as_lanes().is_none() && offset % 16 != 0 {
                return Err(format!(
                    "`{member_path}` stands at byte {offset}, and a uniform's struct or array at a multiple of 16: mark \
                     its struct `@gpu.layout(.std140)`"
                ));
            }
            self.uniform_check(member.value_type, &member_path)?;
        }
        Ok(())
    }

    /// The fields of an aggregate of the function being written that hold bytes, in order, as the program names them.
    fn members_named(&self, value_type: Type) -> Rule<Vec<NamedMember>> {
        let function = self.body.function;
        let layout = function.layout(value_type).ok_or("a type names no layout of its function")?;
        let is_named = |name: &&StructName| name.function == self.body.index && name.value_type == value_type;
        let names = self.shader.names.iter().find(is_named).map_or(&[][..], |name| name.fields.as_slice());
        let mut members = Vec::with_capacity(layout.field_count as usize);
        for index in 0..layout.field_count {
            let field = function.field(layout, index).ok_or("a layout's field lies outside `extra`")?;
            if !field.field_type.is_void() {
                let name = names.get(index as usize).cloned();
                members.push(NamedMember { name, value_type: field.field_type, offset: field.offset });
            }
        }
        Ok(members)
    }

    fn builtin_variable(&mut self, storage: StorageClass, builtin: BuiltIn, type_id: u32, name: &str) -> u32 {
        let variable = self.words.variable(storage, type_id, None, name);
        self.words.decorate(variable, Decoration::BuiltIn, &[dr::Operand::BuiltIn(builtin)]);
        self.interface.push(variable);
        variable
    }

    fn invocation_variable(&mut self) -> Rule<u32> {
        if let Some(found) = self.invocation {
            return Ok(found);
        }
        let type_id = self.words.lanes_type(Class::U32, 3)?;
        let variable = self.builtin_variable(StorageClass::Input, BuiltIn::GlobalInvocationId, type_id, "invocation");
        self.invocation = Some(variable);
        Ok(variable)
    }

    /// The variables of a stage's input or output, one for each scalar or vector of the shape in order.
    fn stage_variables(
        &mut self,
        value_type: Type,
        marks: &[Mark],
        name: &str,
        storage: StorageClass,
    ) -> Rule<Vec<StageVariable>> {
        let is_output = storage == StorageClass::Output;
        let mark = |index: usize| marks.get(index).copied().unwrap_or(Mark::Location);
        let mut parts: Vec<StagePart> = Vec::new();
        let shape = self.shape_here(value_type)?;
        match self.words.shapes[shape as usize].clone() {
            Shape::Struct { fields, .. } => {
                let members = self.members_named(value_type)?;
                for (index, ((_, field), member)) in fields.iter().zip(members).enumerate() {
                    let field_name = member.name.unwrap_or_else(|| index.to_string());
                    parts.push(StagePart { shape: *field, mark: mark(index), field_name: Some(field_name) });
                }
            }
            _ => parts.push(StagePart { shape, mark: mark(0), field_name: None }),
        }
        let stage = self.shader.stage;
        let mut location = 0;
        let mut variables = Vec::new();
        for StagePart { shape, mark, field_name } in parts {
            // As the program names the part, for an error alone.
            let path = || match &field_name {
                Some(field_name) if is_output => format!("`{field_name}` of the result"),
                Some(field_name) => format!("`{name}.{field_name}`"),
                None if is_output => "the result".to_owned(),
                None => format!("`{name}`"),
            };
            let Shape::Lanes(class, lanes) = self.words.shapes[shape as usize] else {
                return Err(format!("{} holds an aggregate, and a stage gives and takes scalars and vectors", path()));
            };
            if class.is_boolean() || class.bits() == 64 {
                return Err(format!("{} is of `{}`, which no stage gives or takes", path(), class.name()));
            }
            let type_id = self.words.lanes_type(class, lanes)?;
            let is_position = mark == Mark::Position;
            if is_position && (class, lanes) != (Class::F32, 4) {
                return Err(format!("{} is a position and no `f32x4`", path()));
            }
            let variable_name = field_name.as_ref().map(|field_name| format!("{name}_{field_name}"));
            let name = variable_name.as_deref().unwrap_or(name);
            let variable = match (mark, stage, is_output) {
                (Mark::Position, Stage::Vertex, true) => {
                    let variable = self.builtin_variable(storage, BuiltIn::Position, type_id, name);
                    // Two pipelines that compute it alike give the same bits, however a device fuses and rearranges.
                    self.words.decorate(variable, Decoration::Invariant, &[]);
                    variable
                }
                (Mark::Position, Stage::Fragment, false) => {
                    self.builtin_variable(storage, BuiltIn::FragCoord, type_id, name)
                }
                (Mark::Target(target), Stage::Fragment, true) => {
                    let variable = self.words.variable(storage, type_id, None, name);
                    self.words.decorate(variable, Decoration::Location, &[literal(target)]);
                    self.interface.push(variable);
                    variable
                }
                (Mark::Location, Stage::Vertex, _) | (Mark::Location, Stage::Fragment, false) => {
                    let variable = self.words.variable(storage, type_id, None, name);
                    self.words.decorate(variable, Decoration::Location, &[literal(location)]);
                    location += 1;
                    if stage == Stage::Fragment && !class.is_float() {
                        self.words.decorate(variable, Decoration::Flat, &[]);
                    }
                    self.interface.push(variable);
                    variable
                }
                _ => return Err(format!("{} has no place in this stage", path())),
            };
            variables.push(StageVariable { variable, type_id });
        }
        Ok(variables)
    }

    fn entry_write(&mut self) -> Rule<Written> {
        let shader = self.shader;
        let function = entry_function(shader)?;
        let mut body = Body::empty(function);
        body.index = shader.entry;
        body.is_entry = true;
        self.body = body;
        self.body_prepare()?;
        self.body.result_type = self.words.class_type(Class::Void)?;
        if function.result.is_void() != shader.result.is_empty() {
            return Err("the entry's result has marks where it gives nothing, or none where it gives one".to_owned());
        }
        if !function.result.is_void() {
            if shader.stage == Stage::Compute {
                return Err("a compute entry gives no result".to_owned());
            }
            self.outputs = self.stage_variables(function.result, &shader.result, "out", StorageClass::Output)?;
        }
        let start = self.words.id_new();
        self.label_begin(start);
        for (index, parameter) in shader.parameters.iter().enumerate() {
            let value_type = Type(function.parameters()[index]);
            let value = self.parameter_value(index as u32);
            match &parameter.binding {
                Binding::Input(marks) => {
                    let shape = self.shape_here(value_type)?;
                    let inputs = self.stage_variables(value_type, marks, &parameter.name, StorageClass::Input)?;
                    let mut parts = Vec::with_capacity(inputs.len());
                    for StageVariable { variable, type_id } in inputs {
                        parts.push(self.op_ids(Op::Load, type_id, &[variable]));
                    }
                    let type_id = self.words.shape_type(shape, false)?;
                    if value_type.as_layout().is_some() {
                        let whole = self.op_ids(Op::CompositeConstruct, type_id, &parts);
                        self.parameter_place(value, shape, whole, &parameter.name)?;
                    } else {
                        self.define(value, parts[0], type_id);
                    }
                }
                Binding::Invocation => {
                    if shader.stage != Stage::Compute || value_type != Type::vector(Class::U32, 3) {
                        return Err(format!("`{}` is no invocation id: a `u32x3` of a compute entry", parameter.name));
                    }
                    let variable = self.invocation_variable()?;
                    let type_id = self.words.lanes_type(Class::U32, 3)?;
                    let loaded = self.op_ids(Op::Load, type_id, &[variable]);
                    self.define(value, loaded, type_id);
                }
                Binding::VertexIndex | Binding::InstanceIndex => {
                    if shader.stage != Stage::Vertex || value_type != Type::class(Class::U32) {
                        return Err(format!("`{}` counts vertices: a `u32` of a vertex entry", parameter.name));
                    }
                    let is_vertex = parameter.binding == Binding::VertexIndex;
                    let builtin = if is_vertex { BuiltIn::VertexIndex } else { BuiltIn::InstanceIndex };
                    let type_id = self.words.class_type(Class::U32)?;
                    let variable = self.builtin_variable(StorageClass::Input, builtin, type_id, &parameter.name);
                    let loaded = self.op_ids(Op::Load, type_id, &[variable]);
                    self.define(value, loaded, type_id);
                }
                binding => {
                    let place = self.resource_declare(&parameter.name, binding)?;
                    self.body.places.insert(value, place);
                }
            }
        }
        self.body_write(Vec::new())
    }

    // --------------------------------------------------------------------------------------------------- bodies

    fn parameter_value(&self, index: u32) -> Value {
        Value::argument(self.body.function.blocks[0].arguments_start + index)
    }

    /// An aggregate parameter: its address in the IR is a variable that holds it.
    fn parameter_place(&mut self, value: Value, shape: u32, whole: u32, name: &str) -> Rule<()> {
        let memory = self.variable_memory(shape, name)?;
        self.store_ids(memory.variable, whole);
        self.body.places.insert(value, Place::Memory(memory));
        Ok(())
    }

    fn variable_memory(&mut self, shape: u32, name: &str) -> Rule<Memory> {
        let type_id = self.words.shape_type(shape, false)?;
        let variable = self.variable_new(type_id, name);
        Ok(Memory { variable, storage: StorageClass::Function, resource: None, steps: Vec::new(), shape })
    }

    fn body_prepare(&mut self) -> Rule<()> {
        let function = self.body.function;
        let regions = &self.shader.regions[self.body.index as usize];
        let tree = Tree::new(function, regions, |block| self.is_plain(function, block))?;
        let count = tree.nodes.len();
        self.body.labels = function.blocks.iter().map(|_| self.words.id_new()).collect();
        let owns_merge = |node: &super::regions::Node| {
            let around = match node.parent {
                NODE_NONE => function.blocks.len() as u32,
                parent => tree.nodes[parent as usize].content_end,
            };
            node.region.merge < around
        };
        self.body.entered = vec![false; function.blocks.len()];
        for node in &tree.nodes {
            let label = if owns_merge(node) {
                self.body.entered[node.region.merge as usize] = true;
                self.body.labels[node.region.merge as usize]
            } else {
                self.words.id_new()
            };
            self.body.merges.push(label);
            let again = if node.content_end < node.region.end {
                self.body.labels[node.content_end as usize]
            } else {
                self.words.id_new()
            };
            self.body.continues.push(again);
        }
        self.body.landings = vec![BTreeSet::new(); count];
        self.body.tree = tree;
        Ok(())
    }

    /// Writes the body after its parameters and adds the function to the module.
    fn body_write(&mut self, parameters: Vec<dr::Instruction>) -> Rule<Written> {
        let first = self.body.labels[0];
        self.jump(first);
        let block_count = self.body.function.blocks.len() as u32;
        self.sequence(NODE_NONE, 0, block_count)?;
        if self.body.is_open {
            self.close(Op::Unreachable, Vec::new());
        }
        let index = self.body.index;
        let function = self.words.id_new();
        let mut ids = Vec::with_capacity(parameters.len());
        ids.extend(parameters.iter().filter_map(|parameter| parameter.result_type));
        let function_type = self.words.function_type(self.body.result_type, &ids);
        let name = if self.body.is_entry { self.shader.name.clone() } else { self.function_name(index) };
        self.words.name(function, &name);
        // A later one first, so none moves the place of another.
        let mut insertions = std::mem::take(&mut self.body.insertions);
        insertions.sort_by_key(|(block, at, _)| std::cmp::Reverse((*block, *at)));
        for (block, at, instruction) in insertions {
            self.body.blocks[block as usize].instructions.insert(at as usize, instruction);
        }
        let variables = std::mem::take(&mut self.body.variables);
        self.body.blocks[0].instructions.splice(0..0, variables);
        self.words.module.functions.push(dr::Function {
            def: Some(dr::Instruction::new(
                Op::Function,
                Some(self.body.result_type),
                Some(function),
                vec![dr::Operand::FunctionControl(FunctionControl::NONE), id(function_type)],
            )),
            end: Some(dr::Instruction::new(Op::FunctionEnd, None, None, Vec::new())),
            parameters,
            blocks: std::mem::take(&mut self.body.blocks),
        });
        Ok(Written { function, traps: self.body.traps })
    }

    /// Writes the blocks `from..to` of the region `node`, in order.
    fn sequence(&mut self, node: u32, from: u32, to: u32) -> Rule<()> {
        let mut block = from;
        while block < to {
            self.body.context = node;
            if let Some(child) = self.body.tree.child(node, block, false) {
                self.position_enter(block);
                self.region_enter(child)?;
                block = self.body.tree.nodes[child as usize].region.end;
                continue;
            }
            self.position_enter(block);
            self.block_write(block)?;
            block = match self.body.tree.child(node, block, true) {
                Some(child) if self.body.is_open => {
                    self.selection_enter(child)?;
                    self.body.tree.nodes[child as usize].region.end
                }
                Some(child) => {
                    // The block ended before its choice, so nothing reaches the region: an unreachable copy keeps the
                    // merge its later blocks name.
                    let label = self.words.id_new();
                    self.label_begin(label);
                    self.selection_enter(child)?;
                    self.body.tree.nodes[child as usize].region.end
                }
                None => {
                    if self.body.is_open {
                        self.terminator(block)?;
                    }
                    block + 1
                }
            };
        }
        self.body.context = node;
        Ok(())
    }

    /// Opens the block at `block` unless the merge or the region before it runs into it.
    fn position_enter(&mut self, block: u32) {
        if !self.body.is_open {
            let label = self.body.labels[block as usize];
            self.label_begin(label);
        }
    }

    fn region_enter(&mut self, node: u32) -> Rule<()> {
        let around = self.body.context;
        let nodes = self.body.tree.nodes[node as usize];
        let reset = self.position();
        let mut reset_again = None;
        let inside = self.words.id_new();
        let merge = self.body.merges[node as usize];
        let is_loop = nodes.region.kind == RegionKind::Loop;
        let header = self.words.id_new();
        let again = self.body.continues[node as usize];
        if is_loop {
            self.jump(header);
            self.label_begin(header);
            self.effect(Op::LoopMerge, vec![id(merge), id(again), dr::Operand::LoopControl(LoopControl::NONE)]);
            self.jump(inside);
        } else {
            self.selection_merge(merge);
            let zero = self.words.unsigned(0);
            self.close(Op::Switch, vec![id(zero), id(inside)]);
        }
        self.label_begin(inside);
        if is_loop {
            reset_again = Some(self.position());
        }
        self.sequence_inside(node)?;
        if is_loop {
            if nodes.content_end < nodes.region.end {
                self.body.context = node;
                self.label_begin(again);
                self.block_write(nodes.content_end)?;
                let last = self.block_last(nodes.content_end)?;
                let edges = self.edges(&last)?;
                self.arguments_store(&edges[0])?;
            } else {
                self.label_begin(again);
            }
            self.jump(header);
        }
        self.region_leave(node, around, reset, reset_again)
    }

    /// The region's blocks; its first one may begin a region of its own at the same place.
    fn sequence_inside(&mut self, node: u32) -> Rule<()> {
        let region = self.body.tree.nodes[node as usize];
        self.sequence(node, region.content, region.content_end)?;
        if self.body.is_open {
            return Err(format!("the region at block {} runs out of its end", region.region.start));
        }
        Ok(())
    }

    /// Opens the region's merge, tests the flags of the exits that only pass through it, and goes on to the block after
    /// the region.
    fn region_leave(&mut self, node: u32, around: u32, reset: (u32, u32), reset_again: Option<(u32, u32)>) -> Rule<()> {
        self.body.context = around;
        for (is_continue, at) in [(false, Some(reset)), (true, reset_again)] {
            if let (Some(flag), Some((block, at))) = (self.body.flags.get(&(node, is_continue)).copied(), at) {
                let value = self.words.constant(Class::B1, 0)?;
                let store = dr::Instruction::new(Op::Store, None, None, vec![id(flag), id(value)]);
                self.body.insertions.push((block, at, store));
            }
        }
        let merge = self.body.merges[node as usize];
        self.label_begin(merge);
        for (target, is_continue) in std::mem::take(&mut self.body.landings[node as usize]) {
            let label = self.exit_label(target, is_continue, None)?;
            let flag = self.body.flags[&(target, is_continue)];
            let boolean = self.words.class_type(Class::B1)?;
            let is_set = self.op_ids(Op::Load, boolean, &[flag]);
            let rest = self.words.id_new();
            if self.form == Form::Separate {
                // naga takes a case whose last branch leaves on both sides for one that falls through.
                self.selection_merge(rest);
            }
            self.choose(is_set, label, rest);
            self.label_begin(rest);
        }
        let region = self.body.tree.nodes[node as usize].region;
        if region.merge == super::BLOCK_NONE {
            match self.case_merge(around) {
                Some(merge) if self.form == Form::Separate => self.jump(merge),
                _ => self.close(Op::Unreachable, Vec::new()),
            }
        } else if merge != self.body.labels[region.merge as usize] {
            // An outer region ends at the same block, which carries the label.
            let label = match self.body.tree.target(around, region.merge)? {
                Target::Inside(block) => self.body.labels[block as usize],
                Target::Break(target) => self.exit_label(target, false, None)?,
                Target::Continue(target) => self.exit_label(target, true, None)?,
            };
            self.jump(label);
        }
        Ok(())
    }

    /// The merge of `region` where it is written as a switch. naga takes a case that ends in a choice both of whose
    /// arms leave for one that falls through, so the block after the choice, which nothing reaches, branches there.
    fn case_merge(&self, region: u32) -> Option<u32> {
        let node = self.body.tree.nodes.get(region as usize)?;
        (node.breakable && node.region.kind != RegionKind::Loop).then(|| self.body.merges[region as usize])
    }

    /// The label an exit out of the current region to `target`'s merge, or its next iteration, branches to. Where
    /// SPIR-V allows no such branch it is the merge of the nearest region it may leave, and `flag` says how the exit
    /// marks itself: `None` when it has.
    fn exit_label(&mut self, target: u32, is_continue: bool, flag: Option<u32>) -> Rule<u32> {
        let mut node = self.body.context;
        let mut stop = None;
        let mut crosses_loop = false;
        while node != target {
            if node == NODE_NONE {
                return Err("an exit leaves a region it does not stand in".to_owned());
            }
            let around = &self.body.tree.nodes[node as usize];
            if around.breakable && stop.is_none() {
                stop = Some(node);
            }
            crosses_loop |= around.region.kind == RegionKind::Loop;
            node = around.parent;
        }
        let direct = if is_continue { self.body.continues[target as usize] } else { self.body.merges[target as usize] };
        let Some(stop) = stop.filter(|_| !is_continue || crosses_loop) else { return Ok(direct) };
        self.body.landings[stop as usize].insert((target, is_continue));
        if !self.body.flags.contains_key(&(target, is_continue)) {
            let boolean = self.words.class_type(Class::B1)?;
            let variable = self.variable_new(boolean, if is_continue { "continues" } else { "leaves" });
            self.body.flags.insert((target, is_continue), variable);
        }
        if let Some(value) = flag {
            let variable = self.body.flags[&(target, is_continue)];
            self.store_ids(variable, value);
        }
        Ok(self.body.merges[stop as usize])
    }

    /// Stores what the edge passes and gives the label it branches to; `taken` is true when it is taken.
    fn edge_label(&mut self, edge: &Edge<'_>, taken: u32) -> Rule<u32> {
        self.arguments_store(edge)?;
        match self.body.tree.target(self.body.context, edge.block)? {
            Target::Inside(block) => {
                if std::mem::replace(&mut self.body.entered[block as usize], true) {
                    return Err(format!("block {block} is entered twice and no region ends there"));
                }
                Ok(self.body.labels[block as usize])
            }
            Target::Break(node) => self.exit_label(node, false, Some(taken)),
            Target::Continue(node) => self.exit_label(node, true, Some(taken)),
        }
    }

    fn arguments_store(&mut self, edge: &Edge<'_>) -> Rule<()> {
        let start = self.body.function.blocks[edge.block as usize].arguments_start;
        let mut values = Vec::with_capacity(edge.arguments.len());
        for argument in edge.arguments {
            values.push(self.value(Value(*argument))?);
        }
        for (index, value) in values.into_iter().enumerate() {
            let variable = self.argument_variable(start + index as u32)?;
            self.store_ids(variable, value);
        }
        Ok(())
    }

    fn argument_variable(&mut self, argument: u32) -> Rule<u32> {
        if let Some(found) = self.body.arguments.get(&argument) {
            return Ok(*found);
        }
        let shape = self.shape_here(Type(self.body.function.extra[argument as usize]))?;
        let type_id = self.words.shape_type(shape, false)?;
        let variable = self.variable_new(type_id, "");
        self.body.arguments.insert(argument, variable);
        Ok(variable)
    }

    fn block_last(&self, block: u32) -> Rule<Instruction> {
        let block = &self.body.function.blocks[block as usize];
        let last = self.body.function.instruction(block.instructions_start + block.instruction_count - 1);
        last.copied().ok_or_else(|| "a block has no last instruction".to_owned())
    }

    fn edges(&self, instruction: &Instruction) -> Rule<Vec<Edge<'shader>>> {
        self.body.function.edges(instruction).ok_or_else(|| "an edge lies outside `extra`".to_owned())
    }

    /// Names the source of the instruction at `at` for what follows it, when it has a site.
    fn line_write(&mut self, at: u32) {
        let function = self.body.function;
        let (Some(site), Some(path), true) = (function.site(at), function.path, self.shader.has_lines) else { return };
        let path = self.shader.module.symbols.text(path);
        let file = match self.files.get(&path) {
            Some(found) => *found,
            None => {
                let file = self.words.id_new();
                let text = vec![dr::Operand::LiteralString(path.clone())];
                self.words.module.debug_string_source.push(dr::Instruction::new(Op::String, None, Some(file), text));
                self.files.insert(path, file);
                file
            }
        };
        self.effect(Op::Line, vec![id(file), literal(site.line), literal(site.column)]);
    }

    /// The block's arguments and all its instructions but the last.
    fn block_write(&mut self, index: u32) -> Rule<()> {
        let function = self.body.function;
        let block = function.blocks[index as usize];
        if block.cleanup_of != CLEANUP_NONE && block.argument_count > 0 {
            assert!(index > 0, "a cleanup begins no function");
        }
        if index > 0 {
            for argument in block.arguments_start..block.arguments_start + block.argument_count {
                let variable = self.argument_variable(argument)?;
                let shape = self.shape_here(Type(function.extra[argument as usize]))?;
                let type_id = self.words.shape_type(shape, false)?;
                let loaded = self.op_ids(Op::Load, type_id, &[variable]);
                self.define(Value::argument(argument), loaded, type_id);
            }
        }
        for at in block.instructions_start..block.instructions_start + block.instruction_count - 1 {
            if !self.body.is_open {
                break;
            }
            if let Some(last) = self.path.last_mut() {
                last.1 = Some(at);
            }
            let instruction = function.instructions[at as usize];
            self.line_write(at);
            self.instruction(Value(at), &instruction)?;
        }
        if let Some(last) = self.path.last_mut() {
            last.1 = Some(block.instructions_start + block.instruction_count - 1);
        }
        Ok(())
    }

    /// A choice that opens a region: its arms are blocks of the region, and an edge that passes values or leaves at
    /// once goes through a block of its own.
    fn selection_enter(&mut self, node: u32) -> Rule<()> {
        let around = self.body.context;
        let region = self.body.tree.nodes[node as usize];
        let last = self.block_last(region.region.start)?;
        let function = self.body.function;
        let edges = self.edges(&last)?;
        let selector_value = Value(last.operands[0]);
        let condition = self.value(selector_value)?;
        let as_switch = region.region.kind == RegionKind::Switch || region.breakable;
        let mut cases: Vec<dr::Operand> = Vec::new();
        let mut selector = condition;
        if as_switch {
            let class = match last.opcode {
                Opcode::Switch => {
                    function.value_type(selector_value).and_then(Type::as_class).ok_or("a switch reads no scalar")?
                }
                _ => Class::B1,
            };
            if class.is_boolean() {
                let (one, zero) = (self.words.unsigned(1), self.words.unsigned(0));
                let unsigned = self.words.class_type(Class::U32)?;
                selector = self.op_ids(Op::Select, unsigned, &[condition, one, zero]);
            }
            let values = match last.opcode {
                Opcode::Switch => function.switch_values(&last).ok_or("a switch's cases lie outside `extra`")?,
                _ => vec![0],
            };
            for value in values {
                cases.push(if class.bits() == 64 {
                    dr::Operand::LiteralBit64(value as u64)
                } else {
                    let word = match class {
                        Class::S8 => i32::from(value as i8) as u32,
                        Class::S16 => i32::from(value as i16) as u32,
                        _ => value as u32,
                    };
                    literal(word)
                });
            }
        }
        let reset = self.position();
        self.body.context = node;
        let mut labels: Vec<u32> = Vec::with_capacity(edges.len());
        let mut through: Vec<(u32, Edge<'shader>)> = Vec::new();
        let mut arms: BTreeMap<u32, u32> = BTreeMap::new();
        for edge in &edges {
            let target = self.body.tree.target(node, edge.block)?;
            let arm = arms.get(&edge.block).copied().filter(|_| edge.arguments.is_empty());
            let label = match (target, arm) {
                (_, Some(label)) => label,
                (Target::Inside(block), None) if edge.arguments.is_empty() => {
                    if std::mem::replace(&mut self.body.entered[block as usize], true) {
                        return Err(format!("block {block} is entered twice and no region ends there"));
                    }
                    self.body.labels[block as usize]
                }
                (Target::Break(target), None) if target == node && edge.arguments.is_empty() => {
                    self.body.merges[node as usize]
                }
                _ => {
                    let label = self.words.id_new();
                    through.push((label, *edge));
                    label
                }
            };
            if edge.arguments.is_empty() {
                arms.insert(edge.block, label);
            }
            labels.push(label);
        }
        let merge = self.body.merges[node as usize];
        self.selection_merge(merge);
        if as_switch {
            // A branch's first edge is the one taken when true, and case 0 is the other.
            let mut operands = vec![id(selector), id(labels[0])];
            for (value, label) in cases.into_iter().zip(&labels[1..]) {
                operands.extend([value, id(*label)]);
            }
            self.close(Op::Switch, operands);
        } else {
            self.choose(condition, labels[0], labels[1]);
        }
        for (label, edge) in through {
            self.label_begin(label);
            let taken = self.words.constant(Class::B1, 1)?;
            let label = self.edge_label(&edge, taken)?;
            self.jump(label);
        }
        self.sequence_inside(node)?;
        self.region_leave(node, around, reset, None)
    }

    /// The last instruction of a block that opens no region.
    fn terminator(&mut self, block: u32) -> Rule<()> {
        let function = self.body.function;
        let last = self.block_last(block)?;
        let at =
            function.blocks[block as usize].instructions_start + function.blocks[block as usize].instruction_count - 1;
        match last.opcode {
            Opcode::Jump => {
                let edges = self.edges(&last)?;
                let taken = self.words.constant(Class::B1, 1)?;
                let label = self.edge_label(&edges[0], taken)?;
                self.jump(label);
            }
            Opcode::Branch => self.branch_out(&last)?,
            Opcode::Return => {
                let value = Value(last.operands[0]);
                self.return_write((value != Value::NONE).then_some(value))?;
            }
            Opcode::Trap => {
                let (kind, _) = function.trap(&last).ok_or("a trap names no kind")?;
                self.trap_write(kind, at)?;
            }
            Opcode::Switch => return Err("a switch stands outside its region".to_owned()),
            _ => return Err(format!("a shader has no `{}`", last.opcode)),
        }
        Ok(())
    }

    /// A `branch` that opens no region: at least one of its edges leaves one, which SPIR-V needs no merge for.
    fn branch_out(&mut self, last: &Instruction) -> Rule<()> {
        let edges = self.edges(last)?;
        let condition = self.value(Value(last.operands[0]))?;
        let context = self.body.context;
        let boolean = self.words.class_type(Class::B1)?;
        if edges[0].block == edges[1].block {
            // Both go one way, so only what they pass is chosen.
            let start = self.body.function.blocks[edges[0].block as usize].arguments_start;
            for (index, (then, otherwise)) in edges[0].arguments.iter().zip(edges[1].arguments).enumerate() {
                let value_type = Type(self.body.function.extra[start as usize + index]);
                let (then, otherwise) = (self.value(Value(*then))?, self.value(Value(*otherwise))?);
                let (class, lanes) = value_type.as_lanes().ok_or("a block takes an aggregate")?;
                let chosen = self.choose_lanes(class, lanes, condition, then, otherwise)?;
                let variable = self.argument_variable(start + index as u32)?;
                self.store_ids(variable, chosen);
            }
            let taken = self.words.constant(Class::B1, 1)?;
            let label = self.edge_label(&Edge { block: edges[0].block, arguments: &[] }, taken)?;
            self.jump(label);
            return Ok(());
        }
        let leaves =
            |tree: &Tree, block: u32| Ok::<bool, String>(!matches!(tree.target(context, block)?, Target::Inside(_)));
        if !leaves(&self.body.tree, edges[0].block)? && !leaves(&self.body.tree, edges[1].block)? {
            return Err("a branch opens no region and leaves none".to_owned());
        }
        let opposite = self.op_ids(Op::LogicalNot, boolean, &[condition]);
        let then = self.edge_label(&edges[0], condition)?;
        let otherwise = self.edge_label(&edges[1], opposite)?;
        self.choose(condition, then, otherwise);
        Ok(())
    }

    // --------------------------------------------------------------------------------------------------- values

    pub fn define(&mut self, value: Value, result: u32, type_id: u32) {
        let (block, after) = self.position();
        let definition = Definition { id: result, type_id, node: self.body.context, block, after, carrier: None };
        self.body.definitions.insert(value, definition);
    }

    /// A value held in 32 bits where the IR has 64: an index.
    fn define_narrowed(&mut self, value: Value, result: u32) -> Rule<()> {
        let type_id = self.words.class_type(Class::U32)?;
        self.define(value, result, type_id);
        self.body.narrowed.insert(value);
        Ok(())
    }

    /// The id of a value at this point: its own inside the region that computed it, elsewhere a load of its carrier.
    pub fn value(&mut self, value: Value) -> Rule<u32> {
        if self.body.narrowed.contains(&value) {
            return Err("a 64-bit integer in a shader needs `requires gpu.int64` at its entry".to_owned());
        }
        self.value_any(value)
    }

    fn value_any(&mut self, value: Value) -> Rule<u32> {
        let Some(definition) = self.body.definitions.get(&value).copied() else {
            let rule = if self.body.places.contains_key(&value) {
                "a shader has no pointer but to a bound resource"
            } else {
                "a value is read where nothing computed it"
            };
            return Err(rule.to_owned());
        };
        if self.body.tree.encloses(definition.node, self.body.context) {
            return Ok(definition.id);
        }
        let carrier = match definition.carrier {
            Some(carrier) => carrier,
            None => {
                let carrier = self.variable_new(definition.type_id, "");
                let store = dr::Instruction::new(Op::Store, None, None, vec![id(carrier), id(definition.id)]);
                self.body.insertions.push((definition.block, definition.after, store));
                if let Some(definition) = self.body.definitions.get_mut(&value) {
                    definition.carrier = Some(carrier);
                }
                carrier
            }
        };
        Ok(self.op_ids(Op::Load, definition.type_id, &[carrier]))
    }

    fn index_value(&mut self, value: Value) -> Rule<u32> {
        let result = self.value_any(value)?;
        if self.body.narrowed.contains(&value) || !self.words.is_wide {
            return Ok(result);
        }
        let unsigned = self.words.class_type(Class::U32)?;
        Ok(self.op_ids(Op::UConvert, unsigned, &[result]))
    }

    pub fn choose_lanes(&mut self, class: Class, lanes: u32, condition: u32, then: u32, otherwise: u32) -> Rule<u32> {
        let type_id = self.words.lanes_type(class, lanes)?;
        // `OpSelect` takes a scalar condition for vectors from SPIR-V 1.4 on.
        let condition = if lanes == 1 {
            condition
        } else {
            let booleans = self.words.lanes_type(Class::B1, lanes)?;
            self.op_ids(Op::CompositeConstruct, booleans, &vec![condition; lanes as usize])
        };
        Ok(self.op_ids(Op::Select, type_id, &[condition, then, otherwise]))
    }

    // --------------------------------------------------------------------------------------------------- places

    fn place(&self, value: Value) -> Rule<Place> {
        let place = self.body.places.get(&value).cloned();
        let place = place.ok_or("a shader has no pointer but to a bound resource")?;
        Ok(place)
    }

    /// What a place that may be a slot holds.
    fn place_held(&self, place: Place) -> Rule<Place> {
        match place {
            Place::Slot(slot) => {
                let held = self.body.slots.get(slot as usize).cloned().flatten();
                held.ok_or_else(|| "a resource is read before one is bound to its name".to_owned())
            }
            other => Ok(other),
        }
    }

    fn slot_bind(&mut self, slot: u32, place: Place) -> Rule<()> {
        let held = &mut self.body.slots[slot as usize];
        if held.as_ref().is_some_and(|held| *held != place) {
            return Err("a name stands for two resources, and a shader picks none at run time".to_owned());
        }
        *held = Some(place);
        Ok(())
    }

    fn pointer(&mut self, memory: &Memory) -> Rule<u32> {
        if memory.steps.is_empty() {
            return Ok(memory.variable);
        }
        let mut operands = vec![memory.variable];
        for step in &memory.steps {
            operands.push(match step {
                Step::Id(step) => *step,
                Step::Index(value) => self.index_value(*value)?,
            });
        }
        let pointee = self.words.shape_type(memory.shape, memory.resource.is_some())?;
        let type_id = self.words.pointer_type(memory.storage, pointee);
        Ok(self.op_ids(Op::AccessChain, type_id, &operands))
    }

    /// The parts of an aggregate's shape: each part's own shape.
    fn parts(&self, shape: u32) -> Vec<u32> {
        match &self.words.shapes[shape as usize] {
            Shape::Lanes(..) => Vec::new(),
            Shape::Struct { fields, .. } => fields.iter().map(|(_, field)| *field).collect(),
            Shape::Array { element, count, .. } => vec![*element; *count as usize],
        }
    }

    fn is_lanes(&self, shape: u32) -> bool {
        matches!(self.words.shapes[shape as usize], Shape::Lanes(..))
    }

    /// Reads a whole place, an aggregate out of a buffer part by part, since its type there is another.
    fn memory_load(&mut self, memory: &Memory) -> Rule<u32> {
        let type_id = self.words.shape_type(memory.shape, false)?;
        if memory.resource.is_none() || self.is_lanes(memory.shape) {
            let pointer = self.pointer(memory)?;
            return Ok(self.op_ids(Op::Load, type_id, &[pointer]));
        }
        let mut values = Vec::new();
        for part in self.memory_parts(memory) {
            values.push(self.memory_load(&part)?);
        }
        Ok(self.op_ids(Op::CompositeConstruct, type_id, &values))
    }

    fn memory_store(&mut self, memory: &Memory, value: u32) -> Rule<()> {
        if let Some(resource) = memory.resource
            && !matches!(self.resources[resource as usize].kind, ResourceKind::List { is_written: true, .. })
        {
            return Err(format!("`{}` is bound to be read", self.resources[resource as usize].name));
        }
        if memory.resource.is_none() || self.is_lanes(memory.shape) {
            let pointer = self.pointer(memory)?;
            self.store_ids(pointer, value);
            return Ok(());
        }
        for (index, part) in self.memory_parts(memory).into_iter().enumerate() {
            let type_id = self.words.shape_type(part.shape, false)?;
            let value = self.op(Op::CompositeExtract, type_id, vec![id(value), literal(index as u32)]);
            self.memory_store(&part, value)?;
        }
        Ok(())
    }

    fn memory_parts(&mut self, memory: &Memory) -> Vec<Memory> {
        let parts = self.parts(memory.shape);
        parts
            .into_iter()
            .enumerate()
            .map(|(index, shape)| {
                let mut part = memory.clone();
                part.steps.push(Step::Id(self.words.unsigned(index as u32)));
                part.shape = shape;
                part
            })
            .collect()
    }

    fn memory_of(&mut self, value: Value, value_type: Type) -> Rule<Memory> {
        let place = self.place(value)?;
        let shape = self.shape_here(value_type)?;
        let memory = match self.place_held(place)? {
            Place::Memory(memory) => memory,
            // A pointer to a slice's first element, read without an index.
            Place::Elements(resource) => {
                let zero = self.words_zero();
                self.element_memory(resource, Step::Id(zero))
            }
            _ => return Err("a resource is read as if it were a value".to_owned()),
        };
        if memory.shape != shape {
            return Err("memory is read as another type than it holds, which logical addressing cannot".to_owned());
        }
        Ok(memory)
    }

    fn words_zero(&mut self) -> u32 {
        self.words.unsigned(0)
    }

    fn element_memory(&mut self, resource: u32, index: Step) -> Memory {
        let zero = self.words_zero();
        let Resource { variable, kind, .. } = &self.resources[resource as usize];
        let shape = match kind {
            ResourceKind::List { shape, .. } => *shape,
            ResourceKind::Uniform | ResourceKind::Texture { .. } => panic!("only a storage buffer has elements"),
        };
        Memory {
            variable: *variable,
            storage: StorageClass::Uniform,
            resource: Some(resource),
            steps: vec![Step::Id(zero), index],
            shape,
        }
    }

    fn field_place(&mut self, instruction: &Instruction) -> Rule<Place> {
        let function = self.body.function;
        let base = self.place(Value(instruction.operands[0]))?;
        let layout = function.layout(instruction.type_word).ok_or("a field of no layout")?;
        let index = instruction.operands[1];
        let field = function.field(layout, index).ok_or("a layout has no such field")?;
        Ok(match self.place_held(base)? {
            Place::List(resource) if field.field_type == Type::class(Class::Pointer) => Place::ListStart(resource),
            Place::List(resource) => Place::ListCount(resource),
            Place::Memory(mut memory) => {
                let shape = self.shape_here(instruction.type_word)?;
                if shape != memory.shape {
                    return Err("a field is read out of another struct than stands there".to_owned());
                }
                let member = Words::member_index(function, layout, index).ok_or("a field of no bytes is read")?;
                let member_id = self.words.unsigned(member);
                memory.steps.push(Step::Id(member_id));
                memory.shape = self.parts(shape).get(member as usize).copied().ok_or("a struct has no such field")?;
                Place::Memory(memory)
            }
            _ => return Err("a field of a texture is read, which only its CPU run has".to_owned()),
        })
    }

    fn element_place(&mut self, instruction: &Instruction) -> Rule<Place> {
        let base = self.place(Value(instruction.operands[0]))?;
        let element = self.shape_here(instruction.type_word)?;
        let step = Step::Index(Value(instruction.operands[1]));
        let mut memory = match self.place_held(base)? {
            Place::Elements(resource) => {
                let memory = self.element_memory(resource, step);
                if memory.shape != element {
                    return Err("a slice is read as another type than it holds".to_owned());
                }
                return Ok(Place::Memory(memory));
            }
            Place::Memory(memory) => memory,
            _ => return Err("a resource has no elements".to_owned()),
        };
        let zero = self.words_zero();
        let known = self.constant_index(Value(instruction.operands[1]));
        match self.words.shapes[memory.shape as usize].clone() {
            Shape::Array { element: held, .. } if held == element => memory.steps.push(step),
            Shape::Lanes(class, lanes)
                if lanes > 1 && self.words.shapes[element as usize] == Shape::Lanes(class, 1) =>
            {
                memory.steps.push(step);
            }
            // An array of one element is a struct of one field, and its one index is 0.
            Shape::Struct { fields, .. } if fields == [(0, element)] => memory.steps.push(Step::Id(zero)),
            _ if memory.shape == element => {}
            // A matrix is a struct of its columns, of which only a constant picks one.
            Shape::Struct { fields, .. } if fields.iter().all(|(_, field)| *field == element) => {
                let column = known.filter(|&column| (column as usize) < fields.len());
                let column =
                    column.ok_or("a matrix's column is picked by an index that is no constant of its columns")?;
                memory.steps.push(Step::Id(self.words.unsigned(column)));
            }
            _ => return Err("an element is read out of what holds none of its type".to_owned()),
        }
        memory.shape = element;
        Ok(Place::Memory(memory))
    }

    /// The number an index is, `None` for one computed as the shader runs. The lowering turns an index of any integer
    /// type into a `u64`, so the number may stand under conversions, which keep it: a negative one is past every count.
    fn constant_index(&self, index: Value) -> Option<u32> {
        let function = self.body.function;
        let mut instruction = function.instruction(index.as_instruction()?)?;
        while matches!(instruction.opcode, Opcode::Bitcast | Opcode::Convert | Opcode::ConvertWrap) {
            instruction = function.instruction(Value(instruction.operands[0]).as_instruction()?)?;
        }
        if instruction.opcode != Opcode::Const {
            return None;
        }
        let bytes: Vec<u8> = function.constant(instruction.operands[0])?.bytes().collect();
        u32::try_from(bytes.iter().rev().fold(0u128, |bits, byte| bits << 8 | u128::from(*byte))).ok()
    }

    // --------------------------------------------------------------------------------------------- instructions

    fn instruction(&mut self, value: Value, instruction: &Instruction) -> Rule<()> {
        let function = self.body.function;
        let [first, second] = instruction.operands;
        match instruction.opcode {
            Opcode::Const => self.constant_write(value, instruction)?,
            Opcode::Field => {
                let place = self.field_place(instruction)?;
                self.body.places.insert(value, place);
            }
            Opcode::Element => {
                let place = self.element_place(instruction)?;
                self.body.places.insert(value, place);
            }
            Opcode::Local => {
                let shape = self.shape_here(instruction.type_word)?;
                let place = if self.words.is_reference(shape) {
                    self.body.slots.push(None);
                    Place::Slot(self.body.slots.len() as u32 - 1)
                } else {
                    Place::Memory(self.variable_memory(shape, "")?)
                };
                self.body.places.insert(value, place);
            }
            Opcode::Load => self.load_write(value, instruction)?,
            Opcode::Store => {
                if instruction.type_word == Type::class(Class::Pointer) {
                    let Place::Slot(slot) = self.place(Value(first))? else {
                        return Err("a shader stores no pointer".to_owned());
                    };
                    let held = self.place(Value(second))?;
                    let held = self.place_held(held)?;
                    return self.slot_bind(slot, held);
                }
                let memory = self.memory_of(Value(first), instruction.type_word)?;
                let stored = self.value(Value(second))?;
                self.memory_store(&memory, stored)?;
            }
            Opcode::Copy => {
                if let Place::Slot(slot) = self.place(Value(first))? {
                    let held = self.place(Value(second))?;
                    let held = self.place_held(held)?;
                    return self.slot_bind(slot, held);
                }
                let from = self.memory_of(Value(second), instruction.type_word)?;
                let to = self.memory_of(Value(first), instruction.type_word)?;
                let whole = self.memory_load(&from)?;
                self.memory_store(&to, whole)?;
            }
            Opcode::Check => {
                let condition = self.value(Value(first))?;
                let (kind, _) = function.trap(instruction).ok_or("a check names no kind")?;
                if kind == TrapKind::Bounds && self.shader.stage == Stage::Compute {
                    self.body.indexed = self.indexed(Value(first))?;
                }
                self.check(condition, kind)?;
                self.body.indexed = None;
            }
            Opcode::Call => self.call_write(value, instruction)?,
            Opcode::CallValue => return Err("a shader calls no function through a value".to_owned()),
            Opcode::CallC => return Err("a shader calls no `@c_import`".to_owned()),
            Opcode::Context | Opcode::TailCall | Opcode::Asm | Opcode::Yield | Opcode::Fence => {
                return Err(format!("a shader has no `{}`", instruction.opcode));
            }
            Opcode::AtomicLoad
            | Opcode::AtomicStore
            | Opcode::AtomicRmw
            | Opcode::CompareExchange
            | Opcode::CompareExchangeWeak => return Err("a shader has no atomics yet".to_owned()),
            _ => self.number_write(value, instruction)?,
        }
        Ok(())
    }

    fn constant_write(&mut self, value: Value, instruction: &Instruction) -> Rule<()> {
        let function = self.body.function;
        let constant = function.constant(instruction.operands[0]).ok_or("a constant lies outside `extra`")?;
        if !constant.relocations.is_empty() {
            return Err("a shader reads no text, no function value and no constant in read-only data yet".to_owned());
        }
        let bytes: Vec<u8> = constant.bytes().collect();
        let shape = self.shape_here(instruction.type_word)?;
        if instruction.type_word == Type::class(Class::U64) && !self.words.is_wide {
            let number = bytes.iter().rev().fold(0u64, |bits, byte| bits << 8 | u64::from(*byte));
            let number =
                u32::try_from(number).map_err(|_| "a constant over 32 bits needs `requires gpu.int64` at the entry")?;
            let result = self.words.unsigned(number);
            self.define_narrowed(value, result)?;
        } else if instruction.type_word.as_layout().is_some() {
            let key = (shape, bytes);
            let variable = match self.constants.get(&key) {
                Some(found) => *found,
                None => {
                    let type_id = self.words.shape_type(shape, false)?;
                    // A zero is one word however large its type, where a composite names every part.
                    let is_zero = key.1.iter().all(|&byte| byte == 0);
                    let initial = if is_zero { self.words.null(type_id) } else { self.constant_of(shape, &key.1)? };
                    let variable = self.words.variable(StorageClass::Private, type_id, Some(initial), "");
                    self.constants.insert(key, variable);
                    variable
                }
            };
            let memory = Memory { variable, storage: StorageClass::Private, resource: None, steps: Vec::new(), shape };
            self.body.places.insert(value, Place::Memory(memory));
            return Ok(());
        } else {
            let result = self.constant_of(shape, &bytes)?;
            let type_id = self.words.shape_type(shape, false)?;
            self.define(value, result, type_id);
        }
        // A constant stands before every function, so every region reads it.
        if let Some(definition) = self.body.definitions.get_mut(&value) {
            definition.node = NODE_NONE;
        }
        Ok(())
    }

    fn constant_of(&mut self, shape: u32, bytes: &[u8]) -> Rule<u32> {
        let read = |at: usize, count: usize| {
            let bytes = bytes.get(at..at + count).ok_or("a constant is shorter than its type")?;
            Ok::<u128, String>(bytes.iter().rev().fold(0, |bits, byte| bits << 8 | u128::from(*byte)))
        };
        let type_id = self.words.shape_type(shape, false)?;
        match self.words.shapes[shape as usize].clone() {
            Shape::Lanes(class, lanes) => {
                let size = class.bytes() as usize;
                let mut parts = Vec::with_capacity(lanes as usize);
                for lane in 0..lanes as usize {
                    parts.push(self.words.constant(class, read(lane * size, size)?)?);
                }
                Ok(if lanes == 1 { parts[0] } else { self.words.composite(type_id, &parts) })
            }
            Shape::Struct { fields, .. } => {
                let mut parts = Vec::with_capacity(fields.len());
                for (offset, field) in fields {
                    let bytes = bytes.get(offset as usize..).ok_or("a constant is shorter than its type")?;
                    parts.push(self.constant_of(field, bytes)?);
                }
                Ok(self.words.composite(type_id, &parts))
            }
            Shape::Array { element, count, stride } => {
                let mut parts = Vec::with_capacity(count as usize);
                for index in 0..u64::from(count) {
                    let bytes = bytes.get((index * stride) as usize..).ok_or("a constant is shorter than its type")?;
                    parts.push(self.constant_of(element, bytes)?);
                }
                Ok(self.words.composite(type_id, &parts))
            }
        }
    }

    fn load_write(&mut self, value: Value, instruction: &Instruction) -> Rule<()> {
        let from = self.place(Value(instruction.operands[0]))?;
        let is_slot = matches!(from, Place::Slot(_));
        let from = self.place_held(from)?;
        match from {
            Place::ListStart(resource) => {
                self.body.places.insert(value, Place::Elements(resource));
                return Ok(());
            }
            Place::ListCount(resource) => {
                let unsigned = self.words.class_type(Class::U32)?;
                let variable = self.resources[resource as usize].variable;
                let count = self.op(Op::ArrayLength, unsigned, vec![id(variable), literal(0)]);
                if instruction.type_word == Type::class(Class::U64) && !self.words.is_wide {
                    return self.define_narrowed(value, count);
                }
                let class = instruction.type_word.as_class().ok_or("a count is read as no scalar")?;
                let type_id = self.words.class_type(class)?;
                let count = if class == Class::U32 { count } else { self.op_ids(Op::UConvert, type_id, &[count]) };
                self.define(value, count, type_id);
                return Ok(());
            }
            place if is_slot && instruction.type_word == Type::class(Class::Pointer) => {
                self.body.places.insert(value, place);
                return Ok(());
            }
            // A slice or a texture stays the resource it names, in whatever slot it is read back from.
            place @ (Place::List(_) | Place::Texture(_)) if instruction.type_word.as_layout().is_some() => {
                self.body.places.insert(value, place);
                return Ok(());
            }
            _ => {}
        }
        let memory = self.memory_of(Value(instruction.operands[0]), instruction.type_word)?;
        let loaded = self.memory_load(&memory)?;
        if instruction.type_word.as_layout().is_some() {
            return self.define_aggregate(value, instruction.type_word, loaded);
        }
        let ranges = self.body.function.valid_ranges(instruction).ok_or("a load's ranges lie outside `extra`")?;
        let class = instruction.type_word.as_class().filter(|class| class.is_integer());
        if let Some(class) = class
            && !ranges.is_empty()
        {
            let condition = self.is_in_ranges(class, loaded, &ranges)?;
            self.check(condition, TrapKind::Tag)?;
        }
        let type_id = self.words.shape_type(memory.shape, false)?;
        self.define(value, loaded, type_id);
        Ok(())
    }

    /// An aggregate the instruction makes: its address is a variable of its own.
    pub fn define_aggregate(&mut self, value: Value, value_type: Type, whole: u32) -> Rule<()> {
        let shape = self.shape_here(value_type)?;
        self.parameter_place(value, shape, whole, "")
    }

    // ---------------------------------------------------------------------------------------------------- calls

    fn call_write(&mut self, value: Value, instruction: &Instruction) -> Rule<()> {
        let function = self.body.function;
        let symbol = SymbolIndex(instruction.operands[0]);
        let arguments = function.list(instruction.operands[1]).ok_or("a call's arguments lie outside `extra`")?;
        if let Some((_, builtin)) = self.shader.builtins.iter().find(|(known, _)| *known == symbol) {
            return self.builtin_write(value, instruction.type_word, *builtin, arguments);
        }
        let symbols = &self.shader.module.symbols;
        let entry = symbols.get(symbol).ok_or("a call names no symbol")?;
        let name = symbols.symbol_bytes(entry);
        let count = self.shader.module.functions.len() as u32;
        let callee = (0..count).find(|index| self.shader.module.function_name(*index) == name);
        let callee =
            callee.ok_or_else(|| format!("`{}` has no body a shader could hold", String::from_utf8_lossy(name)))?;
        let mut shapes = Vec::with_capacity(arguments.len());
        let mut passed = Vec::with_capacity(arguments.len());
        for argument in arguments {
            let argument = Value(*argument);
            if self.body.definitions.contains_key(&argument) {
                passed.push(self.value(argument)?);
                shapes.push(Argument::Value);
                continue;
            }
            let place = self.place(argument)?;
            let is_address = function.value_type(argument) == Some(Type::class(Class::Pointer));
            shapes.push(match self.place_held(place)? {
                Place::List(resource) => Argument::List(resource),
                Place::Elements(resource) => Argument::Elements(resource),
                Place::Texture(resource) => Argument::Texture(resource),
                Place::Memory(memory) => match memory.resource {
                    Some(resource) if self.takes_address(callee, shapes.len(), is_address) => {
                        let mut steps = Vec::with_capacity(memory.steps.len());
                        for step in &memory.steps {
                            steps.push(match step {
                                Step::Id(step) => Some(*step),
                                Step::Index(index) => {
                                    passed.push(self.index_value(*index)?);
                                    None
                                }
                            });
                        }
                        Argument::Memory { resource, steps, shape: memory.shape }
                    }
                    _ if self.takes_address(callee, shapes.len(), is_address) => {
                        return Err("a pointer to a local is passed, and a shader has none".to_owned());
                    }
                    _ => {
                        passed.push(self.memory_load(&memory)?);
                        Argument::Value
                    }
                },
                Place::ListStart(_) | Place::ListCount(_) | Place::Slot(_) => {
                    return Err("a part of a slice is passed by its address".to_owned());
                }
            });
        }
        let written = self.function_write(callee, shapes)?;
        let result = self.shader.module.functions[callee as usize].result;
        let type_id = if result.is_void() {
            self.words.class_type(Class::Void)?
        } else {
            let shape = self.shape(callee, result)?;
            self.words.shape_type(shape, false)?
        };
        passed.insert(0, written.function);
        let returned = self.op_ids(Op::FunctionCall, type_id, &passed);
        if written.traps {
            self.body.traps = true;
            if self.shader.stage != Stage::Fragment {
                let flag = self.trapped_variable()?;
                let boolean = self.words.class_type(Class::B1)?;
                let is_trapped = self.op_ids(Op::Load, boolean, &[flag]);
                let (stop, rest) = (self.words.id_new(), self.words.id_new());
                self.selection_merge(rest);
                self.choose(is_trapped, stop, rest);
                self.label_begin(stop);
                self.return_nothing();
                self.label_begin(rest);
            }
        }
        if result.as_layout().is_some() {
            self.define_aggregate(value, instruction.type_word, returned)?;
        } else if !result.is_void() {
            self.define(value, returned, type_id);
        }
        Ok(())
    }

    /// Whether the callee takes a pointer and no aggregate by its address, which the IR writes alike at a call.
    fn takes_address(&self, callee: u32, index: usize, is_address: bool) -> bool {
        let parameters = self.shader.module.functions[callee as usize].parameters();
        is_address && parameters.get(index).is_some_and(|word| Type(*word) == Type::class(Class::Pointer))
    }

    /// The function written for these arguments, the one there is or a new one.
    fn function_write(&mut self, index: u32, shapes: Vec<Argument>) -> Rule<Written> {
        if self.path.iter().any(|(function, _)| *function == index) {
            self.path.push((index, None));
            return Err("a shader calls itself".to_owned());
        }
        let key = (index, shapes);
        if let Some(found) = self.written.get(&key) {
            return Ok(*found);
        }
        if self.path.len() >= CALL_DEPTH_MAX {
            return Err(format!("calls nest deeper than {CALL_DEPTH_MAX}"));
        }
        let shader = self.shader;
        let function = &shader.module.functions[index as usize];
        self.path.push((index, None));
        let mut body = Body::empty(function);
        body.index = index;
        let caller = std::mem::replace(&mut self.body, body);
        self.body_prepare()?;
        self.body.result_type = if function.result.is_void() {
            self.words.class_type(Class::Void)?
        } else {
            let shape = self.shape_here(function.result)?;
            self.words.shape_type(shape, false)?
        };
        let start = self.words.id_new();
        self.label_begin(start);
        let mut parameters = Vec::new();
        for (at, argument) in key.1.iter().enumerate() {
            let value = self.parameter_value(at as u32);
            let place = match argument {
                Argument::Value => {
                    let value_type = Type(function.parameters()[at]);
                    let shape = self.shape_here(value_type)?;
                    let type_id = self.words.shape_type(shape, false)?;
                    let parameter = self.parameter_new(&mut parameters, type_id);
                    if value_type.as_layout().is_some() {
                        self.parameter_place(value, shape, parameter, "")?;
                    } else {
                        self.define(value, parameter, type_id);
                    }
                    continue;
                }
                Argument::List(resource) => Place::List(*resource),
                Argument::Elements(resource) => Place::Elements(*resource),
                Argument::Texture(resource) => Place::Texture(*resource),
                Argument::Memory { resource, steps, shape } => {
                    let unsigned = self.words.class_type(Class::U32)?;
                    let steps = steps
                        .iter()
                        .map(|step| Step::Id(step.unwrap_or_else(|| self.parameter_new(&mut parameters, unsigned))))
                        .collect();
                    Place::Memory(Memory {
                        variable: self.resources[*resource as usize].variable,
                        storage: StorageClass::Uniform,
                        resource: Some(*resource),
                        steps,
                        shape: *shape,
                    })
                }
            };
            self.body.places.insert(value, place);
        }
        let written = self.body_write(parameters)?;
        self.body = caller;
        self.path.pop();
        self.written.insert(key, written);
        Ok(written)
    }

    fn parameter_new(&mut self, parameters: &mut Vec<dr::Instruction>, type_id: u32) -> u32 {
        let parameter = self.words.id_new();
        parameters.push(dr::Instruction::new(Op::FunctionParameter, Some(type_id), Some(parameter), Vec::new()));
        parameter
    }

    fn return_write(&mut self, value: Option<Value>) -> Rule<()> {
        let function = self.body.function;
        let returned = match value {
            None => None,
            Some(value) if function.result.as_layout().is_some() => {
                let memory = self.memory_of(value, function.result)?;
                Some(self.memory_load(&memory)?)
            }
            Some(value) => Some(self.value(value)?),
        };
        match returned {
            Some(whole) if self.body.is_entry => {
                let is_struct = function.result.as_layout().is_some();
                for index in 0..self.outputs.len() {
                    let StageVariable { variable, type_id } = self.outputs[index];
                    let part = if is_struct {
                        self.op(Op::CompositeExtract, type_id, vec![id(whole), literal(index as u32)])
                    } else {
                        whole
                    };
                    self.store_ids(variable, part);
                }
                self.close(Op::Return, Vec::new());
            }
            Some(whole) => self.close(Op::ReturnValue, vec![id(whole)]),
            None => self.close(Op::Return, Vec::new()),
        }
        Ok(())
    }

    // ---------------------------------------------------------------------------------------------------- traps

    /// The index and the length the comparison `condition` holds against each other.
    fn indexed(&mut self, condition: Value) -> Rule<Option<(u32, u32)>> {
        let function = self.body.function;
        let compared = condition.as_instruction().and_then(|at| function.instruction(at));
        let Some(compared) = compared.filter(|compared| compared.opcode == Opcode::CompareLess) else {
            return Ok(None);
        };
        let [index, length] = compared.operands.map(Value);
        if let Some(pair) = self.narrowed_pair(index, length)? {
            return Ok(Some(pair));
        }
        if function.value_type(index) != Some(Type::class(Class::U32)) {
            return Ok(None);
        }
        Ok(Some((self.value(index)?, self.value(length)?)))
    }

    /// Adds the site of the check at `at` to the shader's and gives its index.
    fn site_add(&mut self, kind: TrapKind, at: u32) -> u32 {
        let function = self.body.function;
        let symbols = &self.shader.module.symbols;
        let instruction = function.instruction(at);
        let message = instruction
            .filter(|instruction| matches!(instruction.opcode, Opcode::Check | Opcode::Trap))
            .and_then(|instruction| function.trap(instruction)?.1);
        let (line, column) = function.site(at).map_or((0, 0), |site| (site.line, site.column));
        self.sites.push(ShaderSite {
            function: self.function_name(self.body.index),
            kind,
            is_indexed: self.body.indexed.is_some(),
            message: message.map(|message| symbols.text(message)).unwrap_or_default(),
            path: function.path.map(|path| symbols.text(path)).unwrap_or_default(),
            line,
            column,
        });
        self.sites.len() as u32 - 1
    }

    /// Goes on when `condition` holds and traps when not, R-091.
    pub fn check(&mut self, condition: u32, kind: TrapKind) -> Rule<()> {
        let (stop, rest) = (self.words.id_new(), self.words.id_new());
        self.selection_merge(rest);
        self.choose(condition, rest, stop);
        self.label_begin(stop);
        let at = self.path.last().and_then(|(_, at)| *at).unwrap_or(0);
        self.trap_write(kind, at)?;
        self.label_begin(rest);
        Ok(())
    }

    /// Ends the invocation: a fragment is dropped, a vertex stands outside the clip volume, and a compute invocation
    /// reports its trap; a helper says so to its caller, which returns too.
    fn trap_write(&mut self, kind: TrapKind, at: u32) -> Rule<()> {
        self.body.traps = true;
        let site = self.site_add(kind, at);
        match self.shader.stage {
            Stage::Fragment => {
                self.close(Op::Kill, Vec::new());
                return Ok(());
            }
            Stage::Vertex => {
                let position = self.shader.result.iter().position(|mark| *mark == Mark::Position);
                if let Some(StageVariable { variable, .. }) = position.and_then(|index| self.outputs.get(index)) {
                    let variable = *variable;
                    let two = self.words.constant(Class::F32, u128::from(2f32.to_bits()))?;
                    let one = self.words.constant(Class::F32, u128::from(1f32.to_bits()))?;
                    let type_id = self.words.lanes_type(Class::F32, 4)?;
                    let outside = self.words.composite(type_id, &[two, two, two, one]);
                    self.store_ids(variable, outside);
                }
            }
            Stage::Compute => {
                let zero = self.words_zero();
                let (index, length) = self.body.indexed.unwrap_or((zero, zero));
                let site = self.words.unsigned(site);
                let kind = self.words.unsigned(kind as u32);
                let writer = self.trap_writer()?;
                let void = self.words.class_type(Class::Void)?;
                self.op_ids(Op::FunctionCall, void, &[writer, kind, site, index, length]);
            }
        }
        if !self.body.is_entry {
            let flag = self.trapped_variable()?;
            self.flag_store(flag, true)?;
        }
        self.return_nothing();
        Ok(())
    }

    fn return_nothing(&mut self) {
        let type_id = self.body.result_type;
        if self.body.is_entry || self.body.function.result.is_void() {
            self.close(Op::Return, Vec::new());
        } else {
            let null = self.words.null(type_id);
            self.close(Op::ReturnValue, vec![id(null)]);
        }
    }

    fn trapped_variable(&mut self) -> Rule<u32> {
        if let Some(found) = self.trapped {
            return Ok(found);
        }
        let boolean = self.words.class_type(Class::B1)?;
        let initial = self.words.constant(Class::B1, 0)?;
        let variable = self.words.variable(StorageClass::Private, boolean, Some(initial), "trapped");
        self.trapped = Some(variable);
        Ok(variable)
    }

    /// The function that reports a trap: it counts, and the first to count writes the rest of `TRAP_BUFFER_WORDS`.
    fn trap_writer(&mut self) -> Rule<u32> {
        if let Some(found) = self.trap_writer {
            return Ok(found);
        }
        if self.slots.written_buffers >= WRITTEN_BUFFERS_MAX {
            return Err(format!(
                "the entry can trap and takes {WRITTEN_BUFFERS_MAX} read-write buffers: the last is the trap report's, \
                 R-406"
            ));
        }
        let buffer = match self.trap_buffer {
            Some(found) => found,
            None => {
                let members = TRAP_BUFFER_WORDS.map(str::to_owned);
                let block = self.words.words_block("TrapReport", &members);
                let at = (1, self.slots.written_textures + self.slots.written_buffers);
                let buffer = self.resource_variable(StorageClass::Uniform, block, "trap_report", at);
                self.trap_buffer = Some(buffer);
                buffer
            }
        };
        let unsigned = self.words.class_type(Class::U32)?;
        let boolean = self.words.class_type(Class::B1)?;
        let void = self.words.class_type(Class::Void)?;
        let pointer = self.words.pointer_type(StorageClass::Uniform, unsigned);
        let invocation = self.invocation_variable()?;
        let lanes = self.words.lanes_type(Class::U32, 3)?;
        let entry = entry_function(self.shader)?;
        let caller = std::mem::replace(&mut self.body, Body::empty(entry));
        let mut parameters = Vec::new();
        let kind = self.parameter_new(&mut parameters, unsigned);
        let site = self.parameter_new(&mut parameters, unsigned);
        let index = self.parameter_new(&mut parameters, unsigned);
        let length = self.parameter_new(&mut parameters, unsigned);
        let start = self.words.id_new();
        self.label_begin(start);
        let (zero, one, scope) = (self.words.unsigned(0), self.words.unsigned(1), self.words.unsigned(SCOPE_DEVICE));
        let count = self.op_ids(Op::AccessChain, pointer, &[buffer, zero]);
        let operands = vec![id(count), dr::Operand::IdScope(scope), dr::Operand::IdMemorySemantics(zero), id(one)];
        let before = self.op(Op::AtomicIAdd, unsigned, operands);
        let is_first = self.op_ids(Op::IEqual, boolean, &[before, zero]);
        let (report, done) = (self.words.id_new(), self.words.id_new());
        self.selection_merge(done);
        self.choose(is_first, report, done);
        self.label_begin(report);
        let lane = self.op_ids(Op::Load, lanes, &[invocation]);
        let mut values = vec![kind, site];
        for index in 0..3 {
            values.push(self.op(Op::CompositeExtract, unsigned, vec![id(lane), literal(index)]));
        }
        values.extend([index, length]);
        for (index, value) in values.into_iter().enumerate() {
            let member = self.words.unsigned(index as u32 + 1);
            let place = self.op_ids(Op::AccessChain, pointer, &[buffer, member]);
            self.store_ids(place, value);
        }
        self.jump(done);
        self.label_begin(done);
        self.close(Op::Return, Vec::new());
        let writer = self.words.id_new();
        let function_type = self.words.function_type(void, &[unsigned; 4]);
        self.words.name(writer, "trap_report_write");
        self.words.module.functions.push(dr::Function {
            def: Some(dr::Instruction::new(
                Op::Function,
                Some(void),
                Some(writer),
                vec![dr::Operand::FunctionControl(FunctionControl::DONT_INLINE), id(function_type)],
            )),
            end: Some(dr::Instruction::new(Op::FunctionEnd, None, None, Vec::new())),
            parameters,
            blocks: std::mem::take(&mut self.body.blocks),
        });
        self.body = caller;
        self.trap_writer = Some(writer);
        Ok(writer)
    }

    /// Whether the block can be a SPIR-V continue block, which nothing leaves but its jump back.
    fn is_plain(&self, function: &IrFunction, block: &Block) -> bool {
        let start = block.instructions_start as usize;
        let instructions = &function.instructions[start..start + block.instruction_count as usize];
        instructions.iter().all(|instruction| match instruction.opcode {
            Opcode::Call => {
                let symbol = SymbolIndex(instruction.operands[0]);
                let known = self.shader.builtins.iter().find(|(known, _)| *known == symbol);
                known.is_some_and(|(_, builtin)| *builtin != Builtin::Discard)
            }
            Opcode::Local => true,
            Opcode::Load => instruction.operands[1] == Value::NONE.0,
            _ => !self.can_trap(function, instruction),
        })
    }

    // ------------------------------------------------------------------------------------------------- builtins

    fn texture_of(&self, value: u32) -> Rule<(u32, Texture, TextureBinding)> {
        let place = self.place(Value(value))?;
        let Place::Texture(resource) = self.place_held(place)? else {
            return Err("a texture is no parameter of the entry".to_owned());
        };
        match self.resources[resource as usize].kind {
            ResourceKind::Texture { texture, binding, .. } => Ok((resource, texture, binding)),
            ResourceKind::Uniform | ResourceKind::List { .. } => Err("a buffer is read as a texture".to_owned()),
        }
    }

    /// The bound texture's image, without its sampler.
    fn image_load(&mut self, resource: u32, binding: TextureBinding) -> Rule<u32> {
        let variable = self.resources[resource as usize].variable;
        let pointee = self.variable_pointee(variable)?;
        let loaded = self.op_ids(Op::Load, pointee, &[variable]);
        if binding != TextureBinding::Sampled || self.form == Form::Separate {
            return Ok(loaded);
        }
        let ResourceKind::Texture { texture, .. } = self.resources[resource as usize].kind else {
            return Err("a buffer is read as a texture".to_owned());
        };
        let image = self.texture_type(texture, None)?;
        Ok(self.op_ids(Op::Image, image, &[loaded]))
    }

    /// The type a module variable holds, from its declaration.
    fn variable_pointee(&self, variable: u32) -> Rule<u32> {
        let globals = &self.words.module.types_global_values;
        let declared = globals.iter().find(|global| global.result_id == Some(variable));
        let pointer = declared.and_then(|declared| declared.result_type);
        let pointer = globals.iter().find(|global| global.result_id == pointer);
        match pointer.and_then(|pointer| pointer.operands.get(1)) {
            Some(dr::Operand::IdRef(pointee)) => Ok(*pointee),
            _ => Err("a resource has no type".to_owned()),
        }
    }

    fn sampled_load(&mut self, resource: u32) -> Rule<u32> {
        let variable = self.resources[resource as usize].variable;
        let pointee = self.variable_pointee(variable)?;
        let loaded = self.op_ids(Op::Load, pointee, &[variable]);
        let Some(sampler) = self.resources[resource as usize].sampler else { return Ok(loaded) };
        let sampler_type = self.variable_pointee(sampler)?;
        let sampler = self.op_ids(Op::Load, sampler_type, &[sampler]);
        let combined = self.sampled_type(pointee);
        Ok(self.op_ids(Op::SampledImage, combined, &[loaded, sampler]))
    }

    /// A read-write texture is one level, so a call names none of it, and names the level of every other texture, R-092.
    fn level_agrees(&self, resource: u32, binding: TextureBinding, is_named: bool) -> Rule<()> {
        if is_named == (binding == TextureBinding::Written) {
            let name = &self.resources[resource as usize].name;
            return Err(if is_named {
                format!("`{name}` is a read-write texture, which has one level: name none")
            } else {
                format!("`{name}` is asked for no level")
            });
        }
        Ok(())
    }

    fn builtin_write(&mut self, value: Value, result: Type, builtin: Builtin, arguments: &[u32]) -> Rule<()> {
        let argument = |index: usize| arguments.get(index).copied().ok_or("a builtin is called with too little");
        let lod = |level: u32| vec![dr::Operand::ImageOperands(ImageOperands::LOD), id(level)];
        let is_fragment = self.shader.stage == Stage::Fragment;
        let mut texel = None;
        match builtin {
            Builtin::Sample | Builtin::SampleLevel | Builtin::Gather => {
                let (resource, texture, binding) = self.texture_of(argument(0)?)?;
                if binding != TextureBinding::Sampled {
                    return Err(format!(
                        "`{}` is bound without a sampler: `@gpu.sampler(n)`",
                        self.resources[resource as usize].name
                    ));
                }
                if texture.class != Class::F32 {
                    return Err("a texture of integers is loaded, never sampled".to_owned());
                }
                let at = self.value(Value(argument(1)?))?;
                let four = self.words.lanes_type(texture.class, 4)?;
                let operands = match builtin {
                    Builtin::Sample if !is_fragment => {
                        return Err("only a fragment entry picks a level by itself: name one".to_owned());
                    }
                    Builtin::Sample => Vec::new(),
                    Builtin::SampleLevel => {
                        let level = self.value(Value(argument(2)?))?;
                        lod(level)
                    }
                    _ if texture.is_volume => return Err("a volume has no four nearest texels".to_owned()),
                    _ => vec![id(self.words_zero())],
                };
                let opcode = match builtin {
                    Builtin::Sample => Op::ImageSampleImplicitLod,
                    Builtin::SampleLevel => Op::ImageSampleExplicitLod,
                    _ => Op::ImageGather,
                };
                let sampled = self.sampled_load(resource)?;
                let read = self.op(opcode, four, [vec![id(sampled), id(at)], operands].concat());
                let lanes = if builtin == Builtin::Gather { 4 } else { texture.lanes };
                texel = Some((read, texture.class, lanes));
            }
            Builtin::Load => {
                let (resource, texture, binding) = self.texture_of(argument(0)?)?;
                let at = self.value(Value(argument(1)?))?;
                self.level_agrees(resource, binding, arguments.len() == 3)?;
                let four = self.words.lanes_type(texture.class, 4)?;
                let image = self.image_load(resource, binding)?;
                let read = if binding == TextureBinding::Written {
                    use TexelFormat::{R32Float, R32Int, R32Uint};
                    let kind = self.resources[resource as usize].kind;
                    let ResourceKind::Texture { format: Some(R32Float | R32Uint | R32Int), .. } = kind else {
                        return Err(format!(
                            "`{}` is read and written: only `.r32_float`, `.r32_uint` and `.r32_int` are both",
                            self.resources[resource as usize].name
                        ));
                    };
                    self.op_ids(Op::ImageRead, four, &[image, at])
                } else {
                    let level = self.value(Value(argument(2)?))?;
                    self.op(Op::ImageFetch, four, [vec![id(image), id(at)], lod(level)].concat())
                };
                texel = Some((read, texture.class, texture.lanes));
            }
            Builtin::Store => {
                let (resource, texture, binding) = self.texture_of(argument(0)?)?;
                if binding != TextureBinding::Written {
                    return Err(format!("`{}` is bound to be read", self.resources[resource as usize].name));
                }
                let at = self.value(Value(argument(1)?))?;
                let mut written = self.value(Value(argument(2)?))?;
                if texture.lanes == 1 {
                    let four = self.words.lanes_type(texture.class, 4)?;
                    written = self.op_ids(Op::CompositeConstruct, four, &[written; 4]);
                }
                let image = self.image_load(resource, binding)?;
                self.effect_ids(Op::ImageWrite, &[image, at, written]);
            }
            Builtin::Size => {
                let (resource, texture, binding) = self.texture_of(argument(0)?)?;
                self.level_agrees(resource, binding, arguments.len() == 2)?;
                self.words.capability_add(Capability::ImageQuery);
                let type_id = self.words.lanes_type(Class::U32, if texture.is_volume { 3 } else { 2 })?;
                let image = self.image_load(resource, binding)?;
                let size = if binding == TextureBinding::Written {
                    self.op_ids(Op::ImageQuerySize, type_id, &[image])
                } else {
                    let level = self.value(Value(argument(1)?))?;
                    self.op_ids(Op::ImageQuerySizeLod, type_id, &[image, level])
                };
                self.define(value, size, type_id);
            }
            Builtin::LevelCount => {
                let (resource, _, binding) = self.texture_of(argument(0)?)?;
                self.level_agrees(resource, binding, true)?;
                self.words.capability_add(Capability::ImageQuery);
                let type_id = self.words.lanes_type(Class::U32, 1)?;
                let image = self.image_load(resource, binding)?;
                let count = self.op_ids(Op::ImageQueryLevels, type_id, &[image]);
                self.define(value, count, type_id);
            }
            Builtin::Discard => {
                if !is_fragment {
                    return Err("only a fragment entry drops a pixel".to_owned());
                }
                self.close(Op::Kill, Vec::new());
            }
            _ => {
                let (class, lanes) = result.as_lanes().ok_or("a builtin gives an aggregate")?;
                if class != Class::F32 {
                    return Err(format!("the GPU has this function for f32 and not for `{}`", class.name()));
                }
                let type_id = self.words.lanes_type(class, lanes)?;
                let mut operands = Vec::with_capacity(arguments.len());
                for argument in arguments {
                    operands.push(self.value(Value(*argument))?);
                }
                let derivative = match builtin {
                    Builtin::DerivativeX => Some(Op::DPdx),
                    Builtin::DerivativeY => Some(Op::DPdy),
                    Builtin::DerivativeWidth => Some(Op::Fwidth),
                    _ => None,
                };
                let computed = match (derivative, glsl_operation(builtin)) {
                    (Some(_), _) if !is_fragment => {
                        return Err("only a fragment entry has a next pixel to differ from".to_owned());
                    }
                    (Some(opcode), _) => self.op_ids(opcode, type_id, &operands),
                    (None, Some(operation)) => self.glsl(operation, type_id, &operands),
                    (None, None) => return Err("a builtin has no instruction".to_owned()),
                };
                self.define(value, computed, type_id);
            }
        }
        if let Some((read, class, lanes)) = texel {
            let type_id = self.words.lanes_type(class, lanes)?;
            if result != (if lanes == 1 { Type::class(class) } else { Type::vector(class, lanes) }) {
                return Err("a texel is read as another type than the texture holds".to_owned());
            }
            let read =
                if lanes == 1 { self.op(Op::CompositeExtract, type_id, vec![id(read), literal(0)]) } else { read };
            self.define(value, read, type_id);
        }
        Ok(())
    }

    pub fn shape_type_here(&mut self, value_type: Type) -> Rule<u32> {
        let shape = self.shape_here(value_type)?;
        self.words.shape_type(shape, false)
    }

    /// Whether both values are indices held in 32 bits, which compare as their own.
    pub fn narrowed_pair(&mut self, left: Value, right: Value) -> Rule<Option<(u32, u32)>> {
        if !self.body.narrowed.contains(&left) || !self.body.narrowed.contains(&right) {
            return Ok(None);
        }
        Ok(Some((self.value_any(left)?, self.value_any(right)?)))
    }

    pub fn function(&self) -> &'shader IrFunction {
        self.body.function
    }

    /// An unsigned or signed value of at most 32 bits widened to the 64 an index has.
    pub fn index_define(&mut self, value: Value, source: Class, operand: u32) -> Rule<()> {
        if !source.is_signed() {
            return self.define_narrowed(value, operand);
        }
        let zero = self.words.constant(source, 0)?;
        let boolean = self.words.class_type(Class::B1)?;
        let is_valid = self.op_ids(Op::SGreaterThanEqual, boolean, &[operand, zero]);
        self.check(is_valid, TrapKind::Overflow)?;
        let unsigned = self.words.class_type(Class::U32)?;
        let index = self.op_ids(Op::Bitcast, unsigned, &[operand]);
        self.define_narrowed(value, index)
    }
}

fn glsl_operation(builtin: Builtin) -> Option<GlslStd450Op> {
    Some(match builtin {
        Builtin::Absolute => GlslStd450Op::FAbs,
        Builtin::SquareRoot => GlslStd450Op::Sqrt,
        Builtin::Sine => GlslStd450Op::Sin,
        Builtin::Cosine => GlslStd450Op::Cos,
        Builtin::Tangent => GlslStd450Op::Tan,
        Builtin::Arcsine => GlslStd450Op::Asin,
        Builtin::Arccosine => GlslStd450Op::Acos,
        Builtin::Arctangent => GlslStd450Op::Atan,
        Builtin::Arctangent2 => GlslStd450Op::Atan2,
        Builtin::SineHyperbolic => GlslStd450Op::Sinh,
        Builtin::CosineHyperbolic => GlslStd450Op::Cosh,
        Builtin::TangentHyperbolic => GlslStd450Op::Tanh,
        Builtin::Exponential => GlslStd450Op::Exp,
        Builtin::Exponential2 => GlslStd450Op::Exp2,
        Builtin::Logarithm => GlslStd450Op::Log,
        Builtin::Logarithm2 => GlslStd450Op::Log2,
        Builtin::Power => GlslStd450Op::Pow,
        Builtin::Floor => GlslStd450Op::Floor,
        Builtin::Ceil => GlslStd450Op::Ceil,
        Builtin::Truncate => GlslStd450Op::Trunc,
        Builtin::RoundEven => GlslStd450Op::RoundEven,
        _ => return None,
    })
}
