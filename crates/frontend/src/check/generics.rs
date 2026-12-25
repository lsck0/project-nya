//! Generic declarations, R-051: the compile time parameters of a struct, union or function and what they `requires`,
//! the members and signatures of an instance, the type operators of `language/core`, R-034, R-277, and the instances a
//! program reaches. A type argument is a type and a value argument a `u64`; the other values and a `$T` in a value's
//! place are P5's.

use std::collections::BTreeSet;
use std::sync::Arc;

use super::clauses::{Asks, Requirement, TypeRule, requirements_read};
use super::enums::EnumSignature;
use super::function_values::has_adapter_argument;
use super::names::{Scope, name_declared};
use super::operators::{operator_name_key, type_operators};
use super::signatures::SignatureReader;
use super::{
    CheckedBody, Db, FieldSignature, FunctionSignature, Implementation, SignatureKind, Type, TypeKey, TypeList,
    VariantSignature, View, declaration_kind, file_broken, is_constant, prelude, program_files, type_name,
};
use crate::database::{
    self as queries, Declaration, DeclarationKind, Instance, SourceFile, declaration_name, instance_index, name_intern,
    name_text,
};
use crate::diagnostic::Diagnostic;
use crate::query::Seen;
use crate::syntax::{NodeIndex, NodeKind};
use harness::intern::NameId;

/// A compile time parameter: `T: type` or `count: u64` of a type, `$T`, `$count` or `$step: fn(n: T) -> T` of a
/// function.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CompileTimeParameter {
    pub name: NameId,
    pub kind: CompileTimeKind,
}
const _: () = assert!(size_of::<CompileTimeParameter>() == 12);

/// What a compile time parameter stands for, and so what its argument is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CompileTimeKind {
    Type,
    /// A `u64`, its argument a `TypeKey::Value`.
    Value,
    /// A function of this type, which may name the parameters before it; its argument is a `TypeKey::KnownFunction`.
    Function(Type),
    /// A local that a function literal's capture list names, R-053; its argument is the local's type.
    Capture {
        mutable: bool,
    },
}

/// What the name of a compile time parameter means where it is read: its argument in an instance, itself in a
/// signature.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct ParameterMeaning {
    pub(super) meaning: Type,
    pub(super) kind: CompileTimeKind,
}

/// A struct's or union's compile time parameters and what they require, with the errors in its clause.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct TypeParameters {
    pub parameters: Vec<CompileTimeParameter>,
    pub requirements: Vec<Requirement>,
    pub diagnostics: Vec<Diagnostic>,
    /// Its declaration does not parse, which has its own error, so how many it takes is not known.
    pub is_unparsed: bool,
}

/// The type operators of `language/core` over up to this many sizes, R-277.
pub(super) const SIZES_MAX: usize = 4;

/// How deep instances nest, R-311, one calling the next or a type's arguments over one another.
pub(crate) const INSTANCE_DEPTH_MAX: usize = 64;

/// `type_parameters`' body.
pub(crate) fn type_parameters_build(db: Db<'_>, declaration: Declaration) -> TypeParameters {
    let mut found = TypeParameters::default();
    let Some(syntax) = queries::signature_syntax(db, declaration) else {
        found.is_unparsed = true;
        return found;
    };
    let view = View::new(&syntax);
    let Some(value) = view.declaration().and_then(|node| view.slot(node, 2)) else { return found };
    if !matches!(view.kind(value), NodeKind::Struct | NodeKind::Union) {
        return found;
    }
    for parameter in view.slot(value, 0).map(|list| view.children(list)).unwrap_or_default() {
        let (Some(name), Some(kind)) = (view.slot(parameter, 0), view.slot(parameter, 1)) else {
            harness::not_supported("P5")
        };
        let kind = match view.text(kind) {
            "type" => CompileTimeKind::Type,
            "u64" => CompileTimeKind::Value,
            _ => harness::not_supported("P5"),
        };
        if view.slot(parameter, 2).is_some() {
            harness::not_supported("P5");
        }
        found.parameters.push(CompileTimeParameter { name: name_intern(db, view.token_text(name)), kind });
    }
    if let Some(requires) = view.slot(value, 3) {
        // A clause on `Self` includes another shape, R-223.
        let self_parameter = CompileTimeParameter { name: name_intern(db, "Self"), kind: CompileTimeKind::Type };
        let subjects: Vec<CompileTimeParameter> = found.parameters.iter().copied().chain([self_parameter]).collect();
        found.requirements = requirements_read(db, declaration, &view, requires, &subjects, &mut found.diagnostics);
        // A shape's members are signatures, which a type read inside one cannot wait on.
        let self_type = Type::parameter(db, found.parameters.len() as u32);
        let asks_shape_of_parameter = |requirement: &Requirement| match requirement.asks {
            Asks::OfType { subject, rule: TypeRule::Shape(_) } => !subject.all_parts(db).contains(&self_type),
            _ => false,
        };
        if found.requirements.iter().any(asks_shape_of_parameter) {
            harness::not_supported("P5");
        }
    }
    found
}

