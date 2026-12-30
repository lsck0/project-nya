//! What the person does. Read an action, not a key, and it can be bound to anything:
//!
//! ```nya
//! #input.ActionSet.{ name = "play" }
//! const Play := enum u8 { jump; fire; };
//! const Play.bindings: Slice(*input.Default(Self)) = .{
//!     .{ action = .jump, bindings = .{ .key(.space), .button(.south) } },
//!     .{ action = .fire, bindings = .{ .mouse(.left), .button(.right_shoulder) } },
//! };
//!
//! if input.pressed(Play.jump) { ... }
//! let way: f32x2 = .{ input.axis(.left, .right), input.axis(.up, .down) };
//! ```
//!
//! `pressed` and `released` are edges of the tick: a press is seen by exactly one tick, however many a frame runs, and
//! one shorter than a tick is still seen. Every question is asked of `input.ANY`, all devices together, unless it names a
//! player.
//!
//! A system of the game's clock is told by the game's steps instead. At half speed a press waits for the next step, at
//! double speed the first of two steps sees it, and of two taps between two steps each has its own. Each press is told
//! to one step as long as no button has more than `pads.WAITING_PRESSES_MAX` waiting; further ones are dropped and
//! counted. While the game stands still, paused or at a speed of 0, presses, letters and movements are none of its own,
//! and what was let go meanwhile is released in its next step, but for a finger, which is gone without a release.
//!
//! A step that runs again, `app.is_running_again`, is told nothing: what it was told the first time it is given with its
//! number, by the module that runs it.
//!
//! All of it is made of the events delivered, so a recorded session, a test or a tool that sends them with `event.send`
//! presses the same buttons a hand does. Faults a simulation injects there: a release that never comes, an event twice,
//! a pad that goes while its button is held.
scope input;

const action := scope "engine/input/action";
const app := scope "engine/app";
const arena := scope "std/arena";
const bits := scope "std/bits";
const convert := scope "std/convert";
const event := scope "engine/event";
const flags := scope "std/flags";
const keys := scope "engine/input/key";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const pads := scope "engine/input/gamepad";
const slice := scope "std/slice";
const texts := scope "std/text";
const time := scope "std/time";
const window := scope "engine/window";

pub const .{
    Access,
    AccessMode,
    Action,
    ActionId,
    Actions,
    ActionSet,
    AxisBinding,
    Binding,
    BINDINGS_MAX,
    Chord,
    Default,
    MouseButton,
    TouchBinding,
} := action;
pub const .{
    Axis,
    Button,
    button_label,
    Device,
    Gamepad,
    GamepadId,
    GamepadInformation,
    GamepadKind,
    GAMEPADS_MAX,
    Stick,
} := pads;
pub const Key := keys.Key;
pub const key_of_place := keys.of_place;
pub const key_of_symbol := keys.of_symbol;

pub const PLAYERS_MAX: u8 = 8;
pub const SOURCES_MAX: u64 = 16;
pub const TOUCHES_MAX: u64 = 10;
/// How many ticks back a press can be asked for.
pub const HISTORY_TICKS: u32 = 32;
pub const SEQUENCE_MAX: u64 = 8;
/// Of what is typed in a tick, and of what an input method has open.
pub const TEXT_BYTES_MAX: u64 = 8192;
pub const TEXT_EDITS_MAX: u64 = 256;
pub const COMPOSITION_BYTES_MAX: u64 = 256;
pub const HOLD_SECONDS_MAX: f32 = 2.0;
/// How far a stick is pushed to be offered as a binding.
const AXIS_OFFER: f32 = 0.5;
/// Android reads a field's kind only as typing starts, and loses a start sent while its keyboard still goes.
const TYPING_RESTART := time.milliseconds(300);

pub const Modifier := enum u8 {
    left_shift;
    right_shift;
    left_control;
    right_control;
    left_alt;
    right_alt;
    left_super;
    right_super;
    number_lock;
    caps_lock;
    alt_graph;
    scroll_lock;
};
pub const Modifiers := flags.flags(Modifier, u16);

/// One device: which of its kind, as the system counts them.
pub const Source := struct { device: Device; id: u32 = 0; };

/// The keyboard SDL lets go of every key as when a window loses the focus, whichever keyboard pressed it.
const KEYBOARDS_ALL: Source = .{ device = .keyboard, id = 0 };

/// Whose input is asked for, 1 to `PLAYERS_MAX`.
pub const Player := distinct u8;
/// All devices together, whoever holds them.
pub const ANY := Player.(0);

/// `number` from 1.
pub const player := fn(number: u8) -> Player
requires number >= 1 and number <= PLAYERS_MAX
{
    return Player.(number);
};

const VIEWS: u64 = u64.(PLAYERS_MAX) + 1;
const MOUSE_BUTTONS: u64 = meta.values(MouseButton).count;

pub const Touch := struct {
    finger: u64;
    start: f32x2;
    position: f32x2;
    /// Where it was a tick ago.
    previous: f32x2;
    window_size: f32x2;
    is_down: b8 = true;
    is_pressed: b8 = true;
    is_released: b8 = false;
};

/// What one player's devices do, or all of them.
const View := struct {
    keys: pads.Edges(keys.KEYS_MAX) = .{};
    places: pads.Edges(keys.KEYS_MAX) = .{};
    /// The modifiers each key went down with: a chord is held until its key is let go, whatever its modifiers do.
    pressed_with: Modifiers[keys.KEYS_MAX] = .{};
    modifiers: Modifiers = .{};
    mouse: pads.Edges(MOUSE_BUTTONS) = .{};
    mouse_position: f32x2 = .{ 0.0, 0.0 };
    mouse_delta: f32x2 = .{ 0.0, 0.0 };
    wheel: f32x2 = .{ 0.0, 0.0 };
    touches: list.Fixed(Touch, TOUCHES_MAX) = .{};
    /// One an action.
    states: Slice(*mut ActionState);
    /// Whether anything was ever heard for it, so that the players nobody is cost nothing.
    is_used: b8 = false;
};

const ActionState := struct {
    is_down: b8 = false;
    is_pressed: b8 = false;
    is_released: b8 = false;
    /// How far it is held, 0 to 1.
    level: f32 = 0.0;
    /// A tick a bit, the lowest the current one, set where it was pressed.
    history: u32 = 0;
    changes: pads.Changes = .{};
    /// Of the game's record alone: the level now, for the steps that are not behind the hand.
    level_now: f32 = 0.0;
    /// What the devices say, before `Access` has its say.
    was_held: b8 = false;
    held_ticks: u32 = 0;
    is_latched: b8 = false;
};

const Held := struct { source: Source; player: Player = ANY; };

/// Whose a pad was that went, for when it comes back.
const Seat := struct { id: u32; identity: u64; player: Player; };

const Typing := struct {
    view: window.Handle;
    kind: TextKind;
    /// When it starts again, with another kind.
    restarts: ?time.Duration = .none;
};

/// One step of what was typed in a tick.
pub const TextEdit := union {
    letters: String;
    /// Backspace, this many times: each takes what is selected, or else the character before the caret.
    erased: u32;
};

/// What the systems of one clock are told.
const Record := struct {
    /// `ANY` first, then the players.
    views: Slice(*mut View);
    gamepads: ?Gamepad[GAMEPADS_MAX] = .{};
    /// The letters typed, which `edits` has its own from.
    typed: texts.Fixed(TEXT_BYTES_MAX) = .{};
    edits: list.Fixed(TextEdit, TEXT_EDITS_MAX) = .{};
    /// Something did not fit. Nothing after it is taken, or a backspace meant for it would erase what was kept.
    is_typing_cut: b8 = false;
};

