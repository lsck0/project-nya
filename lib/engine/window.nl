//! A window: what a program draws on and hears of. `window.create(.{ title = "square" })` opens one that fits its
//! display, draws at the display's own pixels, can be resized and appears once everything that draws on it is ready.
//! `*mut window.Window` is what draws are handed, and it stands until the window closes; `view.handle` is the form to
//! keep, which `window.get` answers `.none` for once the window is gone.
//!
//! Everything the machine's display does crosses one effect table, `context.windows.display`: `window/sdl` is the real
//! one, `window.headless()` opens windows nobody sees and needs no display, and a simulation wraps either. Faults to
//! inject there: a window that does not open, a refused change, an event lost, doubled, late or out of order, a size of
//! 0, a display that goes away, a clipboard that fails.
//!
//! Sizes are in pixels but where a name says `points`, the system's own unit, `Window.density` pixels each.
scope window;

const arena := scope "std/arena";
const app := scope "engine/app";
const convert := scope "std/convert";
const error := scope "std/error";
const event := scope "engine/event";
const handle := scope "std/handle";
const input := scope "engine/input";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const real := scope "engine/window/sdl";
const sdl := scope "sdl";
const slice := scope "std/slice";
const text := scope "std/text";

pub const WINDOWS_MAX: u64 = 16;
/// Of a title and of a name. A longer one is cut at a character.
pub const TITLE_BYTES_MAX: u64 = 128;
/// A window larger than its display's usable area opens at this many hundredths of it, its aspect kept.
pub const DISPLAY_PERCENT: u64 = 90;

pub const Handle := handle.Handle(Window);

pub const Mode := enum u8 { windowed; maximized; minimized; fullscreen; };

pub const Options := struct {
    title: String = "nya";
    /// What a system's `window` filter names, `app.System.window`.
    name: String = "main";
    size_points: u32x2 = .{ 1280, 720 };
    /// `.none` is the middle of the display.
    position_points: ?s32x2 = .none;
    size_minimum_points: ?u32x2 = .none;
    size_maximum_points: ?u32x2 = .none;
    mode: Mode = .windowed;
    is_resizable: b8 = true;
    has_border: b8 = true;
    is_on_top: b8 = false;
    /// No window can be yet: SDL's GPU refuses one, so it opens opaque, which is logged. `Window.is_transparent` says
    /// what became of it.
    is_transparent: b8 = false;
    /// One image pixel per display pixel. Without it a scaled display stretches the picture.
    is_high_density: b8 = true;
    /// The GPU module presents with the display's refresh, which then sets the pace of the loop.
    has_vertical_sync: b8 = true;
    /// Shrinks a window too large for its display, now and when it lands on another one.
    fits_display: b8 = true;
    /// Stays out of sight until `view.change(.shown(true))`.
    is_hidden: b8 = false;
    /// An image file's bytes, `file.embed("icon.png")`.
    icon: Slice(*u8) = .{};
};

/// Its fields are what the display said last, kept up to date by its events. Changing one is `view.change`.
pub const Window := struct {
    handle: Handle;
    title_text: text.Fixed(TITLE_BYTES_MAX) = .{};
    name_text: text.Fixed(TITLE_BYTES_MAX) = .{};
    points: u32x2;
    pixels: u32x2;
    position_points: s32x2 = .{ 0, 0 };
    /// Pixels a point.
    density: f32 = 1.0;
    /// How much larger the person asked everything to be, 1.5 on a display set to 150%.
    scale: f32 = 1.0;
    /// x, y, width and height of what no notch or rounded corner covers.
    safe_area: f32x4 = .{ 0.0, 0.0, 0.0, 0.0 };
    display: DisplayId = NO_DISPLAY;
    mode: Mode;
    is_shown: b8 = false;
    is_occluded: b8 = false;
    has_focus: b8 = false;
    has_vertical_sync: b8 = true;
    is_transparent: b8 = false;
    is_on_top: b8 = false;
    opacity: f32 = 1.0;
    is_mouse_grabbed: b8 = false;
    is_mouse_relative: b8 = false;
    is_typing: b8 = false;
    /// The last `typing_area` that was told to the system.
    typing_area: f32x4 = .{ 0.0, 0.0, 0.0, 0.0 };
    fits_display: b8;
    /// Asked to stay hidden, so that nothing but its owner shows it.
    is_held: b8 = false;
    /// SDL's window, `.none` for a headless or an attached one. Everything SDL can do is reachable through it.
    raw: ?*mut sdl.SDL_Window = .none;
    /// SDL's number of `raw`, 0 without one, so that an event finds its window without a call into SDL.
    raw_id: u32 = 0;
    /// Something else owns the surface, a terminal: nothing here changes it.
    is_attached: b8 = false;
    region: ?RegionFunction = .none;
    /// The canvas `render2d` keeps for this window and the screen `gpu` opened on it, where they stand, so that a drawing
    /// call finds them without a search. Those modules set and clear them; both lie above this one, so here they are
    /// bytes.
    canvas: ?*mut u8 = .none;
    screen: ?*mut u8 = .none;
    sequence: u64;
    object: live.Object;
};

pub const Window.title := fn(view: *Window) -> String {
    return view.title_text.view();
};

pub const Window.name := fn(view: *Window) -> String {
    return view.name_text.view();
};

/// Width over height in pixels, 1 for a window with no area.
pub const Window.aspect := fn(view: *Window) -> f32 {
    if view.pixels.x == 0 or view.pixels.y == 0 {
        return 1.0;
    }
    return convert.round_nearest(f32, view.pixels.x) / convert.round_nearest(f32, view.pixels.y);
};

