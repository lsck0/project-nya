//! The console of a running program: it takes the commands of a person, a script, a key or an agent, runs them on the
//! thread that ticks it, and keeps what each answered.
//!
//! Everything goes one way in, `submit`, and one way out, `answer`, so a surface is a few lines. `allows` alone decides who
//! runs or sees what, and everything that shows a command, a variable or a notice asks it.
//!
//! A recording holds what came from outside with its tick, whether it came between two ticks or within one, and the times
//! the console read. A replay hands all of it in again, so the same commands run in the same order and end the same, at
//! whatever speed it goes. What a command itself asks of the console it asks again. The replay has runs, scripts, bindings
//! and cooldowns of its own, and the live ones stand still until it stops.
scope shell;

const arena := scope "std/arena";
const calls := scope "std/console/call";
const cli := scope "std/cli";
const commands := scope "std/console/command";
const convert := scope "std/convert";
const error := scope "std/error";
const follow := scope "std/console/follow";
const hash := scope "std/hash";
const heap := scope "std/heap";
const io := scope "std/io";
const iter := scope "std/iter";
const line := scope "std/console/line";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const names := scope "std/console/name";
const process := scope "std/process";
const serde := scope "std/serde";
const share := scope "std/share";
const storage := scope "std/memory";
const text := scope "std/text";
const time := scope "std/time";
const trace := scope "std/trace";
const variables := scope "std/console/variable";

/// The most `Options.runs_max` may be: commands that wait, run or hold an answer nobody released. Each script has a place
/// of its own beside these.
pub const RUNS_MAX: u64 = 64;
/// Of one caller. The person at the program is not counted.
pub const RUNS_PER_CALLER_MAX: u64 = 8;
pub const COOLDOWNS_MAX: u64 = 512;
pub const OFFERS_MAX: u64 = 32;
pub const BINDINGS_MAX: u64 = 64;
pub const SCRIPTS_MAX: u64 = 8;
pub const SCRIPTS_PER_CALLER_MAX: u64 = 2;
pub const STATEMENTS_MAX: u64 = 256;
pub const FOLLOWED_MAX: u64 = 64;
pub const FOLLOWED_PER_CALLER_MAX: u64 = 8;
pub const NOTICES_MAX: u64 = 256;
pub const NOTICE_BYTES_MAX: u64 = 512;
/// Of what one command of a script answered, so that one long answer does not push out what others were told.
const SCRIPT_LINES_MAX: u64 = 64;
pub const RECORDED_MAX: u64 = 65536;
/// Of the JSON a program sends in place of a line.
pub const ARGUMENTS_BYTES_MAX: u64 = 65536;
/// The most ticks a command holds its answer for anyone but the person at the program: ten minutes at 60 a second.
pub const HELD_TICKS_MAX: u64 = 36000;
/// Memory is reserved whole and taken as it is used, and where an address has 32 bits there is little to reserve.
const IS_WIDE: b8 = meta.size_of(*u8) == 8;
/// Of what a lane has beside the memory of its runs and scripts.
const LANE_BYTES_MAX: u64 = 4194304;
/// Refusals logged one by one in a tick. The rest are counted in one line.
const REFUSALS_LOGGED_MAX: u64 = 8;
const REASON_BYTES_MAX: u64 = 512;

const CONSOLE: live.Kind = .{
    name = "console",
    numbers = .{
        .{ name = "runs" },
        .{ name = "done" },
        .{ name = "failed" },
        .{ name = "refused" },
        .{ name = "bindings" },
        .{ name = "recorded" },
        .{ name = "notices", bound = .overwrites },
        .{ name = "followed" },
    },
    states = .{ "open", "recording", "replaying" },
};

const Number := enum u64 {
    runs;
    done;
    failed;
    refused;
    bindings;
    recorded;
    notices;
    followed;
};

const RUN: live.Kind = .{
    name = "console command",
    numbers = .{ .{ name = "ticks held" } },
    states = .{ "waiting", "running", "held", "answered" },
};

/// What somebody wants to run or to see.
pub const Subject := union {
    command: *commands.Information;
    variable: *variables.Information;
    notice: *Notice;
};

pub const Options := struct {
    memory: *mut arena.Arena = context.allocator;
    /// Of the entry in `context.live`.
    name: String = "console";
    /// Commands that wait, run or hold an answer nobody released.
    runs_max: u64 = RUNS_MAX;
    /// What one command may take, its answer among it. One that needs more fails. So much is reserved for each place, and
    /// once more while a replay stands.
    run_bytes_max: u64 = if IS_WIDE { 16777216 } else { 1048576 };
    script_bytes_max: u64 = 1048576;
    /// Reserved with the first recording.
    recording_bytes_max: u64 = if IS_WIDE { 268435456 } else { 16777216 };
    /// Where commands of remote callers write and read files, empty for nowhere.
    directory: String = "";
    /// Keeps the texts that variables are set to, also after the console closed. Without one no text is set. A text in it
    /// stands until the next `set` of its variable, so whoever keeps one for longer copies it. While a recording stands,
    /// every text a variable had since stands too, so the program may put a state back that it kept.
    texts: ?*mut heap.Heap = .none;
    /// Asked last, for a program with rules of its own, as those of `std/permission`. It can only take away.
    permits: ?fn(caller: *calls.Caller, subject: *Subject) -> b8 = .none;
};

/// The console, copied as a pointer is. One thread owns it: the one that calls `tick`.
pub const Console := struct {
    state: *mut State;
};

const State := struct {
    options: Options;
    object: live.Object = .{};
    /// The live one and the one of a replay, which is empty while there is none.
    lanes: Slice(*mut Lane);
    /// The lane that ticks.
    current: u64 = 0;
    offers: list.Fixed(meta.Any, OFFERS_MAX) = .{};
    texts: variables.Texts = .{};
    notices: Slice(*mut Notice);
    notices_count: u64 = 0;
    /// The JSON Schema of each command's arguments, by its position, written when first asked for.
    schemas: Slice(*mut ?String);
    /// Made with the first recording, and emptied when one begins.
    recorded_memory: ?arena.Arena = .none;
    recorded: Recorded = .{};
    is_recording: b8 = false;
    replayed: Recording = .{};
    replayed_next: Position = .{};
    /// How many replays there were.
    replays: u64 = 0;
    /// The tick to go on from once a replay stops.
    tick_live: u64 = 0;
    tick: u64 = 0;
    phase: Phase = .between;
    /// How many commands run inside each other now. What they ask of the console is no input of its own.
    depth: u64 = 0;
    refusals: u64 = 0;
    /// When a trace that a command began ends, by the clock.
    trace_until: ?time.Duration = .none;
};

const Lane := struct {
    /// Of the first of `runs`, so that a ticket says which lane it is of.
    first: u64;
    /// Of all but the runs and scripts themselves, `.none` for a lane that is not made.
    memory: ?arena.Arena = .none;
    /// `Options.runs_max` for callers, then one for each script.
    runs: Slice(*mut Run) = .{};
    runs_shares: share.Shares = .{ key = (0, 0), entries = .{} };
    scripts: Slice(*mut Script) = .{};
    scripts_shares: share.Shares = .{ key = (0, 0), entries = .{} };
    scripts_started: u64 = 0;
    /// How many of `runs`, `scripts` and `bindings` are taken, so that a tick with none takes no look at the places.
    runs_taken: u64 = 0;
    scripts_taken: u64 = 0;
    bindings_taken: u64 = 0;
    bindings: Slice(*mut Binding) = .{};
    followed: list.Fixed(Followed, FOLLOWED_MAX) = .{};
    followed_shares: share.Shares = .{ key = (0, 0), entries = .{} };
    cooldowns: list.Fixed(Cooldown, COOLDOWNS_MAX) = .{};
    submitted: u64 = 0;
};

/// The first place of a script.
const Lane.callers_places := fn(lane: *Lane) -> u64 {
    return lane.runs.count - SCRIPTS_MAX;
};

/// The most places of one lane, by which tickets tell the lanes apart.
const PLACES: u64 = RUNS_MAX + SCRIPTS_MAX;
const LIVE: u64 = 0;
const REPLAY: u64 = 1;

const Stage := enum u64 {
    waiting;
    running;
    held;
    answered;
};

const Run := struct {
    memory: arena.Arena;
    is_taken: b8 = false;
    /// Grows as the place is released, so a ticket kept too long finds nothing.
    generation: u64 = 1;
    /// The order of submission, in which they run.
    sequence: u64 = 0;
    /// Whom the place is counted for, 0 for nobody.
    holder: u64 = 0;
    /// Came out of a recording, so nobody asks for its answer.
    is_replayed: b8 = false;
    /// A command asked for it while it ran, so a replay asks again.
    is_nested: b8 = false;
    stage: Stage = .waiting;
    caller: calls.Caller = .{ origin = .terminal };
    /// Its place in `commands.INFORMATION`.
    command: u64 = 0;
    given: commands.Given = .{ words = .{} };
    is_secret: b8 = false;
    /// Its caller went away while it ran, so it is freed as soon as it does not run.
    is_orphan: b8 = false;
    out: io.Writer = .{};
    call: ?*mut calls.Call = .none;
    ticks_held: u64 = 0;
    started: time.Duration = .{};
    answer: Answer = .{};
    object: live.Object = .{};
};

/// A command that was taken, by which its answer is asked for.
pub const Ticket := struct {
    index: u64 = 0;
    /// 0 only in the default, which names nothing.
    generation: u64 = 0;
};

pub const Status := enum u8 {
    done;
    /// The arguments do not read, and the text says how they are written.
    usage;
    failed;
    /// It ran for this caller, or for anyone, a moment ago.
    cooling;
    /// It held its answer longer than it said it would.
    timed_out;
    /// Nobody waited for it any more, it was given up for another caller, or the console closed.
    cancelled;
};

/// It stands until its ticket is released.
pub const Answer := struct {
    command: String = "";
    status: Status = .done;
    /// What the command wrote, or why it failed.
    text: String = "";
    /// Whether `text` may hold a word that was to stay secret, so that only the caller sees it.
    is_secret: b8 = false;
    /// The same as JSON, empty where it answers text alone.
    data: String = "";
    attachments: Slice(*calls.Attachment) = .{};
    took: time.Duration = .{};
    /// How long the caller waits, where the status is `cooling`.
    wait: time.Duration = .{};
};

