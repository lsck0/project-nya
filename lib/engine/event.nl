//! What happened: a key, a window's new size, a file dropped on it, a program's own value. An event is a value of one
//! union, `event.Kind`. It arrives from the display, `window.Display`, from the program's `send` or from another thread's
//! `Queue.send`, waits in one queue, and is delivered once a frame before the ticks. A handler is a tagged function:
//!
//! ```nya
//! #event.On.{ kind = .drop_file }
//! const level_dropped := fn(happened: *mut event.Event) {
//!     if let .drop_file(dropped) := happened.kind {
//!         level_open(dropped.value);
//!         happened.is_handled = true;
//!     }
//! };
//! ```
//!
//! The text an event carries is the queue's own copy and stands until the next delivery, so a handler that keeps it
//! copies it. What a handler sends is delivered with the next frame's events. Handlers of the arrival run inside `send`,
//! so there a handler may set off another: past `CHAIN_MAX` inside one another a `send` is refused, and the log names
//! them. So no frame can be kept busy for ever.
//!
//! A handler that keeps the program in a loop of its own, as a dialog does, may call `deliver` there. It delivers
//! the rest of the outer delivery and then what arrived since. The text of the event at hand stands until the handler
//! returns. A handler above order 0 that does so sets `is_handled`: the input state hears the event at hand only after
//! it, so a key let go in the loop would go down again.
scope event;

const app := scope "engine/app";
const arena := scope "std/arena";
const convert := scope "std/convert";
const error := scope "std/error";
const input := scope "engine/input";
const io := scope "std/io";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const serde := scope "std/serde";
const slice := scope "std/slice";
const storage := scope "std/memory";
const text := scope "std/text";
const thread := scope "std/thread";
const time := scope "std/time";
const window := scope "engine/window";

/// How many events wait at once. Past it `send` refuses, which is logged once a frame with how many were lost.
pub const WAITING_MAX: u64 = 16384;

/// The bytes one frame's events may take, their texts and values included.
const PAYLOAD_BYTES_MAX: u64 = 67108864;

/// How many more may wait of those that end something, so that a full queue loses no key's release.
const RELEASES_MAX: u64 = 1024;

/// Handlers inside one another.
pub const CHAIN_MAX: u64 = 16;

/// Deliveries inside one another, each with a room of its own for its events.
pub const DELIVERIES_MAX: u64 = 4;

pub const Event := struct {
    kind: Kind;
    /// The window it happened in, `.none` for one that is no window's.
    window: ?window.Handle = .none;
    /// The device it came from, `.none` for one that is no device's.
    source: ?input.Source = .none;
    /// `app.frame().began` of the frame it arrived in, so a session that is played again has the same.
    arrived: time.Duration = .{};
    /// A handler that sets it ends the delivery: no later handler and no input state sees the event.
    is_handled: b8 = false;
    /// The name of the handler that did.
    handled_by: String = "";
    /// Sent by another thread, so nobody has heard its arrival yet.
    is_foreign: b8 = false;
};

