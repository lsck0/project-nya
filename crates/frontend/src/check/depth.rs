//! What is reported where instances nest without end, R-311:
//!
//! 1. A generic type whose members hold it over an ever larger argument. Its declaration alone tells, since nothing
//!    asks for the instances behind a pointer: `growing_types_build` finds all of the program in one pass over the
//!    parameters of its types, and `growing_type_diagnostic` reports one.
//! 2. Calls that lead to an instance `arguments_nest_past` refuses. The walk over the program's instances gives the row of
//!    calls that leads there, and `deep_calls_diagnostic` reports it at the call that grows an argument.
//! 3. A type written deeper than that, `deep_type_diagnostic`.

use std::collections::{BTreeMap, BTreeSet};

use super::generics::{DeepCalls, INSTANCE_DEPTH_MAX, Refusal};
use super::names::{Scope, path_names, path_texts, path_walk};
use super::scopes::{Graph, held_parameters, members_by_value, stable_key};
use super::types::{NESTED_NAMES_SHOWN, TypeList, type_name_shown};
use super::{
    Db, Expression, SignatureKind, Type, TypeKey, View, declaration_kind, declaration_name_span,
    declared_parameters_named, file_is_std, token_span_from, type_name,
};
use crate::database::{
    self as queries, Declaration, DeclarationKind, Instance, Program, declaration_index, declaration_name, name_text,
};
use crate::diagnostic::{Code, Diagnostic, Span};
use crate::layout;
use crate::syntax::{NodeIndex, NodeKind};

// ---------------------------------------------------------------------------------------------------------- the rule

/// How many types nest in an instance's arguments, a pointer, an array and `?` among them: a number of the instance's
/// own, whichever way leads to it and however many others there are. One more than the bound stands for any deeper.
pub(super) fn arguments_nesting(db: Db<'_>, arguments: &[Type]) -> usize {
    arguments.iter().map(|argument| argument.nesting(db, INSTANCE_DEPTH_MAX + 1)).max().unwrap_or(0)
}

/// Whether the types in an instance's arguments nest deeper than they may. Nothing checks or runs such an instance: who
/// leads to it has the error.
pub(crate) fn arguments_nest_past(db: Db<'_>, arguments: &[Type]) -> bool {
    arguments_nesting(db, arguments) > INSTANCE_DEPTH_MAX
}

/// An instance whose types nest less deep weighs nothing, and one whose types nest deeper than the second bound no more
/// than one there.
const WEIGHED_NESTING: (usize, usize) = (4, 12);

/// What the instances of a program may weigh together: 131,072 in which four types nest, or 512 of twelve or more.
/// Functions that call each other with two larger arguments each double their instances at each level, so that no
/// machine checks all of them, though none nests too deep.
pub(super) const WEIGHT_MAX: u64 = 1 << 21;

/// What an instance adds to `WEIGHT_MAX`: twice as much for each level.
pub(super) fn nesting_weight(nesting: usize) -> u64 {
    let (from, to) = WEIGHED_NESTING;
    if nesting < from { 0 } else { 1 << nesting.min(to) }
}

// -------------------------------------------------------------------------------------------------- growing types

/// How a type holds the instances that a search for ever larger arguments follows.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(u8)]
pub(crate) enum HeldBy {
    Value,
    /// By value or behind a pointer.
    Any,
}
const _: () = assert!(size_of::<HeldBy>() == 1);

/// A type that needs itself over an ever larger argument, by the member that grows it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct GrowingType {
    declaration: Declaration,
    /// Which of its members, in the order written, holds `held` over the grown argument.
    member: u32,
    held: Declaration,
    /// Which argument of `held` grows, and what it is there, written over the parameters of `declaration`.
    argument: u32,
    grown: Type,
    /// Which parameter of `declaration` it grows from, at first and after each of the next times around.
    parameter: u32,
    shown: Vec<Type>,
}

/// The types of the program that grow their own arguments.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub(crate) struct GrowingTypes {
    /// Of the types that grow one another the one with the smallest stable key, by its `declaration_index`.
    reported: BTreeMap<u32, GrowingType>,
    /// The `declaration_index` of each.
    growing: BTreeSet<u32>,
}

