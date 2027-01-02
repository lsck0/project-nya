//! Functions and calls: what a callee names, the functions a call may mean, R-186, and the call itself. The item
//! "functions and calls" of P1a is this file's. For the checker of a body, whose entry is `call_operand`:
//!
//! 1. `callees_find` finds what the callee names: functions, what is attached to a receiver's type, or a value.
//! 2. `attached_operand` collects the candidates of a method's call and passes the receiver first.
//! 3. Where there is a choice, `candidates_call` of `candidates.rs` reads the arguments as a use, and `use_check` of
//!    `uses.rs` decides it.
//! 4. `function_call` checks the arguments of a call without a choice, each into its parameter's type.
//! 5. `call_push` writes the call as a row.

use std::sync::Arc;

use super::candidates::{AttachedKey, FitAsk, WaitingCall, Written, attached_find};
use super::clauses::{Missed, requirement_missed};
use super::generics::{CompileTimeKind, Members};
use super::integers::Operand;
use super::names::{Found, name_find, path_names, type_member};
use super::operator_uses::OperatorWritten;
use super::patterns::variant_index;
use super::places::{Indexed, is_malformed_number};
use super::signatures::{constant_named_type, is_type_declaration, names_function_type};
use super::uses::{Argument, CallSite, GivenTypes, Scratch, Use, UseForm, row_count};
use super::{
    BodyChecker, Db, Expression, FunctionSignature, Implementation, Owner, Signature, SignatureKind, Type,
    declaration_kind, declaration_name_span, declaration_span, is_meta_handle, name_lost, prelude, prelude_broken,
};
use crate::database::{
    self as queries, Declaration, DeclarationKind, Instance, declaration_name, instance_index, name_text,
};
use crate::diagnostic::{Code, Diagnostic, Label, Span};
use crate::precedence::FoldRef;
use crate::query::Target;
use crate::syntax::{NodeIndex, NodeKind};

/// Whether a name is one of an operator behind its operand, `_!`, and not an index's.
pub(super) fn is_postfix_operator(name: &str) -> bool {
    let symbol = name.strip_prefix('_').unwrap_or_default();
    !symbol.is_empty() && !symbol.contains(['[', '_']) && !symbol.starts_with(|first: char| first.is_alphanumeric())
}

/// What a callee names: functions to choose among, those `Inherited` by a distinct type with the signatures it has them
/// with, R-033, a function no declaration tells of, or, once reported, what is none.
pub(super) enum Callees {
    Functions(Vec<Declaration>),
    Inherited(Scratch<Candidate>),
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
    Later(&'static str),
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
#[derive(Clone)]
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
        if let SignatureKind::Attached(attached) = &self.signature.kind {
            Some(attached.owner)
        } else if let SignatureKind::Operator(operator) = &self.signature.kind {
            Owner::of(db, operator.owner)
        } else {
            None
        }
    }
}

/// The arguments of a call: the types it gives, and what it gives at run time.
pub(super) struct CallArguments {
    pub(super) types: Scratch<Type>,
    pub(super) values: Scratch<FoldRef>,
}

/// The first argument of a method's call or the operand of `(_[_])` or `(_!)`, before the choice, and whether its place
/// demands the writing one of a pair, R-278. Its `operator` is the name of an operator behind its operand, `_!`, which
/// passes as any operand does, R-192.
pub(super) struct ReceiverTaken {
    pub(super) argument: Argument,
    pub(super) node: NodeIndex,
    pub(super) writing: bool,
    pub(super) operator: Option<String>,
}

