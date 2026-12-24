//! Checked bodies built without the checker, for the interpreter's tests, its bench and the `interpret_body` fuzz
//! target: `Rows` writes the rows a test names, and `program_random` a seeded program of integers, conversions,
//! structs, a union, `switch` without guards, loops, labelled blocks, pointers to locals and calls, beside a model of
//! its own that says what each function returns, with which trap or at which step it stops, R-080.
//! The model computes in Rust's own integer types and shares nothing with the interpreter.

use std::path::Path;
use std::sync::Arc;

use frontend::check::{
    Arm, Block, CheckedBody, Db, Expression, Local, Pattern, Place, SITE_NONE, Statement, Target, Type,
    function_input_of,
};
use frontend::database::{Database, Declaration, Instance, SourceText};
use frontend::interpret::{
    Budget, Bytecode, Cause, Code, Functions, Limits, TrapKind, Value, arguments_join, bytecode_build, evaluate,
};
use frontend::lang::{Intrinsic, Operation, Scalar};
use frontend::loader::Layout;
use harness::sim::Random;

// ------------------------------------------------------------------------------------------------------------- rows

/// A checked body written row by row, each expression's operands before it.
pub struct Rows<'database> {
    database: &'database Database,
    pub body: CheckedBody,
    /// The type of a row without a value.
    pub void: Type,
}

impl<'database> Rows<'database> {
    /// A body whose first locals are parameters of these types.
    pub fn new(database: &'database Database, parameters: &[Type]) -> Self {
        let void = Type::named(database, database.language_items().void.expect("the prelude marks `void`"));
        let mut rows = Self { database, body: CheckedBody::default(), void };
        for &parameter in parameters {
            rows.local(parameter, false);
        }
        rows
    }

    pub fn local(&mut self, local_type: Type, mutable: bool) -> u32 {
        self.body.locals.push(Local { local_type, mutable, addressed: false });
        (self.body.locals.len() - 1) as u32
    }

    /// Adds an expression that checks nothing.
    pub fn push(&mut self, expression: Expression, written: Type) -> u32 {
        self.body.expressions.push(expression);
        self.body.types.push(written);
        self.body.converted.push(written);
        self.body.sites.push(SITE_NONE);
        (self.body.expressions.len() - 1) as u32
    }

    /// Adds an expression whose site is its own index, so a test tells one from another.
    pub fn push_checked(&mut self, expression: Expression, written: Type) -> u32 {
        let index = self.push(expression, written);
        self.body.sites[index as usize] = index;
        index
    }

    /// Has the place the expression stands in want another type.
    pub fn convert(&mut self, expression: u32, wanted: Type) -> u32 {
        self.body.converted[expression as usize] = wanted;
        expression
    }

    pub fn integer(&mut self, scalar: Scalar, bits: u128) -> u32 {
        self.body.integers.push(bits);
        let index = (self.body.integers.len() - 1) as u32;
        self.push(Expression::Integer(index), Type::scalar(scalar))
    }

    pub fn boolean(&mut self, value: bool) -> u32 {
        self.push(Expression::Boolean(value), Type::scalar(Scalar::B8))
    }

    pub fn place(&mut self, place: Place, written: Type) -> u32 {
        self.body.places.push(place);
        self.body.place_types.push(written);
        (self.body.places.len() - 1) as u32
    }

    pub fn place_local(&mut self, local: u32) -> u32 {
        self.place(Place::Local(local), self.body.locals[local as usize].local_type)
    }

    pub fn read(&mut self, place: u32) -> u32 {
        self.push(Expression::Read(place), self.body.place_types[place as usize])
    }

    pub fn read_local(&mut self, local: u32) -> u32 {
        let place = self.place_local(local);
        self.read(place)
    }

    /// `&mut local`.
    pub fn address_local(&mut self, db: Db<'_>, local: u32) -> u32 {
        self.body.locals[local as usize].addressed = true;
        let place = self.place_local(local);
        let pointer = self.body.locals[local as usize].local_type.pointer_to(db, true);
        self.push(Expression::Address(place), pointer)
    }

    fn list(&mut self, items: &[u32]) -> [u32; 2] {
        let start = self.body.arguments.len() as u32;
        self.body.arguments.extend(items);
        [start, self.body.arguments.len() as u32]
    }

    /// `operand` and, but for a conversion, its second one.
    pub fn intrinsic(&mut self, intrinsic: Intrinsic, operands: &[u32]) -> u32 {
        let arguments = self.list(operands);
        self.push_checked(Expression::Intrinsic { intrinsic, arguments }, Type::scalar(intrinsic.signature().1))
    }

    /// Two operands of one scalar.
    pub fn operate(&mut self, operation: Operation, scalar: Scalar, left: u32, right: u32) -> u32 {
        self.intrinsic(Intrinsic { operation, operand: scalar, target: scalar }, &[left, right])
    }

    pub fn call(&mut self, callee: Declaration, arguments: &[u32], result: Type) -> u32 {
        let (callee, arguments) = (self.callee(callee), self.list(arguments));
        self.push_checked(Expression::Call { callee, arguments }, result)
    }

    pub fn call_value(&mut self, callee: u32, arguments: &[u32], result: Type) -> u32 {
        let arguments = self.list(arguments);
        self.push_checked(Expression::CallValue { callee, arguments }, result)
    }

    pub fn callee(&mut self, callee: Declaration) -> u32 {
        let callee = Instance::of(self.database, callee);
        match self.body.callees.iter().position(|&known| known == callee) {
            Some(index) => index as u32,
            None => {
                self.body.callees.push(callee);
                (self.body.callees.len() - 1) as u32
            }
        }
    }

    /// A struct from its fields' indices and values, in written order.
    pub fn structure(&mut self, fields: &[(u32, u32)], written: Type) -> u32 {
        let pairs: Vec<u32> = fields.iter().flat_map(|&(index, value)| [index, value]).collect();
        let fields = self.list(&pairs);
        self.push(Expression::Struct { fields }, written)
    }

    pub fn text(&mut self, text: &[u8], written: Type) -> u32 {
        let start = self.body.text.len() as u32;
        self.body.text.extend_from_slice(text);
        self.push(Expression::Text { start, end: self.body.text.len() as u32 }, written)
    }

    pub fn target(&mut self, target: Target) -> u32 {
        self.body.targets.push(target);
        (self.body.targets.len() - 1) as u32
    }

    pub fn block(&mut self, statements: &[Statement], value: Option<u32>) -> u32 {
        let start = self.body.statements.len() as u32;
        self.body.statements.extend(statements);
        self.body.blocks.push(Block { statements: [start, self.body.statements.len() as u32], value });
        (self.body.blocks.len() - 1) as u32
    }

