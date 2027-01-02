//! The scaling gate of R-378: how many calls each part of the compiler makes to the allocator for each item more. The
//! law is 0. What still breaks it stands in `[scaling.<owner>]` of `benches/budgets.toml`, calls for 1,000 more items,
//! which only fall. Steps, by `axis_judge`:
//!
//! 1. `axis_measure` runs an axis over n, 2n, n and 2n items, each on one worker, a meter and a database of its own.
//! 2. `growth_of` takes from the later pair what 1,000 items add for each owner, and what does not grow.
//! 3. `growth_judge` holds that to the rows. More fails, and so does less, which `cargo xtask scaling` writes: a row
//!    left too high would let the next rise pass.
//!
//! `workers_judge` runs the axes on more workers too, which may add a number of calls for each worker, that grows with
//! no item.
//!
//! The allocator counts here and in `tests/frontend/`, a debug build's, whose owners `nya_native::meter` names. LLVM's own memory comes
//! from `malloc`, which no Rust allocator sees.

mod axes;

use std::fmt::Write as _;
use std::path::Path;
use std::sync::{Arc, Mutex};

use axes::{AXES, Axis, Prepared, RunSize};
use harness::jobs::{BatchItems, Claims, Executor, ThreadExecutor, batch_run, item_count};
use harness::log::Level;
use harness::meter::{CountingAllocator, Counts, MeterRun, Owner, owner_enter};
use harness::sim::{Console, FileSystem, RealConsole, RealFileSystem, SimulatedClock};
use harness::trace::{SessionOptions, session_begin};

#[global_allocator]
static ALLOCATOR: CountingAllocator<mimalloc::MiMalloc> = CountingAllocator(mimalloc::MiMalloc);

const BUDGETS_PATH: &str = "benches/budgets.toml";
const ITEMS_PER_ROW: u64 = 1000;
/// The workers of the runs beside the one worker's.
const WORKERS: u32 = 8;
/// The batches of a command that ask the database, each through a handle for each worker: the check ahead, the reports of
/// the files and the lowering.
const HANDLES_PER_WORKER: i64 = 3;
/// The keys of `[scaling]` beside its owners.
const BOUNDS: [&str; 5] = [
    "calls_fixed_max",
    "calls_per_worker_max",
    "check_calls_per_worker_max",
    "salsa_calls_per_handle_max",
    "salsa_calls_per_deep_handle_max",
];

// ------------------------------------------------------------------------------------------------------------- the law

/// One run's calls and the size of what it gave.
struct Run {
    calls: Counts,
    output_size: u64,
}

/// What an axis measured: a pair of runs over n and 2n items after a first pair, which pays what a process pays once.
struct Measured {
    large_first: Run,
    small: Run,
    large: Run,
}

/// The calls of one owner. `calls` are for 1,000 more items, and `fixed` are in every run, whatever its items.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Growth {
    owner: Owner,
    calls: u64,
    fixed: u64,
}

const _: () = assert!(size_of::<Growth>() == 24);

/// Runs an axis at its two sizes twice.
fn axis_measure(axis: &Axis) -> Measured {
    let small_size = RunSize { items: axis.count, threads: 1 };
    let large_size = RunSize { items: 2 * axis.count, threads: 1 };
    let _small_first = prepared_run((axis.run)(small_size));
    let large_first = prepared_run((axis.run)(large_size));
    let small = prepared_run((axis.run)(small_size));
    let large = prepared_run((axis.run)(large_size));
    Measured { large_first, small, large }
}

/// Counts one run on a worker of its own, whose stack is a checking thread's and which no other run warmed.
fn prepared_run(prepared: Prepared) -> Run {
    let Prepared { work, output_size } = prepared;
    let found = Arc::new(Mutex::new(None));
    let counted = found.clone();
    ThreadExecutor::new(2).run(Box::new(move |_| {
        let run = MeterRun::begin();
        work();
        let calls = run.counts();
        drop(run);
        *counted.lock().unwrap() = Some(calls);
    }));
    let calls = found.lock().unwrap().take().expect("the run counted its calls");
    Run { calls, output_size: output_size() }
}

