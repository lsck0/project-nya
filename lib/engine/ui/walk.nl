//! A program clicked through the way a person checks it: a script of clicks on the words they read, of keys, typing,
//! drags and shots, played by sending the events a hand would. Every shot audits the frame, `engine/ui/audit`, compares
//! the frames before it for what blinks and, on a GPU, writes the window as a PNG to look at. It works on any presenter,
//! so one script walks a window, a terminal and a headless test.
//!
//! ```nya
//! const SCRIPT: walk.Step[_] = .{
//!     .shot("title"),
//!     .click(.{ kind = .button, label = "Settings" }),
//!     .shot("settings"),
//!     .key(.escape),
//!     .expect(.{ holds = settings_are_closed, what = "escape closes the settings" }),
//! };
//!
//! let mut walked := walk.Walk.create(SCRIPT[..], .{ surfaces = .{ .{ view = view.handle, audit = &mut kept } } })!;
//! defer walked.destroy();
//! while not walked.is_done() limit none {
//!     frame_run();
//!     walked.step();
//! }
//! assert walked.report().failures() == 0;
//! ```
//!
//! The script is a value, so it is one constant, a table a program builds or a file. The transcript is one too, and the
//! same script over the same seed writes the same one.
scope walk;

const arena := scope "std/arena";
const audit := scope "engine/ui/audit";
const convert := scope "std/convert";
const event := scope "engine/event";
const gpu := scope "engine/gpu";
const input := scope "engine/input";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const present := scope "engine/ui/present";
const text := scope "std/text";
const time := scope "std/time";
const window := scope "engine/window";
const .{ Rect } := scope "std/rect";

/// Frames after a press before the next step. A screen fades in 0.2 s and a panel slides in 0.15 s.
pub const SETTLE_FRAMES: u32 = 40;

/// Frames the wheel is turned up over a list to find a row, and then twice as many down, past where it stood.
const SCROLL_FRAMES: u32 = 30;

/// Frames a click waits for its widget: enough to search four lists.
const FIND_FRAMES: u32 = 4 * 3 * SCROLL_FRAMES;

/// Frames a shot waits for its picture. A window that is hidden draws none, and the walk has to end all the same.
const CAPTURE_FRAMES: u32 = 600;

/// The most bytes the transcript holds. The one past it is not written, and the counts go on.
const TRANSCRIPT_BYTES_MAX: u64 = 1 << 22;

const NUMBER_STEPS: u64 = 0;
const NUMBER_SHOTS: u64 = 1;
const NUMBER_FAILURES: u64 = 2;

const WALK: live.Kind = .{
    name = "ui walk",
    numbers = .{ .{ name = "steps" }, .{ name = "shots" }, .{ name = "failures" } },
};

pub const Target := struct {
    kind: present.Kind;
    label: String;
};

/// Where to point, in the window's pixels, from `share` of whatever it measures; `.none` when that is not on screen,
/// which fails the step. It is asked again each frame, since what is pointed at may still roll.
pub const At := fn(walk: *Walk, share: f32x2) -> ?f32x2;

/// The share of the window itself.
pub const at_window := fn(walk: *Walk, share: f32x2) -> ?f32x2 {
    let bounds := walk.surface_bounds();
    return .some(.{ bounds.width * share.x, bounds.height * share.y });
};

pub const Pointing := struct {
    at: At = at_window;
    /// 0 to 1 across and down.
    share: f32x2 = .{ 0.5, 0.5 };
    /// Put down or let up once the pointer is there; `.none` only rests there.
    button: ?input.MouseButton = .none;
    is_down: b8 = false;
    /// Notches, up positive.
    wheel: f32 = 0.0;
};

pub const Pressing := struct {
    at: At = at_window;
    share: f32x2 = .{ 0.5, 0.5 };
    button: input.MouseButton = .left;
    settle_frames: u32 = SETTLE_FRAMES;
};

pub const Expectation := struct {
    holds: fn() -> b8;
    what: String;
};

