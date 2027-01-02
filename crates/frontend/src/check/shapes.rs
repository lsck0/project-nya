//! Shapes, R-223: whether a type has what a struct that stands as a requirement, `T: Weighted`, asks of its members.
//!
//! `Membership::missing_part` looks for the first part a type lacks, in the shape and in each one it includes by a
//! clause on itself, `requires Self: Named`:
//! 1. `field_missing`: its fields, each of the same name and type.
//! 2. `constant_missing`: the constants and types attached to it without a value.
//! 3. `function_missing`: the functions and operators attached to it without a body, `Self` read as the type.

use std::sync::Arc;

use harness::intern::NameId;

use super::candidates::{AttachedKey, attached_in};
use super::characters::character_value;
use super::clauses::{Asks, Missed, Requirement, SELF_PARAMETER, TypeRule, entry_failure, entry_help, member_missing};
use super::generics::{Members, function_substitute, members_of};
use super::names::{Found, attachment_unseen, type_constant_seen, type_member_find};
use super::operators::{operators_in, shape_constants, shape_functions_build, shape_unvalued_outlined};
use super::{
    Db, FunctionSignature, Implementation, Owner, Signature, SignatureKind, Type, TypeKey, View, declaration_table,
    prelude, type_name,
};
use crate::database::{self as queries, Declaration, SourceFile, declaration_name, name_intern, name_text};
use crate::lang;

/// A part that a type lacks and the shape that asks for it.
struct MissingPart {
    shape: Declaration,
    /// A field's, function's or constant's name, an operator in parentheses, `(_+_)`.
    name: String,
}

/// The question whether types meet what a clause asks of them.
pub(super) struct Membership<'database> {
    db: Db<'database>,
    /// The file of the call or the type that asks and the clause's own: an attachment that is not `pub` counts where
    /// one of them is its own file, R-222.
    files: [SourceFile; 2],
    /// The types and shapes being asked about, outermost first. A shape a program states is met by what a type has,
    /// never by the assumption that it is met, R-237.
    open: Vec<(Type, Declaration)>,
}

impl<'database> Membership<'database> {
    pub(super) fn new(db: Db<'database>, files: [SourceFile; 2]) -> Self {
        Self { db, files, open: Vec::new() }
    }

    /// The first of the requirements the arguments do not meet.
    pub(super) fn requirement_missed(&mut self, requirements: &[Requirement], arguments: &[Type]) -> Option<Missed> {
        requirements.iter().find_map(|requirement| {
            let text = name_text(self.db, requirement.text);
            match requirement.asks {
                Asks::OfType { subject, rule } => {
                    if let Some(message) = member_missing(self.db, self.files, subject, arguments) {
                        return Some(Missed { message, help: None });
                    }
                    let reason = self.rule_missed(rule, subject.substitute(self.db, arguments))?;
                    Some(Missed { message: format!("requires `{text}`{reason}"), help: None })
                }
                Asks::Evaluated(entry) => {
                    let reason = entry_failure(self.db, entry, arguments)?;
                    let message = format!("requires `{text}`{reason}");
                    Some(Missed { message, help: entry_help(self.db, entry) })
                }
            }
        })
    }

    /// Whether a type meets the shapes that a membership test in the clause of `file` asks for, R-084. One instance
    /// answers for every file that names it, so a type that meets them for some of those alone, by an attachment that
    /// is not `pub`, R-222, has no answer yet.
    pub(super) fn is_met(db: Db<'database>, file: SourceFile, member: Type, shapes: &[TypeRule]) -> bool {
        let is_met_seen_by = |asking: SourceFile| {
            let mut membership = Self::new(db, [asking, file]);
            shapes.iter().all(|&shape| membership.rule_missed(shape, member).is_none())
        };
        if is_met_seen_by(file) {
            return true;
        }
        let shape_files = shapes.iter().filter_map(|shape| match shape {
            TypeRule::Shape(shape) => Some(shape.file(db)),
            _ => None,
        });
        let parts = member.all_parts(db);
        let member_files = parts.iter().filter_map(|part| part.as_declared(db).map(|(declared, _)| declared.file(db)));
        if shape_files.chain(member_files).any(is_met_seen_by) {
            harness::not_supported("P5");
        }
        false
    }

