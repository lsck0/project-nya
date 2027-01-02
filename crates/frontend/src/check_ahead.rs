//! The check ahead of the walk: what a check of the program reads, asked on every thread before one thread reads it in
//! order, COMPILER_SPEC, Checking on all threads. In: a loaded program. Out: nothing but answers that salsa keeps, so
//! it changes how long the check takes and never what it says.
//!
//! 1. `scopes_ask` asks this thread for the scopes under arguments that the program holds, and `files_ask` asks each
//!    file for its scope and lists the declarations to check.
//! 2. `declarations_ask` asks each declaration for its signature, its clause and its body, and collects the instances
//!    that the bodies call.
//! 3. `instances_ask` asks each of those for its body, wave after wave, until a wave calls none that is new or its
//!    instances multiply, so that they may have no end.
//! 4. `tagged_ask` asks the files for the tags that the constants met list, and `constants_ask` asks those constants for
//!    their values, level after level, each constant after those it reads.
//!    `given_up_ask` asks this thread alone for those given up, since one evaluation at most may be large at a time.
//! 5. The walk: `Database::outlined_reads_find` reads the whole program on this thread, in the order of its files, and
//!    finds the answers ready.
//! 6. A walk that passed over a form of a later phase, a call too deep among them, runs again with the names it noted
//!    forgotten and nothing asked ahead, since the steps above may have read what the walk did not reach.
//!
//! Whatever stops a question ahead is dropped: the walk or the report of a file meets it again, at its place. One that
//! meets a circle of declarations ends all of this after step 4, or after `scopes_ask` where the scopes have no end,
//! `Database::is_circle_given_up`: the caller checks the program in a database that knows nothing of it.

use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::{Arc, Mutex};

use harness::jobs::{BatchItems, Claims, Executor, batch_run, item_count, lock};
use harness::log::Level;
use harness::meter::{Owner, owner_enter};

use crate::check::{self, INSTANCE_DEPTH_MAX, Type};
use crate::constant_order::{ConstantLevels, constants_by_level};
use crate::database::{
    self as queries, Database, Instance, SourceFile, instance_index, panic_is_echo, salsa_ask, supported,
};
use crate::instances::arguments_index;
use crate::interpret::{EvaluationGivenUp, LargePermit};
use crate::meta::TagTypeRow;
use crate::summary::{DeclarationKind, FilePart, declarations_visit};

/// The declarations or instances a worker claims at once: a body takes tens of microseconds to check, a claim one
/// atomic addition.
const RANGE_BODIES: u32 = 16;

/// The files a worker claims at once: one lists all the declarations of a file.
const RANGE_FILES: u32 = 1;

/// The constants a worker claims at once: evaluating one takes from a microsecond to the whole of a build.
const RANGE_CONSTANTS: u32 = 1;

/// How many lists of arguments a wave may be over whatever the program is.
const LISTS_FEW: usize = 16;

/// How many more it may be over for each list of the first wave, which the bodies of the program write out: what a
/// generic function calls is mostly over its own arguments, so that lists add up and do not multiply.
const LISTS_PER_FIRST_MAX: usize = 4;

/// The items each list of a worker has room for before it grows: most programs name fewer to one thread.
const WORKER_LIST_ITEMS: usize = 1024;

/// A declaration to ask ahead. One that is bodiless has a body to check only where its signature needs itself. From the
/// body of one that is walked the walk goes on to the instances that it calls. One that is folded has chains, which the
/// walk folds whether or not a body gets to them.
#[derive(Clone, Copy)]
struct DeclarationAhead {
    instance: Instance,
    is_bodiless: bool,
    is_walked: bool,
    is_folded: bool,
}

const _: () = assert!(size_of::<DeclarationAhead>() == 8);

