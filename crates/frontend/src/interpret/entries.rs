//! Evaluations that need each other before any query may run: the entries of clauses, R-084, and the constants that
//! stand as counts, R-070. The check of a call asks whether the entries of a clause hold, a body that the entry runs
//! makes such a call or writes a type over a count, whose constant runs a body in turn, and so on for as many
//! declarations as a program has. None of them stands in another on the thread's stack.
//!
//! 1. `entry_begin` answers a body that asks for an entry: what is known of it, or that the body evaluates it now, as
//!    it does where no other entry is in evaluation. Any other is given to an `EntryEvaluator` first.
//!    `count_foresee` gives it a count, once `EVALUATIONS_NESTED_MAX` evaluations stand in each other.
//! 2. `EntryEvaluator::evaluate` takes one of them and all it needs, each after those it needs. `body_foresee` checks a
//!    body apart from its query: each query that an evaluation may stand in, the signature, the layout and the value of
//!    a declaration, asks `subject_foresee` first, which notes what is not known yet, and the check goes on as if that
//!    were in error. So what a body needs is what its check asks for, in that order, and no guess. The arguments of an
//!    import, R-229, are constants too: `value_foresee` notes one, where `queries::import_instance` reads the import.
//! 3. `EntryEvaluator::body_look` begins what is noted, looks at the body again and asks its query once nothing is. It
//!    ends an entry that may have no answer, `EntryRefusal`, and with it each that needs it.
//! 4. `EntryEvaluator::circle_meet` ends what needs itself. The query of each member asks `is_circular` and gives what
//!    salsa gives for one.
//! 5. `entry_end` keeps what an entry evaluated by a body came to.
//!
//! What is known lives in the `EntryTable` of the database for one revision. The order in which bodies ask, and on which
//! thread, decides who evaluates an entry and never what it gives.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::panic::resume_unwind;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::{Code, ConstantRun, Functions, Progress, is_beside_others};
use crate::check::{self, CheckedBody, Db, is_clause_circular, is_clause_entry, is_constant, is_signature_of_scalars};
use crate::database::{self as queries, Asked, Declaration, Instance, Kept, declaration_index, instance_index};
use crate::instances::{
    ARGUMENTS_GROWN_MAX, ARGUMENTS_NESTED_MAX, arguments_index, arguments_nest_past, is_written_over,
};
use crate::layout;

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

/// What is evaluated in one revision of a database: entries and constants by their `instance_index`, in `checked` the
/// signatures and the layouts that have all they need and the bodies that do and ask for no entry, and in `circular`
/// the members of circles. `evaluated` counts the entries of all revisions: while they are no more than
/// `ARGUMENTS_GROWN_MAX`, no entry needs more lists than that. `is_circle_met` tells of a circle whose members the table
/// need not know, since salsa met it.
#[derive(Default)]
struct EntriesKept {
    revision: Option<salsa::Revision>,
    known: BTreeMap<u32, KnownEntry>,
    checked: BTreeSet<SubjectKey>,
    circular: BTreeSet<SubjectKey>,
    evaluated: usize,
    is_circle_met: bool,
}

/// What the entries of a database came to, and whether any circle is among them, which each query of a signature, a
/// layout, a body or a value asks first. `is_circle_given_up` never becomes false again, `circle_give_up`.
#[derive(Default)]
pub struct EntryTable {
    kept: Mutex<EntriesKept>,
    has_circles: AtomicBool,
    is_circle_given_up: AtomicBool,
}

/// What a query unwinds with that is given up at a circle. It is no crash and prints nothing.
struct CircleGivenUp;

/// Gives up the query that met a circle of declarations, R-198, while other threads ask beside it. Which errors a circle
/// gives follows from where it is met first and from what is known by then, so one thread meets it, in the program's
/// order and in a database that knows nothing yet, `Loaded::unasked`.
pub(crate) fn circle_give_up(db: Db<'_>) {
    table_with(db, |table| table.is_circle_met = true);
    if is_beside_others() {
        queries::entry_table(db).is_circle_given_up.store(true, Ordering::Relaxed);
        harness::counter!("interpret.given_up", 1);
        resume_unwind(Box::new(CircleGivenUp));
    }
}

/// Whether a query of this revision met a circle.
pub(crate) fn is_circle_met(db: Db<'_>) -> bool {
    table_with(db, |table| table.is_circle_met)
}

/// Whether `circle_give_up` gave up a query of this database or of one of its clones.
pub(crate) fn is_circle_given_up(db: &dyn salsa::Database) -> bool {
    queries::entry_table(db).is_circle_given_up.load(Ordering::Relaxed)
}

