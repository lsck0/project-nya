//! The box a conversation is held in: who speaks, their portrait, the line and the key that goes on, in a panel at the
//! bottom. The game owns the conversation and how much of a line is shown; the box says what the player asked for. A
//! line may offer replies, which appear once it is whole, and may give them only so much time.
//!
//! ```nya
//! let line: dialogue.Line = .{ speaker = "Mara", content = LINES[index], letters_shown, prompt = "next" };
//! if let .some(answer) := interface.dialogue("talk", &line) {
//!     switch answer {
//!         case .finish: { letters_shown = dialogue.LETTERS_ALL; };
//!         case .advance: { index += 1; letters_shown = 0; };
//!         case .pick(reply): { conversation_follow(reply); };
//!     }
//! }
//! ```
scope dialogue;

const input := scope "engine/input";
const meta := scope "std/meta";
const text := scope "std/text";
const ui := scope "engine/ui";

const Interface := ui.Interface;

/// As `Line.letters_shown`, the whole line however long.
pub const LETTERS_ALL: u64 = u64.maximum;

/// Past a handful a choice reads as a menu and not as a reply.
pub const REPLIES_MAX: u64 = 8;

/// At scale 1, as the two below. Cut to the room that docked panels leave.
const WIDTH: f32 = 640.0;
/// A portrait and three lines, so the top edge stands still while a line grows.
const HEIGHT_MIN: f32 = 120.0;
const PORTRAIT: f32 = 64.0;

/// The id of the widget that covers the whole box.
const LINE_ID := "line";

pub const Line := struct {
    /// Empty for a narrator.
    speaker: String = "";
    content: String;
    portrait: ?*ui.Icon = .none;
    letters_shown: u64 = LETTERS_ALL;
    /// Beside the key that goes on, once the line is whole.
    prompt: String = "";
    replies: Slice(*String) = .{};
    /// The reply that is lit first, and the one taken when the time is up.
    reply_first: u64 = 0;
    /// How long the choice waits, `.none` for ever.
    timeout_seconds: ?f32 = .none;
    /// Since the replies appeared, on the game's clock.
    elapsed_seconds: f32 = 0.0;
};

pub const Answer := union {
    /// Show the rest of the line at once.
    finish;
    /// The line was whole: go on to the next. A line with replies never gives it.
    advance;
    /// The index of the reply, chosen or taken by the clock.
    pick: u64;
};

/// The box, a panel outside every other, which takes focus as it appears, unless something is typed into. Confirm, a click
/// or a tap on it answers, and where there are replies, those are rows the focus keys walk round.
pub const Interface.dialogue := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    line: *Line,
    site: meta.Location = meta.caller(),
) -> ?Answer
requires line.replies.count <= REPLIES_MAX and line.elapsed_seconds >= 0.0
    and (line.replies.count == 0 or line.reply_first < line.replies.count)
{
    // The focus is not taken from somebody who types, as into a chat.
    let has_appeared := interface.panel_last(id, site) is .none and not interface.is_typing();
    let shown := letters_of(line.content, line.letters_shown);
    let is_whole := shown.count == line.content.count;
    let is_choosing := is_whole and line.replies.count > 0;
    let panel: ui.Panel = .{
        anchor = .bottom,
        width = ui.fixed(WIDTH),
        height = .{ kind = .auto, minimum = HEIGHT_MIN },
        direction = .row,
        overflow = .wrap,
    };
    if not interface.panel_begin(id, panel, site) {
        return .none;
    }

    // Whoever had the line in focus gets the replies in focus.
    let is_handed := has_appeared or interface.focus() == interface.id(LINE_ID, site);

    // It covers the box, so beside the replies it would take their clicks.
    let mut is_activated := false;
    if not is_choosing {
        let state := interface.widget(LINE_ID, interface.panel_bounds(), false, site);
        is_activated = state.is_activated;

        // Only now that the widget has read this pass's confirm, or the key that opened the box would answer it too.
        if has_appeared and not state.is_disabled {
            interface.focus_set(state.id);
        }
    }
    if let .some(portrait) := line.portrait {
        interface.icon(*portrait, PORTRAIT);
    }
    let mut picked: ?u64 = .none;
    interface.size_next(ui.grow(1.0));
    if interface.panel_begin("", .{ is_frameless = true }) {
        heading_show(interface, line, is_whole);
        interface.label(shown);
        if is_choosing {
            picked = replies_show(interface, line, is_handed, site);
            if let .some(seconds) := line.timeout_seconds {
                interface.progress(if seconds > 0.0 { 1.0 - line.elapsed_seconds / seconds } else { 0.0 });
            }
        }
        interface.panel_end();
    }
    interface.panel_end();

    if is_choosing {
        // A reply chosen in the very pass in which the time ran out counts.
        let is_late := if let .some(seconds) := line.timeout_seconds { line.elapsed_seconds >= seconds } else { false };
        if picked is .none and is_late and interface.is_input() {
            picked = .some(line.reply_first);
        }
        return if let .some(reply) := picked { .some(.pick(reply)) } else { .none };
    }
    if not is_activated {
        return .none;
    }
    return .some(if is_whole { .advance } else { .finish });
};

/// The first `count` letters of `content`.
const letters_of := fn(content: String, count: u64) -> String {
    // A letter has a byte at least, so there are not more letters than bytes.
    if count >= content.count {
        return content;
    }
    let mut bytes: u64 = 0;
    let mut letters: u64 = 0;
    for letter in content {
        if letters == count {
            break;
        }
        bytes += text.encode(letter).count;
        letters += 1;
    }
    return content[..bytes];
};

/// The speaker, and on the same row the key that goes on, so that its appearing adds no line under the text.
const heading_show := fn(interface: *mut Interface($State, $presenter), line: *Line, is_whole: b8) {
    if not interface.panel_begin("", .{ direction = .row, align = .center, role = .title, is_frameless = true }) {
        return;
    }

    // In the colour of text: the accent on a panel is under 4.5:1 in the default style.
    interface.size_next(ui.grow(1.0));
    interface.label(line.speaker);
    if is_whole {
        interface.size_next(ui.fit());
        interface.key_hints("prompt", &.{ .{ action = input.action_id(input.Action.confirm), label = line.prompt } });
    }
    interface.panel_end();
};

/// The replies as rows, the one in focus shown as chosen. The index of the one that was activated.
const replies_show := fn(
    interface: *mut Interface($State, $presenter),
    line: *Line,
    is_handed: b8,
    site: meta.Location,
) -> ?u64 {
    let mut picked: ?u64 = .none;

    // There is nothing to do but to reply, so the keys walk round in the list.
    interface.focus_trap_begin();
    for index in 0 .. line.replies.count {
        // Its place is part of its id, so two replies of the same words are two widgets.
        let around := interface.identity();
        interface.identity_set(ui.id_ordinal(around, index));
        let id := interface.id(line.replies[index], site);
        let is_picked := interface.selectable(line.replies[index], interface.focus() == id, false, site);
        interface.identity_set(around);
        if is_picked and picked is .none {
            picked = .some(index);
        }

        // After the row has read this pass's confirm, or the key that finished the line would choose as well.
        if is_handed and index == line.reply_first {
            interface.focus_set(id);
        }
    }
    interface.focus_trap_end();
    return picked;
};
