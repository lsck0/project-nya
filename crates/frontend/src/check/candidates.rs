//! Which functions a use may mean, and whether each takes its arguments, R-186, R-282. The checker of a body asks it
//! for each use that `calls.rs` and `operator_uses.rs` read:
//!
//! 1. `waiting_receiver_call` and `waiting_candidates` find what each type of a receiver that waits has attached.
//! 2. `candidate_fits` says whether one candidate takes the arguments, binding its compile time parameters by them.
//! 3. `argument_bindings` and `binding_complete` bind them argument by argument, and from what the place wants.
//! 4. `binding_fit` asks whether the arguments without a type fit what is bound, and whether the clauses hold.
//! 5. `none_fits_report` says why no candidate takes a use, where none does.

use std::sync::Arc;

use harness::intern::NameId;

use super::c_interop::long_double_help;
use super::calls::{CallArguments, Candidate, Receiver, ReceiverTaken};
use super::clauses::{Missed, open_requirement_missed, requirement_missed};
use super::generics::{Members, function_substitute, is_parameter_around, members_of, pattern_name};
use super::input::is_index_operator;
use super::integers::Operand;
use super::names::{OwnMembers, path_names, path_texts, path_walk, type_members};
use super::open_values::OpenPart;
use super::operators::{
    Attached, attached_key, is_operator_name, operator_key, operator_shown, owner_named, struct_fields_named,
};
use super::union_conversions::is_union;
use super::uses::{
    Argument, CallSite, Fit, FitFunction, GivenTypes, Passing, Scratch, Use, UseForm, UseName, WidenAsk, is_integer,
    row_count,
};
use super::values::is_cyclic;
use super::{
    BodyChecker, Db, Expression, FieldSignature, Implementation, ImportedFile, Owner, Place, Signature, SignatureKind,
    Type, TypeKey, declaration_kind, declaration_name_span, is_meta_handle, prelude,
};
use crate::database::{
    self as queries, Declaration, DeclarationKind, Program, SourceFile, declaration_name, name_text,
};
use crate::diagnostic::{Code, Diagnostic, FileId, Span};
use crate::lang::Scalar;
use crate::precedence::FoldRef;
use crate::syntax::{NodeIndex, NodeKind};

/// An `@implicit` variant whose payload takes a value, and the compile time arguments bound with it.
pub(super) struct ImplicitBinding {
    variant: NameId,
    arguments: Vec<Option<Type>>,
}
const _: () = assert!(size_of::<ImplicitBinding>() == 32);

/// The compile time arguments of a candidate known so far, and how the arguments that gave them pass.
pub(super) struct Binding {
    bound: Scratch<Option<Type>>,
    passing: Passing,
}

/// An argument that its parameter, `wanted` as far as it is bound, does not take.
#[derive(Clone, Copy)]
struct Mismatch {
    position: usize,
    wanted: Type,
}

/// The compile time arguments of a candidate, how the arguments that bound them pass, and whether its result names one
/// that only the default of an open argument bound.
struct Completed {
    arguments: Vec<Type>,
    passing: Passing,
    is_open: bool,
}

/// Why a candidate does not take a use's arguments: their count, one of them by its index, a receiver's 0, with its
/// parameter's type as far as it was bound, a clause that does not hold, or a compile time parameter that nothing binds,
/// by its index.
pub(super) enum Misfit {
    Count,
    Argument { position: usize, wanted: Type },
    Requirement(Missed),
    Unbound(usize),
}

/// Why one of the candidates of a use, by its index, does not take the arguments.
pub(super) struct CandidateMisfit {
    pub(super) candidate: usize,
    pub(super) misfit: Misfit,
}

/// What one candidate of a use is asked of: the use, the types its arguments may have, the type its place wants and the
/// candidate by its index.
#[derive(Clone, Copy)]
pub(super) struct FitAsk<'ask> {
    pub(super) checked: &'ask Use,
    pub(super) given: &'ask GivenTypes,
    pub(super) expected: Option<Type>,
    pub(super) index: usize,
}

impl FitAsk<'_> {
    fn signature(&self) -> &Signature {
        &self.checked.candidates[self.index].signature
    }
}

/// An argument against its parameter: where it stands, the pattern the parameter is, the type written and whether it
/// may widen.
#[derive(Clone, Copy)]
pub(super) struct Taking {
    pub(super) position: usize,
    pub(super) parameter: Type,
    pub(super) written: Type,
    pub(super) widens: bool,
}

/// A call of what each type of a receiver that waits has attached: the receiver's use and node, the name, the
/// arguments after it, whether its place is written, and where the call stands.
pub(super) struct WaitingCall<'call> {
    pub(super) waiting: u32,
    pub(super) object: NodeIndex,
    pub(super) name: &'call str,
    pub(super) arguments: &'call [FoldRef],
    pub(super) writing: bool,
    pub(super) expected: Option<Type>,
    pub(super) site: CallSite,
}

/// The arguments a call is written with, the type its place wants and where it stands.
#[derive(Clone, Copy)]
pub(super) struct Written<'call> {
    pub(super) arguments: &'call [FoldRef],
    pub(super) expected: Option<Type>,
    pub(super) site: CallSite,
}

/// What an attached function is looked for by: its owner, a free operator's `Free`, and its name.
#[derive(Clone, Copy)]
pub(super) struct AttachedKey<'name> {
    pub(super) owner: Owner,
    pub(super) name: &'name str,
}

/// The files whose attachments are looked at, and the file that sees them.
#[derive(Clone, Copy)]
struct SeenFrom<'files> {
    around: SourceFile,
    files: &'files [SourceFile],
}

/// The choices of types that a generic candidate is tried with where several arguments may have several types.
pub(super) const BINDINGS_MAX: usize = 1024;

