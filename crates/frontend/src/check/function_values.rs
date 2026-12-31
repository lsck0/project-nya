//! Functions as values at run time, R-263: a name goes in, `double` in `let chosen := double;`, or a literal, and the
//! function's address comes out, which a call through the value takes. The steps, in order:
//!
//! 1. `functions_named_by` finds the functions a name declares.
//! 2. `function_name_check` takes the only one, or asks `function_chosen_by_type` for the one that has the wanted type.
//!    A generic function is none of them, R-373.
//! 3. `function_address_push` writes the address of the chosen function as the expression's value.
//! 4. `function_value_call` checks a call through a value.
//!
//! `function_literal_check` goes from a literal straight to step 3: the body around it declares the literal as a
//! function of its own, `database::literal_is_declared`, whose signature and body are checked as any function's. What
//! it captures goes with its address, `known_function_value`; `captures.rs` builds that environment.
//!
//! A function passed to a `$step: fn(...)` parameter is known at compile time, R-053, and is no value at run time: it
//! is the parameter's argument, `TypeKey::KnownFunction`, so its callee has one instance for each function passed. The
//! steps:
//!
//! 1. `known_function_argument` says which function a literal, or such a parameter passed on, is.
//! 2. `known_function_bind` makes it the parameter's argument, and `named_function_bind` does so for a function's name.
//! 3. `known_function_pass` gives what the call passes at run time, the captures of a literal and else nothing.
//! 4. In the callee's instance `known_function_call` calls it directly, and `known_parameter_value` takes its address
//!    where the parameter is used as a value.
//!
//! A C function and an intrinsic have no nya function to take the address of. Step 3 names an adapter for them,
//! `adapter_instance`, and `adapter_body_build` gives that adapter its body when the body is asked for.

use super::c_interop::c_result_needs_check;
use super::calls::Candidate;
use super::clauses::requirement_missed;
use super::generics::{environment_parameter, instance_function};
use super::names::{Binding, Found, name_find};
use super::signatures::KnownFunctionTaken;
use super::{
    Block, BodyChecker, CheckedBody, Db, Expression, FunctionSignature, Implementation, Local, Place, SITE_NONE,
    Signature, Statement, Type,
};
use crate::database::{self as queries, Declaration, DeclarationEntry, Instance, LITERAL_NAME};
use crate::diagnostic::{Code, Diagnostic, Span};
use crate::precedence::FoldRef;
use crate::query::Target;
use crate::syntax::{NodeIndex, NodeKind};

