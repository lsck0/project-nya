//! The C signatures of a module, R-303: every C call's and every function's that C calls, each distinct one described
//! to clang once, over the IR's own layouts, and clang's classification of it as the LLVM prototype it stands for. No
//! rule of any ABI is here. `codegen_llvm/c_call.rs` moves the values by what this answers.

use std::collections::BTreeMap;

use nya_native::c_abi::{
    CCalls, CField, CSignature, CSignatures, CType, CTypeKind, NONE, Part, PartExtension, PartKind, Passing, PassingKind,
};
use nya_native::{CParameter, CParameterRole, CPrototype, Extension, Lane, NativeError, ValueType};

use crate::ir::opcode::Opcode;
use crate::ir::{Class, Instruction, IrFunction, Layout, Module, Type, Value};

/// One signature as clang passes it: its result's passing, its parameters' and the prototype of them.
pub struct CSignatureView<'table> {
    pub result: Passing,
    pub parameters: &'table [Passing],
    pub prototype: &'table CPrototype,
    calls: &'table CCalls,
}

impl<'table> CSignatureView<'table> {
    pub fn parts(&self, passing: Passing) -> &'table [Part] {
        self.calls.parts(passing)
    }
}

/// A C call by its place in the module, and its row of the signatures.
struct CallSite {
    function: u32,
    instruction: u32,
    signature: u32,
}

/// A function C calls by its place in the module, and its row of the signatures.
struct Export {
    function: u32,
    signature: u32,
}

/// The classified signatures of one module, empty and clang not asked where nothing crosses to C.
#[derive(Default)]
pub struct CSignatureTable {
    calls: CCalls,
    prototypes: Vec<CPrototype>,
    /// In the order of the module's functions and their instructions.
    call_sites: Vec<CallSite>,
    /// In the order of the module's functions.
    exports: Vec<Export>,
}

impl CSignatureTable {
    pub fn new(module: &Module, triple: &str) -> Result<Self, NativeError> {
        let mut describer = Describer::default();
        let mut call_sites = Vec::new();
        let mut exports = Vec::new();
        for (function_index, function) in (0..).zip(&module.functions) {
            describer.layouts.clear();
            if function.c_symbol.is_some() {
                let signature = describer.export_add(function)?;
                exports.push(Export { function: function_index, signature });
            }
            for (instruction_index, instruction) in (0..).zip(&function.instructions) {
                if matches!(instruction.opcode, Opcode::CallC | Opcode::CallCVariadic) {
                    let signature = describer.call_add(function, instruction)?;
                    call_sites.push(CallSite { function: function_index, instruction: instruction_index, signature });
                }
            }
        }

        let tables = describer.tables;
        if tables.signatures.is_empty() {
            return Ok(Self::default());
        }
        let calls = tables.classify(triple)?;
        let mut prototypes = Vec::with_capacity(tables.signatures.len());
        for index in 0..tables.signatures.len() {
            prototypes.push(prototype(&tables, &calls, index)?);
        }
        variadic_half_check(triple, &prototypes)?;
        Ok(Self { calls, prototypes, call_sites, exports })
    }

    fn view(&self, signature: u32) -> Option<CSignatureView<'_>> {
        let index = signature as usize;
        Some(CSignatureView {
            prototype: self.prototypes.get(index)?,
            result: self.calls.result(index),
            parameters: self.calls.parameters(index),
            calls: &self.calls,
        })
    }

    /// The signature of the C call at `instruction` of the module's function `function`.
    pub fn call(&self, function: u32, instruction: u32) -> Option<CSignatureView<'_>> {
        let place = |site: &CallSite| (site.function, site.instruction);
        let found = self.call_sites.binary_search_by_key(&(function, instruction), place).ok()?;
        self.view(self.call_sites[found].signature)
    }

    /// The signature C calls the module's function `function` by.
    pub fn export(&self, function: u32) -> Option<CSignatureView<'_>> {
        let found = self.exports.binary_search_by_key(&function, |export| export.function).ok()?;
        self.view(self.exports[found].signature)
    }
}

