//! The interpreter's register bytecode, COMPILER_SPEC, The compile time interpreter, compiled from a function's
//! `CheckedBody` and the shapes `FunctionInput` gives it, never from nya IR.
//!
//! A frame's window holds the function's result in register 0, for an aggregate the pointer to the storage its caller
//! gives it, then each local at its index plus one, then temporaries used as a stack. A call's window begins at one of
//! its caller's temporaries, whose next ones hold the arguments, so passing them moves nothing. A scalar or a pointer
//! lives in its register; an aggregate, and a local a pointer is taken to, in storage its register points to, which the
//! frame owns until the block or the statement that made it ends. An aggregate is always built in storage nothing else
//! names yet and then copied, so a value read while another is built is never half of it.

use std::fmt::Write as _;

use super::memory::Class;
use super::{TrapKind, type_reaches};
use crate::check::{
    Arm, Block, CheckedBody, Conversion, Db, Expression, FunctionInput, Guard, Pattern, Place, SITE_NONE, Shape,
    Statement, Target, TypeKey,
};
use crate::database::Declaration;
use crate::lang::{Intrinsic, Operation, Scalar};
use crate::layout::type_layout;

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
    /// `a = b` as `target`, exact or an `overflow` trap.
    Convert,
    /// `a =` the low bits of `b` that `target` holds.
    ConvertWrap,
    /// `a =` the address of the constant bytes `c`.
    Text,
    /// `a =` the address of the callee `c`.
    Function,
    /// `a =` new storage of the frame, of the constant `c` bytes.
    Allocate,
    /// Ends the frame's storage past its first `a`.
    Release,
    /// `a =` the scalar `c` bytes past the pointer `b`, a `tag` trap on a `b8` that is neither value, R-329.
    Load,
    LoadPointer,
    /// Writes `b` to `c` bytes past the pointer `a`.
    Store,
    StorePointer,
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
    /// Goes on at the instruction `a` when `b` is the constant `c`.
    JumpIfEqual,
    /// The back edge of a loop, one step, R-345: goes on at the instruction `a`.
    JumpBack,
    /// A back edge that takes one from the count `b` first, a `limit` trap when none is left, R-067.
    JumpBackLimited,
    /// Calls the callee `c`, its window beginning at `a`, one step.
    Call,
    /// Calls the function `b` points to.
    CallValue,
    /// Calls the function itself with the window at `a` in place of this frame, whose storage past its first `b` the
    /// arguments are, R-390.
    TailCall,
    Return,
    /// Traps with the kind `a`, its place in `TrapKind::ALL`.
    Trap,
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

/// A function's bytecode, position-free: its sites are bytes of its declaration's copy.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Bytecode {
    pub instructions: Vec<Instruction>,
    /// Where a trap of each instruction is reported.
    pub sites: Vec<u32>,
    pub constants: Vec<u128>,
    /// The bytes with an address of their own, a string literal's with the zero after them, R-106, ranges of `text`.
    pub texts: Vec<[u32; 2]>,
    pub text: Vec<u8>,
    pub callees: Vec<Declaration>,
    pub parameters: Vec<Class>,
    pub result: Class,
    /// How many registers its window holds.
    pub registers: u32,
    /// Whether one call's result answers another with equal arguments: the result holds no pointer, no argument
    /// reaches a `*mut`, and the parameters' registers still hold the arguments when it returns.
    pub memoizable: bool,
}

impl Bytecode {
    /// One line per instruction, for `-compiler_dump interpret`.
    pub fn describe(&self) -> Vec<String> {
        self.instructions
            .iter()
            .enumerate()
            .map(|(index, instruction)| {
                let Instruction { opcode, scalar, target, immediate, a, b, c } = *instruction;
                let mut line = format!("{index} {opcode:?} {scalar}");
                if matches!(opcode, Opcode::Convert | Opcode::ConvertWrap) {
                    let _ = write!(line, " {target}");
                }
                let _ = write!(line, " {a} {b} {}{c}", if immediate { "constant " } else { "" });
                line
            })
            .collect()
    }

