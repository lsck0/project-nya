//! The entries of clauses that an entry needs, R-084, evaluated without one standing in the other on the thread's
//! stack. The check of a call asks whether the entries of a clause hold, a body that the entry runs may make such a
//! call in turn, and so on for as many functions as a program has.
//!
//! 1. `entry_begin` answers a body that asks for an entry: what is known of it, or that the body evaluates it now, as
//!    it does where no other entry is in evaluation. Any other is given to an `EntryEvaluator` first.
//! 2. `EntryEvaluator::evaluate` takes an entry and all it needs, each after those it needs. It looks at a body before
//!    any query checks it: `body_foresee` checks it apart and gives the entries it asks for that are not known yet.
//! 3. `EntryEvaluator::body_look` ends an entry that may have no answer, `EntryRefusal`, and with it each that needs it.
//! 4. `entry_end` keeps what an entry evaluated by a body came to.
//!
//! What is known lives in the `EntryTable` of the database for one revision. The order in which bodies ask, and on which
//! thread, decides who evaluates an entry and never what it gives.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::sync::Arc;

use super::{Code, ConstantRun, Functions, Limits, Progress};
use crate::check::{self, Db, is_clause_circular, is_constant};
use crate::database::{self as queries, Instance, instance_index};
use crate::instances::{
    ARGUMENTS_GROWN_MAX, ARGUMENTS_NESTED_MAX, arguments_index, arguments_nest_past, is_written_over,
};
use crate::query::Seen;

/// Why an entry has no answer: it needs itself over ever larger types or is asked over one that nests too deep, R-311,
/// the entries it needs double at each level, or it needs itself, R-198.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum EntryRefusal {
    Endless,
    Deep,
    Count,
    Circular,
}
const _: () = assert!(size_of::<Option<EntryRefusal>>() == 1);

impl EntryRefusal {
    /// What the error of a call says of the entry.
    pub(crate) fn reason(self) -> String {
        match self {
            Self::Endless => format!(
                ", which needs itself over ever larger types, and instances nest at most {ARGUMENTS_NESTED_MAX} deep"
            ),
            Self::Deep => format!(", which is asked over a type in which more than {ARGUMENTS_NESTED_MAX} types nest"),
            Self::Count => format!(
                ", which needs others over more than {ARGUMENTS_GROWN_MAX} lists of arguments, each written over the \
                 one before"
            ),
            Self::Circular => ", which is in error: it needs itself".to_owned(),
        }
    }
}

// ------------------------------------------------------------------------------------------------- what is known

/// The lists of arguments, each by its index and in the order of these, that are written over an entry's own, of all
/// the entries it needs.
type GrownLists = Arc<[u32]>;

/// What an evaluated entry came to, or a constant that one reads: that it may have no answer, or that what it needs is
/// evaluated, so its queries nest no other. `grown` is `None` where nobody listed them.
#[derive(Clone)]
struct KnownEntry {
    refusal: Option<EntryRefusal>,
    grown: Option<GrownLists>,
}

/// The entries evaluated in one revision of a database, by their `instance_index`. `evaluated` counts those of all
/// revisions: while they are no more than `ARGUMENTS_GROWN_MAX`, no entry needs more lists than that.
#[derive(Default)]
pub struct EntryTable {
    revision: Option<salsa::Revision>,
    known: BTreeMap<u32, KnownEntry>,
    evaluated: usize,
}

fn known_find(db: Db<'_>, entry: Instance) -> Option<KnownEntry> {
    let table = queries::entry_table(db).lock().expect("no thread panics while it holds the table");
    let is_current = table.revision == Some(salsa::plumbing::current_revision(db));
    table.known.get(&instance_index(entry)).filter(|_| is_current).cloned()
}

fn known_keep(db: Db<'_>, entry: Instance, known: KnownEntry) {
    let mut table = queries::entry_table(db).lock().expect("no thread panics while it holds the table");
    let revision = Some(salsa::plumbing::current_revision(db));
    if table.revision != revision {
        table.known.clear();
        table.revision = revision;
    }
    table.evaluated += 1;
    table.known.insert(instance_index(entry), known);
}

