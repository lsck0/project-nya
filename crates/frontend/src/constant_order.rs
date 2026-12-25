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
//! Where such counts stand in a row, `counts_below_ask` asks for those further down first, so few of a row nest.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use crate::check::{Db, INSTANCE_DEPTH_MAX, constants_below, declares_body, file_broken, is_constant, program_files};
use crate::database::{self as queries, Declaration, Instance, SourceFile, declaration_name, instance_index};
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

/// Evaluates every constant that `bodies` reach, each after those it reads.
fn constants_evaluate(db: Db<'_>, bodies: &[Instance]) -> ConstantFailures {
    let groups = constants_group(db, bodies);
    let functions = SuspendingFunctions { db };
    let mut evaluator = ConstantEvaluator::new(&functions);
    for group in &groups {
        evaluator.group_evaluate(group);
    }
    evaluator.failures
}

/// How many evaluations of `constant_evaluate` stand in each other before the counts below are asked for in order. One
/// takes up to 45 KiB of stack in a debug build, where a thread may have 2 MiB.
const COUNTS_NESTED_MAX: usize = 8;
/// How many stand in each other before one whose names lead back to another asks for that one. The order leaves out no
/// others, so only a circle of functions and counts comes this deep.
const COUNTS_CIRCULAR_MAX: usize = 2 * COUNTS_NESTED_MAX;

thread_local! {
    /// The constants this thread evaluates in `constant_evaluate`, each within the one before it. They choose the order
    /// in which counts are asked for and never what one gives.
    static COUNTS_IN_EVALUATION: RefCell<Vec<Declaration>> = const { RefCell::new(Vec::new()) };
}

/// A constant's place in `COUNTS_IN_EVALUATION`, which it leaves when dropped, also where a phase's end unwinds.
struct CountInEvaluation;

impl CountInEvaluation {
    fn enter(constant: Declaration) -> Self {
        COUNTS_IN_EVALUATION.with_borrow_mut(|counts| counts.push(constant));
        Self
    }
}

impl Drop for CountInEvaluation {
    fn drop(&mut self) {
        COUNTS_IN_EVALUATION.with_borrow_mut(Vec::pop);
    }
}

/// Asks for the counts that the names of the last constant in evaluation lead to, each after those it leads to, so that
/// its evaluation finds their values. A circle is closed through its first constant before it takes the whole stack,
/// and gives what that constant has.
fn counts_below_ask(db: Db<'_>) -> Option<Arc<Evaluation>> {
    let in_evaluation = COUNTS_IN_EVALUATION.with_borrow(Vec::clone);
    if in_evaluation.is_empty() || !in_evaluation.len().is_multiple_of(COUNTS_NESTED_MAX) {
        return None;
    }
    let below = constants_below(db, &in_evaluation);
    for constant in below.constants.into_iter().filter(|&constant| declares_body(db, constant)) {
        queries::constant_count_value(db, Instance::of(db, constant));
    }
    let circular = below.circular.filter(|_| in_evaluation.len() >= COUNTS_CIRCULAR_MAX)?;
    Some(queries::constant_count_value(db, Instance::of(db, circular)))
}

/// Evaluates one constant and those its evaluation turns out to read. It asks for no body the evaluation does not run,
/// which may hold the very count that asks.
pub(crate) fn constant_evaluate(db: Db<'_>, constant: Instance) -> Arc<Evaluation> {
    let _place = CountInEvaluation::enter(constant.declaration(db));
    if let Some(circular) = counts_below_ask(db) {
        return circular;
    }
    let functions = SuspendingFunctions { db };
    let mut evaluator = ConstantEvaluator::new(&functions);
    evaluator.evaluate_suspending(constant);
    match evaluator.failures.evaluation_of(constant) {
        Some(failed) => Arc::clone(failed),
        None => queries::constant_value(db, constant),
    }
}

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

/// Constants whose bodies reach each other, themselves or through functions, or one constant alone.
struct ConstantGroup {
    constants: Vec<Instance>,
    /// Whether the body of a constant of it reaches that constant again.
    is_circular: bool,
}

const _: () = assert!(size_of::<ConstantGroup>() == 32);

/// The groups of the constants that bodies reach, each group after those it reaches.
fn constants_group(db: Db<'_>, bodies: &[Instance]) -> Vec<ConstantGroup> {
    let mut search = GroupSearch {
        db,
        visited: BTreeMap::new(),
        ungrouped: Vec::new(),
        bodies_in_visit: Vec::new(),
        groups: Vec::new(),
    };
    for &body in bodies {
        search.reachable_visit(body);
    }
    search.groups
}

/// Tarjan's search for the strongly connected parts of the graph of bodies and what they name, its recursion a stack.
struct GroupSearch<'search> {
    db: Db<'search>,
    /// Each body visited, by its instance's index.
    visited: BTreeMap<u32, Visited>,
    /// The bodies visited whose group is not known yet, in the order they were met.
    ungrouped: Vec<Instance>,
    bodies_in_visit: Vec<BodyInVisit>,
    groups: Vec<ConstantGroup>,
}

