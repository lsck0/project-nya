//! One picture into the next through a cover over the whole window. What a frame shows of it is `overlay()`, which
//! `engine/render2d` draws last in every window.
//!
//! ```nya
//! transition.begin(.fade_out, 0.4, .{ color });
//! // A system of the program's clock puts it into what the game's next step is given:
//! if transition.is_covered() {
//!     given.level = NEXT;
//! }
//! // And the game's step:
//! if given.level != state.level {
//!     level_swap(state, given.level);
//!     transition.swap_done();
//!     transition.begin(.fade_in, 0.4, .{ color });
//! }
//! ```
//!
//! The window stays covered until `swap_done`, so the swap happens once at any speed of the game, and a paused game swaps
//! when it goes on.
//!
//! Whether the window is covered is nothing a game may read, for a rewind does not bring it back. So the swap is an input
//! like any other, and a rewind across it, a replay and another machine swap in the same step. A repeated step,
//! `app.is_running_again`, that asks what it asked the first time changes nothing here. What it asks anew happens once
//! the repeated steps are over, unless a later step, repeated or not, asks for something else.
//!
//! `is_covered` comes after the time that was asked for, whatever a person's settings say. Under flash reduction only what
//! is drawn is slower, the cover and its colour both: it may still be on its way when the picture changes, and it uncovers
//! after the transition is over.
scope transition;

const app := scope "engine/app";
const .{ Color } := scope "std/color";
const ease := scope "engine/tween/ease";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const shown := scope "engine/shown";

pub const Kind := enum u8 {
    /// Until the colour covers all.
    fade_out;
    fade_in;
    /// A rectangle grows from the left edge.
    wipe_out;
    /// It shrinks back to the left edge.
    wipe_in;
    /// A ring closes on a point, holds and opens again.
    iris;
};

const Kind.is_in := fn(kind: Kind) -> b8 {
    return kind == .fade_in or kind == .wipe_in;
};

pub const Options := struct {
    color: Color = .{};
    ease: ease.Ease = .linear;
    /// How long it stays covered: before an `_in` moves, after an `_out` has, and in the middle of an iris.
    hold_seconds: f32 = 0.0;
    /// What an iris closes on, in pixels, `.none` for the middle of the window.
    center: ?f32x2 = .none;
    /// Of the iris's soft edge and of the hole it leaves, in window heights.
    feather: f32 = 0.05;
    porthole: f32 = 0.0;
} requires hold_seconds >= 0.0 and feather >= 0.0 and feather <= 1.0 and porthole >= 0.0;

/// `context.transition`: the one there is.
#context.Field.{ name = "transition" }
pub const State := struct {
    /// The one that runs, or that ran last.
    kind: Kind = .fade_out;
    is_running: b8 = false;
    options: Options = .{};
    seconds: f32 = 0.0;
    elapsed: f32 = 0.0;
    /// From the tick that covered the window until `swap_done`.
    is_swap_due: b8 = false;
    /// How long the swap has been waited for.
    swap_seconds: f32 = 0.0;
    /// Of the window as it is drawn, 0 to 1, which under flash reduction follows what was asked.
    covered: f32 = 0.0;
    /// As it is drawn, which follows `options.color` the same way.
    color: Color = .{};
    /// What was drawn when this one began.
    covered_from: f32 = 0.0;
    /// What the steps of the game asked for, the oldest first, and the last step of which some was forgotten.
    wishes: list.Fixed(Wish, WISHES_MAX) = .{};
    forgotten: ?u64 = .none;
    /// What repeated steps asked for anew: the last `begin` or `end`, and whether they swapped.
    asked: ?Wish = .none;
    is_swap_answered: b8 = false;
    /// Where a step of the game was refused an answer, which the log has said.
    refused: list.Fixed(meta.Location, REFUSED_MAX) = .{};
    /// The tick whose step this has taken.
    advanced: ?u64 = .none;
    object: live.Object = .{};
};

const BEGUN: u64 = 0;
const COVERED: u64 = 1;
const ELAPSED: u64 = 2;
const TRANSITION: live.Kind = .{
    name = "transition",
    numbers = .{
        .{ name = "begun" },
        .{ name = "covered in thousandths" },
        .{ name = "elapsed", unit = .nanoseconds },
    },
    // After the first two, `Kind` in its order.
    states = .{ "none", "uncovering", "fade out", "fade in", "wipe out", "wipe in", "iris" },
};
const STATE_NONE: u64 = 0;
const STATE_UNCOVERING: u64 = 1;
const STATE_KINDS: u64 = 2;

