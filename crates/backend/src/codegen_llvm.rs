//! nya IR to objects through LLVM, R-069, over the facade of `crates/nya_native`: one LLVM module per file at `-O0`
//! or, for `release`, `-O2`,
//! a file over `MODULE_FUNCTIONS_MAX` functions split into modules of at most that many in symbol order, each module
//! one job of `jobs::map`, so the objects come back in item order and are byte-identical at any thread count.
//!
//! Every nya function takes the context pointer first, R-315, and a `call` passes its caller's on; a `call_c` passes
//! none. A string literal's bytes are read-only data with a zero byte after them, outside its count, R-106. A block
//! argument is a phi of its LLVM block, and an edge that would give one block two values for it goes through a block of
//! its own. The IR is shaped for FastISel, R-294: a `switch`, which it selects none of, is a search over its sorted
//! values in compares and branches, a `b1` is a byte holding 0 or 1, an `i1` lives only between a compare and its branch
//! or its byte, combined with others by `and`, `or`, `xor` and `select` on the way, a nya prototype takes and returns an
//! 8- or 16-bit class as `i32`, and narrow checked arithmetic and division run at `i32` on `aarch64` and `wasm64`. No
//! `nsw`, `nuw`, `exact`, `inbounds`, `noundef` or `noalias` is emitted, R-348, and every call is `notail` but a
//! `tail_call`, R-390.
//!
//! A vector is one LLVM vector, an argument too, and its row traps when any lane does. In memory its lanes lie in
//! order, a `b1` as a byte and a third lane followed by a zero one, R-045, unless another field stands there, R-092; as
//! a value a vector of `b1` is one of `i1`.
//!
//! A trap, R-121, is a block of its own that is one illegal instruction, beside a record of its address and of the line
//! that names its kind and site. The default handler, which an output holds once and the system calls, finds the record
//! by that address, `trap_report.rs`. A target without code addresses, wasm64, or without an operating system traps at
//! `llvm.trap` and has no record.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

mod c_call;
mod number;
mod sharing;
mod wasm;

use harness::crash::PanicRecord;
use harness::jobs::{Executor, map};
use harness::log::Level;
pub use nya_native::Optimization;
use nya_native::{
    Address, Architecture, ArgumentId, AtomicUpdate, BlockId, CParameter, CPrototype, Definition, EmitOptions,
    Fallbacks, FloatCompare, FloatOperation, FunctionId, GlobalId, IntegerOperation, Lane, ModuleWriter, NativeError,
    Ordering, OverflowOperation, POINTER_BYTES, Predicate, TargetOptions, ValueId, ValueType,
};
pub use sharing::SharingWalk;
use sharing::{PartSharing, SymbolLinkage, parts_share};

use crate::c_import::{CSignatureTable, ModuleSignatures, c_abi_error};
use crate::ir::opcode::{AtomicOperation, MemoryOrdering, Opcode, TrapKind};
use crate::ir::{
    Class, Data, DataRelocation, Edge, Instruction, IrFunction, Layout, Module, SymbolIndex, SymbolKind, Type, Value,
    VerifyError, YIELD_SYMBOL, module_verify,
};
pub use crate::trap_report::REPORT_OBJECT;
use crate::trap_report::{HANDLER_FUNCTIONS, TrapPlace, TrapReport, Traps};

/// The most functions one LLVM module holds, COMPILER_SPEC, Backends, linking and targets.
pub const MODULE_FUNCTIONS_MAX: usize = 100;
/// The most instructions a function has that a `release` build copies into every module naming it, R-069: below it the
/// calls that inline save more of LLVM's time than the copies take.
pub const COPIED_INSTRUCTIONS_MAX: u32 = 32;
/// The same of a `std` function in every mode, whose forms, `?`, `!` and `for` among them, are worth a longer copy: one
/// under 64 is copied.
pub const STD_COPIED_INSTRUCTIONS_MAX: u32 = 63;

/// The word of the thread a `wasm64` call through a function value passes the environment in.
const ENVIRONMENT_SYMBOL: &str = "__nya_environment";

/// The container of a target's objects and executables.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ObjectFormat {
    Elf,
    Coff,
    Wasm,
}

/// The command line lld reads for a target, R-011: its ELF, MinGW or WebAssembly driver.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LinkerFlavor {
    Gnu,
    MinGw,
    Wasm,
}

/// One row of the target table, R-012: the pair `-target` names, the LLVM triple its objects are generated for and what
/// the link of those objects reads.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Target {
    pub name: &'static str,
    pub triple: &'static str,
    pub object_format: ObjectFormat,
    pub linker_flavor: LinkerFlavor,
    /// The directory of the row's shipped C archives under the toolchain's `archives/`, R-403.
    pub archives_directory: &'static str,
    /// What stands before and after a system library's name on the linker's command line.
    pub system_library: [&'static str; 2],
    /// The linker's flags that drop each section no kept one reaches, R-403.
    pub section_collection: &'static [&'static str],
    /// The linker's flags that keep a system library no kept section names out of the executable's own list.
    pub library_collection: &'static [&'static str],
}

const fn elf(name: &'static str, triple: &'static str, archives_directory: &'static str) -> Target {
    Target {
        name,
        triple,
        object_format: ObjectFormat::Elf,
        linker_flavor: LinkerFlavor::Gnu,
        archives_directory,
        system_library: ["-l", ""],
        section_collection: &["--gc-sections"],
        library_collection: &["--as-needed"],
    }
}

const fn windows(name: &'static str, triple: &'static str, archives_directory: &'static str) -> Target {
    Target {
        object_format: ObjectFormat::Coff,
        linker_flavor: LinkerFlavor::MinGw,
        ..elf(name, triple, archives_directory)
    }
}

/// The target table: every pair R-012 builds a single file for, in its order; the three `none` rows join at P5. Linux
/// is glibc's triple while the system `cc` links the host, P8, and Windows mingw-w64's, whose headers `nya` ships,
/// R-013.
pub const TARGETS: &[Target] = &[
    elf("x86_64-linux", "x86_64-unknown-linux-gnu", "x86_64-linux-glibc"),
    elf("aarch64-linux", "aarch64-unknown-linux-gnu", "aarch64-linux-glibc"),
    elf("riscv64-linux", "riscv64-unknown-linux-gnu", "riscv64-linux-glibc"),
    elf("aarch64-android", "aarch64-unknown-linux-android", "aarch64-android"),
    elf("x86_64-android", "x86_64-unknown-linux-android", "x86_64-android"),
    elf("riscv64-android", "riscv64-unknown-linux-android", "riscv64-android"),
    windows("x86_64-windows", "x86_64-w64-windows-gnu", "x86_64-windows"),
    windows("aarch64-windows", "aarch64-w64-windows-gnu", "aarch64-windows"),
    Target {
        object_format: ObjectFormat::Wasm,
        linker_flavor: LinkerFlavor::Wasm,
        library_collection: &[],
        ..elf("wasm64-web", "wasm64-unknown-unknown", "wasm64-web")
    },
];

impl Target {
    /// The row `-target` names.
    pub fn find(name: &str) -> Option<&'static Self> {
        TARGETS.iter().find(|target| target.name == name)
    }

    /// The row of the machine `nya` runs on, `None` on a host R-012 has no target for.
    pub fn host() -> Option<&'static Self> {
        Self::find(&format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS))
    }

    pub fn options(&self) -> TargetOptions {
        TargetOptions { triple: self.triple.to_owned() }
    }

    /// Whether an object types each C function it imports, so the program calls one by one signature alone.
    pub fn imports_are_typed(&self) -> bool {
        self.object_format == ObjectFormat::Wasm
    }
}

/// What every module of one build is generated with.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct CodegenOptions {
    pub target: TargetOptions,
    /// Runs LLVM's verifier over each module before code generation.
    pub verify: bool,
    /// Keeps each module's LLVM IR as text beside its object, for the backend's tests.
    pub text: bool,
    /// Keeps each module's LLVM IR on both sides of LLVM's passes, for `-compiler_dump llvm` and `llvm_passes`.
    pub passes: bool,
    pub optimization: Optimization,
    /// The most instructions a function outside `std` has that every module naming it takes a copy of; `None`
    /// copies those of `std` alone and leaves every other function external.
    pub copied_instructions_max: Option<u32>,
}

impl CodegenOptions {
    /// The host's target, LLVM's verifier on in debug builds.
    pub fn host() -> Self {
        Self {
            target: TargetOptions::host(),
            verify: cfg!(debug_assertions),
            text: false,
            passes: false,
            optimization: Optimization::None,
            copied_instructions_max: None,
        }
    }

    /// The host's target at `-O2`, the `release` mode's options, R-069; `text` is then the optimized module's
    /// LLVM IR.
    pub fn release() -> Self {
        Self {
            optimization: Optimization::Default,
            copied_instructions_max: Some(COPIED_INSTRUCTIONS_MAX),
            ..Self::host()
        }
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
    /// The module on both sides of LLVM's passes, when `CodegenOptions::passes` asked for it.
    pub passes: Option<Passes>,
}

/// A module on both sides of the passes of its level, `-O0` running none; the code generator follows them.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Passes {
    /// The module's LLVM IR as it is handed to LLVM.
    pub before: String,
    /// Each function defined on either side, in the module's order, those a pass made last.
    pub functions: Vec<PassedFunction>,
}

/// One function's LLVM IR before and after the passes: `None` before for one a pass made, `None` after for one the
/// passes removed.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PassedFunction {
    pub symbol: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

const _: () = assert!(size_of::<PassedFunction>() == 72);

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

    fn c_signature(module: &Module, error: &NativeError) -> Self {
        Self::Native { module: module.name.clone(), error: error.clone() }
    }
}

/// A function's LLVM parameters and result.
type Signature = (Vec<ValueType>, Option<ValueType>);

/// The LLVM signature a file module gives a function: its first call's in symbol order, or its definition's for a C
/// function the module defines, and whether every call agrees.
struct ImportSignature<Signature> {
    signature: Signature,
    agreed: bool,
}

/// The import signatures of one kind of function by its symbol's bytes.
type ImportSignatures<Signature> = BTreeMap<Box<[u8]>, ImportSignature<Signature>>;

fn import_signature_record<Signature>(
    signatures: &mut ImportSignatures<Signature>,
    name: &[u8],
    signature: Signature,
    is_same: impl Fn(&Signature, &Signature) -> bool,
) {
    if let Some(first) = signatures.get_mut(name) {
        first.agreed &= is_same(&first.signature, &signature);
        return;
    }
    signatures.insert(name.into(), ImportSignature { signature, agreed: true });
}

