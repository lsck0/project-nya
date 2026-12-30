//! State machines as data: an enum of states and a list of transitions, each with the condition that takes it.
//!
//! ```nya
//! const Patrol := @serialized enum u8 { idle = 0; walk = 1; alarmed = 2; };
//! const PATROL := behaviour.Machine(Patrol, Guard).{
//!     start = .idle,
//!     transitions = .{
//!         .{ to = .alarmed, when = .sees_player },
//!         .{ from = .some(.idle), to = .walk, after_seconds = 3.0 },
//!         .{ from = .some(.alarmed), to = .idle, when = .none_of(.{ .sees_player }), after_seconds = 5.0 },
//!     },
//! }.checked()!;
//! if let .some(change) := PATROL.step(&mut guard.place, &guard, seconds) { ... }
//! ```
//!
//! Its states and its checks are the game's own types, so a transition to a state that is not there does not compile,
//! in code or in an embedded `.nc` file.
scope machine;

const .{ arena, convert, error, io, list, live, math, meta, text } := scope "std";
const cpu := scope "std/cpu";
const thread := scope "std/thread";
const condition := scope "engine/rules/condition";
const .{ position_of } := scope "std/keyed";
const .{ Subject, explain, holds } := scope "engine/rules/subject";
const shown := scope "engine/shown";

pub const Transition := struct(State: type, S: type) {
    /// `.none` for any state but `to`.
    from: ?State = .none;
    to: State;
    when: condition.Condition(S.Check) = .always;
    /// How long it stays in `from` first.
    after_seconds: f32 = 0.0;
    /// Whether one from any state is also taken in `to` itself, which then begins again.
    is_reentrant: b8 = false;
};

pub const Machine := struct(State: type, S: type) {
    start: State;
    /// Asked in this order, those from any state before a state's own.
    transitions: Slice(*Transition(State, S));
} requires State: Enumeration + Equatable and S: Subject;

/// One agent's place, saved with it. `@serialized` states keep it across a build that reorders them.
pub const Place := struct(State: type) {
    /// `.none` until the first step, which enters the machine's start.
    state: ?State = .none;
    /// In `f64`, since an `f32` stops counting ticks after three days in one state.
    seconds: f64 = 0.0;
} requires math.is_finite(seconds) and seconds >= 0;

pub const Change := struct(State: type) {
    /// `.none` when the machine started.
    from: ?State;
    to: State;
    /// The transition taken, by its place in the machine.
    transition: ?u32;
};

pub const MachineProblem := union(State: type) {
    /// No transition leads there from the start.
    unreachable_state: State;
    /// One before it, from the same state, is always taken first.
    never_taken: u32;
    negative_time: u32;
    /// Its condition nests deeper than `condition.DEPTH_MAX`.
    too_deep: u32;
    /// Only one from any state has a use for `is_reentrant`.
    reentrant_from_state: u32;
    /// From a state to itself changes nothing.
    to_itself: u32;
};

pub const MachineProblem.format := fn(
    problem: *MachineProblem($State),
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    switch *problem {
        case .unreachable_state(state): { out.write(f"no transition leads to the state `{state}`")!; };
        case .never_taken(index): { out.write(f"transitions[{index}] is never taken, one before it always is")!; };
        case .negative_time(index): { out.write(f"transitions[{index}] waits for less than no time")!; };
        case .too_deep(index): {
            out.write(f"the condition of transitions[{index}] nests more than {condition.DEPTH_MAX} deep")!;
        };
        case .reentrant_from_state(index): {
            out.write(f"transitions[{index}] is reentrant, which only one from any state can be")!;
        };
        case .to_itself(index): { out.write(f"transitions[{index}] goes from a state to itself")!; };
    }
};