#app.System.{ phase = .device_open }
const listing_open := fn() {
    let state := &mut context.transition;
    if state.object == live.Object.{} {
        state.object = context.live.open(&TRANSITION, "transition", meta.caller());
    }
};

#app.System.{ phase = .frame_end }
const listing_show := fn() {
    let state := &context.transition;
    context.live.set(state.object, COVERED, shown.thousandths(state.covered));
    context.live.set(state.object, ELAPSED, shown.nanoseconds(state.elapsed));
    context.live.state_set(
        state.object,
        if state.is_running {
            STATE_KINDS + meta.enum_value(state.kind)
        } else if state.covered > 0.0 {
            STATE_UNCOVERING
        } else {
            STATE_NONE
        },
    );
};

#app.System.{ phase = .device_close }
const listing_close := fn() {
    context.live.close(context.transition.object);
    context.transition.object = .{};
};

/// What a frame draws.
pub const Overlay := struct {
    /// An iris or a wipe is drawn as a fade under reduced motion.
    kind: Kind;
    /// Of the window, 0 to 1.
    covered: f32;
    /// 1 at either end of an iris.
    iris_open: f32;
    color: Color;
    center: ?f32x2;
    feather: f32;
    porthole: f32;
};

/// A cover fainter than this flashes nobody.
const ALPHA_MIN: f32 = 0.004;

/// A swap that takes longer is one the program has forgotten, or a game that is paused.
const SWAP_SECONDS_MAX: f32 = 1.0;

/// A shorter one covers or uncovers at once.
const SECONDS_LEAST: f32 = 0.000001;

const Asked := union { begun: struct { kind: Kind; seconds: f32; options: Options; }; ended; swapped; };

/// What the step of that number asked for.
const Wish := struct { step: u64; asked: Asked; };
const WISHES_MAX: u64 = 64;
const REFUSED_MAX: u64 = 8;

/// Whether to do it now. A wish of a repeated step is noted for later, where the step did not have it the first time.
const State.is_granted := fn(state: *mut State, asked: Asked) -> b8 {
    let is_again := app.is_running_again();
    let step := if let .some(tick) := app.tick_now() { tick.number } else { 0 };
    if is_again and state.is_known(step, &asked) {
        // It came after what an earlier step asks for anew.
        if not (asked is .swapped) and let .some(noted) := state.asked and noted.step < step {
            state.asked = .none;
        }
        return false;
    }
    if is_again or app.clock_now() == .game {
        state.wish_add(.{ step, asked }, is_again);
    }
    if is_again {
        if asked is .swapped {
            state.is_swap_answered = true;
        } else {
            state.asked = .some(.{ step, asked });
        }
        return false;
    }
    // A live one is newer than all that was noted. The swap that was answered belongs to what ran before it.
    if state.is_swap_answered {
        state.is_swap_answered = false;
        state.is_swap_due = false;
    }
    if not (asked is .swapped) {
        state.asked = .none;
    }
    return true;
};

const State.wish_add := fn(state: *mut State, wish: Wish, is_again: b8) {
    let mut newest := state.forgotten.or(0);
    for kept in state.wishes.view() {
        newest = math.max(newest, kept.step);
    }
    if not is_again and wish.step < newest {
        // A new game counts from 0 again.
        state.wishes.clear();
        state.forgotten = .none;
    }
    if state.wishes.count == WISHES_MAX {
        state.forgotten = .some(math.max(state.forgotten.or(0), state.wishes.remove(0).step));
    }
    _ = state.wishes.push(wish);
};

/// A step so old that its wishes may be forgotten counts as one that had them.
const State.is_known := fn(state: *State, step: u64, asked: *Asked) -> b8 {
    if let .some(forgotten) := state.forgotten and step <= forgotten {
        return true;
    }
    for wish in state.wishes.view() {
        if wish.step == step and wish.asked == *asked {
            return true;
        }
    }
    return false;
};