/// What 1,000 more items of `axis` cost each owner, or why the axis measures nothing or not the same twice.
fn growth_of(axis: &Axis, measured: &Measured) -> Result<Vec<Growth>, String> {
    let kind = axis.kind;
    let count = u64::from(axis.count);
    if measured.large.output_size < measured.small.output_size + count {
        let small = measured.small.output_size;
        let large = measured.large.output_size;
        return Err(format!("{kind}: twice the items give {large} bytes and not {small}: they reach nothing"));
    }
    let mut growths = Vec::with_capacity(Owner::ALL.len());
    for &owner in Owner::ALL {
        let (small, large) = (measured.small.calls.owner_calls(owner), measured.large.calls.owner_calls(owner));
        let large_first = measured.large_first.calls.owner_calls(owner);
        if large_first != large {
            return Err(format!("{kind}: {} makes {large_first} calls and then {large} over one input", owner.name()));
        }
        let Some(added) = large.checked_sub(small) else {
            return Err(format!("{kind}: {} makes {small} calls and {large} over twice the items", owner.name()));
        };
        growths.push(Growth {
            owner,
            calls: (added * ITEMS_PER_ROW).div_ceil(count),
            fixed: small.saturating_sub(added),
        });
    }
    Ok(growths)
}

/// Holds the growth of `axis` to `scaling`, a missing row being 0, each row it differs from a line of the failure;
/// returns what a run prints.
fn growth_judge(axis: &Axis, growths: &[Growth], scaling: &toml::Table) -> Result<String, String> {
    let kind = axis.kind;
    let mut report = String::new();
    let mut failures = String::new();
    for growth in growths {
        let name = growth.owner.name();
        let row = scaling.get(name).and_then(|row| row.get(kind)).and_then(toml::Value::as_integer).unwrap_or(0);
        let row = u64::try_from(row).unwrap_or(0);
        if growth.calls != row {
            writeln!(failures, "ci: scaling {name}.{kind} {row} now {}", growth.calls).unwrap();
        }
    }
    let fixed: u64 = growths.iter().map(|growth| growth.fixed).sum();
    let bound = scaling.get("calls_fixed_max").and_then(toml::Value::as_integer).unwrap_or(0);
    if fixed > u64::try_from(bound).unwrap_or(0) {
        writeln!(failures, "ci: scaling {kind} makes {fixed} calls that no item adds, over calls_fixed_max {bound}")
            .unwrap();
    }
    writeln!(report, "ci: scaling {kind} makes {fixed} calls that no item adds").unwrap();
    if failures.is_empty() { Ok(report) } else { Err(failures) }
}

fn axis_judge(axis: &Axis, scaling: &toml::Table) -> Result<String, String> {
    growth_judge(axis, &growth_of(axis, &axis_measure(axis))?, scaling)
}

/// The owner of the calls and the count of workers that a bound is asked for.
#[derive(Clone, Copy)]
struct WorkersOf {
    owner: Owner,
    workers: u32,
}

/// The calls that the workers beside the first may add for `owner`, whatever the items: `calls_per_worker_max` of
/// `scaling` for each, or `check_calls_per_worker_max` for the checker, whose scratch has a list for each thing it
/// builds. salsa keeps pages and a list of questions for each handle on the database and makes a call when one waits for
/// another, so its bound is `salsa_calls_per_handle_max` for each of a worker's `HANDLES_PER_WORKER`. It also keeps a
/// frame for each query that stood within another on that handle, for which a deep axis has a bound of its own.
fn worker_calls_max(axis: &Axis, owned: WorkersOf, scaling: &toml::Table) -> u64 {
    let WorkersOf { owner, workers } = owned;
    let bound_of = |name: &str| scaling.get(name).and_then(toml::Value::as_integer);
    let shared = bound_of("calls_per_worker_max").unwrap_or(0);
    let per_worker = if owner == Owner::Salsa {
        let bound = if axis.is_deep { "salsa_calls_per_deep_handle_max" } else { "salsa_calls_per_handle_max" };
        bound_of(bound).map_or(shared, |bound| bound * HANDLES_PER_WORKER)
    } else if owner == Owner::Check {
        bound_of("check_calls_per_worker_max").unwrap_or(shared)
    } else {
        shared
    };
    u64::from(workers - 1) * u64::try_from(per_worker).unwrap_or(0)
}

