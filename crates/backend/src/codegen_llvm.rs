//! Generates LLVM objects from nya IR, R-069, over the facade of `crates/nya_native`.
//!
//! In: the IR modules of a program, one per source file. Out: one object per LLVM module, in the order of the input,
//! byte-identical at any thread count. The steps of `modules_generate`, of which 1, 3, 5 and 7 run on many threads:
//!
//! 1. `modules_verify` verifies each module, sorts its functions by symbol and describes its C signatures.
//! 2. `modules_classify` asks clang once how C passes the values of all of them, R-303.
//! 3. `modules_order` gathers the prototype of each C function a module names.
//! 4. `modules_split` splits a module of over `MODULE_FUNCTIONS_MAX` functions into parts, one LLVM module each.
//! 5. `parts_share` decides which functions each part copies and which of its own it hides, `sharing.rs`.
//! 6. `jobs_list` lists every part as a job, and the default trap handler as one more, `trap_report.rs`.
//! 7. `jobs_generate` turns each job into an object. `part_write` writes a part's LLVM module:
//!    1. `functions_declare` declares the part's functions and the ones it copies, so that each can call any other.
//!    2. `function_write` writes each function. `function_blocks_create` creates its blocks and the values of their
//!       arguments, then `instruction_write` writes one instruction after the other, each opcode by the function named
//!       for it. `c_wrapper_write` writes the C function around one that C calls, `c_call.rs`.
//!    3. `multiply_adds_define` and `c_main_write` add the functions no nya source holds.
//!    4. `Traps::records_write` writes what the trap handler reads, `trap_report.rs`.
//!
//!    LLVM then optimizes the module and emits the object, `nya_native::object_emit`.
//! 8. `generated_count` records what the stage generated.
//!
//! The rules the LLVM IR keeps stand at the functions that keep them: the calling convention at `convention_signature`,
//! traps at `trap_write`, FastISel's needs, R-294, at `value_bits`, `CONVENTION_BITS_MIN`, `computes_at_32_bits`,
//! `memory_copy` and `switch_search_write`, and the bytes of vectors at `value_store`. No `nsw`, `nuw`, `exact`,
//! `inbounds`, `noundef` or `noalias` is emitted anywhere, R-348, and every call is `notail` but a `tail_call`, R-390.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

mod c_call;
mod number;
mod sharing;
mod wasm;

use frontend::layout::FRAME_BYTES_MAX;
use harness::crash::PanicRecord;
use harness::jobs::{Executor, map};
use harness::log::Level;
use harness::meter::{Owner, owner_enter};
pub use nya_native::Optimization;
pub use nya_native::target::Target;
use nya_native::target::{self, Architecture};
use nya_native::{
    Address, ArgumentId, AtomicUpdate, BlockId, CParameter, CPrototype, Definition, EmitOptions, Fallbacks,
    FloatCompare, FloatOperation, FunctionId, GlobalId, IntegerOperation, Lane, ModuleWriter, NativeError, Ordering,
    OverflowOperation, Predicate, TargetOptions, ValueId, ValueType,
};
pub use sharing::SharingWalk;
use sharing::{PartSharing, SharingRule, SymbolLinkage, parts_share};

use crate::c_import::{CSignatureTable, ModuleSignatures, c_abi_error};
use crate::ir::frame::{Frame, FrameScratch, FrameSlot, Held};
use crate::ir::opcode::{AtomicOperation, MemoryOrdering, Opcode, TrapKind};
use crate::ir::{
    Class, Constant, ConstantDefinition, Data, DataRelocation, Edge, Field, Instruction, IrFunction, Layout, Module,
    SymbolIndex, SymbolKind, Type, Value, VerifyError, YIELD_SYMBOL, module_verify,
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
/// The word of each thread that points to its context once one runs on it, R-315: a function that C calls reads it, and
/// every other one gets the pointer from its caller.
const CONTEXT_SYMBOL: &str = "__nya_context";

/// The rows of the target table a build generates code for, in its order.
pub const TARGETS: &[Target] = &targets_built::<{ targets_built_count() }>();

const fn is_built(target: &Target) -> bool {
    target.built_from.is_none()
}

const fn targets_built_count() -> usize {
    let (mut count, mut row) = (0, 0);
    while row < target::TARGETS.len() {
        count += is_built(&target::TARGETS[row]) as usize;
        row += 1;
    }
    count
}

const fn targets_built<const COUNT: usize>() -> [Target; COUNT] {
    let mut built = [target::TARGETS[0]; COUNT];
    let (mut count, mut row) = (0, 0);
    while row < target::TARGETS.len() {
        if is_built(&target::TARGETS[row]) {
            built[count] = target::TARGETS[row];
            count += 1;
        }
        row += 1;
    }
    built
}

/// What every module of one build is generated with. `links_internal` makes a function that no other module of a whole
/// program names its module's own; without it every function is external but the small ones that other modules copy.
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
    pub links_internal: bool,
    /// The most instructions a function outside `std` has that every module naming it takes a copy of; `None` copies
    /// those of `std` alone.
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
            links_internal: false,
            copied_instructions_max: None,
        }
    }

    /// The host's target at `-O1`, the `dev` mode's options, R-069: a module per file, which copies functions of `std`
    /// alone. What no other file names is its own, or LLVM would compile each function it inlines once more for nobody.
    pub fn dev() -> Self {
        Self { optimization: Optimization::Less, links_internal: true, ..Self::host() }
    }

    /// The host's target at `-O2`, the `release` mode's options, R-069; `text` is then the optimized module's
    /// LLVM IR.
    pub fn release() -> Self {
        Self {
            optimization: Optimization::Default,
            links_internal: true,
            copied_instructions_max: Some(COPIED_INSTRUCTIONS_MAX),
            ..Self::host()
        }
    }

    /// P4 brings it. The host's target for a debug or dev build run through ORC under `nya run` and `nya watch`: every
    /// call goes through `__nya_call_table` at the slot `slots` gives its callee's stable symbol, never to an address,
    /// R-019.
    pub fn orc(_slots: Arc<CallSlots>) -> Self {
        harness::not_supported("P4")
    }
}

/// P4 brings it. The call table's slots by stable symbol, R-025, the map `out/cache/symbols.index` holds: append-only,
/// so a symbol keeps its slot across recompiles and a reloaded image calls through the same slots, R-019.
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

/// Generates every module and returns their objects in the order of `modules` and, within a split module, of its parts;
/// the module's header lists the steps. A module that nya's verifier or clang rejects is one error in place of its
/// parts. Where one of them can trap, the default handler's object is one more, the last, the same whatever the modules
/// are, so an edit of one generates no other again.
pub fn modules_generate(
    executor: &dyn Executor,
    modules: Vec<Arc<Module>>,
    options: &CodegenOptions,
) -> Vec<Result<Object, CodegenError>> {
    let _owner = owner_enter(Owner::Codegen);
    let names: Vec<String> = modules.iter().map(|module| module.name.clone()).collect();
    let verified = modules_verify(executor, modules, &names);
    let classified = modules_classify(verified, &options.target.triple);
    let ordered = modules_order(executor, classified, &names);
    let split = modules_split(ordered);
    let accepted: Vec<Arc<ModulePart>> = split.parts.iter().flatten().cloned().collect();
    let can_trap = split.modules.iter().any(|module| module.can_trap);
    let sharings = match parts_share(executor, split.modules, &accepted, SharingRule::from_options(options)) {
        Ok(sharings) => sharings,
        Err(record) => return vec![Err(CodegenError::crashed("the program", record))],
    };
    let jobs = jobs_list(split.parts, sharings, can_trap && trap_report(options).is_some());
    nya_native::arena_prepared_enable();
    let generated = jobs_generate(executor, jobs, options);
    generated_count(&generated);
    arena_record();
    generated.into_iter().map(|generated| generated.map(|generated| generated.object)).collect()
}

/// Generates one module whole, on the calling thread, as one part, which holds the default handler if it can trap: its
/// object links alone.
pub fn module_generate(module: &Arc<Module>, options: &CodegenOptions) -> Result<Object, CodegenError> {
    let _owner = owner_enter(Owner::Codegen);
    let ordered = Arc::new(OrderedModule::of_module(module.clone(), &options.target.triple)?);
    let end = ordered.order.len() as u32;
    let part = ModulePart { module: ordered, module_index: 0, name: module.name.clone(), start: 0, end };
    let is_output = true;
    nya_native::arena_prepared_enable();
    let generated = [part_generate(&part, &PartSharing::default(), options, trap_report(options).as_ref(), is_output)];
    generated_count(&generated);
    arena_record();
    let [generated] = generated;
    generated.map(|generated| generated.object)
}

/// Puts what LLVM's arena counted since the last build into the trace, as counters, `arena.*`, and a warning where a part
/// found no slice, spilled, freed or grew a block of a part that was over, or where the arena was refused: R-378's counters
/// of the arena are events in the trace, as the other stages', and not only the line `NYA_LLVM_ARENA=stats` prints. All
/// 0 in a binary without the arena. The log is `debug`, and `warn` where one of those happened.
fn arena_record() {
    let nya_native::ArenaCounts {
        parts,
        slices,
        no_slice,
        spilled_calls,
        spilled_bytes,
        foreign_frees,
        foreign_reallocs,
        peak_pages,
        images,
        image_bytes,
        guards,
        once_calls,
        thread_exits,
        refused,
    } = nya_native::arena_counters_take();
    harness::counter!("arena.parts", parts);
    harness::counter!("arena.slices", slices);
    harness::counter!("arena.no_slice", no_slice);
    harness::counter!("arena.spilled_calls", spilled_calls);
    harness::counter!("arena.spilled_bytes", spilled_bytes);
    harness::counter!("arena.foreign_frees", foreign_frees);
    harness::counter!("arena.foreign_reallocs", foreign_reallocs);
    harness::counter!("arena.peak_pages", peak_pages);
    harness::counter!("arena.images", images);
    harness::counter!("arena.image_bytes", image_bytes);
    harness::counter!("arena.guards", guards);
    harness::counter!("arena.once_calls", once_calls);
    harness::counter!("arena.thread_exits", thread_exits);
    harness::counter!("arena.refused", refused);
    let wrong = no_slice + spilled_calls + foreign_frees + foreign_reallocs + refused;
    let level = if wrong > 0 { Level::Warn } else { Level::Debug };
    harness::log!(level, "codegen.arena", no_slice + refused, wrong);
}

// ------------------------------------------------------------------------------------------- a module and its order

/// Verifies each module and reads out of it what it alone holds, one job per module.
fn modules_verify(
    executor: &dyn Executor,
    modules: Vec<Arc<Module>>,
    names: &[String],
) -> Vec<Result<VerifiedModule, CodegenError>> {
    module_outcomes(map(executor, modules, Arc::new(VerifiedModule::new)), names)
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

/// A verified module with what one job reads out of it alone, before clang classifies the build's C signatures.
struct VerifiedModule {
    module: Arc<Module>,
    order: Vec<u32>,
    import_signatures: ImportSignatures<LlvmSignature>,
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

/// The LLVM signature a file module gives a function: its first call's in symbol order, or its definition's for a C
/// function the module defines, and whether every call agrees.
struct ImportSignature<Signature> {
    signature: Signature,
    agreed: bool,
}

/// The import signatures of one kind of function by its symbol's bytes.
type ImportSignatures<Signature> = BTreeMap<Box<[u8]>, ImportSignature<Signature>>;

/// The signature of each nya function that `module` names by address, as the calls of its functions, taken in `order`,
/// give it. An address says nothing of a function's type, and no call of the module may either.
fn import_signatures(module: &Module, order: &[u32]) -> ImportSignatures<LlvmSignature> {
    let addressed = functions_addressed(module);
    let mut signatures = BTreeMap::new();
    if addressed.is_empty() {
        return signatures;
    }
    let mut signature = LlvmSignature::default();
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
            signature.fill(instruction.type_word, types);
            import_signature_record(&mut signatures, name, &signature, PartialEq::eq);
        }
    }
    signatures
}

fn import_signature_record<Signature, IsSame>(
    signatures: &mut ImportSignatures<Signature>,
    name: &[u8],
    signature: &Signature,
    is_same: IsSame,
) where
    Signature: Clone,
    IsSame: Fn(&Signature, &Signature) -> bool,
{
    if let Some(first) = signatures.get_mut(name) {
        first.agreed &= is_same(&first.signature, signature);
        return;
    }
    signatures.insert(name.into(), ImportSignature { signature: signature.clone(), agreed: true });
}

