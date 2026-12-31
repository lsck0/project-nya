//! How C passes the values of a build, R-303. Its modules' nya IR goes in, and out comes a `CSignatureTable` for each:
//! for every C call, and for every nya function that C calls, how clang passes its parameters and its result, and the
//! LLVM prototype that follows. No rule of any ABI is here. The steps:
//!
//! 1. `ModuleSignatures::describe` describes each distinct signature of one module for clang, over the IR's own
//!    layouts.
//! 2. `CSignatureTable::classify_build` joins the modules' signatures by `signatures_join`, since opening clang costs
//!    more than all it answers.
//! 3. `ClassifiedSignatures::classify` has clang decide once how each value is passed on the target, and
//!    `llvm_prototype` turns each decision into the LLVM prototype of the C function.
//! 4. `variadic_half_check` refuses the one call that LLVM cannot compile.
//!
//! `codegen_llvm/c_call.rs` then writes the calls.

use std::collections::BTreeMap;
use std::sync::Arc;

use nya_native::c_abi::{
    CCalls, CField, CSignature, CSignatures, CType, CTypeKind, NONE, Part, PartExtension, PartKind, Passing,
    PassingKind,
};
use nya_native::{CParameter, CParameterRole, CPrototype, Extension, Lane, NativeError, ValueType};

use frontend::check::SharedImport;

use crate::codegen_llvm::Target;
use crate::ir::opcode::Opcode;
use crate::ir::{Class, Instruction, IrFunction, Layout, Module, Type, Value};
use crate::lower::c_signature_lower;

/// One signature as clang passes it: its result's passing, its parameters' and the prototype of them.
pub struct CSignatureView<'table> {
    pub result: Passing,
    pub parameters: &'table [Passing],
    pub prototype: &'table CPrototype,
    pub prototype_row: u32,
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

const _: () = assert!(size_of::<CallSite>() == 12);

/// A nya function that C calls through a wrapper, by its place in the module, and its row of the signatures.
struct Wrapper {
    function: u32,
    signature: u32,
}

const _: () = assert!(size_of::<Wrapper>() == 8);

/// One module's signatures as clang's tables hold them, and what in the module uses each. A module without C has none.
#[derive(Default)]
pub struct ModuleSignatures {
    tables: CSignatures,
    /// In the order of the module's functions and their instructions.
    call_sites: Vec<CallSite>,
    /// In the order of the module's functions.
    wrappers: Vec<Wrapper>,
}

const _: () = assert!(size_of::<ModuleSignatures>() == 144);

/// Clang's decisions for the signatures of `CSignatures`, and the prototype of each.
#[derive(Default)]
struct ClassifiedSignatures {
    calls: CCalls,
    prototypes: Vec<CPrototype>,
}

/// How C passes the values of one module; its calls and wrappers name rows of the build's signatures.
#[derive(Default)]
pub struct CSignatureTable {
    build: Arc<ClassifiedSignatures>,
    call_sites: Vec<CallSite>,
    wrappers: Vec<Wrapper>,
}

impl CSignatureTable {
    /// Classifies the signatures of every module of a build for the target `triple`, in the order of `modules`; clang
    /// is asked once, or not at all where no module has one, and once more for each module where it refuses one. The
    /// file's header lists the steps.
    pub fn classify_build(modules: Vec<ModuleSignatures>, triple: &str) -> Vec<Result<Self, NativeError>> {
        let joined = signatures_join(&modules);
        if let Ok(build) = ClassifiedSignatures::classify(&joined.tables, triple) {
            let build = Arc::new(build);
            let tables = modules.into_iter().zip(&joined.rows);
            return tables.map(|(module, rows)| Ok(Self::of_module(build.clone(), module, rows))).collect();
        }
        // An error belongs to the modules that hold such a signature, so each is asked for by itself.
        modules.into_iter().map(|module| Self::classify_module(module, triple)).collect()
    }

    pub fn classify_module(module: ModuleSignatures, triple: &str) -> Result<Self, NativeError> {
        let build = Arc::new(ClassifiedSignatures::classify(&module.tables, triple)?);
        Ok(Self { build, call_sites: module.call_sites, wrappers: module.wrappers })
    }