/// Holds what `WORKERS` workers add to one worker's calls to `worker_calls_max` for each owner. The schedule moves the
/// calls, so they are held to a bound and to no exact number.
fn workers_judge(axis: &Axis, workers: u32, scaling: &toml::Table) -> Result<(), String> {
    let mut failures = String::new();
    for items in [axis.count, 2 * axis.count] {
        let _first = prepared_run((axis.run)(RunSize { items, threads: workers }));
        let alone = prepared_run((axis.run)(RunSize { items, threads: 1 }));
        let shared = prepared_run((axis.run)(RunSize { items, threads: workers }));
        for &owner in Owner::ALL {
            let added = shared.calls.owner_calls(owner).saturating_sub(alone.calls.owner_calls(owner));
            if added > worker_calls_max(axis, WorkersOf { owner, workers }, scaling) {
                let (kind, name) = (axis.kind, owner.name());
                writeln!(failures, "{kind}: {workers} workers add {added} calls to {name} over {items} items").unwrap();
            }
        }
    }
    if failures.is_empty() { Ok(()) } else { Err(failures) }
}

/// The `[scaling]` table of `benches/budgets.toml`.
fn scaling_read() -> toml::Table {
    let bytes = RealFileSystem::new().read(Path::new(BUDGETS_PATH)).expect("the budgets read");
    let budgets: toml::Table = String::from_utf8(bytes).unwrap().parse().expect("the budgets are toml");
    budgets.get("scaling").and_then(toml::Value::as_table).cloned().unwrap_or_default()
}

// --------------------------------------------------------------------------------------------------------------- the gate

fn axis_hold(kind: &str) {
    let axis = AXES.iter().find(|axis| axis.kind == kind).expect("the axis is listed");
    match axis_judge(axis, &scaling_read()) {
        Ok(report) => RealConsole::new().output_write(report.as_bytes()),
        Err(failures) => {
            // For `cargo xtask scaling` and `cargo xtask ci`, which read the lines from standard output.
            RealConsole::new().output_write(format!("\n{failures}").as_bytes());
            panic!("other calls to the allocator than benches/budgets.toml holds:\n{failures}");
        }
    }
}

#[test]
fn calls_of_functions_stay_in_their_rows() {
    axis_hold("functions");
}

#[test]
fn calls_of_files_stay_in_their_rows() {
    axis_hold("files");
}

#[test]
fn calls_of_nested_counts_stay_in_their_rows() {
    axis_hold("nested_counts");
}

#[test]
fn calls_of_held_generics_stay_in_their_rows() {
    axis_hold("held_generics");
}

#[test]
fn calls_of_held_types_stay_in_their_rows() {
    axis_hold("held_types");
}

#[test]
fn calls_of_instances_stay_in_their_rows() {
    axis_hold("instances");
}

#[test]
fn calls_of_captures_stay_in_their_rows() {
    axis_hold("captures");
}

#[test]
fn calls_of_context_fields_stay_in_their_rows() {
    axis_hold("context_fields");
}

#[test]
fn calls_of_tags_stay_in_their_rows() {
    axis_hold("tags");
}

#[test]
fn calls_of_range_variables_stay_in_their_rows() {
    axis_hold("range_variables");
}

#[test]
fn calls_of_range_rows_stay_in_their_rows() {
    axis_hold("range_rows");
}

#[test]
fn calls_of_range_levels_stay_in_their_rows() {
    axis_hold("range_levels");
}

#[test]
fn calls_of_distinct_numbers_stay_in_their_rows() {
    axis_hold("distinct_numbers");
}

#[test]
fn calls_of_signature_constants_stay_in_their_rows() {
    axis_hold("signature_constants");
}

#[test]
fn calls_of_described_types_stay_in_their_rows() {
    axis_hold("described_types");
}

#[test]
fn calls_of_tagged_stay_in_their_rows() {
    axis_hold("tagged");
}

#[test]
fn calls_of_shaders_stay_in_their_rows() {
    axis_hold("shaders");
}

#[test]
fn calls_of_errors_stay_in_their_rows() {
    axis_hold("errors");
}

#[test]
fn calls_of_headers_stay_in_their_rows() {
    axis_hold("headers");
}

#[test]
fn calls_of_requests_stay_in_their_rows() {
    axis_hold("requests");
}

#[test]
fn calls_of_references_stay_in_their_rows() {
    axis_hold("references");
}

