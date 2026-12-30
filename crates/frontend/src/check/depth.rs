//! What is reported where instances nest without end, R-311, which `instances` finds:
//!
//! 1. A generic type whose members hold it over an ever larger argument, `growing_type_diagnostic`.
//! 2. Calls that lead to an instance `arguments_nest_past` refuses, or to more than `ARGUMENTS_GROWN_MAX` lists of
//!    arguments. The walk over the program's instances gives the row of calls that leads there, and
//!    `deep_calls_diagnostic` reports it at the call that grows an argument.
//! 3. A type written deeper than its constructor allows, `deep_type_diagnostic`.
//!
//! `callees_own` tells the walk which calls of a body have arguments of their own.

use std::collections::{BTreeMap, BTreeSet};

use super::generics::{INSTANCE_DEPTH_MAX, instance_function};
use super::names::{Found, Scope, name_find, path_names, path_texts, path_walk};
use super::scopes::type_parameter_names;
use super::types::{NESTED_NAMES_SHOWN, type_name_shown};
use super::{
    CheckedBody, Db, Expression, Type, View, constant_type, declaration_name_span, declared_parameters_named,
    file_is_std, is_constant, token_span_from, type_name, unsized_type_brought,
};
use crate::database::{
    self as queries, Declaration, Instance, Program, declaration_index, declaration_name, instance_index, name_text,
};
use crate::diagnostic::{Code, Diagnostic, Span};
use crate::instances::{
    ARGUMENTS_GROWN_MAX, ARGUMENTS_NESTED_MAX, ARGUMENTS_SHOWN, DeepCalls, GrowingType, HeldBy, Refusal,
    grown_argument_find, growth_find, has_grown_argument,
};
use crate::layout;
use crate::syntax::{NodeIndex, NodeKind};

// -------------------------------------------------------------------------------------------------- growing types

/// The error of a type that needs itself over an ever larger argument, at the member that grows it, and once for the
/// types that grow one another.
pub(super) fn growing_type_diagnostic(db: Db<'_>, declaration: Declaration, held_by: HeldBy) -> Option<Diagnostic> {
    if !has_grown_argument(db, declaration) {
        return None;
    }
    let types = queries::growing_types(db, Program::get(db), held_by);
    let growing = types.reported.get(&declaration_index(declaration))?;
    let written = held_name_find(db, growing)?;
    let behind = if held_by == HeldBy::Value { "behind a pointer and " } else { "" };
    let name = declaration_name(db, declaration);
    let endless = EndlessArgument {
        declaration,
        index: growing.parameter as usize,
        each_round: growing.parameter_each_round.clone(),
        nested_max: INSTANCE_DEPTH_MAX,
    };
    let message = endless.message(db);
    let error = Diagnostic::error(Code::InstancesTooDeep, message)
        .with_primary(written.name, format!("the argument grows to `{}` here", written.argument))
        .with_help(format!("hold `{name}` {behind}over the same argument at each level"));
    Some(error)
}

/// How a member writes an instance it holds: where it names the type, in the holder's copy, and one of its arguments.
struct WrittenInstance {
    name: Span,
    argument: String,
}

fn held_name_find(db: Db<'_>, growing: &GrowingType) -> Option<WrittenInstance> {
    let argument = growing.argument as usize;
    let syntax = queries::declaration_syntax(db, growing.declaration)?;
    let view = View::new(&syntax);
    let members = view.slot(view.slot(view.declaration()?, 2)?, 2)?;
    let member = view.unmarked(*view.children(members).get(growing.member as usize)?)?;
    let written = view.slot(member, 1)?;
    let scope = Scope::of(db, growing.declaration);
    let mut open: Vec<NodeIndex> = vec![written];
    while let Some(node) = open.pop() {
        open.extend(view.children(node).into_iter().rev());
        if view.kind(node) != NodeKind::Call {
            continue;
        }
        let Some(callee) = view.slot(node, 0) else { continue };
        let Some(path) = path_names(&view, callee) else { continue };
        if path_walk(db, scope, &path_texts(&path)).found.declaration() != Some(growing.held) {
            continue;
        }
        let arguments = view.slot(node, 1).map(|list| view.children(list)).unwrap_or_default();
        if let Some(&given) = arguments.get(argument)
            // Of two instances in one member, the one whose argument grows.
            && path_names(&view, given).is_none()
        {
            return Some(WrittenInstance { name: view.span(callee), argument: view.text(given).to_owned() });
        }
    }
    // An alias of the type or a constant beside it writes the argument.
    let grown = declared_parameters_named(db, type_name(db, growing.grown), growing.declaration);
    Some(WrittenInstance { name: view.span(written), argument: grown })
}