    /// The bytecode of an intrinsic, for a call through its value.
    pub fn of_intrinsic(intrinsic: Intrinsic) -> Self {
        let (parameters, result) = intrinsic.signature();
        let class = |scalar: Scalar| Class::Scalar((scalar.bits() / 8) as u8);
        let instruction = |opcode| Instruction {
            opcode,
            scalar: intrinsic.operand,
            target: intrinsic.target,
            immediate: false,
            a: 0,
            b: 1,
            c: 2,
        };
        Self {
            instructions: vec![instruction(opcode_of(intrinsic.operation)), instruction(Opcode::Return)],
            sites: vec![0; 2],
            constants: Vec::new(),
            texts: Vec::new(),
            text: Vec::new(),
            callees: Vec::new(),
            registers: parameters.len() as u32 + 1,
            parameters: parameters.into_iter().map(class).collect(),
            result: class(result),
            memoizable: false,
        }
    }
}

/// The opcode of an operation, the one place that knows both names.
fn opcode_of(operation: Operation) -> Opcode {
    match operation {
        Operation::Add => Opcode::Add,
        Operation::Subtract => Opcode::Subtract,
        Operation::Multiply => Opcode::Multiply,
        Operation::Divide => Opcode::Divide,
        Operation::Remainder => Opcode::Remainder,
        Operation::BitAnd => Opcode::BitAnd,
        Operation::BitOr => Opcode::BitOr,
        Operation::BitXor => Opcode::BitXor,
        Operation::Equal => Opcode::Equal,
        Operation::NotEqual => Opcode::NotEqual,
        Operation::CompareLess => Opcode::Less,
        Operation::CompareLessEqual => Opcode::LessOrEqual,
        Operation::CompareGreater => Opcode::Greater,
        Operation::CompareGreaterEqual => Opcode::GreaterOrEqual,
        Operation::Convert => Opcode::Convert,
        Operation::ConvertWrap => Opcode::ConvertWrap,
        Operation::FloatAdd
        | Operation::FloatSubtract
        | Operation::FloatMultiply
        | Operation::FloatDivide
        | Operation::FloatMultiplyAdd
        | Operation::FloatNegate
        | Operation::ConvertRound
        | Operation::ConvertTruncate
        | Operation::ConvertSaturate => panic!("a body that awaits a phase has no bytecode"),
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
}

/// A labelled block or loop being compiled.
struct Open {
    destination: Destination,
    /// The storage the frame owns where it begins.
    owned: u32,
    /// The loop's first instruction.
    start: u32,
    /// The register counting the back edges a `limit iterations` leaves.
    remaining: Option<u32>,
    /// The jumps to its end.
    exits: Vec<u32>,
}

/// What an expression's rows hold, for the rules that read a whole operand.
#[derive(Clone, Copy, Default)]
struct Contents {
    /// A block, so statements that may write a local.
    statements: bool,
    /// A pointer to a local or a held value of the function.
    addresses: bool,
}

const _: () = assert!(size_of::<Contents>() == 2);

struct Compiler<'input> {
    db: Db<'input>,
    declaration: Declaration,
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
    /// How many allocations the frame owns here.
    owned: u32,
    /// How many aggregates are half built here.
    building: u32,
    /// How many expressions hold the one compiled now.
    depth: u32,
    site: u32,
}