/// Asks all that a check of the program reads. Without an executor that varies the order there is nothing to gain, and
/// the walk is left to the first report that needs it. A database whose query met a circle is of no more use.
pub fn program_check_ahead(database: &mut Database, executor: &dyn Executor) {
    if !executor.varies_order() {
        return;
    }
    let _owner = owner_enter(Owner::Check);
    let _span = harness::probe!("check_ahead", database.files().len() as u64);
    let Unanswered { has_crashed, given_up } = AskedAhead::new(database, executor).program_ask();
    if database.is_circle_given_up() {
        return;
    }
    if has_crashed || !given_up.is_empty() {
        // A query that crashed gives its later askers only an echo until the next revision.
        database.revision_begin();
    }
    given_up_ask(database, &given_up);
    if !database.files().iter().any(|&file| database.is_outlined(file)) {
        return;
    }
    if !walk_ends(database) {
        database.names_round_begin();
        walk_ends(database);
    }
}

/// What the questions ahead left without an answer: whether one crashed, and the constants whose evaluation was given up
/// or needs one that was, each after those it reads.
struct Unanswered {
    has_crashed: bool,
    given_up: Vec<Instance>,
}

/// Asks for the constants given up on this thread, where no other evaluates.
fn given_up_ask(database: &mut Database, given_up: &[Instance]) {
    if given_up.is_empty() {
        return;
    }
    let _span = harness::probe!("check_ahead.given_up", given_up.len() as u64);
    let ask = || given_up.iter().for_each(|&constant| constant_ask(database, constant));
    if catch_unwind(AssertUnwindSafe(ask)).is_err() {
        database.revision_begin();
    }
}

/// Reads the program on this thread. Whether the walk read all of it, a crash apart, which the report of the file it
/// belongs to meets again.
fn walk_ends(database: &mut Database) -> bool {
    let _span = harness::probe!("check_ahead.walk");
    match catch_unwind(AssertUnwindSafe(|| database.outlined_reads_find())) {
        Ok(form_passed) => form_passed.is_none(),
        Err(_) => {
            database.revision_begin();
            true
        }
    }
}

/// The steps before the walk. `known` holds each instance asked for or about to be, in the order of their numbers, and
/// `constants` those that the bodies are or read, some more than once. A thread takes one of the `workers` for each
/// step it joins, so that no step makes them anew; all of them go with this, before the walk.
struct AskedAhead<'run> {
    database: &'run Database,
    executor: &'run dyn Executor,
    workers: Arc<Mutex<Vec<AheadWorker>>>,
    permit: LargePermit,
    known: Vec<Instance>,
    constants: Vec<Instance>,
    unanswered: Unanswered,
}

/// What one thread asks with, and what it found for the next step: the declarations of files, and of what the bodies
/// name the constants and the instances that nothing but a call asks for, which are those with arguments and the
/// functions of outlined files. In step 4 `constants` holds those given up.
struct AheadWorker {
    database: Database,
    declarations: Vec<DeclarationAhead>,
    instances: Vec<Instance>,
    constants: Vec<Instance>,
}

const _: () = assert!(size_of::<AheadWorker>() == 224);

impl<'run> AskedAhead<'run> {
    fn new(database: &'run Database, executor: &'run dyn Executor) -> Self {
        let worker_new = |_| AheadWorker {
            database: database.clone(),
            declarations: Vec::with_capacity(WORKER_LIST_ITEMS),
            instances: Vec::with_capacity(WORKER_LIST_ITEMS),
            constants: Vec::with_capacity(WORKER_LIST_ITEMS),
        };
        let workers = Arc::new(Mutex::new((0..executor.thread_count()).map(worker_new).collect()));
        Self {
            database,
            executor,
            workers,
            permit: LargePermit::default(),
            known: Vec::new(),
            constants: Vec::new(),
            unanswered: Unanswered { has_crashed: false, given_up: Vec::new() },
        }
    }