fn are_many_evaluated(db: Db<'_>) -> bool {
    let table = queries::entry_table(db).lock().expect("no thread panics while it holds the table");
    table.evaluated > ARGUMENTS_GROWN_MAX
}

// ------------------------------------------------------------------------------------------------- what a body asks

/// The check of a body on a thread: whether it is `body_foresee`'s, which evaluates no entry, and why an entry that it
/// asked for has no answer.
#[derive(Clone, Copy, Default)]
pub(crate) struct BodyAsks {
    is_foreseen: bool,
    pub(crate) refusal: Option<EntryRefusal>,
}
const _: () = assert!(size_of::<BodyAsks>() == 2);

/// The entries in evaluation on a thread, each needed by the one before it, and what the body of `body_foresee` asked
/// for: `asked` are the entries that are known, `wanted` those that are not.
#[derive(Default)]
struct ThreadEntries {
    evaluating: Vec<Instance>,
    asked: Vec<Instance>,
    wanted: Vec<Instance>,
}

thread_local! {
    static BODY_ASKS: Cell<BodyAsks> = Cell::default();
    static THREAD_ENTRIES: RefCell<ThreadEntries> = RefCell::default();
}

/// Lets a query's own body begin with no entry asked for, and gives back what the body around it had asked.
pub(crate) fn body_asks_set(asks: BodyAsks) -> BodyAsks {
    BODY_ASKS.replace(asks)
}

/// The entry that a call has in evaluation, `None` where an evaluator takes over. It leaves evaluation when dropped,
/// also where a phase's end unwinds.
pub(crate) struct Evaluating {
    around: usize,
    entry: Option<Instance>,
}

impl Evaluating {
    fn begin(entry: Option<Instance>) -> Self {
        THREAD_ENTRIES.with_borrow_mut(|entries| {
            let around = entries.evaluating.len();
            entries.evaluating.extend(entry);
            Self { around, entry }
        })
    }
}

impl Drop for Evaluating {
    fn drop(&mut self) {
        THREAD_ENTRIES.with_borrow_mut(|entries| entries.evaluating.truncate(self.around));
    }
}

fn is_in_evaluation(entry: Instance) -> bool {
    THREAD_ENTRIES.with_borrow(|entries| entries.evaluating.contains(&entry))
}

/// What a body that asks for an entry does. `Evaluated`: it evaluates the entry by its queries, and then `entry_end`
/// keeps what they gave. `Foreseen`: it takes the entry to hold, since it is only looked at for what it asks.
pub(crate) enum EntryAnswer {
    Evaluated(Evaluating),
    Refused(EntryRefusal),
    Foreseen,
}

pub(crate) fn entry_begin(db: Db<'_>, entry: Instance) -> EntryAnswer {
    if arguments_nest_past(db, entry.arguments(db)) {
        let is_endless = is_clause_circular(db, entry.declaration(db));
        return refuse(db, if is_endless { EntryRefusal::Endless } else { EntryRefusal::Deep });
    }
    let mut known = known_find(db, entry);
    if BODY_ASKS.get().is_foreseen {
        let is_known = known.is_some();
        THREAD_ENTRIES.with_borrow_mut(
            |entries| {
                if is_known { entries.asked.push(entry) } else { entries.wanted.push(entry) }
            },
        );
        if !is_known {
            return EntryAnswer::Foreseen;
        }
    } else if known.is_none() && THREAD_ENTRIES.with_borrow(|entries| !entries.evaluating.is_empty()) {
        known = Some(EntryEvaluator::entry_evaluate(db, entry));
    }
    match known.and_then(|known| known.refusal) {
        Some(refusal) => refuse(db, refusal),
        None => EntryAnswer::Evaluated(Evaluating::begin(Some(entry))),
    }
}

