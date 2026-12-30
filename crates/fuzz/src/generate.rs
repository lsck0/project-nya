//! The seeded program generator of PROJECT_SPEC, Week 2, and COMPILER_SPEC, Fuzzing: programs over P1a's core subset,
//! valid by construction, each built from a choice sequence that replays it alone, so the reducer shrinks the
//! sequence and the program follows. A program is a flat typed tree, the tree the typed model evaluates, printed as
//! nya source.

use harness::log::Level;
use harness::sim::{Random, Seed};

// ---------------------------------------------------------------------------------------------------------- options

/// The bounds of one program; the generator never passes any of them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct GenerateOptions {
    /// Structs and unions.
    pub aggregates_max: u32,
    /// Fields of a struct, variants of a union; each has at least one, so 0 means no aggregates.
    pub members_max: u32,
    pub constants_max: u32,
    /// Functions beside `main` and the `@c_import`.
    pub functions_max: u32,
    pub parameters_max: u32,
    /// Statements a block draws; a loop's guard and a function's closing `return` stand beside them.
    pub statements_max: u32,
    /// Nesting of `switch`, `loop` and labelled blocks inside a function body.
    pub block_depth_max: u32,
    /// Nesting of operators, calls, conversions and `meta.element` inside an expression.
    pub expression_depth_max: u32,
    /// Integer cases of a `switch` before its `case _`.
    pub cases_max: u32,
}

impl GenerateOptions {
    /// The bounds of the property, simulation and fuzz runs.
    pub const STANDARD: Self = Self {
        aggregates_max: 4,
        members_max: 4,
        constants_max: 3,
        functions_max: 5,
        parameters_max: 3,
        statements_max: 5,
        block_depth_max: 3,
        expression_depth_max: 3,
        cases_max: 3,
    };
}

// ------------------------------------------------------------------------------------------------------------ choices

/// Where choices come from: seeded draws, or a recorded sequence replayed.
enum ChoiceSource<'replay> {
    Drawn(Random),
    Replayed(&'replay [u32]),
}

/// The choice sequence a program is built from, each choice recorded as made.
struct Chooser<'replay> {
    source: ChoiceSource<'replay>,
    recorded: Vec<u32>,
}

impl Chooser<'_> {
    /// A value in `0..count`; a choice with one outcome draws nothing. A replayed value past its bound is taken modulo
    /// the bound, and past the sequence's end every choice is 0, the simplest outcome, so any sequence builds a program.
    fn choose(&mut self, count: u32) -> u32 {
        if count <= 1 {
            return 0;
        }
        let value = match &mut self.source {
            ChoiceSource::Drawn(random) => random.below(u64::from(count)) as u32,
            ChoiceSource::Replayed(values) => values.get(self.recorded.len()).map_or(0, |value| value % count),
        };
        self.recorded.push(value);
        value
    }

    /// A whole `u32`, for literal values.
    fn word(&mut self) -> u32 {
        let value = match &mut self.source {
            ChoiceSource::Drawn(random) => random.next_u64() as u32,
            ChoiceSource::Replayed(values) => values.get(self.recorded.len()).copied().unwrap_or(0),
        };
        self.recorded.push(value);
        value
    }

    /// One of `forms`, each as likely as its weight, choice 0 the first of nonzero weight, the simplest; callers give
    /// some form a nonzero weight, and none at all reads as the first.
    fn pick<Form: Copy>(&mut self, forms: &[(Form, u32)]) -> Form {
        let total = forms.iter().map(|&(_, weight)| weight).sum();
        let mut value = self.choose(total);
        for &(form, weight) in forms {
            if value < weight {
                return form;
            }
            value -= weight;
        }
        forms[0].0
    }

    fn happens(&mut self) -> bool {
        self.choose(2) == 1
    }
}

/// A choice sequence read from fuzz input: each four bytes one little-endian `u32`, a short tail padded with zeros.
pub fn choices_from_bytes(bytes: &[u8]) -> Vec<u32> {
    bytes
        .chunks(4)
        .map(|chunk| {
            let mut word = [0; 4];
            word[..chunk.len()].copy_from_slice(chunk);
            u32::from_le_bytes(word)
        })
        .collect()
}

// --------------------------------------------------------------------------------------------------------- the tree

/// No name, node, type or list: a `return;`, a `break;` without label, a variant without payload.
pub const NONE: u32 = u32::MAX;

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct NameIndex(pub u32);

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct TypeIndex(pub u32);

impl TypeIndex {
    pub const U8: Self = Self(0);
    pub const U16: Self = Self(1);
    pub const U32: Self = Self(2);
    pub const U64: Self = Self(3);
    pub const S8: Self = Self(4);
    pub const S16: Self = Self(5);
    pub const S32: Self = Self(6);
    pub const S64: Self = Self(7);
    pub const B8: Self = Self(8);
    /// `void`: a function returning nothing, a statement.
    pub const NONE: Self = Self(NONE);
}

/// P1a's scalars, R-030, the 128-bit ones waiting for R-199: kind, bits and name, at `TypeIndex` 0 to 8.
const SCALARS: [(TypeKind, u8, &str); 9] = [
    (TypeKind::Unsigned, 8, "u8"),
    (TypeKind::Unsigned, 16, "u16"),
    (TypeKind::Unsigned, 32, "u32"),
    (TypeKind::Unsigned, 64, "u64"),
    (TypeKind::Signed, 8, "s8"),
    (TypeKind::Signed, 16, "s16"),
    (TypeKind::Signed, 32, "s32"),
    (TypeKind::Signed, 64, "s64"),
    (TypeKind::Boolean, 8, "b8"),
];
const INTEGER_COUNT: u32 = 8;

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TypeKind {
    Unsigned,
    Signed,
    Boolean,
    Struct,
    Union,
    /// `*T`, its pointee in `target`.
    Pointer,
    /// `*mut T`.
    PointerMutable,
}

/// One type: a scalar's bits, an aggregate's index or a pointer's pointee in `target`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TypeEntry {
    pub kind: TypeKind,
    pub bits: u8,
    pub target: u32,
}

/// A struct or union, its members `members[members_start..][..members_count]`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Aggregate {
    pub name: NameIndex,
    pub type_index: TypeIndex,
    pub members_start: u32,
    pub members_count: u32,
    pub public: bool,
}

/// A field, a variant, whose `type_index` is `TypeIndex::NONE` without payload, or a parameter.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Member {
    pub name: NameIndex,
    pub type_index: TypeIndex,
}

/// `const NAME: T = value;`
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Constant {
    pub value: u64,
    pub name: NameIndex,
    pub type_index: TypeIndex,
    pub format: IntegerFormat,
    pub public: bool,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FunctionKind {
    Main,
    Plain,
    /// `@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;`, R-057.
    CImport,
}

/// A function, its parameters `parameters[parameters_start..][..parameters_count]`, its body a list, `NONE` for the
/// `@c_import`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Function {
    pub name: NameIndex,
    pub parameters_start: u32,
    pub parameters_count: u32,
    pub return_type: TypeIndex,
    pub body: u32,
    pub kind: FunctionKind,
    pub public: bool,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DeclarationKind {
    Aggregate,
    Constant,
    Function,
    /// `const meta := scope "std/meta";`
    MetaImport,
}

/// One top level declaration in the order printed, `index` into its kind's table.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Declaration {
    pub kind: DeclarationKind,
    pub index: u32,
}

/// How an integer literal is spelled, R-262.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IntegerFormat {
    Decimal,
    /// Decimal with `_` between groups of three digits, `1_000_000`, so a value below 1000 prints as plain decimal.
    Grouped,
    Hexadecimal,
    Octal,
    Binary,
}

impl IntegerFormat {
    const ALL: [Self; 5] = [Self::Decimal, Self::Grouped, Self::Hexadecimal, Self::Octal, Self::Binary];
}

/// What a node is. Lists are `extra[list]`, the count, then the items.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NodeKind {
    /// An untyped literal taking its place's type, `first` and `second` the low and high words, `mark` its format.
    Integer,
    /// `T.(literal)`, a literal typed as `T`, R-044, laid out as `Integer`.
    IntegerTyped,
    /// `true` or `false`, an untyped boolean taking its place's type, R-115, `first` 1 or 0.
    Boolean,
    /// `b8.(true)`, a boolean literal typed as `b8`, R-044, laid out as `Boolean`.
    BooleanTyped,
    /// A string literal passed as `*u8`, R-106, `first` its text.
    Text,
    /// A parameter, local or payload binding by name, `first`.
    Binding,
    /// A constant, `first` its index.
    Constant,
    /// `first` and `second` the operands, in this order through `GreaterEqual`.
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
    LessEqual,
    Greater,
    GreaterEqual,
    /// `first` the function, `second` the argument list.
    Call,
    /// `first` the base, a struct or a pointer to one, `second` the member.
    Field,
    /// `*pointer`, `first` the pointer.
    Dereference,
    /// A pointer read where its pointee is wanted, R-283, printed as the pointer.
    PointerRead,
    /// `&place`, `first` the place.
    Address,
    /// `&mut place`.
    AddressMutable,
    /// `meta.element(pointer, index)`, `first` the pointer, `second` the index.
    Element,
    /// `T.(value)`, a widening of `first`, R-044, R-031.
    Convert,
    /// `switch` as a value, `first` the scrutinee, `second` the arms, each body ending in its value.
    SwitchValue,
    /// `block:label { ... value }`, `first` the label, `second` the body ending in its value, R-284.
    BlockValue,
    /// `let`, `first` the name, `second` the value, `mark` `LET_MUTABLE` and `LET_STATED`, the type the binding's.
    Let,
    /// `first` the place, `second` the value.
    Assign,
    /// A call as a statement, `first` the call.
    Evaluate,
    /// `first` the value or `NONE`.
    Return,
    /// `first` the label or `NONE`, `second` the value or `NONE`.
    Break,
    /// `first` the label or `NONE`.
    Continue,
    /// `first` the scrutinee, `second` the arms.
    Switch,
    /// `loop:label limit iterations limit { body }`, `first` the header `extra[first]` label, `extra[first + 1]`
    /// limit, `second` the body, whose first statement is the guard that breaks out.
    Loop,
    /// `block:label { body }`, `first` the label, `second` the body.
    Block,
    /// `case true`, `second` the body; `CaseFalse` and `CaseDefault` the same.
    CaseTrue,
    CaseFalse,
    /// `first` the literal's node, `second` the body.
    CaseInteger,
    /// `case .variant(binding)`, `first` the pattern `extra[first]` member, `extra[first + 1]` the binding or `NONE`
    /// for `_`, a variant without payload having no parentheses; `second` the body.
    CaseVariant,
    CaseDefault,
}

pub const LET_MUTABLE: u8 = 1;
pub const LET_STATED: u8 = 2;

/// One node of a function body.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Node {
    pub kind: NodeKind,
    pub mark: u8,
    pub type_index: TypeIndex,
    pub first: u32,
    pub second: u32,
}

const _: () = assert!(size_of::<Node>() == 16);
const _: () = assert!(size_of::<TypeEntry>() == 8);
const _: () = assert!(size_of::<Member>() == 8);
const _: () = assert!(size_of::<Declaration>() == 8);
const _: () = assert!(size_of::<Aggregate>() == 20);
const _: () = assert!(size_of::<Constant>() == 24);
const _: () = assert!(size_of::<Function>() == 24);
const _: () = assert!(size_of::<Binding>() == 16);
const _: () = assert!(size_of::<Target>() == 12);

/// Byte strings in one buffer, string `i` ending at `ends[i]`.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Strings {
    pub bytes: Vec<u8>,
    pub ends: Vec<u32>,
}

impl Strings {
    fn push(&mut self, text: &[u8]) -> u32 {
        self.bytes.extend_from_slice(text);
        self.ends.push(self.bytes.len() as u32);
        self.ends.len() as u32 - 1
    }

    pub fn get(&self, index: u32) -> Option<&[u8]> {
        let index = index as usize;
        let start = if index == 0 { 0 } else { *self.ends.get(index - 1)? as usize };
        let end = *self.ends.get(index)? as usize;
        self.bytes.get(start..end)
    }
}

/// A generated program: its source, the choice sequence that replays it, and the typed tree it prints. The tables
/// are open for the reducer to edit; the checked accessors and `program_print` report an id past its table.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Program {
    pub source: Vec<u8>,
    pub choices: Vec<u32>,
    /// The scope line's name, which is the file's stem, R-238.
    pub scope_name: NameIndex,
    pub names: Strings,
    pub texts: Strings,
    pub types: Vec<TypeEntry>,
    pub aggregates: Vec<Aggregate>,
    pub members: Vec<Member>,
    pub constants: Vec<Constant>,
    pub functions: Vec<Function>,
    pub parameters: Vec<Member>,
    pub declarations: Vec<Declaration>,
    pub nodes: Vec<Node>,
    pub extra: Vec<u32>,
}

impl Default for NameIndex {
    fn default() -> Self {
        Self(NONE)
    }
}

impl Program {
    /// Moves an `@c_import` that stands first behind the next declaration, since a mark there would read as the scope
    /// line's, R-238.
    fn c_import_sink(&mut self) {
        let is_import = |declaration: &Declaration| {
            declaration.kind == DeclarationKind::Function
                && self.functions[declaration.index as usize].kind == FunctionKind::CImport
        };
        if self.declarations.len() > 1 && is_import(&self.declarations[0]) {
            self.declarations.swap(0, 1);
        }
    }

    pub fn name(&self, name: NameIndex) -> Option<&[u8]> {
        self.names.get(name.0)
    }

    pub fn node(&self, node: u32) -> Option<Node> {
        self.nodes.get(node as usize).copied()
    }

    /// The items of the list at `extra[list]`.
    pub fn list(&self, list: u32) -> Option<&[u32]> {
        let start = list as usize + 1;
        let count = *self.extra.get(list as usize)? as usize;
        self.extra.get(start..start.checked_add(count)?)
    }

    pub fn type_entry(&self, type_index: TypeIndex) -> Option<TypeEntry> {
        self.types.get(type_index.0 as usize).copied()
    }

    pub fn aggregate_members(&self, aggregate: &Aggregate) -> Option<&[Member]> {
        let start = aggregate.members_start as usize;
        self.members.get(start..start.checked_add(aggregate.members_count as usize)?)
    }

    pub fn function_parameters(&self, function: &Function) -> Option<&[Member]> {
        let start = function.parameters_start as usize;
        self.parameters.get(start..start.checked_add(function.parameters_count as usize)?)
    }