/// The names of the nya functions a module's constants and their data hold the address of.
fn functions_addressed(module: &Module) -> BTreeSet<&[u8]> {
    let symbols = &module.symbols;
    let name_add = |names: &mut BTreeSet<_>, named| {
        let named = symbols.get(named).filter(|named| named.kind == SymbolKind::Function);
        names.extend(named.map(|named| symbols.symbol_bytes(named)));
    };
    let mut names = BTreeSet::new();
    let mut blocks_met = BTreeSet::new();
    for function in &module.functions {
        let constants = function.instructions.iter().filter(|instruction| instruction.opcode == Opcode::Const);
        for constant in constants.filter_map(|instruction| function.constant(instruction.operands[0])) {
            for (_, symbol) in constant.relocation_pairs() {
                symbols.names_through_data(symbol, &mut blocks_met, |named| name_add(&mut names, named));
            }
        }
    }
    for constant in &symbols.constants {
        symbols.names_through_data(constant.data, &mut blocks_met, |named| name_add(&mut names, named));
    }
    names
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

/// Gathers each module's C prototypes, one job per module.
fn modules_order(
    executor: &dyn Executor,
    modules: Vec<Result<ClassifiedModule, CodegenError>>,
    names: &[String],
) -> Vec<Result<OrderedModule, CodegenError>> {
    let module_order = |module: Result<ClassifiedModule, CodegenError>| module.map(OrderedModule::new);
    module_outcomes(map(executor, modules, Arc::new(module_order)), names)
}

/// A verified module and its functions in symbol order, built once and shared by its parts: the order splits it and,
/// searched by symbol bytes, finds each callee's definition. The import signatures are the whole module's, so what a
/// part declares never depends on where the split falls.
struct OrderedModule {
    module: Arc<Module>,
    /// Indices into the module's functions, sorted by their symbols' bytes, which the verifier made unique.
    order: Vec<u32>,
    import_signatures: ImportSignatures<LlvmSignature>,
    /// Likewise of each C function, one that C calls by its definition's, as a row of `c_signatures`.
    c_prototype_rows: ImportSignatures<u32>,
    c_signatures: CSignatureTable,
    /// Whether an instruction of the module can trap, so its output needs the default handler.
    can_trap: bool,
}

impl OrderedModule {
    fn new(classified: ClassifiedModule) -> Self {
        let ClassifiedModule { verified, c_signatures } = classified;
        let VerifiedModule { module, order, import_signatures, .. } = verified;
        let c_prototype_rows = c_import_prototype_rows(&module, &order, &c_signatures);
        let mut functions = module.functions.iter();
        let can_trap =
            functions.any(|function| function.instructions.iter().any(|item| instruction_can_trap(function, item)));
        Self { module, order, import_signatures, c_prototype_rows, c_signatures, can_trap }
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

/// The row in `c_signatures` of the prototype of each C function a module names, by the first of its calls, or its
/// definition's where C calls a function of the module by that name.
fn c_import_prototype_rows(module: &Module, order: &[u32], c_signatures: &CSignatureTable) -> ImportSignatures<u32> {
    let mut rows = BTreeMap::new();
    let have_same_type = |left: &u32, right: &u32| {
        let prototypes = c_signatures.prototype(*left).zip(c_signatures.prototype(*right));
        left == right || prototypes.is_some_and(|(left, right)| has_same_type(left, right))
    };
    let calling = if c_signatures.is_without_calls() { &[] } else { order };
    for function_index in calling {
        let Some(function) = module.functions.get(*function_index as usize) else { continue };
        for (index, signature) in c_signatures.calls_of(*function_index) {
            let call = function.instructions.get(index as usize);
            let Some(name) = call.and_then(|call| c_callee_name(module, function, call)) else { continue };
            import_signature_record(&mut rows, name, &signature.prototype_row, have_same_type);
        }
    }
    for (index, function) in (0..).zip(&module.functions) {
        let Some(symbol) = function.c_symbol.and_then(|symbol| module.symbols.get(symbol)) else { continue };
        let Some(signature) = c_signatures.wrapper(index) else { continue };
        let name = module.symbols.symbol_bytes(symbol);
        let called = rows.get(name);
        let agreed =
            called.is_none_or(|called| called.agreed && have_same_type(&called.signature, &signature.prototype_row));
        rows.insert(name.into(), ImportSignature { signature: signature.prototype_row, agreed });
    }
    rows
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

/// Whether code generation writes a trap for `instruction`.
fn instruction_can_trap(function: &IrFunction, instruction: &Instruction) -> bool {
    if !matches!(instruction.opcode, Opcode::Convert | Opcode::ConvertRound | Opcode::ConvertTruncate) {
        return instruction.has_site();
    }
    let source = function.value_type(Value(instruction.operands[0])).and_then(Type::lane);
    let classes = source.zip(instruction.type_word.lane());
    classes.is_none_or(|(source, target)| number::conversion_traps(instruction.opcode, source, target))
}

// -------------------------------------------------------------------------------------------------- parts and jobs

/// The modules that were ordered and the parts of every module, a rejected module's error in place of its parts.
struct SplitModules {
    modules: Vec<Arc<OrderedModule>>,
    parts: Vec<Result<Arc<ModulePart>, CodegenError>>,
}

fn modules_split(ordered: Vec<Result<OrderedModule, CodegenError>>) -> SplitModules {
    let mut split = SplitModules { modules: Vec::new(), parts: Vec::new() };
    for module in ordered {
        match module {
            Ok(module) => {
                let module = Arc::new(module);
                let parts = module_split(module.clone(), split.modules.len() as u32);
                split.parts.extend(parts.into_iter().map(Ok));
                split.modules.push(module);
            }
            Err(error) => split.parts.push(Err(error)),
        }
    }
    split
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

    /// The constants the part defines: the first part of a module has all of the module's.
    fn constants(&self) -> &[ConstantDefinition] {
        if self.start == 0 { &self.module.module.symbols.constants } else { &[] }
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

/// Splits a module into parts of at most `MODULE_FUNCTIONS_MAX` functions in symbol order; a module that fits is one
/// part under its own name, a split one's parts are named `<name>.<part>`, a name no module has, since a module's
/// name holds no `.`. The part index is zero-padded to the digits of the last one, so the names sort in part order,
/// the order the linker takes the objects in.
fn module_split(module: Arc<OrderedModule>, module_index: u32) -> Vec<Arc<ModulePart>> {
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

/// The jobs of the parts in their order, with a rejected module's error in its place, then that of the trap report.
fn jobs_list(
    parts: Vec<Result<Arc<ModulePart>, CodegenError>>,
    sharings: Vec<PartSharing>,
    has_trap_report: bool,
) -> Vec<Result<Job, CodegenError>> {
    let mut sharings = sharings.into_iter();
    let mut jobs = Vec::with_capacity(parts.len() + 1);
    for part in parts {
        jobs.push(part.map(|part| Job::Part(part, sharings.next().unwrap_or_default())));
    }
    if has_trap_report {
        jobs.push(Ok(Job::TrapReport));
    }
    jobs
}

/// Generates the object of each job; a rejected module's error passes through in its place.
fn jobs_generate(
    executor: &dyn Executor,
    jobs: Vec<Result<Job, CodegenError>>,
    options: &CodegenOptions,
) -> Vec<Result<Generated, CodegenError>> {
    let name = |job: &Result<Job, CodegenError>| job.as_ref().map_or(String::new(), |job| job.name().to_owned());
    let names: Vec<String> = jobs.iter().map(name).collect();
    let options = options.clone();
    let report = trap_report(&options);
    let work = move |job: Result<Job, CodegenError>| match job? {
        Job::Part(part, sharing) => part_generate(&part, &sharing, &options, report.as_ref(), false),
        Job::TrapReport => trap_report_generate(&options, report.as_ref()),
    };
    module_outcomes(map(executor, jobs, Arc::new(work)), &names)
}

/// One generated part: its object and what the stage counts of it.
struct Generated {
    object: Object,
    functions: u32,
    /// Those of `functions` that another module defines.
    copies: u32,
    fallbacks: Fallbacks,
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
    let handler = report.filter(|_| is_output && part.module.can_trap);
    let c_functions =
        u32::from(part.entry().is_some()) + part.wrapper_count() + handler.map_or(0, |_| HANDLER_FUNCTIONS);
    let scratch = PartScratch::take();
    let mut generated = object_generate(&part.name, part.functions().len() as u32, c_functions, options, |writer| {
        PartWriter::new(part, sharing, report, writer, options, scratch)?.part_write()?;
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

/// What the stage counts of the parts that generated, COMPILER_SPEC, Backends, linking and targets. The functions are
/// every one emitted, C's `main`, the wrappers C calls nya through, the trap handler and the copies of functions that
/// another module defines included, since their argument lowering falls back as any other's does; `copies` counts those
/// copies alone.
#[derive(Default)]
struct Counts {
    functions: u64,
    copies: u64,
    bytes: u64,
    fallbacks: u64,
    fallbacks_apart: u64,
}

impl Counts {
    fn part_add(&mut self, part: &Generated) {
        self.functions += u64::from(part.functions);
        self.copies += u64::from(part.copies);
        self.bytes += part.object.bytes.len() as u64;
        self.fallbacks += u64::from(part.fallbacks.counted);
        self.fallbacks_apart += u64::from(part.fallbacks.apart);
    }

    fn record(&self) {
        harness::counter!("codegen.functions", self.functions);
        harness::counter!("codegen.copies", self.copies);
        harness::counter!("codegen.bytes", self.bytes);
        harness::counter!("codegen.fastisel_fallbacks", self.fallbacks);
        harness::counter!("codegen.fastisel_fallbacks_apart", self.fallbacks_apart);
    }
}

/// Records the stage's counters once over every part that generated, zero included.
fn generated_count(generated: &[Result<Generated, CodegenError>]) {
    let mut counts = Counts::default();
    for part in generated.iter().flatten() {
        counts.part_add(part);
    }
    counts.record();
}

// ------------------------------------------------------------------------------------------- a part's LLVM module

/// Writes one part's functions into its LLVM module. What it gathers for a constant, a signature, a call or a C value it
/// gathers in lists every later one reuses, and `values_reused` is what the function written last left for the next.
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
    functions: BTreeMap<&'part [u8], DeclaredFunction>,
    /// Each string literal's global by its bytes, so equal literals share one copy.
    texts: BTreeMap<&'part [u8], GlobalId>,
    /// Each block of data's global by its hash, since a copied function's module has indices of its own.
    data: BTreeMap<[u8; 16], GlobalId>,
    constants_by_symbol: BTreeMap<&'part [u8], GlobalId>,
    /// The module's own fused multiply-add of `f32` and of `f64`, where the target has none.
    multiply_adds: BTreeMap<Class, FunctionId>,
    traps: Traps<'part>,
    /// The relocations of the constants being written: one starts where the last ends, since an address may be that of a
    /// block of data, which is written meanwhile.
    relocations: Vec<(u32, Address)>,
    constant_bytes: Vec<u8>,
    constant_lanes: Vec<u128>,
    signature: LlvmSignature,
    passed: Vec<ValueId>,
    c_values: Vec<ValueId>,
    values_reused: FunctionValues,
    scratch: PartScratch,
}

/// A nya function the LLVM module declares. It is untyped where it was declared for its address, with no call to tell its
/// type: a module can hold the address of a function that only a function it copies calls.
#[derive(Clone, Copy)]
struct DeclaredFunction {
    function: FunctionId,
    is_untyped: bool,
}

/// A call of a nya function by its symbol.
struct DirectCall<'call> {
    callee: SymbolIndex,
    result: Type,
    arguments: &'call [u32],
}

/// What a thread keeps from one part to the next, so that the allocator is called when a part needs more than any
/// before it, never once for each part. `frame_slots` holds the address of each stack slot of the function being
/// written, made at its first use, and `frame` the buffers its frame is found in. It is taken before LLVM's arena
/// opens: the first take on a thread registers the destructors of the thread's scratch, which
/// `ArenaCounts::thread_exits` counts inside a part.
struct PartScratch {
    frame_slots: Vec<Option<ValueId>>,
    frame: FrameScratch,
}

thread_local! {
    static FRAME_SLOTS: std::cell::Cell<Vec<Option<ValueId>>> = const { std::cell::Cell::new(Vec::new()) };
}

impl PartScratch {
    fn take() -> Self {
        Self { frame_slots: FRAME_SLOTS.take(), frame: FrameScratch::take() }
    }
}

impl Drop for PartScratch {
    fn drop(&mut self) {
        FRAME_SLOTS.set(std::mem::take(&mut self.frame_slots));
        std::mem::take(&mut self.frame).give_back();
    }
}

impl<'part, 'writer, 'context> PartWriter<'part, 'writer, 'context> {
    fn new(
        part: &'part ModulePart,
        sharing: &'part PartSharing,
        report: Option<&'part TrapReport>,
        writer: &'writer mut ModuleWriter<'context>,
        options: &'part CodegenOptions,
        scratch: PartScratch,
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
            texts: BTreeMap::new(),
            data: BTreeMap::new(),
            constants_by_symbol: BTreeMap::new(),
            multiply_adds: BTreeMap::new(),
            traps: Traps::new(options.target.architecture()?, report),
            relocations: Vec::new(),
            constant_bytes: Vec::new(),
            constant_lanes: Vec::new(),
            signature: LlvmSignature::default(),
            passed: Vec::new(),
            c_values: Vec::new(),
            values_reused: FunctionValues::default(),
            scratch,
        })
    }

    /// Writes the part's module: its constants, its functions and the ones it copies, then those no nya source holds.
    fn part_write(mut self) -> Result<(), NativeError> {
        self.functions_declare()?;
        self.constants_define()?;
        self.functions_write()?;
        self.multiply_adds_define()?;
        if let Some(entry) = self.part.entry() {
            self.c_main_write(self.function_by_index(entry)?)?;
        }
        self.trap_records_write()
    }

    /// Declares the part's functions, each with its linkage, and the ones it copies before any is written, so that each
    /// can call any other.
    fn functions_declare(&mut self) -> Result<(), NativeError> {
        for (position, index) in self.part.functions().iter().enumerate() {
            let function = self.function_by_index(*index)?;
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
        })
    }

    /// Defines the part's constants, which name each other in any order.
    fn constants_define(&mut self) -> Result<(), NativeError> {
        for constant in self.part.constants() {
            let name = self.symbol_name(constant.name)?;
            let data = self.data_block(constant.data)?;
            let declared = self.constant_named(name)?;
            self.data_targets_write(data)?;
            let made = self.data_global_make(data)?;
            self.writer.constant_define(declared, made, name)?;
        }
        Ok(())
    }

    /// The constant of a name, declared at its first use.
    fn constant_named(&mut self, name: &'part [u8]) -> Result<GlobalId, NativeError> {
        if let Some(&declared) = self.constants_by_symbol.get(name) {
            return Ok(declared);
        }
        let declared = self.writer.constant_declare(name);
        self.constants_by_symbol.insert(name, declared);
        Ok(declared)
    }

    fn functions_write(&mut self) -> Result<(), NativeError> {
        for index in self.part.functions() {
            let function = self.function_by_index(*index)?;
            self.function_write(*index, function)?;
            self.c_wrapper_write(*index, function)?;
        }
        self.copies_each(Self::function_write)
    }

    fn trap_records_write(mut self) -> Result<(), NativeError> {
        let can_trap = self.ordered.can_trap || self.sharing.copies.iter().any(|copy| copy.module.can_trap);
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
            write(self, copy.function, self.function_by_index(copy.function)?)?;
        }
        self.module = &self.part.module.module;
        self.ordered = &self.part.module;
        Ok(())
    }

    fn function_by_index(&self, index: u32) -> Result<&'part IrFunction, NativeError> {
        self.module.functions.get(index as usize).ok_or_else(|| invalid("a function index out of range"))
    }

    /// Declares a function that this module defines, by its LLVM parameters: the context pointer first, R-315, the
    /// result address of an aggregate result after it, and a closure's environment last, R-053.
    fn definition_declare(&mut self, function: &IrFunction) -> Result<FunctionId, NativeError> {
        let mut signature = std::mem::take(&mut self.signature);
        let environment_count = usize::from(function.takes_environment);
        let passed = function.parameters().iter().skip(environment_count);
        signature.fill(function.result, passed.map(|parameter| Type(*parameter)));
        let has_parameter = function.takes_environment && self.has_environment_register();
        if has_parameter {
            signature.parameters.push(ValueType::Pointer);
        }
        let declared = self.nya_function_declare(function.symbol, &signature)?;
        self.signature = signature;
        if has_parameter {
            self.writer.function_takes_environment(declared)?;
        }
        Ok(declared)
    }

    /// The function `functions_declare` declared for a definition the module writes.
    fn definition_declared(&self, function: &IrFunction) -> Result<FunctionId, NativeError> {
        let declared = self.function_declared(function.symbol)?;
        let declared = declared.ok_or_else(|| invalid("a function written before it is declared"))?;
        Ok(declared.function)
    }

    fn function_declared(&self, symbol: SymbolIndex) -> Result<Option<DeclaredFunction>, NativeError> {
        Ok(self.functions.get(self.symbol_name(symbol)?).copied())
    }

    fn symbol_name(&self, symbol: SymbolIndex) -> Result<&'part [u8], NativeError> {
        let entry = self.module.symbols.get(symbol).ok_or_else(|| invalid("a symbol out of range"))?;
        Ok(self.module.symbols.symbol_bytes(entry))
    }

    /// Whether a call through a function value passes the environment beside its arguments, where a function that reads
    /// none ignores it, R-053. An indirect call on `wasm64` matches its callee's type, so there it stands in
    /// `ENVIRONMENT_SYMBOL`, a word of the thread.
    fn has_environment_register(&self) -> bool {
        self.architecture != Architecture::Wasm64
    }

    fn nya_function_declare(
        &mut self,
        symbol: SymbolIndex,
        signature: &LlvmSignature,
    ) -> Result<FunctionId, NativeError> {
        let name = self.symbol_name(symbol)?;
        if let Some(declared) = self.functions.get(name) {
            return Ok(declared.function);
        }
        let text = std::str::from_utf8(name).map_err(|_| invalid("a function symbol that is not UTF-8"))?;
        let function = self.writer.function_declare(text, &signature.parameters, signature.result)?;
        if name == YIELD_SYMBOL.as_bytes() {
            self.writer.function_opaque(function)?;
        }
        self.functions.insert(name, DeclaredFunction { function, is_untyped: false });
        Ok(function)
    }

    /// Writes one nya function, block by block, keeping each instruction's value for those that read it. `index` is its
    /// place in its module.
    fn function_write(&mut self, index: u32, source: &'part IrFunction) -> Result<(), NativeError> {
        let mut function = self.function_blocks_create(index, source)?;
        for (block_index, block) in source.blocks.iter().enumerate() {
            if block_index > 0 {
                self.writer.block_begin(function.values.blocks[block_index])?;
            }
            for index in block.instructions_start..block.instructions_start + block.instruction_count {
                let instruction = &source.instructions[index as usize];
                let Some(value) = self.instruction_write(&function, index, instruction)? else {
                    function.values.instructions.push(None);
                    continue;
                };
                let value_type = source.value_type(Value(index));
                let value_type = value_type.ok_or_else(|| invalid("an instruction value without an IR type"))?;
                function.values.instructions.push(Some(Operand { value, value_type }));
            }
        }
        self.values_reused = function.values;
        self.scratch.frame.frame_return(function.frame);
        Ok(())
    }

    /// Creates the function's blocks and the values of their arguments; the entry block's are its parameters, a
    /// closure's environment before them. A block argument is a phi of its LLVM block.
    fn function_blocks_create(
        &mut self,
        index: u32,
        source: &'part IrFunction,
    ) -> Result<LlvmFunction<'part>, NativeError> {
        let declared = self.definition_declared(source)?;
        self.writer.function_body_begin(declared)?;
        let environment = if source.takes_environment { Some(self.environment_read(source)?) } else { None };
        let hidden_count = hidden_parameter_count(source.result);
        let context_pointer = self.writer.parameter(0)?;
        let result_address = if is_returned_by_address(source.result) { Some(self.writer.parameter(1)?) } else { None };
        let mut values = std::mem::take(&mut self.values_reused);
        values.restart(source);
        values.arguments.extend(environment.map(|value| BlockArgument { value, slot: None }));
        let passed = source.parameters().iter().skip(values.arguments.len());
        for (position, parameter_type) in (hidden_count..).zip(passed) {
            let parameter = self.writer.parameter(position)?;
            let value = self.value_narrow_from_convention(parameter, Type(*parameter_type))?;
            values.arguments.push(BlockArgument { value, slot: None });
        }
        for block in source.blocks.iter().skip(1) {
            let llvm_block = self.writer.block_create()?;
            values.blocks.push(llvm_block);
            values.argument_starts.push(values.arguments.len() as u32);
            for word in block.arguments_start..block.arguments_start + block.argument_count {
                let argument_type = Type(source.extra[word as usize]);
                let (slot, value) = self.writer.block_argument(llvm_block, value_type(argument_type))?;
                values.arguments.push(BlockArgument { value, slot: Some(slot) });
            }
        }
        let passed_without_copy = source.aggregates_passed_without_copy();
        let frame = self.frame_of(source, &passed_without_copy);
        self.scratch.frame_slots.clear();
        self.scratch.frame_slots.resize(frame.slot_count(), None);
        let path = self.source_path(source);
        Ok(LlvmFunction {
            index,
            source,
            source_path: path,
            context_pointer,
            result_address,
            values,
            passed_without_copy,
            frame,
        })
    }

    /// The path of the file the function's source is in, empty where it names none.
    fn source_path(&self, source: &IrFunction) -> &'part [u8] {
        let symbols = &self.module.symbols;
        source.path.and_then(|path| symbols.get(path)).map_or(&[][..], |entry| symbols.symbol_bytes(entry))
    }

    /// The environment of the closure `function`, whose body was just begun. It is read before every other instruction,
    /// since the next call through a function value writes the word of `wasm64` again.
    fn environment_read(&mut self, function: &IrFunction) -> Result<ValueId, NativeError> {
        if self.has_environment_register() {
            let passed_count = function.parameters().len() as u32 - 1;
            return self.writer.parameter(hidden_parameter_count(function.result) + passed_count);
        }
        let word = self.writer.thread_pointer(ENVIRONMENT_SYMBOL);
        self.writer.load(ValueType::Pointer, word, self.architecture.pointer_bytes())
    }

    /// Writes one instruction and returns the value it gives, `None` for a row that gives none.
    fn instruction_write(
        &mut self,
        function: &LlvmFunction<'part>,
        index: u32,
        instruction: &Instruction,
    ) -> Result<Option<ValueId>, NativeError> {
        let trap_place = &function.trap_place(index, instruction);
        match instruction.opcode {
            Opcode::Const => self.constant_write(function, instruction).map(Some),
            Opcode::Add => {
                let operands = function.integer_operands(instruction)?;
                self.trapping_arithmetic_write(ExactArithmetic::Add, &operands, trap_place).map(Some)
            }
            Opcode::Subtract => {
                let operands = function.integer_operands(instruction)?;
                self.trapping_arithmetic_write(ExactArithmetic::Subtract, &operands, trap_place).map(Some)
            }
            Opcode::Multiply => {
                let operands = function.integer_operands(instruction)?;
                self.trapping_arithmetic_write(ExactArithmetic::Multiply, &operands, trap_place).map(Some)
            }
            Opcode::AddWrap => self.integer_binary_write(function, instruction, IntegerOperation::Add).map(Some),
            Opcode::SubtractWrap => {
                self.integer_binary_write(function, instruction, IntegerOperation::Subtract).map(Some)
            }
            Opcode::MultiplyWrap => {
                self.integer_binary_write(function, instruction, IntegerOperation::Multiply).map(Some)
            }
            Opcode::AddOverflow => self.overflow_flag_arithmetic_write(function, index, ExactArithmetic::Add).map(Some),
            Opcode::SubtractOverflow => {
                self.overflow_flag_arithmetic_write(function, index, ExactArithmetic::Subtract).map(Some)
            }
            Opcode::MultiplyOverflow => {
                self.overflow_flag_arithmetic_write(function, index, ExactArithmetic::Multiply).map(Some)
            }
            Opcode::Divide | Opcode::Remainder => self.divide_write(function, instruction, trap_place).map(Some),
            Opcode::DivideWrap | Opcode::RemainderWrap => {
                self.divide_or_first_value_write(function, instruction).map(Some)
            }
            Opcode::ShiftLeft => {
                let counts = self.shift_counts_write(function, instruction, trap_place)?;
                self.shift_left_write(function, instruction, counts).map(Some)
            }
            Opcode::ShiftRight => {
                let counts = self.shift_counts_write(function, instruction, trap_place)?;
                self.shift_right_write(function, instruction, counts).map(Some)
            }
            Opcode::BitAnd => self.integer_binary_write(function, instruction, IntegerOperation::And).map(Some),
            Opcode::BitOr => self.integer_binary_write(function, instruction, IntegerOperation::Or).map(Some),
            Opcode::BitXor => self.integer_binary_write(function, instruction, IntegerOperation::Xor).map(Some),
            Opcode::BitNot => self.bit_not_write(function, instruction).map(Some),
            Opcode::Equal
            | Opcode::NotEqual
            | Opcode::CompareLess
            | Opcode::CompareLessEqual
            | Opcode::CompareGreater
            | Opcode::CompareGreaterEqual => self.compare_write(function, instruction).map(Some),
            Opcode::ReduceAnd => self.reduce_and_write(function, instruction).map(Some),
            Opcode::ReduceOr => self.reduce_or_write(function, instruction).map(Some),
            Opcode::FloatAdd => self.float_binary_write(function, instruction, FloatOperation::Add).map(Some),
            Opcode::FloatSubtract => self.float_binary_write(function, instruction, FloatOperation::Subtract).map(Some),
            Opcode::FloatMultiply => self.float_binary_write(function, instruction, FloatOperation::Multiply).map(Some),
            Opcode::FloatDivide => self.float_binary_write(function, instruction, FloatOperation::Divide).map(Some),
            Opcode::FloatMultiplyAdd => self.float_multiply_add_write(function, instruction).map(Some),
            Opcode::FloatNegate => self.float_negate_write(function, instruction).map(Some),
            Opcode::Convert
            | Opcode::ConvertWrap
            | Opcode::ConvertRound
            | Opcode::ConvertTruncate
            | Opcode::ConvertSaturate => self.convert_write(function, instruction, trap_place).map(Some),
            Opcode::Bitcast => self.bitcast_write(function, instruction).map(Some),
            Opcode::Field => self.field_write(function, instruction).map(Some),
            Opcode::Local => self.frame_slot(function, index, Held::Own).map(Some),
            Opcode::Context => Ok(Some(function.context_pointer)),
            Opcode::Element => self.element_write(function, instruction).map(Some),
            Opcode::Store => self.store_write(function, instruction).map(no_value),
            Opcode::Copy => self.copy_write(function, instruction).map(no_value),
            Opcode::Load => self.load_write(function, index, trap_place).map(Some),
            Opcode::AtomicLoad => self.atomic_load_write(function, instruction).map(Some),
            Opcode::AtomicStore => self.atomic_store_write(function, instruction).map(no_value),
            Opcode::AtomicRmw => self.atomic_update_write(function, instruction).map(Some),
            Opcode::CompareExchange | Opcode::CompareExchangeWeak => {
                self.compare_exchange_write(function, index, instruction).map(Some)
            }
            Opcode::Fence => self.fence_write(instruction).map(no_value),
            Opcode::Call | Opcode::CallValue => self.call_write(function, index, instruction),
            Opcode::CallC | Opcode::CallCVariadic => self.call_c_write(function, index, instruction),
            Opcode::TailCall => self.tail_call_write(function, index, instruction).map(no_value),
            Opcode::Yield => self.yield_write(function, instruction).map(no_value),
            Opcode::Asm => instruction.opcode.not_supported(),
            Opcode::Check => self.check_write(function, index, trap_place).map(no_value),
            Opcode::Trap => self.trap_row_write(function, instruction, trap_place).map(no_value),
            Opcode::Jump => self.jump_write(function, instruction).map(no_value),
            Opcode::Branch => self.branch_write(function, index).map(no_value),
            Opcode::Switch => self.switch_write(function, instruction).map(no_value),
            Opcode::Return => self.return_write(function, instruction).map(no_value),
        }
    }

    fn constant_write(
        &mut self,
        function: &LlvmFunction<'part>,
        instruction: &Instruction,
    ) -> Result<ValueId, NativeError> {
        let constant = function.constant_required(instruction)?;
        let constant_type = instruction.type_word;
        if let Some(layout) = function.source.layout(constant_type) {
            return self.aggregate_constant_write(constant, layout);
        }
        if let Some((_, symbol)) = constant.relocation_pairs().next() {
            let address = self.symbol_address(symbol)?;
            return self.writer.address(address);
        }
        if constant_type == Type::class(Class::Pointer) {
            return self.writer.pointer_null();
        }
        if constant_type.as_vector().is_some() {
            return self.vector_constant_write(constant, constant_type);
        }
        let mut bytes = [0u8; 16];
        for (slot, byte) in bytes.iter_mut().zip(constant.bytes()) {
            *slot = byte;
        }
        self.writer.splat_constant(value_type(constant_type), u128::from_le_bytes(bytes))
    }

    /// The address of a read-only global holding an aggregate constant.
    fn aggregate_constant_write(&mut self, constant: Constant<'_>, layout: &Layout) -> Result<ValueId, NativeError> {
        let relocations_start = self.relocations.len();
        for (offset, symbol) in constant.relocation_pairs() {
            let address = self.symbol_address(symbol)?;
            self.relocations.push((offset, address));
        }
        self.constant_bytes_gather(constant);
        let relocations = &self.relocations[relocations_start..];
        let global = self.writer.constant_global(&self.constant_bytes, relocations, layout.align)?;
        self.relocations.truncate(relocations_start);
        self.writer.address(Address::Global(global))
    }

    fn vector_constant_write(&mut self, constant: Constant<'_>, vector: Type) -> Result<ValueId, NativeError> {
        let (lane, lanes) = Self::lane_class_and_count(vector)?;
        self.constant_bytes_gather(constant);
        self.constant_lanes.clear();
        for lane_bytes in self.constant_bytes.chunks(lane.bytes() as usize).take(lanes as usize) {
            let mut value = [0u8; 16];
            value[..lane_bytes.len()].copy_from_slice(lane_bytes);
            self.constant_lanes.push(u128::from_le_bytes(value));
        }
        self.writer.lanes_constant(value_type(vector), &self.constant_lanes)
    }

    fn constant_bytes_gather(&mut self, constant: Constant<'_>) {
        self.constant_bytes.clear();
        for (word, used) in constant.chunks() {
            self.constant_bytes.extend_from_slice(&word[..used]);
        }
    }

    /// The address a relocation names: a string literal's global, a block of data's or a function, declared once by
    /// name with its definition's signature or, when the file module defines none, that of the module's first call of
    /// it. Each C call states its own type again, which is all native code reads, but WebAssembly types the function
    /// itself, so there a function whose address no call of the module types, or that a C call types unlike another or
    /// unlike the module's own definition, is refused.
    fn symbol_address(&mut self, symbol: SymbolIndex) -> Result<Address, NativeError> {
        let entry = self.module.symbols.get(symbol).ok_or_else(|| invalid("a relocation out of range"))?;
        let bytes = self.module.symbols.symbol_bytes(entry);
        match entry.kind {
            SymbolKind::Text => self.string_global(bytes).map(Address::Global),
            SymbolKind::Data => self.data_global(symbol).map(Address::Global),
            SymbolKind::Constant => self.constant_named(bytes).map(Address::Global),
            SymbolKind::CFunction => {
                let row = self.import_signature(&self.ordered.c_prototype_rows, bytes)?;
                let prototype = row.and_then(|row| self.ordered.c_signatures.prototype(*row));
                self.c_function_declare(symbol, prototype).map(Address::Function)
            }
            SymbolKind::Function => self.nya_function_by_name(symbol, bytes).map(Address::Function),
        }
    }

    /// The global holding a string literal's `bytes` and a zero byte after them, outside its count, R-106.
    fn string_global(&mut self, bytes: &'part [u8]) -> Result<GlobalId, NativeError> {
        if let Some(global) = self.texts.get(bytes) {
            return Ok(*global);
        }
        self.constant_bytes.clear();
        self.constant_bytes.extend_from_slice(bytes);
        self.constant_bytes.push(0);
        let global = self.writer.constant_global(&self.constant_bytes, &[], 1)?;
        self.texts.insert(bytes, global);
        Ok(global)
    }

    /// The global of a block of data. The globals of the blocks it points into are written before it, without recursion
    /// since their chain has any length.
    fn data_global(&mut self, symbol: SymbolIndex) -> Result<GlobalId, NativeError> {
        let asked = self.data_block(symbol)?;
        if let Some(global) = self.data.get(&asked.hash) {
            return Ok(*global);
        }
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

    /// The block a relocation points into; `None` for the relocation's own block, a function and a named constant.
    fn data_target(&self, relocation: DataRelocation) -> Option<Data<'part>> {
        self.module.symbols.data(relocation.symbol?)
    }

    /// Writes the globals of the blocks that a block points into.
    fn data_targets_write(&mut self, data: Data<'part>) -> Result<(), NativeError> {
        for relocation in data.relocations() {
            if let Some(symbol) = relocation.symbol.filter(|_| self.data_target(relocation).is_some()) {
                self.data_global(symbol)?;
            }
        }
        Ok(())
    }

    /// Writes the global of a block whose targets have theirs, one for the whole program.
    fn data_global_write(&mut self, data: Data<'part>) -> Result<GlobalId, NativeError> {
        let global = self.data_global_make(data)?;
        self.writer.global_share(global, &data.symbol_name())?;
        Ok(global)
    }

    fn data_global_make(&mut self, data: Data<'part>) -> Result<GlobalId, NativeError> {
        let relocations_start = self.relocations.len();
        for relocation in data.relocations() {
            let address = self.data_address(relocation)?;
            self.relocations.push((relocation.offset, address));
        }
        let relocations = &self.relocations[relocations_start..];
        let global = self.writer.constant_global(data.bytes, relocations, data.align)?;
        self.relocations.truncate(relocations_start);
        Ok(global)
    }

    /// The address a block's relocation holds.
    fn data_address(&mut self, relocation: DataRelocation) -> Result<Address, NativeError> {
        let Some(symbol) = relocation.symbol else { return Ok(Address::Within(None, relocation.addend)) };
        match self.data_target(relocation) {
            Some(block) => Ok(Address::Within(Some(self.data[&block.hash]), relocation.addend)),
            None => match self.symbol_address(symbol)? {
                Address::Global(constant) => Ok(Address::Within(Some(constant), relocation.addend)),
                address @ (Address::Function(_) | Address::Block(_) | Address::Within(..)) => Ok(address),
            },
        }
    }

    /// The nya function a relocation names, declared as its definition or the module's calls type it.
    fn nya_function_by_name(&mut self, symbol: SymbolIndex, name: &'part [u8]) -> Result<FunctionId, NativeError> {
        if name == YIELD_SYMBOL.as_bytes() {
            return self.yield_function();
        }
        if let Some(declared) = self.functions.get(name) {
            return Ok(declared.function);
        }
        if let Some(definition) = self.ordered.definition(name) {
            return self.definition_declare(definition);
        }
        if let Some(signature) = self.import_signature(&self.ordered.import_signatures, name)? {
            return self.nya_function_declare(symbol, signature);
        }
        let function = self.nya_function_declare(symbol, &convention_signature(Type::VOID, std::iter::empty()))?;
        self.functions.insert(name, DeclaredFunction { function, is_untyped: true });
        Ok(function)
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
        let name = self.symbol_name(symbol)?;
        if let Some(declared) = self.functions.get(name) {
            return Ok(declared.function);
        }
        let text = std::str::from_utf8(name).map_err(|_| invalid("a C symbol that is not UTF-8"))?;
        let function = match prototype {
            Some(prototype) => self.writer.function_declare_c(text, prototype)?,
            None => self.writer.function_declare(text, &[], None)?,
        };
        self.functions.insert(name, DeclaredFunction { function, is_untyped: false });
        Ok(function)
    }

    /// `add`, `subtract` and `multiply`, which trap when the exact result does not fit.
    fn trapping_arithmetic_write(
        &mut self,
        arithmetic: ExactArithmetic,
        operands: &IntegerOperands,
        trap_place: &TrapPlace<'_>,
    ) -> Result<ValueId, NativeError> {
        let result = self.arithmetic_with_overflow(arithmetic, operands)?;
        self.trap_write(Some(result.overflows), TrapKind::Overflow, trap_place)?;
        Ok(result.wrapped)
    }

    /// `add_overflow`, `subtract_overflow` and `multiply_overflow`, which give the wrapped result and whether it is
    /// not the exact one.
    fn overflow_flag_arithmetic_write(
        &mut self,
        function: &LlvmFunction<'part>,
        index: u32,
        arithmetic: ExactArithmetic,
    ) -> Result<ValueId, NativeError> {
        let instruction = function.instruction_at(index);
        let left = function.operand(instruction.operands[0])?;
        let right = function.value(instruction.operands[1])?;
        let operands = IntegerOperands { value_type: left.value_type, left: left.value, right };
        let result = self.arithmetic_with_overflow(arithmetic, &operands)?;
        self.value_and_flag_store(function, index, result.wrapped, result.overflows)
    }

    /// The result of exact arithmetic and whether it wrapped; widened, the 32 bits hold every exact result of two
    /// 16-bit operands, so it fits when truncation keeps it.
    fn arithmetic_with_overflow(
        &mut self,
        arithmetic: ExactArithmetic,
        operands: &IntegerOperands,
    ) -> Result<CheckedResult, NativeError> {
        let IntegerOperands { value_type: computed, left, right } = *operands;
        let (lane, _) = Self::lane_class_and_count(computed)?;
        let is_signed = lane.is_signed();
        if !self.computes_at_32_bits(computed) {
            let operation = overflow_operation(arithmetic, lane);
            let (wrapped, overflows) = if self.architecture == Architecture::Wasm64 && computed.as_vector().is_none() {
                wasm::integer_overflow_plain(self.writer, operation, left, right, value_bits(lane))?
            } else {
                self.writer.integer_overflow(operation, left, right)?
            };
            return Ok(CheckedResult { wrapped, overflows });
        }
        let operation = match arithmetic {
            ExactArithmetic::Add => IntegerOperation::Add,
            ExactArithmetic::Subtract => IntegerOperation::Subtract,
            ExactArithmetic::Multiply => IntegerOperation::Multiply,
        };
        let left = self.writer.integer_resize(left, CONVENTION_BITS_MIN, is_signed)?;
        let right = self.writer.integer_resize(right, CONVENTION_BITS_MIN, is_signed)?;
        let exact = self.writer.integer_binary(operation, left, right)?;
        let wrapped = self.writer.integer_resize_unsigned(exact, value_bits(lane))?;
        let back = self.writer.integer_resize(wrapped, CONVENTION_BITS_MIN, is_signed)?;
        let overflows = self.writer.compare(Predicate::NotEqual, back, exact)?;
        Ok(CheckedResult { wrapped, overflows })
    }

    /// Whether the target's FastISel takes checked arithmetic and division of `computed` only at `i32`, those of a
    /// narrow scalar: `aarch64`'s, and `wasm64`'s, which selects no narrower arithmetic at all; neither takes a
    /// vector's.
    fn computes_at_32_bits(&self, computed: Type) -> bool {
        matches!(self.architecture, Architecture::Aarch64 | Architecture::Wasm64)
            && convention_widened_class(computed).is_some()
    }

    fn integer_binary_write(
        &mut self,
        function: &LlvmFunction<'part>,
        instruction: &Instruction,
        operation: IntegerOperation,
    ) -> Result<ValueId, NativeError> {
        let left = function.value(instruction.operands[0])?;
        let right = function.value(instruction.operands[1])?;
        self.writer.integer_binary(operation, left, right)
    }

    /// `divide` and `remainder`, which trap on a zero divisor and, signed, on the minimum by minus one.
    fn divide_write(
        &mut self,
        function: &LlvmFunction<'part>,
        instruction: &Instruction,
        trap_place: &TrapPlace<'_>,
    ) -> Result<ValueId, NativeError> {
        let divided_type = instruction.type_word;
        let dividend = function.value(instruction.operands[0])?;
        let divisor = function.value(instruction.operands[1])?;
        let faults = self.division_faults(divided_type, dividend, divisor)?;
        let Some(overflows) = faults.overflows else {
            self.trap_write(Some(faults.by_zero), TrapKind::Division, trap_place)?;
            return self.division_write(instruction.opcode, divided_type, dividend, divisor);
        };
        // The first failing lane names the kind, R-045: a zero divisor traps here only below every lane that
        // overflows, and past this trap a lane that overflows is the first.
        let (_, lanes) = Self::lane_class_and_count(divided_type)?;
        let zero_first = lane_fails_before(self.writer, faults.by_zero, overflows, lanes)?;
        self.trap_write(Some(zero_first), TrapKind::Division, trap_place)?;
        self.trap_write(Some(overflows), TrapKind::Overflow, trap_place)?;
        self.division_write(instruction.opcode, divided_type, dividend, divisor)
    }

    /// `divide_wrap` and `remainder_wrap`, which give the first value and 0 where the others trap: a lane that would
    /// is divided by 1.
    fn divide_or_first_value_write(
        &mut self,
        function: &LlvmFunction<'part>,
        instruction: &Instruction,
    ) -> Result<ValueId, NativeError> {
        let divided_type = instruction.type_word;
        let dividend = function.value(instruction.operands[0])?;
        let divisor = function.value(instruction.operands[1])?;
        let faults = self.division_faults(divided_type, dividend, divisor)?;
        let is_faulty = match faults.overflows {
            Some(overflows) => self.writer.integer_binary(IntegerOperation::Or, faults.by_zero, overflows)?,
            None => faults.by_zero,
        };
        let one = self.writer.splat_constant(value_type(divided_type), 1)?;
        let divisor = self.writer.select(is_faulty, one, divisor)?;
        self.division_write(instruction.opcode, divided_type, dividend, divisor)
    }

    /// The lanes a division has no value for. A constant divisor other than minus one overflows for no dividend.
    fn division_faults(
        &mut self,
        divided_type: Type,
        dividend: ValueId,
        divisor: ValueId,
    ) -> Result<DivisionFaults, NativeError> {
        let (lane, _) = Self::lane_class_and_count(divided_type)?;
        let lanes_type = value_type(divided_type);
        let writer = &mut *self.writer;
        let zero = writer.splat_constant(lanes_type, 0)?;
        let by_zero = writer.compare(Predicate::Equal, divisor, zero)?;
        let divisor_constant = writer.integer_constant_bits(divisor)?;
        let is_minus_one_excluded = divisor_constant.is_some_and(|bits| bits != u64::MAX >> (64 - lane.bits()));
        if !lane.is_signed() || is_minus_one_excluded {
            return Ok(DivisionFaults { by_zero, overflows: None });
        }
        // The minimum by minus one: both differences are zero, so one compare asks for both.
        let minimum = writer.splat_constant(lanes_type, 1u128 << (lane.bits() - 1))?;
        let minus_one = writer.splat_constant(lanes_type, u128::MAX)?;
        let dividend_difference = writer.integer_binary(IntegerOperation::Xor, dividend, minimum)?;
        let divisor_difference = writer.integer_binary(IntegerOperation::Xor, divisor, minus_one)?;
        let difference = writer.integer_binary(IntegerOperation::Or, dividend_difference, divisor_difference)?;
        let overflows = writer.compare(Predicate::Equal, difference, zero)?;
        Ok(DivisionFaults { by_zero, overflows: Some(overflows) })
    }

    /// The quotient or remainder of a division that has one.
    fn division_write(
        &mut self,
        opcode: Opcode,
        divided_type: Type,
        dividend: ValueId,
        divisor: ValueId,
    ) -> Result<ValueId, NativeError> {
        let (lane, _) = Self::lane_class_and_count(divided_type)?;
        let is_quotient = matches!(opcode, Opcode::Divide | Opcode::DivideWrap);
        let operation = match lane.is_signed() {
            true if is_quotient => IntegerOperation::DivideSigned,
            true => IntegerOperation::RemainderSigned,
            false if is_quotient => IntegerOperation::DivideUnsigned,
            false => IntegerOperation::RemainderUnsigned,
        };
        if !self.computes_at_32_bits(divided_type) {
            return self.writer.integer_binary(operation, dividend, divisor);
        }
        let dividend = self.writer.integer_resize(dividend, CONVENTION_BITS_MIN, lane.is_signed())?;
        let divisor = self.writer.integer_resize(divisor, CONVENTION_BITS_MIN, lane.is_signed())?;
        let exact = self.writer.integer_binary(operation, dividend, divisor)?;
        self.writer.integer_resize_unsigned(exact, value_bits(lane))
    }

    fn shift_counts_write(
        &mut self,
        function: &LlvmFunction<'part>,
        instruction: &Instruction,
        trap_place: &TrapPlace<'_>,
    ) -> Result<ValueId, NativeError> {
        let shifted_type = instruction.type_word;
        let count = function.operand(instruction.operands[1])?;
        let (lane, lanes) = Self::lane_class_and_count(shifted_type)?;

        let width = self.writer.splat_constant(value_type(count.value_type), u128::from(lane.bits()))?;
        let past_width = self.writer.compare(Predicate::GreaterOrEqualUnsigned, count.value, width)?;
        self.trap_write(Some(past_width), TrapKind::Shift, trap_place)?;

        let mut lane_counts = self.writer.integer_resize_unsigned(count.value, lane.bits())?;
        if lanes > 1 && count.value_type.as_class().is_some() {
            lane_counts = number::splat(self.writer, lane_counts, lanes)?;
        }
        // The trap leaves no count past the width, but a constant one still stands in the block after it, and
        // `aarch64`'s FastISel takes a constant count only below the width.
        let count_mask = self.writer.splat_constant(value_type(shifted_type), u128::from(lane.bits() - 1))?;
        self.writer.integer_binary(IntegerOperation::And, lane_counts, count_mask)
    }

    fn shift_left_write(
        &mut self,
        function: &LlvmFunction<'part>,
        instruction: &Instruction,
        counts: ValueId,
    ) -> Result<ValueId, NativeError> {
        let shifted = function.value(instruction.operands[0])?;
        self.writer.integer_binary(IntegerOperation::ShiftLeft, shifted, counts)
    }

    fn shift_right_write(
        &mut self,
        function: &LlvmFunction<'part>,
        instruction: &Instruction,
        counts: ValueId,
    ) -> Result<ValueId, NativeError> {
        let shifted = function.value(instruction.operands[0])?;
        let is_signed = instruction.type_word.lane().is_some_and(Class::is_signed);
        let operation =
            if is_signed { IntegerOperation::ShiftRightArithmetic } else { IntegerOperation::ShiftRightLogical };
        self.writer.integer_binary(operation, shifted, counts)
    }

    fn bit_not_write(
        &mut self,
        function: &LlvmFunction<'part>,
        instruction: &Instruction,
    ) -> Result<ValueId, NativeError> {
        let inverted = function.value(instruction.operands[0])?;
        // A scalar `b1` is a byte of 0 or 1.
        let ones = if instruction.type_word == Type::class(Class::B1) { 1 } else { u128::MAX };
        let ones = self.writer.splat_constant(value_type(instruction.type_word), ones)?;
        self.writer.integer_binary(IntegerOperation::Xor, inverted, ones)
    }

    fn compare_write(
        &mut self,
        function: &LlvmFunction<'part>,
        instruction: &Instruction,
    ) -> Result<ValueId, NativeError> {
        let comparison = Comparison::from_opcode(instruction.opcode).ok_or_else(|| invalid("a compare of no order"))?;
        let left = function.operand(instruction.operands[0])?;
        let right = function.value(instruction.operands[1])?;
        let bit = self.comparison_write(comparison, left, right)?;
        self.i1_to_b1(bit, instruction.type_word)
    }

    /// The `i1` of a comparison, one per lane.
    fn comparison_write(
        &mut self,
        comparison: Comparison,
        left: Operand,
        right: ValueId,
    ) -> Result<ValueId, NativeError> {
        let lane = left.value_type.lane();
        if lane.is_some_and(Class::is_float) {
            return self.writer.float_compare(float_compare(comparison), left.value, right);
        }
        // A `ptr` compares as its address, unsigned.
        let is_signed = lane.is_some_and(Class::is_signed);
        self.writer.compare(predicate(comparison, is_signed), left.value, right)
    }

    /// The `i1` that says whether the scalar `b1` that the branch or check at `index` reads is `wanted`.
    ///
    /// FastISel makes one compare and jump of a branch and the compare right before it, and drops a compare whose byte
    /// nothing reads. So a compare of the same block is written once more for the branch, which reads the byte of any
    /// other condition, and of floats that are not to compare: the negation of an ordered compare is an unordered one.
    fn condition_write(
        &mut self,
        function: &LlvmFunction<'part>,
        index: u32,
        wanted: bool,
    ) -> Result<ValueId, NativeError> {
        let condition = function.instruction_at(index).operands[0];
        if let Some((comparison, compare)) = function.compare_in_block(index, Value(condition)) {
            let left = function.operand(compare.operands[0])?;
            let right = function.value(compare.operands[1])?;
            if wanted {
                return self.comparison_write(comparison, left, right);
            }
            if !left.value_type.lane().is_some_and(Class::is_float) {
                return self.comparison_write(comparison.negated(), left, right);
            }
        }
        let zero = self.writer.integer_constant(value_bits(Class::B1), 0)?;
        let is_wanted = if wanted { Predicate::NotEqual } else { Predicate::Equal };
        self.writer.compare(is_wanted, function.value(condition)?, zero)
    }

    /// A `b1` of a compare's `i1`: a scalar one is its byte, R-294, and a vector of them stays one `i1` per lane.
    fn i1_to_b1(&mut self, bit: ValueId, b1_type: Type) -> Result<ValueId, NativeError> {
        match b1_type.as_class() {
            Some(class) => self.writer.integer_resize_unsigned(bit, value_bits(class)),
            None => Ok(bit),
        }
    }

    fn reduce_and_write(
        &mut self,
        function: &LlvmFunction<'part>,
        instruction: &Instruction,
    ) -> Result<ValueId, NativeError> {
        let lanes = function.value(instruction.operands[0])?;
        let bit = number::every_lane(self.writer, lanes)?;
        self.i1_to_b1(bit, instruction.type_word)
    }

    fn reduce_or_write(
        &mut self,
        function: &LlvmFunction<'part>,
        instruction: &Instruction,
    ) -> Result<ValueId, NativeError> {
        let lanes = function.value(instruction.operands[0])?;
        let bit = number::any_lane(self.writer, lanes)?;
        self.i1_to_b1(bit, instruction.type_word)
    }

    fn float_binary_write(
        &mut self,
        function: &LlvmFunction<'part>,
        instruction: &Instruction,
        operation: FloatOperation,
    ) -> Result<ValueId, NativeError> {
        let left = function.value(instruction.operands[0])?;
        let right = function.value(instruction.operands[1])?;
        self.writer.float_binary(operation, left, right)
    }

    fn float_multiply_add_write(
        &mut self,
        function: &LlvmFunction<'part>,
        instruction: &Instruction,
    ) -> Result<ValueId, NativeError> {
        let [right, addend] = function.record_required(instruction)? else {
            return Err(invalid("a multiply-add without its record"));
        };
        let left = function.value(instruction.operands[0])?;
        let right = function.value(*right)?;
        let addend = function.value(*addend)?;
        let (lane, _) = Self::lane_class_and_count(instruction.type_word)?;
        let own_function = self.multiply_add_function(lane)?;
        number::float_multiply_add_write(self.writer, own_function, [left, right, addend], instruction.type_word)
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

    fn float_negate_write(
        &mut self,
        function: &LlvmFunction<'part>,
        instruction: &Instruction,
    ) -> Result<ValueId, NativeError> {
        let negated = function.value(instruction.operands[0])?;
        self.writer.float_negate(negated)
    }

    fn convert_write(
        &mut self,
        function: &LlvmFunction<'part>,
        instruction: &Instruction,
        trap_place: &TrapPlace<'_>,
    ) -> Result<ValueId, NativeError> {
        let source = function.operand(instruction.operands[0])?;
        let types = [source.value_type, instruction.type_word];
        let traps = &mut self.traps;
        let mut inexact_trap = |writer: &mut ModuleWriter<'_>, inexact| {
            let is_inexact = number::any_lane(writer, inexact)?;
            traps.trap_write(writer, Some(is_inexact), TrapKind::Overflow, trap_place)
        };
        number::conversion_write(self.writer, instruction.opcode, source.value, types, &mut inexact_trap)
    }

    fn bitcast_write(
        &mut self,
        function: &LlvmFunction<'part>,
        instruction: &Instruction,
    ) -> Result<ValueId, NativeError> {
        let source = function.operand(instruction.operands[0])?;
        let target = value_type(instruction.type_word);
        if value_type(source.value_type) == target {
            return Ok(source.value);
        }
        self.writer.bit_cast(source.value, target)
    }

    fn field_write(
        &mut self,
        function: &LlvmFunction<'part>,
        instruction: &Instruction,
    ) -> Result<ValueId, NativeError> {
        let [place, field_index] = instruction.operands;
        let layout = function.layout_required(instruction.type_word)?;
        let field = function.field_required(layout, field_index)?;
        self.writer.offset_address(function.value(place)?, field.offset)
    }

    fn element_write(
        &mut self,
        function: &LlvmFunction<'part>,
        instruction: &Instruction,
    ) -> Result<ValueId, NativeError> {
        let place = function.value(instruction.operands[0])?;
        let element_index = function.value(instruction.operands[1])?;
        let (size, _) = function.size_align_required(instruction.type_word)?;
        self.writer.element_address(place, element_index, size)
    }

    fn store_write(&mut self, function: &LlvmFunction<'part>, instruction: &Instruction) -> Result<(), NativeError> {
        let place = function.value(instruction.operands[0])?;
        let stored = function.value(instruction.operands[1])?;
        let is_shared = function.source.shares_tail(Value(instruction.operands[0]));
        let tail = if is_shared { VectorTail::Kept } else { VectorTail::Zeroed };
        self.value_store(instruction.type_word, stored, place, tail)
    }

    /// Stores a scalar or vector at `place`, each `b1` as a byte.
    fn value_store(
        &mut self,
        stored_type: Type,
        value: ValueId,
        place: ValueId,
        tail: VectorTail,
    ) -> Result<(), NativeError> {
        let (lane, lanes) = Self::lane_class_and_count(stored_type)?;
        let mut value = value;
        if lane == Class::B1 {
            value = self.writer.integer_resize_unsigned(value, Class::B8.bits())?;
        }
        if !lanes.is_power_of_two() && tail == VectorTail::Zeroed {
            value = self.writer.lanes_widen(value, lanes.next_power_of_two())?;
        }
        self.writer.store(value, place, self.lanes_align(lane, lanes))
    }

    fn copy_write(&mut self, function: &LlvmFunction<'part>, instruction: &Instruction) -> Result<(), NativeError> {
        let to = function.value(instruction.operands[0])?;
        let from = function.value(instruction.operands[1])?;
        let layout = function.layout_required(instruction.type_word)?;
        self.memory_copy(to, from, layout.size, layout.align)
    }

    /// Copies `size` bytes at `align`, on `wasm64` at `-O0` by words, since FastISel selects no `llvm.memcpy` there,
    /// R-294: every copy of the backend goes through here, never through the facade's `memory_copy`.
    fn memory_copy(&mut self, to: ValueId, from: ValueId, size: u64, align: u32) -> Result<(), NativeError> {
        // The copy of a value whose slot the copy takes over, `Frame::shared`.
        if to == from {
            return Ok(());
        }
        if self.architecture == Architecture::Wasm64 && self.optimization == Optimization::None {
            return wasm::memory_copy_words(self.writer, to, from, size, align);
        }
        self.writer.memory_copy(to, from, size, align)
    }

    fn load_write(
        &mut self,
        function: &LlvmFunction<'part>,
        index: u32,
        trap_place: &TrapPlace<'_>,
    ) -> Result<ValueId, NativeError> {
        let instruction = function.instruction_at(index);
        let place = function.value(instruction.operands[0])?;
        let loaded_type = instruction.type_word;
        if let Some(layout) = function.source.layout(loaded_type) {
            let slot = self.frame_slot(function, index, Held::Own)?;
            self.memory_copy(slot, place, layout.size, layout.align)?;
            return Ok(slot);
        }
        let loaded = self.value_load(loaded_type, place)?;
        let ranges = function.valid_ranges_required(instruction)?;
        if !ranges.is_empty() {
            self.valid_ranges_check(loaded_type, loaded, &ranges, trap_place)?;
        }
        Ok(loaded)
    }

    /// The alignment of a scalar or vector in memory, R-045.
    fn lanes_align(&self, lane: Class, lanes: u32) -> u32 {
        lane.bytes_in(self.architecture.pointer_bytes()) * lanes.next_power_of_two()
    }

    /// The scalar or vector at `place`, each `b1` the low bit of its byte.
    fn value_load(&mut self, loaded_type: Type, place: ValueId) -> Result<ValueId, NativeError> {
        let (lane, lanes) = Self::lane_class_and_count(loaded_type)?;
        let align = self.lanes_align(lane, lanes);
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

    /// Traps `tag` unless every lane's bits lie in one of `ranges`, R-329.
    fn valid_ranges_check(
        &mut self,
        loaded_type: Type,
        value: ValueId,
        ranges: &[(u128, u128)],
        trap_place: &TrapPlace<'_>,
    ) -> Result<(), NativeError> {
        let writer = &mut *self.writer;
        let mut bits_type = value_type(loaded_type);
        let mut bits = value;
        if bits_type == ValueType::Pointer {
            bits_type = ValueType::Integer(8 * self.architecture.pointer_bytes());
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
        self.trap_write(Some(invalid), TrapKind::Tag, trap_place)
    }

    fn atomic_load_write(
        &mut self,
        function: &LlvmFunction<'part>,
        instruction: &Instruction,
    ) -> Result<ValueId, NativeError> {
        let [place, order] = instruction.operands;
        self.writer.atomic_load(value_type(instruction.type_word), function.value(place)?, ordering(order)?)
    }

    fn atomic_store_write(
        &mut self,
        function: &LlvmFunction<'part>,
        instruction: &Instruction,
    ) -> Result<(), NativeError> {
        let [stored, order] = function.record_required(instruction)? else {
            return Err(invalid("an atomic store without its record"));
        };
        let place = function.value(instruction.operands[0])?;
        self.writer.atomic_store(function.value(*stored)?, place, ordering(*order)?)
    }

    fn atomic_update_write(
        &mut self,
        function: &LlvmFunction<'part>,
        instruction: &Instruction,
    ) -> Result<ValueId, NativeError> {
        let [operation, operand, order] = function.record_required(instruction)? else {
            return Err(invalid("an atomic update without its record"));
        };
        let place = function.value(instruction.operands[0])?;
        self.writer.atomic_update(atomic_update(*operation)?, place, function.value(*operand)?, ordering(*order)?)
    }

    fn compare_exchange_write(
        &mut self,
        function: &LlvmFunction<'part>,
        index: u32,
        instruction: &Instruction,
    ) -> Result<ValueId, NativeError> {
        let [expected, desired, success, failure] = function.record_required(instruction)? else {
            return Err(invalid("a compare exchange without its record"));
        };
        let place = function.value(instruction.operands[0])?;
        let values = [function.value(*expected)?, function.value(*desired)?];
        let orderings = [ordering(*success)?, ordering(*failure)?];
        let is_weak = instruction.opcode == Opcode::CompareExchangeWeak;
        let (held, stored) = self.writer.atomic_compare_exchange(place, values, orderings, is_weak)?;
        self.value_and_flag_store(function, index, held, stored)
    }

    /// A slot holding the tuple (T, b1) an `_overflow` or `compare_exchange` row gives, whose address is its value;
    /// `flag` is an `i1`.
    fn value_and_flag_store(
        &mut self,
        function: &LlvmFunction<'_>,
        index: u32,
        value: ValueId,
        flag: ValueId,
    ) -> Result<ValueId, NativeError> {
        let tuple = function.source.instructions[index as usize].type_word;
        let layout = function.layout_required(tuple)?;
        let slot = self.frame_slot(function, index, Held::Own)?;
        let flag = self.i1_to_b1(flag, Type::class(Class::B1))?;
        for (index, value) in [value, flag].into_iter().enumerate() {
            let field = function.field_required(layout, index as u32)?;
            let place = self.writer.offset_address(slot, field.offset)?;
            self.value_store(field.field_type, value, place, VectorTail::Zeroed)?;
        }
        Ok(slot)
    }

    fn fence_write(&mut self, instruction: &Instruction) -> Result<(), NativeError> {
        self.writer.fence(ordering(instruction.operands[0])?)
    }

    /// A `call` or `call_value`: the context first, R-315, then for an aggregate or vector result a slot of
    /// the caller's its bytes are written to, whose address is an aggregate's value and which a vector is read from. A
    /// `call_value` passes the environment beside its arguments, so the code of a function that takes none is called as
    /// it is.
    fn call_write(
        &mut self,
        function: &LlvmFunction<'part>,
        index: u32,
        instruction: &Instruction,
    ) -> Result<Option<ValueId>, NativeError> {
        let [callee, list] = instruction.operands;
        let mut arguments = function.list_required(list)?;
        let mut environment = None;
        if instruction.opcode == Opcode::CallValue {
            let split = arguments.split_first().ok_or_else(|| invalid("a function value without environment"))?;
            environment = Some(function.value(*split.0)?);
            arguments = split.1;
        }
        let result = instruction.type_word;
        let result_slot =
            if is_returned_by_address(result) { Some(self.frame_slot(function, index, Held::Own)?) } else { None };

        let mut passed = std::mem::take(&mut self.passed);
        passed.clear();
        passed.push(function.context_pointer);
        passed.extend(result_slot);
        for (position, _) in (u32::from(environment.is_some())..).zip(arguments) {
            passed.push(self.call_argument_value(function, index, position)?);
        }
        let returned = match environment {
            Some(environment) => {
                let signature = self.call_signature(function, result, arguments)?;
                self.closure_call(function.value(callee)?, environment, signature, &mut passed)?
            }
            None => {
                let declared =
                    self.callee_declared(function, DirectCall { callee: SymbolIndex(callee), result, arguments })?;
                if declared.is_untyped {
                    let signature = self.call_signature(function, result, arguments)?;
                    self.untyped_call(declared.function, signature, &passed)?
                } else {
                    self.writer.call(declared.function, &passed)?
                }
            }
        };
        self.passed = passed;

        if let Some(slot) = result_slot {
            let is_vector = result.as_vector().is_some();
            return if is_vector { self.value_load(result, slot).map(Some) } else { Ok(Some(slot)) };
        }
        let Some(returned) = returned else { return Ok(None) };
        self.value_narrow_from_convention(returned, result).map(Some)
    }

    /// The value a call passes for `argument`. A callee owns the bytes of its aggregate parameters, R-390, so an
    /// aggregate is passed as a copy unless nothing but the call reads it, `LlvmFunction::is_passed_without_copy`; the
    /// copy lies in the slot `Held::Argument` of the call at `index` names, `position` counting the environment.
    fn call_argument_value(
        &mut self,
        function: &LlvmFunction<'part>,
        index: u32,
        position: u32,
    ) -> Result<ValueId, NativeError> {
        let arguments = function.source.passed_arguments(function.instruction_at(index));
        let argument = *arguments.get(position as usize).ok_or_else(|| invalid("a call without its argument"))?;
        let passed = function.operand(argument)?;
        let Some(layout) = function.source.layout(passed.value_type) else {
            return self.value_widen_for_convention(passed.value, passed.value_type);
        };
        if function.is_passed_without_copy(Value(argument)) {
            return Ok(passed.value);
        }
        let slot = self.frame_slot(function, index, Held::Argument(position))?;
        self.memory_copy(slot, passed.value, layout.size, layout.align)?;
        Ok(slot)
    }

    /// The LLVM parameters and result of a call of `result` passing `arguments`, in `self.signature`, which its user
    /// gives back.
    fn call_signature(
        &mut self,
        function: &LlvmFunction<'_>,
        result: Type,
        arguments: &[u32],
    ) -> Result<LlvmSignature, NativeError> {
        let mut signature = std::mem::take(&mut self.signature);
        signature.fill(result, std::iter::empty());
        for argument in arguments {
            signature.parameters.push(convention_type(function.operand(*argument)?.value_type));
        }
        Ok(signature)
    }

    /// The nya function that `call` names, declared as its first call types it where nothing declared it before.
    fn callee_declared(
        &mut self,
        function: &LlvmFunction<'_>,
        call: DirectCall<'_>,
    ) -> Result<DeclaredFunction, NativeError> {
        if let Some(declared) = self.function_declared(call.callee)? {
            return Ok(declared);
        }
        let signature = self.call_signature(function, call.result, call.arguments)?;
        let function = self.nya_function_declare(call.callee, &signature)?;
        self.signature = signature;
        Ok(DeclaredFunction { function, is_untyped: false })
    }

    /// A call of a function whose declaration tells no type, through its address.
    fn untyped_call(
        &mut self,
        function: FunctionId,
        signature: LlvmSignature,
        passed: &[ValueId],
    ) -> Result<Option<ValueId>, NativeError> {
        let address = self.writer.address(Address::Function(function))?;
        let returned = self.writer.call_value(address, &signature.parameters, signature.result, passed, false)?;
        self.signature = signature;
        Ok(returned)
    }

    /// A call of the code at `code`, a closure's or any function's, with `environment` where a closure reads it.
    fn closure_call(
        &mut self,
        code: ValueId,
        environment: ValueId,
        mut signature: LlvmSignature,
        arguments: &mut Vec<ValueId>,
    ) -> Result<Option<ValueId>, NativeError> {
        let has_register = self.has_environment_register();
        if has_register {
            signature.parameters.push(ValueType::Pointer);
            arguments.push(environment);
        } else {
            let word = self.writer.thread_pointer(ENVIRONMENT_SYMBOL);
            self.writer.store(environment, word, self.architecture.pointer_bytes())?;
        }
        let returned =
            self.writer.call_value(code, &signature.parameters, signature.result, arguments, has_register)?;
        self.signature = signature;
        Ok(returned)
    }

    /// Which stack slots hold the values of a function. LLVM's passes tell the values of an optimized build apart best
    /// where no two share a slot, and they drop most slots, so there only a frame past the largest shares them.
    fn frame_of(&mut self, function: &IrFunction, passed_without_copy: &[u32]) -> Frame {
        if self.optimization != Optimization::None {
            let separate = self.scratch.frame.separate(function, passed_without_copy);
            if separate.bytes() <= FRAME_BYTES_MAX {
                return separate;
            }
            self.scratch.frame.frame_return(separate);
        }
        self.scratch.frame.shared(function, passed_without_copy)
    }

    /// The address of the slot that holds what `held` says of the instruction at `index`.
    fn frame_slot(&mut self, function: &LlvmFunction<'_>, index: u32, held: Held) -> Result<ValueId, NativeError> {
        let slot = function.frame.slot_of(index, held).ok_or_else(|| invalid("a value without its stack slot"))?;
        self.slot_address(slot)
    }

    /// The address of a slot of the function being written, allocated at its first use.
    fn slot_address(&mut self, slot: FrameSlot) -> Result<ValueId, NativeError> {
        if let Some(address) = self.scratch.frame_slots[slot.index as usize] {
            return Ok(address);
        }
        let address = self.writer.stack_slot(slot.size, slot.align)?;
        self.scratch.frame_slots[slot.index as usize] = Some(address);
        Ok(address)
    }

    /// Widens an 8- or 16-bit integer to the `i32` the calling convention passes and returns it as; any other value
    /// stays.
    fn value_widen_for_convention(&mut self, value: ValueId, value_type: Type) -> Result<ValueId, NativeError> {
        match convention_widened_class(value_type) {
            Some(class) => self.writer.integer_resize(value, CONVENTION_BITS_MIN, class.is_signed()),
            None => Ok(value),
        }
    }

    /// Narrows a parameter or call result back to its own width, `value_widen_for_convention` undone.
    fn value_narrow_from_convention(&mut self, value: ValueId, value_type: Type) -> Result<ValueId, NativeError> {
        match convention_widened_class(value_type) {
            Some(class) => self.writer.integer_resize_unsigned(value, value_bits(class)),
            None => Ok(value),
        }
    }

    /// A `tail_call`: the context, the address of the function's own addressed result and the arguments, which LLVM
    /// passes in place of the function's own, R-390. An aggregate is written over the parameter it is passed for,
    /// whose bytes outlive the frame, once every parameter such a write could reach has been read.
    fn tail_call_write(
        &mut self,
        function: &LlvmFunction<'part>,
        index: u32,
        instruction: &Instruction,
    ) -> Result<(), NativeError> {
        let [callee, list] = instruction.operands;
        let arguments = function.list_required(list)?;
        let mut passed = std::mem::take(&mut self.passed);
        passed.clear();
        passed.push(function.context_pointer);
        passed.extend(function.result_address);
        let mut writes = Vec::new();
        for (position, argument_word) in (0u32..).zip(arguments) {
            let argument = function.operand(*argument_word)?;
            let Some(layout) = function.source.layout(argument.value_type) else {
                passed.push(self.value_widen_for_convention(argument.value, argument.value_type)?);
                continue;
            };
            let parameter = function
                .values
                .arguments
                .get(position as usize)
                .ok_or_else(|| invalid("a tail call unlike its caller"))?
                .value;
            passed.push(parameter);
            if argument.value == parameter {
                continue;
            }
            // Another value than a parameter lies in this frame or in read-only data, which no write here reaches.
            let is_parameter = Value(*argument_word).as_argument().is_some();
            let mut from = argument.value;
            if is_parameter {
                from = self.frame_slot(function, index, Held::Argument(position))?;
                self.memory_copy(from, argument.value, layout.size, layout.align)?;
            }
            writes.push(ParameterWrite { parameter, from, layout });
        }
        for write in writes {
            self.memory_copy(write.parameter, write.from, write.layout.size, write.layout.align)?;
        }
        let call = DirectCall { callee: SymbolIndex(callee), result: instruction.type_word, arguments };
        let declared = self.callee_declared(function, call)?;
        let callee = self.writer.address(Address::Function(declared.function))?;
        self.writer.tail_call(callee, &passed)?;
        self.passed = passed;
        Ok(())
    }

    fn yield_write(&mut self, function: &LlvmFunction<'part>, instruction: &Instruction) -> Result<(), NativeError> {
        let source_site = instruction.operands[0];
        let yield_function = self.yield_function()?;
        let source_site = self.writer.integer_constant(Class::U32.bits(), u128::from(source_site))?;
        self.writer.call(yield_function, &[function.context_pointer, source_site])?;
        Ok(())
    }

    /// The function `yield` calls, by nya's convention, one LLVM can neither remove, repeat nor see through, R-350.
    fn yield_function(&mut self) -> Result<FunctionId, NativeError> {
        if let Some(declared) = self.functions.get(YIELD_SYMBOL.as_bytes()) {
            return Ok(declared.function);
        }
        let parameters = [ValueType::Pointer, ValueType::Integer(Class::U32.bits())];
        let function = self.writer.function_declare(YIELD_SYMBOL, &parameters, None)?;
        self.writer.function_opaque(function)?;
        self.functions.insert(YIELD_SYMBOL.as_bytes(), DeclaredFunction { function, is_untyped: false });
        Ok(function)
    }

    fn check_write(
        &mut self,
        function: &LlvmFunction<'part>,
        index: u32,
        trap_place: &TrapPlace<'_>,
    ) -> Result<(), NativeError> {
        let kind = function.trap_kind_required(function.instruction_at(index))?;
        let failed = self.condition_write(function, index, false)?;
        self.trap_write(Some(failed), kind, trap_place)
    }

    fn trap_row_write(
        &mut self,
        function: &LlvmFunction<'part>,
        instruction: &Instruction,
        trap_place: &TrapPlace<'_>,
    ) -> Result<(), NativeError> {
        let kind = function.trap_kind_required(instruction)?;
        self.trap_write(None, kind, trap_place)
    }

    /// Traps for `kind` at `trap_place`, R-121, when `condition`, one per lane, is true in any, or always without one,
    /// which ends the block. A trap is a block of its own that is one illegal instruction, beside a record of its
    /// address and of the line that names its kind and site. The default handler, which an output holds once and the
    /// system calls, finds the record by that address, `trap_report.rs`. A target without code addresses, wasm64, or
    /// without an operating system traps at `llvm.trap` and has no record.
    fn trap_write(
        &mut self,
        condition: Option<ValueId>,
        kind: TrapKind,
        trap_place: &TrapPlace<'_>,
    ) -> Result<(), NativeError> {
        let is_failed = condition.map(|condition| number::any_lane(self.writer, condition)).transpose()?;
        self.traps.trap_write(self.writer, is_failed, kind, trap_place)
    }

    fn jump_write(&mut self, function: &LlvmFunction<'part>, instruction: &Instruction) -> Result<(), NativeError> {
        let edges = function.edges_required(instruction)?;
        let [edge] = edges.as_slice() else { return Err(invalid("a jump without its one edge")) };
        self.edge_arguments_add(function, *edge)?;
        self.writer.jump(function.values.blocks[edge.block as usize])
    }

    /// Adds an edge's arguments to the phis of the block it enters, as coming from the LLVM block being written.
    fn edge_arguments_add(&mut self, function: &LlvmFunction<'_>, edge: Edge<'_>) -> Result<(), NativeError> {
        for (target, argument) in function.block_arguments(edge.block).iter().zip(edge.arguments) {
            let slot = target.slot.ok_or_else(|| invalid("an edge into the entry block"))?;
            self.writer.argument_pass(slot, function.value(*argument)?)?;
        }
        Ok(())
    }

    fn branch_write(&mut self, function: &LlvmFunction<'part>, index: u32) -> Result<(), NativeError> {
        let edges = function.edges_required(function.instruction_at(index))?;
        let blocks = self.edge_argument_blocks_create(function, &edges)?;
        let [then, otherwise] = blocks.as_slice() else { return Err(invalid("a branch without its two edges")) };
        let holds = self.condition_write(function, index, true)?;
        self.writer.branch(holds, *then, *otherwise)?;
        self.edge_argument_blocks_write(function, &edges, &blocks)
    }

    fn switch_write(&mut self, function: &LlvmFunction<'part>, instruction: &Instruction) -> Result<(), NativeError> {
        let scrutinee = function.operand(instruction.operands[0])?;
        let edges = function.edges_required(instruction)?;
        let blocks = self.edge_argument_blocks_create(function, &edges)?;
        let [default, targets @ ..] = blocks.as_slice() else { return Err(invalid("a switch without a default")) };
        let values = function.switch_values_required(instruction)?;
        let mut cases = Vec::with_capacity(values.len());
        for (value, target) in values.into_iter().zip(targets) {
            cases.push(SwitchCase { value, target: *target });
        }
        cases.sort_unstable_by_key(|case| case.value);
        let bits = Self::scalar_class(scrutinee.value_type)?.bits();
        self.switch_search_write(scrutinee.value, bits, *default, &cases)?;
        self.edge_argument_blocks_write(function, &edges, &blocks)
    }

    /// A `switch` as a search of its sorted cases, since FastISel selects no `switch`, R-294: halves by an unsigned
    /// compare down to `SWITCH_RUN_MAX`, then compares for equality, falling to the default.
    fn switch_search_write(
        &mut self,
        scrutinee: ValueId,
        bits: u32,
        default: BlockId,
        cases: &[SwitchCase],
    ) -> Result<(), NativeError> {
        if cases.len() <= SWITCH_RUN_MAX {
            return self.switch_run_write(scrutinee, bits, default, cases);
        }
        let (low, high) = cases.split_at(cases.len() / 2);
        let low_block = self.writer.block_create()?;
        let high_block = self.writer.block_create()?;
        let middle = self.writer.integer_constant(bits, high[0].value)?;
        let below = self.writer.compare(Predicate::LessUnsigned, scrutinee, middle)?;
        self.writer.branch(below, low_block, high_block)?;
        self.writer.block_begin(low_block)?;
        self.switch_search_write(scrutinee, bits, default, low)?;
        self.writer.block_begin(high_block)?;
        self.switch_search_write(scrutinee, bits, default, high)
    }

    /// Compares `scrutinee` with each of a few cases in turn and goes to `default` when none is equal.
    fn switch_run_write(
        &mut self,
        scrutinee: ValueId,
        bits: u32,
        default: BlockId,
        cases: &[SwitchCase],
    ) -> Result<(), NativeError> {
        let Some((last, before)) = cases.split_last() else { return self.writer.jump(default) };
        for case in before {
            let next = self.writer.block_create()?;
            self.switch_case_write(scrutinee, bits, case, next)?;
            self.writer.block_begin(next)?;
        }
        self.switch_case_write(scrutinee, bits, last, default)
    }

    /// Goes to the case's target when `scrutinee` is its value, to `otherwise` when not.
    fn switch_case_write(
        &mut self,
        scrutinee: ValueId,
        bits: u32,
        case: &SwitchCase,
        otherwise: BlockId,
    ) -> Result<(), NativeError> {
        let value = self.writer.integer_constant(bits, case.value)?;
        let equal = self.writer.compare(Predicate::Equal, scrutinee, value)?;
        self.writer.branch(equal, case.target, otherwise)
    }

    /// The LLVM block each conditional edge goes to: its target, or for an edge with arguments a block of its own that
    /// passes them and jumps there, since LLVM gives an argument one value per block it comes from.
    fn edge_argument_blocks_create(
        &mut self,
        function: &LlvmFunction<'_>,
        edges: &[Edge<'_>],
    ) -> Result<Vec<BlockId>, NativeError> {
        let mut blocks = Vec::with_capacity(edges.len());
        for edge in edges {
            let is_direct = edge.arguments.is_empty();
            blocks.push(if is_direct {
                function.values.blocks[edge.block as usize]
            } else {
                self.writer.block_create()?
            });
        }
        Ok(blocks)
    }

    /// Writes the blocks `edge_argument_blocks_create` made, after the terminator that enters them.
    fn edge_argument_blocks_write(
        &mut self,
        function: &LlvmFunction<'_>,
        edges: &[Edge<'_>],
        blocks: &[BlockId],
    ) -> Result<(), NativeError> {
        for (edge, block) in edges.iter().zip(blocks) {
            if edge.arguments.is_empty() {
                continue;
            }
            self.writer.block_begin(*block)?;
            self.edge_arguments_add(function, *edge)?;
            self.writer.jump(function.values.blocks[edge.block as usize])?;
        }
        Ok(())
    }

    fn return_write(&mut self, function: &LlvmFunction<'part>, instruction: &Instruction) -> Result<(), NativeError> {
        let Some(returned) = function.operand_optional(instruction.operands[0])? else {
            return self.writer.return_value(None);
        };
        let Some(result_address) = function.result_address else {
            let widened = self.value_widen_for_convention(returned.value, returned.value_type)?;
            return self.writer.return_value(Some(widened));
        };
        // An aggregate whole, not by field, since a union's variants overlap.
        match function.source.layout(returned.value_type) {
            Some(layout) => self.memory_copy(result_address, returned.value, layout.size, layout.align)?,
            None => self.value_store(returned.value_type, returned.value, result_address, VectorTail::Zeroed)?,
        }
        self.writer.return_value(None)
    }

    fn scalar_class(value_type: Type) -> Result<Class, NativeError> {
        value_type.as_class().ok_or_else(|| invalid("an aggregate where a scalar stands"))
    }

    /// The lane class and lanes of a scalar or vector, a scalar's one.
    fn lane_class_and_count(value_type: Type) -> Result<(Class, u32), NativeError> {
        value_type.as_lanes().ok_or_else(|| invalid("an aggregate where a scalar or vector stands"))
    }

    /// Defines the module's own fused multiply-adds that its functions called.
    fn multiply_adds_define(&mut self) -> Result<(), NativeError> {
        for (class, function) in std::mem::take(&mut self.multiply_adds) {
            number::float_multiply_add_define(self.writer, function, class)?;
        }
        Ok(())
    }

    /// The context that the thread enters nya with, on the stack of the C function being written: a copy of what the
    /// context starts as, or nothing in a program that names no `context`.
    fn context_start(&mut self) -> Result<ValueId, NativeError> {
        // temporary(empty_context): until P5
        let Some(start) = self.module.symbols.context else { return self.writer.stack_slot(0, 8) };
        let data = self.data_block(start)?;
        let (size, align) = (data.bytes.len() as u64, data.align);
        let global = self.data_global(start)?;
        let bytes = self.writer.address(Address::Global(global))?;
        let context = self.writer.stack_slot(size, align)?;
        self.memory_copy(context, bytes, size, align)?;
        self.thread_context_set(context)?;
        Ok(context)
    }

    fn thread_context_set(&mut self, context: ValueId) -> Result<(), NativeError> {
        let word = self.writer.thread_pointer(CONTEXT_SYMBOL);
        self.writer.store(context, word, self.architecture.pointer_bytes())
    }

    fn thread_context(&mut self) -> Result<ValueId, NativeError> {
        let word = self.writer.thread_pointer(CONTEXT_SYMBOL);
        self.writer.load(ValueType::Pointer, word, self.architecture.pointer_bytes())
    }

    /// The C `main` until the `root` item lands: it makes the thread's context, calls the root file's `main` with it
    /// and returns 0.
    fn c_main_write(&mut self, entry: &IrFunction) -> Result<(), NativeError> {
        let root = self.definition_declared(entry)?;
        if !entry.parameters().is_empty() {
            return self.c_main_of_tests_write(root);
        }
        let main = self.writer.function_declare("main", &[], Some(ValueType::Integer(32)))?;
        self.writer.function_body_begin(main)?;
        let context = self.context_start()?;
        self.writer.call(root, &[context])?;
        let zero = self.writer.integer_constant(32, 0)?;
        self.writer.return_value(Some(zero))
    }

    /// The C `main` of the root that runs one test. Its first argument spells the number that it calls `root` with and
    /// its second is a line that nobody else knows. It writes that line once `root` returned, to a copy of standard
    /// error that the test cannot close or point elsewhere by its number, and only in the process it began in, so not
    /// in one that the test forked. It returns what `root` does, or 0 without both arguments.
    fn c_main_of_tests_write(&mut self, root: FunctionId) -> Result<(), NativeError> {
        // temporary(test_root): until P7
        let integer = ValueType::Integer(32);
        let main = self.writer.function_declare("main", &[integer, ValueType::Pointer], Some(integer))?;
        self.writer.function_body_begin(main)?;
        let context = self.context_start()?;
        let [with_test, without_test] = [self.writer.block_create()?, self.writer.block_create()?];
        let [in_own_process, in_forked_one] = [self.writer.block_create()?, self.writer.block_create()?];
        let [argument_count, arguments] = [self.writer.parameter(0)?, self.writer.parameter(1)?];
        let two = self.writer.integer_constant(32, 2)?;
        let has_both = self.writer.compare(Predicate::GreaterSigned, argument_count, two)?;
        self.writer.branch(has_both, with_test, without_test)?;

        self.writer.block_begin(with_test)?;
        let number_text = self.c_argument_load(arguments, 1)?;
        let line = self.c_argument_load(arguments, 2)?;
        let number = self.c_function_call("atoi", &[(ValueType::Pointer, number_text)], integer)?;
        let line_size = self.c_function_call("strlen", &[(ValueType::Pointer, line)], ValueType::Integer(64))?;
        let own_error = self.c_function_call("dup", &[(integer, two)], integer)?;
        let process = self.c_function_call("getpid", &[], integer)?;
        let status = self.writer.call(root, &[context, number])?;
        let process_now = self.c_function_call("getpid", &[], integer)?;
        let is_own = self.writer.compare(Predicate::Equal, process, process_now)?;
        self.writer.branch(is_own, in_own_process, in_forked_one)?;

        self.writer.block_begin(in_own_process)?;
        let written = [(integer, own_error), (ValueType::Pointer, line), (ValueType::Integer(64), line_size)];
        self.c_function_call("write", &written, ValueType::Integer(64))?;
        self.writer.return_value(status)?;
        self.writer.block_begin(in_forked_one)?;
        self.writer.return_value(status)?;
        self.writer.block_begin(without_test)?;
        let zero = self.writer.integer_constant(32, 0)?;
        self.writer.return_value(Some(zero))
    }

    fn c_argument_load(&mut self, arguments: ValueId, index: u128) -> Result<ValueId, NativeError> {
        let index = self.writer.integer_constant(64, index)?;
        let place = self.writer.element_address(arguments, index, 8)?;
        self.writer.load(ValueType::Pointer, place, 8)
    }

    fn c_function_call(
        &mut self,
        name: &str,
        arguments: &[(ValueType, ValueId)],
        returned: ValueType,
    ) -> Result<ValueId, NativeError> {
        let (types, values): (Vec<ValueType>, Vec<ValueId>) = arguments.iter().copied().unzip();
        let function = self.writer.function_declare(name, &types, Some(returned))?;
        self.writer.call(function, &values)?.ok_or_else(|| invalid("a function of C that returns a value"))
    }
}

// ------------------------------------------------------------------------------------ the function being written

/// The LLVM side of the nya function being written. Its `frame` says which stack slot holds each value that needs one,
/// `Frame::shared`.
struct LlvmFunction<'module> {
    /// The nya function's place in its module.
    index: u32,
    /// The nya function it is written from.
    source: &'module IrFunction,
    source_path: &'module [u8],
    /// The context pointer every nya function takes first, R-315.
    context_pointer: ValueId,
    /// Where the function writes a result its caller passes the address for.
    result_address: Option<ValueId>,
    values: FunctionValues,
    /// The instructions `IrFunction::aggregates_passed_without_copy` gives.
    passed_without_copy: Vec<u32>,
    frame: Frame,
}

/// The blocks of the function being written and the value of each argument and instruction so far.
#[derive(Default)]
struct FunctionValues {
    blocks: Vec<BlockId>,
    /// Each block's first position in `arguments`.
    argument_starts: Vec<u32>,
    /// Each block's arguments, in block order.
    arguments: Vec<BlockArgument>,
    /// Each instruction written so far, `None` for one that gives no value.
    instructions: Vec<Option<Operand>>,
}

impl FunctionValues {
    /// Those of `source` with nothing written but its entry block.
    fn restart(&mut self, source: &IrFunction) {
        self.blocks.clear();
        self.blocks.push(BlockId(0));
        self.argument_starts.clear();
        self.argument_starts.push(0);
        self.arguments.clear();
        self.instructions.clear();
        self.instructions.reserve(source.instructions.len());
    }
}

/// The lookups a row makes in its function. Each one fails only on IR the verifier refuses, and says so.
impl<'module> LlvmFunction<'module> {
    /// Where the instruction stands, as the report of its trap names it.
    fn trap_place(&self, index: u32, instruction: &Instruction) -> TrapPlace<'module> {
        let site = if instruction.has_site() { self.source.site(index) } else { None };
        TrapPlace { path: self.source_path, site }
    }

    fn instruction_at(&self, index: u32) -> &'module Instruction {
        &self.source.instructions[index as usize]
    }

    /// The compare that gives `condition`, where it stands before the instruction at `index` in the same block.
    fn compare_in_block(&self, index: u32, condition: Value) -> Option<(Comparison, &'module Instruction)> {
        let compare_index = condition.as_instruction().filter(|&compare_index| compare_index < index)?;
        let blocks_begun = self.source.blocks.partition_point(|block| block.instructions_start <= index);
        let block = &self.source.blocks[blocks_begun - 1];
        if compare_index < block.instructions_start {
            return None;
        }
        let compare = self.instruction_at(compare_index);
        Some((Comparison::from_opcode(compare.opcode)?, compare))
    }

    fn operand(&self, operand: u32) -> Result<Operand, NativeError> {
        let found = match Value(operand).as_argument() {
            Some(argument) => self.argument(argument),
            None => self.values.instructions.get(operand as usize).copied().flatten(),
        };
        found.ok_or_else(|| invalid("an operand without a value"))
    }

    fn integer_operands(&self, instruction: &Instruction) -> Result<IntegerOperands, NativeError> {
        let left = self.value(instruction.operands[0])?;
        let right = self.value(instruction.operands[1])?;
        Ok(IntegerOperands { value_type: instruction.type_word, left, right })
    }

    fn operand_optional(&self, operand: u32) -> Result<Option<Operand>, NativeError> {
        if operand == Value::NONE.0 {
            return Ok(None);
        }
        self.operand(operand).map(Some)
    }

    fn value(&self, operand: u32) -> Result<ValueId, NativeError> {
        self.operand(operand).map(|operand| operand.value)
    }

    /// The block argument whose type is at `argument` in `extra`.
    fn argument(&self, argument: u32) -> Option<Operand> {
        let block = self.source.argument_block(argument)? as usize;
        let position = argument - self.source.blocks[block].arguments_start;
        let index = self.values.argument_starts.get(block)? + position;
        let value = self.values.arguments.get(index as usize)?.value;
        let value_type = Type(*self.source.extra.get(argument as usize)?);
        Some(Operand { value, value_type })
    }

    /// Whether the one call that names the aggregate `value` gets the slot it lies in and no copy.
    fn is_passed_without_copy(&self, value: Value) -> bool {
        value.as_instruction().is_some_and(|index| self.passed_without_copy.binary_search(&index).is_ok())
    }

    /// Where the edges into `block` pass its arguments.
    fn block_arguments(&self, block: u32) -> &[BlockArgument] {
        let start = self.values.argument_starts.get(block as usize).map_or(0, |start| *start as usize);
        let count = self.source.blocks.get(block as usize).map_or(0, |block| block.argument_count as usize);
        self.values.arguments.get(start..start + count).unwrap_or_default()
    }

    fn constant_required(&self, instruction: &Instruction) -> Result<Constant<'module>, NativeError> {
        self.source.constant(instruction.operands[0]).ok_or_else(|| invalid("a constant without its record"))
    }

    fn record_required(&self, instruction: &Instruction) -> Result<&'module [u32], NativeError> {
        self.source.record(instruction).ok_or_else(|| invalid("an instruction without its record"))
    }

    fn list_required(&self, list: u32) -> Result<&'module [u32], NativeError> {
        self.source.list(list).ok_or_else(|| invalid("a call without arguments"))
    }

    fn layout_required(&self, aggregate: Type) -> Result<&'module Layout, NativeError> {
        self.source.layout(aggregate).ok_or_else(|| invalid("an aggregate without a layout"))
    }

    fn field_required(&self, layout: &Layout, index: u32) -> Result<Field, NativeError> {
        self.source.field(layout, index).ok_or_else(|| invalid("a field out of its layout"))
    }

    fn size_align_required(&self, sized: Type) -> Result<(u64, u32), NativeError> {
        self.source.size_align(sized).ok_or_else(|| invalid("a slot or an element without a size"))
    }

    fn valid_ranges_required(&self, load: &Instruction) -> Result<Vec<(u128, u128)>, NativeError> {
        self.source.valid_ranges(load).ok_or_else(|| invalid("a load without its ranges"))
    }

    fn trap_kind_required(&self, instruction: &Instruction) -> Result<TrapKind, NativeError> {
        let (kind, _) = self.source.trap(instruction).ok_or_else(|| invalid("a trap without its kind"))?;
        Ok(kind)
    }

    fn edges_required(&self, terminator: &Instruction) -> Result<Vec<Edge<'module>>, NativeError> {
        self.source.edges(terminator).ok_or_else(|| invalid("a terminator without its edges"))
    }

    fn switch_values_required(&self, switch: &Instruction) -> Result<Vec<u128>, NativeError> {
        self.source.switch_values(switch).ok_or_else(|| invalid("a switch without its cases"))
    }
}

