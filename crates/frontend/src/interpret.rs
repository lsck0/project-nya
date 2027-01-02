//! The compile time interpreter, COMPILER_SPEC, The compile time interpreter: a register bytecode compiled from the
//! checked bodies, `interpret/bytecode.rs`, run here over frames, registers and allocations on the heap,
//! `interpret/memory.rs`, by a loop that never calls itself, so compile time recursion uses no thread stack.
//!
//! One evaluation is one call of a function on arguments. It counts a step at every call and every loop back edge and
//! the bytes its arena holds against the budgets of R-080, and fails with its call stack where a budget ends, where
//! run time code would trap, R-121, or where it reaches what cannot run while compiling, R-077. A call's result
//! answers a later call of the same evaluation with equal arguments, by their canonical encoding, R-289, and charges
//! what the first one did, so a budget never depends on what was remembered. A failure is position-free, each of its
//! call sites a byte of its declaration's copy; `failure_diagnostic` places it in the program's files.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use harness::intern::NameId;
use harness::log::Level;

use crate::check::{Db, Members, Type, TypeKey, constant_type, is_named_constant, members_of};
use crate::database::{self as queries, Instance, declaration_name, instance_index};
use crate::lang::{Intrinsic, Scalar, TrapKind};
use crate::layout::type_layout;

mod bytecode;
mod entries;
mod interning;
mod memory;
mod report;
mod scalar;

pub use bytecode::{Bytecode, Instruction, Opcode, bytecode_build};
pub(crate) use entries::{
    Asking, BodyAsks, EntryAnswer, NestedEvaluation, Subject, body_asks, body_asks_set, circle_give_up, count_foresee,
    entry_begin, entry_end, is_circle_given_up, is_circle_met, is_circular, is_foreseeing, is_wanting, refusal_take,
    table_follow, value_foresee,
};
pub use entries::{EntryRefusal, EntryTable};
pub use interning::value_intern;
use memory::{Arena, FRAME_COST, Frame, REGISTER_COST, Register, Storage, is_beside_others};
pub use memory::{Class, EvaluationGivenUp, LargePermit, Object, PermitScope, Pointer, Value};
pub use report::{FileDiagnostic, cycle_diagnostic, failure_diagnostic};
use scalar::{integer_operate, lane_index, operate};

/// The bits a scalar intrinsic over two operands gives as the interpreter computes them, `None` where it traps.
pub(crate) fn intrinsic_operate(intrinsic: Intrinsic, left: u128, right: u128) -> Option<u128> {
    let opcode = bytecode::opcode_of(intrinsic.operation);
    operate(opcode, intrinsic.operand, intrinsic.target, [0, left, right]).ok()
}

// ------------------------------------------------------------------------------------------------- what a run gives

/// A budget of one evaluation, R-080.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Budget {
    Steps,
    Bytes,
}

/// How far an evaluation may go.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Limits {
    pub steps: u64,
    pub bytes: u64,
}

impl Limits {
    /// Every build's: the 10^9 steps of R-080 and the 1 GB of COMPILER_SPEC's memory budgets.
    pub const BUILD: Limits = Limits { steps: 1_000_000_000, bytes: 1_000_000_000 };
}

/// Why an evaluation has no value, or stops for one: `Unwritten` is an access to the storage of a named constant, by its
/// index in the interpreter's table, which may have no bytes yet, and `Interpreter::constant_write` gives them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cause {
    Trap(TrapKind),
    Exceeded(Budget),
    /// It called this function, which cannot run while compiling, R-077.
    Unreachable(Instance),
    Address,
    /// Its value points into storage that ended, or, a constant's, at this path into such or to none, R-290.
    Dangling(Option<NameId>),
    /// Its value, a constant's, reaches a `*mut` at this path, R-290.
    Writable(NameId),
    /// It called this function or read this constant. The report is its own diagnostics, R-380, or the form of a later
    /// phase that `Database::file_check` gives beside them: a name only a pattern over a value binds, P6's, leaves its
    /// readers in error.
    Broken(Instance),
    /// It called a function whose body holds what only this phase checks: no error of the program, which the driver
    /// refuses with `Database::phase_awaited` once it has no other, R-380.
    Awaits(&'static str),
    /// It is a constant's that needs itself, R-198, whatever its other constants' are.
    NeedsItself,
    /// It read this constant, which has no value yet: no end, `ConstantRun` goes on from there.
    Unevaluated(Instance),
    Unwritten(u32),
}

/// A call or an operation being run: the byte of the declaration's copy it is at, and how many frames were there.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CallSite {
    pub instance: Instance,
    pub site: u32,
    pub count: u64,
}

const _: () = assert!(size_of::<CallSite>() == 16);

/// A failed evaluation: its cause and its call stack, innermost first, each site once at its innermost frame, so a
/// recursion of any depth is as long as the program has sites. Empty when no frame ran.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Failure {
    pub cause: Cause,
    pub calls: Vec<CallSite>,
    /// The first lane that trapped, of an operation over lanes, R-032.
    pub lane: Option<u32>,
}

/// What an evaluation gave, what it charged and whether it read a set of tagged declarations, whose value no type may
/// depend on, R-175.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Evaluation {
    pub outcome: Result<Value, Failure>,
    pub steps: u64,
    /// The most bytes its calls held at once, and what the literals and functions it named take.
    pub bytes: u64,
    pub reads_tagged: bool,
}

// ------------------------------------------------------------------------------------------------------ the program

