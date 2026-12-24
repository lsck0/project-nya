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

use crate::check::{Db, Members, Type, TypeKey, members_of};
use crate::database::{Database, Instance, SourceFile, declaration_name, instance_index, name_text};
use crate::diagnostic::{Code as DiagnosticCode, Diagnostic, FileId, Span};
use crate::lang::{Scalar, TrapKind};
use crate::layout::{LayoutKind, type_layout};

mod bytecode;
mod memory;
mod scalar;

pub use bytecode::{Bytecode, Instruction, Opcode, bytecode_build};
use memory::{Arena, FRAME_COST, Frame, REGISTER_COST, Register};
pub use memory::{Class, Object, Pointer, Value};
use scalar::{integer_operate, lane_index, operate};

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

/// Why an evaluation has no value.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cause {
    Trap(TrapKind),
    Exceeded(Budget),
    /// It called this function, which cannot run while compiling, R-077.
    Unreachable(Instance),
    /// Its value points into storage that ended, R-290.
    Dangling,
    /// It called a function in error. The report is the function's own diagnostics, R-380, or the form of a later phase
    /// that `Database::file_check` gives beside them: a name only a pattern over a value binds, P6's, leaves its
    /// readers in error.
    Broken,
    /// It called a function whose body holds what only this phase checks: no error of the program, which the driver
    /// refuses with `Database::phase_awaited` once it has no other, R-380.
    Awaits(&'static str),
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

/// What an evaluation gave and what it charged.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Evaluation {
    pub outcome: Result<Value, Failure>,
    pub steps: u64,
    /// The most bytes its calls held at once, and what the literals and functions it named take.
    pub bytes: u64,
}

// ------------------------------------------------------------------------------------------------------ the program

/// What a function is to the interpreter.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Code {
    Bytecode(Arc<Bytecode>),
    /// A C function, which cannot run while compiling, R-077.
    Foreign,
    /// A declaration in error, `Cause::Broken`.
    Broken,
    /// A function whose body waits for this phase, `CheckedBody::waits_for`.
    Awaits(&'static str),
}

/// Where an evaluation finds the functions it calls, asked once each.
pub trait Functions {
    fn code(&self, instance: Instance) -> Code;
}

/// A function of the evaluation.
struct Loaded {
    instance: Instance,
    code: Code,
    /// The first of `Interpreter::links` that is its callees'.
    links: u32,
    /// The first of `Interpreter::texts` that is its constants'.
    texts: u32,
    /// Its address, once it is taken.
    address: Option<Register>,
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
    let mut interpreter = Interpreter {
        db,
        functions,
        limits,
        loaded: Vec::new(),
        indices: BTreeMap::new(),
        links: Vec::new(),
        texts: Vec::new(),
        arena: Arena::new(limits.bytes),
        steps: 0,
        stop: 0,
        frames_peak: 0,
        remembered: 0,
        memo_hits: 0,
        failed_lane: None,
    };
    let result = interpreter.evaluation(instance, arguments);
    let bytes = interpreter.arena.live_max + interpreter.arena.interned;
    let outcome =
        result.map_err(|cause| Failure { cause, calls: interpreter.call_sites(), lane: interpreter.failed_lane });
    harness::counter!("interpret.steps", interpreter.steps);
    harness::counter!("interpret.bytes_peak", bytes);
    harness::counter!("interpret.frames_peak", interpreter.frames_peak);
    harness::counter!("interpret.memo_hits", interpreter.memo_hits);
    Evaluation { outcome, steps: interpreter.steps, bytes }
}

/// The offset of each of a call's arguments in the value holding them all, and that value's size.
fn arguments_place(classes: &[Class]) -> (Vec<u64>, u64) {
    let mut end = 0u64;
    let offsets = classes
        .iter()
        .map(|class| {
            let offset = end.next_multiple_of(memory::ROOT_ALIGN as u64);
            end = offset + class.size();
            offset
        })
        .collect();
    (offsets, end)
}