impl BodyChecker<'_> {
    /// The functions that `spawn`, `scope.spawn` or `Entity.damage` names, `None` when it names anything else.
    pub(super) fn functions_named_by(&self, node: NodeIndex) -> Option<Vec<Declaration>> {
        let functions = match self.view.kind(node) {
            NodeKind::Identifier => self.functions_of_identifier(node)?,
            NodeKind::Member => self.functions_of_member(node)?,
            NodeKind::MemberOperator => self.type_functions(self.view.slot(node, 0)?, &self.operator_named(node)?),
            _ => return None,
        };
        (!functions.is_empty()).then_some(functions)
    }

    /// Whether a node is a function's name, a free operator's among them, `(_ < _)`, whose functions its place finds.
    pub(super) fn names_function(&self, node: NodeIndex) -> bool {
        self.view.kind(node) == NodeKind::OperatorName || self.functions_named_by(node).is_some()
    }

    /// A function's name as an error writes it, and where it stands.
    pub(super) fn function_name_shown(&self, node: NodeIndex) -> (&'_ str, Span) {
        if matches!(self.view.kind(node), NodeKind::OperatorName | NodeKind::MemberOperator) {
            (self.view.text(node), self.view.span(node))
        } else {
            self.member_name(node)
        }
    }

    /// The functions a name declares where its place wants a function of the type `wanted`: those of a free operator are
    /// the ones that its operands' types find, R-192.
    fn functions_of_type(&self, node: NodeIndex, wanted: Type) -> Vec<Declaration> {
        let Some(name) = self.free_operator_named(node) else {
            return self.functions_named_by(node).unwrap_or_default();
        };
        let parameters =
            wanted.as_function(self.db).map(|(parameters, _)| parameters.to_vec(self.db)).unwrap_or_default();
        self.operators_over(&name, &parameters, self.scope_at(node).file)
            .into_iter()
            .map(|candidate| candidate.declaration)
            .collect()
    }

    fn functions_of_identifier(&self, node: NodeIndex) -> Option<Vec<Declaration>> {
        if self.local_find(node).is_some() || self.parameter_find(node).is_some() {
            return None;
        }
        match name_find(self.db, self.scope_at(node), self.view.token_text(node)) {
            Found::Declarations(named) => Some(named.functions()),
            _ => None,
        }
    }

    fn functions_of_member(&self, node: NodeIndex) -> Option<Vec<Declaration>> {
        let object = self.view.slot(node, 0)?;
        let (name, _) = self.member_name(node);
        let attached = self.type_functions(object, name);
        if !attached.is_empty() {
            return Some(attached);
        }
        let (names, walk) = self.path_follow(node)?;
        let is_whole_path = walk.steps.len() == names.len();
        match walk.found {
            Found::Declarations(named) if is_whole_path => Some(named.functions()),
            _ => None,
        }
    }

    /// The value of a function's name, R-050. Where the name alone does not say which function is meant, the type its
    /// place wants does, R-186.
    pub(super) fn function_name_check(
        &mut self,
        functions: &[Declaration],
        node: NodeIndex,
        wanted: Option<Type>,
    ) -> u32 {
        let candidates = self.candidates_of(functions.iter().copied());
        let is_chosen_by_type =
            candidates.len() > 1 && wanted.is_some_and(|wanted| wanted.as_function(self.db).is_some());
        if !is_chosen_by_type && let Some(first) = candidates.first() {
            self.function_name_seen(node, first.declaration);
        }
        if wanted == Some(Type::ERROR) {
            return self.error_expression();
        }
        if candidates.iter().any(Candidate::is_compile_time) {
            return self.value_waits("P5");
        }
        if candidates.iter().any(|candidate| candidate.signature.function().is_none()) {
            return self.error_expression();
        }
        if candidates.iter().any(Candidate::is_variadic) {
            return self.variadic_value_report(node);
        }
        if let [only] = candidates.as_slice()
            && only.signature.parameters.is_empty()
            && let Some(function) = only.signature.function()
        {
            return self.function_value_push(Instance::of(self.db, only.declaration), function, node);
        }
        let Some(wanted) = wanted else {
            return match candidates.as_slice() {
                [_] => self.generic_function_value_report(node),
                _ => self.function_type_unstated_report(candidates.len(), node),
            };
        };
        if wanted.as_function(self.db).is_none() {
            return self.function_not_wanted_report(node, wanted);
        }
        self.function_chosen_by_type(&candidates, node, wanted)
    }

    /// The value of a free operator's name, `(_ < _)`: the one among the operators over the parameters of the function
    /// type its place wants, R-192.
    pub(super) fn operator_name_check(&mut self, node: NodeIndex, wanted: Option<Type>) -> u32 {
        let functions = self.functions_of_type(node, wanted.unwrap_or(Type::ERROR));
        if !functions.is_empty() || wanted == Some(Type::ERROR) {
            return self.function_name_check(&functions, node, wanted);
        }
        let (name, span) = self.function_name_shown(node);
        let (code, message) = match wanted.filter(|wanted| wanted.as_function(self.db).is_some()) {
            Some(wanted) => (Code::OperatorUnknown, format!("no operator `{name}` is a `{}`", self.name(wanted))),
            None => {
                (Code::TypeUnstated, format!("`{name}` is a function of the type that its place wants, which is none"))
            }
        };
        self.error(code, message, span, "an operator's name");
        self.error_expression()
    }

    /// Records which function a name means, for the editor.
    pub(super) fn function_name_seen(&self, node: NodeIndex, function: Declaration) {
        self.seen_at(node).uses(self.function_name_shown(node).1, Target::Declaration(function));
    }

    /// The value of a function literal, `fn(n: u32) -> u32 { return n; }`, R-263.
    pub(super) fn function_literal_check(&mut self, literal: NodeIndex) -> u32 {
        if self.has_captures(literal) {
            if !self.is_call_argument(literal) {
                return self.capturing_literal_misplaced_report(literal);
            }
            if self.captured_types(literal).is_none() {
                return self.literal_captures_report(literal);
            }
        }
        let Some(declaration) = self.literal_declaration(literal) else {
            if !queries::literal_is_declared(self.view.tree, literal) {
                // It leaves out its parameters' types or its braces, R-219.
                return self.value_waits("P6");
            }
            // It stands in a field's default, which has no body around it to declare the literal.
            return self.value_waits("P5");
        };
        let Some(captured) = self.captured_types(literal) else { return self.error_expression() };
        if queries::declaration_signature(self.db, declaration).parameters.len() > captured.len() {
            return self.value_waits("P5");
        }
        let captures_nothing = captured.is_empty();
        let known = Instance::new(self.db, declaration, captured);
        if captures_nothing {
            let Some(function) = instance_function(self.db, known) else { return self.error_expression() };
            return self.function_value_push(known, &function, literal);
        }
        let environment = self.known_function_pass(FoldRef::syntax(literal), Type::known_function(self.db, known));
        let environment = self.place_push(Place::Value(environment), Type::known_function(self.db, known));
        self.known_function_value(known, environment)
    }

    fn has_captures(&self, literal: NodeIndex) -> bool {
        self.view.slot(literal, 0).is_some_and(|list| !self.view.children(list).is_empty())
    }

    /// Whether a node is an argument of a call, parentheses around it passed over. A variant's payload, `.name(value)`,
    /// is none: the union keeps it.
    fn is_call_argument(&self, node: NodeIndex) -> bool {
        // A node is stored before the one around it.
        let around = (node.0 + 1..self.view.tree.count()).map(NodeIndex);
        let mut calls = around.filter(|&call| self.view.kind(call) == NodeKind::Call && !self.takes_its_type(call));
        calls.any(|call| {
            let Some(list) = self.view.slot(call, 1) else { return false };
            self.view.tree.children(list).any(|argument| self.node_named(FoldRef::syntax(argument)) == Some(node))
        })
    }

    /// Reports a literal with captures that is no call's argument, so that it could outlive what it captures, R-053.
    fn capturing_literal_misplaced_report(&mut self, literal: NodeIndex) -> u32 {
        let message = "a function literal with captures stands only as an argument of a call".to_owned();
        let error = Diagnostic::error(Code::KindWrong, message)
            .with_primary(self.view.token_span(literal), "kept past the locals it captures")
            .with_help("write it where it is passed, or take what it captures as parameters");
        self.body.diagnostics.push(error);
        self.error_expression()
    }

    /// The declaration the body around a literal has for it, found by where the literal starts.
    fn literal_declaration(&self, literal: NodeIndex) -> Option<Declaration> {
        let constants = self.constants.as_ref().filter(|_| self.view.mark(literal) == 0)?;
        let start = self.view.start(literal);
        let checked = &constants.summary.names;
        let is_literal = |entry: &DeclarationEntry| entry.start == start && checked.text_of(entry.name) == LITERAL_NAME;
        let index = checked.entries.iter().position(is_literal)?;
        // The body of a text being edited has the declarations of the held one, whose entries are the same.
        queries::body_summary(self.db, constants.function).names.declarations.get(index).copied()
    }

    fn function_chosen_by_type(&mut self, candidates: &[Candidate], node: NodeIndex, wanted: Type) -> u32 {
        let mut matching = Vec::new();
        let mut is_generic_matching = false;
        for candidate in candidates {
            if !candidate.signature.parameters.is_empty() {
                is_generic_matching |= self.generic_instance_with_type(candidate, wanted).is_some();
                continue;
            }
            let instance = Instance::of(self.db, candidate.declaration);
            if Type::known_function(self.db, instance).at_run_time(self.db) == wanted {
                matching.push(instance);
            }
        }
        let meant = matching.first().map_or(candidates[0].declaration, |chosen| chosen.declaration(self.db));
        self.function_name_seen(node, meant);
        if let [chosen] = matching.as_slice() {
            let Some(function) = instance_function(self.db, *chosen) else { return self.error_expression() };
            return self.function_value_push(*chosen, &function, node);
        }
        if matching.is_empty() && is_generic_matching {
            return self.generic_function_value_report(node);
        }

        let (name, span) = self.member_name(node);
        let wanted = self.name(wanted);
        if matching.is_empty() {
            let message = format!("no function `{name}` has the type `{wanted}`");
            self.error(Code::TypeMismatch, message, span, "named here");
        } else {
            let message = format!("{} functions `{name}` have the type `{wanted}`", matching.len());
            self.error(Code::OverloadAmbiguous, message, span, "named here");
        }
        self.error_expression()
    }

    /// Reports a generic function where a value at run time is wanted: which of its instances is meant only a `$`
    /// parameter asks, R-373.
    fn generic_function_value_report(&mut self, node: NodeIndex) -> u32 {
        let (name, span) = self.member_name(node);
        let message = format!("`{name}` is a generic function, which is no value at run time");
        let error = Diagnostic::error(Code::KindWrong, message)
            .with_primary(span, "used as a value")
            .with_help("pass it to a `$` parameter, or write a function of the wanted type that calls it");
        self.body.diagnostics.push(error);
        self.error_expression()
    }

    /// The instance of a generic function that has the type `wanted`, which binds its compile time arguments; `None`
    /// where no instance has it or its arguments do not meet its `requires`.
    fn generic_instance_with_type(&self, candidate: &Candidate, wanted: Type) -> Option<Instance> {
        let signature = &candidate.signature;
        // Each function passed to a `$` parameter gives another instance, so no one of them has the type.
        if signature.takes_known_functions() {
            return None;
        }
        let declared = signature.function()?;
        let declared_type = Type::function(self.db, &declared.parameters, declared.result);
        let mut bound = vec![None; signature.parameters.len()];
        if !declared_type.bind(self.db, wanted, &mut bound) {
            return None;
        }
        let arguments = bound.into_iter().collect::<Option<Vec<Type>>>()?;
        let files = [self.scope.file, candidate.declaration.file(self.db)];
        if requirement_missed(self.db, files, &signature.requirements, &arguments).is_some() {
            return None;
        }
        Some(Instance::new(self.db, candidate.declaration, arguments))
    }

    /// Reports a variadic C function where a value is wanted, R-057: no function type says that it takes more.
    fn variadic_value_report(&mut self, node: NodeIndex) -> u32 {
        let (name, span) = self.member_name(node);
        let message = format!("`{name}` is a variadic C function, which is only called by its name");
        self.error(Code::KindWrong, message, span, "used as a value");
        self.error_expression()
    }

    /// Reports a name of several functions, or of a generic one, where a value of another type is wanted.
    fn function_not_wanted_report(&mut self, node: NodeIndex, wanted: Type) -> u32 {
        // A value wraps itself into an optional, R-120.
        let payload = wanted.optional_payload(self.db);
        if payload.is_some_and(|payload| payload.as_function(self.db).is_some()) {
            return self.value_waits("P6");
        }
        let (name, span) = self.member_name(node);
        let message = format!("expected `{}`, found the function `{name}`", self.name(wanted));
        self.error(Code::TypeMismatch, message, span, "of another type");
        self.error_expression()
    }

    /// Reports a name of several functions where nothing gives a type.
    fn function_type_unstated_report(&mut self, function_count: usize, node: NodeIndex) -> u32 {
        let (name, span) = self.member_name(node);
        let message = format!("`{name}` names {function_count} functions, and nothing here gives a function type");
        let error = Diagnostic::error(Code::TypeUnstated, message)
            .with_primary(span, "of which type?")
            .with_help("state the type, `let chosen: fn(value: u32) -> u32 = ...`".to_owned());
        self.body.diagnostics.push(error);
        self.error_expression()
    }

    /// The value of the function that `node` names or writes, whose clause no call through the value asks for.
    fn function_value_push(&mut self, instance: Instance, function: &FunctionSignature, node: NodeIndex) -> u32 {
        if !self.clause_check(instance, self.view.span(node)) {
            return self.error_expression();
        }
        self.function_address_push(instance, function)
    }

    fn function_address_push(&mut self, instance: Instance, function: &FunctionSignature) -> u32 {
        if function.result.is_error() || function.parameters.contains(&Type::ERROR) {
            return self.error_expression();
        }
        let function_type = Type::function(self.db, &function.parameters, function.result);
        let addressed = match function.implementation {
            Implementation::Body => instance,
            Implementation::CImport { .. } | Implementation::Intrinsic(_) => {
                adapter_instance(self.db, instance, function_type)
            }
            // A shape's requirement is a value through a type that meets it alone.
            Implementation::Requirement => return self.value_waits("P5"),
            Implementation::Missing => return self.error_expression(),
        };
        let callee = self.callee_index(addressed);
        self.push(Expression::Function(callee), function_type)
    }

    /// A call through a function value, which is evaluated before its arguments, R-326. It takes every argument: a
    /// default is the declaration's and not the type's, R-063.
    pub(super) fn function_value_call(
        &mut self,
        function_value: u32,
        callee: NodeIndex,
        arguments: &[NodeIndex],
        call: NodeIndex,
    ) -> u32 {
        let function_type = self.type_of(function_value);
        let called_type = function_type.as_c_function(self.db).unwrap_or(function_type);
        let Some((parameters, result)) = called_type.as_function(self.db) else {
            return self.arguments_alone(arguments, false);
        };
        let parameters = parameters.to_vec(self.db);
        if function_type != called_type && self.c_function_refused(&parameters, result, callee) {
            return self.arguments_alone(arguments, false);
        }
        let Some(checked) = self.value_call_arguments(function_type, &parameters, callee, arguments) else {
            return self.error_expression();
        };
        let start = self.body.arguments.len() as u32;
        self.body.arguments.extend(checked);
        let arguments = [start, self.body.arguments.len() as u32];
        let call_through_value = Expression::CallValue { callee: function_value, arguments };
        let site = self.view.start(call);
        let called = self.push_at(call_through_value, result, site);
        if function_type == called_type { called } else { self.c_result_push(called, site) }
    }

    /// The arguments of a call through a function's type, one for each parameter, `None` once an error is reported.
    fn value_call_arguments(
        &mut self,
        function_type: Type,
        parameters: &[Type],
        callee: NodeIndex,
        arguments: &[NodeIndex],
    ) -> Option<Vec<u32>> {
        if parameters.len() != arguments.len() {
            let message = format!(
                "a call through a `{}` takes every argument, {}, given {}",
                self.name(function_type),
                parameters.len(),
                arguments.len()
            );
            self.error(Code::ArgumentsInvalid, message, self.view.span(callee), "called here");
            self.arguments_alone(arguments, false);
            return None;
        }

        let mut checked = Vec::with_capacity(arguments.len());
        for (&argument, &parameter) in arguments.iter().zip(parameters) {
            checked.push(self.expression_check(argument, Some(parameter)));
        }
        let is_error = |&argument: &u32| self.body.expressions[argument as usize] == Expression::Error;
        (!checked.iter().any(is_error)).then_some(checked)
    }
}

