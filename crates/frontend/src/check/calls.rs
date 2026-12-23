//! Functions and calls: what a callee names, the choice of an overload, R-186, and the call itself. The item "functions
//! and calls" of P1a is this file's.

use super::names::{Found, path_names};
use super::{
    BodyChecker, Db, Expression, FunctionSignature, Implementation, Place, SignatureKind, Type, declaration_span,
    name_lost,
};
use crate::database::{self as queries, Declaration, DeclarationKind, declaration_name};
use crate::diagnostic::{Code, Label, Span};
use crate::lang::{Primitive, Scalar};
use crate::query::Target;
use crate::syntax::{NodeIndex, NodeKind};

/// What a callee names: functions to choose among, a function no declaration tells of, or, once reported, what is none.
pub(super) enum Callees {
    Functions(Vec<Declaration>),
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
                let (name, span) = self.member_name(callee);
                match self.member_named(callee) {
                    Some(found) => (found, name, span),
                    None if self.object_failed(callee) => return Callees::Unknown,
                    None => harness::not_supported("P5"),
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
            Found::Scalar(_) => {
                let message = format!("`{name}` is a type; a conversion is written `{name}.(value)`");
                self.error(Code::KindWrong, message, span, "called here");
                Callees::NoFunction
            }
            Found::Scope(_) => {
                self.error(Code::KindWrong, format!("`{name}` is no function"), span, "called here");
                Callees::NoFunction
            }
            missing @ (Found::Private(_) | Found::Nothing { .. }) => {
                self.body.diagnostics.extend(missing.missing(self.db, "function", name, span));
                Callees::Unknown
            }
        }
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

    pub(super) fn call_check(&mut self, node: NodeIndex) -> u32 {
        let Some(callee) = self.view.slot(node, 0) else { return self.error_expression() };
        let arguments = self.view.slot(node, 1).map(|list| self.view.children(list)).unwrap_or_default();
        let candidates = match self.callees_find(callee) {
            Callees::Functions(functions) => functions,
            Callees::Unknown => return self.arguments_alone(&arguments, true),
            Callees::NoFunction => return self.arguments_alone(&arguments, false),
        };
        if let [declaration] = candidates.as_slice()
            && let SignatureKind::Primitive(primitive) = queries::declaration_signature(self.db, *declaration).kind
        {
            return self.primitive_call(primitive, &arguments, self.callee_span(callee));
        }
        let mut signatures: Vec<(Declaration, FunctionSignature)> = Vec::with_capacity(candidates.len());
        for declaration in candidates {
            let signature = queries::declaration_signature(self.db, declaration);
            let Some(function) = signature.function() else {
                // A macro still called here is a constant of the body, the prelude's, or one whose error is given.
                if queries::is_macro(self.db, declaration) && !self.view.is_incomplete() {
                    self.value_waits("P5");
                }
                return self.arguments_alone(&arguments, true);
            };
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
            self.seen_at(callee).uses(span, Target::Declaration(*declaration));
            if self.seen.is_recording() {
                // A call being written may lack arguments still, and is then checked without its parameters' types.
                for (&argument, &parameter) in arguments.iter().zip(&function.parameters) {
                    self.wanted_record(argument, Some(parameter));
                }
            }
            if function.parameters.len() != arguments.len() {
                if self.overload_lost(callee, *declaration) {
                    return self.arguments_alone(&arguments, true);
                }
                let message =
                    format!("this function takes {} arguments, given {}", function.parameters.len(), arguments.len());
                self.error(Code::ArgumentsInvalid, message, span, "called here");
                return self.arguments_alone(&arguments, false);
            }
            let mut checked: Vec<u32> = Vec::with_capacity(arguments.len());
            for (index, (&argument, &parameter)) in arguments.iter().zip(&function.parameters).enumerate() {
                if self.is_literal(argument)
                    && !self.literal_argument_fits(argument, parameter)
                    && self.overload_lost(callee, *declaration)
                {
                    return self.arguments_alone(&arguments[index..], true);
                }
                let reported = self.body.diagnostics.len();
                let value = self.expression_check(argument, Some(parameter));
                let mismatch = self.mismatch_find(reported, argument);
                if !self.value_argument_fits(argument, value, parameter) && self.overload_lost(callee, *declaration) {
                    mismatch.map(|mismatch| self.body.diagnostics.remove(mismatch));
                    return self.arguments_alone(&arguments[index + 1..], true);
                }
                if let Some(mismatch) = mismatch {
                    self.parameter_label(mismatch, *declaration, index);
                }
                checked.push(value);
            }
            return self.call_push(*declaration, function, checked, self.view.start(node));
        }
        let called = self.overload_call(&signatures, &arguments, callee, self.view.start(node));
        // With no overload chosen, one of `noreturn` may have been meant.
        self.path_ended |=
            self.type_of(called).is_error() && signatures.iter().any(|(_, function)| function.result.is_never(self.db));
        called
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
            || !Self::literal_reads(&self.view, argument)
            || !parameter.is_float() && self.literal_fits(argument, parameter)
    }