// ------------------------------------------------------------------------------------------- calls of own arguments

/// The instances that a body calls over types which follow from no argument of its own, sorted by `instance_index`.
/// `take(held)` after `let held: ?*u8 = .none` is such a call, also in an instance over `u8`: only the text tells it
/// from `take(value)` where `value: ?*T`. A name about which it does not tell counts as one that follows.
pub(crate) fn callees_own(db: Db<'_>, caller: Instance, body: &CheckedBody) -> Vec<Instance> {
    let declaration = caller.declaration(db);
    let Some(syntax) = queries::declaration_syntax(db, declaration) else { return Vec::new() };
    let view = View::new(&syntax);
    let literal = view.declaration().and_then(|node| view.slot(node, 2));
    let Some(block) = literal.and_then(|literal| view.slot(literal, 5)) else { return Vec::new() };
    let mut names = OwnNames { db, view: &view, scope: Scope::around(db, declaration), lets: BTreeMap::new() };
    let mut calls = Vec::new();
    let mut open = vec![block];
    while let Some(node) = open.pop() {
        open.extend(view.children(node).into_iter().rev());
        if view.kind(node) == NodeKind::Declaration {
            names.let_add(node);
        } else if view.kind(node) == NodeKind::Call {
            calls.push(node);
        }
    }
    // Two calls may start at one byte, `f(a)(b)`.
    let mut calls_own: BTreeMap<u32, bool> = BTreeMap::new();
    for call in calls {
        let is_own = names.are_own(call);
        calls_own.entry(view.start(call)).and_modify(|known| *known &= is_own).or_insert(is_own);
    }
    let mut callees_own: BTreeMap<u32, bool> = BTreeMap::new();
    for (expression, site) in body.expressions.iter().zip(&body.sites) {
        let Expression::Call { callee, .. } = *expression else { continue };
        let is_own = calls_own.get(site).copied().unwrap_or(false);
        callees_own.entry(callee).and_modify(|known| *known &= is_own).or_insert(is_own);
    }
    let own = callees_own.into_iter().filter(|&(_, is_own)| is_own);
    let mut own: Vec<Instance> = own.map(|(callee, _)| body.callees[callee as usize]).collect();
    own.sort_unstable_by_key(|&callee| instance_index(callee));
    own
}

/// The names of a function's copy, and of each `let` whether its type follows from no compile time parameter.
struct OwnNames<'names> {
    db: Db<'names>,
    view: &'names View<'names>,
    scope: Scope,
    lets: BTreeMap<&'names str, bool>,
}

impl OwnNames<'_> {
    /// Adds the name of a `let` by its type where one is written, else by its value. Of several under one name none is
    /// own unless all are.
    fn let_add(&mut self, statement: NodeIndex) {
        let Some(name) = self.view.slot(statement, 0) else { return };
        if self.view.kind(name) != NodeKind::Identifier {
            return;
        }
        let gives_type = self.view.slot(statement, 1).or_else(|| self.view.slot(statement, 2));
        let is_own = gives_type.is_some_and(|node| self.are_own(node));
        self.lets.entry(self.view.token_text(name)).and_modify(|known| *known &= is_own).or_insert(is_own);
    }

    /// Whether every name in `node` is one of a `let` that is own, or of a declaration outside the body.
    fn are_own(&self, node: NodeIndex) -> bool {
        let mut open = vec![node];
        while let Some(node) = open.pop() {
            if self.view.kind(node) == NodeKind::Identifier && !self.is_own(self.view.token_text(node)) {
                return false;
            }
            if self.view.kind(node) == NodeKind::Member {
                // The name after the dot follows from what stands before it.
                open.extend(self.view.slot(node, 0));
            } else {
                open.extend(self.view.children(node));
            }
        }
        true
    }

    fn is_own(&self, name: &str) -> bool {
        if let Some(&is_own) = self.lets.get(name) {
            return is_own;
        }
        let is_parameter = type_parameter_names(self.view).any(|parameter| parameter == name);
        !is_parameter && !matches!(name_find(self.db, self.scope, name), Found::Nothing { .. })
    }
}

