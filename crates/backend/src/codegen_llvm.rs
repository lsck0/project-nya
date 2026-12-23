//! nya IR to objects through LLVM, R-069, over the facade of `crates/nya_native`: one LLVM module per file at `-O0`,
//! a file over `MODULE_FUNCTIONS_MAX` functions split into modules of at most that many in symbol order, each module
//! one job of `jobs::map`, so the objects come back in item order and are byte-identical at any thread count.
//!
//! Every nya function takes the context pointer first, R-315, and a `call` passes its caller's on; a `call_c` passes
//! none. A string literal's bytes are read-only data with a zero byte after them, outside its count, R-106. A trap
//! ends the thread's run at `llvm.trap`, where the crash handler of R-121 catches it. No `nsw`, `nuw`, `exact`,
//! `inbounds`, `noundef` or `noalias` is emitted, R-348, and every call is `notail`.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use harness::crash::PanicRecord;
use harness::jobs::{Executor, map};
use harness::log::Level;
use nya_native::{
    Address, EmitOptions, Extension, FunctionId, GlobalId, IntegerOperation, ModuleWriter, NativeError,
    OverflowOperation, Predicate, TargetOptions, ValueId, ValueType,
};

use crate::ir::opcode::Opcode;
use crate::ir::{
    Class, Instruction, IrFunction, Module, SymbolIndex, SymbolKind, Type, Value, VerifyError, module_verify,
};

/// The most functions one LLVM module holds, COMPILER_SPEC, Backends, linking and targets.
pub const MODULE_FUNCTIONS_MAX: usize = 100;

/// What every module of one build is generated with.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct CodegenOptions {
    pub target: TargetOptions,
    /// Runs LLVM's verifier over each module before code generation.
    pub verify: bool,
    /// Keeps each module's LLVM IR as text beside its object, for the backend's tests.
    pub text: bool,
}

impl CodegenOptions {
    /// The host's target, LLVM's verifier on in debug builds.
    pub fn host() -> Self {
        Self { target: TargetOptions::host(), verify: cfg!(debug_assertions), text: false }
    }

    /// The host's target at `-O2`, the `release` mode's options from P3, R-069; `text` is then the optimized module's
    /// LLVM IR.
    pub fn release() -> Self {
        harness::not_supported("P3")
    }
    /// The host's target for a debug or dev build run through ORC under `nya run` and `nya watch`: every call goes
    /// through `__nya_call_table` at the slot `slots` gives its callee's stable symbol, never to an address, R-019.
    pub fn orc(_slots: Arc<CallSlots>) -> Self {
        harness::not_supported("P4")
    }
}

/// The call table's slots by stable symbol, R-025, the map `out/cache/symbols.index` holds: append-only, so a symbol
/// keeps its slot across recompiles and a reloaded image calls through the same slots, R-019.
pub struct CallSlots {}

impl CallSlots {
    pub fn new() -> Self {
        harness::not_supported("P4")
    }

    /// The slot of `symbol`, a new one appended after the last when the map lacks it. Shared: codegen holds the map in
    /// an `Arc` and appends the slots of the symbols it meets, so the map locks inside.
    pub fn slot(&self, _symbol: &[u8]) -> u32 {
        harness::not_supported("P4")
    }
}

impl Default for CallSlots {
    fn default() -> Self {
        Self::new()
    }
}

/// One module's object.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Object {
    /// The module's name, the key objects are ordered by for the link.
    pub name: String,
    pub bytes: Vec<u8>,
    pub function_count: u32,
    /// The module's LLVM IR, when `CodegenOptions::text` asked for it.
    pub text: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum CodegenError {
    /// The IR verifier rejected the module, an internal error, Failure modes 32.
    Invalid(VerifyError),
    /// LLVM failed on the module.
    Native { module: String, error: NativeError },
    /// A module's job panicked; its record, the message naming the module, which the driver resumes into the crash
    /// funnel.
    Crashed(PanicRecord),
}

impl fmt::Display for CodegenError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(error) => write!(formatter, "{error}"),
            Self::Native { module, error } => write!(formatter, "code generation of module `{module}`: {error}"),
            Self::Crashed(record) => write!(formatter, "{}", record.message),
        }
    }
}

impl std::error::Error for CodegenError {}

impl CodegenError {
    fn crashed(module: &str, record: PanicRecord) -> Self {
        let message = format!("code generation of module `{module}` panicked: {}", record.message);
        Self::Crashed(PanicRecord { message, ..record })
    }
}

/// A verified module and its functions in symbol order, built once and shared by its parts: the order splits it and,
/// searched by symbol bytes, finds each callee's definition.
struct OrderedModule {
    module: Arc<Module>,
    /// Indices into the module's functions, sorted by their symbols' bytes, which the verifier made unique.
    order: Vec<u32>,
}

