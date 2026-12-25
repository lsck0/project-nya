//! The check ahead of the walk: what a check of the program reads, asked on every thread before one thread reads it in
//! order, COMPILER_SPEC, Checking on all threads. In: a loaded program. Out: nothing but answers that salsa keeps, so
//! it changes how long the check takes and never what it says.
//!
//! 1. `files_ask` asks each file for its scope and lists the declarations to check.
//! 2. `declarations_ask` asks each declaration for its signature, its clause and its body, and collects the instances
//!    that the bodies call.
//! 3. `instances_ask` asks each of those for its body, wave after wave, until a wave calls none that is new.
//! 4. `constants_ask` asks the constants met for their values, level after level, each constant after those it reads.
//! 5. The walk: `Database::outlined_reads_find` reads the whole program on this thread, in the order of its files, and
//!    finds the answers ready.
//! 6. A walk that passed over a form of a later phase, a call too deep among them, runs again with the names it noted
//!    forgotten and nothing asked ahead, since the steps above may have read what the walk did not reach.
//!
//! Whatever stops a question ahead is dropped: the walk or the report of a file meets it again, at its place.

use std::collections::BTreeSet;
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, PoisonError};

use harness::jobs::{Claims, Executor, Mapped, batch_run, batch_worker_count};

use crate::check::{self, INSTANCE_DEPTH_MAX};
use crate::constant_order::{ConstantLevels, constants_by_level};
use crate::database::{self as queries, Database, Instance, PlacedDeclaration, SourceFile, instance_index, supported};
use crate::summary::DeclarationKind;

/// The declarations or instances a worker claims at once: a body takes tens of microseconds to check, a claim one
/// atomic addition.
const RANGE_ITEMS: u32 = 16;

/// The constants a worker claims at once: evaluating one takes from a microsecond to the whole of a build.
const RANGE_CONSTANTS: u32 = 1;

/// A declaration to ask ahead.
#[derive(Clone, Copy)]
struct DeclarationAhead {
    instance: Instance,
    /// Whether it has no body of its own, so that only a signature that needs itself has one to check.
    is_bodiless: bool,
    /// Whether the walk goes on from its body to the instances that it calls.
    is_walked: bool,
}

const _: () = assert!(size_of::<DeclarationAhead>() == 8);

