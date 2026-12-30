//! What happened in a tick, heard when the tick is over: a hit, a death, a door used. The program's own union names the
//! kinds, and a `switch` hears them, so a kind nobody hears or a payload read wrong is found while compiling.
//!
//! ```nya
//! const Happened := union { hit: struct { by: Actor; on: Actor; damage: s32; }; died: Actor; stage_done: Stage; };
//!
//! happened.emit(.{ .hit(.{ by, on, damage = 3 }) })!;
//! // at the tick's end, after `flush`
//! for stamped in happened.deliver() {
//!     switch stamped.event {
//!         case .hit(hit): { sparks_start(hit); };
//!         case .died(actor): { quest_advance(actor); };
//!         case .stage_done(stage): { stage_next(stage); };
//!     }
//! }
//! ```
//!
//! For what a window or a key does, `engine/event`: those come from outside the simulation, these from inside it.
scope event;

const arena := scope "std/arena";
const error := scope "std/error";
const hash := scope "std/hash";
const live := scope "std/live";
const log := scope "std/log";
const meta := scope "std/meta";
const value := scope "engine/world/value";

const QUEUED: u64 = 0;
const REFUSED: u64 = 1;
const EVENTS: live.Kind = .{ name = "world events", numbers = .{ .{ name = "queued" }, .{ name = "refused" } } };

pub const Stamped := struct(T: type) {
    /// How many deliveries came before it.
    tick: u64;
    event: T;
};

pub const Events := struct(T: type) {
    queue: Slice(*mut Stamped(T));
    /// The last delivery's, which stand until the next one.
    delivered: Slice(*mut Stamped(T));
    count: u32 = 0;
    /// Deliveries so far.
    tick: u64 = 0;
    /// Whether an event was refused since the last delivery, which the log has been told of.
    is_refusing: b8 = false;
    name: String;
    object: live.Object = .{};
};

pub const Options := struct {
    name: String = "events";
    /// The most in one tick.
    capacity: u32 = 512;
} requires capacity > 0;

pub const Events.create := fn(
    memory: *mut arena.Arena,
    options: Options = .{},
    site: meta.Location = meta.caller(),
) -> Result(Events($T), arena.OutOfMemory)
requires value.is_plain_in_run(T)
{
    let queue := memory.push_uninitialized(Stamped(T), u64.(options.capacity), site)!;
    let delivered := memory.push_uninitialized(Stamped(T), u64.(options.capacity), site)!;
    let object := context.live.open(&EVENTS, options.name, site);
    context.live.capacity_set(object, QUEUED, u64.(options.capacity));
    return .value(.{ queue, delivered, name = options.name, object });
};

/// Takes them off `context.live`; the memory goes with its arena.
#resource.Release
pub const Events.destroy := fn(events: *mut Events($T)) {
    context.live.close(events.object);
    events.object = .{};
};

/// Queues one for this tick's delivery, or for the next tick's from inside a delivery, so no chain of events runs on
/// within one tick.
pub const Events.emit := fn(events: *mut Events($T), event: T) -> Result(void, union { full; }) {
    if events.count == events.queue.count {
        context.live.add(events.object, REFUSED);
        // Once a tick: the counter has how many, and a runaway emitter would else write a record each.
        if not events.is_refusing {
            events.is_refusing = true;
            log.error(
                "an event was refused: the tick's queue is full",
                .{ events = events.name, capacity = events.count },
            );
        }
        return .error(.full);
    }
    events.queue[events.count] = .{ tick = events.tick, event };
    events.count += 1;
    context.live.set(events.object, QUEUED, u64.(events.count));
};

/// Ends the tick for them: what was emitted, in that order.
pub const Events.deliver := fn(events: *mut Events($T)) -> Slice(*Stamped(T)) {
    let arrived := events.queue;
    let count := events.count;
    events.queue = events.delivered;
    events.delivered = arrived;
    events.count = 0;
    events.is_refusing = false;
    events.tick += 1;
    context.live.set(events.object, QUEUED, 0);
    return arrived[0 .. count];
};

/// Of what waits, for a digest of the whole simulation: an event emitted in a delivery is heard a tick later.
pub const Events.digest := fn(events: *Events($T)) -> u64 {
    let mut hasher := hash.Hasher.create(events.tick);
    for index in 0 .. events.count {
        value.digest(&mut hasher, &events.queue[index].event);
    }
    return hasher.finish();
};

// GOING BACK

/// What waits to be heard at one moment, for a `rewind.History` that keeps it. What the last delivery handed out is not
/// in it: that was heard in its own tick.
pub const EventsCopy := struct(T: type) {
    queue: Slice(*mut Stamped(T));
    count: u32 = 0;
    tick: u64 = 0;
    is_taken: b8 = false;
};

pub const Events.Copy := EventsCopy(T);

pub const Events.copy_create := fn(
    events: *Events($T),
    memory: *mut arena.Arena,
) -> Result(EventsCopy(T), error.Error) {
    return .value(.{ queue = memory.push_uninitialized(Stamped(T), events.queue.count)! });
};

/// Its memory goes with the arena.
pub const Events.copy_destroy := fn(copy: *mut EventsCopy($T)) {
    copy.is_taken = false;
};

pub const Events.copy_take := fn(events: *mut Events($T), copy: *mut EventsCopy(T)) -> Result(void, error.Error) {
    copy.is_taken = false;
    if copy.queue.count != events.queue.count {
        return .error(value.CopyError.other_capacity);
    }
    for index in 0 .. events.count {
        copy.queue[index] = events.queue[index];
    }
    copy.count = events.count;
    copy.tick = events.tick;
    copy.is_taken = true;
};

pub const Events.copy_ready := fn(events: *mut Events($T), copy: *EventsCopy(T)) -> Result(void, error.Error) {
    if not copy.is_taken {
        return .error(value.CopyError.empty);
    }
    if copy.queue.count != events.queue.count {
        return .error(value.CopyError.other_capacity);
    }
};

pub const Events.copy_restore := fn(events: *mut Events($T), copy: *EventsCopy(T)) {
    for index in 0 .. copy.count {
        events.queue[index] = copy.queue[index];
    }
    events.count = copy.count;
    events.tick = copy.tick;
    context.live.set(events.object, QUEUED, u64.(events.count));
};