/// An instance over a parameter that a member of a type holds.
struct HeldInstance {
    /// Which of `ParameterGraph::types` holds it.
    holder: u32,
    member: u32,
    instance: Type,
}
const _: () = assert!(size_of::<HeldInstance>() == 12);

/// How an argument of a held instance follows from a parameter of its holder. Both parameters are numbered through all
/// types, `ParameterGraph::parameter_starts`.
struct ParameterStep {
    /// Which of `ParameterGraph::held`.
    held: u32,
    from: u32,
    to: u32,
    /// The argument is written over the parameter and is not the parameter itself.
    grows: bool,
}
const _: () = assert!(size_of::<ParameterStep>() == 16);

/// Which of `ParameterGraph::types` a declaration is.
struct TypeNumber {
    declaration_index: u32,
    number: u32,
}
const _: () = assert!(size_of::<TypeNumber>() == 8);

/// The parameters of generic types and how the instances that their members hold carry them on.
#[derive(Default)]
struct ParameterGraph {
    types: Vec<Declaration>,
    /// Which of `types` each is, by its `declaration_index`.
    numbers: Vec<TypeNumber>,
    /// The parameters of type `i` are the numbers `parameter_starts[i]..parameter_starts[i + 1]`.
    parameter_starts: Vec<u32>,
    held: Vec<HeldInstance>,
    /// How many of `held` have their steps.
    held_with_steps: usize,
    /// By the parameter each starts from.
    steps: Vec<ParameterStep>,
}

/// `growing_types`' body.
///
/// 1. `ParameterGraph::of_program` lists the parameters of the generic types and the steps between them, each member
///    read once.
/// 2. `ParameterGraph::knots_find` finds the parameters that lead back to themselves. A type grows its argument where
///    a step within such a knot grows it.
/// 3. Of each knot the type with the smallest stable key reports it, so no order of declarations decides.
pub(crate) fn growing_types_build(db: Db<'_>, program: Program, held_by: HeldBy) -> GrowingTypes {
    let graph = ParameterGraph::of_program(db, program, held_by);
    harness::counter!("check.growth_steps", graph.steps.len() as u64);
    let knots = graph.knots_find();
    let mut growing_types = GrowingTypes::default();
    // The step that reports each knot.
    let mut reporting: BTreeMap<u32, &ParameterStep> = BTreeMap::new();
    for step in graph.steps.iter().filter(|step| step.grows) {
        let knot = knots[step.from as usize];
        if knot == KNOT_NONE || knot != knots[step.to as usize] {
            continue;
        }
        let declaration = graph.holder_of(step);
        growing_types.growing.insert(declaration_index(declaration));
        let known = reporting.entry(knot).or_insert(step);
        if stable_key(db, declaration) < stable_key(db, graph.holder_of(known)) {
            *known = step;
        }
    }
    for step in reporting.into_values() {
        let growing = graph.growing_type(db, step);
        growing_types.reported.entry(declaration_index(growing.declaration)).or_insert(growing);
    }
    growing_types
}

/// The knot of a parameter that does not lead back to itself.
const KNOT_NONE: u32 = u32::MAX;

impl ParameterGraph {
    /// The graph of the generic types of the files read whole and of all that their members hold.
    fn of_program(db: Db<'_>, program: Program, held_by: HeldBy) -> Self {
        let mut graph = Self { parameter_starts: vec![0], ..Self::default() };
        for &file in program.files(db).iter().filter(|&&file| !queries::is_outlined(db, file)) {
            for declaration in queries::declarations(db, file) {
                if declaration_kind(db, declaration) == Some(DeclarationKind::Type) {
                    graph.type_list(db, declaration);
                }
            }
        }
        graph.numbers.sort_unstable_by_key(|numbered| numbered.declaration_index);
        let mut parts = Vec::new();
        let mut holder = 0;
        while let Some(&declaration) = graph.types.get(holder) {
            members_visit(db, declaration, |member, written| {
                let mut held_add = |part: Type| {
                    if matches!(part.key(db), TypeKey::Instance { .. }) && part.is_generic(db) {
                        graph.held.push(HeldInstance { holder: holder as u32, member, instance: part });
                    }
                };
                match held_by {
                    HeldBy::Any => written.parts_visit(db, &mut held_add),
                    HeldBy::Value => {
                        parts_by_value(db, written, &mut parts);
                        parts.iter().copied().for_each(held_add);
                    }
                }
            });
            holder += 1;
            // What the members just read hold is read after them.
            graph.steps_add(db);
        }
        graph.steps.sort_by_key(|step| step.from);
        graph
    }