    /// A `switch` over arms, each its patterns, the local they give the value or a variant's payload, and its block.
    pub fn switch(&mut self, scrutinee: u32, arms: &[(&[Pattern], Option<u32>, u32)], written: Type) -> u32 {
        let first = self.body.arms.len() as u32;
        for &(patterns, binding, block) in arms {
            let matched = self.body.types[scrutinee as usize];
            let mut rows = Vec::with_capacity(patterns.len());
            for &pattern in patterns {
                rows.push(match (pattern, binding) {
                    (Pattern::Variant { index, .. }, Some(local)) => {
                        let bound = self.body.locals[local as usize].local_type;
                        Pattern::Variant { index, payload: Some(self.pattern(Pattern::Bind(local), bound)) }
                    }
                    (_, Some(local)) => Pattern::Bind(local),
                    (pattern, None) => pattern,
                });
            }
            let start = self.body.patterns.len() as u32;
            for pattern in rows {
                self.pattern(pattern, matched);
            }
            let patterns = [start, self.body.patterns.len() as u32];
            self.body.arms.push(Arm { patterns, guards: [0; 2], block });
        }
        let arms = [first, self.body.arms.len() as u32];
        self.push_checked(Expression::Switch { scrutinee, arms }, written)
    }

    fn pattern(&mut self, pattern: Pattern, matched: Type) -> u32 {
        self.body.patterns.push(pattern);
        self.body.pattern_types.push(matched);
        self.body.patterns.len() as u32 - 1
    }

    /// Ends the body with the function's own block.
    pub fn finish(mut self, statements: &[Statement]) -> CheckedBody {
        self.block(statements, None);
        self.body
    }
}

/// Functions compiled from bodies a test wrote; any other is asked of the program.
pub struct Written<'database> {
    database: &'database Database,
    functions: Vec<(Declaration, Arc<Bytecode>)>,
}

impl<'database> Written<'database> {
    pub fn new(database: &'database Database) -> Self {
        Self { database, functions: Vec::new() }
    }

    /// Gives a declared function this body in place of its own.
    pub fn write(&mut self, declaration: Declaration, body: CheckedBody) {
        let input = function_input_of(self.database, Instance::of(self.database, declaration), Arc::new(body));
        let input = input.expect("the body is a function's");
        self.functions.push((declaration, Arc::new(bytecode_build(self.database, declaration, &input))));
    }

    pub fn bytecode(&self, declaration: Declaration) -> Option<&Bytecode> {
        self.functions.iter().find(|(written, _)| *written == declaration).map(|(_, bytecode)| bytecode.as_ref())
    }
}

impl Functions for Written<'_> {
    fn code(&self, declaration: Declaration) -> Code {
        match self.functions.iter().find(|(written, _)| *written == declaration) {
            Some((_, bytecode)) => Code::Bytecode(Arc::clone(bytecode)),
            None => self.database.function_bytecode(declaration),
        }
    }
}

/// The one declaration of the prelude a program of rows needs.
const PRELUDE: &[u8] = b"scope core;\n\n@lang(.void)\npub const void := struct {};\n";

/// A program of one file and a prelude that declares `void` alone.
pub fn database_of(source: &str) -> Database {
    database_with(source, &[("core.nl", PRELUDE)])
}

/// A program of one file beside these files of `std`, each its name and its text.
pub fn database_with(source: &str, std: &[(&str, &[u8])]) -> Database {
    let mut database = Database::new(Layout { std: "/std".into(), project: "/project".into() }, 1);
    let mut paths = vec!["/project/main.nl".into()];
    let mut texts = vec![SourceText::read(source.as_bytes().to_vec())];
    for (name, text) in std {
        paths.push(Path::new("/std").join(name));
        texts.push(SourceText::read(text.to_vec()));
    }
    database.apply_edit(&paths, texts);
    database
}

/// The type the program's own file declares as `name`.
pub fn named(database: &Database, name: &str) -> Type {
    Type::named(database, declared(database, name))
}

/// The function the program's own file declares as `name`.
pub fn declared(database: &Database, name: &str) -> Declaration {
    let summary = database.file_summary(database.files()[0]);
    let found = summary.declarations.iter().find(|&&found| database.declaration_key(found).name == name);
    *found.expect("the name is declared")
}

// ------------------------------------------------------------------------------------------------ generated programs

const FUNCTIONS_MAX: u64 = 4;
const PARAMETERS_MAX: u64 = 3;
/// The expressions and statements one function is given to spend.
const NODES_MAX: u32 = 70;
const DEPTH_MAX: u32 = 5;
const ITERATIONS_MAX: u64 = 5;

pub const TYPES: &str = "scope main;\n\nconst Pair := struct { first: u8; second: u32; };\n\n\
                     const Shape := union { empty; byte: u8; pair: Pair; };\n\n";

/// What a generated value is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Scalar(Scalar),
    Pair,
    Shape,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Scalar(scalar) => scalar.name(),
            Self::Pair => "Pair",
            Self::Shape => "Shape",
        }
    }
}

/// `Pair`'s fields.
const FIELDS: [Scalar; 2] = [Scalar::U8, Scalar::U32];

/// A value as the model holds it, a scalar's bits zero above its width.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Datum {
    Scalar(Scalar, u128),
    Pair([u128; 2]),
    /// A variant's index and its payload's, a byte in the first.
    Shape(u8, [u128; 2]),
}

impl Datum {
    /// The value's bytes, each `None` where the layout has padding or a payload the variant lacks.
    pub fn bytes(self) -> Vec<Option<u8>> {
        let pair = |[first, second]: [u128; 2]| {
            let mut bytes = vec![Some(first as u8), None, None, None];
            bytes.extend((second as u32).to_le_bytes().map(Some));
            bytes
        };
        match self {
            Self::Scalar(scalar, bits) => {
                bits.to_le_bytes()[..scalar.bits() as usize / 8].iter().map(|&byte| Some(byte)).collect()
            }
            Self::Pair(fields) => pair(fields),
            Self::Shape(tag, payload) => {
                let mut bytes = vec![Some(tag), None, None, None];
                match tag {
                    0 => bytes.extend([None; 8]),
                    1 => bytes.extend([Some(payload[0] as u8), None, None, None, None, None, None, None]),
                    _ => bytes.extend(pair(payload)),
                }
                bytes
            }
        }
    }

    fn bits(self) -> u128 {
        match self {
            Self::Scalar(_, bits) => bits,
            _ => panic!("the generator asks a scalar of {self:?}"),
        }
    }
}