impl OrderedModule {
    fn new(module: Arc<Module>) -> Result<Self, CodegenError> {
        module_verify(&module).map_err(CodegenError::Invalid)?;
        let mut order: Vec<u32> = (0..module.functions.len() as u32).collect();
        order.sort_unstable_by(|left, right| module.function_name(*left).cmp(module.function_name(*right)));
        Ok(Self { module, order })
    }

    /// The function defining the symbol with `name`, a binary search of the order.
    fn definition(&self, name: &[u8]) -> Option<&IrFunction> {
        let position = self.order.binary_search_by(|index| self.module.function_name(*index).cmp(name)).ok()?;
        self.module.functions.get(self.order[position] as usize)
    }
}

/// One job: the functions of one file module that one LLVM module holds.
struct ModulePart {
    module: Arc<OrderedModule>,
    name: String,
    /// The part's range of the module's order.
    start: u32,
    end: u32,
}

const _: () = assert!(size_of::<ModulePart>() == 40);

impl ModulePart {
    /// The indices of the part's functions, in symbol order.
    fn functions(&self) -> &[u32] {
        self.module.order.get(self.start as usize..self.end as usize).unwrap_or_default()
    }
}

/// Splits a module into parts of at most `MODULE_FUNCTIONS_MAX` functions in symbol order; a module that fits is one
/// part under its own name, a split one's parts are named `<name>.<part>`, a name no module has, since a module's
/// name holds no `.`. The part index is zero-padded to the digits of the last one, so the names sort in part order,
/// the order the linker takes the objects in.
fn module_parts(module: Arc<OrderedModule>) -> Vec<ModulePart> {
    let count = module.order.len();
    if count <= MODULE_FUNCTIONS_MAX {
        let name = module.module.name.clone();
        return vec![ModulePart { module, name, start: 0, end: count as u32 }];
    }
    let part_count = count.div_ceil(MODULE_FUNCTIONS_MAX);
    let width = (part_count - 1).to_string().len();
    (0..part_count)
        .map(|index| ModulePart {
            module: module.clone(),
            name: format!("{}.{index:0width$}", module.module.name),
            start: (index * MODULE_FUNCTIONS_MAX) as u32,
            end: (count.min((index + 1) * MODULE_FUNCTIONS_MAX)) as u32,
        })
        .collect()
}

/// Generates every module, one job of `jobs::map` per LLVM module, and returns their objects in the order of
/// `modules` and, within a split module, of its parts. Each module is verified and ordered once, one job per module,
/// before its parts are generated; a module the verifier rejects is one error in place of its parts.
pub fn modules_generate(
    executor: &dyn Executor,
    modules: Vec<Arc<Module>>,
    options: &CodegenOptions,
) -> Vec<Result<Object, CodegenError>> {
    let names: Vec<String> = modules.iter().map(|module| module.name.clone()).collect();
    let ordered = map(executor, modules, Arc::new(OrderedModule::new));
    let mut results: Vec<Option<Result<Object, CodegenError>>> = Vec::new();
    let mut parts = Vec::new();
    let mut part_slots = Vec::new();
    for (result, module) in ordered.into_iter().zip(names) {
        match result {
            Ok(Ok(ordered)) => {
                for part in module_parts(Arc::new(ordered)) {
                    part_slots.push(results.len());
                    results.push(None);
                    parts.push(part);
                }
            }
            Ok(Err(error)) => results.push(Some(Err(error))),
            Err(record) => results.push(Some(Err(CodegenError::crashed(&module, record)))),
        }
    }
    let part_names: Vec<String> = parts.iter().map(|part| part.name.clone()).collect();
    let options = options.clone();
    let work = Arc::new(move |part: ModulePart| part_generate(&part, &options));
    for ((result, module), slot) in map(executor, parts, work).into_iter().zip(part_names).zip(part_slots) {
        results[slot] = Some(match result {
            Ok(object) => object,
            Err(record) => Err(CodegenError::crashed(&module, record)),
        });
    }
    results.into_iter().flatten().collect()
}

/// Generates one module whole, on the calling thread, as one part.
pub fn module_generate(module: &Arc<Module>, options: &CodegenOptions) -> Result<Object, CodegenError> {
    let ordered = Arc::new(OrderedModule::new(module.clone())?);
    let end = ordered.order.len() as u32;
    part_generate(&ModulePart { module: ordered, name: module.name.clone(), start: 0, end }, options)
}

/// LLVM's ORC JIT inside the compiler's own process, R-069: the native path of R-274's macros and of R-345's tier-up,
/// one `TargetMachine` per worker thread and no compile threads of its own. Each added module is one ORC module.
pub struct Jit {
    _session: (),
}