/// Why there is nothing to draw on, empty when there is.
pub const Window.undrawable_reason := fn(view: *Window) -> String {
    return if not view.is_shown {
        "hidden"
    } else if view.mode is .minimized {
        "minimized"
    } else if view.is_occluded {
        "covered by other windows"
    } else if view.pixels.x == 0 or view.pixels.y == 0 {
        "empty"
    } else {
        ""
    };
};

pub const Window.is_drawable := fn(view: *Window) -> b8 {
    return view.undrawable_reason().count == 0;
};

/// What stands open lists in `context.live`, and a debug window prints: `main "square" 1280x720 at 2.0, shown`.
pub const Window.describe := fn(view: *Window) -> String {
    let state := view.undrawable_reason();
    let shown := if state.count == 0 { "drawn" } else { state };
    return f"{view.name()} \"{view.title()}\" {view.pixels.x}x{view.pixels.y} at {view.density}, {shown}";
};

pub const Error := union {
    /// `WINDOWS_MAX` are open.
    full;
    /// The display was never started, or is stopped.
    no_display;
    /// The system or its window manager does not do this. A move or a resize may still have been passed on.
    unsupported: Refusal;
    failed: Refusal;
};

pub const Refusal := struct { operation: String; reason: String; };

const WINDOW: live.Kind = .{
    name = "window",
    numbers = .{ .{ name = "width" }, .{ name = "height" }, .{ name = "changes" }, .{ name = "refusals" } },
    states = .{ "opening", "shown", "hidden", "minimized", "covered" },
};
const WINDOW_WIDTH: u64 = 0;
const WINDOW_HEIGHT: u64 = 1;
const WINDOW_CHANGES: u64 = 2;
const WINDOW_REFUSALS: u64 = 3;

const Slot := struct {
    /// From 1, one more with each window that stood here.
    generation: u32 = 1;
    window: ?Window = .none;
};

/// `context.windows`: the open windows and the table they go through.
#context.Field.{ name = "windows" }
pub const Windows := struct {
    display: ?*mut Display = .none;
    slots: Slot[WINDOWS_MAX] = .{};
    count: u64 = 0;
    opened: u64 = 0;
    /// An image's pixels stand in `cursor_memory`, and the next one is copied into `cursor_spare`, the two changing places.
    cursor: Cursor = .arrow;
    cursor_memory: ?arena.Arena = .none;
    cursor_spare: ?arena.Arena = .none;
    /// Set once the program is up: a window opened from then on shows itself.
    is_showing: b8 = false;
};

const display_held := fn() -> Result(*mut Display, Error) {
    let display := context.windows.display.or_error(.no_display)!;
    // One that failed to start has nothing behind it, and would leak what it is handed.
    return if display.is_started { display } else { .error(.no_display) };
};

/// Starts the display: the one the context holds, else a headless one or SDL's. A rerun of `main` finds the display and
/// the windows it left, R-029, and keeps them. `app.begin` calls it.
pub const start := fn(options: StartOptions = .{}, is_headless: b8 = false) -> Result(void, Error) {
    let windows := &mut context.windows;
    if let .some(display) := windows.display and display.is_started {
        log.debug("the display is kept", .{ driver = display.capabilities.driver, windows = windows.count });
        return;
    }
    if windows.display is .none {
        let .value(display) := context.allocator.push_uninitialized(Display, 1) else {
            return .error(.failed(.{ operation = "display.start", reason = "no memory" }));
        };
        *display.start = if is_headless { headless() } else { real.display() };
        windows.display = .some(display.start);
    }
    let display := windows.display.or_error(.no_display)!;
    let answer := @trace("window.display_start") { display.start(display, options) };
    answer!;
    display.is_started = true;
    log.info(
        "display started",
        .{ driver = display.capabilities.driver, client_geometry = display.capabilities.has_client_geometry },
    );
};

/// Closes every window, the newest first, and the display.
pub const stop := fn() {
    let windows := &mut context.windows;
    let .some(display) := windows.display else {
        return;
    };
    loop limit iterations WINDOWS_MAX {
        let mut newest: ?*mut Window = .none;
        let mut highest: u64 = 0;
        for slot in &mut windows.slots {
            if let .some(view) := &mut slot.window {
                if view.sequence > highest {
                    newest = .some(view);
                    highest = view.sequence;
                }
            }
        }
        let .some(view) := newest else {
            break;
        };
        view.close();
    }
    if display.is_started {
        display.stop(display);
        display.is_started = false;
    }
    if let .some(memory) := &mut windows.cursor_memory {
        memory.destroy();
    }
    if let .some(memory) := &mut windows.cursor_spare {
        memory.destroy();
    }
    // The slots keep their generations, so a handle from before finds no window opened after the next `start`.
    *windows = .{ slots = windows.slots, opened = windows.opened };
};

const view_slot := fn(windows: *mut Windows) -> Result(u32, Error) {
    for index in 0 .. WINDOWS_MAX {
        if windows.slots[index].window is .none {
            return convert.exact(u32, index);
        }
    }
    log.warn("no window opened: too many are open", .{ windows_max = WINDOWS_MAX });
    return .error(.full);
};

const slot_fill := fn(windows: *mut Windows, options: *Options, site: meta.Location) -> Result(*mut Window, Error) {
    let index := view_slot(windows)!;
    let slot := &mut windows.slots[index];
    windows.opened += 1;
    let object := context.live.open(&WINDOW, options.name, site);
    slot.window = .some(
        .{
            handle = .{ generation = slot.generation, slot = index },
            points = options.size_points,
            pixels = options.size_points,
            mode = options.mode,
            has_vertical_sync = options.has_vertical_sync,
            is_transparent = options.is_transparent,
            is_on_top = options.is_on_top,
            fits_display = options.fits_display,
            is_held = options.is_hidden,
            sequence = windows.opened,
            object,
        },
    );
    windows.count += 1;
    let .some(view) := &mut slot.window else {
        unreachable;
    };
    view.title_text.set(options.title);
    view.name_text.set(options.name);
    return view;
};

