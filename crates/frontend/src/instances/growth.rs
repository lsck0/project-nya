//! Which instances grow without end, R-311, by the types that name them and by the calls that lead to them.
//!
//! 1. `arguments_nest_past` says of one instance whether its arguments nest too deep, whichever way leads to it.
//! 2. `growing_types_build` finds the types whose members hold them over an ever larger argument. Their declarations
//!    alone tell, since nothing asks for the instances behind a pointer: one pass over the parameters of the program's
//!    types finds all of them.
//! 3. `growth_find` finds in a row of calls the function that grows, which `declarations_growing` names.

use std::collections::{BTreeMap, BTreeSet};

use super::graph::Graph;
use crate::check::{
    Db, INSTANCE_DEPTH_MAX, Members, SignatureKind, Type, TypeKey, TypeList, declaration_kind, held_parameters,
    members_of, stable_key,
};
use crate::database::{self as queries, Declaration, DeclarationKind, Instance, Program, declaration_index};

// ---------------------------------------------------------------------------------------------------------- the rule

/// How deep types nest in the arguments of a function's instance, a pointer, an array and `?` among them: as deep as a
/// type constructor's instances may, and as much again for what functions put around such a type.
pub(crate) const ARGUMENTS_NESTED_MAX: usize = 2 * INSTANCE_DEPTH_MAX;

/// Over how many lists of arguments one call leads to instances, where each list is written over the one of the caller.
/// Functions that each call the next in two ways double them: no machine checks them all, though none nests too deep.
/// Calls with arguments of their own add up and do not multiply, so nothing counts them.
pub(crate) const ARGUMENTS_GROWN_MAX: usize = 1 << 12;

/// Whether an instance may not be, whichever way leads to it. Nothing checks or runs one, and the call that leads to it
/// has the error.
pub(crate) fn arguments_nest_past(db: Db<'_>, arguments: &[Type]) -> bool {
    arguments.iter().any(|argument| argument.nests_past(db, ARGUMENTS_NESTED_MAX))
}

/// A number for an instance's list of arguments, the same for equal lists in one run and never an order.
pub(crate) fn arguments_index(db: Db<'_>, instance: Instance) -> u32 {
    TypeList::of(db, instance.arguments(db)).index()
}

/// Whether the arguments of `called` are those of `caller` or written over one of them.
pub(crate) fn is_written_over(db: Db<'_>, caller: Instance, called: Instance) -> bool {
    let given = caller.arguments(db);
    let names_given = |argument: &Type| given.iter().any(|&given| argument.names(db, given));
    !given.is_empty() && called.arguments(db).iter().any(names_given)
}

// -------------------------------------------------------------------------------------------------- growing types

/// How a type holds the instances that a search for ever larger arguments follows: by value, or also behind a pointer.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(u8)]
pub(crate) enum HeldBy {
    Value,
    ValueOrPointer,
}
const _: () = assert!(size_of::<HeldBy>() == 1);

/// A type that needs itself over an ever larger argument. Its member number `member`, in the order written, holds
/// `held`, whose argument number `argument` is `grown` there, written over the type's own parameters. It grows from the
/// parameter number `parameter`, which is each of `parameter_each_round` in turn.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct GrowingType {
    pub(crate) declaration: Declaration,
    pub(crate) member: u32,
    pub(crate) held: Declaration,
    pub(crate) argument: u32,
    pub(crate) grown: Type,
    pub(crate) parameter: u32,
    pub(crate) parameter_each_round: Vec<Type>,
}

/// The types of the program that grow their own arguments, by their `declaration_index`. Of those that grow one another
/// `reported` holds the one with the smallest stable key.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub(crate) struct GrowingTypes {
    pub(crate) reported: BTreeMap<u32, GrowingType>,
    pub(crate) growing: BTreeSet<u32>,
}

/// An instance over a parameter that a member of a type holds, `holder` in `ParameterGraph::types`.
struct HeldInstance {
    holder: u32,
    member: u32,
    instance: Type,
}
const _: () = assert!(size_of::<HeldInstance>() == 12);

/// How an argument of an instance, `held` in `ParameterGraph::held`, follows from a parameter of its holder. Both
/// parameters are numbered through all types, `ParameterGraph::parameter_starts`. The step grows where the argument is
/// written over the parameter and is not the parameter itself.
struct ParameterStep {
    held: u32,
    from: u32,
    to: u32,
    grows: bool,
}
const _: () = assert!(size_of::<ParameterStep>() == 16);

/// Which of `ParameterGraph::types` a declaration is.
struct TypeNumber {
    declaration_index: u32,
    number: u32,
}
const _: () = assert!(size_of::<TypeNumber>() == 8);