    fn program_ask(mut self) -> Unanswered {
        self.scopes_ask();
        if self.database.is_circle_given_up() {
            return self.unanswered;
        }
        let declarations = self.files_ask();
        let declaration_count = declarations.len() as u64;
        let mut wave = self.declarations_ask(declarations);
        // Where instances multiply, each wave holds twice those of the one before or more. The walk alone finds where
        // they end, R-311.
        let lists_max = LISTS_FEW + LISTS_PER_FIRST_MAX * lists_count(self.database, &wave);
        let mut depth = 1;
        while !wave.is_empty() && depth <= INSTANCE_DEPTH_MAX && lists_count(self.database, &wave) <= lists_max {
            wave = self.instances_ask(wave);
            depth += 1;
        }
        self.tagged_ask();
        self.constants_ask();
        harness::log!(Level::Debug, "check_ahead", declaration_count, self.known.len() as u64);
        self.unanswered
    }

    /// Finds the scopes under arguments in the order of the program before any thread asks for what stands in one, so that
    /// imports without an end are found by the first of them and not followed on every thread at once.
    fn scopes_ask(&mut self) {
        let _permit = self.permit.thread_enter();
        let ask = || queries::program_gives_arguments(self.database).then(|| queries::program_scopes(self.database));
        self.unanswered.has_crashed |= catch_unwind(AssertUnwindSafe(ask)).is_err();
    }

    fn files_ask(&mut self) -> Vec<DeclarationAhead> {
        let files: Arc<[SourceFile]> = self.database.files().into();
        self.each_ask(BatchItems::stateless(item_count(&files), RANGE_FILES), move |worker, index| {
            worker.file_ask(files[index as usize]);
        });
        let mut workers = lock(&self.workers);
        let mut declarations = Vec::with_capacity(workers.iter().map(|worker| worker.declarations.len()).sum());
        workers.iter_mut().for_each(|worker| declarations.append(&mut worker.declarations));
        declarations
    }

    /// The new instances that the declarations' bodies call.
    fn declarations_ask(&mut self, declarations: Vec<DeclarationAhead>) -> Vec<Instance> {
        let _span = harness::probe!("check_ahead.declarations", declarations.len() as u64);
        self.each_ask(BatchItems::stateless(item_count(&declarations), RANGE_BODIES), move |worker, index| {
            worker.declaration_ask(declarations[index as usize]);
        });
        self.named_take()
    }

    /// The new instances that those of a wave call.
    fn instances_ask(&mut self, wave: Vec<Instance>) -> Vec<Instance> {
        let _span = harness::probe!("check_ahead.instances", wave.len() as u64);
        self.each_ask(BatchItems::stateless(item_count(&wave), RANGE_BODIES), move |worker, index| {
            worker.instance_ask(wave[index as usize]);
        });
        self.named_take()
    }

    /// Takes what the workers named: keeps the constants, and gives the instances that were not named before.
    fn named_take(&mut self) -> Vec<Instance> {
        let mut workers = lock(&self.workers);
        let mut wave = Vec::with_capacity(workers.iter().map(|worker| worker.instances.len()).sum());
        self.constants.reserve(workers.iter().map(|worker| worker.constants.len()).sum());
        for worker in workers.iter_mut() {
            wave.append(&mut worker.instances);
            self.constants.append(&mut worker.constants);
        }
        instances_dedup(&mut wave);
        wave.retain(|instance| {
            self.known.binary_search_by_key(&instance_index(*instance), |&known| instance_index(known)).is_err()
        });
        self.known.extend_from_slice(&wave);
        // Two runs in order, which this sort merges in one pass.
        self.known.sort_by_key(|&instance| instance_index(instance));
        wave
    }