pub const Kind := union {
    // The program.
    started;
    /// The platform is about to suspend or stop the program: save now, nothing after this is certain.
    suspending;
    resumed;
    memory_low;
    quit_requested;
    clipboard_changed;
    theme_changed;
    keymap_changed;
    /// `engine/save` has written a file, whole. Its path below the save directory.
    save_written: String;

    // Points of a frame, delivered at arrival and never queued.
    frame_began;
    tick_began;
    tick_ended;
    draw_began;
    draw_ended;
    frame_ended;

    // Displays.
    display_added: window.DisplayId;
    display_removed: window.DisplayId;
    display_changed: window.DisplayId;

    // Windows. `window` names which.
    window_opened;
    window_close_requested;
    window_closed;
    window_shown;
    window_hidden;
    window_exposed;
    window_occluded;
    window_moved: s32x2;
    /// In points.
    window_resized: u32x2;
    /// In pixels.
    window_pixels_resized: u32x2;
    window_scale_changed: f32;
    window_display_changed;
    window_safe_area_changed;
    window_hdr_changed;
    window_mode_changed: window.Mode;
    window_focus_gained;
    window_focus_lost;
    window_mouse_entered;
    window_mouse_left;

    // Keyboard and text.
    key_down: Key;
    key_up: Key;
    text_typed: String;
    text_composed: Composition;

    // Mouse and touch. Positions are in pixels from the window's top left.
    mouse_moved: Motion;
    mouse_down: Press;
    mouse_up: Press;
    mouse_wheel: Wheel;
    finger_down: Finger;
    finger_moved: Finger;
    finger_up: Finger;
    /// The system took the gesture over, so there is no lift.
    finger_cancelled: Finger;

    // Gamepads. `source` names which.
    gamepad_added: input.GamepadInformation;
    gamepad_removed;
    gamepad_down: input.Button;
    gamepad_up: input.Button;
    /// The raw reading, -1 to 1, before any dead zone.
    gamepad_axis: Axis;

    // Something dragged onto a window.
    drop_began;
    drop_moved: f32x2;
    drop_file: Drop;
    drop_text: Drop;
    drop_ended;

    /// The program's own, from `send`.
    custom: Custom;
};

/// The names of the kinds, `.key_down`, which a handler states and a filter compares.
pub const Name := meta.Variant(Kind);

pub const Key := struct {
    /// What the key types on the person's layout: `.z` is where they find a Z.
    key: input.Key;
    /// Where the key is, as the US layout names the place: `.w` is above `.s` on every keyboard.
    place: input.Key;
    /// The character the key stands for, 0 where it has none. It tells keys apart that `input.Key` has no name for.
    symbol: u32 = 0;
    modifiers: input.Modifiers = .{};
    is_repeat: b8 = false;
};
pub const Composition := struct { text: String; start: u32; count: u32; };
pub const Motion := struct { position: f32x2; delta: f32x2; };
pub const Press := struct { button: input.MouseButton; position: f32x2; clicks: u8 = 1; };
/// `amount` is up and right positive, already turned round where the system scrolls the other way.
pub const Wheel := struct { amount: f32x2; steps: s32x2 = .{}; position: f32x2; is_flipped: b8 = false; };
pub const Finger := struct { finger: u64; position: f32x2; delta: f32x2; window_size: f32x2; pressure: f32 = 1.0; };
pub const Axis := struct { axis: input.Axis; value: f32; };
/// A file's path or the text.
pub const Drop := struct { value: String; position: f32x2; };

/// A value of the program's own type, copied into the queue.
pub const Custom := struct {
    value: meta.Any;
    /// Copies the value and what it holds.
    copy: fn(value: meta.Any, memory: *mut arena.Arena) -> Result(meta.Any, arena.OutOfMemory);
};

const custom_of := fn(value: *$T) -> Kind {
    return .custom(.{ value = meta.any(value), copy = fn(held, memory) value_copy(T, held, memory) });
};

/// A program's own value has no form in a file: it is written as its type's name and never read back.
pub const Custom.format := fn(own: *Custom, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    return out.write(if let .some(information) := own.value.type_info { information.name } else { "nothing" });
};

pub const Custom.parse := fn(_: String) -> Result(Custom, union { never_read; }) {
    return .error(.never_read);
};

/// `if let .some(scored) := happened.as(Scored) { ... }`, `.none` for any other event.
pub const Event.as := fn(happened: *Event, T: type) -> ?*T {
    if let .custom(own) := happened.kind {
        return meta.cast(T, own.value);
    }
    return .none;
};

pub const Event.name := fn(happened: *Event) -> Name {
    return meta.variant(happened.kind);
};

/// Whether it marks a point of the frame, which is delivered at once and never queued.
pub const is_frame_point := fn(kind: Name) -> b8 {
    return switch kind {
        case .frame_began, .tick_began, .tick_ended, .draw_began, .draw_ended, .frame_ended: { true };
        case _: { false };
    };
};

