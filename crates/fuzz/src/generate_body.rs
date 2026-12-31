//! Checked bodies built without the checker, for the interpreter's tests, its bench and the `interpret_body` fuzz
//! target: `Rows` writes the rows a test names, and `program_random` a seeded program over every row the interpreter
//! compiles, integers, conversions, structs, a union, `switch`, loops, labelled blocks, pointers to locals and calls,
//! beside a model that walks the same rows and says what each function returns, with which trap or at which step it
//! stops, R-080. The model computes in Rust's own integer types and shares nothing with the interpreter.

use std::path::Path;
use std::sync::Arc;

use frontend::check::{
    Arm, Block, CheckedBody, Db, DeferWhen, Expression, Failure, FunctionInput, Local, Pattern, Place, SITE_NONE,
    Statement, Target, Type, function_input_of,
};
use frontend::database::{Database, Instance, SourceText};
use frontend::interpret::{
    Budget, Bytecode, Cause, Code, Functions, Limits, Value, arguments_join, bytecode_build, evaluate,
};
use frontend::lang::{Intrinsic, Operation, Scalar, TrapKind};
use frontend::loader::{Layout, Library};
use harness::sim::Random;
use harness::target;

use crate::checkout::{SHADER_COMPILER, library_path};
use crate::targets::integer_literal_oracle;

// ------------------------------------------------------------------------------------------------------------- rows

/// A checked body written row by row, each expression's operands before it.
pub struct Rows {
    pub body: CheckedBody,
    /// The type of a row without a value.
    pub void: Type,
}

impl Rows {
    /// A body whose first locals are parameters of these types.
    pub fn new(database: &Database, parameters: &[Type]) -> Self {
        let void = Type::named(database, database.language_item("void").expect("the prelude marks `void`"));
        let mut rows = Self { body: CheckedBody::default(), void };
        for &parameter in parameters {
            rows.local(parameter, false);
        }
        rows
    }

    pub fn local(&mut self, local_type: Type, mutable: bool) -> u32 {
        self.body.locals.push(Local::new(local_type, mutable));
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

    pub fn call(&mut self, callee: Instance, arguments: &[u32], result: Type) -> u32 {
        let (callee, arguments) = (self.callee(callee), self.list(arguments));
        self.push_checked(Expression::Call { callee, arguments }, result)
    }

    pub fn call_value(&mut self, callee: u32, arguments: &[u32], result: Type) -> u32 {
        let arguments = self.list(arguments);
        self.push_checked(Expression::CallValue { callee, arguments }, result)
    }

    pub fn callee(&mut self, callee: Instance) -> u32 {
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
    functions: Vec<(Instance, Arc<Bytecode>)>,
}

impl<'database> Written<'database> {
    pub fn new(database: &'database Database) -> Self {
        Self { database, functions: Vec::new() }
    }

    /// Gives a declared function this body in place of its own.
    pub fn write(&mut self, instance: Instance, body: CheckedBody) {
        let input = function_input_of(self.database, instance, Arc::new(body)).expect("the body is a function's");
        self.functions.push((instance, Arc::new(bytecode_build(self.database, &input))));
    }

    pub fn bytecode(&self, instance: Instance) -> Option<&Bytecode> {
        self.functions.iter().find(|(written, _)| *written == instance).map(|(_, bytecode)| bytecode.as_ref())
    }
}

impl Functions for Written<'_> {
    fn code(&self, instance: Instance) -> Code {
        match self.functions.iter().find(|(written, _)| *written == instance) {
            Some((_, bytecode)) => Code::Bytecode(Arc::clone(bytecode)),
            None => self.database.function_bytecode(instance),
        }
    }
}

/// The one declaration of the prelude a program of rows needs.
const PRELUDE: &[u8] = b"scope core;\n\n@lang(.void)\npub const void := struct {};\n";

/// A program of one file and a prelude that declares `void` alone.
pub fn database_of(source: &str) -> Database {
    database_with(source, &[("core.nl", PRELUDE)])
}

/// A program of one file beside these files of `std` and the prelude, each its name and its text.
pub fn database_with(source: &str, std: &[(&str, &[u8])]) -> Database {
    database_for(target::Target::assumed(), source, std)
}

/// `database_with` for a target.
pub fn database_for(target: &'static target::Target, source: &str, std: &[(&str, &[u8])]) -> Database {
    let library = Library::of_scopes("/toolchain", &["engine", "std"]).for_target(target);
    let mut database = Database::new(Layout { library, project: "/project".into() }, 1, SHADER_COMPILER);
    let mut paths = vec!["/project/main.nl".into()];
    let mut texts = vec![SourceText::read(source.as_bytes().to_vec())];
    for (name, text) in std {
        paths.push(Path::new("/toolchain").join(library_path(name)));
        texts.push(SourceText::read(text.to_vec()));
    }
    database.apply_edit(&paths, texts);
    database
}

/// The type the program's own file declares as `name`.
pub fn named(database: &Database, name: &str) -> Type {
    Type::named(database, declared(database, name).declaration(database))
}

/// The function the program's own file declares as `name`.
pub fn declared(database: &Database, name: &str) -> Instance {
    let summary = database.file_summary(database.files()[0]);
    let found = summary.declarations.iter().find(|&&found| database.declaration_key(found).name == name);
    Instance::of(database, *found.expect("the name is declared"))
}

// ------------------------------------------------------------------------------------------------ generated programs

const FUNCTIONS_MAX: u64 = 4;
const PARAMETERS_MAX: u64 = 3;
/// The expressions and statements one function is given to spend.
const NODES_MAX: u32 = 70;
const DEPTH_MAX: u32 = 5;
const ITERATIONS_MAX: u64 = 5;

/// What a generated program's functions pass beside scalars.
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

