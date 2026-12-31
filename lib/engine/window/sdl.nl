//! The real display: `window.Display` over SDL. A program does not call it; what SDL can do and this table does not is
//! reached through `Window.raw` and `scope "sdl"`.
scope real;

const app := scope "engine/app";
const arena := scope "std/arena";
const c := scope "std/c";
const convert := scope "std/convert";
const event := scope "engine/event";
const hash := scope "std/hash";
const input := scope "engine/input";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const sdl := scope "sdl";
const text := scope "std/text";
const window := scope "engine/window";

const Error := window.Error;
const Pad := struct { id: u32; raw: *mut sdl.SDL_Gamepad; };

/// `context.sdl`: what SDL made that no window holds.
#context.Field.{ name = "sdl" }
pub const Sdl := struct {
    /// One a kind, made when it is first shown.
    cursors: ?*mut sdl.SDL_Cursor[window.CURSOR_KINDS] = .{};
    image: ?*mut sdl.SDL_Cursor = .none;
    pads: (?Pad)[input.GAMEPADS_MAX] = .{};
    /// How often the events were drained. The pads start with the second time, so a slow one holds up no first frame.
    drains: u64 = 0;
    /// The events taken in this drain so far, which `EVENTS_PER_DRAIN` bounds.
    taken: u64 = 0;
    has_pads: b8 = false;
};

pub const display := fn() -> window.Display {
    return .{
        start = display_start,
        stop = display_stop,
        open = window_open,
        close = window_close,
        read = window_read,
        change = window_change,
        event_next,
        screens = screens_read,
        cursor = cursor_show,
        clipboard_types,
        clipboard_read,
        clipboard_write,
        rumble = pad_rumble,
    };
};

const sdl_reason := fn() -> String {
    let .some(words) := sdl.SDL_GetError() else { return "SDL gave no reason"; };
    return text.from_c(words).or("SDL gave a reason that is not UTF-8");
};

const refused := fn(operation: String) -> Error {
    return .failed(.{ operation, reason = sdl_reason() });
};

const succeeded := fn(is_done: b8, operation: String) -> Result(void, Error) {
    if not is_done {
        return .error(refused(operation));
    }
};

const present := fn(found: ?*mut $T, operation: String) -> Result(*mut T, Error) {
    return found.or_error(refused(operation));
};

/// `words` as C wants them, gone with the frame.
const c_words := fn(words: String, operation: String) -> Result(*u8, Error) {
    return text.c_string(context.temporary, words).map_error(
        fn[operation](_) Error.failed(.{ operation, reason = "no memory" }),
    );
};

/// Points as SDL counts them. More than it can is as much as it can.
const signed := fn(value: u32) -> s32 {
    return convert.saturate(s32, value);
};

const unsigned := fn(value: s32) -> u32 {
    return convert.saturate(u32, value);
};

const display_start := fn(table: *mut window.Display, options: window.StartOptions) -> Result(void, Error) {
    if options.app_id.count > 0 {
        _ = sdl.SDL_SetHint(sdl.SDL_HINT_APP_ID, c_words(options.app_id, "display.start")!);
    }
    // The loop decides when the program ends.
    _ = sdl.SDL_SetHint(sdl.SDL_HINT_QUIT_ON_LAST_WINDOW_CLOSE, "0");
    if context.environment.platform.os == .linux {
        _ = sdl.SDL_SetHint(sdl.SDL_HINT_VIDEO_DRIVER, "wayland,x11");
    }
    succeeded(sdl.SDL_InitSubSystem(sdl.SDL_INIT_VIDEO), "display.start")!;
    defer(.error) sdl.SDL_Quit();
    succeeded(sdl.SDL_AddEventWatch(c.callback(event_watch, context), .none), "display.start")!;
    let driver := if let .some(name) := sdl.SDL_GetCurrentVideoDriver() { text.from_c(name).or("") } else { "" };
    table.capabilities = .{ driver, has_client_geometry = driver != "wayland", is_theme_light = theme_read() };
};

const display_stop := fn(_: *mut window.Display) {
    sdl.SDL_RemoveEventWatch(c.callback(event_watch, context), .none);
    let made := &mut context.sdl;
    for slot in &mut made.pads {
        if let .some(pad) := *slot {
            pad_close(pad.raw);
        }
    }
    for shown in made.cursors {
        if let .some(raw) := shown {
            sdl.SDL_DestroyCursor(raw);
        }
    }
    if let .some(raw) := made.image {
        sdl.SDL_DestroyCursor(raw);
    }
    *made = .{};
    sdl.SDL_Quit();
};

const theme_read := fn() -> ?b8 {
    return switch sdl.SDL_GetSystemTheme() {
        case .SDL_SYSTEM_THEME_LIGHT: { .some(true) };
        case .SDL_SYSTEM_THEME_DARK: { .some(false) };
        case _: { .none };
    };
};

// Windows.

const window_open := fn(
    table: *mut window.Display,
    view: *mut window.Window,
    options: *window.Options,
) -> Result(void, Error) {
    let mut wanted := sdl.SDL_WINDOW_HIDDEN;
    if options.is_high_density { wanted |= sdl.SDL_WINDOW_HIGH_PIXEL_DENSITY; }
    if options.is_resizable { wanted |= sdl.SDL_WINDOW_RESIZABLE; }
    if options.is_on_top { wanted |= sdl.SDL_WINDOW_ALWAYS_ON_TOP; }
    if not options.has_border { wanted |= sdl.SDL_WINDOW_BORDERLESS; }
    switch options.mode {
        case .maximized: { wanted |= sdl.SDL_WINDOW_MAXIMIZED; };
        case .minimized: { wanted |= sdl.SDL_WINDOW_MINIMIZED; };
        case .fullscreen: { wanted |= sdl.SDL_WINDOW_FULLSCREEN; };
        case .windowed: {};
    }
    let title := c_words(options.title, "window.open")!;
    let width := signed(options.size_points.x);
    let height := signed(options.size_points.y);
    let raw := present(sdl.SDL_CreateWindow(title, width, height, wanted), "window.open")!;
    view.raw = .some(raw);
    view.raw_id = sdl.SDL_GetWindowID(raw);
    if options.is_transparent {
        // SDL_ClaimWindowForGPUDevice refuses a window with the flag, and SDL takes it off none that is open.
        view.is_transparent = false;
        option_refused(
            options,
            "is_transparent",
            .unsupported(.{ operation = "window.open", reason = "SDL's GPU draws on no transparent window" }),
        );
    }
    if let .some(position) := options.position_points {
        option_apply(table, view, options, .position_points(position));
    }
    if let .some(size) := options.size_minimum_points {
        option_apply(table, view, options, .size_minimum_points(size));
    }
    if let .some(size) := options.size_maximum_points {
        option_apply(table, view, options, .size_maximum_points(size));
    }
    if options.icon.count > 0 {
        option_apply(table, view, options, .icon(options.icon));
    }
};