/// What a function or a constant a body names is to the interpreter.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Code {
    Bytecode(Arc<Bytecode>),
    /// A constant's value, from an evaluation of its own, R-070.
    Constant(Arc<Evaluation>),
    /// A C function, which cannot run while compiling, R-077.
    Foreign,
    /// A function in error, or a constant without a value, `Cause::Broken`.
    Broken,
    /// A function whose body waits for this phase, `CheckedBody::waits_for`.
    Awaits(&'static str),
    /// A constant whose value is to be evaluated first, given only to a `ConstantRun`.
    Unevaluated,
}

/// Where an evaluation finds the functions it calls and the constants it reads, asked once each.
pub trait Functions {
    fn code(&self, instance: Instance) -> Code;
}

/// A function of the evaluation, or a constant it refers to, `is_unwritten` while its storage has no bytes.
struct Loaded {
    instance: Instance,
    code: Code,
    /// The first of `Interpreter::links` that is its callees'.
    links: u32,
    /// The first of `Interpreter::texts` that is its constants'.
    texts: u32,
    /// Its address, a constant's storage, once it is taken.
    address: Option<Register>,
    is_unwritten: bool,
    memo: Memo,
}

const _: () = assert!(size_of::<Loaded>() == 112);

/// The results of a function's calls, by the canonical encoding of their arguments.
#[derive(Default)]
struct Memo {
    results: BTreeMap<Vec<u8>, Remembered>,
    hits: u64,
    /// Lookups that found nothing, and calls whose arguments or result are none to remember by.
    misses: u64,
}

impl Memo {
    /// Whether looking up still pays, `MEMO_MISSES_MAX`.
    fn is_useful(&self) -> bool {
        self.misses <= MEMO_MISSES_MAX + 4 * self.hits
    }
}

/// A call's result and what it charged, which a hit charges again, R-080.
struct Remembered {
    value: Value,
    steps: u64,
    bytes: u64,
}

/// The fewest steps a call charged for its result to be remembered: below it a lookup costs what running does.
const MEMO_STEPS_MIN: u64 = 256;
/// The most bytes of arguments and of a result remembered, and the most results of one evaluation.
const MEMO_BYTES_MAX: u64 = 1024;
const MEMO_RESULTS_MAX: u64 = 1 << 16;
/// A function whose lookups miss this often, and four times as often as they hit, is no longer looked up.
const MEMO_MISSES_MAX: u64 = 1024;
/// How often a running evaluation asks whether its revision was cancelled, in steps, R-081.
const CANCELLATION_STEPS: u64 = 4096;

const LINK_NONE: u32 = u32::MAX;

struct Interpreter<'run> {
    db: Db<'run>,
    functions: &'run dyn Functions,
    limits: Limits,
    loaded: Vec<Loaded>,
    /// Each loaded function, by its instance's index.
    indices: BTreeMap<u32, u32>,
    /// Each callee's place in `loaded`, `LINK_NONE` until its first call.
    links: Vec<u32>,
    /// Each constant's storage, once it is read.
    texts: Vec<Option<Register>>,
    reads_tagged: bool,
    arena: Arena,
    steps: u64,
    /// The steps at which the budget or the revision is looked at next.
    stop: u64,
    frames_peak: u64,
    remembered: u64,
    memo_hits: u64,
    failed_lane: Option<u32>,
}

const _: () = assert!(size_of::<Option<Register>>() == 32);

/// How control leaves a frame.
enum Transfer {
    Call { function: u32, window: u32 },
    Tail { window: u32, owned: u32 },
    Return,
}

/// Calls a function on arguments, `Value`s side by side as `arguments_join` lays them.
pub fn evaluate(
    db: Db<'_>,
    functions: &dyn Functions,
    instance: Instance,
    arguments: &Value,
    limits: Limits,
) -> Evaluation {
    let _span = harness::probe!("interpret");
    harness::log!(Level::Debug, "interpret", text = declaration_name(db, instance.declaration(db)));
    let mut interpreter = Interpreter::new(db, functions, limits);
    let function = interpreter.load(instance);
    let outcome = interpreter.call_run(function, arguments);
    interpreter.evaluation(outcome)
}

/// The evaluation of a constant, R-070, which can be suspended at each read of another constant and go on later.
pub struct ConstantRun<'run> {
    interpreter: Interpreter<'run>,
    constant: Instance,
    /// The constant's body in `Interpreter::loaded`, under no instance: no call of the evaluation reaches it.
    body: u32,
    written: Type,
    has_begun: bool,
}

/// How far a constant's evaluation came.
pub enum Progress {
    Ended(Evaluation),
    /// It read a constant or called a function that was `Code::Unevaluated`.
    Suspended(Instance),
}

/// That a constant's evaluation read another constant without a value or called a function without code, and the calls
/// it was in.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Need {
    pub constant: Instance,
    pub needed: Instance,
    pub calls: Vec<CallSite>,
}

impl<'run> ConstantRun<'run> {
    /// `code` is that of the constant's body, `written` the constant's type.
    pub fn new(
        db: Db<'run>,
        functions: &'run dyn Functions,
        constant: Instance,
        code: Code,
        written: Type,
        limits: Limits,
    ) -> Self {
        harness::log!(Level::Debug, "interpret", text = declaration_name(db, constant.declaration(db)));
        let mut interpreter = Interpreter::new(db, functions, limits);
        let body = interpreter.load_code(constant, code);
        Self { interpreter, constant, body, written, has_begun: false }
    }

    /// Runs until the evaluation ends or reads a constant that is not evaluated yet.
    pub fn advance(&mut self) -> Progress {
        let _span = harness::probe!("interpret");
        let outcome = self.value();
        if let Err(Cause::Unevaluated(needed)) = outcome {
            return Progress::Suspended(needed);
        }
        Progress::Ended(self.interpreter.evaluation(outcome))
    }