// ----------------------------------------------------------------------------------- functions known at compile time

impl BodyChecker<'_> {
    /// The function an argument is, known before its callee is chosen: a literal that states its types, or a `$`
    /// parameter passed on.
    pub(super) fn known_function_argument(&self, argument: FoldRef) -> Option<Instance> {
        let node = self.node_named(argument)?;
        match self.view.kind(node) {
            NodeKind::Identifier => self.known_function_parameter(node),
            NodeKind::Function => {
                let declaration = self.literal_declaration(node)?;
                let captured = self.captured_types(node)?;
                let parameters = &queries::declaration_signature(self.db, declaration).parameters;
                let is_generic = parameters.len() > captured.len();
                (!is_generic).then(|| Instance::new(self.db, declaration, captured))
            }
            _ => None,
        }
    }

    /// The function that a name has as its argument when it is a `$step: fn(...)` parameter of the instance checked.
    pub(super) fn known_function_parameter(&self, name: NodeIndex) -> Option<Instance> {
        self.binding_type(self.local_find(name)?)?.as_known_function(self.db)
    }

    /// The type of the function an argument is known to be, as a value at run time: an error where the function's own
    /// declaration is in error, which has been reported there.
    pub(super) fn known_function_type(&self, argument: FoldRef) -> Option<Type> {
        let known = self.known_function_argument(argument)?;
        Some(Type::known_function(self.db, known).at_run_time(self.db))
    }

    /// Whether an argument is a function that has one type wherever it stands: one known, or the only one of its name,
    /// without compile time parameters.
    pub(super) fn is_typed_function(&self, argument: FoldRef) -> bool {
        if self.known_function_argument(argument).is_some() {
            return true;
        }
        let functions = self.node_named(argument).and_then(|node| self.functions_named_by(node));
        let candidates = self.candidates_of(functions.unwrap_or_default().into_iter());
        candidates.len() == 1 && !candidates[0].is_compile_time()
    }

    /// Whether an argument names a function whose own declaration is in error, which has been reported there.
    pub(super) fn is_named_function_in_error(&self, argument: FoldRef) -> bool {
        let functions = self.node_named(argument).and_then(|node| self.functions_named_by(node));
        self.candidates_of(functions.unwrap_or_default().into_iter()).iter().any(|candidate| {
            if candidate.is_compile_time() {
                return false;
            }
            let Some(function) = candidate.signature.function() else { return true };
            function.result.is_error() || function.parameters.contains(&Type::ERROR)
        })
    }

    /// Makes the function an argument is known to be the argument of a `$` parameter whose type takes it, which binds
    /// what that type names; `false` for a function of another type and for a value at run time.
    pub(super) fn known_function_bind(
        &self,
        taken: KnownFunctionTaken,
        argument: FoldRef,
        bound: &mut Vec<Option<Type>>,
    ) -> bool {
        let Some(known) = self.known_function_argument(argument) else { return false };
        let known = Type::known_function(self.db, known);
        if !self.parameter_bind(taken.wanted, known.at_run_time(self.db), bound) {
            return false;
        }
        bound[taken.index] = Some(known);
        true
    }

    /// `known_function_bind` of a function's name, once the other arguments have bound what they can, R-313: the one
    /// function of that name that the parameter's type takes.
    pub(super) fn named_function_bind(
        &self,
        taken: KnownFunctionTaken,
        argument: FoldRef,
        bound: &mut Vec<Option<Type>>,
    ) -> bool {
        let Some(node) = self.node_named(argument) else { return false };
        let functions = self.functions_of_type(node, taken.wanted.substitute_bound(self.db, bound));
        let mut matching = Vec::new();
        for candidate in &self.candidates_of(functions.into_iter()) {
            if candidate.is_compile_time() {
                harness::not_supported("P5");
            }
            if candidate.is_variadic() {
                continue;
            }
            let mut bound_with_it = bound.clone();
            if let Some(known) = self.named_candidate_bind(taken.wanted, candidate, &mut bound_with_it) {
                bound_with_it[taken.index] = Some(Type::known_function(self.db, known));
                matching.push(bound_with_it);
            }
        }
        if matching.len() > 1 {
            // Only a type that still names an unbound parameter takes several, R-282's hole.
            harness::not_supported("P2");
        }
        let Some(bound_with_it) = matching.pop() else { return false };
        *bound = bound_with_it;
        true
    }

    /// The instance of a named function that `wanted` takes, `None` when it is of another type.
    fn named_candidate_bind(
        &self,
        wanted: Type,
        candidate: &Candidate,
        bound: &mut Vec<Option<Type>>,
    ) -> Option<Instance> {
        if candidate.signature.parameters.is_empty() {
            let instance = Instance::of(self.db, candidate.declaration);
            let function_type = Type::known_function(self.db, instance).at_run_time(self.db);
            return self.parameter_bind(wanted, function_type, bound).then_some(instance);
        }
        let known_so_far: Vec<Type> = bound
            .iter()
            .enumerate()
            .map(|(index, argument)| argument.unwrap_or_else(|| Type::parameter(self.db, index as u32)))
            .collect();
        let wanted = wanted.substitute(self.db, &known_so_far);
        if wanted.is_generic(self.db) {
            // A generic function takes its arguments from the wanted type, which has a hole here, R-282.
            harness::not_supported("P2");
        }
        self.generic_instance_with_type(candidate, wanted)
    }

    /// What a call passes for a `$` parameter, whose type says which function it is: a literal's environment, a copy of
    /// the one a parameter passed on has, and no bytes for a function that captures nothing.
    pub(super) fn known_function_pass(&mut self, argument: FoldRef, passed: Type) -> u32 {
        let node = self.node_named(argument);
        // A parameter passed on had its clause asked where it was given.
        if let Some(known) = passed.as_known_function(self.db)
            && node.is_none_or(|node| self.local_find(node).is_none())
            && !self.clause_check(known, self.fold_span(argument))
        {
            return self.error_expression();
        }
        if let Some(literal) = node.filter(|&node| self.view.kind(node) == NodeKind::Function) {
            if let Some(known) = passed.as_known_function(self.db)
                && self.has_captures(literal)
            {
                // Its body is checked with the types it captures here, also where its callee never calls it.
                self.callee_index(known);
            }
            return self.environment_make(literal, passed);
        }
        if let Some(binding) = node.and_then(|node| self.local_find(node)) {
            let place = self.binding_place(binding);
            return self.place_value(place);
        }
        let no_fields = [0, 0];
        self.push(Expression::Struct { fields: no_fields }, passed)
    }

    /// The value at run time of a `$step: fn(...)` parameter, whose environment, when it has one, is what the name is
    /// bound to.
    pub(super) fn known_parameter_value(&mut self, known: Instance, parameter: Binding) -> u32 {
        if environment_parameter(self.db, known).is_some() {
            let environment = self.binding_place(parameter);
            return self.known_function_value(known, environment);
        }
        match instance_function(self.db, known) {
            Some(function) => self.function_address_push(known, &function),
            None => self.error_expression(),
        }
    }

    /// A literal with captures where a value at run time is wanted: its address, and that of its environment, which
    /// lies at `environment`.
    pub(super) fn known_function_value(&mut self, known: Instance, environment: u32) -> u32 {
        let function_type = Type::known_function(self.db, known).at_run_time(self.db);
        if function_type.is_error() {
            return self.error_expression();
        }
        let callee = self.callee_index(known);
        let environment = self.address_push(environment, false);
        self.push(Expression::Closure { callee, environment }, function_type)
    }

    /// A call of a `$step: fn(...)` parameter: a direct call of the function passed, which takes every argument, as any
    /// call through a function's type does. A literal with captures is called as its value is, whose code is known.
    pub(super) fn known_function_call(
        &mut self,
        known: Instance,
        callee: NodeIndex,
        arguments: &[NodeIndex],
        call: NodeIndex,
    ) -> u32 {
        let Some(function) = instance_function(self.db, known) else { return self.arguments_alone(arguments, false) };
        if environment_parameter(self.db, known).is_some()
            && let Some(binding) = self.local_find(callee)
        {
            let environment = self.binding_place(binding);
            let function_value = self.known_function_value(known, environment);
            return self.function_value_call(function_value, callee, arguments, call);
        }
        let function_type = Type::known_function(self.db, known).at_run_time(self.db);
        match self.value_call_arguments(function_type, &function.parameters, callee, arguments) {
            Some(checked) => self.call_push(known, &function, &checked, self.view.start(call)),
            None => self.error_expression(),
        }
    }
}