/// A window without one of its options is still the window.
const option_apply := fn(
    table: *mut window.Display,
    view: *mut window.Window,
    options: *window.Options,
    change: window.Change,
) {
    let name := meta.variant(change);
    if let .error(refusal) := window_change(table, view, change) {
        option_refused(options, f"{name}", refusal);
    }
};

const option_refused := fn(options: *window.Options, option: String, refusal: Error) {
    log.warn("a window opens without an option the system refuses", .{ name = options.name, option, refusal });
};

const window_close := fn(_: *mut window.Display, view: *mut window.Window) {
    if let .some(raw) := view.raw {
        sdl.SDL_DestroyWindow(raw);
    }
    view.raw = .none;
    view.raw_id = 0;
};

const mode_of := fn(raw: *mut sdl.SDL_Window) -> window.Mode {
    let state := sdl.SDL_GetWindowFlags(raw);
    return if (state & sdl.SDL_WINDOW_FULLSCREEN) != 0 {
        .fullscreen
    } else if (state & sdl.SDL_WINDOW_MINIMIZED) != 0 {
        .minimized
    } else if (state & sdl.SDL_WINDOW_MAXIMIZED) != 0 {
        .maximized
    } else {
        .windowed
    };
};

/// What SDL cannot say keeps its value.
const window_read := fn(_: *mut window.Display, view: *mut window.Window) {
    let .some(raw) := view.raw else {
        return;
    };
    let mut across: s32 = 0;
    let mut down: s32 = 0;
    if sdl.SDL_GetWindowSize(raw, &mut across, &mut down) {
        view.points = .{ unsigned(across), unsigned(down) };
    }
    if sdl.SDL_GetWindowSizeInPixels(raw, &mut across, &mut down) {
        view.pixels = .{ unsigned(across), unsigned(down) };
    }
    if sdl.SDL_GetWindowPosition(raw, &mut across, &mut down) {
        view.position_points = .{ across, down };
    }
    let density := f32.(sdl.SDL_GetWindowPixelDensity(raw));
    if density > 0.0 {
        view.density = density;
    }
    let scale := f32.(sdl.SDL_GetWindowDisplayScale(raw));
    if scale > 0.0 {
        view.scale = scale;
    }
    let mut safe := meta.zero(sdl.SDL_Rect);
    if sdl.SDL_GetWindowSafeArea(raw, &mut safe) {
        view.safe_area = .{
            convert.round_nearest(f32, safe.x),
            convert.round_nearest(f32, safe.y),
            convert.round_nearest(f32, safe.w),
            convert.round_nearest(f32, safe.h),
        } * view.density;
    }
    view.display = window.display_id(sdl.SDL_GetDisplayForWindow(raw));
    view.mode = mode_of(raw);
    let state := sdl.SDL_GetWindowFlags(raw);
    view.is_shown = (state & sdl.SDL_WINDOW_HIDDEN) == 0;
    view.is_occluded = (state & sdl.SDL_WINDOW_OCCLUDED) != 0;
    view.has_focus = (state & sdl.SDL_WINDOW_INPUT_FOCUS) != 0;
    let opacity := f32.(sdl.SDL_GetWindowOpacity(raw));
    if opacity >= 0.0 {
        view.opacity = opacity;
    }
};

const window_change := fn(
    table: *mut window.Display,
    view: *mut window.Window,
    change: window.Change,
) -> Result(void, Error) {
    let raw := view.raw.or_error(.unsupported(.{ operation = "window.change", reason = "it has no window of SDL's" }))!;
    let is_done := switch change {
        case .title(title): { sdl.SDL_SetWindowTitle(raw, c_words(title, "window.title")!) };
        case .size_points(size): {
            let is_sized := sdl.SDL_SetWindowSize(raw, signed(size.x), signed(size.y));
            geometry_told(table, "window.size")!;
            is_sized
        };
        case .position_points(position): {
            let is_moved := sdl.SDL_SetWindowPosition(raw, position.x, position.y);
            geometry_told(table, "window.position")!;
            is_moved
        };
        case .size_minimum_points(size): { sdl.SDL_SetWindowMinimumSize(raw, signed(size.x), signed(size.y)) };
        case .size_maximum_points(size): { sdl.SDL_SetWindowMaximumSize(raw, signed(size.x), signed(size.y)) };
        case .aspect(range): { sdl.SDL_SetWindowAspectRatio(raw, c_float.(range.x), c_float.(range.y)) };
        case .mode(mode): { mode_set(raw, mode) };
        case .shown(is_shown): { if is_shown { sdl.SDL_ShowWindow(raw) } else { sdl.SDL_HideWindow(raw) } };
        case .raised: { sdl.SDL_RaiseWindow(raw) };
        case .resizable(is_on): { sdl.SDL_SetWindowResizable(raw, is_on) };
        case .border(is_on): { sdl.SDL_SetWindowBordered(raw, is_on) };
        case .on_top(is_on): { sdl.SDL_SetWindowAlwaysOnTop(raw, is_on) };
        case .focusable(is_on): { sdl.SDL_SetWindowFocusable(raw, is_on) };
        case .opacity(opacity): { sdl.SDL_SetWindowOpacity(raw, c_float.(opacity)) };
        // The GPU module reads the window's field with the next frame.
        case .vertical_sync(_): { true };
        case .icon(bytes): {
            let picture := present(
                sdl.SDL_LoadSurface_IO(sdl.SDL_IOFromConstMem(bytes.start, bytes.count), true),
                "window.icon",
            )!;
            defer sdl.SDL_DestroySurface(picture);
            sdl.SDL_SetWindowIcon(raw, picture)
        };
        case .mouse_grabbed(is_on): { sdl.SDL_SetWindowMouseGrab(raw, is_on) };
        case .mouse_relative(is_on): { sdl.SDL_SetWindowRelativeMouseMode(raw, is_on) };
        case .flash(flash): {
            sdl.SDL_FlashWindow(
                raw,
                switch flash {
                    case .stop: { .SDL_FLASH_CANCEL };
                    case .briefly: { .SDL_FLASH_BRIEFLY };
                    case .until_focused: { .SDL_FLASH_UNTIL_FOCUSED };
                },
            )
        };
        case .region(region): {
            if region is .some(_) {
                sdl.SDL_SetWindowHitTest(raw, .some(c.callback(region_answer, context)), .some(view))
            } else {
                sdl.SDL_SetWindowHitTest(raw, .none, .none)
            }
        };
        case .settled: { sdl.SDL_SyncWindow(raw) };
        case .typing(kind): {
            if let .some(wanted) := kind { typing_start(raw, wanted)! } else { sdl.SDL_StopTextInput(raw) }
        };
        case .typing_area(pixels): {
            let points := pixels / view.density;
            let area := sdl.SDL_Rect.{
                x = convert.saturate(s32, points.x),
                y = convert.saturate(s32, points.y),
                w = convert.saturate(s32, points.z),
                h = convert.saturate(s32, points.w),
            };
            sdl.SDL_SetTextInputArea(raw, &area, 0)
        };
    };
    return succeeded(is_done, "window.change");
};

