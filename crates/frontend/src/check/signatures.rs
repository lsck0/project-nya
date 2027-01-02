//! Signatures: the marks, types, fields and constants a declaration's signature copy states, R-401, R-247, R-057, and
//! `declaration_signature`'s body.

use std::collections::BTreeSet;
use std::sync::Arc;

use super::characters::{CharacterValue, character_literal, character_problem_text, character_value};
use super::clauses::{Requirement, is_declared_as, member_type_refuse, requirement_missed, requirements_read};
use super::contexts::{leaves_field_types, tagged_fields_append};
use super::enums::{EnumMarks, EnumSignature};
use super::folding::{FoldError, NamedConstant, NotFolded, UntypedFolder};
use super::generics::{
    CompileTimeKind, CompileTimeParameter, ParameterMeaning, SIZES_MAX, attached_name, is_parameter_around,
    type_operator,
};
use super::integers::{
    LiteralError, LiteralValue, literal_parse, literal_value, number_kind_refused, number_literal, string_problem_error,
};
use super::names::{
    Bound, Found, PathName, Scope, Walk, attached_type, attachment_unseen, local_named, local_type_error,
    name_bound_twice, names_type_of_types, parameter_name_error, path_names, path_seen, path_texts, path_walk,
    target_walk,
};
use super::niches::{NicheBits, NicheMark};
use super::operators::operator_name_error;
use super::scope_parameters::{ImportLiteral, arguments_seen, bare_import_error};
use super::scopes::{self, constants_in_types, import_scope, statement_first, type_head};
use super::shaders::{FunctionMarks, GpuMark, ShaderMark, ShaderSignature, ShaderStage};
use super::string_switch::words_slice_type;
use super::types::count_type;
use super::union_conversions::implicit_variants;
use super::{
    C_LIBRARY, CONTEXT_NAME, Db, Mark, Type, TypeKey, View, binding_spans, declaration_kind, declaration_name_span,
    declaration_table, file_is_std, is_import_argument, is_written_constant, mark_read, marks, path_scope, prelude,
    prelude_broken, scope_path, type_name,
};
use crate::database::{
    self as queries, Declaration, DeclarationKind, DeclarationSyntax, Instance, ScopeTarget, SourceFile, SyntaxFault,
    declaration_name, name_intern, name_text,
};
use crate::diagnostic::{Applicability, Code, Diagnostic, Span};
use crate::exact::{FoldValue, Number};
use crate::lang::{self, Integer, Intrinsic, IntrinsicProblem, Operation, Primitive, Scalar};
use crate::meta::{ReflectedTypes, is_tagged_declared};
use crate::precedence::{self, FoldedChains};
use crate::query::{Seen, Target};
use crate::syntax::{Fixity, NodeIndex, NodeKind, SyntaxTree};
use harness::intern::NameId;

/// The error of a type, a layout or a signature that a set of tagged declarations would change, R-175, at the expression
/// in it that reads one.
pub(super) fn tagged_read_error(span: Span) -> Diagnostic {
    let message = "a type cannot depend on which declarations carry a tag, and this value is read from `meta.tagged`";
    Diagnostic::error(Code::EvaluationFailed, message)
        .with_primary(span, "part of a type")
        .with_help("use the value in a body, where a function tagged later changes no type")
}

/// How a function's calls run: its body, a C function, R-057, or a scalar intrinsic, R-247. A variadic import takes
/// further arguments behind its parameters.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Implementation {
    Body,
    CImport {
        symbol: NameId,
        library: NameId,
        is_variadic: bool,
    },
    Intrinsic(Intrinsic),
    /// A function a shape requires of its members, whose type mentions `Self`, R-223; nothing calls it.
    Requirement,
    /// A function without a body or a mark that gives one, its diagnostic reported.
    Missing,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FunctionSignature {
    pub names: Vec<NameId>,
    pub parameters: Vec<Type>,
    pub result: Type,
    pub implementation: Implementation,
}

/// A struct field's name and type, whether it declares a default, R-049, and its `@gpu` mark, R-092.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FieldSignature {
    pub name: NameId,
    pub field_type: Type,
    pub has_default: bool,
    pub of_context: Option<ContextField>,
    pub mark: Option<ShaderMark>,
}
const _: () = assert!(size_of::<FieldSignature>() == 20);

/// How a field of `std.Context` comes to be one, R-200. The program's start fills a `Declared` one, a line of the struct,
/// R-248. In an outlined file its type is an error until `field_type_of` reads it, or a program that names `context` would
/// read every type of `std` behind it. A `Tagged` one starts from the default of its own type, whose tag makes it a
/// field. `TaggedLater` is the same of a type of the toolchain's `lib/`, whose default a library sets up at the start.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum ContextField {
    Declared,
    Tagged,
    TaggedLater,
}
const _: () = assert!(size_of::<Option<ContextField>>() == 1);

impl FieldSignature {
    /// Whether the field takes bytes in its struct: one of the context that no program can fill yet takes none.
    // temporary(empty_context): until P5
    pub fn has_room(&self) -> bool {
        matches!(self.of_context, None | Some(ContextField::Tagged))
    }

    /// Whether the tag of the field's own type makes it one, R-200.
    pub fn is_tagged(&self) -> bool {
        matches!(self.of_context, Some(ContextField::Tagged | ContextField::TaggedLater))
    }
}

/// A union variant's name, the type it carries, `None` for one that carries nothing, and whether it is `@implicit`,
/// so a value of that type builds it, R-120.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct VariantSignature {
    pub name: NameId,
    pub payload: Option<Type>,
    pub implicit: bool,
}
const _: () = assert!(size_of::<VariantSignature>() == 16);

/// What an attached function serves.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Owner {
    /// Nothing: a free operator, `(_ .. _)`.
    Free,
    Scalar(Scalar),
    /// A declared type, and every type a constructor builds.
    Declared(Declaration),
}

impl Owner {
    /// The owner of what is attached to a type; `None` for a pointer, a function or a storage, which has nothing.
    pub(super) fn of(db: Db<'_>, written: Type) -> Option<Self> {
        match (written.as_scalar(), written.as_declared(db)) {
            (Some(scalar), _) => Some(Self::Scalar(scalar)),
            (None, Some((declaration, _))) => Some(Self::Declared(declaration)),
            (None, None) => None,
        }
    }
}

/// An attached function, `T.name` or `T.(_[_])`, R-185, or a free operator, by the name `Attachments` finds it by.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct AttachedSignature {
    pub owner: Owner,
    pub name: NameId,
    /// The precedence group its `@precedence` mark joins, R-269.
    pub group: Option<NameId>,
    pub function: FunctionSignature,
}

/// What an operator declaration declares: `Owner.(_ + _)` or the conversion `Owner.(_)`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct OperatorSignature {
    pub owner: Type,
    /// The operator's symbol, `+`; a prefix one's with its operand, `-_`; empty for a conversion.
    pub operator: NameId,
    /// The precedence group its `@precedence` mark joins, R-269.
    pub group: Option<NameId>,
    pub function: FunctionSignature,
}

/// `CUnion` holds the members of a C union, R-227, which share their bytes and have no tag, and `Union` a union's
/// variants in declaration order, none for `noreturn`, R-060. `Character` is a character constant declared without a type,
/// R-100; one with a type is an `Integer` or a `Constant`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum SignatureKind {
    /// A declaration whose diagnostics say why it has no signature.
    Error,
    Function(FunctionSignature),
    Operator(OperatorSignature),
    Attached(AttachedSignature),
    /// A `meta` primitive, whose arguments and result the checker knows.
    Primitive(Primitive),
    /// A function from types to a type, `type.(_[_])`, evaluated where a type names it.
    TypeFunction,
    /// A literal hook, `T.(.{ _ })`, R-280, a macro.
    Hook,
    Struct(Vec<FieldSignature>),
    Union(Vec<VariantSignature>),
    Enum(EnumSignature),
    CUnion(Vec<FieldSignature>),
    /// `distinct T`, R-033, by its base, a number type until P2 brings every other; `pub distinct` where any module makes
    /// one of a run time value, R-044.
    Distinct {
        base: Type,
        is_public: bool,
    },
    /// An import and the scope it names, `None` when its diagnostic is the loader's.
    Import(Option<ScopeTarget>),
    /// A constant that names a type: a function type, `const Operation := fn(value: u64) -> u64;`, R-071, or, attached
    /// to a type, any type, `const Countdown.Item := u32;`, R-185.
    Type(Type),
    /// Another name of what the path names, R-021, which every use follows: the path, as `NameEntry::target` writes it.
    Alias(NameId),
    /// An integer constant: its exact value, untyped unless a type is declared, R-261.
    Integer {
        value: Integer,
        declared: Option<Type>,
    },
    /// A number constant whose exact value no `Integer` holds, a float or an untyped integer past 128 bits, R-262: its
    /// literal as written, a `-` before it included, whose value each use converts into its place's type, untyped
    /// unless a type is declared, R-261.
    Float {
        literal: NameId,
        declared: Option<Type>,
    },
    Character(char),
    /// A constant of `true` or `false`, a `b8`, R-115.
    Boolean(bool),
    /// A string constant's bytes, R-106, a `String` unless a type is declared.
    Text {
        bytes: Arc<[u8]>,
        declared: Option<Type>,
    },
    /// Any other constant, a struct, an array, a vector, a slice or what a call gives, R-070, by its type, declared or
    /// its value's. Its body, `body_check`'s, has no parameters and no statements, and its value is the constant's.
    Constant(Type),
    /// A constant without a value that a shape requires, `const Numeric.zero: Self;`, R-223, by its type.
    RequiredConstant(Type),
    /// A type that a shape requires, `const Container.Item: type;`, R-223.
    RequiredType,
    /// A constant whose value the checker never reads, the `precedence` item, R-269.
    Skipped,
}

/// A parameter of a function written `T: type`: it takes no place among the run time parameters of
/// `FunctionSignature`, so its place among the written ones is kept here.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TypeArgument {
    /// Which of the parameters as written it is.
    pub position: u32,
    /// Which of `Signature::parameters` the type binds.
    pub parameter: u32,
}
const _: () = assert!(size_of::<TypeArgument>() == 8);

/// A declaration's signature, its language item row when `std` marks it, and its diagnostics, positioned in its copy.
/// `is_opaque` says that `@opaque` hides a struct's fields outside its scope, R-133, and `is_c_layout` that `@c_layout`
/// marks it, R-058. `binding_positions` has a bit for each of a function's parameters that writes a `$T`, which binds by
/// equality alone, R-120; its last one stands for all parameters from there on. `niche` holds what `@niche` states, R-330.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Signature {
    pub kind: SignatureKind,
    /// The compile time parameters, R-051, a type's as declared and a function's `$T` in the order it names them.
    pub parameters: Vec<CompileTimeParameter>,
    /// The parameters of a function written `T: type`, which a call gives a type, R-084.
    pub type_arguments: Vec<TypeArgument>,
    pub binding_positions: u128,
    pub requirements: Vec<Requirement>,
    pub item: Option<&'static str>,
    /// What `@shader` makes of a function, R-090.
    pub shader: Option<ShaderSignature>,
    pub is_opaque: bool,
    pub is_c_layout: bool,
    pub niche: Option<NicheBits>,
    pub diagnostics: Vec<Diagnostic>,
    /// Whether reading it asked for itself, R-198: its kind is the error's, and its `body_check` says so.
    pub is_cyclic: bool,
}

/// The bit of a parameter in `Signature::binding_positions`.
fn binding_position_bit(position: usize) -> u128 {
    1 << position.min(u128::BITS as usize - 1)
}

/// What a `$step: fn(...)` parameter takes: its index among the compile time parameters and the type it states, which
/// may name the others.
#[derive(Clone, Copy)]
pub(super) struct KnownFunctionTaken {
    pub(super) index: usize,
    pub(super) wanted: Type,
}

impl Signature {
    /// Whether the parameter of a function at `position` writes a `$T`.
    pub(super) fn is_binding(&self, position: usize) -> bool {
        self.binding_positions & binding_position_bit(position) != 0
    }

    pub(crate) fn error() -> Self {
        Self {
            kind: SignatureKind::Error,
            parameters: Vec::new(),
            type_arguments: Vec::new(),
            binding_positions: 0,
            requirements: Vec::new(),
            item: None,
            shader: None,
            is_opaque: false,
            is_c_layout: false,
            niche: None,
            diagnostics: Vec::new(),
            is_cyclic: false,
        }
    }

    /// Whether it has an error of its own, or its declaration does not parse, so nothing that misses it is a second one.
    pub(super) fn is_mistaken(&self) -> bool {
        self.kind == SignatureKind::Error || !self.diagnostics.is_empty()
    }

    pub fn function(&self) -> Option<&FunctionSignature> {
        match &self.kind {
            SignatureKind::Function(function) => Some(function),
            SignatureKind::Operator(operator) => Some(&operator.function),
            SignatureKind::Attached(attached) => Some(&attached.function),
            _ => None,
        }
    }

    /// The type of a constant whose value its body gives, R-070.
    pub fn constant(&self) -> Option<Type> {
        match self.kind {
            SignatureKind::Constant(written) => Some(written),
            _ => None,
        }
    }

    /// Whether it is a function with a `$step: fn(...)` parameter, whose instances are one for each function passed.
    pub(super) fn takes_known_functions(&self) -> bool {
        self.parameters.iter().any(|parameter| matches!(parameter.kind, CompileTimeKind::Function(_)))
    }

    /// What a parameter takes when it is `$step: fn(...)`, `None` for a parameter of the run.
    pub(super) fn known_function_taken(&self, db: Db<'_>, parameter: Type) -> Option<KnownFunctionTaken> {
        let TypeKey::Parameter(index) = *parameter.key(db) else { return None };
        match self.parameters.get(index as usize)?.kind {
            CompileTimeKind::Function(wanted) => Some(KnownFunctionTaken { index: index as usize, wanted }),
            _ => None,
        }
    }

    /// One line for `-compiler_dump check`.
    pub fn describe(&self, db: Db<'_>) -> String {
        let function_line = |function: &FunctionSignature| {
            let parameters: Vec<String> = function
                .names
                .iter()
                .zip(&function.parameters)
                .map(|(&name, parameter)| match name_text(db, name) {
                    "" => type_name(db, *parameter),
                    name => format!("{name}: {}", type_name(db, *parameter)),
                })
                .collect();
            let how = match &function.implementation {
                Implementation::Body => String::new(),
                Implementation::CImport { symbol, library, is_variadic } => {
                    let further = if *is_variadic { " variadic" } else { "" };
                    format!(" c_import {} {}{further}", name_text(db, *library), name_text(db, *symbol))
                }
                Implementation::Intrinsic(intrinsic) => {
                    format!(" intrinsic {} {} {}", intrinsic.operand, intrinsic.operation.name(), intrinsic.target)
                }
                Implementation::Requirement => " requirement".to_owned(),
                Implementation::Missing => " missing".to_owned(),
            };
            format!("fn({}) -> {}{how}", parameters.join(", "), type_name(db, function.result))
        };
        let kind = match &self.kind {
            SignatureKind::Error => "error".to_owned(),
            SignatureKind::Function(function) => function_line(function),
            SignatureKind::Primitive(primitive) => format!("primitive {primitive:?}").to_lowercase(),
            SignatureKind::TypeFunction => "type function".to_owned(),
            SignatureKind::Hook => "literal hook".to_owned(),
            SignatureKind::Attached(attached) => {
                let owner = match attached.owner {
                    Owner::Free => String::new(),
                    Owner::Scalar(scalar) => format!("{scalar}."),
                    Owner::Declared(declaration) => format!("{}.", queries::declaration_name(db, declaration)),
                };
                format!("{owner}{} {}", name_text(db, attached.name), function_line(&attached.function))
            }
            SignatureKind::Operator(operator) => {
                let symbol = name_text(db, operator.operator);
                let form = match symbol {
                    "" => "(_)".to_owned(),
                    prefix if prefix.ends_with('_') => format!("({prefix})"),
                    symbol => format!("(_ {symbol} _)"),
                };
                format!("{}.{form} {}", type_name(db, operator.owner), function_line(&operator.function))
            }
            SignatureKind::Struct(fields) | SignatureKind::CUnion(fields) => {
                let keyword = if matches!(self.kind, SignatureKind::CUnion(_)) { "@c_union union" } else { "struct" };
                let fields: Vec<String> = fields
                    .iter()
                    .map(|field| format!("{}: {}", name_text(db, field.name), type_name(db, field.field_type)))
                    .collect();
                format!("{keyword} {{ {} }}", fields.join("; "))
            }
            SignatureKind::Distinct { base, is_public } => {
                format!("{}distinct {}", if *is_public { "pub " } else { "" }, type_name(db, *base))
            }
            SignatureKind::Union(variants) if variants.is_empty() => "union {}".to_owned(),
            SignatureKind::Union(variants) => {
                let variants: Vec<String> = variants
                    .iter()
                    .map(|variant| {
                        let payload = variant.payload.map(|payload| format!(": {}", type_name(db, payload)));
                        format!("{}{}", name_text(db, variant.name), payload.unwrap_or_default())
                    })
                    .collect();
                format!("union {{ {} }}", variants.join("; "))
            }
            SignatureKind::Enum(signature) => enum_signature_text(db, signature),
            SignatureKind::Import(target) => {
                let named = target.map_or("{missing}".to_owned(), |target| match target {
                    ScopeTarget::File(file) => scope_path(db, file).into_owned(),
                    ScopeTarget::Directory(directory) => path_scope(super::layout(db), directory.path(db)),
                });
                format!("scope {named}")
            }
            SignatureKind::Type(named) => format!("type {}", type_name(db, *named)),
            SignatureKind::Alias(path) => format!("alias {}", name_text(db, *path)),
            SignatureKind::Integer { value, declared } => match declared {
                Some(declared) => format!("{value}: {}", type_name(db, *declared)),
                None => value.to_string(),
            },
            SignatureKind::Float { literal, declared } => match declared {
                Some(declared) => format!("{}: {}", name_text(db, *literal), type_name(db, *declared)),
                None => name_text(db, *literal).to_owned(),
            },
            SignatureKind::Character(character) => lang::character_written(*character),
            SignatureKind::Boolean(truth) => truth.to_string(),
            SignatureKind::Text { bytes, declared } => {
                let text = format!("{:?}", String::from_utf8_lossy(bytes));
                declared.map_or(text.clone(), |declared| format!("{text}: {}", type_name(db, declared)))
            }
            SignatureKind::Constant(written) => format!("constant: {}", type_name(db, *written)),
            SignatureKind::RequiredType => "type requirement".to_owned(),
            SignatureKind::RequiredConstant(written) => format!("constant: {} requirement", type_name(db, *written)),
            SignatureKind::Skipped => "skipped".to_owned(),
        };
        match self.item {
            Some(item) => format!("{kind} lang {item}"),
            None => kind,
        }
    }
}