fn refused(reason: &str) -> NativeError {
    NativeError { message: reason.to_owned() }
}

/// LLVM 23.1.7 ends the process on a variadic call with an `f16` on `aarch64-windows`, in clang's own output too.
fn variadic_half_check(triple: &str, prototypes: &[CPrototype]) -> Result<(), NativeError> {
    if !(triple.starts_with("aarch64") && triple.contains("windows")) {
        return Ok(());
    }
    let half = ValueType::Float(Class::F16.bits());
    let takes_half = |call: &CPrototype| call.parameters.iter().any(|parameter| parameter.value_type == half);
    if prototypes.iter().any(|call| call.fixed.is_some() && takes_half(call)) {
        return Err(refused("LLVM passes no `f16` to a variadic C function on aarch64-windows"));
    }
    Ok(())
}

// -------------------------------------------------------------------------------------------------- the IR for clang

/// A type's row before its fields have a place in the table, by which equal types share one.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct TypeKey {
    row: CType,
    fields: Vec<CField>,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct SignatureKey {
    result: u32,
    parameters: Vec<u32>,
    fixed_count: u32,
}

/// Clang's tables under construction, one row for equal types and equal signatures.
#[derive(Default)]
struct Describer {
    tables: CSignatures,
    types: BTreeMap<TypeKey, u32>,
    signatures: BTreeMap<SignatureKey, u32>,
    /// The rows of the current function's layouts by their index.
    layouts: BTreeMap<u32, u32>,
}

impl Describer {
    fn export_add(&mut self, function: &IrFunction) -> Result<u32, NativeError> {
        let mut parameters = Vec::with_capacity(function.parameters().len());
        for parameter in function.parameters() {
            parameters.push(self.type_add(function, Type(*parameter))?);
        }
        let result = self.type_add(function, function.result)?;
        Ok(self.signature_add(SignatureKey { result, parameters, fixed_count: NONE }))
    }

    fn call_add(&mut self, function: &IrFunction, instruction: &Instruction) -> Result<u32, NativeError> {
        let call = function.c_call(instruction).ok_or_else(|| refused("a C call without arguments"))?;
        let mut parameters = Vec::with_capacity(call.arguments.len());
        for argument in call.arguments {
            let argument_type = function.value_type(Value(*argument));
            let argument_type = argument_type.ok_or_else(|| refused("a C argument without a type"))?;
            parameters.push(self.type_add(function, argument_type)?);
        }
        let result = self.type_add(function, instruction.type_word)?;
        Ok(self.signature_add(SignatureKey { result, parameters, fixed_count: call.fixed.unwrap_or(NONE) }))
    }

    fn signature_add(&mut self, key: SignatureKey) -> u32 {
        if let Some(known) = self.signatures.get(&key) {
            return *known;
        }
        let index = self.tables.signatures.len() as u32;
        self.tables.signatures.push(CSignature {
            result: key.result,
            parameters_start: self.tables.parameters.len() as u32,
            parameters_count: key.parameters.len() as u32,
            fixed_count: key.fixed_count,
        });
        self.tables.parameters.extend(&key.parameters);
        self.signatures.insert(key, index);
        index
    }

    /// The row of a type without fields, `row` as it stands.
    fn fieldless_add(&mut self, row: CType) -> u32 {
        self.row_add(TypeKey { row, fields: Vec::new() })
    }

    /// The row of `key`, a record's `first` naming its fields once they have a place.
    fn row_add(&mut self, key: TypeKey) -> u32 {
        if let Some(known) = self.types.get(&key) {
            return *known;
        }
        let mut row = key.row;
        if !key.fields.is_empty() {
            row.first = self.tables.fields.len() as u32;
        }
        let index = self.tables.types.len() as u32;
        self.tables.fields.extend(&key.fields);
        self.tables.types.push(row);
        self.types.insert(key, index);
        index
    }

    fn type_add(&mut self, function: &IrFunction, value_type: Type) -> Result<u32, NativeError> {
        if let Some(class) = value_type.as_class() {
            return Ok(self.fieldless_add(scalar_row(class)?));
        }
        if value_type.as_layout().is_some() {
            return self.layout_add(function, value_type);
        }
        self.vector_add(function, value_type)
    }

