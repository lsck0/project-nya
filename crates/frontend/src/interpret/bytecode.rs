//! The interpreter's register bytecode, COMPILER_SPEC, The compile time interpreter, compiled from a function's
//! `CheckedBody` and the shapes `FunctionInput` gives it, never from nya IR.
//!
//! A frame's window holds the function's result in register 0, for an aggregate the pointer to the storage its caller
//! gives it, then each local at its index plus one, then temporaries used as a stack. A call's window begins at one of
//! its caller's temporaries, whose next ones hold the arguments, so passing them moves nothing. A call through a
//! function value passes the environment after its last argument, R-053, where only the code of a literal with captures
//! reads it: there it is the first local, and each parameter's register is one less than its index plus one. A scalar
//! or a pointer lives in its register; an aggregate, and a local a pointer is taken to, in storage its register points
//! to, which the frame owns until the block or the statement that made it ends. An aggregate is always built in storage
//! nothing else names yet and then copied, so a value read while another is built is never half of it.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use super::memory::Class;
use super::type_reaches;
use crate::check::{
    Arm, Block, CheckedBody, Conversion, Db, DeferWhen, Expression, Failure, FunctionInput, Guard, Pattern, Place,
    SITE_NONE, Shape, Statement, Target, TypeKey,
};
use crate::database::Instance;
use crate::lang::{Intrinsic, Lanes, Operation, Scalar, TrapKind};

/// What an instruction does. `a`, `b` and `c` name registers of the window unless the text says otherwise.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Opcode {
    /// `a = b`.
    Move,
    /// `a =` the constant `c`.
    Constant,
    /// `a = b operation c`, `c` a constant when `immediate`.
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
    BitAnd,
    BitOr,
    BitXor,
    Equal,
    NotEqual,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
    /// `a = b` shifted by the count `c`, which is unsigned whatever `scalar` is, a `shift` trap on one at or past the
    /// width, R-116. The bits shifted out are discarded, and a signed `b` keeps its sign to the right.
    ShiftLeft,
    ShiftRight,
    /// `a = b operation c`, the low bits of the exact result, R-116.
    AddWrap,
    SubtractWrap,
    MultiplyWrap,
    /// `a = b` with every bit flipped.
    BitNot,
    /// `a = b` times `c` plus `a`, rounded once.
    MultiplyAdd,
    /// `a = b` with its sign flipped.
    Negate,
    /// `a = b` as `target`, exact or an `overflow` trap.
    Convert,
    /// `a = b` as `target`, its low bits.
    ConvertWrap,
    /// `a = b` as `target`: to nearest, toward zero, or clamped to its range.
    ConvertRound,
    ConvertTruncate,
    ConvertSaturate,
    /// Runs the next instruction, one of those above, over the lanes `0..a`: its `a` points to the lanes written, its
    /// `b` to lanes when this one's `b` is 1 and its `c` when this one's `c` is, else it holds what every lane takes.
    /// This one's `scalar` is the type of the lanes `c` points to, since a shift's counts may be of another than the
    /// lanes they shift, R-045. An `Equal` answers whether it holds of every lane, a `NotEqual` whether it does of any.
    Lanes,
    /// `a = b` as a `u64` below the constant `c`, or a `bounds` trap.
    LaneIndex,
    /// `a =` the address of the constant bytes `c`.
    Text,
    /// `a =` the address of the callee `c`, or of the storage of the constant it is.
    Function,
    /// `a =` new storage of the frame, of the constant `c` bytes.
    Allocate,
    /// Ends the frame's storage past its first `a`, those before a deferred block, which `b` holds, not counted.
    Release,
    /// `a =` the scalar `c` bytes past the pointer `b`, a `tag` trap on a `b8` that is neither value, R-329.
    Load,
    LoadPointer,
    /// `a =` whether the pointer `b` is the null address, the variant of a `?*T` it stands for, R-254.
    Absent,
    /// Writes `b` to `c` bytes past the pointer `a`.
    Store,
    StorePointer,
    /// `a =` the bit at the index `c` of the packed storage `b` points to, R-277.
    LoadBit,
    /// Writes `c` to the bit at the index `b` of the packed storage `a` points to.
    StoreBit,
    /// Copies the constant `c` bytes from where `b` points to where `a` does.
    Copy,
    /// `a =` the pointer `b` the constant `c` bytes on.
    Offset,
    /// `a = b` times the constant `c`, modulo 2 to the 64.
    Scale,
    /// `a =` the pointer `b` as many bytes on as `c` holds.
    Step,
    /// Goes on at the instruction `a`.
    Jump,
    /// Runs the deferred block at the instruction `a`: `b` is where to go on after it, `b + 1` how much storage the
    /// frame has before it.
    Defer,
    /// Goes on at the instruction `a` holds.
    Resume,
    /// Goes on at the instruction `a` when `b` is the constant `c`.
    JumpIfEqual,
    /// The back edge of a loop, one step, R-345: goes on at the instruction `a`.
    JumpBack,
    /// A back edge that takes one from the count `b` first, a `limit` trap when none is left, R-067.
    JumpBackLimited,
    /// Calls the callee `c`, its window beginning at `a`, one step.
    Call,
    /// Calls the function `b` points to, its environment passed after the arguments.
    CallValue,
    /// Calls the function itself with the window at `a` in place of this frame, whose storage past its first `b` the
    /// arguments are, R-390.
    TailCall,
    Return,
    /// Traps with the kind `a`, its place in `TrapKind::ALL`.
    Trap,
    Address,
}

/// One instruction, `scalar` the type it works on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Instruction {
    pub opcode: Opcode,
    pub scalar: Scalar,
    pub target: Scalar,
    pub immediate: bool,
    pub a: u32,
    pub b: u32,
    pub c: u32,
}

const _: () = assert!(size_of::<Instruction>() == 16);
const _: () = assert!(size_of::<Opcode>() == 1);

/// A function's bytecode, position-free: its sites are bytes of its declaration's copy. Where it `names_context`, R-200,
/// what a call gives follows from more than its arguments, so neither that call nor one around it is remembered.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Bytecode {
    pub instructions: Vec<Instruction>,
    /// Where a trap of each instruction is reported.
    pub sites: Vec<u32>,
    pub constants: Vec<u128>,
    /// The bytes with an address of their own, a string literal's with the zero after them, R-106, ranges of `text`.
    pub texts: Vec<[u32; 2]>,
    pub text: Vec<u8>,
    pub callees: Vec<Instance>,
    pub parameters: Vec<Class>,
    pub result: Class,
    /// How many registers its window holds.
    pub registers: u32,
    /// Whether one call's result answers another with equal arguments: the result holds no pointer, no argument
    /// reaches a `*mut`, and the parameters' registers still hold the arguments when it returns.
    pub memoizable: bool,
    pub names_context: bool,
}

impl Bytecode {
    /// Writes one line per instruction behind what `text` holds, for `-compiler_dump interpret`.
    pub fn describe_into(&self, text: &mut String) {
        for (index, instruction) in self.instructions.iter().enumerate() {
            let Instruction { opcode, scalar, target, immediate, a, b, c } = *instruction;
            let _ = write!(text, "{index} {opcode:?} {scalar}");
            if target != scalar {
                let _ = write!(text, " {target}");
            }
            let _ = writeln!(text, " {a} {b} {}{c}", if immediate { "constant " } else { "" });
        }
    }

    /// The bytecode of an intrinsic, for a call through its value. A shift reads its count as the whole register its
    /// caller zero extended it into, so a count wider than the class given here is still compared whole, R-116.
    pub fn of_intrinsic(intrinsic: Intrinsic) -> Self {
        let operand_count = intrinsic.operation.operand_count();
        let class = |scalar: Scalar| Class::Scalar(scalar.bytes() as u8);
        let instruction = |opcode| Instruction {
            opcode,
            scalar: intrinsic.operand,
            target: intrinsic.target,
            immediate: false,
            a: 0,
            b: 1,
            c: if operand_count > 1 { 2 } else { 0 },
        };
        let mut instructions = Vec::with_capacity(3);
        if intrinsic.operation == Operation::FloatMultiplyAdd {
            // The third parameter is what the product is added to.
            instructions.push(Instruction { b: 3, ..instruction(Opcode::Move) });
        }
        instructions.extend([instruction(opcode_of(intrinsic.operation)), instruction(Opcode::Return)]);
        Self {
            sites: vec![0; instructions.len()],
            instructions,
            constants: Vec::new(),
            texts: Vec::new(),
            text: Vec::new(),
            callees: Vec::new(),
            registers: operand_count as u32 + 1,
            parameters: vec![class(intrinsic.operand); operand_count],
            result: class(intrinsic.result()),
            memoizable: false,
            names_context: false,
        }
    }
}

/// The opcode of an operation, the one place that knows both names.
pub(super) fn opcode_of(operation: Operation) -> Opcode {
    match operation {
        Operation::Add | Operation::FloatAdd => Opcode::Add,
        Operation::Subtract | Operation::FloatSubtract => Opcode::Subtract,
        Operation::Multiply | Operation::FloatMultiply => Opcode::Multiply,
        Operation::Divide | Operation::FloatDivide => Opcode::Divide,
        Operation::Remainder => Opcode::Remainder,
        Operation::AddWrap => Opcode::AddWrap,
        Operation::SubtractWrap => Opcode::SubtractWrap,
        Operation::MultiplyWrap => Opcode::MultiplyWrap,
        Operation::BitAnd => Opcode::BitAnd,
        Operation::BitOr => Opcode::BitOr,
        Operation::BitXor => Opcode::BitXor,
        Operation::BitNot => Opcode::BitNot,
        Operation::Equal => Opcode::Equal,
        Operation::NotEqual => Opcode::NotEqual,
        Operation::CompareLess => Opcode::Less,
        Operation::CompareLessEqual => Opcode::LessOrEqual,
        Operation::CompareGreater => Opcode::Greater,
        Operation::CompareGreaterEqual => Opcode::GreaterOrEqual,
        Operation::ShiftLeft => Opcode::ShiftLeft,
        Operation::ShiftRight => Opcode::ShiftRight,
        Operation::FloatMultiplyAdd => Opcode::MultiplyAdd,
        Operation::Negate | Operation::FloatNegate => Opcode::Negate,
        Operation::Convert => Opcode::Convert,
        Operation::ConvertWrap => Opcode::ConvertWrap,
        Operation::ConvertRound => Opcode::ConvertRound,
        Operation::ConvertTruncate => Opcode::ConvertTruncate,
        Operation::ConvertSaturate => Opcode::ConvertSaturate,
    }
}

/// The register a function's result is in.
pub(super) const RESULT: u32 = 0;

fn local_register(local: u32) -> u32 {
    local + 1
}

/// Where a value goes.
#[derive(Clone, Copy)]
enum Destination {
    /// It is dropped.
    Nothing,
    Register(u32),
    Memory(Address),
}

/// What a pointer in a register points `offset` bytes past.
#[derive(Clone, Copy)]
struct Address {
    pointer: u32,
    offset: u64,
}

/// Where a place is.
#[derive(Clone, Copy)]
enum Location {
    /// A place without bytes.
    Nothing,
    /// A local without storage.
    Register(u32),
    Memory(Address),
    /// The lanes a swizzle names of the vector at an address, as many as its shape has.
    Swizzle(Address, [u8; 4]),
}

/// Whether a value of the shape is in memory, a register holding its address.
fn in_memory(shape: Shape) -> bool {
    matches!(shape, Shape::Aggregate(_) | Shape::Vector(_))
}

/// What `parts_zero` has left to do at an offset.
enum ZeroWork {
    Part {
        shape: Shape,
        offset: u64,
    },
    /// The first `written` bytes hold an element, repeated until `size` are.
    Repeat {
        offset: u64,
        written: u64,
        size: u64,
    },
}