const State := struct {
    /// What the events are taken into and the bindings read from, rolled over with each tick.
    program: Record;
    /// What the game's steps have yet to see, filled from `program` once a tick.
    game: Record;
    /// Always empty, for a step that runs again.
    nothing: Record;
    /// Whose system runs, and so whose record answers.
    turn: app.Clock = .program;
    bindings: Slice(*mut action.Bindings);
    access: Slice(*mut Access);
    sources: list.Fixed(Held, SOURCES_MAX) = .{};
    seats: list.Fixed(Seat, PLAYERS_MAX) = .{};
    source_last: ?Source = .none;
    mouse_window: ?window.Handle = .none;
    wheel_frame: f32x2 = .{ 0.0, 0.0 };
    offered: ?Binding = .none;
    /// What `keys_pressed` answered last.
    keys_pressed_last: list.Fixed(Key, keys.KEYS_MAX) = .{};
    is_enabled: b8 = true;
    action_changes: u64 = 0;
    composed: texts.Fixed(COMPOSITION_BYTES_MAX) = .{};
    composed_start: u32 = 0;
    composed_count: u32 = 0;
    typing: ?Typing = .none;
    object: live.Object;
};

/// `context.controls`: the state itself. `context.input` is the terminal's table, R-224.
#context.Field.{ name = "controls" }
pub const Controls := struct { state: ?*mut State = .none; };

const CONTROLS: live.Kind = .{
    name = "input",
    numbers = .{
        .{ name = "sources", bound = .refuses },
        .{ name = "gamepads", bound = .refuses },
        .{ name = "events", measured_only = true },
        .{ name = "typed bytes dropped" },
        .{ name = "erasures dropped" },
        .{ name = "game presses dropped" },
        .{ name = "game typed bytes dropped" },
        .{ name = "game erasures dropped" },
    },
};
const CONTROLS_SOURCES: u64 = 0;
const CONTROLS_GAMEPADS: u64 = 1;
const CONTROLS_EVENTS: u64 = 2;
const CONTROLS_DROPPED: u64 = 3;
const CONTROLS_ERASURES_DROPPED: u64 = 4;
const CONTROLS_GAME_PRESSES_DROPPED: u64 = 5;
const CONTROLS_GAME_DROPPED: u64 = 6;
const CONTROLS_GAME_ERASURES_DROPPED: u64 = 7;

/// Binds every action to what its set starts with. `app.begin` calls it; a rerun of `main` keeps what is bound.
pub const start := fn() -> Result(void, arena.OutOfMemory) {
    if context.controls.state is .some(_) {
        return;
    }
    let memory := context.allocator;
    let program: Record = .{ views = views_create(memory)! };
    let game: Record = .{ views = views_create(memory)! };
    let nothing: Record = .{ views = views_create(memory)! };
    let object := context.live.open(&CONTROLS, "input", meta.caller());
    context.live.capacity_set(object, CONTROLS_SOURCES, SOURCES_MAX);
    context.live.capacity_set(object, CONTROLS_GAMEPADS, GAMEPADS_MAX);
    let state := memory.push_uninitialized(State, 1)!;
    state[0] = .{
        program,
        game,
        nothing,
        bindings = memory.push_uninitialized(action.Bindings, action.DECLARED.count)!,
        access = memory.push_uninitialized(Access, action.DECLARED.count)!,
        object,
    };
    context.controls.state = .some(state.start);
    for index in 0 .. action.DECLARED.count {
        state[0].bindings[index] = .{};
        bindings_reset(ActionId.(convert.exact(u16, index)));
    }
};

const views_create := fn(memory: *mut arena.Arena) -> Result(Slice(*mut View), arena.OutOfMemory) {
    let views := memory.push_uninitialized(View, VIEWS)!;
    for view in views {
        let states := memory.push_uninitialized(ActionState, action.DECLARED.count)!;
        for state in states {
            *state = .{};
        }
        *view = .{ states };
    }
    return views;
};

pub const stop := fn() {
    if let .some(state) := context.controls.state {
        context.live.close(state.object);
    }
    context.controls.state = .none;
};

/// Before `start`, and after `stop`, nothing can be asked.
const held := fn() -> *mut State
requires context.controls.state is .some(_)
{
    let .some(state) := context.controls.state else {
        unreachable;
    };
    return state;
};

/// The record of the clock whose system asks.
const told := fn() -> *mut Record {
    let state := held();
    if app.is_running_again() {
        return &mut state.nothing;
    }
    return if state.turn == .game { &mut state.game } else { &mut state.program };
};

const view_of := fn(wanted: Player) -> *mut View {
    return &mut told().views[u8.(wanted)];
};

// Actions.

/// Each question takes a value of an action set, `.left` alone being the engine's, or an `ActionId`.
pub const pressed := fn(wanted: $A, by: Player = ANY) -> b8 {
    return state_of(wanted, by).is_pressed;
};
pub const pressed := fn(wanted: Action, by: Player = ANY) -> b8 {
    return state_of(wanted, by).is_pressed;
};

pub const down := fn(wanted: $A, by: Player = ANY) -> b8 {
    return state_of(wanted, by).is_down;
};
pub const down := fn(wanted: Action, by: Player = ANY) -> b8 {
    return state_of(wanted, by).is_down;
};

pub const released := fn(wanted: $A, by: Player = ANY) -> b8 {
    return state_of(wanted, by).is_released;
};
pub const released := fn(wanted: Action, by: Player = ANY) -> b8 {
    return state_of(wanted, by).is_released;
};

/// -1 to 1: how far the second is held beyond the first. A stick or a trigger bound to one gives how far it is pushed.
pub const axis := fn(negative: $A, positive: A, by: Player = ANY) -> f32 {
    return state_of(positive, by).level - state_of(negative, by).level;
};
pub const axis := fn(negative: Action, positive: Action, by: Player = ANY) -> f32 {
    return state_of(positive, by).level - state_of(negative, by).level;
};

/// Whether it was pressed at most `ticks` ago and not consumed since: a jump asked for just before the landing.
pub const buffered := fn(wanted: $A, ticks: u32, by: Player = ANY) -> b8 {
    return (state_of(wanted, by).history & ticks_mask(ticks)) != 0;
};
pub const buffered := fn(wanted: Action, ticks: u32, by: Player = ANY) -> b8 {
    return (state_of(wanted, by).history & ticks_mask(ticks)) != 0;
};

/// Takes the press, so that nothing answers it twice, a system of the other clock neither.
pub const consume := fn(wanted: $A, by: Player = ANY) {
    press_take(action_id(wanted), by);
};
pub const consume := fn(wanted: Action, by: Player = ANY) {
    press_take(action_id(wanted), by);
};

const press_take := fn(wanted: ActionId, by: Player) {
    if app.is_running_again() {
        // The press at hand is a later step's.
        return;
    }
    let state := held();
    let program := &mut state.program.views[u8.(by)].states[u16.(wanted)];
    let game := &mut state.game.views[u8.(by)].states[u16.(wanted)];
    if state.turn == .game {
        game.is_pressed = false;
        game.history = 0;
        if game.changes.presses > 1 {
            // What the program sees is a later press.
            return;
        }
    } else if program.is_pressed or program.history != 0 {
        // The game is not told of the last ones, nor that they were let go. Those before them it still sees.
        let changes := &mut game.changes;
        changes.presses = math.subtract_saturate(changes.presses, math.max(program.changes.presses, 1));
        let releases := math.add_saturate(changes.presses, if changes.was_down { 1 } else { 0 });
        changes.releases = math.min(changes.releases, releases);
        game.history = 0;
        game.show();
    }
    program.is_pressed = false;
    program.history = 0;
};

