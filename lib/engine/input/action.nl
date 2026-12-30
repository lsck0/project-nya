//! Actions and what they are bound to: the types, the table of every action a program declares and what a person reads
//! for a binding. What an action does right now is asked of `engine/input`, through which all of this is reached.
scope action;

const app := scope "engine/app";
const arena := scope "std/arena";
const convert := scope "std/convert";
const keys := scope "engine/input/key";
const list := scope "std/list";
const meta := scope "std/meta";
const pads := scope "engine/input/gamepad";

pub const ACTIONS_MAX: u64 = 256;
pub const BINDINGS_MAX: u64 = 5;

pub const MouseButton := enum u8 { left; middle; right; back; forward; };

/// The engine's own. A game's stand in its own enums, tagged `ActionSet`.
#ActionSet.{ name = "engine" }
pub const Action := enum u8 {
    confirm;
    cancel;
    pause;
    up;
    down;
    left;
    right;
    console;
    debug_window;
    editor;
    editor_search;
    overlay;
    overlay_page;
};

pub const Action.bindings: Slice(*Default(Self)) = .{
    .{ action = .confirm, bindings = .{ .key(.enter), .button(.south) } },
    .{ action = .cancel, bindings = .{ .key(.escape), .button(.east) } },
    .{ action = .pause, bindings = .{} },
    .{ action = .up, bindings = .{ .key(.up), .button(.pad_up), .axis(.{ axis = .left_y, threshold = -0.5 }) } },
    .{ action = .down, bindings = .{ .key(.down), .button(.pad_down), .axis(.{ axis = .left_y }) } },
    .{ action = .left, bindings = .{ .key(.left), .button(.pad_left), .axis(.{ axis = .left_x, threshold = -0.5 }) } },
    .{ action = .right, bindings = .{ .key(.right), .button(.pad_right), .axis(.{ axis = .left_x }) } },
    .{ action = .console, bindings = .{ .key(.f2) } },
    .{ action = .debug_window, bindings = .{ .key(.f3) } },
    .{ action = .editor, bindings = .{ .key(.f4) } },
    .{ action = .editor_search, bindings = .{ .chord(.{ key = .slash }) } },
    .{ action = .overlay, bindings = .{ .key(.f6) } },
    .{ action = .overlay_page, bindings = .{ .key(.f7) } },
};

/// Tags an enum whose values are actions. `name` starts their names in a settings file, `play.jump`.
pub const ActionSet := struct {
    #tag.Key
    name: String;
};

pub const ActionSet.check := fn(set: *ActionSet, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    let .enum(A) := target else {
        return app.tag_refused(target.span, "it is an enum whose values are the actions");
    };
    if not (A is Actions) {
        return app.tag_refused(
            target.span,
            f"it attaches what its actions start with, `bindings: Slice(*input.Default({A.name}))`",
        );
    }
    if set.name.count == 0 {
        return app.tag_refused(target.span, "its set needs a name, which a settings file knows it by");
    }
    for value in meta.values(A) {
        let mut times: u32 = 0;
        for start in A.bindings {
            if start.action == *value {
                times += 1;
            }
            if start.bindings.count > BINDINGS_MAX {
                return app.tag_refused(target.span, f"an action has at most {BINDINGS_MAX} bindings");
            }
        }
        if times != 1 {
            let name := meta.type_info(A).variants[meta.enum_value(*value)].name;
            return app.tag_refused(
                target.span,
                f"`bindings` says once what `{name}` starts with, and here {times} times",
            );
        }
    }
    return .{};
};

/// What such an enum attaches.
pub const Actions := struct {};
pub const Actions.bindings: Slice(*Default(Self));

pub const Default := struct(A: type) { action: A; bindings: Slice(*Binding); access: Access = .{}; };

pub const Binding := union {
    /// By what the key types, whatever modifiers are held.
    key: keys.Key;
    /// By where the key is, for movement that is a shape under the hand.
    place: keys.Key;
    /// With exactly the modifiers it names held, either side of one serving.
    chord: Chord;
    mouse: MouseButton;
    button: pads.Button;
    axis: AxisBinding;
    touch: TouchBinding;
};

pub const Chord := struct { key: keys.Key; control: b8 = false; shift: b8 = false; alt: b8 = false; super: b8 = false; };

/// Held past `threshold`, whose sign is the direction.
pub const AxisBinding := struct {
    axis: pads.Axis;
    threshold: f32 = 0.5;
} requires threshold != 0.0 and threshold >= -1.0 and threshold <= 1.0;