/// The names of the nya functions a module's constants and their data hold the address of.
fn functions_addressed(module: &Module) -> BTreeSet<&[u8]> {
    let symbols = &module.symbols;
    let mut names = BTreeSet::new();
    let mut blocks_met = BTreeSet::new();
    for function in &module.functions {
        let constants = function.instructions.iter().filter(|instruction| instruction.opcode == Opcode::Const);
        for constant in constants.filter_map(|instruction| function.constant(instruction.operands[0])) {
            for (_, symbol) in constant.relocation_pairs() {
                symbols.names_through_data(symbol, &mut blocks_met, |named| {
                    let named = symbols.get(named).filter(|named| named.kind == SymbolKind::Function);
                    names.extend(named.map(|named| symbols.symbol_bytes(named)));
                });
            }
        }
    }
    names
}

/// The signature of each nya function that `module` names by address, as the calls of its functions, taken in `order`,
/// give it. An address says nothing of a function's type, and no call of the module may either.
fn import_signatures(module: &Module, order: &[u32]) -> ImportSignatures<Signature> {
    let addressed = functions_addressed(module);
    let mut signatures = BTreeMap::new();
    if addressed.is_empty() {
        return signatures;
    }
    for function in order.iter().filter_map(|index| module.functions.get(*index as usize)) {
        for instruction in &function.instructions {
            if !matches!(instruction.opcode, Opcode::Call | Opcode::TailCall) {
                continue;
            }
            let [callee, arguments] = instruction.operands;
            let Some(symbol) = module.symbols.get(SymbolIndex(callee)) else { continue };
            let name = module.symbols.symbol_bytes(symbol);
            if !addressed.contains(name) {
                continue;
            }
            let arguments = function.list(arguments).unwrap_or_default();
            let types = arguments.iter().filter_map(|argument| function.value_type(Value(*argument)));
            let signature = nya_signature(instruction.type_word, types);
            import_signature_record(&mut signatures, name, signature, PartialEq::eq);
        }
    }
    signatures
}

/// The prototype of each C function a module names, by the first of its calls, or its definition's where C calls a
/// function of the module by that name.
fn c_import_prototypes(module: &Module, order: &[u32], c_signatures: &CSignatureTable) -> ImportSignatures<CPrototype> {
    let mut prototypes = BTreeMap::new();
    let calling = if c_signatures.is_without_calls() { &[] } else { order };
    for function_index in calling {
        let Some(function) = module.functions.get(*function_index as usize) else { continue };
        for (index, signature) in c_signatures.calls_of(*function_index) {
            let call = function.instructions.get(index as usize);
            let Some(name) = call.and_then(|call| c_callee_name(module, function, call)) else { continue };
            import_signature_record(&mut prototypes, name, signature.prototype.clone(), has_same_type);
        }
    }
    for (index, function) in (0..).zip(&module.functions) {
        let Some(symbol) = function.c_symbol.and_then(|symbol| module.symbols.get(symbol)) else { continue };
        let Some(signature) = c_signatures.wrapper(index) else { continue };
        let name = module.symbols.symbol_bytes(symbol);
        let called = prototypes.get(name);
        let agreed = called.is_none_or(|called| called.agreed && has_same_type(&called.signature, signature.prototype));
        prototypes.insert(name.into(), ImportSignature { signature: signature.prototype.clone(), agreed });
    }
    prototypes
}

/// Whether two C functions are of one LLVM function type.
fn has_same_type(left: &CPrototype, right: &CPrototype) -> bool {
    let (left_declared, right_declared) = (left.declared(), right.declared());
    let is_same =
        |(left, right): (&CParameter, &CParameter)| left.value_type == right.value_type && left.count == right.count;
    left.fixed.is_some() == right.fixed.is_some()
        && left.results == right.results
        && left_declared.len() == right_declared.len()
        && left_declared.iter().zip(right_declared).all(is_same)
}

/// The C function a C call names, `None` where it calls through a value.
fn c_callee_name<'module>(module: &'module Module, function: &IrFunction, call: &Instruction) -> Option<&'module [u8]> {
    let callee = Value(call.operands[0]).as_instruction()?;
    let address = function.instruction(callee).filter(|address| address.opcode == Opcode::Const)?;
    let (_, symbol) = function.constant(address.operands[0])?.relocation_pairs().next()?;
    let symbol = module.symbols.get(symbol).filter(|symbol| symbol.kind == SymbolKind::CFunction)?;
    Some(module.symbols.symbol_bytes(symbol))
}

/// A verified module and its functions in symbol order, built once and shared by its parts: the order splits it and,
/// searched by symbol bytes, finds each callee's definition. The import signatures are the whole module's, so what a
/// part declares never depends on where the split falls.
struct OrderedModule {
    module: Arc<Module>,
    /// Indices into the module's functions, sorted by their symbols' bytes, which the verifier made unique.
    order: Vec<u32>,
    import_signatures: ImportSignatures<Signature>,
    /// Likewise of each C function, one that C calls by its definition's.
    c_prototypes: ImportSignatures<CPrototype>,
    c_signatures: CSignatureTable,
    /// Whether an instruction of the module can trap, so its output needs the default handler.
    traps: bool,
}

/// A verified module with what one job reads out of it alone, before clang classifies the build's C signatures.
struct VerifiedModule {
    module: Arc<Module>,
    order: Vec<u32>,
    import_signatures: ImportSignatures<Signature>,
    c_signatures: ModuleSignatures,
}

impl VerifiedModule {
    fn new(module: Arc<Module>) -> Result<Self, CodegenError> {
        module_verify(&module).map_err(CodegenError::Invalid)?;
        let mut order: Vec<u32> = (0..module.functions.len() as u32).collect();
        order.sort_unstable_by(|left, right| module.function_name(*left).cmp(module.function_name(*right)));
        let import_signatures = import_signatures(&module, &order);
        let c_signatures =
            ModuleSignatures::describe(&module).map_err(|error| CodegenError::c_signature(&module, &error))?;
        Ok(Self { module, order, import_signatures, c_signatures })
    }
}

/// A verified module and clang's answers for its C signatures.
struct ClassifiedModule {
    verified: VerifiedModule,
    c_signatures: CSignatureTable,
}

/// The modules of one build with their C signatures classified, in their order, a rejected one as its error. Clang is
/// opened once for all of them, so this alone runs on the calling thread, between two rounds of jobs, R-015.
fn modules_classify(
    mut modules: Vec<Result<VerifiedModule, CodegenError>>,
    triple: &str,
) -> Vec<Result<ClassifiedModule, CodegenError>> {
    let mut described = Vec::with_capacity(modules.len());
    for module in modules.iter_mut().flatten() {
        described.push(std::mem::take(&mut module.c_signatures));
    }
    let mut answers = CSignatureTable::classify_build(described, triple).into_iter();
    let mut classified = Vec::with_capacity(modules.len());
    for module in modules {
        classified.push(module.and_then(|verified| {
            let c_signatures = answers.next().unwrap_or_else(|| Err(c_abi_error("a module left unclassified")));
            let c_signatures = c_signatures.map_err(|error| CodegenError::c_signature(&verified.module, &error))?;
            Ok(ClassifiedModule { verified, c_signatures })
        }));
    }
    classified
}

impl OrderedModule {
    fn new(classified: ClassifiedModule) -> Self {
        let ClassifiedModule { verified, c_signatures } = classified;
        let VerifiedModule { module, order, import_signatures, .. } = verified;
        let c_prototypes = c_import_prototypes(&module, &order, &c_signatures);
        let mut functions = module.functions.iter();
        let traps = functions.any(|function| function.instructions.iter().any(|item| can_trap(function, item)));
        Self { module, order, import_signatures, c_prototypes, c_signatures, traps }
    }

    /// One module that is a build of its own.
    fn of_module(module: Arc<Module>, triple: &str) -> Result<Self, CodegenError> {
        let mut verified = VerifiedModule::new(module)?;
        let described = std::mem::take(&mut verified.c_signatures);
        let c_signatures = CSignatureTable::classify_module(described, triple);
        let c_signatures = c_signatures.map_err(|error| CodegenError::c_signature(&verified.module, &error))?;
        Ok(Self::new(ClassifiedModule { verified, c_signatures }))
    }

    /// The function defining the symbol with `name`, a binary search of the order.
    fn definition(&self, name: &[u8]) -> Option<&IrFunction> {
        let position = self.order.binary_search_by(|index| self.module.function_name(*index).cmp(name)).ok()?;
        self.module.functions.get(self.order[position] as usize)
    }
}

/// Whether code generation writes a trap for `instruction`.
fn can_trap(function: &IrFunction, instruction: &Instruction) -> bool {
    if !matches!(instruction.opcode, Opcode::Convert | Opcode::ConvertRound | Opcode::ConvertTruncate) {
        return instruction.has_site();
    }
    let source = function.value_type(Value(instruction.operands[0])).and_then(Type::lane);
    let classes = source.zip(instruction.type_word.lane());
    classes.is_none_or(|(source, target)| number::conversion_traps(instruction.opcode, source, target))
}

/// One job: the functions of one file module that one LLVM module holds.
struct ModulePart {
    module: Arc<OrderedModule>,
    /// The module's place among the build's modules that were ordered.
    module_index: u32,
    name: String,
    /// The part's range of the module's order.
    start: u32,
    end: u32,
}

const _: () = assert!(size_of::<ModulePart>() == 48);

impl ModulePart {
    /// The indices of the part's functions, in symbol order.
    fn functions(&self) -> &[u32] {
        self.module.order.get(self.start as usize..self.end as usize).unwrap_or_default()
    }

    /// The module's entry when this part holds it, and C's `main` beside it.
    fn entry(&self) -> Option<u32> {
        self.module.module.entry.filter(|entry| self.functions().contains(entry))
    }

    /// How many of the part's functions C calls, each through a C function written around it.
    fn wrapper_count(&self) -> u32 {
        let functions = self.functions().iter().filter_map(|index| self.module.module.functions.get(*index as usize));
        functions.filter(|function| function.c_symbol.is_some()).count() as u32
    }
}

/// What one job of `modules_generate` writes an object of.
enum Job {
    Part(Arc<ModulePart>, PartSharing),
    TrapReport,
}

const _: () = assert!(size_of::<Job>() == 56);

impl Job {
    fn name(&self) -> &str {
        match self {
            Self::Part(part, _) => &part.name,
            Self::TrapReport => REPORT_OBJECT,
        }
    }
}

