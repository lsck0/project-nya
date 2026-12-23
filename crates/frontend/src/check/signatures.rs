//! Signatures: the marks, types, fields and constants a declaration's signature copy states, R-401, R-247, R-057, and
//! `declaration_signature`'s body.

use std::collections::BTreeSet;
use std::sync::Arc;

use super::integers::{
    LiteralError, LiteralValue, literal_noun, literal_parse, literal_value, number_literal, string_problem_text,
};
use super::names::{
    Bound, Found, Scope, Walk, local_named, local_type_error, path_names, path_seen, path_walk, target_walk,
};
use super::scopes::import_scope;
use super::{
    C_LIBRARY, Db, Type, TypeKey, View, binding_spans, declaration_kind, declaration_name_span, declaration_table,
    file_is_std, marks, path_scope, prelude, prelude_broken, scope_path, type_name,
};
use crate::database::{
    self as queries, Declaration, DeclarationKind, DeclarationSyntax, ScopeTarget, SyntaxFault, declaration_name,
    name_intern, name_text,
};
use crate::diagnostic::{Code, Diagnostic, Span};
use crate::lang::{self, Integer, Intrinsic, IntrinsicProblem, Operation, Primitive, Scalar};
use crate::query::{Seen, Target};
use crate::syntax::{NodeIndex, NodeKind};
use harness::intern::NameId;

/// How a function's calls run: its body, a C function, R-057, or a scalar intrinsic, R-247.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Implementation {
    Body,
    CImport {
        symbol: NameId,
        library: NameId,
    },
    Intrinsic(Intrinsic),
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

/// A struct field's name and type.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FieldSignature {
    pub name: NameId,
    pub field_type: Type,
}
const _: () = assert!(size_of::<FieldSignature>() == 8);

/// A union variant's name and the type it carries, `None` for one that carries nothing.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct VariantSignature {
    pub name: NameId,
    pub payload: Option<Type>,
}
const _: () = assert!(size_of::<VariantSignature>() == 12);

/// What an operator declaration declares: `Owner.(_ + _)` or the conversion `Owner.(_)`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct OperatorSignature {
    pub owner: Type,
    /// The operator's symbol, `+`; empty for a conversion.
    pub operator: NameId,
    /// The precedence group its `@precedence` mark joins, R-269.
    pub group: Option<NameId>,
    pub function: FunctionSignature,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum SignatureKind {
    /// A declaration whose diagnostics say why it has no signature.
    Error,
    Function(FunctionSignature),
    Operator(OperatorSignature),
    /// A `meta` primitive, whose arguments and result the checker knows.
    Primitive(Primitive),
    Struct(Vec<FieldSignature>),
    /// A union's variants in declaration order, none for `noreturn`, R-060.
    Union(Vec<VariantSignature>),
    /// An import and the scope it names, `None` when its diagnostic is the loader's.
    Import(Option<ScopeTarget>),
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
    /// A constant of `true` or `false`, a `b8`, R-115.
    Boolean(bool),
    /// A string constant's bytes, R-106, a `String` unless a type is declared.
    Text {
        bytes: Arc<[u8]>,
        declared: Option<Type>,
    },
    /// A constant whose value the checker never reads, the `precedence` item, R-269.
    Skipped,
}

/// A declaration's signature, its language item row when `std` marks it, and its diagnostics, positioned in its copy.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Signature {
    pub kind: SignatureKind,
    pub item: Option<&'static str>,
    pub diagnostics: Vec<Diagnostic>,
}

impl Signature {
    pub(crate) fn error() -> Self {
        Self { kind: SignatureKind::Error, item: None, diagnostics: Vec::new() }
    }

