//! Functions and calls: what a callee names, the choice of an overload, R-186, and the call itself. The item "functions
//! and calls" of P1a is this file's.

use super::names::{Found, member_find, name_find};
use super::{BodyChecker, Db, Expression, FunctionSignature, Implementation, Type, declaration_span};
use crate::database::{self as queries, Declaration, DeclarationKind};
use crate::diagnostic::{Code, Label, Span};
use crate::query::Target;
use crate::syntax::{NodeIndex, NodeKind};

/// What a callee names: functions to choose among, or nothing to say.
pub(super) enum Callees {
    Functions(Vec<Declaration>),
    Silent,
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

impl BodyChecker<'_> {
    /// The functions a callee names: `name` or `scope.name`.
    /// Only a function's name is called before P3, which brings function values, R-263.
    pub(super) fn callees_find(&mut self, callee: NodeIndex) -> Callees {
        let (found, name, span) = match self.view.kind(callee) {
            NodeKind::Identifier => {
                let name = self.view.token_text(callee);
                if let Some(local) = self.local_find(name) {
                    let is_function = self.body.locals[local as usize].local_type.as_function(self.db).is_some();
                    harness::not_supported(if is_function { "P3" } else { "P1a" });
                }
                (name_find(self.db, self.file, name), name, self.view.token_span(callee))
            }
            NodeKind::Member => {
                let Some(object) = self.view.slot(callee, 0) else { return Callees::Silent };
                let (name, span) = self.member_name(callee);
                match self.scope_of(object) {
                    Some(target) => (member_find(self.db, target, name), name, span),
                    None => harness::not_supported("P5"),
                }
            }
            _ => harness::not_supported("P3"),
        };
        match found {
            Found::Declarations(named) => {
                let functions: Vec<Declaration> = named
                    .entries()
                    .filter(|entry| entry.kind == DeclarationKind::Function)
                    .map(|entry| entry.declaration)
                    .collect();
                if functions.is_empty() {
                    self.error(Code::KindWrong, format!("`{name}` is no function"), span, "called here");
                    return Callees::Silent;
                }
                Callees::Functions(functions)
            }
            Found::Scalar(_) => {
                let message = format!("`{name}` is a type; a conversion is written `{name}.(value)`");
                self.error(Code::KindWrong, message, span, "called here");
                Callees::Silent
            }
            Found::Nothing { silent: true } => Callees::Silent,
            Found::Nothing { silent: false } => {
                self.error(Code::NameUnknown, format!("no function named `{name}`"), span, "not found");
                Callees::Silent
            }
        }
    }

    pub(super) fn call_check(&mut self, node: NodeIndex) -> u32 {
        let Some(callee) = self.view.slot(node, 0) else { return self.error_expression() };
        let arguments = self.view.slot(node, 1).map(|list| self.view.children(list)).unwrap_or_default();
        let candidates = match self.callees_find(callee) {
            Callees::Functions(functions) => functions,
            Callees::Silent => return self.arguments_alone(&arguments),
        };
        let mut signatures: Vec<(Declaration, FunctionSignature)> = Vec::with_capacity(candidates.len());
        for declaration in candidates {
            let signature = queries::declaration_signature(self.db, declaration);
            let Some(function) = signature.function() else { return self.arguments_alone(&arguments) };
            // No call tells a duplicate from the first, R-186, whose one error is the duplicate's own.
            let is_duplicate = signatures
                .iter()
                .any(|(_, earlier)| (&earlier.parameters, earlier.result) == (&function.parameters, function.result));
            if !is_duplicate {
                signatures.push((declaration, function.clone()));
            }
        }
        // A call of `noreturn` ends the path whatever its arguments are, so a wrong one misses no `return`, R-380.
        self.path_ended |= signatures.iter().all(|(_, function)| function.result.is_never(self.db));
        let span = self.callee_span(callee);
        if let [(declaration, function)] = signatures.as_slice() {
            self.seen.uses(span, Target::Declaration(*declaration));
            if function.parameters.len() != arguments.len() {
                let message =
                    format!("this function takes {} arguments, given {}", function.parameters.len(), arguments.len());
                self.error(Code::ArgumentsInvalid, message, span, "called here");
                return self.arguments_alone(&arguments);
            }
            let checked: Vec<u32> = arguments
                .iter()
                .zip(&function.parameters)
                .enumerate()
                .map(|(index, (&argument, &parameter))| {
                    let reported = self.body.diagnostics.len();
                    let value = self.expression_check(argument, Some(parameter));
                    self.parameter_label(reported, argument, *declaration, index);
                    value
                })
                .collect();
            return self.call_push(*declaration, function, checked, self.view.start(node));
        }
        let called = self.overload_call(&signatures, &arguments, span, self.view.start(node));
        // With no overload chosen, one of `noreturn` may have been meant.
        self.path_ended |=
            self.type_of(called).is_error() && signatures.iter().any(|(_, function)| function.result.is_never(self.db));
        called
    }