/// Whether it ends something. The input state hears it though a handler took it, or a key taken half way would stay
/// down for ever.
const is_release := fn(kind: Name) -> b8 {
    return switch kind {
        case .key_up, .mouse_up, .finger_up, .finger_cancelled, .gamepad_up, .gamepad_axis, .gamepad_removed: { true };
        case .window_focus_lost, .window_closed: { true };
        case _: { false };
    };
};

/// When a handler runs.
pub const When := enum u8 {
    /// In the frame's delivery, in order, until one handles it.
    delivery;
    /// At once, inside the call that sent it, before it is queued. An event of another thread arrives with the delivery.
    arrival;
};

/// Tags `fn(happened: *mut Event)`.
pub const On := struct {
    #tag.Key
    kind: Name;
    when: When = .delivery;
    /// The system group, `app.group_set`, the handler belongs to: with the group off it hears nothing. Empty is always.
    group: String = "";
    /// Higher hears it first. Equal ones go by their symbols. The input state hears an event at order 0, after every
    /// handler above it, so a handler at 1 that handles a press hides it from the game, as an interface does.
    order: s32 = 0;
};

pub const On.check := fn(handler: *On, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    let .function(function) := target else {
        return app.tag_refused(target.span, "an event handler is a function");
    };
    let parameters := meta.parameters(function);
    if parameters.count != 1 or parameters[0].type != *mut Event {
        return app.tag_refused(target.span, "an event handler takes `happened: *mut event.Event`");
    }
    if meta.result(function) != void {
        return app.tag_refused(
            target.span,
            "an event handler returns nothing: it sets `happened.is_handled` to end the delivery",
        );
    }
    if is_frame_point(handler.kind) and handler.when is .delivery {
        return app.tag_refused(target.span, "a point of the frame is never queued: state `when = .arrival`");
    }
    return .{};
};

const TAGGED := meta.tagged(On);

pub const Handler := fn(happened: *mut Event);

pub const HandlerOptions := struct {
    /// What a list of the handlers calls it.
    name: String = "";
    when: When = .delivery;
    group: String = "";
    order: s32 = 0;
    /// Removed before its first call.
    is_once: b8 = false;
};

pub const HandlerId := distinct u32;

/// The next run gives it to another, so no entity holds one.
pub const HandlerId.IS_OF_ONE_RUN: b8 = true;

/// One handler as it stands, a row of a debug window.
pub const HandlerRow := struct {
    id: HandlerId;
    name: String;
    kind: Name;
    options: HandlerOptions;
    /// Where it is tagged or was added.
    site: meta.Location;
    is_tagged: b8;
    function: Handler;
    runs: u64 = 0;
    /// How many events it ended the delivery of.
    handled: u64 = 0;
    /// What its last run took, 0 in a build that does not measure.
    last: time.Duration = .{};
    is_removed: b8 = false;
};

/// The last events and who handled each, so "why did my click do nothing" has an answer.
pub const RECENT_MAX: u64 = 256;

pub const Recent := struct {
    kind: Name = .started;
    arrived: time.Duration = .{};
    window: ?window.Handle = .none;
    /// The handler that ended the delivery, empty for one nobody handled.
    handled_by: String = "";
};

const QUEUE: live.Kind = .{
    name = "event queue",
    numbers = .{ .{ name = "waiting" }, .{ name = "sent" }, .{ name = "delivered" }, .{ name = "refused" } },
};
const QUEUE_WAITING: u64 = 0;
const QUEUE_SENT: u64 = 1;
const QUEUE_DELIVERED: u64 = 2;
const QUEUE_REFUSED: u64 = 3;

/// Events with the memory of what they carry.
const Room := struct {
    /// In `memory` too, for any thread may make it grow, and the queue's lock covers no other arena.
    events: Event[];
    memory: arena.Arena;
    /// A delivery reads it.
    is_read: b8 = false;
};

/// What stands behind the queue's lock.
const Arriving := struct {
    /// One in which events arrive, and one for each delivery there can be.
    rooms: list.Fixed(Room, DELIVERIES_MAX + 1);
    /// Where they arrive now.
    turn: u64 = 0;
    refused: u64 = 0;
};

