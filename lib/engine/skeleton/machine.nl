//! Which clip a character plays, as states and what moves it from one to the next, written in a `.nc` file:
//!
//! ```nya
//! const parameters: Slice(*ParameterData) = .{ .{ name = "speed" }, .{ name = "hit", kind = .trigger } };
//! const states: Slice(*StateData) = .{
//!     .{ name = "idle", clip = "idle" },
//!     .{ name = "run", clip = "run", speed = 1.2 },
//!     .{ name = "flinch", clip = "flinch", is_looping = false },
//! };
//! const transitions: Slice(*TransitionData) = .{
//!     .{ to = "flinch", fade = 0.1, when = .{ .{ parameter = "hit", test = .set } } },
//!     .{ from = "flinch", to = "idle", fade = 0.3, exit = 1.0 },
//!     .{ from = "idle", to = "run", fade = 0.25, when = .{ .{ parameter = "speed", test = .above(0.5) } } },
//!     .{ from = "run", to = "idle", fade = 0.25, when = .{ .{ parameter = "speed", test = .below(0.5) } } },
//! };
//! ```
//!
//! `asset.machine("hero.nc")` reads it, so a state no transition can name does not build. One table serves every
//! character; each has a `Machine`, which tells its `Player` what to play:
//!
//! ```nya
//! hero.machine.set(table, "speed", speed)!;
//! hero.machine.update(table, skeleton, &mut hero.player, tick.seconds);
//! hero.player.update(skeleton, tick.seconds);
//! ```
scope machine;

const arena := scope "std/arena";
const asset := scope "engine/asset";
const convert := scope "std/convert";
const hash := scope "std/hash";
const iter := scope "std/iter";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const serde := scope "std/serde";
const shown := scope "engine/shown";
const .{ Change, ClipId, Player, Skeleton, clip_id } := scope "engine/skeleton";

pub const STATES_MAX: u32 = 16;
pub const TRANSITIONS_MAX: u32 = 32;
pub const PARAMETERS_MAX: u32 = 8;
/// All of which must hold.
pub const CONDITIONS_MAX: u32 = 4;

// The file.

pub const MachineData := struct {
    parameters: Slice(*ParameterData) = .{};
    /// A character starts in the first.
    states: Slice(*StateData);
    /// The first that holds is taken, one an update.
    transitions: Slice(*TransitionData) = .{};
};

pub const ParameterKind := enum u8 {
    /// Keeps what it was last set to.
    number;
    /// Back to zero once a transition took it.
    trigger;
};

pub const ParameterData := struct {
    name: String;
    kind: ParameterKind = .number;
};

pub const StateData := struct {
    name: String;
    clip: String;
    is_looping: b8 = true;
    speed: f32 = 1.0;
};

pub const TransitionData := struct {
    /// `.none` is every state but `to`.
    from: ?String = .none;
    to: String;
    /// Seconds.
    fade: f32 = 0.0;
    change: Change = .crossfade;
    /// How much of the state's clip has to have played, 1 being once through.
    exit: f32 = 0.0;
    when: Slice(*ConditionData) = .{};
};

pub const ConditionData := struct {
    parameter: String;
    test: Test;
};

pub const Test := union {
    above: f32;
    below: f32;
    /// Not zero.
    set;
};

const Test.holds := fn(asked: *Test, value: f32) -> b8 {
    return switch *asked {
        case .above(bound): { value > bound };
        case .below(bound): { value < bound };
        case .set: { value != 0.0 };
    };
};

// The file with its names found.

/// A name as a number, which is what a character keeps, so a changed file moves nothing in it.
pub const NameId := distinct u64;

const name_id := fn(name: String) -> NameId {
    return NameId.(hash.wyhash(name.bytes()));
};

pub const Parameter := struct {
    name: String;
    id: NameId;
    kind: ParameterKind;
};

pub const State := struct {
    name: String;
    id: NameId;
    clip_name: String;
    clip: ClipId;
    is_looping: b8;
    speed: f32;
};

pub const Condition := struct {
    parameter: u8;
    test: Test;
};

pub const Transition := struct {
    from: ?u8;
    to: u8;
    fade: f32;
    change: Change;
    exit: f32;
    conditions: list.Fixed(Condition, CONDITIONS_MAX) = .{};
};