pub const Step := union {
    /// The steps after it act on the surface of this name, a tool's second window.
    surface: String;
    /// Clicks the visible widget of these words. One out of a list's view is reached by the wheel, as a person does.
    click: Target;
    key: input.Key;
    key_down: input.Key;
    key_up: input.Key;
    /// Typed as one commit of the keyboard. The transcript has the words only where a field shows them.
    text: String;
    /// Frames.
    wait: u32;
    /// Audits every surface as it stands and writes its picture under this name.
    shot: String;
    /// What contrast the shots after it are held to.
    level: audit.Level;
    expect: Expectation;
    point: Pointing;
    press: Pressing;
    /// Anything a person cannot do with a hand: opening a tool, seeding a level.
    run: fn();
};

/// A window the walk sees.
pub const Surface := struct {
    name: String = "main";
    view: window.Handle;
    audit: *mut audit.Audit;
    /// Where its picture comes from; `.none` in a terminal and in a headless run.
    screen: ?*mut gpu.Screen = .none;
};

pub const Options := struct {
    /// The first is the one the walk starts on.
    surfaces: Slice(*Surface);
    /// Where a shot is written, as `03-settings.png`. Empty writes none.
    capture_directory: String = "";
    /// Adds every step and every widget of each shot to the transcript.
    is_verbose: b8 = false;
    memory: *mut arena.Arena = context.allocator;
};

pub const Report := struct {
    shots: u64 = 0;
    findings: u64 = 0;
    findings_by_fault: u64[meta.values(audit.Fault).count] = .{};
    /// Logged by the program since the walk began.
    errors: u64 = 0;
    warnings: u64 = 0;
    /// Widgets and places not found, and expectations that failed.
    missing: u64 = 0;
    /// Draws the renderer refused in a settled frame, which a person sees flicker.
    dropped_draws: u64 = 0;
    steps_left: u64 = 0;
    elapsed: time.Duration = .{};
};

pub const Report.failures := fn(report: *Report) -> u64 {
    let unfinished: u64 = if report.steps_left > 0 { 1 } else { 0 };
    return report.findings + report.missing + report.dropped_draws + report.errors + unfinished;
};

pub const Walk := struct {
    options: Options;
    steps: Slice(*Step);
    /// The step being played, and how far through it.
    position: u64 = 0;
    phase: u32 = 0;
    /// Frames left before the next one.
    waiting: u32 = 0;
    searched: u32 = 0;
    /// Where the widget searched for stood last frame. It is pressed once its list has stopped rolling.
    found: ?Rect = .none;
    surface: u64 = 0;
    /// Where each surface's pointer was put last.
    cursors: Slice(*mut f32x2);
    /// The last shot's name, which a finding and a log line are reported under.
    screen: String = "start";
    records_seen: u64;
    began: time.Duration;
    transcript: text.Buffer;
    result: Report = .{};
    object: live.Object;
};

/// Logged warnings and errors count where the context's logger is captured, `log.captured()`.
pub const Walk.create := fn(
    steps: Slice(*Step),
    options: Options,
    site: meta.Location = meta.caller(),
) -> Result(Walk, arena.OutOfMemory)
requires options.surfaces.count > 0
{
    let cursors := options.memory.push_slice(f32x2, options.surfaces.count, site)!;
    let object := context.live.open(&WALK, "ui walk", site);
    context.live.capacity_set(object, NUMBER_STEPS, steps.count);
    return .{
        options,
        steps,
        cursors,
        records_seen = log.captured().count,
        began = context.clock.elapsed(),
        transcript = text.Buffer.create_capped(options.memory, TRANSCRIPT_BYTES_MAX, site),
        object,
    };
};

#resource.Release
pub const Walk.destroy := fn(walk: *mut Walk) {
    context.live.close(walk.object);
};

/// Every step was played and the last one has settled.
pub const Walk.is_done := fn(walk: *Walk) -> b8 {
    return walk.position >= walk.steps.count and walk.waiting == 0;
};