/// An expression of the model, its operands evaluated in the order they are written.
#[derive(Debug)]
enum Node {
    Literal(Scalar, u128),
    Local(u32),
    /// The local read through a pointer to it.
    Through(u32),
    /// A field of a local, or of a value no storage names.
    LocalField(u32, usize),
    ValueField(Box<Node>, usize),
    Operate(Operation, Scalar, Box<Node>, Box<Node>),
    Convert(Scalar, Scalar, Box<Node>),
    /// A widening the place asks for rather than a conversion written out.
    Widen(Scalar, Scalar, Box<Node>),
    /// The fields' values, the second one written first when `swapped`.
    Pair(Box<[Node; 2]>, bool),
    Shape(u8, Option<Box<Node>>),
    /// A `switch` over a `b8`.
    If(Box<Node>, Box<Body>, Box<Body>, Kind),
    /// A `switch` over a `Shape`: an arm for the empty variant, then one for each payload, bound to a local.
    Match(Box<Node>, Box<[Body; 3]>, [u32; 2], Kind),
    Block(Box<Body>, Kind),
    /// A labelled block, which its statements may leave with a value.
    Labelled(u32, Box<Body>, Kind),
    Call(usize, Vec<Node>),
}

#[derive(Debug)]
struct Body {
    steps: Vec<Step>,
    value: Node,
}

/// A statement of the model.
#[derive(Debug)]
enum Step {
    Let(u32, Node),
    Assign(u32, Node),
    AssignField(u32, usize, Node),
    AssignThrough(u32, Node),
    Compound(u32, Operation, Scalar, Node),
    Drop(Node),
    When(Node, Vec<Step>),
    /// Counts a local down from its value to zero, a step before each round.
    Loop {
        target: u32,
        counter: u32,
        rounds: u64,
        limit: Option<u64>,
        steps: Vec<Step>,
    },
    Leave(u32, Option<Node>),
    Again(u32),
    Return(Node),
}

struct Function {
    parameters: Vec<Kind>,
    result: Kind,
    /// Each local's kind and whether it is written, the parameters first.
    locals: Vec<(Kind, bool)>,
    targets: u32,
    steps: Vec<Step>,
}

/// A generated program: its functions, each calling only those before it.
pub struct Program {
    pub database: Database,
    pub declarations: Vec<Declaration>,
    functions: Vec<Function>,
}

/// How a call of the model ends.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ending {
    Returned(Datum),
    Trapped(TrapKind),
    /// At the call or back edge past the last step allowed.
    Exceeded,
}

/// The program `random` draws.
pub fn program_random(random: &mut Random) -> Program {
    let count = random.below(FUNCTIONS_MAX) + 1;
    let mut functions: Vec<Function> = Vec::new();
    for _ in 0..count {
        let function = Generator::new(random, &functions).function();
        functions.push(function);
    }
    let mut source = TYPES.to_owned();
    for (index, function) in functions.iter().enumerate() {
        let parameters: Vec<String> =
            function.parameters.iter().enumerate().map(|(at, kind)| format!("p{at}: {}", kind.name())).collect();
        // The body is the rows'; what stands here is never checked.
        source.push_str(&format!(
            "const f{index} := fn({}) -> {} {{\n    return 0;\n}};\n\n",
            parameters.join(", "),
            function.result.name()
        ));
    }
    let database = database_of(&source);
    let declarations = (0..functions.len()).map(|index| declared(&database, &format!("f{index}"))).collect();
    Program { database, declarations, functions }
}

impl Program {
    /// Every function compiled from its rows.
    pub fn compiled(&self) -> Written<'_> {
        let mut written = Written::new(&self.database);
        let named = |name| named(&self.database, name);
        let types = [named("Pair"), named("Shape")];
        for (function, &declaration) in self.functions.iter().zip(&self.declarations) {
            let body = Writer { program: self, types, rows: Rows::new(&self.database, &[]) }.function(function);
            written.write(declaration, body);
        }
        written
    }

    /// Arguments for a function, edge values among them.
    pub fn arguments_random(&self, random: &mut Random, function: usize) -> Vec<Datum> {
        self.functions[function].parameters.iter().map(|&kind| datum_random(random, kind)).collect()
    }

    /// What the function returns for `arguments` by the model, and the steps it takes, at most `steps_max`.
    pub fn model(&self, function: usize, arguments: &[Datum], steps_max: u64) -> (Ending, u64) {
        let mut model = Model { program: self, steps: 0, steps_max };
        let ending = match model.call(function, arguments.to_vec()) {
            Ok(value) => Ending::Returned(value),
            Err(Stop::Trap(kind)) => Ending::Trapped(kind),
            Err(_) => Ending::Exceeded,
        };
        (ending, model.steps)
    }
}

const STEPS_MAX: u64 = 20_000;
const CALLS_MAX: u64 = 3;

/// Runs a program `random` draws through the interpreter and the model: every call must end alike, with the same
/// value, trap or budget and after the same steps, with room for all of them and with a smaller budget, R-080.
pub fn program_check(random: &mut Random) -> Result<(), String> {
    let program = program_random(random);
    let written = program.compiled();
    for (index, &declaration) in program.declarations.iter().enumerate() {
        let bytecode = written.bytecode(declaration).expect("every function is written");
        for _ in 0..random.below(CALLS_MAX) + 1 {
            let arguments = program.arguments_random(random, index);
            let joined = arguments_value(bytecode, &arguments);
            let (_, full) = program.model(index, &arguments, STEPS_MAX);
            for steps in [STEPS_MAX, random.below(full + 1)] {
                let (expected, expected_steps) = program.model(index, &arguments, steps);
                let limits = Limits { steps, ..Limits::BUILD };
                let found = evaluate(&program.database, &written, declaration, &joined, limits);
                let equal = match (&found.outcome, expected) {
                    (Ok(value), Ending::Returned(datum)) => value_is(value, datum),
                    (Err(failure), Ending::Trapped(kind)) => failure.cause == Cause::Trap(kind),
                    (Err(failure), Ending::Exceeded) => failure.cause == Cause::Exceeded(Budget::Steps),
                    _ => false,
                };
                if !equal || found.steps != expected_steps {
                    return Err(format!(
                        "f{index}{arguments:?} within {steps} steps: the model gives {expected:?} after \
                         {expected_steps}, the interpreter {found:?}\n{}",
                        bytecode.describe().join("\n")
                    ));
                }
            }
        }
    }
    Ok(())
}