    /// The scope name as text, for the file's name.
    pub fn scope_name_text(&self) -> Option<&str> {
        std::str::from_utf8(self.name(self.scope_name)?).ok()
    }

    /// A type the generator made; the generator's own ids are valid by construction.
    fn entry(&self, type_index: TypeIndex) -> TypeEntry {
        self.types[type_index.0 as usize]
    }

    fn is_struct(&self, type_index: TypeIndex) -> bool {
        type_index != TypeIndex::NONE && self.entry(type_index).kind == TypeKind::Struct
    }

    fn is_pointer(&self, type_index: TypeIndex) -> bool {
        matches!(self.entry(type_index).kind, TypeKind::Pointer | TypeKind::PointerMutable)
    }

    /// The pointee and whether the pointer writes, for a pointer type.
    fn pointee(&self, type_index: TypeIndex) -> Option<(TypeIndex, bool)> {
        let entry = self.entry(type_index);
        match entry.kind {
            TypeKind::Pointer => Some((TypeIndex(entry.target), false)),
            TypeKind::PointerMutable => Some((TypeIndex(entry.target), true)),
            _ => None,
        }
    }

    /// The aggregate of a struct or union type the generator made.
    fn aggregate_of(&self, type_index: TypeIndex) -> Aggregate {
        self.aggregates[self.entry(type_index).target as usize]
    }

    fn parameters_of(&self, function: &Function) -> &[Member] {
        let start = function.parameters_start as usize;
        &self.parameters[start..start + function.parameters_count as usize]
    }
}

// ------------------------------------------------------------------------------------------------------- generation

/// Builds the program of `seed`, its choices drawn and recorded.
pub fn program_generate(seed: Seed, options: &GenerateOptions) -> Program {
    let _span = harness::probe!("generate", seed.0);
    program_build(Chooser { source: ChoiceSource::Drawn(Random::from_seed(seed)), recorded: Vec::new() }, options)
}

/// Builds the program a choice sequence gives: a program's own `choices` give it back byte for byte, and any other
/// sequence, a shrunk one or fuzz input, gives a valid program of its own.
pub fn program_replay(choices: &[u32], options: &GenerateOptions) -> Program {
    let _span = harness::probe!("generate", choices.len() as u64);
    program_build(Chooser { source: ChoiceSource::Replayed(choices), recorded: Vec::new() }, options)
}

fn program_build(chooser: Chooser<'_>, options: &GenerateOptions) -> Program {
    let mut generator = Generator::new(chooser, *options);
    generator.declarations_generate();
    let mut program = generator.program;
    program.choices = generator.chooser.recorded;
    program.source = match program_print(&program) {
        Ok(source) => source,
        Err(malformed) => panic!("the generator built a malformed tree: {malformed}"),
    };
    let nodes = program.nodes.len() as u64;
    let bytes = program.source.len() as u64;
    harness::log!(Level::Debug, "generate.program", nodes, bytes);
    harness::counter!("generate.nodes", nodes);
    harness::counter!("generate.choices", program.choices.len() as u64);
    harness::counter!("generate.bytes", bytes);
    program
}

/// The parts of a form's name past which it ends.
const FORM_NAME_PARTS_MAX: u64 = 4;

/// What stands last in the name of a form being written.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FormNamePart {
    Word,
    Operand,
    Limit,
    Block,
}

/// The name of an operator that is a form, `(for:_ _ in _ {_})`, its words, holes, blocks, `limit` clause and body
/// behind a `:` in any order R-270 allows.
pub fn form_name_generate(random: &mut Random) -> String {
    const LEADING: &[&str] =
        &["retry", "if", "for", "for:_", "while", "while:_", "unroll", "unroll for", "tail", "with"];
    const WORDS: &[&str] = &["to", "otherwise", "else", "in", "with"];
    /// Behind `limit _` a name is the bound of the word `_`, R-067.
    const WORDS_RESERVED: &[&str] = &["else", "in", "with"];
    const OPERANDS: &[&str] = &["_", "_", "let _ := _", "_ and _", "_ and let _ := _", "not _", "_[_]"];
    let draw = |random: &mut Random, texts: &[&'static str]| texts[random.below(texts.len() as u64) as usize];
    let mut name = format!("({}", draw(random, LEADING));
    let mut last = FormNamePart::Word;
    let mut has_limit = false;
    let mut parts = 1 + random.below(FORM_NAME_PARTS_MAX);
    // A word stands before a hole or a block, never last.
    while parts > 0 || last == FormNamePart::Word {
        parts = parts.saturating_sub(1);
        let (text, part) = match last {
            FormNamePart::Word if random.below(4) == 0 => ("{_}", FormNamePart::Block),
            FormNamePart::Word => (draw(random, OPERANDS), FormNamePart::Operand),
            FormNamePart::Operand if !has_limit && random.below(4) == 0 => ("limit _", FormNamePart::Limit),
            FormNamePart::Operand | FormNamePart::Limit if random.below(3) == 0 => ("{_}", FormNamePart::Block),
            FormNamePart::Limit => (draw(random, WORDS_RESERVED), FormNamePart::Word),
            FormNamePart::Operand | FormNamePart::Block => (draw(random, WORDS), FormNamePart::Word),
        };
        has_limit |= part == FormNamePart::Limit;
        last = part;
        name += " ";
        name += text;
    }
    if last != FormNamePart::Block && name.ends_with(" _") && random.below(2) == 0 {
        name += ": _";
    }
    name + ")"
}

const SCOPE_WORDS: &[&str] = &["generated", "sample", "probe", "trial"];
const TYPE_WORDS: &[&str] = &["Reading", "Sensor", "Packet", "Cell", "Entry", "Frame", "Point", "Sample"];
const FIELD_WORDS: &[&str] = &["sensor", "value", "left", "right", "weight", "level", "flag", "depth"];
const VARIANT_WORDS: &[&str] = &["empty", "single", "pair", "circle", "square", "pending", "done"];
const CONSTANT_WORDS: &[&str] = &["LIMIT", "SCALE", "OFFSET", "BASE", "MASK", "STEP"];
const FUNCTION_WORDS: &[&str] = &["compute", "measure", "update", "scale", "combine", "select", "advance"];
const LOCAL_WORDS: &[&str] = &["total", "count", "index", "value", "sum", "offset", "width", "step", "item"];
const LABEL_WORDS: &[&str] = &["outer", "inner", "search", "retry", "scan", "found"];
const TEXT_WORDS: &[&str] = &["hello", "world", "nya", "first", "light", "value"];
const TEXT_WORDS_MAX: u32 = 3;
/// The largest `limit iterations` a loop states.
const LOOP_LIMIT_MAX: u32 = 16;
/// A place query's `root_depth_max` that lets a root of any block depth stand.
const ANY_DEPTH: u32 = u32::MAX;

#[derive(Clone, Copy, PartialEq, Eq)]
enum NameStyle {
    /// `total_3`
    Snake,
    /// `Reading3`
    Pascal,
    /// `LIMIT_3`
    Screaming,
}

/// A name visible in a body: a parameter, a local or a payload binding.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Binding {
    name: NameIndex,
    type_index: TypeIndex,
    /// The block depth of the block it lives in, parameters and the body's own locals at 0: a stack local's lifetime
    /// is its block, R-327.
    depth: u32,
    mutable: bool,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TargetKind {
    Loop,
    Block,
    /// A labelled block used as a value: `break label value;` leaves it, and nothing reaches past it.
    ValueBlock,
    /// A `switch` arm used as a value: nothing reaches past it.
    Barrier,
}

/// What a `break`, `continue` or `return` may leave.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Target {
    kind: TargetKind,
    label: NameIndex,
    type_index: TypeIndex,
}

/// What the last statement of a block may be.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ending {
    /// Any `return`, `break` or `continue` the block's place allows.
    Open,
    /// None: a body ending in its value or in the closing `return`, or an arm whose siblings all left.
    Closed,
    /// Only `break label;` of the labelled block itself, so the block never leaves its parent.
    OwnBreak(NameIndex),
}

/// The root of a place: the binding itself, its pointee, or `meta.element` of it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RootKind {
    Value,
    Pointee,
    Element,
}

#[derive(Clone, Copy)]
struct Root {
    binding: u32,
    kind: RootKind,
}

const ROOT_KINDS: u32 = 3;

impl Root {
    /// Root `index` of all, `ROOT_KINDS` per binding.
    fn from_index(index: u32) -> Self {
        let kind = [RootKind::Value, RootKind::Pointee, RootKind::Element][(index % ROOT_KINDS) as usize];
        Self { binding: index / ROOT_KINDS, kind }
    }
}

/// The place a query asks for: of `target`, or of any type when `NONE`, written through, or taken `&`, its root a
/// binding of a block depth up to `root_depth_max`.
#[derive(Clone, Copy)]
struct PlaceQuery {
    target: TypeIndex,
    mutable: bool,
    addressable: bool,
    element_allowed: bool,
    root_depth_max: u32,
}

impl PlaceQuery {
    /// A read of a place of `target`, rooted anywhere.
    fn read(target: TypeIndex, element_allowed: bool) -> Self {
        Self { target, mutable: false, addressable: false, element_allowed, root_depth_max: ANY_DEPTH }
    }
}

/// An expression's node and whether it has a type of its own: an untyped integer or boolean literal takes its place's
/// type, R-261, R-115, and a pointer read, R-283, is a `T` only where a `T` is wanted, so neither may give a `:=` its
/// type or stand beside an operand without one.
#[derive(Clone, Copy)]
struct Expression {
    node: u32,
    own_type: bool,
}

#[derive(Clone, Copy)]
enum ScalarForm {
    Literal,
    TypedLiteral,
    Constant,
    Place,
    PointerRead,
    Operator,
    Compare,
    Call,
    Widen,
}

#[derive(Clone, Copy)]
enum PointerForm {
    Binding,
    Element,
    Address,
    AddressMutable,
    Text,
}

#[derive(Clone, Copy)]
enum StatementForm {
    Let,
    LetCopy,
    LetPointer,
    Assign,
    Call,
    Write,
    Switch,
    Loop,
    Block,
    LetSwitch,
    LetBlock,
    Terminator,
}

#[derive(Clone, Copy)]
enum TerminatorForm {
    Return,
    Break,
    BreakLabel,
    BreakValue,
    Continue,
    ContinueLabel,
}

#[derive(Clone, Copy)]
enum ScrutineeForm {
    Boolean,
    Integer,
    Union,
}

#[derive(Clone, Copy)]
enum LiteralForm {
    Zero,
    One,
    Small,
    Maximum,
    Any,
}

struct Generator<'replay> {
    chooser: Chooser<'replay>,
    options: GenerateOptions,
    program: Program,
    /// Items of the lists being built, innermost last: a finished list moves its own from here into `extra`.
    scratch: Vec<u32>,
    /// Patterns of the switches being built, innermost last.
    patterns: Vec<u64>,
    /// The indices one `draw` picks among.
    candidates: Vec<u32>,
    /// The variants a union `switch` has not covered yet.
    variants: Vec<u32>,
    /// Per aggregate, `reach_words` words of one bit per type a field path from it reaches.
    reach: Vec<u64>,
    reach_words: usize,
    bindings: Vec<Binding>,
    targets: Vec<Target>,
    function: u32,
    block_depth: u32,
    meta_imported: bool,
    write_function: u32,
    name_count: u32,
    name_buffer: Vec<u8>,
}

impl<'replay> Generator<'replay> {
    fn new(chooser: Chooser<'replay>, options: GenerateOptions) -> Self {
        let mut program = Program::default();
        program.types.extend(SCALARS.iter().map(|&(kind, bits, _)| TypeEntry { kind, bits, target: 0 }));
        Self {
            chooser,
            options,
            program,
            scratch: Vec::new(),
            patterns: Vec::new(),
            candidates: Vec::new(),
            variants: Vec::new(),
            reach: Vec::new(),
            reach_words: 0,
            bindings: Vec::new(),
            targets: Vec::new(),
            function: 0,
            block_depth: 0,
            meta_imported: false,
            write_function: NONE,
            name_count: 0,
            name_buffer: Vec::new(),
        }
    }

    fn choose(&mut self, count: u32) -> u32 {
        self.chooser.choose(count)
    }

    fn choose_up_to(&mut self, maximum: u32) -> u32 {
        self.chooser.choose(maximum.saturating_add(1))
    }

    /// A fresh name: a drawn word and the running count, so no two names of a program are equal, none is a reserved
    /// word, R-122, and none is `main`, `meta` or `write`.
    fn name_fresh(&mut self, words: &[&str], style: NameStyle) -> NameIndex {
        let word = words[self.choose(words.len() as u32) as usize];
        self.name_count += 1;
        self.name_buffer.clear();
        match style {
            NameStyle::Snake | NameStyle::Pascal => self.name_buffer.extend_from_slice(word.as_bytes()),
            NameStyle::Screaming => self.name_buffer.extend(word.bytes().map(|byte| byte.to_ascii_uppercase())),
        }
        if style != NameStyle::Pascal {
            self.name_buffer.push(b'_');
        }
        digits_push(&mut self.name_buffer, u64::from(self.name_count), 10, false);
        NameIndex(self.program.names.push(&self.name_buffer))
    }

    fn name_fixed(&mut self, text: &str) -> NameIndex {
        NameIndex(self.program.names.push(text.as_bytes()))
    }

    fn node_push(&mut self, kind: NodeKind, type_index: TypeIndex, first: u32, second: u32) -> u32 {
        self.node_push_marked(kind, 0, type_index, first, second)
    }

    fn node_push_marked(&mut self, kind: NodeKind, mark: u8, type_index: TypeIndex, first: u32, second: u32) -> u32 {
        self.program.nodes.push(Node { kind, mark, type_index, first, second });
        self.program.nodes.len() as u32 - 1
    }

    fn extra_push(&mut self, words: &[u32]) -> u32 {
        let start = self.program.extra.len() as u32;
        self.program.extra.extend_from_slice(words);
        start
    }

    /// Moves the scratch items from `marker` on into a list.
    fn list_finish(&mut self, marker: usize) -> u32 {
        let start = self.program.extra.len() as u32;
        self.program.extra.push((self.scratch.len() - marker) as u32);
        self.program.extra.extend(self.scratch.drain(marker..));
        start
    }