pub const Walk.report := fn(walk: *Walk) -> Report {
    let mut report := walk.result;
    report.steps_left = walk.steps.count - walk.position;
    report.elapsed = context.clock.elapsed() - walk.began;
    return report;
};

/// What the walk did and found, a line each.
pub const Walk.lines := fn(walk: *Walk) -> String {
    return walk.transcript.view();
};

/// The surface the steps act on.
pub const Walk.current := fn(walk: *Walk) -> *Surface {
    return &walk.options.surfaces[walk.surface];
};

/// Plays what one frame allows. Call it once after each frame drawn, with that frame's widgets still in the audits; it
/// resets them for the next.
@trace("ui.walk.step")
pub const Walk.step := fn(walk: *mut Walk) {
    defer {
        for surface in walk.options.surfaces {
            surface.audit.reset();
        }
    }
    for surface in walk.options.surfaces {
        surface.audit.steady_keep();
    }
    walk.records_read();
    if walk.waiting > 0 {
        walk.waiting -= 1;
        return;
    }
    if walk.position < walk.steps.count {
        walk.play(&walk.steps[walk.position]);
    }
    context.live.set(walk.object, NUMBER_STEPS, walk.position);
    context.live.set(walk.object, NUMBER_SHOTS, walk.result.shots);
    context.live.set(walk.object, NUMBER_FAILURES, walk.result.findings + walk.result.missing);
};

const Walk.play := fn(walk: *mut Walk, step: *Step) {
    if walk.options.is_verbose and walk.phase == 0 and walk.searched == 0 {
        walk.note(f"  walk: {walk.step_line(step)}");
    }
    switch step {
        case .surface(name): {
            walk.surface_choose(*name);
        };
        case .click(target): {
            walk.click_play(target);
        };
        case .key(key): {
            walk.send(.key_down(.{ key = *key, place = *key }));
            walk.send(.key_up(.{ key = *key, place = *key }));
            walk.advance(SETTLE_FRAMES);
        };
        case .key_down(key): {
            walk.send(.key_down(.{ key = *key, place = *key }));
            walk.advance(0);
        };
        case .key_up(key): {
            walk.send(.key_up(.{ key = *key, place = *key }));
            walk.advance(0);
        };
        case .text(typed): {
            walk.send(.text_typed(*typed));
            walk.advance(SETTLE_FRAMES);
        };
        case .wait(frames): {
            walk.advance(*frames);
        };
        case .shot(name): {
            walk.shot_play(*name);
        };
        case .level(level): {
            for surface in walk.options.surfaces {
                surface.audit.level = *level;
            }
            walk.advance(0);
        };
        case .expect(expected): {
            if not expected.holds() {
                walk.miss(f"  WALK {walk.screen} : expected that {expected.what}");
            }
            walk.advance(0);
        };
        case .point(pointing): {
            walk.point_play(pointing);
        };
        case .press(pressing): {
            walk.press_play(pressing);
        };
        case .run(function): {
            function();
            walk.advance(SETTLE_FRAMES);
        };
    }
};

const Walk.step_line := fn(walk: *Walk, step: *Step) -> String {
    return switch step {
        case .click(target): { f"click {target.kind} '{target.label}'" };
        case .key(key): { f"key {*key}" };
        case .key_down(key): { f"key {*key} down" };
        case .key_up(key): { f"key {*key} up" };
        case .text(typed): {
            if walk.is_typing_shown() { f"text '{*typed}'" } else { "text, into no field that shows it" }
        };
        case .surface(name), .shot(name): { f"{meta.variant(*step)} '{*name}'" };
        case .wait(frames): { f"wait {*frames}" };
        case .level(level): { f"audit at level {*level}" };
        case .expect(expected): { f"expect that {expected.what}" };
        case .point(pointing): { f"point at {pointing.share.x}, {pointing.share.y} of the target" };
        case .press(pressing): { f"press {pressing.button} at {pressing.share.x}, {pressing.share.y} of the target" };
        case .run: { "run" };
    };
};