pub const Sequence := struct(A: type) {
    actions: Slice(*A);
    /// Between one press and the next.
    gap_ticks_max: u32 = 12;
    ticks_max: u32 = 32;
} requires actions.count > 0 and actions.count <= SEQUENCE_MAX and gap_ticks_max > 0;

/// Whether the actions were pressed one after the other, ending now.
pub const sequence_done := fn(sequence: Sequence($A), by: Player = ANY) -> b8 {
    // Every tick the action could stand at, not the nearest alone, which may leave the one before it out of its gap.
    let mut reachable: u32 = 1;
    for position in 0 .. sequence.actions.count {
        let index := sequence.actions.count - 1 - position;
        if position > 0 {
            let after := reachable;
            reachable = 0;
            for gap in 1 ..= math.min(sequence.gap_ticks_max, HISTORY_TICKS - 1) {
                reachable |= after << gap;
            }
        }
        reachable &= state_of(sequence.actions[index], by).history;
    }
    return (reachable & ticks_mask(sequence.ticks_max)) != 0;
};

/// The bits of this tick and of `ticks` before it.
const ticks_mask := fn(ticks: u32) -> u32 {
    return if ticks >= HISTORY_TICKS - 1 { u32.maximum } else { (1 << (ticks + 1)) - 1 };
};

pub const action_id := fn(wanted: $A) -> ActionId {
    if A == ActionId {
        return wanted;
    } else {
        return action.id(wanted);
    }
};

const state_of := fn(wanted: $A, by: Player) -> *mut ActionState {
    return &mut view_of(by).states[u16.(action_id(wanted))];
};

/// `play.jump`.
pub const action_name := fn(wanted: ActionId) -> String {
    return action.DECLARED[u16.(wanted)].name;
};

pub const action_find := fn(name: String) -> ?ActionId {
    for index in 0 .. action.DECLARED.count {
        if action.DECLARED[index].name == name {
            return .some(ActionId.(convert.exact(u16, index)));
        }
    }
    return .none;
};

pub const ActionRow := struct {
    id: ActionId;
    name: String;
    bindings: Slice(*Binding);
    access: Access;
    is_down: b8;
};

/// Every action of every set as it stands, for a rebinding screen: `for row in input.actions() { ... }`.
pub const actions := fn() -> ActionWalk {
    return .{};
};

pub const ActionWalk := struct { position: u16 = 0; };
pub const ActionWalk.Item := ActionRow;

pub const ActionWalk.next := fn(walk: *mut ActionWalk) -> ?ActionRow {
    if walk.position >= action.DECLARED.count {
        return .none;
    }
    let id := ActionId.(walk.position);
    walk.position += 1;
    return .some(.{ id, name = action_name(id), bindings = bindings(id), access = access(id), is_down = down(id) });
};

pub const ActionWalk.walk := fn(walk: ActionWalk) -> ActionWalk {
    return walk;
};

pub const bindings := fn(wanted: ActionId) -> Slice(*Binding) {
    return held().bindings[u16.(wanted)].view();
};

pub const access := fn(wanted: ActionId) -> Access {
    return held().access[u16.(wanted)];
};

/// Adds one. A chord on a key that has one already takes its place.
pub const bind := fn(wanted: ActionId, binding: Binding) -> Result(void, union { full; }) {
    let bound := &mut held().bindings[u16.(wanted)];
    for index in 0 .. bound.count {
        let is_same := if let .chord(new) := binding and let .chord(old) := bound.view()[index] {
            new.key == old.key
        } else {
            binding == bound.view()[index]
        };
        if is_same {
            _ = bound.remove(index);
            break;
        }
    }
    _ = bound.push(binding)!;
    held().action_changes += 1;
};

/// All of them at once.
pub const bindings_set := fn(wanted: ActionId, new: Slice(*Binding)) -> Result(void, union { full; }) {
    if new.count > BINDINGS_MAX {
        return .error(.full);
    }
    let bound := &mut held().bindings[u16.(wanted)];
    bound.clear();
    _ = bound.append(new)!;
    held().action_changes += 1;
};

/// Back to what its set starts with, its access too.
pub const bindings_reset := fn(wanted: ActionId) {
    let declared := &action.DECLARED[u16.(wanted)];
    // The set's check holds them to `BINDINGS_MAX`.
    _ = bindings_set(wanted, declared.bindings);
    access_set(wanted, declared.access);
};

/// How often a binding or an access was set. A settings file is behind once this differs from what it was at the save.
pub const action_changes := fn() -> u64 {
    return held().action_changes;
};

/// Whether the person has made something else of it, which is all a settings file needs to hold.
pub const action_is_changed := fn(wanted: ActionId) -> b8 {
    let declared := &action.DECLARED[u16.(wanted)];
    return access(wanted) != declared.access or not slice.equal(bindings(wanted), declared.bindings);
};

pub const access_set := fn(wanted: ActionId, new: Access) {
    let state := held();
    let kept: Access = .{
        mode = new.mode,
        hold_seconds = if new.hold_seconds > 0.0 { math.min(new.hold_seconds, HOLD_SECONDS_MAX) } else { 0.0 },
    };
    state.access[u16.(wanted)] = kept;
    // What was latched under the other rule would hold it down with nothing to let go.
    for number in 0 .. VIEWS {
        state.program.views[number].states[u16.(wanted)] = .{};
        state.game.views[number].states[u16.(wanted)] = .{};
    }
    held().action_changes += 1;
};

/// What to print for it on the device used last: "Space", "Cross", "Left stick up". Empty for one bound to nothing.
pub const action_label := fn(wanted: ActionId, memory: *mut arena.Arena) -> Result(String, arena.OutOfMemory) {
    let device := if let .some(source) := source_last() { source.device } else { .keyboard };
    let bound := bindings(wanted);
    for binding in bound {
        if binding.is_for(device) {
            return binding.label(gamepad_kind_shown(), memory);
        }
    }
    return if bound.count == 0 { "" } else { bound[0].label(gamepad_kind_shown(), memory) };
};

/// The pad used last, or the first there is.
const gamepad_kind_shown := fn() -> GamepadKind {
    if let .some(source) := source_last() and source.device == .gamepad and let .some(pad) := gamepad(
        GamepadId.(source.id),
    ) {
        return pad.kind;
    }
    for pad in gamepads() {
        return pad.kind;
    }
    return .unknown;
};

/// What was pressed in this frame, whatever it was, for a rebinding screen that asks for a key.
pub const binding_pressed := fn() -> ?Binding {
    return held().offered;
};

/// A console or a text field turns every action off and on again; keys and the mouse still answer.
pub const actions_enabled_set := fn(is_enabled: b8) {
    held().is_enabled = is_enabled;
};

pub const actions_are_enabled := fn() -> b8 {
    return held().is_enabled;
};

// What the bindings say.

const Reading := struct {
    is_down: b8 = false;
    is_pressed: b8 = false;
    is_released: b8 = false;
    level: f32 = 0.0;
    /// How often, where the binding can tell.
    presses: u8 = 0;
    releases: u8 = 0;
};

const Reading.join := fn(reading: *mut Reading, other: Reading) {
    reading.is_down = reading.is_down or other.is_down;
    reading.is_pressed = reading.is_pressed or other.is_pressed;
    reading.is_released = reading.is_released or other.is_released;
    reading.level = math.max(reading.level, other.level);
    // Not their sum, for one tap may reach two bindings, a key and its place.
    reading.presses = math.max(reading.presses, other.presses);
    reading.releases = math.max(reading.releases, other.releases);
};