    fn pointer_type(&mut self, pointee: TypeIndex, mutable: bool) -> TypeIndex {
        let kind = if mutable { TypeKind::PointerMutable } else { TypeKind::Pointer };
        let entry = TypeEntry { kind, bits: 64, target: pointee.0 };
        if let Some(found) = self.program.types.iter().position(|&known| known == entry) {
            return TypeIndex(found as u32);
        }
        self.program.types.push(entry);
        TypeIndex(self.program.types.len() as u32 - 1)
    }

    fn scalar_draw(&mut self) -> TypeIndex {
        TypeIndex(self.choose(SCALARS.len() as u32))
    }

    /// Whether a place at expression depth `depth` may step through `meta.element`, which nests one deeper.
    fn element_allowed(&self, depth: u32) -> bool {
        self.meta_imported && depth < self.options.expression_depth_max
    }

    fn integer_draw(&mut self) -> TypeIndex {
        TypeIndex(self.choose(INTEGER_COUNT))
    }

    fn public_draw(&mut self) -> bool {
        self.chooser.pick(&[(false, 3), (true, 1)])
    }

    // -------------------------------------------------------------------------------------------- declarations

    fn declarations_generate(&mut self) {
        self.program.scope_name = self.name_fresh(SCOPE_WORDS, NameStyle::Snake);
        self.aggregates_generate();
        self.reach_compute();
        self.constants_generate();
        self.meta_imported = self.chooser.happens();
        self.signatures_generate();
        for function in 0..self.program.functions.len() as u32 {
            if self.program.functions[function as usize].kind != FunctionKind::CImport {
                self.body_generate(function);
            }
        }
        self.declarations_order();
    }

    fn aggregates_generate(&mut self) {
        let count = if self.options.members_max == 0 { 0 } else { self.choose_up_to(self.options.aggregates_max) };
        for index in 0..count {
            let is_struct = !self.chooser.happens();
            let name = self.name_fresh(TYPE_WORDS, NameStyle::Pascal);
            let kind = if is_struct { TypeKind::Struct } else { TypeKind::Union };
            self.program.types.push(TypeEntry { kind, bits: 0, target: index });
            let type_index = TypeIndex(self.program.types.len() as u32 - 1);
            let members_start = self.program.members.len() as u32;
            let members_count = self.choose(self.options.members_max) + 1;
            for _ in 0..members_count {
                let words = if is_struct { FIELD_WORDS } else { VARIANT_WORDS };
                let member_name = self.name_fresh(words, NameStyle::Snake);
                let payload = is_struct || self.chooser.pick(&[(false, 2), (true, 3)]);
                let member_type = match (payload, index > 0 && self.chooser.pick(&[(false, 4), (true, 1)])) {
                    (false, _) => TypeIndex::NONE,
                    (true, false) => self.scalar_draw(),
                    (true, true) => {
                        let pick = self.choose(index) as usize;
                        self.program.aggregates[pick].type_index
                    }
                };
                self.program.members.push(Member { name: member_name, type_index: member_type });
            }
            let public = self.public_draw();
            self.program.aggregates.push(Aggregate { name, type_index, members_start, members_count, public });
        }
    }

    /// Which types a field path from each struct reaches, one bit per type made so far, scalars and aggregates: a
    /// member names only an aggregate declared before its own, so one pass in order fills every row from rows done.
    fn reach_compute(&mut self) {
        self.reach_words = self.program.types.len().div_ceil(64);
        self.reach.clear();
        self.reach.resize(self.reach_words * self.program.aggregates.len(), 0);
        for index in 0..self.program.aggregates.len() {
            let aggregate = self.program.aggregates[index];
            if self.program.entry(aggregate.type_index).kind != TypeKind::Struct {
                continue;
            }
            let row = index * self.reach_words;
            for offset in 0..aggregate.members_count {
                let field = self.program.members[(aggregate.members_start + offset) as usize].type_index;
                self.reach[row + field.0 as usize / 64] |= 1 << (field.0 % 64);
                if self.program.is_struct(field) {
                    let inner = self.program.entry(field).target as usize * self.reach_words;
                    for word in 0..self.reach_words {
                        self.reach[row + word] |= self.reach[inner + word];
                    }
                }
            }
        }
    }

    /// Whether a field path from a value of `from` reaches a place of `target`, one field at least.
    fn struct_reaches(&self, from: TypeIndex, target: TypeIndex) -> bool {
        let word = target.0 as usize / 64;
        if !self.program.is_struct(from) || word >= self.reach_words {
            return false;
        }
        let row = self.program.entry(from).target as usize * self.reach_words;
        self.reach[row + word] & (1 << (target.0 % 64)) != 0
    }

    fn constants_generate(&mut self) {
        for _ in 0..self.choose_up_to(self.options.constants_max) {
            let name = self.name_fresh(CONSTANT_WORDS, NameStyle::Screaming);
            let type_index = self.scalar_draw();
            let value = if type_index == TypeIndex::B8 {
                u64::from(self.chooser.happens())
            } else {
                self.literal_draw(type_index)
            };
            let format = self.format_draw();
            let public = self.public_draw();
            self.program.constants.push(Constant { value, name, type_index, format, public });
        }
    }

    fn signatures_generate(&mut self) {
        let name = self.name_fixed("main");
        let public = self.public_draw();
        self.function_push(name, 0, TypeIndex::NONE, FunctionKind::Main, public);
        for _ in 0..self.choose_up_to(self.options.functions_max) {
            let name = self.name_fresh(FUNCTION_WORDS, NameStyle::Snake);
            let parameters_start = self.program.parameters.len() as u32;
            let parameters_count = self.choose_up_to(self.options.parameters_max);
            for _ in 0..parameters_count {
                let parameter_name = self.name_fresh(LOCAL_WORDS, NameStyle::Snake);
                let type_index = self.parameter_type_draw();
                self.program.parameters.push(Member { name: parameter_name, type_index });
            }
            let return_type =
                if self.chooser.pick(&[(false, 1), (true, 2)]) { self.scalar_draw() } else { TypeIndex::NONE };
            let public = self.public_draw();
            self.function_push(name, parameters_start, return_type, FunctionKind::Plain, public);
        }
        if self.chooser.happens() {
            self.write_declare();
        }
    }

    /// A function whose parameters are those pushed from `parameters_start` on, its body made later.
    fn function_push(
        &mut self,
        name: NameIndex,
        parameters_start: u32,
        return_type: TypeIndex,
        kind: FunctionKind,
        public: bool,
    ) {
        let parameters_count = self.program.parameters.len() as u32 - parameters_start;
        let function = Function { name, parameters_start, parameters_count, return_type, body: NONE, kind, public };
        self.program.functions.push(function);
    }

    /// A scalar, or a pointer to a scalar, struct or union: P1a builds no struct or union value, R-102 waiting for P3,
    /// so only a pointer brings one into a body.
    fn parameter_type_draw(&mut self) -> TypeIndex {
        let aggregates = self.program.aggregates.len() as u32;
        let pointee = if aggregates > 0 && self.chooser.happens() {
            let pick = self.choose(aggregates) as usize;
            self.program.aggregates[pick].type_index
        } else {
            self.scalar_draw()
        };
        match self.chooser.pick(&[(None, 4), (Some(false), 1), (Some(true), 1)]) {
            None if pointee.0 < SCALARS.len() as u32 => pointee,
            None | Some(false) => self.pointer_type(pointee, false),
            Some(true) => self.pointer_type(pointee, true),
        }
    }

    fn write_declare(&mut self) {
        let name = self.name_fixed("write");
        let parameters_start = self.program.parameters.len() as u32;
        let bytes_type = self.pointer_type(TypeIndex::U8, false);
        for (text, type_index) in [("descriptor", TypeIndex::S32), ("bytes", bytes_type), ("count", TypeIndex::U64)] {
            let parameter_name = self.name_fixed(text);
            self.program.parameters.push(Member { name: parameter_name, type_index });
        }
        self.write_function = self.program.functions.len() as u32;
        self.function_push(name, parameters_start, TypeIndex::S64, FunctionKind::CImport, false);
    }

    /// Draws the printed order, R-198 letting a declaration use what stands below it. Choice 0 keeps the order
    /// declared. The `@c_import` never stands first, where a mark would read as the scope line's, R-238.
    fn declarations_order(&mut self) {
        let counts = [
            (DeclarationKind::Aggregate, self.program.aggregates.len()),
            (DeclarationKind::Constant, self.program.constants.len()),
            (DeclarationKind::MetaImport, usize::from(self.meta_imported)),
            (DeclarationKind::Function, self.program.functions.len()),
        ];
        let mut pending: Vec<Declaration> = counts
            .into_iter()
            .flat_map(|(kind, count)| (0..count as u32).map(move |index| Declaration { kind, index }))
            .collect();
        while !pending.is_empty() {
            let pick = self.choose(pending.len() as u32) as usize;
            self.program.declarations.push(pending.remove(pick));
        }
        self.program.c_import_sink();
    }

    // --------------------------------------------------------------------------------------------------- bodies

    fn body_generate(&mut self, function: u32) {
        self.function = function;
        let entry = self.program.functions[function as usize];
        self.bindings.clear();
        self.targets.clear();
        self.block_depth = 0;
        for index in 0..entry.parameters_count {
            let parameter = self.program.parameters[(entry.parameters_start + index) as usize];
            self.bindings.push(Binding {
                name: parameter.name,
                type_index: parameter.type_index,
                depth: 0,
                mutable: false,
            });
        }
        let marker = self.scratch.len();
        self.statements_generate(Ending::Closed);
        if entry.return_type != TypeIndex::NONE {
            let value = self.scalar_generate(entry.return_type, 0, false).node;
            let node = self.node_push(NodeKind::Return, TypeIndex::NONE, value, NONE);
            self.scratch.push(node);
        }
        let body = self.list_finish(marker);
        self.program.functions[function as usize].body = body;
    }

    /// Up to `statements_max` statements into the scratch list, a terminator only last; whether one ended them.
    fn statements_generate(&mut self, ending: Ending) -> bool {
        let count = self.choose_up_to(self.options.statements_max);
        for position in 0..count {
            let last = position + 1 == count;
            let (node, terminates) = self.statement_generate(if last { ending } else { Ending::Closed });
            self.scratch.push(node);
            if terminates {
                return true;
            }
        }
        false
    }

    /// A block's statements in a scope of their own, as a list, and whether a terminator ended them.
    fn block_generate(&mut self, ending: Ending) -> (u32, bool) {
        let bindings = self.bindings.len();
        let marker = self.scratch.len();
        self.block_depth += 1;
        let terminates = self.statements_generate(ending);
        self.block_depth -= 1;
        self.bindings.truncate(bindings);
        (self.list_finish(marker), terminates)
    }

    /// A body ending in a value of `type_index`, which nothing inside leaves but `break label value;` of its own block.
    fn value_body_generate(&mut self, type_index: TypeIndex) -> u32 {
        let bindings = self.bindings.len();
        let marker = self.scratch.len();
        self.block_depth += 1;
        self.statements_generate(Ending::Closed);
        let tail = self.scalar_generate(type_index, 0, false).node;
        self.scratch.push(tail);
        self.block_depth -= 1;
        self.bindings.truncate(bindings);
        self.list_finish(marker)
    }

    fn statement_generate(&mut self, ending: Ending) -> (u32, bool) {
        let nested = if self.block_depth < self.options.block_depth_max { 1 } else { 0 };
        let terminator = match ending {
            Ending::Open => self.terminator_available(),
            Ending::Closed => false,
            Ending::OwnBreak(_) => true,
        };
        let any = PlaceQuery::read(TypeIndex::NONE, false);
        let copyable = (0..self.program.aggregates.len()).any(|index| {
            let target = self.program.aggregates[index].type_index;
            self.place_exists(PlaceQuery { target, ..any })
        });
        let pointable = self.place_exists(PlaceQuery { addressable: true, ..any })
            || self.bindings.iter().any(|binding| self.program.is_pointer(binding.type_index));
        let assignable = self.place_exists(PlaceQuery { mutable: true, ..any });
        let calls = self.options.expression_depth_max > 0;
        let callable = calls && self.callable_exists(TypeIndex::NONE);
        let form = self.chooser.pick(&[
            (StatementForm::Let, 6),
            (StatementForm::LetCopy, u32::from(copyable)),
            (StatementForm::LetPointer, u32::from(pointable)),
            (StatementForm::Assign, 3 * u32::from(assignable)),
            (StatementForm::Call, 2 * u32::from(callable)),
            (StatementForm::Write, u32::from(calls && self.write_function != NONE)),
            (StatementForm::Switch, 2 * nested),
            (StatementForm::Loop, nested),
            (StatementForm::Block, nested),
            (StatementForm::LetSwitch, nested),
            (StatementForm::LetBlock, nested),
            (StatementForm::Terminator, 2 * u32::from(terminator)),
        ]);
        match form {
            StatementForm::Let => {
                let type_index = self.scalar_draw();
                let value = self.scalar_generate(type_index, 0, false);
                (self.let_finish(type_index, value), false)
            }
            StatementForm::LetCopy => (self.let_copy_generate(), false),
            StatementForm::LetPointer => (self.let_pointer_generate(), false),
            StatementForm::Assign => (self.assign_generate(), false),
            StatementForm::Call => {
                let call = self.call_generate(TypeIndex::NONE, 0);
                (self.node_push(NodeKind::Evaluate, TypeIndex::NONE, call, NONE), false)
            }
            StatementForm::Write => (self.write_generate(), false),
            StatementForm::Switch => (self.switch_generate(TypeIndex::NONE), false),
            StatementForm::Loop => (self.loop_generate(), false),
            StatementForm::Block => (self.block_statement_generate(), false),
            StatementForm::LetSwitch => {
                let type_index = self.scalar_draw();
                let value = self.switch_generate(type_index);
                (self.let_finish(type_index, Expression { node: value, own_type: false }), false)
            }
            StatementForm::LetBlock => {
                let type_index = self.scalar_draw();
                let value = self.block_value_generate(type_index);
                (self.let_finish(type_index, Expression { node: value, own_type: false }), false)
            }
            StatementForm::Terminator => (self.terminator_generate(ending), true),
        }
    }