    /// The read of `needed` that the evaluation is suspended at.
    pub fn need(&self, needed: Instance) -> Need {
        Need { constant: self.constant, needed, calls: self.interpreter.call_sites() }
    }

    /// The constant's value as it is interned, R-290.
    fn value(&mut self) -> Result<Value, Cause> {
        // What an import gives a parameter of a scope line is a value already, R-229.
        if let Code::Constant(given) = &self.interpreter.loaded[self.body as usize].code {
            self.interpreter.reads_tagged = given.reads_tagged;
            return Ok(evaluation_value(given).clone());
        }
        if !self.has_begun {
            self.has_begun = true;
            self.interpreter.call_begin(self.body, None)?;
        }
        self.interpreter.run()?;
        // It may point into storage that ended, which `value_intern` reports with its path.
        let value = self.interpreter.call_result(self.body, true)?;
        value_intern(self.interpreter.db, self.written, value)
    }

    /// Gives the constant the evaluation is suspended at its value, `Code::Constant`, or none, `Code::Broken`, and the
    /// function its code; the read or the call runs again.
    pub fn needed_give(&mut self, needed: Instance, code: Code) {
        let function = self.interpreter.load(needed);
        self.interpreter.code_set(function, code);
        self.interpreter.instruction_repeat();
    }
}

/// The value of an evaluation that a reader was given.
fn evaluation_value(evaluation: &Evaluation) -> &Value {
    evaluation.outcome.as_ref().expect("a constant without a value is `Broken`")
}

/// The offset of each of a call's arguments in the value that holds them all.
fn argument_offsets(classes: &[Class]) -> impl Iterator<Item = u64> {
    let mut end = 0u64;
    classes.iter().map(move |class| {
        let offset = end.next_multiple_of(memory::ROOT_ALIGN as u64);
        end = offset + class.size();
        offset
    })
}

/// The size of the value that holds all of a call's arguments.
fn arguments_size(classes: &[Class]) -> u64 {
    argument_offsets(classes).last().unwrap_or(0) + classes.last().map_or(0, |class| class.size())
}

/// One value of a call's arguments, each its bytes with `None` where one is unwritten; `None` when they are not of the
/// function's parameters' sizes.
pub fn arguments_join(bytecode: &Bytecode, arguments: &[Vec<Option<u8>>]) -> Option<Value> {
    let sizes = bytecode.parameters.iter().map(|class| class.size());
    if !sizes.eq(arguments.iter().map(|argument| argument.len() as u64)) {
        return None;
    }
    let mut object = Object::unwritten(arguments_size(&bytecode.parameters) as usize);
    for (offset, argument) in argument_offsets(&bytecode.parameters).zip(arguments) {
        for (at, byte) in (offset as usize..).zip(argument) {
            if let Some(byte) = byte {
                object.bytes[at] = *byte;
                object.mark(at, at + 1, true);
            }
        }
    }
    Some(Value::new(vec![object]))
}

impl<'run> Interpreter<'run> {
    fn new(db: Db<'run>, functions: &'run dyn Functions, limits: Limits) -> Self {
        Self {
            db,
            functions,
            limits,
            loaded: Vec::new(),
            indices: BTreeMap::new(),
            links: Vec::new(),
            texts: Vec::new(),
            reads_tagged: false,
            arena: Arena::new(limits.bytes, queries::target(db)),
            steps: 0,
            stop: 0,
            frames_peak: 0,
            remembered: 0,
            memo_hits: 0,
            failed_lane: None,
        }
    }

    /// The evaluation that ended with an outcome, and its counters.
    fn evaluation(&self, outcome: Result<Value, Cause>) -> Evaluation {
        let bytes = self.arena.live_max + self.arena.interned;
        harness::counter!("interpret.steps", self.steps);
        harness::counter!("interpret.bytes_peak", bytes);
        harness::counter!("interpret.frames_peak", self.frames_peak);
        harness::counter!("interpret.memo_hits", self.memo_hits);
        let outcome = outcome.map_err(|cause| Failure { cause, calls: self.call_sites(), lane: self.failed_lane });
        Evaluation { outcome, steps: self.steps, bytes, reads_tagged: self.reads_tagged }
    }

    fn call_run(&mut self, function: u32, arguments: &Value) -> Result<Value, Cause> {
        self.call_begin(function, Some(arguments))?;
        self.run()?;
        self.call_result(function, false)
    }

    /// Lays the arguments of the evaluation's own call, `None` for a call without any, into its window and begins the
    /// call.
    fn call_begin(&mut self, function: u32, arguments: Option<&Value>) -> Result<(), Cause> {
        let bytecode = self.bytecode(function)?;
        let size = arguments_size(&bytecode.parameters);
        let given_size = arguments.map_or(0, |arguments| arguments.bytes().len() as u64);
        assert_eq!(given_size, size, "the arguments are laid out as the parameters");
        self.arena.registers.resize(bytecode.parameters.len() + 1, Register::default());
        if let Class::Aggregate(size) = bytecode.result {
            self.arena.registers[bytecode::RESULT as usize] = self.arena.allocate(size)?;
        }
        // A parameter without bytes reads nothing of the value.
        let root = match arguments {
            Some(arguments) if size > 0 => self.value_write(arguments, Storage::Call)?,
            _ => Register::default(),
        };
        let offsets = argument_offsets(&bytecode.parameters);
        for (index, (&class, offset)) in bytecode.parameters.iter().zip(offsets).enumerate() {
            self.arena.registers[index + 1] = match class {
                Class::Nothing => continue,
                Class::Scalar(size) => Register(self.arena.load(root, offset, u64::from(size))?),
                Class::Pointer(_) => self.arena.load_pointer(root, offset)?,
                Class::Aggregate(size) => {
                    let storage = self.arena.allocate(size)?;
                    if size > 0 {
                        self.arena.copy(storage, root.step(offset), size)?;
                    }
                    storage
                }
            };
        }
        self.call(function, 0)
    }