const reading_at := fn(edges: *pads.Edges($COUNT), index: u64) -> Reading {
    return .{
        is_down = edges.down[index],
        is_pressed = edges.pressed[index],
        is_released = edges.released[index],
        level = if edges.down[index] { 1.0 } else { 0.0 },
        presses = edges.changes[index].presses,
        releases = edges.changes[index].releases,
    };
};

const binding_read := fn(state: *State, view: *View, by: Player, binding: *Binding) -> Reading {
    return switch *binding {
        case .key(key): { reading_at(&view.keys, meta.enum_value(key)) };
        case .place(place): { reading_at(&view.places, meta.enum_value(place)) };
        case .chord(chord): {
            let index := meta.enum_value(chord.key);
            if chord.matches(view.pressed_with[index]) { reading_at(&view.keys, index) } else { .{} }
        };
        case .mouse(button): { reading_at(&view.mouse, meta.enum_value(button)) };
        case .button(button): {
            let mut reading: Reading = .{};
            for slot in state.program.gamepads {
                if let .some(pad) := &slot and is_theirs(state, pad, by) {
                    reading.join(reading_at(&pad.buttons, meta.enum_value(button)));
                }
            }
            reading
        };
        case .axis(bound): {
            let mut reading: Reading = .{};
            for slot in state.program.gamepads {
                if let .some(pad) := &slot and is_theirs(state, pad, by) {
                    reading.join(axis_read(pad, bound));
                }
            }
            reading
        };
        case .touch(bound): {
            let mut reading: Reading = .{};
            for touch in view.touches.view() {
                reading.join(touch_read(touch, bound));
            }
            reading
        };
    };
};

/// Exactly the modifiers it names, either side of each.
const Chord.matches := fn(chord: *Chord, held_keys: Modifiers) -> b8 {
    let has_control := .left_control in held_keys or .right_control in held_keys;
    let has_shift := .left_shift in held_keys or .right_shift in held_keys;
    let has_alt := .left_alt in held_keys or .right_alt in held_keys;
    let has_super := .left_super in held_keys or .right_super in held_keys;
    return chord.control == has_control and chord.shift == has_shift and chord.alt == has_alt
        and chord.super == has_super;
};

const is_theirs := fn(state: *State, pad: *Gamepad, by: Player) -> b8 {
    if by == ANY {
        return true;
    }
    for entry in state.sources.view() {
        if entry.source.device == .gamepad and entry.source.id == u32.(pad.id) {
            return entry.player == by;
        }
    }
    return false;
};

const axis_read := fn(pad: *Gamepad, bound: AxisBinding) -> Reading {
    let index := meta.enum_value(bound.axis);
    let sign := math.copy_sign(1.0, bound.threshold);
    let past := math.abs(bound.threshold);
    let now := pads.rested(bound.axis, pad.axes[index]) * sign;
    let before := pads.rested(bound.axis, pad.axes_before[index]) * sign;
    let furthest := pads.rested(bound.axis, if sign > 0.0 { pad.axes_high[index] } else { pad.axes_low[index] }) * sign;
    let was_down := before > past;
    let is_down := now > past;
    let is_pressed := not was_down and furthest > past;
    return .{ is_down, is_pressed, is_released = not is_down and (was_down or is_pressed), level = math.max(now, 0.0) };
};

const touch_read := fn(touch: *Touch, bound: TouchBinding) -> Reading {
    let at := touch.start / touch.window_size;
    let region := bound.region;
    if at.x < region.x or at.x >= region.x + region.z or at.y < region.y or at.y >= region.y + region.w {
        return .{};
    }
    let length := math.length(bound.direction);
    if length == 0.0 {
        return .{
            is_down = touch.is_down,
            is_pressed = touch.is_pressed,
            is_released = touch.is_released,
            level = if touch.is_down { 1.0 } else { 0.0 },
        };
    }
    let way := bound.direction / (length * touch.window_size.y);
    let is_down := touch.is_down and math.dot(touch.position - touch.start, way) > bound.threshold;
    let was_down := not touch.is_pressed and math.dot(touch.previous - touch.start, way) > bound.threshold;
    return .{
        is_down,
        is_pressed = is_down and not was_down,
        is_released = was_down and not is_down,
        level = if is_down { 1.0 } else { 0.0 },
    };
};

/// Tells every action what the devices did since the last tick, and adds it to what the game has yet to see, unless
/// `is_game_still`: its clock did not move in this tick, for it is paused, held or at a speed of 0. The clock of a slow
/// game moves in a tick without a step too, and that of a paused one with a single step. `app.tick_begin` calls it.
pub const tick_begin := fn(is_game_still: b8 = true) {
    @trace("input.actions") {
        let state := held();
        let step_seconds := app.step().seconds();
        for number in 0 ..= PLAYERS_MAX {
            let view := &mut state.program.views[number];
            // A player nobody holds a device of reads nothing: `source_assign` and `seat_take` mark a view before
            // any binding can read a pad for it.
            if number != 0 and not view.is_used {
                continue;
            }
            for index in 0 .. action.DECLARED.count {
                let mut reading: Reading = .{};
                if state.is_enabled {
                    for binding in state.bindings[index].view() {
                        reading.join(binding_read(state, view, Player.(number), binding));
                    }
                }
                view.states[index].advance(reading, state.access[index], step_seconds);
            }
        }
        state.game.add(&state.program, is_game_still, state.object);
    }
};

/// Says whose system runs next, so that it is told by its own clock. `app.tick_turn` calls it, and with `.program` after
/// the last.
pub const turn := fn(clock: app.Clock) {
    held().turn = clock;
};

/// What the step was told, the next is not. The app calls it after each step of the game.
pub const game_step_end := fn() {
    let game := &mut held().game;
    for view in game.views {
        if view.is_used {
            view.step();
        }
    }
    for index in 0 .. GAMEPADS_MAX {
        let .some(pad) := &mut game.gamepads[index] else {
            continue;
        };
        if pad.is_gone {
            game.gamepads[index] = .none;
        } else {
            pad.buttons.step();
        }
    }
    game.typing_clear();
};

/// Adds what the tick told the program.
const Record.add := fn(game: *mut Record, now: *Record, is_still: b8, object: live.Object) {
    let mut presses_dropped: u64 = 0;
    for number in 0 .. VIEWS {
        if now.views[number].is_used {
            let dropped := game.views[number].add(&now.views[number], is_still);
            // That of all devices has those of every player.
            presses_dropped += if number == 0 { dropped } else { 0 };
        }
    }
    for index in 0 .. GAMEPADS_MAX {
        let .some(pad) := &now.gamepads[index] else {
            // One that is gone stays until a step has seen its buttons let go.
            if is_still {
                game.gamepads[index] = .none;
            }
            continue;
        };
        let mut kept := *pad;
        kept.buttons = .{};
        if let .some(before) := &game.gamepads[index] and before.id == pad.id {
            kept.buttons = before.buttons;
        }
        presses_dropped += kept.add(pad, is_still);
        game.gamepads[index] = .some(kept);
    }
    if presses_dropped > 0 {
        context.live.add(object, CONTROLS_GAME_PRESSES_DROPPED, presses_dropped);
    }
    if is_still {
        game.typing_clear();
        return;
    }
    for edit in now.edits.view() {
        switch *edit {
            case .letters(words): { game.typed_add(words, object, CONTROLS_GAME_DROPPED); };
            case .erased(times): { game.erased_add(times, object, CONTROLS_GAME_ERASURES_DROPPED); };
        }
    }
};

const Record.typing_clear := fn(record: *mut Record) {
    record.typed.clear();
    record.edits.clear();
    record.is_typing_cut = false;
};