/// An instruction's operand as LLVM holds it, and its IR type.
#[derive(Clone, Copy)]
struct Operand {
    value: ValueId,
    value_type: Type,
}

/// A block argument's value and where an edge passes it, `None` for a function's parameter.
struct BlockArgument {
    value: ValueId,
    slot: Option<ArgumentId>,
}

const _: () = assert!(size_of::<BlockArgument>() == 12);

/// Integer arithmetic whose row gives the exact result or says that it does not fit.
#[derive(Clone, Copy)]
enum ExactArithmetic {
    Add,
    Subtract,
    Multiply,
}

#[derive(Clone, Copy)]
enum Comparison {
    Equal,
    NotEqual,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
}

impl Comparison {
    fn from_opcode(opcode: Opcode) -> Option<Self> {
        const COMPARISONS: [(Opcode, Comparison); 6] = [
            (Opcode::Equal, Comparison::Equal),
            (Opcode::NotEqual, Comparison::NotEqual),
            (Opcode::CompareLess, Comparison::Less),
            (Opcode::CompareLessEqual, Comparison::LessOrEqual),
            (Opcode::CompareGreater, Comparison::Greater),
            (Opcode::CompareGreaterEqual, Comparison::GreaterOrEqual),
        ];
        COMPARISONS.iter().find(|(compare, _)| *compare == opcode).map(|(_, comparison)| *comparison)
    }