    /// The table of a module whose signature `index` is the build's `rows[index]`.
    fn of_module(build: Arc<ClassifiedSignatures>, module: ModuleSignatures, rows: &[u32]) -> Self {
        let ModuleSignatures { mut call_sites, mut wrappers, .. } = module;
        for site in &mut call_sites {
            site.signature = rows[site.signature as usize];
        }
        for wrapper in &mut wrappers {
            wrapper.signature = rows[wrapper.signature as usize];
        }
        Self { build, call_sites, wrappers }
    }

    fn view(&self, signature: u32) -> Option<CSignatureView<'_>> {
        let index = signature as usize;
        Some(CSignatureView {
            prototype: self.build.prototypes.get(index)?,
            prototype_row: signature,
            result: self.build.calls.result(index),
            parameters: self.build.calls.parameters(index),
            calls: &self.build.calls,
        })
    }

    /// The prototype of the signature at `row`.
    pub fn prototype(&self, row: u32) -> Option<&CPrototype> {
        self.build.prototypes.get(row as usize)
    }

    /// The module has no C call.
    pub fn is_without_calls(&self) -> bool {
        self.call_sites.is_empty()
    }

    /// The instructions of the module's function `function` that call C, each with its signature.
    pub fn calls_of(&self, function: u32) -> impl Iterator<Item = (u32, CSignatureView<'_>)> {
        let start = self.call_sites.partition_point(|site| site.function < function);
        let sites = self.call_sites[start..].iter().take_while(move |site| site.function == function);
        sites.filter_map(|site| Some((site.instruction, self.view(site.signature)?)))
    }

    /// The signature of the C call at `instruction` of the module's function `function`.
    pub fn call(&self, function: u32, instruction: u32) -> Option<CSignatureView<'_>> {
        let place = |site: &CallSite| (site.function, site.instruction);
        let found = self.call_sites.binary_search_by_key(&(function, instruction), place).ok()?;
        self.view(self.call_sites[found].signature)
    }

    /// The signature of the wrapper C calls the module's function `function` through.
    pub fn wrapper(&self, function: u32) -> Option<CSignatureView<'_>> {
        let found = self.wrappers.binary_search_by_key(&function, |wrapper| wrapper.function).ok()?;
        self.view(self.wrappers[found].signature)
    }
}

pub(crate) fn c_abi_error(reason: &str) -> NativeError {
    NativeError { message: reason.to_owned() }
}

// ------------------------------------------------------------------------------------------- the signatures for clang

impl ModuleSignatures {
    pub fn describe(module: &Module) -> Result<Self, NativeError> {
        let mut describer = Describer::default();
        let mut call_sites = Vec::new();
        let mut wrappers = Vec::new();
        for (function_index, function) in (0..).zip(&module.functions) {
            describer.layouts.clear();
            if function.c_symbol.is_some() {
                let signature = describer.function_describe(function)?;
                wrappers.push(Wrapper { function: function_index, signature });
            }
            for (instruction_index, instruction) in (0..).zip(&function.instructions) {
                if matches!(instruction.opcode, Opcode::CallC | Opcode::CallCVariadic) {
                    let signature = describer.call_describe(function, instruction)?;
                    call_sites.push(CallSite { function: function_index, instruction: instruction_index, signature });
                }
            }
        }
        Ok(Self { tables: describer.tables, call_sites, wrappers })
    }
}

/// The signatures of several modules in one set of tables, equal ones once.
struct JoinedSignatures {
    tables: CSignatures,
    /// For each module the joined row of each of its signatures.
    rows: Vec<Vec<u32>>,
}

fn signatures_join(modules: &[ModuleSignatures]) -> JoinedSignatures {
    let mut describer = Describer::default();
    let rows = modules.iter().map(|module| describer.tables_add(&module.tables)).collect();
    JoinedSignatures { tables: describer.tables, rows }
}

/// A type's row before its fields have a place in the table, by which equal types share one.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct TypeKey {
    row: CType,
    fields: Vec<CField>,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Default)]
struct SignatureKey {
    result: u32,
    parameters: Vec<u32>,
    fixed_count: u32,
}

/// Clang's tables under construction, one row for equal types and equal signatures. Every signature is gathered in
/// `signature_gathered` first, so that its parameters share one list.
#[derive(Default)]
struct Describer {
    tables: CSignatures,
    types: BTreeMap<TypeKey, u32>,
    signatures: BTreeMap<SignatureKey, u32>,
    signature_gathered: SignatureKey,
    class_rows: [Option<u32>; Class::ALL.len()],
    /// The rows of the current function's layouts by their index.
    layouts: BTreeMap<u32, u32>,
}