/// A finger that went down in `region`, x, y, width and height as shares of the window. With a `direction` it is held
/// while it has gone further than `threshold` window heights that way.
pub const TouchBinding := struct { region: f32x4; direction: f32x2 = .{ 0.0, 0.0 }; threshold: f32 = 0.05; };

/// How a press is meant, for a person who cannot hold a key.
pub const Access := struct {
    mode: AccessMode = .hold;
    /// How long it is held before it counts, up to 2.
    hold_seconds: f32 = 0.0;
};

pub const AccessMode := enum u8 { hold; toggle; };

pub const Bindings := list.Fixed(Binding, BINDINGS_MAX);

/// An action as a number, which every set's values turn into: what a settings file and a list of all actions use. It is
/// good for this run; a file keeps the name.
pub const ActionId := distinct u16;

/// An action as its enum declares it.
pub const Declared := struct { name: String; bindings: Slice(*Binding); access: Access; };

const declared_collect := fn() -> Result(Slice(*Declared), arena.OutOfMemory) {
    let memory := meta.arena();
    let mut actions := Declared[].create(memory);
    unroll for entry in meta.tagged(ActionSet) {
        const A := entry.target;
        for value in meta.values(A) {
            let name := meta.type_info(A).variants[meta.enum_value(*value)].name;
            for start in A.bindings {
                if start.action == *value {
                    _ = actions.push(
                        .{
                            name = arena.print(memory, f"{entry.tag.name}.{name}")!,
                            bindings = start.bindings,
                            access = start.access,
                        },
                    )!;
                }
            }
        }
    }
    return actions.items;
};

/// Every action of every set, by its id.
pub const DECLARED := declared_collect()!;

pub const id := fn(wanted: $A) -> ActionId
requires A: Actions
{
    const START := set_start(A);
    return ActionId.(START + u16.(meta.enum_value(wanted)));
};

const set_start := fn(A: type) -> u16 {
    let mut start: u16 = 0;
    unroll for entry in meta.tagged(ActionSet) {
        if entry.target == A {
            return start;
        }
        start += convert.exact(u16, meta.values(entry.target).count);
    }
    unreachable;
};

const AXIS_NAMES: struct { name: String; lower: String; higher: String; }[6] = .{
    .{ name = "Left stick", lower = " left", higher = " right" },
    .{ name = "Left stick", lower = " up", higher = " down" },
    .{ name = "Right stick", lower = " left", higher = " right" },
    .{ name = "Right stick", lower = " up", higher = " down" },
    .{ name = "Left trigger", lower = "", higher = "" },
    .{ name = "Right trigger", lower = "", higher = "" },
};

/// "Space", "Ctrl+S", "Cross", "Left stick up". A label that is the same text always is no copy in `memory`.
pub const Binding.label := fn(
    binding: *Binding,
    kind: pads.GamepadKind,
    memory: *mut arena.Arena,
) -> Result(String, arena.OutOfMemory) {
    return switch *binding {
        case .key(key), .place(key): { arena.print(memory, key.label()) };
        case .chord(chord): {
            let control := if chord.control { "Ctrl+" } else { "" };
            let shift := if chord.shift { "Shift+" } else { "" };
            let alt := if chord.alt { "Alt+" } else { "" };
            let super := if chord.super { "Super+" } else { "" };
            arena.print(memory, f"{control}{shift}{alt}{super}{chord.key.label()}")
        };
        case .mouse(button): {
            .value(
                switch button {
                    case .left: { "Left mouse button" };
                    case .middle: { "Middle mouse button" };
                    case .right: { "Right mouse button" };
                    case .back: { "Mouse back" };
                    case .forward: { "Mouse forward" };
                },
            )
        };
        case .button(button): { .value(pads.button_label(kind, button)) };
        case .axis(bound): {
            let names := &AXIS_NAMES[meta.enum_value(bound.axis)];
            arena.print(memory, f"{names.name}{if bound.threshold > 0.0 { names.higher } else { names.lower }}")
        };
        case .touch(_): { .value("Touch") };
    };
};

/// Whether a label of it says something to a person with `device` in hand.
pub const Binding.is_for := fn(binding: *Binding, device: pads.Device) -> b8 {
    return switch *binding {
        case .key(_), .place(_), .chord(_): { device == .keyboard or device == .mouse };
        case .mouse(_): { device == .mouse or device == .keyboard };
        case .button(_), .axis(_): { device == .gamepad };
        case .touch(_): { device == .touch };
    };
};
