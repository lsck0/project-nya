//! 2D sprite animation without a picture: which frame of a sheet shows, when it changes, and what happens on it. Nothing
//! here knows a texture, so a tick plays the same in a program without a window.
//!
//! ```nya
//! const HERO := asset.image("hero.png", asset.PIXEL_ART);
//! const SHEET: clip.Sheet = .{ frame = .{ 32, 32 }, columns = 8, rows = 4 };
//! const STRIKE: clip.Clip = .{ first = 12, count = 7, rate = 14.0, marks = clip.marks(.{ .{ frame = 4, id = HITS } }) };
//!
//! hero.animator.play(STRIKE);
//! // once per tick
//! for signal in hero.animator.advance(tick.seconds).view() {
//!     if *signal is .mark(.{ id = HITS, _ }) { strike(); }
//! }
//! // once per frame
//! if let .some(frame) := hero.animator.frame() {
//!     let part := SHEET.part(frame);
//! }
//! ```
//!
//! A mark names the frame where something happens, so a blow stays with its picture when the clip is timed anew.
scope clip;

const color := scope "std/color";
const convert := scope "std/convert";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";

/// Frames per second of drawing by hand.
pub const RATE: f32 = 12.0;

/// How many frames one `advance` walks. What a longer step has left is dropped, as after a stop in a debugger.
pub const FRAMES_MAX: u64 = 16;

/// What one `advance` can report. More are dropped, and logged.
pub const SIGNALS_MAX: u32 = 32;

/// How many marks a clip has.
pub const MARKS_MAX: u32 = 8;

/// An image cut into frames of one size, counted along the rows from the top.
pub const Sheet := struct {
    /// In pixels, as all here.
    frame: u32x2;
    columns: u32;
    rows: u32;
    /// Between two frames.
    spacing: u32 = 0;
    /// Around all of them.
    margin: u32 = 0;
} requires frame.x > 0 and frame.y > 0 and columns > 0 and rows > 0;

/// A rectangle of an image, in its pixels.
pub const Part := struct {
    x: f32;
    y: f32;
    width: f32;
    height: f32;
};

pub const Sheet.count := fn(sheet: *Sheet) -> u32 {
    return sheet.columns * sheet.rows;
};

/// A frame past the last is the last.
pub const Sheet.part := fn(sheet: *Sheet, frame: u32) -> Part {
    let index := math.min(frame, sheet.count() - 1);
    let column := index % sheet.columns;
    let row := index / sheet.columns;
    return .{
        x = convert.exact(f32, sheet.margin + column * (sheet.frame.x + sheet.spacing)),
        y = convert.exact(f32, sheet.margin + row * (sheet.frame.y + sheet.spacing)),
        width = convert.exact(f32, sheet.frame.x),
        height = convert.exact(f32, sheet.frame.y),
    };
};

/// Whether the frames lie within an image of this size, so a sheet and its image can be compared while compiling.
pub const Sheet.fits := fn(sheet: *Sheet, size: u32x2) -> b8 {
    let width := 2 * sheet.margin + sheet.columns * sheet.frame.x + (sheet.columns - 1) * sheet.spacing;
    let height := 2 * sheet.margin + sheet.rows * sheet.frame.y + (sheet.rows - 1) * sheet.spacing;
    return width <= size.x and height <= size.y;
};

/// Something that happens on a frame.
pub const Mark := struct {
    /// Counted from the clip's first.
    frame: u32;
    /// The game's own.
    id: u32;
};

pub const Marks := list.Fixed(Mark, MARKS_MAX);

/// The marks of a clip, which keeps them itself: an animator holds its clip, and is saved and wound back with it.
pub const marks := fn($all: Slice(*Mark)) -> Marks
requires all.count <= MARKS_MAX
{
    let mut held: Marks = .{};
    for mark in all {
        _ = held.push(*mark);
    }
    return held;
};

pub const Ending := enum u8 {
    /// Stays on the last frame.
    stops;
    /// Starts over.
    loops;
    /// Back to the first frame the way it came, and stays there. Neither end shows twice.
    returns;
    swings;
};