pub const MachineTable := struct {
    parameters: list.Fixed(Parameter, PARAMETERS_MAX) = .{};
    states: list.Fixed(State, STATES_MAX) = .{};
    transitions: list.Fixed(Transition, TRANSITIONS_MAX) = .{};
    /// Another value than before means the file changed.
    stamp: u64 = 0;
};

const is_length := fn(value: f32) -> b8 {
    return math.is_finite(value) and value >= 0.0;
};

/// The error says which entry of the file is wrong and how. The table keeps the names of `data`.
pub const MachineTable.create := fn(data: *MachineData) -> Result(MachineTable, String) {
    let mut table: MachineTable = .{ stamp = hash.of(*data) };
    for (index, parameter) in data.parameters |> iter.enumerate() {
        if parameter.name.count == 0 or table.parameter(name_id(parameter.name)) is .some {
            return .error(f"parameters[{index}] has no name of its own: {parameter.name:?}");
        }
        let entry: Parameter = .{ name = parameter.name, id = name_id(parameter.name), kind = parameter.kind };
        if table.parameters.push(entry) is .error {
            return .error(f"more than {PARAMETERS_MAX} parameters");
        }
    }
    if data.states.count == 0 {
        return .error("no state to start in");
    }
    for (index, state) in data.states |> iter.enumerate() {
        if state.name.count == 0 or table.state(name_id(state.name)) is .some {
            return .error(f"states[{index}] has no name of its own: {state.name:?}");
        }
        if state.clip.count == 0 or not is_length(state.speed) {
            return .error(f"state {state.name} needs a clip and a speed from 0 up");
        }
        let entry: State = .{
            name = state.name,
            id = name_id(state.name),
            clip_name = state.clip,
            clip = clip_id(state.clip),
            is_looping = state.is_looping,
            speed = state.speed,
        };
        if table.states.push(entry) is .error {
            return .error(f"more than {STATES_MAX} states");
        }
    }
    for (index, transition) in data.transitions |> iter.enumerate() {
        let found := table.transition_read(transition, index)!;
        if table.transitions.push(found) is .error {
            return .error(f"more than {TRANSITIONS_MAX} transitions");
        }
    }
    return .value(table);
};

const MachineTable.transition_read := fn(
    table: *MachineTable,
    data: *TransitionData,
    index: u64,
) -> Result(Transition, String) {
    let mut from: ?u8 = .none;
    if let .some(name) := data.from {
        from = table.state(name_id(name));
        if from is .none {
            return .error(f"transitions[{index}] leaves state {name}, which is none");
        }
    }
    let .some(to) := table.state(name_id(data.to)) else {
        return .error(f"transitions[{index}] enters state {data.to}, which is none");
    };
    if not is_length(data.fade) or not is_length(data.exit) {
        return .error(f"transitions[{index}] needs a fade and an exit from 0 up");
    }
    let mut found: Transition = .{ from, to, fade = data.fade, change = data.change, exit = data.exit };
    for condition in data.when {
        let .some(parameter) := table.parameter(name_id(condition.parameter)) else {
            return .error(f"transitions[{index}] tests parameter {condition.parameter}, which is none");
        };
        let is_finite := switch condition.test {
            case .above(bound), .below(bound): { math.is_finite(bound) };
            case .set: { true };
        };
        if not is_finite {
            return .error(f"transitions[{index}] compares {condition.parameter} with no finite number");
        }
        if found.conditions.push(.{ parameter, test = condition.test }) is .error {
            return .error(f"transitions[{index}] has more than {CONDITIONS_MAX} conditions");
        }
    }
    return .value(found);
};

const MachineTable.parameter := fn(table: *MachineTable, id: NameId) -> ?u8 {
    for index in 0 .. table.parameters.count {
        if table.parameters.items[index].id == id {
            return .some(convert.exact(u8, index));
        }
    }
    return .none;
};

const MachineTable.state := fn(table: *MachineTable, id: NameId) -> ?u8 {
    for index in 0 .. table.states.count {
        if table.states.items[index].id == id {
            return .some(convert.exact(u8, index));
        }
    }
    return .none;
};