    /// The one that holds where this one does not, of integers.
    fn negated(self) -> Self {
        match self {
            Self::Equal => Self::NotEqual,
            Self::NotEqual => Self::Equal,
            Self::Less => Self::GreaterOrEqual,
            Self::LessOrEqual => Self::Greater,
            Self::Greater => Self::LessOrEqual,
            Self::GreaterOrEqual => Self::Less,
        }
    }
}

struct IntegerOperands {
    value_type: Type,
    left: ValueId,
    right: ValueId,
}

/// The wrapped result of an exact row and an `i1`, one per lane, true when the exact result does not fit.
struct CheckedResult {
    wrapped: ValueId,
    overflows: ValueId,
}

/// Where a division has no value, an `i1` for each lane.
struct DivisionFaults {
    /// The divisor is zero.
    by_zero: ValueId,
    /// The minimum is divided by minus one, for a signed class.
    overflows: Option<ValueId>,
}

/// An aggregate a tail call writes over the function's own `parameter`.
struct ParameterWrite<'module> {
    parameter: ValueId,
    from: ValueId,
    layout: &'module Layout,
}

/// A case of a `switch`: its value and the block it goes to.
struct SwitchCase {
    value: u128,
    target: BlockId,
}

/// What a store does with the bytes after a vector's third lane.
#[derive(Clone, Copy, PartialEq, Eq)]
enum VectorTail {
    /// Writes them as zeros, R-045.
    Zeroed,
    /// Leaves them, since another field lies there.
    Kept,
}