/// Why a command was not taken.
pub const Refused := union {
    nothing;
    line: line.LineError;
    /// Nobody has the name, or not for this caller. The nearest that this caller may run.
    unknown: ?String;
    /// The role, the effect, the place it may be run from, or the program's own rule. The log says which.
    not_permitted: String;
    /// So many commands of this caller stand already, or all places are the program's own.
    full;
    arguments_too_long: u64;
    /// The commands come from a recording for now.
    replaying;
    out_of_memory;
};

/// The name that was asked for is left out, which may be a password typed in the wrong place.
pub const Refused.format := fn(refused: *Refused, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(
        switch *refused {
            case .nothing: { "there is no command in this" };
            case .line(failure): { f"{failure}" };
            case .unknown(.some(near)): { f"no command has this name, did you mean `{near}`?" };
            case .unknown(.none): { "no command has this name, `help` lists them" };
            case .not_permitted(name): { f"you may not run `{name}`" };
            case .full: { "too many commands stand already" };
            case .arguments_too_long(count): {
                f"the arguments have {count} bytes, and {ARGUMENTS_BYTES_MAX} are the most"
            };
            case .replaying: { "a recording is being replayed, which takes no command" };
            case .out_of_memory: { "no memory is left for a command" };
        },
    )!;
};

/// The caller of a cooldown is kept as a number alone.
pub const Cooldown := struct {
    command: u64;
    /// 0 for all callers together.
    caller: u64;
    until: time.Duration;
};

/// Its texts stand in it, so that binding again and again takes no memory.
const Binding := struct {
    is_taken: b8 = false;
    name: u8[names.NAME_BYTES_MAX] = .{};
    name_count: u64 = 0;
    line: u8[line.LINE_BYTES_MAX] = .{};
    line_count: u64 = 0;
    options: BindOptions = .{};
    was_true: b8 = false;
};

const Binding.name_text := fn(binding: *Binding) -> String {
    return .{ start = &binding.name[0], count = binding.name_count };
};

const Binding.line_text := fn(binding: *Binding) -> String {
    return .{ start = &binding.line[0], count = binding.line_count };
};

pub const BindOptions := struct {
    /// Asked each tick; the line runs on the tick it becomes true, with the rights of the person at the program. A binding
    /// without one waits for `Console.fire`, which an engine calls for a key.
    condition: ?fn(state: ?meta.Any) -> b8 = .none;
    state: ?meta.Any = .none;
};

pub const Followed := struct {
    /// Whom it is said to.
    audience: u64;
    caller: KeptCaller;
    subject: follow.Subject;
    name: u8[FOLLOWED_BYTES_MAX] = .{};
    name_count: u64 = 0;
    /// Of the words it was last said with.
    seen: ?u64 = .none;
};

const FOLLOWED_BYTES_MAX: u64 = 256;

const Followed.words := fn(followed: *Followed) -> String {
    return .{ start = &followed.name[0], count = followed.name_count };
};

/// A caller with the texts that say who it is, for what outlives a command. Rights are asked again with it.
pub const KeptCaller := struct {
    caller: calls.Caller;
    id: u8[calls.CALLER_BYTES_MAX] = .{};
    name: u8[calls.CALLER_BYTES_MAX] = .{};
};

const KeptCaller.create := fn(caller: *calls.Caller) -> KeptCaller {
    let mut kept: KeptCaller = .{ caller = *caller };
    kept.caller.id.count = text_keep(kept.id[..], caller.id);
    kept.caller.name.count = text_keep(kept.name[..], caller.name);
    return kept;
};

const KeptCaller.view := fn(kept: *KeptCaller) -> calls.Caller {
    let mut caller := kept.caller;
    caller.id = .{ start = &kept.id[0], count = kept.caller.id.count };
    caller.name = .{ start = &kept.name[0], count = kept.caller.name.count };
    caller.channel = "";
    caller.prefix = "";
    return caller;
};

/// Gives how many bytes it kept, whole characters.
const text_keep := fn(room: Slice(*mut u8), words: String) -> u64 {
    let kept := text.truncate(words, room.count);
    storage.copy(room[..kept.count], kept.bytes());
    return kept.count;
};

const Script := struct {
    memory: arena.Arena;
    is_taken: b8 = false;
    source: String = "";
    statements: Slice(*line.Statement) = .{};
    next: u64 = 0;
    ticket: ?Ticket = .none;
    caller: calls.Caller = .{ origin = .script };
    /// The order in which they began.
    sequence: u64 = 0;
    holder: u64 = 0;
    ends_program: b8 = false;
};

pub const ScriptOptions := struct {
    caller: calls.Caller = .{ origin = .script, role = .owner, effect_most = .destroys, name = "script" };
    /// Ends the program with exit code 1 when a line fails, for a script it was started with. Not in a replay.
    ends_program: b8 = false;
};

pub const ScriptError := union {
    /// So many of this caller run already, or all places are the program's own.
    too_many_scripts;
    /// It has more than `STATEMENTS_MAX` commands or half of `Options.script_bytes_max`, so none of them runs.
    too_long;
    replaying;
    out_of_memory;
};

/// A line the console says on its own: what is followed moved, a script answered or failed. It is for one caller alone.
pub const Notice := struct {
    /// How many came before it.
    sequence: u64 = 0;
    tick: u64 = 0;
    /// The caller it is for as `Console.holder` counts them, 0 for the person at the program.
    audience: u64 = 0;
    bytes: u8[NOTICE_BYTES_MAX] = .{};
    count: u64 = 0;
    /// Whether it had more than `NOTICE_BYTES_MAX` bytes.
    is_cut: b8 = false;
};

pub const Notice.words := fn(notice: *Notice) -> String {
    return .{ start = &notice.bytes[0], count = notice.count };
};

/// Whether something came between two ticks or while a tick asked the conditions.
pub const Phase := enum u8 {
    between;
    asking;
};

/// What came from outside.
pub const Entered := union {
    command: struct {
        caller: calls.Caller;
        input: commands.Input;
        /// By `Console.run`, so not in a tick.
        runs_now: b8;
    };
    /// The command taken as this one was released before it answered, or it was asked for by another command.
    released: u64;
    script: struct {
        source: String;
        lines: String;
        caller: calls.Caller;
    };
    bound: struct {
        name: String;
        line: String;
    };
    unbound: String;
    /// `Console.forget`.
    forgotten: calls.Caller;
};

pub const Entry := struct {
    /// The last tick that had begun.
    tick: u64;
    phase: Phase;
    entered: Entered;
};

/// How a command ended, by which a replay is judged.
pub const Outcome := struct {
    tick: u64;
    command: u64;
    status: Status;
};

pub const Bound := struct {
    name: String;
    line: String;
};

const Recorded := struct {
    tick: u64 = 0;
    /// `Lane.submitted` when it began.
    submitted: u64 = 0;
    cooldowns: Slice(*Cooldown) = .{};
    bindings: Slice(*Bound) = .{};
    entries: list.DynamicArray(Entry) = .{};
    times: list.DynamicArray(time.Duration) = .{};
    outcomes: list.DynamicArray(Outcome) = .{};
    followed: Slice(*Followed) = .{};
    lost: u64 = 0;
    /// The log says once that there is no room.
    is_full: b8 = false;
};

pub const Recording := struct {
    /// The tick it began after.
    tick: u64 = 0;
    entries: Slice(*Entry) = .{};
    /// Each time the console read, in order, by which cooldowns count.
    times: Slice(*time.Duration) = .{};
    outcomes: Slice(*Outcome) = .{};
    /// What stood when it began.
    cooldowns: Slice(*Cooldown) = .{};
    bindings: Slice(*Bound) = .{};
    followed: Slice(*Followed) = .{};
    /// What numbers the callers of `cooldowns`.
    key: (u64, u64) = (0, 0);
    /// What it does not hold, so that a replay goes another way: it had a secret, or there was no room.
    lost: u64 = 0;
};

/// How far a replay has come.
const Position := struct {
    entry: u64 = 0;
    time: u64 = 0;
    outcome: u64 = 0;
    has_differed: b8 = false;
};

pub const CreateError := union {
    out_of_memory;
    /// The system gives no randomness.
    unavailable;
};

pub const Console.create := fn(
    options: Options = .{},
    site: meta.Location = meta.caller(),
) -> Result(Console, CreateError)
requires options.runs_max > 0 and options.runs_max <= RUNS_MAX
{
    let state := options.memory.push(State)!;
    let lanes := options.memory.push_slice(Lane, 2)!;
    lanes[LIVE] = lane_create(&options, LIVE)!;
    defer(.error) lane_destroy(&mut lanes[LIVE], site);
    lanes[REPLAY] = .{ first = PLACES };
    *state = .{
        options,
        lanes,
        texts = .{
            memory = options.texts,
            held = options.memory.push_slice(Slice(*mut u8), variables.INFORMATION.count)!,
        },
        notices = options.memory.push_slice(Notice, NOTICES_MAX)!,
        schemas = options.memory.push_slice(?String, commands.INFORMATION.count)!,
    };
    state.object = context.live.open(&CONSOLE, options.name, site);
    context.live.capacity_set(state.object, meta.enum_value(Number.runs), options.runs_max);
    context.live.capacity_set(state.object, meta.enum_value(Number.bindings), BINDINGS_MAX);
    context.live.capacity_set(state.object, meta.enum_value(Number.recorded), RECORDED_MAX);
    context.live.capacity_set(state.object, meta.enum_value(Number.notices), NOTICES_MAX);
    context.live.capacity_set(state.object, meta.enum_value(Number.followed), FOLLOWED_MAX);
    return .value(.{ state });
};

