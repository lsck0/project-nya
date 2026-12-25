//! What happened in a simulated run, in order: every call, draw, fault, switch, packet and change of time that somebody
//! would ask about, with its moment and its thread. `sim.run` keeps it for the shortest failing run and writes it beside
//! the test; `PlatformOptions.keeps_timeline` keeps it for any other.
//!
//! ```nya
//! for event in simulated.world.timeline.events.items {
//!     io.println(f"{*event}");
//! }
//! ```
scope timeline;

const arena := scope "std/arena";
const error := scope "std/error";
const io := scope "std/io";
const math := scope "std/math";
const text := scope "std/text";
const time := scope "std/time";

/// Events past this many are counted and not kept.
const EVENTS_MAX: u64 = 1 << 20;

pub const Kind := enum u8 {
    /// A step of the model began, or one of its checks.
    step;
    /// A call into a table.
    call;
    fault;
    /// A choice of the run, with the number it stands at in the step's `draws`.
    draw;
    /// Another thread runs from here on.
    switched;
    /// A thread began, ended or was ended.
    thread;
    /// Bytes set out over the network, arrived or were lost.
    packet;
    /// Time went on by itself, for a sleep, a timer or a long pause.
    time;
    /// An atomic gave an older value, or an exchange failed for nothing.
    memory;
    /// A host lost its power or came up again.
    power;
    failure;
};

pub const Event := struct {
    kind: Kind;
    /// Of the schedule, so that two events between which nobody else could run have the same.
    crossing: u64;
    /// Since the simulation began.
    at: time.Duration;
    /// As `Schedule.threads` counts them, and its name.
    thread: u64;
    thread_name: String;
    text: String;
};

/// `  1204  35.2ms  worker 2  call  file_write save.dat, draw 3 = 0 of 1050`
pub const Event.format := fn(event: *Event, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(f"{event.crossing:>7}  {event.at}  {event.thread_name} {event.thread}  {event.kind}  {event.text}")!;
};

pub const Timeline := struct {
    is_kept: b8 = false;
    memory: *mut arena.Arena;
    events: Event[];
    /// How many came after there was no more room.
    dropped: u64 = 0;
};

pub const Timeline.create := fn(memory: *mut arena.Arena) -> Timeline {
    return .{ memory, events = .create(memory) };
};

/// Whether the next event is dropped, in which case nothing of it is worth formatting.
pub const Timeline.is_full := fn(timeline: *Timeline) -> b8 {
    return timeline.events.items.count >= EVENTS_MAX;
};

pub const Timeline.push := fn(timeline: *mut Timeline, event: Event) -> Result(void, arena.OutOfMemory) {
    if timeline.is_full() {
        timeline.dropped += 1;
        return;
    }
    timeline.events.push(event)!;
};

/// The first event in which two timelines differ, `.none` for equal ones. What stands before it is the same run.
pub const parting := fn(left: Slice(*Event), right: Slice(*Event)) -> ?u64 {
    let count := math.min(left.count, right.count);
    for index in 0 .. count {
        let (one, other) := (&left[index], &right[index]);
        let is_same := one.kind == other.kind and one.thread == other.thread and one.at == other.at;
        if not is_same or one.text != other.text {
            return .some(index);
        }
    }
    return if left.count != right.count { .some(count) } else { .none };
};

/// A copy that outlives the simulation.
pub const Timeline.copy := fn(
    timeline: *Timeline,
    memory: *mut arena.Arena,
) -> Result(Slice(*Event), arena.OutOfMemory) {
    let copied := memory.copy(timeline.events.items)!;
    // A thread's name is the same string in each of its events, so it is copied once for each run of them.
    let mut name_before: String = "";
    let mut name_copy: String = "";
    for index in 0 .. copied.count {
        copied[index].text = copied[index].text.copy(memory)!;
        let name := copied[index].thread_name;
        if index == 0 or name.start != name_before.start or name.count != name_before.count {
            name_before = name;
            name_copy = name.copy(memory)!;
        }
        copied[index].thread_name = name_copy;
    }
    return copied;
};