    /// `let` binding a value: `:=` infers the value's own type, R-210, so a value without one, an untyped literal, a
    /// pointer read or a `switch` or block whose arms give the value, states the binding's type.
    fn let_finish(&mut self, type_index: TypeIndex, value: Expression) -> u32 {
        let mutable = self.chooser.pick(&[(false, 2), (true, 1)]);
        let stated = !value.own_type || self.chooser.happens();
        let name = self.name_fresh(LOCAL_WORDS, NameStyle::Snake);
        let mark = if mutable { LET_MUTABLE } else { 0 } | if stated { LET_STATED } else { 0 };
        let node = self.node_push_marked(NodeKind::Let, mark, type_index, name.0, value.node);
        self.bindings.push(Binding { name, type_index, depth: self.block_depth, mutable });
        node
    }

    /// `let copy: Reading = *reading;`: a struct or union copied out of a place.
    fn let_copy_generate(&mut self) -> u32 {
        let element_allowed = self.element_allowed(0);
        let aggregate = self.draw(self.program.aggregates.len(), |generator, index| {
            let target = generator.program.aggregates[index as usize].type_index;
            generator.place_exists(PlaceQuery::read(target, element_allowed))
        });
        let type_index = self.program.aggregates[aggregate as usize].type_index;
        let place = self.place_generate(PlaceQuery::read(type_index, element_allowed)).0;
        self.let_finish(type_index, Expression { node: place, own_type: true })
    }

    /// `let pointer := &place;`, `&mut place;` or a copy of a pointer binding.
    fn let_pointer_generate(&mut self) -> u32 {
        let any = PlaceQuery { addressable: true, ..PlaceQuery::read(TypeIndex::NONE, self.element_allowed(0)) };
        let pointers = self.bindings.iter().any(|binding| self.program.is_pointer(binding.type_index));
        let form = self.chooser.pick(&[
            (PointerForm::Address, u32::from(self.place_exists(any))),
            (PointerForm::AddressMutable, u32::from(self.place_exists(PlaceQuery { mutable: true, ..any }))),
            (PointerForm::Binding, u32::from(pointers)),
        ]);
        let (node, type_index) = match form {
            PointerForm::Binding => {
                let drawn = self.draw(self.bindings.len(), |generator, index| {
                    generator.program.is_pointer(generator.bindings[index as usize].type_index)
                });
                self.binding_push(drawn)
            }
            _ => {
                let mutable = matches!(form, PointerForm::AddressMutable);
                let (place, pointee, _) = self.place_generate(PlaceQuery { mutable, ..any });
                let pointer = self.pointer_type(pointee, mutable);
                let kind = if mutable { NodeKind::AddressMutable } else { NodeKind::Address };
                (self.node_push(kind, pointer, place, NONE), pointer)
            }
        };
        self.let_finish(type_index, Expression { node, own_type: true })
    }

    /// `place = value;` into a place written through `let mut` or `*mut`, R-047; the place is evaluated first, R-326.
    /// A pointer stored there points only at what outlives the place's root binding, R-327.
    fn assign_generate(&mut self) -> u32 {
        let query = PlaceQuery { mutable: true, ..PlaceQuery::read(TypeIndex::NONE, self.element_allowed(0)) };
        let (place, type_index, root_depth) = self.place_generate(query);
        let value = self.value_generate(type_index, 0, root_depth);
        self.node_push(NodeKind::Assign, TypeIndex::NONE, place, value)
    }

    /// `write(1, "text\n", count);` through the `@c_import`, the text's byte count exact.
    fn write_generate(&mut self) -> u32 {
        let (text, count) = self.text_draw(true);
        let bytes_type = self.pointer_type(TypeIndex::U8, false);
        let marker = self.scratch.len();
        let descriptor = self.node_push(NodeKind::Integer, TypeIndex::S32, 1, 0);
        let bytes = self.node_push(NodeKind::Text, bytes_type, text, NONE);
        let count = self.node_push(NodeKind::Integer, TypeIndex::U64, count, 0);
        self.scratch.extend([descriptor, bytes, count]);
        let arguments = self.list_finish(marker);
        let call = self.node_push(NodeKind::Call, TypeIndex::S64, self.write_function, arguments);
        self.node_push(NodeKind::Evaluate, TypeIndex::NONE, call, NONE)
    }

    /// A string literal of words, R-106, and its byte count, a `\n` escape ending it when `line`.
    fn text_draw(&mut self, line: bool) -> (u32, u32) {
        self.name_buffer.clear();
        for index in 0..self.choose(TEXT_WORDS_MAX) + 1 {
            if index > 0 {
                self.name_buffer.push(b' ');
            }
            let word = TEXT_WORDS[self.choose(TEXT_WORDS.len() as u32) as usize];
            self.name_buffer.extend_from_slice(word.as_bytes());
        }
        let count = self.name_buffer.len() as u32 + u32::from(line);
        if line {
            self.name_buffer.extend_from_slice(b"\\n");
        }
        (self.program.texts.push(&self.name_buffer), count)
    }

    // ------------------------------------------------------------------------------------------- control flow

    /// A `switch` over a `b8`, an integer or a union, R-046, R-211, covering every value: a statement when
    /// `value_type` is `NONE`, else a value whose arms end in one, R-061. Not every arm of a statement leaves, so the
    /// statement after it is reached. The scrutinee has a type of its own, since a `switch` wants none, R-283.
    fn switch_generate(&mut self, value_type: TypeIndex) -> u32 {
        let unions = (0..self.program.aggregates.len() as u32).any(|index| self.union_place_exists(index));
        let form = self.chooser.pick(&[
            (ScrutineeForm::Boolean, 3),
            (ScrutineeForm::Integer, 3),
            (ScrutineeForm::Union, 2 * u32::from(unions)),
        ]);
        let patterns = self.patterns.len();
        let scrutinee = match form {
            ScrutineeForm::Boolean => {
                let scrutinee = self.scalar_generate(TypeIndex::B8, 0, true).node;
                let first = self.chooser.happens();
                self.patterns.extend([u64::from(first), u64::from(!first)]);
                scrutinee
            }
            ScrutineeForm::Integer => {
                let type_index = self.integer_draw();
                let scrutinee = self.scalar_generate(type_index, 0, true).node;
                let count = self.choose_up_to(cases_distinct_max(type_index, self.options.cases_max));
                for _ in 0..count {
                    let mut value = self.literal_draw(type_index);
                    while self.patterns[patterns..].contains(&value) {
                        value = if value == type_max(type_index) { 0 } else { value + 1 };
                    }
                    self.patterns.push(value);
                }
                scrutinee
            }
            ScrutineeForm::Union => {
                let drawn = self.draw(self.program.aggregates.len(), Self::union_place_exists);
                let type_index = self.program.aggregates[drawn as usize].type_index;
                let scrutinee = self.place_generate(PlaceQuery::read(type_index, self.element_allowed(0))).0;
                let aggregate = self.program.aggregate_of(type_index);
                let variants_count = aggregate.members_count;
                let covered = if variants_count > 1 && self.chooser.happens() {
                    self.choose(variants_count - 1) + 1
                } else {
                    variants_count
                };
                let mut variants = std::mem::take(&mut self.variants);
                variants.clear();
                variants.extend(0..variants_count);
                for _ in 0..covered {
                    let pick = self.choose(variants.len() as u32) as usize;
                    self.patterns.push(u64::from(aggregate.members_start + variants.remove(pick)));
                }
                self.variants = variants;
                if covered < variants_count {
                    self.patterns.push(u64::MAX);
                }
                scrutinee
            }
        };
        let own = self.patterns.len() - patterns;
        let arm_count = own + usize::from(matches!(form, ScrutineeForm::Integer));
        let arms_marker = self.scratch.len();
        let mut all_left = true;
        for position in 0..arm_count {
            let pattern = if position < own { self.patterns[patterns + position] } else { u64::MAX };
            let kind = match form {
                ScrutineeForm::Boolean if pattern == 1 => NodeKind::CaseTrue,
                ScrutineeForm::Boolean => NodeKind::CaseFalse,
                ScrutineeForm::Integer if position < own => NodeKind::CaseInteger,
                ScrutineeForm::Union if pattern != u64::MAX => NodeKind::CaseVariant,
                _ => NodeKind::CaseDefault,
            };
            let bindings = self.bindings.len();
            let first = match kind {
                NodeKind::CaseInteger => {
                    let type_index = self.program.nodes[scrutinee as usize].type_index;
                    let format = self.format_draw();
                    self.node_push_marked(
                        NodeKind::Integer,
                        format as u8,
                        type_index,
                        pattern as u32,
                        (pattern >> 32) as u32,
                    )
                }
                NodeKind::CaseVariant => {
                    let member = self.program.members[pattern as usize];
                    let binding =
                        if member.type_index == TypeIndex::NONE || !self.chooser.pick(&[(true, 3), (false, 1)]) {
                            NONE
                        } else {
                            let name = self.name_fresh(LOCAL_WORDS, NameStyle::Snake);
                            let depth = self.block_depth + 1;
                            self.bindings.push(Binding { name, type_index: member.type_index, depth, mutable: false });
                            name.0
                        };
                    self.extra_push(&[pattern as u32, binding])
                }
                _ => NONE,
            };
            let body = if value_type == TypeIndex::NONE {
                let last = position + 1 == arm_count;
                let ending = if last && all_left { Ending::Closed } else { Ending::Open };
                let (body, left) = self.block_generate(ending);
                all_left &= left;
                body
            } else {
                self.targets.push(Target { kind: TargetKind::Barrier, label: NameIndex(NONE), type_index: value_type });
                let body = self.value_body_generate(value_type);
                self.targets.pop();
                body
            };
            self.bindings.truncate(bindings);
            let arm = self.node_push(kind, TypeIndex::NONE, first, body);
            self.scratch.push(arm);
        }
        self.patterns.truncate(patterns);
        let arms = self.list_finish(arms_marker);
        let kind = if value_type == TypeIndex::NONE { NodeKind::Switch } else { NodeKind::SwitchValue };
        self.node_push(kind, value_type, scrutinee, arms)
    }

    /// `loop:label limit iterations N { guard; body }`, R-067, R-284, `N` an untyped literal or a `u64` constant, the
    /// forms R-067 shows, small enough that every loop ends soon; the guard `switch` leaves it, so the loop is left and
    /// never `noreturn`, R-060.
    fn loop_generate(&mut self) -> u32 {
        let label =
            if self.chooser.happens() { self.name_fresh(LABEL_WORDS, NameStyle::Snake) } else { NameIndex(NONE) };
        let bounded = |generator: &Self, index: u32| {
            let constant = generator.program.constants[index as usize];
            constant.type_index == TypeIndex::U64 && constant.value <= u64::from(LOOP_LIMIT_MAX)
        };
        let constants = (0..self.program.constants.len() as u32).any(|index| bounded(self, index));
        let limit = if constants && self.chooser.pick(&[(false, 3), (true, 1)]) {
            let drawn = self.draw(self.program.constants.len(), bounded);
            self.node_push(NodeKind::Constant, TypeIndex::U64, drawn, NONE)
        } else {
            let value = self.choose(LOOP_LIMIT_MAX) + 1;
            self.node_push(NodeKind::Integer, TypeIndex::U64, value, 0)
        };
        let header = self.extra_push(&[label.0, limit]);
        let bindings = self.bindings.len();
        let marker = self.scratch.len();
        self.block_depth += 1;
        let condition = self.scalar_generate(TypeIndex::B8, 0, true).node;
        let leave = self.node_push(NodeKind::Break, TypeIndex::NONE, NONE, NONE);
        let leave_marker = self.scratch.len();
        self.scratch.push(leave);
        let leave_body = self.list_finish(leave_marker);
        let stay_body = self.list_finish(self.scratch.len());
        let leave_arm = self.node_push(NodeKind::CaseTrue, TypeIndex::NONE, NONE, leave_body);
        let stay_arm = self.node_push(NodeKind::CaseFalse, TypeIndex::NONE, NONE, stay_body);
        let arms_marker = self.scratch.len();
        self.scratch.extend([leave_arm, stay_arm]);
        let arms = self.list_finish(arms_marker);
        let guard = self.node_push(NodeKind::Switch, TypeIndex::NONE, condition, arms);
        self.scratch.push(guard);
        self.targets.push(Target { kind: TargetKind::Loop, label, type_index: TypeIndex::NONE });
        self.statements_generate(Ending::Open);
        self.targets.pop();
        self.block_depth -= 1;
        self.bindings.truncate(bindings);
        let body = self.list_finish(marker);
        self.node_push(NodeKind::Loop, TypeIndex::NONE, header, body)
    }

    /// `block:label { ... }`, R-284, ending at most in its own `break`.
    fn block_statement_generate(&mut self) -> u32 {
        let label = self.name_fresh(LABEL_WORDS, NameStyle::Snake);
        self.targets.push(Target { kind: TargetKind::Block, label, type_index: TypeIndex::NONE });
        let (body, _) = self.block_generate(Ending::OwnBreak(label));
        self.targets.pop();
        self.node_push(NodeKind::Block, TypeIndex::NONE, label.0, body)
    }

    /// `block:label { ...; value }` as a value, R-284, which `break label value;` may leave early.
    fn block_value_generate(&mut self, type_index: TypeIndex) -> u32 {
        let label = self.name_fresh(LABEL_WORDS, NameStyle::Snake);
        self.targets.push(Target { kind: TargetKind::ValueBlock, label, type_index });
        let body = self.value_body_generate(type_index);
        self.targets.pop();
        self.node_push(NodeKind::BlockValue, type_index, label.0, body)
    }

    /// Where the targets a terminator here may leave begin: past a value `switch`'s arm, which nothing leaves, and at
    /// a value block, which only `break label value;` leaves.
    fn targets_visible_start(&self) -> usize {
        match self
            .targets
            .iter()
            .rposition(|target| matches!(target.kind, TargetKind::ValueBlock | TargetKind::Barrier))
        {
            Some(index) if self.targets[index].kind == TargetKind::Barrier => index + 1,
            Some(index) => index,
            None => 0,
        }
    }

    fn targets_visible(&self, accept: fn(&Target) -> bool) -> bool {
        self.targets[self.targets_visible_start()..].iter().any(accept)
    }

    /// The label of a visible target `accept` takes.
    fn target_draw(&mut self, accept: fn(&Target) -> bool) -> u32 {
        let start = self.targets_visible_start();
        let drawn = self.draw(self.targets.len(), |generator, index| {
            index as usize >= start && accept(&generator.targets[index as usize])
        });
        self.targets[drawn as usize].label.0
    }

    fn return_allowed(&self) -> bool {
        !self.targets.iter().any(|target| matches!(target.kind, TargetKind::ValueBlock | TargetKind::Barrier))
    }