const lane_create := fn(options: *Options, number: u64) -> Result(Lane, CreateError) {
    let mut memory := arena.Arena.create(.{ name = "console lane", capacity_bytes = LANE_BYTES_MAX })!;
    defer(.error) memory.destroy();
    let runs := memory.push_slice(Run, options.runs_max + SCRIPTS_MAX)!;
    let scripts := memory.push_slice(Script, SCRIPTS_MAX)!;
    let bindings := memory.push_slice(Binding, BINDINGS_MAX)!;
    let runs_shares := share.Shares.create(&mut memory, RUNS_MAX)!;
    let scripts_shares := share.Shares.create(&mut memory, SCRIPTS_MAX)!;
    let followed_shares := share.Shares.create(&mut memory, FOLLOWED_MAX)!;
    let mut runs_made: u64 = 0;
    let mut scripts_made: u64 = 0;
    defer(.error) {
        for run in runs[..runs_made] {
            run.memory.destroy();
        }
        for script in scripts[..scripts_made] {
            script.memory.destroy();
        }
    }
    for run in runs {
        *run = .{ memory = arena.Arena.create(.{ name = "console run", capacity_bytes = options.run_bytes_max })! };
        runs_made += 1;
    }
    for script in scripts {
        *script = .{
            memory = arena.Arena.create(.{ name = "console script", capacity_bytes = options.script_bytes_max })!,
        };
        scripts_made += 1;
    }
    return .value(
        .{
            first = number * PLACES,
            memory = .some(memory),
            runs,
            runs_shares,
            scripts,
            scripts_shares,
            bindings,
            followed_shares,
        },
    );
};

const lane_destroy := fn(lane: *mut Lane, site: meta.Location) {
    for run in lane.runs {
        run.memory.destroy(site);
    }
    for script in lane.scripts {
        script.memory.destroy(site);
    }
    let mut memory := lane.memory;
    *lane = .{ first = lane.first };
    if let .some(held) := &mut memory {
        held.destroy(site);
    }
};

/// What still waits or holds its answer is dropped, and the log names it. No command closes the console it runs on. The
/// texts that variables were set to stay with the program.
#resource.Release
pub const Console.close := fn(console: Console, site: meta.Location = meta.caller())
requires console.state.depth == 0
{
    let state := console.state;
    console.replay_stop(site);
    state.is_recording = false;
    lane_clear(state, &mut state.lanes[LIVE], "the console closed");
    if state.trace_until is .some(_) {
        trace_end(state, "the console closed");
    }
    // No recording stands any more.
    state.texts.close();
    lane_destroy(&mut state.lanes[LIVE], site);
    if state.lanes[REPLAY].memory is .some(_) {
        lane_destroy(&mut state.lanes[REPLAY], site);
    }
    context.live.close(state.object, site);
    if let .some(memory) := &mut state.recorded_memory {
        memory.destroy(site);
    }
};

/// Leaves nothing in it: no run, script, binding or cooldown.
const lane_clear := fn(state: *mut State, lane: *mut Lane, why: String) {
    for run in lane.runs {
        if run.is_taken {
            run_give_up(state, lane, run, why);
        }
    }
    for script in lane.scripts {
        if script.is_taken {
            script_end(lane, script);
        }
    }
    for binding in lane.bindings {
        binding.is_taken = false;
    }
    lane.bindings_taken = 0;
    for held in lane.followed.view() {
        lane.followed_shares.remove(held.audience);
    }
    lane.cooldowns.clear();
    lane.followed.clear();
    lane.submitted = 0;
    lane.scripts_started = 0;
};

const lane_of := fn(state: *mut State) -> *mut Lane {
    return &mut state.lanes[state.current];
};

/// The lane of a command that asks, and the live one for whoever asks from outside, also during a replay.
const lane_asked := fn(state: *mut State) -> *mut Lane {
    return if is_outside(state) { &mut state.lanes[LIVE] } else { lane_of(state) };
};

const is_replaying := fn(state: *State) -> b8 {
    return state.current == REPLAY;
};

/// Whether something is handed in from outside, and not by a command that runs.
const is_outside := fn(state: *State) -> b8 {
    return state.depth == 0;
};

/// Gives commands what they work on: `console.offer(&mut router)` for those of `std/http`. It replaces the one of the
/// same type, and must live as long as the console.
pub const Console.offer := fn(console: Console, value: *mut $T) -> Result(void, union { full; }) {
    for held in console.state.offers.view() {
        if meta.cast_mut(T, *held) is .some(_) {
            *held = meta.any(value);
            return;
        }
    }
    console.state.offers.push(meta.any(value))!;
};

pub const Console.offered := fn(console: Console, T: type) -> ?*mut T {
    for held in console.state.offers.view() {
        if let .some(value) := meta.cast_mut(T, *held) {
            return .some(value);
        }
    }
    return .none;
};

pub const Console.directory := fn(console: Console) -> String {
    return console.state.options.directory;
};

pub const Console.texts := fn(console: Console) -> *mut variables.Texts {
    return &mut console.state.texts;
};

pub const Console.tick_number := fn(console: Console) -> u64 {
    return console.state.tick;
};

/// The JSON Schema of the arguments of the command at `position`. It depends on the command's type alone, so it is
/// written once, into the memory of the console, and every listing of the tools after that reads it.
pub const Console.schema := fn(console: Console, position: u64) -> Result(String, serde.Error) {
    let state := console.state;
    let kept := &mut state.schemas[position];
    if let .some(written) := *kept {
        return .value(written);
    }
    let mut schema := text.Buffer.create(state.options.memory);
    commands.schema_write(position, &mut schema)!;
    *kept = .some(schema.view());
    return .value(schema.view());
};

// Who may do what.

/// Whether `caller` may run or see it. Every way a console tells something asks this and nothing else.
pub const Console.allows := fn(console: Console, caller: *calls.Caller, subject: Subject) -> b8 {
    return forbids(console, caller, &subject) is .none;
};

/// The reason, for the log alone.
const forbids := fn(console: Console, caller: *calls.Caller, subject: *Subject) -> ?String {
    switch *subject {
        case .command(command): {
            if not caller.role.covers(command.role) {
                return .some("role");
            }
            if meta.enum_value(command.effect) > meta.enum_value(caller.effect_most) {
                return .some("effect");
            }
            if caller.origin.is_remote() and not command.is_remote {
                return .some("remote");
            }
        };
        case .variable(variable): {
            if not caller.role.covers(variable.role) {
                return .some("role");
            }
        };
        case .notice(notice): {
            if console.holder(caller) != notice.audience {
                return .some("audience");
            }
        };
    }
    return program_forbids(console, caller, subject);
};

/// What the program's own `permits` says, the last word on every subject.
const program_forbids := fn(console: Console, caller: *calls.Caller, subject: *Subject) -> ?String {
    if let .some(permits) := console.state.options.permits and not permits(caller, subject) {
        return .some("program");
    }
    return .none;
};

/// The number one connection of one caller is counted under and told by, 0 for the person at the program.
pub const Console.holder := fn(console: Console, caller: *calls.Caller) -> u64 {
    if caller.is_program() {
        return 0;
    }
    let id := if caller.id.count > 0 { caller.id } else { caller.name };
    // The texts stand last, so no id can be written that reads as another's.
    let mut room: u8[calls.CALLER_BYTES_MAX + 64] = .{};
    let mut out := io.Writer.over(room[..]);
    _ = out.write(f"{caller.origin}/{caller.session}/{text.truncate(id, calls.CALLER_BYTES_MAX)}");
    return console.state.lanes[LIVE].followed_shares.holder_of(out.written().bytes());
};

/// The same person over every connection.
const person_of := fn(lane: *Lane, caller: *calls.Caller) -> u64 {
    let id := if caller.id.count > 0 { caller.id } else { caller.name };
    return lane.runs_shares.holder_of(f"{caller.origin}/{id}".bytes());
};

// Time and what is recorded.

/// The clock, and in a replay what the clock said at this place of the recording.
const moment := fn(state: *mut State, lane: *Lane) -> time.Duration {
    if lane.first == PLACES {
        let times := state.replayed.times;
        if state.replayed_next.time < times.count {
            state.replayed_next.time += 1;
            return times[state.replayed_next.time - 1];
        }
        differs(state, "it reads the time more often");
        return if times.count > 0 { times[times.count - 1] } else { .{} };
    }
    let now := context.clock.elapsed();
    if state.is_recording and state.recorded.times.push(now) is .error(_) {
        state.recorded.lost += 1;
    }
    return now;
};

/// Said once, since everything behind the first difference may be another.
const differs := fn(state: *mut State, how: String) {
    if not state.replayed_next.has_differed {
        state.replayed_next.has_differed = true;
        log.error(
            "a console replay goes another way than the recording",
            .{ tick = state.tick, how, lost = state.replayed.lost },
        );
    }
};

const outcome_keep := fn(state: *mut State, lane: *Lane, run: *Run) {
    let outcome: Outcome = .{ tick = state.tick, command = run.command, status = run.answer.status };
    if lane.first == PLACES {
        let at := state.replayed_next.outcome;
        state.replayed_next.outcome += 1;
        let is_same := at < state.replayed.outcomes.count and state.replayed.outcomes[at] == outcome;
        if not is_same {
            differs(state, f"`{run.answer.command}` ended as {outcome.status}");
        }
    } else if state.is_recording and state.recorded.outcomes.push(outcome) is .error(_) {
        state.recorded.lost += 1;
    }
};

const entry_keep := fn(state: *mut State, entered: Entered) {
    if not state.is_recording or not is_outside(state) {
        return;
    }
    let is_kept := state.recorded.entries.items.count < RECORDED_MAX and entry_push(state, &entered) is .value(_);
    if not is_kept {
        state.recorded.lost += 1;
        if not state.recorded.is_full {
            state.recorded.is_full = true;
            log.warn("a console recording is full", .{ entries = state.recorded.entries.items.count });
        }
    }
    context.live.set(state.object, meta.enum_value(Number.recorded), state.recorded.entries.items.count);
};