impl Describer {
    /// Adds the signatures of tables another describer built, and gives the row here of each.
    fn tables_add(&mut self, tables: &CSignatures) -> Vec<u32> {
        // A type's own rows, its fields' and lanes' types, stand before it.
        let mut types: Vec<u32> = Vec::with_capacity(tables.types.len());
        for row in &tables.types {
            let mut key = TypeKey { row: *row, fields: Vec::new() };
            match row.kind {
                CTypeKind::Vector => key.row.first = types[row.first as usize],
                CTypeKind::Record | CTypeKind::Union => {
                    let start = row.first as usize;
                    key.fields.extend_from_slice(&tables.fields[start..start + row.count as usize]);
                    for field in &mut key.fields {
                        field.type_id = types[field.type_id as usize];
                    }
                    key.row.first = 0;
                }
                _ => {}
            }
            types.push(self.type_row_add(key));
        }
        let mut rows = Vec::with_capacity(tables.signatures.len());
        for signature in &tables.signatures {
            let start = signature.parameters_start as usize;
            let parameters = &tables.parameters[start..start + signature.parameters_count as usize];
            self.signature_gathered.parameters.clear();
            self.signature_gathered.parameters.extend(parameters.iter().map(|parameter| types[*parameter as usize]));
            self.signature_gathered.result = types[signature.result as usize];
            self.signature_gathered.fixed_count = signature.fixed_count;
            rows.push(self.signature_add());
        }
        rows
    }

    fn function_describe(&mut self, function: &IrFunction) -> Result<u32, NativeError> {
        self.signature_gathered.parameters.clear();
        for parameter in function.parameters() {
            let parameter = self.type_add(function, Type(*parameter))?;
            self.signature_gathered.parameters.push(parameter);
        }
        self.signature_gathered.result = self.type_add(function, function.result)?;
        self.signature_gathered.fixed_count = NONE;
        Ok(self.signature_add())
    }

    fn call_describe(&mut self, function: &IrFunction, instruction: &Instruction) -> Result<u32, NativeError> {
        let call = function.c_call(instruction).ok_or_else(|| c_abi_error("a C call without arguments"))?;
        self.signature_gathered.parameters.clear();
        for argument in call.arguments {
            let argument_type = function.value_type(Value(*argument));
            let argument_type = argument_type.ok_or_else(|| c_abi_error("a C argument without a type"))?;
            let parameter = self.type_add(function, argument_type)?;
            self.signature_gathered.parameters.push(parameter);
        }
        self.signature_gathered.result = self.type_add(function, instruction.type_word)?;
        self.signature_gathered.fixed_count = call.fixed.unwrap_or(NONE);
        Ok(self.signature_add())
    }

    /// The row of `self.signature_gathered`.
    fn signature_add(&mut self) -> u32 {
        let key = &self.signature_gathered;
        if let Some(known) = self.signatures.get(key) {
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
        self.signatures.insert(key.clone(), index);
        index
    }

    /// The row of a type without fields, `row` as it stands.
    fn type_without_fields_add(&mut self, row: CType) -> u32 {
        self.type_row_add(TypeKey { row, fields: Vec::new() })
    }

    /// The row of `key`, a record's `first` naming its fields once they have a place.
    fn type_row_add(&mut self, key: TypeKey) -> u32 {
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
            return self.class_add(function, class);
        }
        if value_type.as_layout().is_some() {
            return self.aggregate_add(function, value_type);
        }
        self.vector_add(function, value_type)
    }

    fn class_add(&mut self, function: &IrFunction, class: Class) -> Result<u32, NativeError> {
        if let Some(known) = self.class_rows[class as usize] {
            return Ok(known);
        }
        let row = self.type_without_fields_add(scalar_row(function, class)?);
        self.class_rows[class as usize] = Some(row);
        Ok(row)
    }

    fn vector_add(&mut self, function: &IrFunction, vector: Type) -> Result<u32, NativeError> {
        let (class, count) = vector.as_lanes().ok_or_else(|| c_abi_error("a type that is none of the IR's"))?;
        let (size_bytes, align_bytes) =
            function.size_align(vector).ok_or_else(|| c_abi_error("a vector without a size"))?;
        let lane = self.class_add(function, class)?;
        Ok(self.type_without_fields_add(CType { kind: CTypeKind::Vector, align_bytes, size_bytes, first: lane, count }))
    }