/// The registers that hold the two words of a function value.
#[derive(Clone, Copy)]
struct FunctionWords {
    code: u32,
    environment: u32,
}

/// An operand of an operation over lanes.
#[derive(Clone, Copy)]
enum LanesOperand {
    /// A register that holds what every lane takes.
    Each(u32),
    /// A vector or a matrix.
    At(Address),
}

/// Jumps that wait for the one place they all go to. Until `jumps_land` sends them there, each one's `a` names the jump
/// that waited before it, so a list of any length is this one number.
#[derive(Clone, Copy)]
struct Jumps {
    last: u32,
}

impl Jumps {
    const NONE: Jumps = Jumps { last: u32::MAX };
}

/// A deferred block waiting for its enclosing block's exits, compiled once however many there are.
#[derive(Clone, Copy)]
struct Deferred {
    /// Its first instruction.
    start: u32,
    /// The first of the two registers `Opcode::Defer` writes.
    resume: u32,
    when: DeferWhen,
}
const _: () = assert!(size_of::<Deferred>() == 12);

/// A labelled block or loop being compiled.
struct Open {
    destination: Destination,
    /// The storage the frame owns where it begins.
    owned: u32,
    /// The deferred blocks waiting where it begins.
    deferred: usize,
    /// The loop's first instruction.
    start: u32,
    /// The register counting the back edges a `limit iterations` leaves.
    remaining: Option<u32>,
    /// The jumps to its end.
    exits: Jumps,
}

/// What an expression's rows hold, for the rules that read a whole operand.
#[derive(Clone, Copy, Default)]
struct Contents {
    /// A block, so statements that may write a local.
    statements: bool,
    /// A call, which may write what a pointer reaches.
    calls: bool,
}

const _: () = assert!(size_of::<Contents>() == 2);

struct Compiler<'input> {
    db: Db<'input>,
    input: &'input FunctionInput,
    body: &'input CheckedBody,
    bytecode: Bytecode,
    contents: Vec<Contents>,
    /// Each target's state while it is compiled.
    open: Vec<Option<Open>>,
    /// The places an assignment evaluated, for the rows of its value that share them, R-116.
    held: Vec<(u32, Location)>,
    /// The next temporary.
    next: u32,
    /// How many allocations the frame owns here, in a deferred block those since its start.
    owned: u32,
    /// The register holding how many it owned at the start of the deferred block compiled now, else `RESULT`.
    owned_before: u32,
    /// The deferred blocks waiting here, the last to run first.
    deferred: Vec<Deferred>,
    /// How many aggregates are half built here.
    building: u32,
    /// How many expressions hold the one compiled now.
    depth: u32,
    site: u32,
}

/// The bytecode of a function whose body checked clean.
pub fn bytecode_build(db: Db<'_>, input: &FunctionInput) -> Bytecode {
    let body = input.body.as_ref();
    let mut compiler = Compiler {
        db,
        input,
        body,
        bytecode: Bytecode {
            instructions: Vec::with_capacity(body.expressions.len() * 2),
            sites: Vec::with_capacity(body.expressions.len() * 2),
            constants: Vec::new(),
            texts: Vec::new(),
            text: Vec::new(),
            callees: body.callees.clone(),
            parameters: Vec::new(),
            result: Class::Nothing,
            registers: 0,
            memoizable: false,
            names_context: body.context_local.is_some(),
        },
        contents: contents_find(body),
        open: body.targets.iter().map(|_| None).collect(),
        held: Vec::new(),
        next: local_register(body.locals.len() as u32) + u32::from(body.failure.is_some()),
        owned: 0,
        owned_before: RESULT,
        deferred: Vec::new(),
        building: 0,
        depth: 0,
        site: 0,
    };
    compiler.function();
    compiler.bytecode
}

/// Each expression's contents.
fn contents_find(body: &CheckedBody) -> Vec<Contents> {
    let count = body.expressions.len();
    let mut finder = ContentsFinder { body, found: vec![None; count] };
    (0..count as u32).map(|expression| finder.expression_contents(expression)).collect()
}

/// Finds what each expression's rows hold. Most operands are rows before the expression that takes them, but a value
/// that was put into a union's variant moved behind the variant's row, R-120, in a block's own rows too. So an operand
/// is looked at when it is first asked for, and the calls nest only as deep as one value is wrapped.
struct ContentsFinder<'body> {
    body: &'body CheckedBody,
    /// `None` for an expression not looked at yet.
    found: Vec<Option<Contents>>,
}

impl ContentsFinder<'_> {
    fn expression_contents(&mut self, expression: u32) -> Contents {
        if let Some(known) = self.found[expression as usize] {
            return known;
        }
        let body = self.body;
        let mut found = Contents::default();
        match body.expressions[expression as usize] {
            Expression::Error
            | Expression::Integer(_)
            | Expression::Float(_)
            | Expression::Boolean(_)
            | Expression::Text { .. }
            | Expression::EnumValues { .. }
            | Expression::Bytes { .. }
            | Expression::Function(_)
            | Expression::Dangling
            | Expression::Zero
            | Expression::Trap { .. } => {}
            Expression::Read(place) | Expression::Address(place) => self.add_place(&mut found, place),
            Expression::Struct { fields } => {
                body.list(fields).as_chunks().0.iter().for_each(|&[_, value]| self.add_operand(&mut found, value));
            }
            Expression::Variant { payload, .. } => {
                payload.into_iter().for_each(|payload| self.add_operand(&mut found, payload))
            }
            Expression::Call { arguments, .. }
            | Expression::Intrinsic { arguments, .. }
            | Expression::BitSet { arguments }
            | Expression::Elements { elements: arguments }
            | Expression::Lanes { parts: arguments } => {
                found.calls |= matches!(body.expressions[expression as usize], Expression::Call { .. });
                body.list(arguments).iter().for_each(|&argument| self.add_operand(&mut found, argument));
            }
            Expression::Closure { environment, .. } => self.add_operand(&mut found, environment),
            Expression::CallValue { callee, arguments } => {
                found.calls = true;
                self.add_operand(&mut found, callee);
                body.list(arguments).iter().for_each(|&argument| self.add_operand(&mut found, argument));
            }
            Expression::Element { pointer: first, index: second }
            | Expression::Bit { storage: first, index: second }
            | Expression::Product { left: first, right: second } => {
                self.add_operand(&mut found, first);
                self.add_operand(&mut found, second);
            }
            Expression::LaneIndex { index: operand, .. }
            | Expression::Fill { value: operand, .. }
            | Expression::Recast(operand)
            | Expression::FromC(operand) => {
                self.add_operand(&mut found, operand);
            }
            Expression::Switch { scrutinee, arms } => {
                self.add_operand(&mut found, scrutinee);
                for arm in &body.arms[arms[0] as usize..arms[1] as usize] {
                    for guard in &body.guards[arm.guards[0] as usize..arm.guards[1] as usize] {
                        match *guard {
                            Guard::Condition(value) | Guard::Let { value, .. } => self.add_operand(&mut found, value),
                        }
                    }
                    self.add_block(&mut found, arm.block);
                }
            }
            Expression::Loop { block, target } => {
                if let Target::Loop { limit: Some(limit) } = body.targets[target as usize] {
                    self.add_operand(&mut found, limit);
                }
                self.add_block(&mut found, block);
            }
            Expression::Block { block, .. } => self.add_block(&mut found, block),
        }
        self.found[expression as usize] = Some(found);
        found
    }

    fn add_operand(&mut self, found: &mut Contents, operand: u32) {
        let operand = self.expression_contents(operand);
        found.statements |= operand.statements;
        found.calls |= operand.calls;
    }

    /// Adds what a place's operands hold.
    fn add_place(&mut self, found: &mut Contents, mut place: u32) {
        let body = self.body;
        while let Some(outer) = place_outer(body, place) {
            if let Place::Lane { index, .. } = body.places[place as usize] {
                self.add_operand(found, index);
            }
            place = outer;
        }
        let root = body.places[place as usize];
        if let Place::Pointee(operand) | Place::Value(operand) = root {
            self.add_operand(found, operand);
        }
    }

    fn add_block(&mut self, found: &mut Contents, block: u32) {
        let body = self.body;
        let Block { statements, value } = body.blocks[block as usize];
        for statement in &body.statements[statements[0] as usize..statements[1] as usize] {
            match *statement {
                Statement::Let { value, .. } | Statement::Expression(value) => self.add_operand(found, value),
                Statement::Assign { place, value } => {
                    self.add_place(found, place);
                    self.add_operand(found, value);
                }
                Statement::Return(value) | Statement::Break { value, .. } => {
                    value.into_iter().for_each(|value| self.add_operand(found, value));
                }
                // What it holds runs after the block's value and is part of no operand.
                Statement::Defer { .. } | Statement::Continue { .. } => {}
            }
        }
        value.into_iter().for_each(|value| self.add_operand(found, value));
        found.statements = true;
    }
}

/// The place a field, a lane or a swizzle is a part of.
fn place_outer(body: &CheckedBody, place: u32) -> Option<u32> {
    match body.places[place as usize] {
        Place::Field { place, .. } | Place::Lane { place, .. } | Place::Swizzle { place, .. } => Some(place),
        _ => None,
    }
}