    /// What the evaluation's own call returned; `ended` lets it point into storage that ended, as `Arena::value_read`.
    fn call_result(&self, function: u32, ended: bool) -> Result<Value, Cause> {
        let result = (self.bytecode(function)?.result, self.arena.registers[bytecode::RESULT as usize]);
        let value = self.value_read(&[result], u64::MAX, ended)?;
        Ok(value.expect("a value of any size is read"))
    }

    /// Writes a value into the arena, loading the functions it names. A constant it names gets its storage alone.
    fn value_write(&mut self, value: &Value, storage: Storage) -> Result<Register, Cause> {
        let mut objects = self.arena.objects_write(value, storage)?;
        for (object, register) in value.objects().iter().zip(&mut objects) {
            if let Some(instance) = object.function {
                let named = self.load(instance);
                *register = self.address_of(named)?;
            }
        }
        self.arena.pointers_write(value, &objects)?;
        Ok(objects[0])
    }

    /// Gives a named constant its bytes at the first access to them, a `memory` trap where it has them or where the
    /// storage is a function's: the access was outside it. What its value refers to gets none yet, so a description is
    /// read without those of the types it names, and one in a circle as any other.
    #[cold]
    fn constant_write(&mut self, constant: u32) -> Result<(), Cause> {
        let loaded = &self.loaded[constant as usize];
        let Some(address) = loaded.address.filter(|_| loaded.is_unwritten) else {
            return Err(Cause::Trap(TrapKind::Memory));
        };
        if loaded.code == Code::Unevaluated {
            let code = self.functions.code(loaded.instance);
            self.code_set(constant, code);
        }
        let evaluation = self.constant_evaluation(constant)?;
        self.loaded[constant as usize].is_unwritten = false;
        self.value_write(evaluation_value(&evaluation), Storage::Constant(address))?;
        Ok(())
    }

    /// The evaluation of a constant that is to be read, or why it has no value.
    fn constant_evaluation(&mut self, constant: u32) -> Result<Arc<Evaluation>, Cause> {
        let loaded = &self.loaded[constant as usize];
        match &loaded.code {
            Code::Constant(evaluation) => {
                self.reads_tagged |= evaluation.reads_tagged;
                Ok(Arc::clone(evaluation))
            }
            Code::Broken => Err(Cause::Broken(loaded.instance)),
            Code::Unevaluated => Err(Cause::Unevaluated(loaded.instance)),
            Code::Awaits(phase) => Err(Cause::Awaits(phase)),
            Code::Bytecode(_) | Code::Foreign => panic!("a function is called, never read"),
        }
    }

    fn value_read(&self, parts: &[(Class, Register)], bytes_max: u64, ended: bool) -> Result<Option<Value>, Cause> {
        self.arena.value_read(parts, bytes_max, ended, |function| self.loaded[function as usize].instance)
    }

    // --------------------------------------------------------------------------------------------------- functions

    /// The function's place in `loaded`. The value of a named constant is asked for once it is read.
    fn load(&mut self, instance: Instance) -> u32 {
        let index = instance_index(instance);
        if let Some(&function) = self.indices.get(&index) {
            return function;
        }
        let is_named = is_named_constant(self.db, instance.declaration(self.db));
        let code = if is_named { Code::Unevaluated } else { self.functions.code(instance) };
        let function = self.load_code(instance, code);
        self.loaded[function as usize].is_unwritten = is_named;
        self.indices.insert(index, function);
        function
    }

    fn load_code(&mut self, instance: Instance, code: Code) -> u32 {
        let function = self.loaded.len() as u32;
        let code_none = Code::Unevaluated;
        self.loaded.push(Loaded {
            instance,
            code: code_none,
            links: 0,
            texts: 0,
            address: None,
            is_unwritten: false,
            memo: Memo::default(),
        });
        self.code_set(function, code);
        function
    }

    /// Gives a loaded function its code, and its places among the links and the texts.
    fn code_set(&mut self, function: u32, code: Code) {
        let loaded = &mut self.loaded[function as usize];
        if let Code::Bytecode(bytecode) = &code {
            (loaded.links, loaded.texts) = (self.links.len() as u32, self.texts.len() as u32);
            self.links.resize(self.links.len() + bytecode.callees.len(), LINK_NONE);
            self.texts.resize(self.texts.len() + bytecode.texts.len(), None);
        }
        loaded.code = code;
    }

    /// The function's bytecode, or why it does not run.
    fn bytecode(&self, function: u32) -> Result<Arc<Bytecode>, Cause> {
        let loaded = &self.loaded[function as usize];
        match &loaded.code {
            Code::Bytecode(bytecode) => Ok(Arc::clone(bytecode)),
            Code::Foreign => Err(Cause::Unreachable(loaded.instance)),
            Code::Constant(_) => panic!("a constant is read, never called"),
            Code::Unevaluated => Err(Cause::Unevaluated(loaded.instance)),
            Code::Broken => Err(Cause::Broken(loaded.instance)),
            Code::Awaits(phase) => Err(Cause::Awaits(phase)),
        }
    }