/// A function's signature with its parameters replaced by an instance's arguments.
pub(super) fn function_substitute(db: Db<'_>, function: &FunctionSignature, arguments: &[Type]) -> FunctionSignature {
    let of = |written: &Type| written.substitute(db, arguments);
    FunctionSignature {
        names: function.names.clone(),
        parameters: function.parameters.iter().map(of).collect(),
        result: of(&function.result),
        implementation: function.implementation.clone(),
    }
}

/// The signature of a function's instance, `None` for a declaration that is no function.
pub(super) fn instance_function(db: Db<'_>, instance: Instance) -> Option<FunctionSignature> {
    let signature = queries::declaration_signature(db, instance.declaration(db));
    let arguments = instance.arguments(db);
    let mut function = function_substitute(db, signature.function()?, arguments);
    if has_adapter_argument(&signature, arguments) {
        function.implementation = Implementation::Body;
    }
    Some(function)
}

/// What a type holds: a declared one its fields or variants, its parameters replaced by its arguments, and a tuple its
/// parts, each named by its position, R-213. `Values` are an enum's named values, R-037, and `Overlaid` the members of
/// a C union, which all lie at its start, R-227.
pub(crate) enum Members {
    Fields(Vec<FieldSignature>),
    Variants(Vec<VariantSignature>),
    Values(EnumSignature),
    Overlaid(Vec<FieldSignature>),
    /// A declaration in error.
    Error,
    /// A type without members: a scalar, a pointer, a storage.
    None,
}

/// What a function literal captures, the fields of its environment: a copy of the local, or a pointer to one that it
/// captures `mut`, R-053. No other function captures anything, and a constant in a literal's body, whose instance has
/// the literal's arguments, has no environment.
pub(super) fn captured_fields(db: Db<'_>, function: Instance) -> Vec<FieldSignature> {
    if function.arguments(db).is_empty() || is_constant(db, function.declaration(db)) {
        return Vec::new();
    }
    let signature = queries::declaration_signature(db, function.declaration(db));
    let captures = signature.parameters.iter().zip(function.arguments(db));
    captures
        .filter_map(|(parameter, &local_type)| {
            let CompileTimeKind::Capture { mutable } = parameter.kind else { return None };
            let field_type = if mutable { local_type.pointer_to(db, true) } else { local_type };
            Some(FieldSignature { name: parameter.name, field_type, has_default: false, mark: None })
        })
        .collect()
}

/// The first parameter of a literal that captures, before those it states: a pointer to its environment.
pub(super) fn environment_parameter(db: Db<'_>, function: Instance) -> Option<Type> {
    let captures = !captured_fields(db, function).is_empty();
    captures.then(|| Type::known_function(db, function).pointer_to(db, false))
}

pub(crate) fn members_of(db: Db<'_>, written: Type) -> Members {
    if let Some(variants) = written.union_variants(db) {
        return Members::Variants(variants);
    }
    let (declaration, arguments) = match *written.key(db) {
        TypeKey::Named(declaration) => (declaration, TypeList::EMPTY),
        TypeKey::Instance { declaration, arguments } => (declaration, arguments),
        TypeKey::Tuple(parts) => {
            let part = |(index, field_type): (usize, Type)| FieldSignature {
                name: name_intern(db, &index.to_string()),
                field_type,
                has_default: false,
                mark: None,
            };
            return Members::Fields(parts.types(db).enumerate().map(part).collect());
        }
        TypeKey::KnownFunction(known) => return Members::Fields(captured_fields(db, known)),
        TypeKey::Error => return Members::Error,
        _ => return Members::None,
    };
    let arguments = &arguments.to_vec(db);
    let substituted = |fields: &[FieldSignature]| -> Vec<FieldSignature> {
        let substituted = |field: &FieldSignature| FieldSignature {
            field_type: field.field_type.substitute(db, arguments),
            ..*field
        };
        fields.iter().map(substituted).collect()
    };
    match &queries::declaration_signature(db, declaration).kind {
        SignatureKind::Struct(fields) => Members::Fields(substituted(fields)),
        SignatureKind::CUnion(members) => Members::Overlaid(substituted(members)),
        SignatureKind::Union(variants) => Members::Variants(
            variants
                .iter()
                .map(|variant| VariantSignature {
                    payload: variant.payload.map(|payload| payload.substitute(db, arguments)),
                    ..*variant
                })
                .collect(),
        ),
        SignatureKind::Enum(signature) => Members::Values(signature.clone()),
        SignatureKind::Distinct { .. } => Members::None,
        _ => Members::Error,
    }
}