// ----------------------------------------------------------------------------------------------------- deep calls

/// Whether the types of a row's last call have their error already: no function of the row grows them, and a
/// declaration or the body that makes the call holds one that is written deeper than instances nest.
pub(crate) fn is_row_reported(db: Db<'_>, calls: &[Instance]) -> bool {
    let [.., caller, called] = calls else { return false };
    let is_deep_type = |found: &Diagnostic| found.code == Code::InstancesTooDeep;
    let body = queries::body_check(db, *caller);
    // The argument may be a field of a value whose type is in error.
    let used = called.arguments(db).iter().chain(&body.types).copied();
    growth_find(db, calls).is_none() && (body.diagnostics.iter().any(is_deep_type) || is_deep_type_reported(db, used))
}

/// The error of a row of calls to an instance that may not be, and the function that makes the call it stands at, in
/// whose copy it is positioned: the call that grows an argument, or the last one outside `std/`.
pub(crate) fn deep_calls_diagnostic(db: Db<'_>, deep: &DeepCalls) -> Option<(Declaration, Diagnostic)> {
    let calls = &deep.calls[..];
    let is_own = |caller: &usize| !file_is_std(db, calls[*caller].declaration(db).file(db));
    let callers = 0..calls.len() - 1;
    let growth = growth_find(db, calls).filter(|_| deep.refusal == Refusal::Depth);
    let growing = growth.as_ref().and_then(|growth| {
        let grows = |caller: &usize| grown_argument_find(db, calls[*caller], calls[*caller + 1]).is_some();
        (growth.before..growth.after).filter(is_own).find(grows)
    });
    let caller = growing.or_else(|| callers.rev().find(is_own))?;
    let called = calls[caller + 1];
    let (message, help) = match growth {
        Some(growth) => {
            // Of the function it calls where that one grows, else of the one that was found to grow.
            let grown = endless_argument_find(db, calls, called.declaration(db))
                .or_else(|| endless_argument_find(db, &calls[..=growth.after], calls[growth.after].declaration(db)));
            let grown = grown.expect("the calls of a growth grow an argument");
            (grown.message(db), "pass an argument of the same type at each call".to_owned())
        }
        None => refused_message(db, called, deep.refusal),
    };
    let error = Diagnostic::error(Code::InstancesTooDeep, message)
        .with_primary(call_span(db, calls[caller], called)?, "called here")
        .with_help(help);
    Some((calls[caller].declaration(db), error))
}

/// What the last call of `declaration` in a row grew over the call of it before.
fn endless_argument_find(db: Db<'_>, calls: &[Instance], declaration: Declaration) -> Option<EndlessArgument> {
    let own: Vec<Instance> = calls.iter().copied().filter(|call| call.declaration(db) == declaration).collect();
    let [.., before, last] = own[..] else { return None };
    let index = grown_argument_find(db, before, last)?;
    let each_round = own.iter().take(ARGUMENTS_SHOWN).map(|call| call.arguments(db)[index]).collect();
    Some(EndlessArgument { declaration, index, each_round, nested_max: ARGUMENTS_NESTED_MAX })
}

/// The message and the help of a row in which no function grows.
fn refused_message(db: Db<'_>, called: Instance, refusal: Refusal) -> (String, String) {
    let name = declaration_name(db, called.declaration(db));
    match refusal {
        Refusal::Depth => {
            let deepest = called.arguments(db).iter().find(|given| given.nests_past(db, ARGUMENTS_NESTED_MAX));
            let shown = deepest.map_or_else(String::new, |given| type_name_shown(db, *given, NESTED_NAMES_SHOWN));
            let message = format!(
                "`{name}` is instantiated over `{shown}`, in which more than {ARGUMENTS_NESTED_MAX} types nest"
            );
            (
                message,
                "name a part of the type in a struct of its own: what stands behind a name nests no deeper".to_owned(),
            )
        }
        Refusal::Count => {
            let message = format!(
                "this call of `{name}` leads to instances over more than {ARGUMENTS_GROWN_MAX} lists of arguments, each \
                 written over the one before"
            );
            (message, "let fewer calls pass on arguments of new types".to_owned())
        }
    }
}

