//! nya IR to objects through LLVM, R-069, over the facade of `crates/nya_native`: one LLVM module per file at `-O0`,
//! a file over `MODULE_FUNCTIONS_MAX` functions split into modules of at most that many in symbol order, each module
//! one job of `jobs::map`, so the objects come back in item order and are byte-identical at any thread count.
//!
//! Every nya function takes the context pointer first, R-315, and a `call` passes its caller's on; a `call_c` passes
//! none. A string literal's bytes are read-only data with a zero byte after them, outside its count, R-106. A trap
//! ends the thread's run at `llvm.trap`, and `trap_write` writes every one, with its kind and site. A block argument is
//! a phi of its LLVM block, and an edge that would give one block two values for it goes through a block of its own.
//! The IR is shaped for FastISel, R-294: a `switch`, which it selects none of, is a search over its sorted values in
//! compares and branches, a `b1` is a byte holding 0 or 1, an `i1` lives only between a compare and its branch or its
//! byte, a nya prototype takes and returns an 8- or 16-bit class as `i32`, and narrow checked arithmetic and division
//! run at `i32` on `aarch64`. No `nsw`, `nuw`, `exact`, `inbounds`, `noundef` or `noalias` is emitted, R-348, and every
//! call is `notail`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use harness::crash::PanicRecord;
use harness::jobs::{Executor, map};
use harness::log::Level;
use nya_native::{
    Address, Architecture, ArgumentId, BlockId, EmitOptions, Extension, FunctionId, GlobalId, IntegerOperation,
    ModuleWriter, NativeError, OverflowOperation, Predicate, TargetOptions, ValueId, ValueType,
};