impl Jit {
    /// An LLJIT on `options`' target, which must be the host's.
    pub fn new(_options: &CodegenOptions) -> Result<Self, CodegenError> {
        harness::not_supported("P4")
    }

    /// Compiles `module` as one ORC module and links it into the compiler's process; its functions are callable once
    /// this returns.
    pub fn module_add(&mut self, _module: Arc<Module>) -> Result<(), CodegenError> {
        harness::not_supported("P4")
    }

    /// Calls the added function of `symbol`, whose parameters and result are integer scalars, with `arguments` as
    /// their bits and the JIT's own context pointer first, R-315, and returns the result's bits, sign- or
    /// zero-extended to 64 by its class.
    pub fn call(&self, _symbol: &[u8], _arguments: &[u64]) -> Result<u64, CodegenError> {
        harness::not_supported("P4")
    }

    /// The address of the added function of `symbol`'s code in the compiler's process.
    pub fn symbol_address(&self, _symbol: &[u8]) -> Result<u64, CodegenError> {
        harness::not_supported("P4")
    }

    /// The address range the JIT reserved at its start, R-069: every module's code and the call table of R-019 lie in
    /// it.
    pub fn reserved(&self) -> std::ops::Range<u64> {
        harness::not_supported("P4")
    }

    /// The addresses of the call table of R-019, one slot per added function, inside `reserved`.
    pub fn call_table(&self) -> std::ops::Range<u64> {
        harness::not_supported("P4")
    }
}

fn part_generate(part: &ModulePart, options: &CodegenOptions) -> Result<Object, CodegenError> {
    let function_count = part.functions().len() as u64;
    let _span = harness::probe!("codegen", function_count);
    let emit_options = EmitOptions { verify: options.verify, text: options.text };
    let emitted = nya_native::object_emit(&part.name, &options.target, emit_options, |writer| {
        PartWriter::new(part, writer).write()
    })
    .map_err(|error| CodegenError::Native { module: part.name.clone(), error })?;
    let bytes = emitted.object.len() as u64;
    harness::log!(Level::Debug, "codegen.module", function_count, bytes);
    harness::counter!("codegen.functions", function_count);
    harness::counter!("codegen.bytes", bytes);
    Ok(Object {
        name: part.name.clone(),
        bytes: emitted.object,
        function_count: function_count as u32,
        text: emitted.text,
    })
}

/// The LLVM type a value of an IR type has: an aggregate is its address, R-294.
fn value_type(value_type: Type) -> ValueType {
    match value_type.as_class() {
        Some(Class::Pointer) | None => ValueType::Pointer,
        Some(class) => ValueType::Integer(class.bits()),
    }
}

/// The LLVM result of a function or call returning `result`: none for `void` and for an aggregate, which the caller's
/// stack slot receives through the result address.
fn result_type(result: Type) -> Option<ValueType> {
    (!result.is_void() && result.as_layout().is_none()).then(|| value_type(result))
}

/// A nya function's LLVM parameters before its own: the context pointer, R-315, then, when it returns an aggregate,
/// the address its result is copied to.
fn leading_parameters(result: Type) -> Vec<ValueType> {
    let mut parameters = vec![ValueType::Pointer];
    if result.as_layout().is_some() {
        parameters.push(ValueType::Pointer);
    }
    parameters
}

/// How a C scalar narrower than 32 bits is widened, as clang classifies it.
fn extension(class: Class) -> Extension {
    match class {
        Class::B8 | Class::U8 | Class::U16 => Extension::Zero,
        Class::S8 | Class::S16 => Extension::Sign,
        _ => Extension::None,
    }
}

fn invalid(message: &str) -> NativeError {
    NativeError { message: format!("verified IR broke a rule codegen relies on: {message}") }
}

/// What every instruction of a function body reads: its context pointer and, for an aggregate result, the address
/// the caller's slot gives.
#[derive(Clone, Copy)]
struct Frame {
    context: ValueId,
    result_address: Option<ValueId>,
}

/// Writes one part's functions into its LLVM module.
struct PartWriter<'part, 'writer, 'context> {
    module: &'part Module,
    ordered: &'part OrderedModule,
    part: &'part ModulePart,
    writer: &'writer mut ModuleWriter<'context>,
    /// Each declared function by its symbol's bytes, so one name is declared once.
    functions: BTreeMap<&'part [u8], FunctionId>,
    /// Each string literal's global by its bytes, so equal literals share one copy.
    texts: BTreeMap<&'part [u8], GlobalId>,
}