/// Answers how many presses of keys and mouse buttons were dropped.
const View.add := fn(game: *mut View, now: *View, is_still: b8) -> u64 {
    game.is_used = true;
    let dropped := game.keys.add(&now.keys, is_still) + game.mouse.add(&now.mouse, is_still);
    // The same keys once more.
    _ = game.places.add(&now.places, is_still);
    game.modifiers = now.modifiers;
    game.mouse_position = now.mouse_position;
    game.mouse_delta = if is_still { .{ 0.0, 0.0 } } else { game.mouse_delta + now.mouse_delta };
    game.wheel = if is_still { .{ 0.0, 0.0 } } else { game.wheel + now.wheel };
    game.touches_add(now);
    if is_still {
        // A finger lifted meanwhile is gone without a release, as one the system took over is.
        game.touches_roll();
    }
    for index in 0 .. now.states.count {
        let happened := &now.states[index];
        let entry := &mut game.states[index];
        _ = entry.changes.add(happened.changes.presses, happened.changes.releases, happened.is_down, is_still);
        entry.level_now = happened.level;
        entry.show();
    }
    return dropped;
};

const View.step := fn(game: *mut View) {
    game.keys.step();
    game.places.step();
    game.mouse.step();
    game.movement_roll();
    game.touches_roll();
    for entry in game.states {
        entry.changes.step();
        entry.history = entry.history << 1;
        entry.show();
    }
};

/// The lowest bit of the history is the step at hand.
const ActionState.show := fn(state: *mut ActionState) {
    state.is_pressed = state.changes.presses > 0;
    state.is_released = state.changes.releases > 0;
    state.is_down = state.changes.is_held();
    state.level = if state.is_down == state.changes.is_down {
        state.level_now
    } else if state.is_down {
        1.0
    } else {
        0.0
    };
    state.history = ((state.history >> 1) << 1) | (if state.is_pressed { 1 } else { 0 });
};

const View.touches_add := fn(game: *mut View, now: *View) {
    // One the system took over is gone at once.
    game.touches.retain(fn[now](touch) touch.is_released or touch_lies(now, touch.finger));
    for touch in now.touches.view() {
        if let .some(kept) := touch_down(game, touch.finger) {
            kept.position = touch.position;
            kept.is_down = touch.is_down;
            kept.is_released = touch.is_released;
            continue;
        }
        if game.touches.count == TOUCHES_MAX {
            // Taps from long before the next step make way for fingers that lie there now.
            game.touches.retain(fn(old) not old.is_released);
        }
        _ = game.touches.push(*touch);
    }
};

const touch_lies := fn(view: *View, finger: u64) -> b8 {
    for touch in view.touches.view() {
        if touch.finger == finger {
            return true;
        }
    }
    return false;
};

const View.touches_roll := fn(view: *mut View) {
    view.touches.retain(fn(touch) not touch.is_released);
    for touch in view.touches.view() {
        touch.is_pressed = false;
        touch.previous = touch.position;
    }
};

const View.movement_roll := fn(view: *mut View) {
    view.mouse_delta = .{ 0.0, 0.0 };
    view.wheel = .{ 0.0, 0.0 };
};

const ActionState.advance := fn(state: *mut ActionState, reading: Reading, how: Access, step_seconds: f64) {
    let ticks_before := state.held_ticks;
    state.held_ticks = if reading.is_down { math.add_saturate(ticks_before, 1) } else { 0 };
    if how.mode == .hold and how.hold_seconds <= 0.0 {
        state.is_down = reading.is_down;
        state.is_pressed = reading.is_pressed;
        state.is_released = reading.is_released;
        state.level = reading.level;
    } else {
        // Counted in ticks, so that it falls on the same one at every frame rate and in a replay. A tap that begins and
        // ends in one tick is held in none, and yet it is a press.
        let (is_held, is_reached): (b8, b8) = if how.hold_seconds <= 0.0 {
            (reading.is_down or reading.is_pressed, reading.is_pressed or (reading.is_down and not state.was_held))
        } else {
            let wanted := math.ceil(convert.exact(f64, how.hold_seconds) / step_seconds - 1e-3);
            let needed := convert.saturate(u32, math.max(wanted, 1.0));
            (state.held_ticks >= needed, state.held_ticks >= needed and ticks_before < needed)
        };
        if how.mode == .toggle and is_reached {
            state.is_latched = not state.is_latched;
        }
        let was_down := state.is_down;
        state.is_down = if how.mode == .toggle { state.is_latched } else { is_held };
        state.is_pressed = state.is_down and not was_down;
        state.is_released = was_down and not state.is_down;
        state.level = if state.is_down { 1.0 } else { 0.0 };
    }
    // A hold and a toggle make one of all that happens in a tick.
    let is_counted := how.mode == .hold and how.hold_seconds <= 0.0;
    state.changes = .{
        presses = math.max(if is_counted { reading.presses } else { 0 }, if state.is_pressed { 1 } else { 0 }),
        releases = math.max(if is_counted { reading.releases } else { 0 }, if state.is_released { 1 } else { 0 }),
    };
    state.was_held = reading.is_down;
    state.history = (state.history << 1) | (if state.is_pressed { 1 } else { 0 });
};

// Devices as they are.

pub const key_pressed := fn(key: Key, by: Player = ANY) -> b8 {
    return view_of(by).keys.pressed[meta.enum_value(key)];
};

/// The keys pressed in this tick, by their numbers: one pass over the keys that are down or changed and not over all
/// of them. The slice stands until the next call.
pub const keys_pressed := fn(by: Player = ANY) -> Slice(*Key) {
    let pressed := &mut held().keys_pressed_last;
    pressed.clear();
    let table := &view_of(by).keys;
    for word in 0 .. table.touched.count {
        let mut pending := table.touched[word];
        while pending != 0 limit iterations 64 {
            let number := word * 64 + bits.trailing_zeros(pending);
            pending &= pending - 1;
            if table.pressed[number] and let .some(key) := Key.from_value(convert.exact(u16, number)) {
                _ = pressed.push(key);
            }
        }
    }
    return pressed.view();
};

pub const key_down := fn(key: Key, by: Player = ANY) -> b8 {
    return view_of(by).keys.down[meta.enum_value(key)];
};

pub const key_released := fn(key: Key, by: Player = ANY) -> b8 {
    return view_of(by).keys.released[meta.enum_value(key)];
};

pub const place_down := fn(place: Key, by: Player = ANY) -> b8 {
    return view_of(by).places.down[meta.enum_value(place)];
};

pub const modifiers := fn(by: Player = ANY) -> Modifiers {
    return view_of(by).modifiers;
};

pub const mouse_pressed := fn(button: MouseButton, by: Player = ANY) -> b8 {
    return view_of(by).mouse.pressed[meta.enum_value(button)];
};

pub const mouse_down := fn(button: MouseButton, by: Player = ANY) -> b8 {
    return view_of(by).mouse.down[meta.enum_value(button)];
};

pub const mouse_released := fn(button: MouseButton, by: Player = ANY) -> b8 {
    return view_of(by).mouse.released[meta.enum_value(button)];
};

/// In pixels of the window it is in.
pub const mouse_position := fn(by: Player = ANY) -> f32x2 {
    return view_of(by).mouse_position;
};

pub const mouse_window := fn() -> ?window.Handle {
    return held().mouse_window;
};

/// How far it moved in this tick.
pub const mouse_delta := fn(by: Player = ANY) -> f32x2 {
    return view_of(by).mouse_delta;
};

pub const mouse_wheel := fn(by: Player = ANY) -> f32x2 {
    return view_of(by).wheel;
};