    fn random(random: &mut Random) -> Self {
        match random.below(8) {
            0 => Self::Pair,
            1 => Self::Shape,
            2 => Self::Scalar(Scalar::B8),
            _ => Self::Scalar(integer_random(random)),
        }
    }
}

fn integer_random(random: &mut Random) -> Scalar {
    Scalar::INTEGERS[random.below(Scalar::INTEGERS.len() as u64) as usize]
}

/// `Pair`'s fields.
const FIELDS: [Scalar; 2] = [Scalar::U8, Scalar::U32];

/// A value as the model holds it, a scalar's bits zero above its width.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Datum {
    /// What a local holds before its `let`, and the value of an expression without one.
    Nothing,
    Scalar(Scalar, u128),
    /// The local a pointer points to.
    Pointer(u32),
    Pair([Box<Datum>; 2]),
    /// A variant's index and its payload.
    Shape(u32, Option<Box<Datum>>),
}

impl Datum {
    /// The value's bytes, each `None` where the layout has padding or a payload the variant lacks.
    pub fn bytes(&self) -> Vec<Option<u8>> {
        match self {
            Self::Scalar(scalar, bits) => {
                bits.to_le_bytes()[..scalar.bits() as usize / 8].iter().map(|&byte| Some(byte)).collect()
            }
            Self::Pair([first, second]) => {
                let mut bytes = first.bytes();
                bytes.resize(4, None);
                bytes.extend(second.bytes());
                bytes
            }
            Self::Shape(tag, payload) => {
                let mut bytes = vec![Some(*tag as u8), None, None, None];
                bytes.extend(payload.iter().flat_map(|payload| payload.bytes()));
                bytes.resize(12, None);
                bytes
            }
            Self::Nothing | Self::Pointer(_) => panic!("no function passes {self:?}"),
        }
    }

    fn bits(&self) -> u128 {
        match self {
            Self::Scalar(_, bits) => *bits,
            _ => panic!("the generator asks a scalar of {self:?}"),
        }
    }

    /// A value of `kind`, a scalar's bits often one of its edges.
    fn random(random: &mut Random, kind: Kind) -> Self {
        let mut boxed = |kind| Box::new(Self::random(random, kind));
        match kind {
            Kind::Scalar(Scalar::B8) => Self::Scalar(Scalar::B8, u128::from(random.below(2))),
            Kind::Scalar(scalar) => {
                let mask = u128::MAX >> (128 - scalar.bits());
                let middle = 1u128 << (scalar.bits() - 1);
                let bits = match random.below(8) {
                    0 => 0,
                    1 => mask,
                    2 => middle,
                    3 => middle - 1,
                    4 => (u128::from(random.next_u64()) << 64 | u128::from(random.next_u64())) & mask,
                    _ => u128::from(random.below(16)),
                };
                Self::Scalar(scalar, bits)
            }
            Kind::Pair => Self::Pair(FIELDS.map(|scalar| boxed(Kind::Scalar(scalar)))),
            Kind::Shape => match random.below(3) {
                0 => Self::Shape(0, None),
                1 => Self::Shape(1, Some(Box::new(Self::random(random, Kind::Scalar(Scalar::U8))))),
                _ => Self::Shape(2, Some(Box::new(Self::random(random, Kind::Pair)))),
            },
        }
    }
}

/// What a generated function takes and returns.
struct GeneratedSignature {
    parameters: Vec<Kind>,
    result: Kind,
}

/// A generated program: its functions, each its signature and its rows, calling only those before it.
pub struct Program {
    pub database: Database,
    pub declarations: Vec<Instance>,
    signatures: Vec<GeneratedSignature>,
    bodies: Vec<CheckedBody>,
}

/// How a call of the model ends.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Ending {
    Returned(Datum),
    Trapped(TrapKind),
    /// At the call or back edge past the last step allowed.
    Exceeded,
}

/// The program `random` draws.
pub fn program_random(random: &mut Random) -> Program {
    let mut source = TYPES.to_owned();
    let mut signatures = Vec::new();
    for index in 0..random.below(FUNCTIONS_MAX) + 1 {
        let result = Kind::random(random);
        let parameters: Vec<Kind> = (0..random.below(PARAMETERS_MAX) + 1).map(|_| Kind::random(random)).collect();
        let written: Vec<String> =
            parameters.iter().enumerate().map(|(at, kind)| format!("p{at}: {}", kind.name())).collect();
        // The body is the rows'; what stands here is never checked.
        let (written, name) = (written.join(", "), result.name());
        source.push_str(&format!("const f{index} := fn({written}) -> {name} {{\n    return 0;\n}};\n\n"));
        signatures.push(GeneratedSignature { parameters, result });
    }
    let database = database_of(&source);
    let declarations = (0..signatures.len()).map(|index| declared(&database, &format!("f{index}"))).collect();
    let mut program = Program { database, declarations, signatures, bodies: Vec::new() };
    for _ in 0..program.signatures.len() {
        let body = Generator::new(random, &program).function();
        program.bodies.push(body);
    }
    program
}

