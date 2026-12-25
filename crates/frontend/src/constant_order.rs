//! The evaluation of the constants that stand in a file or that the whole program reaches, R-070. In: the files. Out:
//! `ConstantFailures`, the constants without a value; a value itself stays in its query, `constant_value`.
//!
//! 1. `file_bodies` lists the bodies of each file, for one file alone `file_constants` the constants among them. The
//!    constants of lists, R-280, are declared nowhere, so a constant is found through the body that names it.
//! 2. `constants_group` finds the constants those bodies reach. It puts constants that reach each other into one group,
//!    and each group after those it reaches.
//! 3. `group_evaluate` evaluates a group's constants. One that is in no circle asks its query. The names of a circle
//!    give no order, so its constants are run by `evaluate_suspending`: an evaluation that reads a constant without a
//!    value is suspended until that constant has one.
//! 4. `cycle_fail` fails the constants that need themselves, R-198.
//!
//! A count in a signature needs one constant before the order is known, since the search reads every signature:
//! `constant_evaluate` gives it, by step 3's `evaluate_suspending` alone.
//!
//! No evaluation runs inside that of a constant that reads it, so a chain of values of any length uses no thread stack.
//! A count in the type of a function's local nests one: the function's body needs the count before any of it runs.
//! Where `COUNTS_NESTED_MAX` nest, `evaluate_suspending` takes the counts a body reads before it asks for the body.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::sync::Arc;

use crate::check::{
    CheckedBody, CountsGraph, CountsRead, Db, ProgramInstances, declares_body, file_broken, is_constant, program_files,
};
use crate::database::{
    self as queries, Declaration, Instance, SourceFile, declaration_index, declaration_name, instance_index,
};
use crate::interpret::{Cause, Code, ConstantRun, Evaluation, Failure, Functions, Limits, Need, Progress};

/// The constants without a value among those evaluated.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct ConstantFailures {
    pub failed: Vec<FailedConstant>,
    /// The reads around each cycle of constants that need themselves, from the constant with the smallest stable key.
    pub cycles: Vec<Vec<Need>>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FailedConstant {
    pub constant: Instance,
    pub evaluation: Arc<Evaluation>,
}

const _: () = assert!(size_of::<FailedConstant>() == 16);

impl ConstantFailures {
    pub fn evaluation_of(&self, constant: Instance) -> Option<&Arc<Evaluation>> {
        let failed = self.failed.iter().find(|failed| failed.constant == constant)?;
        Some(&failed.evaluation)
    }
}

/// Evaluates every constant that the program's bodies reach.
pub(crate) fn program_constants_evaluate(db: Db<'_>) -> ConstantFailures {
    let bodies: Vec<Instance> = program_files(db).iter().flat_map(|&file| file_bodies(db, file)).collect();
    constants_evaluate(db, &bodies)
}

/// Evaluates the constants that stand in one file, and those they reach.
pub(crate) fn file_constants_evaluate(db: Db<'_>, file: SourceFile) -> ConstantFailures {
    let constants = file_constants(db, file);
    constants_evaluate(db, &constants)
}

/// The constants that stand in a file outside its generic functions. One without a name of the file, of a list or
/// within a function, is a callee of the body it stands in. What the bodies reach in other files is not looked at, so
/// a check of many files does not read what they share again for each of them.
fn file_constants(db: Db<'_>, file: SourceFile) -> Vec<Instance> {
    let mut constants = Vec::new();
    for body in file_bodies(db, file) {
        if is_constant(db, body.declaration(db)) {
            constants.push(body);
        }
        for &callee in &queries::body_check(db, body).callees {
            let declaration = callee.declaration(db);
            if declaration.file(db) == file && is_constant(db, declaration) {
                constants.push(callee);
            }
        }
    }
    constants
}

/// Evaluates every constant that `bodies` reach, each after those it reads. Of a program whose instances have no end,
/// R-311, the constants that reach none with arguments.
fn constants_evaluate(db: Db<'_>, bodies: &[Instance]) -> ConstantFailures {
    let mut search = constants_group(db, bodies, Instances::Followed);
    if search.is_program_endless {
        search = constants_group(db, bodies, Instances::PassedBy);
    }
    let functions = SuspendingFunctions { db, counts_first: false, instances: search.instances };
    let mut evaluator = ConstantEvaluator::new(&functions, search.numbers);
    let mut start = 0;
    for group in &search.groups {
        let end = group.constants_end as usize;
        evaluator.group_evaluate(&search.constants[start..end], group.is_circular);
        start = end;
    }
    evaluator.failures
}