/// The signature of a declaration that a type or a count names, `None` for a constant that needs too much to be
/// computed, which `body_check` says at the first one too far. It is asked before the signature, whose own type and
/// counts may name the next constant: a row of any length would take the stack.
fn named_signature(db: Db<'_>, declaration: Declaration) -> Option<Arc<Signature>> {
    let kind = declaration_kind(db, declaration);
    let is_constant = matches!(kind, Some(DeclarationKind::Alias | DeclarationKind::Constant));
    if is_constant && queries::needs_too_long(db, declaration) {
        return None;
    }
    Some(queries::declaration_signature(db, declaration))
}

/// The type a constant names, R-071; `None` for a constant that is a value. One in error has said why.
pub(super) fn constant_named_type(db: Db<'_>, declaration: Declaration) -> Option<Type> {
    if declaration_kind(db, declaration) != Some(DeclarationKind::Constant) {
        return None;
    }
    let Some(signature) = named_signature(db, declaration) else { return Some(Type::ERROR) };
    match signature.kind {
        SignatureKind::Type(named) => Some(named),
        SignatureKind::Error => Some(Type::ERROR),
        _ => None,
    }
}

/// `enum u8 { north = 0; east = 1 }`, each value's integer written out.
fn enum_signature_text(db: Db<'_>, signature: &EnumSignature) -> String {
    let open = if signature.open { "open " } else { "" };
    let values: Vec<String> = signature
        .values
        .iter()
        .map(|value| format!("{} = {}", name_text(db, value.name), signature.backing.integer(value.bits)))
        .collect();
    format!("enum {open}{} {{ {} }}", signature.backing, values.join("; "))
}

/// Whether a declaration's name writes a type: a type's, a type constructor's or that of a constant that names a type.
pub(super) fn is_type_declaration(db: Db<'_>, declaration: Declaration) -> bool {
    declaration_kind(db, declaration) == Some(DeclarationKind::Type)
        || is_type_constructor(db, declaration)
        || constant_named_type(db, declaration).is_some_and(|named| !named.is_error())
}

/// Whether a declaration is one of `std`'s functions that give a type, `c_fn`, read from its syntax alone, since a
/// constant's signature asks it of whatever its value names.
fn is_type_constructor(db: Db<'_>, declaration: Declaration) -> bool {
    if declaration_kind(db, declaration) != Some(DeclarationKind::Function) || !file_is_std(db, declaration.file(db)) {
        return false;
    }
    let Some(syntax) = queries::signature_syntax(db, declaration) else { return false };
    let view = View::new(&syntax);
    let function = view.declaration().and_then(|node| view.slot(node, 1));
    let result = function.filter(|&node| view.kind(node) == NodeKind::Function).and_then(|node| view.slot(node, 2));
    result.is_some_and(|node| view.names_type_of_types(node))
}

/// Whether a declaration is `const heal := fn() -> u8;`, the name of a function type and no function.
pub(crate) fn names_function_type(db: Db<'_>, declaration: Declaration) -> bool {
    constant_named_type(db, declaration).is_some_and(|named| named.as_function(db).is_some())
}

/// Whether a node of this kind is a literal of a value, which is never a type.
pub(super) fn is_value_literal(kind: NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::Number | NodeKind::String | NodeKind::PrefixedString | NodeKind::Character | NodeKind::Boolean
    )
}

/// Reads types and marks out of a signature copy, collecting its diagnostics. `writes_binding` says whether the type read
/// last writes a `$T`, and `binding_positions` which parameters of the function read last do.
pub(super) struct SignatureReader<'reader> {
    pub(super) db: Db<'reader>,
    pub(super) scope: Scope,
    pub(super) view: View<'reader>,
    /// The locals a type written in a body sees, whose names may be the prelude's, R-210; none for a signature.
    locals: &'reader [Bound<'reader>],
    seen: Seen<'reader>,
    pub(super) diagnostics: Vec<Diagnostic>,
    /// The compile time parameters in scope, R-051.
    pub(super) parameters: Vec<CompileTimeParameter>,
    /// Their arguments in an instance; none in a signature, whose types name them.
    pub(super) arguments: Vec<Type>,
    /// The declaration whose signature is read, which holds the entries of its clause; none where a type alone is read.
    declaration: Option<Declaration>,
    /// What the function read last requires of them.
    requirements: Vec<Requirement>,
    /// The `T: type` parameters of the function read last.
    type_arguments: Vec<TypeArgument>,
    binding_positions: u128,
    writes_binding: bool,
    /// Whether a `$T` declares a parameter, as in a function's parameter types.
    declares: bool,
    reads_function_type: bool,
    /// The copy's operator chains as trees; none where only a type without them is read.
    pub(super) folded: Option<&'reader FoldedChains>,
    /// The `@gpu` marks of the function read last.
    marks: FunctionMarks,
}

impl<'reader> SignatureReader<'reader> {
    pub(super) fn new(
        db: Db<'reader>,
        scope: Scope,
        view: View<'reader>,
        locals: &'reader [Bound<'reader>],
        seen: Seen<'reader>,
    ) -> Self {
        Self {
            db,
            scope,
            view,
            locals,
            seen,
            diagnostics: Vec::new(),
            parameters: Vec::new(),
            arguments: Vec::new(),
            declaration: None,
            requirements: Vec::new(),
            type_arguments: Vec::new(),
            binding_positions: 0,
            writes_binding: false,
            declares: false,
            folded: None,
            reads_function_type: false,
            marks: FunctionMarks::default(),
        }
    }
}

/// The chains of a copy without an operator.
static NO_CHAINS: FoldedChains = FoldedChains {
    chains: Vec::new(),
    nodes: Vec::new(),
    entries: Vec::new(),
    diagnostics: Vec::new(),
    awaits_table: false,
};

/// One symbol before a type, `*` or `?`, and the operator token it stands in.
struct TypePrefix {
    operator: NodeIndex,
    symbol: u8,
}

