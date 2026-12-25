//! The lowering of a program that checked, for what `nya check` reports of it. In: a database whose program checked. Out:
//! each function's hash, which salsa keeps, and the functions whose stack frame is too large.
//!
//! 1. `Database::functions_lower` lists the functions and the instances that the program reaches, in load order.
//! 2. `instances_lower_ahead` lowers them on all threads, `instances_lower` on the one there is.
//! 3. `FunctionsLowered::new` reads the rows in load order, so what it finds is one answer at every count of threads.
//! 4. `Database::file_code_diagnostics` reports the frames of one file.

use std::sync::Arc;

use harness::NotSupported;
use harness::jobs::{BatchItems, Claims, Executor, batch_run, batch_worker_count, item_count};
use harness::meter::{Owner, owner_enter};

use crate::check;
use crate::database::{Database, Declaration, Instance, SourceFile, function_code, supported};
use crate::diagnostic::Diagnostic;
use crate::interpret::LargePermit;
use crate::layout::FRAME_BYTES_MAX;

/// The instances a worker claims at once to lower.
const LOWERED_RANGE_ITEMS: u32 = 16;

/// What the lowering of one instance tells the rest of the run: the bytes of its stack slots where it lowers to a
/// function, the phase of the form that stops its lowering, the phase its body waits for, `CheckedBody::waits_for`, and
/// whether its body did not check and waits for none.
#[derive(Clone, Copy)]
struct InstanceLowered {
    frame_bytes: Option<u64>,
    defers_too_many: bool,
    stopped: Option<&'static str>,
    waits_for: Option<&'static str>,
    is_in_error: bool,
}

const _: () = assert!(size_of::<InstanceLowered>() == 56);

impl InstanceLowered {
    /// Ends the run with the phase that stopped the lowering, if one did.
    fn stop_raise(&self) {
        if let Some(phase) = self.stopped {
            harness::not_supported(phase);
        }
    }
}

/// What `Database::functions_lower` found in a program that lowered whole. `waits_for` is the phase that the first body
/// with a value of a later one waits for, in load order, and `too_large` the functions past a bound of their lowering.
pub struct FunctionsLowered {
    pub count: u64,
    pub waits_for: Option<&'static str>,
    too_large: Vec<FunctionTooLarge>,
}

/// A function whose stack frame is past `FRAME_BYTES_MAX`, with the most bytes that an instance of it takes, or whose
/// deferred blocks lowered past `DEFER_ROWS_MAX` rows in one of its instances.
struct FunctionTooLarge {
    function: Declaration,
    bytes: u64,
    defers_too_many: bool,
}

const _: () = assert!(size_of::<FunctionTooLarge>() == 16);

impl FunctionsLowered {
    fn new(database: &Database, instances: &[Instance], rows: &[InstanceLowered]) -> Self {
        let mut too_large: Vec<FunctionTooLarge> = Vec::new();
        for (instance, row) in instances.iter().zip(rows) {
            let bytes = row.frame_bytes.filter(|&bytes| bytes > FRAME_BYTES_MAX).unwrap_or(0);
            if bytes == 0 && !row.defers_too_many {
                continue;
            }
            let (function, defers_too_many) = (instance.declaration(database), row.defers_too_many);
            match too_large.iter_mut().find(|known| known.function == function) {
                Some(known) => {
                    (known.bytes, known.defers_too_many) =
                        (known.bytes.max(bytes), known.defers_too_many | defers_too_many)
                }
                None => too_large.push(FunctionTooLarge { function, bytes, defers_too_many }),
            }
        }
        Self {
            count: rows.iter().filter(|row| row.frame_bytes.is_some()).count() as u64,
            waits_for: rows.iter().find_map(|row| row.waits_for),
            too_large,
        }
    }

    /// Whether `file_code_diagnostics` has an error to report.
    pub fn has_code_errors(&self) -> bool {
        !self.too_large.is_empty()
    }
}