/// The wish has gone out; under Wayland nothing says whether the compositor will hear it.
const geometry_told := fn(table: *window.Display, operation: String) -> Result(void, Error) {
    if not table.capabilities.has_client_geometry {
        return .error(.unsupported(.{ operation, reason = "the compositor decides it" }));
    }
};

const mode_set := fn(raw: *mut sdl.SDL_Window, mode: window.Mode) -> b8 {
    if mode == .fullscreen {
        return sdl.SDL_SetWindowFullscreen(raw, true);
    }
    if mode_of(raw) == .fullscreen and not sdl.SDL_SetWindowFullscreen(raw, false) {
        return false;
    }
    return switch mode {
        case .maximized: { sdl.SDL_MaximizeWindow(raw) };
        case .minimized: { sdl.SDL_MinimizeWindow(raw) };
        case _: { sdl.SDL_RestoreWindow(raw) };
    };
};

const typing_start := fn(raw: *mut sdl.SDL_Window, kind: input.TextKind) -> Result(b8, Error) {
    let properties := sdl.SDL_CreateProperties();
    if properties == 0 {
        return .error(refused("window.typing"));
    }
    defer sdl.SDL_DestroyProperties(properties);
    let is_password := kind == .password;
    let shape: sdl.SDL_TextInputType = if is_password {
        .SDL_TEXTINPUT_TYPE_TEXT_PASSWORD_HIDDEN
    } else {
        .SDL_TEXTINPUT_TYPE_TEXT
    };
    let mut is_set := sdl.SDL_SetNumberProperty(
        properties,
        sdl.SDL_PROP_TEXTINPUT_TYPE_NUMBER,
        convert.exact(s64, meta.enum_value(shape)),
    );
    is_set = is_set and sdl.SDL_SetBooleanProperty(
        properties,
        sdl.SDL_PROP_TEXTINPUT_MULTILINE_BOOLEAN,
        kind == .multiline,
    );
    if is_password {
        // A password corrected or remembered by the keyboard has left the program.
        is_set = is_set and sdl.SDL_SetBooleanProperty(properties, sdl.SDL_PROP_TEXTINPUT_AUTOCORRECT_BOOLEAN, false);
        is_set = is_set and sdl.SDL_SetNumberProperty(
            properties,
            sdl.SDL_PROP_TEXTINPUT_CAPITALIZATION_NUMBER,
            convert.exact(s64, meta.enum_value(sdl.SDL_Capitalization.SDL_CAPITALIZE_NONE)),
        );
    }
    return is_set and sdl.SDL_StartTextInputWithProperties(raw, properties);
};

@c_export("nya_window_region")
const region_answer := fn(
    _: *mut sdl.SDL_Window,
    at: *sdl.SDL_Point,
    view: *mut window.Window,
) -> sdl.SDL_HitTestResult {
    let .some(region) := view.region else {
        return .SDL_HITTEST_NORMAL;
    };
    return switch region(view, .{ at.x, at.y }) {
        case .normal: { .SDL_HITTEST_NORMAL };
        case .draggable: { .SDL_HITTEST_DRAGGABLE };
        case .resize_top_left: { .SDL_HITTEST_RESIZE_TOPLEFT };
        case .resize_top: { .SDL_HITTEST_RESIZE_TOP };
        case .resize_top_right: { .SDL_HITTEST_RESIZE_TOPRIGHT };
        case .resize_right: { .SDL_HITTEST_RESIZE_RIGHT };
        case .resize_bottom_right: { .SDL_HITTEST_RESIZE_BOTTOMRIGHT };
        case .resize_bottom: { .SDL_HITTEST_RESIZE_BOTTOM };
        case .resize_bottom_left: { .SDL_HITTEST_RESIZE_BOTTOMLEFT };
        case .resize_left: { .SDL_HITTEST_RESIZE_LEFT };
    };
};

// Displays.

const screens_read := fn(_: *mut window.Display, memory: *mut arena.Arena) -> Result(Slice(*window.Screen), Error) {
    let no_memory := Error.failed(.{ operation = "display.screens", reason = "no memory" });
    let mut count: s32 = 0;
    let start := present(sdl.SDL_GetDisplays(&mut count), "display.screens")!;
    defer sdl.SDL_free(start);
    let found := Slice(*sdl.SDL_DisplayID).{ start, count = convert.exact(u64, count) };
    let screens := memory.push_uninitialized(window.Screen, found.count).map_error(fn[no_memory](_) no_memory)!;
    for index in 0 .. found.count {
        let id := found[index];
        let mut bounds := meta.zero(sdl.SDL_Rect);
        succeeded(sdl.SDL_GetDisplayBounds(id, &mut bounds), "display.screens")!;
        let mut usable := bounds;
        // A display whose bars are unknown is taken to have none.
        if not sdl.SDL_GetDisplayUsableBounds(id, &mut usable) {
            usable = bounds;
        }
        let name := if let .some(words) := sdl.SDL_GetDisplayName(id) { text.from_c(words).or("") } else { "" };
        let (density, refresh_rate): (f32, f32) = if let .some(mode) := sdl.SDL_GetCurrentDisplayMode(id) {
            (f32.(mode.pixel_density), f32.(mode.refresh_rate))
        } else {
            (1.0, 0.0)
        };
        screens[index] = .{
            id = window.display_id(id),
            name = arena.print(memory, name).map_error(fn[no_memory](_) no_memory)!,
            bounds = .{ bounds.x, bounds.y, bounds.w, bounds.h },
            usable = .{ usable.x, usable.y, usable.w, usable.h },
            density,
            refresh_rate,
        };
    }
    return screens;
};

// The cursor.