/// How many evaluations of `constant_evaluate` stand in each other before one takes the counts of each body first. One
/// takes up to 45 KiB of stack in a debug build, where a thread may have 2 MiB.
const COUNTS_NESTED_MAX: usize = 8;

/// What this thread evaluates in `constant_evaluate`: the constants in evaluation, each within the one before it, those
/// that ended since the first of them began, whose queries have their values, and what the declarations met since then
/// lead to. It chooses the order in which counts are asked for and never what one gives.
#[derive(Default)]
struct CountsAsked {
    nested: Vec<Declaration>,
    ended: BTreeSet<u32>,
    graph: CountsGraph,
}

impl CountsAsked {
    /// The counts of an instance without a value. The search asks queries, so none of this is borrowed meanwhile.
    fn counts_read(db: Db<'_>, instance: Instance) -> CountsRead {
        let (mut graph, ended) =
            COUNTS_ASKED.with_borrow_mut(|asked| (std::mem::take(&mut asked.graph), std::mem::take(&mut asked.ended)));
        let read = graph.counts_read(db, instance, &ended);
        COUNTS_ASKED.with_borrow_mut(|asked| {
            asked.graph = graph;
            asked.ended = ended;
        });
        read
    }

    /// Notes what the counts of an evaluation gave, where each has its value.
    fn counts_end(read: &CountsRead) {
        COUNTS_ASKED.with_borrow_mut(|asked| {
            if read.counts.iter().all(|&count| asked.ended.contains(&declaration_index(count))) {
                asked.graph.parts_end(read);
            }
        });
    }
}

thread_local! {
    static COUNTS_ASKED: RefCell<CountsAsked> = RefCell::default();
}

/// A constant's place in `CountsAsked::nested`, which it leaves when dropped, also where a phase's end unwinds.
struct CountInEvaluation;

impl CountInEvaluation {
    fn enter(constant: Declaration) -> Self {
        COUNTS_ASKED.with_borrow_mut(|asked| asked.nested.push(constant));
        Self
    }
}

impl Drop for CountInEvaluation {
    fn drop(&mut self) {
        COUNTS_ASKED.with_borrow_mut(|asked| {
            asked.nested.pop();
            if asked.nested.is_empty() {
                asked.ended.clear();
                asked.graph = CountsGraph::default();
            }
        });
    }
}

/// Evaluates one constant and those its evaluation turns out to read. It asks for no body the evaluation does not run,
/// which may hold the very count that asks.
pub(crate) fn constant_evaluate(db: Db<'_>, constant: Instance) -> Arc<Evaluation> {
    let _place = CountInEvaluation::enter(constant.declaration(db));
    let counts_first = COUNTS_ASKED.with_borrow(|asked| asked.nested.len() >= COUNTS_NESTED_MAX);
    let functions = SuspendingFunctions { db, counts_first, instances: Instances::Followed };
    let mut evaluator = ConstantEvaluator::new(&functions, InstanceNumbers::default());
    evaluator.evaluate_suspending(constant);
    match evaluator.failures.evaluation_of(constant) {
        Some(failed) => Arc::clone(failed),
        None => queries::constant_value(db, constant),
    }
}

/// Constants by level: each reads only those of levels before its own, so those of one level may be evaluated on several
/// threads at once. `constants` holds one level's after another's, and `level_ends` where each level ends in it.
pub(crate) struct ConstantLevels {
    pub(crate) constants: Vec<Instance>,
    pub(crate) level_ends: Vec<u32>,
}

/// The constants that `constants` reach, themselves among them. One that is in a circle or reads one that is has no
/// level, since only the evaluation finds its order, and none has one where the program's instances have no end, R-311.
pub(crate) fn constants_by_level(db: Db<'_>, constants: &[Instance]) -> ConstantLevels {
    let search = constants_group(db, constants, Instances::Followed);
    if search.is_program_endless {
        return ConstantLevels { constants: Vec::new(), level_ends: Vec::new() };
    }
    let mut leveled: Vec<LeveledConstant> = Vec::with_capacity(search.constants.len());
    let mut start = 0;
    for group in &search.groups {
        let end = group.constants_end as usize;
        if !group.reached.has_circle {
            let level = group.reached.levels;
            leveled.extend(search.constants[start..end].iter().map(|&constant| LeveledConstant { level, constant }));
        }
        start = end;
    }
    leveled.sort_by_key(|leveled| leveled.level);
    let mut level_ends = Vec::new();
    for (end, leveled) in (1u32..).zip(&leveled) {
        level_ends.resize(leveled.level as usize, end);
        level_ends[leveled.level as usize - 1] = end;
    }
    ConstantLevels { constants: leveled.into_iter().map(|leveled| leveled.constant).collect(), level_ends }
}