/// One value of a call's arguments, each its bytes with `None` where one is unwritten; `None` when they are not of the
/// function's parameters' sizes.
pub fn arguments_join(bytecode: &Bytecode, arguments: &[Vec<Option<u8>>]) -> Option<Value> {
    let (offsets, size) = arguments_place(&bytecode.parameters);
    let sizes = bytecode.parameters.iter().map(|class| class.size());
    if !sizes.eq(arguments.iter().map(|argument| argument.len() as u64)) {
        return None;
    }
    let mut object = Object::unwritten(size as usize);
    for (offset, argument) in offsets.into_iter().zip(arguments) {
        for (at, byte) in (offset as usize..).zip(argument) {
            if let Some(byte) = byte {
                object.bytes[at] = *byte;
                object.mark(at, at + 1, true);
            }
        }
    }
    Some(Value::new(vec![object]))
}

impl Interpreter<'_> {
    fn evaluation(&mut self, instance: Instance, arguments: &Value) -> Result<Value, Cause> {
        let function = self.load(instance);
        let bytecode = self.bytecode(function)?;
        let (offsets, size) = arguments_place(&bytecode.parameters);
        assert_eq!(arguments.bytes().len() as u64, size, "the arguments are laid out as the parameters");
        self.arena.registers.resize(bytecode.parameters.len() + 1, Register::default());
        if let Class::Aggregate(size) = bytecode.result {
            self.arena.registers[bytecode::RESULT as usize] = self.arena.allocate(size)?;
        }
        // A parameter without bytes reads nothing of the value.
        let root = if size > 0 { self.value_write(arguments)? } else { Register::default() };
        for (index, (&class, offset)) in bytecode.parameters.iter().zip(offsets).enumerate() {
            self.arena.registers[index + 1] = match class {
                Class::Nothing => continue,
                Class::Scalar(size) => Register(self.arena.load(root, offset, u64::from(size))?),
                Class::Pointer => self.arena.load_pointer(root, offset)?,
                Class::Aggregate(size) => {
                    let storage = self.arena.allocate(size)?;
                    if size > 0 {
                        self.arena.copy(storage, root.step(offset), size)?;
                    }
                    storage
                }
            };
        }
        self.call(function, 0)?;
        self.run()?;
        let result = (bytecode.result, self.arena.registers[bytecode::RESULT as usize]);
        let value = self.value_read(&[result], u64::MAX)?;
        Ok(value.expect("a value of any size is read"))
    }

    /// Writes a value into the arena, loading the functions it names.
    fn value_write(&mut self, value: &Value) -> Result<Register, Cause> {
        let mut addresses = Vec::new();
        for instance in value.objects().iter().filter_map(|object| object.function) {
            let function = self.load(instance);
            addresses.push(self.address_of(function)?);
        }
        let mut addresses = addresses.into_iter();
        self.arena.value_write(value, || addresses.next().expect("one address per function of the value"))
    }

    fn value_read(&self, parts: &[(Class, Register)], bytes_max: u64) -> Result<Option<Value>, Cause> {
        self.arena.value_read(parts, bytes_max, |function| self.loaded[function as usize].instance)
    }

    // --------------------------------------------------------------------------------------------------- functions

    /// The function's place in `loaded`.
    fn load(&mut self, instance: Instance) -> u32 {
        let index = instance_index(instance);
        if let Some(&function) = self.indices.get(&index) {
            return function;
        }
        let code = self.functions.code(instance);
        let (links, texts) = (self.links.len() as u32, self.texts.len() as u32);
        if let Code::Bytecode(bytecode) = &code {
            self.links.resize(self.links.len() + bytecode.callees.len(), LINK_NONE);
            self.texts.resize(self.texts.len() + bytecode.texts.len(), None);
        }
        let function = self.loaded.len() as u32;
        self.loaded.push(Loaded { instance, code, links, texts, address: None, memo: Memo::default() });
        self.indices.insert(index, function);
        function
    }

    /// The function's bytecode, or why it does not run.
    fn bytecode(&self, function: u32) -> Result<Arc<Bytecode>, Cause> {
        let loaded = &self.loaded[function as usize];
        match &loaded.code {
            Code::Bytecode(bytecode) => Ok(Arc::clone(bytecode)),
            Code::Foreign => Err(Cause::Unreachable(loaded.instance)),
            Code::Broken => Err(Cause::Broken),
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

    fn address_of(&mut self, function: u32) -> Result<Register, Cause> {
        if let Some(address) = self.loaded[function as usize].address {
            return Ok(address);
        }
        let address = self.arena.allocate_function(function)?;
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
        if bytecode.memoizable && !frame.replaced && charged >= MEMO_STEPS_MIN && self.remembered < MEMO_RESULTS_MAX {
            self.remember(&frame, bytecode, charged);
        }
        self.arena.release(frame.arguments, self.arena.owned_count());
        self.arena.live -= frame_cost(bytecode);
        self.arena.peak = self.arena.peak.max(frame.peak);
        self.arena.frames.pop();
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
        let value = self.value_read(&parts, MEMO_BYTES_MAX).ok()??;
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
        let found = key.zip(self.value_read(&[result], MEMO_BYTES_MAX).ok().flatten());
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
        while let Some(&frame) = self.arena.frames.last() {
            let bytecode = self.bytecode(frame.function)?;
            let mut cursor = frame.cursor as usize;
            let left = self.frame_run(&frame, &bytecode, &mut cursor);
            if let Some(frame) = self.arena.frames.last_mut() {
                frame.cursor = cursor as u32;
            }
            match left? {
                Transfer::Call { function, window } => self.call(function, frame.window + window)?,
                Transfer::Tail { window, owned } => self.tail_call(&bytecode, window, owned)?,
                Transfer::Return => self.call_return(&bytecode)?,
            }
        }
        Ok(())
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
                    *cursor += 1;
                    self.lanes_run(first, operation, a, [b == 1, c == 1])?;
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
                Opcode::Present => register!(a) = Register(u128::from(!register!(b).is_null())),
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
    fn lanes_run(
        &mut self,
        first: usize,
        operation: Instruction,
        count: u32,
        in_lanes: [bool; 2],
    ) -> Result<(), Cause> {
        let Instruction { opcode, scalar, target, a, b, c, .. } = operation;
        let [to, left, right] = [a, b, c].map(|index| self.arena.registers[first + index as usize]);
        let mut answer = opcode == Opcode::Equal;
        for lane in 0..count {
            let offset = u64::from(lane * scalar.bytes());
            let read = |operand: Register, in_lanes: bool| match in_lanes {
                true => self.scalar_load(scalar, operand, offset),
                false => Ok(operand.0),
            };
            let operands = [
                if opcode == Opcode::MultiplyAdd { read(to, true)? } else { 0 },
                read(left, in_lanes[0])?,
                read(right, in_lanes[1])?,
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
                Code::Foreign | Code::Broken | Code::Awaits(_) => 0,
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

/// Whether `found` holds of a type or of one a value of it holds or points to; a function type's own types are no
/// part of its value.
fn type_reaches(db: Db<'_>, written: Type, found: impl Fn(&TypeKey) -> bool) -> bool {
    let mut walked = BTreeSet::new();
    let mut stack = vec![written];
    while let Some(written) = stack.pop() {
        let key = written.key(db);
        if found(key) {
            return true;
        }
        match *key {
            TypeKey::Pointer { pointee, .. } => stack.push(pointee),
            TypeKey::Storage { element, .. } => stack.push(element),
            TypeKey::Named(_) | TypeKey::Instance { .. } | TypeKey::Tuple(_) | TypeKey::Union(_)
                if walked.insert(written.index()) =>
            {
                match members_of(db, written) {
                    Members::Fields(fields) => stack.extend(fields.iter().map(|field| field.field_type)),
                    Members::Variants(variants) => {
                        stack.extend(variants.iter().filter_map(|variant| variant.payload));
                    }
                    Members::Error | Members::None => {}
                }
            }
            _ => {}
        }
    }
    false
}

/// A step of the interning walk: into a field, a variant's payload or an element, or through a pointer.
#[derive(Clone, Copy)]
enum PathStep {
    Name(NameId),
    /// By its index, which the byte budget of an evaluation keeps far below 2 to the 32.
    Element(u32),
    Pointee,
}

const _: () = assert!(size_of::<(u32, PathStep)>() == 12);

/// The path of the value itself.
const PATH_ROOT: u32 = u32::MAX;

fn path_text(db: Db<'_>, steps: &[(u32, PathStep)], mut last: u32) -> String {
    let mut names = Vec::new();
    while let Some(&(from, step)) = steps.get(last as usize) {
        names.push(match step {
            PathStep::Name(name) => format!(".{}", name_text(db, name)),
            PathStep::Element(index) => format!("[{index}]"),
            PathStep::Pointee => ".*".to_owned(),
        });
        last = from;
    }
    names.reverse();
    names.concat()
}

/// The interning walk of R-290 over a constant's final value: the path of the first `*mut` it reaches, `.node.next` a
/// field, `[3]` an element and `.*` what a pointer points to, or `None` when run time code may read it.
pub fn writable_path(db: Db<'_>, written: Type, value: &Value) -> Option<String> {
    // Each place is walked once as each type, however many pointers or fields without bytes lead to it.
    let mut seen: BTreeMap<(u32, u64), Vec<Type>> = BTreeMap::new();
    // The steps walked, each behind the one it follows, and the last of them that leads to each entry of the stack.
    let mut steps: Vec<(u32, PathStep)> = Vec::new();
    let mut stack = vec![(written, 0u32, 0u64, PATH_ROOT)];
    let step = |steps: &mut Vec<(u32, PathStep)>, from: u32, step: PathStep| {
        steps.push((from, step));
        steps.len() as u32 - 1
    };
    while let Some((written, object, offset, path)) = stack.pop() {
        let Some(held) = value.objects().get(object as usize) else { continue };
        if !matches!(written.key(db), TypeKey::Scalar(_)) {
            let known = seen.entry((object, offset)).or_default();
            if known.contains(&written) {
                continue;
            }
            known.push(written);
        }
        // A pointer may lie outside its storage, R-327, so what is past it is wrapped to and found nowhere.
        match written.key(db) {
            TypeKey::Pointer { mutable: true, .. } => return Some(path_text(db, &steps, path)),
            TypeKey::Pointer { pointee, .. } => {
                if let Ok(index) = held.pointers.binary_search_by_key(&offset, |pointer| pointer.offset) {
                    let pointer = held.pointers[index];
                    let path = step(&mut steps, path, PathStep::Pointee);
                    stack.push((*pointee, pointer.object, pointer.target, path));
                }
            }
            TypeKey::Storage { element, .. } => {
                // Bits and whatever holds no pointer have nothing to walk into.
                if !type_reaches(db, *element, |key| matches!(key, TypeKey::Pointer { .. })) {
                    continue;
                }
                let stride = type_layout(db, *element).size;
                let count = type_layout(db, written).size / stride;
                // The first element is walked first.
                for index in (0..count).rev() {
                    let path = step(&mut steps, path, PathStep::Element(index as u32));
                    stack.push((*element, object, offset.wrapping_add(index * stride), path));
                }
            }
            TypeKey::Named(_) | TypeKey::Instance { .. } | TypeKey::Tuple(_) | TypeKey::Union(_) => {
                let layout = type_layout(db, written);
                match (members_of(db, written), &layout.kind) {
                    (Members::Fields(fields), LayoutKind::Struct { offsets }) => {
                        // The first field is walked first.
                        for (field, at) in fields.iter().zip(offsets).rev() {
                            let path = step(&mut steps, path, PathStep::Name(field.name));
                            stack.push((field.field_type, object, offset.wrapping_add(*at), path));
                        }
                    }
                    (Members::Variants(variants), LayoutKind::Union { tag, payload_offset }) => {
                        let start = offset as usize;
                        let end = start.wrapping_add(tag.bytes() as usize);
                        let Some(bytes) = held.bytes.get(start..end).filter(|_| held.is_written(start, end)) else {
                            continue;
                        };
                        let index = bytes.iter().rev().fold(0usize, |index, &byte| index << 8 | usize::from(byte));
                        let Some(variant) = variants.get(index) else { continue };
                        if let Some(payload) = variant.payload {
                            let path = step(&mut steps, path, PathStep::Name(variant.name));
                            stack.push((payload, object, offset.wrapping_add(*payload_offset), path));
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    None
}

// ------------------------------------------------------------------------------------------------------ diagnostics

/// The diagnostic of a failed evaluation under the caller's code, and the file it is in: a trap at the innermost
/// operation of the program's own files, a budget or a function that cannot run at the evaluation's own call, R-143,
/// every other call site of that file a label and of another a note. `None` for a call of a function in error, which
/// its own diagnostics report, R-380, or of one that waits for a later phase, `Cause::Awaits`.
pub fn failure_diagnostic(
    database: &Database,
    evaluated: Instance,
    failure: &Failure,
    code: DiagnosticCode,
) -> Option<(SourceFile, Diagnostic)> {
    let name = |instance: Instance| declaration_name(database, instance.declaration(database));
    let file_of = |instance: Instance| instance.declaration(database).file(database);
    let calls = &failure.calls;
    let last = calls.len().checked_sub(1);
    let innermost = calls.iter().position(|call| !crate::check::file_is_std(database, file_of(call.instance))).or(last);
    let mut names: Vec<&str> = Vec::new();
    for call in calls {
        if !names.contains(&name(call.instance)) {
            names.push(name(call.instance));
        }
    }
    let stack = match names.is_empty() {
        true => format!("`{}`", name(evaluated)),
        false => names.iter().map(|name| format!("`{name}`")).collect::<Vec<String>>().join(", called by "),
    };
    let (primary, message, label) = match failure.cause {
        Cause::Trap(kind) => {
            let kind = kind.name();
            let lane = failure.lane.map_or(String::new(), |lane| format!(" at lane {lane}"));
            let message = format!("compile time code traps with `{kind}`{lane} in {stack}");
            (innermost, message, format!("traps with `{kind}`{lane}"))
        }
        Cause::Exceeded(budget) => {
            let limit = match budget {
                Budget::Steps => format!("{} steps", Limits::BUILD.steps),
                Budget::Bytes => format!("{} bytes", Limits::BUILD.bytes),
            };
            let message = format!("compile time code passes the {limit} one evaluation may take, in {stack}");
            (last, message, "never ends within them".to_owned())
        }
        Cause::Unreachable(function) => {
            let function = name(function);
            let message = format!("`{function}` cannot run at compile time, called by {stack}");
            (last, message, format!("reaches `{function}`"))
        }
        Cause::Dangling => {
            let message = format!("the value of {stack} points into storage that ended");
            (last, message, "gives a pointer to storage that ended".to_owned())
        }
        Cause::Broken | Cause::Awaits(_) => return None,
    };
    let site = |call: &CallSite| {
        let start = database.declaration_start(call.instance.declaration(database)).unwrap_or(0);
        let length = database.declaration_syntax(call.instance.declaration(database)).map_or(0, |syntax| {
            let tokens = &syntax.tree.tokens;
            let index = tokens.starts.partition_point(|&start| start <= call.site).saturating_sub(1);
            tokens.starts.get(index + 1).map_or(0, |&end| {
                let text = syntax.source.get(call.site as usize..end as usize).unwrap_or_default();
                text.trim_ascii_end().len() as u32
            })
        });
        Span::new(FileId(0), start + call.site, start + call.site + length)
    };
    let Some(primary) = primary else {
        let span = site(&CallSite { instance: evaluated, site: 0, count: 1 });
        return Some((file_of(evaluated), Diagnostic::error(code, message).with_primary(span, label)));
    };
    let file = file_of(calls[primary].instance);
    let mut diagnostic = Diagnostic::error(code, message).with_primary(site(&calls[primary]), label);
    for (index, call) in calls.iter().enumerate().filter(|&(index, _)| index != primary) {
        let times = if call.count > 1 { format!(" {} times", call.count) } else { String::new() };
        let what = if index == 0 { "stops here" } else { "calls here" };
        let text = format!("`{}` {what}{times}", name(call.instance));
        if file_of(call.instance) == file {
            diagnostic = diagnostic.with_secondary(site(call), text);
        } else {
            let path = database.path(file_of(call.instance)).display();
            let text = format!("{text}, in {path}");
            diagnostic = diagnostic.with_note(text);
        }
    }
    Some((file, diagnostic))
}