    /// Names the parameter in the mismatch its argument was reported with, past the first `reported` diagnostics: the
    /// one at the argument itself, not one inside it, which is about another place.
    fn parameter_label(&mut self, reported: usize, argument: NodeIndex, declaration: Declaration, index: usize) {
        if self.body.diagnostics.len() == reported {
            return;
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
        let Some(mismatch) = mismatch else { return };
        let Some(span) = parameter_span(self.db, declaration, index) else { return };
        let label = Label { span, text: "the parameter it is passed to".to_owned(), primary: false };
        self.body.diagnostics[reported + mismatch].labels.push(label);
    }

    /// The arguments of a call that chose no function, each checked alone so its own mistakes are reported once: a
    /// value by itself, a literal only when its text is malformed, since its type was the call's to give.
    pub(super) fn arguments_alone(&mut self, arguments: &[NodeIndex]) -> u32 {
        for &argument in arguments {
            if !self.is_literal(argument) {
                self.expression_check(argument, None);
            } else if !Self::literal_reads(&self.view, argument) {
                self.literal_check(argument, Some(Type::ERROR));
            }
        }
        self.error_expression()
    }

    /// A call of the one overload whose parameters take the arguments, R-186: each value of its parameter's type,
    /// each literal of a type it fits. Every value is checked once, into the body, before the choice; the literals
    /// take the chosen parameters' types after it.
    pub(super) fn overload_call(
        &mut self,
        signatures: &[(Declaration, FunctionSignature)],
        arguments: &[NodeIndex],
        span: Span,
        site: u32,
    ) -> u32 {
        let values: Vec<Option<u32>> = arguments
            .iter()
            .map(|&argument| (!self.is_literal(argument)).then(|| self.expression_check(argument, None)))
            .collect();
        let literals_read =
            arguments.iter().all(|&argument| !self.is_literal(argument) || Self::literal_reads(&self.view, argument));
        let value_wrong = values.iter().flatten().any(|&value| self.type_of(value).is_error());
        if !literals_read || value_wrong {
            for (&argument, value) in arguments.iter().zip(&values) {
                if value.is_none() && !Self::literal_reads(&self.view, argument) {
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
                self.seen.uses(span, Target::Declaration(*declaration));
                let checked: Vec<u32> = arguments
                    .iter()
                    .zip(&values)
                    .zip(&function.parameters)
                    .map(|((&argument, value), &parameter)| match value {
                        Some(value) => *value,
                        None => self.literal_check(argument, Some(parameter)),
                    })
                    .collect();
                self.call_push(*declaration, function, checked, site)
            }
            // A candidate that takes the arguments once a value converts into its parameter is R-282's choice, P2's.
            (None, _)
                if signatures.iter().any(|(_, function)| {
                    function.parameters.len() == arguments.len()
                        && function.parameters.iter().zip(&values).zip(arguments).all(|((&parameter, value), &node)| {
                            match value {
                                Some(value) => self.type_of(*value).passes_as(self.db, parameter),
                                None => self.literal_fits(node, parameter),
                            }
                        })
                }) =>
            {
                harness::not_supported("P2")
            }
            (None, _) => {
                let given: Vec<String> = values
                    .iter()
                    .map(|value| value.map_or("a literal".to_owned(), |value| self.name(self.type_of(value))))
                    .collect();
                let message = format!("no overload of this function takes ({})", given.join(", "));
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
            _ => self.view.token_span(callee),
        }
    }

    /// The call of a chosen function over its checked arguments, an intrinsic's row or a call, whose own checks trap
    /// at the copy's byte `site`, R-121.
    pub(super) fn call_push(
        &mut self,
        declaration: Declaration,
        function: &FunctionSignature,
        checked: Vec<u32>,
        site: u32,
    ) -> u32 {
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
        let next = self.body.callees.len() as u32;
        let callee = *self.callee_indices.entry(queries::declaration_index(declaration)).or_insert(next);
        if callee == next {
            self.body.callees.push(declaration);
        }
        self.push_at(Expression::Call { callee, arguments }, function.result, site)
    }

    /// The call of an operator or conversion declaration over its checked operands.
    pub(super) fn operator_call(&mut self, declaration: Declaration, operands: Vec<u32>, site: u32) -> u32 {
        let signature = queries::declaration_signature(self.db, declaration);
        match signature.function() {
            Some(function) => self.call_push(declaration, function, operands, site),
            None => self.error_expression(),
        }
    }
}