/// A constant with its level, 1 for one that reads no other.
struct LeveledConstant {
    level: u32,
    constant: Instance,
}

const _: () = assert!(size_of::<LeveledConstant>() == 8);

/// Every declaration of a file that has one body, a function's or a constant's.
fn file_bodies(db: Db<'_>, file: SourceFile) -> Vec<Instance> {
    // What the program reaches of an outlined file, the bodies of the others lead to.
    if queries::is_outlined(db, file) || file_broken(db, file) {
        return Vec::new();
    }
    let declared = queries::declarations(db, file).into_iter().filter(|&declaration| declares_body(db, declaration));
    declared.map(|declaration| Instance::of(db, declaration)).collect()
}

// ----------------------------------------------------------------------------------------------------------- the order

/// The instances met, numbered from 0 in the order they were met.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub(crate) struct InstanceNumbers {
    pub(crate) count: u32,
    /// For each page of `NUMBERS_PER_PAGE` instance indices, where its numbers start in `numbers`, or `NUMBER_NONE`.
    page_starts: Vec<u32>,
    /// The number of each index of the pages in use, or `NUMBER_NONE`.
    numbers: Vec<u32>,
}

const NUMBER_NONE: u32 = u32::MAX;
const NUMBERS_PER_PAGE: usize = 128;

impl InstanceNumbers {
    /// Room for `count` instances that stand side by side.
    fn with_room(count: usize) -> Self {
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
            self.page_starts[page] = u32::try_from(self.numbers.len()).expect("an instance has a number of 32 bits");
            self.numbers.resize(self.numbers.len() + NUMBERS_PER_PAGE, NUMBER_NONE);
        }
        let number = self.count;
        self.numbers[self.page_starts[page] as usize + index % NUMBERS_PER_PAGE] = number;
        self.count += 1;
        number
    }
}

/// Constants whose bodies reach each other, themselves or through functions, or one constant alone: those of
/// `GroupSearch::constants` from the end of the group before it on.
struct ConstantGroup {
    constants_end: u32,
    /// Whether the body of a constant of it reaches that constant again.
    is_circular: bool,
    reached: ConstantsReached,
}

const _: () = assert!(size_of::<ConstantGroup>() == 16);

/// Of the constants that the bodies of a group reach, its own among them: the most that read each other one after
/// another, and whether one is in a circle.
#[derive(Clone, Copy, Default)]
struct ConstantsReached {
    levels: u32,
    has_circle: bool,
}

impl ConstantsReached {
    fn add(&mut self, other: Self) {
        self.levels = self.levels.max(other.levels);
        self.has_circle |= other.has_circle;
    }
}

/// The bodies a search has room for before a list of it grows: more than most programs reach.
const SEARCH_ITEMS: usize = 1024;
/// A search from fewer bodies than this, those of one file, reaches so little that it takes its room as it needs it.
const SEARCH_BODIES_FEW: usize = 32;

/// What the search and the evaluation do with the instances that have arguments. Those of a program without end are
/// passed by, and no constant that reaches one is evaluated.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
enum Instances {
    Followed,
    PassedBy,
}
const _: () = assert!(size_of::<Instances>() == 1);

/// The groups of the constants that bodies reach, each group after those it reaches, unless the program's instances have no end.
fn constants_group<'search>(db: Db<'search>, bodies: &[Instance], instances: Instances) -> GroupSearch<'search> {
    let room = if bodies.len() < SEARCH_BODIES_FEW { 0 } else { bodies.len().max(SEARCH_ITEMS) };
    let mut search = GroupSearch {
        db,
        instances,
        is_program_endless: false,
        numbers: InstanceNumbers::with_room(room),
        visited: Vec::with_capacity(room),
        ungrouped: Vec::with_capacity(room),
        bodies_in_visit: Vec::with_capacity(room),
        visited_with_arguments: 0,
        program_instances: None,
        groups: Vec::with_capacity(room),
        constants: Vec::with_capacity(room),
    };
    for &body in bodies {
        search.reachable_visit(body);
        if search.is_program_endless {
            break;
        }
    }
    harness::counter!("check.bodies_searched", search.visited.len() as u64);
    search
}