/// Splits a module into parts of at most `MODULE_FUNCTIONS_MAX` functions in symbol order; a module that fits is one
/// part under its own name, a split one's parts are named `<name>.<part>`, a name no module has, since a module's
/// name holds no `.`. The part index is zero-padded to the digits of the last one, so the names sort in part order,
/// the order the linker takes the objects in.
fn module_parts(module: Arc<OrderedModule>, module_index: u32) -> Vec<Arc<ModulePart>> {
    let count = module.order.len();
    if count <= MODULE_FUNCTIONS_MAX {
        let name = module.module.name.clone();
        return vec![Arc::new(ModulePart { module, module_index, name, start: 0, end: count as u32 })];
    }
    let part_count = count.div_ceil(MODULE_FUNCTIONS_MAX);
    let width = (part_count - 1).to_string().len();
    (0..part_count)
        .map(|index| {
            Arc::new(ModulePart {
                module: module.clone(),
                module_index,
                name: format!("{}.{index:0width$}", module.module.name),
                start: (index * MODULE_FUNCTIONS_MAX) as u32,
                end: (count.min((index + 1) * MODULE_FUNCTIONS_MAX)) as u32,
            })
        })
        .collect()
}

/// The outcome of one job per module, a job that panicked as its module's error.
fn module_outcomes<T>(
    outcomes: Vec<Result<Result<T, CodegenError>, PanicRecord>>,
    names: &[String],
) -> Vec<Result<T, CodegenError>> {
    let mut results = Vec::with_capacity(outcomes.len());
    for (outcome, name) in outcomes.into_iter().zip(names) {
        results.push(outcome.unwrap_or_else(|record| Err(CodegenError::crashed(name, record))));
    }
    results
}

/// Generates every module and returns their objects in the order of `modules` and, within a split module, of its parts.
/// The steps, each but the second in jobs of `jobs::map`:
///
/// 1. Each module is verified and ordered and its C signatures are described, one job per module.
/// 2. Clang classifies the C signatures of all modules, once, R-303.
/// 3. Each module's C prototypes are gathered, one job per module.
/// 4. The program's nya IR says what the parts share, `sharing.rs`: the functions each copies, the linkage of its own.
/// 5. Each part is generated, one job per LLVM module. Where one of them can trap, the default handler's object is one
///    more, the last, the same whatever the modules are, so an edit of one generates no other again.
///
/// A module the verifier or clang rejects is one error in place of its parts. The stage's counters are recorded once,
/// over every part that generated, zero included.
pub fn modules_generate(
    executor: &dyn Executor,
    modules: Vec<Arc<Module>>,
    options: &CodegenOptions,
) -> Vec<Result<Object, CodegenError>> {
    let names: Vec<String> = modules.iter().map(|module| module.name.clone()).collect();
    let verified = module_outcomes(map(executor, modules, Arc::new(VerifiedModule::new)), &names);
    let classified = modules_classify(verified, &options.target.triple);
    let module_order = |module: Result<ClassifiedModule, CodegenError>| module.map(OrderedModule::new);
    let ordered = module_outcomes(map(executor, classified, Arc::new(module_order)), &names);
    let mut results: Vec<Option<Result<Object, CodegenError>>> = Vec::new();
    let mut shared_modules = Vec::new();
    let mut parts = Vec::new();
    let mut job_slots = Vec::new();
    let mut traps = false;
    for module in ordered {
        match module {
            Ok(module) => {
                traps |= module.traps;
                let module = Arc::new(module);
                for part in module_parts(module.clone(), shared_modules.len() as u32) {
                    job_slots.push(results.len());
                    results.push(None);
                    parts.push(part);
                }
                shared_modules.push(module);
            }
            Err(error) => results.push(Some(Err(error))),
        }
    }
    let sharings = match parts_share(executor, shared_modules, &parts, options.copied_instructions_max) {
        Ok(sharings) => sharings,
        Err(record) => return vec![Err(CodegenError::crashed("the program", record))],
    };
    let mut jobs: Vec<Job> = parts.into_iter().zip(sharings).map(|(part, sharing)| Job::Part(part, sharing)).collect();
    let report = trap_report(options);
    if traps && report.is_some() {
        job_slots.push(results.len());
        results.push(None);
        jobs.push(Job::TrapReport);
    }
    let job_names: Vec<String> = jobs.iter().map(|job| job.name().to_owned()).collect();
    let options = options.clone();
    let work = Arc::new(move |job: Job| match job {
        Job::Part(part, sharing) => part_generate(&part, &sharing, &options, report.as_ref(), false),
        Job::TrapReport => trap_report_generate(&options, report.as_ref()),
    });
    let mut counts = Counts::default();
    for ((result, module), slot) in map(executor, jobs, work).into_iter().zip(job_names).zip(job_slots) {
        results[slot] = Some(match result {
            Ok(generated) => generated.map(|generated| counts.add(generated)),
            Err(record) => Err(CodegenError::crashed(&module, record)),
        });
    }
    counts.record();
    results.into_iter().flatten().collect()
}

/// Generates one module whole, on the calling thread, as one part, which holds the default handler if it can trap: its
/// object links alone.
pub fn module_generate(module: &Arc<Module>, options: &CodegenOptions) -> Result<Object, CodegenError> {
    let ordered = Arc::new(OrderedModule::of_module(module.clone(), &options.target.triple)?);
    let end = ordered.order.len() as u32;
    let part = ModulePart { module: ordered, module_index: 0, name: module.name.clone(), start: 0, end };
    let generated = part_generate(&part, &PartSharing::default(), options, trap_report(options).as_ref(), true)?;
    let mut counts = Counts::default();
    let object = counts.add(generated);
    counts.record();
    Ok(object)
}

/// One generated part: its object and what the stage counts of it.
struct Generated {
    object: Object,
    functions: u32,
    /// Those of `functions` that another module defines.
    copies: u32,
    fallbacks: Fallbacks,
}

/// What one call of the stage generated, its counters' totals, COMPILER_SPEC, Backends, linking and targets: every
/// function emitted, C's `main`, the wrappers C calls nya through, the trap handler and the copies of functions that
/// another module defines included, since their argument lowering falls back as any other's does; and those copies
/// alone.
#[derive(Default)]
struct Counts {
    functions: u64,
    copies: u64,
    bytes: u64,
    fallbacks: u64,
    fallbacks_apart: u64,
}

impl Counts {
    /// Counts one part and gives its object.
    fn add(&mut self, generated: Generated) -> Object {
        self.functions += u64::from(generated.functions);
        self.copies += u64::from(generated.copies);
        self.bytes += generated.object.bytes.len() as u64;
        self.fallbacks += u64::from(generated.fallbacks.counted);
        self.fallbacks_apart += u64::from(generated.fallbacks.apart);
        generated.object
    }

