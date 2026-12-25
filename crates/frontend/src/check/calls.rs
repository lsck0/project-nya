//! Functions and calls: what a callee names, the functions a call may mean, R-186, and the call itself. The item
//! "functions and calls" of P1a is this file's. For the checker of a body, whose entry is `call_operand`:
//!
//! 1. `callees_find` finds what the callee names: functions, what is attached to a receiver's type, or a value.
//! 2. `attached_operand` collects the candidates of a method's call and passes the receiver first.
//! 3. `candidate_fits` says whether one candidate takes the arguments, and binds its compile time parameters by them.
//! 4. `candidates_call` reads the arguments of a call with a choice as a use, which `use_check` of `uses.rs` decides.
//! 5. `none_fits_report` says why no candidate takes a use, where none does.
//! 6. `function_call` checks the arguments of a call without a choice, each into its parameter's type.
//! 7. `call_push` writes the call as a row.

use std::sync::Arc;

use harness::intern::NameId;

use super::clauses::{Missed, open_requirement_missed, requirement_missed};
use super::generics::{CompileTimeKind, Members, function_substitute, is_parameter_around, members_of, pattern_name};
use super::integers::Operand;
use super::names::{Found, name_find, path_names, path_texts, path_walk, type_member};
use super::operators::{
    attached_find, attached_in, is_operator_name, operator_key, operator_shown, struct_fields_named,
};
use super::patterns::variant_index;
use super::places::{Indexed, is_malformed_number};
use super::signatures::{constant_named_type, is_type_declaration, names_function_type};
use super::union_conversions::wrap_plans_find;
use super::uses::{Argument, CallSite, Fit, GivenTypes, Passing, Use, UseForm};
use super::values::is_cyclic;
use super::{
    BodyChecker, Db, Expression, FieldSignature, FunctionSignature, Implementation, Owner, Place, Signature,
    SignatureKind, Type, TypeKey, declaration_kind, declaration_name_span, declaration_span, name_lost, prelude,
    prelude_broken,
};
use crate::database::{
    self as queries, Declaration, DeclarationKind, Instance, SourceFile, declaration_name, instance_index, name_text,
};
use crate::diagnostic::{Code, Diagnostic, Label, Span};
use crate::lang::Scalar;
use crate::precedence::FoldRef;
use crate::query::Target;
use crate::syntax::{NodeIndex, NodeKind};

/// Whether a name is one of an operator behind its operand, `_!`, and not an index's.
pub(super) fn is_postfix_operator(name: &str) -> bool {
    let symbol = name.strip_prefix('_').unwrap_or_default();
    !symbol.is_empty() && !symbol.contains(['[', '_']) && !symbol.starts_with(|first: char| first.is_alphanumeric())
}

/// What a callee names: functions to choose among, a function no declaration tells of, or, once reported, what is none.
pub(super) enum Callees {
    Functions(Vec<Declaration>),
    /// `object.name`, a call of what is attached to the object's type, R-185.
    Method(Receiver),
    /// The same call on an object that waits itself, a use of `BodyChecker::uses`.
    WaitingMethod {
        waiting: u32,
        object: NodeIndex,
    },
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

/// A function that may be called, with its signature.
pub(super) struct Candidate {
    pub(super) declaration: Declaration,
    pub(super) signature: Arc<Signature>,
}

impl Candidate {
    /// Whether it is a C function that takes further arguments behind its parameters, R-057.
    pub(super) fn is_variadic(&self) -> bool {
        let Some(function) = self.signature.function() else { return false };
        matches!(function.implementation, Implementation::CImport { is_variadic: true, .. })
    }

    /// Whether only the compiler or the interpreter runs it, so it has no address.
    pub(super) fn is_compile_time(&self) -> bool {
        matches!(self.signature.kind, SignatureKind::Primitive(_) | SignatureKind::TypeFunction)
    }

    /// What it is attached to, `None` for a function that is called by its scope's name.
    pub(super) fn owner(&self, db: Db<'_>) -> Option<Owner> {
        match &self.signature.kind {
            SignatureKind::Attached(attached) => Some(attached.owner),
            SignatureKind::Operator(operator) => Owner::of(db, operator.owner),
            _ => None,
        }
    }
}

/// An `@implicit` variant whose payload takes a value, and the compile time arguments bound with it.
struct ImplicitBinding {
    variant: NameId,
    arguments: Vec<Option<Type>>,
}
const _: () = assert!(size_of::<ImplicitBinding>() == 32);

/// The compile time arguments of a candidate known so far, and how the arguments that gave them pass.
struct Binding {
    bound: Vec<Option<Type>>,
    passing: Passing,
}

/// The arguments of a call: the types it gives, and what it gives at run time.
struct CallArguments {
    types: Vec<Type>,
    values: Vec<FoldRef>,
}

/// The first argument of a method's call or the operand of `(_[_])` or `(_!)`, before the choice, and whether its place demands the
/// writing one of a pair, R-278.
struct ReceiverTaken {
    argument: Argument,
    node: NodeIndex,
    writing: bool,
    /// The name of an operator behind its operand, `_!`, which passes as any operand does, R-192.
    operator: Option<String>,
}

/// Why a candidate does not take a use's arguments.
pub(super) enum Misfit {
    Count,
    /// An argument that its parameter does not take, by its index, a receiver's 0.
    Argument(usize),
    Requirement(Missed),
    Unbound(usize),
}

/// Why one of the candidates of a use, by its index, does not take the arguments.
pub(super) struct CandidateMisfit {
    pub(super) candidate: usize,
    pub(super) misfit: Misfit,
}

/// The choices of types that a generic candidate is tried with where several arguments may have several types.
const BINDINGS_MAX: usize = 1024;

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