    /// Lists a type with its parameters, the last of `numbers`; `None` for one that has none.
    fn type_list(&mut self, db: Db<'_>, declaration: Declaration) -> Option<u32> {
        let count = queries::type_parameters(db, declaration).parameters.len() as u32;
        if count == 0 {
            return None;
        }
        let number = self.types.len() as u32;
        self.types.push(declaration);
        self.parameter_starts.push(self.parameter_starts[number as usize] + count);
        self.numbers.push(TypeNumber { declaration_index: declaration_index(declaration), number });
        Some(number)
    }

    /// Which of `types` a held one is. One of an outlined file is listed when a member first holds it.
    fn type_number(&mut self, db: Db<'_>, declaration: Declaration) -> Option<u32> {
        let index = declaration_index(declaration);
        let place = match self.numbers.binary_search_by_key(&index, |numbered| numbered.declaration_index) {
            Ok(known) => return Some(self.numbers[known].number),
            Err(place) => place,
        };
        let number = self.type_list(db, declaration)?;
        self.numbers[place..].rotate_right(1);
        Some(number)
    }

    /// Adds the steps of the held instances that have none yet, the last ones.
    fn steps_add(&mut self, db: Db<'_>) {
        for held in self.held_with_steps..self.held.len() {
            let HeldInstance { holder, instance, .. } = self.held[held];
            let TypeKey::Instance { declaration, arguments } = *instance.key(db) else { continue };
            let Some(number) = self.type_number(db, declaration) else { continue };
            let to_start = self.parameter_starts[number as usize];
            let from_start = self.parameter_starts[holder as usize];
            for (to, argument) in (to_start..self.parameter_starts[number as usize + 1]).zip(arguments.types(db)) {
                let is_parameter = matches!(argument.key(db), TypeKey::Parameter(_));
                let steps = &mut self.steps;
                argument.parts_visit(db, &mut |part| {
                    let TypeKey::Parameter(index) = *part.key(db) else { return };
                    steps.push(ParameterStep { held: held as u32, from: from_start + index, to, grows: !is_parameter });
                });
            }
        }
        self.held_with_steps = self.held.len();
    }

    /// The knot of each parameter, the parameters that all lead to each other.
    fn knots_find(&self) -> Vec<u32> {
        let count = *self.parameter_starts.last().expect("the list ends with the count");
        let mut graph = Graph { needs: Vec::with_capacity(self.steps.len()), starts: vec![0] };
        for parameter in 0..count {
            graph.needs.extend(self.steps_from(parameter).iter().map(|step| step.to));
            graph.starts.push(graph.needs.len() as u32);
        }
        let mut knots = vec![KNOT_NONE; count as usize];
        let parameters: Vec<u32> = (0..count).collect();
        for (number, knot) in (0..).zip(graph.knots(&parameters)) {
            for parameter in knot {
                knots[parameter as usize] = number;
            }
        }
        knots
    }

    fn steps_from(&self, parameter: u32) -> &[ParameterStep] {
        let first = self.steps.partition_point(|step| step.from < parameter);
        let count = self.steps[first..].partition_point(|step| step.from == parameter);
        &self.steps[first..first + count]
    }

    fn holder_of(&self, step: &ParameterStep) -> Declaration {
        self.types[self.held[step.held as usize].holder as usize]
    }