    pub fn function(&self) -> Option<&FunctionSignature> {
        match &self.kind {
            SignatureKind::Function(function) => Some(function),
            SignatureKind::Operator(operator) => Some(&operator.function),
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
                Implementation::CImport { symbol, library } => {
                    format!(" c_import {} {}", name_text(db, *library), name_text(db, *symbol))
                }
                Implementation::Intrinsic(intrinsic) => {
                    format!(" intrinsic {} {} {}", intrinsic.operand, intrinsic.operation.name(), intrinsic.target)
                }
                Implementation::Missing => " missing".to_owned(),
            };
            format!("fn({}) -> {}{how}", parameters.join(", "), type_name(db, function.result))
        };
        let kind = match &self.kind {
            SignatureKind::Error => "error".to_owned(),
            SignatureKind::Function(function) => function_line(function),
            SignatureKind::Primitive(primitive) => format!("primitive {primitive:?}").to_lowercase(),
            SignatureKind::Operator(operator) => {
                let symbol = name_text(db, operator.operator);
                let form = if symbol.is_empty() { "(_)".to_owned() } else { format!("(_ {symbol} _)") };
                format!("{}.{form} {}", type_name(db, operator.owner), function_line(&operator.function))
            }
            SignatureKind::Struct(fields) => {
                let fields: Vec<String> = fields
                    .iter()
                    .map(|field| format!("{}: {}", name_text(db, field.name), type_name(db, field.field_type)))
                    .collect();
                format!("struct {{ {} }}", fields.join("; "))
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
            SignatureKind::Import(target) => {
                let named = target.map_or("{missing}".to_owned(), |target| match target {
                    ScopeTarget::File(file) => scope_path(db, file),
                    ScopeTarget::Directory(directory) => path_scope(db, directory.path(db)),
                });
                format!("scope {named}")
            }
            SignatureKind::Alias(path) => format!("alias {}", name_text(db, *path)),
            SignatureKind::Integer { value, declared } => match declared {
                Some(declared) => format!("{value}: {}", type_name(db, *declared)),
                None => value.to_string(),
            },
            SignatureKind::Float { literal, declared } => match declared {
                Some(declared) => format!("{}: {}", name_text(db, *literal), type_name(db, *declared)),
                None => name_text(db, *literal).to_owned(),
            },
            SignatureKind::Boolean(truth) => truth.to_string(),
            SignatureKind::Text { bytes, declared } => {
                let text = format!("{:?}", String::from_utf8_lossy(bytes));
                declared.map_or(text.clone(), |declared| format!("{text}: {}", type_name(db, declared)))
            }
            SignatureKind::Skipped => "skipped".to_owned(),
        };
        match self.item {
            Some(item) => format!("{kind} lang {item}"),
            None => kind,
        }
    }
}

/// Reads types and marks out of a signature copy, collecting its diagnostics.
struct SignatureReader<'reader> {
    db: Db<'reader>,
    scope: Scope,
    view: View<'reader>,
    /// The locals a type written in a body sees, whose names may be the prelude's, R-210; none for a signature.
    locals: &'reader [Bound<'reader>],
    diagnostics: Vec<Diagnostic>,
    seen: Seen<'reader>,
}