/// `machine` itself once its transitions make sense and every state can be reached. Called on a constant, a failure is
/// the build's.
pub const Machine.checked := fn(machine: Machine($State, $S)) -> Result(Machine(State, S), MachineProblem(State)) {
    let transitions := machine.transitions;
    for index in 0 .. transitions.count {
        let transition := &transitions[index];
        let at := convert.exact(u32, index);
        if not (transition.after_seconds >= 0) {
            return .error(.negative_time(at));
        }
        if transition.when.checked() is .error(_) {
            return .error(.too_deep(at));
        }
        if let .some(from) := transition.from {
            if transition.is_reentrant {
                return .error(.reentrant_from_state(at));
            }
            if from == transition.to {
                return .error(.to_itself(at));
            }
        }
        for earlier in transitions[0 .. index] {
            let is_certain := earlier.when is .always and earlier.after_seconds <= transition.after_seconds;
            let is_covered := earlier.from == transition.from
                or (earlier.from is .none and earlier.is_reentrant);
            if is_certain and is_covered {
                return .error(.never_taken(at));
            }
        }
    }

    // Each pass reaches at least one state more or is the last.
    let states := meta.values(State);
    let mut reached: b8[meta.values(State).count] = meta.zero(b8[meta.values(State).count]);
    reached[position_of(machine.start)] = true;
    for _ in 0 .. states.count {
        for transition in transitions {
            let is_from_reached := if let .some(from) := transition.from { reached[position_of(from)] } else { true };
            if is_from_reached {
                reached[position_of(transition.to)] = true;
            }
        }
    }
    for position in 0 .. states.count {
        if not reached[position] {
            return .error(.unreachable_state(states[position]));
        }
    }
    return .value(machine);
};

/// Advances `place` and takes the first transition whose time has passed and whose condition holds, one a step. The
/// first step only enters the start.
pub const Machine.step := fn(
    machine: *Machine($State, $S),
    place: *mut Place(State),
    subject: *S,
    seconds: f32,
) -> ?Change(State)
requires seconds >= 0
{
    let .some(state) := place.state else {
        *place = .{ state = .some(machine.start) };
        return .some(.{ from = .none, to = machine.start, transition = .none });
    };
    place.seconds += seconds;
    for is_any in .{ true, false } {
        for index in 0 .. machine.transitions.count {
            let transition := &machine.transitions[index];
            if transition.from is .none != is_any or not transition.is_from(state)
                or place.seconds < transition.after_seconds or not holds(&transition.when, subject)
                {
                    continue;
                }
            *place = .{ state = .some(transition.to) };
            return .some(.{ from = .some(state), to = transition.to, transition = .some(convert.exact(u32, index)) });
        }
    }
    return .none;
};

const Transition.is_from := fn(transition: *Transition($State, $S), state: State) -> b8 {
    if let .some(from) := transition.from {
        return from == state;
    }
    return transition.is_reentrant or transition.to != state;
};

/// One agent's change in a pass over many.
pub const Changed := struct(State: type) {
    index: u32;
    change: Change(State);
};

/// Steps `places[index]` for `subjects[index]`, and appends what changed to `changed` in that order. The agents are
/// stepped in chunks on all the cores: each agent is written by its own chunk alone, and what changed is gathered in
/// chunk order, so the result is the one of a single thread.
pub const Machine.step_all := fn(
    machine: *Machine($State, $S),
    places: Slice(*mut Place(State)),
    subjects: Slice(*S),
    seconds: f32,
    changed: *mut list.DynamicArray(Changed(State)),
) -> Result(void, arena.OutOfMemory)
requires places.count == subjects.count
{
    @trace("behaviour.machine.step_all") {
        let chunks_count := (places.count + STEP_CHUNK_AGENTS - 1) / STEP_CHUNK_AGENTS;
        let found := context.temporary.push_uninitialized(Changed(State), places.count)!;
        let counts := context.temporary.push_uninitialized(u64, chunks_count)!;
        for chunk in 0 .. chunks_count {
            counts[chunk] = CHUNK_NOT_STEPPED;
        }
        machine.chunks_step_spread(places, subjects, seconds, found, counts);
        // A thread that did not start leaves its chunks here, and so does a run with one chunk alone.
        for chunk in 0 .. chunks_count {
            if counts[chunk] == CHUNK_NOT_STEPPED {
                machine.chunk_step(places, subjects, seconds, found, counts, chunk);
            }
        }
        let mut changes_count: u64 = 0;
        for chunk in 0 .. chunks_count {
            changes_count += counts[chunk];
        }
        changed.reserve(changed.items.count + changes_count)!;
        for chunk in 0 .. chunks_count {
            let first := chunk * STEP_CHUNK_AGENTS;
            changed.append(found[first .. first + counts[chunk]])!;
        }
    }
};