/// The first name of the call of `called` in the caller's copy, the caller's own name where it uses it otherwise.
fn call_span(db: Db<'_>, caller: Instance, called: Instance) -> Option<Span> {
    let body = queries::body_check(db, caller);
    let is_call = |expression: &Expression| {
        let Expression::Call { callee, .. } = *expression else { return false };
        body.callees[callee as usize] == called
    };
    let declaration = caller.declaration(db);
    let Some(row) = body.expressions.iter().position(is_call) else { return declaration_name_span(db, declaration) };
    token_span_from(db, declaration, body.sites[row])
}

// ------------------------------------------------------------------------------------------------------ deep types

/// The error of a type written deeper than instances nest, at the name of the declaration that first holds it.
pub(super) fn deep_type_diagnostic(db: Db<'_>, declaration: Declaration, written: Type) -> Option<Diagnostic> {
    let shown = type_name_shown(db, written, NESTED_NAMES_SHOWN);
    let message = format!("`{shown}` nests deeper than instances may, {INSTANCE_DEPTH_MAX} levels");
    let name = declaration_name_span(db, declaration)?;
    Some(Diagnostic::error(Code::InstancesTooDeep, message).with_primary(name, "holds a type nested too deep"))
}

/// Whether the declaration of one of `types`, or of what they are written over, holds a type nested too deep and so
/// reports it: what a body reads of such a value nests too deep by the same mistake.
pub(super) fn is_deep_type_reported<Types>(db: Db<'_>, types: Types) -> bool
where
    Types: Iterator<Item = Type>,
{
    let mut met = BTreeSet::new();
    let parts = types.filter(|written| met.insert(written.index())).flat_map(|written| written.all_parts(db));
    let mut declared = parts.filter_map(|part| part.as_declared(db));
    declared.any(|(declaration, _)| layout::deep_type_held(db, Instance::of(db, declaration)).is_some())
}

/// Whether an argument of the instance holds a type nested too deep, which what calls it reports.
pub(super) fn is_over_deep_type(db: Db<'_>, instance: Instance) -> bool {
    instance.arguments(db).iter().any(|&argument| layout::deep_type_within(db, argument).is_some())
}

/// Whether one of the functions and constants that a body names gives a type nested too deep, which that one reports.
pub(super) fn is_deep_type_given(db: Db<'_>, named: &[Instance]) -> bool {
    named.iter().any(|&named| {
        let given = match is_constant(db, named.declaration(db)) {
            true => constant_type(db, named),
            false => instance_function(db, named).map(|function| function.result),
        };
        let has_deep = given.is_some_and(|given| layout::deep_type_within(db, given).is_some());
        has_deep && !is_over_deep_type(db, named) && unsized_type_brought(db, named).is_none()
    })
}

// --------------------------------------------------------------------------------------------------------- message

/// The argument number `index` of a declaration that instantiates itself without end, at first and each time after.
struct EndlessArgument {
    declaration: Declaration,
    index: usize,
    each_round: Vec<Type>,
    nested_max: usize,
}

impl EndlessArgument {
    fn message(&self, db: Db<'_>) -> String {
        let signature = queries::declaration_signature(db, self.declaration);
        let parameter = name_text(db, signature.parameters[self.index].name);
        let named = |written: &Type| {
            let text = type_name_shown(db, *written, NESTED_NAMES_SHOWN);
            format!("`{}`", declared_parameters_named(db, text, self.declaration))
        };
        let arguments: Vec<String> = self.each_round.iter().map(named).collect();
        let is_elided = arguments.windows(2).any(|pair| pair[0] == pair[1]);
        let grown = match is_elided || arguments.len() < 2 {
            // They differ only where a message no longer writes them out.
            true => format!("is {}, and one type deeper each time", arguments[0]),
            false => format!("is {}, and so on", arguments.join(", then ")),
        };
        format!(
            "`{}` instantiates itself without end, and instances nest at most {} deep: its argument \
             `{parameter}` {grown}",
            declaration_name(db, self.declaration),
            self.nested_max
        )
    }
}