    /// Why a type does not meet a rule over one parameter, to stand after the rule's text; `None` for one that does,
    /// and for an argument in error, whose error stands where it was made.
    fn rule_missed(&mut self, rule: TypeRule, argument: Type) -> Option<String> {
        if argument.is_error() {
            return None;
        }
        // The instance alone knows what a bare `T` or `T.Item` is, while `*T` is a pointer whatever `T` is.
        let is_open = matches!(argument.key(self.db), TypeKey::Parameter(_) | TypeKey::Member { .. });
        let is_met = match rule {
            TypeRule::Pointer => is_open || argument.is_pointer(self.db),
            TypeRule::Union => {
                is_open || matches!(members_of(self.db, argument), Members::Variants(_) | Members::Error)
            }
            TypeRule::Not(scalar) => argument != Type::scalar(scalar),
            TypeRule::Shape(shape) => {
                let missing = self.missing_part(argument, shape)?;
                let shape_name = declaration_name(self.db, missing.shape);
                let argument_name = type_name(self.db, argument);
                return Some(format!("; `{argument_name}` does not meet `{shape_name}`: missing `{}`", missing.name));
            }
        };
        (!is_met).then(|| format!(", which `{}` does not meet", type_name(self.db, argument)))
    }

    /// The first part that `member` lacks of `shape` and those it includes; `None` for a type that meets it.
    fn missing_part(&mut self, member: Type, shape: Declaration) -> Option<MissingPart> {
        if member.is_generic(self.db) {
            harness::not_supported("P5");
        }
        if self.open.contains(&(member, shape)) {
            return Some(MissingPart { shape, name: "itself".to_owned() });
        }
        self.open.push((member, shape));
        let missing = shapes_included(self.db, shape).into_iter().find_map(|shape| {
            let name = self.own_part_missing(member, shape)?;
            Some(MissingPart { shape, name })
        });
        self.open.pop();
        missing
    }

    /// The name of the first part that `shape` asks for by itself and `member` lacks.
    fn own_part_missing(&mut self, member: Type, shape: Declaration) -> Option<String> {
        let signature = queries::declaration_signature(self.db, shape);
        if signature.kind == SignatureKind::Error {
            return None;
        }
        // A shape over parameters of its own, `Sized(bytes)`.
        if !signature.parameters.is_empty() {
            harness::not_supported("P6");
        }
        if let Some(missing) = self.field_missing(member, shape) {
            return Some(missing);
        }
        if let Some(missing) = self.constant_missing(member, shape) {
            // The constants that a distinct type has of its base, R-033, are not read before P2.
            if member.distinct_base(self.db).is_some_and(|base| self.constant_missing(base, shape).is_none()) {
                harness::not_supported("P2");
            }
            return Some(missing);
        }
        self.function_missing(member, shape)
    }

    fn field_missing(&self, member: Type, shape: Declaration) -> Option<String> {
        let Members::Fields(required) = members_of(self.db, Type::named(self.db, shape)) else { return None };
        let held = match members_of(self.db, member) {
            Members::Fields(held) => held,
            Members::Error => return None,
            Members::Variants(_) | Members::Overlaid(_) | Members::Values(_) | Members::None => Vec::new(),
        };
        let missing = required.iter().find(|required| {
            !held.iter().any(|field| field.name == required.name && field.field_type == required.field_type)
        })?;
        Some(name_text(self.db, missing.name).to_owned())
    }

    fn constant_missing(&self, member: Type, shape: Declaration) -> Option<String> {
        for (constant, name) in shape_constants(self.db, shape) {
            let signature = queries::declaration_signature(self.db, constant);
            let is_met = match signature.kind {
                SignatureKind::RequiredConstant(required) => {
                    self.has_constant(member, &name, required.substitute(self.db, &[member]))
                }
                SignatureKind::RequiredType => self.has_type(member, &name),
                _ => continue,
            };
            if !is_met {
                return Some(name);
            }
        }
        None
    }

    /// The constant or type attached to `member` as `name`, private when neither file sees it.
    fn constant_find(&self, member: Type, name: &str) -> Found {
        let [asking, clause_file] = self.files;
        match type_constant_seen(self.db, asking, member, name) {
            Found::Private(_) => type_constant_seen(self.db, clause_file, member, name),
            found => found,
        }
    }

    /// Whether a type is attached to `member` as `name`.
    fn has_type(&self, member: Type, name: &str) -> bool {
        let is_unseen = attachment_unseen(self.db, &self.files, member, name).is_some();
        !is_unseen && type_member_find(self.db, member, name).is_some()
    }

