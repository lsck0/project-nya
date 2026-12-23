//! Background jobs and workflows that outlive the process, R-224, in the program's own database. A job is a function
//! with a tag and one typed argument. A workflow is ordinary code whose steps are recorded, so that after a crash it
//! goes on where it stood.
//!
//! ```nya
//! #workflow.Job.{ policy = .{ attempts = 8 } }
//! const mail_send := fn(attempt: *mut workflow.Attempt, mail: Mail) -> Result(void, error.Error) { ... };
//!
//! #workflow.Workflow.{ version = 1 }
//! const order_ship := fn(run: *mut workflow.Run, order: Order) -> Result(void, error.Error) {
//!     let charge := run.step("charge", fn[order](step) charge_make(order, step.key))!;
//!     run.undo("refund", refund_make, .{ charge = charge.id })!;
//!     if run.wait_signal("packed", Packed, .some(time.hours(48)))! is .none {
//!         return .error(run.attempt.refuse("nobody packed it"));
//!     }
//!     _ = run.child("mail", mail_send, .{ to = order.email })!;
//! };
//!
//! connection.transaction(fn[queue, order]() -> Result(void, error.Error) {
//!     order_insert(order)!;
//!     _ = queue.push(order_ship, order)!;
//! })!;
//! ```
//!
//! Exactly once: that a job exists, when the transaction that pushed it commits; what `Run.transact` and
//! `Attempt.finish` write through the queue's connection; how a wait is decided; a child, an undo, and the end of a
//! job with all that follows from it. At least once: the body of a job and of a `Run.step`, so whoever receives its
//! effect refuses a repeat by `step.key` or `Attempt.key`, the same each time. A workflow's code outside its steps runs
//! again at every continuation: it reads no clock and no file there, and what it draws from `context.random` repeats.
//!
//! Between any two transactions a process may die, a thread sleep past its lease, or the wall clock jump. What holds
//! then:
//!
//! - Before the claim commits: nobody has the job.
//! - In a job or in the body of a `step`: another attempt repeats the body with the same key, as soon as the program
//!   runs again.
//! - In a `transact`, or in any commit: SQLite has all of it or nothing.
//! - After a step's record: the next attempt reads it and goes on behind it.
//! - A thread is slow: a `Worker` renews the lease of what its threads run, so the job stays theirs. What counts is the
//!   number of the claim and not the lease: an attempt that nobody replaced may always write its outcome.
//! - A thread was replaced, since nothing renewed its lease: its next write finds another claim and is refused.
//! - The clock jumps ahead: timers, retries and deadlines come early, and under `Queue.run_next` leases run out early
//!   and bodies repeat. Nothing is deleted for it, since `keep` counts on the monotonic clock.
//! - It jumps back: what the wrong clock wrote is set right by the next sweep, so a wait or a retry begins anew at most
//!   and a schedule keeps its rhythm. A moment the program named, `at`, `until` or a deadline, stays that moment.
//! - The disk is full or the database stays busy: the outcome is not written, and the job is as after a crash.
//! - A row cannot be read or breaks a rule of the tables: that job alone stands still, `changed`, with the reason.
//!
//! A run that fails or is cancelled first asks its children to end and waits until they have, then does its undos one by
//! one, and has ended only then. An undo that does not get done stops it there, waiting for a person: `Queue.retry` of
//! the run or of the undo goes on, `Queue.forget` of the undo skips it, and that of the run gives all of it up.
//!
//! A run whose code changed is never continued on another path. Steps with the recorded name, sort and version go on; a
//! step with a higher `version` than recorded replaces the rest of the history; anything else sets the run aside as
//! `changed`. To move old runs over, raise the `version` of the first step that differs and that of the `Workflow`, look
//! at `Queue.replay` of a few, and deploy: changed runs then go on by themselves. `run.version()` keeps old runs on old
//! code, and `Queue.retry` with a position goes back by hand.
scope workflow;

const inspect := scope "std/workflow/inspect";
const kinds := scope "std/workflow/kind";
const model := scope "std/workflow/model";
const queues := scope "std/workflow/queue";
const runs := scope "std/workflow/run";
const schedules := scope "std/workflow/schedule";
const workers := scope "std/workflow/worker";

pub const Job := kinds.Job;
pub const Workflow := kinds.Workflow;
pub const Policy := kinds.Policy;
pub const KINDS_MAX := kinds.KINDS_MAX;
pub const ATTEMPTS_MAX := kinds.ATTEMPTS_MAX;

pub const Schedule := schedules.Schedule;
pub const Cron := schedules.Cron;
pub const CronError := schedules.CronError;

pub const State := model.State;
pub const Waits := model.Waits;
pub const JobId := model.JobId;
pub const JobRow := model.JobRow;
pub const StepRow := model.StepRow;
pub const FailureRow := model.FailureRow;
pub const SignalRow := model.SignalRow;
pub const UndoRow := model.UndoRow;
pub const KindRow := model.KindRow;
pub const ScheduleRow := model.ScheduleRow;
pub const NAME_BYTES_MAX := model.NAME_BYTES_MAX;
pub const KEY_BYTES_MAX := model.KEY_BYTES_MAX;
pub const VALUE_BYTES_MAX := model.VALUE_BYTES_MAX;
pub const FAILURES_KEPT := model.FAILURES_KEPT;
pub const value_show := model.value_show;

pub const ValueRow := model.ValueRow;
pub const Holds := model.Holds;
pub const ClockRow := model.ClockRow;

pub const Queue := queues.Queue;
pub const PushOptions := queues.PushOptions;
pub const Unique := queues.Unique;
pub const Debounce := queues.Debounce;
pub const Pushed := queues.Pushed;
pub const DEPTH_MAX := queues.DEPTH_MAX;
pub const Hindrance := queues.Hindrance;

pub const Attempt := runs.Attempt;
pub const Run := runs.Run;
pub const Step := runs.Step;
pub const StepOptions := runs.StepOptions;
pub const Wait := runs.Wait;
pub const Waited := runs.Waited;
pub const STEPS_MAX := runs.STEPS_MAX;
pub const WAITS_MAX := runs.WAITS_MAX;

pub const Worker := workers.Worker;
pub const WorkerOptions := workers.WorkerOptions;
pub const RunOptions := workers.RunOptions;
pub const THREADS_MAX := workers.THREADS_MAX;

pub const ListOptions := inspect.ListOptions;
pub const Listing := inspect.Listing;
pub const Listed := inspect.Listed;
pub const History := inspect.History;
pub const Statistics := inspect.Statistics;
pub const Replayed := inspect.Replayed;