/// Whether a field that shows its letters is being typed into. Text for a password, or for what the walk cannot see, is
/// not written into the transcript.
const Walk.is_typing_shown := fn(walk: *Walk) -> b8 {
    let mut is_shown := false;
    for widget in walk.current().audit.widgets() {
        let field := if let .field(field) := &widget.content {
            field
        } else if let .color_picker(picker) := &widget.content {
            &picker.field
        } else {
            continue;
        };
        if field.is_editing and field.is_masked {
            return false;
        }
        is_shown = is_shown or field.is_editing;
    }
    return is_shown;
};

/// The step is done. What the next one changes does not blink, so the frames compared start after it.
const Walk.advance := fn(walk: *mut Walk, settle_frames: u32) {
    for surface in walk.options.surfaces {
        surface.audit.steady_clear();
    }
    walk.position += 1;
    walk.phase = 0;
    walk.searched = 0;
    walk.found = .none;
    walk.waiting = settle_frames;
};

const Walk.surface_choose := fn(walk: *mut Walk, name: String) {
    let mut is_found := false;
    for index in 0 .. walk.options.surfaces.count {
        if walk.options.surfaces[index].name == name {
            walk.surface = index;
            is_found = true;
        }
    }
    if not is_found {
        walk.miss(f"  WALK {walk.screen} : no surface {name}");
    }
    walk.advance(0);
};

// The hand.

const Walk.send := fn(walk: *mut Walk, kind: event.Kind) {
    if event.send(kind, .some(walk.current().view)) is .error(_) {
        walk.miss(f"  WALK {walk.screen} : the event queue is full");
    }
};

const Walk.pointer_move := fn(walk: *mut Walk, position: f32x2) {
    let cursor := &mut walk.cursors[walk.surface];
    walk.send(.mouse_moved(.{ position, delta = position - *cursor }));
    *cursor = position;
};

const Walk.button_send := fn(walk: *mut Walk, button: input.MouseButton, is_down: b8) {
    let press: event.Press = .{ button, position = walk.cursors[walk.surface] };
    walk.send(if is_down { .mouse_down(press) } else { .mouse_up(press) });
};

const Walk.wheel_send := fn(walk: *mut Walk, notches: f32) {
    walk.send(.mouse_wheel(.{ amount = .{ 0.0, notches }, position = walk.cursors[walk.surface] }));
};

const Walk.click_play := fn(walk: *mut Walk, target: *Target) {
    // Press and release in frames of their own, as a hand does, so the interface sees the one before the other.
    if walk.phase > 0 {
        walk.button_send(.left, walk.phase == 1);
        if walk.phase == 1 {
            walk.phase = 2;
        } else {
            walk.advance(SETTLE_FRAMES);
        }
        return;
    }
    let kept := walk.current().audit;
    let .some(index) := kept.find(target.kind, target.label) else {
        walk.searched += 1;
        if walk.searched < FIND_FRAMES {
            walk.lists_search();
            return;
        }
        walk.miss(f"  WALK {walk.screen} : no {target.kind} ' {target.label} ' appeared in {FIND_FRAMES} ticks");
        // The first thing anyone asks is what was there instead.
        walk.widgets_note(kept);
        walk.advance(0);
        return;
    };
    let seen := kept.facts[index].seen;
    let is_still := walk.searched == 0 or (if let .some(before) := walk.found { before == seen } else { false });
    walk.found = .some(seen);
    if is_still {
        walk.pointer_move(middle_of(kept, index));
        walk.phase = 1;
    }
};

/// Turns the wheel over each list in turn, since nothing says which one holds the row.
const Walk.lists_search := fn(walk: *mut Walk) {
    let cycle := SCROLL_FRAMES * 3;
    let kept := walk.current().audit;
    if let .some(list) := list_scrolled(kept, walk.searched / cycle) {
        walk.pointer_move(middle_of(kept, list));
        walk.wheel_send(if walk.searched % cycle < SCROLL_FRAMES { 1.0 } else { -1.0 });
    }
};