    /// Asks each file for its tags, and each that has one of a type whose set the program reads for the declarations
    /// with it, `meta.tagged`, R-175.
    fn tagged_ask(&mut self) {
        let sets =
            self.constants.iter().filter(|set| check::is_tagged_set(self.database, set.declaration(self.database)));
        let listed: Vec<Type> = sets.map(|set| set.arguments(self.database)[0]).collect();
        if listed.is_empty() {
            return;
        }
        let _span = harness::probe!("check_ahead.tagged", listed.len() as u64);
        let files: Arc<[SourceFile]> = check::scopes_all(self.database).into();
        self.each_ask(BatchItems::stateless(item_count(&files), RANGE_FILES), move |worker, index| {
            let _ = supported(|| queries::scope_tagged(&worker.database, files[index as usize]));
        });
        let asked = catch_unwind(AssertUnwindSafe(|| supported(|| queries::tag_types(self.database))));
        let Ok(tag_types) = asked else {
            self.unanswered.has_crashed = true;
            return;
        };
        let Ok(tag_types) = tag_types else { return };
        let rows: Vec<TagTypeRow> = tag_types.iter().copied().filter(|row| listed.contains(&row.tag_type)).collect();
        self.each_ask(BatchItems::stateless(item_count(&rows), RANGE_FILES), move |worker, index| {
            let TagTypeRow { tag_type, file } = rows[index as usize];
            let _ = supported(|| queries::file_tagged(&worker.database, file, tag_type));
        });
    }

    /// Asks the constants of each level for their values, once those of the level before have theirs. The search for the
    /// levels reads bodies that were asked for.
    fn constants_ask(&mut self) {
        let mut constants = std::mem::take(&mut self.constants);
        instances_dedup(&mut constants);
        let _span = harness::probe!("check_ahead.constants", constants.len() as u64);
        let _permit = self.permit.thread_enter();
        let searched = catch_unwind(AssertUnwindSafe(|| supported(|| constants_by_level(self.database, &constants))));
        let Ok(levels) = searched else {
            self.unanswered.has_crashed = true;
            return;
        };
        let Ok(ConstantLevels { constants, level_ends }) = levels else { return };
        let constants: Arc<[Instance]> = constants.into();
        let mut start = 0;
        for end in level_ends {
            self.level_ask(&constants, start..end);
            start = end;
        }
    }

    /// Asks the constants of one level, a range of `constants`, for their values.
    fn level_ask(&mut self, constants: &Arc<[Instance]>, level: Range<u32>) {
        // A long chain has a level for each of its constants, and no batch is made for one.
        if level.len() == 1 {
            let constant = constants[level.start as usize];
            match constant_ask_ahead(self.database, constant) {
                Ok(true) => {}
                Ok(false) => self.unanswered.given_up.push(constant),
                Err(_) => self.unanswered.has_crashed = true,
            }
            return;
        }
        let constants = constants.clone();
        let items = BatchItems::stateless(level.end - level.start, RANGE_CONSTANTS);
        self.each_ask(items, move |worker, index| {
            let constant = constants[(level.start + index) as usize];
            match constant_ask_ahead(&worker.database, constant) {
                Ok(true) => {}
                Ok(false) => worker.constants.push(constant),
                Err(payload) => resume_unwind(payload),
            }
        });
        let mut workers = lock(&self.workers);
        workers.iter_mut().for_each(|worker| self.unanswered.given_up.append(&mut worker.constants));
    }

    /// Runs `ask` for each item, on as many threads as there are workers.
    fn each_ask<Ask>(&mut self, items: BatchItems<()>, ask: Ask)
    where
        Ask: Fn(&mut AheadWorker, u32) + Send + Sync + 'static,
    {
        let (workers, permit) = (self.workers.clone(), self.permit.clone());
        let work = move |(): (), claims: &mut Claims<'_, ()>| {
            let Some(mut worker) = lock(&workers).pop() else { return };
            let _permit = permit.thread_enter();
            while let Some(range) = claims.next_range() {
                for index in range {
                    claims.item(index, || ask(&mut worker, index));
                }
            }
            lock(&workers).push(worker);
        };
        self.unanswered.has_crashed |= !batch_run(self.executor, items, work).panics().is_empty();
    }
}

/// Over how many lists of arguments a wave's instances are.
fn lists_count(database: &Database, wave: &[Instance]) -> usize {
    let mut lists: Vec<u32> = wave.iter().map(|&instance| arguments_index(database, instance)).collect();
    lists.sort_unstable();
    lists.dedup();
    lists.len()
}