/// How many agents one chunk of `step_all` steps, which one thread takes whole.
const STEP_CHUNK_AGENTS: u64 = 256;

/// The count of a chunk that no thread has stepped yet, one more than a chunk can hold.
const CHUNK_NOT_STEPPED: u64 = STEP_CHUNK_AGENTS + 1;

/// Steps the chunks on one thread each, lane by lane, where there are two chunks or more and cores for them.
const Machine.chunks_step_spread := fn(
    machine: *Machine($State, $S),
    places: Slice(*mut Place(State)),
    subjects: Slice(*S),
    seconds: f32,
    found: Slice(*mut Changed(State)),
    counts: Slice(*mut u64),
) {
    let lanes := math.min(cpu.logical_count(), counts.count);
    if lanes < 2 {
        return;
    }
    // A group that fails to start a thread has stepped what its threads got to, and `step_all` steps the rest.
    _ = thread.group(
        fn[machine, places, subjects, seconds, found, counts, lanes](workers) {
            for lane in 0 .. lanes {
                workers.spawn(
                    .{ name = f"machine {lane}", context = context.for_thread(.{}) },
                    fn[machine, places, subjects, seconds, found, counts, lane, lanes]() {
                        let mut chunk := lane;
                        while chunk < counts.count limit none {
                            machine.chunk_step(places, subjects, seconds, found, counts, chunk);
                            chunk += lanes;
                        }
                    },
                )!;
            }
        },
    );
};

/// Steps the agents of one chunk, and puts what changed in `found` from the chunk's first agent on, its count in
/// `counts`.
const Machine.chunk_step := fn(
    machine: *Machine($State, $S),
    places: Slice(*mut Place(State)),
    subjects: Slice(*S),
    seconds: f32,
    found: Slice(*mut Changed(State)),
    counts: Slice(*mut u64),
    chunk: u64,
) {
    let first := chunk * STEP_CHUNK_AGENTS;
    let end := math.min(first + STEP_CHUNK_AGENTS, places.count);
    let mut count: u64 = 0;
    for index in first .. end {
        if let .some(change) := machine.step(&mut places[index], &subjects[index], seconds) {
            found[first + count] = .{ index = convert.exact(u32, index), change };
            count += 1;
        }
    }
    counts[chunk] = count;
};

// LIVE VIEW

const IN_STATE: u64 = 0;

/// "not started", then the states in the order the enum declares them.
const Place.STATE_NAMES: String[meta.values(State).count + 1] = state_names(State);

/// What `context.live` shows of one agent's place, for an agent somebody watches: its state by name and the time in it.
pub const Place.KIND: live.Kind = .{
    name = "behaviour machine",
    numbers = .{ .{ name = "in this state", unit = .nanoseconds } },
    states = Place(State).STATE_NAMES[..],
};

const state_names := fn(State: type) -> String[meta.values(State).count + 1] {
    let mut names := meta.default(String[meta.values(State).count + 1]);
    names[0] = "not started";
    let mut count: u64 = 1;
    unroll for variant in meta.variants(State) {
        names[count] = variant.name;
        count += 1;
    }
    return names;
};

/// Writes a place into an object that its holder opened once: `context.live.open(&Place(Patrol).KIND, name)`. A place
/// is a plain value that a save copies, so it lists nothing itself, and the object stands beside it, never in what is
/// saved. Call it on the thread that steps the place, after the last step of a frame and after a load, and close the
/// object on that thread where the place ends.
pub const Place.show := fn(place: *Place($State), object: live.Object) {
    let position := if let .some(state) := place.state { position_of(state) + 1 } else { 0 };
    context.live.state_set(object, position);
    context.live.set(object, IN_STATE, shown.nanoseconds(place.seconds));
};