    /// What `growing_type_diagnostic` says of a step that grows an argument and leads back to where it starts.
    fn growing_type(&self, db: Db<'_>, step: &ParameterStep) -> GrowingType {
        let HeldInstance { holder, member, instance } = self.held[step.held as usize];
        let (held, arguments) = instance.as_declared(db).expect("a held instance is one of a declared type");
        let to_start = self.parameter_starts[self.number_of(step.to)];
        let argument = step.to - to_start;
        GrowingType {
            declaration: self.types[holder as usize],
            member,
            held,
            argument,
            grown: arguments.types(db).nth(argument as usize).expect("a step leads to an argument"),
            parameter: step.from - self.parameter_starts[holder as usize],
            shown: self.arguments_around(db, step),
        }
    }

    /// Which of `types` a parameter is of.
    fn number_of(&self, parameter: u32) -> usize {
        self.parameter_starts.partition_point(|&start| start <= parameter) - 1
    }

    /// The argument that a step starts from, at first and after each of the next times around, while a message can show
    /// it.
    fn arguments_around(&self, db: Db<'_>, first: &ParameterStep) -> Vec<Type> {
        let way = self.way_around(first);
        let holder = self.held[first.held as usize].holder as usize;
        let count = self.parameter_starts[holder + 1] - self.parameter_starts[holder];
        let index = (first.from - self.parameter_starts[holder]) as usize;
        let mut arguments: Vec<Type> = (0..count).map(|index| Type::parameter(db, index)).collect();
        let mut shown = vec![arguments[index]];
        while shown.len() < ARGUMENTS_SHOWN {
            for step in &way {
                let (_, written) = self.held[step.held as usize].instance.as_declared(db).expect("a held instance");
                arguments = written.types(db).map(|argument| argument.substitute(db, &arguments)).collect();
                if arguments.iter().any(|argument| argument.is_too_large(db)) {
                    return shown;
                }
            }
            shown.push(arguments[index]);
        }
        shown
    }

    /// `first` and the shortest way from where it leads back to where it starts.
    fn way_around<'graph>(&'graph self, first: &'graph ParameterStep) -> Vec<&'graph ParameterStep> {
        let count = *self.parameter_starts.last().expect("the list ends with the count") as usize;
        // The step that led to each parameter met.
        let mut led_by: Vec<Option<&ParameterStep>> = vec![None; count];
        led_by[first.to as usize] = Some(first);
        let mut met = vec![first.to];
        let mut looked = 0;
        while led_by[first.from as usize].is_none() {
            let parameter = met[looked];
            looked += 1;
            for step in self.steps_from(parameter) {
                if led_by[step.to as usize].is_none() {
                    led_by[step.to as usize] = Some(step);
                    met.push(step.to);
                }
            }
        }
        let mut way = Vec::new();
        let mut at = first.from;
        loop {
            let step = led_by[at as usize].expect("each step of the way was led to");
            way.push(step);
            if std::ptr::eq(step, first) {
                way.reverse();
                return way;
            }
            at = step.from;
        }
    }
}

/// Gives `visit` the type of each of a struct's fields or of a union's variants that carries something, with which member
/// in the order written it is.
fn members_visit(db: Db<'_>, declaration: Declaration, mut visit: impl FnMut(u32, Type)) {
    match &queries::declaration_signature(db, declaration).kind {
        SignatureKind::Struct(fields) => {
            (0..).zip(fields).for_each(|(member, field)| visit(member, field.field_type));
        }
        SignatureKind::Union(variants) => {
            for (member, variant) in (0..).zip(variants) {
                if let Some(payload) = variant.payload {
                    visit(member, payload);
                }
            }
        }
        _ => {}
    }
}

/// Makes `parts` the type and all it is written over that a value of it holds by value.
fn parts_by_value(db: Db<'_>, written: Type, parts: &mut Vec<Type>) {
    parts.clear();
    parts.push(written);
    let mut looked = 0;
    while let Some(&part) = parts.get(looked) {
        looked += 1;
        let Some((declaration, arguments)) = part.as_declared(db) else {
            parts.extend(members_by_value(db, part));
            continue;
        };
        if arguments != TypeList::EMPTY {
            let held = held_parameters(db, declaration);
            let arguments = (0..).zip(arguments.types(db));
            parts.extend(arguments.filter(|(index, _)| held.contains(index)).map(|(_, part)| part));
        }
    }
}