/// Tarjan's search for the strongly connected parts of the graph of bodies and what they name, its recursion a stack. It
/// ends early where the program's instances have no end. Once it visited `INSTANCES_ALONE_MAX` of them it asks for all,
/// `program_instances`.
struct GroupSearch<'search> {
    db: Db<'search>,
    instances: Instances,
    is_program_endless: bool,
    /// The number of each body visited, its place in `visited`.
    numbers: InstanceNumbers,
    visited: Vec<Visited>,
    /// The bodies visited whose group is not known yet, in the order they were met.
    ungrouped: Vec<u32>,
    bodies_in_visit: Vec<BodyInVisit>,
    visited_with_arguments: usize,
    program_instances: Option<Arc<ProgramInstances>>,
    groups: Vec<ConstantGroup>,
    /// The constants of the groups, one group's after another's.
    constants: Vec<Instance>,
}

/// A body visited. `lowest_number` is the smallest number of an ungrouped body it is known to reach. `reached` counts
/// the callees visited so far, and once the body is grouped its whole group.
struct Visited {
    instance: Instance,
    lowest_number: u32,
    is_grouped: bool,
    names_itself: bool,
    reached: ConstantsReached,
}

const _: () = assert!(size_of::<Visited>() == 20);

/// A body whose callees are being visited.
struct BodyInVisit {
    body: Arc<CheckedBody>,
    next_callee: u32,
    number: u32,
}

const _: () = assert!(size_of::<BodyInVisit>() == 16);

/// How many instances with arguments a search visits before it asks for those of the program, which a file's constants
/// then depend on.
const INSTANCES_ALONE_MAX: usize = 256;

impl GroupSearch<'_> {
    /// Visits a body and all it reaches that was not visited yet.
    fn reachable_visit(&mut self, root: Instance) {
        if self.numbers.number_find(root).is_some() {
            return;
        }
        self.body_visit_begin(root);
        while !self.is_program_endless
            && let Some(body_in_visit) = self.bodies_in_visit.last_mut()
        {
            let number = body_in_visit.number;
            let callee = body_in_visit.body.callees.get(body_in_visit.next_callee as usize).copied();
            body_in_visit.next_callee += 1;
            match callee {
                Some(callee) => self.callee_visit(number, callee),
                None => self.body_visit_end(number),
            }
        }
    }

    fn body_visit_begin(&mut self, instance: Instance) {
        #[cfg(test)]
        BODIES_VISITED.with(|visited| visited.set(visited.get() + 1));
        let number = self.numbers.number_add(instance);
        self.visited.push(Visited {
            instance,
            lowest_number: number,
            is_grouped: false,
            names_itself: false,
            reached: ConstantsReached::default(),
        });
        self.ungrouped.push(number);
        self.visited_with_arguments += usize::from(!instance.arguments(self.db).is_empty());
        if self.visited_with_arguments > INSTANCES_ALONE_MAX && self.program_instances.is_none() {
            let instances = queries::program_instances(self.db);
            self.is_program_endless = instances.deep.is_some();
            self.program_instances = Some(instances);
        }
        let body = queries::body_check(self.db, instance);
        self.bodies_in_visit.push(BodyInVisit { body, next_callee: 0, number });
    }

    fn callee_visit(&mut self, caller: u32, callee: Instance) {
        let Some(number) = self.numbers.number_find(callee) else {
            if self.is_followed(callee) {
                self.body_visit_begin(callee);
            }
            return;
        };
        let found = &self.visited[number as usize];
        if number == caller {
            self.visited[number as usize].names_itself = true;
        } else if found.is_grouped {
            let reached = found.reached;
            self.visited[caller as usize].reached.add(reached);
        } else {
            self.lowest_number_lower(caller, number);
        }
    }

    /// Whether the search visits a body that a visited one names. One instance may lead to the next without end, R-311's
    /// error, or in arms that never run. The program's instances end, and each constant that a body which runs reads is
    /// reached through them.
    fn is_followed(&self, callee: Instance) -> bool {
        if callee.arguments(self.db).is_empty() {
            return true;
        }
        let is_of_program = |program: &Arc<ProgramInstances>| program.numbers.number_find(callee).is_some();
        self.instances == Instances::Followed && self.program_instances.as_ref().is_none_or(is_of_program)
    }

    fn body_visit_end(&mut self, number: u32) {
        self.bodies_in_visit.pop();
        let lowest_number = self.visited[number as usize].lowest_number;
        let caller = self.bodies_in_visit.last().map(|caller| caller.number);
        if lowest_number == number {
            let reached = self.group_complete(number);
            if let Some(caller) = caller {
                self.visited[caller as usize].reached.add(reached);
            }
        } else if let Some(caller) = caller {
            self.lowest_number_lower(caller, lowest_number);
        }
    }

    fn lowest_number_lower(&mut self, body: u32, number: u32) {
        let visited = &mut self.visited[body as usize];
        visited.lowest_number = visited.lowest_number.min(number);
    }

    /// Groups the first body of a group with every body met after it that has none, and gives what they reach.
    fn group_complete(&mut self, first: u32) -> ConstantsReached {
        let start = self.ungrouped.partition_point(|&number| number < first);
        let is_circular = self.ungrouped.len() - start > 1 || self.visited[first as usize].names_itself;
        let constants_start = self.constants.len();
        let mut reached = ConstantsReached::default();
        for &number in &self.ungrouped[start..] {
            let member = &self.visited[number as usize];
            reached.add(member.reached);
            if is_constant(self.db, member.instance.declaration(self.db)) {
                self.constants.push(member.instance);
            }
        }
        if self.constants.len() > constants_start {
            let constants_end = u32::try_from(self.constants.len()).expect("a constant has a number of 32 bits");
            reached.levels += 1;
            reached.has_circle |= is_circular;
            self.groups.push(ConstantGroup { constants_end, is_circular, reached });
        }
        for number in self.ungrouped.drain(start..) {
            let member = &mut self.visited[number as usize];
            member.is_grouped = true;
            member.reached = reached;
        }
        reached
    }
}