impl SignatureReader<'_> {
    /// The untyped value of a node, R-261; `scalar` lets the constants of that type stand beside the untyped ones, each
    /// operator's result one of its values.
    pub(super) fn untyped_value_read(&self, node: NodeIndex, scalar: Option<Scalar>) -> Result<FoldValue, NotFolded> {
        let folded = match self.folded {
            Some(folded) => folded,
            // Without an operator a lone character is folded, and a name is read by who asks.
            None if character_literal(&self.view, node).is_some() => &NO_CHAINS,
            None => return Err(NotFolded::HasType),
        };
        let constant = |node: NodeIndex| self.constant_find(node, scalar);
        UntypedFolder { view: &self.view, folded, constant: &constant, scalar }.expression_fold(node)
    }

    /// The value of the number or character constant a path names, one without a type or of the type `scalar`.
    pub(super) fn constant_find(&self, path: NodeIndex, scalar: Option<Scalar>) -> Result<NamedConstant, NotFolded> {
        let names = path_names(&self.view, path).ok_or(NotFolded::HasType)?;
        let is_parameter = names.len() == 1 && self.parameter_find(names[0].text).is_some();
        if is_parameter {
            return Err(NotFolded::HasType);
        }
        let walk = path_walk(self.db, self.scope, &path_texts(&names));
        path_seen(self.db, self.seen, names.iter().map(|name| name.span), &walk);
        let is_missing = matches!(walk.found, Found::Nothing { .. } | Found::Private(_) | Found::Unset(_));
        if walk.steps.len() < names.len() || is_missing {
            return Err(NotFolded::ConstantMissing(path));
        }
        let constant = walk.found.declaration().ok_or(NotFolded::HasType)?;
        self.seen.uses(names[names.len() - 1].span, Target::Declaration(constant));
        if states_no_number(self.db, constant) {
            return Err(NotFolded::HasType);
        }
        let signature = named_signature(self.db, constant).ok_or(NotFolded::ConstantInError)?;
        let written = scalar.map(Type::scalar);
        match signature.kind {
            SignatureKind::Integer { value, declared } if declared.is_none() || declared == written => {
                let value = FoldValue::Number(Number::of_integer(value));
                Ok(NamedConstant { value, is_typed: declared.is_some() })
            }
            SignatureKind::Float { literal, declared: None } => {
                let number = literal_parse(name_text(self.db, literal)).map_err(|_| NotFolded::ConstantInError)?;
                Ok(NamedConstant { value: FoldValue::Number(number), is_typed: false })
            }
            SignatureKind::Character(character) => {
                Ok(NamedConstant { value: FoldValue::Character(character), is_typed: false })
            }
            SignatureKind::Constant(own) if Some(own) == written => {
                let evaluated = self.integer_evaluated(constant, own).ok_or(NotFolded::ConstantInError)?;
                let value = evaluated.ok_or(NotFolded::ConstantTagged(path))?;
                Ok(NamedConstant { value: FoldValue::Number(Number::of_integer(value)), is_typed: true })
            }
            SignatureKind::Error => Err(NotFolded::ConstantInError),
            _ => Err(NotFolded::HasType),
        }
    }

    /// Reports a path that finds no constant, unless its error stands elsewhere.
    pub(super) fn constant_missing_report(&mut self, path: NodeIndex) {
        let Some(names) = path_names(&self.view, path) else { return };
        let Some(found) = self.path_find(&names, "constant") else { return };
        let PathName { text: name, span } = names[names.len() - 1];
        self.diagnostics.extend(found.missing(self.db, "constant", name, span));
    }

    /// A constant whose value is untyped operators, R-261.
    fn folded_constant_read(&mut self, value: &FoldValue, declared: Option<NodeIndex>, span: Span) -> SignatureKind {
        let declared = declared.map(|node| self.type_read(node));
        match value {
            FoldValue::Number(number) => self.number_constant_read(&number.text(), declared, span),
            FoldValue::Character(character) => self.character_constant_read(*character, declared, span),
            FoldValue::Boolean(truth) => self.boolean_constant_read(*truth, declared, span),
        }
    }

    pub(super) fn fold_error_report(&mut self, folding: FoldError) {
        let span = self.view.token_span(folding.node);
        self.diagnostics.extend(folding.error.diagnostic(span));
    }

    /// The count that operators over untyped numbers and `u64` constants give, `None` once its error is reported.
    fn count_read(&mut self, node: NodeIndex) -> Option<Integer> {
        let count = Scalar::U64;
        let mut folded = self.untyped_value_read(node, None);
        if matches!(folded, Err(NotFolded::HasType)) {
            folded = self.untyped_value_read(node, Some(count));
        }
        match folded {
            Ok(FoldValue::Number(number)) => {
                let span = self.view.span(node);
                match self.number_constant_read(&number.text(), Some(Type::scalar(count)), span) {
                    SignatureKind::Integer { value, .. } => Some(value),
                    _ => None,
                }
            }
            Ok(FoldValue::Character(character)) => Some(Integer::positive(u128::from(u32::from(character)))),
            Err(NotFolded::Error(error)) => {
                self.fold_error_report(error);
                None
            }
            Ok(FoldValue::Boolean(_)) => {
                self.literal_refuse("a boolean", Type::scalar(count), self.view.span(node));
                None
            }
            Err(NotFolded::ConstantInError) => None,
            Err(NotFolded::ConstantMissing(path)) => {
                self.constant_missing_report(path);
                None
            }
            Err(NotFolded::ConstantTagged(path)) => {
                self.tagged_read_report(self.view.span(path));
                None
            }
            // Any other value is a constant without a name, which the interpreter evaluates.
            Err(NotFolded::HasType) => harness::not_supported("P3"),
        }
    }

    /// The value of a constant of an integer type that the interpreter evaluates, R-070; `None` for another type, and
    /// for one without a value, which is reported there. `Some(None)` is one that no type may depend on, R-175.
    fn integer_evaluated(&self, declaration: Declaration, written: Type) -> Option<Option<Integer>> {
        let scalar = written.as_scalar().filter(|scalar| scalar.is_integer())?;
        let evaluation = queries::constant_count_value(self.db, Instance::of(self.db, declaration));
        let value = evaluation.outcome.as_ref().ok()?;
        Some((!evaluation.reads_tagged).then(|| scalar.integer(value.scalar_bits())))
    }

    /// The error of a type that reads a constant computed from a set of tagged declarations, R-175.
    pub(super) fn tagged_read_report(&mut self, span: Span) {
        self.diagnostics.push(tagged_read_error(span));
    }

    /// The integer type of the constant a path names, `None` for an untyped one, any other and none.
    pub(super) fn constant_scalar(&self, path: NodeIndex) -> Option<Scalar> {
        let names = path_names(&self.view, path)?;
        let walk = path_walk(self.db, self.scope, &path_texts(&names));
        if walk.steps.len() < names.len() {
            return None;
        }
        let constant = walk.found.declaration().filter(|&constant| !states_no_number(self.db, constant))?;
        let declared = match named_signature(self.db, constant)?.kind {
            SignatureKind::Integer { declared, .. } => declared?,
            SignatureKind::Constant(written) => written,
            _ => return None,
        };
        declared.as_scalar().filter(|scalar| scalar.is_integer())
    }

    pub(super) fn error(&mut self, code: Code, message: String, span: Span, label: &str) {
        self.diagnostics.push(Diagnostic::error(code, message).with_primary(span, label));
    }

    /// The number constant `literal`, a `-` before it included, that stands at `span`, R-261: untyped without a declared
    /// type, else a value its declared type holds, R-262, R-310, the number's error when it holds none.
    fn number_constant_read(&mut self, literal: &str, declared: Option<Type>, span: Span) -> SignatureKind {
        let checked = literal_parse(literal).and_then(|number| match declared {
            Some(declared) if declared.is_error() => Ok(SignatureKind::Error),
            Some(declared) => match declared.as_number(self.db).filter(|scalar| !scalar.is_boolean()) {
                Some(scalar) => literal_value(&number, literal, scalar).map(|value| match value {
                    LiteralValue::Integer(value) => SignatureKind::Integer { value, declared: Some(declared) },
                    LiteralValue::Float(_) => {
                        SignatureKind::Float { literal: name_intern(self.db, literal), declared: Some(declared) }
                    }
                }),
                None if self.constant_may_wrap(declared) => Ok(SignatureKind::Constant(declared)),
                None => Err(number_kind_refused(self.db, &number, declared)),
            },
            None => Ok(match number.integer_untyped() {
                Some(value) => SignatureKind::Integer { value, declared: None },
                None => SignatureKind::Float { literal: name_intern(self.db, literal), declared: None },
            }),
        });
        let kind = checked.unwrap_or_else(|error| self.literal_error_report(error, span));
        self.niche_constant_refuse(kind, span)
    }

    /// A character constant, R-100: untyped without a declared type, else a `char` or an integer.
    fn character_constant_read(&mut self, character: char, declared: Option<Type>, span: Span) -> SignatureKind {
        let Some(declared) = declared else { return SignatureKind::Character(character) };
        if declared.is_error() {
            return SignatureKind::Error;
        }
        match character_value(self.db, character, declared) {
            // The constant's body gives its value.
            Ok(CharacterValue::Character) => SignatureKind::Constant(declared),
            Ok(CharacterValue::Integer(value)) => {
                self.niche_constant_refuse(SignatureKind::Integer { value, declared: Some(declared) }, span)
            }
            Err(_) if self.constant_may_wrap(declared) => SignatureKind::Constant(declared),
            Err(error) => self.literal_error_report(error, span),
        }
    }

    fn literal_error_report(&mut self, error: LiteralError, span: Span) -> SignatureKind {
        self.diagnostics.extend(error.diagnostic(span));
        SignatureKind::Error
    }

    /// A boolean constant, a `b8` unless it declares a `b1`.
    fn boolean_constant_read(&mut self, truth: bool, declared: Option<Type>, span: Span) -> SignatureKind {
        match declared {
            // The constant's body gives its bit, R-115.
            Some(declared) if declared == Type::scalar(Scalar::B1) => SignatureKind::Constant(declared),
            Some(declared) if declared != Type::scalar(Scalar::B8) => self.literal_refuse("a boolean", declared, span),
            _ => SignatureKind::Boolean(truth),
        }
    }

    /// A string constant, R-106: a `String` or, where declared, a `*u8`.
    fn text_constant_read(&mut self, bytes: Arc<[u8]>, declared: Option<Type>, span: Span) -> SignatureKind {
        let fits = declared.is_none_or(|declared| {
            declared == Type::scalar(Scalar::U8).pointer_to(self.db, false)
                || declared
                    .as_named(self.db)
                    .is_some_and(|named| queries::language_item(self.db, "string") == Some(named))
        });
        match declared {
            Some(declared) if !fits => self.literal_refuse("a string literal", declared, span),
            _ => SignatureKind::Text { bytes, declared },
        }
    }

    /// Whether a constant's value may wrap into its declared type, R-120, which the constant's own body checks.
    fn constant_may_wrap(&self, declared: Type) -> bool {
        !implicit_variants(self.db, declared).is_empty()
    }

    /// The error of a literal its constant's declared type does not take, silent for a type already in error.
    fn literal_refuse(&mut self, literal: &str, declared: Type, span: Span) -> SignatureKind {
        if self.constant_may_wrap(declared) {
            return SignatureKind::Constant(declared);
        }
        if !declared.is_error() {
            let message = format!("expected `{}`, found {literal}", type_name(self.db, declared));
            self.error(Code::TypeMismatch, message, span, literal);
        }
        SignatureKind::Error
    }

    /// The type a type expression names, R-030, R-106: a scalar, a declared type, a compile time parameter, `*T`,
    /// `*mut T`, `?T`, `T[count]`, a constructor's `Slice(T)`, `fn(T) -> U` or `scope.T`.
    pub(super) fn type_read(&mut self, node: NodeIndex) -> Type {
        let around = self.seen.form_begin(|| self.view.span(node));
        let written = self.type_kind_read(node);
        self.seen.form_end(around);
        written
    }

    /// `type_read` by what the node is.
    fn type_kind_read(&mut self, node: NodeIndex) -> Type {
        let view = &self.view;
        match view.kind(node) {
            NodeKind::Error => Type::ERROR,
            NodeKind::Paren => match view.slot(node, 0) {
                Some(inner) => self.type_read(inner),
                None => Type::ERROR,
            },
            NodeKind::CompileTime => self.parameter_declare(node, CompileTimeKind::Type),
            NodeKind::Call => self.application_read(node),
            NodeKind::Index => self.sizes_read(node),
            NodeKind::Identifier if let Some(parameter) = self.parameter_named_by(node) => {
                if parameter.kind == CompileTimeKind::Type {
                    return parameter.meaning;
                }
                let (name, span) = (self.view.token_text(node), self.view.token_span(node));
                self.error(Code::KindWrong, format!("`{name}` is a value, no type"), span, "a type goes here");
                Type::ERROR
            }
            NodeKind::Identifier | NodeKind::Member => {
                let Some(names) = path_names(view, node) else { harness::not_supported("P1a") };
                let PathName { text: first, span } = names[0];
                if let Some(bound) = local_named(self.db, self.scope, self.locals, first, view.mark(node)) {
                    self.diagnostics.push(local_type_error(first, span, bound.span));
                    return Type::ERROR;
                }
                if let Some(parameter) = self.parameter_find(first) {
                    return self.type_member_read(parameter, &names);
                }
                let whole = view.span(node);
                match self.path_find(&names, "type") {
                    Some(found) => {
                        let PathName { text: name, span } = names[names.len() - 1];
                        self.type_of_found(found, name, span, whole)
                    }
                    None => Type::ERROR,
                }
            }
            NodeKind::Chain => self.prefixed_type_read(&self.view.children(node)),
            NodeKind::Function => {
                self.nested_function_tags_refuse(node);
                let function = self.function_read(node, Implementation::Missing);
                if function.result.is_error() || function.parameters.contains(&Type::ERROR) {
                    return Type::ERROR;
                }
                Type::function(self.db, &function.parameters, function.result)
            }
            NodeKind::Union => self.union_read(node),
            NodeKind::Tuple => self.tuple_read(node),
            kind if is_value_literal(kind) => {
                let message = format!("`{}` is a value, no type", view.text(node));
                self.error(Code::KindWrong, message, self.view.span(node), "a type goes here");
                Type::ERROR
            }
            NodeKind::Struct | NodeKind::Enum => harness::not_supported("P6"),
            // `-> root: u64`, R-319.
            NodeKind::Named => harness::not_supported("P7"),
            _ => harness::not_supported("P5"),
        }
    }

    /// Stops at a form that `phase` brings, which `node` is.
    fn form_refuse(&self, node: NodeIndex, phase: &'static str) -> ! {
        self.seen.form_begin(|| self.view.span(node));
        harness::not_supported(phase)
    }

    /// No declaration holds the tags of a function type that stands within a type, so nothing would read them. The type
    /// of a constant whose value is a name is read here too, and its tags wait with them.
    fn nested_function_tags_refuse(&self, function: NodeIndex) {
        let parameters = self.view.slot(function, 1).map(|list| self.view.children(list)).unwrap_or_default();
        if parameters.into_iter().chain(self.view.slot(function, 2)).any(|item| self.view.is_tagged(item)) {
            harness::not_supported("P5");
        }
    }

    /// `(A, B)`, R-213; the names of a returned tuple's parts serve its function's clauses, R-319.
    fn tuple_read(&mut self, node: NodeIndex) -> Type {
        let nodes = self.view.children(node);
        if nodes.len() < 2 {
            let (message, help) = match nodes.as_slice() {
                [] => ("`()` is no type", "the empty product is `void`"),
                _ => ("a tuple has two parts or more", "write the part's own type"),
            };
            let error = Diagnostic::error(Code::KindWrong, message)
                .with_primary(self.view.span(node), "no type")
                .with_help(help);
            self.diagnostics.push(error);
            return Type::ERROR;
        }
        if nodes.iter().any(|&part| self.view.kind(part) == NodeKind::Named) {
            harness::not_supported("P7");
        }
        let parts: Vec<Type> = nodes.into_iter().map(|part| self.type_read(part)).collect();
        if parts.contains(&Type::ERROR) { Type::ERROR } else { Type::tuple(self.db, &parts) }
    }

    /// `T.Item`, a type attached to what the parameter `T` stands for, R-223.
    fn type_member_read(&mut self, parameter: ParameterMeaning, names: &[PathName<'_>]) -> Type {
        let PathName { text: name, span } = names[0];
        if parameter.kind != CompileTimeKind::Type {
            self.error(Code::KindWrong, format!("`{name}` is a value, no type"), span, "a type goes here");
            return Type::ERROR;
        }
        let mut owner = parameter.meaning;
        for &PathName { text: name, span } in &names[1..] {
            let member = Type::member(self.db, owner, name_intern(self.db, name));
            if member.is_error() {
                if !owner.is_error() {
                    let message = format!("`{}` attaches no type `{name}`", type_name(self.db, owner));
                    self.error(Code::NameUnknown, message, span, "no such type");
                }
                return Type::ERROR;
            }
            if let Some(unseen) = attachment_unseen(self.db, &[self.scope.file], owner, name) {
                self.diagnostics.extend(Found::Private(unseen).missing(self.db, "type", name, span));
                return Type::ERROR;
            }
            owner = member;
        }
        owner
    }

    /// The type the last name of a path finds, `whole` the span of the path.
    fn type_of_found(&mut self, found: Found, name: &str, span: Span, whole: Span) -> Type {
        match found {
            Found::Scalar(scalar) => {
                self.seen.typed(|| whole, Type::scalar(scalar));
                Type::scalar(scalar)
            }
            Found::Lanes(lanes) => {
                let written = Type::lanes(self.db, lanes);
                self.seen.typed(|| whole, written);
                written
            }
            Found::TypeOfTypes => harness::not_supported("P3"),
            Found::Scope(_) | Found::Mark(_) => {
                self.error(Code::KindWrong, format!("`{name}` is no type"), span, "a type goes here");
                Type::ERROR
            }
            missing @ (Found::Private(_) | Found::Unset(_) | Found::Nothing { .. }) => {
                if let Some(phase) =
                    lang::later_type_phase(name).filter(|_| missing == Found::Nothing { silent: false })
                {
                    harness::not_supported(phase);
                }
                self.diagnostics.extend(missing.missing(self.db, "type", name, span));
                Type::ERROR
            }
            Found::Declarations(named) => {
                let entry = named.first_entry();
                self.seen.uses(span, Target::Declaration(entry.declaration));
                if entry.kind == DeclarationKind::Type {
                    let taken = queries::type_parameters(self.db, entry.declaration).parameters.len();
                    if taken > 0 {
                        let message = format!("`{name}` takes {taken} arguments, given none");
                        self.error(Code::ArgumentsInvalid, message, span, "a constructor of types");
                        return Type::ERROR;
                    }
                    let written = Type::named(self.db, entry.declaration);
                    self.seen.typed(|| whole, written);
                    return written;
                }
                if entry.faulty {
                    return Type::ERROR;
                }
                if let Some(attached) = attached_type(self.db, entry.declaration) {
                    self.seen.typed(|| whole, attached);
                    return attached;
                }
                if let Some(named) = constant_named_type(self.db, entry.declaration) {
                    self.seen.typed(|| whole, named);
                    return named;
                }
                self.error(Code::KindWrong, format!("`{name}` is no type"), span, "a type goes here");
                Type::ERROR
            }
        }
    }

    /// The compile time parameter a name means.
    fn parameter_find(&self, name: &str) -> Option<ParameterMeaning> {
        let index = self.parameters.iter().position(|parameter| name_text(self.db, parameter.name) == name)?;
        let argument = self.arguments.get(index).copied();
        let meaning = argument.unwrap_or_else(|| Type::parameter(self.db, index as u32));
        Some(ParameterMeaning { meaning, kind: self.parameters[index].kind })
    }

    /// The compile time parameter a node names, `None` where a local of an inner block has the name, R-210. A function
    /// known at compile time and a capture are locals themselves.
    fn parameter_named_by(&self, node: NodeIndex) -> Option<ParameterMeaning> {
        let name = self.view.token_text(node);
        let parameter = self.parameter_find(name)?;
        let may_be_shadowed = matches!(parameter.kind, CompileTimeKind::Type | CompileTimeKind::Value);
        let is_shadowed =
            may_be_shadowed && local_named(self.db, self.scope, self.locals, name, self.view.mark(node)).is_some();
        (!is_shadowed).then_some(parameter)
    }

    /// Reports a compile time parameter that shadows a constant, R-210.
    fn parameter_shadow_check(&mut self, name: NodeIndex) {
        let (text, span) = (self.view.token_text(name), self.view.token_span(name));
        self.diagnostics.extend(scopes::local_shadow_error(self.db, self.scope, text, span));
    }

    /// `*T`, `*mut T`, `?T` and any run of them. Neighbouring symbols are one token, `**T` and `??T`, and each applies to
    /// what stands after it. `children` are the operators and the type after them.
    pub(super) fn prefixed_type_read(&mut self, children: &[NodeIndex]) -> Type {
        if self.is_undeclared_bang(children) {
            return Type::ERROR;
        }
        let is_address = |&child: &NodeIndex| {
            self.view.kind(child) == NodeKind::Operator && self.view.token_text(child).contains('&')
        };
        if let Some(operator) = children.iter().copied().find(is_address) {
            let message = "a pointer's type is written `*T`, and `&` points to a value".to_owned();
            self.error(Code::OperatorUnknown, message, self.view.token_span(operator), "no operator of a type");
            return Type::ERROR;
        }
        let Some((&last, operators)) = children.split_last() else { harness::not_supported("P1a") };
        let is_operator = self.view.kind(last) == NodeKind::Operator;
        if is_operator && self.view.token_text(last).bytes().all(|symbol| symbol == b'*') {
            let message = "`*` points to the type after it, `*T`, and none stands there".to_owned();
            self.error(Code::OperatorUnknown, message, self.view.token_span(last), "no type");
            return Type::ERROR;
        }
        let mut prefixes = Vec::new();
        for &operator in operators {
            if self.view.kind(operator) != NodeKind::Operator {
                harness::not_supported("P1a");
            }
            for symbol in self.view.token_text(operator).bytes() {
                prefixes.push(TypePrefix { operator, symbol });
            }
        }
        let Some(innermost) = prefixes.last() else { harness::not_supported("P1a") };
        let mut is_mutable = innermost.symbol == b'*' && self.view.kind(last) == NodeKind::Mut;
        let operand = if is_mutable { self.view.slot(last, 0) } else { Some(last) };
        let Some(operand) = operand else { return Type::ERROR };
        let mut written = self.type_read(operand);
        for prefix in prefixes.iter().rev() {
            if written.is_error() {
                return Type::ERROR;
            }
            written = match prefix.symbol {
                b'?' => self.type_operator_apply("?_", &[written], prefix.operator),
                b'*' => written.pointer_to(self.db, is_mutable),
                // `..$Values`, R-209.
                _ => harness::not_supported("P5"),
            };
            is_mutable = false;
        }
        written
    }

    /// Whether a type is written `T ! E`, which the chain's own check reports, since no scope declares an infix `!`,
    /// R-257.
    fn is_undeclared_bang(&self, children: &[NodeIndex]) -> bool {
        let [_, operator, _] = *children else { return false };
        self.view.token_text(operator) == "!" && !precedence::is_declared(self.db, "!", Fixity::Infix)
    }

    /// `$T` or `$count` in a parameter's or the result's type, which declares a compile time parameter at its first
    /// use, R-051.
    fn parameter_declare(&mut self, node: NodeIndex, kind: CompileTimeKind) -> Type {
        let name = self.view.slot(node, 0).filter(|&name| self.view.kind(name) == NodeKind::Identifier);
        let Some(declared) = name else { harness::not_supported("P5") };
        let name = self.view.token_text(declared);
        if !self.declares {
            return self.parameter_misplaced_refuse(node, name);
        }
        self.writes_binding = true;
        if let Some(declared) = self.parameter_find(name) {
            if declared.kind == kind {
                return declared.meaning;
            }
            let span = self.view.token_span(node);
            self.error(Code::KindWrong, format!("`${name}` is both a type and a value"), span, "declared before");
            return Type::ERROR;
        }
        self.parameter_shadow_check(declared);
        self.parameter_add(name, kind)
    }

    /// The error of a `$T` that stands in no parameter's and in no result's type, R-084.
    fn parameter_misplaced_refuse(&mut self, node: NodeIndex, name: &str) -> Type {
        // The parameter of a function type that a value has would be bound at each call of the value.
        if self.reads_function_type {
            harness::not_supported("P5");
        }
        let message =
            format!("`${name}` declares a compile time parameter, which only a parameter's or a result's type does");
        let error =
            Diagnostic::error(Code::KindWrong, message).with_primary(self.view.span(node), "neither stands here");
        self.diagnostics.push(match self.parameter_find(name) {
            Some(_) => error.with_help(format!("write `{name}`, which the signature declares")),
            None => error.with_help(format!("declare it in the type of a parameter, `value: ${name}`")),
        });
        Type::ERROR
    }

    fn parameter_add(&mut self, name: &str, kind: CompileTimeKind) -> Type {
        self.parameters.push(CompileTimeParameter { name: name_intern(self.db, name), kind });
        Type::parameter(self.db, self.parameters.len() as u32 - 1)
    }

    /// The locals a literal captures, its first compile time parameters. The body around it reports what is wrong with
    /// the list, where the locals are known.
    fn captures_declare(&mut self, literal: NodeIndex) {
        for capture in self.view.slot(literal, 0).map(|list| self.view.children(list)).unwrap_or_default() {
            let mutable = self.view.kind(capture) == NodeKind::Mut;
            let name = if mutable { self.view.slot(capture, 0) } else { Some(capture) };
            let name = name.map_or("", |name| self.view.token_text(name));
            self.parameter_add(name, CompileTimeKind::Capture { mutable });
        }
    }

    /// Reports the capture list of a function that is no literal passed to a call, `const add := fn[total]() {}`.
    fn captures_refuse(&mut self, function: NodeIndex) {
        let captures = self.view.slot(function, 0).map(|list| self.view.children(list)).unwrap_or_default();
        if let Some(&first) = captures.first() {
            let message = "a constant's function captures nothing".to_owned();
            self.error(Code::KindWrong, message, self.view.token_span(first), "captured here");
        }
    }

    /// `$step: fn(n: T) -> T`, a function known at compile time, R-053. Its type is the parameter itself, whose
    /// argument is the function passed.
    fn known_function_declare(&mut self, name: NodeIndex, written: NodeIndex) -> Type {
        let function_type = self.type_read(written);
        if function_type.is_error() {
            return Type::ERROR;
        }
        if function_type.as_function(self.db).is_none() {
            // `$count: u64`, a value.
            harness::not_supported("P5");
        }
        let (text, span) = (self.view.token_text(name), self.view.token_span(name));
        if self.parameter_find(text).is_some() {
            self.error(Code::NameTaken, format!("`${text}` is declared twice"), span, "declared before");
            return Type::ERROR;
        }
        self.parameter_add(text, CompileTimeKind::Function(function_type))
    }

    /// A value argument, a `u64`: a number, a parameter or a constant; any other value waits for the interpreter.
    pub(super) fn value_read(&mut self, node: NodeIndex) -> Type {
        let around = self.seen.form_begin(|| self.view.span(node));
        let value = self.value_kind_read(node);
        self.seen.form_end(around);
        value
    }

    /// `value_read` by what the node is.
    fn value_kind_read(&mut self, node: NodeIndex) -> Type {
        let span = self.view.span(node);
        let value = match self.view.kind(node) {
            NodeKind::CompileTime => return self.parameter_declare(node, CompileTimeKind::Value),
            NodeKind::Paren => {
                return self.view.slot(node, 0).map_or(Type::ERROR, |inner| self.value_read(inner));
            }
            NodeKind::Number => {
                let written = self.view.number_text(node, false);
                match self.number_constant_read(&written, Some(Type::scalar(Scalar::U64)), span) {
                    SignatureKind::Integer { value, .. } => value,
                    _ => return Type::ERROR,
                }
            }
            NodeKind::Identifier | NodeKind::Member => {
                let name = self.view.token_text(node);
                if self.view.kind(node) == NodeKind::Identifier {
                    match self.parameter_named_by(node) {
                        Some(parameter) if parameter.kind == CompileTimeKind::Value => return parameter.meaning,
                        Some(parameter) => {
                            let found = match parameter.kind {
                                CompileTimeKind::Type | CompileTimeKind::Value => "a type, no value",
                                CompileTimeKind::Function(_) => "a function, no number",
                                CompileTimeKind::Capture { .. } => "a local, whose value the compiler does not know",
                            };
                            let message = format!("`{name}` is {found}");
                            self.error(Code::KindWrong, message, span, "a value goes here");
                            return Type::ERROR;
                        }
                        None if name == "_" => harness::not_supported("P5"),
                        None => {}
                    }
                }
                let Some(names) = path_names(&self.view, node) else { harness::not_supported("P3") };
                let Some(found) = self.path_find(&names, "constant") else { return Type::ERROR };
                let PathName { text: name, span } = names[names.len() - 1];
                if let Some(error) = found.missing(self.db, "constant", name, span) {
                    self.diagnostics.push(error);
                    return Type::ERROR;
                }
                let Some(declaration) = found.declaration() else {
                    if found != (Found::Nothing { silent: true }) {
                        self.error(Code::KindWrong, format!("`{name}` is no value"), span, "a value goes here");
                    }
                    return Type::ERROR;
                };
                self.seen.uses(span, Target::Declaration(declaration));
                if states_no_number(self.db, declaration) {
                    harness::not_supported("P3");
                }
                let Some(signature) = named_signature(self.db, declaration) else { return Type::ERROR };
                match signature.kind {
                    SignatureKind::Integer { value, .. } => value,
                    SignatureKind::Character(character) => Integer::positive(u128::from(u32::from(character))),
                    SignatureKind::Error => return Type::ERROR,
                    SignatureKind::Constant(own) if own.as_scalar().is_some_and(Scalar::is_integer) => {
                        match self.integer_evaluated(declaration, own) {
                            Some(Some(value)) => value,
                            Some(None) => {
                                self.tagged_read_report(span);
                                return Type::ERROR;
                            }
                            None => return Type::ERROR,
                        }
                    }
                    _ => harness::not_supported("P3"),
                }
            }
            _ => match self.count_read(node) {
                Some(value) => value,
                None => return Type::ERROR,
            },
        };
        match lang::integer_literal(Scalar::U64, value) {
            Ok(bits) => Type::value(self.db, bits as u64),
            Err(lang::LiteralError::OutOfRange { minimum, maximum }) => {
                let message = format!("`{value}` is out of the range of `u64`, {minimum} to {maximum}");
                self.error(Code::LiteralInvalid, message, span, "out of range");
                Type::ERROR
            }
        }
    }

    /// The types and values of the arguments of the constructor or type operator `name`, `None` after a mistake.
    fn arguments_read(
        &mut self,
        name: &str,
        parameters: &[CompileTimeParameter],
        nodes: &[NodeIndex],
    ) -> Option<Vec<Type>> {
        let mut arguments: Vec<Type> = Vec::with_capacity(nodes.len());
        for (&node, parameter) in nodes.iter().zip(parameters) {
            arguments.push(match parameter.kind {
                CompileTimeKind::Value => self.value_read(node),
                _ if is_value_literal(self.view.kind(node)) => {
                    let message = self.type_wanted_message(name, parameter.name, node);
                    let error = Diagnostic::error(Code::KindWrong, message)
                        .with_primary(self.view.span(node), "a type goes here")
                        .with_help(constructor_declared(self.db, name, parameters));
                    self.diagnostics.push(error);
                    Type::ERROR
                }
                _ => self.type_read(node),
            });
        }
        (!arguments.contains(&Type::ERROR)).then_some(arguments)
    }

    /// The message of a value given where the constructor `name` takes a type, `Stack(4, u32)`.
    fn type_wanted_message(&self, name: &str, parameter: NameId, given: NodeIndex) -> String {
        let (parameter, given) = (name_text(self.db, parameter), self.view.text(given));
        format!("`{name}` takes a type for `{parameter}`, found `{given}`")
    }

    /// `Slice(*T)` and `meta.storage(T, count)`: a type constructor over its arguments, R-051.
    fn application_read(&mut self, node: NodeIndex) -> Type {
        let Some(callee) = self.view.slot(node, 0) else { return Type::ERROR };
        let nodes = self.view.slot(node, 1).map(|list| self.view.children(list)).unwrap_or_default();
        let Some(names) = path_names(&self.view, callee) else { harness::not_supported("P5") };
        // A bit-field of C's, `bits(3)`, which a `.ni` alone declares, R-227.
        if matches!(names.as_slice(), [PathName { text: "bits", .. }]) && self.is_interface() {
            harness::not_supported("P8");
        }
        let Some(found) = self.path_find(&names, "type") else { return Type::ERROR };
        let PathName { text: name, span } = names[names.len() - 1];
        let whole = self.view.span(node);
        let named = match found {
            Found::Declarations(named) if named.first_entry().faulty => return Type::ERROR,
            Found::Declarations(named) => named,
            found => return self.type_of_found(found, name, span, whole),
        };
        let declaration = named.first();
        self.seen.uses(span, Target::Declaration(declaration));
        let takes = |reader: &mut Self, count: usize| {
            let message = format!("`{name}` takes {count} arguments, given {}", nodes.len());
            reader.error(Code::ArgumentsInvalid, message, span, "applied here");
            Type::ERROR
        };
        if declaration_kind(self.db, declaration) == Some(DeclarationKind::Type) {
            let head = queries::type_parameters(self.db, declaration);
            if head.is_unparsed {
                return Type::ERROR;
            }
            if head.parameters.len() != nodes.len() || nodes.is_empty() {
                return takes(self, head.parameters.len());
            }
            let Some(arguments) = self.arguments_read(name, &head.parameters, &nodes) else { return Type::ERROR };
            if let Some(missed) = requirement_missed(
                self.db,
                [self.scope.file, declaration.file(self.db)],
                &head.requirements,
                &arguments,
            ) {
                self.diagnostics.push(missed.error(&format!("`{name}`"), self.view.span(node), "here"));
                return Type::ERROR;
            }
            let written = self.sized(Type::declared(self.db, declaration, &arguments), node);
            self.seen.typed(|| whole, written);
            return written;
        }
        let Some(signature) = named_signature(self.db, declaration) else { return Type::ERROR };
        match signature.kind {
            SignatureKind::Primitive(Primitive::CFunction) => {
                let [function] = nodes.as_slice() else { return takes(self, 1) };
                self.c_function_type_read(*function)
            }
            SignatureKind::Primitive(Primitive::CType) => {
                let [name] = nodes.as_slice() else { return takes(self, 1) };
                self.c_number_read(*name)
            }
            SignatureKind::Primitive(Primitive::Storage) => {
                let [element, count] = nodes.as_slice() else { return takes(self, 2) };
                let (element, count) = (self.type_read(*element), self.value_read(*count));
                if element.is_error() || count.is_error() {
                    return Type::ERROR;
                }
                self.sized(Type::storage(self.db, element, count), node)
            }
            SignatureKind::Error => Type::ERROR,
            SignatureKind::Function(_) | SignatureKind::TypeFunction | SignatureKind::Primitive(_) => {
                harness::not_supported("P3")
            }
            _ => {
                self.error(Code::KindWrong, format!("`{name}` is no type"), span, "a type goes here");
                Type::ERROR
            }
        }
    }

    /// `written` unless it is past the bound on a type's parts, an error at `node`.
    fn sized(&mut self, written: Type, node: NodeIndex) -> Type {
        if !written.is_too_large(self.db) {
            return written;
        }
        let message = format!("this type is built of more than {} types", super::types::TYPE_PARTS_MAX);
        self.error(Code::ArgumentsInvalid, message, self.view.span(node), "too large");
        Type::ERROR
    }

    /// `T[count]` and its composite forms up to four sizes, in index order: `u8[3][4]` is three rows of four, R-277.
    fn sizes_read(&mut self, node: NodeIndex) -> Type {
        let mut sizes = Vec::new();
        let mut element = node;
        while self.view.kind(element) == NodeKind::Index {
            let list = self.view.slot(element, 1).map(|list| self.view.children(list)).unwrap_or_default();
            // `T[]` is a dynamic array.
            let [size] = list.as_slice() else { harness::not_supported("P5") };
            sizes.push(*size);
            match self.view.slot(element, 0) {
                Some(inner) => element = inner,
                None => return Type::ERROR,
            }
        }
        sizes.reverse();
        if sizes.len() > SIZES_MAX {
            let message =
                format!("a type takes at most {SIZES_MAX} sizes, given {}; parenthesize the inner array", sizes.len());
            self.error(Code::ArgumentsInvalid, message, self.view.span(sizes[SIZES_MAX]), "a fifth size");
            return Type::ERROR;
        }
        let mut arguments = vec![self.type_read(element)];
        for &size in &sizes {
            arguments.push(self.value_read(size));
        }
        self.type_operator_apply(&format!("_{}", "[_]".repeat(sizes.len())), &arguments, node)
    }

    /// The type an operator of `language/core` on types gives, `type.(?_)` or `type.(_[_])`.
    fn type_operator_apply(&mut self, name: &str, arguments: &[Type], node: NodeIndex) -> Type {
        if arguments.contains(&Type::ERROR) {
            return Type::ERROR;
        }
        let span = self.view.token_span(node);
        if name == "?_" && queries::language_item(self.db, "option").is_none() && !prelude_broken(self.db) {
            let message = "`?T` is an `Option(T)`, and `language/core.nl` marks no `@lang(.option)`".to_owned();
            self.error(Code::LanguageItemInvalid, message, span, "an option");
            return Type::ERROR;
        }
        match type_operator(self.db, name, arguments) {
            Some(Ok(written)) => self.sized(written, node),
            Some(Err(message)) => {
                self.error(Code::ArgumentsInvalid, message, span, "applied here");
                Type::ERROR
            }
            None if prelude_broken(self.db) => Type::ERROR,
            None => {
                let message = format!("`language/core.nl` declares no type operator `type.({name})`");
                self.error(Code::OperatorUnknown, message, span, "applied here");
                Type::ERROR
            }
        }
    }

    /// What a path's last name finds; `None` once a name before it that is no scope, or that finds nothing, is reported,
    /// or its error stands elsewhere.
    pub(super) fn path_find(&mut self, names: &[PathName<'_>], what: &str) -> Option<Found> {
        let texts = path_texts(names);
        let walk = path_walk(self.db, self.scope, &texts);
        path_seen(self.db, self.seen, names.iter().map(|name| name.span), &walk);
        if walk.steps.len() == names.len() {
            return Some(walk.found);
        }
        let PathName { text: name, span } = names[walk.steps.len() - 1];
        match walk.found.missing(self.db, "scope", name, span) {
            Some(error) => self.diagnostics.push(error),
            None if walk.found.is_faulty() || walk.found == (Found::Nothing { silent: true }) => return None,
            None if what == "constant" => harness::not_supported("P3"),
            None => {
                // A scope literal is a constant until its phase, which its own signature names.
                let constant = walk.found.declaration().filter(|&constant| {
                    declaration_kind(self.db, constant) == Some(DeclarationKind::Constant)
                        && !constant_is_number(self.db, constant)
                });
                if constant.is_some_and(|constant| {
                    named_signature(self.db, constant).is_none_or(|signature| signature.kind == SignatureKind::Error)
                }) {
                    return None;
                }
                self.error(Code::KindWrong, format!("`{name}` is no scope"), span, "a scope goes here");
            }
        }
        None
    }

    /// An alias, its path checked to its end, so its uses need not report what it names, R-380.
    fn alias_read(&mut self, declaration: Declaration, node: NodeIndex) -> SignatureKind {
        let names = declaration_table(self.db, declaration);
        let entry = names.entry(declaration_name(self.db, declaration), declaration);
        let Some((entry, spans)) = entry.zip(binding_spans(self.db, &self.view, node, declaration)) else {
            return SignatureKind::Error;
        };
        let import = self.view.slot(node, 2).filter(|&value| self.view.kind(value) == NodeKind::ScopeImport);
        if let Some(error) = import.and_then(|import| import_path_error(&self.view, import)) {
            self.diagnostics.push(error);
            return SignatureKind::Error;
        }
        let error = import.and_then(|import| self.bare_import_error(import, self.import_target(import)));
        if let Some(error) = error {
            self.diagnostics.push(error);
            return SignatureKind::Error;
        }
        let target = names.text_of(entry.target);
        if import.is_some_and(|import| self.view.slot(import, 1).is_some())
            && self.import_arguments_read(declaration).is_none()
        {
            return SignatureKind::Error;
        }
        let walk = target_walk(self.db, declaration, target);
        self.alias_seen(node, &spans.path, &walk);
        let name = |index: usize| target.rsplit('.').rev().nth(target.split('.').count() - spans.path.len() + index);
        let last = walk.steps.len().saturating_sub(1);
        if let (Some(name), Some(&span)) = (name(last), spans.path.get(last))
            && let Some(error) = walk.found.missing(self.db, "declaration", name, span)
        {
            self.diagnostics.push(error);
            return SignatureKind::Error;
        }
        if matches!(walk.found, Found::Nothing { .. }) {
            return SignatureKind::Error;
        }
        // A member of a value is a value of its own, a constant, unless a pattern takes it apart, R-212.
        if walk.steps.len() < spans.path.len() {
            let name = self.view.slot(node, 0).map(|name| self.view.kind(name));
            if matches!(name, Some(NodeKind::Literal | NodeKind::WholePattern)) {
                harness::not_supported("P6");
            }
            if !matches!(walk.found, Found::Declarations(_)) {
                harness::not_supported("P3");
            }
            return self.constant_untyped_read(declaration);
        }
        SignatureKind::Alias(name_intern(self.db, target))
    }

    /// Records an alias's path, whose last name is a use of each overload it finds, and the import the path starts from.
    fn alias_seen(&self, node: NodeIndex, path: &[Span], walk: &Walk) {
        if !self.seen.is_recording() {
            return;
        }
        path_seen(self.db, self.seen, path.iter().copied(), walk);
        if let (Some(&span), Found::Declarations(named)) = (path.last(), &walk.found)
            && walk.steps.len() == path.len()
        {
            named.entries().for_each(|entry| self.seen.uses(span, Target::Declaration(entry.declaration)));
        }
        let mut start = self.view.slot(node, 2);
        while let Some(member) = start.filter(|&start| self.view.kind(start) == NodeKind::Member) {
            start = self.view.slot(member, 0);
        }
        if let Some(import) = start.filter(|&start| self.view.kind(start) == NodeKind::ScopeImport) {
            self.import_read(import);
        }
    }

    /// What an import binds: the scope of its path, or with arguments the file under them, R-238.
    fn import_signature_read(&mut self, declaration: Declaration, import: NodeIndex) -> SignatureKind {
        if let Some(error) = import_path_error(&self.view, import) {
            self.diagnostics.push(error);
            return SignatureKind::Error;
        }
        let target = self.import_read(import);
        if self.view.slot(import, 1).is_none() {
            let error = self.bare_import_error(import, target);
            let is_whole = error.is_none();
            self.diagnostics.extend(error);
            return SignatureKind::Import(target.filter(|_| is_whole));
        }
        let file = self.import_arguments_read(declaration);
        SignatureKind::Import(file.map(ScopeTarget::File))
    }

    /// The error of an import without arguments that leaves a parameter without a default unset.
    fn bare_import_error(&self, import: NodeIndex, target: Option<ScopeTarget>) -> Option<Diagnostic> {
        if self.view.slot(import, 1).is_some() {
            None
        } else {
            bare_import_error(self.db, target, self.view.span(import))
        }
    }

    /// The file under the arguments that the import of a declaration's statement sets, `None` where they are in error.
    fn import_arguments_read(&mut self, declaration: Declaration) -> Option<SourceFile> {
        if queries::needs_too_long(self.db, declaration) {
            // The body of an alias says what it needs, and an import has none.
            if declaration_kind(self.db, declaration) == Some(DeclarationKind::Import) {
                self.diagnostics.extend(scopes::needs_diagnostics(self.db, declaration));
            }
            return None;
        }
        let holder = statement_first(self.db, declaration)?;
        if let Some(literal) = ImportLiteral::read(holder, &self.view) {
            arguments_seen(self.db, literal, self.seen);
        }
        let instance = queries::import_instance(self.db, holder);
        self.diagnostics.extend(instance.diagnostics.iter().cloned());
        instance.file
    }

    /// The scope an import's path names, a use of it recorded.
    fn import_read(&self, import: NodeIndex) -> Option<ScopeTarget> {
        let path = self.view.slot(import, 0)?;
        let target = self.import_target(import);
        if let Some(ScopeTarget::File(file)) = target {
            self.seen.uses(self.view.span(path), Target::Scope(file));
        }
        target
    }

    fn import_target(&self, import: NodeIndex) -> Option<ScopeTarget> {
        import_scope(self.db, &string_value(&self.view, self.view.slot(import, 0)?)?)
    }

    /// Whether a constant's value is written as a type is: `*u8`, `u64[4]`, `Slice(*T)` or a name that finds one.
    fn is_type_written(&self, constant: Declaration, value: NodeIndex) -> bool {
        type_head(&self.view, value).is_some_and(|path| self.is_type_named(constant, path))
    }

    /// Whether a path in a constant's value finds a type or a compile time parameter around the constant.
    fn is_type_named(&self, constant: Declaration, path: NodeIndex) -> bool {
        let Some(names) = path_names(&self.view, path) else { return false };
        let texts = path_texts(&names);
        if texts.len() == 1 && is_parameter_around(self.db, constant, texts[0]) {
            return true;
        }
        let walk = path_walk(self.db, self.scope, &texts);
        match walk.found {
            Found::Scalar(_) | Found::Lanes(_) => walk.steps.len() == names.len(),
            Found::Declarations(named) => {
                walk.steps.len() == names.len() && is_type_declaration(self.db, named.first())
            }
            _ => false,
        }
    }

    /// A constant whose value is written as a type, `const Row := u64[4];`, which names that type, R-071.
    fn named_type_read(&mut self, constant: Declaration, written: NodeIndex) -> SignatureKind {
        // A type of the parameters around the constant is another one in each instance.
        if self.names_parameter_around(constant, written) {
            harness::not_supported("P5");
        }
        let named = self.type_read(written);
        if named.is_error() { SignatureKind::Error } else { SignatureKind::Type(named) }
    }

    /// Whether a name anywhere in `written` is that of a compile time parameter around the constant.
    fn names_parameter_around(&self, constant: Declaration, written: NodeIndex) -> bool {
        let mut nodes = vec![written];
        while let Some(node) = nodes.pop() {
            let is_name = self.view.kind(node) == NodeKind::Identifier;
            if is_name && is_parameter_around(self.db, constant, self.view.token_text(node)) {
                return true;
            }
            nodes.extend(self.view.children(node));
        }
        false
    }

    /// A constant without a type whose value has one of its own, R-070: its type is its value's, and what is wrong with
    /// a value that has none is said here.
    fn constant_untyped_read(&mut self, declaration: Declaration) -> SignatureKind {
        // `body_check` says which constant is too far, or that it needs itself.
        if queries::needs_too_long(self.db, declaration) {
            return SignatureKind::Error;
        }
        let body = queries::constant_body(self.db, declaration);
        let written = body.result();
        if written.is_error() {
            if let Some(phase) = body.waits_for.filter(|_| body.diagnostics.is_empty()) {
                harness::not_supported(phase);
            }
            self.diagnostics.extend(body.diagnostics.iter().cloned());
            return SignatureKind::Error;
        }
        SignatureKind::Constant(written)
    }

    /// Whether a path leads to a name through scopes alone, so that it is no member of a value.
    fn path_ends(&self, names: &[PathName<'_>]) -> bool {
        let texts = path_texts(names);
        let walk = path_walk(self.db, self.scope, &texts);
        walk.steps.len() == names.len() || !matches!(walk.found, Found::Declarations(_))
    }

    /// A constant with a type whose value is another constant's, R-198: an untyped one takes the type as a literal
    /// does, R-261, and any other has it already.
    fn constant_read(
        &mut self,
        declaration: Declaration,
        names: &[PathName<'_>],
        declared: NodeIndex,
    ) -> SignatureKind {
        let declared = self.type_read(declared);
        let Some(found) = self.path_find(names, "constant") else { return SignatureKind::Error };
        let PathName { text: name, span } = names[names.len() - 1];
        if let Some(error) = found.missing(self.db, "constant", name, span) {
            self.diagnostics.push(error);
            return SignatureKind::Error;
        }
        let Found::Declarations(named) = found else {
            if found != (Found::Nothing { silent: true }) {
                self.error(Code::KindWrong, format!("`{name}` is no value"), span, "a value goes here");
            }
            return SignatureKind::Error;
        };
        self.seen.uses(span, Target::Declaration(named.first()));
        // An edit replaces the value, which is the whole path.
        let value_span = Span::new(span.file, names[0].span.start, span.end);
        // `body_check` says which constant is too far, or that it needs itself.
        if queries::needs_too_long(self.db, declaration) {
            return SignatureKind::Error;
        }
        let kind = queries::declaration_signature(self.db, named.first()).kind.clone();
        let own = match &kind {
            SignatureKind::Integer { value, declared: None } => {
                return self.number_constant_read(&value.to_string(), Some(declared), value_span);
            }
            SignatureKind::Integer { declared: Some(own), .. } | SignatureKind::Float { declared: Some(own), .. } => {
                *own
            }
            SignatureKind::Float { literal, declared: None } => {
                return self.number_constant_read(name_text(self.db, *literal), Some(declared), value_span);
            }
            SignatureKind::Character(character) => {
                return self.character_constant_read(*character, Some(declared), value_span);
            }
            SignatureKind::Struct(_)
            | SignatureKind::Union(_)
            | SignatureKind::Enum(_)
            | SignatureKind::CUnion(_)
            | SignatureKind::Distinct { .. }
            | SignatureKind::Type(_)
            | SignatureKind::Import(_) => {
                self.error(Code::KindWrong, format!("`{name}` is no value"), span, "a value goes here");
                return SignatureKind::Error;
            }
            SignatureKind::Boolean(_) => Type::scalar(Scalar::B8),
            SignatureKind::Constant(own) => *own,
            SignatureKind::Text { declared: Some(own), .. } => *own,
            SignatureKind::Text { bytes, declared: None } => {
                return self.text_constant_read(bytes.clone(), Some(declared), value_span);
            }
            // A function's name takes the type its place wants, which the constant's body checks.
            SignatureKind::Function(_) => return SignatureKind::Constant(declared),
            SignatureKind::Operator(_)
            | SignatureKind::Attached(_)
            | SignatureKind::Primitive(_)
            | SignatureKind::RequiredConstant(_)
            | SignatureKind::RequiredType
            | SignatureKind::Skipped => harness::not_supported("P3"),
            SignatureKind::TypeFunction | SignatureKind::Hook => harness::not_supported("P5"),
            SignatureKind::Error | SignatureKind::Alias(_) => return SignatureKind::Error,
        };
        if own == declared {
            return kind;
        }
        // Its body converts a `b8` and a `b1` into each other, R-115.
        let is_boolean = |written: Type| matches!(written.as_scalar(), Some(Scalar::B1 | Scalar::B8));
        if is_boolean(own) && is_boolean(declared) {
            return SignatureKind::Constant(declared);
        }
        if own.widens_to(declared) {
            return match kind {
                SignatureKind::Integer { value, .. } => {
                    self.number_constant_read(&value.to_string(), Some(declared), value_span)
                }
                _ => SignatureKind::Constant(declared),
            };
        }
        if self.constant_may_wrap(declared) {
            return SignatureKind::Constant(declared);
        }
        if !declared.is_error() {
            let message = format!("expected `{}`, found `{}`", type_name(self.db, declared), type_name(self.db, own));
            self.error(Code::TypeMismatch, message, span, "of another type");
        }
        SignatureKind::Error
    }

    /// The signature of a function type or literal: its parameters and result, `void` when it names none. A type takes
    /// no body, and may leave out its parameters' names, R-050.
    fn function_read(&mut self, function: NodeIndex, implementation: Implementation) -> FunctionSignature {
        let is_type = implementation != Implementation::Body;
        // An intrinsic has no body and may still be generic, as a shift is over its count, R-116.
        let is_generic = !is_type || matches!(implementation, Implementation::Intrinsic(_));
        if let Some(body) = self.view.slot(function, 5).filter(|_| is_type) {
            let span = self.view.token_span(body);
            let message = "a function type takes no body".to_owned();
            self.error(Code::UnexpectedToken, message, span, "a body");
        }
        if let Some(limit) = self.view.slot(function, 4) {
            // The counters of `limit calls` are one process's, R-067.
            let counts_calls =
                self.view.children(limit).into_iter().any(|entry| self.view.token_text(entry) == "calls");
            self.form_refuse(limit, if counts_calls { "P9" } else { "P5" });
        }
        let reads_function_type_around = std::mem::replace(&mut self.reads_function_type, is_type);
        // A `$T` in the type of a function's parameter is declared by that function, `$step: fn(item: T) -> $U`.
        let declares_around = self.declares;
        let mut names = Vec::new();
        let mut parameters = Vec::new();
        let mut marks = FunctionMarks::default();
        if let Some(list) = self.view.slot(function, 1) {
            for (position, parameter) in self.view.children(list).into_iter().enumerate() {
                let unmarked = self.view.unmarked(parameter).unwrap_or(parameter);
                if !is_type && self.type_parameter_declare(unmarked, position as u32) {
                    // A mark before it is a later phase's.
                    self.view.without_tags(parameter);
                    continue;
                }
                let form_around = self.seen.form_begin(|| self.view.span(parameter));
                let parameter = self.parameter_mark_take(parameter, &mut marks);
                if self.view.kind(parameter) != NodeKind::Parameter {
                    harness::not_supported("P1a");
                }
                if self.view.slot(parameter, 2).is_some() {
                    harness::not_supported("P2");
                }
                self.declares = is_generic || declares_around;
                // A function type's own parameters write it for the parameter that it is the type of.
                if is_generic {
                    self.writes_binding = false;
                }
                let first = self.view.slot(parameter, 0);
                let (name, parameter_type) = match (first, self.view.slot(parameter, 1)) {
                    (Some(marked), Some(written)) if self.view.kind(marked) == NodeKind::CompileTime => {
                        if is_type {
                            harness::not_supported("P5");
                        }
                        let Some(name) = self.view.slot(marked, 0) else { harness::not_supported("P5") };
                        (Some(name), self.known_function_declare(name, written))
                    }
                    (name, Some(node)) => (name, self.type_read(node)),
                    (Some(node), None) if is_type => (None, self.type_read(node)),
                    _ => harness::not_supported("P5"),
                };
                if self.writes_binding && is_generic {
                    self.binding_positions |= binding_position_bit(names.len());
                }
                if let Some(name) = name {
                    let span = self.view.token_span(name);
                    // A parameter's name in a function type is no local of the declaration.
                    if implementation == Implementation::Missing {
                        self.seen.typed(|| span, parameter_type);
                    } else {
                        self.seen.local(span, names.len() as u32, parameter_type, true);
                    }
                }
                names.push(name_intern(self.db, name.map_or("", |name| self.view.token_text(name))));
                parameters.push(parameter_type);
                self.declares = declares_around;
                self.seen.form_end(form_around);
            }
        }
        // A `$T` of the result alone is bound by what the call's place wants, R-051.
        self.declares = !is_type || declares_around;
        let result = match self.view.slot(function, 2) {
            Some(node) => {
                let result = self.result_mark_take(node, &mut marks);
                self.type_read(result)
            }
            None => self.void_type(function),
        };
        self.declares = declares_around;
        self.reads_function_type = reads_function_type_around;
        match self.view.slot(function, 3) {
            Some(requires) if is_generic && let Some(declaration) = self.declaration => {
                self.requirements = requirements_read(
                    self.db,
                    declaration,
                    &self.view,
                    requires,
                    &self.parameters,
                    &mut self.diagnostics,
                );
            }
            Some(requires) => self.form_refuse(requires, "P5"),
            None => {}
        }
        if matches!(implementation, Implementation::CImport { .. }) {
            self.c_import_types_check(function, &parameters, result);
        }
        if is_type {
            self.marks_outside_entry_report(&marks);
        } else {
            self.marks = marks;
        }
        FunctionSignature { names, parameters, result, implementation }
    }

    /// Reports a run time parameter of a generic function that takes a name again or shadows a constant, R-210, as the
    /// check of its body does, which reads none before the function has an instance.
    fn parameter_names_check(&mut self, declaration: Declaration, function: NodeIndex) {
        if self.parameters.is_empty() {
            return;
        }
        let parameters = self.view.slot(function, 1).map(|list| self.view.children(list)).unwrap_or_default();
        let name_at = |position: usize| {
            if self.type_arguments.iter().any(|argument| argument.position as usize == position) {
                return None;
            }
            let written = self.view.slot(self.view.unmarked(parameters[position])?, 0)?;
            let is_marked = self.view.kind(written) == NodeKind::CompileTime;
            let name = if is_marked { self.view.slot(written, 0)? } else { written };
            Some(name).filter(|&name| self.view.token_text(name) != "_")
        };
        let mut names = Vec::with_capacity(parameters.len());
        names.extend((0..parameters.len()).filter_map(name_at));
        names.sort_unstable_by_key(|&name| (self.view.token_text(name), name));
        let scope = Scope::around(self.db, declaration);
        let reported_end = self.diagnostics.len();
        for (index, &name) in names.iter().enumerate() {
            let (text, span) = (self.view.token_text(name), self.view.token_span(name));
            let earlier = index.checked_sub(1).map(|before| names[before]);
            let error = match earlier.filter(|&earlier| self.view.token_text(earlier) == text) {
                Some(earlier) => Some(name_bound_twice(text, span, self.view.token_span(earlier))),
                None => parameter_name_error(self.db, declaration, &self.view, &self.parameters, text, span)
                    .or_else(|| scopes::local_shadow_error(self.db, scope, text, span)),
            };
            let Some(error) = error else { continue };
            // A second `$step` has its error where it is declared.
            let is_reported = |reported: &Diagnostic| {
                reported.code == Code::NameTaken && reported.primary().is_some_and(|label| label.span == span)
            };
            if !self.diagnostics[..reported_end].iter().any(is_reported) {
                self.diagnostics.push(error);
            }
        }
    }

    /// Declares the compile time parameter `T: type`, R-084; whether the parameter is one.
    fn type_parameter_declare(&mut self, parameter: NodeIndex, position: u32) -> bool {
        if self.view.kind(parameter) != NodeKind::Parameter {
            return false;
        }
        let (Some(name), Some(kind)) = (self.view.slot(parameter, 0), self.view.slot(parameter, 1)) else {
            return false;
        };
        if !names_type_of_types(self.db, self.scope, &self.view, kind) {
            return false;
        }
        if self.view.slot(parameter, 2).is_some() {
            harness::not_supported("P5");
        }
        let is_marked = self.view.kind(name) == NodeKind::CompileTime;
        let declared = if is_marked { self.view.slot(name, 0) } else { Some(name) };
        let Some(declared) = declared else { return false };
        let text = self.view.token_text(declared);
        if is_marked {
            self.type_parameter_dollar_report(name, text);
        }
        if self.parameter_find(text).is_some() {
            let message = format!("this function already has a parameter `{text}`");
            self.error(Code::NameTaken, message, self.view.token_span(name), "named twice");
        } else {
            self.parameter_shadow_check(declared);
        }
        self.type_arguments.push(TypeArgument { position, parameter: self.parameters.len() as u32 });
        self.parameters.push(CompileTimeParameter { name: name_intern(self.db, text), kind: CompileTimeKind::Type });
        true
    }

    /// The error of `$T: type`, R-051, whose parameter is known at compile time without the `$`.
    fn type_parameter_dollar_report(&mut self, name: NodeIndex, text: &str) {
        let written = self.view.span(name);
        let dollar = Span { end: written.start + 1, ..written };
        let message = format!("`{text}: type` is known at compile time without a `$`");
        let error = Diagnostic::error(Code::UnexpectedToken, message)
            .with_primary(dollar, "not needed")
            .with_help("drop the `$`")
            .with_edit(Applicability::Certain, dollar, "");
        self.diagnostics.push(error);
    }

    /// `void`, the result of a function that names none, R-401.
    fn void_type(&mut self, at: NodeIndex) -> Type {
        match queries::language_item(self.db, "void") {
            Some(void) => Type::named(self.db, void),
            None if prelude_broken(self.db) => Type::ERROR,
            None => {
                let span = self.view.token_span(at);
                let message = "a function of no result returns `void`, and `language/core.nl` marks no `@lang(.void)`";
                self.error(Code::LanguageItemInvalid, message.to_owned(), span, "returns `void`");
                Type::ERROR
            }
        }
    }
}

/// A `@shader` mark, R-090.
#[derive(Clone, Copy)]
struct StageMark {
    stage: ShaderStage,
    span: Span,
}

/// What a `@c_import` mark states, R-057.
struct CImportMark {
    symbol: String,
    library: String,
    is_variadic: bool,
}

/// The marks a declaration carries and what they gave.
#[derive(Default)]
pub(super) struct MarksRead {
    item: Option<(&'static lang::ItemRow, NodeIndex)>,
    intrinsic: Option<(Intrinsic, NodeIndex)>,
    primitive: Option<Primitive>,
    c_import: Option<CImportMark>,
    /// The group of `@precedence(.group)`, R-269.
    precedence: Option<String>,
    shader: Option<StageMark>,
    pub(super) c_layout: Option<Span>,
    pub(super) c_union: Option<Span>,
    pub(super) opaque: Option<Span>,
    /// The last `@intrinsic` or `@c_import` mark, read or refused, so a refused one is not also a missing body.
    implementation_mark: Option<NodeIndex>,
    enumeration: EnumMarks,
    niche: Option<NicheMark>,
}

/// The value of `name = "text"` items of a mark's literal argument.
fn mark_items(view: &View<'_>, argument: NodeIndex) -> Option<Vec<(String, NodeIndex)>> {
    if view.kind(argument) != NodeKind::Literal || view.slot(argument, 0).is_some() {
        return None;
    }
    let Some(items) = view.slot(argument, 1) else { return Some(Vec::new()) };
    let mut pairs = Vec::new();
    for item in view.children(items) {
        let children = view.children(item);
        let [key, operator, value] = children.as_slice() else { return None };
        let assigns = view.kind(item) == NodeKind::Chain && view.token_text(*operator) == "=";
        if !assigns || view.kind(*key) != NodeKind::Identifier {
            return None;
        }
        pairs.push((view.token_text(*key).to_owned(), *value));
    }
    Some(pairs)
}

/// A string literal's decoded text, `None` when it is no string or does not decode.
pub(super) fn string_value(view: &View<'_>, node: NodeIndex) -> Option<String> {
    (view.kind(node) == NodeKind::String).then(|| lang::string_text(view.token_bytes(node)).ok()).flatten()
}

/// The error of an import's path literal that does not decode, R-106, at the escape.
fn import_path_error(view: &View<'_>, import: NodeIndex) -> Option<Diagnostic> {
    let path = view.slot(import, 0).filter(|&path| view.kind(path) == NodeKind::String)?;
    let problem = lang::string_text(view.token_bytes(path)).err()?;
    Some(string_problem_error(&problem, view.token_span(path)))
}

/// `import_path_error` of a whole declaration, read from syntax alone, so an import that waits for a later phase has it
/// too.
pub(crate) fn import_literal_error(db: Db<'_>, declaration: Declaration) -> Option<Diagnostic> {
    if !matches!(declaration_kind(db, declaration), Some(DeclarationKind::Import | DeclarationKind::Alias)) {
        return None;
    }
    let syntax = queries::signature_syntax(db, declaration).filter(|syntax| syntax.fault == SyntaxFault::None)?;
    let view = View::new(&syntax);
    let import = view.slot(view.declaration()?, 2).filter(|&import| view.kind(import) == NodeKind::ScopeImport)?;
    import_path_error(&view, import)
}

impl SignatureReader<'_> {
    /// Reads the marks of R-401, R-247 and R-057; any other mark is an error at it.
    fn marks_read(&mut self, std: bool) -> MarksRead {
        let mut read = MarksRead::default();
        let mut group_mark = None;
        let view_marks = marks(&self.view);
        for mark in view_marks {
            let span = self.view.token_span(mark.node);
            let argument = mark.arguments.first().copied();
            let one = mark.arguments.len() == 1;
            match mark.name {
                "lang" => {
                    if !std {
                        let message = "`@lang` marks declarations of `std/` and `language/` only".to_owned();
                        self.error(Code::MarkInvalid, message, span, "outside `std/`");
                        continue;
                    }
                    let name = argument.filter(|_| one).and_then(|argument| self.view.enum_name(argument));
                    match name.map(|name| (name, lang::item_row(name))) {
                        Some((_, Some(row))) => read.item = Some((row, mark.node)),
                        Some((name, None)) => {
                            let message = format!("no language item is named `{name}`");
                            self.error(Code::MarkInvalid, message, span, "unknown item");
                        }
                        None => {
                            let message = "`@lang` takes one item name, `@lang(.void)`".to_owned();
                            self.error(Code::MarkInvalid, message, span, "no item named");
                        }
                    }
                }
                "intrinsic" => {
                    read.implementation_mark = Some(mark.node);
                    if !std {
                        let message = "only `std` and `language` declare intrinsics".to_owned();
                        self.error(Code::MarkInvalid, message, span, "outside `std/`");
                        continue;
                    }
                    let effect = matches!(mark.arguments.as_slice(), [_, effect]
                        if self.view.text(*effect).split_whitespace().eq([".{", "effect", "=", "true", "}"]));
                    let name = argument.filter(|_| one || effect);
                    let Some(name) = name.and_then(|argument| string_value(&self.view, argument)) else {
                        let message = "`@intrinsic` takes one name, `@intrinsic(\"u8.add\")`".to_owned();
                        self.error(Code::MarkInvalid, message, span, "no intrinsic named");
                        continue;
                    };
                    if let Some(primitive) = Primitive::parse(&name) {
                        read.primitive = Some(primitive);
                        continue;
                    }
                    match lang::intrinsic_parse(&name) {
                        Ok(intrinsic) => read.intrinsic = Some((intrinsic, mark.node)),
                        Err(IntrinsicProblem::Later(phase)) => harness::not_supported(phase),
                        Err(IntrinsicProblem::Unknown) => {
                            let message = format!("no intrinsic is named `{name}`");
                            self.error(Code::MarkInvalid, message, span, "unknown intrinsic");
                        }
                    }
                }
                "precedence" => {
                    let group = argument.filter(|_| one).and_then(|argument| self.view.enum_name(argument));
                    match group {
                        Some(group) => match &read.precedence {
                            None => {
                                read.precedence = Some(group.to_owned());
                                group_mark = Some(mark.node);
                            }
                            Some(first) if first == group => {}
                            Some(first) => {
                                let message = format!("this operator joins `.{first}` already, and has one group");
                                let mut error = Diagnostic::error(Code::PrecedenceInvalid, message)
                                    .with_primary(span, "a second group");
                                if let Some(first) = group_mark {
                                    error = error.with_secondary(self.view.token_span(first), "the first group");
                                }
                                self.diagnostics.push(error);
                            }
                        },
                        None => {
                            let message = "`@precedence` takes one group name, `@precedence(.add)`".to_owned();
                            self.error(Code::MarkInvalid, message, span, "no group named");
                        }
                    }
                }
                "c_import" => {
                    read.implementation_mark = Some(mark.node);
                    let mut library = C_LIBRARY.to_owned();
                    let mut symbol = None;
                    let mut is_variadic = false;
                    let items = match argument {
                        None => Some(Vec::new()),
                        Some(argument) if one => mark_items(&self.view, argument),
                        Some(_) => None,
                    };
                    let mut valid = items.is_some();
                    let mut symbol_node = mark.node;
                    for (key, value) in items.unwrap_or_default() {
                        match (key.as_str(), string_value(&self.view, value)) {
                            ("library", Some(text)) => library = text,
                            ("symbol", Some(text)) => (symbol, symbol_node) = (Some(text), value),
                            ("variadic", None) => match self.view.text(value) {
                                "true" => is_variadic = true,
                                "false" => is_variadic = false,
                                _ => valid = false,
                            },
                            _ => valid = false,
                        }
                    }
                    if !valid {
                        let message = "`@c_import` takes `.{ library = \"...\", symbol = \"...\", variadic = true }`, \
                                       each optional"
                            .to_owned();
                        self.error(Code::MarkInvalid, message, span, "not read");
                        continue;
                    }
                    let shipped = queries::libraries_shipped(self.db);
                    if library != C_LIBRARY && !shipped.contains(&library) {
                        let names: Vec<String> = shipped.iter().map(|name| format!("`{name}`")).collect();
                        let known = match names.is_empty() {
                            true => "no other is built here".to_owned(),
                            false => format!("`nya` ships {}", names.join(", ")),
                        };
                        let message = format!(
                            "no C library is named `{library}`: `{C_LIBRARY}` is the platform's and {known}, \
                             where `cargo xtask archives` builds the shipped ones in `nya`'s checkout; \
                             any other is one a `build.nl` links"
                        );
                        self.error(Code::MarkInvalid, message, span, "unknown library");
                        continue;
                    }
                    let symbol = symbol.unwrap_or_else(|| self.declared_name());
                    if let Some(reason) = lang::c_symbol_problem(&symbol) {
                        let message = format!("`@c_import` cannot call `{}`: {reason}", symbol.escape_debug());
                        let span = self.view.token_span(symbol_node);
                        self.error(Code::MarkInvalid, message, span, "no C function's symbol");
                        continue;
                    }
                    read.c_import = Some(CImportMark { symbol, library, is_variadic });
                }
                "serialized" if self.declares_enum() => read.enumeration.serialized = true,
                "c_layout" if self.declares_enum() => read.enumeration.c_layout = true,
                "shader" => read.shader = self.stage_read(&mark),
                "c_layout" => read.c_layout = self.bare_mark_read(&mark),
                "c_union" => read.c_union = self.bare_mark_read(&mark),
                "opaque" => read.opaque = self.bare_mark_read(&mark),
                "niche" if read.niche.is_some() => {
                    let message = "a type has one `@niche`, and this is a second".to_owned();
                    self.error(Code::MarkInvalid, message, span, "marked twice");
                }
                "niche" => match mark.arguments[..] {
                    [value] => read.niche = Some(NicheMark { span, value }),
                    _ => {
                        let message = "`@niche` takes the one value that is none of the type's, `@niche(0)`".to_owned();
                        self.error(Code::MarkInvalid, message, span, "not read");
                    }
                },
                other if other.contains('.') => self.gpu_declaration_mark_read(&mark),
                other => {
                    if let Some(phase) = lang::later_mark_phase(other) {
                        harness::not_supported(phase);
                    }
                    let message = format!("no mark is named `@{other}`");
                    self.error(Code::MarkInvalid, message, span, "unknown mark");
                }
            }
        }
        read
    }

    /// Whether the declaration's value is an enum.
    fn declares_enum(&self) -> bool {
        let value = self.view.declaration().and_then(|declaration| self.view.slot(declaration, 2));
        value.is_some_and(|value| self.view.kind(value) == NodeKind::Enum)
    }

    /// Where a mark without arguments stands, or its error.
    fn bare_mark_read(&mut self, mark: &Mark) -> Option<Span> {
        let span = self.view.token_span(mark.node);
        if !mark.arguments.is_empty() {
            let message = format!("`@{}` takes no arguments", mark.name);
            self.error(Code::MarkInvalid, message, span, "with arguments");
            return None;
        }
        Some(span)
    }

    fn stage_read(&mut self, mark: &Mark) -> Option<StageMark> {
        let span = self.view.token_span(mark.node);
        if let [argument] = mark.arguments[..]
            && let Some(stage) = self.view.enum_name(argument).and_then(ShaderStage::from_name)
        {
            return Some(StageMark { stage, span });
        }
        let message = "`@shader` takes its stage, `@shader(.vertex)`, `@shader(.fragment)` or `@shader(.compute)`";
        self.error(Code::MarkInvalid, message.to_owned(), span, "no stage named");
        None
    }

    /// A mark of `std/gpu` before a declaration.
    fn gpu_declaration_mark_read(&mut self, mark: &Mark) {
        match self.gpu_mark_resolve(mark) {
            None => {}
            Some(GpuMark::Workgroup | GpuMark::Layout) => harness::not_supported("P10"),
            Some(_) => {
                let message = format!("`@{}` stands on a parameter, a result or a field", mark.name);
                self.error(Code::MarkInvalid, message, self.view.token_span(mark.node), "misplaced");
            }
        }
    }

    fn declared_name(&self) -> String {
        let name = self.view.declaration().and_then(|declaration| self.view.slot(declaration, 0));
        name.map_or(String::new(), |name| self.view.token_text(name).to_owned())
    }
}

/// The operator between the blanks of `Owner.(_ + _)`, or a prefix one with its blank, the `-_` of `Owner.(-_)`; `None`
/// for any other form.
pub(super) fn operator_written<'syntax>(view: &View<'syntax>, name: NodeIndex) -> Option<&'syntax str> {
    let form = view.slot(name, 1).map_or("", |node| view.text(node));
    let words: Vec<&str> = form.trim().trim_start_matches('(').trim_end_matches(')').split_whitespace().collect();
    match words.as_slice() {
        ["_", operator, "_"] => Some(operator),
        [prefix] if prefix.len() > 1 && prefix.ends_with('_') && !prefix.starts_with('_') => Some(prefix),
        _ => None,
    }
}

/// The owner and the operator of a prelude's `Owner.(_ + _)`, or of its conversion, `Owner.(_)`, whose operator is
/// empty, read from the declaration's name alone. `None` for any other declaration and where the name does not tell,
/// which the signature then answers: an owner that is no scalar and no vector among them, and what a constraint asks
/// for, `const Addable.(_ + _): fn(...)`, which has no value and is no operator of its own.
pub(super) fn prelude_operator_read(db: Db<'_>, declaration: Declaration) -> Option<(Type, String)> {
    if prelude(db) != Some(declaration.file(db)) {
        return None;
    }
    let syntax = queries::signature_syntax(db, declaration).filter(|syntax| syntax.fault == SyntaxFault::None)?;
    let view = View::new(&syntax);
    let declared = view.declaration().filter(|&node| view.slot(node, 2).is_some())?;
    let name = view.slot(declared, 0)?;
    let operator = match view.kind(name) {
        NodeKind::Convert => "",
        NodeKind::MemberOperator => operator_written(&view, name)?,
        _ => return None,
    };
    let owner = view.slot(name, 0).filter(|&owner| view.kind(owner) == NodeKind::Identifier)?;
    let owner = match path_walk(db, Scope::of(db, declaration), &[view.text(owner)]).found {
        Found::Scalar(scalar) => Type::scalar(scalar),
        Found::Lanes(lanes) => Type::lanes(db, lanes),
        _ => return None,
    };
    Some((owner, operator.to_owned()))
}

/// A declaration's name as its source spells it, `Letter.(_ + _)`, for one whose signature waits for a later phase.
pub(super) fn name_written(db: Db<'_>, declaration: Declaration) -> String {
    let Some(syntax) = queries::signature_syntax(db, declaration) else { return String::new() };
    let view = View::new(&syntax);
    let name = view.declaration().and_then(|declared| view.slot(declared, 0));
    name.map_or(String::new(), |name| view.text(name).to_owned())
}

/// The symbol of the C function a declaration imports, R-057, read from its `@c_import` and its name alone, for one
/// whose signature waits for a later phase; `None` without the mark.
pub(crate) fn c_symbol_written(db: Db<'_>, declaration: Declaration) -> Option<String> {
    let syntax = queries::signature_syntax(db, declaration)?;
    let view = View::new(&syntax);
    if view.kind(SyntaxTree::ROOT) != NodeKind::Annotated {
        return None;
    }
    let annotations = view.children(view.slot(SyntaxTree::ROOT, 0)?).into_iter();
    let marks = annotations.filter(|&node| view.kind(node) == NodeKind::Mark);
    let import = marks.filter_map(|node| mark_read(&view, node)).find(|mark| mark.name == "c_import")?;
    let items = import.arguments.first().and_then(|&argument| mark_items(&view, argument)).unwrap_or_default();
    let stated = items.into_iter().find(|(key, _)| key == "symbol");
    let symbol = stated.and_then(|(_, value)| string_value(&view, value));
    Some(symbol.unwrap_or_else(|| declaration_name(db, declaration).to_owned()))
}

/// `declaration_signature`'s body.
pub(crate) fn signature_build(db: Db<'_>, declaration: Declaration) -> Signature {
    // Its copy is the import's, whose signature asks for the argument's value, or that of what `std/meta` holds.
    if is_import_argument(db, declaration) || is_written_constant(db, declaration) {
        return Signature { kind: SignatureKind::Skipped, ..Signature::error() };
    }
    signature_read(db, declaration, Seen::NOTHING)
}

/// The type that a field of the context is declared with, `ContextField::Declared`.
pub(crate) fn field_type_read(db: Db<'_>, context: Declaration, index: u32) -> Type {
    let Some(syntax) = queries::signature_syntax(db, context) else { return Type::ERROR };
    let view = View::new(&syntax);
    let written = || {
        let members = view.slot(view.declaration()?, 2)?;
        let field = *view.children(view.slot(members, 2)?).get(index as usize)?;
        view.slot(field, 1)
    };
    let written = written();
    let mut reader = SignatureReader::new(db, Scope::of(db, context), view, &[], Seen::NOTHING);
    written.map_or(Type::ERROR, |written| reader.type_read(written))
}

pub(super) fn signature_read<'read>(db: Db<'read>, declaration: Declaration, seen: Seen<'read>) -> Signature {
    let Some(syntax) = queries::signature_syntax(db, declaration) else { return Signature::error() };
    signature_copy_read(db, declaration, &syntax, seen)
}

