//! What one SPIR-V module holds beside its functions: ids, types, constants, names and decorations, each type and
//! constant written once.

use std::collections::BTreeMap;

use rspirv::dr::{Instruction, Module, ModuleHeader, Operand};
use rspirv::spirv::{AddressingModel, Capability, Decoration, MemoryModel, Op, StorageClass};

use crate::ir::{Class, FIELD_WORDS, IrFunction, Layout, Type};

/// The id rspirv registers as its generator, with no version, so an update of the crate changes no shader.
const GENERATOR: u32 = 0x000f_0000;

/// A type of the IR by its contents, so two functions' layouts of one struct are one.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(super) enum Shape {
    Lanes(Class, u32),
    Struct { size: u64, align: u32, fields: Vec<(u64, u32)> },
    Array { element: u32, count: u32, stride: u64 },
}

const _: () = assert!(size_of::<Shape>() == 40);

pub(super) struct Words {
    pub module: Module,
    next_id: u32,
    pub shapes: Vec<Shape>,
    shape_index: BTreeMap<Shape, u32>,
    /// Each shape's type in registers and variables, and its type in a buffer, whose members have offsets.
    shape_types: BTreeMap<(u32, bool), u32>,
    /// Types and constants by their opcode, type and operand words.
    globals: BTreeMap<(u32, u32, Vec<u32>), u32>,
    /// The names of a shape's struct and its fields, as the program writes them.
    pub names: BTreeMap<u32, (String, Vec<String>)>,
    pub is_wide: bool,
}

pub(super) fn id(word: u32) -> Operand {
    Operand::IdRef(word)
}

pub(super) fn literal(word: u32) -> Operand {
    Operand::LiteralBit32(word)
}

impl Words {
    pub fn new(is_wide: bool) -> Self {
        let mut module = Module::new();
        let mut capabilities = vec![Capability::Shader];
        if is_wide {
            capabilities.extend([Capability::Int64, Capability::Float64]);
        }
        let plain = |opcode, operands| Instruction::new(opcode, None, None, operands);
        module.capabilities = capabilities
            .into_iter()
            .map(|capability| plain(Op::Capability, vec![Operand::Capability(capability)]))
            .collect();
        module.memory_model = Some(plain(
            Op::MemoryModel,
            vec![Operand::AddressingModel(AddressingModel::Logical), Operand::MemoryModel(MemoryModel::GLSL450)],
        ));
        Self {
            module,
            next_id: 1,
            shapes: Vec::new(),
            shape_index: BTreeMap::new(),
            shape_types: BTreeMap::new(),
            globals: BTreeMap::new(),
            names: BTreeMap::new(),
            is_wide,
        }
    }

    pub fn id_new(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id - 1
    }

    pub fn capability_add(&mut self, capability: Capability) {
        let instruction = Instruction::new(Op::Capability, None, None, vec![Operand::Capability(capability)]);
        if !self.module.capabilities.contains(&instruction) {
            self.module.capabilities.push(instruction);
        }
    }

    pub fn name(&mut self, target: u32, name: &str) {
        let operands = vec![id(target), Operand::LiteralString(name.to_owned())];
        self.module.debug_names.push(Instruction::new(Op::Name, None, None, operands));
    }

    pub fn decorate(&mut self, target: u32, decoration: Decoration, extra: &[Operand]) {
        let mut operands = vec![id(target), Operand::Decoration(decoration)];
        operands.extend_from_slice(extra);
        self.module.annotations.push(Instruction::new(Op::Decorate, None, None, operands));
    }

    fn member_decorate(&mut self, target: u32, member: u32, decoration: Decoration, extra: &[Operand]) {
        let mut operands = vec![id(target), literal(member), Operand::Decoration(decoration)];
        operands.extend_from_slice(extra);
        self.module.annotations.push(Instruction::new(Op::MemberDecorate, None, None, operands));
    }

    fn global_push(&mut self, opcode: Op, type_id: Option<u32>, operands: Vec<Operand>) -> u32 {
        let result = self.id_new();
        self.module.types_global_values.push(Instruction::new(opcode, type_id, Some(result), operands));
        result
    }

    /// A type or constant, the one written before when there is one; `key` tells its operands apart.
    pub fn global(&mut self, opcode: Op, type_id: Option<u32>, key: Vec<u32>, operands: Vec<Operand>) -> u32 {
        let key = (opcode as u32, type_id.unwrap_or(0), key);
        if let Some(found) = self.globals.get(&key) {
            return *found;
        }
        let result = self.global_push(opcode, type_id, operands);
        self.globals.insert(key, result);
        result
    }