/// Whether a member of the type holds an instance over an argument written over one of the type's own parameters, as
/// one that grows its own argument does. One of a type that holds no instance itself, `Option(*T)`, leads nowhere.
fn has_grown_argument(db: Db<'_>, declaration: Declaration) -> bool {
    let is_grown = |argument: Type| !matches!(argument.key(db), TypeKey::Parameter(_)) && argument.is_generic(db);
    let mut has_grown = false;
    members_visit(db, declaration, |_, written| {
        written.parts_visit(db, &mut |part| {
            if let TypeKey::Instance { declaration: held, arguments } = *part.key(db) {
                has_grown |= arguments.types(db).any(is_grown) && holds_instance(db, held);
            }
        });
    });
    has_grown
}

/// Whether a member of the type holds an instance over one of the type's own parameters.
fn holds_instance(db: Db<'_>, declaration: Declaration) -> bool {
    let mut is_held = false;
    members_visit(db, declaration, |_, written| {
        written.parts_visit(db, &mut |part| {
            is_held |= matches!(part.key(db), TypeKey::Instance { .. }) && part.is_generic(db);
        });
    });
    is_held
}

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
    let message = endless_message(db, declaration, growing.parameter as usize, &growing.shown);
    let error = Diagnostic::error(Code::InstancesTooDeep, message)
        .with_primary(written.name, format!("the argument grows to `{}` here", written.argument))
        .with_help(format!("hold `{name}` {behind}over the same argument at each level"));
    Some(error)
}