/// The same over the whole frame, for a draw.
pub const mouse_wheel_frame := fn() -> f32x2 {
    return held().wheel_frame;
};

pub const touches := fn(by: Player = ANY) -> Slice(*Touch) {
    return view_of(by).touches.view();
};

/// The first that went down in `region`, x, y, width and height in pixels.
pub const touch_in := fn(region: f32x4, by: Player = ANY) -> ?*Touch {
    for touch in touches(by) {
        let at := touch.start - f32x2.{ region.x, region.y };
        if at.x >= 0.0 and at.x < region.z and at.y >= 0.0 and at.y < region.w {
            return .some(touch);
        }
    }
    return .none;
};

pub const gamepads := fn() -> GamepadWalk {
    return .{};
};

pub const GamepadWalk := struct { position: u64 = 0; };
pub const GamepadWalk.Item := *Gamepad;

pub const GamepadWalk.next := fn(walk: *mut GamepadWalk) -> ?*Gamepad {
    let slots := &told().gamepads;
    while walk.position < GAMEPADS_MAX limit iterations GAMEPADS_MAX {
        walk.position += 1;
        if let .some(pad) := &slots[walk.position - 1] {
            return .some(pad);
        }
    }
    return .none;
};

pub const GamepadWalk.walk := fn(walk: GamepadWalk) -> GamepadWalk {
    return walk;
};

pub const gamepad := fn(id: GamepadId) -> ?*Gamepad {
    for pad in gamepads() {
        if pad.id == id {
            return .some(pad);
        }
    }
    return .none;
};

// Players.

/// Everything from `source` counts for `by` as well as for `ANY`. A pad that goes and comes back is still theirs, unless
/// they were given another meanwhile.
pub const source_assign := fn(source: Source, by: Player) -> Result(void, union { full; })
requires by != ANY
{
    let .some(entry) := source_seen(held(), source) else {
        log.warn("a device is no player's: the players hold too many", .{ source, sources_max = SOURCES_MAX });
        return .error(.full);
    };
    let before := entry.player;
    entry.player = by;
    if before != ANY and before != by {
        // What it holds down is let go in the views of its new player.
        player_clear(held(), before);
    }
    held().program.views[u8.(by)].is_used = true;
    if source.device == .gamepad {
        seats_forget(held(), by);
    }
};

const seats_forget := fn(state: *mut State, by: Player) {
    state.seats.retain(fn[by](seat) seat.player != by);
};

/// Makes it no player's again. For a pad that went, however long ago, its place is then not kept.
pub const source_release := fn(source: Source) {
    let state := held();
    if source.device == .gamepad {
        let id := source.id;
        state.seats.retain(fn[id](seat) seat.id != id);
    }
    let by := source_player(source);
    if by == ANY {
        return;
    }
    for entry in state.sources.view() {
        if entry.source == source {
            entry.player = ANY;
        }
    }
    // Whatever the device held or latched, nothing is left to let it go.
    player_clear(state, by);
};

/// Nobody holds anything, and every device is no player's.
pub const players_reset := fn() {
    let state := held();
    for entry in state.sources.view() {
        source_release(entry.source);
    }
    state.seats.clear();
};

const player_clear := fn(state: *mut State, by: Player) {
    view_clear(&mut state.program.views[u8.(by)]);
    view_clear(&mut state.game.views[u8.(by)]);
};

const view_clear := fn(view: *mut View) {
    let states := view.states;
    for state in states {
        *state = .{};
    }
    *view = .{ states, is_used = view.is_used };
};

/// `ANY` where it is no player's.
pub const source_player := fn(source: Source) -> Player {
    for entry in held().sources.view() {
        if entry.source == source {
            return entry.player;
        }
    }
    return ANY;
};

/// The device used last, whose labels a hint shows.
pub const source_last := fn() -> ?Source {
    return held().source_last;
};

/// The devices heard of, with whose each is. Past `SOURCES_MAX` the one known longest that is no player's makes way, and
/// is known again with its next event.
pub const sources := fn() -> Slice(*Held) {
    return held().sources.view();
};

const source_seen := fn(state: *mut State, source: Source) -> ?*mut Held {
    for entry in state.sources.view() {
        if entry.source == source {
            return .some(entry);
        }
    }
    if state.sources.count == SOURCES_MAX and not source_make_way(state) {
        return .none;
    }
    _ = state.sources.push(.{ source });
    context.live.set(state.object, CONTROLS_SOURCES, state.sources.count);
    return .some(&mut state.sources.view()[state.sources.count - 1]);
};

const source_make_way := fn(state: *mut State) -> b8 {
    for position in 0 .. state.sources.count {
        if state.sources[position].player == ANY {
            _ = state.sources.remove(position);
            return true;
        }
    }
    return false;
};

/// A device that is gone for good: SDL gives one that comes back a new id.
const source_forget := fn(state: *mut State, source: Source) {
    for position in 0 .. state.sources.count {
        if state.sources[position].source != source {
            continue;
        }
        let by := state.sources.remove(position).player;
        context.live.set(state.object, CONTROLS_SOURCES, state.sources.count);
        if by != ANY {
            // What it latched, its player may have nothing left to undo.
            for entry in state.program.views[u8.(by)].states {
                entry.is_latched = false;
            }
        }
        return;
    }
};

// Text.

pub const TextKind := enum u8 { line; multiline; password; };

/// Starts typing into a window; a field calls it for as long as it has the focus, and only the first call does anything.
/// But a person can put the screen's keyboard away, of which nothing tells, so a call that comes from a tap on the field
/// says `is_tapped`, and shows it again.
pub const text_begin := fn(
    view: *mut window.Window,
    kind: TextKind = .line,
    is_tapped: b8 = false,
) -> Result(void, window.Error) {
    let state := held();
    if let .some(typing) := &mut state.typing {
        if typing.view == view.handle {
            if typing.kind != kind {
                typing.kind = kind;
                if typing.restarts is .none {
                    typing.restarts = .some(context.clock.elapsed() + TYPING_RESTART);
                    return typing_tell(view, .none);
                }
            } else if is_tapped and typing.restarts is .none {
                // SDL shows a keyboard that is away and leaves what is typed as it is.
                return typing_tell(view, .some(kind));
            }
            return;
        }
        text_end();
    }
    typing_tell(view, .some(kind))!;
    state.typing = .some(.{ view = view.handle, kind });
};

/// A window that is not ours, a terminal's, types without being asked to.
const typing_tell := fn(view: *mut window.Window, kind: ?TextKind) -> Result(void, window.Error) {
    if view.is_attached {
        view.is_typing = kind is .some(_);
        return;
    }
    return view.change(.typing(kind));
};

pub const text_end := fn() {
    let state := held();
    if let .some(typing) := state.typing and let .some(view) := window.get(typing.view) {
        if let .error(refusal) := typing_tell(view, .none) {
            log.warn("typing did not stop", .{ name = view.name(), refusal });
        }
    }
    state.typing = .none;
    // An input method that is cut off would leave its candidate standing.
    composition_set(state, "", 0, 0);
};

pub const text_is_active := fn() -> b8 {
    return held().typing is .some(_);
};

/// What was typed in this tick, letters and backspaces in the order they came: a screen's keyboard that corrects "teh"
/// sends two backspaces and "he" at once. It holds until the tick ends.
///
/// `.erased` is a backspace pressed without control, alt or super. With one of them only `key_pressed(.backspace)` tells
/// of it, so a field can erase a word instead. One held down is one press, for its repeats are the field's to make.
pub const text_edits := fn() -> Slice(*TextEdit) {
    return told().edits.view();
};