    fn record(&self) {
        harness::counter!("codegen.functions", self.functions);
        harness::counter!("codegen.copies", self.copies);
        harness::counter!("codegen.bytes", self.bytes);
        harness::counter!("codegen.fastisel_fallbacks", self.fallbacks);
        harness::counter!("codegen.fastisel_fallbacks_apart", self.fallbacks_apart);
    }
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

/// How the output's modules report a trap; `None` too for a target the facade refuses, which is each part's own error.
fn trap_report(options: &CodegenOptions) -> Option<TrapReport> {
    TrapReport::for_target(&options.target, options.optimization).ok().flatten()
}

/// The part's object, with the default handler inside where the part is the whole output, `is_output`.
fn part_generate(
    part: &ModulePart,
    sharing: &PartSharing,
    options: &CodegenOptions,
    report: Option<&TrapReport>,
    is_output: bool,
) -> Result<Generated, CodegenError> {
    let handler = report.filter(|_| is_output && part.module.traps);
    let c_functions =
        u32::from(part.entry().is_some()) + part.wrapper_count() + handler.map_or(0, |_| HANDLER_FUNCTIONS);
    let mut generated = object_generate(&part.name, part.functions().len() as u32, c_functions, options, |writer| {
        PartWriter::new(part, sharing, report, writer, options)?.write()?;
        match handler {
            Some(handler) => handler.write(writer),
            None => Ok(()),
        }
    })?;
    generated.copies = sharing.copies.len() as u32;
    generated.functions += generated.copies;
    Ok(generated)
}

/// The object that holds the default handler alone.
fn trap_report_generate(options: &CodegenOptions, report: Option<&TrapReport>) -> Result<Generated, CodegenError> {
    object_generate(REPORT_OBJECT, 0, HANDLER_FUNCTIONS, options, |writer| match report {
        Some(report) => report.write(writer),
        None => Ok(()),
    })
}

/// The object of the LLVM module `name` that `write` fills with `function_count` nya functions of its own
/// and `c_functions` of C's calling convention.
fn object_generate(
    name: &str,
    function_count: u32,
    c_functions: u32,
    options: &CodegenOptions,
    write: impl FnOnce(&mut ModuleWriter<'_>) -> Result<(), NativeError>,
) -> Result<Generated, CodegenError> {
    let _span = harness::probe!("codegen", u64::from(function_count));
    let emit_options = EmitOptions {
        verify: options.verify,
        text: options.text,
        passes: options.passes,
        optimization: options.optimization,
    };
    let emitted = nya_native::object_emit(name, &options.target, emit_options, write)
        .map_err(|error| CodegenError::Native { module: name.to_owned(), error })?;
    let bytes = emitted.object.len() as u64;
    harness::log!(Level::Debug, "codegen.module", u64::from(function_count), bytes);
    harness::counter!("codegen.target_machines", u64::from(!emitted.machine_reused));
    harness::counter!("codegen.target_machines_reused", u64::from(emitted.machine_reused));
    let functions = function_count + c_functions;
    let object = Object {
        name: name.to_owned(),
        bytes: emitted.object,
        function_count,
        text: emitted.text,
        passes: emitted.passes.map(|module| Passes {
            before: module.text_before,
            functions: definitions_pair(module.before, module.after),
        }),
    };
    Ok(Generated { object, functions, copies: 0, fallbacks: emitted.fallbacks })
}

/// Joins the definitions of both sides of the passes by symbol, which a module holds once.
fn definitions_pair(before: Vec<Definition>, after: Vec<Definition>) -> Vec<PassedFunction> {
    let order: Vec<String> = after.iter().map(|definition| definition.symbol.clone()).collect();
    let mut after: BTreeMap<String, String> =
        after.into_iter().map(|definition| (definition.symbol, definition.text)).collect();
    let mut functions: Vec<PassedFunction> = before
        .into_iter()
        .map(|definition| PassedFunction {
            after: after.remove(&definition.symbol),
            symbol: definition.symbol,
            before: Some(definition.text),
        })
        .collect();
    functions.extend(order.into_iter().filter_map(|symbol| {
        let text = after.remove(&symbol)?;
        Some(PassedFunction { symbol, before: None, after: Some(text) })
    }));
    functions
}

/// The width of the integer LLVM holds a value of `class` in: its bytes', so a `b1` is an `i8` of 0 or 1, R-294.
fn value_bits(class: Class) -> u32 {
    class.bytes() * 8
}

/// The LLVM type a value of an IR type has: an aggregate is its address, R-294.
fn value_type(value_type: Type) -> ValueType {
    let lanes = value_type.as_lanes().and_then(|(class, lanes)| Some((number::lane(class)?, lanes)));
    match (value_type.as_class(), lanes) {
        (_, None) => ValueType::Pointer,
        (None, Some((lane, lanes))) => ValueType::Vector(lane, lanes),
        (Some(Class::B1), _) => ValueType::Integer(value_bits(Class::B1)),
        (Some(_), Some((lane, _))) => ValueType::Integer(1).with_lane(lane),
    }
}

/// Whether a result is written to the address the caller passes: an aggregate's, and a vector's, since the registers a
/// vector returns in differ by target and LLVM refuses a `musttail` call whose result fits none, R-390.
fn is_result_addressed(result: Type) -> bool {
    result.as_layout().is_some() || result.as_vector().is_some()
}

/// The least width of an integer in a nya prototype: FastISel lowers no narrower parameter on `x86_64` and no narrower
/// result on `aarch64`, so an 8- or 16-bit class is widened by its sign at the call or the return and truncated on the
/// other side, R-294.
const PROTOTYPE_BITS_MIN: u32 = 32;

/// The class of an integer or boolean narrower than its place in a nya prototype; an `f16` crosses as itself.
fn prototype_narrow(value_type: Type) -> Option<Class> {
    let is_narrow =
        |class: &Class| (class.is_integer() || class.is_boolean()) && value_bits(*class) < PROTOTYPE_BITS_MIN;
    value_type.as_class().filter(is_narrow)
}

/// The LLVM type a value of an IR type has as a nya parameter or result.
fn prototype_type(crossing: Type) -> ValueType {
    if prototype_narrow(crossing).is_some() { ValueType::Integer(PROTOTYPE_BITS_MIN) } else { value_type(crossing) }
}

/// An `i1` true when a lane of `first` is set below every set lane of `second`, two `i1` or two vectors of `lanes`.
fn lanes_before(
    writer: &mut ModuleWriter<'_>,
    first: ValueId,
    second: ValueId,
    lanes: u32,
) -> Result<ValueId, NativeError> {
    if lanes == 1 {
        return Ok(first);
    }
    let mask = ValueType::Integer(lanes);
    let (first, second) = (writer.bit_cast(first, mask)?, writer.bit_cast(second, mask)?);
    let (zero, ones) = (writer.integer_constant(lanes, 0)?, writer.integer_constant(lanes, u128::MAX)?);
    // The bits below the lowest one of `second`, every bit when it has none: `(second - 1) & !second`.
    let below = writer.integer_binary(IntegerOperation::Add, second, ones)?;
    let unset = writer.integer_binary(IntegerOperation::Xor, second, ones)?;
    let below = writer.integer_binary(IntegerOperation::And, below, unset)?;
    let before = writer.integer_binary(IntegerOperation::And, first, below)?;
    writer.compare(Predicate::NotEqual, before, zero)
}

/// The LLVM result of a call returning `result`, `result_type` its type when it is a scalar: none for `void` and for
/// one the caller's stack slot receives through the result address.
fn call_result(result: Type, result_type: impl Fn(Type) -> ValueType) -> Option<ValueType> {
    (!result.is_void() && !is_result_addressed(result)).then(|| result_type(result))
}

/// A nya function's LLVM parameters before its own: the context pointer, R-315, then, for an aggregate or a vector
/// result, the address it is written to.
fn leading_parameters(result: Type) -> Vec<ValueType> {
    let mut parameters = vec![ValueType::Pointer];
    if is_result_addressed(result) {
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

pub(crate) fn invalid(message: &str) -> NativeError {
    NativeError { message: format!("verified IR broke a rule codegen relies on: {message}") }
}

/// A function body being written: its context pointer, for an aggregate result the address the caller's slot gives,
/// its blocks and the value each argument and instruction gave.
struct Body<'module> {
    /// The function's index in its module.
    index: u32,
    function: &'module IrFunction,
    context: ValueId,
    result_address: Option<ValueId>,
    blocks: Vec<BlockId>,
    /// Each block's first position in `arguments`.
    argument_starts: Vec<u32>,
    /// Each block argument's value, in block order, and where an edge passes it, `None` for a parameter.
    arguments: Vec<(ValueId, Option<ArgumentId>)>,
    instructions: Vec<Option<(ValueId, Type)>>,
    /// `IrFunction::aggregates_given`.
    given: Vec<u32>,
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

    /// Whether the one call that names the aggregate `value` gets the slot it lies in and no copy.
    fn gives(&self, value: Value) -> bool {
        value.as_instruction().is_some_and(|index| self.given.binary_search(&index).is_ok())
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
    /// The module of the function being written: the part's, or the one a copied function comes from.
    module: &'part Module,
    ordered: &'part OrderedModule,
    part: &'part ModulePart,
    sharing: &'part PartSharing,
    writer: &'writer mut ModuleWriter<'context>,
    architecture: Architecture,
    optimization: Optimization,
    /// Each declared function by its symbol's bytes, so one name is declared once.
    functions: BTreeMap<&'part [u8], FunctionId>,
    /// Those of them declared for their address alone, whose type nothing told.
    functions_untyped: BTreeSet<&'part [u8]>,
    /// Each string literal's global by its bytes, so equal literals share one copy.
    texts: BTreeMap<&'part [u8], GlobalId>,
    /// Each block of data's global by its hash, since a copied function's module has indices of its own.
    data: BTreeMap<[u8; 16], GlobalId>,
    /// The module's own fused multiply-add of `f32` and of `f64`, where the target has none.
    multiply_adds: BTreeMap<Class, FunctionId>,
    traps: Traps<'part>,
}

impl<'part, 'writer, 'context> PartWriter<'part, 'writer, 'context> {
    fn new(
        part: &'part ModulePart,
        sharing: &'part PartSharing,
        report: Option<&'part TrapReport>,
        writer: &'writer mut ModuleWriter<'context>,
        options: &'part CodegenOptions,
    ) -> Result<Self, NativeError> {
        Ok(Self {
            module: &part.module.module,
            ordered: &part.module,
            part,
            sharing,
            writer,
            architecture: options.target.architecture()?,
            optimization: options.optimization,
            functions: BTreeMap::new(),
            functions_untyped: BTreeSet::new(),
            texts: BTreeMap::new(),
            data: BTreeMap::new(),
            multiply_adds: BTreeMap::new(),
            traps: Traps::new(options.target.architecture()?, report),
        })
    }

    fn function_at(&self, index: u32) -> Result<&'part IrFunction, NativeError> {
        self.module.functions.get(index as usize).ok_or_else(|| invalid("a function index out of range"))
    }

    fn write(mut self) -> Result<(), NativeError> {
        let part = self.part;
        for (position, index) in part.functions().iter().enumerate() {
            let function = self.function_at(*index)?;
            let declared = self.definition_declare(function)?;
            match self.sharing.linkages.get(position) {
                Some(SymbolLinkage::Copied) => self.writer.function_copied(declared)?,
                Some(SymbolLinkage::Internal) => self.writer.function_internal(declared)?,
                Some(SymbolLinkage::External) | None => {}
            }
            self.traps.records_keep_with(declared);
        }
        self.copies_each(|writer, _, function| {
            let declared = writer.definition_declare(function)?;
            writer.writer.function_copied(declared)
        })?;
        for index in part.functions() {
            let function = self.function_at(*index)?;
            self.function_write(*index, function)?;
            self.c_wrapper_write(*index, function)?;
        }
        self.copies_each(Self::function_write)?;
        for (class, function) in std::mem::take(&mut self.multiply_adds) {
            number::float_multiply_add_define(self.writer, function, class)?;
        }
        if let Some(entry) = part.entry() {
            self.c_main_write(self.function_at(entry)?)?;
        }
        let can_trap = self.ordered.traps || self.sharing.copies.iter().any(|copy| copy.module.traps);
        if self.traps.are_reported() && !can_trap {
            return Err(invalid("a trap in a module of which `can_trap` says none"));
        }
        self.traps.records_write(self.writer)
    }

    /// Calls `write` with the index in its module and each function the part copies, while `module` is that module.
    fn copies_each(
        &mut self,
        mut write: impl FnMut(&mut Self, u32, &'part IrFunction) -> Result<(), NativeError>,
    ) -> Result<(), NativeError> {
        for copy in &self.sharing.copies {
            self.module = &copy.module.module;
            self.ordered = &copy.module;
            write(self, copy.function, self.function_at(copy.function)?)?;
        }
        self.module = &self.part.module.module;
        self.ordered = &self.part.module;
        Ok(())
    }

    /// A nya function's LLVM parameters, the context pointer first, R-315, and the result address of an aggregate
    /// result after it, and its LLVM result. A closure's environment is none of them, R-053.
    fn signature(function: &IrFunction) -> Signature {
        let environment_count = usize::from(function.takes_environment);
        let passed = function.parameters().iter().skip(environment_count);
        nya_signature(function.result, passed.map(|parameter| Type(*parameter)))
    }

    /// Declares a function that this module defines.
    fn definition_declare(&mut self, function: &IrFunction) -> Result<FunctionId, NativeError> {
        let mut signature = Self::signature(function);
        let has_parameter = function.takes_environment && self.has_environment_register();
        if has_parameter {
            signature.0.push(ValueType::Pointer);
        }
        let declared = self.nya_function_declare(function.symbol, &signature)?;
        if has_parameter {
            self.writer.function_takes_environment(declared)?;
        }
        Ok(declared)
    }

    /// Whether a call through a function value passes the environment beside its arguments, where a function that reads
    /// none ignores it, R-053. An indirect call on `wasm64` matches its callee's type, so there it stands in
    /// `ENVIRONMENT_SYMBOL`, a word of the thread.
    fn has_environment_register(&self) -> bool {
        self.architecture != Architecture::Wasm64
    }

    fn nya_function_declare(&mut self, symbol: SymbolIndex, signature: &Signature) -> Result<FunctionId, NativeError> {
        let entry = self.module.symbols.get(symbol).ok_or_else(|| invalid("a symbol out of range"))?;
        let name = self.module.symbols.symbol_bytes(entry);
        if let Some(function) = self.functions.get(name) {
            return Ok(*function);
        }
        let text = std::str::from_utf8(name).map_err(|_| invalid("a function symbol that is not UTF-8"))?;
        let function = self.writer.function_declare(text, &signature.0, signature.1)?;
        if name == YIELD_SYMBOL.as_bytes() {
            self.writer.function_opaque(function)?;
        }
        self.functions.insert(name, function);
        Ok(function)
    }

    /// Whether the function was declared for its address, with no call to tell its type: a module can hold the address
    /// of a function that only a function it copies calls.
    fn is_untyped(&self, symbol: SymbolIndex) -> bool {
        let entry = self.module.symbols.get(symbol);
        entry.is_some_and(|entry| self.functions_untyped.contains(self.module.symbols.symbol_bytes(entry)))
    }

    /// The function `yield` calls, by nya's convention, one LLVM can neither remove, repeat nor see through, R-350.
    fn yield_function(&mut self) -> Result<FunctionId, NativeError> {
        if let Some(function) = self.functions.get(YIELD_SYMBOL.as_bytes()) {
            return Ok(*function);
        }
        let parameters = [ValueType::Pointer, ValueType::Integer(Class::U32.bits())];
        let function = self.writer.function_declare(YIELD_SYMBOL, &parameters, None)?;
        self.writer.function_opaque(function)?;
        self.functions.insert(YIELD_SYMBOL.as_bytes(), function);
        Ok(function)
    }

    /// The module's own fused multiply-add of `class`, `None` where the target's is used.
    fn multiply_add_function(&mut self, class: Class) -> Result<Option<FunctionId>, NativeError> {
        if self.writer.has_fused_multiply_add() {
            return Ok(None);
        }
        if let Some(function) = self.multiply_adds.get(&class) {
            return Ok(Some(*function));
        }
        let float = value_type(Type::class(class));
        let name = format!("__nya_float_multiply_add_{}", class.name());
        let function = self.writer.function_declare(&name, &[float; 3], Some(float))?;
        self.writer.function_internal(function)?;
        self.multiply_adds.insert(class, function);
        Ok(Some(function))
    }

    /// The LLVM parameters and result of a call of `result` passing `arguments`.
    fn call_signature(body: &Body<'_>, result: Type, arguments: &[u32]) -> Result<Signature, NativeError> {
        let types: Vec<Type> =
            arguments.iter().map(|argument| Ok(body.operand(*argument)?.1)).collect::<Result<_, NativeError>>()?;
        Ok(nya_signature(result, types.into_iter()))
    }

    /// A `call` or `call_value`: the context first, R-315, then for an aggregate or vector result a slot of
    /// the caller's its bytes are written to, whose address is an aggregate's value and which a vector is read from. A
    /// `call_value` passes the environment beside its arguments, so the code of a function that takes none is called as
    /// it is.
    fn call_write(&mut self, body: &Body<'part>, instruction: &Instruction) -> Result<Option<ValueId>, NativeError> {
        let [callee, list] = instruction.operands;
        let mut list = body.function.list(list).ok_or_else(|| invalid("a call without arguments"))?;
        let mut environment = None;
        if instruction.opcode == Opcode::CallValue {
            let (first, others) = list.split_first().ok_or_else(|| invalid("a function value without environment"))?;
            environment = Some(body.value(*first)?);
            list = others;
        }
        let result = instruction.type_word;
        let result_slot = if is_result_addressed(result) {
            let size_align = body.function.size_align(result);
            let (size, align) = size_align.ok_or_else(|| invalid("a result without a size"))?;
            Some(self.writer.stack_slot(size, align)?)
        } else {
            None
        };
        let mut arguments = vec![body.context];
        arguments.extend(result_slot);
        for argument in list {
            let (value, argument_type) = body.operand(*argument)?;
            arguments.push(match body.function.layout(argument_type) {
                Some(_) if body.gives(Value(*argument)) => value,
                Some(layout) => self.aggregate_copy(value, layout)?,
                None => self.prototype_enter(value, argument_type)?,
            });
        }
        let signature = Self::call_signature(body, result, list)?;
        let returned = if let Some(environment) = environment {
            self.closure_call(body.value(callee)?, environment, signature, arguments)?
        } else {
            let symbol = SymbolIndex(callee);
            let function = self.nya_function_declare(symbol, &signature)?;
            if self.is_untyped(symbol) {
                let address = self.writer.address(Address::Function(function))?;
                self.writer.call_value(address, &signature.0, signature.1, &arguments, false)?
            } else {
                self.writer.call(function, &arguments)?
            }
        };
        match (returned, result_slot) {
            (Some(returned), None) => self.prototype_leave(returned, result).map(Some),
            (_, Some(slot)) if result.as_vector().is_some() => self.place_load(result, slot).map(Some),
            (_, result_slot) => Ok(result_slot),
        }
    }

    /// A call of the code at `code`, a closure's or any function's, with `environment` where a closure reads it.
    fn closure_call(
        &mut self,
        code: ValueId,
        environment: ValueId,
        mut signature: Signature,
        mut arguments: Vec<ValueId>,
    ) -> Result<Option<ValueId>, NativeError> {
        let has_register = self.has_environment_register();
        if has_register {
            signature.0.push(ValueType::Pointer);
            arguments.push(environment);
        } else {
            let word = self.writer.thread_pointer(ENVIRONMENT_SYMBOL);
            self.writer.store(environment, word, POINTER_BYTES)?;
        }
        self.writer.call_value(code, &signature.0, signature.1, &arguments, has_register)
    }

    /// The environment of the closure `function`, whose body was just begun. It is read before every other instruction,
    /// since the next call through a function value writes the word of `wasm64` again.
    fn environment_read(&mut self, function: &IrFunction) -> Result<ValueId, NativeError> {
        if self.has_environment_register() {
            return self.writer.parameter(Self::signature(function).0.len() as u32);
        }
        let word = self.writer.thread_pointer(ENVIRONMENT_SYMBOL);
        self.writer.load(ValueType::Pointer, word, POINTER_BYTES)
    }

    /// Copies `size` bytes at `align`, on `wasm64` at `-O0` by words, since FastISel selects no `llvm.memcpy` there,
    /// R-294: every copy of the backend goes through here, never through the facade's `memory_copy`.
    fn memory_copy(&mut self, to: ValueId, from: ValueId, size: u64, align: u32) -> Result<(), NativeError> {
        if self.architecture == Architecture::Wasm64 && self.optimization == Optimization::None {
            return wasm::memory_copy_words(self.writer, to, from, size, align);
        }
        self.writer.memory_copy(to, from, size, align)
    }

    /// The address of a copy of the aggregate at `from` in a stack slot of its own. A callee owns the bytes of its
    /// aggregate parameters, R-390, so a call passes a copy, but where `Body::gives` it the value itself.
    fn aggregate_copy(&mut self, from: ValueId, layout: &Layout) -> Result<ValueId, NativeError> {
        let slot = self.writer.stack_slot(layout.size, layout.align)?;
        self.memory_copy(slot, from, layout.size, layout.align)?;
        Ok(slot)
    }

    /// A `tail_call`: the context, the address of the function's own addressed result and the arguments, which LLVM
    /// passes in place of the function's own, R-390. An aggregate is written over the parameter it is passed for,
    /// whose bytes outlive the frame, once every parameter such a write could reach has been read.
    fn tail_call_write(&mut self, body: &Body<'part>, instruction: &Instruction) -> Result<(), NativeError> {
        let [callee, list] = instruction.operands;
        let list = body.function.list(list).ok_or_else(|| invalid("a call without arguments"))?;
        let mut arguments = vec![body.context];
        arguments.extend(body.result_address);
        let mut writes = Vec::new();
        for (position, argument) in list.iter().enumerate() {
            let (value, argument_type) = body.operand(*argument)?;
            let Some(layout) = body.function.layout(argument_type) else {
                arguments.push(self.prototype_enter(value, argument_type)?);
                continue;
            };
            let parameter = *body.arguments.get(position).ok_or_else(|| invalid("a tail call unlike its caller"))?;
            arguments.push(parameter.0);
            if value != parameter.0 {
                // Another value than a parameter lies in this frame or in read-only data, which no write here reaches.
                let is_parameter = Value(*argument).as_argument().is_some();
                let from = if is_parameter { self.aggregate_copy(value, layout)? } else { value };
                writes.push((parameter.0, from, layout));
            }
        }
        for (to, from, layout) in writes {
            self.memory_copy(to, from, layout.size, layout.align)?;
        }
        let signature = Self::call_signature(body, instruction.type_word, list)?;
        let function = self.nya_function_declare(SymbolIndex(callee), &signature)?;
        let callee = self.writer.address(Address::Function(function))?;
        self.writer.tail_call(callee, &arguments)
    }

    /// The global of a block of data. The globals of the blocks it points into are written before it, without recursion
    /// since their chain has any length.
    fn data_global(&mut self, symbol: SymbolIndex) -> Result<GlobalId, NativeError> {
        let asked = self.data_block(symbol)?;
        let mut waiting = vec![asked];
        while let Some(&block) = waiting.last() {
            if self.data.contains_key(&block.hash) {
                waiting.pop();
                continue;
            }
            let count_before = waiting.len();
            for relocation in block.relocations() {
                let target = self.data_target(relocation);
                waiting.extend(target.filter(|target| !self.data.contains_key(&target.hash)));
            }
            if waiting.len() == count_before {
                let global = self.data_global_write(block)?;
                self.data.insert(block.hash, global);
            }
        }
        Ok(self.data[&asked.hash])
    }

    fn data_block(&self, symbol: SymbolIndex) -> Result<Data<'part>, NativeError> {
        self.module.symbols.data(symbol).ok_or_else(|| invalid("a block of data without its record"))
    }

    /// The block a relocation points into; `None` for the relocation's own block and for a function.
    fn data_target(&self, relocation: DataRelocation) -> Option<Data<'part>> {
        self.module.symbols.data(relocation.symbol?)
    }

    /// Writes the global of a block whose targets have theirs.
    fn data_global_write(&mut self, data: Data<'part>) -> Result<GlobalId, NativeError> {
        let mut relocations = Vec::new();
        for relocation in data.relocations() {
            relocations.push((relocation.offset, self.data_address(relocation)?));
        }
        let global = self.writer.constant_global(data.bytes, &relocations, data.align)?;
        self.writer.global_share(global, &data.symbol_name())?;
        Ok(global)
    }

    /// The address a block's relocation holds.
    fn data_address(&mut self, relocation: DataRelocation) -> Result<Address, NativeError> {
        let Some(symbol) = relocation.symbol else { return Ok(Address::Within(None, relocation.addend)) };
        match self.data_target(relocation) {
            Some(block) => Ok(Address::Within(Some(self.data[&block.hash]), relocation.addend)),
            None => self.symbol_address(symbol),
        }
    }

    /// The address a relocation names: a string literal's global, its zero byte after its count, R-106, a block of
    /// data's, or a function, declared once by name with its definition's signature or, when the file module defines
    /// none, that of the module's first call of it. Each C call states its own type again, which is all native code
    /// reads, but WebAssembly types the function itself, so there a function whose address no call of the module types,
    /// or that a C call types unlike another or unlike the module's own definition, is refused.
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
            SymbolKind::Data => self.data_global(symbol).map(Address::Global),
            SymbolKind::CFunction => {
                let prototypes = &self.ordered.c_prototypes;
                let prototype = self.import_signature(prototypes, bytes)?;
                Ok(Address::Function(self.c_function_declare(symbol, prototype)?))
            }
            SymbolKind::Function => {
                if bytes == YIELD_SYMBOL.as_bytes() {
                    return self.yield_function().map(Address::Function);
                }
                if let Some(function) = self.functions.get(bytes) {
                    return Ok(Address::Function(*function));
                }
                if let Some(definition) = self.ordered.definition(bytes) {
                    return self.definition_declare(definition).map(Address::Function);
                }
                let signature = self.import_signature(&self.ordered.import_signatures, bytes)?;
                if signature.is_none() {
                    self.functions_untyped.insert(bytes);
                }
                let signature = signature.cloned().unwrap_or_else(|| nya_signature(Type::VOID, std::iter::empty()));
                self.nya_function_declare(symbol, &signature).map(Address::Function)
            }
        }
    }