/// Whether a type holds itself by value over an ever larger argument. That is R-311's error and no cycle of R-198,
/// since no two of its instances are one.
pub(super) fn is_growing_by_value(db: Db<'_>, declaration: Declaration) -> bool {
    has_grown_argument(db, declaration)
        && queries::growing_types(db, Program::get(db), HeldBy::Value).growing.contains(&declaration_index(declaration))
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

// ----------------------------------------------------------------------------------------------------- deep calls

/// Two calls of one function in a row of calls, the later over an argument that grew.
struct Growth {
    before: usize,
    after: usize,
    argument: usize,
}

/// The last growth of a function that grew the same way before, which what stands after it only follows. One that grew
/// a single time may as well end.
fn growth_find(db: Db<'_>, calls: &[Instance]) -> Option<Growth> {
    let grown_from = |after: usize| {
        let is_same = |call: &Instance| call.declaration(db) == calls[after].declaration(db);
        let before = calls[..after].iter().rposition(is_same)?;
        let argument = grown_argument_find(db, calls[before], calls[after])?;
        Some(Growth { before, after, argument })
    };
    (0..calls.len()).rev().find_map(|after| {
        let growth = grown_from(after)?;
        grown_from(growth.before)?;
        Some(growth)
    })
}

/// Whether the types of a row's last call have their error already: no function of the row grows them, and a
/// declaration or the body that makes the call holds one that is written deeper than instances nest.
pub(super) fn is_row_reported(db: Db<'_>, calls: &[Instance]) -> bool {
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
    let growth = growth_find(db, calls);
    let growing = growth.as_ref().and_then(|growth| {
        let grows = |caller: &usize| grown_argument_find(db, calls[*caller], calls[*caller + 1]).is_some();
        (growth.before..growth.after).filter(is_own).find(grows)
    });
    let caller = growing.or_else(|| callers.rev().find(is_own))?;
    let called = calls[caller + 1];
    let (message, help) = match growth {
        Some(growth) => {
            (growing_message(db, calls, called, growth), "pass an argument of the same type at each call".to_owned())
        }
        None => refused_message(db, called, deep.refusal),
    };
    let error = Diagnostic::error(Code::InstancesTooDeep, message)
        .with_primary(call_span(db, calls[caller], called)?, "each call here is of one more instance")
        .with_help(help);
    Some((calls[caller].declaration(db), error))
}

/// The message of a function that a row calls over an argument that grows each time: `called` where it is one of the
/// row's, else the one that was found to grow.
fn growing_message(db: Db<'_>, calls: &[Instance], called: Instance, growth: Growth) -> String {
    let of_declaration = |declaration: Declaration| -> Vec<Instance> {
        calls.iter().copied().filter(|call| call.declaration(db) == declaration).collect()
    };
    let of_called = of_declaration(called.declaration(db));
    let argument_of = |row: &[Instance]| match row {
        [.., before, last] => grown_argument_find(db, *before, *last),
        _ => None,
    };
    let (row, argument) = match argument_of(&of_called) {
        Some(argument) => (of_called, argument),
        None => (of_declaration(calls[growth.after].declaration(db)), growth.argument),
    };
    let shown: Vec<Type> = row.iter().take(ARGUMENTS_SHOWN).map(|call| call.arguments(db)[argument]).collect();
    endless_message(db, row[0].declaration(db), argument, &shown)
}

/// The message and the help of a row in which no function grows.
fn refused_message(db: Db<'_>, called: Instance, refusal: Refusal) -> (String, String) {
    let name = declaration_name(db, called.declaration(db));
    match refusal {
        Refusal::Depth => {
            let deepest = called.arguments(db).iter().max_by_key(|given| given.nesting(db, INSTANCE_DEPTH_MAX + 1));
            let shown = deepest.map_or_else(String::new, |given| type_name_shown(db, *given, NESTED_NAMES_SHOWN));
            let message =
                format!("`{name}` is instantiated over `{shown}`, in which more than {INSTANCE_DEPTH_MAX} types nest");
            (
                message,
                "name a part of the type in a struct of its own: what stands behind a name nests no deeper".to_owned(),
            )
        }
        Refusal::Weight => {
            let message = format!("the program leads to too many instances that nest in one another, up to `{name}`");
            (message, "let fewer calls pass on a larger argument each".to_owned())
        }
    }
}

/// The first argument of `called` that is written over one of `caller`'s.
fn grown_argument_find(db: Db<'_>, caller: Instance, called: Instance) -> Option<usize> {
    let given = caller.arguments(db);
    let is_grown = |argument: &Type| given.iter().any(|&given| *argument != given && argument.names(db, given));
    called.arguments(db).iter().position(is_grown)
}

/// The first name of the call of `called` in the caller's copy, the caller's own name where it uses it otherwise.
fn call_span(db: Db<'_>, caller: Instance, called: Instance) -> Option<Span> {
    let body = queries::body_check(db, caller);
    let is_call = |expression: &Expression| match *expression {
        Expression::Call { callee, .. } => body.callees[callee as usize] == called,
        _ => false,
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

// --------------------------------------------------------------------------------------------------------- message

/// How many of an endless row of arguments a message shows.
const ARGUMENTS_SHOWN: usize = 3;

/// `declaration` over its argument `index`, which is `shown` at first and each time after.
fn endless_message(db: Db<'_>, declaration: Declaration, index: usize, shown: &[Type]) -> String {
    let signature = queries::declaration_signature(db, declaration);
    let parameter = name_text(db, signature.parameters[index].name);
    let named = |written: &Type| {
        let text = type_name_shown(db, *written, NESTED_NAMES_SHOWN);
        format!("`{}`", declared_parameters_named(db, text, declaration))
    };
    let arguments: Vec<String> = shown.iter().map(named).collect();
    let is_elided = arguments.windows(2).any(|pair| pair[0] == pair[1]);
    let grown = match is_elided || arguments.len() < 2 {
        // They differ only where a message no longer writes them out.
        true => format!("is {}, and one type deeper each time", arguments[0]),
        false => format!("is {}, and so on", arguments.join(", then ")),
    };
    format!(
        "`{}` instantiates itself without end, and instances nest at most {INSTANCE_DEPTH_MAX} deep: its argument \
         `{parameter}` {grown}",
        declaration_name(db, declaration)
    )
}