impl EntriesKept {
    /// Empties the table of what another revision knew.
    fn revision_set(&mut self, db: Db<'_>) {
        let revision = Some(salsa::plumbing::current_revision(db));
        if self.revision != revision {
            queries::entry_table(db).has_circles.store(false, Ordering::Relaxed);
            self.circular.clear();
            self.known.clear();
            self.checked.clear();
            self.is_circle_met = false;
            self.revision = revision;
        }
    }
}

fn table_with<Answer, Read>(db: Db<'_>, read: Read) -> Answer
where
    Read: FnOnce(&mut EntriesKept) -> Answer,
{
    let mut table = queries::entry_table(db).kept.lock().expect("no thread panics while it holds the table");
    table.revision_set(db);
    read(&mut table)
}

fn known_find(db: Db<'_>, entry: Instance) -> Option<KnownEntry> {
    table_with(db, |table| table.known.get(&instance_index(entry)).cloned())
}

fn known_keep(db: Db<'_>, entry: Instance, known: KnownEntry) {
    if known.refusal.is_some() {
        circle_give_up(db);
    }
    harness::counter!("interpret.entries_evaluated", 1);
    harness::counter!("interpret.entries_refused", u64::from(known.refusal.is_some()));
    let is_counted = usize::from(!entry.arguments(db).is_empty());
    table_with(db, |table| {
        table.evaluated += is_counted;
        table.known.insert(instance_index(entry), known);
    });
}

fn are_many_evaluated(db: Db<'_>) -> bool {
    table_with(db, |table| table.evaluated > ARGUMENTS_GROWN_MAX)
}

// ------------------------------------------------------------------------------------------------- what a body asks

/// What a body is looked at for, outside its query: nothing, since its query checks it, the entries it asks for, or all
/// that it needs evaluated.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
enum Foresees {
    #[default]
    Nothing,
    Entries,
    All,
}

/// The check of a body on a thread: what `body_foresee` looks at it for, and why an entry that it asked for has no
/// answer. `follows_table` tells that what it read followed from `EntryTable`, which another revision knows other things
/// in. Where `reads_as_written`, the names it follows lead through an import with arguments into the file as
/// written, `check::names_as_written`.
#[derive(Clone, Copy, Default)]
pub(crate) struct BodyAsks {
    foresees: Foresees,
    pub(crate) reads_as_written: bool,
    pub(crate) follows_table: bool,
    pub(crate) refusal: Option<EntryRefusal>,
}
const _: () = assert!(size_of::<BodyAsks>() == 4);

impl BodyAsks {
    pub(crate) fn reading_as_written(self, reads_as_written: bool) -> Self {
        Self { reads_as_written, ..self }
    }
}

/// What an evaluator takes: the value of an entry or a constant, the check of a body, which stands on a circle apart
/// from its value, or all that a signature or a declared type's layout needs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Subject {
    Value(Instance),
    Signature(Declaration),
    Layout(Instance),
    Body(Instance),
}
const _: () = assert!(size_of::<Subject>() == 8);

/// A subject's place in an order that a set of them keeps.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum SubjectKey {
    Value(u32),
    Signature(u32),
    Layout(u32),
    Body(u32),
}
const _: () = assert!(size_of::<SubjectKey>() == 8);

impl Subject {
    fn key(self) -> SubjectKey {
        match self {
            Self::Value(instance) => SubjectKey::Value(instance_index(instance)),
            Self::Signature(declaration) => SubjectKey::Signature(declaration_index(declaration)),
            Self::Layout(instance) => SubjectKey::Layout(instance_index(instance)),
            Self::Body(instance) => SubjectKey::Body(instance_index(instance)),
        }
    }