impl Program {
    /// What each function's lowering reads, its body the rows.
    pub fn inputs(&self) -> Vec<FunctionInput> {
        let of = |(&declaration, body): (&Instance, &CheckedBody)| {
            function_input_of(&self.database, declaration, Arc::new(body.clone())).expect("the body is a function's")
        };
        self.declarations.iter().zip(&self.bodies).map(of).collect()
    }

    /// Every function compiled from its rows.
    pub fn compiled(&self) -> Written<'_> {
        let mut written = Written::new(&self.database);
        for (&declaration, body) in self.declarations.iter().zip(&self.bodies) {
            written.write(declaration, body.clone());
        }
        written
    }

    /// Arguments for a function, edge values among them.
    pub fn arguments_random(&self, random: &mut Random, function: usize) -> Vec<Datum> {
        self.signatures[function].parameters.iter().map(|&kind| Datum::random(random, kind)).collect()
    }

    /// What the function returns for `arguments` by the model, and the steps it takes, at most `steps_max`.
    pub fn model(&self, function: usize, arguments: &[Datum], steps_max: u64) -> (Ending, u64) {
        let mut steps = 0;
        let ending = match Model::call(self, function, arguments.to_vec(), &mut steps, steps_max) {
            Ok(value) => Ending::Returned(value),
            Err(Stop::Trap(kind)) => Ending::Trapped(kind),
            Err(_) => Ending::Exceeded,
        };
        (ending, steps)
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
            let bytes: Vec<Vec<Option<u8>>> = arguments.iter().map(Datum::bytes).collect();
            let joined = arguments_join(bytecode, &bytes).expect("the arguments are the parameters'");
            let (_, full) = program.model(index, &arguments, STEPS_MAX);
            for steps in [STEPS_MAX, random.below(full + 1)] {
                let (expected, expected_steps) = program.model(index, &arguments, steps);
                let limits = Limits { steps, ..Limits::BUILD };
                let found = evaluate(&program.database, &written, declaration, &joined, limits);
                let equal = match (&found.outcome, &expected) {
                    (Ok(value), Ending::Returned(datum)) => value_is(value, datum),
                    (Err(failure), Ending::Trapped(kind)) => failure.cause == Cause::Trap(*kind),
                    (Err(failure), Ending::Exceeded) => failure.cause == Cause::Exceeded(Budget::Steps),
                    _ => false,
                };
                if !equal || found.steps != expected_steps {
                    let mut failure = format!(
                        "f{index}{arguments:?} within {steps} steps: the model gives {expected:?} after \
                         {expected_steps}, the interpreter {found:?}\n"
                    );
                    bytecode.describe_into(&mut failure);
                    return Err(failure);
                }
            }
        }
    }
    Ok(())
}

/// Whether a value is the datum, byte for byte and unwritten where the datum has no byte.
fn value_is(value: &Value, datum: &Datum) -> bool {
    let object = &value.objects()[0];
    let found = object.bytes.iter().enumerate().map(|(at, &byte)| object.is_written(at, at + 1).then_some(byte));
    value.objects().len() == 1 && found.eq(datum.bytes())
}

// ----------------------------------------------------------------------------------------------------- the generator

struct Generator<'program> {
    random: &'program mut Random,
    /// The program so far, whose functions with a body the new one calls.
    program: &'program Program,
    rows: Rows,
    /// `Pair` and `Shape`.
    types: [Type; 2],
    nodes: u32,
    depth: u32,
    /// Each local's kind.
    kinds: Vec<Kind>,
    /// The locals in scope.
    visible: Vec<u32>,
    /// The targets a statement may leave.
    around: Vec<OpenTarget>,
    /// Inside a deferred block, which no statement leaves.
    deferred: bool,
}

/// A loop or a labelled block being generated, the block with the kind of its value.
#[derive(Clone, Copy)]
struct OpenTarget {
    target: u32,
    value: Option<Kind>,
}

const ARITHMETIC: &[Operation] = Operation::ALL.split_at(11).0;
const COMPARES: &[Operation] = Operation::ALL.split_at(12).1.split_at(6).0;
const _: () = assert!(matches!(ARITHMETIC, [Operation::Add, .., Operation::BitXor]));
const _: () = assert!(matches!(COMPARES, [Operation::Equal, .., Operation::CompareGreaterEqual]));

impl<'program> Generator<'program> {
    fn new(random: &'program mut Random, program: &'program Program) -> Self {
        Self {
            random,
            program,
            rows: Rows::new(&program.database, &[]),
            types: ["Pair", "Shape"].map(|name| named(&program.database, name)),
            nodes: NODES_MAX,
            depth: 0,
            kinds: Vec::new(),
            visible: Vec::new(),
            around: Vec::new(),
            deferred: false,
        }
    }