/// The phase a body that checked clean waits for before it has bytecode: it holds storage of a counted type, traps by
/// name, computes with floats or vectors, zeroes a value, defers a statement or calls an instance with arguments, whose
/// functions the interpreter does not tell apart.
pub fn phase_awaited(db: Db<'_>, input: &FunctionInput) -> Option<&'static str> {
    let is_awaited = |expression: &Expression| {
        matches!(
            expression,
            Expression::Bit { .. }
                | Expression::BitSet { .. }
                | Expression::Elements { .. }
                | Expression::Dangling
                | Expression::Trap { .. }
                | Expression::Lanes { .. }
                | Expression::LaneIndex { .. }
                | Expression::Product { .. }
                | Expression::Zero
                | Expression::Fill { .. }
        ) || matches!(expression, Expression::Intrinsic { intrinsic, .. } if intrinsic_awaited(*intrinsic).is_some())
    };
    let widens_to_float =
        |conversion: &Conversion| matches!(conversion, Conversion::Widen(scalar) if scalar.is_float());
    let parts = input.parts.iter().map(|(_, shape)| shape);
    let mut shapes = input.shapes.iter().chain(&input.places).chain(&input.locals).chain(parts);
    let calls_instance = input.body.callees.iter().any(|callee| !callee.arguments(db).is_empty());
    let awaits = calls_instance
        || input.body.expressions.iter().any(is_awaited)
        || input.conversions.iter().any(widens_to_float)
        || shapes.any(|shape| matches!(shape, Shape::Vector(_)))
        || input.body.statements.iter().any(|statement| matches!(statement, Statement::Defer { .. }));
    awaits.then_some("P3")
}

/// The phase an intrinsic without an opcode here waits for: a float's, and a conversion that saturates.
pub fn intrinsic_awaited(intrinsic: Intrinsic) -> Option<&'static str> {
    let is_float = intrinsic.operand.is_float() || intrinsic.target.is_float();
    (is_float || intrinsic.operation == Operation::ConvertSaturate).then_some("P3")
}

/// The bytecode of a function whose body checked clean and awaits no phase, `phase_awaited`.
pub fn bytecode_build(db: Db<'_>, declaration: Declaration, input: &FunctionInput) -> Bytecode {
    let body = input.body.as_ref();
    let mut compiler = Compiler {
        db,
        declaration,
        input,
        body,
        bytecode: Bytecode {
            instructions: Vec::with_capacity(body.expressions.len() * 2),
            sites: Vec::with_capacity(body.expressions.len() * 2),
            constants: Vec::new(),
            texts: Vec::new(),
            text: Vec::new(),
            callees: body.callees.iter().map(|callee| callee.declaration(db)).collect(),
            parameters: Vec::new(),
            result: Class::Nothing,
            registers: 0,
            memoizable: false,
        },
        contents: contents_find(body),
        open: body.targets.iter().map(|_| None).collect(),
        held: Vec::new(),
        next: local_register(body.locals.len() as u32),
        owned: 0,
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
            | Expression::Function(_) => {}
            Expression::Read(place) => self.add_place(&mut found, place),
            Expression::Address(place) => {
                self.add_place(&mut found, place);
                found.addresses |= !matches!(place_root(body, place), Place::Pointee(_) | Place::Constant(_));
            }
            Expression::Struct { fields } => {
                body.list(fields).as_chunks().0.iter().for_each(|&[_, value]| self.add_operand(&mut found, value));
            }
            Expression::Variant { payload, .. } => {
                payload.into_iter().for_each(|payload| self.add_operand(&mut found, payload))
            }
            Expression::Call { arguments, .. } | Expression::Intrinsic { arguments, .. } => {
                body.list(arguments).iter().for_each(|&argument| self.add_operand(&mut found, argument));
            }
            Expression::CallValue { callee, arguments } => {
                self.add_operand(&mut found, callee);
                body.list(arguments).iter().for_each(|&argument| self.add_operand(&mut found, argument));
            }
            Expression::Element { pointer, index } => {
                self.add_operand(&mut found, pointer);
                self.add_operand(&mut found, index);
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
            Expression::Bit { .. }
            | Expression::BitSet { .. }
            | Expression::Elements { .. }
            | Expression::Dangling
            | Expression::Lanes { .. }
            | Expression::LaneIndex { .. }
            | Expression::Product { .. }
            | Expression::Zero
            | Expression::Fill { .. }
            | Expression::Trap { .. } => panic!("a body that awaits a phase has no bytecode"),
        }
        self.found[expression as usize] = Some(found);
        found
    }

    fn add_operand(&mut self, found: &mut Contents, operand: u32) {
        let operand = self.expression_contents(operand);
        found.statements |= operand.statements;
        found.addresses |= operand.addresses;
    }

    fn add_place(&mut self, found: &mut Contents, place: u32) {
        if let Place::Pointee(operand) | Place::Value(operand) = place_root(self.body, place) {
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
                Statement::Defer { .. } | Statement::Continue { .. } => {}
            }
        }
        value.into_iter().for_each(|value| self.add_operand(found, value));
        found.statements = true;
    }
}

