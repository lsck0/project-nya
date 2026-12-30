//! A gamepad's state and what its buttons are called. `engine/input` holds the pads and passes all of this on.
scope gamepad;

const bits := scope "std/bits";
const convert := scope "std/convert";
const math := scope "std/math";
const meta := scope "std/meta";
const text := scope "std/text";
const time := scope "std/time";
const window := scope "engine/window";

pub const GAMEPADS_MAX: u64 = 8;
pub const NAME_BYTES_MAX: u64 = 64;

/// How far a stick or a trigger moves before it counts, for none rests at 0.
pub const STICK_REST: f32 = 0.18;
pub const TRIGGER_REST: f32 = 0.08;

pub const Device := enum u8 { keyboard; mouse; touch; gamepad; };

/// By place, `south` is A on an Xbox pad and Cross on a PlayStation one.
pub const Button := enum u8 {
    south;
    east;
    west;
    north;
    back;
    guide;
    start;
    left_stick;
    right_stick;
    left_shoulder;
    right_shoulder;
    pad_up;
    pad_down;
    pad_left;
    pad_right;
};

/// A stick's y is down positive, as the screen's.
pub const Axis := enum u8 { left_x; left_y; right_x; right_y; left_trigger; right_trigger; };

pub const Stick := enum u8 { left; right; };

pub const GamepadId := distinct u32;

/// The next run gives it to another, so no entity holds one.
pub const GamepadId.IS_OF_ONE_RUN: b8 = true;

pub const GamepadKind := enum u8 { unknown; xbox; playstation; nintendo; steam_deck; };
pub const GamepadInformation := struct {
    name: String;
    kind: GamepadKind;
    has_rumble: b8;
    /// The same for a pad that comes back, whose id is a new one, 0 where nothing tells. Two of one model that have no
    /// serial number share it.
    identity: u64 = 0;
};

pub const BUTTON_COUNT: u64 = meta.values(Button).count;
pub const AXIS_COUNT: u64 = meta.values(Axis).count;

pub const Gamepad := struct {
    id: GamepadId;
    kind: GamepadKind;
    has_rumble: b8;
    identity: u64;
    /// Unplugged since the last tick ended. What it held is let go in this one, and with its end the pad is no more.
    is_gone: b8 = false;
    name_text: text.Fixed(NAME_BYTES_MAX) = .{};
    buttons: Edges(BUTTON_COUNT) = .{};
    axes: f32[AXIS_COUNT] = .{};
    /// Where each was when the tick before ended, and how far it went since, so a flick shorter than a tick counts.
    axes_before: f32[AXIS_COUNT] = .{};
    axes_low: f32[AXIS_COUNT] = .{};
    axes_high: f32[AXIS_COUNT] = .{};
};

/// How often one button went down and up, in this tick or, in the game's record, in what its steps have yet to see.
pub const Changes := struct {
    presses: u8 = 0;
    releases: u8 = 0;
    /// Of the game's record alone: how it is now, and how the last step left it.
    is_down: b8 = false;
    was_down: b8 = false;
};

/// How many presses of a button wait for the game at most, or a slow one would go on by itself after the hands are off.
pub const WAITING_PRESSES_MAX: u8 = 2;

/// Adds a tick's `presses` and `releases`, after which it `is_down`, and answers how many presses were too many to wait.
/// In a tick in which the game stands still a press is none of its own, and what the last step left held and is not any
/// more is let go.
pub const Changes.add := fn(changes: *mut Changes, presses: u8, releases: u8, is_down: b8, is_still: b8) -> u64 {
    changes.is_down = is_down;
    if is_still {
        changes.presses = 0;
        changes.releases = if changes.was_down and not is_down { 1 } else { 0 };
        return 0;
    }
    let waiting := math.add_saturate(changes.presses, presses);
    let dropped := math.subtract_saturate(waiting, WAITING_PRESSES_MAX);
    changes.presses = waiting - dropped;
    // Each goes with a release beside it, so what is left still ends as the button is now.
    let releases_kept := math.subtract_saturate(math.add_saturate(changes.releases, releases), dropped);
    changes.releases = math.min(releases_kept, changes.presses + 1);
    return u64.(dropped);
};

/// What the step at hand sees: one press and one release at most, and whether it is held after them. The rest is for
/// the steps after it, so two taps between two steps are two.
pub const Changes.is_held := fn(changes: *Changes) -> b8 {
    let presses := math.subtract_saturate(changes.presses, 1);
    let releases := math.subtract_saturate(changes.releases, 1);
    // They take turns, so the one that is left more often comes next.
    return if presses == releases { changes.is_down } else { releases > presses };
};

pub const Changes.step := fn(changes: *mut Changes) {
    changes.was_down = changes.is_held();
    changes.presses = math.subtract_saturate(changes.presses, 1);
    changes.releases = math.subtract_saturate(changes.releases, 1);
};