// ------------------------------------------------------------------------------- adapters for functions without a body

/// The nya function that stands for a C function or an intrinsic where it is a value, so that a call through a value
/// passes the context to every function alike, R-315. It is the called function's instance with one more argument, the
/// function type.
fn adapter_instance(db: Db<'_>, called: Instance, function_type: Type) -> Instance {
    let mut arguments = called.arguments(db).clone();
    arguments.push(function_type);
    Instance::new(db, called.declaration(db), arguments)
}

/// Whether an instance is an adapter: the one kind of instance with an argument more than its declaration has compile
/// time parameters. No other instance has more, which the callers rely on.
pub(super) fn is_adapter_instance(db: Db<'_>, instance: Instance) -> bool {
    let arguments = instance.arguments(db);
    if arguments.is_empty() {
        return false;
    }
    has_adapter_argument(&queries::declaration_signature(db, instance.declaration(db)), arguments)
}

/// `is_adapter_instance` of an instance whose declaration has `signature`.
pub(super) fn has_adapter_argument(signature: &Signature, arguments: &[Type]) -> bool {
    signature.function().is_some() && arguments.len() == signature.parameters.len() + 1
}

/// An adapter's body: one call of the C function or the intrinsic with the adapter's own parameters, whose result it
/// returns.
pub(super) fn adapter_body_build(db: Db<'_>, adapter: Instance) -> CheckedBody {
    let mut body = CheckedBody::default();
    let Some((_function_type, called_arguments)) = adapter.arguments(db).split_last() else { return body };
    let called = Instance::new(db, adapter.declaration(db), called_arguments.to_vec());
    let Some(function) = instance_function(db, called) else { return body };

    for &parameter in &function.parameters {
        let argument = adapter_parameter_read(&mut body, parameter);
        body.arguments.push(argument);
    }

    let arguments = [0, body.arguments.len() as u32];
    let call = match function.implementation {
        Implementation::Intrinsic(intrinsic) => Expression::Intrinsic { intrinsic, arguments },
        _ => {
            body.callees.push(called);
            Expression::Call { callee: 0, arguments }
        }
    };
    // The call through the value has no site of its own to give, so a trap in here, a division's, names the start of
    // the declaration the adapter stands for.
    let declaration_start = 0;
    let mut result = adapter_expression_push(&mut body, call, function.result, declaration_start);
    if matches!(function.implementation, Implementation::CImport { .. }) && c_result_needs_check(db, function.result) {
        result = adapter_expression_push(&mut body, Expression::FromC(result), function.result, declaration_start);
    }

    let void = queries::language_item(db, "void");
    let is_void = void.is_some() && function.result.as_named(db) == void;
    let returns_value = !is_void && !function.result.is_never(db);
    let statement = if returns_value { Statement::Return(Some(result)) } else { Statement::Expression(result) };
    body.statements.push(statement);
    body.blocks.push(Block { statements: [0, 1], value: None });
    body
}

/// Declares the adapter's next parameter and gives the expression that reads it.
fn adapter_parameter_read(body: &mut CheckedBody, parameter: Type) -> u32 {
    let index = body.locals.len() as u32;
    body.locals.push(Local::new(parameter, false));
    body.places.push(Place::Local(index));
    body.place_types.push(parameter);
    adapter_expression_push(body, Expression::Read(index), parameter, SITE_NONE)
}

fn adapter_expression_push(body: &mut CheckedBody, expression: Expression, written: Type, trap_site: u32) -> u32 {
    body.expressions.push(expression);
    body.types.push(written);
    body.converted.push(written);
    body.sites.push(trap_site);
    (body.expressions.len() - 1) as u32
}