const cursor_show := fn(_: *mut window.Display, cursor: window.Cursor) -> Result(void, Error) {
    if cursor is .hidden {
        return succeeded(sdl.SDL_HideCursor(), "cursor.set");
    }
    let made := &mut context.sdl;
    if let .image(image) := cursor {
        // SDL takes the pixels as its own to write, so it gets its own.
        let .value(pixels) := context.temporary.copy(image.pixels) else {
            return .error(.failed(.{ operation = "cursor.set", reason = "no memory" }));
        };
        let surface := present(
            sdl.SDL_CreateSurfaceFrom(
                signed(image.size.x),
                signed(image.size.y),
                .SDL_PIXELFORMAT_ABGR8888,
                pixels.start,
                signed(image.size.x) * 4,
            ),
            "cursor.set",
        )!;
        defer sdl.SDL_DestroySurface(surface);
        let raw := present(
            sdl.SDL_CreateColorCursor(surface, signed(image.hot_spot.x), signed(image.hot_spot.y)),
            "cursor.set",
        )!;
        defer(.error) sdl.SDL_DestroyCursor(raw);
        succeeded(sdl.SDL_SetCursor(raw), "cursor.set")!;
        // Only now, since the one shown must not be destroyed.
        if let .some(before) := made.image {
            sdl.SDL_DestroyCursor(before);
        }
        made.image = .some(raw);
    } else {
        let slot := &mut made.cursors[meta.enum_value(meta.variant(cursor))];
        if *slot is .none {
            *slot = .some(present(sdl.SDL_CreateSystemCursor(shape_of(cursor)), "cursor.set")!);
        }
        succeeded(sdl.SDL_SetCursor(*slot), "cursor.set")!;
    }
    return succeeded(sdl.SDL_ShowCursor(), "cursor.set");
};

const shape_of := fn(cursor: window.Cursor) -> sdl.SDL_SystemCursor {
    return switch cursor {
        case .text: { .SDL_SYSTEM_CURSOR_TEXT };
        case .pointer: { .SDL_SYSTEM_CURSOR_POINTER };
        case .crosshair: { .SDL_SYSTEM_CURSOR_CROSSHAIR };
        case .move: { .SDL_SYSTEM_CURSOR_MOVE };
        case .resize_horizontal: { .SDL_SYSTEM_CURSOR_EW_RESIZE };
        case .resize_vertical: { .SDL_SYSTEM_CURSOR_NS_RESIZE };
        case .resize_falling: { .SDL_SYSTEM_CURSOR_NWSE_RESIZE };
        case .resize_rising: { .SDL_SYSTEM_CURSOR_NESW_RESIZE };
        case .refused: { .SDL_SYSTEM_CURSOR_NOT_ALLOWED };
        case .busy: { .SDL_SYSTEM_CURSOR_WAIT };
        case .arrow, .hidden, .image(_): { .SDL_SYSTEM_CURSOR_DEFAULT };
    };
};

// The clipboard.

const clipboard_types := fn(_: *mut window.Display, memory: *mut arena.Arena) -> Result(Slice(*String), Error) {
    let no_memory := Error.failed(.{ operation = "clipboard.types", reason = "no memory" });
    let mut count: u64 = 0;
    let .some(start) := sdl.SDL_GetClipboardMimeTypes(&mut count) else {
        return .{};
    };
    defer sdl.SDL_free(start);
    let found := Slice(*?*u8).{ start, count };
    let types := memory.push_uninitialized(String, count).map_error(fn[no_memory](_) no_memory)!;
    for index in 0 .. count {
        let name := if let .some(words) := found[index] { text.from_c(words).or("") } else { "" };
        types[index] = arena.print(memory, name).map_error(fn[no_memory](_) no_memory)!;
    }
    return types;
};

const clipboard_read := fn(
    _: *mut window.Display,
    mime_type: String,
    memory: *mut arena.Arena,
) -> Result(?Slice(*u8), Error) {
    let name := c_words(mime_type, "clipboard.read")!;
    if not sdl.SDL_HasClipboardData(name) {
        return .none;
    }
    let mut count: u64 = 0;
    let start := present(sdl.SDL_GetClipboardData(name, &mut count), "clipboard.read")!;
    defer sdl.SDL_free(start);
    let bytes := Slice(*u8).{ start, count };
    let .value(copied) := memory.copy(bytes) else {
        return .error(.failed(.{ operation = "clipboard.read", reason = "no memory" }));
    };
    return .some(copied);
};

/// What is on offer, in memory of its own: SDL asks for it whenever another program pastes, and says when it is done.
const Offer := struct { memory: arena.Arena; items: Slice(*window.ClipboardItem); };

const OFFER_BYTES_MAX: u64 = 268435456;

/// The items in an arena that the offer itself lies in, so that ending it frees all of it.
const offer_make := fn(items: Slice(*window.ClipboardItem)) -> Result(*mut Offer, Error) {
    let no_memory := Error.failed(.{ operation = "clipboard.write", reason = "no memory" });
    let mut memory := arena.Arena.create(.{ name = "clipboard", capacity_bytes = OFFER_BYTES_MAX }).map_error(
        fn[no_memory](_) no_memory,
    )!;
    defer(.error) memory.destroy();
    let copied := window.clipboard_copy(items, &mut memory)!;
    let offer := memory.push_uninitialized(Offer, 1).map_error(fn[no_memory](_) no_memory)!;
    // The last push came before, so the copy of the arena in the offer knows of everything in it.
    offer[0] = .{ memory, items = copied };
    return offer.start;
};

const clipboard_write := fn(_: *mut window.Display, items: Slice(*window.ClipboardItem)) -> Result(void, Error) {
    if items.count == 0 {
        return succeeded(sdl.SDL_ClearClipboardData(), "clipboard.write");
    }
    let mut names: ?*u8[window.CLIPBOARD_ITEMS_MAX] = .{};
    for index in 0 .. items.count {
        names[index] = .some(c_words(items[index].mime_type, "clipboard.write")!);
    }
    let offer := offer_make(items)!;
    // From here on the offer is SDL's, whatever it answers: it keeps the callbacks before it can fail, and calls
    // `offer_end` in this call, with the next offer or as it quits.
    let is_offered := sdl.SDL_SetClipboardData(
        c.callback(offer_read, context),
        c.callback(offer_end, context),
        offer,
        &names[0],
        items.count,
    );
    return succeeded(is_offered, "clipboard.write");
};

@c_export("nya_clipboard_offer_read")
const offer_read := fn(offer: *mut Offer, mime_type: ?*u8, count: *mut u64) -> ?*u8 {
    *count = 0;
    let .some(wanted) := mime_type else {
        return .none;
    };
    for item in offer.items {
        if text.from_c(wanted).or("") == item.mime_type {
            *count = item.bytes.count;
            return .some(item.bytes.start);
        }
    }
    return .none;
};

@c_export("nya_clipboard_offer_end")
const offer_end := fn(offer: *mut Offer) {
    // Out of itself first, for the offer lies in what it frees.
    let mut memory := offer.memory;
    memory.destroy();
};

// Gamepads.

const pads_start := fn() {
    context.sdl.has_pads = true;
    _ = sdl.SDL_SetHint(sdl.SDL_HINT_JOYSTICK_ALLOW_BACKGROUND_EVENTS, "1");
    let is_started := @trace("gamepad.start") { sdl.SDL_InitSubSystem(sdl.SDL_INIT_GAMEPAD) };
    if not is_started {
        log.warn("gamepads are not heard", .{ reason = sdl_reason() });
    }
};

