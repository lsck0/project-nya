//! The instances a program reaches, R-051: those that bodies name, from the declarations of the files read whole on.
//!
//! 1. `program_instances_build` starts at every declaration with a body, `constants_instances_build` at constants alone.
//! 2. `InstancesWalk::run` walks from each start, depth first, and takes each instance that a body names once.
//! 3. `callee_visit` refuses an instance whose arguments nest too deep, and `grown_walk` one that leads to too many
//!    lists of arguments, R-311: `DeepCalls` holds the calls that led to it.
//! 4. Where one was refused, `instances_build` walks again in an order that follows from the program alone and past the
//!    calls that grow, so each cause is one row and no other instance is missing.

mod graph;
mod growth;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::check::{CheckedBody, Db, declaration_kind, file_broken, is_row_reported, program_files, stable_key};
use crate::database::{
    self as queries, Declaration, DeclarationKind, Instance, SourceFile, declaration_index, instance_index,
};

pub(crate) use graph::Graph;
pub(crate) use growth::{
    ARGUMENTS_GROWN_MAX, ARGUMENTS_NESTED_MAX, ARGUMENTS_SHOWN, GrowingType, GrowingTypes, HeldBy, arguments_index,
    arguments_nest_past, declarations_growing, growing_types_build, grown_argument_find, growth_find,
    has_grown_argument, is_growing_by_value, is_written_over,
};

/// The instances met, numbered from 0 in the order they were met: `page_starts` has for each page of
/// `NUMBERS_PER_PAGE` instance indices where its numbers start in `numbers`, and both `NUMBER_NONE` for what has none.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub(crate) struct InstanceNumbers {
    pub(crate) count: u32,
    page_starts: Vec<u32>,
    numbers: Vec<u32>,
}

const NUMBER_NONE: u32 = u32::MAX;
const NUMBERS_PER_PAGE: usize = 128;

/// A place in a list of the program's instances or functions.
fn number_of(place: usize) -> u32 {
    u32::try_from(place).expect("the instances of a program fit in `u32`")
}

impl InstanceNumbers {
    /// Room for `count` instances that stand side by side.
    pub(crate) fn with_room(count: usize) -> Self {
        let pages = count.div_ceil(NUMBERS_PER_PAGE);
        Self { count: 0, page_starts: Vec::with_capacity(pages), numbers: Vec::with_capacity(pages * NUMBERS_PER_PAGE) }
    }

    pub(crate) fn number_find(&self, instance: Instance) -> Option<u32> {
        let index = instance_index(instance) as usize;
        let &page_start = self.page_starts.get(index / NUMBERS_PER_PAGE)?;
        if page_start == NUMBER_NONE {
            return None;
        }
        let number = self.numbers[page_start as usize + index % NUMBERS_PER_PAGE];
        (number != NUMBER_NONE).then_some(number)
    }

    /// Numbers an instance that has no number.
    pub(crate) fn number_add(&mut self, instance: Instance) -> u32 {
        let index = instance_index(instance) as usize;
        let page = index / NUMBERS_PER_PAGE;
        if self.page_starts.len() <= page {
            self.page_starts.resize(page + 1, NUMBER_NONE);
        }
        if self.page_starts[page] == NUMBER_NONE {
            self.page_starts[page] = number_of(self.numbers.len());
            self.numbers.resize(self.numbers.len() + NUMBERS_PER_PAGE, NUMBER_NONE);
        }
        let number = self.count;
        self.numbers[self.page_starts[page] as usize + index % NUMBERS_PER_PAGE] = number;
        self.count += 1;
        number
    }
}

/// The instances a program reaches past the declarations of the files it reads whole, in the order met, each with the
/// file of the function that reaches it first, and `numbers` to look one up. Where instances have no end, R-311, `deep`
/// has a row of calls for each cause, and the instances are those before the first that a cause grows.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct ProgramInstances {
    pub reached: Vec<(SourceFile, Instance)>,
    pub(crate) numbers: InstanceNumbers,
    pub deep: Vec<DeepCalls>,
}

/// A row of calls, from an instance without arguments to one that may not be.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DeepCalls {
    pub(crate) calls: Vec<Instance>,
    pub(crate) refusal: Refusal,
}