    fn terminator_available(&self) -> bool {
        self.return_allowed() || self.targets_visible_start() < self.targets.len()
    }

    fn terminator_generate(&mut self, ending: Ending) -> u32 {
        if let Ending::OwnBreak(label) = ending {
            return self.node_push(NodeKind::Break, TypeIndex::NONE, label.0, NONE);
        }
        let is_loop: fn(&Target) -> bool = |target| target.kind == TargetKind::Loop;
        let is_labelled: fn(&Target) -> bool =
            |target| target.label.0 != NONE && matches!(target.kind, TargetKind::Loop | TargetKind::Block);
        let is_value: fn(&Target) -> bool = |target| target.kind == TargetKind::ValueBlock;
        let is_labelled_loop: fn(&Target) -> bool = |target| target.label.0 != NONE && target.kind == TargetKind::Loop;
        let loops = u32::from(self.targets_visible(is_loop));
        let form = self.chooser.pick(&[
            (TerminatorForm::Return, 3 * u32::from(self.return_allowed())),
            (TerminatorForm::Break, 2 * loops),
            (TerminatorForm::BreakLabel, u32::from(self.targets_visible(is_labelled))),
            (TerminatorForm::BreakValue, 2 * u32::from(self.targets_visible(is_value))),
            (TerminatorForm::Continue, loops),
            (TerminatorForm::ContinueLabel, u32::from(self.targets_visible(is_labelled_loop))),
        ]);
        let (kind, label, value) = match form {
            TerminatorForm::Return => {
                let return_type = self.program.functions[self.function as usize].return_type;
                let value = if return_type == TypeIndex::NONE {
                    NONE
                } else {
                    self.scalar_generate(return_type, 0, false).node
                };
                (NodeKind::Return, value, NONE)
            }
            TerminatorForm::Break => (NodeKind::Break, NONE, NONE),
            TerminatorForm::BreakLabel => (NodeKind::Break, self.target_draw(is_labelled), NONE),
            TerminatorForm::BreakValue => {
                let block = self.targets[self.targets_visible_start()];
                assert!(block.kind == TargetKind::ValueBlock, "a value `break` leaves the value block it stands in");
                (NodeKind::Break, block.label.0, self.scalar_generate(block.type_index, 0, false).node)
            }
            TerminatorForm::Continue => (NodeKind::Continue, NONE, NONE),
            TerminatorForm::ContinueLabel => (NodeKind::Continue, self.target_draw(is_labelled_loop), NONE),
        };
        self.node_push(kind, TypeIndex::NONE, label, value)
    }

    // ---------------------------------------------------------------------------------------------- expressions

    /// A value of any generated type; a struct, union or pointer only where one is producible, as every caller checks.
    /// A pointer's target outlives a root of block depth `root_depth_max`.
    fn value_generate(&mut self, type_index: TypeIndex, depth: u32, root_depth_max: u32) -> u32 {
        if type_index.0 < SCALARS.len() as u32 {
            return self.scalar_generate(type_index, depth, false).node;
        }
        if self.program.is_pointer(type_index) {
            return self.pointer_generate(type_index, depth, root_depth_max);
        }
        self.place_generate(PlaceQuery::read(type_index, self.element_allowed(depth))).0
    }

    /// Whether a value of `type_index` can be built from what the body sees, for an argument, rooted anywhere.
    fn value_producible(&self, type_index: TypeIndex) -> bool {
        if type_index.0 < SCALARS.len() as u32 {
            return true;
        }
        match self.program.pointee(type_index) {
            Some((pointee, mutable)) => {
                self.bindings.iter().any(|binding| binding.type_index == type_index)
                    || (pointee == TypeIndex::U8 && !mutable)
                    || self.place_exists(PlaceQuery { mutable, addressable: true, ..PlaceQuery::read(pointee, false) })
            }
            None => self.place_exists(PlaceQuery::read(type_index, false)),
        }
    }

    /// A scalar of `type_index`; `plain` asks for one with a type of its own, neither an untyped literal nor a pointer
    /// read.
    fn scalar_generate(&mut self, type_index: TypeIndex, depth: u32, plain: bool) -> Expression {
        let boolean = type_index == TypeIndex::B8;
        let weight = |integer: u32, boolean_weight: u32| if boolean { boolean_weight } else { integer };
        let compound = u32::from(depth < self.options.expression_depth_max);
        let query = PlaceQuery::read(type_index, self.element_allowed(depth));
        let constants = u32::from(self.constant_exists(type_index));
        let places = u32::from(self.place_exists(query));
        let pointers = (0..self.bindings.len() as u32).any(|index| self.binding_points_to(index, type_index));
        let narrower = u32::from(widenings(type_index).next().is_some());
        let callable = u32::from(compound == 1 && self.callable_exists(type_index));
        let form = self.chooser.pick(&[
            (ScalarForm::TypedLiteral, 1),
            (ScalarForm::Literal, weight(4, 3) * u32::from(!plain)),
            (ScalarForm::Constant, weight(3, 2) * constants),
            (ScalarForm::Place, weight(3, 2) * places),
            (ScalarForm::PointerRead, u32::from(pointers && !plain)),
            (ScalarForm::Operator, weight(3, 0) * compound),
            (ScalarForm::Compare, weight(0, 5) * compound),
            (ScalarForm::Call, weight(2, 1) * callable),
            (ScalarForm::Widen, compound * narrower),
        ]);
        let node = match form {
            ScalarForm::Literal | ScalarForm::TypedLiteral => {
                let typed = matches!(form, ScalarForm::TypedLiteral);
                let node = if boolean {
                    let value = u32::from(self.chooser.happens());
                    let kind = if typed { NodeKind::BooleanTyped } else { NodeKind::Boolean };
                    self.node_push(kind, TypeIndex::B8, value, 0)
                } else {
                    let value = self.literal_draw(type_index);
                    let format = self.format_draw();
                    let kind = if typed { NodeKind::IntegerTyped } else { NodeKind::Integer };
                    self.node_push_marked(kind, format as u8, type_index, value as u32, (value >> 32) as u32)
                };
                return Expression { node, own_type: typed };
            }
            ScalarForm::Constant => self.constant_generate(type_index),
            ScalarForm::Place => self.place_generate(query).0,
            ScalarForm::PointerRead => {
                return Expression { node: self.pointer_read_generate(type_index), own_type: false };
            }
            ScalarForm::Operator => {
                let unsigned = self.program.entry(type_index).kind == TypeKind::Unsigned;
                let operators = if unsigned { &OPERATORS_UNSIGNED[..] } else { &OPERATORS_UNSIGNED[..3] };
                let operator = operators[self.choose(operators.len() as u32) as usize];
                self.operation_generate(operator, type_index, type_index, depth)
            }
            ScalarForm::Compare => {
                let integers = self.chooser.pick(&[(true, 4), (false, 1)]);
                let operand_type = if integers { self.integer_draw() } else { TypeIndex::B8 };
                let comparisons = if integers { &COMPARISONS[..] } else { &COMPARISONS[..2] };
                let operator = comparisons[self.choose(comparisons.len() as u32) as usize];
                self.operation_generate(operator, TypeIndex::B8, operand_type, depth)
            }
            ScalarForm::Call => self.call_generate(type_index, depth),
            ScalarForm::Widen => {
                let source =
                    TypeIndex(self.draw(INTEGER_COUNT as usize, |_, source| {
                        widenings(type_index).any(|found| found.0 == source)
                    }));
                let operand = self.scalar_generate(source, depth + 1, true).node;
                self.node_push(NodeKind::Convert, type_index, operand, NONE)
            }
        };
        Expression { node, own_type: true }
    }

    /// `left operator right` of `result_type` over operands of `operand_type`. The expected type never flows through
    /// an operator, so one operand has a type of its own.
    fn operation_generate(
        &mut self,
        operator: NodeKind,
        result_type: TypeIndex,
        operand_type: TypeIndex,
        depth: u32,
    ) -> u32 {
        let left = self.scalar_generate(operand_type, depth + 1, false);
        let right = self.scalar_generate(operand_type, depth + 1, !left.own_type);
        self.node_push(operator, result_type, left.node, right.node)
    }

    fn constant_exists(&self, type_index: TypeIndex) -> bool {
        self.program.constants.iter().any(|constant| constant.type_index == type_index)
    }

    fn constant_generate(&mut self, type_index: TypeIndex) -> u32 {
        let drawn = self.draw(self.program.constants.len(), |generator, index| {
            generator.program.constants[index as usize].type_index == type_index
        });
        self.node_push(NodeKind::Constant, type_index, drawn, NONE)
    }

    /// Whether binding `index` is a `*T` or `*mut T` of the pointee `T`.
    fn binding_points_to(&self, index: u32, pointee: TypeIndex) -> bool {
        self.program.pointee(self.bindings[index as usize].type_index).is_some_and(|(found, _)| found == pointee)
    }

    /// Binding `index`'s node and type.
    fn binding_push(&mut self, index: u32) -> (u32, TypeIndex) {
        let binding = self.bindings[index as usize];
        (self.node_push(NodeKind::Binding, binding.type_index, binding.name.0, NONE), binding.type_index)
    }

    /// A pointer binding read as its pointee where the pointee is wanted, R-283.
    fn pointer_read_generate(&mut self, pointee: TypeIndex) -> u32 {
        let drawn = self.draw(self.bindings.len(), |generator, index| generator.binding_points_to(index, pointee));
        let (pointer, _) = self.binding_push(drawn);
        self.node_push(NodeKind::PointerRead, pointee, pointer, NONE)
    }

    /// `meta.element`'s index: 0, the one element of every pointer here, whose provenance is one local, one
    /// parameter's target or one string constant, R-327; any other index is illegal behaviour, R-325.
    fn element_index_push(&mut self) -> u32 {
        let format = self.format_draw();
        self.node_push_marked(NodeKind::Integer, format as u8, TypeIndex::U64, 0, 0)
    }

    /// A pointer of exactly `type_index`, its target outliving a root of block depth `root_depth_max`: a binding,
    /// `meta.element` of one, `&place`, or a string literal as `*u8`.
    fn pointer_generate(&mut self, type_index: TypeIndex, depth: u32, root_depth_max: u32) -> u32 {
        let Some((pointee, mutable)) = self.program.pointee(type_index) else {
            unreachable!("a pointer is generated only for a pointer type")
        };
        let copyable = |generator: &Self, index: u32| {
            let binding = generator.bindings[index as usize];
            binding.type_index == type_index && binding.depth <= root_depth_max
        };
        let bindings = (0..self.bindings.len() as u32).any(|index| copyable(self, index));
        let query = PlaceQuery {
            mutable,
            addressable: true,
            root_depth_max,
            ..PlaceQuery::read(pointee, self.element_allowed(depth))
        };
        let form = self.chooser.pick(&[
            (PointerForm::Binding, 3 * u32::from(bindings)),
            (PointerForm::Element, u32::from(bindings && self.element_allowed(depth))),
            (PointerForm::Address, 3 * u32::from(self.place_exists(query))),
            (PointerForm::Text, u32::from(pointee == TypeIndex::U8 && !mutable)),
        ]);
        match form {
            PointerForm::Binding | PointerForm::Element => {
                let drawn = self.draw(self.bindings.len(), copyable);
                let (pointer, _) = self.binding_push(drawn);
                if matches!(form, PointerForm::Binding) {
                    return pointer;
                }
                let index = self.element_index_push();
                self.node_push(NodeKind::Element, type_index, pointer, index)
            }
            PointerForm::Address | PointerForm::AddressMutable => {
                let place = self.place_generate(query).0;
                let kind = if mutable { NodeKind::AddressMutable } else { NodeKind::Address };
                self.node_push(kind, type_index, place, NONE)
            }
            PointerForm::Text => {
                let (text, _) = self.text_draw(false);
                self.node_push(NodeKind::Text, type_index, text, NONE)
            }
        }
    }

    /// Whether a call here may name `function`: one below the current one in the declared order, so no call cycle
    /// forms, R-054, returning `return_type` unless it is `NONE`, every parameter producible here.
    fn callable(&self, function: u32, return_type: TypeIndex) -> bool {
        let entry = self.program.functions[function as usize];
        function > self.function
            && entry.kind == FunctionKind::Plain
            && (return_type == TypeIndex::NONE || entry.return_type == return_type)
            && self.program.parameters_of(&entry).iter().all(|parameter| self.value_producible(parameter.type_index))
    }

    fn callable_exists(&self, return_type: TypeIndex) -> bool {
        (0..self.program.functions.len() as u32).any(|function| self.callable(function, return_type))
    }

    /// A call of a callable function, arguments in parameter order, R-326.
    fn call_generate(&mut self, return_type: TypeIndex, depth: u32) -> u32 {
        let function =
            self.draw(self.program.functions.len(), |generator, function| generator.callable(function, return_type));
        let entry = self.program.functions[function as usize];
        let marker = self.scratch.len();
        for index in 0..entry.parameters_count {
            let parameter = self.program.parameters[(entry.parameters_start + index) as usize];
            let argument = self.value_generate(parameter.type_index, depth + 1, ANY_DEPTH);
            self.scratch.push(argument);
        }
        let arguments = self.list_finish(marker);
        self.node_push(NodeKind::Call, entry.return_type, function, arguments)
    }

    // --------------------------------------------------------------------------------------------------- places

    /// Whether `root` gives a place the query wants: the root itself or a field path from it, R-113.
    fn root_fits(&self, root: Root, query: PlaceQuery) -> bool {
        let binding = self.bindings[root.binding as usize];
        if binding.depth > query.root_depth_max {
            return false;
        }
        let (root_type, mutable, whole) = match root.kind {
            RootKind::Value => (binding.type_index, binding.mutable, self.value_whole(root, query)),
            RootKind::Pointee | RootKind::Element => {
                let Some((pointee, writes)) = self.program.pointee(binding.type_index) else { return false };
                if root.kind == RootKind::Element && !query.element_allowed {
                    return false;
                }
                (pointee, writes, root.kind == RootKind::Pointee && self.pointee_whole(pointee, query))
            }
        };
        if query.mutable && !mutable {
            return false;
        }
        if query.target == TypeIndex::NONE {
            return whole || self.program.is_struct(root_type);
        }
        (whole && root_type == query.target) || self.struct_reaches(root_type, query.target)
    }