    fn aggregate_add(&mut self, function: &IrFunction, aggregate: Type) -> Result<u32, NativeError> {
        let unknown = || c_abi_error("a layout its function does not hold");
        let index = aggregate.as_layout().ok_or_else(unknown)?;
        if let Some(known) = self.layouts.get(&index) {
            return Ok(*known);
        }
        let layout = function.layout(aggregate).ok_or_else(unknown)?;
        let fields = self.fields_describe(function, aggregate, layout)?;
        let kind = if layout.is_union {
            CTypeKind::Union
        } else if layout.field_count == 0 && layout.size > 0 {
            // Clang holds the size to its own, so a layout that is no `long double` is refused there.
            CTypeKind::LongDouble
        } else {
            CTypeKind::Record
        };
        let row =
            CType { kind, align_bytes: layout.align, size_bytes: layout.size, first: 0, count: fields.len() as u32 };
        let row = self.type_row_add(TypeKey { row, fields });
        self.layouts.insert(index, row);
        Ok(row)
    }

    /// The fields C declares for a layout: C passes no array by itself, so one becomes the one field of a struct.
    fn fields_describe(
        &mut self,
        function: &IrFunction,
        aggregate: Type,
        layout: &Layout,
    ) -> Result<Vec<CField>, NativeError> {
        if array_layout(function, layout).is_some() {
            return Ok(vec![self.field_describe(function, 0, aggregate, 0)?]);
        }
        let mut fields = Vec::with_capacity(layout.field_count as usize);
        for index in 0..layout.field_count {
            let field = function.field(layout, index).ok_or_else(|| c_abi_error("a field outside its function"))?;
            if !field.field_type.is_void() {
                fields.push(self.field_describe(function, field.offset, field.field_type, field.align)?);
            }
        }
        Ok(fields)
    }

    /// A field at `offset`, an array of any depth as C's `count` of its innermost elements.
    fn field_describe(
        &mut self,
        function: &IrFunction,
        offset: u64,
        field_type: Type,
        align_bytes: u32,
    ) -> Result<CField, NativeError> {
        let mut element = field_type;
        let mut count = 0_u32;
        while let Some(array) = function.layout(element).and_then(|layout| array_layout(function, layout)) {
            let length = u32::try_from(array.length).ok();
            let elements = length.and_then(|length| length.checked_mul(count.max(1)));
            count = elements.ok_or_else(|| c_abi_error("an array of more elements than a u32 counts"))?;
            element = array.element;
        }
        let offset_bits = offset.checked_mul(8).ok_or_else(|| c_abi_error("a field past the last bit a u64 counts"))?;
        let type_id = self.type_add(function, element)?;
        Ok(CField { offset_bits, type_id, count, bits: NONE, align_bytes })
    }
}

fn scalar_row(function: &IrFunction, class: Class) -> Result<CType, NativeError> {
    let kind = match class {
        Class::Void => CTypeKind::Void,
        Class::B8 => CTypeKind::Bool,
        Class::Pointer => CTypeKind::Pointer,
        _ if class.is_float() => CTypeKind::Float,
        _ if class.is_integer() && class.is_signed() => CTypeKind::Signed,
        _ if class.is_integer() => CTypeKind::Unsigned,
        _ => return Err(c_abi_error("a value of a class C has no type for")),
    };
    let size = if class == Class::Void { 0 } else { function.class_bytes(class) };
    Ok(CType { kind, align_bytes: size, size_bytes: size.into(), first: 0, count: 0 })
}

struct ArrayLayout {
    element: Type,
    length: u64,
}

/// What a layout that is an array holds: one field at 0, aligned as the layout and repeated to its size, which no
/// struct of the one field is.
fn array_layout(function: &IrFunction, layout: &Layout) -> Option<ArrayLayout> {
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

// ------------------------------------------------------------------------------------ two imports of one C function

/// An `@c_import` and one before it that gives the same C function a type C passes differently, both by their place
/// among the imports asked about.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ImportClash {
    pub first: u32,
    pub second: u32,
}

const _: () = assert!(size_of::<ImportClash>() == 8);