const slot_free := fn(view: *mut Window) {
    let windows := &mut context.windows;
    let slot := &mut windows.slots[view.handle.slot];
    context.live.close(view.object);
    slot.window = .none;
    // Never 0, which no handle has.
    slot.generation = if slot.generation == u32.maximum { 1 } else { slot.generation + 1 };
    windows.count -= 1;
};

/// Opens a window. It appears once every hook of `Opened` has run, or before the first frame for one opened while the
/// program starts, so nobody sees it empty.
pub const create := fn(options: Options = .{}, site: meta.Location = meta.caller()) -> Result(*mut Window, Error) {
    let display := display_held()!;
    let windows := &mut context.windows;
    let mut wanted := options;
    if options.fits_display and options.mode == .windowed {
        wanted.size_points = fit_before_opening(display, options.size_points);
    }
    let view := slot_fill(windows, &wanted, site)!;
    defer(.error) slot_free(view);
    let answer := @trace("window.open") { display.open(display, view, &wanted) };
    if let .error(refusal) := answer {
        log.error("no window opened", .{ name = options.name, refusal }, site);
        return .error(refusal);
    }
    defer(.error) display.close(display, view);
    display.read(display, view);
    hooks_opened(view)!;
    if windows.is_showing {
        view.show();
    }
    view.listed_update();
    if event.send(.window_opened, .some(view.handle)) is .error(_) {
        log.debug("nobody hears of the window opened", .{ name = options.name });
    }
    log.info(
        "window opened",
        .{ name = view.name(), points = view.points, pixels = view.pixels, density = view.density },
        site,
    );
    return view;
};

/// A window whose surface something else owns, as a terminal's: it has no `raw`, and refuses every change. Its owner
/// says what becomes of it with events, `.window_pixels_resized` among them.
pub const attach := fn(options: Options, site: meta.Location = meta.caller()) -> Result(*mut Window, Error) {
    let view := slot_fill(&mut context.windows, &options, site)!;
    defer(.error) slot_free(view);
    view.is_attached = true;
    view.is_shown = true;
    view.has_focus = true;
    hooks_opened(view)!;
    view.listed_update();
    log.info("window attached", .{ name = view.name(), pixels = view.pixels }, site);
    return view;
};

#resource.Release
pub const Window.close := fn(view: *mut Window, site: meta.Location = meta.caller()) {
    hooks_closing(view);
    if not view.is_attached and let .value(display) := display_held() {
        display.close(display, view);
    }
    log.info("window closed", .{ name = view.name() }, site);
    let closed := view.handle;
    slot_free(view);
    if event.send(.window_closed, .some(closed)) is .error(_) {
        log.debug("nobody hears of the window closed", .{ slot = closed.slot });
    }
};

pub const get := fn(wanted: Handle) -> ?*mut Window {
    if wanted.slot >= WINDOWS_MAX {
        return .none;
    }
    let slot := &mut context.windows.slots[wanted.slot];
    if let .some(view) := &mut slot.window and view.handle == wanted {
        return .some(view);
    }
    return .none;
};

pub const find := fn(name: String) -> ?*mut Window {
    for view in walk() {
        if view.name() == name {
            return .some(view);
        }
    }
    return .none;
};

/// The one opened first of those still open.
pub const first := fn() -> ?*mut Window {
    let mut oldest := walk();
    return oldest.next();
};

pub const count := fn() -> u64 {
    return context.windows.count;
};

pub const has_focus := fn() -> b8 {
    for view in walk() {
        if view.has_focus {
            return true;
        }
    }
    return false;
};

/// In the order they were opened. A window closed or opened meanwhile disturbs nothing.
pub const walk := fn() -> Walk {
    return .{};
};

pub const Walk := struct {
    /// Everything up to this `sequence` has been seen.
    seen: u64 = 0;
};

pub const Walk.Item := *mut Window;

pub const Walk.next := fn(windows: *mut Walk) -> ?*mut Window {
    let mut found: ?*mut Window = .none;
    let mut least := u64.maximum;
    for slot in &mut context.windows.slots {
        if let .some(view) := &mut slot.window and view.sequence > windows.seen and view.sequence < least {
            least = view.sequence;
            found = .some(view);
        }
    }
    windows.seen = least;
    return found;
};

pub const Walk.walk := fn(windows: Walk) -> Walk {
    return windows;
};

/// The window whose `raw_id` is `id`, for what SDL tells by that number.
pub const find_by_raw_id := fn(id: u32) -> ?*mut Window {
    if id == 0 {
        return .none;
    }
    for slot in &mut context.windows.slots {
        if let .some(view) := &mut slot.window and view.raw_id == id {
            return .some(view);
        }
    }
    return .none;
};

// What runs as a window opens and closes.

/// Tags `fn(view: *mut Window) -> Result(void, error.Error)`, which runs as a window opens, the lowest `order` first. One
/// that fails has those before it undone and no window opened.
pub const Opened := struct { order: s32 = 0; };

pub const Opened.check := fn(_: *Opened, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    return if target.type == OpenedFunction {
        .{}
    } else {
        app.tag_refused(target.span, "it is a `fn(view: *mut window.Window) -> Result(void, error.Error)`")
    };
};