/// The letters of `text_edits` alone, for a program where nothing is taken back.
pub const text := fn() -> String {
    return told().typed.view();
};

/// What an input method has open and not committed, and the part of it that is chosen, always whole characters of it.
pub const text_composition := fn() -> event.Composition {
    let state := held();
    return .{ text = state.composed.view(), start = state.composed_start, count = state.composed_count };
};

/// Where the text stands, x, y, width and height in pixels, so that candidates and the screen's keyboard keep clear.
pub const text_area_set := fn(view: *mut window.Window, area: f32x4) -> Result(void, window.Error) {
    return view.change(.typing_area(area));
};

const composition_set := fn(state: *mut State, words: String, first: u32, count: u32) {
    state.composed.set(words);
    // What was cut off, or a tool that counts wrongly, would leave the part outside the text or inside a character.
    let kept := state.composed.view();
    let before := texts.truncate(kept, first);
    state.composed_start = convert.exact(u32, before.count);
    state.composed_count = convert.exact(u32, texts.truncate(kept[before.count..], count).count);
};

// What the engine calls.

/// Takes one event into the state. `event.deliver` calls it at handler order 0.
pub const event_apply := fn(happened: *event.Event) {
    let state := held();
    let mut by := ANY;
    if let .some(source) := happened.source {
        if let .some(entry) := source_seen(state, source) {
            by = entry.player;
        }
        if is_use(&happened.kind) {
            state.source_last = .some(source);
        }
    }
    if live.IS_MEASURING {
        context.live.add(state.object, CONTROLS_EVENTS);
    }
    view_apply(&mut state.program.views[0], happened);
    if happened.kind is .key_up(_) and happened.source == .some(KEYBOARDS_ALL) {
        for number in 1 .. VIEWS {
            if state.program.views[number].is_used {
                view_apply(&mut state.program.views[number], happened);
            }
        }
    } else if by != ANY {
        view_apply(&mut state.program.views[u8.(by)], happened);
    }
    offer(state, happened);
    switch happened.kind {
        case .mouse_moved(_), .mouse_down(_): { state.mouse_window = happened.window; };
        case .mouse_wheel(wheel): { state.wheel_frame += finite(wheel.amount); };
        case .text_typed(words): { state.program.typed_add(words, state.object, CONTROLS_DROPPED); };
        case .key_down(stroke): {
            if stroke.key == .backspace and not stroke.is_repeat and not has_command(stroke.modifiers) {
                state.program.erased_add(1, state.object, CONTROLS_ERASURES_DROPPED);
            }
        };
        case .text_composed(composition): {
            composition_set(state, composition.text, composition.start, composition.count);
        };
        case .gamepad_added(_), .gamepad_removed, .gamepad_down(_), .gamepad_up(_), .gamepad_axis(_): {
            if let .some(source) := happened.source {
                gamepad_apply(state, source, &happened.kind);
            }
        };
        // The system throws an open composition away with the focus, and not every one says so.
        case .window_focus_lost: { composition_set(state, "", 0, 0); };
        case .window_closed: {
            if let .some(typing) := state.typing and happened.window == .some(typing.view) {
                text_end();
            }
        };
        case _: {};
    }
};

/// Whether a person did something with the device; a stick that trembles is no such thing.
const is_use := fn(kind: *event.Kind) -> b8 {
    return switch *kind {
        case .key_down(_), .mouse_down(_), .mouse_moved(_), .mouse_wheel(_), .finger_down(_), .gamepad_down(_): true;
        case .gamepad_axis(moved): { math.abs(moved.value) > AXIS_OFFER };
        case _: { false };
    };
};

/// What a broken driver or a tool sends as a position that is none counts as no movement.
const finite := fn(value: f32x2) -> f32x2 {
    return if math.is_finite(value) { value } else { .{ 0.0, 0.0 } };
};

const Record.typed_add := fn(record: *mut Record, words: String, object: live.Object, number: u64) {
    let mut from := record.typed.count;
    if record.edits.count > 0 and let .letters(before) := record.edits[record.edits.count - 1] {
        // They lie right in front, so both are one step.
        from -= before.count;
        _ = record.edits.pop();
    }
    let has_room := not record.is_typing_cut and record.edits.count < TEXT_EDITS_MAX;
    let room := if has_room { TEXT_BYTES_MAX - record.typed.count } else { 0 };
    let kept := texts.truncate(words, room);
    // Cut to what is left, so it always fits.
    _ = record.typed.append(kept);
    if record.typed.count > from {
        _ = record.edits.push(.letters(record.typed.view()[from..]));
    }
    if kept.count < words.count {
        context.live.add(object, number, words.count - kept.count);
        record.typing_cut();
    }
};

const Record.erased_add := fn(record: *mut Record, pressed_times: u32, object: live.Object, number: u64) {
    if not record.is_typing_cut and record.edits.count > 0 and let .erased(times) := &mut record.edits[
        record.edits.count - 1
    ] {
        *times += pressed_times;
        return;
    }
    if record.is_typing_cut or record.edits.push(.erased(pressed_times)) is .error(_) {
        context.live.add(object, number, pressed_times);
        record.typing_cut();
    }
};

const Record.typing_cut := fn(record: *mut Record) {
    if not record.is_typing_cut {
        record.is_typing_cut = true;
        log.warn(
            "too much is typed for one tick or step, and the rest of it is dropped",
            .{ bytes_max = TEXT_BYTES_MAX, edits_max = TEXT_EDITS_MAX },
        );
    }
};

/// Whether a key pressed with them is a command and types nothing.
const has_command := fn(held_keys: Modifiers) -> b8 {
    return .left_control in held_keys or .right_control in held_keys or .left_alt in held_keys
        or .right_alt in held_keys or .left_super in held_keys or .right_super in held_keys;
};

const view_apply := fn(view: *mut View, happened: *event.Event) {
    view.is_used = true;
    switch happened.kind {
        case .key_down(stroke): {
            // The system knows the locks and AltGr, which the keys pressed do not tell.
            view.modifiers = stroke.modifiers;
            if stroke.key != .unknown {
                let index := meta.enum_value(stroke.key);
                if not view.keys.down[index] {
                    view.pressed_with[index] = stroke.modifiers;
                }
                view.keys.press(index);
            }
            if stroke.place != .unknown {
                view.places.press(meta.enum_value(stroke.place));
            }
        };
        case .key_up(stroke): {
            view.modifiers = stroke.modifiers;
            view.keys.release(meta.enum_value(stroke.key));
            view.places.release(meta.enum_value(stroke.place));
        };
        case .mouse_moved(motion): {
            if math.is_finite(motion.position) {
                view.mouse_position = motion.position;
            }
            view.mouse_delta += finite(motion.delta);
        };
        case .mouse_down(press): { view.mouse.press(meta.enum_value(press.button)); };
        case .mouse_up(press): { view.mouse.release(meta.enum_value(press.button)); };
        case .mouse_wheel(wheel): { view.wheel += finite(wheel.amount); };
        case .finger_down(finger): {
            // An eleventh finger is not seen.
            _ = view.touches.push(
                .{
                    finger = finger.finger,
                    start = finger.position,
                    position = finger.position,
                    previous = finger.position,
                    window_size = math.max(finger.window_size, .{ 1.0, 1.0 }),
                },
            );
        };
        case .finger_moved(finger): {
            if let .some(touch) := touch_down(view, finger.finger) {
                touch.position = finger.position;
            }
        };
        case .finger_up(finger): {
            if let .some(touch) := touch_down(view, finger.finger) {
                touch.position = finger.position;
                touch.is_down = false;
                touch.is_released = true;
            }
        };
        // Without a release, so that a gesture of the system's never fires the button it began on.
        case .finger_cancelled(finger): {
            let gone := finger.finger;
            view.touches.retain(fn[gone](touch) touch.finger != gone or not touch.is_down);
        };
        case _: {};
    }
};

