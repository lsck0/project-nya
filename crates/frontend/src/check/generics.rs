//! Generic declarations, R-051: the compile time parameters of a struct, union or function and what they `requires`,
//! the members and signatures of an instance, the type operators of `std/core`, R-034, R-277, and the instances a
//! program reaches. A type argument is a type and a value argument a `u64`; the other values and a `$T` in a value's
//! place are P5's.

use std::collections::BTreeSet;
use std::sync::Arc;

use super::clauses::{Asks, Requirement, TypeRule, requirements_read};
use super::names::{Scope, name_declared};
use super::operators::{operator_name_key, type_operators};
use super::signatures::SignatureReader;
use super::{
    CheckedBody, Db, FieldSignature, FunctionSignature, SignatureKind, Type, TypeKey, VariantSignature, View,
    declaration_kind, file_broken, prelude, program_files, type_name,
};
use crate::database::{
    self as queries, Declaration, DeclarationKind, Instance, SourceFile, declaration_name, instance_index, name_intern,
    name_text,
};
use crate::diagnostic::Diagnostic;
use crate::query::Seen;
use crate::syntax::{NodeIndex, NodeKind};
use harness::intern::NameId;

/// A compile time parameter: `T: type` or `count: u64` of a type, `$T` or `$count` of a function.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CompileTimeParameter {
    pub name: NameId,
    pub is_value: bool,
}
const _: () = assert!(size_of::<CompileTimeParameter>() == 8);

/// A struct's or union's compile time parameters and what they require, with the errors in its clause.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct TypeParameters {
    pub parameters: Vec<CompileTimeParameter>,
    pub requirements: Vec<Requirement>,
    pub diagnostics: Vec<Diagnostic>,
    /// Its declaration does not parse, which has its own error, so how many it takes is not known.
    pub is_unparsed: bool,
}

/// The type operators of `std/core` over up to this many sizes, R-277.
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
        let is_value = match view.text(kind) {
            "type" => false,
            "u64" => true,
            _ => harness::not_supported("P5"),
        };
        if view.slot(parameter, 2).is_some() {
            harness::not_supported("P5");
        }
        found.parameters.push(CompileTimeParameter { name: name_intern(db, view.token_text(name)), is_value });
    }
    if let Some(requires) = view.slot(value, 3) {
        // A clause on `Self` includes another shape, R-223.
        let self_parameter = CompileTimeParameter { name: name_intern(db, "Self"), is_value: false };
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
    signature.function().map(|function| function_substitute(db, function, instance.arguments(db)))
}

/// What a type holds: a declared one its fields or variants, its parameters replaced by its arguments, and a tuple its
/// parts, each named by its position, R-213.
pub(crate) enum Members {
    Fields(Vec<FieldSignature>),
    Variants(Vec<VariantSignature>),
    /// A declaration in error.
    Error,
    /// A type without members: a scalar, a pointer, a storage.
    None,
}

pub(crate) fn members_of(db: Db<'_>, written: Type) -> Members {
    if let Some(variants) = written.union_variants(db) {
        return Members::Variants(variants);
    }
    if let TypeKey::Tuple(parts) = *written.key(db) {
        let part = |(index, field_type): (usize, Type)| FieldSignature {
            name: name_intern(db, &index.to_string()),
            field_type,
            has_default: false,
            mark: None,
        };
        return Members::Fields(parts.types(db).enumerate().map(part).collect());
    }
    let Some((declaration, arguments)) = written.as_declared(db) else {
        return if written.is_error() { Members::Error } else { Members::None };
    };
    let arguments = &arguments.to_vec(db);
    match &queries::declaration_signature(db, declaration).kind {
        SignatureKind::Struct(fields) => Members::Fields(
            fields
                .iter()
                .map(|field| FieldSignature { field_type: field.field_type.substitute(db, arguments), ..*field })
                .collect(),
        ),
        SignatureKind::Union(variants) => Members::Variants(
            variants
                .iter()
                .map(|variant| VariantSignature {
                    payload: variant.payload.map(|payload| payload.substitute(db, arguments)),
                    ..*variant
                })
                .collect(),
        ),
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

/// The type a type operator of `std/core` gives, `type.(?_)` or `type.(_[_])`: its body's one `return` read with its
/// parameters bound to `arguments`; the message of an error in it, `None` when nothing declares the operator.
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
            let is_value = view.slot(parameter, 1).is_some_and(|kind| view.text(kind) != "type");
            view.slot(parameter, 0)
                .map(|name| CompileTimeParameter { name: name_intern(db, view.token_text(name)), is_value })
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
/// too, over what it names, the instances with arguments and the functions of outlined files, which nothing else asks
/// for; a function without arguments is its own file's, whoever reaches it first. `body_of` gives the body of an
/// instance that many calls deep, without the arms that never run, R-197, `None` for one the walk goes past.
pub(crate) fn program_instances_build(
    db: Db<'_>,
    body_of: impl Fn(Instance, usize) -> Option<Arc<CheckedBody>>,
) -> Vec<(SourceFile, Instance)> {
    let mut known: BTreeSet<u32> = BTreeSet::new();
    let mut found = Vec::new();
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
        let mut waiting: Vec<(Arc<CheckedBody>, usize)> = Vec::new();
        for declaration in with_body {
            waiting.extend(body_of(Instance::of(db, declaration), 0).map(|body| (body, 0)));
            while let Some((body, depth)) = waiting.pop() {
                for &callee in &body.callees {
                    let declared_in = callee.declaration(db).file(db);
                    let generic = !callee.arguments(db).is_empty();
                    if !(generic || queries::is_outlined(db, declared_in)) || !known.insert(instance_index(callee)) {
                        continue;
                    }
                    found.push((if generic { file } else { declared_in }, callee));
                    waiting.extend(body_of(callee, depth + 1).map(|body| (body, depth + 1)));
                }
            }
        }
    }
    found
}

/// Whether a constant stands within a function with a compile time parameter of that name, or is attached to a type
/// constructor with one, `const Mapped.Item := B;`, R-223.
pub(super) fn is_parameter_around(db: Db<'_>, constant: Declaration, name: &str) -> bool {
    let is_named =
        |parameters: &[CompileTimeParameter]| parameters.iter().any(|parameter| name_text(db, parameter.name) == name);
    // A constant takes none, and asking an untyped one's signature would ask for the value that holds the name.
    let mut functions = std::iter::successors(constant.owner(db), |inner| inner.owner(db))
        .filter(|&outer| declaration_kind(db, outer) == Some(DeclarationKind::Function));
    if functions.any(|outer| is_named(&queries::declaration_signature(db, outer).parameters)) {
        return true;
    }
    let Some((owner, _)) = declaration_name(db, constant).split_once('.') else { return false };
    let owner = name_declared(db, Scope::of(db, constant), owner).declaration();
    let constructor = owner.filter(|&owner| declaration_kind(db, owner) == Some(DeclarationKind::Type));
    constructor.is_some_and(|constructor| is_named(&queries::type_parameters(db, constructor).parameters))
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