impl BodyChecker<'_> {
    /// A call of what each type that a waiting receiver may have has attached under `name`, whose receiver waits with it,
    /// R-282.
    pub(super) fn waiting_receiver_call(&mut self, call: WaitingCall<'_>) -> Operand {
        let WaitingCall { waiting, object, name, arguments, writing, expected, site } = call;
        let candidates = self.waiting_candidates(waiting, name);
        let receiver = ReceiverTaken { argument: Argument::Use(waiting), node: object, writing, operator: None };
        self.candidates_call(candidates, Some(receiver), Written { arguments, expected, site })
    }

    /// The object of a member where it is a call or an operator, which may wait itself; `None` for any other, a place.
    pub(super) fn object_operand(&mut self, object: NodeIndex) -> Option<Operand> {
        let node = self.node_named(object.into())?;
        let may_wait = matches!(self.view.kind(node), NodeKind::Call | NodeKind::Chain);
        may_wait.then(|| {
            let operand = self.waiting_check(object, None);
            if matches!(operand, Operand::Group { .. }) {
                return Operand::Checked(self.operand_place(operand, None));
            }
            self.operand_close(operand)
        })
    }

    /// The functions that each type a waiting receiver may have has attached under a name, R-282.
    pub(super) fn waiting_candidates(&self, waiting: u32, name: &str) -> Scratch<Candidate> {
        let mut candidates: Scratch<Candidate> = Scratch::new();
        for &given in &self.uses[waiting as usize].results() {
            for candidate in self.method_candidates(self.pointee_or_self(given), name).iter() {
                if !candidates.iter().any(|known| known.declaration == candidate.declaration) {
                    candidates.push(candidate.clone());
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
        if types.iter().any(|&written| is_meta_handle(self.db, self.pointee_or_self(written))) {
            self.value_waits("P5");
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

    /// How an argument passed by value stands where the pattern `parameter` is wanted. The parameter that is a bare `$T`
    /// takes a value, so a pointer given for it binds what it points to and is read, R-283; only one whose `T` is a
    /// pointer already takes the pointer itself. A receiver or an operand was read by `place_bind` before.
    fn argument_bind(&self, parameter: Type, given: Type, bound: &mut Vec<Option<Type>>) -> Option<Passing> {
        let TypeKey::Parameter(index) = *parameter.key(self.db) else {
            return self.value_bind(parameter, given, bound);
        };
        let Some((pointee, _)) = given.pointee(self.db) else { return self.value_bind(parameter, given, bound) };
        let is_known = bound.get(index as usize).is_some_and(Option::is_some);
        let as_pointer = if is_known { self.value_bind(parameter, given, bound) } else { None };
        as_pointer.or_else(|| self.value_bind(parameter, pointee, bound))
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
            let converts =
                given.passes_as(self.db, parameter) || self.conversions.converts_or_reads(self.db, given, parameter);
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
        if let Some((pointee, _)) = given.pointee(self.db)
            && bindings.is_empty()
            && is_union(self.db, parameter)
        {
            bindings = self.implicit_bindings(parameter, pointee, bound);
        }
        if bindings.len() != 1 {
            return None;
        }
        let arguments = bindings.pop()?.arguments;
        bound.clear();
        bound.extend_from_slice(&arguments);
        Some(Passing::Converted)
    }

    /// Whether `given` is the pattern `parameter`, binding the parameters it names only where it is.
    pub(super) fn parameter_bind(&self, parameter: Type, given: Type, bound: &mut Vec<Option<Type>>) -> bool {
        let mut tried: Scratch<Option<Type>> = Scratch::new();
        tried.extend_from_slice(bound);
        let is_bound = parameter.bind(self.db, given, &mut tried);
        if is_bound {
            bound.clear();
            bound.extend_from_slice(&tried);
        }
        is_bound
    }

    /// The `@implicit` variants of the pattern `parameter` whose payload takes a value of `given`. Two of them bind
    /// nothing, an error that names both, R-120.
    pub(super) fn implicit_bindings(
        &self,
        parameter: Type,
        given: Type,
        bound: &[Option<Type>],
    ) -> Vec<ImplicitBinding> {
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
    pub(super) fn ambiguous_binding(&self, candidate: &Candidate, position: usize, given: &[Type]) -> Option<String> {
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
    /// 2. `binding_complete` binds the others: from the expected type through its result, then from the default type of
    ///    each open argument, R-261, and last a `$` parameter from the function a name gives.
    /// 3. `binding_fit` asks whether the untyped arguments fit what is bound, and its clauses hold.
    pub(super) fn candidate_fits(&self, ask: &FitAsk<'_>, fits: &mut Vec<Fit>) -> Result<(), Misfit> {
        let FitAsk { checked, given, index, .. } = *ask;
        let signature = &checked.candidates[index].signature;
        let Some(function) = signature.function() else { return Err(Misfit::Count) };
        if function.parameters.len() != checked.arguments.len() {
            return Err(Misfit::Count);
        }
        if signature.parameters.is_empty() && signature.type_arguments.is_empty() {
            let passing = self.plain_passing(checked, signature, given)?;
            fits.push(self.binding_fit(ask, Completed { arguments: Vec::new(), passing, is_open: false })?);
            return Ok(());
        }
        let mut bound: Scratch<Option<Type>> = Scratch::new();
        bound.resize(signature.parameters.len(), None);
        for (argument, &written) in signature.type_arguments.iter().zip(&checked.types) {
            bound[argument.parameter as usize] = Some(written);
        }
        let mut bindings: Scratch<Binding> = Scratch::new();
        bindings.push(Binding { bound, passing: Passing::Exact });
        for position in 0..checked.arguments.len() {
            bindings = self.argument_bindings(ask, position, bindings)?;
        }
        let mut misfit = Misfit::Count;
        let before = fits.len();
        for binding in bindings.drain(..) {
            let completed = self.binding_complete(ask, binding);
            match completed.and_then(|completed| self.binding_fit(ask, completed)) {
                Ok(fit) => fits.push(fit),
                Err(missed) => misfit = missed,
            }
        }
        if fits.len() == before { Err(misfit) } else { Ok(()) }
    }

    /// How the arguments pass a candidate that has no compile time parameters, which binds nothing: each argument by the
    /// closest of the types it may have, the farthest of them all.
    pub(super) fn plain_passing(
        &self,
        checked: &Use,
        signature: &Signature,
        given: &GivenTypes,
    ) -> Result<Passing, Misfit> {
        let function = signature.function().ok_or(Misfit::Count)?;
        // A core shift takes a count that is no other type than one, R-116.
        let is_core_shift =
            checked.form == UseForm::Shift && matches!(function.implementation, Implementation::Intrinsic(_));
        let mut passing = Passing::Exact;
        let mut unbound: Vec<Option<Type>> = Vec::new();
        for (position, &parameter) in function.parameters.iter().enumerate() {
            let types = &given[position];
            if types.is_empty() {
                continue;
            }
            let is_one = self.is_of_one_type(checked.arguments[position], types);
            let widens =
                self.operand_widens(WidenAsk { form: checked.form, given, parameters: &function.parameters, position });
            let mut closest: Option<Passing> = None;
            for &written in types.iter() {
                if is_core_shift && position == 1 && !self.is_shift_count(written) {
                    continue;
                }
                let taking = Taking { position, parameter, written, widens };
                let found = if checked.form.is_place(position) {
                    self.place_bind(checked, taking, &mut unbound)
                } else {
                    self.argument_bind(parameter, written, &mut unbound)
                        .or_else(|| self.unwritten_bind(taking, &mut unbound))
                };
                let is_taken = |&found: &Passing| is_one || found != Passing::Converted;
                closest = closest.into_iter().chain(found.filter(is_taken)).min();
            }
            passing = passing.max(closest.ok_or(Misfit::Argument { position, wanted: parameter })?);
        }
        Ok(passing)
    }

    /// The bindings of a candidate that its argument at `position` leaves of those that the ones before it did. An
    /// argument that may have several types fits exactly alone, R-282, and one of no type leaves all. Where none is left,
    /// the misfit holds the parameter's type under the first of those before.
    pub(super) fn argument_bindings(
        &self,
        ask: &FitAsk<'_>,
        position: usize,
        before: Scratch<Binding>,
    ) -> Result<Scratch<Binding>, Misfit> {
        let FitAsk { checked, given, .. } = *ask;
        let signature = ask.signature();
        let types = &given[position];
        let parameter = signature.function().map_or(Type::ERROR, |function| function.parameters[position]);
        if types.is_empty() {
            let mut bindings = before;
            let argument = checked.arguments[position];
            let first = bindings[0].bound.clone();
            bindings.retain_mut(|binding| self.parts_bind(argument, parameter, &mut binding.bound));
            if bindings.is_empty() {
                return Err(Misfit::Argument { position, wanted: parameter.substitute_bound(self.db, &first) });
            }
            return Ok(bindings);
        }
        if let Some(taken) = signature.known_function_taken(self.db, parameter) {
            // A receiver is a value of the run, never the function a `$` parameter takes, R-185.
            if checked.form.is_place(position) {
                return Err(Misfit::Argument { position, wanted: parameter });
            }
            let mut bindings = before;
            bindings.retain_mut(|binding| self.known_function_bind(taken, checked.nodes[position], &mut binding.bound));
            return if bindings.is_empty() {
                Err(Misfit::Argument { position, wanted: parameter })
            } else {
                Ok(bindings)
            };
        }
        // The shape `Unsigned` alone does not make a count one of the shifts of `language/core`, R-116.
        let is_core_shift = checked.form == UseForm::Shift
            && signature.function().is_some_and(|shift| matches!(shift.implementation, Implementation::Intrinsic(_)));
        let parameters = signature.function().map_or(&[][..], |function| &function.parameters);
        let widens = self.operand_widens(WidenAsk { form: checked.form, given, parameters, position });
        let is_one = self.is_of_one_type(checked.arguments[position], types);
        let is_binding = signature.is_binding(position);
        let mut bindings: Scratch<Binding> = Scratch::new();
        for binding in &before {
            for &written in types {
                // A type that is no count is one the count that waits does not have, and the others are tried, R-282.
                if is_core_shift && position == 1 && !self.is_shift_count(written) {
                    continue;
                }
                let mut bound = binding.bound.clone();
                let taking = Taking { position, parameter, written, widens };
                let mut passing = if checked.form.is_place(position) {
                    self.place_bind(checked, taking, &mut bound)
                } else {
                    self.argument_bind(parameter, written, &mut bound)
                };
                if passing.is_none() && !is_binding {
                    passing = self.bound_convert(checked, taking, &binding.bound);
                }
                if passing.is_none() && !checked.form.is_place(position) {
                    passing = self.unwritten_bind(taking, &mut bound);
                }
                let is_taken = |&passing: &Passing| is_one || passing != Passing::Converted;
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
        if bindings.is_empty() {
            let wanted = parameter.substitute_bound(self.db, &before[0].bound);
            return Err(Misfit::Argument { position, wanted });
        }
        Ok(bindings)
    }

    /// How a value converts into the type of a parameter that writes a `T` already bound, R-279: that type is judged as
    /// one written out.
    fn bound_convert(&self, checked: &Use, taking: Taking, bound: &[Option<Type>]) -> Option<Passing> {
        let known = taking.parameter.substitute_bound(self.db, bound);
        if known == taking.parameter || known.is_generic(self.db) {
            return None;
        }
        if checked.form.is_place(taking.position) {
            return self.place_bind(checked, Taking { parameter: known, ..taking }, &mut Vec::new());
        }
        self.value_bind(known, taking.written, &mut Vec::new())
    }

    /// A `*T` where a `*mut T` is wanted, which fits only if it could be written through.
    pub(super) fn unwritten_bind(&self, taking: Taking, bound: &mut Vec<Option<Type>>) -> Option<Passing> {
        let Taking { position, parameter, written, .. } = taking;
        let (Some((pattern, true)), Some((pointee, false))) = (parameter.pointee(self.db), written.pointee(self.db))
        else {
            return None;
        };
        self.parameter_bind(pattern, pointee, bound).then_some(Passing::Unwritable(row_count(position)))
    }

    /// How a receiver or an operand of type `written` stands where the pattern `parameter` is wanted, R-185, R-192: by
    /// its address, or by its value, read through a pointer.
    pub(super) fn place_bind(&self, checked: &Use, taking: Taking, bound: &mut Vec<Option<Type>>) -> Option<Passing> {
        let Taking { position, parameter, written, widens } = taking;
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
                passing @ (Passing::Exact | Passing::Converted | Passing::Unwritable(_)) => Some(passing),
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
            return Some(Passing::Unwritable(row_count(position)));
        }
        let narrows = !writes && pointed.is_some_and(|(_, mutable)| mutable);
        Some(if narrows { Passing::Converted } else { Passing::Exact })
    }

    /// Whether a place is written, one behind an index too, which was reached to be read and whose writing overload
    /// takes what holds it, R-278.
    pub(super) fn may_be_written(&self, mut place: u32) -> bool {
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
    fn binding_complete(&self, ask: &FitAsk<'_>, binding: Binding) -> Result<Completed, Misfit> {
        let Binding { mut bound, mut passing } = binding;
        let FitAsk { checked, given, expected, .. } = *ask;
        let signature = ask.signature();
        let Some(function) = signature.function() else { return Err(Misfit::Count) };
        if let Some(expected) = expected {
            let mut tried = bound.clone();
            if function.result.bind(self.db, expected, &mut tried) {
                bound = tried;
            } else {
                function.result.bind_open(self.db, expected, &mut bound);
            }
        }
        let result_names = |index: usize| function.result.names(self.db, Type::parameter(self.db, row_count(index)));
        let mut is_open = false;
        let part = |position: usize| OpenPart { node: checked.nodes[position], argument: checked.arguments[position] };
        // What a call gives says a `$T` before a literal does, R-084.
        let positions = 0..function.parameters.len();
        let is_typed = |held| matches!(held, Argument::Value(_) | Argument::Use(_) | Argument::Asked(_));
        let is_never = |&position: &usize| given[position].first().is_some_and(|written| written.is_never(self.db));
        let holds_call = |position: &usize| !is_never(position) && self.holds(checked.arguments[*position], &is_typed);
        let literals = positions.clone().filter(|position| !holds_call(position) && !is_never(position));
        // What never returns binds only what nothing else does.
        let ordered = positions.clone().filter(holds_call).chain(literals).chain(positions.filter(is_never));
        for position in ordered.clone() {
            let parameter = function.parameters[position];
            if !given[position].is_empty() && !is_never(&position)
                || signature.known_function_taken(self.db, parameter).is_some()
            {
                continue;
            }
            let pointed = parameter.pointee(self.db).filter(|_| checked.form.is_place(position));
            let pattern = pointed.map_or(parameter, |(pointee, _)| pointee).substitute_bound(self.db, &bound);
            if !pattern.is_generic(self.db) {
                continue;
            }
            let known = bound.clone();
            let told = self.argument_told(ask, position, &bound);
            if let Some(default) = told.filter(|told| told.is_never(self.db)) {
                for (index, free) in bound.iter_mut().enumerate().filter(|(_, free)| free.is_none()) {
                    let is_named = pattern.names(self.db, Type::parameter(self.db, row_count(index)));
                    *free = is_named.then_some(default);
                }
                continue;
            }
            // Arguments of one `$T` default together, as operands do, R-282.
            let is_free = (0..bound.len()).any(|index| pattern == Type::parameter(self.db, row_count(index)));
            let told = told.or_else(|| {
                let is_beside = |&other: &usize| function.parameters[other] == parameter && given[other].is_empty();
                self.defaults_join(ordered.clone().filter(|other| is_free && is_beside(other)).map(part))
            });
            let bound_by_default = match told {
                Some(told) => self.argument_bind(pattern, told, &mut bound),
                None => self.default_bind(part(position), pattern, &mut bound),
            };
            let Some(bound_by_default) = bound_by_default else {
                return Err(Misfit::Argument { position, wanted: pattern });
            };
            passing = passing.max(bound_by_default);
            is_open |=
                expected.is_none() && (0..bound.len()).any(|index| known[index] != bound[index] && result_names(index));
        }
        for (position, &parameter) in function.parameters.iter().enumerate() {
            let Some(taken) = signature.known_function_taken(self.db, parameter) else { continue };
            if bound[taken.index].is_none() && !self.named_function_bind(taken, checked.nodes[position], &mut bound) {
                return Err(Misfit::Argument { position, wanted: parameter });
            }
        }
        // One that the result does not name is told by no place, so it is the one that the error names.
        let mut unbound = (0..bound.len()).filter(|&index| bound[index].is_none());
        if let Some(first) = unbound.next() {
            let named = [first].into_iter().chain(unbound).find(|&index| !result_names(index));
            // A result that is not of the type wanted is a misfit, whatever a literal would bind.
            if (expected.is_none() || named.is_some())
                && (0..checked.nodes.len()).any(|position| self.is_literal_binding(ask, position, &bound))
            {
                harness::not_supported("P5");
            }
            return Err(Misfit::Unbound(named.unwrap_or(first)));
        }
        Ok(Completed { arguments: bound.iter().copied().flatten().collect(), passing, is_open })
    }

    /// Whether the argument at `position` is a `.{ ... }` that binds a parameter still free: one that names its fields a
    /// `$T`, whose anonymous struct it makes, R-102, and a list the count of an `Array($T, $count)`, R-051.
    fn is_literal_binding(&self, ask: &FitAsk<'_>, position: usize, bound: &[Option<Type>]) -> bool {
        let literal = self.node_named(ask.checked.nodes[position]).filter(|&node| self.takes_its_type(node));
        let Some(literal) = literal.filter(|&node| self.view.kind(node) == NodeKind::Literal) else { return false };
        let Some(function) = ask.signature().function() else { return false };
        let pattern = function.parameters[position].substitute_bound(self.db, bound);
        let items = self.literal_items(literal);
        if self.list_storage(pattern).is_some() {
            return pattern.is_generic(self.db) && items.iter().all(|item| item.name.is_none());
        }
        let is_free = (0..bound.len()).any(|index| pattern == Type::parameter(self.db, row_count(index)));
        is_free && !items.is_empty() && items.iter().all(|item| self.item_key(item).is_some())
    }

    /// The type an argument binds where nothing else did: a literal its default, R-261, a shift's count the type of the
    /// integer it shifts, R-116, an index that reads the variable of an untyped range `u64`, and one that never returns
    /// its own.
    fn argument_told(&self, ask: &FitAsk<'_>, position: usize, bound: &[Option<Type>]) -> Option<Type> {
        let FitAsk { checked, given, .. } = *ask;
        let function = ask.signature().function()?;
        let never = given[position].first().copied().filter(|written| written.is_never(self.db));
        if checked.form == UseForm::Shift && position == 1 && (never.is_some() || given[position].is_empty()) {
            let shifted = self.scalar_read(function.parameters[0].substitute_bound(self.db, bound));
            if let Some(shifted) = shifted.filter(|shifted| shifted.as_scalar().is_some_and(Scalar::is_integer)) {
                return Some(shifted);
            }
        }
        let is_index = position > 0 && is_index_operator(self.db, checked.candidates[ask.index].declaration);
        if is_index && self.reads_range_variable(checked.arguments[position]) {
            return Some(Type::scalar(Scalar::U64));
        }
        never
    }

    /// The fit of a candidate over its compile time arguments, unless an untyped argument does not become its parameter's
    /// type or a clause does not hold.
    fn binding_fit(&self, ask: &FitAsk<'_>, completed: Completed) -> Result<Fit, Misfit> {
        let Completed { arguments, mut passing, is_open } = completed;
        let FitAsk { checked, given, index, .. } = *ask;
        let candidate = &checked.candidates[index];
        let Some(declared) = candidate.signature.function() else { return Err(Misfit::Count) };
        let function = match arguments.is_empty() {
            true => FitFunction::Declared(candidate.signature.clone()),
            false => FitFunction::Substituted(function_substitute(self.db, declared, &arguments)),
        };
        for (position, &parameter) in function.parameters().iter().enumerate() {
            let is_known_function =
                candidate.signature.known_function_taken(self.db, declared.parameters[position]).is_some();
            if !given[position].is_empty() || is_known_function {
                continue;
            }
            let passes = match self.count_type(checked, position, function.parameters()) {
                Some(shifted)
                    if shifted
                        .as_scalar()
                        .is_some_and(|shifted| self.number_fits(checked.nodes[position], shifted)) =>
                {
                    let taking = Taking { position, parameter, written: shifted, widens: true };
                    self.place_bind(checked, taking, &mut Vec::new())
                }
                Some(_) => None,
                None => self.untyped_passes(checked, position, parameter),
            };
            let Some(untyped_passing) = passes else {
                return Err(Misfit::Argument { position, wanted: parameter });
            };
            passing = passing.max(untyped_passing);
        }
        let files = [self.scope.file, candidate.declaration.file(self.db)];
        let missed_over = |arguments: &[Type]| {
            requirement_missed(self.db, files, &candidate.signature.requirements, arguments)
                .or_else(|| open_requirement_missed(self.db, files, declared, arguments))
        };
        let mut missed = missed_over(&arguments);
        let has_missed = missed.is_some();
        if has_missed && let Some(told) = self.arguments_told(checked, &candidate.signature, &arguments) {
            missed = missed_over(&told);
        }
        match missed {
            Some(missed) => Err(Misfit::Requirement(missed)),
            None => Ok(Fit { candidate: Some(index), arguments, function, passing, is_open, is_unsettled: has_missed }),
        }
    }

    /// The compile time arguments with the error in the place of each that only an argument of `noreturn` binds, since a
    /// clause over it may hold for another type, R-061. `None` where there is none such.
    fn arguments_told(&self, checked: &Use, signature: &Signature, arguments: &[Type]) -> Option<Scratch<Type>> {
        let written = &signature.function()?.parameters;
        let is_untold = |index: usize| {
            let parameter = Type::parameter(self.db, row_count(index));
            let mut naming =
                written.iter().zip(&checked.arguments).filter(|(written, _)| written.names(self.db, parameter));
            let is_written = signature.type_arguments.iter().any(|argument| argument.parameter as usize == index);
            !is_written && naming.clone().next().is_some() && naming.all(|(_, &argument)| self.is_ending(argument))
        };
        let mut told: Scratch<Type> = arguments.iter().copied().collect();
        for (index, argument) in told.iter_mut().enumerate().filter(|(_, argument)| argument.is_never(self.db)) {
            if is_untold(index) {
                *argument = Type::ERROR;
            }
        }
        told.contains(&Type::ERROR).then_some(told)
    }

    /// How an argument without a type of its own takes its parameter's: as it is, or in an `@implicit` variant, R-120.
    /// An operand passes to a pointer by the address of a temporary, R-185.
    pub(super) fn untyped_passes(&self, checked: &Use, position: usize, parameter: Type) -> Option<Passing> {
        let part = OpenPart { node: checked.nodes[position], argument: checked.arguments[position] };
        let has_choice = checked.candidates.len() > 1;
        let pointed = parameter.pointee(self.db).filter(|_| checked.form.is_place(position));
        if let Some((pointee, writes)) = pointed
            && self.untyped_becomes(part.node, pointee, has_choice)
        {
            return Some(if writes { Passing::Unwritable(row_count(position)) } else { Passing::Exact });
        }
        self.open_passes(part, parameter, has_choice)
    }

    /// Whether a literal is a value of `wanted`. What the one candidate's literal misses, its own check says.
    pub(super) fn untyped_becomes(&self, node: FoldRef, wanted: Type, has_choice: bool) -> bool {
        self.untyped_fits(node, wanted) && !(has_choice && self.is_unbuildable(node, wanted))
    }

    /// Whether an argument without a type of its own may take one: a literal by R-261, a boolean by R-115, and `.{ ... }`
    /// or `.name` any declared type and any union written in place, whose own check follows. A function's name takes no
    /// part in the choice, R-313.
    pub(super) fn untyped_fits(&self, argument: FoldRef, parameter: Type) -> bool {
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
    pub(super) fn is_unbuildable(&self, argument: FoldRef, wanted: Type) -> bool {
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

    // ------------------------------------------------------------------------------------------ a use that nothing fits

    /// The one error of a use that no candidate takes: at the argument when there is one candidate, else at the use.
    pub(super) fn none_fits_report(&mut self, checked: &Use, given: &GivenTypes, misfits: &[CandidateMisfit]) {
        // A parameter of a mistaken type has its own error, and what it takes is not known.
        let is_unknown = |missed: &CandidateMisfit| {
            let Misfit::Argument { position, .. } = missed.misfit else { return false };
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
            && let ([value], [count]) = (&given[0], &given[1])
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
    pub(super) fn hides_attachment(&self, candidate: &Candidate) -> bool {
        let file = self.scope.file;
        let candidate_file = candidate.declaration.file(self.db);
        if candidate_file == file {
            return false;
        }
        let name = if let SignatureKind::Attached(attached) = &candidate.signature.kind {
            name_text(self.db, attached.name).to_owned()
        } else if let SignatureKind::Operator(operator) = &candidate.signature.kind {
            operator_key(name_text(self.db, operator.operator))
        } else {
            return false;
        };
        let owner = candidate.owner(self.db).filter(|&owner| owner != Owner::Free);
        let is_of_owners_scope = |owner| match owner {
            Owner::Free => false,
            Owner::Scalar(_) => Some(candidate_file) == prelude(self.db),
            Owner::Declared(declared) => declared.file(self.db) == candidate_file,
        };
        owner.is_some_and(|owner| {
            is_of_owners_scope(owner) && !attached_in(self.db, &[file], AttachedKey { owner, name: &name }).is_empty()
        })
    }

    /// The error of a use that no function takes, with those that a program declares.
    pub(super) fn operands_refused_report(&mut self, checked: &Use, given: &GivenTypes) {
        let core = prelude(self.db);
        let shown: Vec<String> =
            (0..checked.arguments.len()).map(|position| self.argument_shown(checked, given, position)).collect();
        let (code, message, label) = match (checked.form, shown.as_slice()) {
            (UseForm::Call, shown) => (
                Code::ArgumentsInvalid,
                format!("no overload of this function takes ({})", shown.join(", ")),
                "called here",
            ),
            (UseForm::Method | UseForm::Member, shown) => (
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
        if code == Code::OperatorUnknown {
            error = given.iter().fold(error, |error, operand| long_double_help(self.db, error, operand));
        }
        for (index, candidate) in checked.candidates.iter().enumerate() {
            if Some(candidate.declaration.file(self.db)) != core && !self.is_brought_by_literal(checked, index, given) {
                error = self.candidate_named(error, candidate);
            }
        }
        self.body.diagnostics.push(error);
        if let [left, right] = checked.arguments[..]
            && checked.form == UseForm::Operator
            && let ([left_type], [right_type]) = (&given[0], &given[1])
        {
            self.range_argument_help(left, *right_type);
            self.range_argument_help(right, *left_type);
        }
    }

    /// The error of a call whose one function does not take its arguments, at the first that it does not.
    pub(super) fn misfit_report(&mut self, checked: &Use, given: &GivenTypes, misfit: &Misfit) {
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
            Misfit::Argument { position, .. } if is_cyclic(self.db, function.parameters[*position]) => return,
            Misfit::Argument { position, wanted } => {
                if self.open_argument_refused(checked, *position, *wanted) {
                    return;
                }
                let at = self.fold_span(checked.nodes[*position]);
                match self.ambiguous_binding(candidate, *position, &given[*position]) {
                    Some(message) => (Code::OverloadAmbiguous, message, at),
                    None => (
                        Code::TypeMismatch,
                        self.argument_mismatch(checked, given, Mismatch { position: *position, wanted: *wanted }),
                        at,
                    ),
                }
            }
            Misfit::Requirement(missed) => {
                self.requirement_report(candidate.declaration, missed.clone(), span);
                return;
            }
            Misfit::Unbound(index) => {
                let parameter = queries::name_text(self.db, candidate.signature.parameters[*index].name);
                let variable = Type::parameter(self.db, row_count(*index));
                let is_of_result = !function.parameters.iter().any(|written| written.names(self.db, variable));
                let reason = if is_of_result {
                    "it stands in the result of this function alone, and the call's place wants no type"
                } else {
                    "no argument here has a type that says it"
                };
                let message = format!("nothing says what `{parameter}` is: {reason}");
                (Code::TypeUnstated, message, span)
            }
        };
        let error = Diagnostic::error(code, message).with_primary(at, "called here");
        self.body.diagnostics.push(match misfit {
            Misfit::Unbound(index) if function.result.names(self.db, Type::parameter(self.db, row_count(*index))) => {
                let result = pattern_name(self.db, function.result, &candidate.signature.parameters);
                error.with_help(format!("give what the call is bound to a type, its result being a `{result}`"))
            }
            Misfit::Count | Misfit::Argument { .. } | Misfit::Requirement(_) | Misfit::Unbound(_) => error,
        });
    }

    /// Whether an open argument checked where `wanted` is known reports itself what is wrong with it: a number that the
    /// type does not hold, or the call in it whose own argument does not fit.
    fn open_argument_refused(&mut self, checked: &Use, position: usize, wanted: Type) -> bool {
        if wanted.is_generic(self.db) {
            return false;
        }
        let node = checked.nodes[position];
        let reported = self.body.diagnostics.len();
        match checked.arguments[position] {
            argument @ (Argument::Asked(_) | Argument::Group(_)) => {
                self.open_value(OpenPart { node, argument }, Some(wanted));
            }
            Argument::Untyped if self.literal_default(node).is_some_and(is_integer) && is_integer(wanted) => {
                self.fold_check(node, Some(wanted));
            }
            Argument::Value(_) | Argument::Place(_) | Argument::Untyped | Argument::Use(_) => {}
        }
        self.body.diagnostics.len() > reported
    }

    /// What the one candidate of a use wants of an argument, and what stands there.
    fn argument_mismatch(&self, checked: &Use, given: &GivenTypes, mismatch: Mismatch) -> String {
        let Mismatch { position, wanted } = mismatch;
        let signature = &checked.candidates[0].signature;
        let parameter = signature.function().map_or(Type::ERROR, |function| function.parameters[position]);
        let taken = signature.known_function_taken(self.db, parameter);
        let pattern = taken.map_or(wanted, |taken| taken.wanted);
        let wanted = pattern_name(self.db, pattern, &signature.parameters);
        let when = if taken.is_some() { ", known at compile time" } else { "" };
        let shown = self.argument_shown(checked, given, position);
        let place = self.argument_place(checked.arguments[position]).filter(|_| checked.form.is_place(position));
        let found = match place.and_then(|place| self.root_name(place)) {
            Some(name) => format!("`{name}`, a {shown}"),
            None => shown,
        };
        let because = self.binding_shown(signature, given, position).filter(|_| taken.is_none()).unwrap_or_default();
        format!("expected `{wanted}`{when}, found {found}{because}")
    }

    /// Which parameter bound a variable that the one at `position` names, R-120: the first with a typed argument, of
    /// those before a typed one, else the first before it.
    fn binding_shown(&self, signature: &Signature, given: &GivenTypes, position: usize) -> Option<String> {
        let function = signature.function()?;
        let parameter = function.parameters[position];
        signature.parameters.iter().enumerate().find_map(|(index, declared)| {
            let variable = Type::parameter(self.db, row_count(index));
            let names = |written: &Type| written.names(self.db, variable);
            let binds = |other: &usize| *other != position && names(&function.parameters[*other]);
            let told = if given[position].is_empty() { function.parameters.len() } else { position };
            let typed = (0..told).filter(binds).find(|&other| !given[other].is_empty());
            let first = typed.or_else(|| (0..position).find(binds)).filter(|_| names(&parameter))?;
            let [variable, first] = [declared.name, function.names[first]].map(|name| name_text(self.db, name));
            Some(format!(": `{first}` says what `{variable}` is"))
        })
    }

    /// The one error of a use whose only fit writes through an argument that cannot be written, which names the value
    /// and no candidate, R-282.
    pub(super) fn unwritable_report(&mut self, checked: &Use, given: &GivenTypes, position: usize) -> u32 {
        let span = self.fold_span(checked.nodes[position]);
        let place = self.argument_place(checked.arguments[position]);
        if let [written] = given[position][..]
            && written.is_pointer(self.db)
        {
            if checked.candidates.len() == 1 {
                let function = checked.candidates[0].signature.function();
                let wanted = function.map_or(Type::ERROR, |function| function.parameters[position]);
                let message = self.argument_mismatch(checked, given, Mismatch { position, wanted });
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
    pub(super) fn argument_place(&self, argument: Argument) -> Option<u32> {
        match argument {
            Argument::Place(receiver) => Some(receiver.place),
            Argument::Value(value) => {
                let Expression::Read(place) = self.body.expressions[value as usize] else { return None };
                Some(place)
            }
            Argument::Untyped | Argument::Use(_) | Argument::Asked(_) | Argument::Group(_) => None,
        }
    }
}

// -------------------------------------------------------------------------------------------------------------- the attachments of a type

/// The functions `owner.name`, a free operator's owner empty, that a use in `around` finds, R-222: those of the scope
/// declaring the owner, `language/core` for a scalar, which win over what `around` and the scopes that it imports attach to
/// the type. A free operator is found in `language/core`, in `around` and in the scopes it imports, together, R-192.
pub(super) fn attached_find(db: Db<'_>, around: SourceFile, key: AttachedKey<'_>) -> Scratch<Attached> {
    let AttachedKey { owner, name } = key;
    let declaring = match owner {
        // A type of a body has its members in the body.
        Owner::Declared(declared) if declared.owner(db).is_some() => return body_attached(db, declared, name),
        Owner::Declared(declared) => Some(declared.file(db)),
        Owner::Scalar(_) | Owner::Free => prelude(db),
    };
    let mut found = match declaring {
        Some(file) => attached_seen(db, SeenFrom { around, files: &[file] }, key),
        None => Scratch::new(),
    };
    if owner != Owner::Free && (!found.is_empty() || declaring == Some(around)) {
        return found;
    }
    let mut foreign: Scratch<SourceFile> = Scratch::new();
    foreign.push(around);
    foreign.extend(imports_attaching(db, around, key));
    foreign.retain(|&file| Some(file) != declaring);
    found.extend(attached_seen(db, SeenFrom { around, files: &foreign }, key).iter().copied());
    found
}

/// The scopes that `around` imports. One under arguments is among them only where its file attaches the name to a type
/// of the owner's name, since those arguments may need what asks.
fn imports_attaching(db: Db<'_>, around: SourceFile, key: AttachedKey<'_>) -> impl Iterator<Item = SourceFile> {
    let AttachedKey { owner, name } = key;
    let written_owner = match owner {
        Owner::Declared(declared) => Owner::Declared(declared.written(db)),
        Owner::Scalar(_) | Owner::Free => owner,
    };
    let may_be_owners = move |spelled: &str, attached: Attached| {
        spelled == owner_spelled(db, owner)
            || owner_named(db, attached.declaration, spelled).is_none_or(|named| named == written_owner)
    };
    let attaches = move |imported: &ImportedFile| {
        let attachments = queries::file_attachments(db, imported.written);
        attachments.find(name).any(|(spelled, attached)| may_be_owners(spelled, attached))
    };
    let imports = queries::file_imports(db, around);
    let count = imports.as_ref().map_or(0, |imports| imports.len());
    (0..count).filter_map(move |place| {
        let imported = imports.as_ref()?[place];
        (imported.import.is_none() || attaches(&imported)).then(|| imported.scope(db)).flatten()
    })
}

/// The functions `owner.name` of `files` that `around` sees: its own, and the `pub` ones of any other.
fn attached_seen(db: Db<'_>, seen: SeenFrom<'_>, key: AttachedKey<'_>) -> Scratch<Attached> {
    let SeenFrom { around, files } = seen;
    let mut found = attached_in(db, files, key);
    found.retain(|attached| attached.public || attached.declaration.file(db) == around);
    found
}

/// Why no use reaches an attached function: a field of its type has its name, R-185, or the scope that declares its
/// type attaches one of the name itself, R-222.
pub(crate) fn attachment_unreached(db: Db<'_>, declaration: Declaration) -> Option<Diagnostic> {
    // Only an operator or a function attached to a type can stand where no use reaches it.
    let name = declaration_name(db, declaration);
    if !name.is_empty() && !name.contains('.') {
        return None;
    }
    let signature = queries::declaration_signature(db, declaration);
    // One with an error of its own says nothing more.
    if signature.is_mistaken() {
        return None;
    }
    let (owner, name) = if let SignatureKind::Attached(attached) = &signature.kind {
        (attached.owner, UseName::from(name_text(db, attached.name)))
    } else if let SignatureKind::Operator(operator) = &signature.kind {
        let symbol = name_text(db, operator.operator);
        // A conversion belongs to either of its types, R-044.
        if symbol.is_empty() {
            return None;
        }
        (Owner::of(db, operator.owner)?, UseName::operator(symbol))
    } else {
        return None;
    };
    let own_name = || {
        let span = declaration_name_span(db, declaration)?;
        Some(Span::new(FileId(0), span.start, span.end))
    };
    if let Owner::Declared(owner) = owner
        && struct_fields_named(db, owner, &name)
    {
        let message =
            format!("`{}` has a field `{}`, which every use of the name means", declaration_name(db, owner), &*name);
        return Some(Diagnostic::error(Code::NameTaken, message).with_primary(own_name()?, "a field's name"));
    }
    // A member of a type, `P.g`, has its error from `member_diagnostics`, at its declaration, once.
    if matches!(owner, Owner::Declared(_)) && declaration_name(db, declaration).contains('.') {
        return None;
    }
    let around: SourceFile = declaration.file(db);
    let declaring = match owner {
        Owner::Free => None,
        Owner::Scalar(_) => prelude(db),
        Owner::Declared(owner) => Some(owner.file(db)),
    };
    let declaring = declaring.filter(|&file| file != around)?;
    let key = AttachedKey { owner, name: &name };
    let taken = attached_seen(db, SeenFrom { around, files: &[declaring] }, key).first()?.declaration;
    let message = "the scope that declares this type attaches this name to it, and a use finds that one alone";
    let error = Diagnostic::error(Code::NameTaken, message.to_owned()).with_primary(own_name()?, "attached again here");
    Some(error.with_secondary(declaration_name_span(db, taken)?, "attached here"))
}

/// The functions `owner.name` of a type that a function's body declares, which stand in the same block.
pub(super) fn body_attached(db: Db<'_>, owner: Declaration, name: &str) -> Scratch<Attached> {
    let found = type_members(db, owner, name, &|alias| Some(queries::alias_target(db, alias)));
    let Ok(OwnMembers { table, positions }) = found else { return Scratch::new() };
    let members = positions.iter().map(|&position| table.ordered(position as usize));
    let functions = members.filter(|entry| entry.kind == DeclarationKind::Function);
    functions.map(|entry| Attached { declaration: entry.declaration, public: true }).collect()
}

/// The functions `owner.name` that one of `files` declares, so what else the program holds of `std/` changes no call.
/// One with an error of its own that hides which type it is attached to is among them, so a call of it says nothing
/// more.
pub(super) fn attached_in(db: Db<'_>, files: &[SourceFile], key: AttachedKey<'_>) -> Scratch<Attached> {
    let AttachedKey { owner, name } = key;
    let written = owner_spelled(db, owner);
    let is_owners = |spelled: &str, attached: Attached| {
        // The signature of another type's function may need the constant that asks, R-198.
        if spelled != written && owner_named(db, attached.declaration, spelled).is_some_and(|named| named != owner) {
            return false;
        }
        let signature = queries::declaration_signature(db, attached.declaration);
        if let SignatureKind::Attached(found) = &signature.kind {
            found.owner == owner
        } else if let SignatureKind::Operator(found) = &signature.kind {
            Owner::of(db, found.owner) == Some(owner)
        } else {
            spelled == written && signature.is_mistaken()
        }
    };
    let mut found: Scratch<Attached> = Scratch::new();
    for &file in files.iter().filter(|&&file| !queries::is_outlined(db, file)) {
        let attachments = queries::file_attachments(db, file);
        let named = attachments.find(name).filter(|&(spelled, attached)| is_owners(spelled, attached));
        found.extend(named.map(|(_, attached)| attached));
    }
    let outlined = queries::outlined_attached(db, Program::get(db), attached_key(written, [name, "", ""]));
    let named = outlined.iter().copied().filter(|attached| files.contains(&attached.declaration.file(db)));
    found.extend(named.filter(|&attached| is_owners(written, attached)));
    found
}

/// The name before the `.` of what is attached to an owner where the owner itself is written.
fn owner_spelled(db: Db<'_>, owner: Owner) -> &str {
    match owner {
        Owner::Free => "",
        Owner::Scalar(scalar) => scalar.name(),
        Owner::Declared(declared) => declaration_name(db, declared),
    }
}

/// Whether a file other than `language/core` attaches `owner.name`, which `around` sees: `attached_find` of it without the
/// prelude's own, which most uses have only. What the files that `around` reads attach under the name is looked at
/// first, since nothing there ends it, and only a name found there is asked again whole.
pub(super) fn attached_beside_core(db: Db<'_>, around: SourceFile, key: AttachedKey<'_>) -> bool {
    let AttachedKey { owner, .. } = key;
    let core = prelude(db);
    // A type of a body has its members in the body, which no file's attachments hold.
    let is_local = matches!(owner, Owner::Declared(declared) if declared.owner(db).is_some());
    let declaring = match owner {
        Owner::Declared(declared) => Some(declared.file(db)),
        Owner::Scalar(_) | Owner::Free => None,
    };
    // Most files and the scopes they import declare no attached function or operator, which asks no query but the names.
    let attaches = |file: SourceFile| Some(file) != core && file_attaches(db, file);
    if !is_local && !attaches(around) && !declaring.is_some_and(attaches) {
        let imports = file_has_imports(db, around).then(|| queries::file_imports(db, around));
        if imports.flatten().is_none_or(|imports| !imports.iter().any(|imported| attaches(imported.written))) {
            return false;
        }
    }
    let mut files: Scratch<SourceFile> = Scratch::new();
    files.push(around);
    files.extend(imports_attaching(db, around, key));
    files.extend(declaring);
    files.retain(|&file| Some(file) != core);
    if !is_local && attached_in(db, &files, key).is_empty() {
        return false;
    }
    attached_find(db, around, key).iter().any(|found| Some(found.declaration.file(db)) != core)
}

/// Whether a file or one it imports, but for `language/core`, holds an attached function or an operator.
pub(super) fn file_reaches_attachments(db: Db<'_>, file: SourceFile) -> bool {
    let core = prelude(db);
    let attaches = |file: SourceFile| Some(file) != core && file_attaches(db, file);
    if attaches(file) {
        return true;
    }
    let imports = file_has_imports(db, file).then(|| queries::file_imports(db, file));
    imports.flatten().is_some_and(|imports| imports.iter().any(|imported| attaches(imported.written)))
}

/// Whether a file's scope holds an attached function or an operator, which a use in it or beside it may find. A file
/// that is not read whole may.
pub(super) fn file_attaches(db: Db<'_>, file: SourceFile) -> bool {
    if queries::is_outlined(db, file) {
        return true;
    }
    // The query backdates: an edit that attaches nothing new leaves the bodies that asked it alone.
    !queries::file_attachments(db, file).is_empty()
}

/// Whether a file's scope holds an import, or may: one not read whole does.
pub(super) fn file_has_imports(db: Db<'_>, file: SourceFile) -> bool {
    queries::is_outlined(db, file) || queries::scope_declarations(db, file).has_imports
}

impl BodyChecker<'_> {
    /// The functions attached to a type under a name that a call here finds. One with an error of its own that hides
    /// which type it is attached to is among them, so a call of it says nothing more.
    pub(super) fn attached_candidates(&self, owner: Owner, name: &str) -> Scratch<Candidate> {
        self.attached_candidates_around(self.scope.file, owner, name)
    }

    /// `attached_candidates` of a use whose scope is the file `around`: a free operator that a template's quote writes
    /// is found where the template stands, R-271.
    pub(super) fn attached_candidates_around(
        &self,
        around: SourceFile,
        owner: Owner,
        name: &str,
    ) -> Scratch<Candidate> {
        let found = attached_find(self.db, around, AttachedKey { owner, name });
        let mut candidates = self.candidates_of(found.iter().map(|attached| attached.declaration));
        // A shape's requirement is called through a type that meets it alone.
        candidates.retain(|candidate| {
            candidate.signature.function().is_none_or(|function| function.implementation != Implementation::Requirement)
        });
        candidates
    }

    /// The functions with their signatures, those of one scope each once: no call tells a duplicate from the first,
    /// R-186, whose one error is the duplicate's own. Two scopes' are two, and a call that both take is ambiguous, R-222.
    pub(super) fn candidates_of<Declarations>(&self, declarations: Declarations) -> Scratch<Candidate>
    where
        Declarations: Iterator<Item = Declaration>,
    {
        let mut candidates: Scratch<Candidate> = Scratch::new();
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

    /// The functions a receiver's type, or what it points to, has attached under a name.
    pub(super) fn receiver_candidates(&self, receiver: Receiver, name: &str) -> Scratch<Candidate> {
        self.method_candidates(self.receiver_base(receiver), name)
    }

    /// The functions a type has attached under a name that a receiver of it finds, R-185: one whose first parameter is of
    /// another type is associated with the type, and called through it alone.
    pub(super) fn method_candidates(&self, base: Type, name: &str) -> Scratch<Candidate> {
        let mut candidates = self.type_candidates(base, name);
        if !is_operator_name(name) {
            candidates.retain(|candidate| !self.is_associated(candidate));
        }
        candidates
    }

    /// Whether an attached function takes no value of its type first.
    pub(super) fn is_associated(&self, candidate: &Candidate) -> bool {
        let Some(function) = candidate.signature.function() else { return false };
        let Some(&first) = function.parameters.first() else { return true };
        Owner::of(self.db, self.pointee_or_self(first)).is_some_and(|taken| Some(taken) != candidate.owner(self.db))
    }

    /// The functions a type has attached under a name.
    pub(super) fn type_candidates(&self, written: Type, name: &str) -> Scratch<Candidate> {
        let attached_to = |owner: Type| {
            let owner = Owner::of(self.db, owner);
            owner.map(|owner| self.attached_candidates(owner, name)).unwrap_or_default()
        };
        let own = attached_to(written);
        // The operators it inherits are `inherited_operator_find`'s.
        let base = written.distinct_base(self.db).filter(|_| own.is_empty() && !is_operator_name(name));
        let (Some(base), Some(distinct)) = (base, written.as_named(self.db)) else { return own };
        let mut inherited = attached_to(base);
        for candidate in &mut *inherited {
            candidate.signature = queries::inherited_signature(self.db, distinct, candidate.declaration);
        }
        inherited
    }

    /// Whether an argument is checked after the candidate is chosen: one that takes its type from its place, and a
    /// function known at compile time, whose place says whether it is a value at run time.
    pub(super) fn is_postponed_argument(&self, argument: FoldRef) -> bool {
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
    pub(super) fn type_arguments_read(
        &mut self,
        candidates: &[Candidate],
        receiver_count: usize,
        written: &Written<'_>,
    ) -> Option<CallArguments> {
        let Written { arguments, site, .. } = *written;
        let span = site.span;
        let mut read = CallArguments { types: Scratch::new(), values: arguments.iter().copied().collect() };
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
    pub(super) fn type_argument_wait(&self, node: NodeIndex) {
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
    pub(super) fn candidates_call(
        &mut self,
        candidates: Scratch<Candidate>,
        receiver: Option<ReceiverTaken>,
        written: Written<'_>,
    ) -> Operand {
        let Written { arguments, expected, site } = written;
        let receiver_count = usize::from(receiver.is_some());
        let diagnostics_before = self.body.diagnostics.len();
        let read = self.type_arguments_read(&candidates, receiver_count, &written);
        let Some(CallArguments { types, values: arguments }) = read else {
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
        let mut checked = Use::new(UseForm::Call, site);
        checked.candidates = candidates;
        checked.types = types;
        if let Some(receiver) = receiver {
            checked.form = if receiver.operator.is_some() { UseForm::Operator } else { UseForm::Method };
            checked.name = receiver.operator.as_deref().map(UseName::from).unwrap_or_default();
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

    /// An argument that is a value by itself, or one that waits.
    pub(super) fn argument_alone_read(&mut self, argument: FoldRef) -> Argument {
        match self.fold_waiting_check(argument, None) {
            Operand::Checked(value) => Argument::Value(value),
            Operand::Use(waiting) if self.uses[waiting as usize].is_open => Argument::Asked(waiting),
            Operand::Use(waiting) => Argument::Use(waiting),
            Operand::Group { group, .. } => Argument::Group(group),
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
                Argument::Use(_) | Argument::Asked(_) => has_choice && self.is_argument_mistaken(argument),
                Argument::Group(_) => false,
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
            Argument::Place(receiver) => {
                let Place::Value(value) = self.body.places[receiver.place as usize] else { return false };
                value
            }
            Argument::Use(below) | Argument::Asked(below) => {
                let arguments = &self.uses[below as usize].arguments;
                return arguments.iter().any(|&argument| self.is_argument_mistaken(argument));
            }
            Argument::Untyped | Argument::Group(_) => return false,
        };
        self.calls_mistaken.contains(&value)
    }
}