/// The arguments as one value, padding and what a variant lacks unwritten.
fn arguments_value(bytecode: &Bytecode, arguments: &[Datum]) -> Value {
    let bytes: Vec<Vec<Option<u8>>> = arguments.iter().map(|argument| argument.bytes()).collect();
    arguments_join(bytecode, &bytes).expect("the arguments are the parameters'")
}

/// Whether a value is the datum, byte for byte and unwritten where the datum has no byte.
fn value_is(value: &Value, datum: Datum) -> bool {
    let object = &value.objects()[0];
    let expected = datum.bytes();
    value.objects().len() == 1
        && object.bytes.len() == expected.len()
        && expected
            .iter()
            .enumerate()
            .all(|(at, &byte)| object.is_written(at, at + 1).then_some(object.bytes[at]) == byte)
}

/// A scalar's bits: often one of its edges, else any.
fn bits_random(random: &mut Random, scalar: Scalar) -> u128 {
    if scalar == Scalar::B8 {
        return u128::from(random.below(2));
    }
    let mask = u128::MAX >> (128 - scalar.bits());
    let middle = 1u128 << (scalar.bits() - 1);
    match random.below(8) {
        0 => 0,
        1 => mask,
        2 => middle,
        3 => middle - 1,
        4 => (u128::from(random.next_u64()) << 64 | u128::from(random.next_u64())) & mask,
        _ => u128::from(random.below(16)),
    }
}

fn datum_random(random: &mut Random, kind: Kind) -> Datum {
    let pair = |random: &mut Random| FIELDS.map(|scalar| bits_random(random, scalar));
    match kind {
        Kind::Scalar(scalar) => Datum::Scalar(scalar, bits_random(random, scalar)),
        Kind::Pair => Datum::Pair(pair(random)),
        Kind::Shape => match random.below(3) {
            0 => Datum::Shape(0, [0; 2]),
            1 => Datum::Shape(1, [bits_random(random, Scalar::U8), 0]),
            _ => Datum::Shape(2, pair(random)),
        },
    }
}

// ----------------------------------------------------------------------------------------------------- the generator

/// A block being generated that a statement may leave.
#[derive(Clone, Copy)]
enum Around {
    Loop(u32),
    Labelled(u32, Kind),
}

struct Generator<'program> {
    random: &'program mut Random,
    callees: &'program [Function],
    nodes: u32,
    depth: u32,
    locals: Vec<(Kind, bool)>,
    /// The locals in scope.
    visible: Vec<u32>,
    around: Vec<Around>,
    targets: u32,
    result: Kind,
}

const ARITHMETIC: &[Operation] = &[
    Operation::Add,
    Operation::Subtract,
    Operation::Multiply,
    Operation::Divide,
    Operation::Remainder,
    Operation::BitAnd,
    Operation::BitOr,
    Operation::BitXor,
];
const COMPARES: &[Operation] = &[
    Operation::Equal,
    Operation::NotEqual,
    Operation::CompareLess,
    Operation::CompareLessEqual,
    Operation::CompareGreater,
    Operation::CompareGreaterEqual,
];

impl<'program> Generator<'program> {
    fn new(random: &'program mut Random, callees: &'program [Function]) -> Self {
        Self {
            random,
            callees,
            nodes: NODES_MAX,
            depth: 0,
            locals: Vec::new(),
            visible: Vec::new(),
            around: Vec::new(),
            targets: 0,
            result: Kind::Pair,
        }
    }

    fn below(&mut self, bound: usize) -> usize {
        self.random.below(bound as u64) as usize
    }

    fn integer_scalar(&mut self) -> Scalar {
        Scalar::INTEGERS[self.below(Scalar::INTEGERS.len())]
    }

    fn kind(&mut self) -> Kind {
        match self.below(8) {
            0 => Kind::Pair,
            1 => Kind::Shape,
            2 => Kind::Scalar(Scalar::B8),
            _ => Kind::Scalar(self.integer_scalar()),
        }
    }

    fn local(&mut self, kind: Kind, mutable: bool) -> u32 {
        self.locals.push((kind, mutable));
        (self.locals.len() - 1) as u32
    }

    /// A local in scope that `wanted` takes.
    fn pick(&mut self, wanted: impl Fn(Kind, bool) -> bool) -> Option<u32> {
        let found: Vec<u32> = self
            .visible
            .iter()
            .copied()
            .filter(|&local| wanted(self.locals[local as usize].0, self.locals[local as usize].1))
            .collect();
        (!found.is_empty()).then(|| found[self.below(found.len())])
    }

    fn function(mut self) -> Function {
        self.result = self.kind();
        let count = self.below(PARAMETERS_MAX as usize) + 1;
        let parameters: Vec<Kind> = (0..count).map(|_| self.kind()).collect();
        for &kind in &parameters {
            let local = self.local(kind, false);
            self.visible.push(local);
        }
        let mut steps = self.steps();
        steps.push(Step::Return(self.node(self.result)));
        Function { parameters, result: self.result, locals: self.locals, targets: self.targets, steps }
    }

    /// Statements in a scope of their own, whose locals stay in scope for the caller to drop.
    fn steps(&mut self) -> Vec<Step> {
        let count = self.below(5);
        (0..count).filter_map(|_| self.step()).collect()
    }

    /// Runs `inside` in a scope of its own.
    fn scoped<Made>(&mut self, inside: impl FnOnce(&mut Self) -> Made) -> Made {
        let visible = self.visible.len();
        self.depth += 1;
        let made = inside(self);
        self.depth -= 1;
        self.visible.truncate(visible);
        made
    }

    fn body(&mut self, kind: Kind) -> Body {
        self.scoped(|generator| Body { steps: generator.steps(), value: generator.node(kind) })
    }