    fn below(&mut self, bound: usize) -> usize {
        self.random.below(bound as u64) as usize
    }

    fn written(&self, kind: Kind) -> Type {
        match kind {
            Kind::Scalar(scalar) => Type::scalar(scalar),
            Kind::Pair => self.types[0],
            Kind::Shape => self.types[1],
        }
    }

    fn local(&mut self, kind: Kind, mutable: bool) -> u32 {
        self.kinds.push(kind);
        self.rows.local(self.written(kind), mutable)
    }

    /// A local in scope that `wanted` takes by its kind and whether it is written.
    fn pick(&mut self, wanted: impl Fn(Kind, bool) -> bool) -> Option<u32> {
        let is_wanted =
            |&local: &u32| wanted(self.kinds[local as usize], self.rows.body.locals[local as usize].mutable);
        let found: Vec<u32> = self.visible.iter().copied().filter(is_wanted).collect();
        (!found.is_empty()).then(|| found[self.below(found.len())])
    }

    fn function(mut self) -> CheckedBody {
        let signature = &self.program.signatures[self.program.bodies.len()];
        let result = signature.result;
        for &kind in &signature.parameters {
            let local = self.local(kind, false);
            self.visible.push(local);
        }
        let mut statements = self.steps();
        statements.push(Statement::Return(Some(self.node(result))));
        let asks =
            |statement: &Statement| matches!(statement, Statement::Defer { when, .. } if *when != DeferWhen::Always);
        if self.rows.body.statements.iter().chain(&statements).any(asks) {
            let local = self.local(result, false);
            let value = self.is_failure(local, result);
            self.rows.body.failure = Some(Failure { local, value });
        }
        self.rows.finish(&statements)
    }

    /// `is_failure` over the local a returned value is in: a `true`, a zero, a pair whose first field is, any shape.
    fn is_failure(&mut self, local: u32, kind: Kind) -> u32 {
        let place = self.rows.place_local(local);
        let (place, scalar) = match kind {
            Kind::Scalar(Scalar::B8) => return self.rows.read(place),
            Kind::Scalar(scalar) => (place, scalar),
            Kind::Pair => (self.field(place, 0), FIELDS[0]),
            Kind::Shape => return self.rows.boolean(true),
        };
        let (value, zero) = (self.rows.read(place), self.rows.integer(scalar, 0));
        self.rows.operate(Operation::Equal, scalar, value, zero)
    }