// ------------------------------------------------------------------------------------------------------ the evaluation

/// The program's functions, and none of its constants, so that an evaluation is suspended where it reads one. With
/// `counts_first` it is suspended where it calls a function too, whose body is asked for after its counts.
struct SuspendingFunctions<'database> {
    db: Db<'database>,
    counts_first: bool,
    instances: Instances,
}

impl Functions for SuspendingFunctions<'_> {
    fn code(&self, instance: Instance) -> Code {
        if self.counts_first || is_constant(self.db, instance.declaration(self.db)) {
            return Code::Unevaluated;
        }
        if self.instances == Instances::PassedBy && !instance.arguments(self.db).is_empty() {
            return Code::Broken;
        }
        queries::function_bytecode(self.db, instance)
    }
}

struct ConstantEvaluator<'program> {
    db: Db<'program>,
    functions: &'program SuspendingFunctions<'program>,
    /// The constants met, and the bodies the search for them met, each number a place in `states`.
    numbers: InstanceNumbers,
    states: Vec<State>,
    /// The suspended evaluations, each waiting for the one after it, and the running one last.
    running: Vec<RunningEvaluation<'program>>,
    /// Whether a constant failed in a suspending evaluation. `constant_value` asks for every constant an evaluation
    /// reads, and the one that failed was never asked for, so its readers must not ask either.
    has_unasked_failure: bool,
    failures: ConstantFailures,
}

#[derive(Clone, Copy)]
enum State {
    Unevaluated,
    /// It is at this position of `ConstantEvaluator::running`.
    Running(u32),
    /// Its query has its value.
    Evaluated,
    Failed,
}

const _: () = assert!(size_of::<State>() == 8);

/// An evaluation that has begun. It has no `run` before the counts that the constant's own body reads are evaluated;
/// `counts` are those to evaluate before it goes on, begun from the last on, `None` once each was begun and none runs.
struct RunningEvaluation<'program> {
    constant: Instance,
    run: Option<ConstantRun<'program>>,
    /// The constant whose read it is suspended at, or the function whose call, `SuspendingFunctions::counts_first`.
    needed: Option<Instance>,
    counts: Option<CountsRead>,
    counts_begun: u32,
}

impl RunningEvaluation<'_> {
    /// Takes the next count to begin; the counts are over after the last.
    fn count_next(&mut self) -> Option<Declaration> {
        let read = self.counts.as_ref()?;
        let next = read.counts.iter().rev().nth(self.counts_begun as usize).copied();
        self.counts_begun += 1;
        if next.is_none() {
            CountsAsked::counts_end(read);
            (self.counts, self.counts_begun) = (None, 0);
        }
        next
    }
}

impl<'program> ConstantEvaluator<'program> {
    fn new(functions: &'program SuspendingFunctions<'program>, numbers: InstanceNumbers) -> Self {
        Self {
            db: functions.db,
            functions,
            states: vec![State::Unevaluated; numbers.count as usize],
            numbers,
            running: Vec::new(),
            has_unasked_failure: false,
            failures: ConstantFailures::default(),
        }
    }

    fn group_evaluate(&mut self, constants: &[Instance], is_circular: bool) {
        for &constant in constants {
            if is_circular || self.has_unasked_failure || self.functions.instances == Instances::PassedBy {
                self.evaluate_suspending(constant);
            } else {
                self.value_query(constant);
            }
        }
    }