impl<'part, 'writer, 'context> PartWriter<'part, 'writer, 'context> {
    fn new(part: &'part ModulePart, writer: &'writer mut ModuleWriter<'context>) -> Self {
        Self {
            module: &part.module.module,
            ordered: &part.module,
            part,
            writer,
            functions: BTreeMap::new(),
            texts: BTreeMap::new(),
        }
    }

    fn function_at(&self, index: u32) -> Result<&'part IrFunction, NativeError> {
        self.module.functions.get(index as usize).ok_or_else(|| invalid("a function index out of range"))
    }

    fn write(mut self) -> Result<(), NativeError> {
        let part = self.part;
        for index in part.functions() {
            let function = self.function_at(*index)?;
            self.nya_function_declare(function.symbol, &Self::signature(function))?;
        }
        for index in part.functions() {
            self.function_write(self.function_at(*index)?)?;
        }
        if let Some(entry) = self.module.entry.filter(|entry| part.functions().contains(entry)) {
            self.c_main_write(self.function_at(entry)?)?;
        }
        Ok(())
    }

    /// A nya function's LLVM parameters, the context pointer first, R-315, and the result address of an aggregate
    /// result after it, and its LLVM result.
    fn signature(function: &IrFunction) -> (Vec<ValueType>, Option<ValueType>) {
        let mut parameters = leading_parameters(function.result);
        parameters.extend(function.parameters().iter().map(|parameter| value_type(Type(*parameter))));
        (parameters, result_type(function.result))
    }

    fn nya_function_declare(
        &mut self,
        symbol: SymbolIndex,
        signature: &(Vec<ValueType>, Option<ValueType>),
    ) -> Result<FunctionId, NativeError> {
        let entry = self.module.symbols.get(symbol).ok_or_else(|| invalid("a symbol out of range"))?;
        let name = self.module.symbols.symbol_bytes(entry);
        if let Some(function) = self.functions.get(name) {
            return Ok(*function);
        }
        let text = std::str::from_utf8(name).map_err(|_| invalid("a function symbol that is not UTF-8"))?;
        let function = self.writer.function_declare(text, &signature.0, signature.1)?;
        self.functions.insert(name, function);
        Ok(function)
    }

    /// The callee of a `call`: its definition's signature when this module defines it, else the call's own.
    fn callee_declare(
        &mut self,
        function: &IrFunction,
        instruction: &Instruction,
        values: &[Option<(ValueId, Type)>],
        arguments: &[u32],
    ) -> Result<FunctionId, NativeError> {
        let callee = SymbolIndex(instruction.operands[0]);
        let entry = self.module.symbols.get(callee).ok_or_else(|| invalid("a callee out of range"))?;
        let signature = match self.ordered.definition(self.module.symbols.symbol_bytes(entry)) {
            Some(definition) => Self::signature(definition),
            None => {
                let mut parameters = leading_parameters(instruction.type_word);
                for argument in arguments {
                    parameters.push(value_type(Self::operand(function, values, *argument)?.1));
                }
                (parameters, result_type(instruction.type_word))
            }
        };
        self.nya_function_declare(callee, &signature)
    }

    /// The address a relocation names: a string literal's global, its zero byte after its count, R-106, or a C
    /// function, declared once by name; its LLVM type is never read, since every call through it states its own.
    fn symbol_address(&mut self, symbol: SymbolIndex) -> Result<Address, NativeError> {
        let entry = self.module.symbols.get(symbol).ok_or_else(|| invalid("a relocation out of range"))?;
        let bytes = self.module.symbols.symbol_bytes(entry);
        match entry.kind {
            SymbolKind::Text => {
                if let Some(global) = self.texts.get(bytes) {
                    return Ok(Address::Global(*global));
                }
                let mut terminated = Vec::with_capacity(bytes.len() + 1);
                terminated.extend_from_slice(bytes);
                terminated.push(0);
                let global = self.writer.constant_global(&terminated, &[], 1)?;
                self.texts.insert(bytes, global);
                Ok(Address::Global(global))
            }
            SymbolKind::CFunction => {
                if let Some(function) = self.functions.get(bytes) {
                    return Ok(Address::Function(*function));
                }
                let text = std::str::from_utf8(bytes).map_err(|_| invalid("a C symbol that is not UTF-8"))?;
                let function = self.writer.function_declare(text, &[], None)?;
                self.functions.insert(bytes, function);
                Ok(Address::Function(function))
            }
            SymbolKind::Function => Err(invalid("a relocation naming a nya function")),
        }
    }

    fn operand(
        function: &IrFunction,
        values: &[Option<(ValueId, Type)>],
        operand: u32,
    ) -> Result<(ValueId, Type), NativeError> {
        let block = function.entry().ok_or_else(|| invalid("a function without a block"))?;
        let slot = match Value(operand).as_argument() {
            Some(extra_index) => extra_index.checked_sub(block.arguments_start).map(|position| position as usize),
            None => Some(block.argument_count as usize + operand as usize),
        };
        slot.and_then(|slot| values.get(slot).copied().flatten()).ok_or_else(|| invalid("an operand without a value"))
    }

    fn function_write(&mut self, function: &IrFunction) -> Result<(), NativeError> {
        let llvm_function = self.nya_function_declare(function.symbol, &Self::signature(function))?;
        self.writer.body_begin(llvm_function)?;
        let context = self.writer.parameter(0)?;
        let leading = leading_parameters(function.result).len() as u32;
        let result_address = if leading > 1 { Some(self.writer.parameter(1)?) } else { None };
        let block = function.entry().ok_or_else(|| invalid("a function without a block"))?;
        // A block argument's value sits at its position, an instruction's after the arguments.
        let mut values: Vec<Option<(ValueId, Type)>> =
            Vec::with_capacity(block.argument_count as usize + function.instructions.len());
        for (position, parameter) in function.parameters().iter().enumerate() {
            values.push(Some((self.writer.parameter(position as u32 + leading)?, Type(*parameter))));
        }
        let frame = Frame { context, result_address };
        for (index, instruction) in function.instructions.iter().enumerate() {
            let value = match self.instruction_write(function, instruction, &values, frame)? {
                Some(value) => {
                    let value_type = function.value_type(Value(index as u32));
                    Some((value, value_type.ok_or_else(|| invalid("an instruction value without an IR type"))?))
                }
                None => None,
            };
            values.push(value);
        }
        Ok(())
    }

    /// Copies an aggregate of `layout_type` field by field from one address to another, a nested aggregate through its
    /// own fields.
    fn aggregate_copy(
        &mut self,
        function: &IrFunction,
        layout_type: Type,
        from: ValueId,
        to: ValueId,
    ) -> Result<(), NativeError> {
        let layout = function.layout(layout_type).ok_or_else(|| invalid("an aggregate without a layout"))?;
        for index in 0..layout.field_count {
            let field = function.field(layout, index).ok_or_else(|| invalid("a layout without its fields"))?;
            let field_from = self.writer.offset_address(from, field.offset)?;
            let field_to = self.writer.offset_address(to, field.offset)?;
            match field.field_type.as_class() {
                Some(class) => {
                    let value = self.writer.load(value_type(field.field_type), field_from, class.bytes())?;
                    self.writer.store(value, field_to, class.bytes())?;
                }
                None => self.aggregate_copy(function, field.field_type, field_from, field_to)?,
            }
        }
        Ok(())
    }

    fn class_of(value_type: Type) -> Result<Class, NativeError> {
        value_type.as_class().ok_or_else(|| invalid("an aggregate where a scalar stands"))
    }

    fn instruction_write(
        &mut self,
        function: &IrFunction,
        instruction: &Instruction,
        values: &[Option<(ValueId, Type)>],
        frame: Frame,
    ) -> Result<Option<ValueId>, NativeError> {
        let context = frame.context;
        let [first, second] = instruction.operands;
        let operand = |operand: u32| Self::operand(function, values, operand);
        let binary = |writer: &mut ModuleWriter<'_>, operation: IntegerOperation| {
            writer.integer_binary(operation, operand(first)?.0, operand(second)?.0)
        };
        let value = match instruction.opcode {
            Opcode::Const => self.constant_write(function, instruction)?,
            Opcode::Call => {
                let list = function.list(second).ok_or_else(|| invalid("a call without arguments"))?;
                let callee = self.callee_declare(function, instruction, values, list)?;
                let mut arguments = vec![context];
                let result_slot = match function.layout(instruction.type_word) {
                    Some(layout) => Some(self.writer.stack_slot(layout.size, layout.align)?),
                    None => None,
                };
                arguments.extend(result_slot);
                for argument in list {
                    arguments.push(operand(*argument)?.0);
                }
                let returned = self.writer.call(callee, &arguments)?;
                return Ok(result_slot.or(returned));
            }
            Opcode::Add | Opcode::Sub | Opcode::Mul => {
                let class = Self::class_of(instruction.type_word)?;
                let operation = overflow_operation(instruction.opcode, class.is_signed());
                let (wrapped, overflowed) =
                    self.writer.integer_overflow(operation, operand(first)?.0, operand(second)?.0)?;
                self.writer.trap_when(overflowed)?;
                wrapped
            }
            Opcode::AddWrap => binary(self.writer, IntegerOperation::Add)?,
            Opcode::SubWrap => binary(self.writer, IntegerOperation::Subtract)?,
            Opcode::MulWrap => binary(self.writer, IntegerOperation::Multiply)?,
            Opcode::And => binary(self.writer, IntegerOperation::And)?,
            Opcode::Or => binary(self.writer, IntegerOperation::Or)?,
            Opcode::Xor => binary(self.writer, IntegerOperation::Xor)?,
            Opcode::Not => {
                let class = Self::class_of(instruction.type_word)?;
                let ones = self.writer.integer_constant(class.bits(), u128::MAX)?;
                self.writer.integer_binary(IntegerOperation::Xor, operand(first)?.0, ones)?
            }
            Opcode::AddOverflow | Opcode::SubOverflow | Opcode::MulOverflow => {
                let layout =
                    function.layout(instruction.type_word).ok_or_else(|| invalid("a tuple without a layout"))?;
                let field = |index| function.field(layout, index).ok_or_else(|| invalid("a tuple without its fields"));
                let (value_field, flag_field) = (field(0)?, field(1)?);
                let class = Self::class_of(value_field.field_type)?;
                let operation = overflow_operation(instruction.opcode, class.is_signed());
                let writer = &mut *self.writer;
                let (wrapped, overflowed) =
                    writer.integer_overflow(operation, operand(first)?.0, operand(second)?.0)?;
                let slot = writer.stack_slot(layout.size, layout.align)?;
                let value_place = writer.offset_address(slot, value_field.offset)?;
                writer.store(wrapped, value_place, class.bytes())?;
                let flag = writer.integer_resize(overflowed, Class::B8.bits(), false)?;
                let flag_place = writer.offset_address(slot, flag_field.offset)?;
                writer.store(flag, flag_place, 1)?;
                slot
            }
            Opcode::Div | Opcode::Rem => {
                let class = Self::class_of(instruction.type_word)?;
                let (left, right) = (operand(first)?.0, operand(second)?.0);
                let writer = &mut *self.writer;
                let zero = writer.integer_constant(class.bits(), 0)?;
                let divisor_zero = writer.compare(Predicate::Equal, right, zero)?;
                writer.trap_when(divisor_zero)?;
                if class.is_signed() {
                    let minimum = writer.integer_constant(class.bits(), 1u128 << (class.bits() - 1))?;
                    let minus_one = writer.integer_constant(class.bits(), u128::MAX)?;
                    let left_minimum = writer.compare(Predicate::Equal, left, minimum)?;
                    let right_minus_one = writer.compare(Predicate::Equal, right, minus_one)?;
                    let overflows = writer.integer_binary(IntegerOperation::And, left_minimum, right_minus_one)?;
                    writer.trap_when(overflows)?;
                }
                let operation = match (instruction.opcode == Opcode::Div, class.is_signed()) {
                    (true, true) => IntegerOperation::DivideSigned,
                    (true, false) => IntegerOperation::DivideUnsigned,
                    (false, true) => IntegerOperation::RemainderSigned,
                    (false, false) => IntegerOperation::RemainderUnsigned,
                };
                writer.integer_binary(operation, left, right)?
            }
            Opcode::Shl | Opcode::Shr => {
                let class = Self::class_of(instruction.type_word)?;
                let (count, count_type) = operand(second)?;
                let count_class = Self::class_of(count_type)?;
                let writer = &mut *self.writer;
                let width = writer.integer_constant(count_class.bits(), u128::from(class.bits()))?;
                let past_width = writer.compare(Predicate::GreaterOrEqualUnsigned, count, width)?;
                writer.trap_when(past_width)?;
                let count = writer.integer_resize(count, class.bits(), false)?;
                let operation = match (instruction.opcode == Opcode::Shl, class.is_signed()) {
                    (true, _) => IntegerOperation::ShiftLeft,
                    (false, true) => IntegerOperation::ShiftRightArithmetic,
                    (false, false) => IntegerOperation::ShiftRightLogical,
                };
                writer.integer_binary(operation, operand(first)?.0, count)?
            }
            opcode @ (Opcode::CompareEq
            | Opcode::CompareNe
            | Opcode::CompareLt
            | Opcode::CompareLe
            | Opcode::CompareGt
            | Opcode::CompareGe) => {
                let (left, left_type) = operand(first)?;
                let signed = left_type.as_class().is_some_and(Class::is_signed);
                self.writer.compare(predicate(opcode, signed), left, operand(second)?.0)?
            }
            Opcode::Convert => {
                let (source_value, source_type) = operand(first)?;
                let source = Self::class_of(source_type)?;
                let target = Self::class_of(instruction.type_word)?;
                convert_write(self.writer, source_value, source, target)?
            }
            Opcode::ConvertWrap => {
                let target = Self::class_of(instruction.type_word)?;
                self.writer.integer_resize(operand(first)?.0, target.bits(), false)?
            }
            Opcode::Field => {
                let layout = function.layout(instruction.type_word).ok_or_else(|| invalid("a field of no layout"))?;
                let field = function.field(layout, second).ok_or_else(|| invalid("a field out of its layout"))?;
                self.writer.offset_address(operand(first)?.0, field.offset)?
            }
            Opcode::Load => {
                let class = Self::class_of(instruction.type_word)?;
                let place = operand(first)?.0;
                if class == Class::B1 {
                    let byte = self.writer.load(ValueType::Integer(8), place, 1)?;
                    self.writer.integer_resize(byte, 1, false)?
                } else {
                    self.writer.load(value_type(instruction.type_word), place, class.bytes())?
                }
            }
            Opcode::CallC => {
                let list = function.list(second).ok_or_else(|| invalid("a C call without arguments"))?;
                let mut parameters = Vec::with_capacity(list.len());
                let mut arguments = Vec::with_capacity(list.len());
                let mut extensions = Vec::with_capacity(list.len());
                for argument in list {
                    let (value, argument_type) = operand(*argument)?;
                    let class = Self::class_of(argument_type)?;
                    parameters.push(value_type(argument_type));
                    arguments.push(value);
                    extensions.push(extension(class));
                }
                let result = Self::class_of(instruction.type_word)?;
                let callee = operand(first)?.0;
                return self.writer.call_c(
                    callee,
                    &parameters,
                    result_type(instruction.type_word),
                    &arguments,
                    &extensions,
                    extension(result),
                );
            }
            Opcode::Return => {
                let returned = if first == Value::NONE.0 { None } else { Some(operand(first)?) };
                match (returned, frame.result_address) {
                    (Some((address, layout_type)), Some(result_address)) => {
                        self.aggregate_copy(function, layout_type, address, result_address)?;
                        self.writer.return_value(None)?;
                    }
                    (returned, _) => self.writer.return_value(returned.map(|(value, _)| value))?,
                }
                return Ok(None);
            }
        };
        Ok(Some(value))
    }

    fn constant_write(&mut self, function: &IrFunction, instruction: &Instruction) -> Result<ValueId, NativeError> {
        let constant =
            function.constant(instruction.operands[0]).ok_or_else(|| invalid("a constant without its record"))?;
        if let Some(layout) = function.layout(instruction.type_word) {
            let mut relocations = Vec::with_capacity(constant.relocations.len());
            for (offset, symbol) in constant.relocation_pairs() {
                relocations.push((offset, self.symbol_address(symbol)?));
            }
            let bytes: Vec<u8> = constant.bytes().collect();
            let global = self.writer.constant_global(&bytes, &relocations, layout.align)?;
            return self.writer.address(Address::Global(global));
        }
        let class = Self::class_of(instruction.type_word)?;
        if let Some((_, symbol)) = constant.relocation_pairs().next() {
            let address = self.symbol_address(symbol)?;
            return self.writer.address(address);
        }
        if class == Class::Pointer {
            return self.writer.pointer_null();
        }
        let mut bytes = [0u8; 16];
        for (slot, byte) in bytes.iter_mut().zip(constant.bytes()) {
            *slot = byte;
        }
        self.writer.integer_constant(class.bits(), u128::from_le_bytes(bytes))
    }

    /// The C `main` until the `root` item lands: it builds the empty context, calls the root file's `main` with it
    /// and returns 0.
    fn c_main_write(&mut self, entry: &IrFunction) -> Result<(), NativeError> {
        // temporary(empty_context): until P5
        let root = self.nya_function_declare(entry.symbol, &Self::signature(entry))?;
        let main = self.writer.function_declare("main", &[], Some(ValueType::Integer(32)))?;
        self.writer.body_begin(main)?;
        let context = self.writer.stack_slot(0, 8)?;
        self.writer.call(root, &[context])?;
        let zero = self.writer.integer_constant(32, 0)?;
        self.writer.return_value(Some(zero))
    }
}