/// An `@c_import` that clang refuses for the target, by its place among the imports asked about.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ImportRefusal {
    pub import: u32,
    pub error: NativeError,
}
const _: () = assert!(size_of::<ImportRefusal>() == 32);

/// What is wrong among the imports of a program that share a C function, R-057, both in the order of the imports.
#[derive(Default)]
pub struct ImportFaults {
    pub refused: Vec<ImportRefusal>,
    pub clashing: Vec<ImportClash>,
}

/// Compares each import with the first of its C function as clang passes the two on `target`, `imports` those of one
/// function side by side. Clang is asked once, not at all without an import, and once more for each import where it
/// refuses one.
pub fn imports_compare(imports: &[SharedImport], target: &Target) -> ImportFaults {
    let mut faults = ImportFaults::default();
    if imports.is_empty() {
        return faults;
    }
    let mut places: Vec<u32> =
        (0..u32::try_from(imports.len()).expect("a program imports under 2^32 functions")).collect();
    if let Ok(clashing) = imports_clashing(imports, &places, target) {
        faults.clashing = clashing;
        return faults;
    }
    // Clang names no import that it refuses, so each is asked about by itself.
    places.retain(|&import| match imports_clashing(imports, &[import], target) {
        Ok(_) => true,
        Err(error) => {
            faults.refused.push(ImportRefusal { import, error });
            false
        }
    });
    let clashing = imports_clashing(imports, &places, target);
    faults.clashing =
        clashing.unwrap_or_else(|error| panic!("clang refuses imports together that it takes alone: {error}"));
    faults
}

/// Each of the imports at `places` that clang passes differently on `target` than the first there of its C function.
fn imports_clashing(
    imports: &[SharedImport],
    places: &[u32],
    target: &Target,
) -> Result<Vec<ImportClash>, NativeError> {
    let mut describer = Describer::default();
    let mut rows = Vec::with_capacity(places.len());
    for &place in places {
        describer.layouts.clear();
        rows.push(describer.function_describe(&c_signature_lower(&imports[place as usize].signature))? as usize);
    }
    let classified = SignaturesOfTarget {
        calls: describer.tables.classify(target.triple)?,
        tables: describer.tables,
        is_pointer_apart: target.imports_are_typed(),
    };
    let mut clashing = Vec::new();
    let mut first = 0;
    for second in 0..places.len() {
        let [first_import, second_import] = [first, second].map(|index| &imports[places[index] as usize]);
        if second_import.signature.symbol != first_import.signature.symbol {
            first = second;
            continue;
        }
        let is_alike =
            second_import.is_variadic == first_import.is_variadic && classified.passes_alike(rows[first], rows[second]);
        if !is_alike {
            clashing.push(ImportClash { first: places[first], second: places[second] });
        }
    }
    Ok(clashing)
}

/// Signatures and how clang passes them on one target. `is_pointer_apart` says that a pointer and an integer of its
/// width are two types to a caller, as in an object that types its imports.
struct SignaturesOfTarget {
    calls: CCalls,
    tables: CSignatures,
    is_pointer_apart: bool,
}

/// A parameter or a result: how it crosses, and its row of the types.
#[derive(Clone, Copy)]
struct ValueCrossing {
    passing: Passing,
    type_id: u32,
}

impl SignaturesOfTarget {
    /// Whether the values of two signatures cross in the same registers and bytes.
    fn passes_alike(&self, left: usize, right: usize) -> bool {
        let (left_row, right_row) = (&self.tables.signatures[left], &self.tables.signatures[right]);
        let (left_types, right_types) = (self.parameter_types(left_row), self.parameter_types(right_row));
        if left_types.len() != right_types.len() {
            return false;
        }
        let left_result = ValueCrossing { passing: self.calls.result(left), type_id: left_row.result };
        let right_result = ValueCrossing { passing: self.calls.result(right), type_id: right_row.result };
        if !self.value_alike(left_result, right_result) {
            return false;
        }
        let crossing = |(&passing, &type_id): (&Passing, &u32)| ValueCrossing { passing, type_id };
        let left_parameters = self.calls.parameters(left).iter().zip(left_types).map(crossing);
        let right_parameters = self.calls.parameters(right).iter().zip(right_types).map(crossing);
        left_parameters.zip(right_parameters).all(|(left, right)| self.value_alike(left, right))
    }

