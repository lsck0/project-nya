//! Signatures: the marks, types, fields and constants a declaration's signature copy states, R-401, R-247, R-057, and
//! `declaration_signature`'s body.

use super::integers::number_problem_describe;
use super::names::{Found, member_find, name_find};
use super::{
    C_LIBRARY, Db, Type, TypeKey, View, declaration_kind, declaration_name_span, file_at, file_is_std, layout, marks,
    prelude, prelude_broken, scope_path, type_name,
};
use crate::database::{self as queries, Declaration, DeclarationKind, SourceFile, name_intern, name_text};
use crate::diagnostic::{Code, Diagnostic, Span};
use crate::lang::{self, Integer, Intrinsic, IntrinsicProblem, NumberProblem, Operation, Scalar};
use crate::loader;
use crate::query::{Seen, Target};
use crate::syntax::{NodeIndex, NodeKind, SyntaxTree};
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
const _: () = assert!(size_of::<VariantSignature>() == 12);

/// A union variant's name and the type it carries, `None` for one that carries nothing.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct VariantSignature {
    pub name: NameId,
    pub payload: Option<Type>,
}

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
    Struct(Vec<FieldSignature>),
    /// A union's variants in declaration order, none for `noreturn`, R-060.
    Union(Vec<VariantSignature>),
    /// An import and the file it names, `None` when its diagnostic is the loader's.
    Import(Option<SourceFile>),
    /// An integer constant: its exact value, untyped unless a type is declared, R-261.
    Integer {
        value: Integer,
        declared: Option<Type>,
    },
    /// A float constant, R-262: its literal as written, a `-` before it included, whose exact value each use converts
    /// into its place's type, untyped unless a type is declared, R-261.
    Float {
        literal: NameId,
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
    fn error() -> Self {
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
            SignatureKind::Import(file) => {
                format!("scope {}", file.map_or("{missing}".to_owned(), |file| scope_path(db, file)))
            }
            SignatureKind::Integer { value, declared } => match declared {
                Some(declared) => format!("{value}: {}", type_name(db, *declared)),
                None => value.to_string(),
            },
            SignatureKind::Float { literal, declared } => match declared {
                Some(declared) => format!("{}: {}", name_text(db, *literal), type_name(db, *declared)),
                None => name_text(db, *literal).to_owned(),
            },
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
    file: SourceFile,
    view: View<'reader>,
    diagnostics: Vec<Diagnostic>,
    seen: Seen<'reader>,
}

impl SignatureReader<'_> {
    fn error(&mut self, code: Code, message: String, span: Span, label: &str) {
        self.diagnostics.push(Diagnostic::error(code, message).with_primary(span, label));
    }

    /// An integer constant, R-261: untyped without a declared type, else a value its declared integer type holds,
    /// R-310, the number's error when it holds none.
    fn integer_constant_read(&mut self, value: Integer, declared: Option<Type>, number: NodeIndex) -> SignatureKind {
        let Some(declared) = declared.filter(|declared| !declared.is_error()) else {
            return match declared {
                Some(_) => SignatureKind::Error,
                None => SignatureKind::Integer { value, declared: None },
            };
        };
        // An integer literal exact in a float type takes it, R-262.
        if declared.is_float() {
            harness::not_supported("P1a");
        }
        let span = self.view.token_span(number);
        let Some(scalar) = declared.as_scalar().filter(|scalar| scalar.is_integer()) else {
            let message = format!("expected `{}`, found an integer literal", type_name(self.db, declared));
            self.error(Code::TypeMismatch, message, span, "an integer");
            return SignatureKind::Error;
        };
        match lang::integer_literal(scalar, value) {
            Ok(_) => SignatureKind::Integer { value, declared: Some(declared) },
            Err(lang::LiteralError::OutOfRange { minimum, maximum }) => {
                let message = format!("`{value}` is out of the range of `{scalar}`, {minimum} to {maximum}");
                self.error(Code::LiteralInvalid, message, span, "out of range");
                SignatureKind::Error
            }
        }
    }

    /// The type a type expression names, R-030, R-106: a scalar, a declared type, `*T`, `*mut T`,
    /// `fn(T) -> U` or `scope.T`.
    fn type_read(&mut self, node: NodeIndex) -> Type {
        let view = &self.view;
        match view.kind(node) {
            NodeKind::Error => Type::ERROR,
            NodeKind::Identifier => {
                let name = view.token_text(node);
                let found = name_find(self.db, self.file, name);
                self.type_of_found(found, name, node)
            }
            NodeKind::Member => {
                let Some(object) = view.slot(node, 0) else { return Type::ERROR };
                let name = self.view.text(node).rsplit('.').next().unwrap_or_default().trim().to_owned();
                match self.import_target(object) {
                    Ok(target) => {
                        let found = member_find(self.db, target, &name);
                        self.type_of_found(found, &name, node)
                    }
                    Err(()) => Type::ERROR,
                }
            }
            NodeKind::Chain => {
                let children = view.children(node);
                let [operator, operand] = children.as_slice() else { harness::not_supported("P1a") };
                if view.kind(*operator) != NodeKind::Operator || view.token_text(*operator) != "*" {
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
                pointee.pointer_to(self.db, mutable)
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

    fn type_of_found(&mut self, found: Found, name: &str, node: NodeIndex) -> Type {
        let span = self.view.token_span(node);
        match found {
            Found::Scalar(scalar) => {
                self.seen.typed(|| self.view.span(node), Type::scalar(scalar));
                Type::scalar(scalar)
            }
            Found::Nothing { silent: true } => Type::ERROR,
            Found::Nothing { silent: false } => {
                if let Some(phase) = lang::later_type_phase(name) {
                    harness::not_supported(phase);
                }
                self.error(Code::NameUnknown, format!("no type named `{name}`"), span, "not found");
                Type::ERROR
            }
            Found::Declarations(named) => {
                let declaration = named.first();
                self.seen.uses(self.view.last_token_span(node), Target::Declaration(declaration));
                if declaration_kind(self.db, declaration) == Some(DeclarationKind::Type) {
                    let written = Type::named(self.db, declaration);
                    self.seen.typed(|| self.view.span(node), written);
                    written
                } else {
                    self.error(Code::KindWrong, format!("`{name}` is no type"), span, "a type goes here");
                    Type::ERROR
                }
            }
        }
    }

    /// The file an object names when it is an import, `Err` after its diagnostic or when nothing is to say.
    fn import_target(&mut self, object: NodeIndex) -> Result<Option<SourceFile>, ()> {
        if self.view.kind(object) != NodeKind::Identifier {
            harness::not_supported("P1a");
        }
        let name = self.view.token_text(object);
        let span = self.view.token_span(object);
        match name_find(self.db, self.file, name) {
            Found::Declarations(named) => {
                self.seen.uses(span, Target::Declaration(named.first()));
                // The syntax before the signature, which may be the one being read, `fn(x: f.T)` of `f`.
                let may_be_scope = match declaration_kind(self.db, named.first()) {
                    Some(DeclarationKind::Import) => true,
                    Some(DeclarationKind::Constant) => !constant_is_number(self.db, named.first()),
                    _ => false,
                };
                if may_be_scope {
                    match queries::declaration_signature(self.db, named.first()).kind {
                        SignatureKind::Import(target) => return Ok(target),
                        SignatureKind::Error => return Err(()),
                        _ => {}
                    }
                }
                self.error(Code::KindWrong, format!("`{name}` is no scope"), span, "a scope goes here");
                Err(())
            }
            Found::Nothing { silent: true } => Err(()),
            _ => {
                self.error(Code::NameUnknown, format!("no scope named `{name}`"), span, "not found");
                Err(())
            }
        }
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
        let crosses =
            |written: Type| written.is_error() || written.is_pointer(self.db) || written.as_scalar().is_some();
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

/// Whether a constant's value is a number, read from syntax alone.
fn constant_is_number(db: Db<'_>, constant: Declaration) -> bool {
    let Some(syntax) = queries::signature_syntax(db, constant) else { return false };
    let view = View::new(&syntax);
    let value = view.declaration().and_then(|node| view.slot(node, 2));
    value.is_some_and(|value| view.kind(value) == NodeKind::Number)
}

/// The marks a declaration may carry at week 4 and what they gave.
#[derive(Default)]
struct MarksRead {
    item: Option<(&'static lang::ItemRow, NodeIndex)>,
    intrinsic: Option<(Intrinsic, NodeIndex)>,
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
    if view.kind(node) != NodeKind::String {
        return None;
    }
    lang::string_decode(view.token_bytes(node)).ok().and_then(|bytes| String::from_utf8(bytes).ok())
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
            match mark.name.as_str() {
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
                    if library != C_LIBRARY {
                        let message = format!(
                            "a single file links the platform's C library alone, `{C_LIBRARY}`; `{library}` is a \
                             library a `build.nl` links"
                        );
                        self.error(Code::MarkInvalid, message, span, "another library");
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

/// The type a type expression of `view` names, with the diagnostics of reading it: for a type written in a body.
pub(super) fn type_read<'read>(
    db: Db<'read>,
    file: SourceFile,
    view: View<'read>,
    node: NodeIndex,
    seen: Seen<'read>,
) -> (Type, Vec<Diagnostic>) {
    let mut reader = SignatureReader { db, file, view, diagnostics: Vec::new(), seen };
    let written = reader.type_read(node);
    (written, reader.diagnostics)
}

/// `declaration_signature`'s body.
pub(crate) fn signature_build(db: Db<'_>, declaration: Declaration) -> Signature {
    signature_read(db, declaration, Seen::NOTHING)
}

pub(super) fn signature_read<'read>(db: Db<'read>, declaration: Declaration, seen: Seen<'read>) -> Signature {
    let Some(syntax) = queries::signature_syntax(db, declaration) else { return Signature::error() };
    let file = declaration.file(db);
    let view = View::new(&syntax);
    let Some(node) = view.declaration() else { return Signature::error() };
    if view.has_error_node(SyntaxTree::ROOT) {
        return Signature::error();
    }
    let mut reader = SignatureReader { db, file, view, diagnostics: Vec::new(), seen };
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
        seen.declares(reader.view.span(name));
    }
    let implementation = match (&marks.c_import, &marks.intrinsic) {
        (Some((symbol, library)), _) => {
            Implementation::CImport { symbol: name_intern(db, symbol), library: name_intern(db, library) }
        }
        (None, Some((intrinsic, _))) => Implementation::Intrinsic(*intrinsic),
        (None, None) => Implementation::Missing,
    };
    let function_type = declared_type.filter(|&node| reader.view.kind(node) == NodeKind::Function);
    let kind = match (function_type, value.map(|value| (value, reader.view.kind(value)))) {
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
            if let Some(list) = reader.view.slot(members, 2) {
                for field in reader.view.children(list) {
                    if reader.view.kind(field) != NodeKind::Field || reader.view.slot(field, 2).is_some() {
                        harness::not_supported("P1a");
                    }
                    let field_name = reader.view.slot(field, 0);
                    let name = name_intern(db, field_name.map_or("", |name| reader.view.token_text(name)));
                    if fields.iter().any(|field: &FieldSignature| field.name == name) {
                        harness::not_supported("P1a");
                    }
                    let field_type = match reader.view.slot(field, 1) {
                        Some(node) => reader.type_read(node),
                        None => harness::not_supported("P1a"),
                    };
                    if let Some(name) = field_name {
                        seen.field(reader.view.token_span(name), fields.len() as u32, field_type);
                    }
                    fields.push(FieldSignature { name, field_type });
                }
            }
            SignatureKind::Struct(fields)
        }
        (None, Some((members, NodeKind::Union))) => {
            let empty = reader.view.slot(members, 2).is_none_or(|list| reader.view.children(list).is_empty());
            if !empty || reader.view.children(members).len() > 1 {
                harness::not_supported("P1a");
            }
            SignatureKind::Union(Vec::new())
        }
        (None, Some((import, NodeKind::ScopeImport))) => {
            if reader.view.slot(import, 1).is_some() {
                harness::not_supported("P5");
            }
            let path = reader.view.slot(import, 0);
            let text = path.and_then(|path| string_value(&reader.view, path));
            let target = text.and_then(|text| loader::import_resolve(layout(db), &text).ok());
            let target = target.and_then(|target| file_at(db, &target));
            if let (Some(path), Some(file)) = (path, target) {
                seen.uses(reader.view.span(path), Target::Scope(file));
            }
            SignatureKind::Import(target)
        }
        (_, Some((number, NodeKind::Number))) => {
            let declared = declared_type.map(|node| reader.type_read(node));
            match lang::integer_parse(reader.view.token_bytes(number)) {
                Ok(value) => reader.integer_constant_read(value, declared, number),
                Err(NumberProblem::Float) => harness::not_supported("P1a"),
                Err(problem) => {
                    let (message, span, label) =
                        number_problem_describe(problem, &reader.view, number, false, declared);
                    reader.error(Code::LiteralInvalid, message, span, label);
                    SignatureKind::Error
                }
            }
        }
        (None, Some(_)) if marks.item.is_some_and(|(row, _)| row.name == "precedence") => SignatureKind::Skipped,
        (Some(_), Some((_, NodeKind::Function))) => harness::not_supported("P1a"),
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
        Some((name, NodeKind::MemberOperator | NodeKind::Convert)) => {
            reader.operator_read(name, kind, marks.precedence.as_deref().map(|group| name_intern(db, group)))
        }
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
    /// `Owner.(_ + _)` or `Owner.(_)`: the owner's type and the operator over the declared function.
    fn operator_read(&mut self, name: NodeIndex, kind: SignatureKind, group: Option<NameId>) -> SignatureKind {
        let SignatureKind::Function(function) = kind else { harness::not_supported("P1a") };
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
            _ if prelude(self.db) != Some(self.file) && !self.diagnostics.is_empty() => return SignatureKind::Error,
            _ if prelude(self.db) != Some(self.file) => harness::not_supported("P2"),
            _ => {
                let operator_name = self.view.slot(name, 1).map_or("", |node| self.view.text(node));
                let inner = operator_name.trim().trim_start_matches('(').trim_end_matches(')');
                let words: Vec<&str> = inner.split_whitespace().collect();
                match words.as_slice() {
                    ["_", operator, "_"] if function.parameters.len() == 2 => name_intern(self.db, operator),
                    _ => harness::not_supported("P1b"),
                }
            }
        };
        SignatureKind::Operator(OperatorSignature { owner, operator, group, function })
    }

    /// Whether this file declares a type, R-044: a declared type by its declaration, the scalars by `std/core`; the
    /// error type passes silently.
    fn owns(&self, written: Type) -> bool {
        match written.key(self.db) {
            TypeKey::Error => true,
            TypeKey::Named(declaration) => declaration.file(self.db) == self.file,
            TypeKey::Pointer { pointee, .. } => self.owns(*pointee),
            TypeKey::Scalar(_) | TypeKey::Function { .. } => prelude(self.db) == Some(self.file),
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