    fn step(&mut self) -> Option<Step> {
        if self.nodes == 0 || self.depth > DEPTH_MAX {
            return None;
        }
        self.nodes -= 1;
        Some(match self.below(12) {
            0..=2 => {
                let kind = self.kind();
                let value = self.node(kind);
                let mutable = self.below(3) != 0;
                let local = self.local(kind, mutable);
                self.visible.push(local);
                Step::Let(local, value)
            }
            3 | 4 => {
                let local = self.pick(|_, mutable| mutable)?;
                let value = self.node(self.locals[local as usize].0);
                Step::Assign(local, value)
            }
            5 => {
                let local = self.pick(|kind, mutable| mutable && kind == Kind::Pair)?;
                let field = self.below(2);
                Step::AssignField(local, field, self.node(Kind::Scalar(FIELDS[field])))
            }
            6 => {
                let local = self.pick(|_, mutable| mutable)?;
                Step::AssignThrough(local, self.node(self.locals[local as usize].0))
            }
            7 => {
                let is_integer = |kind| matches!(kind, Kind::Scalar(scalar) if scalar != Scalar::B8);
                let local = self.pick(|kind, mutable| mutable && is_integer(kind))?;
                let kind = self.locals[local as usize].0;
                let Kind::Scalar(scalar) = kind else { return None };
                let operation = ARITHMETIC[self.below(ARITHMETIC.len())];
                Step::Compound(local, operation, scalar, self.node(kind))
            }
            8 => {
                let kind = self.kind();
                Step::Drop(self.node(kind))
            }
            9 => {
                let condition = self.node(Kind::Scalar(Scalar::B8));
                let steps = self.scoped(|generator| {
                    let mut steps = generator.steps();
                    steps.extend(generator.leave());
                    steps
                });
                Step::When(condition, steps)
            }
            _ => {
                let rounds = self.random.below(ITERATIONS_MAX);
                let limit = match self.below(4) {
                    0 => Some(self.random.below(ITERATIONS_MAX)),
                    1 => Some(ITERATIONS_MAX),
                    _ => None,
                };
                let target = self.target();
                let counter = self.local(Kind::Scalar(Scalar::U64), true);
                self.around.push(Around::Loop(target));
                let steps = self.scoped(Self::steps);
                self.around.pop();
                Step::Loop { target, counter, rounds, limit, steps }
            }
        })
    }

    fn target(&mut self) -> u32 {
        self.targets += 1;
        self.targets - 1
    }

    /// A statement that leaves a block around it, the last of a branch.
    fn leave(&mut self) -> Option<Step> {
        match self.below(6) {
            0 => Some(Step::Return(self.node(self.result))),
            1..=3 if !self.around.is_empty() => {
                let at = self.below(self.around.len());
                let around = self.around[at];
                Some(match around {
                    Around::Loop(target) if self.below(2) == 0 => Step::Again(target),
                    Around::Loop(target) => Step::Leave(target, None),
                    Around::Labelled(target, kind) => Step::Leave(target, Some(self.node(kind))),
                })
            }
            _ => None,
        }
    }

    /// An expression of `kind`.
    fn node(&mut self, kind: Kind) -> Node {
        if self.nodes == 0 || self.depth > DEPTH_MAX {
            return self.leaf(kind);
        }
        self.nodes -= 1;
        self.depth += 1;
        let made = self.node_inner(kind);
        self.depth -= 1;
        made
    }

    fn node_inner(&mut self, kind: Kind) -> Node {
        match self.below(12) {
            0 => {
                let condition = Box::new(self.node(Kind::Scalar(Scalar::B8)));
                Node::If(condition, Box::new(self.body(kind)), Box::new(self.body(kind)), kind)
            }
            1 => {
                let shape = Box::new(self.node(Kind::Shape));
                let bound = [Kind::Scalar(Scalar::U8), Kind::Pair].map(|kind| self.local(kind, false));
                let empty = self.body(kind);
                let mut arm = |local| {
                    self.scoped(|generator| {
                        generator.visible.push(local);
                        generator.body(kind)
                    })
                };
                let arms = [empty, arm(bound[0]), arm(bound[1])];
                Node::Match(shape, Box::new(arms), bound, kind)
            }
            2 => Node::Block(Box::new(self.body(kind)), kind),
            3 => {
                let target = self.target();
                self.around.push(Around::Labelled(target, kind));
                let body = self.body(kind);
                self.around.pop();
                Node::Labelled(target, Box::new(body), kind)
            }
            4 | 5 => {
                let found: Vec<usize> =
                    (0..self.callees.len()).filter(|&index| self.callees[index].result == kind).collect();
                if found.is_empty() {
                    return self.leaf(kind);
                }
                let callee = found[self.below(found.len())];
                let callees = self.callees;
                Node::Call(callee, callees[callee].parameters.iter().map(|&parameter| self.node(parameter)).collect())
            }
            _ => match kind {
                Kind::Scalar(Scalar::B8) => {
                    let scalar = self.integer_scalar();
                    let operation = COMPARES[self.below(COMPARES.len())];
                    let [left, right] = [self.node(Kind::Scalar(scalar)), self.node(Kind::Scalar(scalar))];
                    Node::Operate(operation, scalar, Box::new(left), Box::new(right))
                }
                Kind::Scalar(scalar) => self.integer_node(scalar),
                Kind::Pair => {
                    let swapped = self.below(2) == 0;
                    let mut fields = [Node::Literal(FIELDS[0], 0), Node::Literal(FIELDS[1], 0)];
                    for field in if swapped { [1, 0] } else { [0, 1] } {
                        fields[field] = self.node(Kind::Scalar(FIELDS[field]));
                    }
                    Node::Pair(Box::new(fields), swapped)
                }
                Kind::Shape => match self.below(3) {
                    0 => Node::Shape(0, None),
                    1 => Node::Shape(1, Some(Box::new(self.node(Kind::Scalar(Scalar::U8))))),
                    _ => Node::Shape(2, Some(Box::new(self.node(Kind::Pair)))),
                },
            },
        }
    }

    fn integer_node(&mut self, scalar: Scalar) -> Node {
        let from = self.integer_scalar();
        match self.below(6) {
            0 if from != scalar => Node::Convert(from, scalar, Box::new(self.node(Kind::Scalar(from)))),
            1 if from.widens_to(scalar) => Node::Widen(from, scalar, Box::new(self.node(Kind::Scalar(from)))),
            2 if FIELDS.contains(&scalar) => {
                let field = usize::from(scalar == FIELDS[1]);
                Node::ValueField(Box::new(self.node(Kind::Pair)), field)
            }
            _ => {
                let operation = ARITHMETIC[self.below(ARITHMETIC.len())];
                let [left, right] = [self.node(Kind::Scalar(scalar)), self.node(Kind::Scalar(scalar))];
                Node::Operate(operation, scalar, Box::new(left), Box::new(right))
            }
        }
    }

    /// An expression without operands that spend anything.
    fn leaf(&mut self, kind: Kind) -> Node {
        if self.below(3) != 0 {
            if let Some(local) = self.pick(|found, _| found == kind) {
                return if self.below(4) == 0 { Node::Through(local) } else { Node::Local(local) };
            }
            if let Kind::Scalar(scalar) = kind
                && let Some(field) = FIELDS.iter().position(|&field| field == scalar)
                && let Some(local) = self.pick(|found, _| found == Kind::Pair)
            {
                return Node::LocalField(local, field);
            }
        }
        let datum = datum_random(self.random, kind);
        let pair = |[first, second]: [u128; 2]| {
            Node::Pair(Box::new([Node::Literal(FIELDS[0], first), Node::Literal(FIELDS[1], second)]), false)
        };
        match datum {
            Datum::Scalar(scalar, bits) => Node::Literal(scalar, bits),
            Datum::Pair(fields) => pair(fields),
            Datum::Shape(0, _) => Node::Shape(0, None),
            Datum::Shape(1, payload) => Node::Shape(1, Some(Box::new(Node::Literal(Scalar::U8, payload[0])))),
            Datum::Shape(tag, payload) => Node::Shape(tag, Some(Box::new(pair(payload)))),
        }
    }
}