/// What is held and what has changed since the last tick ended.
pub const Edges := struct(COUNT: u64) {
    down: b8[COUNT] = .{};
    pressed: b8[COUNT] = .{};
    released: b8[COUNT] = .{};
    changes: Changes[COUNT] = .{};
    /// Bit `index` is set unless its entry rests: not down, no edge and no change waiting. A pass over the table goes
    /// over the entries that are set alone, for a tick has a few keys that are down or changed among hundreds.
    touched: u64[(COUNT + 63) / 64] = .{};
};

const WORD_BITS: u64 = 64;

const Edges.touched_set := fn(edges: *mut Edges($COUNT), index: u64) {
    edges.touched[index / WORD_BITS] |= u64.(1) << (index % WORD_BITS);
};

const Edges.touched_clear := fn(edges: *mut Edges($COUNT), index: u64) {
    edges.touched[index / WORD_BITS] &= ~(u64.(1) << (index % WORD_BITS));
};

/// A repeat of what is held already is no new press.
pub const Edges.press := fn(edges: *mut Edges($COUNT), index: u64) {
    if not edges.down[index] {
        edges.pressed[index] = true;
        edges.changes[index].presses = math.add_saturate(edges.changes[index].presses, 1);
        edges.touched_set(index);
    }
    edges.down[index] = true;
};

pub const Edges.release := fn(edges: *mut Edges($COUNT), index: u64) {
    if edges.down[index] {
        edges.released[index] = true;
        edges.changes[index].releases = math.add_saturate(edges.changes[index].releases, 1);
        edges.touched_set(index);
    }
    edges.down[index] = false;
};

pub const Edges.roll := fn(edges: *mut Edges($COUNT)) {
    for word in 0 .. edges.touched.count {
        let mut pending := edges.touched[word];
        while pending != 0 limit iterations WORD_BITS {
            let index := word * WORD_BITS + bits.trailing_zeros(pending);
            pending &= pending - 1;
            edges.pressed[index] = false;
            edges.released[index] = false;
            edges.changes[index] = .{};
            if not edges.down[index] {
                edges.touched_clear(index);
            }
        }
    }
};

/// Adds a tick's edges, `now`, to the game's, and answers how many presses were dropped. An entry at rest in both has
/// nothing to add.
pub const Edges.add := fn(edges: *mut Edges($COUNT), now: *Edges(COUNT), is_still: b8) -> u64 {
    let mut dropped: u64 = 0;
    for word in 0 .. edges.touched.count {
        let mut pending := edges.touched[word] | now.touched[word];
        while pending != 0 limit iterations WORD_BITS {
            let index := word * WORD_BITS + bits.trailing_zeros(pending);
            pending &= pending - 1;
            let told := &now.changes[index];
            dropped += edges.changes[index].add(told.presses, told.releases, now.down[index], is_still);
            edges.show(index);
        }
    }
    return dropped;
};

/// Goes on to the next step of the game.
pub const Edges.step := fn(edges: *mut Edges($COUNT)) {
    for word in 0 .. edges.touched.count {
        let mut pending := edges.touched[word];
        while pending != 0 limit iterations WORD_BITS {
            let index := word * WORD_BITS + bits.trailing_zeros(pending);
            pending &= pending - 1;
            edges.changes[index].step();
            edges.show(index);
        }
    }
};

/// Writes what the changes of the entry say, and whether the entry rests now.
const Edges.show := fn(edges: *mut Edges($COUNT), index: u64) {
    let changes := &edges.changes[index];
    edges.pressed[index] = changes.presses > 0;
    edges.released[index] = changes.releases > 0;
    edges.down[index] = changes.is_held();
    let is_resting := not edges.down[index] and changes.presses == 0 and changes.releases == 0 and not changes.is_down
        and not changes.was_down;
    if is_resting {
        edges.touched_clear(index);
    } else {
        edges.touched_set(index);
    }
};

pub const Gamepad.create := fn(id: GamepadId, information: *GamepadInformation) -> Gamepad {
    let mut pad: Gamepad = .{
        id,
        kind = information.kind,
        has_rumble = information.has_rumble,
        identity = information.identity,
    };
    pad.name_text.set(information.name);
    return pad;
};

pub const Gamepad.name := fn(pad: *Gamepad) -> String {
    return pad.name_text.view();
};

pub const Gamepad.pressed := fn(pad: *Gamepad, button: Button) -> b8 {
    return pad.buttons.pressed[meta.enum_value(button)];
};

pub const Gamepad.down := fn(pad: *Gamepad, button: Button) -> b8 {
    return pad.buttons.down[meta.enum_value(button)];
};