const pad_open := fn(id: u32) -> ?input.GamepadInformation {
    let slots := &mut context.sdl.pads;
    let mut free: ?u64 = .none;
    for index in 0 .. slots.count {
        if let .some(pad) := slots[index] {
            if pad.id == id {
                return .none;
            }
        } else if free is .none {
            free = .some(index);
        }
    }
    let .some(position) := free else {
        log.warn("a gamepad is left out: too many are connected", .{ id, gamepads_max = input.GAMEPADS_MAX });
        return .none;
    };
    let .some(raw) := sdl.SDL_OpenGamepad(id) else {
        log.warn("a gamepad did not open", .{ id, reason = sdl_reason() });
        return .none;
    };
    slots[position] = .some(.{ id, raw });
    let name := if let .some(words) := sdl.SDL_GetGamepadName(raw) { text.from_c(words).or("") } else { "" };
    let kind := kind_of(raw, name);
    let has_rumble := sdl.SDL_GetBooleanProperty(
        sdl.SDL_GetGamepadProperties(raw),
        sdl.SDL_PROP_GAMEPAD_CAP_RUMBLE_BOOLEAN,
        false,
    );
    log.info("gamepad connected", .{ id, name, kind, has_rumble });
    return .some(.{ name, kind, has_rumble, identity = identity_of(raw, id) });
};

/// Its serial number, which it has over a cable and over the air, or else its model. Hashed, for a recording holds it.
const identity_of := fn(raw: *mut sdl.SDL_Gamepad, id: u32) -> u64 {
    let mut hasher := hash.Hasher.create(0);
    let serial := if let .some(words) := sdl.SDL_GetGamepadSerial(raw) { text.from_c(words).or("") } else { "" };
    if serial.count > 0 {
        hasher.write(serial.bytes());
    } else {
        let model := sdl.SDL_GetGamepadGUIDForID(id);
        hasher.write(model.data[..]);
    }
    // 0 is for one that nothing tells apart.
    return math.max(hasher.finish(), 1);
};

const kind_of := fn(raw: *mut sdl.SDL_Gamepad, name: String) -> input.GamepadKind {
    // SDL calls Valve's own pad a standard one.
    if text.contains(name, "Steam Deck") {
        return .steam_deck;
    }
    return switch sdl.SDL_GetGamepadType(raw) {
        case .SDL_GAMEPAD_TYPE_XBOX360, .SDL_GAMEPAD_TYPE_XBOXONE: { .xbox };
        case .SDL_GAMEPAD_TYPE_PS3, .SDL_GAMEPAD_TYPE_PS4, .SDL_GAMEPAD_TYPE_PS5: { .playstation };
        case .SDL_GAMEPAD_TYPE_NINTENDO_SWITCH_PRO,
            .SDL_GAMEPAD_TYPE_NINTENDO_SWITCH_JOYCON_LEFT,
            .SDL_GAMEPAD_TYPE_NINTENDO_SWITCH_JOYCON_RIGHT,
            .SDL_GAMEPAD_TYPE_NINTENDO_SWITCH_JOYCON_PAIR: { .nintendo };
        case _: { .unknown };
    };
};

const pad_close := fn(raw: *mut sdl.SDL_Gamepad) {
    // Otherwise some shake on.
    _ = sdl.SDL_RumbleGamepad(raw, 0, 0, 0);
    sdl.SDL_CloseGamepad(raw);
};

const pad_find := fn(id: u32) -> ?*mut ?Pad {
    for slot in &mut context.sdl.pads {
        if let .some(pad) := *slot and pad.id == id {
            return .some(slot);
        }
    }
    return .none;
};

const pad_rumble := fn(
    _: *mut window.Display,
    wanted: input.GamepadId,
    low: f32,
    high: f32,
    milliseconds: u32,
) -> Result(void, Error) {
    let .some(slot) := pad_find(u32.(wanted)) else {
        return .error(.failed(.{ operation = "gamepad.rumble", reason = "the gamepad is gone" }));
    };
    let .some(pad) := *slot else {
        unreachable;
    };
    return succeeded(sdl.SDL_RumbleGamepad(pad.raw, strength(low), strength(high), milliseconds), "gamepad.rumble");
};

const strength := fn(share: f32) -> u16 {
    return convert.saturate(u16, share * 65535.0);
};

const button_of := fn(button: sdl.SDL_GamepadButton) -> ?input.Button {
    return switch button {
        case .SDL_GAMEPAD_BUTTON_SOUTH: { .some(.south) };
        case .SDL_GAMEPAD_BUTTON_EAST: { .some(.east) };
        case .SDL_GAMEPAD_BUTTON_WEST: { .some(.west) };
        case .SDL_GAMEPAD_BUTTON_NORTH: { .some(.north) };
        case .SDL_GAMEPAD_BUTTON_BACK: { .some(.back) };
        case .SDL_GAMEPAD_BUTTON_GUIDE: { .some(.guide) };
        case .SDL_GAMEPAD_BUTTON_START: { .some(.start) };
        case .SDL_GAMEPAD_BUTTON_LEFT_STICK: { .some(.left_stick) };
        case .SDL_GAMEPAD_BUTTON_RIGHT_STICK: { .some(.right_stick) };
        case .SDL_GAMEPAD_BUTTON_LEFT_SHOULDER: { .some(.left_shoulder) };
        case .SDL_GAMEPAD_BUTTON_RIGHT_SHOULDER: { .some(.right_shoulder) };
        case .SDL_GAMEPAD_BUTTON_DPAD_UP: { .some(.pad_up) };
        case .SDL_GAMEPAD_BUTTON_DPAD_DOWN: { .some(.pad_down) };
        case .SDL_GAMEPAD_BUTTON_DPAD_LEFT: { .some(.pad_left) };
        case .SDL_GAMEPAD_BUTTON_DPAD_RIGHT: { .some(.pad_right) };
        case _: { .none };
    };
};

const axis_of := fn(axis: sdl.SDL_GamepadAxis) -> ?input.Axis {
    return switch axis {
        case .SDL_GAMEPAD_AXIS_LEFTX: { .some(.left_x) };
        case .SDL_GAMEPAD_AXIS_LEFTY: { .some(.left_y) };
        case .SDL_GAMEPAD_AXIS_RIGHTX: { .some(.right_x) };
        case .SDL_GAMEPAD_AXIS_RIGHTY: { .some(.right_y) };
        case .SDL_GAMEPAD_AXIS_LEFT_TRIGGER: { .some(.left_trigger) };
        case .SDL_GAMEPAD_AXIS_RIGHT_TRIGGER: { .some(.right_trigger) };
        case _: { .none };
    };
};

// Events.

/// SDL declares the type of an event as an integer, which every event starts with.
const event_type_of := fn(happened: *sdl.SDL_Event) -> ?sdl.SDL_EventType {
    return sdl.SDL_EventType.from_value(meta.c_union_read(sdl.Uint32, *happened));
};