    /// Whether a constant `name` of type `wanted` is attached to `member`; a number or a character without a type is
    /// one of each type that holds it, R-261, R-100.
    fn has_constant(&self, member: Type, name: &str, wanted: Type) -> bool {
        let Some(constant) = self.constant_find(member, name).declaration() else { return false };
        match &queries::declaration_signature(self.db, constant).kind {
            SignatureKind::Error => true,
            SignatureKind::Integer { value, declared: None } => wanted
                .as_scalar()
                .is_some_and(|scalar| scalar.is_float() || lang::integer_literal(scalar, *value).is_ok()),
            SignatureKind::Float { declared: None, .. } => wanted.is_float(),
            SignatureKind::Integer { declared, .. } | SignatureKind::Float { declared, .. } => {
                *declared == Some(wanted)
            }
            SignatureKind::Character(character) => character_value(self.db, *character, wanted).is_ok(),
            SignatureKind::Boolean(_) => wanted == Type::scalar(lang::Scalar::B8),
            SignatureKind::Text { declared, .. } => {
                let string = || queries::language_item(self.db, "string").map(|string| Type::named(self.db, string));
                declared.or_else(string) == Some(wanted)
            }
            SignatureKind::Constant(own) => *own == wanted,
            _ => false,
        }
    }

    fn function_missing(&mut self, member: Type, shape: Declaration) -> Option<String> {
        for (function, name) in queries::shape_functions(self.db, shape).iter() {
            let signature = queries::declaration_signature(self.db, *function);
            // One with an error of its own asks for nothing, R-380.
            let Some(required) = signature.function().filter(|_| !signature.is_mistaken()) else { continue };
            if required.implementation != Implementation::Requirement {
                continue;
            }
            // A requirement with a `$U` of its own, `(_ << _)` over `$U: Unsigned`, which the overloads meet together.
            if signature.parameters.len() > 1 {
                harness::not_supported("P5");
            }
            let wanted = function_substitute(self.db, required, &[member]);
            if !self.has_function(member, shape, name, &wanted) {
                return Some(part_name(name));
            }
        }
        None
    }

    /// Whether `member` has an operator or function called `name` that serves as `wanted`, attached where `shape`
    /// counts it. A mistaken one counts, since its own error is the report, R-380.
    fn has_function(&mut self, member: Type, shape: Declaration, name: &str, wanted: &FunctionSignature) -> bool {
        if let Some(symbol) = operator_symbol(name) {
            return self.has_operator(member, shape, symbol, wanted)
                || self.has_inherited_operator(member, shape, symbol, wanted);
        }
        let files = self.member_files(member, shape);
        let own = Owner::of(self.db, member).map(|owner| attached_in(self.db, &files, AttachedKey { owner, name }));
        let own = own.unwrap_or_default();
        if own.is_empty() {
            return self.is_inherited(member, shape, name, wanted) || self.is_induced(shape, wanted);
        }
        own.into_iter().any(|attached| {
            let signature = queries::declaration_signature(self.db, attached.declaration);
            signature.is_mistaken()
                || self.is_seen(attached.declaration, attached.public)
                    && self.serves_as(attached.declaration, &signature, wanted)
        })
    }

    /// Whether a distinct type has of its base a function that serves as `wanted`, R-033.
    fn is_inherited(&mut self, member: Type, shape: Declaration, name: &str, wanted: &FunctionSignature) -> bool {
        let (Some(base), Some(distinct)) = (member.distinct_base(self.db), member.as_named(self.db)) else {
            return false;
        };
        let Some(owner) = Owner::of(self.db, base) else { return false };
        let inherited = attached_in(self.db, &self.member_files(base, shape), AttachedKey { owner, name });
        inherited.into_iter().any(|attached| {
            let signature = queries::inherited_signature(self.db, distinct, attached.declaration);
            self.is_seen(attached.declaration, attached.public)
                && self.serves_as(attached.declaration, &signature, wanted)
        })
    }

    /// Whether an `induced` function of the shape gives a function it requires. One without a `requires` is induced over
    /// the parts of a type, which no phase before P6 reads, so it gives nothing yet.
    fn is_induced(&mut self, shape: Declaration, wanted: &FunctionSignature) -> bool {
        let induced = attached_in(
            self.db,
            &[shape.file(self.db)],
            AttachedKey { owner: Owner::Declared(shape), name: "induced" },
        );
        induced.into_iter().any(|attached| {
            let signature = queries::declaration_signature(self.db, attached.declaration);
            !signature.requirements.is_empty()
                && (signature.is_mistaken() || self.serves_as(attached.declaration, &signature, wanted))
        })
    }