/// The queue, for a thread or a job to send to. The main thread hands it over, `event.sender()`.
@synchronizes
pub const Queue := struct {
    arriving: thread.Mutex(Arriving);
    object: live.Object;
};

pub const SendError := union {
    /// `WAITING_MAX` events wait, or their payloads fill the queue's memory.
    full;
    /// The program has no queue yet, or this thread does not hold it: use `Queue.send`.
    no_queue;
    /// `CHAIN_MAX` handlers stand inside one another, one having set off the next.
    nested_too_deep;
};

/// One that runs.
const ChainLink := struct { kind: Name; name: String; };

/// One that runs, and the event it comes to next.
const Delivery := struct { events: Slice(*mut Event); position: u64 = 0; };

/// `context.events`.
#context.Field.{ name = "events" }
pub const Events := struct {
    queue: ?*mut Queue = .none;
    /// Sorted by kind, then by falling order, then by name.
    rows: HandlerRow[];
    /// What was added during a delivery and hears from the next event on.
    added: HandlerRow[];
    /// The rows of each kind, `rows[starts[kind]..starts[kind + 1]]`.
    starts: u32[meta.values(Name).count + 1] = .{};
    next_id: u32 = 1;
    /// How many dispatches stand inside one another. The rows keep their places while any does.
    depth: u32 = 0;
    /// The handlers that run, the outermost first.
    chain: list.Fixed(ChainLink, CHAIN_MAX) = .{};
    /// The deliveries that stand inside one another, the outermost first.
    deliveries: list.Fixed(Delivery, DELIVERIES_MAX) = .{};
    has_removed: b8 = false;
    recent: Recent[RECENT_MAX] = .{};
    recent_count: u64 = 0;
};

/// Makes the queue and lists the tagged handlers. `app.begin` calls it.
pub const start := fn(site: meta.Location = meta.caller()) -> Result(void, error.Error) {
    let events := &mut context.events;
    if events.queue is .some(_) {
        // A rerun of `main` keeps the queue, and the handlers may be others now.
        rows_build(events)!;
        return;
    }
    rows_build(events)!;
    let mut arriving: Arriving = .{ rooms = .{} };
    defer(.error) rooms_close(&mut arriving);
    for name in ROOM_NAMES {
        let memory := arena.Arena.create(.{ name = *name, capacity_bytes = PAYLOAD_BYTES_MAX })!;
        if arriving.rooms.push(.{ events = Event[].create(context.allocator), memory }) is .error(_) {
            unreachable("there is a place for each room");
        }
    }
    let queue := context.allocator.push_uninitialized(Queue, 1)!.start;
    let object := context.live.open(&QUEUE, "events", site);
    defer(.error) context.live.close(object);
    context.live.capacity_set(object, QUEUE_WAITING, WAITING_MAX);
    *queue = .{ arriving = thread.Mutex.create(Arriving, arriving, .{ name = "events" })!, object };
    // The rooms stand where they stay from here on.
    queue.arriving.locked(
        fn(settled) {
            for index in 0 .. settled.rooms.count {
                let room := &mut settled.rooms[index];
                room_events_make(room);
            }
        },
    );
    events.queue = .some(queue);
    log.debug("events are heard", .{ handlers = events.rows.items.count });
};

const ROOM_NAMES: String[DELIVERIES_MAX + 1] = .{ "events 0", "events 1", "events 2", "events 3", "events 4" };

/// What a room has room for at the least, so that a frame of ordinary size grows nothing while the queue's lock is held.
const EVENTS_RESERVED_MIN: u64 = 256;

/// The events of a room, empty, with room for `EVENTS_RESERVED_MIN` of them, so that more payload room stays for the
/// events that arrive. Called with the queue's lock held.
const room_events_make := fn(room: *mut Room) {
    room.events = Event[].create(&mut room.memory);
    if room.events.reserve(EVENTS_RESERVED_MIN) is .error(_) {
        log.debug("no room kept for the events of the next frame", .{ wanted = EVENTS_RESERVED_MIN });
    }
};