/// The signature of a copy of the declaration, which the database need not hold.
pub(super) fn signature_copy_read<'read>(
    db: Db<'read>,
    declaration: Declaration,
    syntax: &DeclarationSyntax,
    seen: Seen<'read>,
) -> Signature {
    let file = declaration.file(db);
    let view = View::new(syntax);
    if view.fault == SyntaxFault::Signature {
        return Signature::error();
    }
    let scope = Scope::of(db, declaration);
    let has_chains = syntax.tree.kinds.contains(&NodeKind::Chain);
    let folded = has_chains.then(|| precedence::copy_chains_fold(db, syntax));
    let mut reader = SignatureReader::new(db, scope, view, &[], seen);
    reader.declaration = Some(declaration);
    reader.folded = folded.as_ref();
    if view.tag_value_node().is_some() {
        let kind = reader.constant_untyped_read(declaration);
        return Signature { kind, diagnostics: reader.diagnostics, ..Signature::error() };
    }
    if view.kind(SyntaxTree::ROOT) == NodeKind::Requires {
        let clause = SyntaxTree::ROOT;
        let requirements = requirements_read(db, declaration, &view, clause, &[], &mut reader.diagnostics);
        let kind = SignatureKind::Skipped;
        return Signature { kind, requirements, diagnostics: reader.diagnostics, ..Signature::error() };
    }
    let Some(node) = view.declaration() else {
        // A mark on a parameter of the scope line.
        if view.kind(SyntaxTree::ROOT) == NodeKind::Annotated {
            harness::not_supported("P5");
        }
        return Signature::error();
    };
    for slot in [3, 4] {
        if reader.view.slot(node, slot).is_some() {
            harness::not_supported("P1a");
        }
    }
    let std = file_is_std(db, file);
    let marks = reader.marks_read(std);
    let name_node = reader.view.slot(node, 0);
    if let Some(name) = name_node.filter(|_| reader.declared_name() == "_") {
        // `meta.declarations_find` reaches it by its tag, R-175.
        if view.is_tagged(SyntaxTree::ROOT) {
            harness::not_supported("P6");
        }
        let message = "a `const _` has no name, and only a tag reaches it, `#Name.{ ... } const _ := ...;`";
        reader.error(Code::TagMissing, message.to_owned(), reader.view.token_span(name), "no tag");
        return Signature { diagnostics: reader.diagnostics, ..Signature::error() };
    }
    let declared_type = reader.view.slot(node, 1);
    let value = reader.view.slot(node, 2);
    if let Some(name) = name_node {
        let own = seen.is_recording().then(|| binding_spans(db, &reader.view, node, declaration)).flatten();
        seen.declares(own.map_or(reader.view.span(name), |own| own.name));
    }
    let implementation = match (&marks.c_import, &marks.intrinsic) {
        (Some(CImportMark { symbol, library, is_variadic }), _) => Implementation::CImport {
            symbol: name_intern(db, symbol),
            library: name_intern(db, library),
            is_variadic: *is_variadic,
        },
        (None, Some((intrinsic, _))) => Implementation::Intrinsic(*intrinsic),
        (None, None) => Implementation::Missing,
    };
    let attached = name_node.and_then(|name| attached_name(&reader.view, name));
    if let Some(primitive) = marks.primitive {
        let is_count = primitive == Primitive::Count;
        let is_mistaken = (primitive == Primitive::TypeInfo && ReflectedTypes::find(db).is_none())
            || (primitive == Primitive::Tagged && !is_tagged_declared(db));
        if is_mistaken {
            let message = "the struct this gives, or one in it, has other fields than the compiler writes";
            let span = reader.view.declaration().and_then(|declared| reader.view.slot(declared, 0));
            let span = reader.view.token_span(span.unwrap_or(SyntaxTree::ROOT));
            reader.error(Code::MarkInvalid, message.to_owned(), span, "its row's types differ");
        }
        let kind = if is_count { SignatureKind::Type(count_type(db)) } else { SignatureKind::Primitive(primitive) };
        return Signature { kind, diagnostics: reader.diagnostics, ..Signature::error() };
    }
    if let Some((owner, name)) = &attached {
        let kind = match (owner.as_str(), name.as_str()) {
            (_, ".{_}") => Some(SignatureKind::Hook),
            ("type", _) => Some(SignatureKind::TypeFunction),
            _ => None,
        };
        if let Some(kind) = kind {
            if prelude(db) != Some(file) {
                harness::not_supported("P5");
            }
            let item = marks.item.and_then(|(row, mark)| reader.item_check(row, mark, declaration, &kind));
            return Signature { kind, item, diagnostics: reader.diagnostics, ..Signature::error() };
        }
    }
    let function_type = declared_type.filter(|&node| reader.view.kind(node) == NodeKind::Function);
    let is_alias = value.is_some_and(|value| reader.view.kind(value) != NodeKind::Function)
        && declaration_kind(db, declaration) == Some(DeclarationKind::Alias);
    let written_body = value
        .filter(|&value| reader.view.kind(value) == NodeKind::Function)
        .and_then(|function| reader.view.slot(function, 5));
    let has_body = syntax.is_body_removed || written_body.is_some();
    let is_unimplemented = !has_body && implementation == Implementation::Missing;
    let named_value = value.and_then(|value| path_names(&reader.view, value));
    // Asked only where the declared type names a constant, whose count may wait for a phase before the row is an error,
    // and of no name alone, which `named_signature` asks it of.
    let stated_type = reader.view.constant_type_written(node);
    let is_type_too_long = stated_type.is_some_and(|written| {
        queries::path_root(reader.view.tree, written).is_none()
            && declaration_kind(db, declaration) == Some(DeclarationKind::Constant)
            && !constants_in_types(db, &reader.view, reader.scope, vec![written], &mut Vec::new()).is_empty()
            && queries::needs_too_long(db, declaration)
    });
    let kind = match (function_type, value.map(|value| (value, reader.view.kind(value)))) {
        _ if is_alias => reader.alias_read(declaration, node),
        _ if attached.is_some()
            && named_value.is_some()
            && let Some(written) = attached_type(db, declaration) =>
        {
            SignatureKind::Type(written)
        }
        // `body_check` says which constant is too far, or that it needs itself.
        _ if is_type_too_long => SignatureKind::Error,
        // Its value is the import's to give, so a literal's type is not its default's.
        _ if queries::is_scope_parameter(&syntax.tree) => {
            match declared_type.map_or(Type::ERROR, |written| reader.type_read(written)) {
                declared if declared.is_error() => SignatureKind::Error,
                declared => SignatureKind::Constant(declared),
            }
        }
        // An attached function without a body is a requirement of its shape, R-223, and one whose type does not mention
        // `Self` a forward declaration, which P5 checks.
        (Some(function), None) if attached.is_some() && marks.implementation_mark.is_none() => {
            reader.parameters.push(CompileTimeParameter { name: name_intern(db, "Self"), kind: CompileTimeKind::Type });
            let read = reader.function_read(function, Implementation::Requirement);
            if !read.parameters.iter().chain([&read.result]).any(|written| written.is_generic(db)) {
                harness::not_supported("P5");
            }
            SignatureKind::Function(read)
        }
        (Some(function), None) => {
            // A body on the type, a `:` written for `:=`, is `function_read`'s one error, R-380.
            let bodied = reader.view.slot(function, 5).is_some();
            if implementation == Implementation::Missing && marks.implementation_mark.is_none() && !bodied {
                let span = name_node.map_or(reader.view.token_span(node), |name| reader.view.token_span(name));
                let message = "a function without a body is `@c_import` or `@intrinsic`".to_owned();
                reader.error(Code::BodyMissing, message, span, "no body");
            }
            SignatureKind::Function(reader.function_read(function, implementation))
        }
        // One whose mark is refused stays a function, or each use of it as a value would be a second error, R-142.
        (None, Some((function, NodeKind::Function))) if is_unimplemented && marks.implementation_mark.is_some() => {
            SignatureKind::Function(reader.function_read(function, Implementation::Missing))
        }
        (None, Some((written, NodeKind::Function))) if is_unimplemented => {
            SignatureKind::Type(reader.type_read(written))
        }
        (None, Some((function, NodeKind::Function))) => {
            if implementation != Implementation::Missing {
                let mark = marks.implementation_mark.unwrap_or(node);
                let span = reader.view.token_span(mark);
                let message = "a function with a body is neither `@c_import` nor `@intrinsic`, which name what runs \
                               in its place"
                    .to_owned();
                reader.error(Code::MarkInvalid, message, span, "beside a body");
            }
            match name_node {
                Some(_) => reader.captures_refuse(function),
                None => reader.captures_declare(function),
            }
            let read = reader.function_read(function, Implementation::Body);
            if name_node.is_some() {
                reader.parameter_names_check(declaration, function);
            }
            SignatureKind::Function(read)
        }
        (None, Some((members, NodeKind::Struct))) => {
            reader.head_read(declaration, members);
            let is_context = marks.item.is_some_and(|(row, _)| row.name == CONTEXT_NAME);
            let mut fields = reader.fields_read(members, is_context && leaves_field_types(db, file, &view));
            if is_context {
                tagged_fields_append(db, &mut fields);
            }
            SignatureKind::Struct(fields)
        }
        (None, Some((members, NodeKind::Union))) => {
            if reader.view.slot(members, 1).is_some() {
                harness::not_supported("P6");
            }
            reader.head_read(declaration, members);
            if marks.c_union.is_some() {
                SignatureKind::CUnion(reader.fields_read(members, false))
            } else {
                let variants = reader.variants_read(members);
                if !reader.parameters.is_empty() {
                    let payloads = variants.iter().filter_map(|variant| variant.payload);
                    payloads.for_each(|payload| member_type_refuse(reader.db, payload));
                }
                SignatureKind::Union(variants)
            }
        }
        (None, Some((members, NodeKind::Enum))) => reader.enum_signature_read(members, marks.enumeration),
        (None, Some((import, NodeKind::ScopeImport))) => {
            // Without a path it is the type `scope`, R-238.
            if reader.view.slot(import, 0).is_none() {
                harness::not_supported("P5");
            }
            reader.import_signature_read(declaration, import)
        }
        (_, Some((value, _))) if let Some((negative, number)) = number_literal(&reader.view, value) => {
            let declared = declared_type.map(|node| reader.type_read(node));
            // A character written in place of `-0` replaces the sign too.
            let is_character = declared.is_some_and(|declared| declared.is_character(reader.db));
            let span = if negative && is_character { reader.view.span(value) } else { reader.view.token_span(number) };
            reader.number_constant_read(&reader.view.number_text(number, negative), declared, span)
        }
        (_, Some((value, _))) if let Some(literal) = character_literal(&reader.view, value) => {
            let declared = declared_type.map(|node| reader.type_read(node));
            let span = reader.view.token_span(literal);
            match lang::character_decode(reader.view.token_bytes(literal)) {
                Ok(character) => reader.character_constant_read(character, declared, span),
                Err(problem) => {
                    let (at, message) = character_problem_text(&problem, span);
                    reader.error(Code::LiteralInvalid, message.to_owned(), at, "here");
                    SignatureKind::Error
                }
            }
        }
        (_, Some((literal, NodeKind::Boolean))) => {
            let declared = declared_type.map(|node| reader.type_read(node));
            let truth = reader.view.token_text(literal) == "true";
            reader.boolean_constant_read(truth, declared, reader.view.token_span(literal))
        }
        (_, Some((literal, NodeKind::String))) => {
            let declared = declared_type.map(|node| reader.type_read(node));
            let span = reader.view.token_span(literal);
            match lang::string_decode(reader.view.token_bytes(literal)) {
                Ok(bytes) => reader.text_constant_read(bytes.into(), declared, span),
                Err(problem) => {
                    reader.diagnostics.push(string_problem_error(&problem, span));
                    SignatureKind::Error
                }
            }
        }
        (None, Some(_)) if marks.item.is_some_and(|(row, _)| row.name == "precedence") => SignatureKind::Skipped,
        // `body_check` says which constant is too far, or that it needs itself.
        (_, Some((_, NodeKind::Chain | NodeKind::Paren))) if queries::needs_too_long(db, declaration) => {
            SignatureKind::Error
        }
        (_, Some((value, NodeKind::Chain | NodeKind::Paren)))
            if let Ok(folded) = reader.untyped_value_read(value, None) =>
        {
            reader.folded_constant_read(&folded, declared_type, reader.view.span(value))
        }
        (_, Some((value, NodeKind::Chain | NodeKind::Paren)))
            if let Err(NotFolded::Error(error)) = reader.untyped_value_read(value, None) =>
        {
            reader.fold_error_report(error);
            SignatureKind::Error
        }
        (Some(_), Some((_, NodeKind::Function))) => harness::not_supported("P1a"),
        (None, Some(_))
            if let (Some(names), Some(declared)) = (&named_value, declared_type)
                && reader.path_ends(names) =>
        {
            reader.constant_read(declaration, names, declared)
        }
        (_, Some((_, NodeKind::Tuple))) => harness::not_supported("P6"),
        (None, Some((written, NodeKind::Distinct))) => reader.distinct_read(written),
        (Some(_), Some((_, NodeKind::Distinct))) => harness::not_supported("P2"),
        (None, Some((written, _))) if declared_type.is_none() && reader.is_type_written(declaration, written) => {
            reader.named_type_read(declaration, written)
        }
        // Every other value is a constant the interpreter evaluates at compile time, R-070.
        (_, Some(_)) => match stated_type.map(|node| reader.type_read(node)) {
            Some(declared) if declared.is_error() => SignatureKind::Error,
            Some(declared) => SignatureKind::Constant(declared),
            None => reader.constant_untyped_read(declaration),
        },
        (None, None)
            if attached.is_some()
                && marks.implementation_mark.is_none()
                && let (Some(name), Some(written)) = (name_node, declared_type) =>
        {
            reader.required_constant_read(name, written)
        }
        (_, None) => {
            let span = name_node.map_or(reader.view.token_span(node), |name| reader.view.token_span(name));
            match marks.implementation_mark {
                Some(mark) => {
                    let is_imported = declared_type.is_some() && reader.view.text(mark).starts_with("@c_import");
                    let message = if is_imported {
                        "a constant that C defines is not supported yet: P8, `@c_import` declares a function until then"
                    } else {
                        "`@c_import` and `@intrinsic` declare a function, `fn(...)` its type"
                    };
                    let message = message.to_owned();
                    reader.error(Code::MarkInvalid, message, reader.view.token_span(mark), "on no function");
                }
                None => {
                    let message = "a constant takes a value, or is a function type marked `@c_import`".to_owned();
                    reader.error(Code::BodyMissing, message, span, "no value");
                }
            }
            SignatureKind::Error
        }
    };
    let kind = match name_node.map(|name| (name, reader.view.kind(name))) {
        // A function literal's.
        None => kind,
        Some((_, NodeKind::Identifier)) => kind,
        Some((_, NodeKind::Literal | NodeKind::WholePattern)) if is_alias => kind,
        Some((name, NodeKind::Member)) => match reader.member_owner_check(declaration, name, kind) {
            kind @ SignatureKind::Function(_) => reader.attached_read(name, attached, kind, None),
            kind => kind,
        },
        Some((name, NodeKind::MemberOperator | NodeKind::Convert | NodeKind::OperatorName)) => {
            let group = marks.precedence.as_deref().map(|group| name_intern(db, group));
            reader.attached_read(name, attached, kind, group)
        }
        _ => harness::not_supported("P6"),
    };
    let kind = match marks.intrinsic {
        Some((intrinsic, mark)) => reader.intrinsic_check(intrinsic, mark, kind),
        None => kind,
    };
    let item = marks.item.and_then(|(row, mark)| reader.item_check(row, mark, declaration, &kind));
    let shader = reader.shader_mark_apply(marks.shader, &kind);
    reader.type_marks_check(&marks, &kind);
    let niche = reader.niche_read(marks.niche, &kind);
    Signature {
        kind,
        parameters: reader.parameters,
        type_arguments: reader.type_arguments,
        binding_positions: reader.binding_positions,
        requirements: reader.requirements,
        item,
        shader,
        is_opaque: marks.opaque.is_some(),
        is_c_layout: marks.c_layout.is_some(),
        niche,
        diagnostics: reader.diagnostics,
        is_cyclic: false,
    }
}