    fn vector_add(&mut self, function: &IrFunction, vector: Type) -> Result<u32, NativeError> {
        let (class, count) = vector.as_lanes().ok_or_else(|| refused("a type that is none of the IR's"))?;
        let (size_bytes, align_bytes) =
            function.size_align(vector).ok_or_else(|| refused("a vector without a size"))?;
        let lane = self.fieldless_add(scalar_row(class)?);
        Ok(self.fieldless_add(CType { kind: CTypeKind::Vector, align_bytes, size_bytes, first: lane, count }))
    }

    fn layout_add(&mut self, function: &IrFunction, aggregate: Type) -> Result<u32, NativeError> {
        let unknown = || refused("a layout its function does not hold");
        let index = aggregate.as_layout().ok_or_else(unknown)?;
        if let Some(known) = self.layouts.get(&index) {
            return Ok(*known);
        }
        let layout = function.layout(aggregate).ok_or_else(unknown)?;
        let fields = self.fields_of(function, aggregate, layout)?;
        // Clang lays out an empty record its own way, so one of any size is held against that and refused there.
        let row = CType {
            kind: if layout.is_union { CTypeKind::Union } else { CTypeKind::Record },
            align_bytes: layout.align,
            size_bytes: layout.size,
            first: 0,
            count: fields.len() as u32,
        };
        let row = self.row_add(TypeKey { row, fields });
        self.layouts.insert(index, row);
        Ok(row)
    }

    /// The fields C declares for a layout: C passes no array by itself, so one becomes the one field of a struct.
    fn fields_of(&mut self, function: &IrFunction, aggregate: Type, layout: &Layout) -> Result<Vec<CField>, NativeError> {
        if array_of(function, layout).is_some() {
            return Ok(vec![self.field(function, 0, aggregate, 0)?]);
        }
        let mut fields = Vec::with_capacity(layout.field_count as usize);
        for index in 0..layout.field_count {
            let field = function.field(layout, index).ok_or_else(|| refused("a field outside its function"))?;
            if !field.field_type.is_void() {
                fields.push(self.field(function, field.offset, field.field_type, field.align)?);
            }
        }
        Ok(fields)
    }

    /// A field at `offset`, an array of any depth as C's `count` of its innermost elements.
    fn field(
        &mut self,
        function: &IrFunction,
        offset: u64,
        field_type: Type,
        align_bytes: u32,
    ) -> Result<CField, NativeError> {
        let mut element = field_type;
        let mut count = 0_u32;
        while let Some(array) = function.layout(element).and_then(|layout| array_of(function, layout)) {
            let length = u32::try_from(array.length).ok();
            let elements = length.and_then(|length| length.checked_mul(count.max(1)));
            count = elements.ok_or_else(|| refused("an array of more elements than a u32 counts"))?;
            element = array.element;
        }
        let offset_bits = offset.checked_mul(8).ok_or_else(|| refused("a field past the last bit a u64 counts"))?;
        let type_id = self.type_add(function, element)?;
        Ok(CField { offset_bits, type_id, count, bits: NONE, align_bytes })
    }
}

fn scalar_row(class: Class) -> Result<CType, NativeError> {
    let kind = match class {
        Class::Void => CTypeKind::Void,
        Class::B8 => CTypeKind::Bool,
        Class::Pointer => CTypeKind::Pointer,
        _ if class.is_float() => CTypeKind::Float,
        _ if class.is_integer() && class.is_signed() => CTypeKind::Signed,
        _ if class.is_integer() => CTypeKind::Unsigned,
        _ => return Err(refused("a value of a class C has no type for")),
    };
    let size = if class == Class::Void { 0 } else { class.bytes() };
    Ok(CType { kind, align_bytes: size, size_bytes: size.into(), first: 0, count: 0 })
}

struct ArrayLayout {
    element: Type,
    length: u64,
}