    fn global_of_ids(&mut self, opcode: Op, type_id: Option<u32>, ids: &[u32]) -> u32 {
        self.global(opcode, type_id, ids.to_vec(), ids.iter().map(|word| id(*word)).collect())
    }

    /// The class a value of `class` has in registers: SPIR-V's `Shader` capability has no integer under 32 bits, so a
    /// narrow one is held in 32, always as the value it stands for, and so is an `f16`.
    pub fn held(class: Class) -> Class {
        match class {
            Class::U8 | Class::U16 => Class::U32,
            Class::S8 | Class::S16 => Class::S32,
            Class::B8 => Class::B1,
            Class::F16 => Class::F32,
            other => other,
        }
    }

    pub fn class_type(&mut self, class: Class) -> Result<u32, String> {
        let wide = |is_wide: bool| {
            if is_wide {
                Ok(())
            } else {
                Err(format!("`{}` in a shader needs `requires gpu.int64` at its entry, R-091", class.name()))
            }
        };
        let (opcode, words): (Op, &[u32]) = match Self::held(class) {
            Class::Void => (Op::TypeVoid, &[]),
            Class::B1 => (Op::TypeBool, &[]),
            Class::U32 => (Op::TypeInt, &[32, 0]),
            Class::S32 => (Op::TypeInt, &[32, 1]),
            Class::F32 => (Op::TypeFloat, &[32]),
            Class::U64 => (Op::TypeInt, &[64, 0]),
            Class::S64 => (Op::TypeInt, &[64, 1]),
            Class::F64 => (Op::TypeFloat, &[64]),
            Class::Pointer => {
                return Err("a shader has no pointer but to a bound resource, R-091".to_owned());
            }
            _ => return Err(format!("a shader has no `{}`", class.name())),
        };
        if words.first() == Some(&64) {
            wide(self.is_wide)?;
        }
        Ok(self.global(opcode, None, words.to_vec(), words.iter().map(|word| literal(*word)).collect()))
    }

    pub fn lanes_type(&mut self, class: Class, lanes: u32) -> Result<u32, String> {
        let lane = self.class_type(class)?;
        match lanes {
            1 => Ok(lane),
            2..=4 => Ok(self.global(Op::TypeVector, None, vec![lane, lanes], vec![id(lane), literal(lanes)])),
            _ => Err(format!("a shader's vectors have at most four lanes, not `{}x{lanes}`, R-045", class.name())),
        }
    }

    pub fn pointer_type(&mut self, storage: StorageClass, pointee: u32) -> u32 {
        let operands = vec![Operand::StorageClass(storage), id(pointee)];
        self.global(Op::TypePointer, None, vec![storage as u32, pointee], operands)
    }

    pub fn function_type(&mut self, result: u32, parameters: &[u32]) -> u32 {
        let ids: Vec<u32> = std::iter::once(result).chain(parameters.iter().copied()).collect();
        self.global_of_ids(Op::TypeFunction, None, &ids)
    }

    /// A constant of the value `bits` holds, a narrow integer's extended by its sign.
    pub fn constant(&mut self, class: Class, bits: u128) -> Result<u32, String> {
        let type_id = self.class_type(class)?;
        if class.is_boolean() {
            let opcode = if bits & 1 == 1 { Op::ConstantTrue } else { Op::ConstantFalse };
            return Ok(self.global(opcode, Some(type_id), Vec::new(), Vec::new()));
        }
        if class.bits() == 64 {
            let bits = bits as u64;
            let key = vec![bits as u32, (bits >> 32) as u32];
            return Ok(self.global(Op::Constant, Some(type_id), key, vec![Operand::LiteralBit64(bits)]));
        }
        if class == Class::F16 {
            return Err("a shader has no constant of `f16`: write it as `f32`, R-091".to_owned());
        }
        let word = match class {
            Class::U8 => u32::from(bits as u8),
            Class::U16 => u32::from(bits as u16),
            Class::S8 => i32::from(bits as i8) as u32,
            Class::S16 => i32::from(bits as i16) as u32,
            _ => bits as u32,
        };
        Ok(self.global(Op::Constant, Some(type_id), vec![word], vec![literal(word)]))
    }

    pub fn composite(&mut self, type_id: u32, parts: &[u32]) -> u32 {
        self.global_of_ids(Op::ConstantComposite, Some(type_id), parts)
    }