const Walk.point_play := fn(walk: *mut Walk, pointing: *Pointing) {
    if not walk.aim(pointing.at, pointing.share) {
        return;
    }
    if let .some(button) := pointing.button {
        walk.button_send(button, pointing.is_down);
    }
    if pointing.wheel != 0.0 {
        walk.wheel_send(pointing.wheel);
    }
    walk.advance(SETTLE_FRAMES);
};

const Walk.press_play := fn(walk: *mut Walk, pressing: *Pressing) {
    if walk.phase < 2 and not walk.aim(pressing.at, pressing.share) {
        return;
    }
    walk.button_send(pressing.button, walk.phase == 1);
    if walk.phase == 1 {
        walk.phase = 2;
    } else {
        walk.advance(pressing.settle_frames);
    }
};

/// Moves the pointer there in the step's first frame. True in the next, when the interface has seen it arrive.
const Walk.aim := fn(walk: *mut Walk, at: At, share: f32x2) -> b8 {
    let .some(position) := at(walk, share) else {
        walk.miss(f"  WALK {walk.screen} : what the step points at is not on screen");
        walk.advance(0);
        return false;
    };
    if walk.phase > 0 {
        return true;
    }
    walk.pointer_move(position);
    walk.phase = 1;
    return false;
};

/// Whether a panel lies at `position`, which would take a press there for itself.
pub const Walk.is_on_panel := fn(walk: *Walk, position: f32x2) -> b8 {
    let kept := walk.current().audit;
    for index in 0 .. kept.widgets().count {
        let widget := &kept.widgets()[index];
        if widget.kind() == .panel and kept.facts[index].seen.contains(mirrored(widget, position)) {
            return true;
        }
    }
    return false;
};

/// The audit keeps the layout's places, and a mirrored window draws them reflected.
const mirrored := fn(widget: *present.WidgetDraw, position: f32x2) -> f32x2 {
    return if widget.mirror > 0.0 { .{ widget.mirror - position.x, position.y } } else { position };
};

const middle_of := fn(kept: *audit.Audit, index: u64) -> f32x2 {
    return mirrored(&kept.widgets()[index], kept.facts[index].seen.center());
};

/// The panel around the `which`th scrollbar in view, counted round and round.
const list_scrolled := fn(kept: *audit.Audit, which: u32) -> ?u64 {
    let mut bars: u32 = 0;
    for index in 0 .. kept.widgets().count {
        if is_bar(kept, index) {
            bars += 1;
        }
    }
    if bars == 0 {
        return .none;
    }
    let mut left := which % bars;
    for index in 0 .. kept.widgets().count {
        if not is_bar(kept, index) {
            continue;
        }
        if left > 0 {
            left -= 1;
            continue;
        }
        // A bar is drawn after the panel it stands in, so the nearest one back that holds it is the list.
        for back in 0 .. index {
            let panel := index - 1 - back;
            let bar := kept.facts[index].seen;
            if kept.widgets()[panel].kind() == .panel and kept.facts[panel].seen.intersection(bar) == bar {
                return .some(panel);
            }
        }
    }
    return .none;
};

const is_bar := fn(kept: *audit.Audit, index: u64) -> b8 {
    return kept.widgets()[index].kind() == .scrollbar and kept.facts[index].is_seen();
};

// The eye.

const Walk.surface_bounds := fn(walk: *Walk) -> Rect {
    return bounds_of(walk.current());
};

/// Of no size once the window has closed.
const bounds_of := fn(surface: *Surface) -> Rect {
    let .some(view) := window.get(surface.view) else {
        return .{};
    };
    return .{ width = convert.round_nearest(f32, view.pixels.x), height = convert.round_nearest(f32, view.pixels.y) };
};