    /// Asks the subject's query. A body that is only looked at for what it needs asks none that is not known yet: it goes
    /// on with the answer of one `in_error`.
    pub(crate) fn query_ask<Answer, Ask>(self, db: Db<'_>, in_error: fn() -> Answer, ask: Ask) -> Asked<Arc<Answer>>
    where
        Ask: FnOnce() -> Kept<Arc<Answer>>,
    {
        if subject_foresee(db, self) { Ok(Arc::new(in_error())) } else { queries::query_read(ask) }
    }

    /// Runs the body of the subject's query. A member of a circle gives `cyclic`, as salsa has it where the circle closes
    /// over queries alone, R-198: one met before, or met by an evaluation within `build`.
    pub(crate) fn query_run<Answer, Build>(self, db: Db<'_>, cyclic: fn() -> Answer, build: Build) -> Kept<Arc<Answer>>
    where
        Build: FnOnce() -> Kept<Arc<Answer>>,
    {
        if is_circular(db, self) {
            return queries::in_revision(Arc::new(cyclic()));
        }
        let asking = Asking::begin(self);
        let kept = build();
        drop(asking);
        if is_circular(db, self) { queries::in_revision(Arc::new(cyclic())) } else { kept }
    }

    /// What is looked at first for what the subject needs: of a value the body that gives it.
    fn looked_at(self) -> Self {
        match self {
            Self::Value(instance) => Self::Body(instance),
            Self::Signature(_) | Self::Layout(_) | Self::Body(_) => self,
        }
    }
}

/// How many evaluations stand in each other on a thread before one takes all that each body needs first. One takes up to
/// 45 KiB of stack in a debug build, where a thread may have 2 MiB.
const EVALUATIONS_NESTED_MAX: u32 = 8;

/// How many may stand there at all: beyond `EVALUATIONS_NESTED_MAX` only a circle through one of those nests another.
const EVALUATIONS_NESTED_END: u32 = 4 * EVALUATIONS_NESTED_MAX;

/// The subjects in evaluation on a thread, each needed by the one before it, with how often each stands there.
#[derive(Default)]
struct InEvaluation {
    subjects: Vec<SubjectKey>,
    counts: BTreeMap<SubjectKey, u32>,
}

impl InEvaluation {
    fn push(&mut self, subject: SubjectKey) {
        self.subjects.push(subject);
        *self.counts.entry(subject).or_default() += 1;
    }

    fn truncate(&mut self, count: usize) {
        for ended in self.subjects.drain(count..) {
            let left = self.counts.get_mut(&ended).expect("each subject is counted");
            *left -= 1;
            if *left == 0 {
                self.counts.remove(&ended);
            }
        }
    }

    fn last_end(&mut self, ended: usize) {
        self.truncate(self.subjects.len() - ended);
    }
}

/// The evaluations on a thread: how many stand in each other, the subjects of them all, and in `asking` those whose
/// queries are under way. `asked` and `wanted` are what the body of `body_foresee` needs, the entries that are known,
/// and all that is not.
#[derive(Default)]
struct ThreadEntries {
    nested: u32,
    asking: Vec<SubjectKey>,
    evaluating: InEvaluation,
    asked: Vec<Instance>,
    wanted: Vec<Subject>,
}

thread_local! {
    static BODY_ASKS: Cell<BodyAsks> = Cell::default();
    static THREAD_ENTRIES: RefCell<ThreadEntries> = RefCell::default();
}

/// Lets a query's own body begin with no entry asked for, and gives back what the body around it had asked.
pub(crate) fn body_asks_set(asks: BodyAsks) -> BodyAsks {
    BODY_ASKS.replace(asks)
}

/// Takes why an entry that the body in check asked for has no answer, which its check keeps itself.
pub(crate) fn refusal_take() -> Option<EntryRefusal> {
    BODY_ASKS.replace(BodyAsks { refusal: None, ..BODY_ASKS.get() }).refusal
}

/// What the body around has asked.
pub(crate) fn body_asks() -> BodyAsks {
    BODY_ASKS.get()
}

/// Notes in the body in check that what it reads follows from what the table knows.
pub(crate) fn table_follow() {
    BODY_ASKS.set(BodyAsks { follows_table: true, ..BODY_ASKS.get() });
}

/// Whether a body on this thread is looked at for all that it needs.
pub(crate) fn is_foreseeing() -> bool {
    BODY_ASKS.get().foresees == Foresees::All
}

/// Notes for a body that is looked at that it needs `subject`; `false` where the asker asks its query: outside such a
/// look, for one that is known, for a declaration of an outlined file, which needs nothing of the program, and for one whose
/// signature needs nothing at all.
fn subject_foresee(db: Db<'_>, subject: Subject) -> bool {
    if !is_foreseeing() {
        return false;
    }
    let is_unneeded = match subject {
        Subject::Value(instance) => known_find(db, instance).is_some(),
        Subject::Signature(declaration) => {
            is_checked(db, subject)
                || queries::is_outlined(db, declaration.file(db))
                || is_signature_of_scalars(db, declaration)
        }
        Subject::Layout(_) | Subject::Body(_) => is_checked(db, subject),
    };
    if !is_unneeded {
        THREAD_ENTRIES.with_borrow_mut(|entries| entries.wanted.push(subject));
    }
    !is_unneeded
}

/// Whether a body that is looked at needs what is not known yet, so that what it read since may be no answer.
pub(crate) fn is_wanting() -> bool {
    is_foreseeing() && THREAD_ENTRIES.with_borrow(|entries| !entries.wanted.is_empty())
}

/// Notes for a body that is looked at that it needs the value of `constant` where that is not known yet.
pub(crate) fn value_foresee(db: Db<'_>, constant: Instance) -> bool {
    subject_foresee(db, Subject::Value(constant))
}

fn is_checked(db: Db<'_>, subject: Subject) -> bool {
    table_with(db, |table| table.checked.contains(&subject.key()))
}

/// An evaluation's place among those that stand in each other on its thread, which it leaves when dropped, also where a
/// phase's end unwinds.
pub(crate) struct NestedEvaluation {
    foresees: Foresees,
    is_outermost: bool,
}

impl NestedEvaluation {
    pub(crate) fn begin() -> Self {
        THREAD_ENTRIES.with_borrow_mut(|entries| {
            entries.nested += 1;
            debug_assert!(
                entries.nested <= EVALUATIONS_NESTED_END,
                "a query asks for what `body_foresee` did not note"
            );
            let are_few = entries.nested < EVALUATIONS_NESTED_MAX;
            Self {
                foresees: if are_few { Foresees::Entries } else { Foresees::All },
                is_outermost: entries.nested == EVALUATIONS_NESTED_MAX,
            }
        })
    }
}

impl Drop for NestedEvaluation {
    fn drop(&mut self) {
        THREAD_ENTRIES.with_borrow_mut(|entries| entries.nested -= 1);
    }
}

/// A subject whose query is under way, or a constant that `constant_order.rs` runs, until this is dropped.
pub(crate) struct Asking {
    around: usize,
}

impl Asking {
    pub(crate) fn begin(subject: Subject) -> Self {
        THREAD_ENTRIES.with_borrow_mut(|entries| {
            entries.asking.push(subject.key());
            Self { around: entries.asking.len() - 1 }
        })
    }
}

impl Drop for Asking {
    fn drop(&mut self) {
        THREAD_ENTRIES.with_borrow_mut(|entries| entries.asking.truncate(self.around));
    }
}

/// Whether a query's `subject` is on a circle that an evaluator met, so that it gives what salsa gives for one, R-198.
pub(crate) fn is_circular(db: Db<'_>, subject: Subject) -> bool {
    let is_circular = queries::entry_table(db).has_circles.load(Ordering::Relaxed)
        && table_with(db, |table| table.circular.contains(&subject.key()));
    if is_circular {
        // No query sees what the evaluator found.
        db.report_untracked_read();
    }
    is_circular
}

/// Evaluates all that a constant needs before its query runs, where others stand around it. `false` where they are few,
/// and its evaluation may nest in them.
pub(crate) fn count_foresee(db: Db<'_>, constant: Instance, nested: &NestedEvaluation) -> bool {
    if known_find(db, constant).is_some() {
        table_follow();
        return true;
    }
    let foresees = nested.foresees == Foresees::All;
    if foresees {
        EntryEvaluator::new(db, nested).evaluate(constant);
    }
    foresees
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
            let around = entries.evaluating.subjects.len();
            entry.into_iter().for_each(|entry| entries.evaluating.push(Subject::Value(entry).key()));
            Self { around, entry }
        })
    }
}