/// Runs inside SDL, whatever the loop is doing. A window being dragged by its edge holds the loop on some systems, so a
/// frame is drawn from here, and a platform about to stop the program gives it no later chance to save.
@c_export("nya_event_watch")
const event_watch := fn(_: ?*mut u8, happened: *mut sdl.SDL_Event) -> b8 {
    let .some(kind) := event_type_of(happened) else { return true; };
    switch kind {
        case .SDL_EVENT_WINDOW_EXPOSED: {
            // 1 is SDL's own word for one sent while the window is dragged.
            if meta.c_union_read(sdl.SDL_WindowEvent, *happened).data1 == 1 {
                app.frame_nested();
            }
        };
        case .SDL_EVENT_WILL_ENTER_BACKGROUND, .SDL_EVENT_TERMINATING: { app.suspending(); };
        case .SDL_EVENT_DID_ENTER_FOREGROUND: { app.resumed(); };
        case _: {};
    }
    return true;
};

const event_next := fn(table: *mut window.Display) -> ?event.Event {
    let made := &mut context.sdl;
    let mut happened := meta.zero(sdl.SDL_Event);
    // What is left past the budget waits in SDL's queue for the next frame, so a burst does not make the frame that
    // meets it longer than the one before.
    while made.taken < EVENTS_PER_DRAIN and sdl.SDL_PollEvent(&mut happened) limit none {
        made.taken += 1;
        let .some(first) := event_translate(table, &happened) else {
            continue;
        };
        let mut translated := first;
        event_coalesce(table, &mut translated);
        return .some(translated);
    }
    made.taken = 0;
    made.drains += 1;
    if made.drains >= 2 and not made.has_pads {
        pads_start();
    }
    return .none;
};

/// Folds the events that come next and are of the same stream into `happened`: a burst of motion of one mouse becomes
/// one event with the last position and the whole way moved, and of one axis one with the last value. Only the very
/// next event in the queue is taken, so nothing moves past a click or a key.
const event_coalesce := fn(table: *mut window.Display, happened: *mut event.Event) {
    let made := &mut context.sdl;
    while made.taken < EVENTS_PER_DRAIN limit iterations EVENTS_PER_DRAIN {
        let mut next := meta.zero(sdl.SDL_Event);
        if sdl.SDL_PeepEvents(&mut next, 1, .SDL_PEEKEVENT, 0, 65535) != 1 {
            return;
        }
        let kind := meta.c_union_read(sdl.SDL_EventType, next);
        if kind != .SDL_EVENT_MOUSE_MOTION and kind != .SDL_EVENT_GAMEPAD_AXIS_MOTION {
            return;
        }
        let .some(later) := event_translate(table, &next) else {
            return;
        };
        if not event_merge(happened, &later) {
            return;
        }
        _ = sdl.SDL_PeepEvents(&mut next, 1, .SDL_GETEVENT, 0, 65535);
        made.taken += 1;
    }
};

/// Whether `later` says what `into` says, further on, and `into` now holds both.
const event_merge := fn(into: *mut event.Event, later: *event.Event) -> b8 {
    if into.window != later.window or into.source != later.source {
        return false;
    }
    if let .mouse_moved(first) := into.kind and let .mouse_moved(second) := later.kind {
        into.kind = .mouse_moved(.{ position = second.position, delta = first.delta + second.delta });
        return true;
    }
    if let .gamepad_axis(first) := into.kind and let .gamepad_axis(second) := later.kind and first.axis == second.axis {
        into.kind = .gamepad_axis(second);
        return true;
    }
    return false;
};

/// The most events one drain takes, of all the frame's, before the rest waits for the next frame.
const EVENTS_PER_DRAIN: u64 = 4096;

const view_find := fn(id: sdl.SDL_WindowID) -> ?*mut window.Window {
    return window.find_by_raw_id(id);
};

/// In pixels of the window, for SDL tells points.
const place_in := fn(view: ?*mut window.Window, x: c_float, y: c_float) -> f32x2 {
    let density := if let .some(found) := view { found.density } else { 1.0 };
    return .{ f32.(x) * density, f32.(y) * density };
};

const handle_of := fn(view: ?*mut window.Window) -> ?window.Handle {
    return if let .some(found) := view { .some(found.handle) } else { .none };
};

/// SDL's own words, copied, since they go with SDL's next event.
const words_copy := fn(words: ?*u8) -> String {
    let .some(start) := words else {
        return "";
    };
    let .value(spelled) := text.from_c(start) else {
        log.warn("an event's text is not UTF-8 and is dropped", .{});
        return "";
    };
    return arena.print(context.temporary, spelled).or("");
};

/// How many bytes the first `wanted` characters of `words` take, all of them where it has fewer, and none for the -1
/// SDL says where it does not know. On Windows it counts in UTF-16, where some characters are two.
const bytes_of_characters := fn(words: String, wanted: s32) -> u32 {
    let is_utf16 := context.environment.platform.os == .windows;
    let mut left := unsigned(wanted);
    let mut bytes: u64 = 0;
    for character in words {
        if left == 0 {
            break;
        }
        left = math.subtract_saturate(left, if is_utf16 and character.value() > 0xFFFF { 2 } else { 1 });
        bytes += text.encode(character).count;
    }
    return convert.saturate(u32, bytes);
};

const mouse_source := fn(id: sdl.SDL_MouseID) -> ?input.Source {
    // A finger that SDL also tells as a mouse counts as the finger's.
    return if id == sdl.SDL_TOUCH_MOUSEID {
        .some(.{ device = .touch })
    } else {
        .some(.{ device = .mouse, id })
    };
};

const modifiers_of := fn(held: sdl.SDL_Keymod) -> input.Modifiers {
    let mut modifiers := input.Modifiers.{};
    if (held & sdl.SDL_KMOD_LSHIFT) != 0 { modifiers |= .{ .left_shift }; }
    if (held & sdl.SDL_KMOD_RSHIFT) != 0 { modifiers |= .{ .right_shift }; }
    if (held & sdl.SDL_KMOD_LCTRL) != 0 { modifiers |= .{ .left_control }; }
    if (held & sdl.SDL_KMOD_RCTRL) != 0 { modifiers |= .{ .right_control }; }
    if (held & sdl.SDL_KMOD_LALT) != 0 { modifiers |= .{ .left_alt }; }
    if (held & sdl.SDL_KMOD_RALT) != 0 { modifiers |= .{ .right_alt }; }
    if (held & sdl.SDL_KMOD_LGUI) != 0 { modifiers |= .{ .left_super }; }
    if (held & sdl.SDL_KMOD_RGUI) != 0 { modifiers |= .{ .right_super }; }
    if (held & sdl.SDL_KMOD_NUM) != 0 { modifiers |= .{ .number_lock }; }
    if (held & sdl.SDL_KMOD_CAPS) != 0 { modifiers |= .{ .caps_lock }; }
    if (held & sdl.SDL_KMOD_MODE) != 0 { modifiers |= .{ .alt_graph }; }
    if (held & sdl.SDL_KMOD_SCROLL) != 0 { modifiers |= .{ .scroll_lock }; }
    return modifiers;
};