impl Database {
    /// Lowers each function of a program that checked to nya IR and hashes it, on all threads, PROJECT_SPEC, Week 4: the
    /// `function_code` of every declaration and every instance reached. The first of them in load order that a form of a
    /// later phase stops ends the run with its phase; one that panics ends it as one thread does, which lowers them all
    /// again up to there. A single thread lowers them through this handle: one of its own would grow its list of the
    /// questions a query asks anew, by the most that one function asks.
    pub fn functions_lower(&mut self, executor: &dyn Executor) -> FunctionsLowered {
        let _owner = owner_enter(Owner::Lower);
        let _span = harness::probe!("functions_lower");
        let instances: Arc<[Instance]> = self.instances_read().into();
        let rows = if executor.varies_order() {
            self.instances_lower_ahead(executor, &instances)
        } else {
            self.instances_lower(&instances)
        };
        if let Some(index) = rows.iter().position(|row| row.is_in_error) {
            self.body_in_error_panic(instances[index]);
        }
        rows.iter().for_each(InstanceLowered::stop_raise);
        let lowered = FunctionsLowered::new(self, &instances, &rows);
        harness::counter!("check.functions_lowered", lowered.count);
        lowered
    }

    /// Lowers `instances` on all threads, each by its place in them.
    fn instances_lower_ahead(&mut self, executor: &dyn Executor, instances: &Arc<[Instance]>) -> Vec<InstanceLowered> {
        let count = item_count(instances);
        let states = vec![self.clone(); batch_worker_count(executor, count, LOWERED_RANGE_ITEMS)];
        let items = BatchItems { states, count, grain: LOWERED_RANGE_ITEMS };
        let work = {
            let instances = instances.clone();
            let permit = LargePermit::default();
            move |database: Self, claims: &mut Claims<'_, InstanceLowered>| {
                let _permit = permit.thread_enter();
                while let Some(range) = claims.next_range() {
                    for index in range {
                        claims.item(index, || database.instance_lower(instances[index as usize]));
                    }
                }
            }
        };
        let mapped = batch_run(executor, items, work);
        if mapped.panics().is_empty() {
            return mapped.outputs_or_resume().collect();
        }
        self.revision_begin();
        self.instances_lower(instances)
    }

    /// Lowers `instances` in their order, up to the first that a form of a later phase stops or that panics.
    fn instances_lower(&self, instances: &[Instance]) -> Vec<InstanceLowered> {
        self.bodies_clean_assert();
        let lowered = instances.iter().map(|&instance| self.instance_lower(instance));
        lowered.inspect(InstanceLowered::stop_raise).collect()
    }

    fn instance_lower(&self, instance: Instance) -> InstanceLowered {
        let code = supported(|| self.asked(|database| function_code(database, instance)));
        let body = self.instance_check_or_phase(instance).ok();
        let waits_for = body.as_ref().and_then(|body| body.waits_for);
        InstanceLowered {
            frame_bytes: code.unwrap_or_default().map(|code| code.frame_bytes),
            defers_too_many: code.unwrap_or_default().is_some_and(|code| code.defers_too_many),
            stopped: code.err().map(|NotSupported(phase)| phase),
            waits_for,
            is_in_error: waits_for.is_none() && body.is_some_and(|body| !body.is_clean()),
        }
    }

    /// The errors of a file's lowered functions, a generic one's in its instances: each whose stack slots pass
    /// `layout::FRAME_BYTES_MAX`, R-330, and each whose deferred blocks lower to more than `layout::DEFER_ROWS_MAX`
    /// rows, R-056.
    pub fn file_code_diagnostics(&self, file: SourceFile, lowered: &FunctionsLowered) -> Vec<Diagnostic> {
        let mut diagnostics = Vec::new();
        for large in lowered.too_large.iter().filter(|large| large.function.file(self) == file) {
            let frame = (large.bytes > 0).then(|| check::frame_diagnostic(self, large.function, large.bytes));
            let defers = large.defers_too_many.then(|| check::defer_diagnostic(self, large.function));
            let errors: Vec<Diagnostic> = frame.into_iter().chain(defers).flatten().collect();
            diagnostics.extend(self.diagnostics_move(large.function, errors.iter()));
        }
        diagnostics
    }
}