pub const Gamepad.released := fn(pad: *Gamepad, button: Button) -> b8 {
    return pad.buttons.released[meta.enum_value(button)];
};

/// As it was read, 0 to 1 for a trigger and -1 to 1 for a stick.
pub const Gamepad.axis := fn(pad: *Gamepad, axis: Axis) -> f32 {
    return pad.axes[meta.enum_value(axis)];
};

/// Without its rest and stretched over what is left, so it starts at 0 and still reaches 1.
pub const rested := fn(axis: Axis, value: f32) -> f32 {
    let is_trigger := axis == .left_trigger or axis == .right_trigger;
    let rest := if is_trigger { TRIGGER_REST } else { STICK_REST };
    let size := math.abs(value);
    if size < rest or (is_trigger and value < 0.0) {
        return 0.0;
    }
    return math.copy_sign(math.min((size - rest) / (1.0 - rest), 1.0), value);
};

/// Both axes with one round rest between them, so a stick held diagonally does not snap to a line. Never longer than 1.
pub const Gamepad.stick := fn(pad: *Gamepad, stick: Stick) -> f32x2 {
    let at: f32x2 = switch stick {
        case .left: { .{ pad.axis(.left_x), pad.axis(.left_y) } };
        case .right: { .{ pad.axis(.right_x), pad.axis(.right_y) } };
    };
    let size := math.length(at);
    if size < STICK_REST {
        return .{ 0.0, 0.0 };
    }
    return at / size * math.min((size - STICK_REST) / (1.0 - STICK_REST), 1.0);
};

/// `low` and `high` are the two motors, 0 to 1. Nothing at all ends one that runs.
pub const Gamepad.rumble := fn(
    pad: *Gamepad,
    low: f32,
    high: f32,
    duration: time.Duration,
) -> Result(void, window.Error) {
    let unsupported := window.Error.unsupported(.{ operation = "gamepad.rumble", reason = "the pad has no motors" });
    if not pad.has_rumble {
        return .error(unsupported);
    }
    let display := context.windows.display.or_error(.no_display)!;
    return display.rumble(
        display,
        pad.id,
        math.clamp(low, 0.0 ..= 1.0),
        math.clamp(high, 0.0 ..= 1.0),
        convert.saturate(u32, duration.nanoseconds() / 1000000),
    );
};

pub const Gamepad.axis_moved := fn(pad: *mut Gamepad, axis: Axis, value: f32) {
    let index := meta.enum_value(axis);
    pad.axes[index] = value;
    pad.axes_low[index] = math.min(pad.axes_low[index], value);
    pad.axes_high[index] = math.max(pad.axes_high[index], value);
};

/// Lets go of every button, stick and trigger, as a pad that is unplugged does not say.
pub const Gamepad.leave := fn(pad: *mut Gamepad) {
    for index in 0 .. BUTTON_COUNT {
        pad.buttons.release(index);
    }
    for axis in meta.values(Axis) {
        pad.axis_moved(*axis, 0.0);
    }
    pad.is_gone = true;
};

/// The same for a pad: `now` is how it is, and `pad` keeps the buttons its steps have yet to see.
pub const Gamepad.add := fn(pad: *mut Gamepad, now: *Gamepad, is_still: b8) -> u64 {
    let mut buttons := pad.buttons;
    let dropped := buttons.add(&now.buttons, is_still);
    *pad = *now;
    pad.buttons = buttons;
    return dropped;
};

pub const Gamepad.roll := fn(pad: *mut Gamepad) {
    pad.buttons.roll();
    pad.axes_before = pad.axes;
    pad.axes_low = pad.axes;
    pad.axes_high = pad.axes;
};

/// By kind, in the order of `Button`, the four of the pad left out since they are called the same everywhere.
const LABELS: String[11][5] = .{
    .{
        "South",
        "East",
        "West",
        "North",
        "Back",
        "Guide",
        "Start",
        "Left stick",
        "Right stick",
        "Left shoulder",
        "Right shoulder",
    },
    .{ "A", "B", "X", "Y", "View", "Xbox", "Menu", "LS", "RS", "LB", "RB" },
    .{ "Cross", "Circle", "Square", "Triangle", "Create", "PS", "Options", "L3", "R3", "L1", "R1" },
    .{ "B", "A", "Y", "X", "Minus", "Home", "Plus", "LS", "RS", "L", "R" },
    .{ "A", "B", "X", "Y", "View", "Steam", "Menu", "L3", "R3", "L1", "R1" },
};

pub const button_label := fn(kind: GamepadKind, button: Button) -> String {
    return switch button {
        case .pad_up: { "D-pad up" };
        case .pad_down: { "D-pad down" };
        case .pad_left: { "D-pad left" };
        case .pad_right: { "D-pad right" };
        case _: { LABELS[meta.enum_value(kind)][meta.enum_value(button)] };
    };
};