    /// Whether the query takes a binding itself: any but the address `&pointer`, whose type `**T` begins with one
    /// symbol run, `**`, that names no operator, R-257, where `&mut pointer` has the type `*mut *T`.
    fn value_whole(&self, root: Root, query: PlaceQuery) -> bool {
        let binding = self.bindings[root.binding as usize];
        !query.addressable || query.mutable || !self.program.is_pointer(binding.type_index)
    }

    /// Whether the query takes a pointer's whole pointee: a read, a write, or `&mut *pointer`, `&*` being one symbol
    /// run. A pointer is never written through a pointer, since what the place it reaches must outlive, R-327, is
    /// not its root binding's depth.
    fn pointee_whole(&self, pointee: TypeIndex, query: PlaceQuery) -> bool {
        if query.addressable { query.mutable } else { !query.mutable || !self.program.is_pointer(pointee) }
    }

    fn place_exists(&self, query: PlaceQuery) -> bool {
        (0..self.bindings.len() as u32 * ROOT_KINDS).any(|root| self.root_fits(Root::from_index(root), query))
    }

    fn root_draw(&mut self, query: PlaceQuery) -> Root {
        let roots = self.bindings.len() * ROOT_KINDS as usize;
        Root::from_index(self.draw(roots, |generator, root| generator.root_fits(Root::from_index(root), query)))
    }

    /// The root's first node: the binding, `*binding` for a whole pointee, or `meta.element(binding, 0)`.
    fn root_node(&mut self, root: Root, whole: bool) -> (u32, TypeIndex) {
        let binding = self.bindings[root.binding as usize];
        let node = self.node_push(NodeKind::Binding, binding.type_index, binding.name.0, NONE);
        let pointee = self.program.pointee(binding.type_index).map_or(binding.type_index, |(pointee, _)| pointee);
        match root.kind {
            RootKind::Value => (node, binding.type_index),
            RootKind::Pointee if whole => (self.node_push(NodeKind::Dereference, pointee, node, NONE), pointee),
            RootKind::Pointee => (node, pointee),
            RootKind::Element => {
                let index = self.element_index_push();
                (self.node_push(NodeKind::Element, binding.type_index, node, index), pointee)
            }
        }
    }

    fn field_push(&mut self, base: u32, member: u32) -> (u32, TypeIndex) {
        let type_index = self.program.members[member as usize].type_index;
        (self.node_push(NodeKind::Field, type_index, base, member), type_index)
    }

    /// A place the query allows, which the caller knows exists, its type and its root binding's block depth: exactly
    /// the query's target, or with no target any field path the root allows, drawn to stop anywhere it may.
    fn place_generate(&mut self, query: PlaceQuery) -> (u32, TypeIndex, u32) {
        let root = self.root_draw(query);
        let binding = self.bindings[root.binding as usize];
        let pointee = self.program.pointee(binding.type_index).map_or(binding.type_index, |(pointee, _)| pointee);
        let any = query.target == TypeIndex::NONE;
        let whole = root.kind == RootKind::Pointee
            && self.pointee_whole(pointee, query)
            && if any { !self.program.is_struct(pointee) || !self.chooser.happens() } else { pointee == query.target };
        let (mut node, mut current) = self.root_node(root, whole);
        let mut can_stop = whole || (root.kind == RootKind::Value && self.value_whole(root, query));
        while !whole
            && if any {
                self.program.is_struct(current) && !(can_stop && !self.chooser.happens())
            } else {
                current != query.target
            }
        {
            let aggregate = self.program.aggregate_of(current);
            let offset = if any {
                self.choose(aggregate.members_count)
            } else {
                self.draw(aggregate.members_count as usize, |generator, offset| {
                    let member = generator.program.members[(aggregate.members_start + offset) as usize];
                    member.type_index == query.target || generator.struct_reaches(member.type_index, query.target)
                })
            };
            (node, current) = self.field_push(node, aggregate.members_start + offset);
            can_stop = true;
        }
        (node, current, binding.depth)
    }

    fn union_place_exists(&self, index: u32) -> bool {
        let type_index = self.program.aggregates[index as usize].type_index;
        self.program.entry(type_index).kind == TypeKind::Union && self.place_exists(PlaceQuery::read(type_index, false))
    }

    /// One of `0..count` that `accept` takes, drawn among them. Every caller has checked that one exists, so finding
    /// none is a generator bug, which fails here at its source.
    fn draw(&mut self, count: usize, accept: impl Fn(&Self, u32) -> bool) -> u32 {
        let mut candidates = std::mem::take(&mut self.candidates);
        candidates.clear();
        candidates.extend((0..count as u32).filter(|&index| accept(self, index)));
        assert!(!candidates.is_empty(), "a draw finds none of the candidates its caller checked for");
        let drawn = candidates[self.choose(candidates.len() as u32) as usize];
        self.candidates = candidates;
        drawn
    }

    // ------------------------------------------------------------------------------------------------- literals

    /// A value of `type_index`'s range, mostly small: 0, 1, below 16, the maximum, or any.
    fn literal_draw(&mut self, type_index: TypeIndex) -> u64 {
        let maximum = type_max(type_index);
        match self.chooser.pick(&[
            (LiteralForm::Zero, 2),
            (LiteralForm::One, 2),
            (LiteralForm::Small, 4),
            (LiteralForm::Maximum, 1),
            (LiteralForm::Any, 1),
        ]) {
            LiteralForm::Zero => 0,
            LiteralForm::One => 1,
            LiteralForm::Small => u64::from(self.choose(14) + 2),
            LiteralForm::Maximum => maximum,
            LiteralForm::Any => {
                let value = u64::from(self.chooser.word()) << 32 | u64::from(self.chooser.word());
                if maximum == u64::MAX { value } else { value % (maximum + 1) }
            }
        }
    }

    fn format_draw(&mut self) -> IntegerFormat {
        self.chooser.pick(&[
            (IntegerFormat::Decimal, 6),
            (IntegerFormat::Grouped, 1),
            (IntegerFormat::Hexadecimal, 1),
            (IntegerFormat::Octal, 1),
            (IntegerFormat::Binary, 1),
        ])
    }
}

const OPERATORS_UNSIGNED: [NodeKind; 8] = [
    NodeKind::Add,
    NodeKind::Subtract,
    NodeKind::Multiply,
    NodeKind::Divide,
    NodeKind::Remainder,
    NodeKind::BitAnd,
    NodeKind::BitOr,
    NodeKind::BitXor,
];
const COMPARISONS: [NodeKind; 6] = [
    NodeKind::Equal,
    NodeKind::NotEqual,
    NodeKind::Less,
    NodeKind::LessEqual,
    NodeKind::Greater,
    NodeKind::GreaterEqual,
];

/// The largest value of an integer scalar, 1 for `b8`.
pub fn type_max(type_index: TypeIndex) -> u64 {
    match SCALARS.get(type_index.0 as usize) {
        Some(&(TypeKind::Unsigned, bits, _)) => u64::MAX >> (64 - u32::from(bits)),
        Some(&(TypeKind::Signed, bits, _)) => u64::MAX >> (65 - u32::from(bits)),
        _ => 1,
    }
}

/// The most integer `case` arms one `switch` over `type_index` holds: its distinct values `0..=type_max`, at most
/// `cases_max`, counted in `u64` so no bound overflows.
fn cases_distinct_max(type_index: TypeIndex, cases_max: u32) -> u32 {
    type_max(type_index).saturating_add(1).min(u64::from(cases_max)) as u32
}

/// The integer scalars that widen into `type_index`, R-031: narrower ones of its signedness, and narrower unsigned
/// ones into a signed type.
pub fn widenings(type_index: TypeIndex) -> impl Iterator<Item = TypeIndex> {
    let target = SCALARS.get(type_index.0 as usize).copied();
    (0..INTEGER_COUNT).map(TypeIndex).filter(move |&source| {
        let (source_kind, source_bits, _) = SCALARS[source.0 as usize];
        match target {
            Some((TypeKind::Unsigned, bits, _)) => source_kind == TypeKind::Unsigned && source_bits < bits,
            Some((TypeKind::Signed, bits, _)) => source_bits < bits,
            _ => false,
        }
    })
}

/// Appends `value`'s digits in `radix`, 2 to 16, upper case, with `_` between groups of three when `grouped`.
fn digits_push(out: &mut Vec<u8>, value: u64, radix: u64, grouped: bool) {
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    let mut reversed = [0; u64::BITS as usize];
    let mut count = 0;
    let mut rest = value;
    loop {
        reversed[count] = DIGITS[(rest % radix) as usize];
        count += 1;
        rest /= radix;
        if rest == 0 {
            break;
        }
    }
    for position in (0..count).rev() {
        out.push(reversed[position]);
        if grouped && position > 0 && position % 3 == 0 {
            out.push(b'_');
        }
    }
}

// ---------------------------------------------------------------------------------------------------------- printing

/// Why a tree does not print: an id past its table, a node of a kind its place cannot hold, or nesting deeper than the
/// tree has nodes and types, which only a cycle gives.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Malformed {
    Missing { table: &'static str, index: u32 },
    Misplaced { node: u32 },
    Cycle { node: u32 },
}

impl std::fmt::Display for Malformed {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing { table, index } => write!(formatter, "no {table} {index}"),
            Self::Misplaced { node } => write!(formatter, "node {node} stands where its kind cannot"),
            Self::Cycle { node } => write!(formatter, "a cycle through node {node}"),
        }
    }
}

/// The tree as nya source in `nya format`'s layout: four spaces a level, a blank line between declarations, a chain of
/// one operator, operands of operators parenthesized, as P1a's parser reads them. A tree the reducer edited may name
/// an id its tables lack, which is reported, never read.
pub fn program_print(program: &Program) -> Result<Vec<u8>, Malformed> {
    let nesting_max = program.nodes.len() + program.types.len() + 1;
    let mut printer = Printer { program, out: Vec::new(), indent: 0, nesting: 0, nesting_max };
    printer.text(b"scope ");
    printer.name(program.scope_name.0)?;
    printer.text(b";\n");
    for declaration in &program.declarations {
        printer.text(b"\n");
        printer.declaration_write(*declaration)?;
    }
    Ok(printer.out)
}

struct Printer<'program> {
    program: &'program Program,
    out: Vec<u8>,
    indent: u32,
    /// Statements, expressions and types being written, innermost last, to bound a cycle.
    nesting: usize,
    nesting_max: usize,
}

/// Entry `index` of `table`, or the report of its absence.
fn entry_get<Entry: Copy>(table: &[Entry], name: &'static str, index: u32) -> Result<Entry, Malformed> {
    table.get(index as usize).copied().ok_or(Malformed::Missing { table: name, index })
}

impl<'program> Printer<'program> {
    fn text(&mut self, text: &[u8]) {
        self.out.extend_from_slice(text);
    }

    fn name(&mut self, name: u32) -> Result<(), Malformed> {
        let program = self.program;
        let text = program.names.get(name).ok_or(Malformed::Missing { table: "name", index: name })?;
        self.text(text);
        Ok(())
    }

    fn node(&self, node: u32) -> Result<Node, Malformed> {
        entry_get(&self.program.nodes, "node", node)
    }