/// `.none` for what the engine has no word for: a joystick's own, a sensor's, a camera's.
const event_translate := fn(table: *mut window.Display, happened: *sdl.SDL_Event) -> ?event.Event {
    let .some(kind) := event_type_of(happened) else { return .none; };
    return switch kind {
        case .SDL_EVENT_QUIT: { .some(.{ kind = .quit_requested }) };
        case .SDL_EVENT_LOW_MEMORY: { .some(.{ kind = .memory_low }) };
        case .SDL_EVENT_CLIPBOARD_UPDATE: { .some(.{ kind = .clipboard_changed }) };
        case .SDL_EVENT_KEYMAP_CHANGED: { .some(.{ kind = .keymap_changed }) };
        case .SDL_EVENT_SYSTEM_THEME_CHANGED: {
            table.capabilities.is_theme_light = theme_read();
            .some(.{ kind = .theme_changed })
        };
        case .SDL_EVENT_DISPLAY_ADDED,
            .SDL_EVENT_DISPLAY_REMOVED,
            .SDL_EVENT_DISPLAY_MOVED,
            .SDL_EVENT_DISPLAY_ORIENTATION,
            .SDL_EVENT_DISPLAY_CONTENT_SCALE_CHANGED,
            .SDL_EVENT_DISPLAY_CURRENT_MODE_CHANGED,
            .SDL_EVENT_DISPLAY_DESKTOP_MODE_CHANGED: {
                let id := window.display_id(meta.c_union_read(sdl.SDL_DisplayEvent, *happened).displayID);
                .some(
                    .{
                        kind = switch kind {
                            case .SDL_EVENT_DISPLAY_ADDED: { .display_added(id) };
                            case .SDL_EVENT_DISPLAY_REMOVED: { .display_removed(id) };
                            case _: { .display_changed(id) };
                        },
                    },
                )
            };
        case .SDL_EVENT_KEY_DOWN, .SDL_EVENT_KEY_UP: {
            let key := meta.c_union_read(sdl.SDL_KeyboardEvent, *happened);
            let place := input.key_of_place(meta.enum_value(key.scancode));
            let stroke := event.Key.{
                key = input.key_of_symbol(key.key),
                place,
                symbol = key.key,
                modifiers = modifiers_of(key.mod),
                is_repeat = key.repeat,
            };
            .some(
                .{
                    kind = if key.down { .key_down(stroke) } else { .key_up(stroke) },
                    window = handle_of(view_find(key.windowID)),
                    source = .some(.{ device = .keyboard, id = key.which }),
                },
            )
        };
        case .SDL_EVENT_TEXT_INPUT: {
            let typed := meta.c_union_read(sdl.SDL_TextInputEvent, *happened);
            .some(.{ kind = .text_typed(words_copy(typed.text)), window = handle_of(view_find(typed.windowID)) })
        };
        case .SDL_EVENT_TEXT_EDITING: {
            let edited := meta.c_union_read(sdl.SDL_TextEditingEvent, *happened);
            let words := words_copy(edited.text);
            let start := bytes_of_characters(words, edited.start);
            .some(
                .{
                    kind = .text_composed(
                        .{ text = words, start, count = bytes_of_characters(words[start..], edited.length) },
                    ),
                    window = handle_of(view_find(edited.windowID)),
                },
            )
        };
        case .SDL_EVENT_MOUSE_MOTION: {
            let moved := meta.c_union_read(sdl.SDL_MouseMotionEvent, *happened);
            let view := view_find(moved.windowID);
            .some(
                .{
                    kind = .mouse_moved(
                        .{
                            position = place_in(view, moved.x, moved.y),
                            delta = place_in(view, moved.xrel, moved.yrel),
                        },
                    ),
                    window = handle_of(view),
                    source = mouse_source(moved.which),
                },
            )
        };
        case .SDL_EVENT_MOUSE_BUTTON_DOWN, .SDL_EVENT_MOUSE_BUTTON_UP: {
            let button := meta.c_union_read(sdl.SDL_MouseButtonEvent, *happened);
            let view := view_find(button.windowID);
            let named: ?input.MouseButton = switch button.button {
                case sdl.SDL_BUTTON_LEFT: { .some(.left) };
                case sdl.SDL_BUTTON_MIDDLE: { .some(.middle) };
                case sdl.SDL_BUTTON_RIGHT: { .some(.right) };
                case sdl.SDL_BUTTON_X1: { .some(.back) };
                case sdl.SDL_BUTTON_X2: { .some(.forward) };
                case _: { .none };
            };
            let press := event.Press.{
                button = named?,
                position = place_in(view, button.x, button.y),
                clicks = button.clicks,
            };
            .some(
                .{
                    kind = if button.down { .mouse_down(press) } else { .mouse_up(press) },
                    window = handle_of(view),
                    source = mouse_source(button.which),
                },
            )
        };
        case .SDL_EVENT_MOUSE_WHEEL: {
            let wheel := meta.c_union_read(sdl.SDL_MouseWheelEvent, *happened);
            let view := view_find(wheel.windowID);
            let is_flipped := wheel.direction == .SDL_MOUSEWHEEL_FLIPPED;
            let turn: s32 = if is_flipped { -1 } else { 1 };
            .some(
                .{
                    kind = .mouse_wheel(
                        .{
                            amount = f32x2.{ f32.(wheel.x), f32.(wheel.y) } * convert.round_nearest(f32, turn),
                            steps = .{ wheel.integer_x * turn, wheel.integer_y * turn },
                            position = place_in(view, wheel.mouse_x, wheel.mouse_y),
                            is_flipped,
                        },
                    ),
                    window = handle_of(view),
                    source = mouse_source(wheel.which),
                },
            )
        };
        case .SDL_EVENT_FINGER_DOWN, .SDL_EVENT_FINGER_MOTION, .SDL_EVENT_FINGER_UP, .SDL_EVENT_FINGER_CANCELED: {
            let touch := meta.c_union_read(sdl.SDL_TouchFingerEvent, *happened);
            let view := view_find(touch.windowID)?;
            let size := f32x2.{ convert.round_nearest(f32, view.pixels.x), convert.round_nearest(f32, view.pixels.y) };
            // SDL tells shares of the window here and points everywhere else.
            let finger := event.Finger.{
                finger = touch.fingerID,
                position = size * f32x2.{ f32.(touch.x), f32.(touch.y) },
                delta = size * f32x2.{ f32.(touch.dx), f32.(touch.dy) },
                window_size = size,
                pressure = f32.(touch.pressure),
            };
            .some(
                .{
                    kind = switch kind {
                        case .SDL_EVENT_FINGER_DOWN: { .finger_down(finger) };
                        case .SDL_EVENT_FINGER_MOTION: { .finger_moved(finger) };
                        case .SDL_EVENT_FINGER_UP: { .finger_up(finger) };
                        case _: { .finger_cancelled(finger) };
                    },
                    window = .some(view.handle),
                    source = .some(.{ device = .touch, id = convert.truncate(u32, touch.touchID) }),
                },
            )
        };
        case .SDL_EVENT_GAMEPAD_ADDED: {
            let id := meta.c_union_read(sdl.SDL_GamepadDeviceEvent, *happened).which;
            .some(.{ kind = .gamepad_added(pad_open(id)?), source = .some(.{ device = .gamepad, id }) })
        };
        case .SDL_EVENT_GAMEPAD_REMOVED: {
            let id := meta.c_union_read(sdl.SDL_GamepadDeviceEvent, *happened).which;
            let slot := pad_find(id)?;
            pad_close((*slot)?.raw);
            *slot = .none;
            log.info("gamepad gone", .{ id });
            .some(.{ kind = .gamepad_removed, source = .some(.{ device = .gamepad, id }) })
        };
        case .SDL_EVENT_GAMEPAD_BUTTON_DOWN, .SDL_EVENT_GAMEPAD_BUTTON_UP: {
            let pressed := meta.c_union_read(sdl.SDL_GamepadButtonEvent, *happened);
            let button := button_of(sdl.SDL_GamepadButton.from_value(pressed.button)?)?;
            .some(
                .{
                    kind = if pressed.down { .gamepad_down(button) } else { .gamepad_up(button) },
                    source = .some(.{ device = .gamepad, id = pressed.which }),
                },
            )
        };
        case .SDL_EVENT_GAMEPAD_AXIS_MOTION: {
            let moved := meta.c_union_read(sdl.SDL_GamepadAxisEvent, *happened);
            let axis := axis_of(sdl.SDL_GamepadAxis.from_value(moved.axis)?)?;
            // The two ends lie -32768 and 32767 from the middle.
            let reach: f32 = if moved.value < 0 { 32768.0 } else { 32767.0 };
            .some(
                .{
                    kind = .gamepad_axis(.{ axis, value = convert.exact(f32, moved.value) / reach }),
                    source = .some(.{ device = .gamepad, id = moved.which }),
                },
            )
        };
        case .SDL_EVENT_DROP_BEGIN,
            .SDL_EVENT_DROP_POSITION,
            .SDL_EVENT_DROP_FILE,
            .SDL_EVENT_DROP_TEXT,
            .SDL_EVENT_DROP_COMPLETE: {
                let dropped := meta.c_union_read(sdl.SDL_DropEvent, *happened);
                let view := view_find(dropped.windowID);
                let position := place_in(view, dropped.x, dropped.y);
                .some(
                    .{
                        kind = switch kind {
                            case .SDL_EVENT_DROP_BEGIN: { .drop_began };
                            case .SDL_EVENT_DROP_POSITION: { .drop_moved(position) };
                            case .SDL_EVENT_DROP_FILE: { .drop_file(.{ value = words_copy(dropped.data), position }) };
                            case .SDL_EVENT_DROP_TEXT: { .drop_text(.{ value = words_copy(dropped.data), position }) };
                            case _: { .drop_ended };
                        },
                        window = handle_of(view),
                    },
                )
            };
        case _: { window_event_translate(kind, happened) };
    };
};