/// Tags `fn(view: *mut Window)`, which runs as a window closes, the highest `order` first. It also runs for a window
/// whose hook of the same `order` failed or never came to run, so it finds nothing to undo there.
pub const Closing := struct { order: s32 = 0; };

pub const Closing.check := fn(_: *Closing, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    return if target.type == ClosingFunction {
        .{}
    } else {
        app.tag_refused(target.span, "it is a `fn(view: *mut window.Window)`")
    };
};

const OpenedFunction := fn(view: *mut Window) -> Result(void, error.Error);
const ClosingFunction := fn(view: *mut Window);

const Hook := struct(F: type) {
    order: s32;
    name: String;
    function: F;
};

const hooks_of := fn(Tag: type, F: type) -> Result(Slice(*Hook(F)), arena.OutOfMemory) {
    let mut hooks := Hook(F)[].create(meta.arena());
    unroll for entry in meta.tagged(Tag) {
        _ = hooks.push(.{ order = entry.tag.order, name = entry.target.symbol, function = entry.target })!;
    }
    slice.sort_by(hooks.items, fn(left, right) left.order < right.order);
    return hooks.items;
};

const OPENED := hooks_of(Opened, OpenedFunction)!;
const CLOSING := hooks_of(Closing, ClosingFunction)!;

const hooks_opened := fn(view: *mut Window) -> Result(void, Error) {
    for hook in OPENED {
        if let .error(failure) := hook.function(view) {
            log.error("a window's hook failed", .{ hook = hook.name, reason = failure.message, name = view.name() });
            hooks_closing(view);
            return .error(.failed(.{ operation = hook.name, reason = failure.message }));
        }
    }
};

const hooks_closing := fn(view: *mut Window) {
    for position in 0 .. CLOSING.count {
        CLOSING[CLOSING.count - 1 - position].function(view);
    }
};

/// Shows the windows opened while the program started. `app.begin` calls it.
pub const show_opened := fn() {
    context.windows.is_showing = true;
    for view in walk() {
        view.show();
    }
};

const Window.show := fn(view: *mut Window) {
    if view.is_shown or view.is_held or view.is_attached {
        return;
    }
    if let .error(refusal) := view.change(.shown(true)) {
        log.error("a window could not be shown", .{ name = view.name(), refusal });
    }
};

// Changing one.

/// One thing to change.
pub const Change := union {
    title: String;
    size_points: u32x2;
    position_points: s32x2;
    size_minimum_points: u32x2;
    size_maximum_points: u32x2;
    /// The least and the most width over height.
    aspect: f32x2;
    mode: Mode;
    shown: b8;
    raised;
    resizable: b8;
    border: b8;
    on_top: b8;
    focusable: b8;
    /// 0 to 1.
    opacity: f32;
    vertical_sync: b8;
    /// An image file's bytes.
    icon: Slice(*u8);
    /// Keeps the pointer inside.
    mouse_grabbed: b8;
    /// Hides the pointer and reports only how far it moved, for a camera.
    mouse_relative: b8;
    flash: Flash;
    /// The part of the window that moves or resizes it, `.none` for the system's own frame.
    region: ?RegionFunction;
    /// Waits until the system has done what was asked before.
    settled;
    /// `.none` stops typing. `input.text_begin` is what a program calls.
    typing: ?input.TextKind;
    /// x, y, width and height, in pixels, of the text being typed, so candidates and the screen's keyboard keep clear.
    typing_area: f32x4;
};

pub const Flash := enum u8 { stop; briefly; until_focused; };

pub const Region := enum u8 {
    normal;
    draggable;
    resize_top_left;
    resize_top;
    resize_top_right;
    resize_right;
    resize_bottom_right;
    resize_bottom;
    resize_bottom_left;
    resize_left;
};

/// `at` is in points.
pub const RegionFunction := fn(view: *mut Window, at: s32x2) -> Region;

/// `view.change(.title("paused"))!`. What the system decides, a size or a place, shows in the window's fields with the
/// event that says so; the rest at once.
pub const Window.change := fn(view: *mut Window, change: Change) -> Result(void, Error) {
    let name := meta.variant(change);
    if view.is_attached {
        return .error(.unsupported(.{ operation = f"{name}", reason = "the window belongs to something else" }));
    }
    let display := display_held()!;
    let mut wanted := change;
    if let .opacity(opacity) := change {
        // Written so that a NaN becomes 1.
        wanted = .opacity(if opacity >= 0.0 { math.min(opacity, 1.0) } else if opacity < 0.0 { 0.0 } else { 1.0 });
    }
    // What a caller asks for every frame, a title with a score or the place of the text being typed, costs the system
    // nothing while it stays as it is.
    if view.is_unchanged(wanted) {
        return;
    }
    // The system may ask for the region while it is being set.
    let region_before := view.region;
    if let .region(region) := wanted {
        view.region = region;
    }
    context.live.add(view.object, WINDOW_CHANGES);
    let answer := @trace("window.change") { display.change(display, view, wanted) };
    if let .error(refusal) := answer {
        if wanted is .region(_) {
            view.region = region_before;
        }
        context.live.add(view.object, WINDOW_REFUSALS);
        log.warn("a window's change was refused", .{ name = view.name(), change = name, refusal });
        return .error(refusal);
    }
    switch wanted {
        case .title(title): { view.title_text.set(title); };
        case .shown(is_shown): {
            view.is_shown = is_shown;
            view.is_held = not is_shown;
        };
        case .on_top(is_on_top): { view.is_on_top = is_on_top; };
        case .opacity(opacity): { view.opacity = opacity; };
        case .vertical_sync(is_on): { view.has_vertical_sync = is_on; };
        case .mouse_grabbed(is_grabbed): { view.is_mouse_grabbed = is_grabbed; };
        case .mouse_relative(is_relative): { view.is_mouse_relative = is_relative; };
        case .typing(kind): { view.is_typing = kind is .some(_); };
        case .typing_area(area): { view.typing_area = area; };
        case .settled: { display.read(display, view); };
        case _: {};
    }
    view.listed_update();
};