pub const Ending.goes_back := fn(ending: Ending) -> b8 {
    return ending == .returns or ending == .swings;
};

pub const Ending.goes_on := fn(ending: Ending) -> b8 {
    return ending == .loops or ending == .swings;
};

/// A run of frames and how fast they follow each other.
pub const Clip := struct {
    /// In the sheet.
    first: u32 = 0;
    count: u32;
    /// Frames per second.
    rate: f32 = RATE;
    ending: Ending = .stops;
    marks: Marks = .{};
} requires count > 0 and rate > 0.0 and math.is_finite(rate);

/// Steps until the clip is where it began.
const Clip.period := fn(clip: *Clip) -> u64 {
    return if clip.ending.goes_back() { math.max(2 * (u64.(clip.count) - 1), 1) } else { u64.(clip.count) };
};

/// The clip's frame after `step` changes of it.
const Clip.frame_of := fn(clip: *Clip, step: u64) -> u32 {
    let period := clip.period();
    let within := if clip.ending.goes_on() {
        step % period
    } else if step < period {
        step
    } else if clip.ending == .returns {
        0
    } else {
        period - 1
    };
    return convert.exact(u32, if within >= clip.count { period - within } else { within });
};

/// The step a clip that does not go on ends with.
const Clip.last_step := fn(clip: *Clip) -> u64 {
    return if clip.ending.goes_back() { 2 * (u64.(clip.count) - 1) } else { u64.(clip.count) - 1 };
};

/// The sheet's frame `seconds` after the clip began, for many things on one clock, as the water of a map, which need no
/// animator.
pub const Clip.frame_at := fn(clip: *Clip, seconds: f32) -> u32 {
    if not (seconds > 0.0) {
        return clip.first;
    }
    // Past any step that counts, the clock reads as the latest that does.
    let steps := convert.truncate(u64, math.min(f64.(seconds) * clip.rate, 9.0e18));
    return clip.first + clip.frame_of(steps);
};

pub const Signal := union {
    /// The first `advance` after `play`, before all others.
    started;
    /// A marked frame shows.
    mark: Mark;
    /// Back at the first frame, and on.
    looped;
    /// It rests now, once.
    finished;
};

pub const Signals := list.Fixed(Signal, SIGNALS_MAX);

/// One thing's place in a clip: plain data, for an entity's own struct.
pub const Animator := struct {
    /// `.none` shows nothing.
    clip: ?Clip = .none;
    /// Changes of the frame since `play`, for a clip that goes on counted within one round.
    step: u64 = 0;
    /// Into the frame that shows.
    seconds: f32 = 0.0;
    /// 0 pauses.
    speed: f32 = 1.0;
    is_finished: b8 = false;
    is_fresh: b8 = false;
    /// Rounds since `play`.
    loops: u32 = 0;
} requires seconds >= 0.0 and speed >= 0.0 and math.is_finite(seconds) and math.is_finite(speed);

/// `clip` from its first frame, also when it plays already.
pub const Animator.play := fn(animator: *mut Animator, clip: Clip) {
    *animator = .{ clip = .some(clip), is_fresh = true };
};

pub const Animator.stop := fn(animator: *mut Animator) {
    *animator = .{};
};

/// The sheet's frame that shows, `.none` when nothing was played.
pub const Animator.frame := fn(animator: *Animator) -> ?u32 {
    let .some(clip) := &animator.clip else {
        return .none;
    };
    return .some(clip.first + clip.frame_of(animator.step));
};

const signal_push := fn(signals: *mut Signals, signal: Signal) {
    if signals.push(signal) is .error {
        log.warn("an animation reports more than an advance holds", .{ held = SIGNALS_MAX, signal });
    }
};

const marks_push := fn(signals: *mut Signals, clip: *Clip, frame: u32) {
    for mark in clip.marks.view() {
        if mark.frame == frame {
            signal_push(signals, .mark(*mark));
        }
    }
};