// ----------------------------------------------------------------------------------------------------- to rows

struct Writer<'program> {
    program: &'program Program,
    /// `Pair` and `Shape`.
    types: [Type; 2],
    rows: Rows<'program>,
}

impl Writer<'_> {
    fn written(&self, kind: Kind) -> Type {
        match kind {
            Kind::Scalar(scalar) => Type::scalar(scalar),
            Kind::Pair => self.types[0],
            Kind::Shape => self.types[1],
        }
    }

    fn function(mut self, function: &Function) -> CheckedBody {
        for &(kind, mutable) in &function.locals {
            self.rows.local(self.written(kind), mutable);
        }
        for _ in 0..function.targets {
            self.rows.target(Target::Block);
        }
        let statements = self.steps(&function.steps);
        self.rows.finish(&statements)
    }

    fn steps(&mut self, steps: &[Step]) -> Vec<Statement> {
        steps.iter().map(|step| self.step(step)).collect()
    }

    fn body(&mut self, body: &Body) -> u32 {
        let statements = self.steps(&body.steps);
        let value = self.node(&body.value);
        self.rows.block(&statements, Some(value))
    }

    /// A value of no bytes: the type a statement's `switch` and `loop` have.
    fn nothing(&self) -> Type {
        self.rows.void
    }

    fn when(&mut self, condition: u32, then: u32, otherwise: u32, written: Type) -> u32 {
        let arms: [(&[Pattern], _, _); 2] =
            [(&[Pattern::Boolean(true)], None, then), (&[Pattern::Any], None, otherwise)];
        self.rows.switch(condition, &arms, written)
    }

    /// The place a pointer to the local points to.
    fn through(&mut self, local: u32) -> u32 {
        let database = &self.program.database;
        let pointer = self.rows.address_local(database, local);
        let written = self.rows.body.locals[local as usize].local_type;
        self.rows.place(Place::Pointee(pointer), written)
    }

    fn field(&mut self, place: u32, field: usize) -> u32 {
        self.rows.place(Place::Field { place, index: field as u32 }, Type::scalar(FIELDS[field]))
    }

    fn step(&mut self, step: &Step) -> Statement {
        match step {
            Step::Let(local, value) => Statement::Let { local: *local, value: self.node(value) },
            Step::Assign(local, value) => {
                let place = self.rows.place_local(*local);
                Statement::Assign { place, value: self.node(value) }
            }
            Step::AssignField(local, field, value) => {
                let place = self.rows.place_local(*local);
                let place = self.field(place, *field);
                Statement::Assign { place, value: self.node(value) }
            }
            Step::AssignThrough(local, value) => {
                let place = self.through(*local);
                Statement::Assign { place, value: self.node(value) }
            }
            Step::Compound(local, operation, scalar, value) => {
                let place = self.rows.place_local(*local);
                let left = self.rows.read(place);
                let right = self.node(value);
                Statement::Assign { place, value: self.rows.operate(*operation, *scalar, left, right) }
            }
            Step::Drop(value) => Statement::Expression(self.node(value)),
            Step::When(condition, steps) => {
                let condition = self.node(condition);
                let statements = self.steps(steps);
                let (then, otherwise) = (self.rows.block(&statements, None), self.rows.block(&[], None));
                Statement::Expression(self.when(condition, then, otherwise, self.nothing()))
            }
            Step::Loop { target, counter, rounds, limit, steps } => {
                let start = self.rows.integer(Scalar::U64, u128::from(*rounds));
                let limit = limit.map(|limit| self.rows.integer(Scalar::U64, u128::from(limit)));
                self.rows.body.targets[*target as usize] = Target::Loop { limit };
                let (left, zero) = (self.rows.read_local(*counter), self.rows.integer(Scalar::U64, 0));
                let ended = self.rows.operate(Operation::Equal, Scalar::U64, left, zero);
                let leave = self.rows.block(&[Statement::Break { target: *target, value: None }], None);
                let go_on = self.rows.block(&[], None);
                let ended = self.when(ended, leave, go_on, self.nothing());
                let place = self.rows.place_local(*counter);
                let (left, one) = (self.rows.read(place), self.rows.integer(Scalar::U64, 1));
                let value = self.rows.operate(Operation::Subtract, Scalar::U64, left, one);
                let mut statements = vec![Statement::Expression(ended), Statement::Assign { place, value }];
                statements.extend(self.steps(steps));
                let block = self.rows.block(&statements, None);
                let repeated = self.rows.push(Expression::Loop { block, target: *target }, self.nothing());
                let statements = [Statement::Let { local: *counter, value: start }, Statement::Expression(repeated)];
                let block = self.rows.block(&statements, None);
                Statement::Expression(self.rows.push(Expression::Block { block, target: None }, self.nothing()))
            }
            Step::Leave(target, value) => {
                Statement::Break { target: *target, value: value.as_ref().map(|value| self.node(value)) }
            }
            Step::Again(target) => Statement::Continue { target: *target },
            Step::Return(value) => Statement::Return(Some(self.node(value))),
        }
    }

    fn node(&mut self, node: &Node) -> u32 {
        match node {
            Node::Literal(Scalar::B8, bits) => self.rows.boolean(*bits == 1),
            Node::Literal(scalar, bits) => self.rows.integer(*scalar, *bits),
            Node::Local(local) => self.rows.read_local(*local),
            Node::Through(local) => {
                let place = self.through(*local);
                self.rows.read(place)
            }
            Node::LocalField(local, field) => {
                let place = self.rows.place_local(*local);
                let place = self.field(place, *field);
                self.rows.read(place)
            }
            Node::ValueField(value, field) => {
                let value = self.node(value);
                let place = self.rows.place(Place::Value(value), self.types[0]);
                let place = self.field(place, *field);
                self.rows.read(place)
            }
            Node::Operate(operation, scalar, left, right) => {
                let (left, right) = (self.node(left), self.node(right));
                self.rows.operate(*operation, *scalar, left, right)
            }
            Node::Convert(from, to, value) => {
                let value = self.node(value);
                self.rows.intrinsic(Intrinsic { operation: Operation::Convert, operand: *from, target: *to }, &[value])
            }
            Node::Widen(_, to, value) => {
                let value = self.node(value);
                // The conversion belongs to the place the value stands in, here a block's value.
                let held = self.rows.convert(value, Type::scalar(*to));
                let block = self.rows.block(&[], Some(held));
                self.rows.push(Expression::Block { block, target: None }, Type::scalar(*to))
            }
            Node::Pair(fields, swapped) => {
                let mut written = [(0, 0); 2];
                for (slot, field) in (if *swapped { [1, 0] } else { [0, 1] }).into_iter().enumerate() {
                    written[slot] = (field as u32, self.node(&fields[field]));
                }
                self.rows.structure(&written, self.types[0])
            }
            Node::Shape(index, payload) => {
                let payload = payload.as_ref().map(|payload| self.node(payload));
                self.rows.push(Expression::Variant { index: u32::from(*index), payload }, self.types[1])
            }
            Node::If(condition, then, otherwise, kind) => {
                let condition = self.node(condition);
                let (then, otherwise) = (self.body(then), self.body(otherwise));
                self.when(condition, then, otherwise, self.written(*kind))
            }
            Node::Match(shape, arms, bound, kind) => {
                let shape = self.node(shape);
                let blocks = [&arms[0], &arms[1], &arms[2]].map(|arm| self.body(arm));
                let patterns = [0, 1, 2].map(|index| [Pattern::Variant { index, payload: None }]);
                let arms: [(&[Pattern], _, _); 3] = [
                    (&patterns[0], None, blocks[0]),
                    (&patterns[1], Some(bound[0]), blocks[1]),
                    (&patterns[2], Some(bound[1]), blocks[2]),
                ];
                let written = self.written(*kind);
                self.rows.switch(shape, &arms, written)
            }
            Node::Block(body, kind) => {
                let block = self.body(body);
                self.rows.push(Expression::Block { block, target: None }, self.written(*kind))
            }
            Node::Labelled(target, body, kind) => {
                let block = self.body(body);
                self.rows.push(Expression::Block { block, target: Some(*target) }, self.written(*kind))
            }
            Node::Call(callee, arguments) => {
                let arguments: Vec<u32> = arguments.iter().map(|argument| self.node(argument)).collect();
                let result = self.written(self.program.functions[*callee].result);
                self.rows.call(self.program.declarations[*callee], &arguments, result)
            }
        }
    }
}