/// Asks all that a check of the program reads. Without an executor that varies the order there is nothing to gain, and
/// the walk is left to the first report that needs it.
pub fn program_check_ahead(database: &mut Database, executor: &dyn Executor) {
    if !executor.varies_order() {
        return;
    }
    let _span = harness::probe!("check_ahead", database.files().len() as u64);
    let asked = AskedAhead::program_ask(database, executor);
    if asked.has_crashed {
        // A query that crashed gives its later askers only an echo until the next revision.
        database.revision_begin();
    }
    if !database.files().iter().any(|&file| database.is_outlined(file)) {
        return;
    }
    if !walk_ends(database) {
        database.names_round_begin();
        walk_ends(database);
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

/// The steps before the walk.
struct AskedAhead {
    /// The instances asked for or about to be, by index.
    known: BTreeSet<u32>,
    /// The constants that the bodies are or read, some more than once.
    constants: Vec<Instance>,
    has_crashed: bool,
}

/// What the bodies that a worker asked for name.
#[derive(Default)]
struct Named {
    /// The instances that nothing but a call asks for: those with arguments and the functions of outlined files.
    instances: Vec<Instance>,
    constants: Vec<Instance>,
}

impl AskedAhead {
    fn program_ask(database: &Database, executor: &dyn Executor) -> Self {
        let mut asked = Self { known: BTreeSet::new(), constants: Vec::new(), has_crashed: false };
        let declarations = asked.files_ask(database, executor);
        let mut wave = asked.declarations_ask(database, executor, declarations);
        let mut depth = 1;
        while !wave.is_empty() && depth <= INSTANCE_DEPTH_MAX {
            wave = asked.instances_ask(database, executor, wave, depth);
            depth += 1;
        }
        asked.constants_ask(database, executor);
        asked
    }

    fn files_ask(&mut self, database: &Database, executor: &dyn Executor) -> Vec<DeclarationAhead> {
        let files: Arc<[SourceFile]> = database.files().into();
        let count = files.len() as u32;
        let states = vec![database.clone(); batch_worker_count(executor, count, 1)];
        let work = move |database: Database, claims: &mut Claims<'_, Vec<DeclarationAhead>>| {
            while let Some(range) = claims.next_range() {
                for index in range {
                    claims.item(index, || file_ask(&database, files[index as usize]));
                }
            }
        };
        let asked = batch_run(executor, states, count, 1, work);
        self.has_crashed |= !asked.panics().is_empty();
        asked.results().filter_map(Result::ok).flatten().collect()
    }

    /// The new instances that the declarations' bodies call.
    fn declarations_ask(
        &mut self,
        database: &Database,
        executor: &dyn Executor,
        declarations: Vec<DeclarationAhead>,
    ) -> Vec<Instance> {
        let _span = harness::probe!("check_ahead.declarations", declarations.len() as u64);
        let count = declarations.len() as u32;
        let ask = move |database: &Database, index: u32, named: &mut Named| {
            declaration_ask(database, declarations[index as usize], named);
        };
        self.bodies_ask(database, executor, count, ask)
    }

    /// The new instances that those of a wave call, all of them `depth` calls deep.
    fn instances_ask(
        &mut self,
        database: &Database,
        executor: &dyn Executor,
        wave: Vec<Instance>,
        depth: usize,
    ) -> Vec<Instance> {
        let _span = harness::probe!("check_ahead.instances", wave.len() as u64);
        let count = wave.len() as u32;
        let ask = move |database: &Database, index: u32, named: &mut Named| {
            instance_ask(database, wave[index as usize], depth, named);
        };
        self.bodies_ask(database, executor, count, ask)
    }

    /// Runs `ask` for each index, on clones of the database that are all dropped once it returns, and gives the
    /// instances that the bodies call and none called before.
    fn bodies_ask<Ask>(&mut self, database: &Database, executor: &dyn Executor, count: u32, ask: Ask) -> Vec<Instance>
    where
        Ask: Fn(&Database, u32, &mut Named) + Send + Sync + 'static,
    {
        let states = vec![database.clone(); batch_worker_count(executor, count, RANGE_ITEMS)];
        let named_by_all: Arc<Mutex<Named>> = Arc::default();
        let named_kept = named_by_all.clone();
        let work = move |database: Database, claims: &mut Claims<'_, ()>| {
            let mut named = Named::default();
            while let Some(range) = claims.next_range() {
                for index in range {
                    claims.item(index, || ask(&database, index, &mut named));
                }
            }
            instances_dedup(&mut named.instances);
            instances_dedup(&mut named.constants);
            let mut kept = named_kept.lock().unwrap_or_else(PoisonError::into_inner);
            kept.instances.append(&mut named.instances);
            kept.constants.append(&mut named.constants);
        };
        let asked: Mapped<()> = batch_run(executor, states, count, RANGE_ITEMS, work);
        self.has_crashed |= !asked.panics().is_empty();
        let mut named = named_by_all.lock().unwrap_or_else(PoisonError::into_inner);
        self.constants.append(&mut named.constants);
        let mut wave = std::mem::take(&mut named.instances);
        instances_dedup(&mut wave);
        wave.retain(|&instance| self.known.insert(instance_index(instance)));
        wave
    }

    /// Asks the constants of each level for their values, once those of the level before have theirs. The search for the
    /// levels reads bodies that were asked for.
    fn constants_ask(&mut self, database: &Database, executor: &dyn Executor) {
        let mut constants = std::mem::take(&mut self.constants);
        instances_dedup(&mut constants);
        let _span = harness::probe!("check_ahead.constants", constants.len() as u64);
        let searched = catch_unwind(AssertUnwindSafe(|| supported(|| constants_by_level(database, &constants))));
        let Ok(levels) = searched else {
            self.has_crashed = true;
            return;
        };
        let Ok(ConstantLevels { constants, level_ends }) = levels else { return };
        let constants: Arc<[Instance]> = constants.into();
        let mut start = 0;
        for end in level_ends {
            self.level_ask(database, executor, &constants, start..end);
            start = end;
        }
    }

    /// Asks the constants of one level, a range of `constants`, for their values.
    fn level_ask(
        &mut self,
        database: &Database,
        executor: &dyn Executor,
        constants: &Arc<[Instance]>,
        level: Range<u32>,
    ) {
        let constant_ask = |database: &Database, constant| {
            let _ = queries::constant_value_or_phase(database, constant);
        };
        // A long chain has a level for each of its constants, and no batch is made for one.
        if level.len() == 1 {
            let constant = constants[level.start as usize];
            self.has_crashed |= catch_unwind(AssertUnwindSafe(|| constant_ask(database, constant))).is_err();
            return;
        }
        let count = level.len() as u32;
        let states = vec![database.clone(); batch_worker_count(executor, count, RANGE_CONSTANTS)];
        let constants = constants.clone();
        let work = move |database: Database, claims: &mut Claims<'_, ()>| {
            while let Some(range) = claims.next_range() {
                for index in range {
                    let constant = constants[(level.start + index) as usize];
                    claims.item(index, || constant_ask(&database, constant));
                }
            }
        };
        self.has_crashed |= !batch_run(executor, states, count, RANGE_CONSTANTS, work).panics().is_empty();
    }
}