/// Takes the place of the one that runs and goes on from the cover that stands. A swap that is still due stays due, and
/// the window covered until then. Without any time it covers or uncovers at once.
pub const begin := fn(kind: Kind, seconds: f32, options: Options = .{}) {
    let state := &mut context.transition;
    if not state.is_granted(.begun(.{ kind, seconds, options })) {
        return;
    }
    state.swap_lost_tell();
    state.kind = kind;
    state.is_running = true;
    state.options = options;
    state.covered_from = state.covered;
    context.live.add(state.object, BEGUN);
    log.debug("a transition begins", .{ kind, seconds, hold_seconds = options.hold_seconds });
    if not (seconds > SECONDS_LEAST) {
        state.seconds = SECONDS_LEAST;
        state.elapsed = SECONDS_LEAST;
        if not kind.is_in() {
            state.swap_ask();
        }
        state.cover_follow(0.0);
        return;
    }
    // Begun after this tick's step, it is owed that step, but never so much that the tick it covers in is missed.
    let mut owed: f32 = 0.0;
    if let .some(tick) := app.tick_now() and state.advanced == .some(app.frame().tick) and tick.seconds < seconds {
        owed = tick.seconds;
    }
    state.seconds = seconds;
    state.elapsed = owed;
    // What a flash limit allows in this tick the step has used.
    state.cover_follow(0.0);
};

/// Uncovers at once, or under flash reduction as fast as that allows. A swap that is still due is given up.
pub const end := fn() {
    let state := &mut context.transition;
    if not state.is_granted(.ended) {
        return;
    }
    state.swap_lost_tell();
    if state.is_swap_due {
        log.warn("a transition ends before the swap behind it was done", .{ kind = state.kind });
    }
    state.is_running = false;
    state.is_swap_due = false;
    state.cover_follow(0.0);
};

const State.swap_lost_tell := fn(state: *State) {
    if state.is_running and not state.is_swap_due and not state.kind.is_in() and state.elapsed < state.seconds {
        log.warn("a transition is cut off before it covered, so its swap never comes", .{ kind = state.kind });
    }
};

/// Whether what is behind the cover is to be swapped now: true from the tick that covered the window until `swap_done`.
/// Only for the program's clock: in a step of the game it is always false, and the log names the place that asked.
pub const is_covered := fn(site: meta.Location = meta.caller()) -> b8 {
    let state := &mut context.transition;
    if app.clock_now() == .game or app.is_running_again() {
        // Each place once.
        let mut is_told := false;
        for told in state.refused.view() {
            is_told = is_told or *told == site;
        }
        if not is_told and state.refused.push(site) is .value(_) {
            log.error("a step of the game asks whether the window is covered, which no rewind brings back", .{}, site);
        }
        return false;
    }
    return state.is_swap_due;
};

/// The picture behind the cover is the new one, so the transition may go on. A system of either clock may say so.
pub const swap_done := fn() {
    let state := &mut context.transition;
    if state.is_granted(.swapped) {
        state.is_swap_due = false;
    }
};

const State.swap_ask := fn(state: *mut State) {
    if not state.is_swap_due {
        state.is_swap_due = true;
        state.swap_seconds = 0.0;
    }
};

/// Does what repeated steps asked for anew.
const State.asked_take := fn(state: *mut State) {
    let is_swap_answered := state.is_swap_answered;
    let noted := state.asked;
    if is_swap_answered {
        swap_done();
    }
    let .some(wish) := noted else {
        return;
    };
    switch wish.asked {
        case .begun(wanted): { begin(wanted.kind, wanted.seconds, wanted.options); };
        case .ended: { end(); };
        // `is_swap_answered` holds these.
        case .swapped: {};
    }
};

pub const is_running := fn() -> b8 {
    return context.transition.is_running;
};

/// `.none` when nothing covers anything.
pub const overlay := fn() -> ?Overlay {
    let state := &context.transition;
    if not state.is_running and state.covered <= 0.0 {
        return .none;
    }
    let options := &state.options;
    let is_still := context.tweens.motion.scale <= 0.0;
    return .some(
        .{
            kind = if not is_still {
                state.kind
            } else if state.kind.is_in() {
                .fade_in
            } else {
                .fade_out
            },
            covered = state.covered,
            iris_open = if state.kind == .iris { 1.0 - state.covered } else { 0.0 },
            color = state.color,
            center = options.center,
            feather = options.feather,
            porthole = options.porthole,
        },
    );
};