/// Whether the window already is what `change` asks, for the changes whose result is a field of it.
const Window.is_unchanged := fn(view: *Window, change: Change) -> b8 {
    return switch change {
        case .title(title): { view.title_text.view() == title };
        case .shown(is_shown): { view.is_shown == is_shown and view.is_held == (not is_shown) };
        case .on_top(is_on_top): { view.is_on_top == is_on_top };
        case .opacity(opacity): { view.opacity == opacity };
        case .mouse_grabbed(is_grabbed): { view.is_mouse_grabbed == is_grabbed };
        case .mouse_relative(is_relative): { view.is_mouse_relative == is_relative };
        case .typing_area(area): { view.typing_area == area };
        case _: { false };
    };
};

const Window.listed_update := fn(view: *mut Window) {
    context.live.set(view.object, WINDOW_WIDTH, view.pixels.x);
    context.live.set(view.object, WINDOW_HEIGHT, view.pixels.y);
    context.live.state_set(
        view.object,
        if view.mode is .minimized { 3 } else if not view.is_shown { 2 } else if view.is_occluded { 4 } else { 1 },
    );
};

/// Takes what an event says about a window into its fields, before any handler hears it.
pub const event_apply := fn(happened: *event.Event) {
    if happened.kind is .display_changed(_) {
        refit_all();
    }
    let .some(wanted) := happened.window else {
        return;
    };
    let .some(view) := get(wanted) else {
        // An event on its way as its window closed.
        return;
    };
    switch happened.kind {
        case .window_shown: { view.is_shown = true; };
        case .window_hidden: { view.is_shown = false; };
        case .window_occluded: { view.is_occluded = true; };
        case .window_exposed: { view.is_occluded = false; };
        case .window_moved(position): { view.position_points = position; };
        case .window_resized(points): { view.points = points; };
        case .window_pixels_resized(pixels): {
            view.pixels = pixels;
            if view.points.x > 0 {
                view.density = convert.round_nearest(f32, pixels.x) / convert.round_nearest(f32, view.points.x);
            }
        };
        case .window_scale_changed(scale): { view.scale = scale; };
        case .window_mode_changed(mode): { view.mode = mode; };
        case .window_focus_gained: { view.has_focus = true; };
        case .window_focus_lost: { view.has_focus = false; };
        case .window_display_changed: {
            view.refresh();
            view.refit();
        };
        case .window_safe_area_changed: { view.refresh(); };
        case _: { return; };
    }
    view.listed_update();
};

/// Asks the display for all of it again.
const Window.refresh := fn(view: *mut Window) {
    if not view.is_attached and let .value(display) := display_held() {
        display.read(display, view);
    }
};

// Fitting a window to its display.

/// The largest size of `size`'s aspect that a usable area takes, `size` itself where it fits.
pub const size_fit := fn(size: u32x2, usable: u32x2) -> u32x2 {
    if usable.x == 0 or usable.y == 0 or (size.x <= usable.x and size.y <= usable.y) {
        return size;
    }
    let width := u64.(size.x);
    let height := u64.(size.y);
    let room_x := u64.(usable.x) * DISPLAY_PERCENT / 100;
    let room_y := u64.(usable.y) * DISPLAY_PERCENT / 100;
    // The side that is tighter, told by multiplying across, so no aspect is lost to a division.
    let fitted: (u64, u64) = if width * room_y >= height * room_x {
        (room_x, height * room_x / width)
    } else {
        (width * room_y / height, room_y)
    };
    return .{ convert.exact(u32, math.max(fitted.0, 1)), convert.exact(u32, math.max(fitted.1, 1)) };
};

/// Before a window is shown nobody knows its display, so it is fitted to the smallest of all.
const fit_before_opening := fn(display: *mut Display, size: u32x2) -> u32x2 {
    if display.capabilities.is_headless {
        return size;
    }
    let memory := context.temporary;
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    let .value(found) := display.screens(display, memory) else {
        return size;
    };
    let mut fitted := size;
    for screen in found {
        fitted = math.min(fitted, size_fit(size, screen.usable_size()));
    }
    return fitted;
};

const Window.refit := fn(view: *mut Window) {
    if not view.is_fitting() {
        return;
    }
    let memory := context.temporary;
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    let .value(found) := screens(memory) else {
        return;
    };
    view.refit_among(found);
};

/// Every window, after the displays changed: they are asked for once, and only if some window is fitted to one.
const refit_all := fn() {
    let memory := context.temporary;
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    let mut found: ?Slice(*Screen) = .none;
    for view in walk() {
        if not view.is_fitting() {
            continue;
        }
        if found is .none {
            let .value(listed) := screens(memory) else {
                return;
            };
            found = .some(listed);
        }
        if let .some(listed) := found {
            view.refit_among(listed);
        }
    }
};

/// Whether the window is kept within what its display leaves usable.
const Window.is_fitting := fn(view: *Window) -> b8 {
    let .value(display) := display_held() else {
        return false;
    };
    return not (view.is_attached or not view.fits_display or view.mode != .windowed or display.capabilities.is_headless);
};