    /// Statements in a scope of their own, whose locals stay in scope for the caller to drop.
    fn steps(&mut self) -> Vec<Statement> {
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

    /// A block with a value of `kind`.
    fn body(&mut self, kind: Kind) -> u32 {
        let (statements, value) = self.scoped(|generator| (generator.steps(), generator.node(kind)));
        self.rows.block(&statements, Some(value))
    }

    fn when(&mut self, condition: u32, then: u32, otherwise: u32, written: Type) -> u32 {
        let arms: [(&[Pattern], _, _); 2] =
            [(&[Pattern::Boolean(true)], None, then), (&[Pattern::Any], None, otherwise)];
        self.rows.switch(condition, &arms, written)
    }

    /// Runs a block without a value where the condition holds.
    fn when_only(&mut self, condition: u32, statements: &[Statement]) -> Statement {
        let (then, otherwise) = (self.rows.block(statements, None), self.rows.block(&[], None));
        Statement::Expression(self.when(condition, then, otherwise, self.rows.void))
    }

    /// The place a pointer to the local points to.
    fn through(&mut self, local: u32) -> u32 {
        let pointer = self.rows.address_local(&self.program.database, local);
        self.rows.place(Place::Pointee(pointer), self.written(self.kinds[local as usize]))
    }

    fn field(&mut self, place: u32, field: usize) -> u32 {
        self.rows.place(Place::Field { place, index: field as u32 }, Type::scalar(FIELDS[field]))
    }

    fn step(&mut self) -> Option<Statement> {
        if self.nodes == 0 || self.depth > DEPTH_MAX {
            return None;
        }
        self.nodes -= 1;
        Some(match self.below(14) {
            0..=2 => {
                let kind = Kind::random(self.random);
                let value = self.node(kind);
                let mutable = self.below(3) != 0;
                let local = self.local(kind, mutable);
                self.visible.push(local);
                Statement::Let { local, value }
            }
            form @ (3 | 4 | 6) => {
                let local = self.pick(|_, mutable| mutable)?;
                let place = if form == 6 { self.through(local) } else { self.rows.place_local(local) };
                let kind = self.kinds[local as usize];
                let mut value = self.node(kind);
                if form == 4 {
                    // The value's block writes the local as it ends, before the assignment does.
                    let place = self.rows.place_local(local);
                    let written = Statement::Assign { place, value: self.leaf(kind) };
                    let deferred =
                        Statement::Defer { block: self.rows.block(&[written], None), when: DeferWhen::Always };
                    let block = self.rows.block(&[deferred], Some(value));
                    value = self.rows.push(Expression::Block { block, target: None }, self.written(kind));
                }
                Statement::Assign { place, value }
            }
            5 => {
                let local = self.pick(|kind, mutable| mutable && kind == Kind::Pair)?;
                let (field, place) = (self.below(2), self.rows.place_local(local));
                Statement::Assign { place: self.field(place, field), value: self.node(Kind::Scalar(FIELDS[field])) }
            }
            7 => {
                let is_integer = |kind| matches!(kind, Kind::Scalar(scalar) if scalar != Scalar::B8);
                let local = self.pick(|kind, mutable| mutable && is_integer(kind))?;
                let Kind::Scalar(scalar) = self.kinds[local as usize] else { return None };
                let operation = ARITHMETIC[self.below(ARITHMETIC.len())];
                let place = self.rows.place_local(local);
                let (left, right) = (self.rows.read(place), self.node(Kind::Scalar(scalar)));
                Statement::Assign { place, value: self.rows.operate(operation, scalar, left, right) }
            }
            8 => {
                let kind = Kind::random(self.random);
                Statement::Expression(self.node(kind))
            }
            9 => {
                let condition = self.node(Kind::Scalar(Scalar::B8));
                let statements = self.scoped(|generator| {
                    let mut statements = generator.steps();
                    statements.extend(generator.leave());
                    statements
                });
                self.when_only(condition, &statements)
            }
            10 | 11 => {
                let when = [DeferWhen::Always, DeferWhen::Error, DeferWhen::Success][self.below(3)];
                let (around, deferred) =
                    (std::mem::take(&mut self.around), std::mem::replace(&mut self.deferred, true));
                let statements = self.scoped(Self::steps);
                (self.around, self.deferred) = (around, deferred);
                Statement::Defer { block: self.rows.block(&statements, None), when }
            }
            _ => self.counted_loop(),
        })
    }

    /// Counts a local down from a few to zero, a step before each round, under a limit it may pass.
    fn counted_loop(&mut self) -> Statement {
        let rounds = self.random.below(ITERATIONS_MAX);
        let limit = match self.below(4) {
            0 => Some(self.random.below(ITERATIONS_MAX)),
            1 => Some(ITERATIONS_MAX),
            _ => None,
        };
        let start = self.rows.integer(Scalar::U64, u128::from(rounds));
        let limit = limit.map(|limit| self.rows.integer(Scalar::U64, u128::from(limit)));
        let target = self.rows.target(Target::Loop { limit });
        let counter = self.local(Kind::Scalar(Scalar::U64), true);
        let (left, zero) = (self.rows.read_local(counter), self.rows.integer(Scalar::U64, 0));
        let ended = self.rows.operate(Operation::Equal, Scalar::U64, left, zero);
        let ended = self.when_only(ended, &[Statement::Break { target, value: None }]);
        let place = self.rows.place_local(counter);
        let (left, one) = (self.rows.read(place), self.rows.integer(Scalar::U64, 1));
        let value = self.rows.operate(Operation::Subtract, Scalar::U64, left, one);
        let mut statements = vec![ended, Statement::Assign { place, value }];
        self.around.push(OpenTarget { target, value: None });
        statements.extend(self.scoped(Self::steps));
        self.around.pop();
        let block = self.rows.block(&statements, None);
        let repeated = self.rows.push(Expression::Loop { block, target }, self.rows.void);
        let statements = [Statement::Let { local: counter, value: start }, Statement::Expression(repeated)];
        let block = self.rows.block(&statements, None);
        Statement::Expression(self.rows.push(Expression::Block { block, target: None }, self.rows.void))
    }

    /// A statement that leaves a block around it, the last of a branch.
    fn leave(&mut self) -> Option<Statement> {
        match self.below(6) {
            0 if !self.deferred => {
                let result = self.program.signatures[self.program.bodies.len()].result;
                Some(Statement::Return(Some(self.node(result))))
            }
            1..=3 if !self.around.is_empty() => {
                let at = self.below(self.around.len());
                let OpenTarget { target, value } = self.around[at];
                if value.is_none() && self.below(2) == 0 {
                    return Some(Statement::Continue { target });
                }
                Some(Statement::Break { target, value: value.map(|kind| self.node(kind)) })
            }
            _ => None,
        }
    }

    /// An expression of `kind`.
    fn node(&mut self, kind: Kind) -> u32 {
        if self.nodes == 0 || self.depth > DEPTH_MAX {
            return self.leaf(kind);
        }
        self.nodes -= 1;
        self.depth += 1;
        let made = self.node_inner(kind);
        self.depth -= 1;
        made
    }

    fn node_inner(&mut self, kind: Kind) -> u32 {
        let written = self.written(kind);
        match self.below(12) {
            0 => {
                let condition = self.node(Kind::Scalar(Scalar::B8));
                let (then, otherwise) = (self.body(kind), self.body(kind));
                self.when(condition, then, otherwise, written)
            }
            1 => {
                let shape = self.node(Kind::Shape);
                let bound = [Kind::Scalar(Scalar::U8), Kind::Pair].map(|kind| self.local(kind, false));
                let empty = self.body(kind);
                let [byte, pair] = bound.map(|local| {
                    self.scoped(|generator| {
                        generator.visible.push(local);
                        generator.body(kind)
                    })
                });
                let arms: [(&[Pattern], _, _); 3] = [
                    (&[Pattern::Variant { index: 0, payload: None }], None, empty),
                    (&[Pattern::Variant { index: 1, payload: None }], Some(bound[0]), byte),
                    (&[Pattern::Variant { index: 2, payload: None }], Some(bound[1]), pair),
                ];
                self.rows.switch(shape, &arms, written)
            }
            2 => {
                let block = self.body(kind);
                self.rows.push(Expression::Block { block, target: None }, written)
            }
            3 => {
                let target = self.rows.target(Target::Block);
                self.around.push(OpenTarget { target, value: Some(kind) });
                let block = self.body(kind);
                self.around.pop();
                self.rows.push(Expression::Block { block, target: Some(target) }, written)
            }
            4 | 5 => {
                let program = self.program;
                let found: Vec<usize> =
                    (0..program.bodies.len()).filter(|&index| program.signatures[index].result == kind).collect();
                if found.is_empty() {
                    return self.leaf(kind);
                }
                let callee = found[self.below(found.len())];
                let arguments: Vec<u32> =
                    program.signatures[callee].parameters.iter().map(|&parameter| self.node(parameter)).collect();
                self.rows.call(program.declarations[callee], &arguments, written)
            }
            _ => match kind {
                Kind::Scalar(Scalar::B8) => {
                    let scalar = integer_random(self.random);
                    self.operate(COMPARES, scalar)
                }
                Kind::Scalar(scalar) => self.integer_node(scalar),
                Kind::Pair => {
                    let order = if self.below(2) == 0 { [1, 0] } else { [0, 1] };
                    let fields = order.map(|field| (field as u32, self.node(Kind::Scalar(FIELDS[field]))));
                    self.rows.structure(&fields, written)
                }
                Kind::Shape => {
                    let index = self.below(3) as u32;
                    let payload = [None, Some(Kind::Scalar(Scalar::U8)), Some(Kind::Pair)][index as usize];
                    let payload = payload.map(|kind| self.node(kind));
                    self.rows.push(Expression::Variant { index, payload }, written)
                }
            },
        }
    }

    /// One of the operations over two new integers.
    fn operate(&mut self, operations: &[Operation], scalar: Scalar) -> u32 {
        let operation = operations[self.below(operations.len())];
        let [left, right] = [Kind::Scalar(scalar); 2].map(|kind| self.node(kind));
        self.rows.operate(operation, scalar, left, right)
    }

    fn integer_node(&mut self, scalar: Scalar) -> u32 {
        let from = integer_random(self.random);
        match self.below(6) {
            0 if from != scalar => {
                let value = self.node(Kind::Scalar(from));
                self.rows
                    .intrinsic(Intrinsic { operation: Operation::Convert, operand: from, target: scalar }, &[value])
            }
            1 if from.widens_to(scalar) => {
                // The conversion belongs to the place the value stands in, here a block's value.
                let value = self.node(Kind::Scalar(from));
                let value = self.rows.convert(value, Type::scalar(scalar));
                let block = self.rows.block(&[], Some(value));
                self.rows.push(Expression::Block { block, target: None }, Type::scalar(scalar))
            }
            2 if FIELDS.contains(&scalar) => {
                let value = self.node(Kind::Pair);
                let place = self.rows.place(Place::Value(value), self.types[0]);
                let place = self.field(place, usize::from(scalar == FIELDS[1]));
                self.rows.read(place)
            }
            _ => self.operate(ARITHMETIC, scalar),
        }
    }

    /// An expression without operands that spend anything.
    fn leaf(&mut self, kind: Kind) -> u32 {
        if self.below(3) != 0 {
            if let Some(local) = self.pick(|found, _| found == kind) {
                let place = if self.below(4) == 0 { self.through(local) } else { self.rows.place_local(local) };
                return self.rows.read(place);
            }
            if let Kind::Scalar(scalar) = kind
                && let Some(field) = FIELDS.iter().position(|&field| field == scalar)
                && let Some(local) = self.pick(|found, _| found == Kind::Pair)
            {
                let place = self.rows.place_local(local);
                let place = self.field(place, field);
                return self.rows.read(place);
            }
        }
        let datum = Datum::random(self.random, kind);
        self.literal(&datum)
    }

    fn literal(&mut self, datum: &Datum) -> u32 {
        match datum {
            Datum::Scalar(Scalar::B8, bits) => self.rows.boolean(*bits == 1),
            Datum::Scalar(scalar, bits) => self.rows.integer(*scalar, *bits),
            Datum::Pair([first, second]) => {
                let fields = [(0, self.literal(first)), (1, self.literal(second))];
                self.rows.structure(&fields, self.types[0])
            }
            Datum::Shape(index, payload) => {
                let payload = payload.as_ref().map(|payload| self.literal(payload));
                self.rows.push(Expression::Variant { index: *index, payload }, self.types[1])
            }
            Datum::Nothing | Datum::Pointer(_) => panic!("no literal is {datum:?}"),
        }
    }
}

// --------------------------------------------------------------------------------------------------------- the model

/// Why the model leaves what it runs.
enum Stop {
    Trap(TrapKind),
    Exceeded,
    Leave(u32, Datum),
    Again(u32),
    /// A returned value and whether it is a failure.
    Return(Datum, bool),
}

/// One call, run by walking its rows.
struct Model<'program> {
    program: &'program Program,
    body: &'program CheckedBody,
    locals: Vec<Datum>,
    /// The value of a place that names no storage.
    held: Datum,
    steps: &'program mut u64,
    steps_max: u64,
}