fn constant_ask(database: &Database, constant: Instance) {
    let _ = salsa_ask(|| queries::constant_value_or_phase(database, constant));
}

/// `constant_ask`, and whether it ended: not one whose evaluation, or that of a constant it reads, was given up. A crash
/// gives its payload.
fn constant_ask_ahead(database: &Database, constant: Instance) -> std::thread::Result<bool> {
    match catch_unwind(AssertUnwindSafe(|| constant_ask(database, constant))) {
        Ok(()) => Ok(true),
        Err(payload) if payload.is::<EvaluationGivenUp>() || panic_is_echo(payload.as_ref()) => Ok(false),
        Err(payload) => Err(payload),
    }
}

/// Puts instances in one order, by their numbers, which differ from run to run, and leaves each once.
fn instances_dedup(instances: &mut Vec<Instance>) {
    instances.sort_unstable_by_key(|&instance| instance_index(instance));
    instances.dedup();
}

impl AheadWorker {
    /// Asks what the walk asks of a file itself, and lists its declarations. Of an outlined file, whose names are checked
    /// only where the program reads them, that is no more than the names its marks declare.
    fn file_ask(&mut self, file: SourceFile) {
        let _ = supported(|| match queries::file_outline(&self.database, file) {
            Some(outline) => {
                for &index in &outline.marked {
                    let key = outline.entries[index as usize].key;
                    salsa_ask(|| queries::outline_named(&self.database, file, key));
                }
            }
            None => self.file_declarations(file),
        });
    }

    /// Lists the declarations of a file read whole, whose scope is asked for first.
    fn file_declarations(&mut self, file: SourceFile) {
        let Self { database, declarations, .. } = self;
        // A form in the file's scope stops none of its declarations.
        let _ = supported(|| queries::scope_diagnostics(database, file).len());
        let is_broken = check::file_broken(database, file);
        declarations_visit(database, FilePart { file, range: [0, u32::MAX] }, |placed| {
            declarations.push(DeclarationAhead {
                instance: Instance::of(database, placed.declaration),
                is_bodiless: placed.is_bodiless,
                is_walked: match placed.kind {
                    DeclarationKind::Function | DeclarationKind::Constant | DeclarationKind::Alias => !is_broken,
                    DeclarationKind::Type
                    | DeclarationKind::Import
                    | DeclarationKind::Tag
                    | DeclarationKind::Clause => false,
                },
                is_folded: placed.has_chains && !is_broken,
            });
        });
    }

    /// Asks a declaration for its chains, its signature, its clause and its body, and lists what that names.
    fn declaration_ask(&mut self, ahead: DeclarationAhead) {
        let database = &self.database;
        let declaration = ahead.instance.declaration(database);
        if ahead.is_folded {
            let _ = supported(|| queries::expression_fold(database, declaration));
        }
        let Ok(signature) = queries::signature_kept(database, declaration) else { return };
        let _ = supported(|| check::clause_diagnostics(database, &signature).len());
        if ahead.is_walked {
            if check::is_constant(database, declaration) {
                self.constants.push(ahead.instance);
            }
            self.instance_ask(ahead.instance);
        } else if !ahead.is_bodiless || signature.is_cyclic {
            let _ = salsa_ask(|| queries::body_check_or_phase(database, ahead.instance));
        }
    }

    /// Asks an instance for its body and lists what that names.
    fn instance_ask(&mut self, instance: Instance) {
        let database = &self.database;
        let Ok(body) = queries::reached_body(database, instance) else { return };
        for &callee in &body.callees {
            let declaration = callee.declaration(database);
            if !callee.arguments(database).is_empty() || queries::is_outlined(database, declaration.file(database)) {
                self.instances.push(callee);
            }
            if check::is_constant(database, declaration) {
                self.constants.push(callee);
            }
        }
    }
}