/// The cover that was asked for at this moment. `back` and `elastic` pass their ends, a cover does not.
const State.cover_asked := fn(state: *State) -> f32 {
    if state.is_swap_due {
        return 1.0;
    }
    if not state.is_running {
        return 0.0;
    }
    let options := &state.options;
    let covered := if state.kind == .iris {
        let away := if state.elapsed < state.seconds {
            state.seconds - state.elapsed
        } else {
            state.elapsed - state.seconds - options.hold_seconds
        };
        1.0 - options.ease.at(away / state.seconds)
    } else if state.kind.is_in() {
        // It holds first. Over an open window it begins covered, and after a cover that is not whole from that one.
        let whole := if state.covered_from > 0.0 { state.covered_from } else { 1.0 };
        whole * (1.0 - options.ease.at((state.elapsed - options.hold_seconds) / state.seconds))
    } else {
        options.ease.at(state.elapsed / state.seconds)
    };
    let is_closing := not state.kind.is_in() and state.elapsed < state.seconds;
    let least := if is_closing { state.covered_from } else { 0.0 };
    return math.clamp(covered, least ..= 1.0);
};

/// Draws what was asked for, or as near to it as the flash limit lets it come in `seconds`: first the colour, and with
/// what is left of the change allowed the cover.
const State.cover_follow := fn(state: *mut State, seconds: f32) {
    let asked := state.cover_asked();
    let wanted := state.options.color;
    let .some(rate) := context.tweens.motion.flash_rate_max else {
        state.covered = asked;
        state.color = wanted;
        return;
    };
    let mut allowed := rate * seconds;
    let recolored := state.covered * difference(state.color, wanted);
    if recolored <= allowed {
        state.color = wanted;
        allowed -= recolored;
    } else {
        state.color = state.color.mixed(wanted, allowed / recolored);
        allowed = 0.0;
    }
    let step := allowed / math.max(state.color.alpha, ALPHA_MIN);
    state.covered = math.clamp(asked, state.covered - step ..= state.covered + step);
};

/// The most by which one colour in the place of the other changes a pixel under it.
const difference := fn(before: Color, after: Color) -> f32 {
    let red := math.abs(after.red - before.red);
    let green := math.abs(after.green - before.green);
    let blue := math.abs(after.blue - before.blue);
    return math.max(red, math.max(green, blue)) + math.abs(after.alpha - before.alpha);
};

/// By the program's clock, for a pause menu fades too.
#app.System.{ phase = .tick, clock = .program }
const advance := fn(tick: app.Tick) {
    let state := &mut context.transition;
    state.asked_take();
    state.advanced = .some(tick.number);
    if not state.is_running {
        state.cover_follow(tick.seconds);
        return;
    }
    let before := state.elapsed;
    state.elapsed += tick.seconds;
    let has_covered := not state.kind.is_in() and before < state.seconds and state.elapsed >= state.seconds;
    if has_covered {
        state.swap_ask();
    }
    if state.is_swap_due {
        state.swap_wait(tick.seconds);
    }
    state.cover_follow(tick.seconds);
    if has_covered and state.covered < 1.0 {
        log.debug("a cover is drawn slower than asked, so that it does not flash", .{ covered = state.covered });
    }
    let moves: f32 = if state.kind == .iris { 2.0 } else { 1.0 };
    if not state.is_swap_due and state.elapsed >= moves * state.seconds + state.options.hold_seconds {
        state.is_running = false;
    }
};

/// The wait counts as a part of the hold, and nothing uncovers before it is over.
const State.swap_wait := fn(state: *mut State, seconds: f32) {
    let closing: f32 = if state.kind.is_in() { 0.0 } else { state.seconds };
    state.elapsed = math.min(state.elapsed, closing + state.options.hold_seconds);
    let before := state.swap_seconds;
    state.swap_seconds += seconds;
    if before < SWAP_SECONDS_MAX and state.swap_seconds >= SWAP_SECONDS_MAX {
        log.warn(
            "the window stays covered, for nobody has called `transition.swap_done`",
            .{ kind = state.kind, seconds = state.swap_seconds },
        );
    }
};