/// The first state whose clip `skeleton` lacks.
pub const MachineTable.fault := fn(table: *MachineTable, skeleton: *Skeleton) -> ?String {
    for state in table.states.view() {
        if skeleton.clip(state.clip) is .none {
            return .some(f"state {state.name} plays clip {state.clip_name}, which the skeleton lacks");
        }
    }
    return .none;
};

// The table as an asset, `asset.machine`.

pub const MachineTable.Options := struct {};
pub const MachineTable.asset_name := "machine";

pub const MachineTable.Facts := struct {
    /// Read while compiling, for who does not need the file to change at run time.
    table: MachineTable;
};

const table_read := fn(content: Slice(*u8), memory: *mut arena.Arena) -> Result(MachineTable, String) {
    return switch serde.nc_parse(MachineData, content, memory) {
        case .value(data): { MachineTable.create(&data) };
        case .error(reason): { .error(f"{reason}") };
    };
};

pub const MachineTable.check := fn(
    content: Slice(*u8),
    _: *MachineTable.Options,
) -> Result(MachineTable.Facts, String) {
    return .value(.{ table = table_read(content, meta.arena())! });
};

pub const MachineTable.decode := fn(
    loading: *mut asset.Loading,
    _: *MachineTable.Options,
    facts: ?*MachineTable.Facts,
) -> Result(MachineTable, asset.Failure) {
    if let .some(known) := facts {
        return .value(known.table);
    }
    return switch table_read(loading.bytes, loading.memory) {
        case .value(table): { .value(table) };
        case .error(reason): { .error(loading.malformed(reason)) };
    };
};

pub const MachineTable.needs_file := fn(_: *MachineTable.Facts) -> b8 {
    return false;
};

/// As `Skeleton.names_add`, for the states and the clips they name.
pub const MachineTable.names_add := fn(table: *MachineTable) -> Result(void, shown.NameError) {
    for state in table.states.view() {
        shown.name_add(u64.(state.id), state.name)!;
        shown.name_add(u64.(state.clip), state.clip_name)!;
    }
};

pub const MachineTable.upload := fn(
    table: *mut MachineTable,
    uploads: *mut asset.Uploads,
) -> Result(void, asset.Failure) {
    return uploads.named(table.names_add());
};

// A character.

pub const Setting := struct {
    parameter: NameId;
    value: f32;
};

/// One character's place in a table. All of it goes by name, so it plays on where it was after the file changed; one
/// whose state is gone starts over.
pub const Machine := struct {
    /// `.none` before the first update.
    state: ?NameId = .none;
    clip: ?ClipId = .none;
    /// Of the state's clip played since it was entered.
    seconds: f32 = 0.0;
    /// What was set; the others are zero.
    settings: list.Fixed(Setting, PARAMETERS_MAX) = .{};
    transitions_taken: u32 = 0;
    stamp: u64 = 0;
};

/// A trigger fires on anything but zero.
pub const Machine.set := fn(
    machine: *mut Machine,
    table: *MachineTable,
    name: String,
    value: f32,
) -> Result(void, union { unknown_parameter; }) {
    let id := name_id(name);
    if table.parameter(id) is .none {
        return .error(.unknown_parameter);
    }
    machine.setting_set(table, id, value);
};

const Machine.setting_set := fn(machine: *mut Machine, table: *MachineTable, id: NameId, value: f32) {
    for setting in machine.settings.items[0 .. machine.settings.count] {
        if setting.parameter == id {
            setting.value = value;
            return;
        }
    }
    if machine.settings.count == PARAMETERS_MAX {
        // Only names an older file had can fill it.
        let old := machine.settings;
        machine.settings.clear();
        for setting in old.view() {
            if table.parameter(setting.parameter) is .some {
                _ = machine.settings.push(*setting);
            }
        }
    }
    _ = machine.settings.push(.{ parameter = id, value });
};

pub const Machine.value := fn(machine: *Machine, id: NameId) -> f32 {
    for setting in machine.settings.view() {
        if setting.parameter == id {
            return setting.value;
        }
    }
    return 0.0;
};

