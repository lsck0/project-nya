//! Deterministic simulation, R-224 and R-264: the whole system a program sees, drawn from one seed, with the faults a
//! real one has. The same seed gives the same run, byte for byte.
//!
//! ```nya
//! let mut simulated := sim.platform(.{ seed = 7, faults = .{ .{ kind = .write_fails, weight = 10 } } });
//! defer simulated.destroy();
//! let exit_code := simulated.run(fn() { save_write("slot1"); });
//! for struck in simulated.struck() {
//!     io.print(f"{struck:?}");
//! }
//! ```
//!
//! `Platform.within` puts every table into the context for a block, `run` starts a program and starts it again after a
//! power loss, and `sim.run` draws a model's steps, checks each and shrinks what fails. Each injected fault is a line of
//! the log and an entry of `Platform.struck`; `Platform.disk`, `wires`, `machine`, `programs` and `world.schedule` are
//! open to read at any moment. `sim.record_start` and `sim.replay_start` keep and repeat a run on the real system.
//!
//! What is drawn is what a real system may do and nothing else, and each module says at its top which rules it follows and
//! which outcomes it never shows: `disk` and `durability` what a power loss leaves, `schedule` who runs when, `visibility`
//! which older values an atomic still gives, `wire` how bytes travel, `process` what child programs cannot show. Races on
//! plain memory are not looked for yet, R-297.
scope sim;

const clocks := scope "std/sim/clock";
const conformance := scope "std/sim/conformance";
const digests := scope "std/sim/digest";
const disks := scope "std/sim/disk";
const faults := scope "std/sim/fault";
const hosts := scope "std/sim/host";
const models := scope "std/sim/model";
const platforms := scope "std/sim/platform";
const processes := scope "std/sim/process";
const records := scope "std/sim/record";
const schedules := scope "std/sim/schedule";
const terminals := scope "std/sim/terminal";
const timelines := scope "std/sim/timeline";
const wires := scope "std/sim/wire";
const worlds := scope "std/sim/world";

pub const Ending := platforms.Ending;
pub const HostSettings := platforms.HostSettings;
pub const Platform := platforms.Platform;
pub const PlatformOptions := platforms.PlatformOptions;
pub const platform := platforms.create;

pub const Fault := faults.Fault;
pub const FaultWeight := faults.FaultWeight;
pub const Operation := faults.Operation;
pub const Script := faults.Script;
pub const Struck := faults.Struck;
pub const Tally := faults.Tally;

pub const Clock := clocks.Clock;
pub const ClockOptions := clocks.ClockOptions;
pub const clock := clocks.create;

pub const Terminal := terminals.Terminal;
pub const TerminalOptions := terminals.TerminalOptions;
/// Standard input and output alone, which fail at nothing.
pub const terminal := fn(options: TerminalOptions = .{}) -> Terminal {
    return terminals.create(options);
};

pub const Disk := disks.Disk;
pub const NameOrder := disks.NameOrder;
pub const File := disks.File;
pub const HostOptions := hosts.HostOptions;
pub const Name := wires.Name;
pub const Partition := wires.Partition;
pub const Program := processes.Program;
pub const Schedule := schedules.Schedule;
pub const ScheduleOptions := schedules.ScheduleOptions;
pub const Trapped := schedules.Trapped;
pub const WireOptions := wires.WireOptions;
pub const Wires := wires.Wires;
pub const World := worlds.World;
pub const Event := timelines.Event;
pub const EventKind := timelines.Kind;
pub const Timeline := timelines.Timeline;
/// The first event in which two timelines differ, `.none` for equal ones.
pub const parting := timelines.parting;

pub const Action := models.Action;
pub const Check := models.Check;
pub const Failure := models.Failure;
pub const FailureKind := models.FailureKind;
pub const Model := models.Model;
pub const Options := models.Options;
pub const Outcome := models.Outcome;
pub const Run := models.Run;
pub const Seeds := models.Seeds;
pub const ShrinkOptions := models.ShrinkOptions;
pub const Step := models.Step;
pub const Steps := models.Steps;
pub const replay := models.replay;
pub const run := models.run_written;
pub const seeds := models.seeds;

/// The number that stands for a value and all it reaches.
pub const digest := digests.of;

pub const Entry := records.Entry;
pub const Log := records.Log;
pub const OtherBuild := records.OtherBuild;
pub const RecordError := records.RecordError;
pub const Recorder := records.Recorder;
pub const ReplayError := records.ReplayError;
pub const Replayer := records.Replayer;
pub const record := records.record;
pub const record_start := records.record_start;
pub const replay_crossings := records.replay_crossings;
pub const replay_start := records.replay_start;

pub const Divergence := conformance.Divergence;
pub const conform := conformance.conform;
pub const conform_faults := conformance.conform_faults;
pub const crash_conform := conformance.crash_conform;
pub const crash_prepare := conformance.crash_prepare;