    fn parameter_types(&self, signature: &CSignature) -> &[u32] {
        let start = signature.parameters_start as usize;
        &self.tables.parameters[start..start + signature.parameters_count as usize]
    }

    /// Two parameters or two results: the same LLVM values, or addresses of as many bytes.
    fn value_alike(&self, left_value: ValueCrossing, right_value: ValueCrossing) -> bool {
        let (left, right) = (left_value.passing, right_value.passing);
        if left.kind != right.kind || left.align_bytes != right.align_bytes || left.is_by_value != right.is_by_value {
            return false;
        }
        let size = |value: ValueCrossing| self.tables.types[value.type_id as usize].size_bytes;
        if left.kind == PassingKind::Indirect {
            return size(left_value) == size(right_value);
        }
        let register = |part: &Part| {
            let mut part = *part;
            if part.kind == PartKind::Pointer && !self.is_pointer_apart {
                part.kind = PartKind::Integer;
            }
            part
        };
        self.calls.parts(left).iter().map(register).eq(self.calls.parts(right).iter().map(register))
    }
}

// ------------------------------------------------------------------------------------------------ the LLVM prototypes

impl ClassifiedSignatures {
    fn classify(tables: &CSignatures, triple: &str) -> Result<Self, NativeError> {
        if tables.signatures.is_empty() {
            return Ok(Self::default());
        }
        let calls = tables.classify(triple)?;
        let mut prototypes = Vec::with_capacity(tables.signatures.len());
        for index in 0..tables.signatures.len() {
            prototypes.push(llvm_prototype(tables, &calls, index)?);
        }
        variadic_half_check(triple, &prototypes)?;
        Ok(Self { calls, prototypes })
    }
}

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
fn llvm_prototype(tables: &CSignatures, calls: &CCalls, index: usize) -> Result<CPrototype, NativeError> {
    let signature = tables.signatures.get(index).ok_or_else(|| c_abi_error("a signature out of range"))?;
    let result = calls.result(index);
    let result_parts = calls.parts(result);
    let mut prototype = CPrototype {
        parameters: Vec::with_capacity(signature.parameters_count as usize + 1),
        fixed: None,
        results: result_parts.iter().map(part_type).collect(),
        result_extension: result_parts.first().map_or(Extension::None, part_extension),
    };
    if result.kind == PassingKind::Indirect {
        let size = type_size(tables, signature.result)?;
        prototype.parameters.push(address_parameter(CParameterRole::ResultAddress { size, align: result.align_bytes }));
    }
    let types = tables.parameters.iter().skip(signature.parameters_start as usize);
    for (position, (passing, type_id)) in (0..).zip(calls.parameters(index).iter().zip(types)) {
        if position == signature.fixed_count {
            prototype.fixed = Some(prototype.parameters.len() as u32);
        }
        llvm_parameters_add(&mut prototype.parameters, calls, *passing, type_size(tables, *type_id)?);
    }
    if signature.fixed_count == signature.parameters_count {
        prototype.fixed = Some(prototype.parameters.len() as u32);
    }
    Ok(prototype)
}

fn type_size(tables: &CSignatures, type_id: u32) -> Result<u64, NativeError> {
    let row = tables.types.get(type_id as usize).ok_or_else(|| c_abi_error("a signature of no type"))?;
    Ok(row.size_bytes)
}

/// Adds the LLVM parameters that carry one C parameter of `size` bytes.
fn llvm_parameters_add(parameters: &mut Vec<CParameter>, calls: &CCalls, passing: Passing, size: u64) {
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

// ------------------------------------------------------------------------------------------ what LLVM cannot compile

/// LLVM 23.1.7 ends the process on a variadic call with an `f16` on `aarch64-windows`, in clang's own output too.
fn variadic_half_check(triple: &str, prototypes: &[CPrototype]) -> Result<(), NativeError> {
    if !(triple.starts_with("aarch64") && triple.contains("windows")) {
        return Ok(());
    }
    let half = ValueType::Float(Class::F16.bits());
    let takes_half = |call: &CPrototype| call.parameters.iter().any(|parameter| parameter.value_type == half);
    if prototypes.iter().any(|call| call.fixed.is_some() && takes_half(call)) {
        return Err(c_abi_error("LLVM passes no `f16` to a variadic C function on aarch64-windows"));
    }
    Ok(())
}