impl SignatureReader<'_> {
    /// What `@shader` makes of the declaration, and the errors of `@gpu` marks where it makes nothing.
    fn shader_mark_apply(&mut self, shader: Option<StageMark>, kind: &SignatureKind) -> Option<ShaderSignature> {
        let marks = std::mem::take(&mut self.marks);
        let Some(StageMark { stage, span }) = shader else {
            self.marks_outside_entry_report(&marks);
            return None;
        };
        let SignatureKind::Function(function) = kind else {
            if *kind != SignatureKind::Error {
                let message = "`@shader` marks a function of a file scope".to_owned();
                self.error(Code::MarkInvalid, message, span, "on none");
            }
            return None;
        };
        if function.implementation != Implementation::Body {
            let message = "`@shader` marks a function with a body".to_owned();
            self.error(Code::MarkInvalid, message, span, "on one without");
            return None;
        }
        if !self.parameters.is_empty() {
            let message = "an entry takes no compile time parameter".to_owned();
            self.error(Code::MarkInvalid, message, span, "on a generic function");
            return None;
        }
        self.entry_rules_check(stage, span, function, &marks);
        Some(Self::shader_signature_make(stage, &marks))
    }

    /// A struct's or union's compile time parameters, in scope for its members; a head before its members is P5's.
    fn head_read(&mut self, declaration: Declaration, members: NodeIndex) {
        if let Some(later) = self.view.slot(members, 1).or_else(|| self.view.slot(members, 4)) {
            self.form_refuse(later, "P5");
        }
        let head = queries::type_parameters(self.db, declaration);
        self.parameters.clone_from(&head.parameters);
        self.requirements.clone_from(&head.requirements);
        self.diagnostics.extend(head.diagnostics.iter().cloned());
    }

    /// `distinct T` or `pub distinct T` over a number type. Parameters, a `requires` or a `limit` are P5's, R-240, and any
    /// other base is P2's.
    fn distinct_read(&mut self, written: NodeIndex) -> SignatureKind {
        let has_more = [0, 2, 3].into_iter().any(|slot| self.view.slot(written, slot).is_some());
        let Some(base) = self.view.slot(written, 1).filter(|_| !has_more) else { harness::not_supported("P5") };
        let base = self.type_read(base);
        let is_public = self.view.token_text(written) == "pub";
        match base.as_scalar() {
            Some(scalar) if scalar.is_integer() || scalar.is_float() => SignatureKind::Distinct { base, is_public },
            _ if base.is_error() => SignatureKind::Error,
            _ => harness::not_supported("P2"),
        }
    }

    /// The fields of a struct, or the members of a C union, in the order written, `without_types` for `field_type_read`
    /// to read each.
    fn fields_read(&mut self, members: NodeIndex, without_types: bool) -> Vec<FieldSignature> {
        let mut fields: Vec<FieldSignature> = Vec::new();
        let mut named = BTreeSet::new();
        for field in self.view.slot(members, 2).map(|list| self.view.children(list)).unwrap_or_default() {
            let marked = self.marks_split(field);
            let field = marked.node;
            let mark = marked.mark.map(|placed| placed.mark);
            let name = self.member_name_read(field, &mut named);
            let Some(node) = self.view.slot(field, 1) else { harness::not_supported("P1a") };
            let field_type = if without_types { Type::ERROR } else { self.member_type_read(node) };
            if let Some(name) = self.view.slot(field, 0) {
                self.seen.field(self.view.token_span(name), fields.len() as u32, field_type);
            }
            let has_default = self.view.slot(field, 2).is_some();
            fields.push(FieldSignature { name, field_type, has_default, of_context: None, mark });
        }
        fields
    }

    /// A union's variants in the order written.
    fn variants_read(&mut self, members: NodeIndex) -> Vec<VariantSignature> {
        let mut variants: Vec<VariantSignature> = Vec::new();
        let mut named = BTreeSet::new();
        for member in self.view.slot(members, 2).map(|list| self.view.children(list)).unwrap_or_default() {
            let (variant, implicit) = self.variant_marks(member);
            let name = self.member_name_read(variant, &mut named);
            if self.view.slot(variant, 2).is_some() {
                harness::not_supported("P1a");
            }
            let payload = self.view.slot(variant, 1).map(|node| self.type_read(node));
            variants.push(VariantSignature { name, payload, implicit });
        }
        variants
    }

    /// `union { ... }` written in place of a type, R-253. It takes no parameters and no tag type of its own, and what
    /// marks a variant is a declared union's.
    fn union_read(&mut self, node: NodeIndex) -> Type {
        if [0, 1, 3, 4].into_iter().any(|slot| self.view.slot(node, slot).is_some()) {
            harness::not_supported("P6");
        }
        let errors = self.diagnostics.len();
        let variants = self.variants_read(node);
        if variants.iter().any(|variant| variant.implicit) {
            harness::not_supported("P6");
        }
        let is_wrong = self.diagnostics.len() > errors
            || variants.iter().any(|variant| variant.payload.is_some_and(Type::is_error));
        if is_wrong { Type::ERROR } else { Type::union(self.db, &variants) }
    }

    /// The type of a struct's field.
    fn member_type_read(&mut self, node: NodeIndex) -> Type {
        let written = self.type_read(node);
        if !self.parameters.is_empty() {
            member_type_refuse(self.db, written);
        }
        written
    }

    /// A union's member without its marks and tags, and whether `@implicit` is one of them.
    fn variant_marks(&mut self, member: NodeIndex) -> (NodeIndex, bool) {
        if self.view.kind(member) != NodeKind::Annotated {
            return (member, false);
        }
        let mut implicit = false;
        for annotation in self.view.slot(member, 0).map(|list| self.view.children(list)).unwrap_or_default() {
            match self.view.kind(annotation) {
                NodeKind::Tag => {}
                _ if self.view.text(annotation).trim() == "@implicit" => implicit = true,
                _ => harness::not_supported("P6"),
            }
        }
        (self.view.slot(member, 1).unwrap_or(member), implicit)
    }

    /// Whether the name of an operator over `operand_count` operands is refused, with its error. An index and what takes
    /// a block have names of their own.
    fn operator_name_refused(&mut self, name: NodeIndex, operand_count: usize) -> bool {
        let kind = self.view.kind(name);
        let operator = if kind == NodeKind::OperatorName {
            Some(name)
        } else if kind == NodeKind::MemberOperator {
            self.view.slot(name, 1)
        } else {
            None
        };
        let Some(operator) = operator.filter(|_| prelude(self.db) != Some(self.scope.file)) else { return false };
        let written = self.view.text(operator).trim();
        if written.contains('{') {
            harness::not_supported("P2");
        }
        if written.contains('[') {
            return false;
        }
        let error = operator_name_error(written, operand_count, self.view.span(operator));
        let is_refused = error.is_some();
        self.diagnostics.extend(error);
        is_refused
    }

    /// An attached function, `T.name`, `T.(_[_])`, `T.(_[_] = _)` or `T.(_!)`, a shape's requirement or a free operator
    /// of the prelude, `(_ .. _)`; any other operator or a conversion of a type is `operator_read`'s.
    fn attached_read(
        &mut self,
        node: NodeIndex,
        attached: Option<(String, String)>,
        kind: SignatureKind,
        group: Option<NameId>,
    ) -> SignatureKind {
        let Some((owner_name, name)) = attached else { return self.operator_read(node, kind, group) };
        let SignatureKind::Function(function) = kind else {
            return if kind == SignatureKind::Error { kind } else { harness::not_supported("P2") };
        };
        if self.operator_name_refused(node, function.parameters.len()) {
            return SignatureKind::Error;
        }
        let is_requirement = function.implementation == Implementation::Requirement;
        let is_index = matches!(name.as_str(), "_[_]" | "_[_]=_");
        // `(_!)` and `(_?)`, or any symbol after its one operand, R-036.
        let is_postfix = function.parameters.len() == 1 && name.starts_with('_') && !name.ends_with(['_', ']']);
        let is_function = self.view.kind(node) == NodeKind::Member;
        // An operator or conversion attached in a body travels no further than the body, R-185, R-192.
        if self.scope.block.is_some() && !is_function {
            harness::not_supported("P2");
        }
        if owner_name.is_empty() {
            let name = name_intern(self.db, &name);
            return SignatureKind::Attached(AttachedSignature { owner: Owner::Free, name, group, function });
        }
        let is_symbol = operator_written(&self.view, node).is_some();
        if !is_requirement && !is_index && !is_postfix && !is_function && is_symbol {
            return self.operator_read(node, SignatureKind::Function(function), group);
        }
        let Some(owner_node) = self.view.slot(node, 0) else { return SignatureKind::Error };
        let owner = match path_walk(self.db, self.scope, &[&owner_name]).found {
            Found::Scalar(scalar) => Owner::Scalar(scalar),
            Found::Declarations(named) if declaration_kind(self.db, named.first()) == Some(DeclarationKind::Type) => {
                Owner::Declared(named.first())
            }
            found => {
                let (span, whole) = (self.view.token_span(owner_node), self.view.span(owner_node));
                if !self.type_of_found(found, &owner_name, span, whole).is_error() {
                    harness::not_supported("P2");
                }
                return SignatureKind::Error;
            }
        };
        let name = name_intern(self.db, &name);
        SignatureKind::Attached(AttachedSignature { owner, name, group, function })
    }

    /// The name of a struct's field, a union's variant or an enum's value, which joins `named`, those of its type
    /// before it.
    pub(super) fn member_name_read(&mut self, member: NodeIndex, named: &mut BTreeSet<String>) -> NameId {
        // A marked member and a declaration in a type.
        if self.view.kind(member) != NodeKind::Field {
            harness::not_supported("P5");
        }
        let node = self.view.slot(member, 0);
        let text = node.map_or("", |node| self.view.token_text(node));
        let span = self.view.token_span(node.unwrap_or(member));
        if self.parameter_find(text).is_some() {
            let message = format!("`{text}` is a parameter of this type, which reads as a field already");
            self.error(Code::NameTaken, message, span, "named like a parameter");
        }
        if !named.insert(text.to_owned()) {
            let message = format!("this type already has a `{text}`");
            self.error(Code::NameTaken, message, span, "named twice");
        }
        name_intern(self.db, text)
    }

    /// `Counter.doubled`: a member of a type its own scope declares, R-210, whatever its kind is.
    fn member_owner_check(&mut self, declaration: Declaration, name: NodeIndex, kind: SignatureKind) -> SignatureKind {
        let Some(names) = path_names(&self.view, name) else { harness::not_supported("P5") };
        let PathName { text: owner, span } = names[0];
        if names.len() > 2 {
            harness::not_supported("P1b");
        }
        let attaches = matches!(kind, SignatureKind::Function(_));
        let walk = path_walk(self.db, self.scope, &[owner]);
        path_seen(self.db, self.seen, [span].into_iter(), &walk);
        let found = walk.found;
        if let Some(error) = found.missing(self.db, "type", owner, span) {
            self.diagnostics.push(error);
            return SignatureKind::Error;
        }
        // The scalar types have no declaration, so their constants stand in the prelude's file.
        let is_prelude = prelude(self.db) == Some(self.scope.file);
        match found.declaration() {
            Some(named) if declaration_kind(self.db, named) == Some(DeclarationKind::Type) => {
                // Another scope attaches functions to a type, R-185, whose constants are its own scope's.
                if !attaches && Scope::around(self.db, named) != Scope::around(self.db, declaration) {
                    harness::not_supported("P3");
                }
                self.seen.uses(span, Target::Declaration(named));
                kind
            }
            _ if found.is_faulty() || found == (Found::Nothing { silent: true }) => SignatureKind::Error,
            None if matches!(found, Found::Scalar(_)) && (attaches || is_prelude) => kind,
            None if matches!(found, Found::Scalar(_)) => harness::not_supported("P3"),
            _ => {
                self.error(Code::KindWrong, format!("`{owner}` is no type"), span, "a type goes here");
                SignatureKind::Error
            }
        }
    }

    /// An attached constant without a value: what a struct asks of its members, R-223, whatever its type.
    fn required_constant_read(&mut self, name: NodeIndex, written: NodeIndex) -> SignatureKind {
        let Some(names) = path_names(&self.view, name) else { harness::not_supported("P5") };
        let texts = path_texts(&names);
        // One the scope gives a value, declared ahead of it in a header block, R-256.
        let whole_name = texts.join(".");
        let is_ahead = queries::names_of(self.db, self.scope.file, &whole_name).named(&whole_name).len() > 1;
        if is_ahead || self.scope.block.is_some() {
            harness::not_supported("P5");
        }
        let is_struct_owned = match path_walk(self.db, self.scope, &texts[..1]).found {
            Found::Scalar(_) => false,
            // `member_owner_check` reports an owner that is no type.
            found => found.declaration().is_none_or(|owner| {
                declaration_kind(self.db, owner) != Some(DeclarationKind::Type)
                    || is_declared_as(self.db, owner, NodeKind::Struct)
            }),
        };
        if !is_struct_owned {
            let message = "a constant takes a value; without one it is a requirement, which only a struct holds";
            self.error(Code::BodyMissing, message.to_owned(), self.view.span(name), "no value");
            return SignatureKind::Error;
        }
        if names_type_of_types(self.db, self.scope, &self.view, written) {
            return SignatureKind::RequiredType;
        }
        self.parameters.push(CompileTimeParameter { name: name_intern(self.db, "Self"), kind: CompileTimeKind::Type });
        match self.type_read(written) {
            Type::ERROR => SignatureKind::Error,
            required => SignatureKind::RequiredConstant(required),
        }
    }

    /// `Owner.(_ + _)` or `Owner.(_)`: the owner's type and the operator over the declared function.
    fn operator_read(&mut self, name: NodeIndex, kind: SignatureKind, group: Option<NameId>) -> SignatureKind {
        let SignatureKind::Function(function) = kind else { harness::not_supported("P1a") };
        // One attached in a body travels no further than the body, R-185.
        if self.scope.block.is_some() && self.view.kind(name) == NodeKind::Convert {
            harness::not_supported("P2");
        }
        let Some(owner_node) = self.view.slot(name, 0) else { return SignatureKind::Error };
        let owner = self.type_read(owner_node);
        let operator = match self.view.kind(name) {
            NodeKind::Convert => {
                let blank = self.view.slot(name, 1).is_some_and(|value| self.view.token_text(value) == "_");
                if !blank || function.parameters.len() != 1 {
                    harness::not_supported("P1a");
                }
                let source = function.parameters[0];
                if !self.owns(owner) && !self.owns(source) {
                    let message = format!(
                        "only the scope declaring `{}` or `{}` declares a conversion between them",
                        type_name(self.db, owner),
                        type_name(self.db, source)
                    );
                    self.error(Code::ConversionInvalid, message, self.view.span(name), "owns neither type");
                    return SignatureKind::Error;
                }
                if !self.converts_into(function.result, owner) {
                    let (owner, result) = (type_name(self.db, owner), type_name(self.db, function.result));
                    let message = format!("a conversion `{owner}.(_)` returns a `{owner}`, and this one a `{result}`");
                    let span = self.result_span().unwrap_or(self.view.span(name));
                    self.error(Code::TypeMismatch, message, span, "of another type");
                    return SignatureKind::Error;
                }
                name_intern(self.db, "")
            }
            _ => {
                let operator = operator_written(&self.view, name).unwrap_or_else(|| harness::not_supported("P1b"));
                let operands = if operator.ends_with('_') { 1 } else { 2 };
                if function.parameters.len() != operands {
                    harness::not_supported("P1b");
                }
                name_intern(self.db, operator)
            }
        };
        SignatureKind::Operator(OperatorSignature { owner, operator, group, function })
    }

    /// Whether a conversion's result is the type it is attached to, R-044: any instance of it for a type constructor.
    /// One in error has its own error.
    fn converts_into(&self, result: Type, owner: Type) -> bool {
        if result == owner || result.is_error() || owner.is_error() {
            return true;
        }
        let constructor = |written: Type| written.as_declared(self.db).map(|(declaration, _)| declaration);
        owner.is_generic(self.db) && constructor(result) == constructor(owner)
    }

    /// The result that the declared function writes, `None` when it writes none.
    fn result_span(&self) -> Option<Span> {
        let function = self.view.slot(self.view.declaration()?, 2)?;
        self.view.slot(function, 2).map(|result| self.view.span(result))
    }

    /// Whether this file declares a type, R-044: a declared type by its declaration, the scalars by `language/core`;
    /// the error type passes silently.
    fn owns(&self, written: Type) -> bool {
        match written.key(self.db) {
            TypeKey::Error => true,
            TypeKey::Named(declaration) | TypeKey::Instance { declaration, .. } => {
                declaration.file(self.db) == self.scope.file
            }
            TypeKey::Pointer { pointee, .. } => self.owns(*pointee),
            TypeKey::Scalar(_)
            | TypeKey::Lanes(_)
            | TypeKey::Function { .. }
            | TypeKey::CFunction(_)
            | TypeKey::Tuple(_)
            | TypeKey::Storage { .. }
            | TypeKey::Union(_)
            | TypeKey::Parameter(_)
            | TypeKey::Member { .. }
            | TypeKey::Value(_)
            | TypeKey::KnownFunction(_) => prelude(self.db) == Some(self.scope.file),
            TypeKey::ListEnd | TypeKey::List { .. } | TypeKey::Variant { .. } | TypeKey::VariantBare(_) => {
                panic!("a list's id is no type")
            }
        }
    }

    /// An `@intrinsic` declaration's types are its row's, R-247, a conversion's owner is its target, and a `T.(_)`
    /// widens, R-031: a `convert` that narrows or changes sign is a `std/convert` function, never `T.(x)`. A shift's
    /// count is of any unsigned type or a parameter over them, R-116.
    fn intrinsic_check(&mut self, intrinsic: Intrinsic, mark: NodeIndex, kind: SignatureKind) -> SignatureKind {
        let (parameters, result) = intrinsic.signature();
        let function = match &kind {
            SignatureKind::Function(function) => function,
            SignatureKind::Operator(operator) => &operator.function,
            SignatureKind::Attached(attached) => &attached.function,
            _ => return kind,
        };
        let wanted: Vec<Type> = parameters.iter().map(|scalar| Type::scalar(*scalar)).collect();
        let owner_fits = match &kind {
            SignatureKind::Operator(operator) if intrinsic.operation == Operation::Convert => {
                name_text(self.db, operator.operator).is_empty() && operator.owner == Type::scalar(intrinsic.target)
            }
            SignatureKind::Operator(operator) => {
                !name_text(self.db, operator.operator).is_empty() && operator.owner == Type::scalar(intrinsic.operand)
            }
            _ => true,
        };
        let typed = function.parameters.iter().chain([&function.result]).any(|written| written.is_error());
        let is_count = |written: Type| match written.key(self.db) {
            TypeKey::Parameter(_) => true,
            TypeKey::Scalar(scalar) => scalar.is_integer() && !scalar.is_signed(),
            _ => false,
        };
        let parameters_fit = match (intrinsic.operation.is_shift(), function.parameters.as_slice()) {
            (true, &[value, count]) => value == wanted[0] && is_count(count),
            (_, parameters) => parameters == wanted,
        };
        if !typed && (!parameters_fit || function.result != Type::scalar(result) || !owner_fits) {
            let names: Vec<&str> = parameters.iter().map(|scalar| scalar.name()).collect();
            let message = format!(
                "this intrinsic takes ({}) -> {}{}",
                names.join(", "),
                result,
                if intrinsic.operation == Operation::Convert {
                    format!(", declared as `{}.(_)`", intrinsic.target)
                } else {
                    format!(", declared on `{}`", intrinsic.operand)
                }
            );
            self.error(Code::MarkInvalid, message, self.view.token_span(mark), "its row's types differ");
            return kind;
        }
        let conversion =
            matches!(&kind, SignatureKind::Operator(operator) if name_text(self.db, operator.operator).is_empty());
        if conversion && intrinsic.operation == Operation::Convert && !intrinsic.operand.widens_to(intrinsic.target) {
            let message = format!(
                "`{}.(_)` takes the number types that widen into it, and `{}` does not; a narrowing or \
                 sign-changing `convert` is a `std/convert` function",
                intrinsic.target, intrinsic.operand
            );
            self.error(Code::MarkInvalid, message, self.view.token_span(mark), "does not widen");
        }
        kind
    }

    /// The declaration of the language item `name`, `None` where it is missing or has an error.
    fn item_checked(&self, name: &'static str) -> Option<Declaration> {
        let is_checked = |&item: &Declaration| queries::declaration_signature(self.db, item).diagnostics.is_empty();
        queries::language_item(self.db, name).filter(is_checked)
    }

    /// The declaration against its item's row, R-401: a row of a later phase is not supported yet, and a second
    /// declaration of one item is an error at its mark.
    fn item_check(
        &mut self,
        row: &'static lang::ItemRow,
        mark: NodeIndex,
        declaration: Declaration,
        kind: &SignatureKind,
    ) -> Option<&'static str> {
        let span = self.view.token_span(mark);
        let first = queries::language_item(self.db, row.name);
        if let Some(first) = first.filter(|&first| first != declaration) {
            let message = format!("a second declaration of the language item `{}`", row.name);
            let mut diagnostic =
                Diagnostic::error(Code::LanguageItemInvalid, message).with_primary(span, "the first one stands");
            if let Some(span) = declaration_name_span(self.db, first) {
                diagnostic = diagnostic.with_secondary(span, "the first declaration");
            }
            self.diagnostics.push(diagnostic);
            return None;
        }
        // A field without a type, as where `std/meta` did not read, has its own error. Those of the context are read
        // one by one, `field_type_read`.
        let has_type = |field: &FieldSignature| field.of_context.is_some() || !field.field_type.is_error();
        if matches!(kind, SignatureKind::Struct(fields) if !fields.iter().all(has_type)) {
            return None;
        }
        let is_start_and_count = |fields: &[FieldSignature], start: Type| {
            let wanted = [("start", start), ("count", count_type(self.db))];
            fields.len() == wanted.len()
                && fields.iter().zip(wanted).all(|(field, (name, written))| {
                    name_text(self.db, field.name) == name && field.field_type == written
                })
        };
        let fits = match (row.name, kind) {
            ("void" | "test_tag", SignatureKind::Struct(fields)) => fields.is_empty(),
            ("noreturn", SignatureKind::Union(variants)) => variants.is_empty(),
            ("string", SignatureKind::Struct(fields)) => {
                is_start_and_count(fields, Type::scalar(Scalar::U8).pointer_to(self.db, false))
            }
            ("char", SignatureKind::Struct(fields)) => {
                fields.len() == 1 && fields.iter().all(|field| field.field_type == Type::scalar(Scalar::U32))
            }
            ("fallible", SignatureKind::Attached(attached)) => {
                let function = &attached.function;
                let reads = |parameter: &Type| matches!(parameter.pointee(self.db), Some((_, false)));
                function.implementation == Implementation::Requirement
                    && function.parameters.len() == 1
                    && function.parameters.iter().all(reads)
                    && function.result == Type::scalar(Scalar::B8)
            }
            ("string_switch", SignatureKind::Function(function)) => {
                // An item it takes that is missing or in error has its own diagnostic.
                let [string, slice] = [self.item_checked("string")?, self.item_checked("slice")?];
                let string = Type::named(self.db, string);
                let wanted = [string, string, Type::scalar(Scalar::U64), words_slice_type(self.db, slice)];
                *function.parameters == wanted && function.result == Type::scalar(Scalar::U32)
            }
            ("precedence", SignatureKind::Skipped) | ("literal_struct", SignatureKind::Hook) => true,
            ("slice", SignatureKind::Struct(fields)) => {
                self.parameters.len() == 1 && is_start_and_count(fields, Type::parameter(self.db, 0))
            }
            // In this order: zero bytes never read as `none`, R-034, and the null address of a `?*T` is variant 1.
            ("option", SignatureKind::Union(variants)) => {
                let wanted = [("some", Some(Type::parameter(self.db, 0)), true), ("none", None, false)];
                self.parameters.len() == 1
                    && variants.len() == 2
                    && variants.iter().zip(wanted).all(|(variant, (name, payload, implicit))| {
                        name_text(self.db, variant.name) == name
                            && variant.payload == payload
                            && variant.implicit == implicit
                    })
            }
            ("branch" | "result", SignatureKind::Union(variants)) => {
                let is_result = row.name == "result";
                let wanted = if is_result { ["value", "error"] } else { ["proceed", "stop"] };
                self.parameters.len() == 2
                    && variants.len() == 2
                    && variants.iter().zip(wanted).enumerate().all(|(index, (variant, name))| {
                        name_text(self.db, variant.name) == name
                            && variant.payload == Some(Type::parameter(self.db, index as u32))
                            && variant.implicit == (is_result && index == 0)
                    })
            }
            ("c_longdouble", SignatureKind::Struct(fields)) => {
                let is_storage =
                    |field: &FieldSignature| matches!(field.field_type.key(self.db), TypeKey::Storage { .. });
                fields.len() == 1 && fields.iter().all(is_storage)
            }
            ("context", SignatureKind::Struct(_)) => self.parameters.is_empty(),
            (_, SignatureKind::Error) => return None,
            (
                "c_longdouble" | "void" | "noreturn" | "string" | "char" | "precedence" | "literal_struct" | "slice"
                | "option" | "fallible" | "string_switch" | "branch" | "result" | "test_tag" | "context",
                _,
            ) => false,
            _ => harness::not_supported(row.phase),
        };
        if !fits {
            let message = format!("the language item `{}` is {}", row.name, row.contract);
            self.error(Code::LanguageItemInvalid, message, span, "its declaration differs");
            return None;
        }
        Some(row.name)
    }
}