const Window.refit_among := fn(view: *mut Window, found: Slice(*Screen)) {
    let .value(display) := display_held() else {
        return;
    };
    let .some(screen) := view.screen_among(found) else {
        return;
    };
    let fitted := size_fit(view.points, screen.usable_size());
    if fitted == view.points {
        return;
    }
    log.info("a window is fitted to its display", .{ name = view.name(), from = view.points, to = fitted });
    if view.change(.size_points(fitted)) is .error(_) or not display.capabilities.has_client_geometry {
        return;
    }
    let middle: s32x2 = .{
        screen.usable.x + (screen.usable.z - convert.exact(s32, fitted.x)) / 2,
        screen.usable.y + (screen.usable.w - convert.exact(s32, fitted.y)) / 2,
    };
    // A refusal is logged there, and a window off the middle is still a window.
    _ = view.change(.position_points(middle));
};

// Displays.

pub const DisplayId := distinct u32;

/// The next run gives it to another, so no entity holds one.
pub const DisplayId.IS_OF_ONE_RUN: b8 = true;

/// Where no display is known.
pub const NO_DISPLAY := DisplayId.(0);

pub const display_id := fn(number: u32) -> DisplayId {
    return DisplayId.(number);
};

pub const Screen := struct {
    id: DisplayId;
    name: String;
    /// x, y, width and height in points, all of it and without the system's bars.
    bounds: s32x4;
    usable: s32x4;
    density: f32;
    refresh_rate: f32;
};

pub const Screen.usable_size := fn(screen: *Screen) -> u32x2 {
    return .{ convert.exact(u32, math.max(screen.usable.z, 0)), convert.exact(u32, math.max(screen.usable.w, 0)) };
};

/// The displays there are, their names in `memory`.
pub const screens := fn(memory: *mut arena.Arena) -> Result(Slice(*Screen), Error) {
    let display := display_held()!;
    return display.screens(display, memory);
};

/// The one the window is on.
pub const Window.screen := fn(view: *Window, memory: *mut arena.Arena) -> Result(Screen, Error) {
    let found := screens(memory)!;
    let .some(screen) := view.screen_among(found) else {
        return .error(.unsupported(.{ operation = "window.screen", reason = "the window is on no known display" }));
    };
    return screen;
};

const Window.screen_among := fn(view: *Window, found: Slice(*Screen)) -> ?Screen {
    for screen in found {
        if screen.id == view.display {
            return .some(*screen);
        }
    }
    return .none;
};

/// Whether the person's desktop is light, `.none` where the system does not say.
pub const is_theme_light := fn() -> ?b8 {
    return if let .some(display) := context.windows.display { display.capabilities.is_theme_light } else { .none };
};

// The cursor.

pub const Cursor := union {
    arrow;
    text;
    pointer;
    crosshair;
    move;
    resize_horizontal;
    resize_vertical;
    resize_falling;
    resize_rising;
    refused;
    busy;
    hidden;
    image: CursorImage;
};

/// RGBA bytes, row by row from the top.
pub const CursorImage := struct {
    pixels: Slice(*u8);
    size: u32x2;
    hot_spot: u32x2 = .{ 0, 0 };
} requires size.x > 0 and size.y > 0 and hot_spot.x < size.x and hot_spot.y < size.y
    and pixels.count == u64.(size.x) * u64.(size.y) * 4;

pub const CURSOR_KINDS: u64 = meta.values(meta.Variant(Cursor)).count;

/// Cheap to call each frame with what is hovered: the system hears only of a change, and an image is compared by its
/// pixels, which are copied. One that fails leaves the cursor that was there.
pub const cursor_set := fn(wanted: Cursor) -> Result(void, Error) {
    let windows := &mut context.windows;
    if is_same_cursor(&windows.cursor, &wanted) {
        return;
    }
    let display := display_held()!;
    let no_memory := Error.failed(.{ operation = "cursor.set", reason = "no memory" });
    let mut shown := wanted;
    if let .image(image) := &mut shown {
        // Into the arena that does not hold the shown image, which stays whole where the system refuses this one.
        if windows.cursor_spare is .none {
            windows.cursor_spare = .some(
                arena.Arena.create(.{ name = "cursor", capacity_bytes = CURSOR_BYTES_MAX }).map_error(
                    fn[no_memory](_) no_memory,
                )!,
            );
        }
        let .some(spare) := &mut windows.cursor_spare else {
            unreachable;
        };
        spare.reset();
        image.pixels = spare.copy(image.pixels).map_error(fn[no_memory](_) no_memory)!;
    }
    display.cursor(display, shown)!;
    if shown is .image(_) {
        let before := windows.cursor_memory;
        windows.cursor_memory = windows.cursor_spare;
        windows.cursor_spare = before;
    }
    windows.cursor = shown;
};

/// The most pixel bytes of a cursor image, a square of 4096 pixels. Address space alone: only what an image takes is used.
const CURSOR_BYTES_MAX: u64 = 4096 * 4096 * 4;

const is_same_cursor := fn(left: *Cursor, right: *Cursor) -> b8 {
    if let .image(one) := *left and let .image(other) := *right {
        return one.size == other.size and one.hot_spot == other.hot_spot and slice.equal(one.pixels, other.pixels);
    }
    return meta.variant(*left) == meta.variant(*right);
};

/// The one that shows. An image's pixels hold until the next `cursor_set`.
pub const cursor := fn() -> Cursor {
    return context.windows.cursor;
};

// The clipboard.

pub const ClipboardItem := struct { mime_type: String; bytes: Slice(*u8); };

pub const CLIPBOARD_ITEMS_MAX: u64 = 8;

const TEXT_TYPE := "text/plain;charset=utf-8";