    fn has_operator(&self, member: Type, shape: Declaration, symbol: &str, wanted: &FunctionSignature) -> bool {
        let files = self.member_files(member, shape);
        let serves = |left: Type, right: Type| {
            let declared = operators_in(self.db, &files, symbol, left, right);
            declared.is_uncertain
                || declared.operators.iter().any(|&(operator, result)| {
                    self.is_seen(operator, is_public(self.db, operator)) && self.gives(result, wanted.result)
                })
        };
        match *wanted.parameters {
            // A prefix operator is found by its operand given as both.
            [operand] => operand.readings(self.db).any(|operand| serves(operand, operand)),
            [left, right] => {
                left.readings(self.db).any(|left| right.readings(self.db).any(|right| serves(left, right)))
            }
            _ => false,
        }
    }

    /// Whether a distinct type has the operator of its base, R-033, where each operand is of the type itself.
    fn has_inherited_operator(
        &self,
        member: Type,
        shape: Declaration,
        symbol: &str,
        wanted: &FunctionSignature,
    ) -> bool {
        let Some(base) = member.distinct_base(self.db) else { return false };
        let own = operators_in(self.db, &self.member_files(member, shape), symbol, member, member);
        let of_base = FunctionSignature {
            names: wanted.names.clone(),
            parameters: vec![base; wanted.parameters.len()],
            result: if wanted.result == member { base } else { wanted.result },
            implementation: wanted.implementation.clone(),
        };
        own.operators.is_empty()
            && wanted.parameters.iter().all(|&parameter| parameter == member)
            && self.has_operator(base, shape, symbol, &of_base)
    }

    /// Whether one of the files that ask sees an attachment.
    fn is_seen(&self, attached: Declaration, is_public: bool) -> bool {
        is_public || self.files.contains(&attached.file(self.db))
    }

    /// The files whose attachments make `member` meet `shape`, R-222: the one that declares the type, `language/core`
    /// for a built-in one, and the shape's.
    fn member_files(&self, member: Type, shape: Declaration) -> Vec<SourceFile> {
        let declaring = match member.as_declared(self.db) {
            Some((declared, _)) => Some(declared.file(self.db)),
            None => prelude(self.db),
        };
        let mut files = vec![shape.file(self.db)];
        files.extend(declaring.filter(|&file| file != shape.file(self.db)));
        files
    }

    /// Whether the function takes all that `wanted` may be given and gives what it does, contravariant in its
    /// parameters, R-223; a type constructor's serves each of its types, `Range.walk` a `Range(u64)`.
    fn serves_as(&mut self, declaration: Declaration, signature: &Signature, wanted: &FunctionSignature) -> bool {
        let Some(function) = signature.function() else { return false };
        // A shape's own requirement gives nothing.
        if function.implementation == Implementation::Requirement
            || function.parameters.len() != wanted.parameters.len()
        {
            return false;
        }
        // One that takes a function marked `$` meets the shape in compile time code alone, R-373.
        if signature.takes_known_functions() {
            harness::not_supported("P5");
        }
        let mut bound: Vec<Option<Type>> = vec![None; signature.parameters.len()];
        for (&parameter, &given) in function.parameters.iter().zip(&wanted.parameters) {
            let Some(taken) = self.parameter_bind(parameter, given, &bound) else { return false };
            bound = taken;
        }
        let mut with_result = bound.clone();
        if function.result.bind(self.db, wanted.result, &mut with_result) {
            bound = with_result;
        }
        let Some(arguments) = bound.into_iter().collect::<Option<Vec<Type>>>() else { return false };
        if !self.gives(function.result.substitute(self.db, &arguments), wanted.result) {
            return false;
        }
        let around = self.files;
        self.files[1] = declaration.file(self.db);
        let missed = self.requirement_missed(&signature.requirements, &arguments);
        self.files = around;
        missed.is_none()
    }

    /// What the compile time parameters are bound to once `parameter` takes a `given`, itself or as R-283 reads it;
    /// `None` when it takes neither.
    fn parameter_bind(&self, parameter: Type, given: Type, bound: &[Option<Type>]) -> Option<Vec<Option<Type>>> {
        given.readings(self.db).find_map(|reading| {
            let mut tried = bound.to_vec();
            parameter.bind(self.db, reading, &mut tried).then_some(tried)
        })
    }

    /// Whether a result stands where the requirement's does: the same type, or a `*mut T` for a `*T`, R-223.
    fn gives(&self, result: Type, wanted: Type) -> bool {
        result == wanted || result.narrows_to(self.db, wanted)
    }
}

