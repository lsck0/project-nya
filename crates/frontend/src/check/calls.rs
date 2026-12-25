//! Functions and calls: what a callee names, the choice of an overload, R-186, and the call itself. The item "functions
//! and calls" of P1a is this file's.

use std::sync::Arc;

use harness::intern::NameId;

use super::clauses::{Missed, open_requirement_missed, requirement_missed};
use super::generics::{CompileTimeKind, Members, function_substitute, is_parameter_around, members_of, pattern_name};
use super::names::{Found, name_find, path_names, path_texts, path_walk, type_member};
use super::operators::attached_find;
use super::places::is_malformed_number;
use super::signatures::{constant_named_type, is_type_declaration, names_function_type};
use super::union_conversions::wrap_plans_find;
use super::values::is_cyclic;
use super::{
    BodyChecker, Db, Expression, FunctionSignature, Implementation, Owner, Signature, SignatureKind, Type, TypeKey,
    declaration_kind, declaration_name_span, declaration_span, name_lost, prelude, prelude_broken,
};
use crate::database::{self as queries, Declaration, DeclarationKind, Instance, declaration_name, instance_index};
use crate::diagnostic::{Code, Diagnostic, Label, Span};
use crate::lang::Scalar;
use crate::precedence::FoldRef;
use crate::query::Target;
use crate::syntax::{NodeIndex, NodeKind};

/// What a callee names: functions to choose among, a function no declaration tells of, or, once reported, what is none.
pub(super) enum Callees {
    Functions(Vec<Declaration>),
    /// `object.name`, a call of what is attached to the object's type, R-185.
    Method(Receiver),
    /// A checked value of a function type, R-263.
    Value(u32),
    /// A `$step: fn(...)` parameter, by the function it has as its argument, R-053.
    Known(Instance),
    Unknown,
    NoFunction,
}

/// The `index`th parameter of another declaration's function, its name and its type.
fn parameter_span(db: Db<'_>, declaration: Declaration, index: usize) -> Option<Span> {
    declaration_span(db, declaration, |view, node| {
        let function =
            [1, 2].into_iter().find_map(|slot| view.slot(node, slot).filter(|&at| view.kind(at) == NodeKind::Function));
        let parameters = view.slot(function?, 1)?;
        view.children(parameters).get(index).map(|&parameter| view.span(parameter))
    })
}

/// The first argument of an attached function, written before its name or its `[`.
#[derive(Clone, Copy)]
pub(super) struct Receiver {
    pub(super) place: u32,
    pub(super) node: NodeIndex,
    /// The expressions that reaching the place added.
    pub(super) reached: [u32; 2],
    /// Whether the place was reached to be written, which an index's overload tells from one to be read, R-278.
    pub(super) writing: bool,
}
const _: () = assert!(size_of::<Receiver>() == 20);

/// Where a call stands: the node that names the function, the span its errors point at and the byte its traps do.
#[derive(Clone, Copy)]
struct CallSite {
    named: NodeIndex,
    span: Span,
    trap: u32,
}
const _: () = assert!(size_of::<CallSite>() == 20);

/// What a function takes of its receiver, R-185.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ReceiverForm {
    Value,
    Pointer { mutable: bool },
}

/// A function that may be called, with its signature.
pub(super) struct Candidate {
    pub(super) declaration: Declaration,
    pub(super) signature: Arc<Signature>,
}

impl Candidate {
    /// Whether only the compiler or the interpreter runs it, so it has no address.
    pub(super) fn is_compile_time(&self) -> bool {
        matches!(self.signature.kind, SignatureKind::Primitive(_) | SignatureKind::TypeFunction)
    }

    /// Whether it is a C function that takes further arguments behind its parameters, R-057.
    pub(super) fn is_variadic(&self) -> bool {
        let Some(function) = self.signature.function() else { return false };
        matches!(function.implementation, Implementation::CImport { is_variadic: true, .. })
    }
}

/// Whether two signatures are functions that no call tells apart.
fn is_one_choice(left: &Signature, right: &Signature) -> bool {
    let (Some(left_function), Some(right_function)) = (left.function(), right.function()) else { return false };
    left_function.parameters == right_function.parameters
        && left_function.result == right_function.result
        && left.type_arguments == right.type_arguments
        && left.requirements == right.requirements
}

/// A call's arguments with the value of each that is checked before the choice, `None` for an untyped one.
#[derive(Clone, Copy)]
struct Given<'given> {
    /// The types it gives the parameters written `T: type`, R-084.
    types: &'given [Type],
    nodes: &'given [FoldRef],
    values: &'given [Option<u32>],
}

/// An `@implicit` variant whose payload takes a value, and the compile time arguments bound with it.
struct ImplicitBinding {
    variant: NameId,
    arguments: Vec<Option<Type>>,
}
const _: () = assert!(size_of::<ImplicitBinding>() == 32);

/// How a value stands where a parameter wants its type, R-282, the closest first. A call's is that of its farthest
/// value.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Passing {
    /// As it is, a value of `noreturn` as any type.
    Exact,
    /// A `*mut T` as a `*T`, R-283.
    Narrowed,
    /// By a conversion, a number widened or a pointer read.
    Converted,
}

/// A candidate that takes a call's arguments: its own compile time arguments, and how its values pass.
struct Fit {
    candidate: usize,
    arguments: Vec<Type>,
    passing: Passing,
    form: ReceiverForm,
}

/// The arguments of a call: the types it gives, and what it gives at run time.
struct CallArguments {
    types: Vec<Type>,
    values: Vec<FoldRef>,
}

/// Why a candidate does not take a call's arguments. `Unbound` is the index of a compile time parameter that stands in
/// the result alone, where the place wants no type.
enum Misfit {
    Count,
    /// An argument that its parameter does not take, by its index.
    Argument(usize),
    Requirement(Missed),
    Unbound(usize),
}