/// Empty when it holds no text.
pub const clipboard_text := fn(memory: *mut arena.Arena) -> Result(String, Error) {
    let .some(bytes) := clipboard_read(TEXT_TYPE, memory)! else {
        return "";
    };
    return text.from_utf8_lossy(bytes, memory).map_error(
        fn(_) Error.failed(.{ operation = "clipboard.read", reason = "no memory" }),
    );
};

pub const clipboard_text_set := fn(words: String) -> Result(void, Error) {
    let item: ClipboardItem = .{ mime_type = TEXT_TYPE, bytes = words.bytes() };
    return clipboard_write(slice.of_one(&item));
};

/// `.none` when it holds nothing of the type.
pub const clipboard_read := fn(mime_type: String, memory: *mut arena.Arena) -> Result(?Slice(*u8), Error) {
    let display := display_held()!;
    return display.clipboard_read(display, mime_type, memory);
};

/// One thing in up to `CLIPBOARD_ITEMS_MAX` forms, copied. None clears it.
pub const clipboard_write := fn(items: Slice(*ClipboardItem)) -> Result(void, Error)
requires items.count <= CLIPBOARD_ITEMS_MAX
{
    let display := display_held()!;
    return display.clipboard_write(display, items);
};

pub const clipboard_types := fn(memory: *mut arena.Arena) -> Result(Slice(*String), Error) {
    let display := display_held()!;
    return display.clipboard_types(display, memory);
};

// The effect table.

pub const StartOptions := struct {
    /// Reverse domain name, by which the desktop groups windows.
    app_id: String = "";
};

/// What this system lets a program do, known after `start`.
pub const Capabilities := struct {
    driver: String = "none";
    /// False under Wayland, where the compositor places windows.
    has_client_geometry: b8 = false;
    is_theme_light: ?b8 = .none;
    is_headless: b8 = false;
};

/// What the windows, the events, the pads and the clipboard ask of a system.
@synchronizes
pub const Display := struct {
    start: fn(table: *mut Display, options: StartOptions) -> Result(void, Error);
    stop: fn(table: *mut Display);
    /// Opens it hidden and sets its `raw`. An option the system refuses is logged once and left out.
    open: fn(table: *mut Display, view: *mut Window, options: *Options) -> Result(void, Error);
    close: fn(table: *mut Display, view: *mut Window);
    /// Fills the window's fields from what the system says now.
    read: fn(table: *mut Display, view: *mut Window);
    change: fn(table: *mut Display, view: *mut Window, change: Change) -> Result(void, Error);
    /// The next event, its text in `context.temporary`, `.none` when no more wait.
    event_next: fn(table: *mut Display) -> ?event.Event;
    screens: fn(table: *mut Display, memory: *mut arena.Arena) -> Result(Slice(*Screen), Error);
    cursor: fn(table: *mut Display, wanted: Cursor) -> Result(void, Error);
    clipboard_types: fn(table: *mut Display, memory: *mut arena.Arena) -> Result(Slice(*String), Error);
    clipboard_read: fn(table: *mut Display, mime_type: String, memory: *mut arena.Arena) -> Result(?Slice(*u8), Error);
    clipboard_write: fn(table: *mut Display, items: Slice(*ClipboardItem)) -> Result(void, Error);
    /// `low` and `high` are the two motors, 0 to 1.
    rumble: fn(
        table: *mut Display,
        gamepad: input.GamepadId,
        low: f32,
        high: f32,
        milliseconds: u32,
    ) -> Result(void, Error);
    capabilities: Capabilities = .{};
    is_started: b8 = false;
    /// The table this one wraps.
    inner: ?*mut Display = .none;
};

/// Windows with a size and nothing behind them, for a server, a test or a simulation. A change is granted and heard of
/// as a real display's would be; every other event comes from `event.send`.
pub const headless := fn() -> Display {
    return .{
        start = headless_start,
        stop = headless_stop,
        open = headless_open,
        close = headless_close,
        read = headless_read,
        change = headless_change,
        event_next = headless_event_next,
        screens = headless_screens,
        cursor = headless_cursor,
        clipboard_types = headless_clipboard_types,
        clipboard_read = headless_clipboard_read,
        clipboard_write = headless_clipboard_write,
        rumble = headless_rumble,
        capabilities = .{ driver = "headless", has_client_geometry = true, is_headless = true },
    };
};

const HEADLESS_SCREEN: Screen = .{
    id = DisplayId.(1),
    name = "headless",
    bounds = .{ 0, 0, 1920, 1080 },
    usable = .{ 0, 0, 1920, 1080 },
    density = 1.0,
    refresh_rate = 60.0,
};

const CLIPBOARD_BYTES_MAX: u64 = 268435456;

/// `context.headless`: the clipboard only this program sees, and what its windows, by their slots, were asked to be.
#context.Field.{ name = "headless" }
pub const Headless := struct {
    items: Slice(*ClipboardItem) = .{};
    memory: ?arena.Arena = .none;
    windows: HeadlessWindow[WINDOWS_MAX] = .{};
};

/// `points` is the size asked for last, which it goes back to once it is `.windowed` again. Both hold what was granted.
const HeadlessWindow := struct { mode: Mode = .windowed; points: u32x2 = .{ 0, 0 }; };

const headless_start := fn(_: *mut Display, _: StartOptions) -> Result(void, Error) {
    if context.headless.memory is .none {
        let .value(memory) := arena.Arena.create(.{ name = "clipboard", capacity_bytes = CLIPBOARD_BYTES_MAX }) else {
            return .error(.failed(.{ operation = "display.start", reason = "no memory for a clipboard" }));
        };
        context.headless.memory = .some(memory);
    }
};