/// Whether a declaration is a function or a type, whose signature is not asked for where a number goes: a row of them,
/// each naming the one before in a count, would be read one within another.
pub(super) fn states_no_number(db: Db<'_>, declaration: Declaration) -> bool {
    matches!(declaration_kind(db, declaration), Some(DeclarationKind::Function | DeclarationKind::Type))
}

/// Whether a constant's value is a number, read from syntax alone.
fn constant_is_number(db: Db<'_>, constant: Declaration) -> bool {
    let Some(syntax) = queries::signature_syntax(db, constant) else { return false };
    let view = View::new(&syntax);
    let value = view.declaration().and_then(|node| view.slot(node, 2));
    value.is_some_and(|value| view.kind(value) == NodeKind::Number)
}

/// The parameters that a type constructor is declared over, as a help.
fn constructor_declared(db: Db<'_>, name: &str, parameters: &[CompileTimeParameter]) -> String {
    let declared = |parameter: &CompileTimeParameter| {
        let kind = if parameter.kind == CompileTimeKind::Value { "u64" } else { "type" };
        format!("{}: {kind}", name_text(db, parameter.name))
    };
    let taken: Vec<String> = parameters.iter().map(declared).collect();
    format!("`{name}` is declared over `({})`, in this order", taken.join(", "))
}