/// The cases of a `switch` a run of compares equal tells apart before the search halves them.
const SWITCH_RUN_MAX: usize = 4;

pub(crate) fn invalid(message: &str) -> NativeError {
    NativeError { message: format!("verified IR broke a rule codegen relies on: {message}") }
}

/// What a row that gives no value returns to `instruction_write`.
fn no_value((): ()) -> Option<ValueId> {
    None
}

// ------------------------------------------------------------------------------ LLVM types and the calling convention

/// The width of the integer LLVM holds a value of `class` in: its bytes', so a `b1` is an `i8` of 0 or 1, R-294. An
/// `i1` lives only between a compare and its branch or its byte, combined with others by `and`, `or`, `xor` and
/// `select` on the way.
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

/// A function's LLVM parameters and result.
#[derive(Clone, PartialEq, Eq, Default)]
struct LlvmSignature {
    parameters: Vec<ValueType>,
    result: Option<ValueType>,
}

impl LlvmSignature {
    /// Makes it the one nya's calling convention gives a function returning `result` and taking `parameters`: the
    /// hidden parameters first, R-315, and an 8- or 16-bit class as `i32`. A `call_c` passes no hidden parameter.
    fn fill<Parameters>(&mut self, result: Type, parameters: Parameters)
    where
        Parameters: Iterator<Item = Type>,
    {
        self.parameters.clear();
        self.parameters.resize(hidden_parameter_count(result) as usize, ValueType::Pointer);
        self.parameters.extend(parameters.map(convention_type));
        self.result = direct_result_type(result, convention_type);
    }
}