#[test]
fn calls_of_renames_stay_in_their_rows() {
    axis_hold("renames");
}

/// The checker's reserve of scratch lists holds the share of 16 workers, `RESERVE_SLOTS / RESERVE_SHARE`; a worker past
/// them makes its lists anew, and adds no more calls than a worker of the reserve is bound to. One test runs both, the
/// larger count last, since the reserve stands for the whole process and a run beside it would move the other's calls.
const WORKERS_PAST_RESERVE: u32 = 24;

/// The axes a command builds, the only ones that take `-compiler_threads`.
#[test]
fn calls_of_more_workers_stay_in_their_bound() {
    let scaling = scaling_read();
    let mut failures = String::new();
    for workers in [WORKERS, WORKERS_PAST_RESERVE] {
        let judged =
            AXES.iter().filter(|axis| axis.on_workers).filter_map(|axis| workers_judge(axis, workers, &scaling).err());
        failures.extend(judged);
    }
    assert_eq!(failures, "", "more than a worker may add by benches/budgets.toml");
}

/// A row names an owner and an axis and is above 0, so none stays that nothing holds; their sum is told in each run.
#[test]
fn rows_name_an_owner_and_an_axis() {
    let scaling = scaling_read();
    let mut rows = 0;
    let mut calls = 0;
    for (owner, row) in &scaling {
        let Some(row) = row.as_table() else {
            assert!(BOUNDS.contains(&owner.as_str()), "[scaling] {owner} is unknown");
            continue;
        };
        assert!(Owner::ALL.iter().any(|known| known.name() == owner), "[scaling.{owner}] names no owner");
        for (kind, value) in row {
            assert!(AXES.iter().any(|axis| axis.kind == kind), "[scaling.{owner}] {kind} names no axis");
            let value = value.as_integer().filter(|value| *value > 0);
            calls += value.unwrap_or_else(|| panic!("[scaling.{owner}] {kind} is no number above 0: remove it"));
            rows += 1;
        }
    }
    RealConsole::new().output_write(format!("ci: scaling {rows} rows above 0, {calls} calls\n").as_bytes());
}

/// Fails while a stage's owners have a row left.
fn owners_make_no_calls(owners: &[Owner]) {
    let scaling = scaling_read();
    let left: Vec<&str> = owners.iter().map(|owner| owner.name()).filter(|name| scaling.contains_key(*name)).collect();
    assert_eq!(left, [""; 0], "owners whose allocator calls grow with the program");
}

#[test]
fn r378_calls_do_not_grow_in_the_harness() {
    owners_make_no_calls(&[Owner::Harness, Owner::Unowned]);
}

#[test]
fn r378_calls_do_not_grow_in_load() {
    owners_make_no_calls(&[Owner::Load]);
}

#[test]
fn r378_calls_do_not_grow_in_syntax() {
    owners_make_no_calls(&[Owner::Syntax]);
}

#[test]
fn r378_calls_do_not_grow_in_names() {
    owners_make_no_calls(&[Owner::Names]);
}

#[test]
fn r378_calls_do_not_grow_in_fold_and_expand() {
    owners_make_no_calls(&[Owner::Fold, Owner::Expand]);
}

#[test]
fn r378_calls_do_not_grow_in_check() {
    owners_make_no_calls(&[Owner::Check, Owner::Layout]);
}

#[test]
fn r378_calls_do_not_grow_in_constants() {
    owners_make_no_calls(&[Owner::Constants]);
}

#[test]
fn r378_calls_do_not_grow_in_lower() {
    owners_make_no_calls(&[Owner::Lower]);
}

#[test]
fn r378_calls_do_not_grow_in_codegen() {
    owners_make_no_calls(&[Owner::Codegen, Owner::Link, Owner::Bind]);
}

#[test]
fn r378_calls_do_not_grow_in_the_driver_and_the_server() {
    owners_make_no_calls(&[Owner::Driver, Owner::LanguageServer]);
}

// ------------------------------------------------------------------------------------------------------ planted breaks

/// A run whose work `work` does over `count` numbers, `Owner::Check`'s, and whose output is a byte of each.
fn planted<Work>(count: u32, work: Work) -> Prepared
where
    Work: FnOnce(&[u32]) + Send + 'static,
{
    let items: Vec<u32> = (0..count).collect();
    let work = move || {
        let _owner = owner_enter(Owner::Check);
        work(&items);
    };
    Prepared { work: Box::new(work), output_size: Box::new(move || u64::from(count)) }
}