    fn state_of(&self, constant: Instance) -> State {
        self.numbers.number_find(constant).map_or(State::Unevaluated, |number| self.states[number as usize])
    }

    fn state_set(&mut self, constant: Instance, state: State) {
        let number = self.numbers.number_find(constant).unwrap_or_else(|| {
            self.states.push(State::Unevaluated);
            self.numbers.number_add(constant)
        });
        self.states[number as usize] = state;
    }

    /// Takes a constant's value from its query; the queries of all it reads have run.
    fn value_query(&mut self, constant: Instance) {
        let evaluation = queries::constant_value(self.db, constant);
        if evaluation.outcome.is_err() {
            return self.failure_record(constant, evaluation);
        }
        self.state_set(constant, State::Evaluated);
    }

    fn failure_record(&mut self, constant: Instance, evaluation: Arc<Evaluation>) {
        self.state_set(constant, State::Failed);
        self.failures.failed.push(FailedConstant { constant, evaluation });
    }

    /// Runs a constant's evaluation to its end, and before it those of the constants it turns out to read.
    fn evaluate_suspending(&mut self, constant: Instance) {
        if !matches!(self.state_of(constant), State::Unevaluated) {
            return;
        }
        self.evaluation_start(constant);
        while let Some(running) = self.running.last_mut() {
            if let Some(count) = running.count_next() {
                self.count_evaluate(count);
                continue;
            }
            match running.needed {
                Some(needed) if is_constant(self.db, needed.declaration(self.db)) => self.constant_give(needed),
                Some(needed) => self.needed_give(needed, queries::function_bytecode(self.db, needed)),
                None if running.run.is_some() => self.last_evaluation_advance(),
                None => self.last_run_create(),
            }
        }
    }

    /// Begins the evaluation of a count that a body is foreseen to read. One in evaluation is left to the body.
    fn count_evaluate(&mut self, count: Declaration) {
        let constant = Instance::of(self.db, count);
        if !self.is_ended(constant)
            && !self.is_nested(constant)
            && matches!(self.state_of(constant), State::Unevaluated)
        {
            self.evaluation_start(constant);
        }
    }

    /// Lets the last evaluation read a constant, which is evaluated first if it has no value yet.
    fn constant_give(&mut self, needed: Instance) {
        match self.state_of(needed) {
            State::Unevaluated if self.is_nested(needed) && self.foreseen_count_drop(0) => {}
            State::Unevaluated => self.evaluation_start(needed),
            State::Running(position) if self.foreseen_count_drop(position as usize) => {}
            State::Running(position) => self.cycle_fail(position as usize),
            State::Evaluated => self.needed_give(needed, Code::Constant(queries::constant_value(self.db, needed))),
            State::Failed => self.needed_give(needed, Code::Broken),
        }
    }

    /// Lets the last evaluation go on with what a read of the constant it needs gives, or a call of the function.
    fn needed_give(&mut self, needed: Instance, code: Code) {
        let Some(running) = self.running.last_mut() else { return };
        let Some(run) = &mut running.run else { return };
        run.needed_give(needed, code);
        running.needed = None;
    }

    /// Begins a constant's evaluation, with the counts its body reads where those come first.
    fn evaluation_start(&mut self, constant: Instance) {
        if self.is_ended(constant) {
            return self.count_query(constant);
        }
        let counts = self.functions.counts_first.then(|| CountsAsked::counts_read(self.db, constant));
        self.state_set(constant, State::Running(self.running.len() as u32));
        self.running.push(RunningEvaluation { constant, run: None, needed: None, counts, counts_begun: 0 });
    }

    /// Creates the run of the last evaluation. A constant whose body names nothing reads no constant, so its query
    /// evaluates it, and one without a body has no value to evaluate.
    fn last_run_create(&mut self) {
        let Some(running) = self.running.last_mut() else { return };
        let constant = running.constant;
        if !is_constant(self.db, constant.declaration(self.db)) {
            self.running.pop();
            return self.state_set(constant, State::Evaluated);
        }
        if let Code::Bytecode(bytecode) = queries::function_bytecode(self.db, constant)
            && bytecode.callees.is_empty()
        {
            self.running.pop();
            self.value_query(constant);
            return self.count_end(constant);
        }
        running.run = Some(queries::constant_run(self.db, self.functions, constant, Limits::BUILD));
    }