    /// Whether a syntax error could have lost an overload of the functions a callee found, `found` one of them: in
    /// their file, or in the body's own, whose declarations stand before the prelude's. The call that fits none of the
    /// others is then no error, R-380. Read only by such a call, so a call that fits depends on no lost name.
    fn overload_lost(&self, callee: NodeIndex, found: Declaration) -> bool {
        let name = declaration_name(self.db, found);
        // A type's member, `Counter.doubled`, is lost by its own name.
        let name = name.rsplit_once('.').map_or(name, |(_, member)| member);
        let (declaring, own) = (found.file(self.db), self.scope_at(callee).file);
        let is_bare = self.view.kind(callee) == NodeKind::Identifier;
        name_lost(self.db, declaring, name) || is_bare && declaring != own && name_lost(self.db, own, name)
    }

    /// The arguments of a call that chose no function, each checked alone so its own mistakes are reported once: a
    /// value by itself, a literal only when its text is malformed, since its type was the call's to give, a `.{ ... }`'s
    /// and a `.name`'s with it. `ends` says whether the function meant may return `noreturn`, so the path's missing
    /// `return` is no second mistake, R-380.
    pub(super) fn arguments_alone(&mut self, arguments: &[NodeIndex], ends: bool) -> u32 {
        for &argument in arguments {
            if !self.is_literal(argument) {
                self.expression_check(argument, Some(Type::ERROR));
            } else if !Self::literal_reads(&self.view, argument) {
                self.literal_check(argument, Some(Type::ERROR));
            }
        }
        self.path_ended |= ends;
        self.error_expression()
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
                self.call_push(*declaration, function, checked, site)
            }
            (None, _) if signatures.first().is_some_and(|(found, _)| self.overload_lost(callee, *found)) => {
                self.path_ended = true;
                self.error_expression()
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
                let span = self.callee_span(callee);
                self.error(Code::ArgumentsInvalid, message, span, "called here");
                self.error_expression()
            }
            // Several fit only through a literal's class, R-261, or only the result type could decide between
            // them: R-186's choice among parameter overloads, P2's.
            (Some(_), _) => harness::not_supported("P2"),
        }
    }

    /// A call of a `meta` primitive, typed by its arguments: `meta.element(pointer, index)` keeps its pointer's type,
    /// `mut` included, R-247.
    fn primitive_call(&mut self, primitive: Primitive, arguments: &[NodeIndex], span: Span) -> u32 {
        let Primitive::Element = primitive;
        let &[pointer_node, index] = arguments else {
            let message = format!("this function takes 2 arguments, given {}", arguments.len());
            self.error(Code::ArgumentsInvalid, message, span, "called here");
            return self.arguments_alone(arguments, false);
        };
        let pointer = self.expression_check(pointer_node, None);
        let index = self.expression_check(index, Some(Type::scalar(Scalar::U64)));
        let written = self.type_of(pointer);
        if written.is_never(self.db) {
            self.unreached.push(index);
            return pointer;
        }
        let Some((pointee, _)) = written.pointee(self.db) else {
            if !written.is_error() {
                let message = format!("expected a pointer, found `{}`", self.name(written));
                self.error(Code::TypeMismatch, message, self.view.span(pointer_node), "no pointer");
            }
            return self.error_expression();
        };
        let place = self.place_push(Place::Pointee(pointer), pointee);
        self.push(Expression::Element { place, index }, written)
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