/// Notes in the body in check that an entry has no answer. The table told so, which no query sees.
fn refuse(db: Db<'_>, refusal: EntryRefusal) -> EntryAnswer {
    db.report_untracked_read();
    BODY_ASKS.set(BodyAsks { refusal: Some(refusal), ..BODY_ASKS.get() });
    EntryAnswer::Refused(refusal)
}

/// Keeps an entry that a body evaluated, whose queries met `refusal` in a body that they need, and gives why it has no
/// answer.
pub(crate) fn entry_end(db: Db<'_>, evaluating: Evaluating, refusal: Option<EntryRefusal>) -> Option<EntryRefusal> {
    let entry = evaluating.entry?;
    let mut known = known_find(db, entry);
    if known.is_none() || refusal.is_some() {
        known = Some(KnownEntry { refusal, grown: None });
        known_keep(db, entry, KnownEntry { refusal, grown: None });
        if refusal.is_none() && are_many_evaluated(db) {
            drop(evaluating);
            known = Some(EntryEvaluator::entry_evaluate(db, entry));
        }
    }
    let refusal = known?.refusal?;
    refuse(db, refusal);
    Some(refusal)
}

/// What a body asks for that no query has checked yet, `wanted` in the order asked: the first is asked in any case, and
/// another one may follow from taking those before to hold.
struct ForeseenBody {
    asked: Vec<Instance>,
    wanted: Vec<Instance>,
    refusal: Option<EntryRefusal>,
}

/// The state of a thread around a body looked at, which it has again when this is dropped.
struct ForeseenCheck {
    asks: BodyAsks,
    asked: Vec<Instance>,
    wanted: Vec<Instance>,
}

impl ForeseenCheck {
    fn begin() -> Self {
        let asks = BODY_ASKS.replace(BodyAsks { is_foreseen: true, refusal: None });
        THREAD_ENTRIES.with_borrow_mut(|entries| Self {
            asks,
            asked: std::mem::take(&mut entries.asked),
            wanted: std::mem::take(&mut entries.wanted),
        })
    }
}

impl Drop for ForeseenCheck {
    fn drop(&mut self) {
        BODY_ASKS.set(self.asks);
        THREAD_ENTRIES.with_borrow_mut(|entries| {
            entries.asked = std::mem::take(&mut self.asked);
            entries.wanted = std::mem::take(&mut self.wanted);
        });
    }
}

/// Checks a body only for the entries it asks for. A form of a later phase ends the check, and the body's own query
/// meets it again.
fn body_foresee(db: Db<'_>, body: Instance) -> ForeseenBody {
    let _check = ForeseenCheck::begin();
    let declaration = body.declaration(db);
    let is_plain_constant = is_constant(db, declaration) && !check::is_held_constant(db, declaration);
    let _ = queries::supported(|| match is_plain_constant {
        true => check::constant_body_build(db, declaration, Seen::NOTHING),
        false => check::body_build(db, body),
    });
    THREAD_ENTRIES.with_borrow_mut(|entries| ForeseenBody {
        asked: std::mem::take(&mut entries.asked),
        wanted: std::mem::take(&mut entries.wanted),
        refusal: BODY_ASKS.get().refusal,
    })
}

// ------------------------------------------------------------------------------------------------- the evaluator

/// Functions and constants none of which has its code yet, so that a run stops where it needs one.
struct Unevaluated;

impl Functions for Unevaluated {
    fn code(&self, _instance: Instance) -> Code {
        Code::Unevaluated
    }
}

/// An entry in evaluation, or a constant that one reads. `looked_at` is the body to look at next, its own or that of a
/// function it calls, and `wanted` the entries that this body asks for, the first last. `run` is `None` before those of
/// its own body are known, and waits for the constant `needed`.
struct RunningEntry<'run> {
    entry: Instance,
    run: Option<ConstantRun<'run>>,
    looked_at: Option<Instance>,
    wanted: Vec<Instance>,
    needed: Option<Instance>,
    grown: Option<GrownLists>,
}

/// The entries that wait for one another, each needed by the one before it.
struct EntryEvaluator<'run> {
    db: Db<'run>,
    running: Vec<RunningEntry<'run>>,
}