fn convention_signature<Parameters>(result: Type, parameters: Parameters) -> LlvmSignature
where
    Parameters: Iterator<Item = Type>,
{
    let mut signature = LlvmSignature::default();
    signature.fill(result, parameters);
    signature
}

/// How many LLVM parameters a nya function has before its own: the context pointer, R-315, then, for an aggregate or a
/// vector result, the address it is written to.
fn hidden_parameter_count(result: Type) -> u32 {
    1 + u32::from(is_returned_by_address(result))
}

/// The LLVM result of a call returning `result`, `result_type` its type when it is a scalar: none for `void` and for
/// one the caller's stack slot receives through the result address.
fn direct_result_type(result: Type, result_type: impl Fn(Type) -> ValueType) -> Option<ValueType> {
    (!result.is_void() && !is_returned_by_address(result)).then(|| result_type(result))
}

/// Whether a result is written to the address the caller passes: an aggregate's, and a vector's, since the registers a
/// vector returns in differ by target and LLVM refuses a `musttail` call whose result fits none, R-390.
fn is_returned_by_address(result: Type) -> bool {
    result.as_layout().is_some() || result.as_vector().is_some()
}

/// The least width of an integer in a nya prototype: FastISel lowers no narrower parameter on `x86_64` and no narrower
/// result on `aarch64`, so an 8- or 16-bit class is widened by its sign at the call or the return and truncated on the
/// other side, R-294.
const CONVENTION_BITS_MIN: u32 = 32;