/// The place a chain of fields begins at.
fn place_root(body: &CheckedBody, mut place: u32) -> Place {
    loop {
        match body.places[place as usize] {
            Place::Field { place: outer, .. } => place = outer,
            root => return root,
        }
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
        let start = self.bytecode.text.len() as u32;
        self.bytecode.text.extend_from_slice(bytes);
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
            self.emit_plain(Opcode::Release, owned, 0, 0);
        }
        self.owned = owned;
    }

    fn trap(&mut self, kind: TrapKind) {
        self.emit_plain(Opcode::Trap, kind as u32, 0, 0);
    }

    /// Sends the jumps `jumps` here.
    fn land(&mut self, jumps: Vec<u32>) {
        let position = self.position();
        for jump in jumps {
            self.bytecode.instructions[jump as usize].a = position;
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
            Shape::Scalar(scalar) => u64::from(scalar.bits() / 8),
            Shape::Pointer => super::memory::POINTER_BYTES,
            Shape::Vector(lanes) => u64::from(lanes.bytes()),
            Shape::Aggregate(index) => self.input.aggregates[index as usize].size,
        }
    }

    fn class(&self, shape: Shape) -> Class {
        match shape {
            Shape::Void | Shape::Never => Class::Nothing,
            Shape::Scalar(scalar) => Class::Scalar((scalar.bits() / 8) as u8),
            Shape::Pointer => Class::Pointer,
            Shape::Aggregate(_) | Shape::Vector(_) => Class::Aggregate(self.size(shape)),
        }
    }

    /// The offset and shape of a part of an aggregate, `AggregateLayout::parts`.
    fn part(&self, shape: Shape, index: u32) -> (u64, Shape) {
        let Shape::Aggregate(aggregate) = shape else { panic!("only an aggregate has parts, not {shape:?}") };
        self.input.aggregate_parts(&self.input.aggregates[aggregate as usize])[index as usize]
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
        self.body.locals[local as usize].addressed || matches!(self.input.locals[local as usize], Shape::Aggregate(_))
    }

    // ------------------------------------------------------------------------------------------------- the function

    fn function(&mut self) {
        let parameters = self.input.parameters.clone();
        self.bytecode.parameters = parameters.iter().map(|&shape| self.class(shape)).collect();
        self.bytecode.result = self.class(self.input.result);
        self.bytecode.registers = self.next;
        let mut addressed = false;
        // The storage a pointer to a parameter names is the function's own, so it ends with the call.
        for (local, &shape) in (0..).zip(&parameters) {
            if self.body.locals[local as usize].addressed {
                addressed = true;
                let mark = self.next;
                let storage = self.temporary_register();
                self.allocate(storage, self.size(shape));
                let register = local_register(local);
                match shape {
                    Shape::Aggregate(_) => self.copy(storage, register, shape),
                    _ => self.store(shape, register, Address { pointer: storage, offset: 0 }),
                }
                self.emit_plain(Opcode::Move, register, storage, 0);
                self.next = mark;
            }
        }
        let locals = &self.body.locals[..parameters.len()];
        let pure = !addressed
            && !matches!(self.bytecode.result, Class::Nothing)
            && !locals.iter().any(|local| type_reaches(self.db, local.local_type, is_writing));
        self.bytecode.memoizable = pure && !self.result_holds_pointer();
        if let Some(block) = self.body.blocks.len().checked_sub(1) {
            self.block(self.body.blocks[block], Destination::Nothing);
        }
        match self.input.result {
            Shape::Void => {
                self.emit_plain(Opcode::Return, 0, 0, 0);
            }
            _ => self.trap(TrapKind::Unreachable),
        }
    }

    fn result_holds_pointer(&self) -> bool {
        let holds = |shape: Shape, known: &[bool]| match shape {
            Shape::Void | Shape::Never | Shape::Scalar(_) | Shape::Vector(_) => false,
            Shape::Pointer => true,
            Shape::Aggregate(index) => known[index as usize],
        };
        // An aggregate's parts come before it.
        let mut known: Vec<bool> = Vec::with_capacity(self.input.aggregates.len());
        for layout in &self.input.aggregates {
            let parts = self.input.aggregate_parts(layout);
            known.push(parts.iter().any(|&(_, part)| holds(part, &known)));
        }
        holds(self.input.result, &known)
    }

    // ---------------------------------------------------------------------------------------------------- statements

    /// Compiles a block; the storage it made ends with it.
    fn block(&mut self, block: Block, destination: Destination) {
        let owned = self.owned;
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
        self.release(owned);
    }

    fn statement(&mut self, statement: Statement) {
        let owned = self.owned;
        match statement {
            Statement::Let { local, value } => return self.bind(local, |compiler, to| compiler.evaluate(value, to)),
            Statement::Expression(expression) => self.evaluate(expression, Destination::Nothing),
            Statement::Assign { place, value } => self.assign(place, value),
            Statement::Return(value) => return self.function_return(value),
            Statement::Break { target, value } => {
                let open = self.open_target(target);
                let (destination, start) = (open.destination, open.owned);
                if let Some(value) = value {
                    self.evaluate_whole(value, destination);
                }
                self.leave(start);
                let exit = self.emit_plain(Opcode::Jump, 0, 0, 0);
                self.open_target(target).exits.push(exit);
            }
            Statement::Continue { target } => {
                let start = self.open_target(target).owned;
                self.leave(start);
                self.back_edge(target);
            }
            Statement::Defer { .. } => panic!("a body that awaits a phase has no bytecode"),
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
    /// storage outlives the statement.
    fn bind(&mut self, local: u32, write: impl FnOnce(&mut Self, Destination)) {
        let shape = self.input.locals[local as usize];
        let register = local_register(local);
        if self.has_storage(local) {
            self.allocate(register, self.size(shape));
            let owned = self.owned;
            write(self, Destination::Memory(Address { pointer: register, offset: 0 }));
            self.release(owned);
        } else {
            let owned = self.owned;
            write(self, Destination::Register(register));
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
            (Location::Register(register), _) => self.evaluate(value, Destination::Register(register)),
            (Location::Memory(address), Shape::Aggregate(_)) => {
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
        }
        self.held.pop();
    }

    fn function_return(&mut self, value: Option<u32>) {
        let owned = self.owned;
        if let Some(value) = value {
            if self.tail_call(value) {
                return;
            }
            let destination = match self.input.result {
                Shape::Void | Shape::Never => Destination::Nothing,
                Shape::Scalar(_) | Shape::Pointer => Destination::Register(RESULT),
                Shape::Aggregate(_) | Shape::Vector(_) => Destination::Memory(Address { pointer: RESULT, offset: 0 }),
            };
            self.evaluate_whole(value, destination);
        }
        // The frame's storage ends with it, so nothing is released here.
        self.emit_plain(Opcode::Return, 0, 0, 0);
        self.owned = owned;
    }

    /// Compiles a call of the function itself that is a `return`'s operand as one in this frame's place, R-390, unless
    /// an argument holds a pointer to what the frame ends.
    fn tail_call(&mut self, value: u32) -> bool {
        let Expression::Call { callee, arguments } = self.body.expressions[value as usize] else { return false };
        let arguments = self.body.list(arguments);
        if self.bytecode.callees[callee as usize] != self.declaration
            || self.input.conversions[value as usize] != Conversion::Same
            || arguments.iter().any(|&argument| self.contents[argument as usize].addresses)
        {
            return false;
        }
        let owned = self.owned;
        let outer = self.site_enter(value);
        let window = self.arguments(arguments);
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
            (Destination::Memory(address), Shape::Aggregate(_)) if apart => {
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
        let size = self.constant(u128::from(self.size(shape)));
        self.emit_plain(Opcode::Copy, to, from, size);
    }

    /// Reads what is at a location into a destination.
    fn load(&mut self, shape: Shape, location: Location, destination: Destination) {
        match (location, shape) {
            (Location::Nothing, _) | (_, Shape::Void | Shape::Never) => {}
            (Location::Register(register), _) => self.deliver(shape, register, destination),
            (Location::Memory(address), Shape::Aggregate(_)) => {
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
                Location::Memory(Address { pointer: local_register(local), offset: 0 })
            }
            Place::Local(_) if matches!(shape, Shape::Void | Shape::Never) => Location::Nothing,
            Place::Local(local) => Location::Register(local_register(local)),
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
            Place::Constant(integer) => {
                let register = self.temporary_register();
                let bytes = self.body.integers[integer as usize].to_le_bytes();
                self.bytes(register, &bytes[..self.size(shape) as usize]);
                Location::Memory(Address { pointer: register, offset: 0 })
            }
            Place::Lane { .. } | Place::Swizzle { .. } => panic!("a body that awaits a phase has no bytecode"),
            Place::Value(value) => match self.converted(value) {
                Shape::Void | Shape::Never => {
                    self.evaluate(value, Destination::Nothing);
                    Location::Nothing
                }
                Shape::Scalar(_) | Shape::Pointer => Location::Register(self.operand(value, guarded)),
                shape @ (Shape::Aggregate(_) | Shape::Vector(_)) => {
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
                    let kept = guarded && written(place_root(self.body, place));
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
            Place::Local(local) if !self.has_storage(local) => Location::Register(local_register(local)),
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
            Expression::Integer(index) => self.constant_write(self.body.integers[index as usize], shape, destination),
            // A float's bits move as an integer's do, and only arithmetic over them is P3's.
            Expression::Float(index) => self.constant_write(self.body.integers[index as usize], shape, destination),
            Expression::Boolean(value) => self.constant_write(u128::from(value), shape, destination),
            Expression::Text { start, end } => self.text(start, end, shape, destination),
            Expression::Read(place) => {
                let location = self.place(place, false);
                self.load(shape, location, destination);
            }
            Expression::Address(place) => self.address(place, destination),
            // A type without bytes has parts without bytes, whose values still run.
            Expression::Struct { fields } if !matches!(shape, Shape::Aggregate(_)) => {
                self.body.list(fields).as_chunks().0.iter().for_each(|&[_, value]| self.drop_value(value));
            }
            Expression::Variant { payload, .. } if !matches!(shape, Shape::Aggregate(_)) => {
                payload.into_iter().for_each(|payload| self.drop_value(payload));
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
                let (_, tag_shape) = self.part(shape, 0);
                let tag = self.temporary_register();
                self.constant_write(u128::from(index), tag_shape, Destination::Register(tag));
                self.store(tag_shape, tag, address);
                if let Some(payload) = payload {
                    let (offset, _) = self.part(shape, index + 1);
                    self.write_part(payload, Address { offset: address.offset + offset, ..address });
                }
                self.building -= 1;
            }
            Expression::Function(callee) => {
                let register = self.register_for(destination);
                self.emit_plain(Opcode::Function, register, 0, callee);
                self.deliver(shape, register, destination);
            }
            Expression::Call { callee, arguments } => {
                let window = self.call(expression, callee, arguments, destination);
                if matches!(shape, Shape::Scalar(_) | Shape::Pointer) {
                    self.deliver(shape, window, destination);
                }
            }
            Expression::CallValue { callee, arguments } => {
                let arguments = self.body.list(arguments);
                let guarded = arguments.iter().any(|&argument| self.contents[argument as usize].statements);
                let callee = self.operand(callee, guarded);
                let window = self.window(expression, arguments, destination);
                self.emit_plain(Opcode::CallValue, window, callee, 0);
                if matches!(shape, Shape::Scalar(_) | Shape::Pointer) {
                    self.deliver(shape, window, destination);
                }
            }
            Expression::Intrinsic { .. } => self.intrinsic(expression, shape, destination),
            Expression::Element { pointer, index } => {
                let register = self.register_for(destination);
                let guarded = self.contents[index as usize].statements;
                let element = self.body.types[pointer as usize].pointee(self.db);
                let stride = element.map_or(0, |(element, _)| type_layout(self.db, element).size);
                let from = self.operand(pointer, guarded);
                let count = self.operand(index, false);
                let bytes = self.temporary_register();
                let stride = self.constant(u128::from(stride));
                self.emit_plain(Opcode::Scale, bytes, count, stride);
                self.emit_plain(Opcode::Step, register, from, bytes);
                self.deliver(shape, register, destination);
            }
            Expression::Switch { scrutinee, arms } => self.switch(scrutinee, arms, destination),
            Expression::Loop { block, target } => self.repeat(block, target, destination),
            Expression::Block { block, target: None } => self.block(self.body.blocks[block as usize], destination),
            Expression::Block { block, target: Some(target) } => {
                self.open_push(target, destination, None);
                self.block(self.body.blocks[block as usize], destination);
                self.open_pop(target);
            }
            Expression::Bit { .. }
            | Expression::BitSet { .. }
            | Expression::Elements { .. }
            | Expression::Dangling
            | Expression::Lanes { .. }
            | Expression::LaneIndex { .. }
            | Expression::Product { .. }
            | Expression::Zero
            | Expression::Fill { .. }
            | Expression::Trap { .. } => panic!("a body that awaits a phase has no bytecode"),
        }
    }

    /// Runs an expression whose value has no bytes to put anywhere.
    fn drop_value(&mut self, value: u32) {
        let mark = self.next;
        self.evaluate(value, Destination::Nothing);
        self.next = mark;
    }

    /// Writes a field or payload.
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
        let body = self.body;
        let bytes: Vec<u8> = body.text[start as usize..end as usize].iter().copied().chain([0]).collect();
        if shape == Shape::Pointer {
            let register = self.register_for(destination);
            self.bytes(register, &bytes);
            return self.deliver(shape, register, destination);
        }
        let address = self.storage_for(shape, destination);
        let ((start_offset, start_shape), (count_offset, count_shape)) = (self.part(shape, 0), self.part(shape, 1));
        let register = self.temporary_register();
        self.bytes(register, &bytes);
        self.store(start_shape, register, Address { offset: address.offset + start_offset, ..address });
        let count = Destination::Memory(Address { offset: address.offset + count_offset, ..address });
        self.constant_write(u128::from(end - start), count_shape, count);
    }

    fn address(&mut self, place: u32, destination: Destination) {
        let shape = self.input.places[place as usize];
        let address = match self.place(place, false) {
            Location::Memory(address) => address,
            // A value no storage names is given some for as long as the statement runs.
            location => {
                let storage = self.temporary_register();
                self.allocate(storage, self.size(shape));
                let address = Address { pointer: storage, offset: 0 };
                if let Location::Register(register) = location {
                    self.store(shape, register, address);
                }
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
        let register = self.register_for(destination);
        let site = self.site;
        let mut chain = Vec::new();
        let mut first = expression;
        while let Some((intrinsic, arguments)) = row(first) {
            chain.push((intrinsic, arguments.get(1).copied(), self.site));
            first = arguments[0];
            if row(first).is_none() || self.input.conversions[first as usize] != Conversion::Same {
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

    // -------------------------------------------------------------------------------------------------------- calls

    fn call(&mut self, expression: u32, callee: u32, arguments: [u32; 2], destination: Destination) -> u32 {
        let window = self.window(expression, self.body.list(arguments), destination);
        self.emit_plain(Opcode::Call, window, 0, callee);
        window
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
        if let Shape::Aggregate(_) = shape {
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
            if let Shape::Aggregate(_) = shape {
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
        let (owned, start) = (self.owned, self.position());
        self.open[target as usize] = Some(Open { destination, owned, start, remaining, exits: Vec::new() });
    }

    fn open_pop(&mut self, target: u32) {
        if let Some(open) = self.open[target as usize].take() {
            self.land(open.exits);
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
        let mut exits = Vec::with_capacity(arms.len());
        let mut unmatched: Vec<u32> = Vec::new();
        for run in arms.split_inclusive(is_guarded) {
            self.land(std::mem::take(&mut unmatched));
            let entries: Vec<Vec<u32>> = run.iter().map(|arm| self.arm_test(arm, scrutinee)).collect();
            unmatched.push(self.emit_plain(Opcode::Jump, 0, 0, 0));
            for (arm, entry) in run.iter().zip(entries) {
                self.land(entry);
                self.arm(arm, scrutinee, destination, &mut unmatched);
                exits.push(self.emit_plain(Opcode::Jump, 0, 0, 0));
            }
        }
        self.land(unmatched);
        self.trap(TrapKind::Tag);
        self.land(exits);
    }

    /// The jumps to an arm, one per pattern.
    fn arm_test(&mut self, arm: &Arm, scrutinee: Scrutinee) -> Vec<u32> {
        let patterns = &self.body.patterns[arm.patterns[0] as usize..arm.patterns[1] as usize];
        patterns.iter().map(|&pattern| self.pattern_jump(pattern, scrutinee)).collect()
    }

    /// The jump taken when a pattern matches.
    fn pattern_jump(&mut self, pattern: Pattern, scrutinee: Scrutinee) -> u32 {
        self.pattern_flat(pattern);
        let Some(bits) = self.body.pattern_value(pattern) else { return self.emit_plain(Opcode::Jump, 0, 0, 0) };
        // Without one the scrutinee has no value, and its evaluation ended in a trap.
        let Some(selector) = scrutinee.selector else { return self.emit_plain(Opcode::Jump, 0, 0, 0) };
        let bits = self.constant(bits);
        self.emit_plain(Opcode::JumpIfEqual, 0, selector, bits)
    }

    /// An arm whose pattern matched: its binding, its guard, whose failure adds a jump to `unmatched`, and its block.
    fn arm(&mut self, arm: &Arm, scrutinee: Scrutinee, destination: Destination, unmatched: &mut Vec<u32>) {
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
    fn guard(&mut self, guard: Guard, owned: u32, unmatched: &mut Vec<u32>) {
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
    fn guard_fail(&mut self, holds: u32, owned: u32, unmatched: &mut Vec<u32>) {
        self.leave(owned);
        unmatched.push(self.emit_plain(Opcode::Jump, 0, 0, 0));
        self.land(vec![holds]);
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
                Some(tag)
            }
            (Location::Register(register), _) => Some(register),
            _ => None,
        };
        Scrutinee { location, shape, selector }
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
            (Expression::Read(place), Shape::Aggregate(_)) if same && !guarded => self.place(place, false),
            (_, Shape::Scalar(_) | Shape::Pointer) => Location::Register(self.operand(expression, guarded)),
            (_, Shape::Aggregate(_) | Shape::Vector(_)) => {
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

    /// Gives a pattern's local its value: the payload of the variant it names, or the whole scrutinee.
    fn pattern_bind(&mut self, pattern: Pattern, scrutinee: Scrutinee) {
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
    /// The register that tells the patterns apart, a union's tag or the value itself; `None` for a value without bytes.
    selector: Option<u32>,
}

/// How many expressions deep a body is compiled, each some frames of a stack that is 8 MB on a one-thread run. Source
/// nests far less, `NESTING_MAX`; only a chain folded into calls, or to the right, is as deep as it is long.
const DEPTH_MAX: u32 = 1024;

/// How many of the last constants a new one is looked for among, so the pool of a long body is built in linear time.
const CONSTANTS_SEARCHED: usize = 16;

/// Whether a type lets what it points to be written.
fn is_writing(key: &TypeKey) -> bool {
    matches!(key, TypeKey::Pointer { mutable: true, .. })
}