const rooms_close := fn(arriving: *mut Arriving) {
    for index in 0 .. arriving.rooms.count {
        arriving.rooms[index].memory.destroy();
    }
    arriving.rooms.clear();
};

/// `app.end` calls it.
pub const stop := fn() {
    let events := &mut context.events;
    let .some(queue) := events.queue else {
        return;
    };
    queue.arriving.locked(
        fn(arriving) {
            let left := arriving.rooms[arriving.turn].events.items.count;
            if left > 0 {
                log.debug("events were never delivered", .{ count = left });
            }
            rooms_close(arriving);
        },
    );
    queue.arriving.destroy();
    context.live.close(queue.object);
    *events = .{};
};

const rows_build := fn(events: *mut Events) -> Result(void, arena.OutOfMemory) {
    events.rows.retain(fn(row) not row.is_tagged);
    unroll for entry in TAGGED {
        _ = events.rows.push(
            .{
                id = HandlerId.(events.next_id),
                name = entry.target.symbol,
                kind = entry.tag.kind,
                options = .{ when = entry.tag.when, group = entry.tag.group, order = entry.tag.order },
                site = entry.target.location,
                is_tagged = true,
                function = entry.target,
            },
        )!;
        events.next_id += 1;
    }
    rows_order(events);
};

const rows_order := fn(events: *mut Events) {
    // Stable, so handlers of one order stay as `meta.tagged` sorts them, by symbol, those added later behind them.
    slice.sort_by(events.rows.items, fn(left, right) row_is_before(left, right));
    rows_starts_set(events);
};

/// Whether `left` is heard before `right`: the kinds in their order, within a kind the higher order first.
const row_is_before := fn(left: *HandlerRow, right: *HandlerRow) -> b8 {
    if left.kind != right.kind {
        return meta.enum_value(left.kind) < meta.enum_value(right.kind);
    }
    return left.options.order > right.options.order;
};

const rows_starts_set := fn(events: *mut Events) {
    events.starts = .{};
    for row in events.rows {
        events.starts[convert.exact(u64, meta.enum_value(row.kind)) + 1] += 1;
    }
    for kind in 1 .. events.starts.count {
        events.starts[kind] += events.starts[kind - 1];
    }
};