impl<'program> Model<'program> {
    fn call(
        program: &'program Program,
        function: usize,
        mut locals: Vec<Datum>,
        steps: &'program mut u64,
        steps_max: u64,
    ) -> Result<Datum, Stop> {
        let body = &program.bodies[function];
        locals.resize(body.locals.len(), Datum::Nothing);
        let mut model = Model { program, body, locals, held: Datum::Nothing, steps, steps_max };
        model.count()?;
        match model.block(body.blocks.len() as u32 - 1) {
            Err(Stop::Return(value, _)) => Ok(value),
            Err(stop) => Err(stop),
            Ok(_) => panic!("every generated function returns"),
        }
    }

    fn count(&mut self) -> Result<(), Stop> {
        if *self.steps == self.steps_max {
            return Err(Stop::Exceeded);
        }
        *self.steps += 1;
        Ok(())
    }

    /// Runs a block's statements and its value, then what it deferred and its exit asks for, last in, first out, R-056.
    fn block(&mut self, block: u32) -> Result<Datum, Stop> {
        let Block { statements: [start, end], value } = self.body.blocks[block as usize];
        let mut deferred = Vec::new();
        let mut outcome = Ok(Datum::Nothing);
        for &statement in &self.body.statements[start as usize..end as usize] {
            if let Statement::Defer { block, when } = statement {
                deferred.push((block, when));
            } else if let Err(stop) = self.statement(statement) {
                outcome = Err(stop);
                break;
            }
        }
        if let (Ok(_), Some(value)) = (&outcome, value) {
            outcome = self.expression(value);
        }
        let failed = match outcome {
            Err(Stop::Trap(_) | Stop::Exceeded) => return outcome,
            Err(Stop::Return(_, failed)) => failed,
            _ => false,
        };
        for (block, when) in deferred.into_iter().rev() {
            if when == DeferWhen::Always || failed == (when == DeferWhen::Error) {
                self.block(block)?;
            }
        }
        outcome
    }