    /// The function a callee of `caller` is.
    fn link(&mut self, caller: u32, bytecode: &Bytecode, callee: u32) -> u32 {
        let slot = (self.loaded[caller as usize].links + callee) as usize;
        if self.links[slot] == LINK_NONE {
            self.links[slot] = self.load(bytecode.callees[callee as usize]);
        }
        self.links[slot]
    }

    /// The address of a function, or of a constant's storage, one for the whole evaluation.
    fn address_of(&mut self, function: u32) -> Result<Register, Cause> {
        let loaded = &self.loaded[function as usize];
        if let Some(address) = loaded.address {
            return Ok(address);
        }
        let address = if loaded.is_unwritten {
            let written = constant_type(self.db, loaded.instance).expect("a named constant has a type");
            self.arena.allocate_constant(type_layout(self.db, written).size, function)?
        } else if matches!(loaded.code, Code::Bytecode(_) | Code::Foreign) {
            self.arena.allocate_function(function)?
        } else {
            let evaluation = self.constant_evaluation(function)?;
            self.value_write(evaluation_value(&evaluation), Storage::Program)?
        };
        self.loaded[function as usize].address = Some(address);
        Ok(address)
    }

    /// The storage of a constant, one for the whole evaluation.
    fn text(&mut self, function: u32, bytecode: &Bytecode, text: u32) -> Result<Register, Cause> {
        let slot = (self.loaded[function as usize].texts + text) as usize;
        if let Some(address) = self.texts[slot] {
            return Ok(address);
        }
        let [start, end] = bytecode.texts[text as usize];
        let address = self.arena.bytes_write(&bytecode.text[start as usize..end as usize])?;
        self.texts[slot] = Some(address);
        Ok(address)
    }

    // -------------------------------------------------------------------------------------------------------- calls

    /// Counts steps, stopping at the budget, and asks every `CANCELLATION_STEPS` whether to go on, R-081.
    #[inline]
    fn step(&mut self, steps: u64) -> Result<(), Cause> {
        self.steps += steps;
        if self.steps >= self.stop { self.step_stop() } else { Ok(()) }
    }

    #[cold]
    fn step_stop(&mut self) -> Result<(), Cause> {
        if self.steps > self.limits.steps {
            self.steps = self.limits.steps;
            return Err(Cause::Exceeded(Budget::Steps));
        }
        self.db.unwind_if_revision_cancelled();
        self.stop = (self.steps + CANCELLATION_STEPS).min(self.limits.steps.saturating_add(1));
        Ok(())
    }

    /// Begins a call whose window, its arguments in place, starts at a register, or answers it from the memo.
    fn call(&mut self, function: u32, window: u32) -> Result<(), Cause> {
        let bytecode = self.bytecode(function)?;
        let (steps, live, peak) = (self.steps, self.arena.live, self.arena.peak);
        if bytecode.memoizable && self.recall(function, &bytecode, window)? {
            return Ok(());
        }
        self.step(1)?;
        self.arena.peak = live;
        if let Err(cause) = self.arena.charge(frame_cost(&bytecode)) {
            self.arena.peak = peak;
            return Err(cause);
        }
        let end = window as usize + bytecode.registers as usize;
        if self.arena.registers.len() < end {
            self.arena.registers.resize(end, Register::default());
        }
        let owned = self.arena.owned_count();
        self.arena.frames.push(Frame {
            function,
            cursor: 0,
            window,
            owned,
            arguments: owned,
            replaced: false,
            names_context: bytecode.names_context,
            steps,
            live,
            peak,
        });
        self.frames_peak = self.frames_peak.max(self.arena.frames.len() as u64);
        Ok(())
    }

    /// Ends the running call, remembering its result when it was worth it.
    fn call_return(&mut self, bytecode: &Bytecode) -> Result<(), Cause> {
        let Some(&frame) = self.arena.frames.last() else { return Ok(()) };
        let charged = self.steps - frame.steps;
        let is_repeatable = bytecode.memoizable && !frame.replaced && !frame.names_context;
        if is_repeatable && charged >= MEMO_STEPS_MIN && self.remembered < MEMO_RESULTS_MAX {
            self.remember(&frame, bytecode, charged);
        }
        self.arena.release(frame.arguments, self.arena.owned_count());
        self.arena.live -= frame_cost(bytecode);
        self.arena.peak = self.arena.peak.max(frame.peak);
        self.arena.frames.pop();
        if let Some(caller) = self.arena.frames.last_mut() {
            caller.names_context |= frame.names_context;
        }
        Ok(())
    }

    /// Runs the function again in the running frame's place, its arguments at `window`, R-390.
    fn tail_call(&mut self, bytecode: &Bytecode, window: u32, owned: u32) -> Result<(), Cause> {
        self.step(1)?;
        let Some(frame) = self.arena.frames.last_mut() else { return Ok(()) };
        (frame.cursor, frame.replaced) = (0, true);
        let (arguments, end) = (frame.arguments, frame.owned + owned);
        let first = frame.window as usize;
        let from = first + window as usize;
        self.arena.registers.copy_within(from + 1..from + 1 + bytecode.parameters.len(), first + 1);
        self.arena.release(arguments, end);
        let count = self.arena.owned_count();
        if let Some(frame) = self.arena.frames.last_mut() {
            frame.owned = count;
        }
        Ok(())
    }

    // --------------------------------------------------------------------------------------------------------- memo