impl BodyChecker<'_> {
    /// A callee that names no function, a value: an error unless its type is a function's, R-263.
    fn callee_value_check(&mut self, callee: NodeIndex) -> Callees {
        let checked = self.expression_check(callee, None);
        self.callee_with_value(checked, callee)
    }

    /// A checked value as a callee, an error unless its type is a function's.
    fn callee_with_value(&mut self, checked: u32, callee: NodeIndex) -> Callees {
        let found = self.type_of(checked);
        if found.as_function(self.db).is_some() || found.as_c_function(self.db).is_some() {
            return Callees::Value(checked);
        }
        if !found.is_error() && !found.is_never(self.db) {
            let message = format!("a value of type `{}` is no function", self.name(found));
            self.error(Code::KindWrong, message, self.view.span(callee), "called here");
            return Callees::NoFunction;
        }
        Callees::Unknown
    }

    /// A callee that names a variant through its union, which R-118 brings at P3, or a value through its enum `object`,
    /// which no call takes.
    fn variant_callee_check(&mut self, callee: NodeIndex, object: NodeIndex) -> Callees {
        if let Some(enumeration) = self.enum_of_type_node(object) {
            let (name, span) = self.member_name(callee);
            self.enum_payload_refuse(enumeration.written, name, span);
            return Callees::NoFunction;
        }
        self.value_waits("P3");
        Callees::Unknown
    }

    /// What a callee names, `name` or `scope.name`, or the value it is.
    pub(super) fn callees_find(&mut self, callee: NodeIndex) -> Callees {
        let (found, name, span) = match self.view.kind(callee) {
            NodeKind::Identifier => {
                let name = self.view.token_text(callee);
                if self.local_find(callee).is_some() {
                    return match self.known_function_parameter(callee) {
                        Some(known) => Callees::Known(known),
                        None => self.callee_value_check(callee),
                    };
                }
                let span = self.view.token_span(callee);
                (self.name_resolve(callee), name, span)
            }
            NodeKind::Member => {
                let Some(object) = self.view.slot(callee, 0) else { return Callees::Unknown };
                let (name, span) = self.member_name(callee);
                match self.member_named(callee) {
                    Some(Found::Nothing { silent: false }) if self.names_variant(callee) => {
                        return self.variant_callee_check(callee, object);
                    }
                    // A name its scope does not hold may be one that this file attaches.
                    Some(Found::Nothing { silent: false }) | None if self.names_type(object) => {
                        let attached = self.type_functions(object, name);
                        if attached.is_empty() && self.names_variant(callee) {
                            return self.variant_callee_check(callee, object);
                        }
                        if attached.is_empty() {
                            let message = format!("nothing named `{name}` is attached to `{}`", self.view.text(object));
                            self.error(Code::NameUnknown, message, span, "not found");
                            return Callees::NoFunction;
                        }
                        return Callees::Functions(attached);
                    }
                    Some(found) => (found, name, span),
                    None if self.object_failed(callee) => return Callees::Unknown,
                    None => {
                        let receiver = self.receiver_reach(object, false);
                        if self.receiver_type(receiver).is_error() || is_malformed_number(name) {
                            return Callees::Unknown;
                        }
                        if let Some(field) = self.field_value(callee, receiver.place) {
                            return self.callee_with_value(field, callee);
                        }
                        return Callees::Method(receiver);
                    }
                }
            }
            NodeKind::Paren => match self.view.slot(callee, 0) {
                Some(inner) => return self.callees_find(inner),
                None => return Callees::Unknown,
            },
            _ if self.is_literal(callee) => {
                let span = self.view.span(callee);
                self.error(Code::KindWrong, "a literal is no function".to_owned(), span, "called here");
                return Callees::NoFunction;
            }
            _ => return self.callee_value_check(callee),
        };
        match found {
            Found::Declarations(named) => {
                let functions = named.functions();
                if functions.is_empty() && named.entries().any(|entry| entry.faulty) {
                    return Callees::Unknown;
                }
                if functions.is_empty() {
                    let constant = queries::declaration_signature(self.db, named.first()).constant();
                    if constant.is_some_and(|written| written.as_function(self.db).is_some()) {
                        return self.callee_value_check(callee);
                    }
                    return self.callee_no_function_report(named.first(), name, span);
                }
                Callees::Functions(functions)
            }
            Found::Scalar(_) | Found::Lanes(_) => {
                let message = format!("`{name}` is a type; a conversion is written `{name}.(value)`");
                self.error(Code::KindWrong, message, span, "called here");
                Callees::NoFunction
            }
            Found::Scope(_) | Found::Mark(_) => {
                self.error(Code::KindWrong, format!("`{name}` is no function"), span, "called here");
                Callees::NoFunction
            }
            missing @ (Found::Private(_) | Found::Nothing { .. }) => {
                self.body.diagnostics.extend(missing.missing(self.db, "function", name, span));
                Callees::Unknown
            }
        }
    }

    /// Reports a call of a declaration that is no function.
    fn callee_no_function_report(&mut self, declaration: Declaration, name: &str, span: Span) -> Callees {
        match constant_named_type(self.db, declaration) {
            Some(Type::ERROR) => {}
            Some(written) if written.as_function(self.db).is_some() => {
                let message = format!("`{name}` is the type `{}`, a function takes a body", self.name(written));
                let mut error = Diagnostic::error(Code::BodyMissing, message).with_primary(span, "called here");
                if let Some(declared) = declaration_name_span(self.db, declaration) {
                    error = error.with_secondary(declared, "declared here without a body");
                }
                self.body.diagnostics.push(error);
            }
            _ => self.error(Code::KindWrong, format!("`{name}` is no function"), span, "called here"),
        }
        Callees::NoFunction
    }

    /// The functions attached to the type a node names, `Range.walk` or `u8.offset`; none for any other node, a local
    /// that has the name of a type of the prelude among them, R-210.
    pub(super) fn type_functions(&self, object: NodeIndex, name: &str) -> Vec<Declaration> {
        if self.view.kind(object) == NodeKind::Identifier && self.local_find(object).is_some() {
            return Vec::new();
        }
        if let Some(argument) = self.type_argument_find(object) {
            let owner = Owner::of(self.db, argument);
            let candidates = owner.map(|owner| self.attached_candidates(owner, name)).unwrap_or_default();
            return candidates.into_iter().map(|candidate| candidate.declaration).collect();
        }
        let text = self.view.token_text(object);
        if self.view.kind(object) != NodeKind::Identifier || self.parameter_find(object).is_some() {
            return Vec::new();
        }
        let owner = match name_find(self.db, self.scope_at(object), text) {
            Found::Scalar(scalar) => Owner::Scalar(scalar),
            Found::Declarations(named) if declaration_kind(self.db, named.first()) == Some(DeclarationKind::Type) => {
                Owner::Declared(named.first())
            }
            _ => return Vec::new(),
        };
        self.attached_candidates(owner, name).into_iter().map(|candidate| candidate.declaration).collect()
    }

    /// The functions attached to a type under a name that a call here finds. One with an error of its own that hides
    /// which type it is attached to is among them, so a call of it says nothing more.
    fn attached_candidates(&self, owner: Owner, name: &str) -> Vec<Candidate> {
        let found = attached_find(self.db, self.scope.file, owner, name).into_iter();
        let mut candidates = self.candidates_of(found.map(|attached| attached.declaration));
        // A shape's requirement is called through a type that meets it alone.
        candidates.retain(|candidate| {
            candidate.signature.function().is_none_or(|function| function.implementation != Implementation::Requirement)
        });
        candidates
    }

    /// The functions with their signatures, each once: no call tells a duplicate from the first, R-186, whose one error
    /// is the duplicate's own.
    pub(super) fn candidates_of(&self, declarations: impl Iterator<Item = Declaration>) -> Vec<Candidate> {
        let mut candidates: Vec<Candidate> = Vec::new();
        for declaration in declarations {
            let signature = queries::declaration_signature(self.db, declaration);
            if !candidates.iter().any(|earlier| is_one_choice(&earlier.signature, &signature)) {
                candidates.push(Candidate { declaration, signature });
            }
        }
        candidates
    }

    /// `node` as the first argument of an attached function, `writing` when its place is to be written, as it is where
    /// the call was found to write it before: the receiver's type and the arguments choose the function, never the
    /// place of the call, so a second look chooses the same.
    pub(super) fn receiver_reach(&mut self, node: NodeIndex, writing: bool) -> Receiver {
        let writing = writing || self.receivers_written.contains(&node);
        let start = self.body.expressions.len() as u32;
        let place = self.place_check(node, writing);
        Receiver { place, node, reached: [start, self.body.expressions.len() as u32], writing }
    }

    /// The type a receiver's attached functions are found by: its own or, of a pointer, what it points to.
    fn receiver_base(&self, receiver: Receiver) -> Type {
        let written = self.receiver_type(receiver);
        written.pointee(self.db).map_or(written, |(pointee, _)| pointee)
    }

    /// The one function a declared type has attached under a name; `None` for none and for several.
    pub(super) fn attached_function(&self, owner: Declaration, name: &str) -> Option<Declaration> {
        let found = attached_find(self.db, self.scope.file, Owner::Declared(owner), name);
        match found.as_slice() {
            [only] => Some(only.declaration),
            _ => None,
        }
    }

    /// The functions a receiver's type, or what it points to, has attached under a name.
    pub(super) fn receiver_candidates(&self, receiver: Receiver, name: &str) -> Vec<Candidate> {
        self.type_candidates(self.receiver_base(receiver), name)
    }

    /// The functions a type has attached under a name.
    fn type_candidates(&self, written: Type, name: &str) -> Vec<Candidate> {
        let owner = Owner::of(self.db, written);
        owner.map(|owner| self.attached_candidates(owner, name)).unwrap_or_default()
    }

    /// Whether a syntax error could have lost a function attached to the receiver's type under a name.
    pub(super) fn attached_lost(&self, receiver: Receiver, name: &str) -> bool {
        let is_word = !name.starts_with('_') || name.bytes().all(|byte| byte == b'_' || byte.is_ascii_alphanumeric());
        let name = if is_word { name } else { "_" };
        let declaring = match Owner::of(self.db, self.receiver_base(receiver)) {
            Some(Owner::Declared(declared)) => Some(declared.file(self.db)),
            Some(Owner::Scalar(_) | Owner::Free) => prelude(self.db),
            None => None,
        };
        declaring.is_some_and(|file| name_lost(self.db, file, name)) || name_lost(self.db, self.scope.file, name)
    }

    /// The call of `from_residual` of the function's return type over a residual already read, `None`
    /// when no overload takes it, R-236. `node` is the expression it returns from, `span` its operator.
    pub(super) fn residual_convert_call(&mut self, residual: u32, node: NodeIndex, span: Span) -> Option<u32> {
        let candidates = self.type_candidates(self.result, "from_residual");
        let given = Given { types: &[], nodes: &[FoldRef::syntax(node)], values: &[Some(residual)] };
        let expected = Some(self.result);
        let takes = |candidate: &Candidate| self.candidate_fit(candidate, None, given, expected).is_ok();
        if !candidates.iter().any(takes) {
            return None;
        }
        let site = CallSite { named: node, span, trap: span.start };
        Some(self.values_call(&candidates, None, given, expected, site))
    }

    /// The member `name` of the receiver's type when it names a function type, a method whose body is missing.
    fn receiver_function_type(&self, receiver: Receiver, name: &str) -> Option<Declaration> {
        let written = self.receiver_type(receiver);
        let base = written.pointee(self.db).map_or(written, |(pointee, _)| pointee);
        let (owner, _) = base.as_declared(self.db)?;
        let alias_followed = |alias| Some(queries::alias_target(self.db, alias));
        let member = type_member(self.db, self.scope.file, owner, name, &alias_followed).ok()?.declaration()?;
        names_function_type(self.db, member).then_some(member)
    }

    /// Whether a function attached under `name` takes the receiver's type, so its family is the receiver's.
    pub(super) fn receiver_has(&self, receiver: Receiver, name: &str) -> bool {
        let base = self.receiver_base(receiver);
        self.receiver_candidates(receiver, name).iter().any(|candidate| {
            let first = candidate.signature.function().and_then(|function| function.parameters.first().copied());
            let Some(first) = first else { return true };
            // A receiver is a value of the run, never the function a `$` parameter takes, R-185.
            if candidate.signature.known_function_taken(self.db, first).is_some() {
                return false;
            }
            let mut bound = vec![None; candidate.signature.parameters.len()];
            self.receiver_form(first).1.bind(self.db, base, &mut bound)
        })
    }

    /// `object.name(arguments)`, `object[index]` or `object[index] = value`: a call of what the receiver's type has
    /// attached under `name`, its first argument the receiver, its address or what it points to, R-185. `writing`
    /// picks the writing one of a pair, R-278. An error stands at `span`, and a trap of the call at the byte `trap`.
    pub(super) fn attached_call(
        &mut self,
        name: &str,
        receiver: Receiver,
        arguments: &[FoldRef],
        writing: bool,
        span: Span,
        trap: u32,
    ) -> u32 {
        let written = self.receiver_type(receiver);
        if written.is_error() {
            return self.folds_alone(arguments);
        }
        // A receiver that never returns leaves nothing to call.
        if written.is_never(self.db) {
            for &argument in arguments {
                let unreached = self.fold_check(argument, None);
                self.unreached.push(unreached);
            }
            return self.place_value(receiver.place);
        }
        let candidates = self.receiver_candidates(receiver, name);
        if candidates.is_empty() && self.attached_lost(receiver, name) {
            return self.folds_alone(arguments);
        }
        if candidates.is_empty() {
            if let Some(declaration) = self.receiver_function_type(receiver, name) {
                self.callee_no_function_report(declaration, name, span);
                return self.folds_alone(arguments);
            }
            let written = self.name(self.receiver_type(receiver));
            let (code, message) = match name {
                "_[_]" => (Code::OperatorUnknown, format!("`{written}` has no index operator `(_[_])`")),
                name if name.starts_with('_') => {
                    (Code::OperatorUnknown, format!("`{written}` has no postfix operator `({name})`"))
                }
                name => (Code::NameUnknown, format!("nothing named `{name}` is attached to `{written}`")),
            };
            self.error(code, message, span, "not found");
            return self.folds_alone(arguments);
        }
        let site = CallSite { named: receiver.node, span, trap };
        self.candidates_call(&candidates, Some((receiver, writing)), arguments, None, site)
    }

    /// How a parameter takes the receiver, with the pattern its type is matched against.
    fn receiver_form(&self, parameter: Type) -> (ReceiverForm, Type) {
        match parameter.pointee(self.db) {
            Some((pointee, mutable)) => (ReceiverForm::Pointer { mutable }, pointee),
            None => (ReceiverForm::Value, parameter),
        }
    }

    /// How a value of `given` stands where the pattern `parameter` is wanted, a conversion also as the payload of an
    /// `@implicit` variant, R-120, `None` when it does not; binds the parameters it names. Every call asks this, the
    /// direct, the method's and the generic one, R-185.
    fn value_bind(&self, parameter: Type, given: Type, bound: &mut Vec<Option<Type>>) -> Option<Passing> {
        if self.parameter_bind(parameter, given, bound) {
            return Some(Passing::Exact);
        }
        if let Some(narrowed) = given.narrowed(self.db)
            && self.parameter_bind(parameter, narrowed, bound)
        {
            return Some(Passing::Narrowed);
        }
        if given.is_never(self.db) {
            return Some(Passing::Exact);
        }
        if !parameter.is_generic(self.db) {
            let converts = given.passes_as(self.db, parameter) || self.conversions.converts(self.db, given, parameter);
            return converts.then_some(Passing::Converted);
        }
        // `T.Item` binds nothing, so it is a type like any other once `T` is known.
        let is_member = |part: &Type| matches!(part.key(self.db), TypeKey::Member { .. });
        if parameter.all_parts(self.db).iter().any(is_member) {
            let known = parameter.substitute_bound(self.db, bound);
            // The clauses say which type lacks the `Item`.
            if known.holds_error(self.db) {
                return Some(Passing::Exact);
            }
            if !known.is_generic(self.db) {
                return self.value_bind(known, given, bound);
            }
        }
        // A `$T` is bound by equality, R-051, so into a type that names one a value converts only as a payload.
        let mut bindings = self.implicit_bindings(parameter, given, bound);
        if bindings.len() != 1 {
            return None;
        }
        *bound = bindings.pop()?.arguments;
        Some(Passing::Converted)
    }

    /// Whether `given` is the pattern `parameter`, binding the parameters it names only where it is.
    pub(super) fn parameter_bind(&self, parameter: Type, given: Type, bound: &mut Vec<Option<Type>>) -> bool {
        let mut tried = bound.clone();
        let is_bound = parameter.bind(self.db, given, &mut tried);
        if is_bound {
            *bound = tried;
        }
        is_bound
    }

    /// The `@implicit` variants of the pattern `parameter` whose payload takes a value of `given`. Two of them bind
    /// nothing, an error that names both, R-120.
    fn implicit_bindings(&self, parameter: Type, given: Type, bound: &[Option<Type>]) -> Vec<ImplicitBinding> {
        let Members::Variants(variants) = members_of(self.db, parameter) else { return Vec::new() };
        let mut bindings = Vec::new();
        for variant in variants.iter().filter(|variant| variant.implicit) {
            let Some(payload) = variant.payload else { continue };
            let mut arguments = bound.to_vec();
            if self.value_bind(payload, given, &mut arguments).is_some() {
                bindings.push(ImplicitBinding { variant: variant.name, arguments });
            }
        }
        bindings
    }

    /// What is wrong with an argument that two `@implicit` variants of its parameter's pattern would bind, `None` where
    /// fewer do.
    fn ambiguous_binding(&self, candidate: &Candidate, position: usize, value: u32) -> Option<String> {
        let given = self.type_of(value);
        let signature = &candidate.signature;
        let parameter = signature.function()?.parameters[position];
        let bindings = self.implicit_bindings(parameter, given, &vec![None; signature.parameters.len()]);
        let [first, second, ..] = &bindings[..] else { return None };
        Some(format!(
            "`{}` binds the parameters of `{}` through `.{}` and through `.{}`, two `@implicit` variants",
            self.name(given),
            pattern_name(self.db, parameter, &signature.parameters),
            queries::name_text(self.db, first.variant),
            queries::name_text(self.db, second.variant)
        ))
    }

    /// Whether a candidate takes the arguments: values bind its parameters first, then the expected type through its
    /// result, then a literal binds the default of R-261 where nothing else did.
    fn candidate_fit(
        &self,
        candidate: &Candidate,
        receiver: Option<Receiver>,
        given: Given<'_>,
        expected: Option<Type>,
    ) -> Result<(Vec<Type>, Passing, ReceiverForm), Misfit> {
        let Given { types, nodes, values } = given;
        let signature = &candidate.signature;
        let Some(function) = signature.function() else { return Err(Misfit::Count) };
        let mut bound: Vec<Option<Type>> = vec![None; signature.parameters.len()];
        for (argument, &written) in signature.type_arguments.iter().zip(types) {
            bound[argument.parameter as usize] = Some(written);
        }
        let mut parameters = function.parameters.as_slice();
        let (mut passing, mut form) = (Passing::Exact, ReceiverForm::Value);
        if let Some(receiver) = receiver {
            let Some((&first, rest)) = parameters.split_first() else { return Err(Misfit::Count) };
            parameters = rest;
            // A receiver is a value of the run, never the function a `$` parameter takes, R-185.
            if signature.known_function_taken(self.db, first).is_some() {
                return Err(Misfit::Argument(0));
            }
            let written = self.receiver_type(receiver);
            let (base, reads_only) = match written.pointee(self.db) {
                Some((pointee, mutable)) => (pointee, !mutable),
                None => (written, false),
            };
            let (taken, pattern) = self.receiver_form(first);
            form = taken;
            let received = match form {
                ReceiverForm::Pointer { mutable: true } if reads_only => None,
                ReceiverForm::Pointer { .. } => pattern.bind(self.db, base, &mut bound).then_some(Passing::Exact),
                ReceiverForm::Value => self.value_bind(pattern, base, &mut bound),
            };
            match received {
                // A receiver read or narrowed is as close as one that stands, R-185.
                Some(Passing::Exact | Passing::Narrowed) => {}
                // A function whose first parameter is not of the type is called through the type only, R-185.
                Some(Passing::Converted) | None => return Err(Misfit::Argument(0)),
            }
        }
        if parameters.len() != nodes.len() {
            return Err(Misfit::Count);
        }
        let shift = usize::from(receiver.is_some());
        let each = || parameters.iter().copied().zip(values).zip(nodes).enumerate();
        for (index, ((parameter, value), &node)) in each() {
            let Some(given) = self.argument_type(*value, node) else { continue };
            let passes = match signature.known_function_taken(self.db, parameter) {
                Some(taken) => self.known_function_bind(taken, node, &mut bound).then_some(Passing::Exact),
                None => self.value_bind(parameter, given, &mut bound),
            };
            match passes {
                Some(value_passing) => passing = passing.max(value_passing),
                None => return Err(Misfit::Argument(index + shift)),
            }
        }
        if let Some(expected) = expected {
            let mut tried = bound.clone();
            if function.result.bind(self.db, expected, &mut tried) {
                bound = tried;
            } else {
                function.result.bind_open(self.db, expected, &mut bound);
            }
        }
        for ((parameter, value), &node) in each().map(|(_, row)| row) {
            if let (None, TypeKey::Parameter(index)) = (value, parameter.key(self.db))
                && signature.known_function_taken(self.db, parameter).is_none()
                && let Some(slot @ None) = bound.get_mut(*index as usize)
            {
                *slot = self.literal_default(node);
            }
        }
        for (index, ((parameter, _), &node)) in each() {
            let Some(taken) = signature.known_function_taken(self.db, parameter) else { continue };
            if bound[taken.index].is_none() && !self.named_function_bind(taken, node, &mut bound) {
                return Err(Misfit::Argument(index + shift));
            }
        }
        let is_of_result_alone = |&index: &usize| {
            let parameter = Type::parameter(self.db, u32::try_from(index).expect("a function has few parameters"));
            let is_named_by = |kind: CompileTimeKind| {
                let CompileTimeKind::Function(taken) = kind else { return false };
                taken.names(self.db, parameter)
            };
            !function.parameters.iter().any(|written| written.names(self.db, parameter))
                && !signature.parameters.iter().any(|declared| is_named_by(declared.kind))
        };
        let mut unbound = (0..bound.len()).filter(|&index| bound[index].is_none());
        if expected.is_none()
            && let Some(index) = unbound.find(is_of_result_alone)
        {
            return Err(Misfit::Unbound(index));
        }
        // Any other parameter that no argument binds, a literal's, is R-282's hole, P2's.
        let Some(arguments) = bound.into_iter().collect::<Option<Vec<Type>>>() else { harness::not_supported("P2") };
        for (index, ((parameter, value), &node)) in each() {
            if self.argument_type(*value, node).is_some()
                || signature.known_function_taken(self.db, parameter).is_some()
            {
                continue;
            }
            if !self.untyped_argument_converts(node, parameter.substitute(self.db, &arguments)) {
                return Err(Misfit::Argument(index + shift));
            }
        }
        let clause_file = candidate.declaration.file(self.db);
        let files = [self.scope.file, clause_file];
        let missed = requirement_missed(self.db, files, &signature.requirements, &arguments)
            .or_else(|| open_requirement_missed(self.db, files, function, &arguments));
        match missed {
            Some(missed) => Err(Misfit::Requirement(missed)),
            None => Ok((arguments, passing, form)),
        }
    }

    /// Whether an argument without a type of its own becomes the parameter's type, as it is or in an `@implicit` variant,
    /// R-120.
    fn untyped_argument_converts(&self, argument: FoldRef, parameter: Type) -> bool {
        !wrap_plans_find(self.db, parameter, &|candidate| self.untyped_fits(argument, candidate)).is_empty()
    }

    /// Whether an argument without a type of its own may take one: a literal by R-261, a boolean by R-115, and `.{ ... }`
    /// or `.name` any declared type and any union written in place, whose own check follows. A function's name takes no
    /// part in the choice, R-313.
    fn untyped_fits(&self, argument: FoldRef, parameter: Type) -> bool {
        // A parameter typed `T.Item` whose `T` attaches none, which the clauses report.
        if parameter.is_error() {
            return true;
        }
        if self.node_named(argument).is_some_and(|node| self.functions_named_by(node).is_some()) {
            return true;
        }
        // The default of a literal is what its class takes first, a float's too, R-261.
        if self.literal_default(argument) == Some(parameter) {
            return true;
        }
        if self.is_literal(argument) {
            return self.literal_fits(argument, parameter);
        }
        let Some(node) = self.node_named(argument) else { return false };
        if self.view.kind(node) == NodeKind::Boolean {
            return parameter.as_scalar().is_some_and(Scalar::is_boolean);
        }
        parameter.as_declared(self.db).is_some() || parameter.union_variants(self.db).is_some()
    }

    /// The type an argument has before the candidate is chosen, `None` where only its place gives it one.
    fn argument_type(&self, value: Option<u32>, argument: FoldRef) -> Option<Type> {
        match value {
            Some(value) => Some(self.type_of(value)),
            None => self.known_function_type(argument),
        }
    }

    /// Whether an argument is checked after the candidate is chosen: one that takes its type from its place, and a
    /// function known at compile time, whose place says whether it is a value at run time.
    fn is_postponed_argument(&self, argument: FoldRef) -> bool {
        if self.is_literal(argument) {
            return true;
        }
        let Some(node) = self.node_named(argument) else { return false };
        self.known_function_argument(argument).is_some()
            || self.takes_its_type(node)
            || self.view.kind(node) == NodeKind::Boolean
            || self.functions_named_by(node).is_some()
    }

    /// Reads the types a call gives the `T: type` parameters of its candidates, which stand `receiver_count` places
    /// further left among the written arguments than among the parameters; `None` once a mistake is reported.
    fn type_arguments_read(
        &mut self,
        candidates: &[Candidate],
        receiver_count: usize,
        arguments: &[FoldRef],
        span: Span,
    ) -> Option<CallArguments> {
        let mut read = CallArguments { types: Vec::new(), values: arguments.to_vec() };
        let Some(first) = candidates.first().map(|candidate| Arc::clone(&candidate.signature)) else {
            return Some(read);
        };
        let positions = |signature: &Signature| -> Vec<usize> {
            let places = signature.type_arguments.iter().map(|argument| argument.position as usize);
            // A function whose receiver would be a type is attached to `type`, P5's.
            let place = |position: usize| position.checked_sub(receiver_count);
            places.map(|position| place(position).unwrap_or_else(|| harness::not_supported("P5"))).collect()
        };
        let types = positions(&first);
        // The choice among overloads that take their types at other places is R-186's, P2's.
        if candidates.iter().any(|candidate| positions(&candidate.signature) != types) {
            harness::not_supported("P2");
        }
        if types.last().is_some_and(|&last| last >= arguments.len()) {
            let run_time_count = first.function().map_or(0, |function| function.parameters.len());
            let taken = types.len() + run_time_count.saturating_sub(receiver_count);
            let message = format!("this function takes {taken} arguments, given {}", arguments.len());
            self.error(Code::ArgumentsInvalid, message, span, "called here");
            self.folds_alone(arguments);
            return None;
        }
        for &position in &types {
            let Some(node) = self.node_named(arguments[position]) else { harness::not_supported("P5") };
            self.type_argument_wait(node);
            read.types.push(self.type_read(node));
        }
        for &position in types.iter().rev() {
            read.values.remove(position);
        }
        if read.types.iter().any(|written| written.is_error()) {
            self.folds_alone(&read.values);
            return None;
        }
        Some(read)
    }

    /// Stops at a type argument only a later phase knows: a compile time parameter around the constant that holds the
    /// call, or a constant that waits itself, whose signature says for which phase.
    fn type_argument_wait(&self, node: NodeIndex) {
        let Some(names) = path_names(&self.view, node) else { return };
        let first = names[0].text;
        if self.parameters.iter().any(|parameter| queries::name_text(self.db, parameter.name) == first) {
            return;
        }
        if is_parameter_around(self.db, self.holder.declaration(self.db), first) {
            harness::not_supported("P5");
        }
        let walk = path_walk(self.db, self.scope, &path_texts(&names));
        let constant = walk.found.declaration().filter(|_| walk.steps.len() == names.len());
        if let Some(constant) = constant
            && declaration_kind(self.db, constant) == Some(DeclarationKind::Constant)
        {
            queries::declaration_signature(self.db, constant);
        }
    }

    /// A call of the one candidate that takes the arguments, generic ones instantiated, R-051, R-186. Every value is
    /// checked once, before the choice, and each postponed argument into its parameter's type after it.
    fn candidates_call(
        &mut self,
        candidates: &[Candidate],
        receiver: Option<(Receiver, bool)>,
        arguments: &[FoldRef],
        expected: Option<Type>,
        site: CallSite,
    ) -> u32 {
        let receiver_count = usize::from(receiver.is_some());
        let diagnostics_before = self.body.diagnostics.len();
        let written = self.type_arguments_read(candidates, receiver_count, arguments, site.span);
        let Some(CallArguments { types, values: arguments }) = written else {
            let is_silent = self.body.diagnostics.len() == diagnostics_before;
            return match candidates {
                [only] if is_silent && self.checks_definition() => {
                    self.call_unknown(&only.signature, receiver_count + arguments.len(), site.span)
                }
                _ => self.error_expression(),
            };
        };
        let arguments = arguments.as_slice();
        if let Some(function) = candidates.iter().filter_map(|found| found.signature.function()).find(|function| {
            // Its declaration has the error, so the call gives none, R-142.
            function.parameters.contains(&Type::ERROR)
        }) {
            return self.arguments_of_error_check(function, receiver.is_some(), arguments);
        }
        let values: Vec<Option<u32>> = arguments
            .iter()
            .map(|&argument| (!self.is_postponed_argument(argument)).then(|| self.fold_check(argument, None)))
            .collect();
        let mut failed = values.iter().flatten().any(|&value| self.type_of(value).is_error());
        for &argument in arguments {
            failed |= self.literal_refused(argument);
            failed |= self.known_function_type(argument).is_some_and(Type::is_error);
        }
        if candidates.iter().any(|candidate| candidate.signature.takes_known_functions()) {
            failed |= arguments.iter().any(|&argument| self.is_named_function_in_error(argument));
        }
        if failed {
            return self.error_expression();
        }
        if candidates.iter().any(|candidate| candidate.signature.function().is_none()) {
            return self.error_expression();
        }
        self.values_call(
            candidates,
            receiver,
            Given { types: &types, nodes: arguments, values: &values },
            expected,
            site,
        )
    }

    /// `candidates_call` of arguments whose values are checked, `None` for each untyped one.
    fn values_call(
        &mut self,
        candidates: &[Candidate],
        receiver: Option<(Receiver, bool)>,
        given: Given<'_>,
        expected: Option<Type>,
        site: CallSite,
    ) -> u32 {
        let Given { nodes: arguments, values, .. } = given;
        let first = receiver.map(|(receiver, _)| receiver);
        let mut fits = Vec::new();
        let mut misfits = Vec::new();
        for (index, candidate) in candidates.iter().enumerate() {
            match self.candidate_fit(candidate, first, given, expected) {
                Ok((arguments, passing, form)) => fits.push(Fit { candidate: index, arguments, passing, form }),
                Err(misfit) => misfits.push(misfit),
            }
        }
        if let Some(closest) = fits.iter().map(|fit| fit.passing).min() {
            fits.retain(|fit| fit.passing == closest);
        }
        if candidates.len() > 1 && fits.iter().any(|fit| fit.passing == Passing::Converted) {
            // A choice that converts a value is R-282's, P2's.
            if fits.iter().any(|fit| self.function_names_fit(candidates, fit, first.is_some(), arguments)) {
                harness::not_supported("P2");
            }
            fits.clear();
        }
        // Of a pair that differs only in what its pointer writes, the place picks, and a `*mut` receiver is a writing
        // place, R-278, R-282.
        if let Some((receiver, writing)) = receiver {
            let pointer = self.receiver_type(receiver).pointee(self.db);
            let wanted = ReceiverForm::Pointer { mutable: writing || pointer.is_some_and(|(_, mutable)| mutable) };
            if fits.iter().any(|fit| fit.form == wanted) {
                fits.retain(|fit| fit.form == wanted);
            }
        }
        let [fit] = fits.as_slice() else {
            if fits.is_empty() {
                // A parameter of a mistaken type has its own error, and what it takes is not known.
                let is_unknown = |(candidate, misfit): (&Candidate, &Misfit)| match *misfit {
                    Misfit::Argument(index) => {
                        let parameters = candidate.signature.function().map(|function| &function.parameters);
                        parameters.is_some_and(|parameters| parameters[index].holds_error(self.db))
                    }
                    Misfit::Count | Misfit::Requirement(_) | Misfit::Unbound(_) => false,
                };
                let is_lost = || {
                    candidates.first().is_some_and(|candidate| self.overload_lost(site.named, candidate.declaration))
                };
                if !candidates.iter().zip(&misfits).any(is_unknown) && !is_lost() {
                    self.misfit_report(candidates, &misfits, first, values, arguments, site.span);
                }
                return self.error_expression();
            }
            if let Some(named) = self.argument_naming_function(arguments)
                && self.only_function_names_undecided(candidates, &fits, first.is_some(), arguments, expected)
            {
                return self.overloads_undecided_report(named, fits.len(), site.span);
            }
            harness::not_supported("P2");
        };
        let candidate = &candidates[fit.candidate];
        let Some(function) = candidate.signature.function() else { return self.error_expression() };
        let function = function_substitute(self.db, function, &fit.arguments);
        let mut parameters = function.parameters.as_slice();
        let mut checked = Vec::with_capacity(parameters.len());
        if let Some(receiver) = first {
            checked.push(self.receiver_value(receiver, fit.form, parameters[0]));
            parameters = &parameters[1..];
        }
        for ((&argument, value), &parameter) in arguments.iter().zip(values).zip(parameters) {
            checked.push(match value {
                Some(value) => {
                    self.coerce_at(*value, self.fold_span(argument), parameter);
                    *value
                }
                None if parameter.as_known_function(self.db).is_some() => self.known_function_pass(argument, parameter),
                None => self.fold_check(argument, Some(parameter)),
            });
        }
        self.seen_at(site.named).uses(site.span, Target::Declaration(candidate.declaration));
        let instance = Instance::new(self.db, candidate.declaration, fit.arguments.clone());
        self.call_push(instance, &function, &checked, site.trap)
    }

    /// A call over a type that only an instance knows, judged by its count of arguments and its result's type.
    fn call_unknown(&mut self, signature: &Signature, given: usize, span: Span) -> u32 {
        let Some(function) = signature.function() else { return self.error_expression() };
        let taken = signature.type_arguments.len() + function.parameters.len();
        if given != taken {
            let message = format!("this function takes {taken} arguments, given {given}");
            self.error(Code::ArgumentsInvalid, message, span, "called here");
            return self.error_expression();
        }
        if function.result.is_generic(self.db) {
            return self.error_expression();
        }
        self.value_unknown(function.result)
    }

    fn receiver_type(&self, receiver: Receiver) -> Type {
        self.body.place_types[receiver.place as usize]
    }

    /// The receiver as its parameter takes it, R-185: a value, a pointer already, or the address of its place.
    fn receiver_value(&mut self, receiver: Receiver, form: ReceiverForm, parameter: Type) -> u32 {
        let is_pointer = self.receiver_type(receiver).is_pointer(self.db);
        let value = match form {
            ReceiverForm::Value => {
                let place = self.place_through(receiver.place);
                self.place_value(place)
            }
            ReceiverForm::Pointer { .. } if is_pointer => self.place_value(receiver.place),
            ReceiverForm::Pointer { mutable } => self.receiver_address(receiver, mutable),
        };
        self.coerce(value, receiver.node, parameter);
        value
    }

    /// The one error of a call no candidate takes: at the argument when there is one candidate, else at the call.
    fn misfit_report(
        &mut self,
        candidates: &[Candidate],
        misfits: &[Misfit],
        receiver: Option<Receiver>,
        values: &[Option<u32>],
        arguments: &[FoldRef],
        span: Span,
    ) {
        if let ([candidate], [misfit]) = (candidates, misfits)
            && let Some(function) = candidate.signature.function()
        {
            // The parameter's type that holds itself has its error, R-198.
            if let Misfit::Argument(index) = misfit
                && is_cyclic(self.db, function.parameters[*index])
            {
                return;
            }
            let shift = usize::from(receiver.is_some());
            let (code, message, at) = match misfit {
                Misfit::Count => {
                    let types = candidate.signature.type_arguments.len();
                    let takes = types + function.parameters.len() - shift.min(function.parameters.len());
                    let given = types + arguments.len();
                    let message = format!("this function takes {takes} arguments, given {given}");
                    (Code::ArgumentsInvalid, message, span)
                }
                Misfit::Argument(index) => {
                    let signature = &candidate.signature;
                    let parameter = function.parameters[*index];
                    let taken = signature.known_function_taken(self.db, parameter);
                    let pattern = taken.map_or(parameter, |taken| taken.wanted);
                    let mut wanted = format!("`{}`", pattern_name(self.db, pattern, &signature.parameters));
                    if taken.is_some() {
                        wanted.push_str(", known at compile time");
                    }
                    let (found, at) = match (receiver, index.checked_sub(shift)) {
                        (Some(receiver), None) => {
                            let given = self.name(self.receiver_type(receiver));
                            let found = match self.root_name(receiver.place) {
                                Some(name) => format!("`{name}`, a `{given}`"),
                                None => format!("`{given}`"),
                            };
                            (found, self.view.span(receiver.node))
                        }
                        (_, position) => {
                            let position = position.unwrap_or(*index);
                            (
                                self.argument_shown(values[position], arguments[position]),
                                self.fold_span(arguments[position]),
                            )
                        }
                    };
                    let value = index.checked_sub(shift).and_then(|position| values[position]);
                    match value.and_then(|value| self.ambiguous_binding(candidate, *index, value)) {
                        Some(message) => (Code::OverloadAmbiguous, message, at),
                        None => (Code::TypeMismatch, format!("expected {wanted}, found {found}"), at),
                    }
                }
                Misfit::Requirement(missed) => {
                    self.requirement_report(candidate.declaration, missed.clone(), span);
                    return;
                }
                Misfit::Unbound(index) => {
                    let parameter = queries::name_text(self.db, candidate.signature.parameters[*index].name);
                    let message = format!(
                        "nothing says what `{parameter}` is: it stands in the result of this function alone, and the \
                         call's place wants no type"
                    );
                    (Code::TypeUnstated, message, span)
                }
            };
            let error = Diagnostic::error(code, message).with_primary(at, "called here");
            self.body.diagnostics.push(match misfit {
                Misfit::Unbound(_) => {
                    let result = pattern_name(self.db, function.result, &candidate.signature.parameters);
                    error.with_help(format!("give what the call is bound to a type, its result being a `{result}`"))
                }
                Misfit::Count | Misfit::Argument(_) | Misfit::Requirement(_) => error,
            });
            return;
        }
        let given: Vec<String> =
            values.iter().zip(arguments).map(|(&value, &argument)| self.argument_shown(value, argument)).collect();
        let message = match receiver {
            Some(receiver) => {
                format!("no overload for `{}` takes {}", self.name(self.receiver_type(receiver)), given.join(", "))
            }
            None => format!("no overload of this function takes ({})", given.join(", ")),
        };
        self.error(Code::ArgumentsInvalid, message, span, "called here");
    }

    /// A free operator of the prelude by its name, `_.._`, over its operands, R-278.
    pub(super) fn operator_name_call(
        &mut self,
        name: &str,
        operands: &[FoldRef],
        operator: NodeIndex,
        expected: Option<Type>,
    ) -> u32 {
        let candidates = self.attached_candidates(Owner::Free, name);
        let span = self.view.token_span(operator);
        if candidates.is_empty() {
            if !prelude_broken(self.db) {
                self.error(Code::OperatorUnknown, format!("no operator `({name})` is declared"), span, "not found");
            }
            return self.folds_alone(operands);
        }
        self.candidates_call(
            &candidates,
            None,
            operands,
            expected,
            CallSite { named: operator, span, trap: span.start },
        )
    }

    /// The step of `value |> step`, R-218, which P6 expands to the call with `value` as its first argument. Until then
    /// its function is found, so that its name leads there, and its written arguments are checked alone; that the call
    /// lacks one is no error.
    pub(super) fn step_check(&mut self, step: NodeIndex) {
        let mut callee = step;
        loop {
            match self.view.kind(callee) {
                NodeKind::Call | NodeKind::Index => {
                    let arguments = self.view.slot(callee, 1).map(|list| self.view.children(list)).unwrap_or_default();
                    self.arguments_alone(&arguments, false);
                }
                NodeKind::Member if path_names(&self.view, callee).is_none() => {}
                NodeKind::Paren | NodeKind::Postfix => {}
                _ => break,
            }
            let Some(operand) = self.view.slot(callee, 0) else { return };
            callee = operand;
        }
        if let Callees::Functions(functions) = self.callees_find(callee) {
            self.seen_at(callee).uses(self.callee_span(callee), Target::Declaration(functions[0]));
        }
        // The function may return `noreturn`, R-380.
        self.path_ended = true;
    }

    pub(super) fn call_check(&mut self, node: NodeIndex, expected: Option<Type>) -> u32 {
        let Some(callee) = self.view.slot(node, 0) else { return self.error_expression() };
        let arguments = self.view.slot(node, 1).map(|list| self.view.children(list)).unwrap_or_default();
        self.call_with_arguments_check(callee, &arguments, node, expected)
    }

    /// A call of `callee` over `arguments`, written as `node`.
    pub(super) fn call_with_arguments_check(
        &mut self,
        callee: NodeIndex,
        arguments: &[NodeIndex],
        node: NodeIndex,
        expected: Option<Type>,
    ) -> u32 {
        if let Some(enumeration) = self.enum_of_from_value(callee) {
            return self.enum_from_integer_check(callee, &enumeration, arguments);
        }
        let operands = || arguments.iter().copied().map(FoldRef::syntax).collect::<Vec<FoldRef>>();
        let functions = match self.callees_find(callee) {
            Callees::Functions(functions) => functions,
            Callees::Method(receiver) => {
                let (name, span) = self.member_name(callee);
                // A `mut` place picks the writing one of a pair, R-194.
                let writing = self.is_writable(receiver.place);
                return self.attached_call(name, receiver, &operands(), writing, span, span.start);
            }
            Callees::Value(value) => return self.function_value_call(value, callee, arguments, node),
            Callees::Known(known) => return self.known_function_call(known, callee, arguments, node),
            Callees::Unknown => return self.arguments_alone(arguments, true),
            Callees::NoFunction => return self.arguments_alone(arguments, false),
        };
        let candidates = self.candidates_of(functions.into_iter());
        let site = CallSite { named: callee, span: self.callee_span(callee), trap: self.view.start(node) };
        if let [Candidate { declaration, signature }, ..] = candidates.as_slice()
            && let SignatureKind::Primitive(primitive) = signature.kind
        {
            self.seen_at(callee).uses(site.span, Target::Declaration(*declaration));
            return self.primitive_call(primitive, arguments, node, site.span);
        }
        if let Some(candidate) = candidates.iter().find(|candidate| candidate.signature.function().is_none()) {
            // A macro still called here is a constant of the body, the prelude's, or one whose error is given.
            if queries::is_macro(self.db, candidate.declaration) && !self.view.is_incomplete() {
                self.value_waits("P5");
            }
            return self.arguments_alone(arguments, true);
        }
        let reported = self.body.diagnostics.len();
        let is_generic = candidates.iter().any(|candidate| !candidate.signature.parameters.is_empty());
        // A function's name waits outside the choice among several, R-313.
        let names_function = candidates.len() > 1 && self.argument_naming_function(&operands()).is_some();
        let called = match candidates.as_slice() {
            _ if is_generic || names_function => self.candidates_call(&candidates, None, &operands(), expected, site),
            [only] => self.function_call(only, arguments, site),
            _ => self.overload_call(&candidates, arguments, callee, site.trap),
        };
        // A call of `noreturn` ends the path whatever its arguments are, so a wrong one misses no `return`, R-380. With
        // no overload chosen, one of `noreturn` may have been meant.
        let functions = candidates.iter().filter_map(|candidate| candidate.signature.function());
        let mut never = functions.map(|function| function.result.is_never(self.db));
        let ends = if self.type_of(called).is_error() { never.any(|never| never) } else { never.all(|never| never) };
        if ends && self.body.diagnostics.len() > reported {
            self.path_refused();
        }
        self.path_ended |= ends;
        called
    }

    /// Reports at `span` what the clause of a function or an operator asks and its use does not meet.
    fn requirement_report(&mut self, declaration: Declaration, missed: Missed, span: Span) {
        let named = match declaration_name(self.db, declaration) {
            "" => "this operator".to_owned(),
            queries::LITERAL_NAME => "this function".to_owned(),
            named => format!("`{named}`"),
        };
        self.body.diagnostics.push(missed.error(&named, span, "called here"));
    }

    /// What the clause of a function asks and its instance does not meet, for a use that no choice among candidates
    /// asked, R-240.
    fn clause_missed(&self, instance: Instance, signature: &Signature) -> Option<Missed> {
        if signature.requirements.is_empty() {
            return None;
        }
        let files = [self.scope.file, instance.declaration(self.db).file(self.db)];
        requirement_missed(self.db, files, &signature.requirements, instance.arguments(self.db))
    }

    /// Whether the instance meets the function's clause, with the error at `span` where it does not.
    pub(super) fn clause_check(&mut self, instance: Instance, span: Span) -> bool {
        let signature = queries::declaration_signature(self.db, instance.declaration(self.db));
        let missed = self.clause_missed(instance, &signature);
        let is_met = missed.is_none();
        if let Some(missed) = missed {
            self.requirement_report(instance.declaration(self.db), missed, span);
        }
        is_met
    }

    /// A call of the one function its callee names, each argument checked into its parameter's type.
    fn function_call(&mut self, candidate: &Candidate, arguments: &[NodeIndex], site: CallSite) -> u32 {
        let declaration = candidate.declaration;
        let Some(function) = candidate.signature.function() else { return self.error_expression() };
        self.seen_at(site.named).uses(site.span, Target::Declaration(declaration));
        if self.seen.is_recording() {
            // A call being written may lack arguments still, and is then checked without its parameters' types.
            for (&argument, &parameter) in arguments.iter().zip(&function.parameters) {
                self.wanted_record(argument, Some(parameter));
            }
        }
        let is_variadic = matches!(function.implementation, Implementation::CImport { is_variadic: true, .. });
        let has_further = is_variadic && arguments.len() > function.parameters.len();
        if function.parameters.len() != arguments.len() && !has_further {
            if self.overload_lost(site.named, declaration) {
                return self.arguments_alone(arguments, true);
            }
            let least = if is_variadic { " at least" } else { "" };
            let message = format!(
                "this function takes{least} {} arguments, given {}",
                function.parameters.len(),
                arguments.len()
            );
            self.error(Code::ArgumentsInvalid, message, site.span, "called here");
            return self.arguments_alone(arguments, false);
        }
        let mut checked: Vec<u32> = Vec::with_capacity(arguments.len());
        for (index, (&argument, &parameter)) in arguments.iter().zip(&function.parameters).enumerate() {
            if self.is_literal(argument)
                && !self.literal_argument_fits(argument, parameter)
                && self.overload_lost(site.named, declaration)
            {
                return self.arguments_alone(&arguments[index..], true);
            }
            let reported = self.body.diagnostics.len();
            let value = self.expression_check(argument, Some(parameter));
            let mismatch = self.mismatch_find(reported, argument);
            if !self.value_argument_fits(argument, value, parameter) && self.overload_lost(site.named, declaration) {
                mismatch.map(|mismatch| self.body.diagnostics.remove(mismatch));
                return self.arguments_alone(&arguments[index + 1..], true);
            }
            if let Some(mismatch) = mismatch {
                self.parameter_label(mismatch, declaration, index);
            }
            checked.push(value);
        }
        for &argument in &arguments[function.parameters.len()..] {
            checked.push(self.variadic_argument_check(argument));
        }
        let instance = Instance::of(self.db, declaration);
        if let Some(missed) = self.clause_missed(instance, &candidate.signature) {
            if self.overload_lost(site.named, declaration) {
                self.path_ended = true;
            } else {
                self.requirement_report(declaration, missed, site.span);
            }
            return self.error_expression();
        }
        self.call_push(instance, function, &checked, site.trap)
    }

    /// The mismatch an argument was reported with, past the first `reported` diagnostics: the one at the argument
    /// itself, not one inside it, which is about another place.
    fn mismatch_find(&self, reported: usize, argument: NodeIndex) -> Option<usize> {
        if self.body.diagnostics.len() == reported {
            return None;
        }
        let mut value = argument;
        while let (NodeKind::Paren, Some(inner)) = (self.view.kind(value), self.view.slot(value, 0)) {
            value = inner;
        }
        let spans = [self.view.span(argument), self.view.span(value)];
        let mismatch = self.body.diagnostics.iter().skip(reported).position(|diagnostic| {
            diagnostic.code == Code::TypeMismatch
                && diagnostic.primary().is_some_and(|primary| spans.contains(&primary.span))
        });
        mismatch.map(|mismatch| reported + mismatch)
    }

    /// Names in an argument's mismatch the parameter it is passed to.
    fn parameter_label(&mut self, mismatch: usize, declaration: Declaration, index: usize) {
        let Some(span) = parameter_span(self.db, declaration, index) else { return };
        let label = Label { span, text: "the parameter it is passed to".to_owned(), primary: false };
        self.body.diagnostics[mismatch].labels.push(label);
    }

    /// Whether an argument, checked as `value`, is of `parameter`'s type without a conversion or in error by itself:
    /// what only converts may have meant another overload. A literal's fit is `literal_argument_fits`'.
    fn value_argument_fits(&self, argument: NodeIndex, value: u32, parameter: Type) -> bool {
        let written = self.type_of(value);
        parameter.is_error() || written.is_error() || written == parameter || self.is_literal(argument)
    }

    /// Whether a literal argument takes `parameter`'s type or is in error by itself: an integer literal into a float
    /// may have meant another overload.
    fn literal_argument_fits(&self, argument: NodeIndex, parameter: Type) -> bool {
        parameter.is_error()
            || !self.literal_reads(argument)
            || !parameter.is_float() && self.literal_fits(argument, parameter)
    }

    /// Whether a syntax error could have lost an overload of the functions a callee found, `found` one of them: in
    /// their file, or in the body's own, whose declarations stand before the prelude's. The call that fits none of the
    /// others is then no error, R-380. Read only by such a call, so a call that fits depends on no lost name.
    fn overload_lost(&self, callee: NodeIndex, found: Declaration) -> bool {
        let name = declaration_name(self.db, found);
        // A type's member, `Counter.doubled`, is lost by its own name, an operator by `_`.
        let name = match name.rsplit_once('.') {
            Some((_, member)) => member,
            None if name.is_empty() => "_",
            None => name,
        };
        let (declaring, own) = (found.file(self.db), self.scope_at(callee).file);
        let is_bare = self.view.kind(callee) == NodeKind::Identifier;
        name_lost(self.db, declaring, name) || is_bare && declaring != own && name_lost(self.db, own, name)
    }

    /// The first argument that is a function's name.
    fn argument_naming_function(&self, arguments: &[FoldRef]) -> Option<NodeIndex> {
        let mut nodes = arguments.iter().filter_map(|&argument| self.node_named(argument));
        nodes.find(|&node| self.functions_named_by(node).is_some())
    }

    /// Whether the candidates that fit differ only in the types they take for functions' names, so that nothing P2
    /// brings, a literal's class or the expected type, decides between them.
    fn only_function_names_undecided(
        &self,
        candidates: &[Candidate],
        fits: &[Fit],
        has_receiver: bool,
        arguments: &[FoldRef],
        expected: Option<Type>,
    ) -> bool {
        let functions: Vec<FunctionSignature> = fits
            .iter()
            .filter_map(|fit| {
                let declared = candidates[fit.candidate].signature.function()?;
                Some(function_substitute(self.db, declared, &fit.arguments))
            })
            .collect();
        let Some((compared, others)) = functions.split_first() else { return false };
        if expected.is_some() && others.iter().any(|other| other.result != compared.result) {
            return false;
        }
        let receiver_count = usize::from(has_receiver);
        arguments.iter().enumerate().all(|(index, &argument)| {
            let position = index + receiver_count;
            let is_same = others.iter().all(|other| other.parameters[position] == compared.parameters[position]);
            is_same || self.argument_naming_function(&[argument]).is_some()
        })
    }

    /// Whether each argument that is a function's name stands where a candidate that fits wants a function.
    fn function_names_fit(
        &self,
        candidates: &[Candidate],
        fit: &Fit,
        has_receiver: bool,
        arguments: &[FoldRef],
    ) -> bool {
        let Some(declared) = candidates[fit.candidate].signature.function() else { return false };
        let function = function_substitute(self.db, declared, &fit.arguments);
        let parameters = function.parameters.iter().skip(usize::from(has_receiver));
        arguments.iter().zip(parameters).all(|(&argument, parameter)| {
            self.argument_naming_function(&[argument]).is_none() || parameter.as_function(self.db).is_some()
        })
    }

    /// What an argument is, for an error: its type, or that it has none of its own.
    fn argument_shown(&self, value: Option<u32>, argument: FoldRef) -> String {
        if let Some(given) = self.argument_type(value, argument) {
            return format!("`{}`", self.name(given));
        }
        match self.argument_naming_function(&[argument]) {
            Some(named) => format!("the function `{}`", self.member_name(named).0),
            None => "a literal".to_owned(),
        }
    }

    /// Reports a call that several overloads take, with a function's name among its arguments, R-313.
    fn overloads_undecided_report(&mut self, named: NodeIndex, overload_count: usize, call_span: Span) -> u32 {
        let (name, name_span) = self.member_name(named);
        let message =
            format!("{overload_count} overloads take this call, and the function `{name}` takes no part in the choice");
        let error = Diagnostic::error(Code::OverloadAmbiguous, message)
            .with_primary(call_span, "called here")
            .with_secondary(name_span, "a function's name")
            .with_help(format!("give it a type first, `let chosen: fn(...) -> ... = {name};`"));
        self.body.diagnostics.push(error);
        self.error_expression()
    }

    /// Whether a node writes a type: a type's name, its constructor over arguments, or either beside `*`, `?` or `[n]`.
    pub(super) fn names_type(&self, node: NodeIndex) -> bool {
        match self.view.kind(node) {
            NodeKind::Identifier => {
                if self.local_find(node).is_some() {
                    return false;
                }
                if let Some(parameter) = self.parameter_find(node) {
                    return parameter.kind == CompileTimeKind::Type;
                }
                match name_find(self.db, self.scope_at(node), self.view.token_text(node)) {
                    Found::Scalar(_) | Found::Lanes(_) => true,
                    Found::Declarations(named) => is_type_declaration(self.db, named.first()),
                    Found::Scope(_) | Found::Mark(_) | Found::Private(_) | Found::Nothing { .. } => false,
                }
            }
            NodeKind::Member => self.type_argument_find(node).is_some(),
            NodeKind::Call | NodeKind::Index => {
                self.view.slot(node, 0).is_some_and(|constructor| self.names_type(constructor))
            }
            NodeKind::Mut => self.view.slot(node, 0).is_some_and(|pointee| self.names_type(pointee)),
            NodeKind::Chain => {
                let children = self.view.children(node);
                // Neighbouring operators are one token, `?*T`.
                let is_prefix =
                    |&child: &NodeIndex| self.view.token_text(child).bytes().all(|symbol| b"*?".contains(&symbol));
                let written = children.split_last().filter(|(_, before)| before.iter().all(is_prefix));
                written.is_some_and(|(last, _)| self.names_type(*last))
            }
            _ => false,
        }
    }

    /// The arguments of a call that chose no function, each checked alone so its own mistakes are reported once: a
    /// value by itself, a literal only when its text is malformed, since its type was the call's to give, a `.{ ... }`'s
    /// and a `.name`'s with it. `ends` says whether the function meant may return `noreturn`, so the path's missing
    /// `return` is no second mistake, R-380.
    pub(super) fn arguments_alone(&mut self, arguments: &[NodeIndex], ends: bool) -> u32 {
        for &argument in arguments {
            // A type is an argument like any other, for a parameter the call did not find.
            if !self.names_type(argument) {
                self.fold_alone(FoldRef::syntax(argument));
            }
        }
        if ends {
            self.path_refused();
        }
        self.error_expression()
    }

    /// The arguments of a function that has parameters in error, whose own arguments are not checked: what stands there
    /// may be right.
    fn arguments_of_error_check(
        &mut self,
        function: &FunctionSignature,
        has_receiver: bool,
        arguments: &[FoldRef],
    ) -> u32 {
        for (index, &argument) in arguments.iter().enumerate() {
            let parameter = function.parameters.get(index + usize::from(has_receiver));
            if parameter != Some(&Type::ERROR) {
                self.fold_alone(argument);
            }
        }
        self.error_expression()
    }

    /// `arguments_alone` of operands.
    fn folds_alone(&mut self, arguments: &[FoldRef]) -> u32 {
        for &argument in arguments {
            if !self.node_named(argument).is_some_and(|node| self.names_type(node)) {
                self.fold_alone(argument);
            }
        }
        self.error_expression()
    }

    fn fold_alone(&mut self, argument: FoldRef) {
        if !self.is_literal(argument) {
            self.fold_check(argument, Some(Type::ERROR));
        } else {
            self.literal_refused(argument);
        }
    }

    /// Whether an argument is a literal whose text is malformed, which is then reported.
    fn literal_refused(&mut self, argument: FoldRef) -> bool {
        let is_malformed = self.is_literal(argument) && !self.literal_reads(argument);
        if is_malformed {
            self.literal_check(argument, Some(Type::ERROR));
        }
        is_malformed
    }

    /// A call of the one overload whose parameters take the arguments, R-186: each value of its parameter's type,
    /// each literal of a type it fits. Every value is checked once, into the body, before the choice; the literals
    /// take the chosen parameters' types after it.
    pub(super) fn overload_call(
        &mut self,
        candidates: &[Candidate],
        arguments: &[NodeIndex],
        callee: NodeIndex,
        site: u32,
    ) -> u32 {
        // The choice by an argument that only its parameter gives a type is R-282's, P2's.
        if arguments.iter().any(|&argument| self.takes_its_type(argument)) {
            self.arguments_alone(arguments, false);
            return self.value_waits("P2");
        }
        let values: Vec<Option<u32>> = arguments
            .iter()
            .map(|&argument| (!self.is_literal(argument)).then(|| self.expression_check(argument, None)))
            .collect();
        let literals_read =
            arguments.iter().all(|&argument| !self.is_literal(argument) || self.literal_reads(argument));
        let value_wrong = values.iter().flatten().any(|&value| self.type_of(value).is_error());
        if !literals_read || value_wrong {
            for (&argument, value) in arguments.iter().zip(&values) {
                if value.is_none() && !self.literal_reads(argument) {
                    self.literal_check(argument, value_wrong.then_some(Type::ERROR));
                }
            }
            return self.error_expression();
        }
        let mut fitting: Vec<&Candidate> = candidates
            .iter()
            .filter(|candidate| self.values_pass(candidate, &values, arguments) == Some(Passing::Exact))
            .collect();
        // One whose clause fails is no candidate, R-186, and the error where no other could take the arguments: none by
        // a conversion and none that a syntax error lost.
        let mut refused = None;
        fitting.retain(|candidate| {
            let missed = self.clause_missed(Instance::of(self.db, candidate.declaration), &candidate.signature);
            let is_met = missed.is_none();
            refused = refused.take().or(missed.map(|missed| (candidate.declaration, missed)));
            is_met
        });
        let another_converts = || {
            candidates.iter().any(|candidate| {
                self.values_pass(candidate, &values, arguments).is_some_and(|passing| passing != Passing::Exact)
            })
        };
        if let Some((declaration, missed)) = refused
            && fitting.is_empty()
            && !another_converts()
            && !self.overload_lost(callee, declaration)
        {
            self.requirement_report(declaration, missed, self.callee_span(callee));
            return self.error_expression();
        }
        let (chosen, more) = (fitting.first().copied(), fitting.len().saturating_sub(1));
        match (chosen, more) {
            (Some(candidate), 0) => {
                let Some(function) = candidate.signature.function() else { return self.error_expression() };
                self.seen_at(callee).uses(self.callee_span(callee), Target::Declaration(candidate.declaration));
                let checked: Vec<u32> = arguments
                    .iter()
                    .zip(&values)
                    .zip(&function.parameters)
                    .map(|((&argument, value), &parameter)| match value {
                        Some(value) => *value,
                        None => self.literal_check(argument, Some(parameter)),
                    })
                    .collect();
                self.call_push(Instance::of(self.db, candidate.declaration), function, &checked, site)
            }
            (None, _) if candidates.first().is_some_and(|first| self.overload_lost(callee, first.declaration)) => {
                self.path_ended = true;
                self.error_expression()
            }
            // A candidate that takes the arguments once a value converts into its parameter is R-282's choice, P2's.
            (None, _)
                if candidates.iter().any(|candidate| self.values_pass(candidate, &values, arguments).is_some()) =>
            {
                harness::not_supported("P2")
            }
            (None, _) => {
                let given: Vec<String> = values
                    .iter()
                    .map(|value| value.map_or("a literal".to_owned(), |value| self.name(self.type_of(value))))
                    .collect();
                let message = format!("no overload of this function takes ({})", given.join(", "));
                let span = self.callee_span(callee);
                self.error(Code::ArgumentsInvalid, message, span, "called here");
                self.error_expression()
            }
            // Several fit only through a literal's class, R-261, or only the result type could decide between
            // them: R-186's choice among parameter overloads, P2's.
            (Some(_), _) => harness::not_supported("P2"),
        }
    }

    /// How the values of a call pass to a function that is not generic, `None` where one does not or a literal does not
    /// fit its parameter.
    fn values_pass(&self, candidate: &Candidate, values: &[Option<u32>], arguments: &[NodeIndex]) -> Option<Passing> {
        let function = candidate.signature.function()?;
        if function.parameters.len() != arguments.len() {
            return None;
        }
        let mut passing = Passing::Exact;
        for ((&parameter, value), &node) in function.parameters.iter().zip(values).zip(arguments) {
            match value {
                Some(value) => {
                    let value_passing = self.value_bind(parameter, self.type_of(*value), &mut Vec::new())?;
                    passing = passing.max(value_passing);
                }
                None if self.literal_fits(node, parameter) => {}
                None if self.untyped_argument_converts(FoldRef::syntax(node), parameter) => {
                    passing = Passing::Converted;
                }
                None => return None,
            }
        }
        Some(passing)
    }

    pub(super) fn callee_span(&self, callee: NodeIndex) -> Span {
        match self.view.kind(callee) {
            NodeKind::Member => self.member_name(callee).1,
            NodeKind::Paren => {
                self.view.slot(callee, 0).map_or(self.view.span(callee), |inner| self.callee_span(inner))
            }
            _ => self.view.token_span(callee),
        }
    }

    /// The call of a chosen function over its checked arguments, an intrinsic's row or a call, whose own checks trap
    /// at the copy's byte `site`, R-121.
    pub(super) fn call_push(
        &mut self,
        instance: Instance,
        function: &FunctionSignature,
        checked: &[u32],
        site: u32,
    ) -> u32 {
        // A shape's requirement is called through a type that meets it alone.
        if function.implementation == Implementation::Requirement {
            harness::not_supported("P5");
        }
        if function.implementation == Implementation::Missing
            || checked.iter().any(|&argument| self.body.expressions[argument as usize] == Expression::Error)
        {
            return self.error_expression();
        }
        let start = self.body.arguments.len() as u32;
        self.body.arguments.extend_from_slice(checked);
        let arguments = [start, self.body.arguments.len() as u32];
        if let Implementation::Intrinsic(intrinsic) = function.implementation {
            return self.push_at(Expression::Intrinsic { intrinsic, arguments }, function.result, site);
        }
        let callee = self.callee_index(instance);
        let called = self.push_at(Expression::Call { callee, arguments }, function.result, site);
        if matches!(function.implementation, Implementation::CImport { .. }) {
            return self.c_result_push(called, site);
        }
        called
    }

    /// The index of a function or constant among those the body names, added at its first use.
    pub(super) fn callee_index(&mut self, instance: Instance) -> u32 {
        let next = self.body.callees.len() as u32;
        let callee = *self.callee_indices.entry(instance_index(instance)).or_insert(next);
        if callee == next {
            self.body.callees.push(instance);
        }
        callee
    }

    /// The call of an operator or conversion declaration, written at `span`, over its checked operands.
    pub(super) fn operator_call(&mut self, declaration: Declaration, operands: &[u32], span: Span, site: u32) -> u32 {
        let instance = Instance::of(self.db, declaration);
        let signature = queries::declaration_signature(self.db, declaration);
        if let Some(missed) = self.clause_missed(instance, &signature) {
            self.requirement_report(declaration, missed, span);
            return self.error_expression();
        }
        // Its instance takes no arguments, so the instance's signature is the declaration's own.
        match signature.function() {
            Some(function) => self.call_push(instance, function, operands, site),
            None => self.error_expression(),
        }
    }
}