    fn list(&self, list: u32) -> Result<&'program [u32], Malformed> {
        let program = self.program;
        program.list(list).ok_or(Malformed::Missing { table: "list", index: list })
    }

    /// Runs `write` one level deeper, failing past the deepest nesting a tree without a cycle has.
    fn nested(&mut self, node: u32, write: impl FnOnce(&mut Self) -> Result<(), Malformed>) -> Result<(), Malformed> {
        if self.nesting >= self.nesting_max {
            return Err(Malformed::Cycle { node });
        }
        self.nesting += 1;
        let result = write(self);
        self.nesting -= 1;
        result
    }

    fn line_start(&mut self) {
        for _ in 0..self.indent {
            self.text(b"    ");
        }
    }

    fn type_write(&mut self, type_index: TypeIndex) -> Result<(), Malformed> {
        let program = self.program;
        let entry = entry_get(&program.types, "type", type_index.0)?;
        self.nested(type_index.0, |printer| match entry.kind {
            TypeKind::Unsigned | TypeKind::Signed | TypeKind::Boolean => {
                let scalar = entry_get(&SCALARS, "scalar", type_index.0)?;
                printer.text(scalar.2.as_bytes());
                Ok(())
            }
            TypeKind::Struct | TypeKind::Union => {
                printer.name(entry_get(&program.aggregates, "aggregate", entry.target)?.name.0)
            }
            TypeKind::Pointer => {
                printer.text(b"*");
                printer.type_write(TypeIndex(entry.target))
            }
            TypeKind::PointerMutable => {
                printer.text(b"*mut ");
                printer.type_write(TypeIndex(entry.target))
            }
        })
    }

    fn public_write(&mut self, public: bool) {
        if public {
            self.text(b"pub ");
        }
    }

    fn declaration_write(&mut self, declaration: Declaration) -> Result<(), Malformed> {
        let program = self.program;
        match declaration.kind {
            DeclarationKind::Aggregate => {
                let aggregate = entry_get(&program.aggregates, "aggregate", declaration.index)?;
                self.public_write(aggregate.public);
                self.text(b"const ");
                self.name(aggregate.name.0)?;
                let kind = entry_get(&program.types, "type", aggregate.type_index.0)?.kind;
                self.text(if kind == TypeKind::Struct { b" := struct {\n" } else { b" := union {\n" });
                let members = program
                    .aggregate_members(&aggregate)
                    .ok_or(Malformed::Missing { table: "member", index: aggregate.members_start })?;
                for member in members {
                    self.text(b"    ");
                    self.name(member.name.0)?;
                    if member.type_index != TypeIndex::NONE {
                        self.text(b": ");
                        self.type_write(member.type_index)?;
                    }
                    self.text(b";\n");
                }
                self.text(b"};\n");
            }
            DeclarationKind::Constant => {
                let constant = entry_get(&program.constants, "constant", declaration.index)?;
                self.public_write(constant.public);
                self.text(b"const ");
                self.name(constant.name.0)?;
                self.text(b": ");
                self.type_write(constant.type_index)?;
                self.text(b" = ");
                if constant.type_index == TypeIndex::B8 {
                    self.text(if constant.value == 1 { b"true" } else { b"false" });
                } else {
                    self.literal_write(constant.value, constant.format);
                }
                self.text(b";\n");
            }
            DeclarationKind::MetaImport => self.text(b"const meta := scope \"std/meta\";\n"),
            DeclarationKind::Function => {
                let function = entry_get(&program.functions, "function", declaration.index)?;
                if function.kind == FunctionKind::CImport {
                    self.text(b"@c_import const ");
                    self.name(function.name.0)?;
                    self.text(b": ");
                    self.signature_write(&function)?;
                    self.text(b";\n");
                    return Ok(());
                }
                self.public_write(function.public);
                self.text(b"const ");
                self.name(function.name.0)?;
                self.text(b" := ");
                self.signature_write(&function)?;
                self.text(b" ");
                self.block_write(function.body, false)?;
                self.text(b";\n");
            }
        }
        Ok(())
    }

    fn signature_write(&mut self, function: &Function) -> Result<(), Malformed> {
        let program = self.program;
        let parameters = program
            .function_parameters(function)
            .ok_or(Malformed::Missing { table: "parameter", index: function.parameters_start })?;
        self.text(b"fn(");
        for (index, parameter) in parameters.iter().enumerate() {
            if index > 0 {
                self.text(b", ");
            }
            self.name(parameter.name.0)?;
            self.text(b": ");
            self.type_write(parameter.type_index)?;
        }
        self.text(b")");
        if function.return_type != TypeIndex::NONE {
            self.text(b" -> ");
            self.type_write(function.return_type)?;
        }
        Ok(())
    }

    /// `{ ... }`, its last item a bare value when `tail`, R-050, R-284; an empty block is `{}`.
    fn block_write(&mut self, list: u32, tail: bool) -> Result<(), Malformed> {
        let items = self.list(list)?;
        if items.is_empty() {
            self.text(b"{}");
            return Ok(());
        }
        self.text(b"{\n");
        self.indent += 1;
        for (position, &item) in items.iter().enumerate() {
            self.line_start();
            if tail && position + 1 == items.len() {
                self.expression_write(item)?;
            } else {
                self.statement_write(item)?;
            }
            self.text(b"\n");
        }
        self.indent -= 1;
        self.line_start();
        self.text(b"}");
        Ok(())
    }

    fn label_write(&mut self, label: u32) -> Result<(), Malformed> {
        if label != NONE {
            self.text(b" ");
            self.name(label)?;
        }
        Ok(())
    }

    fn statement_write(&mut self, node: u32) -> Result<(), Malformed> {
        let entry = self.node(node)?;
        self.nested(node, |printer| printer.statement_kind_write(node, entry))
    }

    fn statement_kind_write(&mut self, node: u32, entry: Node) -> Result<(), Malformed> {
        let program = self.program;
        match entry.kind {
            NodeKind::Let => {
                self.text(if entry.mark & LET_MUTABLE != 0 { b"let mut " } else { b"let " });
                self.name(entry.first)?;
                if entry.mark & LET_STATED != 0 {
                    self.text(b": ");
                    self.type_write(entry.type_index)?;
                    self.text(b" = ");
                } else {
                    self.text(b" := ");
                }
                self.expression_write(entry.second)?;
                self.text(b";");
            }
            NodeKind::Assign => {
                self.expression_write(entry.first)?;
                self.text(b" = ");
                self.expression_write(entry.second)?;
                self.text(b";");
            }
            NodeKind::Evaluate => {
                self.expression_write(entry.first)?;
                self.text(b";");
            }
            NodeKind::Return => {
                self.text(b"return");
                if entry.first != NONE {
                    self.text(b" ");
                    self.expression_write(entry.first)?;
                }
                self.text(b";");
            }
            NodeKind::Break | NodeKind::Continue => {
                self.text(if entry.kind == NodeKind::Break { b"break" } else { b"continue" });
                self.label_write(entry.first)?;
                if entry.kind == NodeKind::Break && entry.second != NONE {
                    self.text(b" ");
                    self.expression_write(entry.second)?;
                }
                self.text(b";");
            }
            NodeKind::Switch => match self.leaving_guard(entry.second)?.filter(|_| node.is_multiple_of(2)) {
                // Every other guard that only leaves is the `if` whose expansion is this `switch`, R-275.
                Some(leave) => {
                    self.text(b"if ");
                    self.expression_write(entry.first)?;
                    self.text(b": ");
                    self.statement_write(leave)?;
                }
                None => {
                    self.text(b"switch ");
                    self.expression_write(entry.first)?;
                    self.text(b" ");
                    self.arms_write(entry.second, false)?;
                }
            },
            NodeKind::Loop => {
                let label = entry_get(&program.extra, "extra", entry.first)?;
                let limit = entry_get(&program.extra, "extra", entry.first.saturating_add(1))?;
                self.text(b"loop");
                if label != NONE {
                    self.text(b":");
                    self.name(label)?;
                }
                self.text(b" limit iterations ");
                self.expression_write(limit)?;
                self.text(b" ");
                self.block_write(entry.second, false)?;
            }
            NodeKind::Block => {
                self.text(b"block:");
                self.name(entry.first)?;
                self.text(b" ");
                self.block_write(entry.second, false)?;
            }
            _ => return Err(Malformed::Misplaced { node }),
        }
        Ok(())
    }

    /// The one statement of `case true: { return; }; case false: {};`, where it leaves.
    fn leaving_guard(&self, arms: u32) -> Result<Option<u32>, Malformed> {
        let &[leave_arm, stay_arm] = self.list(arms)? else { return Ok(None) };
        let (leave, stay) = (self.node(leave_arm)?, self.node(stay_arm)?);
        let is_guard = leave.kind == NodeKind::CaseTrue && stay.kind == NodeKind::CaseFalse;
        let (&[statement], []) = (self.list(leave.second)?, self.list(stay.second)?) else { return Ok(None) };
        let leaves = matches!(self.node(statement)?.kind, NodeKind::Return | NodeKind::Break | NodeKind::Continue);
        Ok((is_guard && leaves).then_some(statement))
    }

    fn arms_write(&mut self, arms: u32, tail: bool) -> Result<(), Malformed> {
        let program = self.program;
        self.text(b"{\n");
        self.indent += 1;
        for &arm in self.list(arms)? {
            let entry = self.node(arm)?;
            self.line_start();
            self.text(b"case ");
            // Every other arm that can name its whole value does, and every other body of one item stands without braces.
            let names_whole = matches!(entry.kind, NodeKind::CaseInteger | NodeKind::CaseVariant) && arm % 2 == 0;
            if names_whole {
                self.text(format!("whole{arm} @ ").as_bytes());
            }
            match entry.kind {
                NodeKind::CaseTrue => self.text(b"true"),
                NodeKind::CaseFalse => self.text(b"false"),
                NodeKind::CaseInteger => self.expression_write(entry.first)?,
                NodeKind::CaseVariant => {
                    let member_index = entry_get(&program.extra, "extra", entry.first)?;
                    let binding = entry_get(&program.extra, "extra", entry.first.saturating_add(1))?;
                    let member = entry_get(&program.members, "member", member_index)?;
                    self.text(b".");
                    self.name(member.name.0)?;
                    if member.type_index != TypeIndex::NONE {
                        self.text(b"(");
                        if binding == NONE {
                            self.text(b"_");
                        } else {
                            self.name(binding)?;
                        }
                        self.text(b")");
                    }
                }
                NodeKind::CaseDefault => self.text(b"_"),
                _ => return Err(Malformed::Misplaced { node: arm }),
            }
            self.text(b": ");
            match self.list(entry.second)? {
                &[item] if tail && arm % 3 == 0 => self.expression_write(item)?,
                _ => self.block_write(entry.second, tail)?,
            }
            self.text(b";\n");
        }
        self.indent -= 1;
        self.line_start();
        self.text(b"}");
        Ok(())
    }

    fn literal_write(&mut self, value: u64, format: IntegerFormat) {
        let (prefix, radix): (&[u8], u64) = match format {
            IntegerFormat::Decimal | IntegerFormat::Grouped => (b"", 10),
            IntegerFormat::Hexadecimal => (b"0x", 16),
            IntegerFormat::Octal => (b"0o", 8),
            IntegerFormat::Binary => (b"0b", 2),
        };
        self.text(prefix);
        digits_push(&mut self.out, value, radix, format == IntegerFormat::Grouped);
    }

    /// An integer node's literal in the format its mark names.
    fn integer_write(&mut self, node: u32, entry: Node) -> Result<(), Malformed> {
        let format = IntegerFormat::ALL.get(usize::from(entry.mark)).copied().ok_or(Malformed::Misplaced { node })?;
        self.literal_write(node_value(entry), format);
        Ok(())
    }

    /// An operand of an operator, parenthesized when itself an operator use, since P1a's chains hold one operator.
    fn operand_write(&mut self, node: u32) -> Result<(), Malformed> {
        let operator = operator_symbol(self.node(node)?.kind).is_some();
        if operator {
            self.text(b"(");
        }
        self.expression_write(node)?;
        if operator {
            self.text(b")");
        }
        Ok(())
    }

    fn expression_write(&mut self, node: u32) -> Result<(), Malformed> {
        let entry = self.node(node)?;
        self.nested(node, |printer| printer.expression_kind_write(node, entry))
    }

    fn expression_kind_write(&mut self, node: u32, entry: Node) -> Result<(), Malformed> {
        let program = self.program;
        if let Some(symbol) = operator_symbol(entry.kind) {
            self.operand_write(entry.first)?;
            self.text(b" ");
            self.text(symbol);
            self.text(b" ");
            return self.operand_write(entry.second);
        }
        match entry.kind {
            NodeKind::Integer => self.integer_write(node, entry)?,
            NodeKind::IntegerTyped | NodeKind::BooleanTyped => {
                self.type_write(entry.type_index)?;
                self.text(b".(");
                let untyped = if entry.kind == NodeKind::IntegerTyped { NodeKind::Integer } else { NodeKind::Boolean };
                self.expression_kind_write(node, Node { kind: untyped, ..entry })?;
                self.text(b")");
            }
            NodeKind::Boolean => self.text(if entry.first == 1 { b"true" } else { b"false" }),
            NodeKind::Text => {
                let text =
                    program.texts.get(entry.first).ok_or(Malformed::Missing { table: "text", index: entry.first })?;
                self.text(b"\"");
                self.text(text);
                self.text(b"\"");
            }
            NodeKind::Binding => self.name(entry.first)?,
            NodeKind::Constant => self.name(entry_get(&program.constants, "constant", entry.first)?.name.0)?,
            NodeKind::Call => {
                self.name(entry_get(&program.functions, "function", entry.first)?.name.0)?;
                self.text(b"(");
                for (index, &argument) in self.list(entry.second)?.iter().enumerate() {
                    if index > 0 {
                        self.text(b", ");
                    }
                    self.expression_write(argument)?;
                }
                self.text(b")");
            }
            NodeKind::Field => {
                self.expression_write(entry.first)?;
                self.text(b".");
                self.name(entry_get(&program.members, "member", entry.second)?.name.0)?;
            }
            NodeKind::Dereference => {
                self.text(b"*");
                self.expression_write(entry.first)?;
            }
            NodeKind::PointerRead => self.expression_write(entry.first)?,
            NodeKind::Address | NodeKind::AddressMutable => {
                self.text(if entry.kind == NodeKind::Address { b"&" } else { b"&mut " });
                self.expression_write(entry.first)?;
            }
            NodeKind::Element => {
                self.text(b"meta.element(");
                self.expression_write(entry.first)?;
                self.text(b", ");
                self.expression_write(entry.second)?;
                self.text(b")");
            }
            NodeKind::Convert => {
                self.type_write(entry.type_index)?;
                self.text(b".(");
                self.expression_write(entry.first)?;
                self.text(b")");
            }
            NodeKind::SwitchValue => {
                self.text(b"switch ");
                self.expression_write(entry.first)?;
                self.text(b" ");
                self.arms_write(entry.second, true)?;
            }
            NodeKind::BlockValue => {
                self.text(b"block:");
                self.name(entry.first)?;
                self.text(b" ");
                self.block_write(entry.second, true)?;
            }
            _ => return Err(Malformed::Misplaced { node }),
        }
        Ok(())
    }
}

/// An integer node's value from its two words.
pub fn node_value(node: Node) -> u64 {
    u64::from(node.second) << 32 | u64::from(node.first)
}

/// The symbol of an operator node, R-116, R-256.
pub fn operator_symbol(kind: NodeKind) -> Option<&'static [u8]> {
    Some(match kind {
        NodeKind::Add => b"+",
        NodeKind::Subtract => b"-",
        NodeKind::Multiply => b"*",
        NodeKind::Divide => b"/",
        NodeKind::Remainder => b"%",
        NodeKind::BitAnd => b"&",
        NodeKind::BitOr => b"|",
        NodeKind::BitXor => b"^",
        NodeKind::Equal => b"==",
        NodeKind::NotEqual => b"!=",
        NodeKind::Less => b"<",
        NodeKind::LessEqual => b"<=",
        NodeKind::Greater => b">",
        NodeKind::GreaterEqual => b">=",
        _ => return None,
    })
}

// ----------------------------------------------------------------------------------------------------------- corpus

/// The bounds of a corpus unit before it must fit what is left: files of up to about two thousand lines.
const CORPUS_OPTIONS: GenerateOptions = GenerateOptions {
    aggregates_max: 8,
    members_max: 6,
    constants_max: 8,
    functions_max: 16,
    parameters_max: 4,
    statements_max: 6,
    block_depth_max: 3,
    expression_depth_max: 3,
    cases_max: 3,
};
/// The root file's lines beside its imports, calls and constants: the scope line, two blank lines and `main`'s two.
const CORPUS_ROOT_LINES: u64 = 5;
/// The lines a unit adds to the root file, its import and the call of its `main`.
const CORPUS_UNIT_ROOT_LINES: u64 = 2;
/// The programs drawn at one size for the first unit.
const CORPUS_CORE_DRAWS: u32 = 64;

fn options_halve(options: &mut GenerateOptions) {
    options.functions_max /= 2;
    options.aggregates_max /= 2;
    options.constants_max /= 2;
}

/// One file of a generated corpus, `<stem>.nl`, its scope named `stem`, R-238.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct CorpusFile {
    pub stem: String,
    pub source: Vec<u8>,
}

impl CorpusFile {
    pub fn lines(&self) -> u64 {
        self.source.iter().filter(|&&byte| byte == b'\n').count() as u64
    }
}

/// The benchmark corpus of COMPILER_SPEC, Benchmarks and budgets, one file at a time, so ten million lines need the
/// memory of one: the units `unit_<n>`, each a generated program, then the root `main`, which imports every unit and
/// calls its `main`, so no import is unused, R-124. The files hold exactly the lines asked for, and one line count and
/// seed always give the same files.
pub struct Corpus {
    seeds: Random,
    options: GenerateOptions,
    /// The lines the units and their share of the root file may still take, with `CORPUS_ROOT_LINES` set aside.
    lines_left: u64,
    lines: u64,
    units: u64,
    finished: bool,
}