    /// The canonical encoding of the arguments in a window, `None` when they are too large to remember by or reach
    /// storage that ended.
    fn arguments_key(&self, bytecode: &Bytecode, window: u32) -> Option<Vec<u8>> {
        let first = window as usize + 1;
        let registers = &self.arena.registers[first..first + bytecode.parameters.len()];
        let parts: Vec<(Class, Register)> =
            bytecode.parameters.iter().copied().zip(registers.iter().copied()).collect();
        let value = self.value_read(&parts, MEMO_BYTES_MAX, false).ok()??;
        // The key never leaves this evaluation, so a function's place in the program names it.
        Some(value.encode(|function| instance_index(function).to_string()))
    }

    /// Answers a call from the memo, charging what its first run did; one that would pass a budget runs instead, so
    /// it fails where it would without the memo.
    fn recall(&mut self, function: u32, bytecode: &Bytecode, window: u32) -> Result<bool, Cause> {
        let memo = &self.loaded[function as usize].memo;
        if memo.results.is_empty() || !memo.is_useful() {
            return Ok(false);
        }
        let key = self.arguments_key(bytecode, window);
        let memo = &mut self.loaded[function as usize].memo;
        let Some(found) = key.and_then(|key| memo.results.get(&key)) else {
            memo.misses += 1;
            return Ok(false);
        };
        let (steps, bytes) = (found.steps, self.arena.live.saturating_add(found.bytes));
        if self.steps + steps > self.limits.steps || bytes.saturating_add(self.arena.interned) > self.arena.budget {
            return Ok(false);
        }
        memo.hits += 1;
        let first = window as usize;
        let destination = self.arena.registers[first];
        match bytecode.result {
            Class::Aggregate(_) => self.arena.value_store(destination, &found.value)?,
            _ => {
                let mut bits = [0; 16];
                bits[..found.value.bytes().len()].copy_from_slice(found.value.bytes());
                self.arena.registers[first] = Register(u128::from_le_bytes(bits));
            }
        }
        self.memo_hits += 1;
        self.arena.peak_raise(bytes);
        self.step(steps)?;
        Ok(true)
    }

    fn remember(&mut self, frame: &Frame, bytecode: &Bytecode, steps: u64) {
        if !self.loaded[frame.function as usize].memo.is_useful() {
            return;
        }
        let result = (bytecode.result, self.arena.registers[frame.window as usize]);
        let key = self.arguments_key(bytecode, frame.window);
        let found = key.zip(self.value_read(&[result], MEMO_BYTES_MAX, false).ok().flatten());
        let bytes = self.arena.peak - frame.live;
        let memo = &mut self.loaded[frame.function as usize].memo;
        match found {
            Some((key, value)) => {
                memo.results.insert(key, Remembered { value, steps, bytes });
                self.remembered += 1;
            }
            None => memo.misses += 1,
        }
    }

    // ----------------------------------------------------------------------------------------------------- the loop

    /// Runs until the first frame returns.
    fn run(&mut self) -> Result<(), Cause> {
        let Some(first) = self.arena.frames.last() else { return Ok(()) };
        let mut function = first.function;
        let mut bytecode = self.bytecode(function)?;
        while let Some(&frame) = self.arena.frames.last() {
            if frame.function != function {
                function = frame.function;
                bytecode = self.bytecode(function)?;
            }
            let mut cursor = frame.cursor as usize;
            let left = self.frame_run(&frame, &bytecode, &mut cursor);
            if let Some(frame) = self.arena.frames.last_mut() {
                frame.cursor = cursor as u32;
            }
            let left = match left {
                Err(Cause::Unwritten(constant)) => {
                    self.constant_write(constant)?;
                    self.instruction_repeat();
                    continue;
                }
                left => left?,
            };
            match left {
                Transfer::Call { function, window } => self.call(function, frame.window + window)?,
                Transfer::Tail { window, owned } => self.tail_call(&bytecode, window, owned)?,
                Transfer::Return => self.call_return(&bytecode)?,
            }
        }
        Ok(())
    }

    /// Has the running frame run its last instruction again, which stopped at a constant and changed nothing.
    fn instruction_repeat(&mut self) {
        let frame = self.arena.frames.last_mut().expect("a read stands in a call");
        frame.cursor -= 1;
    }