use crate::ir::opcode::{Opcode, TrapKind};
use crate::ir::{
    Class, Edge, Instruction, IrFunction, Module, SymbolIndex, SymbolKind, TrapSite, Type, Value, VerifyError,
    module_verify,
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
    /// LLVM failed on the module, or codegen broke a rule of the facade: the compiler's own fault, since a verified
    /// module is written and emitted in memory, touching nothing of the machine's.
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

/// A function's LLVM parameters and result.
type Signature = (Vec<ValueType>, Option<ValueType>);

/// The LLVM signature a file module's calls give a function it does not define: the first one's in symbol order, and
/// whether every other agrees.
struct ImportSignature {
    parameters: Vec<ValueType>,
    result: Option<ValueType>,
    agreed: bool,
}

/// The signature of each function that `module` does not define and names by address, by its symbol's bytes, as the
/// calls of its functions, taken in `order`, give it. An address says nothing of a function's type, and no call of the
/// module may either.
fn import_signatures(module: &Module, order: &[u32]) -> BTreeMap<Box<[u8]>, ImportSignature> {
    let functions = || order.iter().filter_map(|index| module.functions.get(*index as usize));
    let nya_functions: BTreeSet<&[u8]> = functions()
        .flat_map(|function| function.instructions.iter().map(move |instruction| (function, instruction)))
        .filter(|(_, instruction)| instruction.opcode == Opcode::Const)
        .filter_map(|(function, instruction)| function.constant(instruction.operands[0]))
        .flat_map(|constant| constant.relocations)
        .filter_map(|[_, symbol]| module.symbols.get(SymbolIndex(*symbol)))
        .filter(|symbol| symbol.kind == SymbolKind::Function)
        .map(|symbol| module.symbols.symbol_bytes(symbol))
        .collect();
    let mut signatures: BTreeMap<Box<[u8]>, ImportSignature> = BTreeMap::new();
    for function in functions() {
        for instruction in &function.instructions {
            let [callee, list] = instruction.operands;
            let is_c = instruction.opcode == Opcode::CallC;
            let symbol = match instruction.opcode {
                Opcode::CallC => Value(callee)
                    .as_instruction()
                    .and_then(|index| function.instruction(index))
                    .filter(|address| address.opcode == Opcode::Const)
                    .and_then(|address| function.constant(address.operands[0]))
                    .and_then(|constant| constant.relocation_pairs().next())
                    .and_then(|(_, symbol)| module.symbols.get(symbol))
                    .filter(|symbol| symbol.kind == SymbolKind::CFunction),
                Opcode::Call => module.symbols.get(SymbolIndex(callee)),
                _ => None,
            };
            let Some(name) = symbol.map(|symbol| module.symbols.symbol_bytes(symbol)) else { continue };
            if !is_c && !nya_functions.contains(name) {
                continue;
            }
            let arguments = function.list(list).unwrap_or_default();
            let types = arguments.iter().filter_map(|argument| function.value_type(Value(*argument)));
            let result = instruction.type_word;
            let (parameters, result) = if is_c {
                (types.map(value_type).collect(), call_result(result, value_type))
            } else {
                nya_signature(result, types)
            };
            match signatures.get_mut(name) {
                Some(first) => first.agreed &= first.parameters == parameters && first.result == result,
                None => {
                    signatures.insert(name.into(), ImportSignature { parameters, result, agreed: true });
                }
            }
        }
    }
    signatures
}

/// A verified module and its functions in symbol order, built once and shared by its parts: the order splits it and,
/// searched by symbol bytes, finds each callee's definition. The import signatures are the whole module's, so what a
/// part declares never depends on where the split falls.
struct OrderedModule {
    module: Arc<Module>,
    /// Indices into the module's functions, sorted by their symbols' bytes, which the verifier made unique.
    order: Vec<u32>,
    import_signatures: BTreeMap<Box<[u8]>, ImportSignature>,
}

impl OrderedModule {
    fn new(module: Arc<Module>) -> Result<Self, CodegenError> {
        module_verify(&module).map_err(CodegenError::Invalid)?;
        let mut order: Vec<u32> = (0..module.functions.len() as u32).collect();
        order.sort_unstable_by(|left, right| module.function_name(*left).cmp(module.function_name(*right)));
        let import_signatures = import_signatures(&module, &order);
        Ok(Self { module, order, import_signatures })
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
        PartWriter::new(part, writer, &options.target)?.write()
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

/// The width of the integer LLVM holds a value of `class` in: its bytes', so a `b1` is an `i8` of 0 or 1, R-294.
fn value_bits(class: Class) -> u32 {
    class.bytes() * 8
}

/// The LLVM type a value of an IR type has: an aggregate is its address, R-294.
fn value_type(value_type: Type) -> ValueType {
    match value_type.as_class() {
        Some(Class::Pointer) | None => ValueType::Pointer,
        Some(class) => ValueType::Integer(value_bits(class)),
    }
}

/// The least width of an integer in a nya prototype: FastISel lowers no narrower parameter on `x86_64` and no narrower
/// result on `aarch64`, so an 8- or 16-bit class is widened by its sign at the call or the return and truncated on the
/// other side, R-294.
const PROTOTYPE_BITS_MIN: u32 = 32;

/// The class of a value narrower than its place in a nya prototype.
fn prototype_narrow(value_type: Type) -> Option<Class> {
    value_type.as_class().filter(|class| *class != Class::Void && value_bits(*class) < PROTOTYPE_BITS_MIN)
}

/// The LLVM type a value of an IR type has as a nya parameter or result.
fn prototype_type(crossing: Type) -> ValueType {
    if prototype_narrow(crossing).is_some() { ValueType::Integer(PROTOTYPE_BITS_MIN) } else { value_type(crossing) }
}

/// The LLVM result of a call returning `result`, `result_type` its type when it is a scalar: none for `void` and for an
/// aggregate, which the caller's stack slot receives through the result address.
fn call_result(result: Type, result_type: impl Fn(Type) -> ValueType) -> Option<ValueType> {
    (!result.is_void() && result.as_layout().is_none()).then(|| result_type(result))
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

/// The LLVM parameters and result of a nya function returning `result` and taking `parameters`.
fn nya_signature(result: Type, parameters: impl Iterator<Item = Type>) -> Signature {
    let mut types = leading_parameters(result);
    types.extend(parameters.map(prototype_type));
    (types, call_result(result, prototype_type))
}

/// How a C scalar is widened in its register, as clang 23.1.7 classifies it for the target: a class under 32 bits by
/// its own sign, and on `riscv64` a 32-bit one, `u32` too, by sign to 64. The ABIs of `aarch64` and of Windows leave
/// the upper bits to whoever reads them, a boolean on Windows apart, so there a widened result would be a false
/// promise.
// temporary(c_scalar_classes): until P3
fn extension(class: Class, target: &TargetOptions, architecture: Architecture) -> Extension {
    if architecture == Architecture::Aarch64 || (target.is_windows() && class != Class::B8) {
        return Extension::None;
    }
    match class {
        Class::B8 | Class::U8 | Class::U16 => Extension::Zero,
        Class::S8 | Class::S16 => Extension::Sign,
        Class::U32 | Class::S32 if architecture == Architecture::Riscv64 => Extension::Sign,
        _ => Extension::None,
    }
}

/// Refuses a scalar whose C form is not its class's register: `x86_64-windows` passes a 128-bit integer by a pointer
/// and returns it in a vector register, which clang's classifier lowers, R-303.
// temporary(c_scalar_classes): until P3
fn c_scalar_check(class: Class, target: &TargetOptions, architecture: Architecture) {
    if class.bits() == 128 && target.is_windows() && architecture == Architecture::X86_64 {
        harness::not_supported("P3");
    }
}

fn invalid(message: &str) -> NativeError {
    NativeError { message: format!("verified IR broke a rule codegen relies on: {message}") }
}

/// A function body being written: its context pointer, for an aggregate result the address the caller's slot gives,
/// its blocks and the value each argument and instruction gave.
struct Body<'module> {
    function: &'module IrFunction,
    context: ValueId,
    result_address: Option<ValueId>,
    blocks: Vec<BlockId>,
    /// Each block's first position in `arguments`.
    argument_starts: Vec<u32>,
    /// Each block argument's value, in block order, and where an edge passes it, `None` for a parameter.
    arguments: Vec<(ValueId, Option<ArgumentId>)>,
    instructions: Vec<Option<(ValueId, Type)>>,
}

impl Body<'_> {
    /// An operand's value and type.
    fn operand(&self, operand: u32) -> Result<(ValueId, Type), NativeError> {
        let value = Value(operand);
        let found = match value.as_argument() {
            Some(argument) => self.function.argument_block(argument).and_then(|block| {
                let position = argument - self.function.blocks[block as usize].arguments_start;
                let slot = self.argument_starts.get(block as usize)? + position;
                Some((self.arguments.get(slot as usize)?.0, self.function.value_type(value)?))
            }),
            None => self.instructions.get(operand as usize).copied().flatten(),
        };
        found.ok_or_else(|| invalid("an operand without a value"))
    }

    fn value(&self, operand: u32) -> Result<ValueId, NativeError> {
        self.operand(operand).map(|(value, _)| value)
    }

    /// Where the edges into `block` pass its arguments.
    fn block_arguments(&self, block: u32) -> &[(ValueId, Option<ArgumentId>)] {
        let start = self.argument_starts.get(block as usize).map_or(0, |start| *start as usize);
        let count = self.function.blocks.get(block as usize).map_or(0, |block| block.argument_count as usize);
        self.arguments.get(start..start + count).unwrap_or_default()
    }
}

/// The cases of a `switch` a run of compares equal tells apart before the search halves them.
const SWITCH_RUN_MAX: usize = 4;

/// Writes one part's functions into its LLVM module.
struct PartWriter<'part, 'writer, 'context> {
    module: &'part Module,
    ordered: &'part OrderedModule,
    part: &'part ModulePart,
    writer: &'writer mut ModuleWriter<'context>,
    target: &'part TargetOptions,
    architecture: Architecture,
    /// Each declared function by its symbol's bytes, so one name is declared once.
    functions: BTreeMap<&'part [u8], FunctionId>,
    /// Each string literal's global by its bytes, so equal literals share one copy.
    texts: BTreeMap<&'part [u8], GlobalId>,
}

impl<'part, 'writer, 'context> PartWriter<'part, 'writer, 'context> {
    fn new(
        part: &'part ModulePart,
        writer: &'writer mut ModuleWriter<'context>,
        target: &'part TargetOptions,
    ) -> Result<Self, NativeError> {
        Ok(Self {
            module: &part.module.module,
            ordered: &part.module,
            part,
            writer,
            target,
            architecture: target.architecture()?,
            functions: BTreeMap::new(),
            texts: BTreeMap::new(),
        })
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
    fn signature(function: &IrFunction) -> Signature {
        nya_signature(function.result, function.parameters().iter().map(|parameter| Type(*parameter)))
    }

    fn nya_function_declare(&mut self, symbol: SymbolIndex, signature: &Signature) -> Result<FunctionId, NativeError> {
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

    /// The LLVM parameters and result of a call of `result` passing `arguments`.
    fn call_signature(body: &Body<'_>, result: Type, arguments: &[u32]) -> Result<Signature, NativeError> {
        let types: Vec<Type> =
            arguments.iter().map(|argument| Ok(body.operand(*argument)?.1)).collect::<Result<_, NativeError>>()?;
        Ok(nya_signature(result, types.into_iter()))
    }

    /// A `call` or `call_value`: the context first, R-315, then for an aggregate result a slot of the caller's its
    /// bytes are written to, whose address is the call's value.
    fn call_write(&mut self, body: &Body<'part>, instruction: &Instruction) -> Result<Option<ValueId>, NativeError> {
        let [callee, list] = instruction.operands;
        let list = body.function.list(list).ok_or_else(|| invalid("a call without arguments"))?;
        let result = instruction.type_word;
        let result_slot = match body.function.layout(result) {
            Some(layout) => Some(self.writer.stack_slot(layout.size, layout.align)?),
            None => None,
        };
        let mut arguments = vec![body.context];
        arguments.extend(result_slot);
        for argument in list {
            let (value, argument_type) = body.operand(*argument)?;
            arguments.push(self.prototype_enter(value, argument_type)?);
        }
        let signature = Self::call_signature(body, result, list)?;
        let returned = if instruction.opcode == Opcode::CallValue {
            self.writer.call_value(body.value(callee)?, &signature.0, signature.1, &arguments)?
        } else {
            let symbol = SymbolIndex(callee);
            let function = self.nya_function_declare(symbol, &signature)?;
            self.writer.call(function, &arguments)?
        };
        match (returned, result_slot) {
            (Some(returned), None) => self.prototype_leave(returned, result).map(Some),
            (_, result_slot) => Ok(result_slot),
        }
    }

    /// The address a relocation names: a string literal's global, its zero byte after its count, R-106, or a function,
    /// declared once by name with its definition's signature or, when the file module defines none, that of the module's
    /// first call of it. Each C call states its own type again, which is all native code reads, but WebAssembly types
    /// the function itself, so there a function whose address no call of the module types, or two C calls type apart, is
    /// refused.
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
                let (parameters, result) = self.import_signature(text)?.unwrap_or_default();
                let function = self.writer.function_declare(text, &parameters, result)?;
                self.functions.insert(bytes, function);
                Ok(Address::Function(function))
            }
            SymbolKind::Function => {
                if let Some(function) = self.functions.get(bytes) {
                    return Ok(Address::Function(*function));
                }
                let signature = match self.ordered.definition(bytes) {
                    Some(definition) => Self::signature(definition),
                    None => {
                        let text = std::str::from_utf8(bytes).map_err(|_| invalid("a symbol that is not UTF-8"))?;
                        self.import_signature(text)?.unwrap_or_else(|| nya_signature(Type::VOID, std::iter::empty()))
                    }
                };
                Ok(Address::Function(self.nya_function_declare(symbol, &signature)?))
            }
        }
    }

    /// The signature the file module's calls give the function `name` it does not define, `None` for no call. On
    /// `wasm64`, where the object holds it, none and two that differ are errors.
    fn import_signature(&self, name: &str) -> Result<Option<Signature>, NativeError> {
        let signature = self.ordered.import_signatures.get(name.as_bytes());
        if self.architecture == Architecture::Wasm64 && !signature.is_some_and(|signature| signature.agreed) {
            let message = format!("the function `{name}` needs one signature from the module's calls on wasm64");
            return Err(NativeError { message });
        }
        Ok(signature.map(|signature| (signature.parameters.clone(), signature.result)))
    }

    fn function_write(&mut self, function: &'part IrFunction) -> Result<(), NativeError> {
        let llvm_function = self.nya_function_declare(function.symbol, &Self::signature(function))?;
        self.writer.body_begin(llvm_function)?;
        let context = self.writer.parameter(0)?;
        let leading = leading_parameters(function.result).len() as u32;
        let result_address = if leading > 1 { Some(self.writer.parameter(1)?) } else { None };
        let mut body = Body {
            function,
            context,
            result_address,
            blocks: vec![BlockId(0)],
            argument_starts: Vec::with_capacity(function.blocks.len()),
            arguments: Vec::with_capacity(function.parameters().len()),
            instructions: Vec::with_capacity(function.instructions.len()),
        };
        for (index, block) in function.blocks.iter().enumerate() {
            body.argument_starts.push(body.arguments.len() as u32);
            if index > 0 {
                body.blocks.push(self.writer.block_create()?);
            }
            for position in 0..block.argument_count {
                let word = function.extra[(block.arguments_start + position) as usize];
                let argument = if index == 0 {
                    let crossed = self.writer.parameter(position + leading)?;
                    (self.prototype_leave(crossed, Type(word))?, None)
                } else {
                    let (argument, value) = self.writer.block_argument(body.blocks[index], value_type(Type(word)))?;
                    (value, Some(argument))
                };
                body.arguments.push(argument);
            }
        }
        for (block_index, block) in function.blocks.iter().enumerate() {
            if block_index > 0 {
                self.writer.block_begin(body.blocks[block_index])?;
            }
            for index in block.instructions_start..block.instructions_start + block.instruction_count {
                let instruction = &function.instructions[index as usize];
                let value = match self.instruction_write(&body, index, instruction)? {
                    Some(value) => {
                        let value_type = function.value_type(Value(index));
                        Some((value, value_type.ok_or_else(|| invalid("an instruction value without an IR type"))?))
                    }
                    None => None,
                };
                body.instructions.push(value);
            }
        }
        Ok(())
    }

    /// `value` of `crossing` as a nya call passes it or a nya function returns it.
    fn prototype_enter(&mut self, value: ValueId, crossing: Type) -> Result<ValueId, NativeError> {
        match prototype_narrow(crossing) {
            Some(class) => self.writer.integer_resize(value, PROTOTYPE_BITS_MIN, class.is_signed()),
            None => Ok(value),
        }
    }

    /// A parameter or call result of `crossing` as the body holds it, `prototype_enter` undone.
    fn prototype_leave(&mut self, value: ValueId, crossing: Type) -> Result<ValueId, NativeError> {
        match prototype_narrow(crossing) {
            Some(class) => self.writer.integer_resize(value, value_bits(class), false),
            None => Ok(value),
        }
    }

    /// Whether `aarch64`'s FastISel takes the overflow intrinsics and divisions of `class` only at `i32`.
    fn computes_widened(&self, class: Class) -> bool {
        self.architecture == Architecture::Aarch64 && value_bits(class) < PROTOTYPE_BITS_MIN
    }

    /// The wrapped result of an exact row over `class` and the `i1` that is true when the exact result does not fit;
    /// widened, the 32 bits hold every exact result of two 16-bit operands, so it fits when truncation keeps it.
    fn overflow_write(
        &mut self,
        opcode: Opcode,
        class: Class,
        left: ValueId,
        right: ValueId,
    ) -> Result<(ValueId, ValueId), NativeError> {
        let signed = class.is_signed();
        if !self.computes_widened(class) {
            return self.writer.integer_overflow(overflow_operation(opcode, signed), left, right);
        }
        let operation = match opcode {
            Opcode::Add | Opcode::AddOverflow => IntegerOperation::Add,
            Opcode::Subtract | Opcode::SubtractOverflow => IntegerOperation::Subtract,
            _ => IntegerOperation::Multiply,
        };
        let writer = &mut *self.writer;
        let left = writer.integer_resize(left, PROTOTYPE_BITS_MIN, signed)?;
        let right = writer.integer_resize(right, PROTOTYPE_BITS_MIN, signed)?;
        let exact = writer.integer_binary(operation, left, right)?;
        let wrapped = writer.integer_resize(exact, value_bits(class), false)?;
        let back = writer.integer_resize(wrapped, PROTOTYPE_BITS_MIN, signed)?;
        Ok((wrapped, writer.compare(Predicate::NotEqual, back, exact)?))
    }

    /// Ends the thread's run for `kind` at the instruction's `site`, R-121, when `condition` is true, or always
    /// without one, which ends the block.
    fn trap_write(
        writer: &mut ModuleWriter<'_>,
        condition: Option<ValueId>,
        _kind: TrapKind,
        _site: Option<&TrapSite>,
    ) -> Result<(), NativeError> {
        // temporary(trap_without_report): until P1a
        match condition {
            Some(condition) => writer.trap_when(condition),
            None => writer.trap(),
        }
    }

    /// Passes the arguments of an edge from the LLVM block being written to its block.
    fn edge_pass(&mut self, body: &Body<'_>, edge: Edge<'_>) -> Result<(), NativeError> {
        for ((_, slot), argument) in body.block_arguments(edge.block).iter().zip(edge.arguments) {
            let slot = slot.ok_or_else(|| invalid("an edge into the entry block"))?;
            self.writer.argument_pass(slot, body.value(*argument)?)?;
        }
        Ok(())
    }

    /// The LLVM block a conditional edge goes to: its target, or for an edge with arguments a block of its own that
    /// passes them and jumps there, since LLVM gives an argument one value per block it comes from.
    fn edge_block(&mut self, body: &Body<'_>, edge: Edge<'_>) -> Result<BlockId, NativeError> {
        if edge.arguments.is_empty() {
            return Ok(body.blocks[edge.block as usize]);
        }
        self.writer.block_create()
    }

    /// Writes the blocks `edge_block` made, after the terminator that enters them.
    fn edge_blocks_write(
        &mut self,
        body: &Body<'_>,
        edges: &[Edge<'_>],
        blocks: &[BlockId],
    ) -> Result<(), NativeError> {
        for (edge, block) in edges.iter().zip(blocks) {
            if !edge.arguments.is_empty() {
                self.writer.block_begin(*block)?;
                self.edge_pass(body, *edge)?;
                self.writer.jump(body.blocks[edge.block as usize])?;
            }
        }
        Ok(())
    }

    /// A `switch` as a search of its sorted cases: halves by an unsigned compare down to `SWITCH_RUN_MAX`, then
    /// compares for equality, falling to the default.
    fn switch_write(
        &mut self,
        scrutinee: ValueId,
        bits: u32,
        default: BlockId,
        cases: &[(u128, BlockId)],
    ) -> Result<(), NativeError> {
        if cases.len() > SWITCH_RUN_MAX {
            let (low, high) = cases.split_at(cases.len() / 2);
            let (low_block, high_block) = (self.writer.block_create()?, self.writer.block_create()?);
            let middle = self.writer.integer_constant(bits, high[0].0)?;
            let below = self.writer.compare(Predicate::LessUnsigned, scrutinee, middle)?;
            self.writer.branch(below, low_block, high_block)?;
            for (block, half) in [(low_block, low), (high_block, high)] {
                self.writer.block_begin(block)?;
                self.switch_write(scrutinee, bits, default, half)?;
            }
            return Ok(());
        }
        for (index, (value, target)) in cases.iter().enumerate() {
            let next = if index + 1 == cases.len() { default } else { self.writer.block_create()? };
            let value = self.writer.integer_constant(bits, *value)?;
            let equal = self.writer.compare(Predicate::Equal, scrutinee, value)?;
            self.writer.branch(equal, *target, next)?;
            if index + 1 < cases.len() {
                self.writer.block_begin(next)?;
            }
        }
        if cases.is_empty() { self.writer.jump(default) } else { Ok(()) }
    }

    fn edges_write(&mut self, body: &Body<'_>, instruction: &Instruction) -> Result<(), NativeError> {
        let edges = body.function.edges(instruction).ok_or_else(|| invalid("a terminator without its edges"))?;
        if let (Opcode::Jump, [edge]) = (instruction.opcode, edges.as_slice()) {
            self.edge_pass(body, *edge)?;
            return self.writer.jump(body.blocks[edge.block as usize]);
        }
        let (operand, operand_type) = body.operand(instruction.operands[0])?;
        let blocks: Vec<BlockId> =
            edges.iter().map(|edge| self.edge_block(body, *edge)).collect::<Result<_, NativeError>>()?;
        match (instruction.opcode, blocks.as_slice()) {
            (Opcode::Branch, [then, otherwise]) => {
                let zero = self.writer.integer_constant(value_bits(Class::B1), 0)?;
                let holds = self.writer.compare(Predicate::NotEqual, operand, zero)?;
                self.writer.branch(holds, *then, *otherwise)?;
            }
            (Opcode::Switch, [default, targets @ ..]) => {
                let values =
                    body.function.switch_values(instruction).ok_or_else(|| invalid("a switch without its cases"))?;
                let mut cases: Vec<(u128, BlockId)> = values.into_iter().zip(targets.iter().copied()).collect();
                cases.sort_unstable_by_key(|(value, _)| *value);
                self.switch_write(operand, Self::class_of(operand_type)?.bits(), *default, &cases)?;
            }
            _ => return Err(invalid("an edge of no terminator")),
        }
        self.edge_blocks_write(body, &edges, &blocks)
    }

    fn class_of(value_type: Type) -> Result<Class, NativeError> {
        value_type.as_class().ok_or_else(|| invalid("an aggregate where a scalar stands"))
    }

    fn instruction_write(
        &mut self,
        body: &Body<'part>,
        index: u32,
        instruction: &Instruction,
    ) -> Result<Option<ValueId>, NativeError> {
        let function = body.function;
        let [first, second] = instruction.operands;
        let operand = |operand: u32| body.operand(operand);
        let site = if instruction.opcode.has_site() { function.site(index) } else { None };
        let binary = |writer: &mut ModuleWriter<'_>, operation: IntegerOperation| {
            writer.integer_binary(operation, operand(first)?.0, operand(second)?.0)
        };
        let value = match instruction.opcode {
            Opcode::Const => self.constant_write(function, instruction)?,
            Opcode::Call | Opcode::CallValue => return self.call_write(body, instruction),
            Opcode::Add | Opcode::Subtract | Opcode::Multiply => {
                let class = Self::class_of(instruction.type_word)?;
                let (wrapped, overflowed) =
                    self.overflow_write(instruction.opcode, class, operand(first)?.0, operand(second)?.0)?;
                Self::trap_write(self.writer, Some(overflowed), TrapKind::Overflow, site)?;
                wrapped
            }
            Opcode::AddWrap => binary(self.writer, IntegerOperation::Add)?,
            Opcode::SubtractWrap => binary(self.writer, IntegerOperation::Subtract)?,
            Opcode::MultiplyWrap => binary(self.writer, IntegerOperation::Multiply)?,
            Opcode::BitAnd => binary(self.writer, IntegerOperation::And)?,
            Opcode::BitOr => binary(self.writer, IntegerOperation::Or)?,
            Opcode::BitXor => binary(self.writer, IntegerOperation::Xor)?,
            Opcode::BitNot => {
                let class = Self::class_of(instruction.type_word)?;
                let ones = if class == Class::B1 { 1 } else { u128::MAX };
                let ones = self.writer.integer_constant(value_bits(class), ones)?;
                self.writer.integer_binary(IntegerOperation::Xor, operand(first)?.0, ones)?
            }
            Opcode::AddOverflow | Opcode::SubtractOverflow | Opcode::MultiplyOverflow => {
                let layout =
                    function.layout(instruction.type_word).ok_or_else(|| invalid("a tuple without a layout"))?;
                let field = |index| function.field(layout, index).ok_or_else(|| invalid("a tuple without its fields"));
                let (value_field, flag_field) = (field(0)?, field(1)?);
                let class = Self::class_of(value_field.field_type)?;
                let (wrapped, overflowed) =
                    self.overflow_write(instruction.opcode, class, operand(first)?.0, operand(second)?.0)?;
                let writer = &mut *self.writer;
                let slot = writer.stack_slot(layout.size, layout.align)?;
                let value_place = writer.offset_address(slot, value_field.offset)?;
                writer.store(wrapped, value_place, class.bytes())?;
                let flag = writer.integer_resize(overflowed, value_bits(Class::B1), false)?;
                let flag_place = writer.offset_address(slot, flag_field.offset)?;
                writer.store(flag, flag_place, 1)?;
                slot
            }
            Opcode::Divide | Opcode::Remainder => {
                let class = Self::class_of(instruction.type_word)?;
                let (left, right) = (operand(first)?.0, operand(second)?.0);
                let widened = self.computes_widened(class);
                let writer = &mut *self.writer;
                let zero = writer.integer_constant(class.bits(), 0)?;
                let divisor_zero = writer.compare(Predicate::Equal, right, zero)?;
                Self::trap_write(writer, Some(divisor_zero), TrapKind::Division, site)?;
                if class.is_signed() {
                    // The minimum by minus one: both differences are zero, so one branch asks for both.
                    let minimum = writer.integer_constant(class.bits(), 1u128 << (class.bits() - 1))?;
                    let minus_one = writer.integer_constant(class.bits(), u128::MAX)?;
                    let left_difference = writer.integer_binary(IntegerOperation::Xor, left, minimum)?;
                    let right_difference = writer.integer_binary(IntegerOperation::Xor, right, minus_one)?;
                    let difference = writer.integer_binary(IntegerOperation::Or, left_difference, right_difference)?;
                    let overflows = writer.compare(Predicate::Equal, difference, zero)?;
                    Self::trap_write(writer, Some(overflows), TrapKind::Overflow, site)?;
                }
                let operation = match (instruction.opcode == Opcode::Divide, class.is_signed()) {
                    (true, true) => IntegerOperation::DivideSigned,
                    (true, false) => IntegerOperation::DivideUnsigned,
                    (false, true) => IntegerOperation::RemainderSigned,
                    (false, false) => IntegerOperation::RemainderUnsigned,
                };
                if widened {
                    let left = writer.integer_resize(left, PROTOTYPE_BITS_MIN, class.is_signed())?;
                    let right = writer.integer_resize(right, PROTOTYPE_BITS_MIN, class.is_signed())?;
                    let exact = writer.integer_binary(operation, left, right)?;
                    writer.integer_resize(exact, value_bits(class), false)?
                } else {
                    writer.integer_binary(operation, left, right)?
                }
            }
            Opcode::ShiftLeft | Opcode::ShiftRight => {
                let class = Self::class_of(instruction.type_word)?;
                let (count, count_type) = operand(second)?;
                let count_class = Self::class_of(count_type)?;
                let writer = &mut *self.writer;
                let width = writer.integer_constant(count_class.bits(), u128::from(class.bits()))?;
                let past_width = writer.compare(Predicate::GreaterOrEqualUnsigned, count, width)?;
                Self::trap_write(writer, Some(past_width), TrapKind::Shift, site)?;
                let count = writer.integer_resize(count, class.bits(), false)?;
                // The trap leaves no count past the width, but a constant one still stands in the block after it, and
                // `aarch64`'s FastISel takes a constant count only below the width.
                let count_mask = writer.integer_constant(class.bits(), u128::from(class.bits() - 1))?;
                let count = writer.integer_binary(IntegerOperation::And, count, count_mask)?;
                let operation = match (instruction.opcode == Opcode::ShiftLeft, class.is_signed()) {
                    (true, _) => IntegerOperation::ShiftLeft,
                    (false, true) => IntegerOperation::ShiftRightArithmetic,
                    (false, false) => IntegerOperation::ShiftRightLogical,
                };
                writer.integer_binary(operation, operand(first)?.0, count)?
            }
            opcode @ (Opcode::Equal
            | Opcode::NotEqual
            | Opcode::CompareLess
            | Opcode::CompareLessEqual
            | Opcode::CompareGreater
            | Opcode::CompareGreaterEqual) => {
                let (left, left_type) = operand(first)?;
                let signed = left_type.as_class().is_some_and(Class::is_signed);
                let truth = self.writer.compare(predicate(opcode, signed), left, operand(second)?.0)?;
                self.writer.integer_resize(truth, value_bits(Class::B1), false)?
            }
            Opcode::Convert => {
                let (source_value, source_type) = operand(first)?;
                let source = Self::class_of(source_type)?;
                let target = Self::class_of(instruction.type_word)?;
                convert_write(self.writer, source_value, source, target, |writer, inexact| {
                    Self::trap_write(writer, Some(inexact), TrapKind::Overflow, site)
                })?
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
            Opcode::Local => {
                let (size, align) =
                    function.size_align(instruction.type_word).ok_or_else(|| invalid("a slot without a size"))?;
                self.writer.stack_slot(size, align)?
            }
            Opcode::Element => {
                let (size, _) =
                    function.size_align(instruction.type_word).ok_or_else(|| invalid("an element without a size"))?;
                self.writer.element_address(operand(first)?.0, operand(second)?.0, size)?
            }
            Opcode::Store => {
                let class = Self::class_of(instruction.type_word)?;
                let (place, value) = (operand(first)?.0, operand(second)?.0);
                self.writer.store(value, place, class.bytes())?;
                return Ok(None);
            }
            Opcode::Copy => {
                let layout = function.layout(instruction.type_word).ok_or_else(|| invalid("a copy of no layout"))?;
                self.writer.memory_copy(operand(first)?.0, operand(second)?.0, layout.size, layout.align)?;
                return Ok(None);
            }
            Opcode::Check => {
                let (kind, _) = function.trap(instruction).ok_or_else(|| invalid("a check without its kind"))?;
                let holds = operand(first)?.0;
                let zero = self.writer.integer_constant(value_bits(Class::B1), 0)?;
                let failed = self.writer.compare(Predicate::Equal, holds, zero)?;
                Self::trap_write(self.writer, Some(failed), kind, site)?;
                return Ok(None);
            }
            Opcode::Trap => {
                let (kind, _) = function.trap(instruction).ok_or_else(|| invalid("a trap without its kind"))?;
                Self::trap_write(self.writer, None, kind, site)?;
                return Ok(None);
            }
            Opcode::Jump | Opcode::Branch | Opcode::Switch => {
                self.edges_write(body, instruction)?;
                return Ok(None);
            }
            Opcode::Load => {
                let place = operand(first)?.0;
                if let Some(layout) = function.layout(instruction.type_word) {
                    let slot = self.writer.stack_slot(layout.size, layout.align)?;
                    self.writer.memory_copy(slot, place, layout.size, layout.align)?;
                    return Ok(Some(slot));
                }
                let class = Self::class_of(instruction.type_word)?;
                let value = self.writer.load(value_type(instruction.type_word), place, class.bytes())?;
                if class == Class::B1 {
                    let one = self.writer.integer_constant(value_bits(class), 1)?;
                    self.writer.integer_binary(IntegerOperation::And, value, one)?
                } else {
                    value
                }
            }
            Opcode::CallC => {
                let list = function.list(second).ok_or_else(|| invalid("a C call without arguments"))?;
                let mut parameters = Vec::with_capacity(list.len());
                let mut arguments = Vec::with_capacity(list.len());
                let mut extensions = Vec::with_capacity(list.len());
                let result = Self::class_of(instruction.type_word)?;
                c_scalar_check(result, self.target, self.architecture);
                for argument in list {
                    let (value, argument_type) = operand(*argument)?;
                    let class = Self::class_of(argument_type)?;
                    c_scalar_check(class, self.target, self.architecture);
                    parameters.push(value_type(argument_type));
                    arguments.push(value);
                    extensions.push(extension(class, self.target, self.architecture));
                }
                let callee = operand(first)?.0;
                return self.writer.call_c(
                    callee,
                    &parameters,
                    call_result(instruction.type_word, value_type),
                    &arguments,
                    &extensions,
                    extension(result, self.target, self.architecture),
                );
            }
            Opcode::Return => {
                let returned = if first == Value::NONE.0 { None } else { Some(operand(first)?) };
                match (returned, body.result_address) {
                    (Some((address, layout_type)), Some(result_address)) => {
                        let layout =
                            function.layout(layout_type).ok_or_else(|| invalid("an aggregate without a layout"))?;
                        self.writer.memory_copy(result_address, address, layout.size, layout.align)?;
                        self.writer.return_value(None)?;
                    }
                    (Some((value, value_type)), None) => {
                        let value = self.prototype_enter(value, value_type)?;
                        self.writer.return_value(Some(value))?;
                    }
                    (None, _) => self.writer.return_value(None)?,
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
        self.writer.integer_constant(value_bits(class), u128::from_le_bytes(bytes))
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
        (Opcode::Subtract | Opcode::SubtractOverflow, false) => OverflowOperation::SubtractUnsigned,
        (Opcode::Subtract | Opcode::SubtractOverflow, true) => OverflowOperation::SubtractSigned,
        (_, false) => OverflowOperation::MultiplyUnsigned,
        (_, true) => OverflowOperation::MultiplySigned,
    }
}

fn predicate(opcode: Opcode, signed: bool) -> Predicate {
    match (opcode, signed) {
        (Opcode::Equal, _) => Predicate::Equal,
        (Opcode::NotEqual, _) => Predicate::NotEqual,
        (Opcode::CompareLess, false) => Predicate::LessUnsigned,
        (Opcode::CompareLess, true) => Predicate::LessSigned,
        (Opcode::CompareLessEqual, false) => Predicate::LessOrEqualUnsigned,
        (Opcode::CompareLessEqual, true) => Predicate::LessOrEqualSigned,
        (Opcode::CompareGreater, false) => Predicate::GreaterUnsigned,
        (Opcode::CompareGreater, true) => Predicate::GreaterSigned,
        (_, false) => Predicate::GreaterOrEqualUnsigned,
        (_, true) => Predicate::GreaterOrEqualSigned,
    }
}

/// An exact conversion between integers, `b1` and `b8`, the booleans as unsigned: the value is resized and traps
/// `overflow` when the target does not hold it, a narrowing that does not round-trip or a sign the target lacks, and
/// for `b1` and `b8`, which hold only 0 and 1, R-329, any other value.
fn convert_write(
    writer: &mut ModuleWriter<'_>,
    value: ValueId,
    source: Class,
    target: Class,
    trap_when: impl Fn(&mut ModuleWriter<'_>, ValueId) -> Result<(), NativeError>,
) -> Result<ValueId, NativeError> {
    let (source_bits, target_bits) = (value_bits(source), value_bits(target));
    let resized = writer.integer_resize(value, target_bits, source.is_signed())?;
    if target.is_boolean() {
        if source != Class::B1 {
            let one = writer.integer_constant(source_bits, 1)?;
            let not_boolean = writer.compare(Predicate::GreaterUnsigned, value, one)?;
            trap_when(writer, not_boolean)?;
        }
        return Ok(resized);
    }
    if target_bits < source_bits {
        let back = writer.integer_resize(resized, source_bits, target.is_signed())?;
        let changed = writer.compare(Predicate::NotEqual, back, value)?;
        trap_when(writer, changed)?;
    }
    if source.is_signed() && !target.is_signed() {
        let zero = writer.integer_constant(source_bits, 0)?;
        let negative = writer.compare(Predicate::LessSigned, value, zero)?;
        trap_when(writer, negative)?;
    } else if !source.is_signed() && target.is_signed() && target_bits <= source_bits && source != Class::B1 {
        let zero = writer.integer_constant(target_bits, 0)?;
        let negative = writer.compare(Predicate::LessSigned, resized, zero)?;
        trap_when(writer, negative)?;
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
        let of = |class, triple: &str| {
            let target = TargetOptions { triple: triple.to_owned() };
            extension(class, &target, target.architecture().expect("an R-012 architecture"))
        };
        assert_eq!(of(Class::U8, "x86_64-unknown-linux-gnu"), Extension::Zero);
        assert_eq!(of(Class::S16, "x86_64-unknown-linux-gnu"), Extension::Sign);
        assert_eq!(of(Class::U32, "x86_64-unknown-linux-gnu"), Extension::None);
        assert_eq!(of(Class::Pointer, "riscv64-unknown-linux-gnu"), Extension::None);
        assert_eq!(of(Class::U32, "riscv64-unknown-linux-gnu"), Extension::Sign);
        assert_eq!(of(Class::S16, "x86_64-pc-windows-gnu"), Extension::None);
        assert_eq!(of(Class::B8, "aarch64-unknown-linux-gnu"), Extension::None);
    }
}