// --------------------------------------------------------------------------------------------------------- the model

/// Why the model leaves what it runs.
enum Stop {
    Trap(TrapKind),
    Exceeded,
    Leave(u32, Option<Datum>),
    Again(u32),
    Return(Datum),
}

struct Model<'program> {
    program: &'program Program,
    steps: u64,
    steps_max: u64,
}

type Locals = Vec<Option<Datum>>;

impl Model<'_> {
    fn count(&mut self) -> Result<(), Stop> {
        if self.steps == self.steps_max {
            return Err(Stop::Exceeded);
        }
        self.steps += 1;
        Ok(())
    }

    fn call(&mut self, function: usize, arguments: Vec<Datum>) -> Result<Datum, Stop> {
        self.count()?;
        let program = self.program;
        let function = &program.functions[function];
        let mut locals: Locals = arguments.into_iter().map(Some).collect();
        locals.resize(function.locals.len(), None);
        match self.steps(&function.steps, &mut locals) {
            Err(Stop::Return(value)) => Ok(value),
            Err(stop) => Err(stop),
            Ok(()) => panic!("every generated function returns"),
        }
    }

    fn steps(&mut self, steps: &[Step], locals: &mut Locals) -> Result<(), Stop> {
        steps.iter().try_for_each(|step| self.step(step, locals))
    }

    fn body(&mut self, body: &Body, locals: &mut Locals) -> Result<Datum, Stop> {
        self.steps(&body.steps, locals)?;
        self.node(&body.value, locals)
    }

    fn step(&mut self, step: &Step, locals: &mut Locals) -> Result<(), Stop> {
        match step {
            Step::Let(local, value) | Step::Assign(local, value) | Step::AssignThrough(local, value) => {
                let value = self.node(value, locals)?;
                locals[*local as usize] = Some(value);
            }
            Step::AssignField(local, field, value) => {
                let value = self.node(value, locals)?.bits();
                let Some(Datum::Pair(fields)) = &mut locals[*local as usize] else { panic!("a field of a pair") };
                fields[*field] = value;
            }
            Step::Compound(local, operation, scalar, value) => {
                let left = read(locals, *local).bits();
                let right = self.node(value, locals)?.bits();
                locals[*local as usize] = Some(operate(*operation, *scalar, left, right).map_err(Stop::Trap)?);
            }
            Step::Drop(value) => {
                self.node(value, locals)?;
            }
            Step::When(condition, steps) => {
                if self.node(condition, locals)?.bits() == 1 {
                    self.steps(steps, locals)?;
                }
            }
            Step::Loop { target, counter: _, rounds, limit, steps } => {
                for round in 0..*rounds {
                    match self.steps(steps, locals) {
                        Ok(()) => {}
                        Err(Stop::Again(at)) if at == *target => {}
                        Err(Stop::Leave(at, _)) if at == *target => return Ok(()),
                        Err(stop) => return Err(stop),
                    }
                    if limit.is_some_and(|limit| round >= limit) {
                        return Err(Stop::Trap(TrapKind::Limit));
                    }
                    self.count()?;
                }
            }
            Step::Leave(target, value) => {
                let value = value.as_ref().map(|value| self.node(value, locals)).transpose()?;
                return Err(Stop::Leave(*target, value));
            }
            Step::Again(target) => return Err(Stop::Again(*target)),
            Step::Return(value) => return Err(Stop::Return(self.node(value, locals)?)),
        }
        Ok(())
    }

    fn node(&mut self, node: &Node, locals: &mut Locals) -> Result<Datum, Stop> {
        let field = |pair: Datum, field: usize| match pair {
            Datum::Pair(fields) => Datum::Scalar(FIELDS[field], fields[field]),
            _ => panic!("a field of a pair"),
        };
        Ok(match node {
            Node::Literal(scalar, bits) => Datum::Scalar(*scalar, *bits),
            Node::Local(local) | Node::Through(local) => read(locals, *local),
            Node::LocalField(local, index) => field(read(locals, *local), *index),
            Node::ValueField(value, index) => field(self.node(value, locals)?, *index),
            Node::Operate(operation, scalar, left, right) => {
                let left = self.node(left, locals)?.bits();
                let right = self.node(right, locals)?.bits();
                operate(*operation, *scalar, left, right).map_err(Stop::Trap)?
            }
            Node::Convert(from, to, value) | Node::Widen(from, to, value) => {
                let value = self.node(value, locals)?.bits();
                let bits = converted(*from, *to, value).ok_or(Stop::Trap(TrapKind::Overflow))?;
                Datum::Scalar(*to, bits)
            }
            Node::Pair(fields, swapped) => {
                let mut bits = [0; 2];
                for index in if *swapped { [1, 0] } else { [0, 1] } {
                    bits[index] = self.node(&fields[index], locals)?.bits();
                }
                Datum::Pair(bits)
            }
            Node::Shape(index, payload) => {
                let payload = payload.as_ref().map(|payload| self.node(payload, locals)).transpose()?;
                Datum::Shape(
                    *index,
                    match payload {
                        None => [0; 2],
                        Some(Datum::Scalar(_, bits)) => [bits, 0],
                        Some(Datum::Pair(fields)) => fields,
                        Some(Datum::Shape(..)) => panic!("no variant holds a shape"),
                    },
                )
            }
            Node::If(condition, then, otherwise, _) => {
                let taken = if self.node(condition, locals)?.bits() == 1 { then } else { otherwise };
                self.body(taken, locals)?
            }
            Node::Match(shape, arms, bound, _) => {
                let Datum::Shape(index, payload) = self.node(shape, locals)? else { panic!("a shape is matched") };
                match index {
                    0 => {}
                    1 => locals[bound[0] as usize] = Some(Datum::Scalar(Scalar::U8, payload[0])),
                    _ => locals[bound[1] as usize] = Some(Datum::Pair(payload)),
                }
                self.body(&arms[usize::from(index)], locals)?
            }
            Node::Block(body, _) => self.body(body, locals)?,
            Node::Labelled(target, body, _) => match self.body(body, locals) {
                Err(Stop::Leave(at, Some(value))) if at == *target => value,
                result => result?,
            },
            Node::Call(callee, arguments) => {
                let arguments =
                    arguments.iter().map(|argument| self.node(argument, locals)).collect::<Result<_, Stop>>()?;
                self.call(*callee, arguments)?
            }
        })
    }
}