    /// The signature the file module gives the function `name`, `None` where it has no call and no C definition. On
    /// `wasm64`, where the object holds it, none and two that differ are errors.
    fn import_signature<Signature>(
        &self,
        signatures: &'part ImportSignatures<Signature>,
        name: &[u8],
    ) -> Result<Option<&'part Signature>, NativeError> {
        let signature = signatures.get(name);
        if self.architecture == Architecture::Wasm64 && !signature.is_some_and(|signature| signature.agreed) {
            let name = String::from_utf8_lossy(name);
            let message = format!("the function `{name}` needs one signature in all of the module on wasm64");
            return Err(NativeError { message });
        }
        Ok(signature.map(|signature| &signature.signature))
    }

    /// A C function, declared once by name: with no `prototype`, one that takes and returns nothing.
    fn c_function_declare(
        &mut self,
        symbol: SymbolIndex,
        prototype: Option<&CPrototype>,
    ) -> Result<FunctionId, NativeError> {
        let entry = self.module.symbols.get(symbol).ok_or_else(|| invalid("a symbol out of range"))?;
        let name = self.module.symbols.symbol_bytes(entry);
        if let Some(function) = self.functions.get(name) {
            return Ok(*function);
        }
        let text = std::str::from_utf8(name).map_err(|_| invalid("a C symbol that is not UTF-8"))?;
        let function = match prototype {
            Some(prototype) => self.writer.function_declare_c(text, prototype)?,
            None => self.writer.function_declare(text, &[], None)?,
        };
        self.functions.insert(name, function);
        Ok(function)
    }

    fn function_write(&mut self, index: u32, function: &'part IrFunction) -> Result<(), NativeError> {
        let llvm_function = self.definition_declare(function)?;
        self.writer.function_body_begin(llvm_function)?;
        let environment = if function.takes_environment { Some(self.environment_read(function)?) } else { None };
        let context = self.writer.parameter(0)?;
        let leading = leading_parameters(function.result).len() as u32;
        let result_address = if leading > 1 { Some(self.writer.parameter(1)?) } else { None };
        let mut body = Body {
            index,
            function,
            context,
            result_address,
            blocks: vec![BlockId(0)],
            argument_starts: Vec::with_capacity(function.blocks.len()),
            arguments: Vec::with_capacity(function.parameters().len()),
            instructions: Vec::with_capacity(function.instructions.len()),
            given: function.aggregates_given(),
        };
        for (index, block) in function.blocks.iter().enumerate() {
            body.argument_starts.push(body.arguments.len() as u32);
            if index > 0 {
                body.blocks.push(self.writer.block_create()?);
            }
            for position in 0..block.argument_count {
                let word = function.extra[(block.arguments_start + position) as usize];
                let argument = if index == 0 {
                    match environment {
                        Some(environment) if position == 0 => (environment, None),
                        _ => {
                            let passed = position - u32::from(environment.is_some()) + leading;
                            let crossed = self.writer.parameter(passed)?;
                            (self.prototype_leave(crossed, Type(word))?, None)
                        }
                    }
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
            Some(class) => self.writer.integer_resize_unsigned(value, value_bits(class)),
            None => Ok(value),
        }
    }

    /// The truth of a scalar `b1` as the `i1` a branch or a trap reads.
    fn truth_enter(&mut self, value: ValueId) -> Result<ValueId, NativeError> {
        let zero = self.writer.integer_constant(value_bits(Class::B1), 0)?;
        self.writer.compare(Predicate::NotEqual, value, zero)
    }

    /// An `i1`, one per lane, as the body holds a value of `truth_type`: a scalar `b1` as its byte, R-294.
    fn truth_leave(&mut self, truth: ValueId, truth_type: Type) -> Result<ValueId, NativeError> {
        match truth_type.as_class() {
            Some(class) => self.writer.integer_resize_unsigned(truth, value_bits(class)),
            None => Ok(truth),
        }
    }

    /// Whether the target's FastISel takes checked arithmetic and division of `computed` only at `i32`, those of a
    /// narrow scalar: `aarch64`'s, and `wasm64`'s, which selects no narrower arithmetic at all; neither takes a
    /// vector's.
    fn computes_widened(&self, computed: Type) -> bool {
        matches!(self.architecture, Architecture::Aarch64 | Architecture::Wasm64)
            && prototype_narrow(computed).is_some()
    }

    /// The wrapped result of an exact row over `computed` and the `i1`, one per lane, true when the exact result does
    /// not fit; widened, the 32 bits hold every exact result of two 16-bit operands, so it fits when truncation keeps
    /// it.
    fn overflow_write(
        &mut self,
        opcode: Opcode,
        computed: Type,
        left: ValueId,
        right: ValueId,
    ) -> Result<(ValueId, ValueId), NativeError> {
        let (lane, _) = Self::lanes_of(computed)?;
        let signed = lane.is_signed();
        if !self.computes_widened(computed) {
            let operation = overflow_operation(opcode, signed);
            if self.architecture == Architecture::Wasm64 && computed.as_vector().is_none() {
                return wasm::integer_overflow_plain(self.writer, operation, left, right, value_bits(lane));
            }
            return self.writer.integer_overflow(operation, left, right);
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
        let wrapped = writer.integer_resize_unsigned(exact, value_bits(lane))?;
        let back = writer.integer_resize(wrapped, PROTOTYPE_BITS_MIN, signed)?;
        Ok((wrapped, writer.compare(Predicate::NotEqual, back, exact)?))
    }

    /// Traps for `kind` at `place`, R-121, when `condition`, one per lane, is true in any, or always without one, which
    /// ends the block.
    fn trap_write(
        &mut self,
        condition: Option<ValueId>,
        kind: TrapKind,
        place: &TrapPlace<'_>,
    ) -> Result<(), NativeError> {
        let is_failed = condition.map(|condition| number::any_lane(self.writer, condition)).transpose()?;
        self.traps.trap_write(self.writer, is_failed, kind, place)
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
                let holds = self.truth_enter(operand)?;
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

    /// The lane class and lanes of a scalar or vector, a scalar's one.
    fn lanes_of(value_type: Type) -> Result<(Class, u32), NativeError> {
        value_type.as_lanes().ok_or_else(|| invalid("an aggregate where a scalar or vector stands"))
    }

    /// The scalar or vector at `place`, each `b1` the low bit of its byte.
    fn place_load(&mut self, loaded_type: Type, place: ValueId) -> Result<ValueId, NativeError> {
        let (lane, lanes) = Self::lanes_of(loaded_type)?;
        let align = lane.bytes() * lanes.next_power_of_two();
        if lane != Class::B1 {
            return self.writer.load(value_type(loaded_type), place, align);
        }
        let bytes = self.writer.load(value_type(loaded_type.with_lane(Class::B8)), place, align)?;
        if loaded_type.as_class().is_some() {
            let one = self.writer.integer_constant(value_bits(lane), 1)?;
            return self.writer.integer_binary(IntegerOperation::And, bytes, one);
        }
        self.writer.integer_resize_unsigned(bytes, 1)
    }

    /// Stores a scalar or vector at `place`, each `b1` as a byte and a zero after a third lane, R-045, but where
    /// another field `shares_tail`.
    fn place_store(
        &mut self,
        stored_type: Type,
        value: ValueId,
        place: ValueId,
        shares_tail: bool,
    ) -> Result<(), NativeError> {
        let (lane, lanes) = Self::lanes_of(stored_type)?;
        let mut value = value;
        if lane == Class::B1 {
            value = self.writer.integer_resize_unsigned(value, Class::B8.bits())?;
        }
        if !lanes.is_power_of_two() && !shares_tail {
            value = self.writer.lanes_widen(value, lanes.next_power_of_two())?;
        }
        self.writer.store(value, place, lane.bytes() * lanes.next_power_of_two())
    }

    /// Traps `tag` unless every lane's bits lie in one of `ranges`, R-329.
    fn valid_check(
        &mut self,
        loaded_type: Type,
        value: ValueId,
        ranges: &[(u128, u128)],
        place: &TrapPlace<'_>,
    ) -> Result<(), NativeError> {
        let writer = &mut *self.writer;
        let mut bits_type = value_type(loaded_type);
        let mut bits = value;
        if bits_type == ValueType::Pointer {
            bits_type = ValueType::Integer(Class::Pointer.bits());
            bits = writer.bit_cast(value, bits_type)?;
        }
        let mut invalid = writer.splat_constant(bits_type.with_lane(Lane::Integer(1)), 1)?;
        for (low, high) in ranges {
            let low = writer.splat_constant(bits_type, *low)?;
            let high = writer.splat_constant(bits_type, *high)?;
            let below = writer.compare(Predicate::LessUnsigned, bits, low)?;
            let above = writer.compare(Predicate::GreaterUnsigned, bits, high)?;
            let outside = writer.integer_binary(IntegerOperation::Or, below, above)?;
            invalid = writer.integer_binary(IntegerOperation::And, invalid, outside)?;
        }
        self.trap_write(Some(invalid), TrapKind::Tag, place)
    }

    /// A slot holding the tuple (T, b1) an `_overflow` or `compare_exchange` row gives, whose address is its value;
    /// `flag` is an `i1`.
    fn flagged_write(
        &mut self,
        function: &IrFunction,
        tuple: Type,
        value: ValueId,
        flag: ValueId,
    ) -> Result<ValueId, NativeError> {
        let layout = function.layout(tuple).ok_or_else(|| invalid("a tuple without a layout"))?;
        let slot = self.writer.stack_slot(layout.size, layout.align)?;
        let flag = self.truth_leave(flag, Type::class(Class::B1))?;
        for (index, value) in [value, flag].into_iter().enumerate() {
            let field = function.field(layout, index as u32).ok_or_else(|| invalid("a tuple without its fields"))?;
            let place = self.writer.offset_address(slot, field.offset)?;
            self.place_store(field.field_type, value, place, false)?;
        }
        Ok(slot)
    }

    /// An atomic row but `atomic_load`; `atomic_store` and `fence` give no value.
    fn atomic_write(&mut self, body: &Body<'part>, instruction: &Instruction) -> Result<Option<ValueId>, NativeError> {
        let [first, _] = instruction.operands;
        let record = body.function.record(instruction).ok_or_else(|| invalid("an atomic without its record"))?;
        match (instruction.opcode, record) {
            (Opcode::Fence, _) => self.writer.fence(ordering(first)?).map(|()| None),
            (Opcode::AtomicStore, [value, order]) => {
                self.writer.atomic_store(body.value(*value)?, body.value(first)?, ordering(*order)?).map(|()| None)
            }
            (Opcode::AtomicRmw, [operation, value, order]) => {
                let update = match AtomicOperation::from_word(*operation) {
                    Some(AtomicOperation::Exchange) => AtomicUpdate::Exchange,
                    Some(AtomicOperation::Add) => AtomicUpdate::Add,
                    Some(AtomicOperation::Subtract) => AtomicUpdate::Subtract,
                    Some(AtomicOperation::BitAnd) => AtomicUpdate::And,
                    Some(AtomicOperation::BitOr) => AtomicUpdate::Or,
                    Some(AtomicOperation::BitXor) => AtomicUpdate::Xor,
                    None => return Err(invalid("an atomic of no operation")),
                };
                let (place, value) = (body.value(first)?, body.value(*value)?);
                self.writer.atomic_update(update, place, value, ordering(*order)?).map(Some)
            }
            (_, [expected, desired, success, failure]) => {
                let (held, stored) = self.writer.atomic_compare_exchange(
                    body.value(first)?,
                    [body.value(*expected)?, body.value(*desired)?],
                    [ordering(*success)?, ordering(*failure)?],
                    instruction.opcode == Opcode::CompareExchangeWeak,
                )?;
                self.flagged_write(body.function, instruction.type_word, held, stored).map(Some)
            }
            _ => Err(invalid("an atomic's record")),
        }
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
        let place = TrapPlace {
            path: function
                .path
                .and_then(|path| self.module.symbols.get(path))
                .map_or(&[], |entry| self.module.symbols.symbol_bytes(entry)),
            site: if instruction.has_site() { function.site(index) } else { None },
        };
        let binary = |writer: &mut ModuleWriter<'_>, operation: IntegerOperation| {
            writer.integer_binary(operation, operand(first)?.0, operand(second)?.0)
        };
        let value = match instruction.opcode {
            Opcode::Const => self.constant_write(function, instruction)?,
            Opcode::Call | Opcode::CallValue => return self.call_write(body, instruction),
            Opcode::Add | Opcode::Subtract | Opcode::Multiply => {
                let (wrapped, overflowed) = self.overflow_write(
                    instruction.opcode,
                    instruction.type_word,
                    operand(first)?.0,
                    operand(second)?.0,
                )?;
                self.trap_write(Some(overflowed), TrapKind::Overflow, &place)?;
                wrapped
            }
            Opcode::AddWrap => binary(self.writer, IntegerOperation::Add)?,
            Opcode::SubtractWrap => binary(self.writer, IntegerOperation::Subtract)?,
            Opcode::MultiplyWrap => binary(self.writer, IntegerOperation::Multiply)?,
            Opcode::BitAnd => binary(self.writer, IntegerOperation::And)?,
            Opcode::BitOr => binary(self.writer, IntegerOperation::Or)?,
            Opcode::BitXor => binary(self.writer, IntegerOperation::Xor)?,
            Opcode::BitNot => {
                // A scalar `b1` is a byte of 0 or 1.
                let ones = if instruction.type_word == Type::class(Class::B1) { 1 } else { u128::MAX };
                let ones = self.writer.splat_constant(value_type(instruction.type_word), ones)?;
                self.writer.integer_binary(IntegerOperation::Xor, operand(first)?.0, ones)?
            }
            Opcode::AddOverflow | Opcode::SubtractOverflow | Opcode::MultiplyOverflow => {
                let (left, left_type) = operand(first)?;
                let (wrapped, overflowed) =
                    self.overflow_write(instruction.opcode, left_type, left, operand(second)?.0)?;
                self.flagged_write(function, instruction.type_word, wrapped, overflowed)?
            }
            opcode @ (Opcode::Divide | Opcode::Remainder | Opcode::DivideWrap | Opcode::RemainderWrap) => {
                let (lane, lanes) = Self::lanes_of(instruction.type_word)?;
                let traps = matches!(opcode, Opcode::Divide | Opcode::Remainder);
                let lanes_type = value_type(instruction.type_word);
                let (left, mut right) = (operand(first)?.0, operand(second)?.0);
                let widened = self.computes_widened(instruction.type_word);
                let zero = self.writer.splat_constant(lanes_type, 0)?;
                let divisor_zero = self.writer.compare(Predicate::Equal, right, zero)?;
                let mut faults = divisor_zero;
                if lane.is_signed() {
                    // The minimum by minus one: both differences are zero, so one compare asks for both.
                    let minimum = self.writer.splat_constant(lanes_type, 1u128 << (lane.bits() - 1))?;
                    let minus_one = self.writer.splat_constant(lanes_type, u128::MAX)?;
                    let left_difference = self.writer.integer_binary(IntegerOperation::Xor, left, minimum)?;
                    let right_difference = self.writer.integer_binary(IntegerOperation::Xor, right, minus_one)?;
                    let difference =
                        self.writer.integer_binary(IntegerOperation::Or, left_difference, right_difference)?;
                    let overflows = self.writer.compare(Predicate::Equal, difference, zero)?;
                    if traps {
                        // The first failing lane names the kind, R-045: a zero divisor traps here only below every lane
                        // that overflows, and past this trap a lane that overflows is the first.
                        let zero_first = lanes_before(self.writer, divisor_zero, overflows, lanes)?;
                        self.trap_write(Some(zero_first), TrapKind::Division, &place)?;
                        self.trap_write(Some(overflows), TrapKind::Overflow, &place)?;
                    } else {
                        faults = self.writer.integer_binary(IntegerOperation::Or, divisor_zero, overflows)?;
                    }
                } else if traps {
                    self.trap_write(Some(divisor_zero), TrapKind::Division, &place)?;
                }
                if !traps {
                    // By 1 the quotient is the first value and the remainder 0.
                    let one = self.writer.splat_constant(lanes_type, 1)?;
                    right = self.writer.select(faults, one, right)?;
                }
                let operation = match (matches!(opcode, Opcode::Divide | Opcode::DivideWrap), lane.is_signed()) {
                    (true, true) => IntegerOperation::DivideSigned,
                    (true, false) => IntegerOperation::DivideUnsigned,
                    (false, true) => IntegerOperation::RemainderSigned,
                    (false, false) => IntegerOperation::RemainderUnsigned,
                };
                if widened {
                    let left = self.writer.integer_resize(left, PROTOTYPE_BITS_MIN, lane.is_signed())?;
                    let right = self.writer.integer_resize(right, PROTOTYPE_BITS_MIN, lane.is_signed())?;
                    let exact = self.writer.integer_binary(operation, left, right)?;
                    self.writer.integer_resize_unsigned(exact, value_bits(lane))?
                } else {
                    self.writer.integer_binary(operation, left, right)?
                }
            }
            Opcode::ShiftLeft | Opcode::ShiftRight => {
                let (lane, lanes) = Self::lanes_of(instruction.type_word)?;
                let (count, count_type) = operand(second)?;
                let width = self.writer.splat_constant(value_type(count_type), u128::from(lane.bits()))?;
                let past_width = self.writer.compare(Predicate::GreaterOrEqualUnsigned, count, width)?;
                self.trap_write(Some(past_width), TrapKind::Shift, &place)?;
                let mut count = self.writer.integer_resize_unsigned(count, lane.bits())?;
                if lanes > 1 && count_type.as_class().is_some() {
                    count = number::splat(self.writer, count, lanes)?;
                }
                // The trap leaves no count past the width, but a constant one still stands in the block after it, and
                // `aarch64`'s FastISel takes a constant count only below the width.
                let count_mask =
                    self.writer.splat_constant(value_type(instruction.type_word), u128::from(lane.bits() - 1))?;
                let count = self.writer.integer_binary(IntegerOperation::And, count, count_mask)?;
                let operation = match (instruction.opcode == Opcode::ShiftLeft, lane.is_signed()) {
                    (true, _) => IntegerOperation::ShiftLeft,
                    (false, true) => IntegerOperation::ShiftRightArithmetic,
                    (false, false) => IntegerOperation::ShiftRightLogical,
                };
                self.writer.integer_binary(operation, operand(first)?.0, count)?
            }
            opcode @ (Opcode::Equal
            | Opcode::NotEqual
            | Opcode::CompareLess
            | Opcode::CompareLessEqual
            | Opcode::CompareGreater
            | Opcode::CompareGreaterEqual) => {
                let (left, left_type) = operand(first)?;
                let right = operand(second)?.0;
                // A `ptr` compares as its address, unsigned.
                let truth = match left_type.lane() {
                    Some(lane) if lane.is_float() => self.writer.float_compare(float_compare(opcode)?, left, right)?,
                    lane => {
                        let signed = lane.is_some_and(Class::is_signed);
                        self.writer.compare(predicate(opcode, signed), left, right)?
                    }
                };
                self.truth_leave(truth, instruction.type_word)?
            }
            Opcode::ReduceAnd => {
                let truth = number::every_lane(self.writer, operand(first)?.0)?;
                self.truth_leave(truth, instruction.type_word)?
            }
            Opcode::ReduceOr => {
                let truth = number::any_lane(self.writer, operand(first)?.0)?;
                self.truth_leave(truth, instruction.type_word)?
            }
            Opcode::FloatAdd | Opcode::FloatSubtract | Opcode::FloatMultiply | Opcode::FloatDivide => {
                let operation = match instruction.opcode {
                    Opcode::FloatAdd => FloatOperation::Add,
                    Opcode::FloatSubtract => FloatOperation::Subtract,
                    Opcode::FloatMultiply => FloatOperation::Multiply,
                    _ => FloatOperation::Divide,
                };
                self.writer.float_binary(operation, operand(first)?.0, operand(second)?.0)?
            }
            Opcode::FloatNegate => self.writer.float_negate(operand(first)?.0)?,
            Opcode::FloatMultiplyAdd => {
                let (lane, _) = Self::lanes_of(instruction.type_word)?;
                let Some([right, addend]) = function.record(instruction) else {
                    return Err(invalid("a multiply-add without its record"));
                };
                let operands = [operand(first)?.0, operand(*right)?.0, operand(*addend)?.0];
                let own = self.multiply_add_function(lane)?;
                number::float_multiply_add_write(self.writer, own, operands, instruction.type_word)?
            }
            opcode @ (Opcode::Convert
            | Opcode::ConvertWrap
            | Opcode::ConvertRound
            | Opcode::ConvertTruncate
            | Opcode::ConvertSaturate) => {
                let (source, source_type) = operand(first)?;
                let types = [source_type, instruction.type_word];
                let traps = &mut self.traps;
                number::conversion_write(self.writer, opcode, source, types, &mut |writer, inexact| {
                    let is_inexact = number::any_lane(writer, inexact)?;
                    traps.trap_write(writer, Some(is_inexact), TrapKind::Overflow, &place)
                })?
            }
            Opcode::Bitcast => {
                let (source, source_type) = operand(first)?;
                let target = value_type(instruction.type_word);
                if value_type(source_type) == target { source } else { self.writer.bit_cast(source, target)? }
            }
            Opcode::AtomicLoad => {
                self.writer.atomic_load(value_type(instruction.type_word), operand(first)?.0, ordering(second)?)?
            }
            Opcode::AtomicStore
            | Opcode::AtomicRmw
            | Opcode::CompareExchange
            | Opcode::CompareExchangeWeak
            | Opcode::Fence => return self.atomic_write(body, instruction),
            Opcode::Yield => {
                let function = self.yield_function()?;
                let site = self.writer.integer_constant(Class::U32.bits(), u128::from(first))?;
                self.writer.call(function, &[body.context, site])?;
                return Ok(None);
            }
            Opcode::TailCall => {
                self.tail_call_write(body, instruction)?;
                return Ok(None);
            }
            Opcode::Asm => instruction.opcode.not_supported(),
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
                let shares_tail = function.shares_tail(Value(first));
                self.place_store(instruction.type_word, operand(second)?.0, operand(first)?.0, shares_tail)?;
                return Ok(None);
            }
            Opcode::Copy => {
                let layout = function.layout(instruction.type_word).ok_or_else(|| invalid("a copy of no layout"))?;
                self.memory_copy(operand(first)?.0, operand(second)?.0, layout.size, layout.align)?;
                return Ok(None);
            }
            Opcode::Check => {
                let (kind, _) = function.trap(instruction).ok_or_else(|| invalid("a check without its kind"))?;
                let holds = operand(first)?.0;
                let zero = self.writer.integer_constant(value_bits(Class::B1), 0)?;
                let failed = self.writer.compare(Predicate::Equal, holds, zero)?;
                self.trap_write(Some(failed), kind, &place)?;
                return Ok(None);
            }
            Opcode::Trap => {
                let (kind, _) = function.trap(instruction).ok_or_else(|| invalid("a trap without its kind"))?;
                self.trap_write(None, kind, &place)?;
                return Ok(None);
            }
            Opcode::Jump | Opcode::Branch | Opcode::Switch => {
                self.edges_write(body, instruction)?;
                return Ok(None);
            }
            Opcode::Load => {
                let address = operand(first)?.0;
                if let Some(layout) = function.layout(instruction.type_word) {
                    let slot = self.writer.stack_slot(layout.size, layout.align)?;
                    self.memory_copy(slot, address, layout.size, layout.align)?;
                    return Ok(Some(slot));
                }
                let loaded = self.place_load(instruction.type_word, address)?;
                let ranges = function.valid_ranges(instruction).ok_or_else(|| invalid("a load without its ranges"))?;
                if !ranges.is_empty() {
                    self.valid_check(instruction.type_word, loaded, &ranges, &place)?;
                }
                loaded
            }
            Opcode::CallC | Opcode::CallCVariadic => return self.call_c_write(body, index, instruction),
            Opcode::Return => {
                let returned = if first == Value::NONE.0 { None } else { Some(operand(first)?) };
                match (returned, body.result_address) {
                    (Some((returned, returned_type)), Some(result_address)) => {
                        // Whole, not by field, since a union's variants overlap.
                        match function.layout(returned_type) {
                            Some(layout) => {
                                self.memory_copy(result_address, returned, layout.size, layout.align)?;
                            }
                            None => self.place_store(returned_type, returned, result_address, false)?,
                        }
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
        if let Some((_, symbol)) = constant.relocation_pairs().next() {
            let address = self.symbol_address(symbol)?;
            return self.writer.address(address);
        }
        if instruction.type_word == Type::class(Class::Pointer) {
            return self.writer.pointer_null();
        }
        let (lane, lanes) = Self::lanes_of(instruction.type_word)?;
        if lanes == 1 {
            let mut bytes = [0u8; 16];
            bytes.iter_mut().zip(constant.bytes()).for_each(|(slot, byte)| *slot = byte);
            return self.writer.splat_constant(value_type(instruction.type_word), u128::from_le_bytes(bytes));
        }
        let bytes: Vec<u8> = constant.bytes().collect();
        let value = |bytes: &[u8]| bytes.iter().rev().fold(0, |value, byte| value << 8 | u128::from(*byte));
        let values: Vec<u128> = bytes.chunks(lane.bytes() as usize).take(lanes as usize).map(value).collect();
        self.writer.lanes_constant(value_type(instruction.type_word), &values)
    }

    /// The C `main` until the `root` item lands: it builds the empty context, calls the root file's `main` with it
    /// and returns 0.
    fn c_main_write(&mut self, entry: &IrFunction) -> Result<(), NativeError> {
        // temporary(empty_context): until P5
        let root = self.nya_function_declare(entry.symbol, &Self::signature(entry))?;
        let main = self.writer.function_declare("main", &[], Some(ValueType::Integer(32)))?;
        self.writer.function_body_begin(main)?;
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

/// An ordered compare of floats, false for a NaN; `not_equal` alone is then true, R-042.
fn float_compare(opcode: Opcode) -> Result<FloatCompare, NativeError> {
    match opcode {
        Opcode::Equal => Ok(FloatCompare::Equal),
        Opcode::NotEqual => Ok(FloatCompare::NotEqual),
        Opcode::CompareLess => Ok(FloatCompare::Less),
        Opcode::CompareLessEqual => Ok(FloatCompare::LessOrEqual),
        Opcode::CompareGreater => Ok(FloatCompare::Greater),
        Opcode::CompareGreaterEqual => Ok(FloatCompare::GreaterOrEqual),
        _ => Err(invalid("a compare of no predicate")),
    }
}

fn ordering(word: u32) -> Result<Ordering, NativeError> {
    match MemoryOrdering::from_word(word) {
        Some(MemoryOrdering::Relaxed) => Ok(Ordering::Relaxed),
        Some(MemoryOrdering::Acquire) => Ok(Ordering::Acquire),
        Some(MemoryOrdering::Release) => Ok(Ordering::Release),
        Some(MemoryOrdering::AcquireRelease) => Ok(Ordering::AcquireRelease),
        Some(MemoryOrdering::Sequential) => Ok(Ordering::Sequential),
        None => Err(invalid("an atomic of no ordering")),
    }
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
        Arc::new(OrderedModule::of_module(module, &TargetOptions::host().triple).expect("the module verifies"))
    }

    /// `codegen.functions` counts every function emitted: C's `main` and the function around each one C calls too.
    #[test]
    fn generated_functions_count_the_ones_emitted_for_c() {
        let mut symbols = Symbols::default();
        let mut functions = Vec::new();
        for name in ["unit.exported", "unit.main", "unit.plain"] {
            let mut builder = FunctionBuilder::new(symbols.add(SymbolKind::Function, name.as_bytes()), &[], Type::VOID);
            if name == "unit.exported" {
                builder.c_symbol_set(symbols.add(SymbolKind::CFunction, b"exported"));
            }
            builder.return_value(None);
            functions.push(builder.finish());
        }
        let options = CodegenOptions::host();
        let module = Arc::new(Module { name: "unit".to_owned(), symbols, functions, entry: Some(1) });
        let module = OrderedModule::of_module(module, &options.target.triple).expect("the module verifies");
        let parts = module_parts(Arc::new(module), 0);
        let generated =
            part_generate(&parts[0], &PartSharing::default(), &options, None, false).expect("the part generates");
        assert_eq!(generated.object.function_count, 3);
        assert_eq!(generated.functions, 5);
    }

    #[test]
    fn small_module_is_one_part_under_its_name() {
        let parts = module_parts(module_with(3), 0);
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].name, "unit");
        assert_eq!(parts[0].functions(), [0, 1, 2]);
    }

    #[test]
    fn large_module_splits_in_symbol_order() {
        let parts = module_parts(module_with(MODULE_FUNCTIONS_MAX * 2 + 1), 0);
        let names: Vec<&str> = parts.iter().map(|part| part.name.as_str()).collect();
        assert_eq!(names, ["unit.0", "unit.1", "unit.2"]);
        assert!(parts.iter().all(|part| part.functions().len() <= MODULE_FUNCTIONS_MAX));
        assert_eq!(parts[2].functions(), [(MODULE_FUNCTIONS_MAX * 2) as u32]);
    }

    #[test]
    fn part_names_sort_in_part_order_past_ten_parts() {
        let parts = module_parts(module_with(MODULE_FUNCTIONS_MAX * 11 + 1), 0);
        let names: Vec<&str> = parts.iter().map(|part| part.name.as_str()).collect();
        assert_eq!(names.len(), 12);
        assert_eq!((names[0], names[2], names[11]), ("unit.00", "unit.02", "unit.11"));
        assert!(names.is_sorted(), "{names:?}");
    }

    #[test]
    fn a_function_on_one_side_of_the_passes_alone_has_no_other() {
        let text = |symbol: &str| Definition { symbol: symbol.to_owned(), text: format!("{symbol} body") };
        let paired = definitions_pair(vec![text("kept"), text("removed")], vec![text("made"), text("kept")]);
        let sides: Vec<(&str, bool, bool)> = paired
            .iter()
            .map(|function| (function.symbol.as_str(), function.before.is_some(), function.after.is_some()))
            .collect();
        assert_eq!(sides, [("kept", true, true), ("removed", true, false), ("made", false, true)]);
    }
}