const entry_push := fn(state: *mut State, entered: *Entered) -> Result(void, arena.OutOfMemory) {
    let .some(memory) := &mut state.recorded_memory else {
        unreachable("a recording has its memory");
    };
    let kept: Entered = switch *entered {
        case .command(command): {
            let input: commands.Input = switch command.input {
                case .line(source): { .line(arena.print(memory, source)!) };
                case .tool(tool): {
                    .tool(.{ name = arena.print(memory, tool.name)!, arguments = arena.print(memory, tool.arguments)! })
                };
            };
            .command(.{ caller = command.caller.copy(memory)!, input, runs_now = command.runs_now })
        };
        case .released(sequence): { .released(sequence) };
        case .script(script): {
            .script(
                .{
                    source = arena.print(memory, script.source)!,
                    lines = arena.print(memory, script.lines)!,
                    caller = script.caller.copy(memory)!,
                },
            )
        };
        case .bound(bound): {
            .bound(.{ name = arena.print(memory, bound.name)!, line = arena.print(memory, bound.line)! })
        };
        case .unbound(name): { .unbound(arena.print(memory, name)!) };
        case .forgotten(caller): { .forgotten(caller.copy(memory)!) };
    };
    state.recorded.entries.push(.{ tick = state.tick, phase = state.phase, entered = kept })!;
};

/// Something with a secret is not kept, and a recording without it says so.
const entry_lose := fn(state: *mut State, what: String) {
    if state.is_recording and is_outside(state) {
        state.recorded.lost += 1;
        log.warn("a console recording leaves out a secret", .{ what });
    }
};

// Taking a command.

/// Takes a command, which the next tick runs. Its words are copied. Whoever submits it releases it, a command that does so
/// too: until then the answer keeps its place.
pub const Console.submit := fn(
    console: Console,
    caller: calls.Caller,
    input: commands.Input,
) -> Result(Ticket, Refused) {
    return submitted(console, caller, input, false);
};

/// Runs a command now, outside a tick, for a program that has none and for one line of a terminal. A command that holds
/// its answer still needs ticks.
pub const Console.run := fn(console: Console, caller: calls.Caller, input: commands.Input) -> Result(Ticket, Refused) {
    let ticket := submitted(console, caller, input, true)!;
    if let .some((lane, run)) := run_of(console.state, ticket) {
        start(console, run);
        settle(console.state, lane, run);
    }
    return .value(ticket);
};

const submitted := fn(
    console: Console,
    caller: calls.Caller,
    input: commands.Input,
    runs_now: b8,
) -> Result(Ticket, Refused) {
    let state := console.state;
    if is_replaying(state) and is_outside(state) {
        return .error(.replaying);
    }
    let taken := take(console, &caller, input, .none);
    switch taken {
        case .value(ticket): {
            if let .some((_, run)) := run_of(state, ticket) {
                if run.is_secret {
                    entry_lose(state, "a command");
                } else {
                    entry_keep(state, .command(.{ caller, input, runs_now }));
                }
            }
        };
        case .error(refused): { refusal_log(state, &caller, &refused); };
    }
    return taken;
};

/// The line itself is not logged: a password typed in the wrong place would stand in it.
const refusal_log := fn(state: *mut State, caller: *calls.Caller, refused: *Refused) {
    context.live.add(state.object, meta.enum_value(Number.refused));
    state.refusals += 1;
    if state.refusals > REFUSALS_LOGGED_MAX {
        return;
    }
    let reason := switch *refused {
        case .nothing: { "empty" };
        case .line(_): { "line" };
        case .unknown(_): { "unknown" };
        case .not_permitted(_): { "not permitted" };
        case .full: { "full" };
        case .arguments_too_long(_): { "arguments too long" };
        case .replaying: { "replaying" };
        case .out_of_memory: { "out of memory" };
    };
    log.warn(
        "console command refused",
        .{ reason, who = caller.name, id = caller.id, session = caller.session, origin = caller.origin },
    );
};

/// `script` is the place of the script whose line it is.
const take := fn(
    console: Console,
    caller: *calls.Caller,
    input: commands.Input,
    script: ?u64,
) -> Result(Ticket, Refused) {
    let state := console.state;
    let lane := lane_of(state);
    // Whether it may run at all is asked first, since a place may be another's until it is given to this one.
    let name := switch input {
        case .line(source): {
            let words := line.split(source, context.temporary).map_error(fn(failure) Refused.line(failure))!;
            if words.items.count == 0 {
                return .error(.nothing);
            }
            words.items[0]
        };
        case .tool(tool): {
            if tool.arguments.count > ARGUMENTS_BYTES_MAX {
                return .error(.arguments_too_long(tool.arguments.count));
            }
            tool.name
        };
    };
    let .some(command) := commands.find(name) else {
        return .error(.unknown(nearest(console, caller, name)));
    };
    if let .some(rule) := forbids(console, caller, &.command(command)) {
        if state.refusals < REFUSALS_LOGGED_MAX {
            log.warn("console command not permitted", .{ command = command.name, rule, who = caller.name });
        }
        return .error(.not_permitted(command.name));
    }
    let holder := if script is .some(_) { 0 } else { console.holder(caller) };
    let place := if let .some(own) := script {
        lane.callers_places() + own
    } else {
        place_free(state, lane, holder)!
    };
    let run := &mut lane.runs[place];
    run.memory.reset();
    let memory := &mut run.memory;
    let given: commands.Given = switch input {
        case .line(source): {
            let words := line.split(source, memory).map_error(fn(failure) Refused.line(failure))!;
            .words(words.items[1..])
        };
        case .tool(tool): { .json(arena.print(memory, tool.arguments)!) };
    };
    let who := caller.copy(memory)!;
    let is_secret := command.takes_secret(&given);
    lane.submitted += 1;
    if not run.is_taken {
        lane.runs_taken += 1;
    }
    run.is_taken = true;
    run.is_replayed = false;
    run.is_orphan = false;
    run.is_nested = script is .none and not is_outside(state);
    run.sequence = lane.submitted;
    run.holder = holder;
    run.stage = .waiting;
    run.caller = who;
    run.command = command.position;
    run.given = given;
    run.is_secret = is_secret;
    run.ticks_held = 0;
    run.started = moment(state, lane);
    run.call = .none;
    run.out = .{};
    run.answer = .{ command = command.name };
    run.object = context.live.open(&RUN, command.name, command.site);
    lane.runs_shares.add(holder);
    context.live.add(state.object, meta.enum_value(Number.runs));
    return .value(.{ index = lane.first + place, generation = run.generation });
};

/// A free place, or by the rule of `std/share` that of the caller who holds most. How full the places are hangs on when the
/// answers were released, which a recording does not hold: a command that meets the bound while it runs leaves the
/// recording not whole.
const place_free := fn(state: *mut State, lane: *mut Lane, holder: u64) -> Result(u64, Refused) {
    let is_over := holder != 0 and lane.runs_shares.count(holder) >= RUNS_PER_CALLER_MAX;
    if not is_over and let .some(place) := lane.runs[..lane.callers_places()]
        |> iter.position(fn(run) not run.is_taken) {
            return .value(place);
        }
    if state.is_recording and not is_outside(state) {
        state.recorded.lost += 1;
    }
    if is_over {
        return .error(.full);
    }
    let given_up := lane.runs_shares.given_up(
        lane.callers_places(),
        holder,
        fn[lane](index) {
            let run := &lane.runs[index];
            if run.holder == 0 or run.stage is .running {
                .none
            } else {
                .some(share.Held.{ holder = run.holder, since = convert.saturate(s64, run.sequence) })
            }
        },
    );
    let place := given_up.or_error(.full)!;
    outside_release(state, lane, &mut lane.runs[place], "its place went to another caller");
    return .value(place);
};

/// Only among those the caller may run, so a refusal tells nobody what else there is. A tick that has refused as many
/// as are logged makes no hint, so a flood of misspelt names costs no more than the first few.
const nearest := fn(console: Console, caller: *calls.Caller, name: String) -> ?String {
    if name.count > names.NAME_BYTES_MAX or console.state.refusals >= REFUSALS_LOGGED_MAX {
        return .none;
    }
    // The names stand in the program, so the one found outlives the list that was made to look for it.
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let mut known: list.DynamicArray(String) = .create(context.temporary);
    for command in commands.INFORMATION {
        let is_shown := not command.hidden and console.allows(caller, .command(command));
        if is_shown and known.push(command.name) is .error(_) {
            return .none;
        }
    }
    return cli.closest(name, known.items);
};

// A turn.

/// One turn: held commands go on, the conditions are asked, each script gives its next line, and what waits runs in the
/// order it came. What a command itself submits runs in the next turn. In a replay `number` is that of the recording.
pub const Console.tick := fn(console: Console, number: u64)
requires console.state.depth == 0
{
    @trace("console.tick") {
        let state := console.state;
        if is_replaying(state) {
            replay_feed(console, number, false);
        }
        state.tick = number;
        if state.refusals > REFUSALS_LOGGED_MAX {
            log.warn("console commands refused", .{ more = state.refusals - REFUSALS_LOGGED_MAX });
        }
        state.refusals = 0;
        let lane := lane_of(state);
        let mut stepped: u64 = 0;
        while let .some(run) := run_after(lane, stepped, .some(.held)) limit iterations PLACES {
            stepped = run.sequence;
            step(console, run);
            settle(state, lane, run);
        }
        state.phase = .asking;
        if is_replaying(state) {
            replay_feed(console, number, true);
        } else if lane.bindings_taken > 0 {
            for binding in lane.bindings {
                binding_ask(console, binding);
            }
        }
        state.phase = .between;
        if lane.scripts_taken > 0 {
            for index in 0 .. SCRIPTS_MAX {
                if lane.scripts[index].is_taken {
                    script_step(console, lane, index);
                }
            }
        }
        followed_look(console);
        let last := lane.submitted;
        while let .some(run) := run_after(lane, 0, .some(.waiting)) limit iterations PLACES {
            if run.sequence > last {
                break;
            }
            start(console, run);
            settle(state, lane, run);
        }
        if let .some(until) := state.trace_until and context.clock.elapsed() >= until {
            trace_end(state, "its time is over");
        }
    }
};

/// The run of this stage that was taken next after `sequence`. Whatever goes over several goes in this order, since a
/// replay may hold them in other places.
const run_after := fn(lane: *mut Lane, sequence: u64, stage: ?Stage) -> ?*mut Run {
    let mut next: ?*mut Run = .none;
    if lane.runs_taken == 0 {
        return next;
    }
    for run in lane.runs {
        let is_it := run.is_taken and run.sequence > sequence and (stage is .none or stage == .some(run.stage));
        let is_sooner := if let .some(best) := next { run.sequence < best.sequence } else { true };
        if is_it and is_sooner {
            next = .some(run);
        }
    }
    return next;
};