struct Visited {
    /// How many bodies were met before it.
    order: u32,
    /// The smallest order of an ungrouped body it is known to reach.
    lowest_order: u32,
    is_grouped: bool,
}

/// A body whose callees are being visited.
struct BodyInVisit {
    instance: Instance,
    next_callee: u32,
    /// How many instances with arguments lead to it one after another, itself among them.
    instance_depth: u32,
}

const _: () = assert!(size_of::<BodyInVisit>() == 12);

impl GroupSearch<'_> {
    /// Visits a body and all it reaches that was not visited yet.
    fn reachable_visit(&mut self, root: Instance) {
        if self.visited.contains_key(&instance_index(root)) {
            return;
        }
        self.body_visit_begin(root);
        while let Some(body_in_visit) = self.bodies_in_visit.last_mut() {
            let instance = body_in_visit.instance;
            let callee =
                queries::body_check(self.db, instance).callees.get(body_in_visit.next_callee as usize).copied();
            body_in_visit.next_callee += 1;
            match callee {
                Some(callee) => self.callee_visit(instance, callee),
                None => self.body_visit_end(instance),
            }
        }
    }

    fn body_visit_begin(&mut self, instance: Instance) {
        #[cfg(test)]
        BODIES_VISITED.with(|visited| visited.set(visited.get() + 1));
        let order = self.visited.len() as u32;
        self.visited.insert(instance_index(instance), Visited { order, lowest_order: order, is_grouped: false });
        self.ungrouped.push(instance);
        let caller_depth = self.bodies_in_visit.last().map_or(0, |caller| caller.instance_depth);
        let instance_depth = if instance.arguments(self.db).is_empty() { 0 } else { caller_depth + 1 };
        // One instance may lead to the next without end. The search for the program's instances, which counts the
        // shortest way to each, refuses such a program, R-311; when it ends, so does this one.
        if instance_depth as usize == INSTANCE_DEPTH_MAX + 1 {
            queries::program_instances(self.db);
        }
        self.bodies_in_visit.push(BodyInVisit { instance, next_callee: 0, instance_depth });
    }

    fn callee_visit(&mut self, instance: Instance, callee: Instance) {
        let Some(found) = self.visited.get(&instance_index(callee)) else { return self.body_visit_begin(callee) };
        if !found.is_grouped {
            let order = found.order;
            self.lowest_order_lower(instance, order);
        }
    }

    fn body_visit_end(&mut self, instance: Instance) {
        self.bodies_in_visit.pop();
        let visited = &self.visited[&instance_index(instance)];
        let (order, lowest_order) = (visited.order, visited.lowest_order);
        if lowest_order == order {
            self.group_complete(instance);
        } else if let Some(caller) = self.bodies_in_visit.last() {
            self.lowest_order_lower(caller.instance, lowest_order);
        }
    }

    fn lowest_order_lower(&mut self, instance: Instance, order: u32) {
        let visited = self.visited.get_mut(&instance_index(instance)).expect("a body in visit was visited");
        visited.lowest_order = visited.lowest_order.min(order);
    }

    /// Groups the first body of a group with every body met after it that has none.
    fn group_complete(&mut self, first: Instance) {
        let start =
            self.ungrouped.iter().rposition(|&instance| instance == first).expect("a body in visit is ungrouped");
        let members = self.ungrouped.split_off(start);
        for &member in &members {
            let visited = self.visited.get_mut(&instance_index(member)).expect("a body in visit was visited");
            visited.is_grouped = true;
        }
        let is_circular = members.len() > 1 || queries::body_check(self.db, first).callees.contains(&first);
        let constants: Vec<Instance> =
            members.into_iter().filter(|member| is_constant(self.db, member.declaration(self.db))).collect();
        if !constants.is_empty() {
            self.groups.push(ConstantGroup { constants, is_circular });
        }
    }
}

// ------------------------------------------------------------------------------------------------------ the evaluation

/// The program's functions, and none of its constants, so that an evaluation is suspended where it reads one.
struct SuspendingFunctions<'database> {
    db: Db<'database>,
}

impl Functions for SuspendingFunctions<'_> {
    fn code(&self, instance: Instance) -> Code {
        if is_constant(self.db, instance.declaration(self.db)) {
            return Code::Unevaluated;
        }
        queries::function_bytecode(self.db, instance)
    }
}

struct ConstantEvaluator<'program> {
    db: Db<'program>,
    functions: &'program SuspendingFunctions<'program>,
    /// Each constant met, by its instance's index.
    states: BTreeMap<u32, State>,
    /// The suspended evaluations, each waiting for the one after it, and the running one last.
    running: Vec<RunningEvaluation<'program>>,
    /// Whether a constant failed in a suspending evaluation. `constant_value` asks for every constant an evaluation
    /// reads, and the one that failed was never asked for, so its readers must not ask either.
    has_unasked_failure: bool,
    failures: ConstantFailures,
}