impl Corpus {
    pub fn new(lines: u64, seed: Seed) -> Self {
        Self {
            seeds: Random::from_seed(seed),
            options: CORPUS_OPTIONS,
            lines_left: lines.saturating_sub(CORPUS_ROOT_LINES),
            lines,
            units: 0,
            finished: false,
        }
    }

    /// The next unit, `None` once none fits. The first is `unit_core`'s where that finds one. A program past the
    /// lines left halves the bounds of the next, and one that is `main` alone and still does not fit ends the units.
    fn unit_next(&mut self) -> Option<CorpusFile> {
        self.seeds.step_next();
        if self.units == 0
            && let Some(unit) = self.unit_core()
        {
            return Some(unit);
        }
        loop {
            let program = program_generate(Seed(self.seeds.next_u64()), &self.options);
            let unit = corpus_unit(program, self.units);
            if self.unit_fits(&unit) {
                return Some(unit);
            }
            if self.options.functions_max == 0 {
                return None;
            }
            options_halve(&mut self.options);
        }
    }

    /// A first unit that holds every form of the core, so a small corpus measures each: `CORPUS_CORE_DRAWS` programs of
    /// each size, the bounds halved from one size to the next; `None` where none of them holds the core and fits.
    fn unit_core(&mut self) -> Option<CorpusFile> {
        let mut options = CORPUS_OPTIONS;
        while options.functions_max > 0 {
            for _ in 0..CORPUS_CORE_DRAWS {
                let program = program_generate(Seed(self.seeds.next_u64()), &options);
                if program_holds_core(&program) {
                    let unit = corpus_unit(program, 0);
                    if self.unit_fits(&unit) {
                        return Some(unit);
                    }
                }
            }
            options_halve(&mut options);
        }
        None
    }

    /// Takes the unit's lines and its share of the root file from those left; false, taking none, when it is too long.
    fn unit_fits(&mut self, unit: &CorpusFile) -> bool {
        let Some(lines_left) = self.lines_left.checked_sub(unit.lines() + CORPUS_UNIT_ROOT_LINES) else {
            return false;
        };
        self.lines_left = lines_left;
        self.units += 1;
        true
    }

    /// The root file: the scope line, the units' imports, `main` calling each, and one constant for each line no unit
    /// fitted. A corpus of fewer lines than `main` needs is the scope line and constants.
    fn root(&self) -> CorpusFile {
        let mut text = String::from("scope main;\n");
        let mut constants = self.lines_left;
        if self.units > 0 {
            text.push('\n');
            for unit in 0..self.units {
                text.push_str(&format!("const unit_{unit} := scope \"unit_{unit}\";\n"));
            }
            text.push_str("\nconst main := fn() {\n");
            for unit in 0..self.units {
                text.push_str(&format!("    unit_{unit}.main();\n"));
            }
            text.push_str("};\n");
        } else {
            constants = self.lines.saturating_sub(1);
        }
        for constant in 0..constants {
            text.push_str(&format!("const REST_{constant}: u64 = {constant};\n"));
        }
        CorpusFile { stem: "main".to_owned(), source: text.into_bytes() }
    }
}

impl Iterator for Corpus {
    type Item = CorpusFile;

    fn next(&mut self) -> Option<CorpusFile> {
        if self.finished {
            return None;
        }
        self.unit_next().or_else(|| {
            self.finished = true;
            Some(self.root())
        })
    }
}

/// Whether `program` holds each form of P1a's core: a struct, a union, a `switch`, a `loop`, a `return`, a
/// `meta.element` and a `@c_import`.
fn program_holds_core(program: &Program) -> bool {
    let type_kind = |kind: TypeKind| program.types.iter().any(|entry| entry.kind == kind);
    let node_kind = |kinds: &[NodeKind]| program.nodes.iter().any(|node| kinds.contains(&node.kind));
    type_kind(TypeKind::Struct)
        && type_kind(TypeKind::Union)
        && node_kind(&[NodeKind::Switch, NodeKind::SwitchValue])
        && node_kind(&[NodeKind::Loop])
        && node_kind(&[NodeKind::Return])
        && node_kind(&[NodeKind::Element])
        && program.functions.iter().any(|function| function.kind == FunctionKind::CImport)
}

/// `program` as the unit of index `unit`: its scope named for its file, its `main` public for the root file to call,
/// and `std/meta` imported only where an expression reads it, R-124.
fn corpus_unit(mut program: Program, unit: u64) -> CorpusFile {
    let stem = format!("unit_{unit}");
    program.scope_name = NameIndex(program.names.push(stem.as_bytes()));
    for function in program.functions.iter_mut().filter(|function| function.kind == FunctionKind::Main) {
        function.public = true;
    }
    if !program.nodes.iter().any(|node| node.kind == NodeKind::Element) {
        program.declarations.retain(|declaration| declaration.kind != DeclarationKind::MetaImport);
        program.c_import_sink();
    }
    match program_print(&program) {
        Ok(source) => CorpusFile { stem, source },
        Err(malformed) => panic!("the generator built a malformed tree: {malformed}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn replaying(values: &[u32]) -> Chooser<'_> {
        Chooser { source: ChoiceSource::Replayed(values), recorded: Vec::new() }
    }

    /// A unit drops the unused import of `std/meta` that kept the `@c_import` from standing first.
    #[test]
    fn corpus_unit_never_starts_with_the_c_import() {
        let is_import = |program: &Program, at: usize| {
            let declaration = program.declarations[at];
            declaration.kind == DeclarationKind::Function
                && program.functions[declaration.index as usize].kind == FunctionKind::CImport
        };
        let mut sunk = 0;
        for seed in 0..2000 {
            let program = program_generate(Seed(seed), &CORPUS_OPTIONS);
            let unread = !program.nodes.iter().any(|node| node.kind == NodeKind::Element);
            if unread && program.declarations[0].kind == DeclarationKind::MetaImport && is_import(&program, 1) {
                sunk += 1;
                let source = String::from_utf8(corpus_unit(program, 0).source).expect("a unit is text");
                let first = source.lines().skip(1).find(|line| !line.is_empty()).expect("a unit has declarations");
                assert!(!first.starts_with('@'), "seed {seed}: {first}");
            }
        }
        assert!(sunk > 0, "no seed draws the case");
    }

    #[test]
    fn chooser_replays_modulo_bound_and_zero_past_end() {
        let mut chooser = replaying(&[7, 2]);
        assert_eq!(chooser.choose(5), 2);
        assert_eq!(chooser.choose(1), 0, "a choice of one outcome draws nothing");
        assert_eq!(chooser.choose(10), 2);
        assert_eq!(chooser.choose(10), 0, "past the end every choice is 0");
        assert_eq!(chooser.recorded, vec![2, 2, 0]);
    }

    #[test]
    fn chooser_draws_below_bound_and_records_what_it_drew() {
        let mut chooser = Chooser { source: ChoiceSource::Drawn(Random::from_seed(Seed(1))), recorded: Vec::new() };
        let drawn: Vec<u32> = (1..200).map(|count| chooser.choose(count)).collect();
        assert!(drawn.iter().zip(1..).all(|(&value, count)| value < count));
        assert_eq!(chooser.recorded, drawn[1..].to_vec(), "the first, of one outcome, is not recorded");
        let mut replayed = replaying(&chooser.recorded);
        assert_eq!((1..200).map(|count| replayed.choose(count)).collect::<Vec<_>>(), drawn);
    }

    #[test]
    fn chooser_pick_skips_forms_of_no_weight() {
        let forms = [('a', 0), ('b', 2), ('c', 0), ('d', 1)];
        let picks: Vec<char> = (0..4).map(|value| replaying(&[value]).pick(&forms)).collect();
        assert_eq!(picks, ['b', 'b', 'd', 'b']);
        assert_eq!(replaying(&[3]).pick(&[('x', 0), ('y', 0)]), 'x', "no weight at all reads as the first");
    }

    #[test]
    fn type_max_holds_each_scalar_range() {
        let maxima: Vec<u64> = (0..9).map(|index| type_max(TypeIndex(index))).collect();
        let expected = [
            u64::from(u8::MAX),
            u64::from(u16::MAX),
            u64::from(u32::MAX),
            u64::MAX,
            i8::MAX as u64,
            i16::MAX as u64,
            i32::MAX as u64,
            i64::MAX as u64,
            1,
        ];
        assert_eq!(maxima, expected);
    }

    #[test]
    fn cases_distinct_max_holds_every_bound() {
        assert_eq!(cases_distinct_max(TypeIndex::U64, u32::MAX), u32::MAX);
        assert_eq!(cases_distinct_max(TypeIndex::U8, u32::MAX), 256);
        assert_eq!(cases_distinct_max(TypeIndex::B8, u32::MAX), 2);
        assert_eq!(cases_distinct_max(TypeIndex::U8, 3), 3);
        assert_eq!(cases_distinct_max(TypeIndex::U64, 0), 0);
    }

    #[test]
    fn widenings_keep_every_value() {
        let sources = |target: TypeIndex| widenings(target).collect::<Vec<_>>();
        assert_eq!(sources(TypeIndex::U8), []);
        assert_eq!(sources(TypeIndex::U64), [TypeIndex::U8, TypeIndex::U16, TypeIndex::U32]);
        assert_eq!(sources(TypeIndex::S16), [TypeIndex::U8, TypeIndex::S8]);
        assert_eq!(sources(TypeIndex::S8), []);
        assert_eq!(sources(TypeIndex::B8), []);
        for target in (0..INTEGER_COUNT).map(TypeIndex) {
            for source in widenings(target) {
                assert!(type_max(source) <= type_max(target), "{source:?} into {target:?} keeps its maximum");
                let signed = |index: TypeIndex| SCALARS[index.0 as usize].0 == TypeKind::Signed;
                assert!(!signed(source) || signed(target), "no signed {source:?} into the unsigned {target:?}");
            }
        }
    }

    #[test]
    fn literals_print_in_every_format() {
        let program = Program::default();
        let printed = |value: u64, format: IntegerFormat| {
            let mut printer = Printer { program: &program, out: Vec::new(), indent: 0, nesting: 0, nesting_max: 1 };
            printer.literal_write(value, format);
            String::from_utf8(printer.out).unwrap()
        };
        assert_eq!(printed(1_234_567, IntegerFormat::Grouped), "1_234_567");
        assert_eq!(printed(1000, IntegerFormat::Grouped), "1_000");
        assert_eq!(printed(123, IntegerFormat::Grouped), "123");
        assert_eq!(printed(0, IntegerFormat::Grouped), "0");
        assert_eq!(printed(255, IntegerFormat::Hexadecimal), "0xFF");
        assert_eq!(printed(8, IntegerFormat::Octal), "0o10");
        assert_eq!(printed(5, IntegerFormat::Binary), "0b101");
        assert_eq!(printed(0, IntegerFormat::Binary), "0b0");
        assert_eq!(printed(u64::MAX, IntegerFormat::Decimal), "18446744073709551615");
        assert_eq!(printed(u64::MAX, IntegerFormat::Grouped), "18_446_744_073_709_551_615");
        assert_eq!(printed(u64::MAX, IntegerFormat::Binary), format!("0b{}", "1".repeat(64)));
    }

    #[test]
    fn strings_give_back_each_pushed_text() {
        let mut strings = Strings::default();
        let first = strings.push(b"alpha");
        let empty = strings.push(b"");
        let last = strings.push(b"omega");
        assert_eq!(
            (strings.get(first), strings.get(empty), strings.get(last)),
            (Some(&b"alpha"[..]), Some(&b""[..]), Some(&b"omega"[..]))
        );
        assert_eq!(strings.get(9), None, "an index past the end is absent");
    }

    #[test]
    fn pointer_types_intern_once_and_fields_reach_through_structs() {
        let mut generator = Generator::new(replaying(&[]), GenerateOptions::STANDARD);
        let read = generator.pointer_type(TypeIndex::U32, false);
        assert_eq!(generator.pointer_type(TypeIndex::U32, false), read);
        assert_ne!(generator.pointer_type(TypeIndex::U32, true), read);
        let program = &mut generator.program;
        program.types.push(TypeEntry { kind: TypeKind::Struct, bits: 0, target: 0 });
        let inner = TypeIndex(program.types.len() as u32 - 1);
        program.types.push(TypeEntry { kind: TypeKind::Struct, bits: 0, target: 1 });
        let outer = TypeIndex(program.types.len() as u32 - 1);
        program.types.push(TypeEntry { kind: TypeKind::Union, bits: 0, target: 2 });
        let union = TypeIndex(program.types.len() as u32 - 1);
        program.members.push(Member { name: NameIndex(NONE), type_index: TypeIndex::S8 });
        program.members.push(Member { name: NameIndex(NONE), type_index: inner });
        program.members.push(Member { name: NameIndex(NONE), type_index: union });
        program.members.push(Member { name: NameIndex(NONE), type_index: TypeIndex::U16 });
        for (type_index, members_start, members_count) in [(inner, 0, 1), (outer, 1, 2), (union, 3, 1)] {
            let name = NameIndex(NONE);
            program.aggregates.push(Aggregate { name, type_index, members_start, members_count, public: false });
        }
        generator.reach_compute();
        assert!(generator.struct_reaches(outer, TypeIndex::S8));
        assert!(generator.struct_reaches(outer, inner));
        assert!(generator.struct_reaches(outer, union), "a union field is a place");
        assert!(!generator.struct_reaches(outer, TypeIndex::U16), "a union's payload is reached only by a pattern");
        assert!(!generator.struct_reaches(inner, outer));
        assert!(!generator.struct_reaches(inner, inner), "a field path has one field at least");
        assert!(!generator.struct_reaches(union, TypeIndex::U16));
        assert!(!generator.struct_reaches(outer, read), "no field is a pointer");
        assert!(!generator.struct_reaches(TypeIndex::S8, TypeIndex::S8));
    }

    #[test]
    #[should_panic(expected = "a draw finds none of the candidates its caller checked for")]
    fn draw_without_candidate_fails_at_its_source() {
        let mut generator = Generator::new(replaying(&[]), GenerateOptions::STANDARD);
        generator.draw(4, |_, _| false);
    }
}