/// The class of an integer or boolean narrower than its place in a nya prototype; an `f16` crosses as itself.
fn convention_widened_class(value_type: Type) -> Option<Class> {
    let is_narrow =
        |class: &Class| (class.is_integer() || class.is_boolean()) && value_bits(*class) < CONVENTION_BITS_MIN;
    value_type.as_class().filter(is_narrow)
}

/// The LLVM type a value of an IR type has as a nya parameter or result.
fn convention_type(passed: Type) -> ValueType {
    if convention_widened_class(passed).is_some() {
        return ValueType::Integer(CONVENTION_BITS_MIN);
    }
    value_type(passed)
}

/// An `i1` true when a lane of `failed` is set below every set lane of `other`, two `i1` or two vectors of `lanes`.
fn lane_fails_before(
    writer: &mut ModuleWriter<'_>,
    failed: ValueId,
    other: ValueId,
    lanes: u32,
) -> Result<ValueId, NativeError> {
    if lanes == 1 {
        return Ok(failed);
    }
    let mask = ValueType::Integer(lanes);
    let failed = writer.bit_cast(failed, mask)?;
    let other = writer.bit_cast(other, mask)?;
    let zero = writer.integer_constant(lanes, 0)?;
    let ones = writer.integer_constant(lanes, u128::MAX)?;
    // The bits below the lowest one of `other`, every bit when it has none: `(other - 1) & !other`.
    let decremented = writer.integer_binary(IntegerOperation::Add, other, ones)?;
    let inverted = writer.integer_binary(IntegerOperation::Xor, other, ones)?;
    let below = writer.integer_binary(IntegerOperation::And, decremented, inverted)?;
    let failed_below = writer.integer_binary(IntegerOperation::And, failed, below)?;
    writer.compare(Predicate::NotEqual, failed_below, zero)
}