const start := fn(console: Console, run: *mut Run) {
    let state := console.state;
    let lane := lane_of(state);
    let command := &commands.INFORMATION[run.command];
    run.started = moment(state, lane);
    if let .some(wait) := cooling(lane, command, &run.caller, run.started) {
        run.answer.wait = wait;
        finish(state, lane, run, .cooling, f"`{command.name}` runs again in {wait}");
        return;
    }
    // From its start on, so that a command that holds its answer is not begun many times meanwhile.
    cooldowns_start(lane, command, &run.caller, run.started);
    run.stage = .running;
    context.live.state_set(run.object, meta.enum_value(Stage.running));
    run.out = io.Writer.into(&mut run.memory);
    let .value(call) := run.memory.push(calls.Call) else {
        finish(state, lane, run, .failed, "no memory is left for the command");
        return;
    };
    *call = .{ console, caller = &run.caller, command, memory = &mut run.memory, out = &mut run.out };
    run.call = .some(call);
    state.depth += 1;
    // What `std/cli` reads lies in `context.temporary`, and so lives as long as the answer.
    let ran := with context.temporary = &mut run.memory { commands.run(command.position, run.given, call) };
    state.depth -= 1;
    switch ran {
        case .value(_): {
            if call.held is .some(_) {
                run.stage = .held;
                context.live.state_set(run.object, meta.enum_value(Stage.held));
            } else {
                finish(state, lane, run, .done, "");
            }
        };
        case .error(.usage(told)): { finish(state, lane, run, .usage, told); };
        case .error(.failed(failure)): { finish(state, lane, run, .failed, failure.message); };
    }
};

const step := fn(console: Console, run: *mut Run) {
    let state := console.state;
    let lane := lane_of(state);
    let .some(call) := run.call else {
        return;
    };
    let .some(held) := call.held else {
        return;
    };
    run.ticks_held += 1;
    context.live.set(run.object, 0, run.ticks_held);
    let ticks_max := if run.caller.is_program() { held.ticks_max } else { math.min(held.ticks_max, HELD_TICKS_MAX) };
    // It runs meanwhile: whatever the step asks of the console, nothing takes the place from under it.
    run.stage = .running;
    state.depth += 1;
    let ready := with context.temporary = &mut run.memory { held.step(held.state, call) };
    state.depth -= 1;
    switch ready {
        case .value(true): { finish(state, lane, run, .done, ""); };
        case .value(false): {
            if run.ticks_held >= ticks_max {
                finish(state, lane, run, .timed_out, f"it did not answer within {ticks_max} ticks");
            } else {
                run.stage = .held;
            }
        };
        case .error(failure): { finish(state, lane, run, .failed, failure.message); };
    }
};

/// `told` says why it is not done and is empty where it is, whose answer is what the command wrote.
const finish := fn(state: *mut State, lane: *mut Lane, run: *mut Run, status: Status, told: String) {
    let command := &commands.INFORMATION[run.command];
    let has_begun := run.stage is .running or run.stage is .held;
    let now := moment(state, lane);
    run.answer.status = status;
    run.answer.took = now - run.started;
    if status is .done {
        run.answer.text = run.out.written();
        if let .some(call) := run.call {
            run.answer.data = call.data;
            run.answer.attachments = call.attachments.view();
        }
    } else {
        // The reason stands in the ring of errors or in what the next command takes.
        run.answer.text = arena.print(&mut run.memory, told).or("it failed, and no memory is left to say why");
    }
    run.answer.is_secret = run.is_secret and not (status is .done);
    run.stage = .answered;
    context.live.state_set(run.object, meta.enum_value(Stage.answered));
    // One that failed may be tried again at once. One that never began ends no cooldown, and one that was given up keeps
    // its own, or beginning and giving up again and again would go round it.
    if status is .done {
        cooldowns_start(lane, command, &run.caller, now);
    } else if has_begun and not (status is .cancelled) {
        cooldowns_end(lane, command, &run.caller, run.started);
    }
    outcome_keep(state, lane, run);
    // What hides the arguments is only asked where something shows them: a failure, or a log that is read.
    let is_shown := not (status is .done) or log.is_enabled(.info);
    let is_hidden := is_shown and (run.is_secret or variables.names_private(&run.given));
    let reason := if status is .done {
        ""
    } else if is_hidden {
        "<redacted>"
    } else {
        text.truncate(run.answer.text, REASON_BYTES_MAX)
    };
    if status is .done {
        context.live.add(state.object, meta.enum_value(Number.done));
    } else {
        context.live.add(state.object, meta.enum_value(Number.failed));
        context.live.failed(state.object, f"{command.name}: {reason}");
    }
    log.histogram("console.command.seconds", run.answer.took.seconds());
    let who := &run.caller;
    log.info(
        "console command",
        .{
            command = command.name,
            arguments = if is_hidden { "<redacted>" } else { command.shown(&run.given) },
            who = who.name,
            id = who.id,
            session = who.session,
            origin = who.origin,
            role = who.role,
            effect = command.effect,
            tick = state.tick,
            held = run.ticks_held,
            took = run.answer.took,
            status,
            reason,
            is_replay = lane.first == PLACES,
        },
    );
};

// Cooldowns.

const cooling := fn(
    lane: *Lane,
    command: *commands.Information,
    caller: *calls.Caller,
    now: time.Duration,
) -> ?time.Duration {
    if caller.role is .owner {
        return .none;
    }
    let person := person_of(lane, caller);
    let mut wait := time.nanoseconds(0);
    for cooldown in lane.cooldowns.view() {
        let is_it := cooldown.command == command.position and (cooldown.caller == 0 or cooldown.caller == person);
        if is_it and cooldown.until > now {
            wait = math.max(wait, cooldown.until - now);
        }
    }
    return if wait > time.nanoseconds(0) { .some(wait) } else { .none };
};

const cooldowns_start := fn(
    lane: *mut Lane,
    command: *commands.Information,
    caller: *calls.Caller,
    now: time.Duration,
) {
    if caller.role is .owner {
        return;
    }
    cooldown_put(lane, command.position, person_of(lane, caller), command.cooldown, now);
    cooldown_put(lane, command.position, 0, command.cooldown_all, now);
};

/// Those a run began at `started`. One that another run began since stays.
const cooldowns_end := fn(
    lane: *mut Lane,
    command: *commands.Information,
    caller: *calls.Caller,
    started: time.Duration,
) {
    if caller.role is .owner {
        return;
    }
    let position := command.position;
    let person := person_of(lane, caller);
    let own := cooldown_until(started, command.cooldown);
    let all := cooldown_until(started, command.cooldown_all);
    lane.cooldowns.retain(
        fn[position, person, own, all](held) {
            let is_its := (held.caller == person and held.until == own) or (held.caller == 0 and held.until == all);
            not (held.command == position and is_its)
        },
    );
};

const cooldown_until := fn(started: time.Duration, length: time.Duration) -> time.Duration {
    return started.add_checked(length).or(started);
};

/// A full table gives up the one that ends first.
const cooldown_put := fn(lane: *mut Lane, command: u64, caller: u64, length: time.Duration, now: time.Duration) {
    if length <= time.nanoseconds(0) {
        return;
    }
    lane.cooldowns.retain(
        fn[command, caller, now](held) held.until > now and not (held.command == command and held.caller == caller),
    );
    if lane.cooldowns.count == COOLDOWNS_MAX {
        let mut first: u64 = 0;
        for (index, held) in lane.cooldowns.view() |> iter.enumerate() {
            if held.until < lane.cooldowns[first].until {
                first = index;
            }
        }
        _ = lane.cooldowns.remove_swap(first);
        log.warn("console cooldown given up", .{ cooldowns_max = COOLDOWNS_MAX });
    }
    if lane.cooldowns.push(.{ command, caller, until = cooldown_until(now, length) }) is .error(_) {
        unreachable("one was just given up");
    }
};

// Answers.

const run_of := fn(state: *mut State, ticket: Ticket) -> ?(*mut Lane, *mut Run) {
    if ticket.index >= PLACES * 2 {
        return .none;
    }
    let lane := &mut state.lanes[ticket.index / PLACES];
    if ticket.index % PLACES >= lane.runs.count {
        return .none;
    }
    let run := &mut lane.runs[ticket.index % PLACES];
    return if run.is_taken and run.generation == ticket.generation { .some((lane, run)) } else { .none };
};

/// `.none` while it waits or runs, and for a ticket that was released.
pub const Console.answer := fn(console: Console, ticket: Ticket) -> ?*Answer {
    let (_, run) := run_of(console.state, ticket)?;
    return if run.stage is .answered { .some(&run.answer) } else { .none };
};

/// Whether an answer still comes or stands. Not for one that was given up for another caller.
pub const Console.is_open := fn(console: Console, ticket: Ticket) -> b8 {
    return run_of(console.state, ticket) is .some(_);
};

/// Gives up the answer and all it holds. A command that waits or holds is cancelled. One that runs now, the command
/// that asks or one it runs in, goes on, and its ticket stays.
pub const Console.release := fn(console: Console, ticket: Ticket) {
    if let .some((lane, run)) := run_of(console.state, ticket) and not (run.stage is .running) {
        outside_release(console.state, lane, run, "nobody waits for it");
    }
};

/// A replay frees by itself what a recorded command answered. Of any other the recording says when it was released, unless
/// it stood before the recording began.
const outside_release := fn(state: *mut State, lane: *mut Lane, run: *mut Run, why: String) {
    let matters := not (run.stage is .answered) or run.is_nested;
    if lane.first == LIVE and state.is_recording and matters and run.sequence > state.recorded.submitted {
        entry_keep(state, .released(run.sequence - state.recorded.submitted));
    }
    run_give_up(state, lane, run, why);
};

const run_give_up := fn(state: *mut State, lane: *mut Lane, run: *mut Run, why: String) {
    if not (run.stage is .answered) {
        finish(state, lane, run, .cancelled, why);
    }
    run_free(state, lane, run);
};