impl Drop for Evaluating {
    fn drop(&mut self) {
        THREAD_ENTRIES.with_borrow_mut(|entries| entries.evaluating.truncate(self.around));
    }
}

fn is_in_evaluation(subject: Subject) -> bool {
    THREAD_ENTRIES.with_borrow(|entries| entries.evaluating.counts.contains_key(&subject.key()))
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
    if BODY_ASKS.get().foresees != Foresees::Nothing {
        let is_known = known.is_some();
        THREAD_ENTRIES.with_borrow_mut(|entries| {
            if is_known { entries.asked.push(entry) } else { entries.wanted.push(Subject::Value(entry)) }
        });
        if !is_known {
            return EntryAnswer::Foreseen;
        }
    } else if known.is_none() && THREAD_ENTRIES.with_borrow(|entries| !entries.evaluating.subjects.is_empty()) {
        known = Some(EntryEvaluator::entry_evaluate(db, entry));
    }
    match known.and_then(|known| known.refusal) {
        Some(refusal) => refuse(db, refusal),
        None => EntryAnswer::Evaluated(Evaluating::begin(Some(entry))),
    }
}

/// Notes in the body in check that an entry has no answer. The table told so, which no query sees. What reads the body
/// of an entry on a circle runs again too: were it verified, the circle would be met from the body and not from there.
fn refuse(db: Db<'_>, refusal: EntryRefusal) -> EntryAnswer {
    db.report_untracked_read();
    let asks = BODY_ASKS.get();
    let follows_table = asks.follows_table || refusal == EntryRefusal::Circular;
    BODY_ASKS.set(BodyAsks { follows_table, refusal: Some(refusal), ..asks });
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

/// What a body needs that no query has checked yet, `wanted` in the order asked: the first is needed in any case, and
/// another one may follow from how the check goes on without those before.
#[derive(Default)]
struct ForeseenBody {
    asked: Vec<Instance>,
    wanted: Vec<Subject>,
    refusal: Option<EntryRefusal>,
    body: Option<CheckedBody>,
}

/// The state of a thread around a body looked at, which it has again when this is dropped.
struct ForeseenCheck {
    asks: BodyAsks,
    asked: Vec<Instance>,
    wanted: Vec<Subject>,
}

impl ForeseenCheck {
    fn begin(foresees: Foresees) -> Self {
        let asks = BODY_ASKS.replace(BodyAsks { foresees, refusal: None, ..BODY_ASKS.get() });
        THREAD_ENTRIES.with_borrow_mut(|entries| Self {
            asks,
            asked: std::mem::take(&mut entries.asked),
            wanted: std::mem::take(&mut entries.wanted),
        })
    }
}

impl Drop for ForeseenCheck {
    fn drop(&mut self) {
        BODY_ASKS.set(BodyAsks { follows_table: BODY_ASKS.get().follows_table, ..self.asks });
        THREAD_ENTRIES.with_borrow_mut(|entries| {
            entries.asked = std::mem::take(&mut self.asked);
            entries.wanted = std::mem::take(&mut self.wanted);
        });
    }
}

/// Checks a body or reads a signature only for what it needs. A form of a later phase ends the check, and the subject's
/// own query meets it again.
fn body_foresee(db: Db<'_>, subject: Subject, foresees: Foresees) -> ForeseenBody {
    harness::counter!("interpret.entries_looked_at", 1);
    let _check = ForeseenCheck::begin(foresees);
    let mut checked = None;
    let _ = queries::supported(|| match subject {
        Subject::Signature(declaration) => drop(queries::declaration_signature_build(db, declaration)),
        Subject::Value(body) | Subject::Body(body) => checked = Some(check::body_build(db, body)),
        Subject::Layout(instance) => drop(layout::declaration_layout_build(db, instance)),
    });
    THREAD_ENTRIES.with_borrow_mut(|entries| ForeseenBody {
        asked: std::mem::take(&mut entries.asked),
        wanted: std::mem::take(&mut entries.wanted),
        refusal: BODY_ASKS.get().refusal,
        body: checked,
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

/// An entry in evaluation, or a constant or a signature that one reads; one that `is_possible` may turn out not to be
/// needed. `looked_at` is the body to look at next, its own or that of a function it calls, which
/// `is_looked_at` where no second look is wanted, and `wanted` what this body needs, the first last, which it needs in
/// any case while `wants_first`. `run` is `None` before all that its own body needs is known, and waits for the constant
/// `needed`. `lists_own` are the lists of arguments, each by its index and in
/// their order, that the body looked at last calls over and that follow from no argument of its own.
struct RunningEntry<'run> {
    subject: Subject,
    is_possible: bool,
    wants_first: bool,
    is_looked_at: bool,
    run: Option<ConstantRun<'run>>,
    looked_at: Option<Subject>,
    wanted: Vec<Subject>,
    lists_own: Vec<u32>,
    needed: Option<Instance>,
    grown: Option<GrownLists>,
}

/// The subjects that wait for one another in `running`, each needed by the one before it. `asking_around` are those whose
/// queries are under way around this evaluator, where it takes all that a body needs: none of these may be asked again.
/// `circular` are the possible subjects that closed a circle, each with the one around it that closed it, `None` for one
/// that needs itself: while that is in evaluation they do so again. All of `running` hold `grown_held` lists.
struct EntryEvaluator<'run> {
    db: Db<'run>,
    foresees: Foresees,
    is_outermost: bool,
    running: Vec<RunningEntry<'run>>,
    asking_around: BTreeSet<SubjectKey>,
    circular: BTreeMap<SubjectKey, Option<Subject>>,
    grown_held: usize,
}

impl<'run> EntryEvaluator<'run> {
    fn new(db: Db<'run>, nested: &NestedEvaluation) -> Self {
        let mut asking_around = BTreeSet::new();
        if nested.foresees == Foresees::All {
            THREAD_ENTRIES.with_borrow(|entries| asking_around.extend(&entries.asking));
        }
        let foresees = nested.foresees;
        let is_outermost = nested.is_outermost;
        Self {
            db,
            foresees,
            is_outermost,
            running: Vec::new(),
            asking_around,
            circular: BTreeMap::new(),
            grown_held: 0,
        }
    }

    fn entry_evaluate(db: Db<'run>, entry: Instance) -> KnownEntry {
        let nested = NestedEvaluation::begin();
        let mut evaluator = Self::new(db, &nested);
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
        let _span = harness::probe!("entries_evaluate");
        table_follow();
        let _evaluating = Evaluating::begin(None);
        self.subject_start(Subject::Value(entry), false);
        while let Some(running) = self.running.last_mut() {
            if let Some(wanted) = running.wanted.pop() {
                let is_possible = !std::mem::take(&mut running.wants_first);
                self.wanted_start(wanted, is_possible);
            } else if let Some(looked_at) = running.looked_at.take() {
                self.body_look(looked_at);
            } else if let Some(needed) = running.needed.take() {
                let code = queries::constant_code(queries::constant_value(self.db, needed));
                self.needed_give(needed, code);
            } else {
                self.last_run_advance();
            }
        }
    }

    /// Whether nothing is left to find of a subject: an entry that a body evaluated has no list, which only counts once
    /// many are evaluated.
    fn is_evaluated(&self, subject: Subject) -> bool {
        match subject {
            Subject::Value(entry) => known_find(self.db, entry)
                .is_some_and(|known| known.refusal.is_some() || known.grown.is_some() || !are_many_evaluated(self.db)),
            Subject::Signature(_) | Subject::Layout(_) | Subject::Body(_) => is_checked(self.db, subject),
        }
    }

    /// Whether a subject is in evaluation, here or around this evaluator.
    fn is_under_way(&self, subject: Subject) -> bool {
        is_in_evaluation(subject) || self.asking_around.contains(&subject.key())
    }

    /// Begins what a body needs. One that would close a circle waits until the body needs it in any case.
    fn wanted_start(&mut self, wanted: Subject, is_possible: bool) {
        let circle = self.circular.get(&wanted.key()).filter(|_| is_possible);
        let is_circular = circle.is_some_and(|circle| circle.is_none_or(|around| self.is_under_way(around)));
        if is_circular || self.is_under_way(wanted) {
            if let Some(asking) = self.running.last_mut() {
                asking.is_looked_at = false;
            }
        } else if !self.is_evaluated(wanted) {
            self.subject_start(wanted, is_possible);
        }
    }

    fn subject_start(&mut self, subject: Subject, is_possible: bool) {
        THREAD_ENTRIES.with_borrow_mut(|entries| entries.evaluating.push(subject.key()));
        self.running.push(RunningEntry {
            subject,
            is_possible,
            wants_first: false,
            is_looked_at: false,
            run: None,
            looked_at: Some(subject.looked_at()),
            wanted: Vec::new(),
            lists_own: Vec::new(),
            needed: None,
            grown: Some(GrownLists::default()),
        });
    }

    /// Looks at what a body needs. Its query runs once all of that is known. A second look, which finds what only the
    /// answers led to, is spared the outermost evaluator that takes all, where no entry is asked for and no circle was
    /// met: there the query itself may nest one more, whose evaluator looks twice.
    fn body_look(&mut self, body: Subject) {
        let is_looked_at = self.running.last_mut().is_some_and(|running| std::mem::take(&mut running.is_looked_at));
        if is_checked(self.db, body) || is_looked_at && self.circular.is_empty() {
            return self.body_ask(body);
        }
        if self.asking_around.contains(&body.key()) {
            return self.circle_meet(body, body);
        }
        let mut foreseen = body_foresee(self.db, body, self.foresees);
        if let Some(refusal) = foreseen.refusal {
            return self.last_end(Some(refusal));
        }
        let asked = foreseen.asked.iter().map(|&asked| Subject::Value(asked));
        let mut wanted: Vec<Subject> = asked.filter(|&asked| !self.is_evaluated(asked)).collect();
        wanted.append(&mut foreseen.wanted);
        self.lists_own_find(body, &foreseen, &wanted);
        let Some(&first) = wanted.first() else {
            if self.grown_add(&foreseen.asked) {
                return self.last_end(Some(EntryRefusal::Count));
            }
            if foreseen.asked.is_empty() && self.foresees == Foresees::All {
                table_with(self.db, |table| table.checked.insert(body.key()));
            }
            return self.body_ask(body);
        };
        if self.is_under_way(first) {
            return self.circle_meet(body, first);
        }
        let is_entry = |wanted: &Subject| matches!(wanted, Subject::Value(entry) if is_clause_entry(self.db, entry.declaration(self.db)));
        let is_looked_at = self.is_outermost && foreseen.asked.is_empty() && !wanted.iter().any(is_entry);
        wanted.reverse();
        let Some(running) = self.running.last_mut() else { return };
        running.wanted = wanted;
        running.wants_first = true;
        running.is_looked_at = is_looked_at;
        running.looked_at = Some(body);
    }

    /// Finds which lists are the body's own, where one that it needs is written over the entry's without being the same.
    fn lists_own_find(&mut self, body: Subject, foreseen: &ForeseenBody, wanted: &[Subject]) {
        let db = self.db;
        let Some(running) = self.running.last_mut() else { return };
        let (Subject::Value(entry), Subject::Body(caller), Some(checked)) = (running.subject, body, &foreseen.body)
        else {
            return;
        };
        running.lists_own.clear();
        let wanted =
            wanted.iter().filter_map(|&wanted| if let Subject::Value(needed) = wanted { Some(needed) } else { None });
        let is_over =
            |needed: Instance| needed.arguments(db) != entry.arguments(db) && is_written_over(db, entry, needed);
        if !foreseen.asked.iter().copied().chain(wanted).any(is_over) {
            return;
        }
        let own = check::callees_own(db, caller, checked);
        let is_own =
            |callee: &Instance| own.binary_search_by_key(&instance_index(*callee), |&own| instance_index(own)).is_ok();
        let lists = |callees: Vec<Instance>| {
            callees.into_iter().map(|callee| arguments_index(db, callee)).collect::<BTreeSet<u32>>()
        };
        let (own, following): (Vec<Instance>, Vec<Instance>) = checked.callees.iter().copied().partition(is_own);
        running.lists_own.extend(lists(own).difference(&lists(following)));
    }

    /// Whether what a running subject needs has arguments that follow from those of the entry it is.
    fn is_grown(&self, asking: &RunningEntry<'_>, needed: Instance) -> bool {
        let Subject::Value(entry) = asking.subject else { return false };
        is_written_over(self.db, entry, needed)
            && asking.lists_own.binary_search(&arguments_index(self.db, needed)).is_err()
    }

    /// Ends each member of the circle that a body closes with `start`, which is in evaluation, unless it is only possibly
    /// one. An entry that needs another one there has no answer, which those between them may still have.
    fn circle_meet(&mut self, body: Subject, start: Subject) {
        if self.possible_drop(start) {
            return;
        }
        if let Subject::Value(entry) = start
            && matches!(body, Subject::Body(_))
            && is_clause_entry(self.db, entry.declaration(self.db))
        {
            return self.last_end(Some(EntryRefusal::Circular));
        }
        let place = self.running.iter().position(|running| running.subject == start);
        if place.is_none() {
            self.asking_circular_keep(start);
        }
        let place = place.unwrap_or(0);
        if let Some(running) = self.running.last_mut() {
            running.looked_at = Some(body);
        }
        for running in &self.running[place..] {
            circular_keep(self.db, running.looked_at.into_iter().chain([running.subject]).map(Subject::key));
        }
        while self.running.len() > place {
            self.last_end(None);
        }
    }

    /// Keeps the members of a circle whose queries are under way around this evaluator, from `start` on.
    fn asking_circular_keep(&self, start: Subject) {
        let members = THREAD_ENTRIES.with_borrow(|entries| {
            let around = entries.asking.iter().position(|&subject| subject == start.key());
            around.map(|place| entries.asking[place..].to_vec()).unwrap_or_default()
        });
        circular_keep(self.db, members.into_iter());
    }

    /// Asks the query of a body, or of a signature, all of whose needs are known.
    fn body_ask(&mut self, body: Subject) {
        let db = self.db;
        let Some(running) = self.running.last_mut() else { return };
        let body = match body {
            Subject::Value(body) | Subject::Body(body) => body,
            Subject::Signature(declaration) => {
                // A form of a later phase is the asking body's to meet.
                let _ = queries::signature_kept(db, declaration);
                return self.last_end(None);
            }
            Subject::Layout(instance) => {
                queries::declaration_layout(db, instance);
                return self.last_end(None);
            }
        };
        if running.run.is_some() {
            return self.needed_give(body, queries::function_bytecode(db, body));
        }
        // An untyped number that stands as a count has its value in its signature.
        if !is_constant(db, body.declaration(db)) {
            return self.last_end(None);
        }
        running.run = Some(queries::constant_run(db, &Unevaluated, body));
    }

    /// Adds the lists of the entries that the last one needs to its own, and tells whether they are too many.
    fn grown_add(&mut self, asked: &[Instance]) -> bool {
        let Some(running) = self.running.last() else { return false };
        let asked: Vec<Instance> = asked.iter().copied().filter(|&needed| self.is_grown(running, needed)).collect();
        let Some(running) = self.running.last_mut() else { return false };
        self.grown_held -= grown_count(&running.grown);
        for needed in asked {
            let lists = known_find(self.db, needed).and_then(|known| known.grown);
            let own: GrownLists = Arc::new([arguments_index(self.db, needed)]);
            running.grown = running.grown.take().zip(lists).map(|(grown, lists)| {
                let with_lists = lists_join(&grown, &lists);
                lists_join(&with_lists, &own)
            });
        }
        let count = grown_count(&running.grown);
        self.grown_held += count;
        count > ARGUMENTS_GROWN_MAX
    }

    fn last_run_advance(&mut self) {
        let Some(running) = self.running.last_mut() else { return };
        let asking = running.subject;
        let Some(run) = &mut running.run else { return };
        let Progress::Suspended(needed) = run.advance() else { return self.last_end(None) };
        if !is_constant(self.db, needed.declaration(self.db)) {
            running.looked_at = Some(Subject::Body(needed));
            return;
        }
        if self.asking_around.contains(&Subject::Value(needed).key()) {
            running.looked_at = Some(Subject::Value(needed));
            return;
        }
        if is_in_evaluation(Subject::Value(needed)) {
            if self.is_looked_at_since(needed) {
                return self.circle_meet(asking, Subject::Value(needed));
            }
            if !self.possible_drop(Subject::Value(needed)) {
                circle_give_up(self.db);
                // The constant's own error, R-198.
                self.needed_give(needed, Code::Broken);
            }
            return;
        }
        running.needed = Some(needed);
        if known_find(self.db, needed).is_none() {
            self.subject_start(Subject::Value(needed), false);
        }
    }

    /// Whether the check of a body is among what needs the last one, from the evaluation of `constant` on: the circle then
    /// closes over that body's query and not over values alone.
    fn is_looked_at_since(&self, constant: Instance) -> bool {
        let place = self.running.iter().position(|running| running.subject == Subject::Value(constant));
        self.running[place.unwrap_or(0)..].iter().any(|running| running.run.is_none())
    }

    fn needed_give(&mut self, needed: Instance, code: Code) {
        if let Some(run) = self.running.last_mut().and_then(|running| running.run.as_mut()) {
            run.needed_give(needed, code);
        }
    }

    /// Ends the last subject, and with it one that needs it whose arguments have grown too often.
    fn last_end(&mut self, refusal: Option<EntryRefusal>) {
        let Some(ended) = self.running.pop() else { return };
        self.grown_held -= grown_count(&ended.grown);
        THREAD_ENTRIES.with_borrow_mut(|entries| entries.evaluating.last_end(1));
        let entry = match ended.subject {
            Subject::Value(entry) => entry,
            Subject::Signature(_) | Subject::Layout(_) | Subject::Body(_) => {
                table_with(self.db, |table| table.checked.insert(ended.subject.key()));
                return;
            }
        };
        known_keep(self.db, entry, KnownEntry { refusal, grown: ended.grown });
        let Some(asking) = self.running.last_mut().filter(|_| !ended.is_possible) else { return };
        // The one that needs it looks at its body again, which tells whether the refusal is its own too.
        if refusal.is_some() {
            asking.wanted.clear();
            asking.is_looked_at = false;
            return;
        }
        self.grown_add(&[entry]);
        if self.grown_held > ARGUMENTS_GROWN_MAX {
            self.grown_past_max_end();
        }
    }

    /// Ends the last entry whose own needs so far are too many lists of arguments, before all of them are evaluated.
    /// Those above it are left as if nobody had asked for them.
    fn grown_past_max_end(&mut self) {
        let mut all = GrownLists::default();
        for place in (0..self.running.len()).rev() {
            let running = &self.running[place];
            let is_carried = match self.running.get(place + 1).map(|needed| needed.subject) {
                Some(Subject::Value(needed)) => self.is_grown(running, needed),
                Some(_) => false,
                None => true,
            };
            let Some(grown) = running.grown.as_ref().filter(|_| is_carried) else { return };
            all = lists_join(&all, grown);
            if all.len() > ARGUMENTS_GROWN_MAX {
                self.running_truncate(place + 1);
                return self.last_end(Some(EntryRefusal::Count));
            }
        }
    }

    /// Drops the first subject after `circle` that is only possibly needed, or else the first of all, with all that it
    /// needs so far, where there is one: a circle through it is none before what needs it needs it in any case.
    fn possible_drop(&mut self, circle: Subject) -> bool {
        let after = self.running.iter().position(|running| running.subject == circle).map_or(0, |place| place + 1);
        let possible = |running: &RunningEntry<'_>| running.is_possible;
        let within = self.running[after..].iter().position(possible).map(|place| after + place);
        let Some(place) = within.or_else(|| self.running.iter().position(possible)) else { return false };
        let dropped = self.running[place].subject;
        self.running_truncate(place);
        self.circular.insert(dropped.key(), Some(circle).filter(|&circle| self.is_under_way(circle)));
        true
    }

    fn running_truncate(&mut self, count: usize) {
        let ended = self.running.drain(count..);
        let (ended_count, lists) = (ended.len(), ended.map(|running| grown_count(&running.grown)).sum::<usize>());
        self.grown_held -= lists;
        THREAD_ENTRIES.with_borrow_mut(|entries| entries.evaluating.last_end(ended_count));
    }
}

/// Keeps the members of a circle, so that the query of each gives what stands for one.
fn circular_keep<Members>(db: Db<'_>, members: Members)
where
    Members: Iterator<Item = SubjectKey>,
{
    circle_give_up(db);
    table_with(db, |table| table.circular.extend(members));
    queries::entry_table(db).has_circles.store(true, Ordering::Relaxed);
}

fn grown_count(grown: &Option<GrownLists>) -> usize {
    grown.as_ref().map_or(0, |lists| lists.len())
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