    /// Runs the last evaluation until it reads a constant without a value, or to its end.
    fn last_evaluation_advance(&mut self) {
        let Some(running) = self.running.last_mut() else { return };
        let Some(run) = &mut running.run else { return };
        match run.advance() {
            Progress::Suspended(needed) => {
                running.needed = Some(needed);
                if !is_constant(self.db, needed.declaration(self.db)) {
                    running.counts = Some(CountsAsked::counts_read(self.db, needed));
                }
            }
            Progress::Ended(evaluation) => {
                let constant = running.constant;
                self.running.pop();
                self.evaluation_end(constant, evaluation);
                self.count_end(constant);
            }
        }
    }

    /// Keeps what an evaluation gave. A value comes from its query, for whoever asks later, which evaluates the
    /// constant a second time, now without a read that suspends.
    fn evaluation_end(&mut self, constant: Instance, evaluation: Evaluation) {
        if evaluation.outcome.is_ok() {
            return self.value_query(constant);
        }
        self.has_unasked_failure = true;
        self.failure_record(constant, Arc::new(evaluation));
    }

    /// Has the query of an evaluated constant hold what it gave, for the bodies whose counts were taken first.
    fn count_end(&mut self, constant: Instance) {
        let declaration = constant.declaration(self.db);
        let is_first = COUNTS_ASKED.with_borrow(|asked| asked.nested.last() == Some(&declaration));
        if !self.functions.counts_first || is_first || !constant.arguments(self.db).is_empty() {
            return;
        }
        queries::constant_count_value(self.db, constant);
        COUNTS_ASKED.with_borrow_mut(|asked| asked.ended.insert(declaration_index(declaration)));
    }

    /// Takes what a constant gave from the query of counts.
    fn count_query(&mut self, constant: Instance) {
        let evaluation = queries::constant_count_value(self.db, constant);
        match evaluation.outcome.is_err() {
            true => self.failure_record(constant, evaluation),
            false => self.state_set(constant, State::Evaluated),
        }
    }

    /// Whether the query of a constant that nothing here evaluates has its value. One in evaluation may have ended as
    /// well: what it gave within a circle is not kept, and it is evaluated again.
    fn is_ended(&self, constant: Instance) -> bool {
        let is_ended =
            COUNTS_ASKED.with_borrow(|asked| asked.ended.contains(&declaration_index(constant.declaration(self.db))));
        self.functions.counts_first && is_ended && !self.is_nested(constant)
    }

    /// Whether this thread evaluates the constant for a query that asks for this evaluation.
    fn is_nested(&self, constant: Instance) -> bool {
        COUNTS_ASKED.with_borrow(|asked| asked.nested.contains(&constant.declaration(self.db)))
    }

    /// Drops the last count from a position on that was only foreseen to be read, with all that it needs so far, where
    /// there is one: a circle through it is none before the body it was foreseen in reads it.
    fn foreseen_count_drop(&mut self, position: usize) -> bool {
        let is_at_constant = |running: &RunningEvaluation<'_>| {
            running.needed.is_some_and(|needed| is_constant(self.db, needed.declaration(self.db)))
        };
        let reader = self.running[position..].iter().rposition(|running| !is_at_constant(running));
        let Some(reader) = reader else { return false };
        for running in self.running.split_off(position + reader + 1) {
            self.state_set(running.constant, State::Unevaluated);
        }
        true
    }

    /// Fails the running evaluations from a position on, the last of which reads the first.
    fn cycle_fail(&mut self, position: usize) {
        self.has_unasked_failure = true;
        let mut cycle = Vec::with_capacity(self.running.len() - position);
        let evaluation = Arc::new(evaluation_cyclic());
        for running in self.running.split_off(position) {
            let needed = running.needed.expect("a constant of a cycle is suspended at a read");
            let run = running.run.expect("a read is a run's");
            cycle.push(run.need(needed));
            self.failure_record(running.constant, Arc::clone(&evaluation));
        }
        cycle_begin_at_smallest_key(self.db, &mut cycle);
        self.failures.cycles.push(cycle);
    }
}

/// The evaluation of a constant that needs itself.
pub(crate) fn evaluation_cyclic() -> Evaluation {
    let failure = Failure { cause: Cause::NeedsItself, calls: Vec::new(), lane: None };
    Evaluation { outcome: Err(failure), steps: 0, bytes: 0 }
}

/// Lets a cycle begin at the constant with the smallest stable key, whichever constant was evaluated first.
fn cycle_begin_at_smallest_key(db: Db<'_>, cycle: &mut [Need]) {
    let mut first = 0;
    for index in 1..cycle.len() {
        if constants_order(db, cycle[index].constant, cycle[first].constant) == Ordering::Less {
            first = index;
        }
    }
    cycle.rotate_left(first);
}