impl Compiler<'_> {
    // ------------------------------------------------------------------------------------------------- instructions

    fn emit(&mut self, opcode: Opcode, scalar: Scalar, a: u32, b: u32, c: u32) -> u32 {
        self.bytecode.instructions.push(Instruction { opcode, scalar, target: scalar, immediate: false, a, b, c });
        self.bytecode.sites.push(self.site);
        self.position() - 1
    }

    /// An instruction no scalar matters to.
    fn emit_plain(&mut self, opcode: Opcode, a: u32, b: u32, c: u32) -> u32 {
        self.emit(opcode, Scalar::U64, a, b, c)
    }

    fn position(&self) -> u32 {
        self.bytecode.instructions.len() as u32
    }

    fn constant(&mut self, bits: u128) -> u32 {
        let constants = &mut self.bytecode.constants;
        match constants.iter().rev().take(CONSTANTS_SEARCHED).position(|&constant| constant == bits) {
            Some(back) => (constants.len() - 1 - back) as u32,
            None => {
                constants.push(bits);
                (constants.len() - 1) as u32
            }
        }
    }

    /// Points `register` to bytes that last as long as the evaluation.
    fn bytes(&mut self, register: u32, bytes: &[u8]) {
        self.bytes_joined(register, [bytes, &[]]);
    }

    /// `bytes` of one part and the other right after it.
    fn bytes_joined(&mut self, register: u32, parts: [&[u8]; 2]) {
        let start = self.bytecode.text.len() as u32;
        parts.iter().for_each(|part| self.bytecode.text.extend_from_slice(part));
        self.bytecode.texts.push([start, self.bytecode.text.len() as u32]);
        let index = self.bytecode.texts.len() as u32 - 1;
        self.emit_plain(Opcode::Text, register, 0, index);
    }

    fn temporary_register(&mut self) -> u32 {
        self.temporaries(1)
    }

    fn temporaries(&mut self, count: u32) -> u32 {
        let first = self.next;
        self.next += count;
        self.bytecode.registers = self.bytecode.registers.max(self.next);
        first
    }

    fn allocate(&mut self, register: u32, size: u64) {
        let size = self.constant(u128::from(size));
        self.emit_plain(Opcode::Allocate, register, 0, size);
        self.owned += 1;
    }

    /// Ends the storage made since the frame owned `owned`.
    fn release(&mut self, owned: u32) {
        if self.owned > owned {
            self.emit_plain(Opcode::Release, owned, self.owned_before, 0);
        }
        self.owned = owned;
    }

    fn trap(&mut self, kind: TrapKind) {
        self.emit_plain(Opcode::Trap, kind as u32, 0, 0);
    }

    /// A jump that waits with those of `jumps`.
    fn jump_wait(&mut self, jumps: &mut Jumps) {
        jumps.last = self.emit_plain(Opcode::Jump, jumps.last, 0, 0);
    }

    /// Sends one jump here.
    fn jump_land(&mut self, jump: u32) {
        self.bytecode.instructions[jump as usize].a = self.position();
    }

    /// Sends every jump of `jumps` here.
    fn jumps_land(&mut self, jumps: Jumps) {
        let position = self.position();
        let mut waiting = jumps.last;
        while waiting != Jumps::NONE.last {
            let target = &mut self.bytecode.instructions[waiting as usize].a;
            waiting = std::mem::replace(target, position);
        }
    }

    /// The pointer to an address.
    fn pointer(&mut self, address: Address, register: u32) {
        if address.offset == 0 {
            if address.pointer != register {
                self.emit_plain(Opcode::Move, register, address.pointer, 0);
            }
            return;
        }
        let offset = self.constant(u128::from(address.offset));
        self.emit_plain(Opcode::Offset, register, address.pointer, offset);
    }

    /// Points `register` to the element `index` holds of those `stride` bytes apart from the pointer `from` on.
    fn step(&mut self, register: u32, from: u32, index: u32, stride: u64) {
        let bytes = self.temporary_register();
        let stride = self.constant(u128::from(stride));
        self.emit_plain(Opcode::Scale, bytes, index, stride);
        self.emit_plain(Opcode::Step, register, from, bytes);
    }

    /// A register that points to the address.
    fn pointer_register(&mut self, address: Address) -> u32 {
        if address.offset == 0 {
            return address.pointer;
        }
        let register = self.temporary_register();
        self.pointer(address, register);
        register
    }

    /// The address as a register and an offset an instruction holds.
    fn reach(&mut self, address: Address) -> (u32, u32) {
        match u32::try_from(address.offset) {
            Ok(offset) => (address.pointer, offset),
            Err(_) => (self.pointer_register(address), 0),
        }
    }

    // ------------------------------------------------------------------------------------------------------- shapes

    fn size(&self, shape: Shape) -> u64 {
        match shape {
            Shape::Void | Shape::Never => 0,
            Shape::Scalar(scalar) => u64::from(scalar.bytes()),
            Shape::Vector(lanes) => u64::from(lanes.bytes()),
            Shape::Pointer => u64::from(self.input.pointer_bytes),
            Shape::Aggregate(index) => self.input.aggregates[index as usize].size,
        }
    }

    fn class(&self, shape: Shape) -> Class {
        match shape {
            Shape::Void | Shape::Never => Class::Nothing,
            Shape::Scalar(scalar) => Class::Scalar(scalar.bytes() as u8),
            Shape::Pointer => Class::Pointer(self.input.pointer_bytes),
            Shape::Aggregate(_) | Shape::Vector(_) => Class::Aggregate(self.size(shape)),
        }
    }

    /// The offset and shape of a part of an aggregate, `AggregateLayout::parts`.
    fn part(&self, shape: Shape, index: u32) -> (u64, Shape) {
        let Shape::Aggregate(aggregate) = shape else { panic!("only an aggregate has parts, not {shape:?}") };
        self.input.aggregate_parts(&self.input.aggregates[aggregate as usize])[index as usize]
    }

    /// The bits that are `none` of a `?T` over a niche, `None` for any other shape, `FunctionInput::niche`.
    fn niche(&self, shape: Shape) -> Option<u128> {
        let Shape::Aggregate(aggregate) = shape else { return None };
        self.input.niche(aggregate)
    }

    /// The lanes of a vector or of a matrix, an aggregate of its columns.
    fn lanes_of(&self, shape: Shape) -> Lanes {
        match shape {
            Shape::Vector(lanes) => lanes,
            Shape::Aggregate(aggregate) => {
                let parts = self.input.aggregate_parts(&self.input.aggregates[aggregate as usize]);
                let &[(_, Shape::Vector(column)), ..] = parts else { panic!("a matrix is its columns") };
                Lanes { columns: parts.len() as u8, ..column }
            }
            _ => panic!("{shape:?} has no lanes"),
        }
    }

    /// The shape an expression has once it is converted.
    fn converted(&self, expression: u32) -> Shape {
        match self.input.conversions[expression as usize] {
            Conversion::Same => self.input.shapes[expression as usize],
            Conversion::Pointee(shape) => shape,
            Conversion::Widen(scalar) => Shape::Scalar(scalar),
            Conversion::Parts(to) => Shape::Aggregate(to),
        }
    }

    fn has_storage(&self, local: u32) -> bool {
        self.body.locals[local as usize].addressed || in_memory(self.input.locals[local as usize])
    }

    // ------------------------------------------------------------------------------------------------- the function

    /// The register a local is in, a parameter's where `window` and `environment_pass` put it.
    fn register_of(&self, local: u32) -> u32 {
        let parameter_count = self.input.parameters.len() as u32;
        if !self.input.takes_environment || local >= parameter_count {
            return local_register(local);
        }
        // The environment stands after the parameters.
        if local == 0 { parameter_count } else { local }
    }

    fn function(&mut self) {
        let input = self.input;
        let parameters = &input.parameters;
        self.bytecode.parameters = parameters.iter().map(|&shape| self.class(shape)).collect();
        if self.input.takes_environment {
            self.bytecode.parameters.rotate_left(1);
        }
        self.bytecode.result = self.class(self.input.result);
        self.bytecode.registers = self.next;
        let mut addressed = false;
        // The storage a pointer to a parameter names is the function's own, so it ends with the call.
        for (local, &shape) in (0..).zip(parameters) {
            if self.body.locals[local as usize].addressed {
                addressed = true;
                let mark = self.next;
                let storage = self.temporary_register();
                self.allocate(storage, self.size(shape));
                let register = self.register_of(local);
                match shape {
                    _ if in_memory(shape) => self.copy(storage, register, shape),
                    _ => self.store(shape, register, Address { pointer: storage, offset: 0 }),
                }
                self.emit_plain(Opcode::Move, register, storage, 0);
                self.next = mark;
            }
        }
        self.context_take();
        let locals = &self.body.locals[..parameters.len()];
        let pure = !addressed
            && !matches!(self.bytecode.result, Class::Nothing)
            && !locals.iter().any(|local| type_reaches(self.db, local.local_type, is_writing));
        self.bytecode.memoizable = pure && !self.result_holds_pointer();
        if let Some(&block) = self.body.blocks.last() {
            // A constant's value stands where its block ends; a function's body ends without one, R-050.
            let value = block.value.filter(|&value| !matches!(self.converted(value), Shape::Void | Shape::Never));
            if value.is_some() {
                (block.statements[0]..block.statements[1])
                    .for_each(|index| self.statement(self.body.statements[index as usize]));
                return self.function_return(value);
            }
            self.block(block, Destination::Nothing);
        }
        match self.input.result {
            Shape::Void => {
                self.emit_plain(Opcode::Return, 0, 0, 0);
            }
            _ => self.trap(TrapKind::Unreachable),
        }
    }

    /// Gives a body that names `context` the pointer to it, R-200: one storage for the whole evaluation, which begins as
    /// what the context starts as.
    fn context_take(&mut self) {
        let Some(local) = self.body.context_local else { return };
        let context = self.body.locals[local as usize].local_type.pointee(self.db).map(|(pointee, _)| pointee);
        let is_start = |callee: &Instance| {
            context.and_then(|context| context.as_named(self.db)) == Some(callee.declaration(self.db))
        };
        let callee =
            self.body.callees.iter().position(is_start).expect("a body that names the context needs its start");
        let callee = u32::try_from(callee).expect("fewer than 2^32 callees");
        let register = self.register_of(local);
        if !self.has_storage(local) {
            self.emit_plain(Opcode::Function, register, 0, callee);
            return;
        }
        let mark = self.next;
        let pointer = self.temporary_register();
        self.emit_plain(Opcode::Function, pointer, 0, callee);
        self.allocate(register, self.size(Shape::Pointer));
        self.store(Shape::Pointer, pointer, Address { pointer: register, offset: 0 });
        self.next = mark;
    }

    fn result_holds_pointer(&self) -> bool {
        let holds = |shape: Shape, known: &[bool]| match shape {
            Shape::Void | Shape::Never | Shape::Scalar(_) | Shape::Vector(_) => false,
            Shape::Pointer => true,
            Shape::Aggregate(index) => known[index as usize],
        };
        let Shape::Aggregate(result) = self.input.result else { return holds(self.input.result, &[]) };
        // An aggregate's parts come before it.
        let mut known: Vec<bool> = Vec::with_capacity(result as usize + 1);
        for layout in &self.input.aggregates[..=result as usize] {
            let parts = self.input.aggregate_parts(layout);
            known.push(parts.iter().any(|&(_, part)| holds(part, &known)));
        }
        known[result as usize]
    }

    // ---------------------------------------------------------------------------------------------------- statements

    /// Compiles a block; the storage it made ends with it.
    fn block(&mut self, block: Block, destination: Destination) {
        let (owned, deferred) = (self.owned, self.deferred.len());
        for index in block.statements[0]..block.statements[1] {
            let mark = self.next;
            self.statement(self.body.statements[index as usize]);
            self.next = mark;
        }
        if let Some(value) = block.value {
            let mark = self.next;
            self.evaluate(value, destination);
            self.next = mark;
        }
        self.deferred_run(deferred, false);
        self.deferred.truncate(deferred);
        self.release(owned);
    }

    /// Compiles a deferred block, which its enclosing block's exits run, R-056.
    fn defer(&mut self, block: u32, when: DeferWhen) {
        let over = self.emit_plain(Opcode::Jump, 0, 0, 0);
        let start = self.position();
        // No register from here on is in use where the enclosing block exits.
        let resume = self.temporaries(2);
        let (owned, before) = (std::mem::take(&mut self.owned), std::mem::replace(&mut self.owned_before, resume + 1));
        self.block(self.body.blocks[block as usize], Destination::Nothing);
        (self.owned, self.owned_before) = (owned, before);
        self.emit_plain(Opcode::Resume, resume, 0, 0);
        self.jump_land(over);
        self.deferred.push(Deferred { start, resume, when });
    }

    /// Runs the deferred blocks waiting since `first` on the way out, at a `return` those its value's failure asks for.
    fn deferred_run(&mut self, first: usize, returning: bool) {
        let failed = local_register(self.body.locals.len() as u32);
        for index in (first..self.deferred.len()).rev() {
            let Deferred { start, resume, when } = self.deferred[index];
            let skipping = match when {
                DeferWhen::Error if !returning => continue,
                DeferWhen::Error => Some(0),
                DeferWhen::Success if returning => Some(1),
                DeferWhen::Success | DeferWhen::Always => None,
            };
            let skip = skipping.map(|answer| {
                let answer = self.constant(answer);
                self.emit_plain(Opcode::JumpIfEqual, 0, failed, answer)
            });
            self.emit_plain(Opcode::Defer, start, resume, 0);
            if let Some(skip) = skip {
                self.jump_land(skip);
            }
        }
    }

    /// Asks whether the value returned is a failure, before any deferred block runs, when one runs by the answer.
    fn failure_ask(&mut self, result: Destination) {
        let Some(Failure { local, value }) = self.body.failure else { return };
        if self.deferred.iter().all(|deferred| deferred.when == DeferWhen::Always) {
            return;
        }
        let shape = self.input.result;
        let returned = match result {
            Destination::Nothing => Location::Nothing,
            Destination::Register(register) => Location::Register(register),
            Destination::Memory(address) => Location::Memory(address),
        };
        self.bind(local, |compiler, to| compiler.load(shape, returned, to));
        self.evaluate(value, Destination::Register(local_register(self.body.locals.len() as u32)));
    }

    fn statement(&mut self, statement: Statement) {
        let owned = self.owned;
        match statement {
            Statement::Let { local, value } => return self.bind(local, |compiler, to| compiler.evaluate(value, to)),
            Statement::Expression(expression) => self.evaluate(expression, Destination::Nothing),
            Statement::Assign { place, value } => self.assign(place, value),
            Statement::Return(value) => return self.function_return(value),
            Statement::Defer { block, when } => return self.defer(block, when),
            Statement::Break { target, value } => {
                let open = self.open_target(target);
                let (destination, start, deferred) = (open.destination, open.owned, open.deferred);
                if let Some(value) = value {
                    self.evaluate_whole(value, destination);
                }
                self.deferred_run(deferred, false);
                self.leave(start);
                let mut exits = self.open_target(target).exits;
                self.jump_wait(&mut exits);
                self.open_target(target).exits = exits;
            }
            Statement::Continue { target } => {
                let open = self.open_target(target);
                let (start, deferred) = (open.owned, open.deferred);
                self.deferred_run(deferred, false);
                self.leave(start);
                self.back_edge(target);
            }
        }
        self.release(owned);
    }

    fn open_target(&mut self, target: u32) -> &mut Open {
        self.open[target as usize].as_mut().expect("a `break` or `continue` stands inside its target")
    }

    /// Ends the storage made since `owned` on the way out of a block, whose own end still counts it.
    fn leave(&mut self, owned: u32) {
        let here = self.owned;
        self.release(owned);
        self.owned = here;
    }

    /// Gives a local its value, `write` compiling it into the storage or the register that is the local's; the
    /// storage outlives the statement, and so do the temporaries of a value that a template's quote declares, R-185.
    fn bind(&mut self, local: u32, write: impl FnOnce(&mut Self, Destination)) {
        let shape = self.input.locals[local as usize];
        let register = self.register_of(local);
        let mut destination = Destination::Register(register);
        if self.has_storage(local) {
            self.allocate(register, self.size(shape));
            destination = Destination::Memory(Address { pointer: register, offset: 0 });
        }
        let owned = self.owned;
        write(self, destination);
        if !self.body.locals[local as usize].keeps_temporaries {
            self.release(owned);
        }
    }

    /// `place = value`: the place's operands, then the value, then the write, R-326.
    fn assign(&mut self, place: u32, value: u32) {
        let shape = self.input.places[place as usize];
        let location = self.place(place, self.contents[value as usize].statements);
        self.held.push((place, location));
        match (location, shape) {
            (Location::Nothing, _) => self.evaluate(value, Destination::Nothing),
            // A statement of the value, a deferred one too, still reads the local as it was.
            (Location::Register(register), _) if self.contents[value as usize].statements => {
                let built = self.operand(value, false);
                self.emit_plain(Opcode::Move, register, built, 0);
            }
            (Location::Register(register), _) => self.evaluate(value, Destination::Register(register)),
            (Location::Memory(address), _) if in_memory(shape) => {
                let built = self.temporary_register();
                self.allocate(built, self.size(shape));
                self.evaluate(value, Destination::Memory(Address { pointer: built, offset: 0 }));
                let pointer = self.pointer_register(address);
                self.copy(pointer, built, shape);
            }
            (Location::Memory(address), _) => {
                let register = self.operand(value, false);
                self.store(shape, register, address);
            }
            (Location::Swizzle(address, named), _) => {
                // Read whole before the first lane is written, since the value may be the vector itself.
                let from = self.memory_operand(value, true);
                let lanes = self.lanes_of(shape);
                for (lane, &to) in named[..usize::from(lanes.count)].iter().enumerate() {
                    self.lane_move(lanes.lane, (from, lane as u32), (address, u32::from(to)));
                }
            }
        }
        self.held.pop();
    }

    fn function_return(&mut self, value: Option<u32>) {
        let owned = self.owned;
        if let Some(value) = value {
            if self.deferred.is_empty() && self.tail_call(value) {
                return;
            }
            let destination = match self.input.result {
                Shape::Void | Shape::Never => Destination::Nothing,
                Shape::Scalar(_) | Shape::Pointer => Destination::Register(RESULT),
                Shape::Aggregate(_) | Shape::Vector(_) => Destination::Memory(Address { pointer: RESULT, offset: 0 }),
            };
            self.evaluate_whole(value, destination);
            self.failure_ask(destination);
        }
        self.deferred_run(0, true);
        // The frame's storage ends with it, so nothing is released here.
        self.emit_plain(Opcode::Return, 0, 0, 0);
        self.owned = owned;
    }

    /// Compiles a `return`'s operand that calls the function itself as a call in this frame's place, R-390, where the
    /// input says that it may be one.
    fn tail_call(&mut self, value: u32) -> bool {
        let Some(arguments) = self.input.self_tail_call_arguments(value) else { return false };
        let owned = self.owned;
        let outer = self.site_enter(value);
        let window = self.arguments(self.body.list(arguments));
        self.emit_plain(Opcode::TailCall, window, owned, 0);
        self.site = outer;
        self.owned = owned;
        true
    }

    /// Compiles what a `return` or `break` leaves with. An aggregate is built apart and then copied over all of the
    /// destination when the destination may be half built here, or when a statement of the value may leave it half
    /// built itself, after which the destination would be written again or read as it was.
    fn evaluate_whole(&mut self, value: u32, destination: Destination) {
        let shape = self.converted(value);
        let apart = self.building > 0 || self.contents[value as usize].statements;
        match (destination, shape) {
            (Destination::Memory(address), _) if apart && in_memory(shape) => {
                let built = self.storage_for(shape, Destination::Nothing);
                self.evaluate(value, Destination::Memory(built));
                let to = self.pointer_register(address);
                self.copy(to, built.pointer, shape);
            }
            _ => self.evaluate(value, destination),
        }
    }

    // ------------------------------------------------------------------------------------------------------- memory

    /// Writes a scalar or pointer of a register to memory.
    fn store(&mut self, shape: Shape, register: u32, address: Address) {
        let (pointer, offset) = self.reach(address);
        match shape {
            Shape::Void | Shape::Never => {}
            Shape::Scalar(scalar) => {
                self.emit(Opcode::Store, scalar, pointer, register, offset);
            }
            Shape::Pointer => {
                self.emit_plain(Opcode::StorePointer, pointer, register, offset);
            }
            Shape::Aggregate(_) | Shape::Vector(_) => panic!("an aggregate is copied, no register holds one"),
        }
    }

    fn copy(&mut self, to: u32, from: u32, shape: Shape) {
        self.copy_bytes(to, from, self.size(shape));
    }

    fn copy_bytes(&mut self, to: u32, from: u32, size: u64) {
        let size = self.constant(u128::from(size));
        self.emit_plain(Opcode::Copy, to, from, size);
    }

    /// Reads what is at a location into a destination.
    fn load(&mut self, shape: Shape, location: Location, destination: Destination) {
        match (location, shape) {
            (Location::Nothing, _) | (_, Shape::Void | Shape::Never) => {}
            (Location::Register(register), _) => self.deliver(shape, register, destination),
            (Location::Memory(address), _) if in_memory(shape) => {
                let to = match destination {
                    Destination::Memory(to) => self.pointer_register(to),
                    // The bytes dropped are still read, so an access outside its storage is found.
                    _ => {
                        let storage = self.temporary_register();
                        self.allocate(storage, self.size(shape));
                        storage
                    }
                };
                let from = self.pointer_register(address);
                self.copy(to, from, shape);
            }
            (Location::Memory(address), _) => {
                let register = self.register_for(destination);
                let (pointer, offset) = self.reach(address);
                match shape {
                    Shape::Scalar(scalar) => self.emit(Opcode::Load, scalar, register, pointer, offset),
                    _ => self.emit_plain(Opcode::LoadPointer, register, pointer, offset),
                };
                self.deliver(shape, register, destination);
            }
            (Location::Swizzle(from, named), _) => {
                let to = self.storage_for(shape, destination);
                let lanes = self.lanes_of(shape);
                for (lane, &named) in named[..usize::from(lanes.count)].iter().enumerate() {
                    self.lane_move(lanes.lane, (from, u32::from(named)), (to, lane as u32));
                }
                self.lanes_pad(to, lanes);
            }
        }
    }

    /// The register a scalar or pointer is made in on its way to a destination, which `deliver` finishes.
    fn register_for(&mut self, destination: Destination) -> u32 {
        match destination {
            Destination::Register(register) => register,
            Destination::Nothing | Destination::Memory(_) => self.temporary_register(),
        }
    }

    fn deliver(&mut self, shape: Shape, register: u32, destination: Destination) {
        match destination {
            Destination::Register(to) if to != register => {
                self.emit_plain(Opcode::Move, to, register, 0);
            }
            Destination::Memory(address) => self.store(shape, register, address),
            Destination::Nothing | Destination::Register(_) => {}
        }
    }

    // ------------------------------------------------------------------------------------------------------- places

    /// Where a place is, its operands evaluated here. `guarded` says that statements run before the place is used, so
    /// a pointer read from a local is kept as it is now.
    fn place(&mut self, place: u32, guarded: bool) -> Location {
        if let Some(&(_, location)) = self.held.iter().rev().find(|(held, _)| *held == place) {
            return location;
        }
        let shape = self.input.places[place as usize];
        match self.body.places[place as usize] {
            Place::Local(local) if self.has_storage(local) => {
                Location::Memory(Address { pointer: self.register_of(local), offset: 0 })
            }
            Place::Local(_) if matches!(shape, Shape::Void | Shape::Never) => Location::Nothing,
            Place::Local(local) => Location::Register(self.register_of(local)),
            Place::Pointee(pointer) => Location::Memory(Address { pointer: self.operand(pointer, guarded), offset: 0 }),
            Place::Field { place: outer, index } => {
                let location = self.place(outer, guarded);
                match (location, self.input.places[outer as usize]) {
                    (Location::Memory(address), outer @ Shape::Aggregate(_)) => {
                        let (offset, _) = self.part(outer, index);
                        Location::Memory(Address { offset: address.offset + offset, ..address })
                    }
                    (_, outer) => {
                        self.never_trap(outer);
                        Location::Nothing
                    }
                }
            }
            Place::Lane { place: outer, index } => {
                let location = self.place(outer, guarded || self.contents[index as usize].statements);
                let Location::Memory(address) = location else {
                    self.never_trap(self.input.places[outer as usize]);
                    return Location::Nothing;
                };
                let stride = self.size(shape);
                if let Expression::Integer(integer) = self.body.expressions[index as usize] {
                    let offset = address.offset + self.body.integers[integer as usize] as u64 * stride;
                    return Location::Memory(Address { offset, ..address });
                }
                let (from, index) = (self.pointer_register(address), self.operand(index, guarded));
                let register = self.temporary_register();
                self.step(register, from, index, stride);
                Location::Memory(Address { pointer: register, offset: 0 })
            }
            Place::Swizzle { place: outer, lanes } => match self.place(outer, guarded) {
                Location::Memory(address) => Location::Swizzle(address, lanes),
                _ => {
                    self.never_trap(self.input.places[outer as usize]);
                    Location::Nothing
                }
            },
            Place::Constant(integer) => {
                let register = self.temporary_register();
                let bytes = self.body.integers[integer as usize].to_le_bytes();
                self.bytes(register, &bytes[..self.size(shape) as usize]);
                Location::Memory(Address { pointer: register, offset: 0 })
            }
            Place::Named(_) if matches!(shape, Shape::Void | Shape::Never) => Location::Nothing,
            Place::Named(callee) => {
                let register = self.temporary_register();
                self.emit_plain(Opcode::Function, register, 0, callee);
                Location::Memory(Address { pointer: register, offset: 0 })
            }
            Place::Value(value) => match self.converted(value) {
                Shape::Void | Shape::Never => {
                    self.evaluate(value, Destination::Nothing);
                    Location::Nothing
                }
                Shape::Scalar(_) | Shape::Pointer => Location::Register(self.operand(value, guarded)),
                shape => {
                    let storage = self.temporary_register();
                    self.allocate(storage, self.size(shape));
                    let address = Address { pointer: storage, offset: 0 };
                    self.evaluate(value, Destination::Memory(address));
                    Location::Memory(address)
                }
            },
        }
    }

    // -------------------------------------------------------------------------------------------------- expressions

    /// Makes an expression's site the one traps are reported at, giving back the one before.
    fn site_enter(&mut self, expression: u32) -> u32 {
        let outer = self.site;
        let site = self.body.sites[expression as usize];
        if site != SITE_NONE {
            self.site = site;
        }
        outer
    }

    /// A scalar or pointer in a register, converted as its place wants: the local's own when it is one's value and no
    /// statement may write the local before the register is read, which `guarded` says may be.
    fn operand(&mut self, expression: u32, guarded: bool) -> u32 {
        if self.input.conversions[expression as usize] == Conversion::Same {
            match self.body.expressions[expression as usize] {
                Expression::Read(place) => {
                    let written = |root| match root {
                        Place::Local(local) => self.body.locals[local as usize].mutable,
                        _ => false,
                    };
                    let kept = guarded && written(self.body.place_root(place));
                    if let (Location::Register(register), false) = (self.place_direct(place), kept) {
                        return register;
                    }
                }
                Expression::Call { callee, arguments } => {
                    let outer = self.site_enter(expression);
                    let window = self.call(expression, callee, arguments, Destination::Nothing);
                    self.site = outer;
                    return window;
                }
                _ => {}
            }
        }
        let register = self.temporary_register();
        let mark = self.next;
        self.evaluate(expression, Destination::Register(register));
        self.next = mark;
        register
    }

    /// Where a place is when saying so evaluates nothing, or else `Nothing`.
    fn place_direct(&self, place: u32) -> Location {
        if let Some(&(_, location)) = self.held.iter().rev().find(|(held, _)| *held == place) {
            return location;
        }
        match self.body.places[place as usize] {
            Place::Local(local) if !self.has_storage(local) => Location::Register(self.register_of(local)),
            _ => Location::Nothing,
        }
    }

    /// Compiles an expression, its value converted as its place wants it and written to `destination`.
    fn evaluate(&mut self, expression: u32, destination: Destination) {
        self.depth += 1;
        if self.depth > DEPTH_MAX {
            harness::not_supported("P3");
        }
        let outer = self.site_enter(expression);
        match self.input.conversions[expression as usize] {
            Conversion::Same => {
                self.produce(expression, destination);
                self.never_trap(self.input.shapes[expression as usize]);
            }
            Conversion::Pointee(shape) => {
                let pointer = self.temporary_register();
                self.produce(expression, Destination::Register(pointer));
                self.load(shape, Location::Memory(Address { pointer, offset: 0 }), destination);
            }
            Conversion::Widen(target) => {
                let Shape::Scalar(scalar) = self.input.shapes[expression as usize] else {
                    panic!("only an integer widens")
                };
                let register = self.register_for(destination);
                self.produce(expression, Destination::Register(register));
                let at = self.emit(Opcode::Convert, scalar, register, register, 0);
                self.bytecode.instructions[at as usize].target = target;
                self.deliver(Shape::Scalar(target), register, destination);
            }
            Conversion::Parts(_) => harness::not_supported("P6"),
        }
        self.site = outer;
        self.depth -= 1;
    }

    /// `evaluate` before the conversion.
    fn produce(&mut self, expression: u32, destination: Destination) {
        let shape = self.input.shapes[expression as usize];
        match self.body.expressions[expression as usize] {
            Expression::Error => panic!("a body in error has no input"),
            Expression::Integer(index) | Expression::Float(index) => {
                self.constant_write(self.body.integers[index as usize], shape, destination);
            }
            Expression::Boolean(value) => self.constant_write(u128::from(value), shape, destination),
            Expression::Text { start, end } => self.text(start, end, shape, destination),
            Expression::Recast(pointer) if self.converted(pointer) == Shape::Pointer => {
                self.drop_value(pointer);
                self.emit_plain(Opcode::Address, 0, 0, 0);
            }
            // The interpreter calls no C, so nothing C wrote reaches it.
            Expression::Recast(value) | Expression::FromC(value) => self.evaluate(value, destination),
            Expression::EnumValues { backing, values } => self.enum_values(backing, values, shape, destination),
            Expression::Bytes { start, end } => {
                let register = self.register_for(destination);
                self.bytes(register, &self.body.text[start as usize..end as usize]);
                self.deliver(shape, register, destination);
            }
            Expression::Read(place) => {
                let location = self.place(place, false);
                self.load(shape, location, destination);
            }
            Expression::Address(place) => self.address(place, destination),
            // A type without bytes has parts without bytes, whose values still run.
            Expression::Struct { fields } if !matches!(shape, Shape::Aggregate(_)) => {
                self.body.list(fields).as_chunks().0.iter().for_each(|&[_, value]| self.drop_value(value));
            }
            // A `?*T` is its payload, or the null address.
            Expression::Variant { payload: Some(payload), .. } if shape == Shape::Pointer => {
                self.evaluate(payload, destination);
            }
            Expression::Variant { payload: None, .. } if shape == Shape::Pointer => {
                self.constant_write(0, shape, destination);
            }
            Expression::Variant { payload, .. } if !matches!(shape, Shape::Aggregate(_)) => {
                payload.into_iter().for_each(|payload| self.drop_value(payload));
            }
            Expression::Fill { value, .. } if !matches!(shape, Shape::Aggregate(_)) => self.drop_value(value),
            Expression::Elements { elements } if !matches!(shape, Shape::Aggregate(_)) => {
                self.body.list(elements).iter().for_each(|&element| self.drop_value(element));
            }
            Expression::Struct { fields } => {
                let address = self.storage_for(shape, destination);
                self.building += 1;
                for &[field, value] in self.body.list(fields).as_chunks().0 {
                    let (offset, _) = self.part(shape, field);
                    self.write_part(value, Address { offset: address.offset + offset, ..address });
                }
                self.building -= 1;
            }
            Expression::Variant { index, payload } => {
                let address = self.storage_for(shape, destination);
                self.building += 1;
                let tag = match self.niche(shape) {
                    // Nothing but its payload says that it is `some`, R-330.
                    Some(_) if payload.is_some() => None,
                    Some(none_bits) => Some(none_bits),
                    None => Some(u128::from(index)),
                };
                if let Some(tag) = tag {
                    let (_, tag_shape) = self.part(shape, 0);
                    self.constant_write(tag, tag_shape, Destination::Memory(address));
                }
                if let Some(payload) = payload {
                    let (offset, _) = self.part(shape, index + 1);
                    self.write_part(payload, Address { offset: address.offset + offset, ..address });
                }
                self.building -= 1;
            }
            Expression::Function(callee) => self.function_value(callee, None, shape, destination),
            Expression::Closure { callee, environment } => {
                self.function_value(callee, Some(environment), shape, destination);
            }
            Expression::Call { callee, arguments } => {
                let window = self.call(expression, callee, arguments, destination);
                if matches!(shape, Shape::Scalar(_) | Shape::Pointer) {
                    self.deliver(shape, window, destination);
                }
            }
            // A `c_fn` is the address of a C function, R-201, which C alone gives, so no evaluation holds one to call.
            Expression::CallValue { callee, .. } if self.input.shapes[callee as usize] == Shape::Pointer => {
                self.drop_value(callee);
                self.trap(TrapKind::Unreachable);
            }
            Expression::CallValue { callee, arguments } => {
                let arguments = self.body.list(arguments);
                let FunctionWords { code, environment } = self.function_words(callee);
                let window = self.window(expression, arguments, destination);
                self.environment_pass(window, arguments.len() as u32, environment);
                self.emit_plain(Opcode::CallValue, window, code, 0);
                if matches!(shape, Shape::Scalar(_) | Shape::Pointer) {
                    self.deliver(shape, window, destination);
                }
            }
            Expression::Intrinsic { intrinsic, arguments } => {
                let arguments = self.body.list(arguments);
                if self.takes_lanes(arguments) {
                    self.lanes_intrinsic(intrinsic, arguments, shape, destination);
                } else {
                    self.intrinsic(expression, shape, destination);
                }
            }
            Expression::Lanes { parts } => self.lanes(parts, shape, destination),
            Expression::LaneIndex { index, count } => {
                let Shape::Scalar(scalar) = self.converted(index) else { panic!("an index is an integer") };
                let register = self.register_for(destination);
                let (index, count) = (self.operand(index, false), self.constant(u128::from(count)));
                self.emit(Opcode::LaneIndex, scalar, register, index, count);
                self.deliver(shape, register, destination);
            }
            Expression::Product { left, right } => self.product(left, right, shape, destination),
            Expression::Element { pointer, index } => {
                let register = self.register_for(destination);
                let guarded = self.contents[index as usize].statements;
                let stride = self.size(self.input.pointee(expression));
                let from = self.operand(pointer, guarded);
                let count = self.operand(index, false);
                self.step(register, from, count, stride);
                self.deliver(shape, register, destination);
            }
            Expression::Elements { elements } => self.elements(elements, shape, destination),
            Expression::Zero => self.zero(shape, destination),
            Expression::Fill { value, count } => {
                self.fill(value, self.body.integers[count as usize], shape, destination);
            }
            Expression::Bit { storage, index } => {
                let register = self.register_for(destination);
                let storage = self.operand(storage, self.contents[index as usize].statements);
                let index = self.operand(index, false);
                self.emit_plain(Opcode::LoadBit, register, storage, index);
                self.deliver(shape, register, destination);
            }
            Expression::BitSet { arguments } => {
                let &[storage, index, value] = self.body.list(arguments) else {
                    panic!("a bit is written over three arguments")
                };
                let statements = |operand: u32| self.contents[operand as usize].statements;
                let (after_storage, after_index) = (statements(index) || statements(value), statements(value));
                let storage = self.operand(storage, after_storage);
                let index = self.operand(index, after_index);
                let value = self.operand(value, false);
                self.emit_plain(Opcode::StoreBit, storage, index, value);
            }
            Expression::Dangling => {
                let register = self.register_for(destination);
                self.bytes(register, &[]);
                self.deliver(shape, register, destination);
            }
            Expression::Trap { kind, .. } => self.trap(kind),
            Expression::Switch { scrutinee, arms } => self.switch(scrutinee, arms, destination),
            Expression::Loop { block, target } => self.repeat(block, target, destination),
            Expression::Block { block, target: None } => self.block(self.body.blocks[block as usize], destination),
            Expression::Block { block, target: Some(target) } => {
                self.open_push(target, destination, None);
                self.block(self.body.blocks[block as usize], destination);
                self.open_pop(target);
            }
        }
    }

    /// Runs an expression whose value has no bytes to put anywhere.
    fn drop_value(&mut self, value: u32) {
        let mark = self.next;
        self.evaluate(value, Destination::Nothing);
        self.next = mark;
    }

    /// `meta.storage_literal`: the elements one after another, or, for `b1`, each a bit of the storage's words, R-277.
    fn elements(&mut self, elements: [u32; 2], shape: Shape, destination: Destination) {
        let elements = self.body.list(elements);
        let address = self.storage_for(shape, destination);
        self.building += 1;
        if elements.first().is_some_and(|&element| self.converted(element) == Shape::Scalar(Scalar::B1)) {
            let word = Shape::Scalar(Scalar::U64);
            let mark = self.next;
            self.zero(shape, Destination::Memory(address));
            let storage = self.pointer_register(address);
            for (index, &element) in elements.iter().enumerate() {
                let mark = self.next;
                let bit = self.operand(element, false);
                let position = self.temporary_register();
                self.constant_write(index as u128, word, Destination::Register(position));
                self.emit_plain(Opcode::StoreBit, storage, position, bit);
                self.next = mark;
            }
            self.next = mark;
        } else {
            let mut offset = address.offset;
            for &element in elements {
                self.write_part(element, Address { offset, ..address });
                offset += self.size(self.converted(element));
            }
        }
        self.building -= 1;
    }

    /// `meta.zero`, R-117. Its padding is zero as in any new storage but stays unwritten, so it equals a literal of the
    /// same parts, R-289.
    fn zero(&mut self, shape: Shape, destination: Destination) {
        if !in_memory(shape) {
            return self.constant_write(0, shape, destination);
        }
        let address = self.storage_for(shape, destination);
        self.parts_zero(shape, address);
    }

    /// Writes zero to every scalar and pointer of the shape at the address. An aggregate met again is copied from where
    /// it was zeroed first, so the code grows with the types and not with their sizes; their nesting has any depth.
    fn parts_zero(&mut self, shape: Shape, address: Address) {
        let input = self.input;
        let mut zeroed: BTreeMap<u32, u64> = BTreeMap::new();
        let mut waiting = vec![ZeroWork::Part { shape, offset: address.offset }];
        while let Some(work) = waiting.pop() {
            let mark = self.next;
            match work {
                ZeroWork::Repeat { offset, written, size } => {
                    self.copies(Address { offset, ..address }, written, size);
                }
                ZeroWork::Part { shape: Shape::Void | Shape::Never, .. } => {}
                ZeroWork::Part { shape: shape @ (Shape::Scalar(_) | Shape::Pointer), offset } => {
                    self.constant_write(0, shape, Destination::Memory(Address { offset, ..address }));
                }
                // The zero that follows a third lane is written too, as `lanes_pad` does.
                ZeroWork::Part { shape: Shape::Vector(lanes), offset } => {
                    let written = u64::from(lanes.lane.bytes());
                    waiting.push(ZeroWork::Repeat { offset, written, size: u64::from(lanes.bytes()) });
                    waiting.push(ZeroWork::Part { shape: Shape::Scalar(lanes.lane), offset });
                }
                ZeroWork::Part { shape: shape @ Shape::Aggregate(index), offset } => {
                    if let Some(&first) = zeroed.get(&index) {
                        let to = self.pointer_register(Address { offset, ..address });
                        let from = self.pointer_register(Address { offset: first, ..address });
                        self.copy(to, from, shape);
                        self.next = mark;
                        continue;
                    }
                    zeroed.insert(index, offset);
                    let layout = &input.aggregates[index as usize];
                    if let Some(element) = input.storage_element(layout) {
                        // The bits of a `b1` storage lie in words, R-277.
                        let is_bits = element == Shape::Scalar(Scalar::B1);
                        let element = if is_bits { Shape::Scalar(Scalar::U64) } else { element };
                        let written = self.size(element);
                        waiting.push(ZeroWork::Repeat { offset, written, size: layout.size });
                        waiting.push(ZeroWork::Part { shape: element, offset });
                        continue;
                    }
                    for &(part_offset, shape) in input.aggregate_parts(layout) {
                        waiting.push(ZeroWork::Part { shape, offset: offset + part_offset });
                    }
                }
            }
            self.next = mark;
        }
    }

    /// A storage of one value over and over, R-280; for `b1`, words of that bit, what follows the last one zero, R-277.
    fn fill(&mut self, value: u32, count: u128, shape: Shape, destination: Destination) {
        let size = self.size(shape);
        if size == 0 {
            return self.evaluate(value, Destination::Nothing);
        }
        let address = self.storage_for(shape, destination);
        if self.converted(value) != Shape::Scalar(Scalar::B1) {
            self.building += 1;
            self.write_part(value, address);
            self.building -= 1;
            return self.copies(address, self.size(self.converted(value)), size);
        }
        let word = Shape::Scalar(Scalar::U64);
        let bit = self.operand(value, false);
        let filled = self.temporary_register();
        let word_of = |compiler: &mut Self, bits: u128, offset: u64| {
            let bits = compiler.constant(bits);
            let at = compiler.emit(Opcode::Multiply, Scalar::U64, filled, bit, bits);
            compiler.bytecode.instructions[at as usize].immediate = true;
            compiler.store(word, filled, Address { offset: address.offset + offset, ..address });
        };
        let last = size - u64::from(Scalar::U64.bytes());
        if last > 0 {
            word_of(self, u128::from(u64::MAX), 0);
            self.copies(address, u64::from(Scalar::U64.bytes()), last);
        }
        let rest = (count - 1) as u32 % u64::BITS + 1;
        word_of(self, u128::from(u64::MAX >> (u64::BITS - rest)), last);
    }

    /// Repeats the first `written` bytes at the address until `size` are, each copy twice as long as the one before.
    fn copies(&mut self, address: Address, mut written: u64, size: u64) {
        while written < size {
            let mark = self.next;
            let run = written.min(size - written);
            let to = self.pointer_register(Address { offset: address.offset + written, ..address });
            let from = self.pointer_register(address);
            self.copy_bytes(to, from, run);
            self.next = mark;
            written += run;
        }
    }

    /// Writes a field, payload or element.
    fn write_part(&mut self, value: u32, address: Address) {
        let mark = self.next;
        self.evaluate(value, Destination::Memory(address));
        self.next = mark;
    }

    /// Where an aggregate is built: the destination, or storage of the statement when its value is dropped.
    fn storage_for(&mut self, shape: Shape, destination: Destination) -> Address {
        if let Destination::Memory(address) = destination {
            return address;
        }
        let storage = self.temporary_register();
        self.allocate(storage, self.size(shape));
        Address { pointer: storage, offset: 0 }
    }

    fn constant_write(&mut self, bits: u128, shape: Shape, destination: Destination) {
        let register = self.register_for(destination);
        let constant = self.constant(bits);
        self.emit_plain(Opcode::Constant, register, 0, constant);
        self.deliver(shape, register, destination);
    }

    /// A string literal, a `String` or, R-106, a `*u8`.
    fn text(&mut self, start: u32, end: u32, shape: Shape, destination: Destination) {
        let bytes = [&self.body.text[start as usize..end as usize], &[0]];
        if shape == Shape::Pointer {
            let register = self.register_for(destination);
            self.bytes_joined(register, bytes);
            return self.deliver(shape, register, destination);
        }
        self.slice(bytes, u64::from(end - start), shape, destination);
    }

    /// The values of an enum, one after the other, and how many they are.
    fn enum_values(&mut self, backing: Scalar, values: [u32; 2], shape: Shape, destination: Destination) {
        let bytes = self.body.enum_values_bytes(backing, values);
        self.slice([&bytes, &[]], u64::from(values[1] - values[0]), shape, destination);
    }

    /// A slice over `count` elements that `bytes`, joined, hold for as long as the evaluation runs.
    fn slice(&mut self, bytes: [&[u8]; 2], count: u64, shape: Shape, destination: Destination) {
        let address = self.storage_for(shape, destination);
        let ((start_offset, start_shape), (count_offset, count_shape)) = (self.part(shape, 0), self.part(shape, 1));
        let register = self.temporary_register();
        self.bytes_joined(register, bytes);
        self.store(start_shape, register, Address { offset: address.offset + start_offset, ..address });
        let count_place = Destination::Memory(Address { offset: address.offset + count_offset, ..address });
        self.constant_write(u128::from(count), count_shape, count_place);
    }

    fn address(&mut self, place: u32, destination: Destination) {
        let shape = self.input.places[place as usize];
        let address = match self.place(place, false) {
            Location::Memory(address) => address,
            // A value no storage names is given some for as long as the statement runs.
            location => {
                let address = self.storage_for(shape, Destination::Nothing);
                self.load(shape, location, Destination::Memory(address));
                address
            }
        };
        let register = self.register_for(destination);
        self.pointer(address, register);
        self.deliver(Shape::Pointer, register, destination);
    }

    /// An intrinsic and, in a loop, every one its first operand is a chain of: `a + b + c` is as deep as it is long.
    fn intrinsic(&mut self, expression: u32, shape: Shape, destination: Destination) {
        let body = self.body;
        let row = |expression: u32| match body.expressions[expression as usize] {
            Expression::Intrinsic { intrinsic, arguments } => Some((intrinsic, body.list(arguments))),
            _ => None,
        };
        if let Some((intrinsic, &[left, right, added])) = row(expression) {
            return self.multiply_add(intrinsic.operand, [left, right, added], destination);
        }
        let register = self.register_for(destination);
        let site = self.site;
        let mut chain = Vec::new();
        let mut first = expression;
        while let Some((intrinsic, arguments)) = row(first) {
            chain.push((intrinsic, arguments.get(1).copied(), self.site));
            first = arguments[0];
            let is_link = row(first).is_some_and(|(_, inner)| inner.len() < 3 && !self.takes_lanes(inner));
            if !is_link || self.input.conversions[first as usize] != Conversion::Same {
                break;
            }
            self.site_enter(first);
        }
        let between = if chain.len() > 1 { self.temporary_register() } else { register };
        let mark = self.next;
        let innermost = chain.last().and_then(|&(_, right, _)| right);
        let mut left = self.operand(first, innermost.is_some_and(|right| self.contents[right as usize].statements));
        while let Some((intrinsic, right, site)) = chain.pop() {
            self.site = site;
            let (right, immediate) = match right {
                None => (0, false),
                Some(right) => match (body.expressions[right as usize], self.input.conversions[right as usize]) {
                    (Expression::Integer(index), Conversion::Same) => {
                        (self.constant(body.integers[index as usize]), true)
                    }
                    _ => (self.operand(right, false), false),
                },
            };
            let to = if chain.is_empty() { register } else { between };
            let at = self.emit(opcode_of(intrinsic.operation), intrinsic.operand, to, left, right);
            let instruction = &mut self.bytecode.instructions[at as usize];
            (instruction.target, instruction.immediate) = (intrinsic.target, immediate);
            left = to;
            self.next = mark;
        }
        self.site = site;
        self.deliver(shape, register, destination);
    }

    fn multiply_add(&mut self, scalar: Scalar, [left, right, added]: [u32; 3], destination: Destination) {
        let statements = |operand: u32| self.contents[operand as usize].statements;
        let (after_left, after_right) = (statements(right) || statements(added), statements(added));
        let left = self.operand(left, after_left);
        let right = self.operand(right, after_right);
        // The sum is built apart, since the destination may be an operand's own register.
        let register = self.temporary_register();
        self.evaluate(added, Destination::Register(register));
        self.emit(Opcode::MultiplyAdd, scalar, register, left, right);
        self.deliver(Shape::Scalar(scalar), register, destination);
    }

    // -------------------------------------------------------------------------------------------------------- lanes

    /// Whether an operation runs over lanes, R-045.
    fn takes_lanes(&self, operands: &[u32]) -> bool {
        operands.iter().any(|&operand| in_memory(self.converted(operand)))
    }

    /// Whether an operand after another may write what that one read.
    fn may_write(&self, operand: u32) -> bool {
        let Contents { statements, calls } = self.contents[operand as usize];
        statements || calls
    }

    /// An operand in memory, a vector, a matrix or a function value, read where it lies unless a later operand may
    /// write it first, which `guarded` says.
    fn memory_operand(&mut self, expression: u32, guarded: bool) -> Address {
        let shape = self.converted(expression);
        let same = self.input.conversions[expression as usize] == Conversion::Same;
        if let (Expression::Read(place), true) = (self.body.expressions[expression as usize], same && !guarded) {
            let location = self.place(place, false);
            if let Location::Memory(address) = location {
                return address;
            }
            let address = self.storage_for(shape, Destination::Nothing);
            self.load(shape, location, Destination::Memory(address));
            return address;
        }
        let address = self.storage_for(shape, Destination::Nothing);
        self.evaluate(expression, Destination::Memory(address));
        address
    }

    /// Copies one lane between two vectors, each its address and the lane's index.
    fn lane_move(&mut self, scalar: Scalar, from: (Address, u32), to: (Address, u32)) {
        let lane = |(address, index): (Address, u32)| Address {
            offset: address.offset + u64::from(index * scalar.bytes()),
            ..address
        };
        let mark = self.next;
        let register = self.temporary_register();
        self.load(Shape::Scalar(scalar), Location::Memory(lane(from)), Destination::Register(register));
        self.store(Shape::Scalar(scalar), register, lane(to));
        self.next = mark;
    }

    /// Writes the zero that follows a third lane in each column, R-045.
    fn lanes_pad(&mut self, address: Address, lanes: Lanes) {
        if lanes.count != 3 {
            return;
        }
        for column in 0..lanes.columns {
            let mark = self.next;
            let offset = address.offset + u64::from(u32::from(column) * lanes.bytes() + 3 * lanes.lane.bytes());
            let lane = Destination::Memory(Address { offset, ..address });
            self.constant_write(0, Shape::Scalar(lanes.lane), lane);
            self.next = mark;
        }
    }

    /// One operation over the lanes of a vector or a column, `to` a pointer to them or, for a compare, the register of
    /// its answer. `right_lane` is the type of the right operand's lanes, another than the left's only for a shift.
    fn lanes_emit(
        &mut self,
        intrinsic: Intrinsic,
        right_lane: Scalar,
        count: u8,
        to: u32,
        operands: [LanesOperand; 2],
    ) {
        let [(left, left_lanes), (right, right_lanes)] = operands.map(|operand| match operand {
            LanesOperand::Each(register) => (register, 0),
            LanesOperand::At(address) => (self.pointer_register(address), 1),
        });
        self.emit(Opcode::Lanes, right_lane, u32::from(count), left_lanes, right_lanes);
        let at = self.emit(opcode_of(intrinsic.operation), intrinsic.operand, to, left, right);
        self.bytecode.instructions[at as usize].target = intrinsic.target;
    }

    /// An intrinsic over each lane, R-116, a scalar beside vectors or matrices standing for every lane: a compare's
    /// answer is one `b8` for all of them, R-110.
    fn lanes_intrinsic(&mut self, intrinsic: Intrinsic, arguments: &[u32], shape: Shape, destination: Destination) {
        let mut operands = [LanesOperand::Each(RESULT); 3];
        let mut lanes = None;
        let mut right_lane = intrinsic.operand;
        for (index, &argument) in arguments.iter().enumerate() {
            let guarded = arguments[index + 1..].iter().any(|&later| self.may_write(later));
            let shape = self.converted(argument);
            operands[index] = if in_memory(shape) {
                let held = self.lanes_of(shape);
                if index == 1 {
                    right_lane = held.lane;
                }
                // The first operand's, since a shift's counts may be of another width.
                lanes = lanes.or(Some(held));
                LanesOperand::At(self.memory_operand(argument, guarded))
            } else {
                LanesOperand::Each(self.operand(argument, guarded))
            };
        }
        let lanes = lanes.expect("an operand has lanes");
        let column_of = |operand: LanesOperand, column: u8| match operand {
            LanesOperand::At(address) => {
                let offset = address.offset + u64::from(u32::from(column) * lanes.bytes());
                LanesOperand::At(Address { offset, ..address })
            }
            each @ LanesOperand::Each(_) => each,
        };
        let [left, right, added] = operands;
        let added = (arguments.len() > 2).then_some(added);
        if intrinsic.operation.is_compare() {
            let answer = self.temporary_register();
            self.lanes_emit(intrinsic, right_lane, lanes.count, answer, [left, right]);
            let combine = if intrinsic.operation == Operation::Equal { Opcode::BitAnd } else { Opcode::BitOr };
            for column in 1..lanes.columns {
                let mark = self.next;
                let next = self.temporary_register();
                let operands = [column_of(left, column), column_of(right, column)];
                self.lanes_emit(intrinsic, right_lane, lanes.count, next, operands);
                self.emit(combine, Scalar::B8, answer, answer, next);
                self.next = mark;
            }
            return self.deliver(shape, answer, destination);
        }
        let result = self.storage_for(shape, destination);
        let written = Lanes { lane: intrinsic.target, ..lanes };
        for column in 0..lanes.columns {
            let mark = self.next;
            let offset = result.offset + u64::from(u32::from(column) * written.bytes());
            let to = Address { offset, ..result };
            match added.map(|added| column_of(added, column)) {
                Some(LanesOperand::At(added)) => {
                    let (to, from) = (self.pointer_register(to), self.pointer_register(added));
                    self.copy_bytes(to, from, u64::from(lanes.bytes()));
                }
                Some(LanesOperand::Each(added)) => {
                    for lane in 0..u32::from(lanes.count) {
                        let offset = to.offset + u64::from(lane * lanes.lane.bytes());
                        self.store(Shape::Scalar(lanes.lane), added, Address { offset, ..to });
                    }
                }
                None => {}
            }
            let to = self.pointer_register(to);
            let operands = [column_of(left, column), column_of(right, column)];
            self.lanes_emit(intrinsic, right_lane, lanes.count, to, operands);
            self.next = mark;
        }
        self.lanes_pad(result, written);
    }

    /// A vector or matrix from its lanes, scalars and vectors laid out one after another.
    fn lanes(&mut self, parts: [u32; 2], shape: Shape, destination: Destination) {
        let lanes = self.lanes_of(shape);
        let address = self.storage_for(shape, destination);
        let (count, lane_bytes) = (u32::from(lanes.count), lanes.lane.bytes());
        let place_of = |lane: u32| Address {
            offset: address.offset + u64::from(lane / count * lanes.bytes() + lane % count * lane_bytes),
            ..address
        };
        self.building += 1;
        let mut lane = 0;
        for &part in self.body.list(parts) {
            let mark = self.next;
            if let Shape::Vector(held) = self.converted(part) {
                let from = self.memory_operand(part, false);
                let mut done = 0;
                while done < u32::from(held.count) {
                    // What is left of the part, or of the column it is laid into.
                    let run = (u32::from(held.count) - done).min(count - lane % count);
                    let from = Address { offset: from.offset + u64::from(done * lane_bytes), ..from };
                    let (to, from) = (self.pointer_register(place_of(lane)), self.pointer_register(from));
                    self.copy_bytes(to, from, u64::from(run * lane_bytes));
                    (done, lane) = (done + run, lane + run);
                }
            } else {
                self.write_part(part, place_of(lane));
                lane += 1;
            }
            self.next = mark;
        }
        self.lanes_pad(address, lanes);
        self.building -= 1;
    }

    /// The matrix product, a vector on the left a row and on the right a column, R-045: each sum adds its products from
    /// the first to the last, each step rounded.
    fn product(&mut self, left: u32, right: u32, shape: Shape, destination: Destination) {
        let [left_lanes, right_lanes] = [left, right].map(|operand| self.lanes_of(self.converted(operand)));
        let guarded = self.may_write(right);
        let (left, right) = (self.memory_operand(left, guarded), self.memory_operand(right, false));
        let result = self.storage_for(shape, destination);
        let (scalar, count) = (left_lanes.lane, u32::from(left_lanes.count));
        let operation = |operation| Intrinsic { operation, operand: scalar, target: scalar };
        let (multiply, add) = (operation(Operation::FloatMultiply), operation(Operation::FloatAdd));
        let lane_of = |address: Address, column: u32, lane: u32| Address {
            offset: address.offset + u64::from(column * left_lanes.bytes() + lane * scalar.bytes()),
            ..address
        };
        let element = Shape::Scalar(scalar);
        if left_lanes.is_matrix() {
            // A column of the result is the left columns, each times its own element of the right column, summed.
            let term = self.storage_for(Shape::Vector(left_lanes.column()), Destination::Nothing);
            for column in 0..u32::from(right_lanes.columns) {
                for index in 0..count {
                    let mark = self.next;
                    let factor = self.temporary_register();
                    let from = Location::Memory(lane_of(right, column, index));
                    self.load(element, from, Destination::Register(factor));
                    let sum = lane_of(result, column, 0);
                    let to = self.pointer_register(if index == 0 { sum } else { term });
                    let from = LanesOperand::At(lane_of(left, index, 0));
                    self.lanes_emit(multiply, scalar, left_lanes.count, to, [from, LanesOperand::Each(factor)]);
                    if index > 0 {
                        let to = self.pointer_register(sum);
                        let terms = [LanesOperand::At(sum), LanesOperand::At(term)];
                        self.lanes_emit(add, scalar, left_lanes.count, to, terms);
                    }
                    self.next = mark;
                }
            }
        } else {
            for column in 0..count {
                let mark = self.next;
                let (sum, first, second) =
                    (self.temporary_register(), self.temporary_register(), self.temporary_register());
                for index in 0..count {
                    self.load(element, Location::Memory(lane_of(left, 0, index)), Destination::Register(first));
                    self.load(element, Location::Memory(lane_of(right, column, index)), Destination::Register(second));
                    let to = if index == 0 { sum } else { first };
                    self.emit(Opcode::Multiply, scalar, to, first, second);
                    if index > 0 {
                        self.emit(Opcode::Add, scalar, sum, sum, first);
                    }
                }
                self.store(element, sum, lane_of(result, 0, column));
                self.next = mark;
            }
        }
        self.lanes_pad(result, self.lanes_of(shape));
    }

    // -------------------------------------------------------------------------------------------------------- calls

    fn call(&mut self, expression: u32, callee: u32, arguments: [u32; 2], destination: Destination) -> u32 {
        let window = self.window(expression, self.body.list(arguments), destination);
        self.emit_plain(Opcode::Call, window, 0, callee);
        window
    }

    /// Writes a function value, R-053: the address of its code and of its environment, null for a function that
    /// captures nothing.
    fn function_value(&mut self, callee: u32, environment: Option<u32>, shape: Shape, destination: Destination) {
        let code_place = self.storage_for(shape, destination);
        let environment_place = self.environment_place(code_place);
        let code = self.temporary_register();
        self.emit_plain(Opcode::Function, code, 0, callee);
        self.store(Shape::Pointer, code, code_place);
        match environment {
            Some(environment) => self.write_part(environment, environment_place),
            None => self.constant_write(0, Shape::Pointer, Destination::Memory(environment_place)),
        }
    }

    /// Reads a function value's two words into registers, before a call's arguments run, R-326.
    fn function_words(&mut self, function_value: u32) -> FunctionWords {
        let place = self.memory_operand(function_value, false);
        let words = FunctionWords { code: self.temporary_register(), environment: self.temporary_register() };
        self.load(Shape::Pointer, Location::Memory(place), Destination::Register(words.code));
        let environment_place = self.environment_place(place);
        self.load(Shape::Pointer, Location::Memory(environment_place), Destination::Register(words.environment));
        words
    }

    /// Where the function value at `code_place` holds its environment, behind the address of its code.
    fn environment_place(&self, code_place: Address) -> Address {
        Address { offset: code_place.offset + u64::from(self.input.pointer_bytes), ..code_place }
    }

    /// Passes the environment in the register after the last argument's of the window just made.
    fn environment_pass(&mut self, window: u32, argument_count: u32, environment: u32) {
        self.next = window + 1;
        let arguments = self.temporaries(argument_count + 1);
        self.emit_plain(Opcode::Move, arguments + argument_count, environment, 0);
        self.next = window + 1;
    }

    /// Nothing runs after an expression of a type without values, R-060.
    fn never_trap(&mut self, shape: Shape) {
        if shape == Shape::Never {
            self.trap(TrapKind::Unreachable);
        }
    }

    /// The callee's window with its arguments evaluated and, for an aggregate, where its result goes.
    fn window(&mut self, expression: u32, arguments: &[u32], destination: Destination) -> u32 {
        let shape = self.input.shapes[expression as usize];
        if in_memory(shape) {
            let address = self.storage_for(shape, destination);
            let window = self.arguments(arguments);
            self.pointer(address, window);
            return window;
        }
        self.arguments(arguments)
    }

    /// The callee's window with its arguments evaluated, each aggregate a copy the callee alone reads. Only the
    /// window's first register stays in use after it.
    fn arguments(&mut self, arguments: &[u32]) -> u32 {
        let window = self.temporaries(arguments.len() as u32 + 1);
        for (register, &argument) in (window + 1..).zip(arguments) {
            let mark = self.next;
            let shape = self.converted(argument);
            if in_memory(shape) {
                self.allocate(register, self.size(shape));
                self.evaluate(argument, Destination::Memory(Address { pointer: register, offset: 0 }));
            } else {
                self.evaluate(argument, Destination::Register(register));
            }
            self.next = mark;
        }
        self.next = window + 1;
        window
    }

    // ------------------------------------------------------------------------------------------------------ control

    fn open_push(&mut self, target: u32, destination: Destination, remaining: Option<u32>) {
        let (owned, deferred, start) = (self.owned, self.deferred.len(), self.position());
        self.open[target as usize] = Some(Open { destination, owned, deferred, start, remaining, exits: Jumps::NONE });
    }

    fn open_pop(&mut self, target: u32) {
        if let Some(open) = self.open[target as usize].take() {
            self.jumps_land(open.exits);
        }
    }

    /// `loop`, its limit evaluated once before the first iteration, R-067.
    fn repeat(&mut self, block: u32, target: u32, destination: Destination) {
        let limit = match self.body.targets[target as usize] {
            Target::Loop { limit } => limit,
            Target::Block => None,
        };
        let remaining = limit.map(|limit| {
            let remaining = self.temporary_register();
            self.evaluate(limit, Destination::Register(remaining));
            remaining
        });
        self.open_push(target, destination, remaining);
        self.block(self.body.blocks[block as usize], Destination::Nothing);
        self.back_edge(target);
        self.open_pop(target);
    }

    fn back_edge(&mut self, target: u32) {
        let open = self.open_target(target);
        let (start, remaining) = (open.start, open.remaining);
        match remaining {
            Some(remaining) => self.emit_plain(Opcode::JumpBackLimited, start, remaining, 0),
            None => self.emit_plain(Opcode::JumpBack, start, 0, 0),
        };
    }

    /// `switch`: the patterns in order, each a jump to its arm, a `tag` trap when none matches, then the arms.
    /// The patterns of the arms up to a guarded one are tested together, then those after it, where its guard falls to.
    fn switch(&mut self, scrutinee: u32, arms: [u32; 2], destination: Destination) {
        let body = self.body;
        let arms = &body.arms[arms[0] as usize..arms[1] as usize];
        let is_guarded = |arm: &Arm| arm.guards[0] != arm.guards[1];
        // A guard may write what the arms after it still match.
        let scrutinee = self.scrutinee_evaluate(scrutinee, arms.iter().any(is_guarded));
        let mut exits = Jumps::NONE;
        let mut unmatched = Jumps::NONE;
        for run in arms.split_inclusive(is_guarded) {
            self.jumps_land(std::mem::replace(&mut unmatched, Jumps::NONE));
            // The test of a pattern is one instruction, so those of an arm stand side by side.
            let mut tests = self.position();
            for arm in run {
                for &pattern in &body.patterns[arm.patterns[0] as usize..arm.patterns[1] as usize] {
                    self.pattern_jump(pattern, scrutinee);
                }
            }
            self.jump_wait(&mut unmatched);
            for arm in run {
                let tests_end = tests + arm.patterns[1] - arm.patterns[0];
                (tests..tests_end).for_each(|test| self.jump_land(test));
                tests = tests_end;
                self.arm(arm, scrutinee, destination, &mut unmatched);
                self.jump_wait(&mut exits);
            }
        }
        self.jumps_land(unmatched);
        self.trap(TrapKind::Tag);
        self.jumps_land(exits);
    }

    /// The jump taken when a pattern matches, the one instruction this emits.
    fn pattern_jump(&mut self, pattern: Pattern, scrutinee: Scrutinee) -> u32 {
        if let Pattern::Whole { pattern, .. } = pattern {
            return self.pattern_jump(self.body.patterns[pattern as usize], scrutinee);
        }
        self.pattern_flat(pattern);
        let Some(bits) = self.body.pattern_value(pattern) else { return self.emit_plain(Opcode::Jump, 0, 0, 0) };
        // Without one the scrutinee has no value, and its evaluation ended in a trap.
        let Some(selector) = scrutinee.selector else { return self.emit_plain(Opcode::Jump, 0, 0, 0) };
        let bits = self.constant(bits);
        self.emit_plain(Opcode::JumpIfEqual, 0, selector, bits)
    }

    /// An arm whose pattern matched: its binding, its guard, whose failure adds a jump to `unmatched`, and its block.
    fn arm(&mut self, arm: &Arm, scrutinee: Scrutinee, destination: Destination, unmatched: &mut Jumps) {
        let body = self.body;
        let (owned, mark) = (self.owned, self.next);
        self.pattern_bind(body.patterns[arm.patterns[0] as usize], scrutinee);
        for &guard in &body.guards[arm.guards[0] as usize..arm.guards[1] as usize] {
            self.guard(guard, owned, unmatched);
        }
        self.block(body.blocks[arm.block as usize], destination);
        self.release(owned);
        self.next = mark;
    }

    /// An entry of a guard. Where it does not hold, the storage made since `owned` ends and a jump of `unmatched`
    /// leaves.
    fn guard(&mut self, guard: Guard, owned: u32, unmatched: &mut Jumps) {
        match guard {
            Guard::Condition(condition) => {
                let condition = self.operand(condition, false);
                let truth = self.constant(1);
                let holds = self.emit_plain(Opcode::JumpIfEqual, 0, condition, truth);
                self.guard_fail(holds, owned, unmatched);
            }
            Guard::Let { value, pattern } => {
                let pattern = self.body.patterns[pattern as usize];
                let scrutinee = self.scrutinee_evaluate(value, false);
                let holds = self.pattern_jump(pattern, scrutinee);
                self.guard_fail(holds, owned, unmatched);
                self.pattern_bind(pattern, scrutinee);
            }
        }
    }

    /// The way out of a guard's entry, which the jump `holds` passes over.
    fn guard_fail(&mut self, holds: u32, owned: u32, unmatched: &mut Jumps) {
        self.leave(owned);
        self.jump_wait(unmatched);
        self.jump_land(holds);
    }

    /// Evaluates what patterns are matched against. `guarded` says that it may be written before an arm binds its
    /// payload.
    fn scrutinee_evaluate(&mut self, expression: u32, guarded: bool) -> Scrutinee {
        let shape = self.converted(expression);
        let location = self.scrutinee_locate(expression, shape, guarded);
        let selector = match (location, shape) {
            (Location::Memory(address), Shape::Aggregate(_)) => {
                let tag = self.temporary_register();
                let (offset, tag_shape) = self.part(shape, 0);
                let at = Location::Memory(Address { offset: address.offset + offset, ..address });
                self.load(tag_shape, at, Destination::Register(tag));
                if let Some(none_bits) = self.niche(shape) {
                    self.niche_compare(tag, tag_shape, none_bits);
                }
                Some(tag)
            }
            (Location::Register(register), Shape::Pointer) => {
                let variant = self.temporary_register();
                self.emit_plain(Opcode::Absent, variant, register, 0);
                Some(variant)
            }
            (Location::Register(register), _) => Some(register),
            _ => None,
        };
        Scrutinee { location, shape, selector }
    }

    /// Turns the bits that a `?T` over a niche begins with into its variant: 1, `none`, where they are the niche.
    fn niche_compare(&mut self, register: u32, shape: Shape, none_bits: u128) {
        let Shape::Scalar(scalar) = shape else { panic!("a niche is an integer, not {shape:?}") };
        let none_bits = self.constant(none_bits);
        let at = self.emit(Opcode::Equal, scalar, register, register, none_bits);
        self.bytecode.instructions[at as usize].immediate = true;
    }

    /// The scrutinee, a place read where it lies unless it is `guarded`: an arm's binding copies its payload before the
    /// arm runs.
    fn scrutinee_locate(&mut self, expression: u32, shape: Shape, guarded: bool) -> Location {
        let same = self.input.conversions[expression as usize] == Conversion::Same;
        match (self.body.expressions[expression as usize], shape) {
            (_, Shape::Void | Shape::Never) => {
                self.evaluate(expression, Destination::Nothing);
                Location::Nothing
            }
            (Expression::Read(place), _) if in_memory(shape) && same && !guarded => self.place(place, false),
            (_, Shape::Scalar(_) | Shape::Pointer) => Location::Register(self.operand(expression, guarded)),
            _ => {
                let address = self.storage_for(shape, Destination::Nothing);
                self.evaluate(expression, Destination::Memory(address));
                Location::Memory(address)
            }
        }
    }

    /// The local a pattern one level deep binds, of the value or of a variant's payload.
    fn pattern_flat(&self, pattern: Pattern) -> Option<u32> {
        let payload = match pattern {
            Pattern::Variant { payload: Some(row), .. } => self.body.patterns[row as usize],
            Pattern::Integer(_) | Pattern::Boolean(_) | Pattern::Variant { payload: None, .. } => return None,
            pattern => pattern,
        };
        match payload {
            Pattern::Bind(local) => Some(local),
            Pattern::Any => None,
            _ => harness::not_supported("P6"),
        }
    }

    /// Gives a pattern's locals their values: the payload of the variant it names, or the whole scrutinee.
    fn pattern_bind(&mut self, pattern: Pattern, scrutinee: Scrutinee) {
        if let Pattern::Whole { name, pattern } = pattern {
            self.pattern_bind(self.body.patterns[name as usize], scrutinee);
            return self.pattern_bind(self.body.patterns[pattern as usize], scrutinee);
        }
        let Some(local) = self.pattern_flat(pattern) else { return };
        let bound = match (scrutinee.location, pattern) {
            (Location::Memory(address), Pattern::Variant { index, .. }) => {
                let (offset, _) = self.part(scrutinee.shape, index + 1);
                Location::Memory(Address { offset: address.offset + offset, ..address })
            }
            (location, _) => location,
        };
        let local_shape = self.input.locals[local as usize];
        self.bind(local, |compiler, to| compiler.load(local_shape, bound, to));
    }
}

/// What the patterns of a `switch` or of a guard's `let` are matched against.
#[derive(Clone, Copy)]
struct Scrutinee {
    location: Location,
    shape: Shape,
    /// The register that tells the patterns apart, a union's tag, whether an optional pointer or a `?T` over a niche
    /// is absent, or the value itself; `None` for a value without bytes.
    selector: Option<u32>,
}

/// How many expressions deep a body is compiled, each some frames of a stack that is 8 MB on a one-thread run. Source
/// nests far less, `NESTING_MAX`; only a chain folded into calls, over vectors or to the right, is as deep as it is
/// long.
const DEPTH_MAX: u32 = 1024;

/// How many of the last constants a new one is looked for among, so the pool of a long body is built in linear time.
const CONSTANTS_SEARCHED: usize = 16;

/// Whether a type lets what it points to be written. A function's value may, since its type does not say what its
/// environment holds, R-053.
fn is_writing(key: &TypeKey) -> bool {
    matches!(key, TypeKey::Pointer { mutable: true, .. } | TypeKey::Function { .. })
}