const AGENTS: u64 = 0;
const NOT_STARTED: u64 = 1;
const LONGEST: u64 = 2;
const STATE_FIRST: u64 = 3;
/// The states that have a number of their own. Of a machine with more, the last number counts all the rest.
const STATES_SHOWN_MAX: u64 = live.NUMBERS_MAX - STATE_FIRST;

const states_shown := fn(State: type) -> u64 {
    return math.min(meta.values(State).count, STATES_SHOWN_MAX);
};

const Place.TABLE_NUMBERS: live.Number[STATE_FIRST + states_shown(State)] = table_numbers(State);

/// What `context.live` shows of a whole table of places: how many agents stand in which state. One object for all of
/// them, since a crowd has thousands and the registry holds `live.OBJECTS_MAX` of everything a program has open.
pub const Place.TABLE_KIND: live.Kind = .{ name = "behaviour machines", numbers = Place(State).TABLE_NUMBERS[..] };

const table_numbers := fn(State: type) -> live.Number[STATE_FIRST + states_shown(State)] {
    let mut numbers := meta.default(live.Number[STATE_FIRST + states_shown(State)]);
    numbers[AGENTS] = .{ name = "agents" };
    numbers[NOT_STARTED] = .{ name = "not started" };
    numbers[LONGEST] = .{ name = "longest in one state", unit = .nanoseconds };
    let mut count: u64 = 0;
    unroll for variant in meta.variants(State) {
        if count < STATES_SHOWN_MAX {
            numbers[STATE_FIRST + count] = .{ name = variant.name };
        }
        count += 1;
    }
    if count > STATES_SHOWN_MAX {
        numbers[STATE_FIRST + STATES_SHOWN_MAX - 1] = .{ name = "in other states" };
    }
    return numbers;
};

/// Writes a table of places into an object that its holder opened: `context.live.open(&Place(Patrol).TABLE_KIND,
/// name)`. The rules of `Place.show` hold here too. It walks the table once, so once a frame is enough. An agent that
/// is out of the game counts until it leaves the table.
pub const places_show := fn(places: Slice(*Place($State)), object: live.Object) {
    let mut counts: u64[STATE_FIRST + states_shown(State)] = meta.zero(u64[STATE_FIRST + states_shown(State)]);
    let mut longest: f64 = 0.0;
    for place in places {
        let number := if let .some(state) := place.state {
            STATE_FIRST + math.min(position_of(state), STATES_SHOWN_MAX - 1)
        } else {
            NOT_STARTED
        };
        counts[number] += 1;
        longest = math.max(longest, place.seconds);
    }
    counts[AGENTS] = places.count;
    counts[LONGEST] = shown.nanoseconds(longest);
    for number in 0 .. counts.count {
        context.live.set(object, number, counts[number]);
    }
};

/// Why a transition out of the present state was not taken yet.
pub const Refusal := struct(State: type, S: type) {
    transition: u32;
    to: State;
    /// How much longer it waits, 0 when only the condition holds it back.
    seconds_left: f64;
    condition: Slice(*condition.Line(S.Check));
};

/// Every transition open to `place` with what holds it back, for a debug window. It takes the array and each
/// explanation from `memory` and gives none back, so pass `context.temporary` or an arena that is reset or scoped
/// once the window has drawn.
pub const Machine.refusals := fn(
    machine: *Machine($State, $S),
    memory: *mut arena.Arena,
    place: *Place(State),
    subject: *S,
) -> Result(Slice(*Refusal(State, S)), arena.OutOfMemory) {
    let mut refusals := list.DynamicArray(Refusal(State, S)).create(memory);
    let .some(state) := place.state else {
        return .value(refusals.items);
    };
    refusals.reserve(machine.transitions.count)!;
    for index in 0 .. machine.transitions.count {
        let transition := &machine.transitions[index];
        if transition.is_from(state) {
            _ = refusals.push(
                .{
                    transition = convert.exact(u32, index),
                    to = transition.to,
                    seconds_left = math.max(transition.after_seconds - place.seconds, 0.0),
                    condition = explain(memory, &transition.when, subject)!,
                },
            )!;
        }
    }
    return .value(refusals.items);
};