/// Orders two constants the same way however the files were loaded and the queries ran: by their files' paths, then by
/// themselves, the functions they stand in, if any, the ones around those, and so on.
fn constants_order(db: Db<'_>, left: Instance, right: Instance) -> Ordering {
    let (left, right) = (left.declaration(db), right.declaration(db));
    let by_path = left.file(db).path(db).cmp(right.file(db).path(db));
    if by_path != Ordering::Equal {
        return by_path;
    }
    let (mut left_enclosing, mut right_enclosing) = (Some(left), Some(right));
    while let (Some(left), Some(right)) = (left_enclosing, right_enclosing) {
        let by_declaration = declaration_name(db, left)
            .cmp(declaration_name(db, right))
            .then_with(|| left.signature(db).cmp(&right.signature(db)))
            .then_with(|| left.ordinal(db).cmp(&right.ordinal(db)));
        if by_declaration != Ordering::Equal {
            return by_declaration;
        }
        (left_enclosing, right_enclosing) = (left.owner(db), right.owner(db));
    }
    left_enclosing.is_some().cmp(&right_enclosing.is_some())
}

#[cfg(test)]
thread_local! {
    /// How many bodies the searches of this thread visited.
    static BODIES_VISITED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::BODIES_VISITED;
    use crate::database::{Database, SourceText, shaders_refused};
    use crate::loader::{Layout, Library};

    const SHARED_FUNCTIONS: u32 = 20;

    /// The bodies visited in a check of `files` files, each of which declares `own` and calls into one shared file,
    /// whose functions form a chain down to one that reads the file's constant.
    fn bodies_visited(files: u32, own: &str) -> u32 {
        let mut shared =
            "scope shared;\n\nconst start := fn() -> f32 {\n    return 1.5;\n};\nconst START: f32 = start();\n\n\
            pub const step_0 := fn() -> f32 {\n    return START;\n};\n"
                .to_owned();
        for step in 1..SHARED_FUNCTIONS {
            let before = step - 1;
            shared += &format!("\npub const step_{step} := fn() -> f32 {{\n    return step_{before}();\n}};\n");
        }
        let last = SHARED_FUNCTIONS - 1;
        let caller = |index: u32| {
            format!(
                "scope user_{index};\n\nconst shared := scope \"shared\";\n{own}\n\
                 const read := fn() -> f32 {{\n    return shared.step_{last}();\n}};\n"
            )
        };
        let mut paths = vec![PathBuf::from("/language/core.nl"), PathBuf::from("/project/shared.nl")];
        let mut texts = vec!["scope core;\n\n@lang(.void)\npub const void := struct {};\n".to_owned(), shared];
        for index in 0..files {
            paths.push(PathBuf::from(format!("/project/user_{index}.nl")));
            texts.push(caller(index));
        }
        let mut database = Database::new(
            Layout { library: Library::of_scopes("/", &["engine", "std"]), project: PathBuf::from("/project") },
            1,
            shaders_refused,
        );
        database.roots_set(paths[1..].to_vec());
        let texts = texts.into_iter().map(|text| SourceText::read(text.into_bytes())).collect();
        let added = database.apply_edit(&paths, texts).added;
        BODIES_VISITED.with(|visited| visited.set(0));
        for file in added {
            let path = database.path(file).to_owned();
            assert!(database.file_diagnostics(file).is_empty(), "{} parses", path.display());
            assert_eq!(database.file_check_diagnostics(file), [], "{}", path.display());
        }
        BODIES_VISITED.with(std::cell::Cell::get)
    }

    /// The check of the outlined prelude asks for the constants of the whole program, which visits each body once: the
    /// shared chain with the constant and its call, and `read` of each file. The shared file visits its own two again.
    const SHARED_VISITED: u32 = (SHARED_FUNCTIONS + 2) + 2;

    /// A file that only calls into another visits nothing of it a second time, R-014.
    #[test]
    fn files_without_constants_visit_no_body_they_share_again() {
        for files in [10, 100] {
            assert_eq!(bodies_visited(files, ""), SHARED_VISITED + files, "{files} files");
        }
    }

    /// A file's own constant is evaluated after all it reaches, so files that share a chain of functions each visit it.
    #[test]
    fn a_constant_visits_what_it_reaches_once_for_its_file() {
        let own = format!("const OWN: f32 = shared.step_{}();\n", SHARED_FUNCTIONS - 1);
        // The constant, the functions, the constant they read and its call.
        let reached = 1 + SHARED_FUNCTIONS + 2;
        for files in [10, 100] {
            assert_eq!(bodies_visited(files, &own), SHARED_VISITED + 2 * files + files * reached, "{files} files");
        }
    }
}