const run_free := fn(state: *mut State, lane: *mut Lane, run: *mut Run) {
    context.live.close(run.object);
    context.live.subtract(state.object, meta.enum_value(Number.runs));
    lane.runs_shares.remove(run.holder);
    if run.is_taken {
        lane.runs_taken -= 1;
    }
    run.is_taken = false;
    run.is_replayed = false;
    run.generation += 1;
    run.call = .none;
    run.out = .{};
    run.answer = .{};
    run.memory.reset();
};

/// After a command ran for now. What a recorded one answered is freed at once, so that a replay never has fewer places left
/// than the recorded run had, and so is one whose caller went away meanwhile.
const settle := fn(state: *mut State, lane: *mut Lane, run: *mut Run) {
    if run.is_orphan {
        run_give_up(state, lane, run, "its caller is gone");
    } else if run.is_replayed and run.stage is .answered {
        run_free(state, lane, run);
    }
};

/// Ends all that stands for one connection of a caller that went away: its commands, its scripts and what it followed.
pub const Console.forget := fn(console: Console, caller: *calls.Caller) {
    let state := console.state;
    let holder := console.holder(caller);
    if holder == 0 {
        return;
    }
    // From outside always the live one: a caller that leaves during a replay is none of the recording's.
    if not is_replaying(state) {
        entry_keep(state, .forgotten(*caller));
    }
    lane_forget(state, lane_asked(state), holder);
};

/// Gives a run up, or as soon as it does not run.
const run_leave := fn(state: *mut State, lane: *mut Lane, run: *mut Run, why: String) {
    if run.stage is .running {
        run.is_orphan = true;
    } else {
        run_give_up(state, lane, run, why);
    }
};

const lane_forget := fn(state: *mut State, lane: *mut Lane, holder: u64) {
    _ = followed_end(state, lane, holder);
    for script in lane.scripts {
        if script.is_taken and script.holder == holder {
            script_cancel(state, lane, script);
        }
    }
    let mut looked: u64 = 0;
    while let .some(run) := run_after(lane, looked, .none) limit iterations PLACES {
        looked = run.sequence;
        if run.holder == holder {
            run_leave(state, lane, run, "its caller is gone");
        }
    }
};

// What the console says on its own.

/// Tells `caller` a line, which `notice_read` gives out to nobody else. Only the first `NOTICE_BYTES_MAX` bytes are kept.
pub const Console.say := fn(console: Console, caller: *calls.Caller, words: String) {
    let state := console.state;
    say(state, lane_asked(state), console.holder(caller), words);
};

/// What the lane of a replay says was said before. The live one is heard during a replay too.
const say := fn(state: *mut State, lane: *Lane, audience: u64, words: String) {
    if lane.first != LIVE {
        return;
    }
    let slot := &mut state.notices[state.notices_count % NOTICES_MAX];
    let tick := if is_replaying(state) { state.tick_live } else { state.tick };
    *slot = .{ sequence = state.notices_count, tick, audience };
    slot.count = text_keep(slot.bytes[..], words);
    slot.is_cut = slot.count < words.count;
    state.notices_count += 1;
    context.live.set(state.object, meta.enum_value(Number.notices), math.min(state.notices_count, NOTICES_MAX));
};

/// The first notice for `caller` from `sequence` on. A reader keeps the sequence after it.
pub const Console.notice_read := fn(console: Console, caller: *calls.Caller, sequence: u64) -> ?*Notice {
    let mut cursor := sequence;
    return console.notice_take(caller, &mut cursor);
};

/// The first notice for `caller` from `*sequence` on, with `*sequence` left at it. Where none is, it is left after the
/// notices of other audiences, which are none of this caller's, and at the first one the program refused, so that a
/// reader that asks again is offered it again. The caller's holder is made once, and a notice of another audience is
/// passed over without asking the program.
pub const Console.notice_take := fn(console: Console, caller: *calls.Caller, sequence: *mut u64) -> ?*Notice {
    let state := console.state;
    let made := state.notices_count;
    let oldest := if made > NOTICES_MAX { made - NOTICES_MAX } else { 0 };
    let holder := console.holder(caller);
    let mut refused_first := made;
    for wanted in math.max(*sequence, oldest) .. made {
        let notice := &state.notices[wanted % NOTICES_MAX];
        if notice.audience != holder {
            continue;
        }
        let subject: Subject = .notice(notice);
        if program_forbids(console, caller, &subject) is .some(_) {
            refused_first = math.min(refused_first, wanted);
            continue;
        }
        *sequence = wanted;
        return .some(notice);
    }
    *sequence = math.max(*sequence, refused_first);
    return .none;
};

pub const Console.notices_count := fn(console: Console) -> u64 {
    return console.state.notices_count;
};

pub const FollowError := union {
    /// Nothing has the name, or not for this caller.
    unknown;
    /// `FOLLOWED_PER_CALLER_MAX` of this caller stand already, or all places are the program's own.
    full;
    name_too_long;
};

/// Tells `caller` what `name` stands for, now and on each tick it is another.
pub const Console.follow := fn(console: Console, caller: *calls.Caller, name: String) -> Result(void, FollowError) {
    let state := console.state;
    let lane := lane_asked(state);
    if name.count > FOLLOWED_BYTES_MAX {
        return .error(.name_too_long);
    }
    let subject := follow.find(console, caller, name).or_error(.unknown)!;
    let audience := console.holder(caller);
    _ = follow_end(state, lane, audience, name);
    if audience != 0 and lane.followed_shares.count(audience) >= FOLLOWED_PER_CALLER_MAX {
        return .error(.full);
    }
    if lane.followed.count == FOLLOWED_MAX {
        // They stand in the order they came.
        let given_up := lane.followed_shares.given_up(
            FOLLOWED_MAX,
            audience,
            fn[lane](index) {
                let holder := lane.followed[index].audience;
                if holder == 0 { .none } else { .some(share.Held.{ holder, since = convert.saturate(s64, index) }) }
            },
        );
        let place := given_up.or_error(.full)!;
        say(state, lane, lane.followed[place].audience, f"{lane.followed[place].words()} is followed no longer");
        followed_remove(state, lane, place);
    }
    let mut followed: Followed = .{ audience, caller = KeptCaller.create(caller), subject };
    followed.name_count = text_keep(followed.name[..], name);
    lane.followed.push(followed)!;
    lane.followed_shares.add(audience);
    followed_count(state, lane);
    follow_lose(state);
};

/// Only what a command follows is recorded, with the command.
const follow_lose := fn(state: *mut State) {
    if state.is_recording and is_outside(state) {
        state.recorded.lost += 1;
    }
};

const followed_count := fn(state: *State, lane: *Lane) {
    if lane.first == LIVE {
        context.live.set(state.object, meta.enum_value(Number.followed), lane.followed.count);
    }
};

/// Whether `caller` followed it.
pub const Console.unfollow := fn(console: Console, caller: *calls.Caller, name: String) -> b8 {
    let state := console.state;
    let lane := lane_asked(state);
    let is_ended := follow_end(state, lane, console.holder(caller), name);
    if is_ended {
        follow_lose(state);
    }
    return is_ended;
};

const follow_end := fn(state: *mut State, lane: *mut Lane, audience: u64, name: String) -> b8 {
    let found := lane.followed.view()
        |> iter.position(fn[audience, name](held) held.audience == audience and held.words() == name);
    let .some(index) := found else {
        return false;
    };
    followed_remove(state, lane, index);
    return true;
};

/// Ends all that `caller` follows, and gives how many it was.
pub const Console.unfollow_all := fn(console: Console, caller: *calls.Caller) -> u64 {
    let state := console.state;
    let ended := followed_end(state, lane_asked(state), console.holder(caller));
    if ended > 0 {
        follow_lose(state);
    }
    return ended;
};

const followed_end := fn(state: *mut State, lane: *mut Lane, audience: u64) -> u64 {
    let mut ended: u64 = 0;
    let mut index: u64 = 0;
    while index < lane.followed.count limit iterations FOLLOWED_MAX {
        if lane.followed[index].audience == audience {
            followed_remove(state, lane, index);
            ended += 1;
        } else {
            index += 1;
        }
    }
    return ended;
};

const followed_remove := fn(state: *mut State, lane: *mut Lane, index: u64) {
    lane.followed_shares.remove(lane.followed[index].audience);
    lane.followed.remove_range(index .. index + 1);
    followed_count(state, lane);
};

const followed_look := fn(console: Console) {
    let state := console.state;
    let lane := lane_of(state);
    let mut index: u64 = 0;
    for _ in 0 .. FOLLOWED_MAX {
        if index >= lane.followed.count {
            break;
        }
        let followed := &mut lane.followed[index];
        let mut room: u8[NOTICE_BYTES_MAX] = .{};
        let mut out := io.Writer.over(room[..]);
        let caller := followed.caller.view();
        // A value longer than a notice fills the room, and what fits is still told.
        let is_there := follow.write(console, &caller, followed.subject, followed.words(), &mut out).or(out.count > 0);
        if not is_there {
            say(state, lane, followed.audience, f"{followed.words()} is gone");
            followed_remove(state, lane, index);
            continue;
        }
        let words := out.written();
        let now := hash.wyhash(words.bytes());
        if followed.seen != .some(now) {
            followed.seen = .some(now);
            say(state, lane, followed.audience, f"{followed.words()} = {words}");
        }
        index += 1;
    }
};

// Scripts.

/// Runs the commands of `lines` one after the other, a tick each and the next only once the last has answered. The first
/// that fails ends the script. What they answer is told to the caller. Gives how many there are.
pub const Console.script := fn(
    console: Console,
    source: String,
    lines: String,
    options: ScriptOptions = .{},
) -> Result(u64, ScriptError) {
    let state := console.state;
    if is_replaying(state) and is_outside(state) {
        return .error(.replaying);
    }
    let count := script_begin(console, source, lines, options)!;
    script_record(state, source, lines, &options.caller);
    return .value(count);
};

const script_record := fn(state: *mut State, source: String, lines: String, caller: *calls.Caller) {
    if not state.is_recording or not is_outside(state) {
        return;
    }
    if line.statements(lines) |> iter.any(fn(statement) commands.is_secret_line(statement.line)) {
        entry_lose(state, "a script");
    } else {
        entry_keep(state, .script(.{ source, lines, caller = *caller }));
    }
};