/// Why an instance may not be: it nests deeper than `ARGUMENTS_NESTED_MAX`, or it leads to instances over more lists of
/// arguments than `ARGUMENTS_GROWN_MAX`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Refusal {
    Depth,
    Count,
}

/// `program_instances`' body. `body_of` gives the body of an instance without the arms that never run, R-197, `None` for
/// one the walk goes past.
pub(crate) fn program_instances_build<BodyOf>(db: Db<'_>, body_of: BodyOf) -> ProgramInstances
where
    BodyOf: Fn(Instance) -> Option<Arc<CheckedBody>>,
{
    let is_read_whole = |file: &SourceFile| !queries::is_outlined(db, *file) && !file_broken(db, *file);
    // By its syntax: a signature may hold a form of a later phase, which `body_of` alone goes past.
    let has_body = |declaration: &Declaration| {
        let kind = declaration_kind(db, *declaration);
        matches!(kind, Some(DeclarationKind::Function | DeclarationKind::Constant | DeclarationKind::Alias))
    };
    let files = || program_files(db).iter().copied().filter(is_read_whole);
    instances_build(db, || files().flat_map(|file| queries::declarations(db, file)).filter(has_body), body_of)
}

/// What `program_instances_build` finds from constants alone. A body that names a constant in error holds no callee
/// for it, so the entries whose SPIR-V such a constant of an outlined file takes are found from the constant.
pub(crate) fn constants_instances_build<BodyOf>(
    db: Db<'_>,
    constants: &[Declaration],
    body_of: BodyOf,
) -> ProgramInstances
where
    BodyOf: Fn(Instance) -> Option<Arc<CheckedBody>>,
{
    instances_build(db, || constants.iter().copied(), body_of)
}

// ------------------------------------------------------------------------------------------------------------ the walk

/// The instances that the bodies of the declarations lead to. Whether they have an end follows from the instances alone,
/// so any order finds it. What is reported does not, so where they have none the walk begins again in the order of the
/// declarations' stable keys, and once more past the calls it found to grow, until it finds no further ones.
fn instances_build<Starts, StartsOf, BodyOf>(db: Db<'_>, starts: StartsOf, body_of: BodyOf) -> ProgramInstances
where
    Starts: Iterator<Item = Declaration>,
    StartsOf: Fn() -> Starts,
    BodyOf: Fn(Instance) -> Option<Arc<CheckedBody>>,
{
    let mut walk = InstancesWalk::new(db, &body_of);
    walk.run(starts());
    if walk.endless.is_empty() && walk.deep.is_empty() {
        return ProgramInstances { reached: walk.reached, numbers: walk.known, deep: Vec::new() };
    }
    let mut ordered: Vec<Declaration> = starts().collect();
    ordered.sort_by_cached_key(|&declaration| stable_key(db, declaration));
    let mut endless = BTreeSet::new();
    let mut deep = Vec::new();
    loop {
        let known_endless = endless.len();
        let mut walk = InstancesWalk { endless, ..InstancesWalk::new(db, &body_of) };
        walk.run(ordered.iter().copied());
        deep.append(&mut walk.deep);
        endless = walk.endless;
        if endless.len() == known_endless {
            return ProgramInstances { reached: walk.reached, numbers: walk.known, deep };
        }
    }
}

/// An instance whose callees a walk over the program's instances looks at. `caller` is the walked instance that calls
/// it, `CALLER_NONE` for a declaration the walk starts from.
struct WalkedInstance {
    instance: Instance,
    start_file: SourceFile,
    caller: u32,
}

const _: () = assert!(size_of::<WalkedInstance>() == 16);

const CALLER_NONE: u32 = u32::MAX;

/// A walk over the instances that bodies name. `walked` is what the declaration it is at leads to, itself first, and
/// `open` the places there of those whose callees are looked at next, the last first: depth first, so that an argument
/// that grows passes the bound after as many steps as it nests, whatever other ways it grows in. `written` are the
/// places of those whose arguments a body writes anew, each looked at with all it grows before the next. `endless` has
/// the `declaration_index` of the functions found to grow one another without end, whose grown calls of one another the
/// walk goes past.
struct InstancesWalk<'walk, BodyOf> {
    db: Db<'walk>,
    body_of: &'walk BodyOf,
    known: InstanceNumbers,
    reached: Vec<(SourceFile, Instance)>,
    walked: Vec<WalkedInstance>,
    open: Vec<u32>,
    written: Vec<u32>,
    endless: BTreeSet<u32>,
    endless_met: BTreeSet<u32>,
    deep: Vec<DeepCalls>,
}

impl<'walk, BodyOf> InstancesWalk<'walk, BodyOf>
where
    BodyOf: Fn(Instance) -> Option<Arc<CheckedBody>>,
{
    fn new(db: Db<'walk>, body_of: &'walk BodyOf) -> Self {
        Self {
            db,
            body_of,
            known: InstanceNumbers::default(),
            reached: Vec::new(),
            walked: Vec::new(),
            open: Vec::new(),
            written: Vec::new(),
            endless: BTreeSet::new(),
            endless_met: BTreeSet::new(),
            deep: Vec::new(),
        }
    }

    /// Finds the instances with arguments and the functions of outlined files that the declarations lead to, and the
    /// rows of calls to instances that may not be.
    fn run<Starts>(&mut self, starts: Starts)
    where
        Starts: Iterator<Item = Declaration>,
    {
        for start in starts {
            self.walked.clear();
            let instance = Instance::of(self.db, start);
            self.walked.push(WalkedInstance { instance, start_file: start.file(self.db), caller: CALLER_NONE });
            self.written.push(0);
            while let Some(written) = self.written.pop() {
                self.grown_walk(written);
            }
        }
        harness::counter!("check.instances_met", u64::from(self.known.count));
    }

    /// Walks an instance whose arguments a body writes and all whose arguments are written over them. Where they are
    /// many, their lists of arguments are counted each time they are twice as many.
    fn grown_walk(&mut self, written: u32) {
        let mut met = 0;
        let mut counted_at = ARGUMENTS_GROWN_MAX;
        self.open.push(written);
        while let Some(caller) = self.open.pop() {
            let Some(body) = (self.body_of)(self.walked[caller as usize].instance) else { continue };
            for &callee in body.callees.iter().chain(&body.shader_entries) {
                self.callee_visit(caller, callee);
            }
            met += 1;
            if met > counted_at {
                counted_at *= 2;
                if self.grows_past_max(written) {
                    return self.count_refuse(written);
                }
            }
        }
        // Those that another one led to first count here too.
        if self.known.count as usize > ARGUMENTS_GROWN_MAX && self.grows_past_max(written) {
            self.count_refuse(written);
        }
    }

    /// Takes `callee`, which `caller` leads to, into the program's instances: one with arguments, or a function of an
    /// outlined file, a `@shader` entry among them, which nothing else asks for. At a function without arguments of any
    /// other file the walk starts anyway.
    fn callee_visit(&mut self, caller: u32, callee: Instance) {
        let arguments = callee.arguments(self.db);
        let own_file = callee.declaration(self.db).file(self.db);
        if arguments.is_empty() && !queries::is_outlined(self.db, own_file) || self.known.number_find(callee).is_some()
        {
            return;
        }
        let WalkedInstance { instance, start_file, .. } = self.walked[caller as usize];
        let is_grown = is_written_over(self.db, instance, callee);
        let nests_past = arguments_nest_past(self.db, arguments);
        // Each of them is still looked at once, for the errors of its own.
        let is_met =
            self.is_endless(callee) && !self.endless_met.insert(declaration_index(callee.declaration(self.db)));
        let is_known_to_grow = is_grown && self.is_endless(callee) && self.is_endless(instance);
        if is_known_to_grow && (is_met || nests_past) {
            return;
        }
        if nests_past {
            return self.depth_refuse(caller, callee);
        }
        self.known.number_add(callee);
        self.reached.push((if arguments.is_empty() { own_file } else { start_file }, callee));
        let index = number_of(self.walked.len());
        self.walked.push(WalkedInstance { instance: callee, start_file, caller });
        if is_grown { self.open.push(index) } else { self.written.push(index) }
    }

    fn is_endless(&self, instance: Instance) -> bool {
        self.endless.contains(&declaration_index(instance.declaration(self.db)))
    }

    /// Whether the instances that a walked one leads to by arguments written over its own have more lists of arguments
    /// than `ARGUMENTS_GROWN_MAX`. Their own number does not count: a row of calls may pass one list on.
    fn grows_past_max(&self, written: u32) -> bool {
        let mut met = InstanceNumbers::default();
        let mut lists = BTreeSet::new();
        let mut open = vec![self.walked[written as usize].instance];
        while let Some(caller) = open.pop() {
            let Some(body) = (self.body_of)(caller) else { continue };
            for &callee in &body.callees {
                if self.known.number_find(callee).is_none()
                    || met.number_find(callee).is_some()
                    || !is_written_over(self.db, caller, callee)
                {
                    continue;
                }
                met.number_add(callee);
                lists.insert(arguments_index(self.db, callee));
                if lists.len() > ARGUMENTS_GROWN_MAX {
                    return true;
                }
                open.push(callee);
            }
        }
        false
    }

    fn depth_refuse(&mut self, caller: u32, callee: Instance) {
        let calls = self.calls_to(caller, callee);
        if is_row_reported(self.db, &calls) {
            return;
        }
        let growing = declarations_growing(self.db, &calls);
        // A row that ends too deep is found again at each way through it.
        let is_found = |deep: &DeepCalls| {
            deep.calls.last().is_some_and(|last| last.declaration(self.db) == callee.declaration(self.db))
        };
        if growing.is_empty() && self.deep.iter().any(is_found) {
            return;
        }
        let grown = |call: &&Instance| growing.contains(&declaration_index(call.declaration(self.db)));
        let around = calls.iter().find(grown).map(|&first| self.functions_calling_back(first));
        self.endless.extend(around.into_iter().flatten().chain(growing));
        self.deep.push(DeepCalls { calls, refusal: Refusal::Depth });
    }

    /// The functions that an instance's own leads to and that lead back to it, by `declaration_index`: whichever of them
    /// grows an argument, they have no end for one reason. Each is looked at in the first instance met.
    fn functions_calling_back(&self, first: Instance) -> Vec<u32> {
        let index_of = |instance: Instance| declaration_index(instance.declaration(self.db));
        let mut functions = vec![first];
        let mut numbers = BTreeMap::from([(index_of(first), 0)]);
        let mut calls = Graph { needs: Vec::new(), starts: vec![0] };
        let mut next = 0;
        while let Some(&caller) = functions.get(next) {
            next += 1;
            let body = (self.body_of)(caller);
            for &callee in body.iter().flat_map(|body| &body.callees) {
                if arguments_nest_past(self.db, callee.arguments(self.db)) {
                    continue;
                }
                let number = *numbers.entry(index_of(callee)).or_insert_with(|| {
                    functions.push(callee);
                    number_of(functions.len() - 1)
                });
                calls.needs.push(number);
            }
            calls.starts.push(number_of(calls.needs.len()));
        }
        let all: Vec<u32> = (0..number_of(functions.len())).collect();
        let around = calls.knots(&all).into_iter().find(|knot| knot.contains(&0)).unwrap_or_default();
        around.into_iter().map(|number| index_of(functions[number as usize])).collect()
    }

    /// Refuses a walked instance that leads to too many others, and leaves those that were still to be looked at.
    fn count_refuse(&mut self, written: u32) {
        let last = self.open.last().map_or(written, |&last| last);
        self.open.clear();
        let WalkedInstance { instance, caller, .. } = self.walked[written as usize];
        let row = self.calls_to(self.walked[last as usize].caller, self.walked[last as usize].instance);
        let grown = row.iter().skip_while(|&&call| call != instance);
        self.endless.extend(grown.map(|call| declaration_index(call.declaration(self.db))));
        self.deep.push(DeepCalls { calls: self.calls_to(caller, instance), refusal: Refusal::Count });
    }

    /// The calls from the last instance without arguments that leads to a walked one, that one and then `callee`.
    fn calls_to(&self, caller: u32, callee: Instance) -> Vec<Instance> {
        let mut calls = vec![callee];
        let mut caller = Some(caller);
        while let Some(walked) = caller.and_then(|caller| self.walked.get(caller as usize)) {
            calls.push(walked.instance);
            // `CALLER_NONE` is no walked instance.
            caller = (!walked.instance.arguments(self.db).is_empty()).then_some(walked.caller);
        }
        calls.reverse();
        assert!(calls[0].arguments(self.db).is_empty(), "a row of calls starts at an instance without arguments");
        calls
    }
}