const touch_down := fn(view: *mut View, finger: u64) -> ?*mut Touch {
    for touch in view.touches.view() {
        if touch.is_down and touch.finger == finger {
            return .some(touch);
        }
    }
    return .none;
};

const gamepad_apply := fn(state: *mut State, source: Source, kind: *event.Kind) {
    let id := GamepadId.(source.id);
    let mut free: ?u64 = .none;
    let mut known: ?u64 = .none;
    for index in 0 .. GAMEPADS_MAX {
        if let .some(pad) := &state.program.gamepads[index] {
            if pad.id == id {
                known = .some(index);
            }
        } else if free is .none {
            free = .some(index);
        }
    }
    if let .gamepad_added(information) := kind {
        if known is .none and free is .none {
            free = gamepad_gone(state);
        }
        let .some(index) := (if known is .some(_) { known } else { free }) else {
            log.warn("a gamepad is not heard: too many are connected", .{ id = source.id });
            return;
        };
        state.program.gamepads[index] = .some(Gamepad.create(id, information));
        gamepads_count(state);
        seat_take(state, source, information.identity);
        return;
    }
    let .some(index) := known else {
        if kind is .gamepad_removed {
            source_forget(state, source);
        }
        return;
    };
    let .some(pad) := &mut state.program.gamepads[index] else {
        unreachable;
    };
    if pad.is_gone {
        // An event that comes late, or a second time.
        return;
    }
    switch *kind {
        case .gamepad_down(button): { pad.buttons.press(meta.enum_value(button)); };
        case .gamepad_up(button): { pad.buttons.release(meta.enum_value(button)); };
        case .gamepad_axis(moved): { pad.axis_moved(moved.axis, math.clamp(moved.value, -1.0 ..= 1.0)); };
        case .gamepad_removed: {
            // Its player keeps it until the tick ends, or would not hear that its buttons were let go.
            pad.leave();
            let identity := pad.identity;
            seat_keep(state, .{ id = source.id, identity, player = source_player(source) });
        };
        case _: {};
    }
};

const gamepads_count := fn(state: *mut State) {
    let mut connected: u64 = 0;
    for slot in &state.program.gamepads {
        connected += if slot is .some(_) { 1 } else { 0 };
    }
    context.live.set(state.object, CONTROLS_GAMEPADS, connected);
};

const seat_keep := fn(state: *mut State, seat: Seat) {
    if seat.identity == 0 or seat.player == ANY {
        return;
    }
    if state.seats.count == PLAYERS_MAX {
        _ = state.seats.remove(0);
    }
    _ = state.seats.push(seat);
};

/// Of two pads that share an identity the one that comes back first gets the place of the one that went first.
const seat_take := fn(state: *mut State, source: Source, identity: u64) {
    for position in 0 .. state.seats.count {
        let seat := state.seats[position];
        if seat.identity != identity {
            continue;
        }
        if let .some(entry) := source_seen(state, source) and entry.player == ANY {
            entry.player = seat.player;
            state.program.views[u8.(seat.player)].is_used = true;
            _ = state.seats.remove(position);
            log.info("a gamepad is its player's again", .{ id = source.id, player = u8.(seat.player) });
        }
        return;
    }
};

/// Drops one that went before its tick has ended, and answers its slot.
const gamepad_gone := fn(state: *mut State) -> ?u64 {
    for index in 0 .. GAMEPADS_MAX {
        if let .some(pad) := &state.program.gamepads[index] and pad.is_gone {
            let id := pad.id;
            gamepad_drop(state, index, id);
            return .some(index);
        }
    }
    return .none;
};

const gamepad_drop := fn(state: *mut State, index: u64, id: GamepadId) {
    state.program.gamepads[index] = .none;
    gamepads_count(state);
    source_forget(state, .{ device = .gamepad, id = u32.(id) });
};

const gamepads_roll := fn(state: *mut State) {
    for index in 0 .. GAMEPADS_MAX {
        let .some(pad) := &mut state.program.gamepads[index] else {
            continue;
        };
        if pad.is_gone {
            let id := pad.id;
            gamepad_drop(state, index, id);
        } else {
            pad.roll();
        }
    }
};

const MODIFIER_KEYS: Key[8] = .{
    .left_shift,
    .right_shift,
    .left_control,
    .right_control,
    .left_alt,
    .right_alt,
    .left_super,
    .right_super,
};

const is_modifier := fn(key: Key) -> b8 {
    for named in MODIFIER_KEYS {
        if named == key {
            return true;
        }
    }
    return false;
};

/// A modifier alone is offered as it goes up again, since until then it may be the start of a chord.
const offer := fn(state: *mut State, happened: *event.Event) {
    let offered: ?Binding = switch happened.kind {
        case .key_down(stroke): {
            if stroke.key == .unknown or stroke.is_repeat or is_modifier(stroke.key) {
                .none
            } else {
                .some(chord_of(stroke))
            }
        };
        case .key_up(stroke): {
            if is_modifier(stroke.key) { .some(.key(stroke.key)) } else { .none }
        };
        case .mouse_down(press): { .some(.mouse(press.button)) };
        case .gamepad_down(button): { .some(.button(button)) };
        case .gamepad_axis(moved): {
            if math.abs(moved.value) > AXIS_OFFER {
                .some(.axis(.{ axis = moved.axis, threshold = math.copy_sign(AXIS_OFFER, moved.value) }))
            } else {
                .none
            }
        };
        case _: { .none };
    };
    if offered is .some(_) {
        state.offered = offered;
    }
};

const chord_of := fn(stroke: event.Key) -> Binding {
    let held_keys := stroke.modifiers;
    let chord: Chord = .{
        key = stroke.key,
        control = .left_control in held_keys or .right_control in held_keys,
        shift = .left_shift in held_keys or .right_shift in held_keys,
        alt = .left_alt in held_keys or .right_alt in held_keys,
        super = .left_super in held_keys or .right_super in held_keys,
    };
    let is_plain := not (chord.control or chord.shift or chord.alt or chord.super);
    return if is_plain { .key(stroke.key) } else { .chord(chord) };
};

/// Rolls the program's edges over and forgets what was typed. `app.tick_end` calls it.
pub const tick_end := fn() {
    let state := held();
    for number in 0 .. VIEWS {
        let view := &mut state.program.views[number];
        if number != 0 and not view.is_used {
            continue;
        }
        view.keys.roll();
        view.places.roll();
        view.mouse.roll();
        view.movement_roll();
        view.touches_roll();
        // What a draw after the last tick asks for is no edge any more.
        for entry in view.states {
            entry.is_pressed = false;
            entry.is_released = false;
        }
    }
    gamepads_roll(state);
    state.program.typing_clear();
    typing_restart(state);
};

const typing_restart := fn(state: *mut State) {
    let .some(typing) := &mut state.typing else {
        return;
    };
    let .some(due) := typing.restarts else {
        return;
    };
    if context.clock.elapsed() < due {
        return;
    }
    typing.restarts = .none;
    if let .some(view) := window.get(typing.view) and let .error(refusal) := typing_tell(view, .some(typing.kind)) {
        log.warn("typing did not start again", .{ name = view.name(), refusal });
    }
};

pub const frame_end := fn() {
    let state := held();
    state.wheel_frame = .{ 0.0, 0.0 };
    state.offered = .none;
};