/// A parameter of a declared type read as a field, `fixed.count`, R-277: its argument.
pub(super) fn parameter_field(db: Db<'_>, written: Type, name: &str) -> Option<Type> {
    let (declaration, arguments) = written.as_declared(db)?;
    let parameters = &queries::type_parameters(db, declaration).parameters;
    let index = parameters.iter().position(|parameter| name_text(db, parameter.name) == name)?;
    arguments.types(db).nth(index)
}

/// A pattern or type of a generic signature as its author wrote it, `Box($T)`.
pub(super) fn pattern_name(db: Db<'_>, pattern: Type, parameters: &[CompileTimeParameter]) -> String {
    parameters_named(db, type_name(db, pattern), parameters, "$")
}

/// A type's text, which writes the compile time parameters of `declaration` by their indices, with their names as the
/// declaration's author wrote them: `$T` in a function, `T` in a type.
pub(crate) fn declared_parameters_named(db: Db<'_>, text: String, declaration: Declaration) -> String {
    let signature = queries::declaration_signature(db, declaration);
    let mark = if signature.function().is_some() { "$" } else { "" };
    parameters_named(db, text, &signature.parameters, mark)
}

fn parameters_named(db: Db<'_>, mut text: String, parameters: &[CompileTimeParameter], mark: &str) -> String {
    // From the last, so that `$1` is not found in `$12`.
    for (index, parameter) in parameters.iter().enumerate().rev() {
        text = text.replace(&format!("${index}"), &format!("{mark}{}", name_text(db, parameter.name)));
    }
    text
}

/// The type a type operator of `language/core` gives, `type.(?_)` or `type.(_[_])`: its body's one `return` read with
/// its parameters bound to `arguments`; the message of an error in it, `None` when nothing declares the operator.
pub(super) fn type_operator(db: Db<'_>, name: &str, arguments: &[Type]) -> Option<Result<Type, String>> {
    let core = prelude(db)?;
    let declaration = *type_operators(db, core, name).first()?;
    let syntax = queries::declaration_syntax(db, declaration)?;
    let view = View::new(&syntax);
    let function = view.declaration().and_then(|node| view.slot(node, 2))?;
    let parameters: Vec<CompileTimeParameter> = view
        .slot(function, 1)
        .map(|list| view.children(list))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|parameter| {
            let is_type = view.slot(parameter, 1).is_none_or(|written| view.text(written) == "type");
            let kind = if is_type { CompileTimeKind::Type } else { CompileTimeKind::Value };
            view.slot(parameter, 0)
                .map(|name| CompileTimeParameter { name: name_intern(db, view.token_text(name)), kind })
        })
        .collect();
    // temporary(type_substitution): until P3
    let returned = view.slot(function, 5).map(|body| view.children(body)).and_then(|statements| match statements[..] {
        [only] if view.kind(only) == NodeKind::Return => view.slot(only, 0),
        _ => None,
    });
    let Some(returned) = returned.filter(|_| parameters.len() == arguments.len()) else { harness::not_supported("P3") };
    let mut reader = SignatureReader::new(db, Scope::whole(db, core), view, &[], Seen::NOTHING);
    reader.parameters = parameters;
    reader.arguments = arguments.to_vec();
    let written = reader.type_read(returned);
    Some(match reader.diagnostics.into_iter().next() {
        Some(diagnostic) => Err(diagnostic.message),
        None => Ok(written),
    })
}