const window_event_translate := fn(kind: sdl.SDL_EventType, happened: *sdl.SDL_Event) -> ?event.Event {
    let told := meta.c_union_read(sdl.SDL_WindowEvent, *happened);
    let named: ?event.Kind = switch kind {
        case .SDL_EVENT_WINDOW_CLOSE_REQUESTED: { .some(.window_close_requested) };
        case .SDL_EVENT_WINDOW_SHOWN: { .some(.window_shown) };
        case .SDL_EVENT_WINDOW_HIDDEN: { .some(.window_hidden) };
        case .SDL_EVENT_WINDOW_EXPOSED: { .some(.window_exposed) };
        case .SDL_EVENT_WINDOW_OCCLUDED: { .some(.window_occluded) };
        case .SDL_EVENT_WINDOW_MOVED: { .some(.window_moved(.{ told.data1, told.data2 })) };
        case .SDL_EVENT_WINDOW_RESIZED: { .some(.window_resized(.{ unsigned(told.data1), unsigned(told.data2) })) };
        case .SDL_EVENT_WINDOW_PIXEL_SIZE_CHANGED: {
            .some(.window_pixels_resized(.{ unsigned(told.data1), unsigned(told.data2) }))
        };
        case .SDL_EVENT_WINDOW_DISPLAY_CHANGED: { .some(.window_display_changed) };
        case .SDL_EVENT_WINDOW_SAFE_AREA_CHANGED: { .some(.window_safe_area_changed) };
        case .SDL_EVENT_WINDOW_HDR_STATE_CHANGED: { .some(.window_hdr_changed) };
        case .SDL_EVENT_WINDOW_FOCUS_GAINED: { .some(.window_focus_gained) };
        case .SDL_EVENT_WINDOW_FOCUS_LOST: { .some(.window_focus_lost) };
        case .SDL_EVENT_WINDOW_MOUSE_ENTER: { .some(.window_mouse_entered) };
        case .SDL_EVENT_WINDOW_MOUSE_LEAVE: { .some(.window_mouse_left) };
        case .SDL_EVENT_WINDOW_DISPLAY_SCALE_CHANGED,
            .SDL_EVENT_WINDOW_ENTER_FULLSCREEN,
            .SDL_EVENT_WINDOW_LEAVE_FULLSCREEN,
            .SDL_EVENT_WINDOW_MAXIMIZED,
            .SDL_EVENT_WINDOW_MINIMIZED,
            .SDL_EVENT_WINDOW_RESTORED: { .some(.window_mode_changed(.windowed)) };
        case _: { .none };
    };
    let read := named?;
    let view := view_find(told.windowID)?;
    let raw := view.raw?;
    return .some(
        .{
            // Restored may still be fullscreen, so what the window is now decides.
            kind = if kind == .SDL_EVENT_WINDOW_DISPLAY_SCALE_CHANGED {
                .window_scale_changed(f32.(sdl.SDL_GetWindowDisplayScale(raw)))
            } else if read is .window_mode_changed(_) {
                .window_mode_changed(mode_of(raw))
            } else {
                read
            },
            window = .some(view.handle),
        },
    );
};