    fn statement(&mut self, statement: Statement) -> Result<(), Stop> {
        match statement {
            Statement::Let { local, value } => self.locals[local as usize] = self.expression(value)?,
            // No place the generator writes to has an operand that does anything.
            Statement::Assign { place, value } => {
                let value = self.expression(value)?;
                *self.place(place)? = value;
            }
            Statement::Expression(value) => {
                self.expression(value)?;
            }
            Statement::Break { target, value } => {
                let value = value.map_or(Ok(Datum::Nothing), |value| self.expression(value))?;
                return Err(Stop::Leave(target, value));
            }
            Statement::Continue { target } => return Err(Stop::Again(target)),
            Statement::Return(value) => {
                let value = self.expression(value.expect("every generated function returns a value"))?;
                let mut failed = false;
                if let Some(Failure { local, value: asked }) = self.body.failure {
                    self.locals[local as usize] = value.clone();
                    failed = self.expression(asked)?.bits() == 1;
                }
                return Err(Stop::Return(value, failed));
            }
            Statement::Defer { .. } => panic!("a block defers"),
        }
        Ok(())
    }

    fn place(&mut self, place: u32) -> Result<&mut Datum, Stop> {
        let found = match self.body.places[place as usize] {
            Place::Local(local) => &mut self.locals[local as usize],
            Place::Pointee(pointer) => {
                let Datum::Pointer(local) = self.expression(pointer)? else { panic!("a pointer is read") };
                &mut self.locals[local as usize]
            }
            Place::Field { place, index } => {
                let Datum::Pair(fields) = self.place(place)? else { panic!("a field of a pair") };
                &mut fields[index as usize]
            }
            Place::Value(value) => {
                self.held = self.expression(value)?;
                &mut self.held
            }
            place => panic!("no program is generated with {place:?}"),
        };
        Ok(found)
    }

    /// An expression's value, converted as its place wants it.
    fn expression(&mut self, index: u32) -> Result<Datum, Stop> {
        let value = self.expression_own(index)?;
        match (value, self.body.converted[index as usize].as_scalar()) {
            (Datum::Scalar(from, bits), Some(to)) if from != to => converted(from, to, bits),
            (value, _) => Ok(value),
        }
    }