fn overflow_operation(opcode: Opcode, signed: bool) -> OverflowOperation {
    match (opcode, signed) {
        (Opcode::Add | Opcode::AddOverflow, false) => OverflowOperation::AddUnsigned,
        (Opcode::Add | Opcode::AddOverflow, true) => OverflowOperation::AddSigned,
        (Opcode::Sub | Opcode::SubOverflow, false) => OverflowOperation::SubtractUnsigned,
        (Opcode::Sub | Opcode::SubOverflow, true) => OverflowOperation::SubtractSigned,
        (_, false) => OverflowOperation::MultiplyUnsigned,
        (_, true) => OverflowOperation::MultiplySigned,
    }
}

fn predicate(opcode: Opcode, signed: bool) -> Predicate {
    match (opcode, signed) {
        (Opcode::CompareEq, _) => Predicate::Equal,
        (Opcode::CompareNe, _) => Predicate::NotEqual,
        (Opcode::CompareLt, false) => Predicate::LessUnsigned,
        (Opcode::CompareLt, true) => Predicate::LessSigned,
        (Opcode::CompareLe, false) => Predicate::LessOrEqualUnsigned,
        (Opcode::CompareLe, true) => Predicate::LessOrEqualSigned,
        (Opcode::CompareGt, false) => Predicate::GreaterUnsigned,
        (Opcode::CompareGt, true) => Predicate::GreaterSigned,
        (_, false) => Predicate::GreaterOrEqualUnsigned,
        (_, true) => Predicate::GreaterOrEqualSigned,
    }
}