/// Puts instances in one order, by their numbers, which differ from run to run, and leaves each once.
fn instances_dedup(instances: &mut Vec<Instance>) {
    instances.sort_unstable_by_key(|&instance| instance_index(instance));
    instances.dedup();
}

/// Asks what the walk asks of a file itself, and gives its declarations. Of an outlined file, whose names are checked
/// only where the program reads them, that is no more than the names its marks declare.
fn file_ask(database: &Database, file: SourceFile) -> Vec<DeclarationAhead> {
    let listed = supported(|| match queries::file_outline(database, file) {
        Some(outline) => {
            for &index in &outline.marked {
                queries::outline_named(database, file, outline.entries[index as usize].key);
            }
            Vec::new()
        }
        None => file_declarations(database, file),
    });
    listed.unwrap_or_default()
}

/// The declarations of a file read whole, whose scope is asked for first.
fn file_declarations(database: &Database, file: SourceFile) -> Vec<DeclarationAhead> {
    // A form in the file's scope stops none of its declarations.
    let _ = supported(|| queries::scope_diagnostics(database, file).len());
    let is_broken = check::file_broken(database, file);
    let ahead_of = |placed: PlacedDeclaration| DeclarationAhead {
        instance: Instance::of(database, placed.declaration),
        is_bodiless: placed.is_bodiless,
        is_walked: match placed.kind {
            DeclarationKind::Function | DeclarationKind::Constant | DeclarationKind::Alias => !is_broken,
            DeclarationKind::Type | DeclarationKind::Import | DeclarationKind::Tag => false,
        },
    };
    queries::declarations_placed(database, file).into_iter().map(ahead_of).collect()
}

/// Asks a declaration for its signature, its clause and its body.
fn declaration_ask(database: &Database, ahead: DeclarationAhead, named: &mut Named) {
    let declaration = ahead.instance.declaration(database);
    let Ok(signature) = queries::declaration_signature_or_phase(database, declaration) else { return };
    let _ = supported(|| check::clause_diagnostics(database, &signature).len());
    if ahead.is_walked {
        instance_ask(database, ahead.instance, 0, named);
        if check::is_constant(database, declaration) {
            named.constants.push(ahead.instance);
        }
    } else if !ahead.is_bodiless || signature.is_cyclic {
        let _ = queries::body_check_or_phase(database, ahead.instance);
    }
}

/// Asks an instance for its body and adds what that names.
fn instance_ask(database: &Database, instance: Instance, depth: usize, named: &mut Named) {
    let Ok(body) = queries::reached_body(database, instance, depth) else { return };
    for &callee in &body.callees {
        let declaration = callee.declaration(database);
        if !callee.arguments(database).is_empty() || queries::is_outlined(database, declaration.file(database)) {
            named.instances.push(callee);
        }
        if check::is_constant(database, declaration) {
            named.constants.push(callee);
        }
    }
}