/// Moves the state's clock and takes at most one transition, which tells `player` what to play.
pub const Machine.update := fn(
    machine: *mut Machine,
    table: *MachineTable,
    skeleton: *Skeleton,
    player: *mut Player,
    seconds: f32,
)
requires math.is_finite(seconds) and seconds >= 0.0
{
    let index := machine.state_settle(table, skeleton, player);
    let state := &table.states.items[index];
    machine.seconds += seconds * state.speed;
    let length: f32 = if let .some(clip) := skeleton.clip(state.clip) { clip.seconds } else { 0.0 };
    let played := if length > 0.0 { machine.seconds / length } else { 1.0 };
    for transition in table.transitions.view() {
        let is_from := if let .some(from) := transition.from { from == index } else { transition.to != index };
        if not is_from or played < transition.exit or not machine.holds(table, transition) {
            continue;
        }
        for condition in transition.conditions.view() {
            let parameter := &table.parameters.items[condition.parameter];
            if parameter.kind == .trigger {
                machine.setting_set(table, parameter.id, 0.0);
            }
        }
        machine.enter(table, transition.to, skeleton, player, transition.fade, transition.change);
        machine.transitions_taken += 1;
        log.debug("a machine moved on", .{ from = state.name, to = table.states.items[transition.to].name, played });
        return;
    }
};

const Machine.holds := fn(machine: *Machine, table: *MachineTable, transition: *Transition) -> b8 {
    for condition in transition.conditions.view() {
        if not condition.test.holds(machine.value(table.parameters.items[condition.parameter].id)) {
            return false;
        }
    }
    return true;
};

/// The state the character is in, entered where it has none, and brought in line with a changed file.
const Machine.state_settle := fn(
    machine: *mut Machine,
    table: *MachineTable,
    skeleton: *Skeleton,
    player: *mut Player,
) -> u8 {
    let found := if let .some(id) := machine.state { table.state(id) } else { .none };
    let .some(index) := found else {
        machine.enter(table, 0, skeleton, player, 0.0, .crossfade);
        return 0;
    };
    if machine.stamp == table.stamp {
        return index;
    }
    let state := &table.states.items[index];
    if machine.clip == .some(state.clip) {
        // The same clip plays on.
        player.current.is_looping = state.is_looping;
        player.current.speed = state.speed;
        machine.stamp = table.stamp;
    } else {
        machine.enter(table, index, skeleton, player, 0.0, .crossfade);
    }
    return index;
};

const Machine.enter := fn(
    machine: *mut Machine,
    table: *MachineTable,
    index: u8,
    skeleton: *Skeleton,
    player: *mut Player,
    fade: f32,
    change: Change,
) {
    let state := &table.states.items[index];
    machine.state = .some(state.id);
    machine.clip = .some(state.clip);
    machine.seconds = 0.0;
    machine.stamp = table.stamp;
    // From its start also when the clip plays already, since `exit` counts from here.
    player.play(
        skeleton,
        state.clip,
        .{ is_looping = state.is_looping, fade, change, speed = state.speed, restarts = true },
    );
};

/// What `Machine.show` writes to.
pub const Machine.KIND: live.Kind = .{
    name = "skeleton machine",
    numbers = .{ .{ name = "time in state", unit = .nanoseconds }, .{ name = "transitions" } },
    // Empty before the first update.
    texts = .{ "state" },
};

/// Writes the machine into `context.live`, for a character somebody watches. Whoever holds the machine opens `object`
/// with `Machine.KIND`, calls this on its own thread after the frame's last change, and closes it where the machine ends.
pub const Machine.show := fn(machine: *Machine, object: live.Object) {
    let state: ?u64 = if let .some(id) := machine.state { .some(u64.(id)) } else { .none };
    shown.name_show(object, 0, state);
    let numbers: u64[2] = .{ shown.nanoseconds(f64.(machine.seconds)), u64.(machine.transitions_taken) };
    context.live.set_all(object, numbers[..]);
};

/// For a debug view, `.none` before the first update.
pub const Machine.state_name := fn(machine: *Machine, table: *MachineTable) -> ?String {
    if let .some(id) := machine.state and let .some(index) := table.state(id) {
        return .some(table.states.items[index].name);
    }
    return .none;
};