impl SignatureReader<'_> {
    fn error(&mut self, code: Code, message: String, span: Span, label: &str) {
        self.diagnostics.push(Diagnostic::error(code, message).with_primary(span, label));
    }

    /// The number constant `literal`, a `-` before it included, that stands at `span`, R-261: untyped without a declared
    /// type, else a value its declared type holds, R-262, R-310, the number's error when it holds none.
    fn number_constant_read(&mut self, literal: &str, declared: Option<Type>, span: Span) -> SignatureKind {
        let checked = literal_parse(literal).and_then(|number| match declared {
            Some(declared) if declared.is_error() => Ok(SignatureKind::Error),
            Some(declared) => match declared.as_scalar().filter(|scalar| *scalar != Scalar::B8) {
                Some(scalar) => literal_value(&number, literal, scalar).map(|value| match value {
                    LiteralValue::Integer(value) => SignatureKind::Integer { value, declared: Some(declared) },
                    LiteralValue::Float(_) => {
                        SignatureKind::Float { literal: name_intern(self.db, literal), declared: Some(declared) }
                    }
                }),
                None => {
                    let (noun, label) = literal_noun(&number);
                    let message = format!("expected `{}`, found {noun}", type_name(self.db, declared));
                    Err(LiteralError::Refused(Code::TypeMismatch, message, label))
                }
            },
            None => Ok(match number.integer_untyped() {
                Some(value) => SignatureKind::Integer { value, declared: None },
                None => SignatureKind::Float { literal: name_intern(self.db, literal), declared: None },
            }),
        });
        checked.unwrap_or_else(|error| {
            self.diagnostics.extend(error.diagnostic(span));
            SignatureKind::Error
        })
    }

    /// A `b8` constant, whose declared type, when it states one, is `b8`.
    fn boolean_constant_read(&mut self, truth: bool, declared: Option<Type>, span: Span) -> SignatureKind {
        match declared {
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
                    .is_some_and(|named| queries::language_items(self.db).string == Some(named))
        });
        match declared {
            Some(declared) if !fits => self.literal_refuse("a string literal", declared, span),
            _ => SignatureKind::Text { bytes, declared },
        }
    }

    /// The error of a literal its constant's declared type does not take, silent for a type already in error.
    fn literal_refuse(&mut self, literal: &str, declared: Type, span: Span) -> SignatureKind {
        if !declared.is_error() {
            let message = format!("expected `{}`, found {literal}", type_name(self.db, declared));
            self.error(Code::TypeMismatch, message, span, literal);
        }
        SignatureKind::Error
    }

    /// The type a type expression names, R-030, R-106: a scalar, a declared type, `*T`, `*mut T`,
    /// `fn(T) -> U` or `scope.T`.
    fn type_read(&mut self, node: NodeIndex) -> Type {
        let view = &self.view;
        match view.kind(node) {
            NodeKind::Error => Type::ERROR,
            NodeKind::Identifier | NodeKind::Member => {
                let Some(names) = path_names(view, node) else { harness::not_supported("P1a") };
                let (first, span) = names[0];
                if let Some(bound) = local_named(self.db, self.scope, self.locals, first, view.mark(node)) {
                    self.diagnostics.push(local_type_error(first, span, bound.span));
                    return Type::ERROR;
                }
                let whole = view.span(node);
                match self.path_find(&names, "type") {
                    Some(found) => {
                        let (name, span) = names[names.len() - 1];
                        self.type_of_found(found, name, span, whole)
                    }
                    None => Type::ERROR,
                }
            }
            NodeKind::Chain => {
                let children = view.children(node);
                if let [operator, operand @ ..] = children.as_slice()
                    && view.kind(*operator) == NodeKind::Operator
                    && view.token_text(*operator).bytes().all(|byte| matches!(byte, b'*' | b'&'))
                    && (operand.is_empty() || view.token_text(*operator).contains('&'))
                {
                    let (message, label) = if view.token_text(*operator).contains('&') {
                        ("a pointer's type is written `*T`, and `&` points to a value", "no operator of a type")
                    } else {
                        ("`*` points to the type after it, `*T`, and none stands there", "no type")
                    };
                    self.error(Code::OperatorUnknown, message.to_owned(), view.token_span(*operator), label);
                    return Type::ERROR;
                }
                let [operator, operand] = children.as_slice() else { harness::not_supported("P1a") };
                // Neighbouring `*` are one token, `**T`.
                let levels = view.token_text(*operator).len();
                if view.kind(*operator) != NodeKind::Operator
                    || view.token_text(*operator).bytes().any(|byte| byte != b'*')
                {
                    harness::not_supported("P1a");
                }
                let (operand, mutable) = match view.kind(*operand) {
                    NodeKind::Mut => match view.slot(*operand, 0) {
                        Some(inner) => (inner, true),
                        None => return Type::ERROR,
                    },
                    _ => (*operand, false),
                };
                let pointee = self.type_read(operand);
                if pointee.is_error() {
                    return Type::ERROR;
                }
                (1..levels).fold(pointee.pointer_to(self.db, mutable), |inner, _| inner.pointer_to(self.db, false))
            }
            NodeKind::Function => {
                let function = self.function_read(node, Implementation::Missing);
                if function.result.is_error() || function.parameters.contains(&Type::ERROR) {
                    return Type::ERROR;
                }
                Type::function(self.db, &function.parameters, function.result)
            }
            _ => harness::not_supported("P1a"),
        }
    }

    /// The type the last name of a path finds, `whole` the span of the path.
    fn type_of_found(&mut self, found: Found, name: &str, span: Span, whole: Span) -> Type {
        match found {
            Found::Scalar(scalar) => {
                self.seen.typed(|| whole, Type::scalar(scalar));
                Type::scalar(scalar)
            }
            Found::Scope(_) => {
                self.error(Code::KindWrong, format!("`{name}` is no type"), span, "a type goes here");
                Type::ERROR
            }
            missing @ (Found::Private(_) | Found::Nothing { .. }) => {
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
                    let written = Type::named(self.db, entry.declaration);
                    self.seen.typed(|| whole, written);
                    written
                } else if entry.faulty {
                    Type::ERROR
                } else {
                    self.error(Code::KindWrong, format!("`{name}` is no type"), span, "a type goes here");
                    Type::ERROR
                }
            }
        }
    }

    /// What a path's last name finds; `None` once a name before it that is no scope, or that finds nothing, is reported,
    /// or its error stands elsewhere.
    fn path_find(&mut self, names: &[(&str, Span)], what: &str) -> Option<Found> {
        let texts: Vec<&str> = names.iter().map(|(text, _)| *text).collect();
        let walk = path_walk(self.db, self.scope, &texts);
        path_seen(self.db, self.seen, names.iter().map(|(_, span)| *span), &walk);
        if walk.steps.len() == names.len() {
            return Some(walk.found);
        }
        let (name, span) = names[walk.steps.len() - 1];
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
                    matches!(queries::declaration_signature(self.db, constant).kind, SignatureKind::Error)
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
        let target = names.text_of(entry.target);
        let walk = target_walk(self.db, self.scope, target);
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
        // A member of a value or a type is no scope's: the interpreter's, or a pattern over a value, R-212.
        if walk.steps.len() < spans.path.len() {
            let pattern = self.view.slot(node, 0).is_some_and(|name| self.view.kind(name) == NodeKind::Literal);
            harness::not_supported(if pattern { "P6" } else { "P3" });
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

    /// The scope an import's path names, a use of it recorded.
    fn import_read(&self, import: NodeIndex) -> Option<ScopeTarget> {
        let path = self.view.slot(import, 0)?;
        let target = import_scope(self.db, &string_value(&self.view, path)?);
        if let Some(ScopeTarget::File(file)) = target {
            self.seen.uses(self.view.span(path), Target::Scope(file));
        }
        target
    }

    /// Whether a constant's value, a path, names something; what it does not find is reported here or, a local, by the
    /// body around it.
    fn constant_found(&mut self, names: &[(&str, Span)]) -> bool {
        let Some(found) = self.path_find(names, "constant") else { return false };
        let (name, span) = names[names.len() - 1];
        self.diagnostics.extend(found.missing(self.db, "constant", name, span));
        !matches!(found, Found::Private(_) | Found::Nothing { .. })
    }

    /// A constant with a type whose value is another constant's, R-198: an untyped one takes the type as a literal
    /// does, R-261, and any other has it already.
    fn constant_read(
        &mut self,
        declaration: Declaration,
        names: &[(&str, Span)],
        declared: NodeIndex,
    ) -> SignatureKind {
        let declared = self.type_read(declared);
        let Some(found) = self.path_find(names, "constant") else { return SignatureKind::Error };
        let (name, span) = names[names.len() - 1];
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
        // `body_check` says which constant is too far, or that it needs itself.
        if queries::needs_too_long(self.db, declaration) {
            return SignatureKind::Error;
        }
        let kind = queries::declaration_signature(self.db, named.first()).kind.clone();
        let own = match &kind {
            SignatureKind::Integer { value, declared: None } => {
                return self.number_constant_read(&value.to_string(), Some(declared), span);
            }
            SignatureKind::Integer { declared: Some(own), .. } | SignatureKind::Float { declared: Some(own), .. } => {
                *own
            }
            SignatureKind::Float { literal, declared: None } => {
                return self.number_constant_read(name_text(self.db, *literal), Some(declared), span);
            }
            SignatureKind::Struct(_) | SignatureKind::Union(_) | SignatureKind::Import(_) => {
                self.error(Code::KindWrong, format!("`{name}` is no value"), span, "a value goes here");
                return SignatureKind::Error;
            }
            SignatureKind::Boolean(_) => Type::scalar(Scalar::B8),
            SignatureKind::Text { declared: Some(own), .. } => *own,
            SignatureKind::Text { bytes, declared: None } => {
                return self.text_constant_read(bytes.clone(), Some(declared), span);
            }
            SignatureKind::Function(_)
            | SignatureKind::Operator(_)
            | SignatureKind::Primitive(_)
            | SignatureKind::Skipped => harness::not_supported("P3"),
            SignatureKind::Error | SignatureKind::Alias(_) => {
                return SignatureKind::Error;
            }
        };
        if own == declared {
            return kind;
        }
        if own.widens_to(declared) {
            harness::not_supported("P2");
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
        if let Some(body) = self.view.slot(function, 5).filter(|_| is_type) {
            let span = self.view.token_span(body);
            let message = "a function type takes no body".to_owned();
            self.error(Code::UnexpectedToken, message, span, "a body");
        }
        for slot in [0, 3, 4] {
            if self.view.slot(function, slot).is_some() {
                harness::not_supported("P1a");
            }
        }
        let mut names = Vec::new();
        let mut parameters = Vec::new();
        if let Some(list) = self.view.slot(function, 1) {
            for parameter in self.view.children(list) {
                if self.view.kind(parameter) != NodeKind::Parameter {
                    harness::not_supported("P1a");
                }
                if self.view.slot(parameter, 2).is_some() {
                    harness::not_supported("P2");
                }
                let first = self.view.slot(parameter, 0);
                let (name, parameter_type) = match (first, self.view.slot(parameter, 1)) {
                    (name, Some(node)) => (name, self.type_read(node)),
                    (Some(node), None) if is_type => (None, self.type_read(node)),
                    _ => harness::not_supported("P5"),
                };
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
            }
        }
        let result = match self.view.slot(function, 2) {
            Some(node) => self.type_read(node),
            None => self.void_type(function),
        };
        if matches!(implementation, Implementation::CImport { .. }) {
            self.c_import_types_check(&parameters, result);
        }
        FunctionSignature { names, parameters, result, implementation }
    }

    /// A `@c_import` crosses the C boundary with scalars and pointers alone at P0, R-057, and returns them, `void` or
    /// `noreturn`; an aggregate argument or result needs R-303's classification, P3's.
    fn c_import_types_check(&self, parameters: &[Type], result: Type) {
        let items = queries::language_items(self.db);
        let crosses = |written: Type| {
            written.is_error()
                || written.is_pointer(self.db)
                || written.as_scalar().is_some_and(|scalar| scalar.bits() <= 64)
        };
        let returns = |written: Type| {
            crosses(written)
                || written
                    .as_named(self.db)
                    .is_some_and(|named| Some(named) == items.void || Some(named) == items.noreturn)
        };
        if !parameters.iter().all(|&parameter| crosses(parameter)) || !returns(result) {
            harness::not_supported("P3");
        }
    }

    /// `void`, the result of a function that names none, R-401.
    fn void_type(&mut self, at: NodeIndex) -> Type {
        match queries::language_items(self.db).void {
            Some(void) => Type::named(self.db, void),
            None if prelude_broken(self.db) => Type::ERROR,
            None => {
                let span = self.view.token_span(at);
                let message = "a function without a result returns `void`, and `std/core.nl` marks no `@lang(.void)`";
                self.error(Code::LanguageItemInvalid, message.to_owned(), span, "returns `void`");
                Type::ERROR
            }
        }
    }
}

/// The marks a declaration may carry at week 4 and what they gave.
#[derive(Default)]
struct MarksRead {
    item: Option<(&'static lang::ItemRow, NodeIndex)>,
    intrinsic: Option<(Intrinsic, NodeIndex)>,
    primitive: Option<Primitive>,
    c_import: Option<(String, String)>,
    /// The group of `@precedence(.group)`, R-269.
    precedence: Option<String>,
    /// The last `@intrinsic` or `@c_import` mark, read or refused, so a refused one is not also a missing body.
    implementation_mark: Option<NodeIndex>,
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
fn string_value(view: &View<'_>, node: NodeIndex) -> Option<String> {
    (view.kind(node) == NodeKind::String).then(|| lang::string_text(view.token_bytes(node)).ok()).flatten()
}

/// The error of an import's path literal that does not decode, R-106, at the escape.
fn import_path_error(view: &View<'_>, import: NodeIndex) -> Option<Diagnostic> {
    let path = view.slot(import, 0).filter(|&path| view.kind(path) == NodeKind::String)?;
    let problem = lang::string_text(view.token_bytes(path)).err()?;
    let (at, message) = string_problem_text(&problem, view.token_span(path));
    Some(Diagnostic::error(Code::LiteralInvalid, message.to_owned()).with_primary(at, "here"))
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
        let view_marks = marks(&self.view);
        for mark in view_marks {
            let span = self.view.token_span(mark.node);
            let argument = mark.arguments.first().copied();
            let one = mark.arguments.len() == 1;
            match mark.name {
                "lang" => {
                    if !std {
                        let message = "`@lang` marks a declaration of the toolchain's `std/` only".to_owned();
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
                        let message = "only `std` declares intrinsics".to_owned();
                        self.error(Code::MarkInvalid, message, span, "outside `std/`");
                        continue;
                    }
                    let name = argument.filter(|_| one).and_then(|argument| string_value(&self.view, argument));
                    let Some(name) = name else {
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
                        Some(group) => read.precedence = Some(group.to_owned()),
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
                            _ => valid = false,
                        }
                    }
                    if !valid {
                        let message =
                            "`@c_import` takes `.{ library = \"...\", symbol = \"...\" }`, each optional".to_owned();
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
                    read.c_import = Some((symbol, library));
                }
                other => {
                    let message = format!("no mark is named `@{other}`");
                    self.error(Code::MarkInvalid, message, span, "unknown mark");
                }
            }
        }
        read
    }

    fn declared_name(&self) -> String {
        let name = self.view.declaration().and_then(|declaration| self.view.slot(declaration, 0));
        name.map_or(String::new(), |name| self.view.token_text(name).to_owned())
    }
}

/// The type a type expression of `view` names, with the diagnostics of reading it: for a type written in a body, which
/// sees `locals`.
pub(super) fn type_read<'read>(
    db: Db<'read>,
    scope: Scope,
    view: View<'read>,
    locals: &'read [Bound<'read>],
    node: NodeIndex,
    seen: Seen<'read>,
) -> (Type, Vec<Diagnostic>) {
    let mut reader = SignatureReader { db, scope, view, locals, diagnostics: Vec::new(), seen };
    let written = reader.type_read(node);
    (written, reader.diagnostics)
}

/// The operator between the blanks of `Owner.(_ + _)`; `None` for any other form.
fn operator_written<'syntax>(view: &View<'syntax>, name: NodeIndex) -> Option<&'syntax str> {
    let form = view.slot(name, 1).map_or("", |node| view.text(node));
    let mut words = form.trim().trim_start_matches('(').trim_end_matches(')').split_whitespace();
    let (Some("_"), Some(operator), Some("_"), None) = (words.next(), words.next(), words.next(), words.next()) else {
        return None;
    };
    Some(operator)
}