/// `shape_requirement`'s body: the first function or constant without a value that makes a struct a shape. Only one
/// without a value has its signature read, since a value may hold a literal of the struct, which asks for this.
pub(crate) fn shape_requirement_build(db: Db<'_>, shape: Declaration) -> Option<Declaration> {
    // A struct of a function's body, which attaches nothing yet.
    if shape.owner(db).is_some() {
        return None;
    }
    // The outline of a file of `std/` says which have none, so the others stay unread.
    let without_value = shape_unvalued_outlined(db, shape).unwrap_or_else(|| {
        let attached = shape_constants(db, shape).into_iter().chain(shape_functions_build(db, shape));
        attached.map(|(declaration, _)| declaration).filter(|&attached| is_without_value(db, attached)).collect()
    });
    without_value.into_iter().find(|&attached| {
        let signature = queries::declaration_signature(db, attached);
        match &signature.kind {
            SignatureKind::RequiredConstant(_) | SignatureKind::RequiredType => true,
            _ => signature.function().is_some_and(|function| function.implementation == Implementation::Requirement),
        }
    })
}

/// Whether a declaration without a name of its own, an operator, is `pub`.
fn is_public(db: Db<'_>, operator: Declaration) -> bool {
    let names = declaration_table(db, operator);
    names.entry(declaration_name(db, operator), operator).is_some_and(|entry| entry.public)
}

fn is_without_value(db: Db<'_>, declaration: Declaration) -> bool {
    let Some(syntax) = queries::signature_syntax(db, declaration) else { return false };
    let view = View::new(&syntax);
    view.declaration().is_some_and(|node| view.slot(node, 2).is_none())
}

/// A shape and those it includes, by its own clause or that of one it includes, each once, the shape first.
fn shapes_included(db: Db<'_>, shape: Declaration) -> Vec<Declaration> {
    let mut included = vec![shape];
    let mut next = 0;
    while let Some(&shape) = included.get(next) {
        for requirement in &queries::type_parameters(db, shape).requirements {
            // Any other clause on `Self`, `meta.size_of(Self) == bytes`, is evaluated.
            let Asks::OfType { subject, rule: TypeRule::Shape(further) } = requirement.asks else {
                harness::not_supported("P5")
            };
            // A clause on a type attached to `Self`, `Self.Item: Float`.
            if subject != Type::parameter(db, SELF_PARAMETER) {
                harness::not_supported("P5");
            }
            if !included.contains(&further) {
                included.push(further);
            }
        }
        next += 1;
    }
    included
}

/// The type that a shape states for the constant `name` of a type that meets it, in terms of `Self`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct StatedConstant {
    pub name: NameId,
    pub stated: Type,
}
const _: () = assert!(size_of::<StatedConstant>() == 8);

/// `shape_constant_types`' body: the constants of the shape and of those it includes, sorted by name, R-223. The type
/// that the shape itself states goes before that of one it includes.
pub(crate) fn shape_constant_types_build(db: Db<'_>, shape: Declaration) -> Arc<[StatedConstant]> {
    let constants = shapes_included(db, shape).into_iter().flat_map(|shape| shape_constants(db, shape));
    let stated_of = |(constant, name): (Declaration, String)| {
        let SignatureKind::RequiredConstant(stated) = queries::declaration_signature(db, constant).kind else {
            return None;
        };
        Some(StatedConstant { name: name_intern(db, &name), stated })
    };
    let mut stated: Vec<StatedConstant> = constants.filter_map(stated_of).collect();
    stated.sort_by_key(|constant| name_text(db, constant.name));
    stated.dedup_by_key(|constant| constant.name);
    stated.into()
}

/// A function's name as an error names it, `weight` or `(_+_)`.
fn part_name(name: &str) -> String {
    let is_word = name.chars().all(|character| character.is_alphanumeric() || character == '_');
    if is_word { name.to_owned() } else { format!("({name})") }
}

/// The symbol `Operators` finds an attached operator by: `+` for `_+_`, and `-_`, whole, for a prefix one. `None` for a
/// function and for an index operator, which `Attachments` finds.
fn operator_symbol(name: &str) -> Option<&str> {
    let is_symbol = |text: &str| !text.is_empty() && !text.contains(['_', '[', '.']);
    if let Some(symbol) = name.strip_prefix('_').and_then(|rest| rest.strip_suffix('_')) {
        return is_symbol(symbol).then_some(symbol);
    }
    let prefix = name.strip_suffix('_')?;
    (is_symbol(prefix) && !prefix.contains(char::is_alphanumeric)).then_some(name)
}
