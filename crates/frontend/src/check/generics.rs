//! Generic declarations, R-051: the compile time parameters of a struct, union or function and what they `requires`,
//! the members and signatures of an instance, the type operators of `language/core`, R-034, R-277, and the instances a
//! program reaches. A type argument is a type and a value argument a `u64`; the other values and a `$T` in a value's
//! place are P5's.

use super::clauses::{Asks, Requirement, TypeRule, requirements_read};
use super::enums::EnumSignature;
use super::function_values::has_adapter_argument;
use super::names::{
    Found, Named, PathName, Scope, name_declared, names_type_of_types, path_names, path_texts, path_walk,
};
use super::operators::{operator_name_key, type_operators};
use super::scopes::local_shadow_error;
use super::signatures::SignatureReader;
use super::{
    Db, FieldSignature, FunctionSignature, Implementation, Owner, Signature, SignatureKind, Type, TypeKey, TypeList,
    VariantSignature, View, declaration_kind, is_constant, prelude, type_name,
};
use crate::database::{
    self as queries, Declaration, DeclarationKind, Instance, declaration_name, name_intern, name_text,
};
use crate::diagnostic::{Code, Diagnostic};
use crate::lang::Scalar;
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
    let scope = Scope::of(db, declaration);
    for parameter in view.slot(value, 0).map(|list| view.children(list)).unwrap_or_default() {
        let (Some(name), Some(kind)) = (view.slot(parameter, 0), view.slot(parameter, 1)) else {
            harness::not_supported("P5")
        };
        let mut written = kind;
        while view.kind(written) == NodeKind::Paren {
            written = view.slot(written, 0).unwrap_or_else(|| harness::not_supported("P5"));
        }
        let kind = if names_type_of_types(db, scope, &view, written) {
            CompileTimeKind::Type
        } else if path_names(&view, written).is_some_and(|names| is_count_type(db, scope, &names)) {
            CompileTimeKind::Value
        } else {
            harness::not_supported("P5")
        };
        if view.slot(parameter, 2).is_some() {
            harness::not_supported("P5");
        }
        let (text, span) = (view.token_text(name), view.token_span(name));
        if found.parameters.iter().any(|parameter| name_text(db, parameter.name) == text) {
            let message = format!("this type already has a parameter `{text}`");
            found.diagnostics.push(Diagnostic::error(Code::NameTaken, message).with_primary(span, "named twice"));
        } else {
            found.diagnostics.extend(local_shadow_error(db, scope, text, span));
        }
        found.parameters.push(CompileTimeParameter { name: name_intern(db, text), kind });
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

/// Whether a path names `u64`, the type of a type constructor's count, by whatever name.
fn is_count_type(db: Db<'_>, scope: Scope, names: &[PathName<'_>]) -> bool {
    let walk = path_walk(db, scope, &path_texts(names));
    walk.steps.len() == names.len() && walk.found == Found::Scalar(Scalar::U64)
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

/// `inherited_signature`'s body: the distinct type stands where a whole parameter or result was its base or a pointer to
/// it, R-033, but for a result that `Integer` writes as `u64` for each of its members. The payload of an option or a
/// `Result` that is returned is another type to the backend, and waits for P2.
pub(crate) fn inherited_signature_build(db: Db<'_>, distinct: Declaration, function: Declaration) -> Signature {
    let mut signature = queries::declaration_signature(db, function).as_ref().clone();
    let own = Type::named(db, distinct);
    let (Some(base), SignatureKind::Attached(attached)) = (own.distinct_base(db), &mut signature.kind) else {
        return signature;
    };
    let whole = |written: Type| match written.pointee(db) {
        _ if written == base => own,
        Some((pointee, mutable)) if pointee == base => own.pointer_to(db, mutable),
        _ => written,
    };
    let name = name_text(db, attached.name).to_owned();
    attached.owner = Owner::Declared(distinct);
    let function = &mut attached.function;
    function.parameters.iter_mut().for_each(|parameter| *parameter = whole(*parameter));
    let wraps = |wrapper: Declaration| {
        ["option", "result"].into_iter().any(|item| queries::language_item(db, item) == Some(wrapper))
    };
    if let Some((wrapper, parts)) = function.result.as_declared(db)
        && wraps(wrapper)
        && let payload = parts.to_vec(db)[0]
        && whole(payload) != payload
    {
        harness::not_supported("P2");
    }
    if !is_result_of_integer(db, &name, function.result) {
        function.result = whole(function.result);
    }
    signature
}

/// Whether the shape `Integer` requires an attached function `name` whose result it writes as the type `result`.
fn is_result_of_integer(db: Db<'_>, name: &str, result: Type) -> bool {
    let required = prelude(db).and_then(|core| Named::find(db, core, &format!("Integer.{name}"), false));
    required.is_some_and(|required| {
        let signature = queries::declaration_signature(db, required.first());
        signature.function().is_some_and(|required| required.result == result)
    })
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
            Some(FieldSignature { name: parameter.name, field_type, has_default: false, of_context: None, mark: None })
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
                of_context: None,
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
            let is_type = view.slot(parameter, 1).is_none_or(|written| view.names_type_of_types(written));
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