impl<'run> EntryEvaluator<'run> {
    fn entry_evaluate(db: Db<'run>, entry: Instance) -> KnownEntry {
        let mut evaluator = Self { db, running: Vec::new() };
        evaluator.evaluate(entry);
        let mut known = known_find(db, entry);
        // One of those it needs was evaluated by a body, which lists nothing, while they were few.
        let is_unlisted = known.as_ref().is_some_and(|known| known.refusal.is_none() && known.grown.is_none());
        if is_unlisted && are_many_evaluated(db) {
            evaluator.evaluate(entry);
            known = known_find(db, entry);
        }
        known.expect("an evaluated entry is known")
    }

    fn evaluate(&mut self, entry: Instance) {
        let _evaluating = Evaluating::begin(None);
        self.entry_start(entry);
        while let Some(running) = self.running.last_mut() {
            if let Some(wanted) = running.wanted.pop() {
                // Whether one in evaluation is needed at all, the next look at the body tells.
                if !self.is_evaluated(wanted) && !is_in_evaluation(wanted) {
                    self.entry_start(wanted);
                }
            } else if let Some(body) = running.looked_at.take() {
                self.body_look(body);
            } else if let Some(needed) = running.needed.take() {
                self.needed_give(needed, self.constant_code(needed));
            } else {
                self.last_run_advance();
            }
        }
    }

    /// Whether nothing is left to find of an entry: one that a body evaluated has no list, which only counts once many
    /// are evaluated.
    fn is_evaluated(&self, entry: Instance) -> bool {
        known_find(self.db, entry)
            .is_some_and(|known| known.refusal.is_some() || known.grown.is_some() || !are_many_evaluated(self.db))
    }

    fn entry_start(&mut self, entry: Instance) {
        THREAD_ENTRIES.with_borrow_mut(|entries| entries.evaluating.push(entry));
        self.running.push(RunningEntry {
            entry,
            run: None,
            looked_at: Some(entry),
            wanted: Vec::new(),
            needed: None,
            grown: Some(Arc::new([])),
        });
    }

    /// Looks at what a body asks for. Its query runs once all of that is known.
    fn body_look(&mut self, body: Instance) {
        let mut foreseen = body_foresee(self.db, body);
        if let Some(refusal) = foreseen.refusal {
            return self.last_end(Some(refusal));
        }
        let unknown = |&asked: &Instance| !self.is_evaluated(asked);
        let mut wanted: Vec<Instance> = foreseen.asked.iter().copied().filter(unknown).collect();
        wanted.append(&mut foreseen.wanted);
        if let Some(&first) = wanted.first() {
            if is_in_evaluation(first) {
                return self.last_end(Some(EntryRefusal::Circular));
            }
            wanted.reverse();
            let Some(running) = self.running.last_mut() else { return };
            running.wanted = wanted;
            running.looked_at = Some(body);
            return;
        }
        if self.grown_add(&foreseen.asked) {
            return self.last_end(Some(EntryRefusal::Count));
        }
        let db = self.db;
        let Some(running) = self.running.last_mut() else { return };
        match running.run {
            Some(_) => self.needed_give(body, queries::function_bytecode(db, body)),
            None => running.run = Some(queries::constant_run(db, &Unevaluated, running.entry, Limits::BUILD)),
        }
    }

    /// Adds the lists of the entries that the last one needs to its own, and tells whether they are too many.
    fn grown_add(&mut self, asked: &[Instance]) -> bool {
        let Some(running) = self.running.last_mut() else { return false };
        for &needed in asked.iter().filter(|&&needed| is_written_over(self.db, running.entry, needed)) {
            let lists = known_find(self.db, needed).and_then(|known| known.grown);
            let own: GrownLists = Arc::new([arguments_index(self.db, needed)]);
            running.grown = running.grown.take().zip(lists).map(|(grown, lists)| {
                let with_lists = lists_join(&grown, &lists);
                lists_join(&with_lists, &own)
            });
        }
        running.grown.as_ref().is_some_and(|grown| grown.len() > ARGUMENTS_GROWN_MAX)
    }