enum State {
    /// It is at this position of `ConstantEvaluator::running`.
    Running(usize),
    /// What a read of it gives, `Code::Constant` or `Code::Broken`.
    Finished(Code),
}

struct RunningEvaluation<'program> {
    constant: Instance,
    run: ConstantRun<'program>,
    /// The read it is suspended at.
    need: Option<Need>,
}

impl<'program> ConstantEvaluator<'program> {
    fn new(functions: &'program SuspendingFunctions<'program>) -> Self {
        Self {
            db: functions.db,
            functions,
            states: BTreeMap::new(),
            running: Vec::new(),
            has_unasked_failure: false,
            failures: ConstantFailures::default(),
        }
    }

    fn group_evaluate(&mut self, group: &ConstantGroup) {
        for &constant in &group.constants {
            if group.is_circular || self.has_unasked_failure {
                self.evaluate_suspending(constant);
            } else {
                self.value_query(constant);
            }
        }
    }

    /// Takes a constant's value from its query; the queries of all it reads have run.
    fn value_query(&mut self, constant: Instance) {
        let evaluation = queries::constant_value(self.db, constant);
        if evaluation.outcome.is_err() {
            return self.failure_record(constant, evaluation);
        }
        self.states.insert(instance_index(constant), State::Finished(Code::Constant(evaluation)));
    }

    fn failure_record(&mut self, constant: Instance, evaluation: Arc<Evaluation>) {
        self.states.insert(instance_index(constant), State::Finished(Code::Broken));
        self.failures.failed.push(FailedConstant { constant, evaluation });
    }

    /// Runs a constant's evaluation to its end, and before it those of the constants it turns out to read.
    fn evaluate_suspending(&mut self, constant: Instance) {
        if self.states.contains_key(&instance_index(constant)) {
            return;
        }
        self.evaluation_start(constant);
        while let Some(running) = self.running.last_mut() {
            let Some(need) = &running.need else {
                self.last_evaluation_advance();
                continue;
            };
            let needed = need.needed;
            match self.states.get(&instance_index(needed)) {
                Some(State::Finished(code)) => {
                    running.run.needed_give(needed, code.clone());
                    running.need = None;
                }
                Some(&State::Running(position)) => self.cycle_fail(position),
                None => self.evaluation_start(needed),
            }
        }
    }

    fn evaluation_start(&mut self, constant: Instance) {
        let run = queries::constant_run(self.db, self.functions, constant, Limits::BUILD);
        self.states.insert(instance_index(constant), State::Running(self.running.len()));
        self.running.push(RunningEvaluation { constant, run, need: None });
    }

    /// Runs the last evaluation until it reads a constant without a value, or to its end.
    fn last_evaluation_advance(&mut self) {
        let Some(running) = self.running.last_mut() else { return };
        match running.run.advance() {
            Progress::Suspended(need) => running.need = Some(need),
            Progress::Ended(evaluation) => {
                let constant = running.constant;
                self.running.pop();
                self.evaluation_end(constant, evaluation);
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

    /// Fails the running evaluations from a position on, the last of which reads the first.
    fn cycle_fail(&mut self, position: usize) {
        self.has_unasked_failure = true;
        let mut cycle = Vec::new();
        for running in self.running.split_off(position) {
            cycle.push(running.need.expect("a constant of a cycle is suspended at a read"));
            self.failure_record(running.constant, Arc::new(evaluation_cyclic()));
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
    let keys: Vec<StableKey> = cycle.iter().map(|need| StableKey::of_constant(db, need.constant)).collect();
    let first = (0..keys.len()).min_by_key(|&index| &keys[index]).unwrap_or(0);
    cycle.rotate_left(first);
}

/// What orders constants the same way however the files were loaded and the queries ran.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct StableKey<'database> {
    path: &'database Path,
    /// The constant, the function it stands in, if any, the one around that, and so on.
    declarations: Vec<DeclarationKey<'database>>,
}

const _: () = assert!(size_of::<StableKey>() == 40);

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct DeclarationKey<'database> {
    name: &'database str,
    signature: u128,
    ordinal: u32,
}

impl<'database> StableKey<'database> {
    fn of_constant(db: Db<'database>, constant: Instance) -> Self {
        let declaration = constant.declaration(db);
        let mut declarations = Vec::new();
        let mut enclosing = Some(declaration);
        while let Some(declaration) = enclosing {
            declarations.push(DeclarationKey {
                name: declaration_name(db, declaration),
                signature: declaration.signature(db),
                ordinal: declaration.ordinal(db),
            });
            enclosing = declaration.owner(db);
        }
        Self { path: declaration.file(db).path(db), declarations }
    }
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
        let mut paths = vec![PathBuf::from("/std/core.nl"), PathBuf::from("/project/shared.nl")];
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
