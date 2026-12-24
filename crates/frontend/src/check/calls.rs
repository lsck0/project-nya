//! Functions and calls: what a callee names, the choice of an overload, R-186, and the call itself. The item "functions
//! and calls" of P1a is this file's.

use std::sync::Arc;

use harness::intern::NameId;

use super::clauses::{Missed, open_requirement_missed, requirement_missed};
use super::generics::{Members, function_substitute, instance_function, is_parameter_around, members_of, pattern_name};
use super::names::{Found, name_find, path_names, path_texts, path_walk};
use super::operators::attached_find;
use super::places::is_malformed_number;
use super::union_conversions::wrap_plans_find;
use super::values::is_cyclic;
use super::{
    BodyChecker, Db, Expression, FunctionSignature, Implementation, Owner, Signature, SignatureKind, Type, TypeKey,
    declaration_kind, declaration_span, name_lost, prelude, prelude_broken,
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
    declaration: Declaration,
    signature: Arc<Signature>,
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

/// A candidate that takes a call's arguments: its own compile time arguments, and whether each value stands exactly,
/// no `*mut T` as a `*T`, R-282.
struct Fit {
    candidate: usize,
    arguments: Vec<Type>,
    exact: bool,
    form: ReceiverForm,
}

/// The arguments of a call: the types it gives, and what it gives at run time.
struct CallArguments {
    types: Vec<Type>,
    values: Vec<FoldRef>,
}

/// Why a candidate does not take a call's arguments.
enum Misfit {
    Count,
    /// An argument that its parameter does not take, by its index.
    Argument(usize),
    Requirement(Missed),
}

impl BodyChecker<'_> {
    /// A callee that names no function, a value: an error unless its type is a function's, whose call is P3's, R-263.
    fn callee_value_check(&mut self, callee: NodeIndex) -> Callees {
        let checked = self.expression_check(callee, None);
        let found = self.type_of(checked);
        if found.as_function(self.db).is_some() {
            self.value_waits("P3");
            return Callees::Unknown;
        }
        if !found.is_error() {
            let message = format!("a value of type `{}` is no function", self.name(found));
            self.error(Code::KindWrong, message, self.view.span(callee), "called here");
            return Callees::NoFunction;
        }
        Callees::Unknown
    }

    /// The functions a callee names: `name` or `scope.name`.
    /// Only a function's name is called before P3, which brings function values, R-263.
    pub(super) fn callees_find(&mut self, callee: NodeIndex) -> Callees {
        let (found, name, span) = match self.view.kind(callee) {
            NodeKind::Identifier => {
                let name = self.view.token_text(callee);
                if self.local_find(callee).is_some() {
                    return self.callee_value_check(callee);
                }
                let span = self.view.token_span(callee);
                (self.name_resolve(callee), name, span)
            }
            NodeKind::Member => {
                let Some(object) = self.view.slot(callee, 0) else { return Callees::Unknown };
                let (name, span) = self.member_name(callee);
                match self.member_named(callee) {
                    Some(Found::Nothing { silent: false }) if self.names_variant(callee) => {
                        self.value_waits("P3");
                        return Callees::Unknown;
                    }
                    // A name its scope does not hold may be one that this file attaches.
                    Some(Found::Nothing { silent: false }) | None if self.names_type(object) => {
                        let attached = self.type_functions(object, name);
                        if attached.is_empty() && self.names_variant(callee) {
                            self.value_waits("P3");
                            return Callees::Unknown;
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
                let functions: Vec<Declaration> = named
                    .entries()
                    .filter(|entry| entry.kind == DeclarationKind::Function)
                    .map(|entry| entry.declaration)
                    .collect();
                if functions.is_empty() && named.entries().any(|entry| entry.faulty) {
                    return Callees::Unknown;
                }
                if functions.is_empty() {
                    self.error(Code::KindWrong, format!("`{name}` is no function"), span, "called here");
                    return Callees::NoFunction;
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

    /// The functions attached to the type a node names, `Range.walk` or `u8.offset`; none for any other node.
    fn type_functions(&self, object: NodeIndex, name: &str) -> Vec<Declaration> {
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
    fn candidates_of(&self, declarations: impl Iterator<Item = Declaration>) -> Vec<Candidate> {
        let mut candidates: Vec<Candidate> = Vec::new();
        for declaration in declarations {
            let signature = queries::declaration_signature(self.db, declaration);
            let told = |signature: &Signature| {
                let function = signature.function()?;
                let types = signature.type_arguments.clone();
                Some((types, function.parameters.clone(), function.result, signature.requirements.clone()))
            };
            let own = told(&signature);
            if own.is_none() || !candidates.iter().any(|earlier| told(&earlier.signature) == own) {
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

    /// Whether a function attached under `name` takes the receiver's type, so its family is the receiver's.
    pub(super) fn receiver_has(&self, receiver: Receiver, name: &str) -> bool {
        let base = self.receiver_base(receiver);
        self.receiver_candidates(receiver, name).iter().any(|candidate| {
            let first = candidate.signature.function().and_then(|function| function.parameters.first().copied());
            let mut bound = vec![None; candidate.signature.parameters.len()];
            first.is_none_or(|first| self.receiver_form(first).1.bind(self.db, base, &mut bound))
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

    /// Whether a value of `given` stands where the pattern `parameter` is wanted, exactly, as R-283 narrows it or as the
    /// payload of an `@implicit` variant, R-120, `None` when it does not; binds the parameters it names.
    fn value_bind(&self, parameter: Type, given: Type, bound: &mut Vec<Option<Type>>) -> Option<bool> {
        let narrowed = given.narrowed(self.db);
        for (given, exact) in [Some((given, true)), narrowed.map(|narrowed| (narrowed, false))].into_iter().flatten() {
            let mut tried = bound.clone();
            if parameter.bind(self.db, given, &mut tried) {
                *bound = tried;
                return Some(exact);
            }
        }
        if given.is_never(self.db) {
            return Some(true);
        }
        if !parameter.is_generic(self.db) {
            return self.conversions.converts(self.db, given, parameter).then_some(false);
        }
        // `T.Item` binds nothing, so it is a type like any other once `T` is known.
        let is_member = |part: &Type| matches!(part.key(self.db), TypeKey::Member { .. });
        if parameter.all_parts(self.db).iter().any(is_member) {
            let known = parameter.substitute_bound(self.db, bound);
            // The clauses say which type lacks the `Item`.
            if known.holds_error(self.db) {
                return Some(false);
            }
            if !known.is_generic(self.db) {
                return self.conversions.converts(self.db, given, known).then_some(false);
            }
        }
        let mut bindings = self.implicit_bindings(parameter, given, bound);
        if bindings.len() != 1 {
            return None;
        }
        *bound = bindings.pop()?.arguments;
        Some(false)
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
    ) -> Result<(Vec<Type>, bool, ReceiverForm), Misfit> {
        let Given { types, nodes, values } = given;
        let signature = &candidate.signature;
        let Some(function) = signature.function() else { return Err(Misfit::Count) };
        let mut bound: Vec<Option<Type>> = vec![None; signature.parameters.len()];
        for (argument, &written) in signature.type_arguments.iter().zip(types) {
            bound[argument.parameter as usize] = Some(written);
        }
        let mut parameters = function.parameters.as_slice();
        let (mut exact, mut form) = (true, ReceiverForm::Value);
        if let Some(receiver) = receiver {
            let Some((&first, rest)) = parameters.split_first() else { return Err(Misfit::Count) };
            parameters = rest;
            let written = self.receiver_type(receiver);
            let (base, reads_only) = match written.pointee(self.db) {
                Some((pointee, mutable)) => (pointee, !mutable),
                None => (written, false),
            };
            let (taken, pattern) = self.receiver_form(first);
            form = taken;
            let fits = match form {
                ReceiverForm::Pointer { mutable: true } if reads_only => false,
                ReceiverForm::Pointer { .. } => pattern.bind(self.db, base, &mut bound),
                ReceiverForm::Value => self.value_bind(pattern, base, &mut bound).is_some(),
            };
            if !fits {
                return Err(Misfit::Argument(0));
            }
        }
        if parameters.len() != nodes.len() {
            return Err(Misfit::Count);
        }
        let shift = usize::from(receiver.is_some());
        let each = || parameters.iter().copied().zip(values).zip(nodes).enumerate();
        for (index, ((parameter, value), _)) in each() {
            if let Some(value) = value {
                match self.value_bind(parameter, self.type_of(*value), &mut bound) {
                    Some(exactly) => exact &= exactly,
                    None => return Err(Misfit::Argument(index + shift)),
                }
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
                && let Some(slot @ None) = bound.get_mut(*index as usize)
            {
                *slot = self.literal_default(node);
            }
        }
        // A parameter that no argument binds, a literal's or a result's alone, is R-282's hole, P2's.
        let Some(arguments) = bound.into_iter().collect::<Option<Vec<Type>>>() else { harness::not_supported("P2") };
        for (index, ((parameter, value), &node)) in each() {
            if value.is_none() && !self.untyped_argument_converts(node, parameter.substitute(self.db, &arguments)) {
                return Err(Misfit::Argument(index + shift));
            }
        }
        let clause_file = candidate.declaration.file(self.db);
        let files = [self.scope.file, clause_file];
        let missed = requirement_missed(self.db, files, &signature.requirements, &arguments)
            .or_else(|| open_requirement_missed(self.db, files, function, &arguments));
        match missed {
            Some(missed) => Err(Misfit::Requirement(missed)),
            None => Ok((arguments, exact, form)),
        }
    }

    /// Whether an argument without a type of its own becomes the parameter's type, as it is or in an `@implicit` variant,
    /// R-120.
    fn untyped_argument_converts(&self, argument: FoldRef, parameter: Type) -> bool {
        !wrap_plans_find(self.db, parameter, &|candidate| self.untyped_fits(argument, candidate)).is_empty()
    }

    /// Whether an argument without a type of its own may take one: a literal by R-261, a boolean by R-115, and `.{ ... }`
    /// or `.name` any declared type and any union written in place, whose own check follows.
    fn untyped_fits(&self, argument: FoldRef, parameter: Type) -> bool {
        // A parameter typed `T.Item` whose `T` attaches none, which the clauses report.
        if parameter.is_error() {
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

    /// Whether an argument takes its type from its place, so it is checked after the candidate is chosen.
    fn is_untyped_argument(&self, argument: FoldRef) -> bool {
        let takes_type = |node| self.takes_its_type(node) || self.view.kind(node) == NodeKind::Boolean;
        self.is_literal(argument) || self.node_named(argument).is_some_and(takes_type)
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
            harness::not_supported("P3");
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
    /// checked once, before the choice, and each untyped argument into its parameter's type after it.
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
        let values: Vec<Option<u32>> = arguments
            .iter()
            .map(|&argument| (!self.is_untyped_argument(argument)).then(|| self.fold_check(argument, None)))
            .collect();
        let mut failed = values.iter().flatten().any(|&value| self.type_of(value).is_error());
        for &argument in arguments {
            failed |= self.literal_refused(argument);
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
                Ok((arguments, exact, form)) => fits.push(Fit { candidate: index, arguments, exact, form }),
                Err(misfit) => misfits.push(misfit),
            }
        }
        if fits.iter().any(|fit| fit.exact) {
            fits.retain(|fit| fit.exact);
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
                    Misfit::Count | Misfit::Requirement(_) => false,
                };
                let is_lost = || {
                    candidates.first().is_some_and(|candidate| self.overload_lost(site.named, candidate.declaration))
                };
                if !candidates.iter().zip(&misfits).any(is_unknown) && !is_lost() {
                    self.misfit_report(candidates, &misfits, first, values, arguments, site.span);
                }
                return self.error_expression();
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
                None => self.fold_check(argument, Some(parameter)),
            });
        }
        self.seen_at(site.named).uses(site.span, Target::Declaration(candidate.declaration));
        let instance = Instance::new(self.db, candidate.declaration, fit.arguments.clone());
        self.call_push(instance, &function, checked, site.trap)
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
        let given = |checker: &Self, value: &Option<u32>| match value {
            Some(value) => format!("`{}`", checker.name(checker.type_of(*value))),
            None => "a literal".to_owned(),
        };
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
                    let wanted = pattern_name(self.db, function.parameters[*index], &candidate.signature.parameters);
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
                            (given(self, &values[position]), self.fold_span(arguments[position]))
                        }
                    };
                    let value = index.checked_sub(shift).and_then(|position| values[position]);
                    match value.and_then(|value| self.ambiguous_binding(candidate, *index, value)) {
                        Some(message) => (Code::OverloadAmbiguous, message, at),
                        None => (Code::TypeMismatch, format!("expected `{wanted}`, found {found}"), at),
                    }
                }
                Misfit::Requirement(missed) => {
                    let named = match queries::declaration_name(self.db, candidate.declaration) {
                        "" => "this operator".to_owned(),
                        named => format!("`{named}`"),
                    };
                    (Code::ArgumentsInvalid, format!("{named} {}", missed.message), span)
                }
            };
            let error = Diagnostic::error(code, message).with_primary(at, "called here");
            let help = match misfit {
                Misfit::Requirement(missed) => missed.help.clone(),
                Misfit::Count | Misfit::Argument(_) => None,
            };
            self.body.diagnostics.push(match help {
                Some(help) => error.with_help(help),
                None => error,
            });
            return;
        }
        let given: Vec<String> = values.iter().map(|value| given(self, value)).collect();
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
        let operands: Vec<FoldRef> = arguments.iter().copied().map(FoldRef::syntax).collect();
        let functions = match self.callees_find(callee) {
            Callees::Functions(functions) => functions,
            Callees::Method(receiver) => {
                let (name, span) = self.member_name(callee);
                // A `mut` place picks the writing one of a pair, R-194.
                let writing = self.is_writable(receiver.place);
                return self.attached_call(name, receiver, &operands, writing, span, span.start);
            }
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
        let mut signatures: Vec<(Declaration, FunctionSignature)> = Vec::with_capacity(candidates.len());
        for candidate in &candidates {
            let Some(function) = candidate.signature.function() else {
                // A macro still called here is a constant of the body, the prelude's, or one whose error is given.
                if queries::is_macro(self.db, candidate.declaration) && !self.view.is_incomplete() {
                    self.value_waits("P5");
                }
                return self.arguments_alone(arguments, true);
            };
            signatures.push((candidate.declaration, function.clone()));
        }
        let reported = self.body.diagnostics.len();
        let is_generic = candidates.iter().any(|candidate| !candidate.signature.parameters.is_empty());
        let called = match signatures.as_slice() {
            _ if is_generic => self.candidates_call(&candidates, None, &operands, expected, site),
            [(declaration, function)] => self.function_call(*declaration, function, arguments, site),
            _ => self.overload_call(&signatures, arguments, callee, site.trap),
        };
        // A call of `noreturn` ends the path whatever its arguments are, so a wrong one misses no `return`, R-380. With
        // no overload chosen, one of `noreturn` may have been meant.
        let mut never = signatures.iter().map(|(_, function)| function.result.is_never(self.db));
        let ends = if self.type_of(called).is_error() { never.any(|never| never) } else { never.all(|never| never) };
        if ends && self.body.diagnostics.len() > reported {
            self.path_refused();
        }
        self.path_ended |= ends;
        called
    }

    /// A call of the one function its callee names, each argument checked into its parameter's type.
    fn function_call(
        &mut self,
        declaration: Declaration,
        function: &FunctionSignature,
        arguments: &[NodeIndex],
        site: CallSite,
    ) -> u32 {
        self.seen_at(site.named).uses(site.span, Target::Declaration(declaration));
        if self.seen.is_recording() {
            // A call being written may lack arguments still, and is then checked without its parameters' types.
            for (&argument, &parameter) in arguments.iter().zip(&function.parameters) {
                self.wanted_record(argument, Some(parameter));
            }
        }
        if function.parameters.len() != arguments.len() {
            if self.overload_lost(site.named, declaration) {
                return self.arguments_alone(arguments, true);
            }
            let message =
                format!("this function takes {} arguments, given {}", function.parameters.len(), arguments.len());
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
        self.call_push(Instance::of(self.db, declaration), function, checked, site.trap)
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

    /// Whether a node writes a type: a type's name, its constructor over arguments, or either beside `*`, `?` or `[n]`.
    pub(super) fn names_type(&self, node: NodeIndex) -> bool {
        match self.view.kind(node) {
            NodeKind::Identifier => {
                if self.local_find(node).is_some() {
                    return false;
                }
                if let Some((_, is_value)) = self.parameter_find(node) {
                    return !is_value;
                }
                match name_find(self.db, self.scope_at(node), self.view.token_text(node)) {
                    Found::Scalar(_) | Found::Lanes(_) => true,
                    Found::Declarations(named) => {
                        declaration_kind(self.db, named.first()) == Some(DeclarationKind::Type)
                    }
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

    /// Whether each argument becomes the type of its parameter, by a conversion where it has another.
    fn arguments_convert(&self, values: &[Option<u32>], nodes: &[NodeIndex], function: &FunctionSignature) -> bool {
        if function.parameters.len() != nodes.len() {
            return false;
        }
        for ((&parameter, value), &node) in function.parameters.iter().zip(values).zip(nodes) {
            let Some(value) = *value else {
                if !self.untyped_argument_converts(FoldRef::syntax(node), parameter) {
                    return false;
                }
                continue;
            };
            let value_type = self.type_of(value);
            if !value_type.passes_as(self.db, parameter) && !self.conversions.converts(self.db, value_type, parameter) {
                return false;
            }
        }
        true
    }

    /// A call of the one overload whose parameters take the arguments, R-186: each value of its parameter's type,
    /// each literal of a type it fits. Every value is checked once, into the body, before the choice; the literals
    /// take the chosen parameters' types after it.
    pub(super) fn overload_call(
        &mut self,
        signatures: &[(Declaration, FunctionSignature)],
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
        let fits = |checker: &Self, function: &FunctionSignature| {
            function.parameters.len() == arguments.len()
                && function.parameters.iter().zip(&values).zip(arguments).all(
                    |((&parameter, value), &node)| match value {
                        Some(value) => checker.type_of(*value) == parameter,
                        None => checker.literal_fits(node, parameter),
                    },
                )
        };
        let mut fitting = signatures.iter().filter(|(_, function)| fits(self, function));
        let (chosen, more) = (fitting.next(), fitting.count());
        match (chosen, more) {
            (Some((declaration, function)), 0) => {
                self.seen_at(callee).uses(self.callee_span(callee), Target::Declaration(*declaration));
                let checked: Vec<u32> = arguments
                    .iter()
                    .zip(&values)
                    .zip(&function.parameters)
                    .map(|((&argument, value), &parameter)| match value {
                        Some(value) => *value,
                        None => self.literal_check(argument, Some(parameter)),
                    })
                    .collect();
                self.call_push(Instance::of(self.db, *declaration), function, checked, site)
            }
            (None, _) if signatures.first().is_some_and(|(found, _)| self.overload_lost(callee, *found)) => {
                self.path_ended = true;
                self.error_expression()
            }
            // A candidate that takes the arguments once a value converts into its parameter is R-282's choice, P2's.
            (None, _)
                if signatures.iter().any(|(_, function)| self.arguments_convert(&values, arguments, function)) =>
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
        checked: Vec<u32>,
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
        self.body.arguments.extend(checked);
        let arguments = [start, self.body.arguments.len() as u32];
        if let Implementation::Intrinsic(intrinsic) = function.implementation {
            return self.push_at(Expression::Intrinsic { intrinsic, arguments }, function.result, site);
        }
        let callee = self.callee_index(instance);
        self.push_at(Expression::Call { callee, arguments }, function.result, site)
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

    /// The call of an operator or conversion declaration over its checked operands.
    pub(super) fn operator_call(&mut self, declaration: Declaration, operands: Vec<u32>, site: u32) -> u32 {
        let instance = Instance::of(self.db, declaration);
        match instance_function(self.db, instance) {
            Some(function) => self.call_push(instance, &function, operands, site),
            None => self.error_expression(),
        }
    }
}