/// Puts `added` behind the rows of its place that stand already, where a stable sort of all would put it.
const row_insert := fn(events: *mut Events, added: *HandlerRow) -> Result(void, arena.OutOfMemory) {
    let mut low: u64 = 0;
    let mut high := events.rows.items.count;
    while low < high limit iterations 64 {
        let middle := low + (high - low) / 2;
        if row_is_before(added, &events.rows.items[middle]) {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    events.rows.insert(low, *added)!;
};

/// The rows added and removed during a delivery take effect once none runs. The rows kept stay in their order, so
/// each one added finds its place by a search and one move.
const rows_settle := fn(events: *mut Events) {
    if events.depth > 0 or (not events.has_removed and events.added.items.count == 0) {
        return;
    }
    events.rows.retain(fn(row) not row.is_removed);
    events.has_removed = false;
    for added in events.added {
        if row_insert(events, added) is .error(_) {
            log.error("no memory for the handlers added", .{ count = events.added.items.count });
            break;
        }
    }
    events.added.clear();
    rows_starts_set(events);
};

/// A handler while the program runs, beside the tagged ones. One added during a delivery hears from the next event on.
pub const handler_add := fn(
    kind: Name,
    function: Handler,
    options: HandlerOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(HandlerId, arena.OutOfMemory)
requires (not is_frame_point(kind) or options.when is .arrival)
{
    let events := &mut context.events;
    let id := HandlerId.(events.next_id);
    events.next_id += 1;
    _ = events.added.push(.{ id, name = options.name, kind, options, site, is_tagged = false, function })!;
    rows_settle(events);
    log.debug("event handler added", .{ name = options.name, kind, order = options.order }, site);
    return id;
};

/// One that is gone already is no error, so a handler that removes itself and its owner that does so too agree.
pub const handler_remove := fn(handler: HandlerId) {
    let events := &mut context.events;
    let both: Slice(*mut HandlerRow)[2] = .{ events.rows.items, events.added.items };
    for rows in both {
        for row in rows {
            if row.id == handler {
                row.is_removed = true;
                events.has_removed = true;
            }
        }
    }
    events.added.retain(fn(row) not row.is_removed);
    rows_settle(events);
};

pub const handlers := fn() -> Slice(*HandlerRow) {
    return context.events.rows.items;
};

/// What another thread sends to: hand it over as it starts, `event.sender()`.
pub const sender := fn() -> ?*mut Queue {
    return context.events.queue;
};

/// Queues an event, or for a point of the frame delivers it at once: `event.send(.quit_requested)!`.
pub const send := fn(kind: Kind, target: ?window.Handle = .none) -> Result(void, SendError) {
    return send_event(.{ kind, window = target });
};

/// Queues a value of the program's own, copied with its texts and lists: `event.send(Scored.{ points = 3 })!`.
pub const send := fn(value: $T) -> Result(void, SendError)
requires T != Event and T != Kind
{
    return send_event(.{ kind = custom_of(&value) });
};

/// Queues one with its window and its device stated, as the display and a replay do.
pub const send_event := fn(happened: Event) -> Result(void, SendError) {
    let mut arrived := happened;
    let kind := arrived.name();
    if chain_is_full("an event is refused", kind) {
        return .error(.nested_too_deep);
    }
    arrived.arrived = app.frame().began;
    dispatch(&mut arrived, .arrival);
    if is_frame_point(kind) {
        return;
    }
    // One that ends something goes on although it is taken, in its place among the others, or a key would stay down.
    if arrived.is_handled and not is_release(kind) {
        recent_add(&arrived);
        return;
    }
    let .some(queue) := context.events.queue else {
        return .error(.no_queue);
    };
    return queue.push(arrived);
};

/// Whether `CHAIN_MAX` handlers stand inside one another, with a word on which, so that the two that send to each other
/// are found.
const chain_is_full := fn(problem: String, kind: Name) -> b8 {
    let chain := &context.events.chain;
    if chain.count < CHAIN_MAX {
        return false;
    }
    log.error(problem, .{ kind, reason = "handlers set each other off", chain = chain.view() });
    return true;
};

/// From any thread. The handlers of its `arrival` run with the delivery, on the main thread.
pub const Queue.send := fn(queue: *mut Queue, kind: Kind, target: ?window.Handle = .none) -> Result(void, SendError)
requires not is_frame_point(meta.variant(kind))
{
    return queue.push(.{ kind, window = target, is_foreign = true });
};

pub const Queue.send := fn(queue: *mut Queue, value: $T) -> Result(void, SendError)
requires T != Event and T != Kind
{
    return queue.send(custom_of(&value));
};

const Queue.push := fn(queue: *mut Queue, happened: Event) -> Result(void, SendError) {
    let mut is_kept := false;
    queue.arriving.locked(
        fn[mut is_kept, happened](arriving) {
            let room := &mut arriving.rooms[arriving.turn];
            // A stick that is moved about would fill the places of the releases.
            let is_reserved := is_release(happened.name()) and happened.name() != .gamepad_axis;
            let most := if is_reserved { WAITING_MAX + RELEASES_MAX } else { WAITING_MAX };
            if room.events.items.count < most and let .value(kept) := happened.copy(&mut room.memory) {
                is_kept = room.events.push(kept) is .value(_);
            }
            if not is_kept {
                arriving.refused += 1;
            }
        },
    );
    if not is_kept {
        context.live.add(queue.object, QUEUE_REFUSED);
        return .error(.full);
    }
    context.live.add(queue.object, QUEUE_SENT);
    context.live.add(queue.object, QUEUE_WAITING);
};

/// With its texts and lists where `T` is made of values, texts and lists alone. Of any other the value's own bytes: what
/// it points to has to outlive the event.
const value_copy := fn(T: type, value: meta.Any, memory: *mut arena.Arena) -> Result(meta.Any, arena.OutOfMemory) {
    if serde.is_plain(T, .sent) {
        let .some(own) := meta.cast(T, value) else {
            return value;
        };
        let kept := memory.push_uninitialized(T, 1)!;
        kept[0] = serde.plain_copy(own, memory)!;
        return meta.any(&kept[0]);
    }
    let .some(source) := value.pointer else {
        return value;
    };
    let .some(information) := value.type_info else {
        return value;
    };
    // Chunks as strictly aligned as any type is.
    let chunks := memory.push_uninitialized(u64x8, (information.size + 63) / 64)!;
    let target := meta.cast(*mut u8, chunks.start);
    let target_run: Slice(*mut u8) = .{ start = target, count = information.size };
    let source_run: Slice(*u8) = .{ start = source, count = information.size };
    storage.copy(target_run, source_run);
    return .{ pointer = .some(target), type_info = .some(information) };
};

/// With its texts and the program's own value copied into `memory`.
pub const Event.copy := fn(happened: *Event, memory: *mut arena.Arena) -> Result(Event, arena.OutOfMemory) {
    let mut kept := *happened;
    switch &mut kept.kind {
        case .text_typed(typed): { *typed = arena.print(memory, *typed)!; };
        case .save_written(place): { *place = arena.print(memory, *place)!; };
        case .text_composed(composed): { composed.text = arena.print(memory, composed.text)!; };
        case .drop_file(dropped), .drop_text(dropped): { dropped.value = arena.print(memory, dropped.value)!; };
        case .gamepad_added(pad): { pad.name = arena.print(memory, pad.name)!; };
        case .custom(own): { own.value = own.copy(own.value, memory)!; };
        case _: {};
    }
    return kept;
};

const Taken := struct { events: Slice(*mut Event) = .{}; room: u64 = 0; refused: u64 = 0; };

/// Delivers what waits, in the order it arrived: to the window's state, to the handlers from the highest order down, the
/// input state between them, and last to `app.event_settle`, which closes a window and quits where nobody handled it.
/// `app.events_deliver` calls it; an own loop may. Inside another delivery it first finishes that one, or a key let go in
/// a dialog would go down again behind it. Past `DELIVERIES_MAX` inside one another it takes nothing new, and what waits
/// goes on waiting.
@trace("event.deliver")
pub const deliver := fn() {
    let events := &mut context.events;
    let .some(queue) := events.queue else {
        return;
    };
    let is_chain_full := events.chain.count >= CHAIN_MAX;
    if not is_chain_full {
        for index in 0 .. events.deliveries.count {
            delivery_finish(events, &mut events.deliveries[index]);
        }
    }
    if is_chain_full or events.deliveries.count >= DELIVERIES_MAX {
        log.error("a delivery inside so many others is refused", .{ chain = events.chain.view() });
        return;
    }
    let mut taken: Taken = .{};
    queue.arriving.locked(
        fn[mut taken](arriving) {
            // They stand in their room, unmoved, while others arrive in the next free one. Taking turns keeps the texts of
            // a delivery that is over until the next begins.
            let room := &mut arriving.rooms[arriving.turn];
            taken = .{ events = room.events.items, room = arriving.turn, refused = arriving.refused };
            room.is_read = true;
            arriving.refused = 0;
            while arriving.rooms[arriving.turn].is_read limit iterations DELIVERIES_MAX + 1 {
                arriving.turn = (arriving.turn + 1) % (DELIVERIES_MAX + 1);
            }
            let next := &mut arriving.rooms[arriving.turn];
            next.memory.reset();
            room_events_make(next);
        },
    );
    if events.deliveries.push(.{ events = taken.events }) is .error(_) {
        unreachable("there is a place, as seen above");
    }
    defer {
        _ = events.deliveries.pop();
        queue.arriving.locked(fn[taken](arriving) { arriving.rooms[taken.room].is_read = false; });
    }
    context.live.subtract(queue.object, QUEUE_WAITING, taken.events.count);
    context.live.add(queue.object, QUEUE_DELIVERED, taken.events.count);
    log.gauge("event.delivered", taken.events.count);
    if taken.refused > 0 {
        log.warn("events were lost: the queue was full", .{ refused = taken.refused, waiting_max = WAITING_MAX });
    }
    delivery_finish(events, &mut events.deliveries[events.deliveries.count - 1]);
};

/// A delivery inside one of its handlers may finish it first.
const delivery_finish := fn(events: *mut Events, delivery: *mut Delivery) {
    while delivery.position < delivery.events.count {
        let happened := &mut delivery.events[delivery.position];
        delivery.position += 1;
        deliver_one(events, happened);
    }
};

const deliver_one := fn(events: *mut Events, happened: *mut Event) {
    if happened.is_foreign {
        // Another thread sees no frame.
        happened.arrived = app.frame().began;
    }
    // Its row stands before those of what its handlers send, and says who handled it when that is known.
    let number := events.recent_count;
    recent_add(happened);
    defer {
        // So many may have come since, in a handler with a loop of its own, that the row is another's.
        if events.recent_count - number <= RECENT_MAX {
            events.recent[number % RECENT_MAX].handled_by = happened.handled_by;
        }
    }
    if happened.is_foreign {
        dispatch(happened, .arrival);
        if happened.is_handled and not is_release(happened.name()) {
            return;
        }
    }
    window.event_apply(happened);
    if happened.is_handled {
        // Taken as it arrived: no handler sees it.
        input.event_apply(happened);
        return;
    }
    dispatch(happened, .delivery);
    app.event_settle(happened);
};

const recent_add := fn(happened: *Event) {
    let events := &mut context.events;
    let row := &mut events.recent[events.recent_count % RECENT_MAX];
    events.recent_count += 1;
    *row = .{
        kind = happened.name(),
        arrived = happened.arrived,
        window = happened.window,
        handled_by = happened.handled_by,
    };
};

/// Calls the handlers of one kind until one handles it.
const dispatch := fn(happened: *mut Event, when: When) {
    let events := &mut context.events;
    let kind := happened.name();
    let index := convert.exact(u64, meta.enum_value(kind));
    let mut is_input_due := when is .delivery;
    events.depth += 1;
    for position in events.starts[index] .. events.starts[index + 1] {
        if is_input_due and events.rows[position].options.order <= 0 {
            is_input_due = false;
            input.event_apply(happened);
        }
        let row := &mut events.rows[position];
        if row.is_removed or row.options.when != when or not app.group_is_enabled(row.options.group) {
            continue;
        }
        if row.options.is_once {
            row.is_removed = true;
            events.has_removed = true;
        }
        if events.chain.push(.{ kind, name = row.name }) is .error(_) {
            unreachable("whoever dispatches has seen that the chain has a place");
        }
        row.runs += 1;
        let started := if live.IS_MEASURING { context.clock.monotonic() } else { time.Duration.{} };
        @trace("event.handler") { row.function(happened); }
        _ = events.chain.pop();
        if live.IS_MEASURING {
            row.last = context.clock.monotonic() - started;
        }
        if happened.is_handled {
            row.handled += 1;
            happened.handled_by = row.name;
            break;
        }
    }
    if is_input_due and (not happened.is_handled or is_release(kind)) {
        input.event_apply(happened);
    }
    events.depth -= 1;
    rows_settle(events);
};

/// How many wait.
pub const waiting := fn() -> u64 {
    let mut count: u64 = 0;
    if let .some(queue) := context.events.queue {
        queue.arriving.locked(fn[mut count](arriving) { count = arriving.rooms[arriving.turn].events.items.count; });
    }
    return count;
};

/// The last events delivered, the newest last.
pub const recent := fn(memory: *mut arena.Arena) -> Result(Slice(*Recent), arena.OutOfMemory) {
    let events := &context.events;
    let count := math.min(events.recent_count, RECENT_MAX);
    let listed := memory.push_uninitialized(Recent, count)!;
    for index in 0 .. count {
        listed[index] = events.recent[(events.recent_count - count + index) % RECENT_MAX];
    }
    return listed;
};