const Walk.shot_play := fn(walk: *mut Walk, name: String) {
    if walk.phase == 0 {
        // The frame drawn next is both the picture and what is audited.
        walk.screen = name;
        walk.phase = 1;
        if walk.options.capture_directory.count > 0 {
            for index in 0 .. walk.options.surfaces.count {
                walk.capture(index);
            }
        }
        return;
    }
    // A window still opening has nothing to draw into yet, so the shot waits for its picture.
    for surface in walk.options.surfaces {
        if let .some(screen) := surface.screen and walk.options.capture_directory.count > 0 {
            if screen.captured() is .none {
                walk.phase += 1;
                if walk.phase <= CAPTURE_FRAMES {
                    return;
                }
                walk.miss(f"  WALK {walk.screen} : no picture of {surface.name} came in {CAPTURE_FRAMES} ticks");
            }
        }
    }
    for surface in walk.options.surfaces {
        walk.surface_judge(surface);
    }
    walk.result.shots += 1;
    walk.advance(0);
};

const Walk.capture := fn(walk: *mut Walk, index: u64) {
    let surface := &walk.options.surfaces[index];
    if let .some(screen) := surface.screen {
        let suffix := if index == 0 { "" } else { f"-{surface.name}" };
        let path := f"{walk.options.capture_directory}/{walk.result.shots:0>2}-{walk.screen}{suffix}.png";
        screen.capture(.{ path = .some(path), expects_drawing = true });
    }
};

const Walk.surface_judge := fn(walk: *mut Walk, surface: *Surface) {
    let bounds := bounds_of(surface);
    let title := if let .some(view) := window.get(surface.view) { view.title() } else { surface.name };
    if bounds.width <= 0.0 or bounds.height <= 0.0 {
        walk.miss(f"  WALK {walk.screen} : {surface.name} has closed or has no size");
        return;
    }
    let kept := surface.audit;
    let findings := kept.run(bounds);
    walk.note(f"  screen {walk.screen} {title} : {kept.widgets().count} widgets, {findings.count} findings");
    walk.findings_note(kept, findings, "     ");
    if walk.options.is_verbose {
        walk.widgets_note(kept);
    }
    // On a screen nobody touches nothing blinks.
    walk.findings_note(kept, kept.steady_run(), f"  FLICKER {walk.screen} {title} : ");
    if let .some(screen) := surface.screen {
        let dropped := screen.statistics().dropped;
        if dropped > 0 {
            walk.note(f"  FLICKER {walk.screen} {title} : {dropped} draws dropped in a settled frame");
            walk.result.dropped_draws += dropped;
        }
    }
};

const Walk.findings_note := fn(walk: *mut Walk, kept: *audit.Audit, findings: Slice(*audit.Finding), prefix: String) {
    for finding in findings {
        walk.note(f"{prefix}{kept.line(finding)}");
        walk.result.findings_by_fault[meta.enum_value(finding.fault)] += 1;
    }
    walk.result.findings += findings.count;
};

/// Reads what the program logged since the last frame.
const Walk.records_read := fn(walk: *mut Walk) {
    let records := log.captured();
    // The program may have cleared them since.
    for logged in records[math.min(walk.records_seen, records.count)..] {
        if logged.level == .error {
            walk.result.errors += 1;
            walk.note(f"  LOGGED on {walk.screen} : error {logged.message}");
        } else if logged.level == .warn {
            walk.result.warnings += 1;
            walk.note(f"  LOGGED on {walk.screen} : warning {logged.message}");
        }
    }
    walk.records_seen = records.count;
};

const Walk.widgets_note := fn(walk: *mut Walk, kept: *audit.Audit) {
    walk.note(kept.recorder.dump().or(""));
};

const Walk.miss := fn(walk: *mut Walk, line: String) {
    walk.result.missing += 1;
    walk.note(line);
};

/// A transcript that is full keeps its beginning, where the first fault stands, and a line that does not fit whole is
/// not written at all. The counts go on.
const Walk.note := fn(walk: *mut Walk, line: String) {
    let is_full := walk.transcript.reserve(line.count + 1) is .error(_) or walk.transcript.write(line) is .error(_)
        or walk.transcript.write("\n") is .error(_);
    if is_full {
        context.live.failed(walk.object, "the transcript is full");
    }
};