const headless_stop := fn(_: *mut Display) {
    if let .some(memory) := &mut context.headless.memory {
        memory.destroy();
    }
    context.headless = .{};
};

const headless_open := fn(_: *mut Display, view: *mut Window, options: *Options) -> Result(void, Error) {
    view.position_points = options.position_points.or(.{ 0, 0 });
    view.display = HEADLESS_SCREEN.id;
    context.headless.windows[view.handle.slot] = .{ mode = options.mode, points = options.size_points };
    if options.mode is .fullscreen or options.mode is .maximized {
        view.points = HEADLESS_SCREEN.usable_size();
    }
    view.pixels = view.points;
};

const headless_close := fn(_: *mut Display, _: *mut Window) {};

/// The sizes are what the events said last, so a test may play a density by sending pixels of its own.
const headless_read := fn(_: *mut Display, view: *mut Window) {
    view.safe_area = .{
        0.0,
        0.0,
        convert.round_nearest(f32, view.pixels.x),
        convert.round_nearest(f32, view.pixels.y),
    };
};

const headless_change := fn(_: *mut Display, view: *mut Window, change: Change) -> Result(void, Error) {
    let said := headless_answer(view, change);
    for kind in said.view() {
        if event.send(*kind, .some(view.handle)) is .error(_) {
            return .error(.failed(.{ operation = "window.change", reason = "the event queue is full" }));
        }
    }
    // Only now, or one that was refused and is asked for again would find it done.
    let asked := &mut context.headless.windows[view.handle.slot];
    switch change {
        case .size_points(points): { asked.points = points; };
        case .mode(mode): { asked.mode = mode; };
        case _: {};
    }
};

/// What a display would answer a change with.
const headless_answer := fn(view: *Window, change: Change) -> list.Fixed(event.Kind, 4) {
    let mut said: list.Fixed(event.Kind, 4) = .{};
    // Not the window's own fields, for the events that change them may still wait.
    let asked := &context.headless.windows[view.handle.slot];
    let mut size: ?u32x2 = .none;
    switch change {
        case .size_points(points): {
            // One that fills the screen takes it with the way back.
            if asked.mode != .fullscreen and asked.mode != .maximized {
                size = .some(points);
            }
        };
        case .position_points(position): { _ = said.push(.window_moved(position)); };
        case .mode(mode): {
            _ = said.push(.window_mode_changed(mode));
            if mode != asked.mode and mode != .minimized {
                size = .some(if mode == .windowed { asked.points } else { HEADLESS_SCREEN.usable_size() });
            }
        };
        case .shown(is_shown): { _ = said.push(if is_shown { .window_shown } else { .window_hidden }); };
        case .raised: { _ = said.push(.window_focus_gained); };
        case _: {};
    }
    if let .some(points) := size {
        _ = said.push(.window_resized(points));
        _ = said.push(.window_pixels_resized(points));
        _ = said.push(.window_safe_area_changed);
    }
    return said;
};

const headless_event_next := fn(_: *mut Display) -> ?event.Event {
    return .none;
};

const headless_screens := fn(_: *mut Display, memory: *mut arena.Arena) -> Result(Slice(*Screen), Error) {
    return memory.copy(slice.of_one(&HEADLESS_SCREEN)).map_error(
        fn(_) Error.failed(.{ operation = "display.screens", reason = "no memory" }),
    );
};

const headless_cursor := fn(_: *mut Display, _: Cursor) -> Result(void, Error) {};

const headless_clipboard_types := fn(_: *mut Display, memory: *mut arena.Arena) -> Result(Slice(*String), Error) {
    let items := context.headless.items;
    let .value(types) := memory.push_uninitialized(String, items.count) else {
        return .error(.failed(.{ operation = "clipboard.types", reason = "no memory" }));
    };
    for index in 0 .. items.count {
        types[index] = items[index].mime_type;
    }
    return types;
};

const headless_clipboard_read := fn(
    _: *mut Display,
    mime_type: String,
    memory: *mut arena.Arena,
) -> Result(?Slice(*u8), Error) {
    for item in context.headless.items {
        if item.mime_type == mime_type {
            let .value(bytes) := memory.copy(item.bytes) else {
                return .error(.failed(.{ operation = "clipboard.read", reason = "no memory" }));
            };
            return .some(bytes);
        }
    }
    return .none;
};

const headless_clipboard_write := fn(_: *mut Display, items: Slice(*ClipboardItem)) -> Result(void, Error) {
    let kept := &mut context.headless;
    let .some(memory) := &mut kept.memory else {
        return .error(.no_display);
    };
    memory.reset();
    kept.items = .{};
    kept.items = clipboard_copy(items, memory)!;
};

/// The items with everything they point to, for a clipboard outlives what was copied from.
pub const clipboard_copy := fn(
    items: Slice(*ClipboardItem),
    memory: *mut arena.Arena,
) -> Result(Slice(*ClipboardItem), Error) {
    let refused := Error.failed(.{ operation = "clipboard.write", reason = "it is too large" });
    let copied := memory.push_uninitialized(ClipboardItem, items.count).map_error(fn[refused](_) refused)!;
    for index in 0 .. items.count {
        copied[index] = .{
            mime_type = arena.print(memory, items[index].mime_type).map_error(fn[refused](_) refused)!,
            bytes = memory.copy(items[index].bytes).map_error(fn[refused](_) refused)!,
        };
    }
    return copied;
};

const headless_rumble := fn(_: *mut Display, _: input.GamepadId, _: f32, _: f32, _: u32) -> Result(void, Error) {};