    /// The constant `bits` in every lane.
    pub fn splat(&mut self, class: Class, lanes: u32, bits: u128) -> Result<u32, String> {
        let lane = self.constant(class, bits)?;
        if lanes == 1 {
            return Ok(lane);
        }
        let type_id = self.lanes_type(class, lanes)?;
        Ok(self.composite(type_id, &vec![lane; lanes as usize]))
    }

    pub fn unsigned(&mut self, value: u32) -> u32 {
        self.constant(Class::U32, u128::from(value)).unwrap_or_else(|rule| panic!("a u32 constant is refused: {rule}"))
    }

    pub fn null(&mut self, type_id: u32) -> u32 {
        self.global_of_ids(Op::ConstantNull, Some(type_id), &[])
    }

    // --------------------------------------------------------------------------------------------------- shapes

    pub fn shape_add(&mut self, shape: Shape) -> u32 {
        if let Some(found) = self.shape_index.get(&shape) {
            return *found;
        }
        let index = self.shapes.len() as u32;
        self.shapes.push(shape.clone());
        self.shape_index.insert(shape, index);
        index
    }

    /// The shape of `value_type` as `function` lays it out. A layout of one field at offset 0, repeated by a size of
    /// two of it or more, is an array: `meta.storage` and a matrix, whose elements are its columns. A `void` field, the
    /// payload of a bare variant, is no member, which `member_index` leaves out of its count.
    pub fn shape_of(&mut self, function: &IrFunction, value_type: Type) -> Result<u32, String> {
        if let Some((class, lanes)) = value_type.as_lanes() {
            return Ok(self.shape_add(Shape::Lanes(class, lanes)));
        }
        let layout = *function.layout(value_type).ok_or("a type names no layout of its function")?;
        if layout.is_union {
            return Err("a C union, whose fields share their bytes, has no form in a shader".to_owned());
        }
        let mut fields = Vec::with_capacity(layout.field_count as usize);
        for index in 0..layout.field_count {
            let field = function.field(&layout, index).ok_or("a layout's field lies outside `extra`")?;
            if !field.field_type.is_void() {
                fields.push((field.offset, field.field_type));
            }
        }
        // The fourth word is a field's own alignment, which its offset already follows.
        const _: () = assert!(FIELD_WORDS == 4);
        if let [(0, element)] = fields.as_slice()
            && let Some((size, align)) = function.size_align(*element)
            && size > 0
            && layout.size >= size * 2
            && layout.size % size == 0
            && layout.align == align
        {
            let element = self.shape_of(function, *element)?;
            let count = u32::try_from(layout.size / size).map_err(|_| "an array of more elements than a u32 counts")?;
            return Ok(self.shape_add(Shape::Array { element, count, stride: size }));
        }
        if fields.is_empty() && layout.size > 0 {
            return Err("a layout says how large it is and not what it holds, which a shader has to know".to_owned());
        }
        let fields: Result<Vec<(u64, u32)>, String> =
            fields.into_iter().map(|(offset, field_type)| Ok((offset, self.shape_of(function, field_type)?))).collect();
        Ok(self.shape_add(Shape::Struct { size: layout.size, align: layout.align, fields: fields? }))
    }

    /// The member of `layout`'s struct that its field at `index` is, `None` for a `void` one, which is none.
    pub fn member_index(function: &IrFunction, layout: &Layout, index: u32) -> Option<u32> {
        let is_member = |at: u32| function.field(layout, at).is_some_and(|field| !field.field_type.is_void());
        is_member(index).then(|| (0..index).filter(|&before| is_member(before)).count() as u32)
    }

    /// Whether the shape holds a pointer, so it names a resource instead of holding a value.
    pub fn is_reference(&self, shape: u32) -> bool {
        match &self.shapes[shape as usize] {
            Shape::Lanes(class, _) => *class == Class::Pointer,
            Shape::Struct { fields, .. } => fields.iter().any(|(_, field)| self.is_reference(*field)),
            Shape::Array { element, .. } => self.is_reference(*element),
        }
    }

    pub fn size_of(&self, shape: u32) -> u64 {
        match &self.shapes[shape as usize] {
            Shape::Lanes(class, lanes) => u64::from(class.bytes() * lanes.next_power_of_two()),
            Shape::Struct { size, .. } => *size,
            Shape::Array { count, stride, .. } => stride * u64::from(*count),
        }
    }