    /// Runs a frame's instructions from `cursor` until it calls, returns or fails, `cursor` one past the last.
    /// A call of its own, so that no register of its loop holds what its caller keeps.
    #[inline(never)]
    fn frame_run(&mut self, frame: &Frame, bytecode: &Bytecode, cursor: &mut usize) -> Result<Transfer, Cause> {
        let first = frame.window as usize;
        let constant = |index: u32| bytecode.constants[index as usize];
        macro_rules! register {
            ($index:expr) => {
                self.arena.registers[first + $index as usize]
            };
        }
        loop {
            let Instruction { opcode, scalar, target, immediate, a, b, c } = bytecode.instructions[*cursor];
            *cursor += 1;
            match opcode {
                Opcode::Move => register!(a) = register!(b),
                Opcode::Constant => register!(a) = Register(constant(c)),
                Opcode::Add
                | Opcode::Subtract
                | Opcode::Multiply
                | Opcode::Divide
                | Opcode::Remainder
                | Opcode::BitAnd
                | Opcode::BitOr
                | Opcode::BitXor
                | Opcode::Equal
                | Opcode::NotEqual
                | Opcode::Less
                | Opcode::LessOrEqual
                | Opcode::Greater
                | Opcode::GreaterOrEqual
                | Opcode::ShiftLeft
                | Opcode::ShiftRight
                    if !scalar.is_float() =>
                {
                    let right = if immediate { constant(c) } else { register!(c).0 };
                    let bits = integer_operate(opcode, scalar, register!(b).0, right).map_err(Cause::Trap)?;
                    register!(a) = Register(bits);
                }
                Opcode::Add
                | Opcode::Subtract
                | Opcode::Multiply
                | Opcode::Divide
                | Opcode::Remainder
                | Opcode::BitAnd
                | Opcode::BitOr
                | Opcode::BitXor
                | Opcode::Equal
                | Opcode::NotEqual
                | Opcode::Less
                | Opcode::LessOrEqual
                | Opcode::Greater
                | Opcode::GreaterOrEqual
                | Opcode::ShiftLeft
                | Opcode::ShiftRight
                | Opcode::AddWrap
                | Opcode::SubtractWrap
                | Opcode::MultiplyWrap
                | Opcode::BitNot
                | Opcode::MultiplyAdd
                | Opcode::Negate
                | Opcode::Convert
                | Opcode::ConvertWrap
                | Opcode::ConvertRound
                | Opcode::ConvertTruncate
                | Opcode::ConvertSaturate => {
                    let right = if immediate { constant(c) } else { register!(c).0 };
                    let operands = [register!(a).0, register!(b).0, right];
                    register!(a) = Register(operate(opcode, scalar, target, operands).map_err(Cause::Trap)?);
                }
                Opcode::Lanes => {
                    let operation = bytecode.instructions[*cursor];
                    self.lanes_run(first, operation, scalar, a, [b == 1, c == 1])?;
                    *cursor += 1;
                }
                Opcode::LaneIndex => {
                    let index = lane_index(scalar, register!(b).0, constant(c)).map_err(Cause::Trap)?;
                    register!(a) = Register(index);
                }
                Opcode::Text => register!(a) = self.text(frame.function, bytecode, c)?,
                Opcode::Function => {
                    let function = self.link(frame.function, bytecode, c);
                    register!(a) = self.address_of(function)?;
                }
                Opcode::Allocate => register!(a) = self.arena.allocate_owned(size_of_constant(constant(c)))?,
                Opcode::Release => {
                    let before = if b == bytecode::RESULT { 0 } else { register!(b).0 as u32 };
                    self.arena.release(frame.owned + before + a, self.arena.owned_count());
                }
                Opcode::Load => {
                    register!(a) = Register(self.scalar_load(scalar, register!(b), u64::from(c))?);
                }
                Opcode::LoadPointer => register!(a) = self.arena.load_pointer(register!(b), u64::from(c))?,
                Opcode::Absent => register!(a) = Register(u128::from(register!(b).is_null())),
                Opcode::Store => {
                    let (pointer, value) = (register!(a), register!(b));
                    self.arena.store(pointer, u64::from(c), u64::from(scalar.bytes()), value.0)?;
                }
                Opcode::StorePointer => {
                    let (pointer, value) = (register!(a), register!(b));
                    self.arena.store_pointer(pointer, u64::from(c), value)?;
                }
                Opcode::LoadBit => {
                    let (word, position) = bit_place(register!(b), register!(c));
                    register!(a) = Register(self.arena.load(word, 0, WORD_BYTES)? >> position & 1);
                }
                Opcode::StoreBit => {
                    let (word, position) = bit_place(register!(a), register!(b));
                    let cleared = self.arena.load(word, 0, WORD_BYTES)? & !(1 << position);
                    self.arena.store(word, 0, WORD_BYTES, cleared | register!(c).0 << position)?;
                }
                Opcode::Copy => {
                    let (to, from) = (register!(a), register!(b));
                    self.arena.copy(to, from, size_of_constant(constant(c)))?;
                }
                Opcode::Offset => register!(a) = register!(b).step(size_of_constant(constant(c))),
                Opcode::Scale => {
                    let bytes = (register!(b).0 as u64).wrapping_mul(size_of_constant(constant(c)));
                    register!(a) = Register(u128::from(bytes));
                }
                Opcode::Step => register!(a) = register!(b).step(register!(c).0 as u64),
                Opcode::Jump => *cursor = a as usize,
                Opcode::Defer => {
                    register!(b) = Register(*cursor as u128);
                    register!(b + 1) = Register(u128::from(self.arena.owned_count() - frame.owned));
                    *cursor = a as usize;
                }
                Opcode::Resume => *cursor = register!(a).0 as usize,
                Opcode::JumpIfEqual => {
                    if register!(b).0 == constant(c) {
                        *cursor = a as usize;
                    }
                }
                Opcode::JumpBack => {
                    self.step(1)?;
                    *cursor = a as usize;
                }
                Opcode::JumpBackLimited => {
                    let left = register!(b).0.checked_sub(1).ok_or(Cause::Trap(TrapKind::Limit))?;
                    register!(b) = Register(left);
                    self.step(1)?;
                    *cursor = a as usize;
                }
                Opcode::Call => {
                    let function = self.link(frame.function, bytecode, c);
                    return Ok(Transfer::Call { function, window: a });
                }
                Opcode::CallValue => {
                    let function = self.arena.function_at(register!(b))?;
                    return Ok(Transfer::Call { function, window: a });
                }
                Opcode::TailCall => return Ok(Transfer::Tail { window: a, owned: b }),
                Opcode::Return => return Ok(Transfer::Return),
                Opcode::Trap => return Err(Cause::Trap(TrapKind::ALL[a as usize])),
                Opcode::Address => return Err(Cause::Address),
            }
        }
    }