    fn expression_own(&mut self, index: u32) -> Result<Datum, Stop> {
        let body = self.body;
        let scalar = body.types[index as usize].as_scalar();
        Ok(match body.expressions[index as usize] {
            Expression::Integer(bits) => {
                Datum::Scalar(scalar.expect("an integer is a scalar"), body.integers[bits as usize])
            }
            Expression::Boolean(value) => Datum::Scalar(Scalar::B8, u128::from(value)),
            Expression::Read(place) => {
                let value = self.place(place)?.clone();
                assert!(value != Datum::Nothing, "a local in scope has its value");
                value
            }
            Expression::Address(place) => match body.places[place as usize] {
                Place::Local(local) => Datum::Pointer(local),
                place => panic!("no program is generated with the address of {place:?}"),
            },
            Expression::Struct { fields } => {
                let mut parts = [const { Datum::Nothing }; 2];
                for &[field, value] in body.list(fields).as_chunks().0 {
                    parts[field as usize] = self.expression(value)?;
                }
                Datum::Pair(parts.map(Box::new))
            }
            Expression::Variant { index, payload } => {
                let payload = payload.map(|payload| self.expression(payload)).transpose()?;
                Datum::Shape(index, payload.map(Box::new))
            }
            Expression::Intrinsic { intrinsic, arguments } => {
                let mut bits = [0; 2];
                for (slot, &argument) in bits.iter_mut().zip(body.list(arguments)) {
                    *slot = self.expression(argument)?.bits();
                }
                match intrinsic.operation {
                    Operation::Convert => converted(intrinsic.operand, intrinsic.target, bits[0])?,
                    operation => operate(operation, intrinsic.operand, bits).map_err(Stop::Trap)?,
                }
            }
            Expression::Call { callee, arguments } => {
                let arguments = body.list(arguments).iter().map(|&argument| self.expression(argument));
                let arguments = arguments.collect::<Result<_, Stop>>()?;
                let callee = body.callees[callee as usize];
                let function = self.program.declarations.iter().position(|&known| known == callee);
                let function = function.expect("a function of the program is called");
                Model::call(self.program, function, arguments, self.steps, self.steps_max)?
            }
            Expression::Switch { scrutinee, arms: [start, end] } => {
                let value = self.expression(scrutinee)?;
                let taken = body.arms[start as usize..end as usize].iter().find(|arm| {
                    match (body.patterns[arm.patterns[0] as usize], &value) {
                        (Pattern::Any, _) => true,
                        (Pattern::Boolean(wanted), value) => value.bits() == u128::from(wanted),
                        (Pattern::Variant { index: wanted, .. }, Datum::Shape(index, _)) => *index == wanted,
                        (pattern, _) => panic!("no program is generated with {pattern:?}"),
                    }
                });
                let taken = taken.expect("an arm takes every value");
                if let Pattern::Variant { payload: Some(bound), .. } = body.patterns[taken.patterns[0] as usize]
                    && let Pattern::Bind(local) = body.patterns[bound as usize]
                    && let Datum::Shape(_, Some(payload)) = value
                {
                    self.locals[local as usize] = *payload;
                }
                self.block(taken.block)?
            }
            Expression::Block { block, target } => match self.block(block) {
                Err(Stop::Leave(at, value)) if Some(at) == target => value,
                result => result?,
            },
            Expression::Loop { block, target } => {
                let Target::Loop { limit } = body.targets[target as usize] else { panic!("a loop's target") };
                let limit = limit.map(|limit| self.expression(limit)).transpose()?;
                for edge in 0.. {
                    match self.block(block) {
                        Err(Stop::Leave(at, _)) if at == target => break,
                        Err(Stop::Again(at)) if at == target => {}
                        result => {
                            result?;
                        }
                    }
                    if limit.as_ref().is_some_and(|limit| edge >= limit.bits()) {
                        return Err(Stop::Trap(TrapKind::Limit));
                    }
                    self.count()?;
                }
                Datum::Nothing
            }
            expression => panic!("no program is generated with {expression:?}"),
        })
    }
}

/// The operation in Rust's own type of the scalar.
fn operate(operation: Operation, scalar: Scalar, [left, right]: [u128; 2]) -> Result<Datum, TrapKind> {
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
                Operation::AddWrap => number(Some(left.wrapping_add(right))),
                Operation::SubtractWrap => number(Some(left.wrapping_sub(right))),
                Operation::MultiplyWrap => number(Some(left.wrapping_mul(right))),
                Operation::BitAnd => number(Some(left & right)),
                Operation::BitOr => number(Some(left | right)),
                Operation::BitXor => number(Some(left ^ right)),
                Operation::Equal => answer(left == right),
                Operation::NotEqual => answer(left != right),
                Operation::CompareLess => answer(left < right),
                Operation::CompareLessEqual => answer(left <= right),
                Operation::CompareGreater => answer(left > right),
                Operation::CompareGreaterEqual => answer(left >= right),
                _ => panic!("no operation of two integers: {operation:?}"),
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

/// The value in another integer type, where it fits.
fn converted(from: Scalar, to: Scalar, bits: u128) -> Result<Datum, Stop> {
    let is_negative = from.is_signed() && bits >> (from.bits() - 1) == 1;
    let magnitude = if is_negative { (u128::MAX >> (128 - from.bits())) - bits + 1 } else { bits };
    let bits = integer_literal_oracle(to, is_negative, magnitude).ok_or(Stop::Trap(TrapKind::Overflow))?;
    Ok(Datum::Scalar(to, bits))
}