fn planted_judge(run: fn(RunSize) -> Prepared) -> Result<String, String> {
    let bound: toml::Table = "calls_fixed_max = 100".parse().unwrap();
    axis_judge(&Axis { kind: "planted", count: 100, on_workers: true, is_deep: false, run }, &bound)
}

#[test]
fn law_fails_an_allocation_per_item() {
    let boxed = planted_judge(|size| {
        planted(size.items, |items| items.iter().for_each(|item| drop(std::hint::black_box(Box::new(*item)))))
    });
    assert_eq!(boxed, Err("ci: scaling check.planted 0 now 1000\n".to_owned()));
    let copied = planted_judge(|size| {
        planted(size.items, |items| items.chunks(10).for_each(|items| drop(std::hint::black_box(items.to_vec()))))
    });
    assert_eq!(copied, Err("ci: scaling check.planted 0 now 100\n".to_owned()));
}

#[test]
fn law_fails_an_allocation_per_item_on_a_worker() {
    let boxed = planted_judge(|size| {
        planted(size.items, |items| {
            let items = items.to_vec();
            ThreadExecutor::new(2).run(Box::new(move |spawner| {
                spawner.spawn(Box::new(move |_| {
                    items.iter().for_each(|item| drop(std::hint::black_box(Box::new(*item))));
                }));
            }));
        })
    });
    assert_eq!(boxed, Err("ci: scaling check.planted 0 now 1000\n".to_owned()));
}

/// Work that makes its items' boxes only where it has a second worker, as a parallel path that copies its input would.
#[test]
fn law_fails_an_allocation_per_item_of_more_workers() {
    let scaling: toml::Table = "calls_per_worker_max = 10".parse().unwrap();
    let boxed = |size: RunSize| {
        planted(size.items, move |items| {
            if size.threads > 1 {
                items.iter().for_each(|item| drop(std::hint::black_box(Box::new(*item))));
            }
        })
    };
    let judged = workers_judge(
        &Axis { kind: "planted", count: 100, on_workers: true, is_deep: false, run: boxed },
        WORKERS,
        &scaling,
    );
    let expected = "planted: 8 workers add 100 calls to check over 100 items\n\
                    planted: 8 workers add 200 calls to check over 200 items\n";
    assert_eq!(judged, Err(expected.to_owned()));
    let constant = |size: RunSize| {
        planted(size.items, move |_| (1..size.threads).for_each(|worker| drop(std::hint::black_box(Box::new(worker)))))
    };
    let constant = Axis { kind: "planted", count: 100, on_workers: true, is_deep: false, run: constant };
    assert_eq!(workers_judge(&constant, WORKERS, &scaling), Ok(()));
    let owned: toml::Table = "calls_per_worker_max = 10\ncheck_calls_per_worker_max = 0".parse().unwrap();
    let expected = "planted: 8 workers add 7 calls to check over 100 items\n\
                    planted: 8 workers add 7 calls to check over 200 items\n";
    assert_eq!(workers_judge(&constant, WORKERS, &owned), Err(expected.to_owned()));
}

#[test]
fn law_holds_for_memory_taken_at_once() {
    let reserved = planted_judge(|size| {
        planted(size.items, |items| {
            let mut doubled = Vec::with_capacity(items.len());
            doubled.extend(items.iter().map(|item| item * 2));
            drop(std::hint::black_box(doubled));
        })
    });
    assert_eq!(reserved, Ok("ci: scaling planted makes 1 calls that no item adds\n".to_owned()));
}

#[test]
fn law_fails_an_axis_whose_items_reach_nothing() {
    let idle = planted_judge(|_| planted(1, |_| ()));
    assert_eq!(idle, Err("planted: twice the items give 1 bytes and not 1: they reach nothing".to_owned()));
}

#[test]
fn law_fails_a_row_that_fell() {
    let scaling: toml::Table = "calls_fixed_max = 100\n[check]\nplanted = 1500".parse().unwrap();
    let run = |size: RunSize| {
        planted(size.items, |items: &[u32]| items.iter().for_each(|item| drop(std::hint::black_box(Box::new(*item)))))
    };
    let judged = axis_judge(&Axis { kind: "planted", count: 100, on_workers: true, is_deep: false, run }, &scaling);
    assert_eq!(judged, Err("ci: scaling check.planted 1500 now 1000\n".to_owned()));
}