const script_begin := fn(
    console: Console,
    source: String,
    lines: String,
    options: ScriptOptions,
) -> Result(u64, ScriptError) {
    let state := console.state;
    let lane := lane_of(state);
    // Asked before another's place is given up for it. The script stands beside what is found in it.
    if lines.count > state.options.script_bytes_max / 2 {
        return .error(.too_long);
    }
    let mut statements_count: u64 = 0;
    for _ in line.statements(lines) {
        statements_count += 1;
        if statements_count > STATEMENTS_MAX {
            return .error(.too_long);
        }
    }
    let holder := console.holder(&options.caller);
    if holder != 0 and lane.scripts_shares.count(holder) >= SCRIPTS_PER_CALLER_MAX {
        return .error(.too_many_scripts);
    }
    let mut place := lane.scripts |> iter.position(fn(script) not script.is_taken);
    if place is .none {
        place = lane.scripts_shares.given_up(
            SCRIPTS_MAX,
            holder,
            fn[lane](index) {
                let script := &lane.scripts[index];
                let run := &lane.runs[lane.callers_places() + index];
                // A line that runs now is the command that asks for this script.
                if script.holder == 0 or (run.is_taken and run.stage is .running) {
                    .none
                } else {
                    .some(share.Held.{ holder = script.holder, since = convert.saturate(s64, script.sequence) })
                }
            },
        );
        if let .some(index) := place {
            say(
                state,
                lane,
                lane.scripts[index].holder,
                f"{lane.scripts[index].source}: its place went to another caller",
            );
            script_cancel(state, lane, &mut lane.scripts[index]);
        }
    }
    let index := place.or_error(.too_many_scripts)!;
    let script := &mut lane.scripts[index];
    script.memory.reset();
    let memory := &mut script.memory;
    let mut found: list.DynamicArray(line.Statement) = .create(memory);
    for statement in line.statements(arena.print(memory, lines)!) {
        found.push(statement)!;
    }
    script.source = arena.print(memory, source)!;
    script.caller = options.caller.copy(memory)!;
    script.statements = found.items;
    script.ends_program = options.ends_program and not is_replaying(state);
    script.next = 0;
    script.ticket = .none;
    lane.scripts_started += 1;
    script.sequence = lane.scripts_started;
    script.holder = holder;
    if not script.is_taken {
        lane.scripts_taken += 1;
    }
    script.is_taken = true;
    lane.scripts_shares.add(holder);
    return .value(found.items.count);
};

const script_end := fn(lane: *mut Lane, script: *mut Script) {
    lane.scripts_shares.remove(script.holder);
    if script.is_taken {
        lane.scripts_taken -= 1;
    }
    script.is_taken = false;
    script.ticket = .none;
};

/// Its line that waits or holds ends with it.
const script_cancel := fn(state: *mut State, lane: *mut Lane, script: *mut Script) {
    if let .some(ticket) := script.ticket and let .some((_, run)) := run_of(state, ticket) {
        run_leave(state, lane, run, "its script was ended");
    }
    script_end(lane, script);
};

const script_step := fn(console: Console, lane: *mut Lane, index: u64) {
    let state := console.state;
    let script := &mut lane.scripts[index];
    if let .some(ticket) := script.ticket {
        let .some((_, run)) := run_of(state, ticket) else {
            script_end(lane, script);
            return;
        };
        if not (run.stage is .answered) {
            return;
        }
        let is_done := run.answer.status is .done;
        if is_done {
            answer_tell(state, lane, script.holder, run.answer.text);
        } else {
            let why := if run.answer.is_secret { "its arguments do not read" } else { run.answer.text };
            script_fail(state, lane, script, why);
        }
        run_free(state, lane, run);
        script.ticket = .none;
        if not is_done {
            return;
        }
    }
    if script.next == script.statements.count {
        script_end(lane, script);
        return;
    }
    let statement := script.statements[script.next];
    script.next += 1;
    switch take(console, &script.caller, statement.line, .some(index)) {
        case .value(ticket): { script.ticket = .some(ticket); };
        case .error(refused): {
            refusal_log(state, &script.caller, &refused);
            script_fail(state, lane, script, f"{refused}");
        };
    }
};

const answer_tell := fn(state: *mut State, lane: *Lane, audience: u64, words: String) {
    let mut count: u64 = 0;
    for told in text.lines(words) {
        count += 1;
        if count <= SCRIPT_LINES_MAX {
            say(state, lane, audience, told);
        }
    }
    if count > SCRIPT_LINES_MAX {
        say(state, lane, audience, f"... and {count - SCRIPT_LINES_MAX} lines more");
    }
};

const script_fail := fn(state: *mut State, lane: *mut Lane, script: *mut Script, why: String) {
    let number := script.statements[script.next - 1].number;
    say(state, lane, script.holder, f"{script.source}:{number}: {why}");
    log.error(
        "console script failed",
        .{ script = script.source, line = number, left_out = script.statements.count - script.next },
    );
    script_end(lane, script);
    if script.ends_program {
        process.exit(1);
    }
};

/// Whether a script still has a line to run.
pub const Console.is_scripted := fn(console: Console) -> b8 {
    return lane_asked(console.state).scripts |> iter.any(fn(script) script.is_taken);
};

// Bindings.

pub const BindError := union {
    /// `BINDINGS_MAX` stand already.
    full;
    /// The name has more than `names.NAME_BYTES_MAX` bytes, or none.
    name;
    line: line.LineError;
    replaying;
};

/// Ties a line to a condition or, by its name, to a key of the engine. A name bound before gets the new line. A key's line
/// runs with the rights of whoever presses it, and a condition's with those of the person at the program, who alone binds.
pub const Console.bind := fn(
    console: Console,
    name: String,
    bound: String,
    options: BindOptions = .{},
) -> Result(void, BindError) {
    let state := console.state;
    if is_replaying(state) and is_outside(state) {
        return .error(.replaying);
    }
    binding_put(state, lane_of(state), name, bound, options)!;
    if commands.is_secret_line(bound) {
        entry_lose(state, "a binding");
    } else {
        entry_keep(state, .bound(.{ name, line = bound }));
    }
};

const binding_put := fn(
    state: *mut State,
    lane: *mut Lane,
    name: String,
    bound: String,
    options: BindOptions,
) -> Result(void, BindError) {
    if name.count == 0 or name.count > names.NAME_BYTES_MAX {
        return .error(.name);
    }
    if bound.count > line.LINE_BYTES_MAX {
        return .error(.line(.too_long(bound.count)));
    }
    for statement in line.statements(bound) {
        _ = line.split(statement.line, context.temporary).map_error(fn(failure) BindError.line(failure))!;
    }
    let mut place := binding_find(lane, name);
    if place is .none {
        place = lane.bindings |> iter.position(fn(held) not held.is_taken);
    }
    let binding := &mut lane.bindings[place.or_error(.full)!];
    binding.name_count = text_keep(binding.name[..], name);
    binding.line_count = text_keep(binding.line[..], bound);
    binding.options = options;
    binding.was_true = false;
    if not binding.is_taken {
        lane.bindings_taken += 1;
    }
    binding.is_taken = true;
    bindings_count(state, lane);
};

const bindings_count := fn(state: *mut State, lane: *Lane) {
    if lane.first == LIVE {
        context.live.set(state.object, meta.enum_value(Number.bindings), lane.bindings_taken);
    }
};

const binding_find := fn(lane: *Lane, name: String) -> ?u64 {
    return lane.bindings |> iter.position(fn[name](held) held.is_taken and held.name_text() == name);
};

/// Whether there was one.
pub const Console.unbind := fn(console: Console, name: String) -> b8 {
    let state := console.state;
    if is_replaying(state) and is_outside(state) {
        return false;
    }
    let lane := lane_of(state);
    let .some(place) := binding_find(lane, name) else {
        return false;
    };
    entry_keep(state, .unbound(name));
    lane.bindings[place].is_taken = false;
    lane.bindings_taken -= 1;
    bindings_count(state, lane);
    return true;
};

pub const BoundLine := struct {
    name: String;
    /// Without its secrets. `.none` where a command of it is not the caller's to run.
    line: ?String;
    has_condition: b8;
};

/// The bound line at a place from 0 to `BINDINGS_MAX`, as `caller` may see it.
pub const Console.binding_at := fn(
    console: Console,
    caller: *calls.Caller,
    place: u64,
    memory: *mut arena.Arena,
) -> Result(?BoundLine, arena.OutOfMemory) {
    let lane := lane_asked(console.state);
    if place >= BINDINGS_MAX or not lane.bindings[place].is_taken {
        return .value(.none);
    }
    let held := &lane.bindings[place];
    return .value(
        .some(
            .{
                name = held.name_text(),
                line = commands.line_shown(console, caller, held.line_text(), memory)!,
                has_condition = held.options.condition is .some(_),
            },
        ),
    );
};

/// Runs the line bound to `name`, a key's, for `caller`, who pressed it and may run no more by it than by typing the line.
/// Says whether there is one.
pub const Console.fire := fn(console: Console, caller: *calls.Caller, name: String) -> b8 {
    let state := console.state;
    if is_replaying(state) and is_outside(state) {
        return false;
    }
    let lane := lane_of(state);
    let .some(place) := binding_find(lane, name) else {
        return false;
    };
    binding_run(console, &lane.bindings[place], caller);
    return true;
};

const binding_ask := fn(console: Console, binding: *mut Binding) {
    if not binding.is_taken {
        return;
    }
    let .some(condition) := binding.options.condition else {
        return;
    };
    let is_true := condition(binding.options.state);
    let has_become := is_true and not binding.was_true;
    binding.was_true = is_true;
    if has_become {
        // Nobody pressed anything.
        let name := binding.name_text();
        let caller: calls.Caller = .{ origin = .binding, role = .owner, effect_most = .destroys, name };
        binding_run(console, binding, &caller);
    }
};

/// As a script of its own, so that several commands stand in one line and what they answer is told. A recording holds that
/// script, and a replay asks no condition.
const binding_run := fn(console: Console, binding: *Binding, caller: *calls.Caller) {
    let name := binding.name_text();
    switch script_begin(console, name, binding.line_text(), .{ caller = *caller }) {
        case .value(_): { script_record(console.state, name, binding.line_text(), caller); };
        case .error(failure): {
            log.warn("console binding did not run", .{ binding = name, failure = f"{failure:?}" });
        };
    }
};