    /// The type of a shape: in a buffer with its offsets and strides, elsewhere without, since Vulkan lets no other
    /// storage class have them.
    pub fn shape_type(&mut self, shape: u32, in_buffer: bool) -> Result<u32, String> {
        if let Some(found) = self.shape_types.get(&(shape, in_buffer)) {
            return Ok(*found);
        }
        let type_id = match self.shapes[shape as usize].clone() {
            Shape::Lanes(class, lanes) => {
                if in_buffer && (class.is_boolean() || class.bits() < 32) {
                    return Err(format!(
                        "a buffer holds no `{}`: read a `u32`, whose bytes `gpu.ubyte4_norm_unpack` gives, R-092",
                        class.name()
                    ));
                }
                self.lanes_type(class, lanes)?
            }
            Shape::Array { element, count, stride } => {
                let element = self.shape_type(element, in_buffer)?;
                let count = self.unsigned(count);
                let operands = vec![id(element), id(count)];
                if in_buffer {
                    let type_id = self.global_push(Op::TypeArray, None, operands);
                    self.decorate(type_id, Decoration::ArrayStride, &[literal(stride as u32)]);
                    type_id
                } else {
                    self.global(Op::TypeArray, None, vec![element, count], operands)
                }
            }
            Shape::Struct { fields, .. } => {
                let mut members = Vec::with_capacity(fields.len());
                for (_, field) in &fields {
                    members.push(self.shape_type(*field, in_buffer)?);
                }
                let type_id = self.global_push(Op::TypeStruct, None, members.into_iter().map(id).collect());
                if in_buffer {
                    for (member, (offset, _)) in fields.iter().enumerate() {
                        self.member_decorate(type_id, member as u32, Decoration::Offset, &[literal(*offset as u32)]);
                    }
                }
                if let Some((name, members)) = self.names.get(&shape).cloned() {
                    self.struct_name(type_id, &name, &members);
                }
                type_id
            }
        };
        self.shape_types.insert((shape, in_buffer), type_id);
        Ok(type_id)
    }

    fn struct_name(&mut self, type_id: u32, name: &str, members: &[String]) {
        self.name(type_id, name);
        for (member, name) in members.iter().enumerate() {
            let operands = vec![id(type_id), literal(member as u32), Operand::LiteralString(name.clone())];
            self.module.debug_names.push(Instruction::new(Op::MemberName, None, None, operands));
        }
    }

    /// The block a buffer's variable points to: one member, the value itself or an array of any length of it.
    pub fn block_type(&mut self, shape: u32, is_list: bool, block: Decoration, is_read: bool) -> Result<u32, String> {
        let mut member = self.shape_type(shape, true)?;
        if is_list {
            let stride = self.size_of(shape);
            member = self.global_push(Op::TypeRuntimeArray, None, vec![id(member)]);
            self.decorate(member, Decoration::ArrayStride, &[literal(stride as u32)]);
        }
        let type_id = self.global_push(Op::TypeStruct, None, vec![id(member)]);
        self.decorate(type_id, block, &[]);
        self.member_decorate(type_id, 0, Decoration::Offset, &[literal(0)]);
        if is_read {
            self.member_decorate(type_id, 0, Decoration::NonWritable, &[]);
        }
        Ok(type_id)
    }

    /// A buffer block of `count` words, for the trap report.
    pub fn words_block(&mut self, name: &str, members: &[String]) -> u32 {
        let word = self.class_type(Class::U32).unwrap_or_else(|rule| panic!("a u32 is refused: {rule}"));
        let type_id = self.global_push(Op::TypeStruct, None, vec![id(word); members.len()]);
        self.decorate(type_id, Decoration::BufferBlock, &[]);
        for member in 0..members.len() as u32 {
            self.member_decorate(type_id, member, Decoration::Offset, &[literal(member * 4)]);
        }
        self.struct_name(type_id, name, members);
        type_id
    }

    pub fn variable(&mut self, storage: StorageClass, pointee: u32, initial: Option<u32>, name: &str) -> u32 {
        let pointer = self.pointer_type(storage, pointee);
        let mut operands = vec![Operand::StorageClass(storage)];
        operands.extend(initial.map(id));
        let variable = self.global_push(Op::Variable, Some(pointer), operands);
        if !name.is_empty() {
            self.name(variable, name);
        }
        variable
    }

    /// The module with its header: SPIR-V 1.0, which Vulkan 1.0 takes.
    pub fn finish(mut self) -> Module {
        self.module.header = Some(ModuleHeader {
            magic_number: rspirv::spirv::MAGIC_NUMBER,
            version: 1 << 16,
            generator: GENERATOR,
            bound: self.next_id,
            reserved_word: 0,
        });
        self.module
    }
}