/// An exact conversion between integers, `b1` and `b8`, the booleans as unsigned: the value is resized and traps
/// `overflow` when the target does not hold it, a narrowing that does not round-trip or a sign the target lacks, and
/// for `b8`, which holds only 0 and 1, R-329, any other value.
fn convert_write(
    writer: &mut ModuleWriter<'_>,
    value: ValueId,
    source: Class,
    target: Class,
) -> Result<ValueId, NativeError> {
    let (source_bits, target_bits) = (source.bits(), target.bits());
    let resized = writer.integer_resize(value, target_bits, source.is_signed())?;
    if target == Class::B8 {
        if source_bits > 1 {
            let one = writer.integer_constant(source_bits, 1)?;
            let not_boolean = writer.compare(Predicate::GreaterUnsigned, value, one)?;
            writer.trap_when(not_boolean)?;
        }
        return Ok(resized);
    }
    if target_bits < source_bits {
        let back = writer.integer_resize(resized, source_bits, target.is_signed())?;
        let changed = writer.compare(Predicate::NotEqual, back, value)?;
        writer.trap_when(changed)?;
    }
    if source.is_signed() && !target.is_signed() {
        let zero = writer.integer_constant(source_bits, 0)?;
        let negative = writer.compare(Predicate::LessSigned, value, zero)?;
        writer.trap_when(negative)?;
    } else if !source.is_signed() && target.is_signed() && target_bits <= source_bits {
        let zero = writer.integer_constant(target_bits, 0)?;
        let negative = writer.compare(Predicate::LessSigned, resized, zero)?;
        writer.trap_when(negative)?;
    }
    Ok(resized)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{FunctionBuilder, Symbols};

    fn module_with(functions: usize) -> Arc<OrderedModule> {
        let mut symbols = Symbols::default();
        let functions = (0..functions)
            .map(|index| {
                let symbol = symbols.add(SymbolKind::Function, format!("unit.f{index:03}").as_bytes());
                let mut builder = FunctionBuilder::new(symbol, &[], Type::VOID);
                builder.return_value(None);
                builder.finish()
            })
            .collect();
        let module = Arc::new(Module { name: "unit".to_owned(), symbols, functions, entry: None });
        Arc::new(OrderedModule::new(module).expect("the module verifies"))
    }

    #[test]
    fn small_module_is_one_part_under_its_name() {
        let parts = module_parts(module_with(3));
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].name, "unit");
        assert_eq!(parts[0].functions(), [0, 1, 2]);
    }

    #[test]
    fn large_module_splits_in_symbol_order() {
        let parts = module_parts(module_with(MODULE_FUNCTIONS_MAX * 2 + 1));
        let names: Vec<&str> = parts.iter().map(|part| part.name.as_str()).collect();
        assert_eq!(names, ["unit.0", "unit.1", "unit.2"]);
        assert!(parts.iter().all(|part| part.functions().len() <= MODULE_FUNCTIONS_MAX));
        assert_eq!(parts[2].functions(), [(MODULE_FUNCTIONS_MAX * 2) as u32]);
    }

    #[test]
    fn part_names_sort_in_part_order_past_ten_parts() {
        let parts = module_parts(module_with(MODULE_FUNCTIONS_MAX * 11 + 1));
        let names: Vec<&str> = parts.iter().map(|part| part.name.as_str()).collect();
        assert_eq!(names.len(), 12);
        assert_eq!((names[0], names[2], names[11]), ("unit.00", "unit.02", "unit.11"));
        assert!(names.is_sorted(), "{names:?}");
    }

    #[test]
    fn narrow_c_scalars_extend_as_clang_does() {
        assert_eq!(extension(Class::U8), Extension::Zero);
        assert_eq!(extension(Class::S16), Extension::Sign);
        assert_eq!(extension(Class::U32), Extension::None);
        assert_eq!(extension(Class::Pointer), Extension::None);
    }
}