/// The parameters of generic types and how the instances that their members hold carry them on. `numbers` is sorted, and
/// `steps` by the parameter each starts from. The parameters of type `i` are the numbers
/// `parameter_starts[i]..parameter_starts[i + 1]`. The first `held_with_steps` of `held` have their steps.
#[derive(Default)]
struct ParameterGraph {
    types: Vec<Declaration>,
    numbers: Vec<TypeNumber>,
    parameter_starts: Vec<u32>,
    held: Vec<HeldInstance>,
    held_with_steps: usize,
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

/// A place in one of the lists of a `ParameterGraph`.
fn number_of(place: usize) -> u32 {
    u32::try_from(place).expect("the parameters of a program's types and their steps fit in `u32`")
}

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
        while let Some(&declaration) = graph.types.get(holder as usize) {
            members_visit(db, declaration, |member, written| {
                let mut held_add = |part: Type| {
                    if matches!(part.key(db), TypeKey::Instance { .. }) && part.is_generic(db) {
                        graph.held.push(HeldInstance { holder, member, instance: part });
                    }
                };
                match held_by {
                    HeldBy::ValueOrPointer => written.parts_visit(db, &mut held_add),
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
        let count = queries::type_parameters(db, declaration).parameters.len();
        if count == 0 {
            return None;
        }
        let number = number_of(self.types.len());
        self.types.push(declaration);
        self.parameter_starts.push(self.parameter_starts[number as usize] + number_of(count));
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
                    steps.push(ParameterStep {
                        held: number_of(held),
                        from: from_start + index,
                        to,
                        grows: !is_parameter,
                    });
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
            graph.starts.push(number_of(graph.needs.len()));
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
        let to_start = self.parameter_starts[self.type_with_parameter(step.to)];
        let argument = step.to - to_start;
        GrowingType {
            declaration: self.types[holder as usize],
            member,
            held,
            argument,
            grown: arguments.types(db).nth(argument as usize).expect("a step leads to an argument"),
            parameter: step.from - self.parameter_starts[holder as usize],
            parameter_each_round: self.arguments_around(db, step),
        }
    }

    /// Which of `types` a parameter is of.
    fn type_with_parameter(&self, parameter: u32) -> usize {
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
fn members_visit<Visit>(db: Db<'_>, declaration: Declaration, mut visit: Visit)
where
    Visit: FnMut(u32, Type),
{
    let signature = queries::declaration_signature(db, declaration);
    if let SignatureKind::Struct(fields) = &signature.kind {
        (0..).zip(fields).for_each(|(member, field)| visit(member, field.field_type));
    } else if let SignatureKind::Union(variants) = &signature.kind {
        for (member, variant) in (0..).zip(variants) {
            if let Some(payload) = variant.payload {
                visit(member, payload);
            }
        }
    }
}

/// The types of a struct's fields, of a union's payloads, of a tuple's or an array's elements.
fn members_by_value(db: Db<'_>, written: Type) -> Vec<Type> {
    if let TypeKey::Storage { element, .. } = *written.key(db) {
        return vec![element];
    }
    match members_of(db, written) {
        Members::Fields(fields) | Members::Overlaid(fields) => fields.iter().map(|field| field.field_type).collect(),
        Members::Variants(variants) => variants.iter().filter_map(|variant| variant.payload).collect(),
        Members::Values(_) | Members::Error | Members::None => Vec::new(),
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
pub(crate) fn has_grown_argument(db: Db<'_>, declaration: Declaration) -> bool {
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

/// Whether a type holds itself by value over an ever larger argument. That is R-311's error and no cycle of R-198,
/// since no two of its instances are one.
pub(crate) fn is_growing_by_value(db: Db<'_>, declaration: Declaration) -> bool {
    let is_growing = || {
        let growing_types = queries::growing_types(db, Program::get(db), HeldBy::Value);
        // The file under arguments writes the same types.
        growing_types.growing.contains(&declaration_index(declaration.written(db)))
    };
    has_grown_argument(db, declaration) && is_growing()
}

/// How many of an endless row of arguments a message shows.
pub(crate) const ARGUMENTS_SHOWN: usize = 3;

// --------------------------------------------------------------------------------------------------- growing calls

/// Two calls of one function in a row of calls, the later over an argument that grew.
pub(crate) struct Growth {
    pub(crate) before: usize,
    pub(crate) after: usize,
}

/// The last growth of a function that grew the same way before, which what stands after it only follows. One that grew
/// a single time may as well end.
pub(crate) fn growth_find(db: Db<'_>, calls: &[Instance]) -> Option<Growth> {
    let grown_from = |after: usize| {
        let is_same = |call: &Instance| call.declaration(db) == calls[after].declaration(db);
        let before = calls[..after].iter().rposition(is_same)?;
        grown_argument_find(db, calls[before], calls[after])?;
        Some(Growth { before, after })
    };
    (0..calls.len()).rev().find_map(|after| {
        let growth = grown_from(after)?;
        grown_from(growth.before)?;
        Some(growth)
    })
}

/// The `declaration_index` of the functions between two calls of one that grew.
pub(crate) fn declarations_growing(db: Db<'_>, calls: &[Instance]) -> Vec<u32> {
    let growing = growth_find(db, calls).map_or(&[][..], |growth| &calls[growth.before..=growth.after]);
    growing.iter().map(|call| declaration_index(call.declaration(db))).collect()
}

/// The first argument of `called` that is written over one of `caller`'s.
pub(crate) fn grown_argument_find(db: Db<'_>, caller: Instance, called: Instance) -> Option<usize> {
    let given = caller.arguments(db);
    let is_grown = |argument: &Type| given.iter().any(|&given| *argument != given && argument.names(db, given));
    called.arguments(db).iter().position(is_grown)
}