/// What a batch over `size.items` numbers on `size.threads` threads, whose items allocate nothing, takes from the
/// allocator.
fn batch_prepare(size: RunSize) -> Prepared {
    const GRAIN: u32 = 4;
    planted(size.items, move |items| {
        let executor = ThreadExecutor::new(size.threads as usize);
        let count = item_count(items);
        let work = |(): (), claims: &mut Claims<'_, u32>| {
            while let Some(range) = claims.next_range() {
                for index in range {
                    claims.item(index, || std::hint::black_box(index));
                }
            }
        };
        batch_run(&executor, BatchItems::stateless(count, GRAIN), work).outputs_or_resume().for_each(drop);
    })
}

#[test]
fn law_holds_for_a_batch_on_any_number_of_threads() {
    for threads in [1, 2, 8] {
        let calls = [1000, 2000, 4000].map(|items| prepared_run(batch_prepare(RunSize { items, threads })).calls);
        for &owner in Owner::ALL {
            let calls = [calls[0].owner_calls(owner), calls[1].owner_calls(owner), calls[2].owner_calls(owner)];
            assert_eq!(calls, [calls[0]; 3], "{}, 1000, 2000 and 4000 items on {threads} threads", owner.name());
        }
    }
}

/// The trace's ring is reserved whole, so a session's events add no call.
#[test]
fn law_holds_for_events() {
    let recorded = planted_judge(|size| {
        planted(size.items, move |_| {
            let options =
                SessionOptions { clock: Arc::new(SimulatedClock::new()), fault_probe: None, log_level: Level::Trace };
            let session = session_begin(options);
            for _ in 0..size.items * 100 {
                let _span = harness::probe!("scaling.planted");
            }
            drop(session);
        })
    });
    assert!(recorded.is_ok(), "{recorded:?}");
}

// --------------------------------------------------------------------------------------------------------------- meter

#[test]
fn meter_sees_each_kind_of_call_and_its_owner() {
    let run = MeterRun::begin();
    let calls_of = |owner, work: &mut dyn FnMut()| {
        let before = run.counts().owner_calls(owner);
        work();
        run.counts().owner_calls(owner) - before
    };
    assert_eq!(calls_of(Owner::Unowned, &mut || drop(std::hint::black_box(Box::new(1u32)))), 1);
    let mut grown: Vec<u64> = Vec::with_capacity(1);
    let grow = &mut || {
        let _owner = owner_enter(Owner::Syntax);
        grown.extend([1, 2]);
        std::hint::black_box(&grown);
    };
    assert_eq!(calls_of(Owner::Syntax, grow), 1, "a vector that grows calls `realloc`");
    let nested = &mut || {
        let _outer = owner_enter(Owner::Check);
        {
            let _inner = owner_enter(Owner::Layout);
            drop(std::hint::black_box(Box::new(1u32)));
        }
        drop(std::hint::black_box(vec![0u8; 8]));
    };
    assert_eq!(calls_of(Owner::Check, nested), 1, "the zeroed vector after the nested owner");
    assert_eq!(calls_of(Owner::Layout, nested), 1, "the box under the nested owner");
    let text = &mut || {
        let _owner = owner_enter(Owner::Driver);
        drop(std::hint::black_box(format!("{:>40}", 1)));
    };
    assert!(calls_of(Owner::Driver, text) >= 1, "format! makes a text");
}

#[test]
fn meter_counts_a_job_for_its_spawner_and_no_run_beside_it() {
    let beside = MeterRun::begin();
    ThreadExecutor::new(2).run(Box::new(|_| {
        let executor = ThreadExecutor::new(3);
        let run = MeterRun::begin();
        let _owner = owner_enter(Owner::Fold);
        executor.run(Box::new(|spawner| {
            for _ in 0..8 {
                spawner.spawn(Box::new(|_| drop(std::hint::black_box(Box::new(1u32)))));
            }
        }));
        assert_eq!(run.counts().owner_calls(Owner::Fold), 8);
    }));
    assert_eq!(beside.counts().owner_calls(Owner::Fold), 0);
}