fn read(locals: &Locals, local: u32) -> Datum {
    locals[local as usize].expect("a local in scope has its value")
}

/// The operation in Rust's own type of the scalar.
fn operate(operation: Operation, scalar: Scalar, left: u128, right: u128) -> Result<Datum, TrapKind> {
    macro_rules! of {
        ($native:ty, $unsigned:ty) => {{
            let (left, right) = (left as $native, right as $native);
            let number = |exact: Option<$native>| match exact {
                Some(exact) => Ok(Datum::Scalar(scalar, u128::from(exact as $unsigned))),
                None => Err(TrapKind::Overflow),
            };
            let answer = |answer: bool| Ok(Datum::Scalar(Scalar::B8, u128::from(answer)));
            match operation {
                Operation::Add => number(left.checked_add(right)),
                Operation::Subtract => number(left.checked_sub(right)),
                Operation::Multiply => number(left.checked_mul(right)),
                Operation::Divide | Operation::Remainder if right == 0 => Err(TrapKind::Division),
                Operation::Divide => number(left.checked_div(right)),
                Operation::Remainder => number(left.checked_rem(right)),
                Operation::BitAnd => number(Some(left & right)),
                Operation::BitOr => number(Some(left | right)),
                Operation::BitXor => number(Some(left ^ right)),
                Operation::Equal => answer(left == right),
                Operation::NotEqual => answer(left != right),
                Operation::CompareLess => answer(left < right),
                Operation::CompareLessEqual => answer(left <= right),
                Operation::CompareGreater => answer(left > right),
                Operation::CompareGreaterEqual => answer(left >= right),
                Operation::Convert
                | Operation::ConvertWrap
                | Operation::ConvertRound
                | Operation::ConvertTruncate
                | Operation::ConvertSaturate => panic!("a conversion has one operand"),
                Operation::FloatAdd
                | Operation::FloatSubtract
                | Operation::FloatMultiply
                | Operation::FloatDivide
                | Operation::FloatMultiplyAdd
                | Operation::FloatNegate => panic!("no program is generated over floats"),
            }
        }};
    }
    match scalar {
        Scalar::B8 | Scalar::U8 => of!(u8, u8),
        Scalar::U16 => of!(u16, u16),
        Scalar::U32 => of!(u32, u32),
        Scalar::U64 => of!(u64, u64),
        Scalar::U128 => of!(u128, u128),
        Scalar::S8 => of!(i8, u8),
        Scalar::S16 => of!(i16, u16),
        Scalar::S32 => of!(i32, u32),
        Scalar::S64 => of!(i64, u64),
        Scalar::S128 => of!(i128, u128),
        Scalar::B1 | Scalar::F32 | Scalar::F64 => panic!("no program is generated over {scalar}"),
    }
}

/// The value in another integer type, `None` when it does not fit.
fn converted(from: Scalar, to: Scalar, bits: u128) -> Option<u128> {
    macro_rules! to {
        ($value:expr) => {{
            let value = $value;
            match to {
                Scalar::B1 | Scalar::B8 | Scalar::F32 | Scalar::F64 => None,
                Scalar::U8 => u8::try_from(value).ok().map(u128::from),
                Scalar::U16 => u16::try_from(value).ok().map(u128::from),
                Scalar::U32 => u32::try_from(value).ok().map(u128::from),
                Scalar::U64 => u64::try_from(value).ok().map(u128::from),
                Scalar::U128 => u128::try_from(value).ok(),
                Scalar::S8 => i8::try_from(value).ok().map(|value| u128::from(value as u8)),
                Scalar::S16 => i16::try_from(value).ok().map(|value| u128::from(value as u16)),
                Scalar::S32 => i32::try_from(value).ok().map(|value| u128::from(value as u32)),
                Scalar::S64 => i64::try_from(value).ok().map(|value| u128::from(value as u64)),
                Scalar::S128 => i128::try_from(value).ok().map(|value| value as u128),
            }
        }};
    }
    match from {
        Scalar::S8 => to!(i128::from(bits as i8)),
        Scalar::S16 => to!(i128::from(bits as i16)),
        Scalar::S32 => to!(i128::from(bits as i32)),
        Scalar::S64 => to!(i128::from(bits as i64)),
        Scalar::S128 => to!(bits as i128),
        _ => to!(bits),
    }
}