/// `program_instances`' body: a walk from every function and constant of a file that is read whole, those of its bodies
/// and the literals too, over what it names, the instances with arguments and the functions of outlined files, the
/// `@shader` entries among them, which nothing else asks for; a function without arguments is its own file's, whoever
/// reaches it first. `body_of` gives the body of an instance that many calls deep, without the arms that never run,
/// R-197, `None` for one the walk goes past.
pub(crate) fn program_instances_build<BodyOf>(db: Db<'_>, body_of: BodyOf) -> Vec<(SourceFile, Instance)>
where
    BodyOf: Fn(Instance, usize) -> Option<Arc<CheckedBody>>,
{
    let mut walk = InstanceWalk::new(db, body_of);
    for &file in program_files(db) {
        if queries::is_outlined(db, file) || file_broken(db, file) {
            continue;
        }
        let declared = queries::declarations(db, file).into_iter();
        // By its syntax: a signature may hold a form of a later phase, which `body_of` alone goes past.
        let with_body = declared.filter(|&declaration| {
            let kind = super::declaration_kind(db, declaration);
            matches!(kind, Some(DeclarationKind::Function | DeclarationKind::Constant | DeclarationKind::Alias))
        });
        for declaration in with_body {
            walk.instances_add(file, Instance::of(db, declaration));
        }
    }
    walk.found
}

/// What `program_instances_build` finds from constants alone. A body that names a constant in error holds no callee
/// for it, so the entries whose SPIR-V such a constant of an outlined file takes are found from the constant.
pub(crate) fn constants_instances_build<BodyOf>(
    db: Db<'_>,
    constants: &[Declaration],
    body_of: BodyOf,
) -> Vec<(SourceFile, Instance)>
where
    BodyOf: Fn(Instance, usize) -> Option<Arc<CheckedBody>>,
{
    let mut walk = InstanceWalk::new(db, body_of);
    for &constant in constants {
        walk.instances_add(constant.file(db), Instance::of(db, constant));
    }
    walk.found
}

/// A walk over bodies. `found` are the instances it reached, each with the file that reports it, in the order they were
/// reached.
struct InstanceWalk<'db, BodyOf> {
    db: Db<'db>,
    body_of: BodyOf,
    known: BTreeSet<u32>,
    found: Vec<(SourceFile, Instance)>,
}

impl<'db, BodyOf> InstanceWalk<'db, BodyOf>
where
    BodyOf: Fn(Instance, usize) -> Option<Arc<CheckedBody>>,
{
    fn new(db: Db<'db>, body_of: BodyOf) -> Self {
        Self { db, body_of, known: BTreeSet::new(), found: Vec::new() }
    }

    /// Adds what the body of `start`, which stands in `file`, reaches.
    fn instances_add(&mut self, file: SourceFile, start: Instance) {
        let db = self.db;
        let mut waiting: Vec<(Arc<CheckedBody>, usize)> = Vec::new();
        waiting.extend((self.body_of)(start, 0).map(|body| (body, 0)));
        while let Some((body, depth)) = waiting.pop() {
            for &callee in body.callees.iter().chain(&body.shader_entries) {
                let declared_in = callee.declaration(db).file(db);
                let generic = !callee.arguments(db).is_empty();
                if !(generic || queries::is_outlined(db, declared_in)) || !self.known.insert(instance_index(callee)) {
                    continue;
                }
                self.found.push((if generic { file } else { declared_in }, callee));
                waiting.extend((self.body_of)(callee, depth + 1).map(|body| (body, depth + 1)));
            }
        }
    }
}

/// Whether a constant stands within a function with a compile time parameter of that name, or is attached to a type
/// constructor with one, `const Mapped.Item := B;`, R-223.
pub(super) fn is_parameter_around(db: Db<'_>, constant: Declaration, name: &str) -> bool {
    let scope = Scope::of(db, constant);
    if scope.is_function_parameter(db, name) {
        return true;
    }
    let Some((owner, _)) = declaration_name(db, constant).split_once('.') else { return false };
    let owner = name_declared(db, scope, owner).declaration();
    let constructor = owner.filter(|&owner| declaration_kind(db, owner) == Some(DeclarationKind::Type));
    constructor.is_some_and(|constructor| {
        let parameters = &queries::type_parameters(db, constructor).parameters;
        parameters.iter().any(|parameter| name_text(db, parameter.name) == name)
    })
}

/// The name an attached function or free operator is found by, with its owner's spelling, `""` for a free operator.
pub(super) fn attached_name(view: &View<'_>, name: NodeIndex) -> Option<(String, String)> {
    let owner = |view: &View<'_>| {
        let owner = view.slot(name, 0).filter(|&owner| view.kind(owner) == NodeKind::Identifier);
        owner.map(|owner| view.token_text(owner).to_owned())
    };
    match view.kind(name) {
        NodeKind::OperatorName => Some((String::new(), operator_name_key(view.text(name)))),
        NodeKind::MemberOperator => {
            let operator = view.slot(name, 1).map_or("", |operator| view.text(operator));
            Some((owner(view)?, operator_name_key(operator)))
        }
        NodeKind::Member => {
            let member = view.tree.tokens.text(view.tree.last_token(name), view.source);
            Some((owner(view)?, String::from_utf8_lossy(member).into_owned()))
        }
        _ => None,
    }
}