    fn last_run_advance(&mut self) {
        let Some(running) = self.running.last_mut() else { return };
        let Some(run) = &mut running.run else { return };
        let Progress::Suspended(needed) = run.advance() else { return self.last_end(None) };
        if !is_constant(self.db, needed.declaration(self.db)) {
            running.looked_at = Some(needed);
            return;
        }
        if is_in_evaluation(needed) {
            // The constant's own error, R-198.
            return self.needed_give(needed, Code::Broken);
        }
        running.needed = Some(needed);
        if known_find(self.db, needed).is_none() {
            self.entry_start(needed);
        }
    }

    fn needed_give(&mut self, needed: Instance, code: Code) {
        if let Some(run) = self.running.last_mut().and_then(|running| running.run.as_mut()) {
            run.needed_give(needed, code);
        }
    }

    fn constant_code(&self, constant: Instance) -> Code {
        let evaluation = queries::constant_value(self.db, constant);
        if evaluation.outcome.is_ok() { Code::Constant(evaluation) } else { Code::Broken }
    }

    /// Ends the last entry, and with it one that needs it whose arguments have grown too often.
    fn last_end(&mut self, refusal: Option<EntryRefusal>) {
        let Some(ended) = self.running.pop() else { return };
        THREAD_ENTRIES.with_borrow_mut(|entries| entries.evaluating.pop());
        known_keep(self.db, ended.entry, KnownEntry { refusal, grown: ended.grown });
        let Some(asking) = self.running.last_mut() else { return };
        // The one that needs it looks at its body again, which tells whether the refusal is its own too.
        if refusal.is_some() {
            asking.wanted.clear();
            return;
        }
        self.grown_add(&[ended.entry]);
        let lists = self.running.iter().filter_map(|running| running.grown.as_ref());
        if lists.map(|grown| grown.len()).sum::<usize>() > ARGUMENTS_GROWN_MAX {
            self.grown_past_max_end();
        }
    }

    /// Ends the last entry whose own needs so far are too many lists of arguments, before all of them are evaluated.
    /// Those above it are left as if nobody had asked for them.
    fn grown_past_max_end(&mut self) {
        let mut all: GrownLists = Arc::new([]);
        for place in (0..self.running.len()).rev() {
            let running = &self.running[place];
            let is_carried = match self.running.get(place + 1) {
                Some(needed) => is_written_over(self.db, running.entry, needed.entry),
                None => true,
            };
            let Some(grown) = running.grown.as_ref().filter(|_| is_carried) else { return };
            all = lists_join(&all, grown);
            if all.len() > ARGUMENTS_GROWN_MAX {
                let left = self.running.len() - (place + 1);
                self.running.truncate(place + 1);
                THREAD_ENTRIES.with_borrow_mut(|entries| {
                    let evaluating = entries.evaluating.len() - left;
                    entries.evaluating.truncate(evaluating);
                });
                return self.last_end(Some(EntryRefusal::Count));
            }
        }
    }
}

/// The lists of both, one of the two where it holds the other.
fn lists_join(left: &GrownLists, right: &GrownLists) -> GrownLists {
    let holds = |all: &GrownLists, some: &GrownLists| some.iter().all(|list| all.binary_search(list).is_ok());
    if holds(left, right) {
        return Arc::clone(left);
    }
    if holds(right, left) {
        return Arc::clone(right);
    }
    let mut joined = Vec::with_capacity(left.len() + right.len());
    let mut places = [0, 0];
    while let (Some(&next_left), Some(&next_right)) = (left.get(places[0]), right.get(places[1])) {
        joined.push(next_left.min(next_right));
        places[0] += usize::from(next_left <= next_right);
        places[1] += usize::from(next_right <= next_left);
    }
    joined.extend_from_slice(&left[places[0]..]);
    joined.extend_from_slice(&right[places[1]..]);
    joined.into()
}