// Traces.

/// Ends the trace that runs once `length` went by, whoever is still there to end it.
pub const Console.trace_limit := fn(console: Console, length: time.Duration) {
    let now := context.clock.elapsed();
    console.state.trace_until = .some(now.add_checked(length).or(now));
};

/// The trace a command began was ended by one.
pub const Console.trace_limit_end := fn(console: Console) {
    console.state.trace_until = .none;
};

const trace_end := fn(state: *mut State, why: String) {
    state.trace_until = .none;
    if not trace.is_capturing() {
        return;
    }
    switch trace.capture_stop() {
        case .value(captured): {
            log.info("a trace was ended", .{ why, events = captured.events_count, dropped = captured.dropped_count });
        };
        case .error(failure): { log.warn("a trace could not be ended", .{ failure = f"{failure:?}" }); };
    }
};

// Recording and replay, for a program that steps back in time. `std/sim` records a whole program by itself.

pub const ReplayError := union {
    /// The command, or the source of the script, that is under way. A recording begins where nothing is, since it could not
    /// hold what began before it. Bindings whose lines make each other's conditions true keep a console busy for good. The
    /// name lives in `context.temporary`.
    busy: String;
    /// A recording is being made.
    recording;
    replaying;
    out_of_memory;
};

/// The command that everything else runs in now, or what goes on over the ticks.
const under_way := fn(state: *mut State) -> ?String {
    let lane := &mut state.lanes[LIVE];
    if let .some(run) := run_after(lane, 0, .some(.running)) {
        return .some(run.answer.command);
    }
    if let .some(script) := lane.scripts |> iter.find(fn(script) script.is_taken) {
        return .some(script.source);
    }
    let left := run_after(lane, 0, .some(.held));
    let run := if left is .some(_) { left } else { run_after(lane, 0, .some(.waiting)) };
    return if let .some(found) := run { .some(found.answer.command) } else { .none };
};

/// Keeps from now on what comes from outside, until `record_stop`.
pub const Console.record_start := fn(console: Console) -> Result(void, ReplayError) {
    let state := console.state;
    let lane := &mut state.lanes[LIVE];
    if is_replaying(state) {
        return .error(.replaying);
    }
    if state.is_recording {
        return .error(.recording);
    }
    if let .some(name) := under_way(state) {
        return .error(.busy(arena.print(context.temporary, name)!));
    }
    if state.recorded_memory is .none {
        let capacity_bytes := state.options.recording_bytes_max;
        state.recorded_memory = .some(arena.Arena.create(.{ name = "console recording", capacity_bytes })!);
    }
    let .some(memory) := &mut state.recorded_memory else {
        unreachable("it was made above");
    };
    // The recording before ends here, and with it what it kept but for the texts that still stand in a variable.
    state.recorded = .{};
    state.texts.sweep();
    state.texts.is_keeping = false;
    memory.reset();
    let mut bindings: list.DynamicArray(Bound) = .create(memory);
    let mut lost: u64 = 0;
    for binding in lane.bindings {
        if not binding.is_taken {
            continue;
        }
        if commands.is_secret_line(binding.line_text()) {
            lost += 1;
            continue;
        }
        bindings.push(
            .{ name = arena.print(memory, binding.name_text())!, line = arena.print(memory, binding.line_text())! },
        )!;
    }
    state.recorded = .{
        tick = state.tick,
        submitted = lane.submitted,
        cooldowns = memory.copy(lane.cooldowns.view())!,
        bindings = bindings.items,
        followed = memory.copy(lane.followed.view())!,
        entries = .create(memory),
        times = .create(memory),
        outcomes = .create(memory),
        lost,
    };
    state.is_recording = true;
    state.texts.is_keeping = true;
    context.live.state_set(state.object, 1);
    context.live.set(state.object, meta.enum_value(Number.recorded), 0);
};

/// It stands until the next `record_start` or `record_drop`, and until then so do the texts that `set` replaced.
pub const Console.record_stop := fn(console: Console) -> Recording {
    let state := console.state;
    state.is_recording = false;
    context.live.state_set(state.object, 0);
    let recorded := &state.recorded;
    return .{
        tick = recorded.tick,
        entries = recorded.entries.items,
        times = recorded.times.items,
        outcomes = recorded.outcomes.items,
        cooldowns = recorded.cooldowns,
        bindings = recorded.bindings,
        followed = recorded.followed,
        key = state.lanes[LIVE].runs_shares.key,
        lost = recorded.lost,
    };
};

/// Gives up the last recording, and the texts that were kept for a state of its time. False while it is made or replayed.
pub const Console.record_drop := fn(console: Console) -> b8 {
    let state := console.state;
    if state.is_recording or is_replaying(state) {
        return false;
    }
    state.recorded = .{};
    state.texts.sweep();
    state.texts.is_keeping = false;
    return true;
};

/// Hands `recording` in again: `tick` is given the numbers from after `recording.tick` on, and until `replay_stop`
/// nothing else is taken. A command that ends otherwise than it did is logged, the first one. The program puts back its
/// own state before, and the recording stands until then.
pub const Console.replay_start := fn(console: Console, recording: Recording) -> Result(void, ReplayError) {
    let state := console.state;
    if is_replaying(state) {
        return .error(.replaying);
    }
    if state.is_recording {
        return .error(.recording);
    }
    // What goes on over the ticks stands still meanwhile, but a command cannot stand aside for a replay.
    if state.depth > 0 and let .some(name) := under_way(state) {
        return .error(.busy(arena.print(context.temporary, name)!));
    }
    // The lane of a replay is made with the first, and stands until the console closes: a replay empties it.
    if state.lanes[REPLAY].memory is .none {
        let made := lane_create(&state.options, REPLAY).map_error(fn(_) ReplayError.out_of_memory)!;
        state.lanes[REPLAY] = made;
    }
    let lane := &mut state.lanes[REPLAY];
    lane.runs_shares.key = recording.key;
    // The places are new, and a ticket of an earlier replay is still to find nothing.
    state.replays += 1;
    for run in lane.runs {
        run.generation = (state.replays << 32) + 1;
    }
    for held in recording.followed {
        if lane.followed.push(*held) is .error(_) {
            break;
        }
        lane.followed_shares.add(held.audience);
    }
    for cooldown in recording.cooldowns {
        if lane.cooldowns.push(*cooldown) is .error(_) {
            break;
        }
    }
    for bound in recording.bindings {
        if let .error(failure) := binding_put(state, lane, bound.name, bound.line, .{}) {
            log.warn("a recorded binding does not stand", .{ binding = bound.name, failure = f"{failure:?}" });
        }
    }
    if recording.lost > 0 {
        log.warn("a console recording is not whole, so its replay may differ", .{ lost = recording.lost });
    }
    state.replayed = recording;
    state.replayed_next = .{};
    state.tick_live = state.tick;
    state.tick = recording.tick;
    state.current = REPLAY;
    context.live.state_set(state.object, 2);
};

/// Whether a replay has handed in all of its recording and nothing of it is under way.
pub const Console.is_replayed := fn(console: Console) -> b8 {
    let state := console.state;
    let lane := &state.lanes[REPLAY];
    return is_replaying(state)
        and state.replayed_next.entry == state.replayed.entries.count
        and not (lane.scripts |> iter.any(fn(script) script.is_taken))
        and not (lane.runs |> iter.any(fn(run) run.is_taken and not (run.stage is .answered)));
};

/// Drops what the replay still has under way and goes on where the live console stood.
pub const Console.replay_stop := fn(console: Console, site: meta.Location = meta.caller()) {
    let state := console.state;
    if state.depth > 0 or not is_replaying(state) {
        return;
    }
    // What is dropped now is no part of the recording, so nothing compares it.
    state.replayed_next.has_differed = true;
    lane_clear(state, &mut state.lanes[REPLAY], "the replay stopped");
    state.replayed = .{};
    state.replayed_next = .{};
    state.current = LIVE;
    state.tick = state.tick_live;
    context.live.state_set(state.object, 0);
};

/// Hands in what came before tick `number`, and with `is_asking` what came while that tick asked the conditions.
const replay_feed := fn(console: Console, number: u64, is_asking: b8) {
    let state := console.state;
    let entries := state.replayed.entries;
    while state.replayed_next.entry < entries.count limit none {
        let entry := &entries[state.replayed_next.entry];
        let is_due := entry.tick < number or (is_asking and entry.tick == number and entry.phase is .asking);
        if not is_due {
            return;
        }
        state.replayed_next.entry += 1;
        entry_enter(console, &entry.entered);
    }
};

const entry_enter := fn(console: Console, entered: *Entered) {
    let state := console.state;
    let lane := lane_of(state);
    switch *entered {
        case .command(command): {
            switch take(console, &command.caller, command.input, .none) {
                case .value(ticket): {
                    if let .some((_, run)) := run_of(state, ticket) {
                        run.is_replayed = true;
                        if command.runs_now {
                            start(console, run);
                            settle(state, lane, run);
                        }
                    }
                };
                case .error(refused): { differs(state, f"a command is refused: {refused}"); };
            }
        };
        case .released(sequence): {
            let found := lane.runs |> iter.find(fn[sequence](run) run.is_taken and run.sequence == sequence);
            if let .some(run) := found {
                run_give_up(state, lane, run, "it was released in the recording");
            } else {
                differs(state, "a command that was released does not stand");
            }
        };
        case .script(script): {
            if let .error(failure) := script_begin(console, script.source, script.lines, .{ caller = script.caller }) {
                differs(state, f"a script does not begin: {failure:?}");
            }
        };
        case .bound(bound): {
            if let .error(failure) := binding_put(state, lane, bound.name, bound.line, .{}) {
                differs(state, f"a line is not bound: {failure:?}");
            }
        };
        case .unbound(name): {
            if let .some(place) := binding_find(lane, name) {
                lane.bindings[place].is_taken = false;
            }
        };
        case .forgotten(caller): { lane_forget(state, lane, console.holder(&caller)); };
    }
};