    /// Reads a scalar, a `tag` trap on a boolean that is neither value, R-329.
    fn scalar_load(&self, scalar: Scalar, pointer: Register, offset: u64) -> Result<u128, Cause> {
        let bits = self.arena.load(pointer, offset, u64::from(scalar.bytes()))?;
        if matches!(scalar, Scalar::B1 | Scalar::B8) && bits > 1 {
            return Err(Cause::Trap(TrapKind::Tag));
        }
        Ok(bits)
    }

    /// Runs `operation` over each lane from the first, `Opcode::Lanes`, in the window that begins at `first`.
    /// `right_scalar` is the type of the right operand's lanes, which a shift's counts have apart, R-045.
    fn lanes_run(
        &mut self,
        first: usize,
        operation: Instruction,
        right_scalar: Scalar,
        count: u32,
        in_lanes: [bool; 2],
    ) -> Result<(), Cause> {
        let Instruction { opcode, scalar, target, a, b, c, .. } = operation;
        let [to, left, right] = [a, b, c].map(|index| self.arena.registers[first + index as usize]);
        let mut answer = opcode == Opcode::Equal;
        for lane in 0..count {
            let read = |lane_scalar: Scalar, operand: Register, in_lanes: bool| match in_lanes {
                true => self.scalar_load(lane_scalar, operand, u64::from(lane * lane_scalar.bytes())),
                false => Ok(operand.0),
            };
            let operands = [
                if opcode == Opcode::MultiplyAdd { read(scalar, to, true)? } else { 0 },
                read(scalar, left, in_lanes[0])?,
                read(right_scalar, right, in_lanes[1])?,
            ];
            let bits = operate(opcode, scalar, target, operands).map_err(|kind| {
                self.failed_lane = Some(lane);
                Cause::Trap(kind)
            })?;
            match opcode {
                Opcode::Equal => answer &= bits == 1,
                Opcode::NotEqual => answer |= bits == 1,
                _ => self.arena.store(to, u64::from(lane * target.bytes()), u64::from(target.bytes()), bits)?,
            }
        }
        if matches!(opcode, Opcode::Equal | Opcode::NotEqual) {
            self.arena.registers[first + a as usize] = Register(u128::from(answer));
        }
        Ok(())
    }

    /// The call stack, for a failure: each frame at the instruction it ran last.
    fn call_sites(&self) -> Vec<CallSite> {
        let mut calls: Vec<CallSite> = Vec::new();
        let mut known: BTreeMap<(u32, u32), usize> = BTreeMap::new();
        for frame in self.arena.frames.iter().rev() {
            let loaded = &self.loaded[frame.function as usize];
            let at = (frame.cursor as usize).saturating_sub(1);
            let site = match &loaded.code {
                Code::Bytecode(bytecode) => bytecode.sites.get(at).copied().unwrap_or(0),
                Code::Constant(_) | Code::Foreign | Code::Broken | Code::Awaits(_) | Code::Unevaluated => 0,
            };
            match known.get(&(frame.function, site)) {
                Some(&index) => calls[index].count += 1,
                None => {
                    known.insert((frame.function, site), calls.len());
                    calls.push(CallSite { instance: loaded.instance, site, count: 1 });
                }
            }
        }
        calls
    }
}

/// What a frame of the function counts toward the byte budget.
fn frame_cost(bytecode: &Bytecode) -> u64 {
    FRAME_COST + u64::from(bytecode.registers) * REGISTER_COST
}

/// The bytes of a word of packed storage, R-277.
const WORD_BYTES: u64 = 8;

/// The word of packed storage that holds the bit at an index, and the bit's position in it.
fn bit_place(storage: Register, index: Register) -> (Register, u32) {
    let index = index.0 as u64;
    (storage.step(index / 64 * WORD_BYTES), (index % 64) as u32)
}

/// A size or an offset of the constants, each written there as a `u64`.
fn size_of_constant(bits: u128) -> u64 {
    bits as u64
}

// ------------------------------------------------------------------------------------------------------------ types

/// The declared types `type_reaches` walks before it takes what it looks for as found.
const TYPES_WALKED_MAX: usize = 1024;

/// Whether `found` holds of a type or of one a value of it holds or points to; a function type's own types are no
/// part of its value. A generic type that points to a larger instance of itself reaches types without end, so past
/// `TYPES_WALKED_MAX` of them the answer is yes, which costs time and never a wrong value.
fn type_reaches(db: Db<'_>, written: Type, found: impl Fn(&TypeKey) -> bool) -> bool {
    let key = written.key(db);
    if matches!(key, TypeKey::Scalar(_) | TypeKey::Lanes(_) | TypeKey::Function { .. }) {
        return found(key);
    }
    let mut walked = BTreeSet::new();
    let mut stack = vec![written];
    while let Some(written) = stack.pop() {
        let key = written.key(db);
        if found(key) || walked.len() > TYPES_WALKED_MAX {
            return true;
        }
        match *key {
            TypeKey::Pointer { pointee, .. } => stack.push(pointee),
            TypeKey::Storage { element, .. } => stack.push(element),
            TypeKey::Named(_)
            | TypeKey::Instance { .. }
            | TypeKey::Tuple(_)
            | TypeKey::Union(_)
            | TypeKey::KnownFunction(_)
                if walked.insert(written.index()) =>
            {
                match members_of(db, written) {
                    Members::Fields(fields) | Members::Overlaid(fields) => {
                        stack.extend(fields.iter().map(|field| field.field_type))
                    }
                    Members::Variants(variants) => {
                        stack.extend(variants.iter().filter_map(|variant| variant.payload));
                    }
                    Members::Values(_) | Members::Error | Members::None => {}
                }
            }
            _ => {}
        }
    }
    false
}