/// The owner and the operator of a prelude's `Owner.(_ + _)`, or of its conversion, `Owner.(_)`, whose operator is
/// empty, read from the declaration's name alone. `None` for any other declaration and where the name does not tell,
/// which the signature then answers.
pub(super) fn prelude_operator_read(db: Db<'_>, declaration: Declaration) -> Option<(Type, String)> {
    if prelude(db) != Some(declaration.file(db)) {
        return None;
    }
    let syntax = queries::signature_syntax(db, declaration).filter(|syntax| syntax.fault == SyntaxFault::None)?;
    let view = View::new(&syntax);
    let name = view.declaration().and_then(|node| view.slot(node, 0))?;
    let operator = match view.kind(name) {
        NodeKind::Convert => "",
        NodeKind::MemberOperator => operator_written(&view, name)?,
        _ => return None,
    };
    let scope = Scope::of(db, declaration);
    let (owner, _) = type_read(db, scope, view, &[], view.slot(name, 0)?, Seen::NOTHING);
    (!owner.is_error()).then(|| (owner, operator.to_owned()))
}

/// `declaration_signature`'s body.
pub(crate) fn signature_build(db: Db<'_>, declaration: Declaration) -> Signature {
    signature_read(db, declaration, Seen::NOTHING)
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
    let Some(node) = view.declaration() else { return Signature::error() };
    if view.fault == SyntaxFault::Signature {
        return Signature::error();
    }
    let scope = Scope::of(db, declaration);
    let mut reader = SignatureReader { db, scope, view, locals: &[], diagnostics: Vec::new(), seen };
    for slot in [3, 4] {
        if reader.view.slot(node, slot).is_some() {
            harness::not_supported("P1a");
        }
    }
    let std = file_is_std(db, file);
    let marks = reader.marks_read(std);
    let name_node = reader.view.slot(node, 0);
    // A tagged one, R-175, ended the run at its tag.
    if let Some(name) = name_node.filter(|_| reader.declared_name() == "_") {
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
        (Some((symbol, library)), _) => {
            Implementation::CImport { symbol: name_intern(db, symbol), library: name_intern(db, library) }
        }
        (None, Some((intrinsic, _))) => Implementation::Intrinsic(*intrinsic),
        (None, None) => Implementation::Missing,
    };
    let function_type = declared_type.filter(|&node| reader.view.kind(node) == NodeKind::Function);
    if let (Some(primitive), Some(_), None) = (marks.primitive, function_type, value) {
        return Signature { kind: SignatureKind::Primitive(primitive), item: None, diagnostics: reader.diagnostics };
    }
    let is_alias = value.is_some_and(|value| reader.view.kind(value) != NodeKind::Function)
        && declaration_kind(db, declaration) == Some(DeclarationKind::Alias);
    let named_value = value.and_then(|value| path_names(&reader.view, value));
    let kind = match (function_type, value.map(|value| (value, reader.view.kind(value)))) {
        _ if is_alias => reader.alias_read(declaration, node),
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
        (None, Some((function, NodeKind::Function))) => {
            if implementation != Implementation::Missing {
                let mark = marks.implementation_mark.unwrap_or(node);
                let span = reader.view.token_span(mark);
                let message = "a function with a body is neither `@c_import` nor `@intrinsic`, which name what runs \
                               in its place"
                    .to_owned();
                reader.error(Code::MarkInvalid, message, span, "beside a body");
            }
            SignatureKind::Function(reader.function_read(function, Implementation::Body))
        }
        (None, Some((members, NodeKind::Struct))) => {
            for slot in [0, 1, 3] {
                if reader.view.slot(members, slot).is_some() {
                    harness::not_supported("P5");
                }
            }
            let mut fields = Vec::new();
            let mut named = BTreeSet::new();
            if let Some(list) = reader.view.slot(members, 2) {
                for field in reader.view.children(list) {
                    // A field's default is a constant the interpreter evaluates, R-049.
                    if reader.view.slot(field, 2).is_some() {
                        harness::not_supported("P3");
                    }
                    let name = reader.member_name_read(field, &mut named);
                    let field_type = match reader.view.slot(field, 1) {
                        Some(node) => reader.type_read(node),
                        None => harness::not_supported("P1a"),
                    };
                    if let Some(name) = reader.view.slot(field, 0) {
                        seen.field(reader.view.token_span(name), fields.len() as u32, field_type);
                    }
                    fields.push(FieldSignature { name, field_type });
                }
            }
            SignatureKind::Struct(fields)
        }
        (None, Some((members, NodeKind::Union))) => {
            for (slot, phase) in [(0, "P1b"), (1, "P6"), (3, "P5")] {
                if reader.view.slot(members, slot).is_some() {
                    harness::not_supported(phase);
                }
            }
            let mut variants = Vec::new();
            let mut named = BTreeSet::new();
            let list = reader.view.slot(members, 2).map(|list| reader.view.children(list)).unwrap_or_default();
            for variant in list {
                let name = reader.member_name_read(variant, &mut named);
                let payload = reader.view.slot(variant, 1).map(|node| reader.type_read(node));
                variants.push(VariantSignature { name, payload });
            }
            SignatureKind::Union(variants)
        }
        (None, Some((import, NodeKind::ScopeImport))) => {
            if reader.view.slot(import, 1).is_some() {
                harness::not_supported("P5");
            }
            match import_path_error(&reader.view, import) {
                Some(error) => {
                    reader.diagnostics.push(error);
                    SignatureKind::Error
                }
                None => SignatureKind::Import(reader.import_read(import)),
            }
        }
        (_, Some((value, _))) if let Some((negative, number)) = number_literal(&reader.view, value) => {
            let declared = declared_type.map(|node| reader.type_read(node));
            reader.number_constant_read(
                &reader.view.number_text(number, negative),
                declared,
                reader.view.token_span(number),
            )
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
                    let (at, message) = string_problem_text(&problem, span);
                    reader.error(Code::LiteralInvalid, message.to_owned(), at, "here");
                    SignatureKind::Error
                }
            }
        }
        (None, Some(_)) if marks.item.is_some_and(|(row, _)| row.name == "precedence") => SignatureKind::Skipped,
        (Some(_), Some((_, NodeKind::Function))) => harness::not_supported("P1a"),
        (None, Some(_)) if let (Some(names), Some(declared)) = (&named_value, declared_type) => {
            reader.constant_read(declaration, names, declared)
        }
        // A member that names nothing says so before its value waits for the interpreter.
        (None, Some(_)) if named_value.as_ref().is_some_and(|names| !reader.constant_found(names)) => {
            SignatureKind::Error
        }
        (_, Some((_, NodeKind::Enum | NodeKind::Tuple))) => harness::not_supported("P6"),
        (_, Some((_, NodeKind::Distinct))) => harness::not_supported("P2"),
        // Every other value is a constant the interpreter evaluates at compile time, R-070.
        (_, Some(_)) => harness::not_supported("P3"),
        (_, None) => {
            let span = name_node.map_or(reader.view.token_span(node), |name| reader.view.token_span(name));
            match marks.implementation_mark {
                Some(mark) => {
                    let message = "`@c_import` and `@intrinsic` declare a function, `fn(...)` its type".to_owned();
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
        Some((_, NodeKind::Identifier)) => kind,
        Some((_, NodeKind::Literal)) if is_alias => kind,
        Some((name, NodeKind::MemberOperator | NodeKind::Convert)) => {
            reader.operator_read(name, kind, marks.precedence.as_deref().map(|group| name_intern(db, group)))
        }
        Some((name, NodeKind::Member)) => reader.member_owner_check(declaration, name, kind),
        _ => harness::not_supported("P6"),
    };
    let kind = match marks.intrinsic {
        Some((intrinsic, mark)) => reader.intrinsic_check(intrinsic, mark, kind),
        None => kind,
    };
    let item = marks.item.and_then(|(row, mark)| reader.item_check(row, mark, declaration, &kind));
    Signature { kind, item, diagnostics: reader.diagnostics }
}

impl SignatureReader<'_> {
    /// The name of a struct's field or a union's variant, which joins `named`, those of its type before it.
    fn member_name_read(&mut self, member: NodeIndex, named: &mut BTreeSet<String>) -> NameId {
        // A marked or tagged member, `@implicit`, and a declaration in a type.
        if self.view.kind(member) != NodeKind::Field {
            harness::not_supported("P5");
        }
        let node = self.view.slot(member, 0);
        let name = node.map_or("", |node| self.view.token_text(node));
        if !named.insert(name.to_owned()) {
            let message = format!("this type already has a `{name}`");
            let span = self.view.token_span(node.unwrap_or(member));
            self.error(Code::NameTaken, message, span, "named twice");
        }
        name_intern(self.db, name)
    }

    /// `Counter.doubled`: a member of a type its own scope declares, R-210, whatever its kind is.
    fn member_owner_check(&mut self, declaration: Declaration, name: NodeIndex, kind: SignatureKind) -> SignatureKind {
        let Some(names) = path_names(&self.view, name) else { harness::not_supported("P5") };
        let (owner, span) = names[0];
        if names.len() > 2 {
            harness::not_supported("P1b");
        }
        let walk = path_walk(self.db, self.scope, &[owner]);
        path_seen(self.db, self.seen, [span].into_iter(), &walk);
        let found = walk.found;
        if let Some(error) = found.missing(self.db, "type", owner, span) {
            self.diagnostics.push(error);
            return SignatureKind::Error;
        }
        match found.declaration() {
            Some(named) if declaration_kind(self.db, named) == Some(DeclarationKind::Type) => {
                // A member of another scope's type comes with P1b's attached functions.
                if Scope::around(self.db, named) != Scope::around(self.db, declaration) {
                    harness::not_supported("P1b");
                }
                self.seen.uses(span, Target::Declaration(named));
                kind
            }
            _ if found.is_faulty() || found == (Found::Nothing { silent: true }) => SignatureKind::Error,
            None if matches!(found, Found::Scalar(_)) => harness::not_supported("P1b"),
            _ => {
                self.error(Code::KindWrong, format!("`{owner}` is no type"), span, "a type goes here");
                SignatureKind::Error
            }
        }
    }

    /// `Owner.(_ + _)` or `Owner.(_)`: the owner's type and the operator over the declared function.
    fn operator_read(&mut self, name: NodeIndex, kind: SignatureKind, group: Option<NameId>) -> SignatureKind {
        let SignatureKind::Function(function) = kind else { harness::not_supported("P1a") };
        // An operator or conversion attached in a body travels no further than the body, R-185, R-192.
        if self.scope.block.is_some() {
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
                name_intern(self.db, "")
            }
            // A declaration already in error is reported, not claimed for the phase of user operators, R-192.
            _ if prelude(self.db) != Some(self.scope.file) && !self.diagnostics.is_empty() => {
                return SignatureKind::Error;
            }
            _ if prelude(self.db) != Some(self.scope.file) => harness::not_supported("P2"),
            _ => {
                let operator = operator_written(&self.view, name).filter(|_| function.parameters.len() == 2);
                name_intern(self.db, operator.unwrap_or_else(|| harness::not_supported("P1b")))
            }
        };
        SignatureKind::Operator(OperatorSignature { owner, operator, group, function })
    }

    /// Whether this file declares a type, R-044: a declared type by its declaration, the scalars by `std/core`; the
    /// error type passes silently.
    fn owns(&self, written: Type) -> bool {
        match written.key(self.db) {
            TypeKey::Error => true,
            TypeKey::Named(declaration) => declaration.file(self.db) == self.scope.file,
            TypeKey::Pointer { pointee, .. } => self.owns(*pointee),
            TypeKey::Scalar(_) | TypeKey::Function { .. } => prelude(self.db) == Some(self.scope.file),
            TypeKey::ListEnd | TypeKey::List { .. } => panic!("a list's id is no type"),
        }
    }

    /// An `@intrinsic` declaration's types are its row's, R-247, a conversion's owner is its target, and a `T.(_)`
    /// widens, R-031: a `convert` that narrows or changes sign is a `std/convert` function, never `T.(x)`.
    fn intrinsic_check(&mut self, intrinsic: Intrinsic, mark: NodeIndex, kind: SignatureKind) -> SignatureKind {
        let (parameters, result) = intrinsic.signature();
        let function = match &kind {
            SignatureKind::Function(function) => function,
            SignatureKind::Operator(operator) => &operator.function,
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
        if !typed && (function.parameters != wanted || function.result != Type::scalar(result) || !owner_fits) {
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
                "`{}.(_)` takes the integer types that widen into it, and `{}` does not; a narrowing or \
                 sign-changing `convert` is a `std/convert` function",
                intrinsic.target, intrinsic.operand
            );
            self.error(Code::MarkInvalid, message, self.view.token_span(mark), "does not widen");
        }
        kind
    }

    /// The declaration against its item's row, R-401: each row week 4 reaches checked, a later row not supported yet,
    /// and a second declaration of one item an error at its mark.
    fn item_check(
        &mut self,
        row: &'static lang::ItemRow,
        mark: NodeIndex,
        declaration: Declaration,
        kind: &SignatureKind,
    ) -> Option<&'static str> {
        if row.phase != "P0" {
            harness::not_supported(row.phase);
        }
        let span = self.view.token_span(mark);
        let first = queries::language_items(self.db).first(row.name);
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
        let fits = match (row.name, kind) {
            ("void", SignatureKind::Struct(fields)) => fields.is_empty(),
            ("noreturn", SignatureKind::Union(variants)) => variants.is_empty(),
            ("string", SignatureKind::Struct(fields)) => {
                let byte_pointer = Type::scalar(Scalar::U8).pointer_to(self.db, false);
                let wanted = [("start", byte_pointer), ("count", Type::scalar(Scalar::U64))];
                fields.len() == 2
                    && fields.iter().zip(wanted).all(|(field, (name, written))| {
                        name_text(self.db, field.name) == name && field.field_type == written
                    })
            }
            ("precedence", SignatureKind::Skipped) => true,
            (_, SignatureKind::Error) => return None,
            _ => false,
        };
        if !fits {
            let message = format!("the language item `{}` is {}", row.name, row.contract);
            self.error(Code::LanguageItemInvalid, message, span, "its declaration differs");
            return None;
        }
        Some(row.name)
    }
}

/// Whether a constant's value is a number, read from syntax alone.
fn constant_is_number(db: Db<'_>, constant: Declaration) -> bool {
    let Some(syntax) = queries::signature_syntax(db, constant) else { return false };
    let view = View::new(&syntax);
    let value = view.declaration().and_then(|node| view.slot(node, 2));
    value.is_some_and(|value| view.kind(value) == NodeKind::Number)
}