impl BodyChecker<'_> {
    /// The rows the body holds so far, which a receiver or an operand reached later is told from.
    pub(super) fn expression_count(&self) -> u32 {
        row_count(self.body.expressions.len())
    }

    /// A callee that names no function, a value: an error unless its type is a function's, R-263.
    fn callee_value_check(&mut self, callee: NodeIndex) -> Callees {
        let checked = self.expression_check(callee, None);
        self.callee_with_value(checked, callee)
    }

    /// A checked value as a callee, an error unless its type is a function's, R-061.
    fn callee_with_value(&mut self, checked: u32, callee: NodeIndex) -> Callees {
        let found = self.type_of(checked);
        if found.as_function(self.db).is_some() || found.as_c_function(self.db).is_some() {
            return Callees::Value(checked);
        }
        if is_meta_handle(self.db, found) {
            return Callees::Later("P5");
        }
        if !found.is_error() {
            let message = if found.is_never(self.db) {
                "a value of `noreturn` never exists, so there is nothing to call".to_owned()
            } else {
                format!("a value of type `{}` is no function", self.name(found))
            };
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
                        if attached.is_empty() && self.is_meta_function_later(callee, name) {
                            return Callees::Later("P5");
                        }
                        let inherited = self.type_inherited(object, name);
                        if attached.is_empty() && !inherited.is_empty() {
                            return Callees::Inherited(inherited);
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
                        let start = self.expression_count();
                        let writing = self.receivers_written.contains(&object);
                        let place = match self.index_operand(object, writing) {
                            Indexed::Waiting(waiting) if !self.waiting_candidates(waiting, name).is_empty() => {
                                return Callees::WaitingMethod { waiting, object };
                            }
                            Indexed::Waiting(waiting) => self.indexed_place(Indexed::Waiting(waiting)),
                            Indexed::Place(place) => place,
                        };
                        let reached = [start, self.expression_count()];
                        let receiver = Receiver { place, node: object, reached, writing };
                        return self.receiver_callees(receiver, callee, name);
                    }
                    None => {
                        let start = self.expression_count();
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
                                let reached = [start, self.expression_count()];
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
            Found::Scalar(_) | Found::Lanes(_) | Found::TypeOfTypes => {
                let message = format!("`{name}` is a type; a conversion is written `{name}.(value)`");
                self.error(Code::KindWrong, message, span, "called here");
                Callees::NoFunction
            }
            Found::Scope(_) | Found::Mark(_) => {
                self.error(Code::KindWrong, format!("`{name}` is no function"), span, "called here");
                Callees::NoFunction
            }
            Found::Nothing { silent: false } if self.is_meta_function_later(callee, name) => Callees::Later("P5"),
            missing @ (Found::Private(_) | Found::Unset(_) | Found::Nothing { .. }) => {
                self.body.diagnostics.extend(missing.missing(self.db, "function", name, span));
                Callees::Unknown
            }
        }
    }

    /// Reports a call of a declaration that is no function.
    pub(super) fn callee_no_function_report(&mut self, declaration: Declaration, name: &str, span: Span) -> Callees {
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
        let owner = self
            .type_argument_named(object)
            .map_or_else(|| self.type_declared_named(object), |argument| Owner::of(self.db, argument));
        let candidates = owner.map(|owner| self.attached_candidates(owner, name)).unwrap_or_default();
        candidates.into_iter().map(|candidate| candidate.declaration).collect()
    }

    /// The functions that the distinct type a node names has of its base under a name, R-033.
    pub(super) fn type_inherited(&self, object: NodeIndex, name: &str) -> Scratch<Candidate> {
        let declared = || {
            let Owner::Declared(declared) = self.type_declared_named(object)? else { return None };
            Some(Type::named(self.db, declared))
        };
        let named = self.type_argument_named(object).or_else(declared);
        let distinct = named.filter(|named| named.distinct_base(self.db).is_some());
        distinct.map(|distinct| self.type_candidates(distinct, name)).unwrap_or_default()
    }

    /// The type argument a node names where no local has its name.
    fn type_argument_named(&self, object: NodeIndex) -> Option<Type> {
        let is_local = self.view.kind(object) == NodeKind::Identifier && self.local_find(object).is_some();
        if is_local { None } else { self.type_argument_find(object) }
    }

    /// The type of the prelude or of a declaration that a node names, by what is attached to it.
    fn type_declared_named(&self, object: NodeIndex) -> Option<Owner> {
        let is_other = self.view.kind(object) != NodeKind::Identifier
            || self.local_find(object).is_some()
            || self.parameter_find(object).is_some();
        if is_other {
            return None;
        }
        let found = name_find(self.db, self.scope_at(object), self.view.token_text(object));
        if let Found::Scalar(scalar) = found {
            return Some(Owner::Scalar(scalar));
        }
        let Found::Declarations(named) = found else { return None };
        let is_type = declaration_kind(self.db, named.first()) == Some(DeclarationKind::Type);
        is_type.then(|| Owner::Declared(named.first()))
    }

    /// `node` as the first argument of an attached function, `writing` when its place is to be written, as it is where
    /// the call was found to write it before: the receiver's type and the arguments choose the function, never the
    /// place of the call, so a second look chooses the same.
    pub(super) fn receiver_reach(&mut self, node: NodeIndex, writing: bool) -> Receiver {
        let writing = writing || self.receivers_written.contains(&node);
        let start = self.expression_count();
        let place = self.place_check(node, writing);
        Receiver { place, node, reached: [start, self.expression_count()], writing }
    }

    /// The type a receiver's attached functions are found by: its own or, of a pointer, what it points to.
    pub(super) fn receiver_base(&self, receiver: Receiver) -> Type {
        self.pointee_or_self(self.receiver_type(receiver))
    }

    pub(super) fn pointee_or_self(&self, written: Type) -> Type {
        written.pointee(self.db).map_or(written, |(pointee, _)| pointee)
    }

    /// The one function a declared type has attached under a name; `None` for none and for several.
    pub(super) fn attached_function(&self, owner: Declaration, name: &str) -> Option<Declaration> {
        let key = AttachedKey { owner: Owner::Declared(owner), name };
        let found = attached_find(self.db, self.scope.file, key);
        match found.as_slice() {
            [only] => Some(only.declaration),
            _ => None,
        }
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
        let mut checked = Use::new(UseForm::Call, site);
        checked.candidates = self.type_candidates(self.result, "from_residual");
        checked.nodes.push(FoldRef::syntax(node));
        checked.arguments.push(Argument::Value(residual));
        let (given, expected) = (self.arguments_given(&checked), Some(self.result));
        let ask = FitAsk { checked: &checked, given: &given, expected, index: 0 };
        let takes = |index: usize| self.candidate_fits(&FitAsk { index, ..ask }, &mut Vec::new()).is_ok();
        if !(0..checked.candidates.len()).any(takes) {
            return None;
        }
        let converted = self.use_check(checked, expected);
        Some(self.operand_place(converted, expected))
    }

    /// The member `name` of a receiver's type when it names a function type, a method whose body is missing.
    pub(super) fn receiver_function_type(&self, written: Type, name: &str) -> Option<Declaration> {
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
            candidates.extend(self.attached_candidates(Owner::Free, name).iter().cloned());
        }
        if candidates.is_empty() {
            self.attached_missing_report(name, &[written], site.span);
            return Operand::Checked(self.folds_alone(arguments));
        }
        let operator = is_postfix_operator(name).then(|| name.to_owned());
        let receiver = ReceiverTaken { argument: Argument::Place(receiver), node: receiver.node, writing, operator };
        self.candidates_call(candidates, Some(receiver), Written { arguments, expected, site })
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

    /// A call over a type that only an instance knows, judged by its count of arguments and its result's type.
    pub(super) fn call_unknown(&mut self, signature: &Signature, given: usize, span: Span) -> u32 {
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

    /// An operator by its name, `_.._`, over its operands: the prelude's free one, R-278, or one that an operand's type
    /// declares, as `char` does `_..=_`, R-108.
    pub(super) fn operator_name_call(
        &mut self,
        name: &str,
        operands: &[FoldRef],
        operator: NodeIndex,
        expected: Option<Type>,
    ) -> u32 {
        let span = self.view.token_span(operator);
        if self.attached_candidates(Owner::Free, name).is_empty() {
            if !prelude_broken(self.db) {
                self.error(Code::OperatorUnknown, format!("no operator `({name})` is declared"), span, "not found");
            }
            return self.folds_alone(operands);
        }
        let called = self.named_operator_call(OperatorWritten { name, operator }, operands, expected);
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
        let callees = self.callees_find(callee);
        let meant = if let Callees::Functions(functions) = &callees {
            functions.first().copied()
        } else if let Callees::Inherited(candidates) = &callees {
            candidates.first().map(|candidate| candidate.declaration)
        } else {
            None
        };
        if let Some(meant) = meant {
            self.seen_at(callee).uses(self.callee_span(callee), Target::Declaration(meant));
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
        let operands: Scratch<FoldRef> = arguments.iter().copied().map(FoldRef::syntax).collect();
        if let Some(name) = self.free_operator_named(callee) {
            return self.named_operator_call(OperatorWritten { name: &name, operator: callee }, &operands, expected);
        }
        let candidates = match self.callees_find(callee) {
            Callees::Functions(functions) => self.candidates_of(functions.into_iter()),
            Callees::Inherited(candidates) => candidates,
            Callees::Method(receiver) => {
                let (name, span) = self.member_name(callee);
                let site = CallSite { named: receiver.node, span, trap: span.start };
                return self.attached_operand(name, receiver, &operands, false, expected, site);
            }
            Callees::WaitingMethod { waiting, object } => {
                let (name, span) = self.member_name(callee);
                let site = CallSite { named: object, span, trap: span.start };
                let arguments = &operands;
                let call = WaitingCall { waiting, object, name, arguments, writing: false, expected, site };
                return self.waiting_receiver_call(call);
            }
            Callees::Value(value) => {
                return Operand::Checked(self.function_value_call(value, callee, arguments, node));
            }
            Callees::Known(known) => {
                return Operand::Checked(self.known_function_call(known, callee, arguments, node));
            }
            Callees::Unknown => return Operand::Checked(self.arguments_alone(arguments, true)),
            // Its arguments may be of a kind that only its phase brings, a scope.
            Callees::Later(phase) => return Operand::Checked(self.value_waits(phase)),
            Callees::NoFunction => return Operand::Checked(self.arguments_alone(arguments, false)),
        };
        let site = CallSite { named: callee, span: self.callee_span(callee), trap: self.view.start(node) };
        if let [Candidate { declaration, signature }, ..] = candidates.as_slice()
            && let SignatureKind::Primitive(primitive) = signature.kind
        {
            self.seen_at(callee).uses(site.span, Target::Declaration(*declaration));
            return Operand::Checked(self.primitive_call(primitive, arguments, node, site.span));
        }
        let mut results: Scratch<Type> = Scratch::new();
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
            _ => self.candidates_call(candidates, None, Written { arguments: &operands, expected, site }),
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
    pub(super) fn requirement_report(&mut self, declaration: Declaration, missed: Missed, span: Span) {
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
        candidates: Scratch<Candidate>,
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
        let mut checked: Scratch<Argument> = Scratch::new();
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
            let mut waiting = Use::new(UseForm::Call, site);
            waiting.candidates = candidates;
            waiting.nodes.extend(arguments.iter().copied().map(FoldRef::syntax));
            waiting.arguments = checked;
            if self.is_argument_in_error(&waiting) {
                return Operand::Checked(self.error_expression());
            }
            return self.use_check(waiting, expected);
        }
        let values = checked.iter().filter_map(|&argument| self.argument_value(argument));
        let mut values: Scratch<u32> = values.collect();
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
    pub(super) fn overload_lost(&self, callee: NodeIndex, found: Declaration) -> bool {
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
        let parameters = |fit: &u32| checked.fits[*fit as usize].function.parameters();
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
    pub(super) fn argument_shown(&self, checked: &Use, given: &GivenTypes, position: usize) -> String {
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
                    Found::Scalar(_) | Found::Lanes(_) | Found::TypeOfTypes => true,
                    Found::Declarations(named) => is_type_declaration(self.db, named.first()),
                    Found::Scope(_) | Found::Mark(_) | Found::Private(_) | Found::Unset(_) | Found::Nothing { .. } => {
                        false
                    }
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
    pub(super) fn arguments_of_error_check(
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
    pub(super) fn folds_alone(&mut self, arguments: &[FoldRef]) -> u32 {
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
    pub(super) fn literal_refused(&mut self, argument: FoldRef) -> bool {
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