    /// What `receiver.name` names: a field's value, or the functions attached to the receiver's type.
    fn receiver_callees(&mut self, receiver: Receiver, callee: NodeIndex, name: &str) -> Callees {
        if self.receiver_type(receiver).is_error() || is_malformed_number(name) {
            return Callees::Unknown;
        }
        if let Some(field) = self.field_value(callee, receiver.place) {
            return self.callee_with_value(field, callee);
        }
        Callees::Method(receiver)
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
                    None if self.view.kind(object) == NodeKind::Index => {
                        let start = self.body.expressions.len() as u32;
                        let writing = self.receivers_written.contains(&object);
                        let place = match self.index_operand(object, writing) {
                            Indexed::Waiting(waiting) if !self.waiting_candidates(waiting, name).is_empty() => {
                                return Callees::WaitingMethod { waiting, object };
                            }
                            Indexed::Waiting(waiting) => self.indexed_place(Indexed::Waiting(waiting)),
                            Indexed::Place(place) => place,
                        };
                        let reached = [start, self.body.expressions.len() as u32];
                        let receiver = Receiver { place, node: object, reached, writing };
                        return self.receiver_callees(receiver, callee, name);
                    }
                    None => {
                        let start = self.body.expressions.len() as u32;
                        let receiver = match self.object_operand(object) {
                            Some(Operand::Use(waiting)) if !self.waiting_candidates(waiting, name).is_empty() => {
                                return Callees::WaitingMethod { waiting, object };
                            }
                            Some(Operand::Use(waiting))
                                if !is_malformed_number(name)
                                    && self.is_attached_to_none(&self.uses[waiting as usize].results(), name) =>
                            {
                                self.attached_missing_report(name, &self.uses[waiting as usize].results(), span);
                                return Callees::NoFunction;
                            }
                            Some(operand) => {
                                let value = self.operand_place(operand, None);
                                let place = self.place_of(value);
                                let reached = [start, self.body.expressions.len() as u32];
                                Receiver { place, node: object, reached, writing: false }
                            }
                            None => self.receiver_reach(object, false),
                        };
                        return self.receiver_callees(receiver, callee, name);
                    }
                }
            }
            NodeKind::MemberOperator => match self.functions_named_by(callee) {
                Some(functions) => return Callees::Functions(functions),
                None => {
                    self.attached_operator_missing_report(callee);
                    return Callees::NoFunction;
                }
            },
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
    pub(super) fn attached_candidates(&self, owner: Owner, name: &str) -> Vec<Candidate> {
        self.attached_candidates_around(self.scope.file, owner, name)
    }

    /// `attached_candidates` of a use whose scope is the file `around`: a free operator that a template's quote writes
    /// is found where the template stands, R-271.
    pub(super) fn attached_candidates_around(&self, around: SourceFile, owner: Owner, name: &str) -> Vec<Candidate> {
        let found = attached_find(self.db, around, owner, name).into_iter();
        let mut candidates = self.candidates_of(found.map(|attached| attached.declaration));
        // A shape's requirement is called through a type that meets it alone.
        candidates.retain(|candidate| {
            candidate.signature.function().is_none_or(|function| function.implementation != Implementation::Requirement)
        });
        candidates
    }

    /// The functions with their signatures, those of one scope each once: no call tells a duplicate from the first,
    /// R-186, whose one error is the duplicate's own. Two scopes' are two, and a call that both take is ambiguous, R-222.
    pub(super) fn candidates_of(&self, declarations: impl Iterator<Item = Declaration>) -> Vec<Candidate> {
        let mut candidates: Vec<Candidate> = Vec::new();
        for declaration in declarations {
            let signature = queries::declaration_signature(self.db, declaration);
            // What tells two apart is compared in place, never copied out for each pair.
            let is_same = |earlier: &Signature| {
                let (Some(own), Some(other)) = (signature.function(), earlier.function()) else { return false };
                earlier.type_arguments == signature.type_arguments
                    && other.parameters == own.parameters
                    && other.result == own.result
                    && earlier.requirements == signature.requirements
            };
            let is_other = |earlier: &Candidate| {
                earlier.declaration.file(self.db) != declaration.file(self.db) || !is_same(&earlier.signature)
            };
            if signature.function().is_none() || candidates.iter().all(is_other) {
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
        self.pointee_or_self(self.receiver_type(receiver))
    }

    fn pointee_or_self(&self, written: Type) -> Type {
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
        self.method_candidates(self.receiver_base(receiver), name)
    }

    /// The functions a type has attached under a name that a receiver of it finds, R-185: one whose first parameter is of
    /// another type is associated with the type, and called through it alone.
    fn method_candidates(&self, base: Type, name: &str) -> Vec<Candidate> {
        let mut candidates = self.type_candidates(base, name);
        if !is_operator_name(name) {
            candidates.retain(|candidate| !self.is_associated(candidate));
        }
        candidates
    }

    /// Whether an attached function takes no value of its type first.
    fn is_associated(&self, candidate: &Candidate) -> bool {
        let Some(function) = candidate.signature.function() else { return false };
        let Some(&first) = function.parameters.first() else { return true };
        Owner::of(self.db, self.pointee_or_self(first)).is_some_and(|taken| Some(taken) != candidate.owner(self.db))
    }

    /// The functions a type has attached under a name.
    fn type_candidates(&self, written: Type, name: &str) -> Vec<Candidate> {
        let owner = Owner::of(self.db, written);
        owner.map(|owner| self.attached_candidates(owner, name)).unwrap_or_default()
    }

    /// Whether a syntax error could have lost a function attached to a receiver's type under a name.
    pub(super) fn attached_lost(&self, written: Type, name: &str) -> bool {
        let is_word = !name.starts_with('_') || name.bytes().all(|byte| byte == b'_' || byte.is_ascii_alphanumeric());
        let name = if is_word { name } else { "_" };
        let declaring = match Owner::of(self.db, self.pointee_or_self(written)) {
            Some(Owner::Declared(declared)) => Some(declared.file(self.db)),
            Some(Owner::Scalar(_) | Owner::Free) => prelude(self.db),
            None => None,
        };
        declaring.is_some_and(|file| name_lost(self.db, file, name)) || name_lost(self.db, self.scope.file, name)
    }

    /// The call of `from_residual` of the function's return type over a residual already read, `None`
    /// when no overload takes it, R-236. `node` is the expression it returns from, `span` its operator.
    pub(super) fn residual_convert_call(&mut self, residual: u32, node: NodeIndex, span: Span) -> Option<u32> {
        let site = CallSite { named: node, span, trap: span.start };
        let checked = Use {
            form: UseForm::Call,
            name: String::new(),
            candidates: self.type_candidates(self.result, "from_residual"),
            types: Vec::new(),
            nodes: vec![FoldRef::syntax(node)],
            arguments: vec![Argument::Value(residual)],
            site,
            writing: false,
            node: None,
            fits: Vec::new(),
        };
        let (given, expected) = ([vec![self.type_of(residual)]], Some(self.result));
        let takes = |index: usize| self.candidate_fits(&checked, index, &given, expected).is_ok();
        if !(0..checked.candidates.len()).any(takes) {
            return None;
        }
        let converted = self.use_check(checked, expected);
        Some(self.operand_place(converted, expected))
    }

    /// The member `name` of a receiver's type when it names a function type, a method whose body is missing.
    fn receiver_function_type(&self, written: Type, name: &str) -> Option<Declaration> {
        let (owner, _) = self.pointee_or_self(written).as_declared(self.db)?;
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
            let pattern = first.pointee(self.db).map_or(first, |(pointee, _)| pointee);
            pattern.bind(self.db, base, &mut bound)
        })
    }

    /// `object.name(arguments)`, `object[index]` or `object[index] = value`: a call of what the receiver's type has
    /// attached under `name`, its first argument the receiver, its address or what it points to, R-185. `writing` says
    /// that the call's place demands the writing one of a pair, R-278. An error stands at `span`, and a trap of the call
    /// at the byte `trap`.
    pub(super) fn attached_call(
        &mut self,
        name: &str,
        receiver: Receiver,
        arguments: &[FoldRef],
        writing: bool,
        span: Span,
        trap: u32,
    ) -> u32 {
        let site = CallSite { named: receiver.node, span, trap };
        let called = self.attached_operand(name, receiver, arguments, writing, None, site);
        self.operand_place(called, None)
    }

    /// `attached_call`, whose value may wait for its place.
    pub(super) fn attached_operand(
        &mut self,
        name: &str,
        receiver: Receiver,
        arguments: &[FoldRef],
        writing: bool,
        expected: Option<Type>,
        site: CallSite,
    ) -> Operand {
        let written = self.receiver_type(receiver);
        if written.is_error() {
            return Operand::Checked(self.folds_alone(arguments));
        }
        // A receiver that never returns leaves nothing to call.
        if written.is_never(self.db) {
            for &argument in arguments {
                let unreached = self.fold_check(argument, None);
                self.unreached.push(unreached);
            }
            return Operand::Checked(self.place_value(receiver.place));
        }
        let mut candidates = self.receiver_candidates(receiver, name);
        if is_postfix_operator(name) {
            candidates.extend(self.attached_candidates(Owner::Free, name));
        }
        if candidates.is_empty() {
            self.attached_missing_report(name, &[written], site.span);
            return Operand::Checked(self.folds_alone(arguments));
        }
        let operator = is_postfix_operator(name).then(|| name.to_owned());
        let receiver = ReceiverTaken { argument: Argument::Place(receiver), node: receiver.node, writing, operator };
        self.candidates_call(candidates, Some(receiver), arguments, expected, site)
    }

    /// A call of what each type that a waiting receiver may have has attached under `name`, whose receiver waits with it,
    /// R-282.
    pub(super) fn waiting_receiver_call(
        &mut self,
        waiting: u32,
        object: NodeIndex,
        name: &str,
        arguments: &[FoldRef],
        writing: bool,
        site: CallSite,
    ) -> Operand {
        let candidates = self.waiting_candidates(waiting, name);
        let receiver = ReceiverTaken { argument: Argument::Use(waiting), node: object, writing, operator: None };
        self.candidates_call(candidates, Some(receiver), arguments, None, site)
    }

    /// The object of a member where it is a call or an operator, which may wait itself; `None` for any other, a place.
    pub(super) fn object_operand(&mut self, object: NodeIndex) -> Option<Operand> {
        let node = self.node_named(object.into())?;
        let may_wait = matches!(self.view.kind(node), NodeKind::Call | NodeKind::Chain);
        may_wait.then(|| self.waiting_check(object, None))
    }

    /// The functions that each type a waiting receiver may have has attached under a name, R-282.
    pub(super) fn waiting_candidates(&self, waiting: u32, name: &str) -> Vec<Candidate> {
        let mut candidates: Vec<Candidate> = Vec::new();
        for given in self.uses[waiting as usize].results() {
            for candidate in self.method_candidates(self.pointee_or_self(given), name) {
                if !candidates.iter().any(|known| known.declaration == candidate.declaration) {
                    candidates.push(candidate);
                }
            }
        }
        candidates
    }

    /// Whether no type that a waiting receiver may have has a function or a field of a name, so that no choice of it helps.
    pub(super) fn is_attached_to_none(&self, types: &[Type], name: &str) -> bool {
        types.iter().all(|&written| {
            let base = self.pointee_or_self(written);
            let has_field = match base.as_declared(self.db) {
                Some((declared, _)) => struct_fields_named(self.db, declared, name),
                None => base.as_scalar().is_none(),
            };
            !has_field && self.method_candidates(base, name).is_empty()
        })
    }

    /// The error of a call or an operator that nothing is attached for, over the types that its receiver may have; silent
    /// where a syntax error may have lost it.
    pub(super) fn attached_missing_report(&mut self, name: &str, types: &[Type], span: Span) {
        if types.iter().any(|&written| self.attached_lost(written, name)) {
            return;
        }
        if let Some(declaration) = types.iter().find_map(|&written| self.receiver_function_type(written, name)) {
            self.callee_no_function_report(declaration, name, span);
            return;
        }
        let shown: Vec<String> = types.iter().map(|&written| format!("`{}`", self.name(written))).collect();
        let shown = shown.join(" or ");
        let associated = types.iter().map(|&written| self.pointee_or_self(written));
        let associated = associated.into_iter().find(|&base| !self.type_candidates(base, name).is_empty());
        let (code, message) = match name {
            "_[_]" => (Code::OperatorUnknown, format!("{shown} has no index operator `(_[_])`")),
            name if name.starts_with('_') => {
                (Code::OperatorUnknown, format!("{shown} has no postfix operator `({name})`"))
            }
            name => match associated.map(|owner| self.name(owner)) {
                Some(owner) => {
                    let through = format!("so it is called through the type, `{owner}.{name}(...)`");
                    (Code::NameUnknown, format!("`{name}` takes no `{owner}` first, {through}"))
                }
                None => (Code::NameUnknown, format!("nothing named `{name}` is attached to {shown}")),
            },
        };
        self.error(code, message, span, "not found");
    }

    /// How a value of `given` stands where the pattern `parameter` is wanted, a conversion also as the payload of an
    /// `@implicit` variant, R-120, `None` when it does not; binds the parameters it names. Every call asks this, the
    /// direct, the method's and the generic one, R-185. A pointer read is no conversion, R-283.
    pub(super) fn value_bind(&self, parameter: Type, given: Type, bound: &mut Vec<Option<Type>>) -> Option<Passing> {
        // It stands for a value of any type, and binds none.
        if given.is_never(self.db) || self.parameter_bind(parameter, given, bound) {
            return Some(Passing::Exact);
        }
        if let Some(narrowed) = given.narrowed(self.db)
            && self.parameter_bind(parameter, narrowed, bound)
        {
            return Some(Passing::Converted);
        }
        if !parameter.is_generic(self.db) {
            if given.reads_as(self.db, parameter) {
                return Some(Passing::Exact);
            }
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
    fn ambiguous_binding(&self, candidate: &Candidate, position: usize, given: &[Type]) -> Option<String> {
        let &[given] = given else { return None };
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

    /// How a candidate takes the arguments, one fit for each choice of types that several an argument may have leave it:
    /// 1. `argument_bindings` binds its parameters from each argument of a known type.
    /// 2. `binding_complete` binds the others: from the expected type through its result, then from a literal's default,
    ///    R-261, and last a `$` parameter from the function a name gives.
    /// 3. `binding_fit` asks whether the untyped arguments fit what is bound, and its clauses hold.
    pub(super) fn candidate_fits(
        &self,
        checked: &Use,
        index: usize,
        given: &[GivenTypes],
        expected: Option<Type>,
    ) -> Result<Vec<Fit>, Misfit> {
        let signature = &checked.candidates[index].signature;
        let Some(function) = signature.function() else { return Err(Misfit::Count) };
        if function.parameters.len() != checked.arguments.len() {
            return Err(Misfit::Count);
        }
        let mut bound: Vec<Option<Type>> = vec![None; signature.parameters.len()];
        for (argument, &written) in signature.type_arguments.iter().zip(&checked.types) {
            bound[argument.parameter as usize] = Some(written);
        }
        let mut bindings = vec![Binding { bound, passing: Passing::Exact }];
        for position in 0..checked.arguments.len() {
            bindings = self.argument_bindings(checked, signature, position, given, bindings);
            if bindings.is_empty() {
                return Err(Misfit::Argument(position));
            }
        }
        let mut fits = Vec::with_capacity(bindings.len());
        let mut misfit = Misfit::Count;
        for binding in bindings {
            let bound = self.binding_complete(checked, signature, given, expected, binding.bound);
            match bound.and_then(|arguments| self.binding_fit(checked, index, given, arguments, binding.passing)) {
                Ok(fit) => fits.push(fit),
                Err(missed) => misfit = missed,
            }
        }
        if fits.is_empty() { Err(misfit) } else { Ok(fits) }
    }

    /// The bindings of a candidate that its argument at `position` leaves of those that the ones before it did. An
    /// argument that may have several types fits exactly alone, R-282, and one of no type leaves all.
    fn argument_bindings(
        &self,
        checked: &Use,
        signature: &Signature,
        position: usize,
        given: &[GivenTypes],
        before: Vec<Binding>,
    ) -> Vec<Binding> {
        let types = &given[position];
        if types.is_empty() {
            return before;
        }
        let parameter = signature.function().map_or(Type::ERROR, |function| function.parameters[position]);
        if let Some(taken) = signature.known_function_taken(self.db, parameter) {
            // A receiver is a value of the run, never the function a `$` parameter takes, R-185.
            if checked.form.is_place(position) {
                return Vec::new();
            }
            let mut bindings = before;
            bindings.retain_mut(|binding| self.known_function_bind(taken, checked.nodes[position], &mut binding.bound));
            return bindings;
        }
        // The shape `Unsigned` alone does not make a count one of the shifts of `std/core`, R-116.
        let is_core_shift = checked.form == UseForm::Shift
            && signature.function().is_some_and(|shift| matches!(shift.implementation, Implementation::Intrinsic(_)));
        let parameters = signature.function().map_or(&[][..], |function| &function.parameters);
        let widens = self.operand_widens(checked.form, given, parameters, position);
        let mut bindings: Vec<Binding> = Vec::new();
        for binding in &before {
            for &written in types {
                // A type that is no count is one the count that waits does not have, and the others are tried, R-282.
                if is_core_shift && position == 1 && !self.is_shift_count(written) {
                    continue;
                }
                let mut bound = binding.bound.clone();
                let passing = if checked.form.is_place(position) {
                    self.place_bind(checked, position, parameter, widens, written, &mut bound)
                } else {
                    self.value_bind(parameter, written, &mut bound)
                        .or_else(|| self.unwritten_bind(position, parameter, written, &mut bound))
                };
                let is_taken = |&passing: &Passing| types.len() == 1 || passing != Passing::Converted;
                let Some(passing) = passing.filter(is_taken) else {
                    continue;
                };
                let passing = passing.max(binding.passing);
                // The type that stands closest says how the argument passes.
                match bindings.iter_mut().find(|other| other.bound == bound) {
                    Some(other) => other.passing = other.passing.min(passing),
                    None => bindings.push(Binding { bound, passing }),
                }
                if bindings.len() > BINDINGS_MAX {
                    harness::not_supported("P2");
                }
            }
        }
        bindings
    }

    /// A `*T` where a `*mut T` is wanted, which fits only if it could be written through.
    fn unwritten_bind(
        &self,
        position: usize,
        parameter: Type,
        written: Type,
        bound: &mut Vec<Option<Type>>,
    ) -> Option<Passing> {
        let (Some((pattern, true)), Some((pointee, false))) = (parameter.pointee(self.db), written.pointee(self.db))
        else {
            return None;
        };
        self.parameter_bind(pattern, pointee, bound).then_some(Passing::Unwritable(position as u32))
    }

    /// How a receiver or an operand of type `written` stands where the pattern `parameter` is wanted, R-185, R-192: by
    /// its address, or by its value, read through a pointer.
    fn place_bind(
        &self,
        checked: &Use,
        position: usize,
        parameter: Type,
        widens: bool,
        written: Type,
        bound: &mut Vec<Option<Type>>,
    ) -> Option<Passing> {
        if written.is_never(self.db) {
            return Some(Passing::Exact);
        }
        let pointed = written.pointee(self.db);
        let base = pointed.map_or(written, |(pointee, _)| pointee);
        let Some((pattern, writes)) = parameter.pointee(self.db) else {
            return match self.value_bind(parameter, base, bound)? {
                // A function whose first parameter is not of the type is called through the type only, R-185.
                Passing::Converted if checked.form == UseForm::Method && base.narrowed(self.db).is_none() => None,
                Passing::Converted if !widens => None,
                passing => Some(passing),
            };
        };
        if !self.parameter_bind(pattern, base, bound) {
            return None;
        }
        let is_written = match (pointed, checked.arguments[position]) {
            (Some((_, mutable)), _) => mutable,
            (None, Argument::Place(receiver)) => receiver.writing || self.may_be_written(receiver.place),
            (None, _) => false,
        };
        if writes && !is_written {
            return Some(Passing::Unwritable(position as u32));
        }
        let narrows = !writes && pointed.is_some_and(|(_, mutable)| mutable);
        Some(if narrows { Passing::Converted } else { Passing::Exact })
    }

    /// Whether a place is written, one behind an index too, which was reached to be read and whose writing overload
    /// takes what holds it, R-278.
    fn may_be_written(&self, mut place: u32) -> bool {
        loop {
            if self.is_writable(place) {
                return true;
            }
            let Place::Pointee(pointer) = self.place_root(place) else { return false };
            let (Expression::Call { arguments, .. } | Expression::Intrinsic { arguments, .. }) =
                self.body.expressions[pointer as usize]
            else {
                return false;
            };
            let Some(&holder) = self.body.arguments[arguments[0] as usize..arguments[1] as usize].first() else {
                return false;
            };
            let Expression::Address(held) = self.body.expressions[holder as usize] else {
                return self.type_of(holder).narrowed(self.db).is_some();
            };
            place = held;
        }
    }

    /// Every compile time argument of a candidate, once its arguments have bound what they do.
    fn binding_complete(
        &self,
        checked: &Use,
        signature: &Signature,
        given: &[GivenTypes],
        expected: Option<Type>,
        mut bound: Vec<Option<Type>>,
    ) -> Result<Vec<Type>, Misfit> {
        let Some(function) = signature.function() else { return Err(Misfit::Count) };
        if let Some(expected) = expected {
            let mut tried = bound.clone();
            if function.result.bind(self.db, expected, &mut tried) {
                bound = tried;
            } else {
                function.result.bind_open(self.db, expected, &mut bound);
            }
        }
        for (position, &parameter) in function.parameters.iter().enumerate() {
            let pattern = parameter.pointee(self.db).filter(|_| checked.form.is_place(position));
            let TypeKey::Parameter(index) = *pattern.map_or(parameter, |(pointee, _)| pointee).key(self.db) else {
                continue;
            };
            if bound.get(index as usize) == Some(&None) && signature.known_function_taken(self.db, parameter).is_none()
            {
                bound[index as usize] = self.argument_default(checked, function, given, position, &bound);
            }
        }
        for (position, &parameter) in function.parameters.iter().enumerate() {
            let Some(taken) = signature.known_function_taken(self.db, parameter) else { continue };
            if bound[taken.index].is_none() && !self.named_function_bind(taken, checked.nodes[position], &mut bound) {
                return Err(Misfit::Argument(position));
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
        Ok(arguments)
    }

    /// The type an argument binds where nothing else did: a literal its default, R-261, a shift's count the type of the
    /// integer it shifts, R-116, and one that never returns its own.
    fn argument_default(
        &self,
        checked: &Use,
        function: &FunctionSignature,
        given: &[GivenTypes],
        position: usize,
        bound: &[Option<Type>],
    ) -> Option<Type> {
        let never = given[position].first().copied().filter(|written| written.is_never(self.db));
        if checked.form == UseForm::Shift && position == 1 && (never.is_some() || given[position].is_empty()) {
            let shifted = self.scalar_read(function.parameters[0].substitute_bound(self.db, bound));
            if let Some(shifted) = shifted.filter(|shifted| shifted.as_scalar().is_some_and(Scalar::is_integer)) {
                return Some(shifted);
            }
        }
        never.or_else(|| self.literal_default(checked.nodes[position]))
    }

    /// The fit of a candidate over its compile time arguments, unless an untyped argument does not become its parameter's
    /// type or a clause does not hold.
    fn binding_fit(
        &self,
        checked: &Use,
        index: usize,
        given: &[GivenTypes],
        arguments: Vec<Type>,
        mut passing: Passing,
    ) -> Result<Fit, Misfit> {
        let candidate = &checked.candidates[index];
        let Some(declared) = candidate.signature.function() else { return Err(Misfit::Count) };
        let function = function_substitute(self.db, declared, &arguments);
        for (position, &parameter) in function.parameters.iter().enumerate() {
            let is_known_function =
                candidate.signature.known_function_taken(self.db, declared.parameters[position]).is_some();
            if !given[position].is_empty() || is_known_function {
                continue;
            }
            let passes = match self.count_type(checked, position, &function) {
                Some(shifted)
                    if shifted
                        .as_scalar()
                        .is_some_and(|shifted| self.number_fits(checked.nodes[position], shifted)) =>
                {
                    self.place_bind(checked, position, parameter, true, shifted, &mut Vec::new())
                }
                Some(_) => None,
                None => self.untyped_passes(checked, position, parameter),
            };
            let Some(untyped_passing) = passes else {
                return Err(Misfit::Argument(position));
            };
            passing = passing.max(untyped_passing);
        }
        let files = [self.scope.file, candidate.declaration.file(self.db)];
        let missed = requirement_missed(self.db, files, &candidate.signature.requirements, &arguments)
            .or_else(|| open_requirement_missed(self.db, files, declared, &arguments));
        match missed {
            Some(missed) => Err(Misfit::Requirement(missed)),
            None => Ok(Fit { candidate: index, arguments, function, passing }),
        }
    }

    /// How an argument without a type of its own takes its parameter's: as it is, or in an `@implicit` variant, R-120.
    /// An operand passes to a pointer by the address of a temporary, R-185.
    fn untyped_passes(&self, checked: &Use, position: usize, parameter: Type) -> Option<Passing> {
        let argument = checked.nodes[position];
        let pointed = parameter.pointee(self.db).filter(|_| checked.form.is_place(position));
        if let Some((pointee, writes)) = pointed
            && self.untyped_becomes(checked, position, pointee)
        {
            return Some(if writes { Passing::Unwritable(position as u32) } else { Passing::Exact });
        }
        if self.untyped_becomes(checked, position, parameter) {
            return Some(Passing::Exact);
        }
        let has_choice = checked.candidates.len() > 1;
        let wraps =
            |payload| self.untyped_fits(argument, payload) && !(has_choice && self.is_unbuildable(argument, payload));
        let wrapped = wrap_plans_find(self.db, parameter, &wraps);
        (!wrapped.is_empty()).then_some(Passing::Converted)
    }

    /// Whether an argument without a type of its own is a value of `wanted`. A shift of an untyped number is one of an
    /// unsigned type, R-116, which a single candidate's error says itself.
    fn untyped_becomes(&self, checked: &Use, position: usize, wanted: Type) -> bool {
        if !matches!(checked.arguments[position], Argument::Open(_)) {
            let argument = checked.nodes[position];
            // What the one candidate's literal misses, its own check says.
            let is_refused = checked.candidates.len() > 1 && self.is_unbuildable(argument, wanted);
            return self.untyped_fits(argument, wanted) && !is_refused;
        }
        let integer = wanted.as_scalar().filter(|scalar| scalar.is_integer());
        wanted.is_error() || integer.is_some_and(|scalar| !scalar.is_signed() || checked.candidates.len() == 1)
    }

    /// Whether an argument without a type of its own may take one: a literal by R-261, a boolean by R-115, and `.{ ... }`
    /// or `.name` any declared type and any union written in place, whose own check follows. A function's name takes no
    /// part in the choice, R-313.
    fn untyped_fits(&self, argument: FoldRef, parameter: Type) -> bool {
        // A parameter typed `T.Item` whose `T` attaches none, which the clauses report.
        if parameter.is_error() {
            return true;
        }
        if self.node_named(argument).is_some_and(|node| self.names_function(node)) {
            return true;
        }
        if self.is_literal(argument) {
            return self.literal_fits(argument, parameter);
        }
        let Some(node) = self.node_named(argument) else { return false };
        if self.view.kind(node) == NodeKind::Boolean {
            return parameter.as_scalar().is_some_and(Scalar::is_boolean);
        }
        let has_lanes = self.view.kind(node) == NodeKind::Literal && parameter.as_lanes(self.db).is_some();
        has_lanes || parameter.as_declared(self.db).is_some() || parameter.union_variants(self.db).is_some()
    }

    /// Whether `.{ ... }` or `.name` builds no value of a type, by its field names or its variant's, R-186.
    fn is_unbuildable(&self, argument: FoldRef, wanted: Type) -> bool {
        let Some(node) = self.node_named(argument).filter(|&node| self.takes_its_type(node)) else { return false };
        let members = members_of(self.db, wanted);
        if self.view.kind(node) != NodeKind::Literal {
            return self.names_no_variant(node, wanted, &members);
        }
        let items = self.literal_items(node);
        // `.{}` is the empty value of each of these.
        let is_item = |name| {
            let item = queries::language_item(self.db, name);
            item.is_some() && item == wanted.as_declared(self.db).map(|(declaration, _)| declaration)
        };
        if items.is_empty() && ["string", "slice", "option"].into_iter().any(is_item) {
            return false;
        }
        let fields = match members {
            Members::Fields(fields) => fields,
            Members::Variants(_) | Members::Values(_) => return true,
            Members::Overlaid(_) | Members::Error | Members::None => return false,
        };
        let is_list = self.list_storage(wanted).is_some() && items.iter().all(|item| item.name.is_none());
        if is_list || self.is_slice_list(wanted, &fields, &items) {
            return false;
        }
        let keys: Vec<Option<&str>> =
            items.iter().map(|item| self.item_key(item).map(|key| self.view.token_text(key))).collect();
        let is_field = |key: &Option<&str>| fields.iter().any(|field| Some(name_text(self.db, field.name)) == *key);
        let is_given = |field: &FieldSignature| keys.contains(&Some(name_text(self.db, field.name)));
        !keys.iter().all(is_field) || !fields.iter().all(|field| field.has_default || is_given(field))
    }

    /// Whether `.name` or `.name(value)` names no variant or enum value of a type, or one that carries no payload where
    /// it gives one, and the other way around, R-118.
    pub(super) fn names_no_variant(&self, node: NodeIndex, wanted: Type, members: &Members) -> bool {
        let has_payload = self.view.kind(node) == NodeKind::Call;
        let named = if has_payload { self.view.slot(node, 0) } else { Some(node) };
        let Some(named) = named else { return false };
        let (name, _) = self.member_name(named);
        let variants = match members {
            Members::Variants(variants) => variants,
            Members::Values(signature) => {
                let is_value = signature.values.iter().any(|value| name_text(self.db, value.name) == name);
                return has_payload || !is_value;
            }
            Members::Fields(_) => return true,
            Members::Overlaid(_) | Members::Error | Members::None => return false,
        };
        let index = variant_index(self.db, wanted, variants, name);
        index.is_none_or(|index| variants[index].payload.is_some() != has_payload)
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
            || self.names_function(node)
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
        candidates: Vec<Candidate>,
        receiver: Option<ReceiverTaken>,
        arguments: &[FoldRef],
        expected: Option<Type>,
        site: CallSite,
    ) -> Operand {
        let receiver_count = usize::from(receiver.is_some());
        let diagnostics_before = self.body.diagnostics.len();
        let written = self.type_arguments_read(&candidates, receiver_count, arguments, site.span);
        let Some(CallArguments { types, values: arguments }) = written else {
            let is_silent = self.body.diagnostics.len() == diagnostics_before;
            return Operand::Checked(match candidates.as_slice() {
                [only] if is_silent && self.checks_definition() => {
                    self.call_unknown(&only.signature, receiver_count + arguments.len(), site.span)
                }
                _ => self.error_expression(),
            });
        };
        if let Some(function) = candidates.iter().filter_map(|found| found.signature.function()).find(|function| {
            // Its declaration has the error, so the call gives none, R-142.
            function.parameters.contains(&Type::ERROR)
        }) {
            return Operand::Checked(self.arguments_of_error_check(function, receiver.is_some(), &arguments));
        }
        let mut checked = Use {
            form: UseForm::Call,
            name: String::new(),
            candidates,
            types,
            nodes: Vec::with_capacity(receiver_count + arguments.len()),
            arguments: Vec::with_capacity(receiver_count + arguments.len()),
            site,
            writing: false,
            node: None,
            fits: Vec::new(),
        };
        if let Some(receiver) = receiver {
            checked.form = if receiver.operator.is_some() { UseForm::Operator } else { UseForm::Method };
            checked.name = receiver.operator.unwrap_or_default();
            checked.writing = receiver.writing;
            checked.nodes.push(receiver.node.into());
            checked.arguments.push(receiver.argument);
        }
        for &argument in &arguments {
            checked.nodes.push(argument);
            checked.arguments.push(self.argument_read(argument));
        }
        if self.is_argument_in_error(&checked) {
            return Operand::Checked(self.error_expression());
        }
        let is_mistaken = checked.arguments.iter().any(|&argument| self.is_argument_mistaken(argument));
        let operand = self.use_check(checked, expected);
        if let Operand::Checked(called) = operand
            && is_mistaken
        {
            self.calls_mistaken.insert(called);
        }
        operand
    }

    /// An argument before the choice, checked unless its parameter gives it its type.
    pub(super) fn argument_read(&mut self, argument: FoldRef) -> Argument {
        if self.is_postponed_argument(argument) {
            return Argument::Untyped;
        }
        match self.fold_waiting_check(argument, None) {
            Operand::Checked(value) => Argument::Value(value),
            Operand::Use(waiting) => Argument::Use(waiting),
            Operand::Open(open) => Argument::Open(open),
            Operand::Node(_) | Operand::Literal(_) | Operand::Negated { .. } | Operand::Folded(_) => Argument::Untyped,
        }
    }

    /// Whether an argument or a candidate of a use has an error of its own, which is the only one, R-282; a malformed
    /// literal is reported.
    pub(super) fn is_argument_in_error(&mut self, checked: &Use) -> bool {
        let takes_known_functions =
            checked.candidates.iter().any(|candidate| candidate.signature.takes_known_functions());
        let has_choice = checked.form.is_operator() || checked.candidates.len() > 1;
        let mut failed = checked.candidates.iter().any(|candidate| candidate.signature.function().is_none());
        for (&argument, &node) in checked.arguments.iter().zip(&checked.nodes) {
            failed |= match argument {
                Argument::Value(value) => {
                    self.type_of(value).is_error() || has_choice && self.is_argument_mistaken(argument)
                }
                Argument::Place(receiver) => {
                    self.receiver_type(receiver).is_error() || has_choice && self.is_argument_mistaken(argument)
                }
                Argument::Untyped => {
                    self.literal_refused(node)
                        || self.known_function_type(node).is_some_and(Type::is_error)
                        || takes_known_functions && self.is_named_function_in_error(node)
                }
                Argument::Use(_) => has_choice && self.is_argument_mistaken(argument),
                Argument::Open(_) => false,
            };
        }
        failed
    }

    /// Whether an argument is a call with an error in its own arguments, or a use over such a call.
    pub(super) fn is_argument_mistaken(&self, argument: Argument) -> bool {
        if self.calls_mistaken.is_empty() {
            return false;
        }
        let value = match argument {
            Argument::Value(value) => value,
            Argument::Place(receiver) => match self.body.places[receiver.place as usize] {
                Place::Value(value) => value,
                _ => return false,
            },
            Argument::Use(below) => {
                let arguments = &self.uses[below as usize].arguments;
                return arguments.iter().any(|&argument| self.is_argument_mistaken(argument));
            }
            Argument::Untyped | Argument::Open(_) => return false,
        };
        self.calls_mistaken.contains(&value)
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

    pub(super) fn receiver_type(&self, receiver: Receiver) -> Type {
        self.body.place_types[receiver.place as usize]
    }

    /// A receiver or an operand as its parameter takes it, R-185: a value, a pointer already, or the address of its place,
    /// and of a temporary where it widened into the type its operator joins, R-031.
    pub(super) fn receiver_value(&mut self, receiver: Receiver, parameter: Type) -> u32 {
        let written = self.receiver_type(receiver);
        if written.is_never(self.db) {
            return self.place_value(receiver.place);
        }
        let Some((pointee, mutable)) = parameter.pointee(self.db) else {
            let place = self.place_through(receiver.place);
            let value = self.place_value(place);
            self.coerce(value, receiver.node, parameter);
            return value;
        };
        let base = written.pointee(self.db).map_or(written, |(pointee, _)| pointee);
        if base != pointee && base.widens_to(pointee) {
            let place = self.place_through(receiver.place);
            let value = self.place_value(place);
            return self.temporary_address(value, receiver.node.into(), parameter);
        }
        let value = if written.is_pointer(self.db) {
            self.place_value(receiver.place)
        } else {
            self.receiver_address(receiver, mutable)
        };
        self.coerce(value, receiver.node, parameter);
        value
    }

    // ------------------------------------------------------------------------------------------ a use that nothing fits

    /// The one error of a use that no candidate takes: at the argument when there is one candidate, else at the use.
    pub(super) fn none_fits_report(&mut self, checked: &Use, given: &[GivenTypes], misfits: &[CandidateMisfit]) {
        // A parameter of a mistaken type has its own error, and what it takes is not known.
        let is_unknown = |missed: &CandidateMisfit| {
            let Misfit::Argument(position) = missed.misfit else { return false };
            let function = checked.candidates[missed.candidate].signature.function();
            function.is_some_and(|function| function.parameters[position].holds_error(self.db))
        };
        let first = checked.candidates[0].declaration;
        if misfits.iter().any(is_unknown) || self.overload_lost(checked.site.named, first) {
            return;
        }
        // The one overload that takes the arguments but fails its clause is what the use meant, R-186.
        let required =
            misfits.iter().filter(|missed| matches!(missed.misfit, Misfit::Requirement(_))).collect::<Vec<_>>();
        if let [only] = required.as_slice() {
            self.misfit_report(checked, given, &only.misfit);
            return;
        }
        if let ([_], [misfit]) = (checked.candidates.as_slice(), misfits)
            && (!checked.form.is_operator() || matches!(misfit.misfit, Misfit::Requirement(_)))
        {
            self.misfit_report(checked, given, &misfit.misfit);
            return;
        }
        if let Some(phase) = self.operator_phase(checked, given) {
            self.value_waits(phase);
            return;
        }
        if checked.candidates.iter().any(|candidate| self.hides_attachment(candidate)) {
            return;
        }
        let core = prelude(self.db);
        let is_core = |candidate: &Candidate| Some(candidate.declaration.file(self.db)) == core;
        if checked.form == UseForm::Shift
            && checked.candidates.iter().all(is_core)
            && let ([value], [count]) = (given[0].as_slice(), given[1].as_slice())
        {
            self.shift_count_report(operator_shown(&checked.name), [*value, *count], checked.site.named);
            return;
        }
        self.operands_refused_report(checked, given);
    }

    /// Whether this file attaches a function of a candidate's name to its type too, which no use reaches, R-222: a use
    /// that it was meant for has its error. That holds where the candidate stands in the scope of its type, whose
    /// functions win and whose name the attachment of this file repeats, which is `N0030`; a candidate of a third scope
    /// is beside the file's own, and a use that neither takes is the error of its own.
    fn hides_attachment(&self, candidate: &Candidate) -> bool {
        let file = self.scope.file;
        let candidate_file = candidate.declaration.file(self.db);
        if candidate_file == file {
            return false;
        }
        let name = match &candidate.signature.kind {
            SignatureKind::Attached(attached) => name_text(self.db, attached.name).to_owned(),
            SignatureKind::Operator(operator) => operator_key(name_text(self.db, operator.operator)),
            _ => return false,
        };
        let owner = candidate.owner(self.db).filter(|&owner| owner != Owner::Free);
        let is_of_owners_scope = |owner| match owner {
            Owner::Free => false,
            Owner::Scalar(_) => Some(candidate_file) == prelude(self.db),
            Owner::Declared(declared) => declared.file(self.db) == candidate_file,
        };
        owner.is_some_and(|owner| is_of_owners_scope(owner) && !attached_in(self.db, &[file], owner, &name).is_empty())
    }

    /// The error of a use that no function takes, with those that a program declares.
    pub(super) fn operands_refused_report(&mut self, checked: &Use, given: &[GivenTypes]) {
        let core = prelude(self.db);
        let shown: Vec<String> =
            (0..checked.arguments.len()).map(|position| self.argument_shown(checked, given, position)).collect();
        let (code, message, label) = match (checked.form, shown.as_slice()) {
            (UseForm::Call, shown) => (
                Code::ArgumentsInvalid,
                format!("no overload of this function takes ({})", shown.join(", ")),
                "called here",
            ),
            (UseForm::Method, shown) => (
                Code::ArgumentsInvalid,
                format!("no overload for {} takes {}", shown[0], shown[1..].join(", ")),
                "called here",
            ),
            (UseForm::Operator | UseForm::Shift, shown) => (
                Code::OperatorUnknown,
                format!("no operator `{}` takes {}", operator_shown(&checked.name), shown.join(" and ")),
                "this operator",
            ),
        };
        let mut error = Diagnostic::error(code, message).with_primary(checked.site.span, label);
        for (index, candidate) in checked.candidates.iter().enumerate() {
            if Some(candidate.declaration.file(self.db)) != core && !self.is_brought_by_literal(checked, index, given) {
                error = self.candidate_named(error, candidate);
            }
        }
        self.body.diagnostics.push(error);
    }

    /// The error of a call whose one function does not take its arguments, at the first that it does not.
    fn misfit_report(&mut self, checked: &Use, given: &[GivenTypes], misfit: &Misfit) {
        let candidate = &checked.candidates[0];
        let span = checked.site.span;
        let Some(function) = candidate.signature.function() else { return };
        let (code, message, at) = match misfit {
            Misfit::Count => {
                let types = candidate.signature.type_arguments.len();
                // The receiver stands before the call's own arguments.
                let receiver_count = usize::from(checked.form == UseForm::Method);
                let takes = types + function.parameters.len().saturating_sub(receiver_count);
                let count = types + checked.arguments.len() - receiver_count;
                (Code::ArgumentsInvalid, format!("this function takes {takes} arguments, given {count}"), span)
            }
            // The parameter's type that holds itself has its error, R-198.
            Misfit::Argument(position) if is_cyclic(self.db, function.parameters[*position]) => return,
            Misfit::Argument(position) => {
                let at = self.fold_span(checked.nodes[*position]);
                match self.ambiguous_binding(candidate, *position, &given[*position]) {
                    Some(message) => (Code::OverloadAmbiguous, message, at),
                    None => (Code::TypeMismatch, self.argument_mismatch(checked, given, *position), at),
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
    }

    /// What the one candidate of a use wants of an argument, and what stands there.
    fn argument_mismatch(&self, checked: &Use, given: &[GivenTypes], position: usize) -> String {
        let signature = &checked.candidates[0].signature;
        let parameter = signature.function().map_or(Type::ERROR, |function| function.parameters[position]);
        let taken = signature.known_function_taken(self.db, parameter);
        let pattern = taken.map_or(parameter, |taken| taken.wanted);
        let wanted = pattern_name(self.db, pattern, &signature.parameters);
        let when = if taken.is_some() { ", known at compile time" } else { "" };
        let shown = self.argument_shown(checked, given, position);
        let place = self.argument_place(checked.arguments[position]).filter(|_| checked.form.is_place(position));
        let found = match place.and_then(|place| self.root_name(place)) {
            Some(name) => format!("`{name}`, a {shown}"),
            None => shown,
        };
        format!("expected `{wanted}`{when}, found {found}")
    }

    /// The one error of a use whose only fit writes through an argument that cannot be written, which names the value
    /// and no candidate, R-282.
    pub(super) fn unwritable_report(&mut self, checked: &Use, given: &[GivenTypes], position: usize) -> u32 {
        let span = self.fold_span(checked.nodes[position]);
        let place = self.argument_place(checked.arguments[position]);
        if let [written] = given[position][..]
            && written.is_pointer(self.db)
        {
            if checked.candidates.len() == 1 {
                let message = self.argument_mismatch(checked, given, position);
                self.error(Code::TypeMismatch, message, span, "called here");
                return self.error_expression();
            }
            let shown = match place.and_then(|place| self.root_name(place)) {
                Some(name) => format!("`{name}` is a `{}`, which", self.name(written)),
                None => format!("a `{}`", self.name(written)),
            };
            let message = format!("{shown} only reads what it points to; writing takes a `*mut` pointer");
            self.error(Code::PlaceInvalid, message, span, "called here");
            return self.error_expression();
        }
        let Argument::Place(receiver) = checked.arguments[position] else {
            let message = "this is a value and no place, and the parameter it is passed to writes what it points to";
            self.error(Code::PlaceInvalid, message.to_owned(), span, "no place");
            return self.error_expression();
        };
        self.receiver_address(receiver, true);
        self.error_expression()
    }

    /// The place an argument was read from.
    fn argument_place(&self, argument: Argument) -> Option<u32> {
        match argument {
            Argument::Place(receiver) => Some(receiver.place),
            Argument::Value(value) => match self.body.expressions[value as usize] {
                Expression::Read(place) => Some(place),
                _ => None,
            },
            Argument::Untyped | Argument::Open(_) | Argument::Use(_) => None,
        }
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
        let site = CallSite { named: operator, span, trap: span.start };
        let called = self.candidates_call(candidates, None, operands, expected, site);
        self.operand_place(called, expected)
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
        let called = self.call_operand(node, expected);
        self.operand_place(called, expected)
    }

    /// A call, whose value waits for its place where its arguments leave several functions.
    pub(super) fn call_operand(&mut self, node: NodeIndex, expected: Option<Type>) -> Operand {
        let Some(callee) = self.view.slot(node, 0) else { return Operand::Checked(self.error_expression()) };
        let arguments = self.view.slot(node, 1).map(|list| self.view.children(list)).unwrap_or_default();
        self.call_with_arguments_operand(callee, &arguments, node, expected)
    }

    /// A call of `callee` over `arguments`, written as `node`.
    pub(super) fn call_with_arguments_check(
        &mut self,
        callee: NodeIndex,
        arguments: &[NodeIndex],
        node: NodeIndex,
        expected: Option<Type>,
    ) -> u32 {
        let called = self.call_with_arguments_operand(callee, arguments, node, expected);
        self.operand_place(called, expected)
    }

    fn call_with_arguments_operand(
        &mut self,
        callee: NodeIndex,
        arguments: &[NodeIndex],
        node: NodeIndex,
        expected: Option<Type>,
    ) -> Operand {
        if let Some(enumeration) = self.enum_of_from_value(callee) {
            return Operand::Checked(self.enum_from_integer_check(callee, &enumeration, arguments));
        }
        let operands: Vec<FoldRef> = arguments.iter().copied().map(FoldRef::syntax).collect();
        if let Some(name) = self.free_operator_named(callee) {
            return self.named_operator_call(&name, &operands, callee, expected);
        }
        let functions = match self.callees_find(callee) {
            Callees::Functions(functions) => functions,
            Callees::Method(receiver) => {
                let (name, span) = self.member_name(callee);
                let site = CallSite { named: receiver.node, span, trap: span.start };
                return self.attached_operand(name, receiver, &operands, false, None, site);
            }
            Callees::WaitingMethod { waiting, object } => {
                let (name, span) = self.member_name(callee);
                let site = CallSite { named: object, span, trap: span.start };
                let candidates = self.waiting_candidates(waiting, name);
                let receiver =
                    ReceiverTaken { argument: Argument::Use(waiting), node: object, writing: false, operator: None };
                return self.candidates_call(candidates, Some(receiver), &operands, None, site);
            }
            Callees::Value(value) => {
                return Operand::Checked(self.function_value_call(value, callee, arguments, node));
            }
            Callees::Known(known) => {
                return Operand::Checked(self.known_function_call(known, callee, arguments, node));
            }
            Callees::Unknown => return Operand::Checked(self.arguments_alone(arguments, true)),
            Callees::NoFunction => return Operand::Checked(self.arguments_alone(arguments, false)),
        };
        let candidates = self.candidates_of(functions.into_iter());
        let site = CallSite { named: callee, span: self.callee_span(callee), trap: self.view.start(node) };
        if let [Candidate { declaration, signature }, ..] = candidates.as_slice()
            && let SignatureKind::Primitive(primitive) = signature.kind
        {
            self.seen_at(callee).uses(site.span, Target::Declaration(*declaration));
            return Operand::Checked(self.primitive_call(primitive, arguments, node, site.span));
        }
        let mut results: Vec<Type> = Vec::with_capacity(candidates.len());
        for candidate in &candidates {
            let Some(function) = candidate.signature.function() else {
                // A macro still called here is a constant of the body, the prelude's, or one whose error is given.
                if queries::is_macro(self.db, candidate.declaration) && !self.view.is_incomplete() {
                    self.value_waits("P5");
                }
                return Operand::Checked(self.arguments_alone(arguments, true));
            };
            results.push(function.result);
        }
        let reported = self.body.diagnostics.len();
        let called = match candidates.as_slice() {
            [Candidate { signature, .. }] if signature.parameters.is_empty() => {
                self.function_call(candidates, arguments, expected, site)
            }
            _ => self.candidates_call(candidates, None, &operands, expected, site),
        };
        // A call of `noreturn` ends the path whatever its arguments are, so a wrong one misses no `return`, R-380. With
        // no overload chosen, one of `noreturn` may have been meant.
        let mut never = results.iter().map(|result| result.is_never(self.db));
        let is_failed = matches!(called, Operand::Checked(value) if self.type_of(value).is_error());
        let ends = if is_failed { never.any(|never| never) } else { never.all(|never| never) };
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

    /// A call of the one function its callee names, each argument checked into its parameter's type. Where one waits,
    /// the call waits with it.
    fn function_call(
        &mut self,
        candidates: Vec<Candidate>,
        arguments: &[NodeIndex],
        expected: Option<Type>,
        site: CallSite,
    ) -> Operand {
        let Candidate { declaration, signature } = &candidates[0];
        let (declaration, signature) = (*declaration, Arc::clone(signature));
        let Some(function) = signature.function() else { return Operand::Checked(self.error_expression()) };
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
                return Operand::Checked(self.arguments_alone(arguments, true));
            }
            let least = if is_variadic { " at least" } else { "" };
            let message = format!(
                "this function takes{least} {} arguments, given {}",
                function.parameters.len(),
                arguments.len()
            );
            self.error(Code::ArgumentsInvalid, message, site.span, "called here");
            return Operand::Checked(self.arguments_alone(arguments, false));
        }
        let reported_before = self.body.diagnostics.len();
        let mut waits = false;
        let mut checked: Vec<Argument> = Vec::with_capacity(arguments.len());
        for (index, (&argument, &parameter)) in arguments.iter().zip(&function.parameters).enumerate() {
            if self.is_literal(argument)
                && !self.literal_argument_fits(argument, parameter)
                && self.overload_lost(site.named, declaration)
            {
                return Operand::Checked(self.arguments_alone(&arguments[index..], true));
            }
            let reported = self.body.diagnostics.len();
            let value = match self.waiting_check(argument, Some(parameter)) {
                Operand::Use(waiting) if !parameter.is_error() => {
                    waits = true;
                    checked.push(Argument::Use(waiting));
                    continue;
                }
                operand => self.operand_place(operand, Some(parameter)),
            };
            let mismatch = self.mismatch_find(reported, argument);
            if !self.value_argument_fits(argument, value, parameter) && self.overload_lost(site.named, declaration) {
                mismatch.map(|mismatch| self.body.diagnostics.remove(mismatch));
                return Operand::Checked(self.arguments_alone(&arguments[index + 1..], true));
            }
            if let Some(mismatch) = mismatch {
                self.parameter_label(mismatch, declaration, index);
            }
            checked.push(Argument::Value(value));
        }
        if waits && self.body.diagnostics.len() > reported_before {
            return Operand::Checked(self.error_expression());
        }
        if waits {
            let waiting = Use {
                form: UseForm::Call,
                name: String::new(),
                candidates,
                types: Vec::new(),
                nodes: arguments.iter().copied().map(FoldRef::syntax).collect(),
                arguments: checked,
                site,
                writing: false,
                node: None,
                fits: Vec::new(),
            };
            return self.use_check(waiting, expected);
        }
        let values = checked.into_iter().filter_map(|argument| match argument {
            Argument::Value(value) => Some(value),
            _ => None,
        });
        let mut values: Vec<u32> = values.collect();
        for &argument in &arguments[function.parameters.len()..] {
            values.push(self.variadic_argument_check(argument));
        }
        let instance = Instance::of(self.db, declaration);
        if let Some(missed) = self.clause_missed(instance, &signature) {
            if self.overload_lost(site.named, declaration) {
                self.path_ended = true;
            } else {
                self.requirement_report(declaration, missed, site.span);
            }
            return Operand::Checked(self.error_expression());
        }
        let called = self.call_push(instance, function, &values, site.trap);
        if self.body.diagnostics.len() > reported_before {
            self.calls_mistaken.insert(called);
        }
        Operand::Checked(called)
    }

    /// The mismatch an argument was reported with, past the first `reported` diagnostics: the one at the argument
    /// itself, not one inside it, which is about another place.
    pub(super) fn mismatch_find(&self, reported: usize, argument: NodeIndex) -> Option<usize> {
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
    pub(super) fn parameter_label(&mut self, mismatch: usize, declaration: Declaration, index: usize) {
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
        nodes.find(|&node| self.names_function(node))
    }

    /// The error of a use whose fits differ only in the types they take for functions' names, which take no part in the
    /// choice, R-313; `None` where they differ in more.
    pub(super) fn function_name_undecided(&self, checked: &Use, fits: &[u32]) -> Option<Diagnostic> {
        let parameters = |fit: &u32| &checked.fits[*fit as usize].function.parameters;
        let named = self.argument_naming_function(&checked.nodes)?;
        let (compared, others) = fits.split_first()?;
        for (position, &argument) in checked.nodes.iter().enumerate() {
            let is_same = others.iter().all(|other| parameters(other)[position] == parameters(compared)[position]);
            if !is_same && self.argument_naming_function(&[argument]).is_none() {
                return None;
            }
        }
        let (name, name_span) = self.function_name_shown(named);
        let count = fits.len();
        let message =
            format!("{count} overloads take this call, and the function `{name}` takes no part in the choice");
        let error = Diagnostic::error(Code::OverloadAmbiguous, message)
            .with_primary(checked.site.span, "called here")
            .with_secondary(name_span, "a function's name")
            .with_help(format!("give it a type first, `let chosen: fn(...) -> ... = {name};`"));
        Some(self.fits_named(error, checked, fits))
    }

    /// What an argument is, for an error: its type, the ones it may have, or that it has none of its own.
    fn argument_shown(&self, checked: &Use, given: &[GivenTypes], position: usize) -> String {
        let types: Vec<String> = given[position].iter().map(|&written| format!("`{}`", self.name(written))).collect();
        if !types.is_empty() {
            return types.join(" or ");
        }
        match self.argument_naming_function(&checked.nodes[position..=position]) {
            Some(named) => format!("the function `{}`", self.function_name_shown(named).0),
            None => "a literal".to_owned(),
        }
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