/// Moves on by `seconds` and tells what happened on the way, in its order. A step that is negative or no number, as a
/// script may give, moves nothing.
pub const Animator.advance := fn(animator: *mut Animator, seconds: f32) -> Signals {
    let mut signals: Signals = .{};
    animator.advance_into(seconds, &mut signals);
    return signals;
};

/// `advance` into `signals`, which it empties first: one that is kept from tick to tick is not made anew for each
/// animator.
pub const Animator.advance_into := fn(animator: *mut Animator, seconds: f32, signals: *mut Signals) {
    signals.clear();
    let .some(clip) := &animator.clip else {
        return;
    };
    if animator.is_fresh {
        animator.is_fresh = false;
        signal_push(signals, .started);
        marks_push(signals, clip, 0);
    }
    if animator.is_finished {
        return;
    }
    if math.is_finite(seconds) and seconds > 0.0 {
        animator.seconds += seconds * animator.speed;
    }
    let frame_seconds := 1.0 / clip.rate;
    let covered := animator.seconds / frame_seconds;
    // Walked as far as `FRAMES_MAX`; the rest is dropped with the time it took, however long that was.
    let is_countable := covered < 4.0e9;
    let whole: u64 = if is_countable { convert.truncate(u64, covered) } else { FRAMES_MAX };
    animator.seconds = if is_countable {
        math.max(animator.seconds - convert.exact(f32, whole) * frame_seconds, 0.0)
    } else {
        0.0
    };
    for _ in 0 .. math.min(whole, FRAMES_MAX) {
        if not clip.ending.goes_on() and animator.step >= clip.last_step() {
            animator.is_finished = true;
            animator.loops = if clip.ending == .returns { 1 } else { 0 };
            signal_push(signals, .finished);
            break;
        }
        animator.step += 1;
        if clip.ending.goes_on() and animator.step == clip.period() {
            animator.step = 0;
            animator.loops = math.add_saturate(animator.loops, 1);
            signal_push(signals, .looped);
        }
        marks_push(signals, clip, clip.frame_of(animator.step));
    }
};

const ANIMATOR_EMPTY: u64 = 0;
const ANIMATOR_PLAYING: u64 = 1;
const ANIMATOR_PAUSED: u64 = 2;
const ANIMATOR_FINISHED: u64 = 3;

/// What `Animator.show` writes to.
pub const Animator.KIND: live.Kind = .{
    name = "sprite animator",
    numbers = .{
        // In the sheet.
        .{ name = "frame", has_peak = false },
        .{ name = "step", has_peak = false },
        .{ name = "rounds" },
        .{ name = "speed in thousandths", has_peak = false },
    },
    states = .{ "empty", "playing", "paused", "finished" },
};

/// Writes the animator into `context.live`, for a sprite somebody watches and not for each of thousands. Whoever holds
/// the animator opens `object` with `Animator.KIND` and keeps it beside the value, calls this on its own thread after the
/// frame's last change, and closes the object there where the animator ends. A save loaded over the animator keeps it.
pub const Animator.show := fn(animator: *Animator, object: live.Object) {
    let state := if animator.clip is .none {
        ANIMATOR_EMPTY
    } else if animator.is_finished {
        ANIMATOR_FINISHED
    } else if animator.speed == 0.0 {
        ANIMATOR_PAUSED
    } else {
        ANIMATOR_PLAYING
    };
    context.live.state_set(object, state);
    let numbers: u64[4] = .{
        u64.(animator.frame().or(0)),
        animator.step,
        u64.(animator.loops),
        convert.saturate(u64, animator.speed * 1000.0),
    };
    context.live.set_all(object, numbers[..]);
};

/// How a part of an image stands on the screen. Where it stands is the draw's.
pub const Sprite := struct {
    /// `.none` is the whole image.
    part: ?Part = .none;
    /// The point it is placed and turned by, as a share of its size.
    origin: f32x2 = .{ 0.0, 0.0 };
    scale: f32x2 = .{ 1.0, 1.0 };
    /// Clockwise, in radians.
    rotation: f32 = 0.0;
    is_flipped_x: b8 = false;
    is_flipped_y: b8 = false;
    /// Times the image.
    tint: color.Color = color.WHITE;
};