/// What a layout that is an array holds: one field at 0, aligned as the layout and repeated to its size, which no
/// struct of the one field is.
fn array_of(function: &IrFunction, layout: &Layout) -> Option<ArrayLayout> {
    if layout.is_union || layout.field_count != 1 {
        return None;
    }
    let field = function.field(layout, 0)?;
    let (size, align) = function.size_align(field.field_type)?;
    let is_element = field.offset == 0 && field.align == 0 && align == layout.align && size > 0;
    if !is_element || layout.size < 2 * size || !layout.size.is_multiple_of(size) {
        return None;
    }
    Some(ArrayLayout { element: field.field_type, length: layout.size / size })
}

// ----------------------------------------------------------------------------------------------- clang's answer for LLVM

/// The LLVM type of a part, an array's of one element.
pub fn part_type(part: &Part) -> ValueType {
    let lane = match part.kind {
        PartKind::Pointer => return ValueType::Pointer,
        PartKind::Integer => Lane::Integer(part.bits),
        PartKind::Float => Lane::Float(part.bits),
    };
    match lane {
        _ if part.lanes > 0 => ValueType::Vector(lane, part.lanes),
        Lane::Integer(bits) => ValueType::Integer(bits),
        Lane::Float(bits) => ValueType::Float(bits),
    }
}

fn part_extension(part: &Part) -> Extension {
    match part.extension {
        PartExtension::None => Extension::None,
        PartExtension::Zero => Extension::Zero,
        PartExtension::Sign => Extension::Sign,
    }
}

fn address_parameter(role: CParameterRole) -> CParameter {
    CParameter { value_type: ValueType::Pointer, count: 0, role }
}

/// The LLVM prototype of the classified signature `index`: the address of a result written to memory first.
fn prototype(tables: &CSignatures, calls: &CCalls, index: usize) -> Result<CPrototype, NativeError> {
    let signature = tables.signatures.get(index).ok_or_else(|| refused("a signature out of range"))?;
    let result = calls.result(index);
    let result_parts = calls.parts(result);
    let mut prototype = CPrototype {
        parameters: Vec::new(),
        fixed: None,
        results: result_parts.iter().map(part_type).collect(),
        result_extension: result_parts.first().map_or(Extension::None, part_extension),
    };
    if result.kind == PassingKind::Indirect {
        let size = size_of_row(tables, signature.result)?;
        prototype.parameters.push(address_parameter(CParameterRole::ResultAddress { size, align: result.align_bytes }));
    }
    let types = tables.parameters.iter().skip(signature.parameters_start as usize);
    for (position, (passing, type_id)) in (0..).zip(calls.parameters(index).iter().zip(types)) {
        if position == signature.fixed_count {
            prototype.fixed = Some(prototype.parameters.len() as u32);
        }
        parameter_add(&mut prototype.parameters, calls, *passing, size_of_row(tables, *type_id)?);
    }
    if signature.fixed_count == signature.parameters_count {
        prototype.fixed = Some(prototype.parameters.len() as u32);
    }
    Ok(prototype)
}

fn size_of_row(tables: &CSignatures, type_id: u32) -> Result<u64, NativeError> {
    let row = tables.types.get(type_id as usize).ok_or_else(|| refused("a signature of no type"))?;
    Ok(row.size_bytes)
}

/// Adds the LLVM parameters that carry one C parameter of `size` bytes.
fn parameter_add(parameters: &mut Vec<CParameter>, calls: &CCalls, passing: Passing, size: u64) {
    match passing.kind {
        PassingKind::Ignore => {}
        PassingKind::Direct => {
            for part in calls.parts(passing) {
                let role = match passing.align_bytes {
                    0 => CParameterRole::Value(part_extension(part)),
                    align => CParameterRole::StackAligned(align),
                };
                parameters.push(CParameter { value_type: part_type(part), count: part.count, role });
            }
        }
        PassingKind::Indirect if passing.is_by_value => {
            parameters.push(address_parameter(CParameterRole::CopiedBytes { size, align: passing.align_bytes }));
        }
        PassingKind::Indirect => parameters.push(address_parameter(CParameterRole::Value(Extension::None))),
    }
}