/// The checked operation of an integer row over lanes of class `lane`.
fn overflow_operation(arithmetic: ExactArithmetic, lane: Class) -> OverflowOperation {
    let is_signed = lane.is_signed();
    match arithmetic {
        ExactArithmetic::Add if is_signed => OverflowOperation::AddSigned,
        ExactArithmetic::Add => OverflowOperation::AddUnsigned,
        ExactArithmetic::Subtract if is_signed => OverflowOperation::SubtractSigned,
        ExactArithmetic::Subtract => OverflowOperation::SubtractUnsigned,
        ExactArithmetic::Multiply if is_signed => OverflowOperation::MultiplySigned,
        ExactArithmetic::Multiply => OverflowOperation::MultiplyUnsigned,
    }
}

/// The predicate of an integer compare.
fn predicate(comparison: Comparison, is_signed: bool) -> Predicate {
    match comparison {
        Comparison::Equal => Predicate::Equal,
        Comparison::NotEqual => Predicate::NotEqual,
        Comparison::Less if is_signed => Predicate::LessSigned,
        Comparison::Less => Predicate::LessUnsigned,
        Comparison::LessOrEqual if is_signed => Predicate::LessOrEqualSigned,
        Comparison::LessOrEqual => Predicate::LessOrEqualUnsigned,
        Comparison::Greater if is_signed => Predicate::GreaterSigned,
        Comparison::Greater => Predicate::GreaterUnsigned,
        Comparison::GreaterOrEqual if is_signed => Predicate::GreaterOrEqualSigned,
        Comparison::GreaterOrEqual => Predicate::GreaterOrEqualUnsigned,
    }
}

/// An ordered compare of floats, false for a NaN; `not_equal` alone is then true, R-042.
fn float_compare(comparison: Comparison) -> FloatCompare {
    match comparison {
        Comparison::Equal => FloatCompare::Equal,
        Comparison::NotEqual => FloatCompare::NotEqual,
        Comparison::Less => FloatCompare::Less,
        Comparison::LessOrEqual => FloatCompare::LessOrEqual,
        Comparison::Greater => FloatCompare::Greater,
        Comparison::GreaterOrEqual => FloatCompare::GreaterOrEqual,
    }
}

fn atomic_update(word: u32) -> Result<AtomicUpdate, NativeError> {
    match AtomicOperation::from_word(word) {
        Some(AtomicOperation::Exchange) => Ok(AtomicUpdate::Exchange),
        Some(AtomicOperation::Add) => Ok(AtomicUpdate::Add),
        Some(AtomicOperation::Subtract) => Ok(AtomicUpdate::Subtract),
        Some(AtomicOperation::BitAnd) => Ok(AtomicUpdate::And),
        Some(AtomicOperation::BitOr) => Ok(AtomicUpdate::Or),
        Some(AtomicOperation::BitXor) => Ok(AtomicUpdate::Xor),
        None => Err(invalid("an atomic of no operation")),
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

/// P4 brings it. LLVM's ORC JIT inside the compiler's own process, R-069: the native path of R-274's macros and of
/// R-345's tier-up, one `TargetMachine` per worker thread and no compile threads of its own. Each added module is one
/// ORC module.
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
        let parts = module_split(Arc::new(module), 0);
        let generated =
            part_generate(&parts[0], &PartSharing::default(), &options, None, false).expect("the part generates");
        assert_eq!(generated.object.function_count, 3);
        assert_eq!(generated.functions, 5);
    }

    #[test]
    fn small_module_is_one_part_under_its_name() {
        let parts = module_split(module_with(3), 0);
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].name, "unit");
        assert_eq!(parts[0].functions(), [0, 1, 2]);
    }

    #[test]
    fn large_module_splits_in_symbol_order() {
        let parts = module_split(module_with(MODULE_FUNCTIONS_MAX * 2 + 1), 0);
        let names: Vec<&str> = parts.iter().map(|part| part.name.as_str()).collect();
        assert_eq!(names, ["unit.0", "unit.1", "unit.2"]);
        assert!(parts.iter().all(|part| part.functions().len() <= MODULE_FUNCTIONS_MAX));
        assert_eq!(parts[2].functions(), [(MODULE_FUNCTIONS_MAX * 2) as u32]);
    }

    #[test]
    fn part_names_sort_in_part_order_past_ten_parts() {
        let parts = module_split(module_with(MODULE_FUNCTIONS_MAX * 11 + 1), 0);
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
