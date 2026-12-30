//! Using things: which of those near is meant, and pressing or holding a key on it. Focus is a function of where
//! everyone stands, holding a small state per player, so both run on a server and in a replay as in a window.
//!
//! ```nya
//! let focus := interact.focus(viewer, candidates);
//! switch hands.tick(focus, .{ is_pressed = input.pressed(Play.use), is_held = input.held(Play.use) }, delta_s) {
//!     case .used(door): { ... };
//!     case .holding(hold): { ring_draw(hold.share); };
//!     case .cancelled(_), .nothing: {};
//! }
//! ```
scope interact;

const .{ convert, live, math } := scope "std";

pub const Interactable := struct {
    /// 0 is out of use.
    range: f32 = 2.0;
    /// How long the key is held, 0 uses it at the press.
    hold_s: f32 = 0.0;
    /// Of two just as near the higher one is meant.
    priority: s32 = 0;
} requires math.is_finite(hold_s);

pub const Viewer := struct {
    position: f32x3;
    /// Of zero length it sees all round.
    facing: f32x3 = .{ 0.0, 0.0, 0.0 };
    view_half_radians: f32 = 1.0;
} requires view_half_radians >= 0.0;

pub const Candidate := struct(Entity: type) {
    entity: Entity;
    position: f32x3;
    interactable: Interactable;
};

/// The nearest one within its own range and in view, then the one of higher priority, then the first in the list.
pub const focus := fn(viewer: Viewer, candidates: Slice(*Candidate($Entity))) -> ?Candidate(Entity) {
    let mut best: ?Candidate(Entity) = .none;
    let mut best_squared: f32 = 0.0;
    // The same for every candidate.
    let cos_half := math.cos(viewer.view_half_radians);
    for candidate in candidates {
        let offset := candidate.position - viewer.position;
        let squared := math.dot(offset, offset);
        let range := candidate.interactable.range;
        // Said as what must hold, so one at no place, a NaN, is never meant.
        if not (range > 0.0 and squared <= range * range) or not viewer.sees(offset, squared, cos_half) {
            continue;
        }
        let is_better := if let .some(held) := best {
            squared < best_squared
                or (squared == best_squared and candidate.interactable.priority > held.interactable.priority)
        } else {
            true
        };
        if is_better {
            best = .some(*candidate);
            best_squared = squared;
        }
    }
    return best;
};

const Viewer.sees := fn(viewer: Viewer, offset: f32x3, squared: f32, cos_half: f32) -> b8 {
    let facing_squared := math.dot(viewer.facing, viewer.facing);
    if facing_squared <= 0.0 or squared <= 0.0 {
        return true;
    }
    return math.dot(viewer.facing, offset) >= cos_half * math.sqrt(facing_squared * squared);
};

pub const Input := struct {
    is_pressed: b8 = false;
    is_held: b8 = false;
};

pub const Hold := struct(Entity: type) {
    entity: Entity;
    share: f32;
};

pub const Event := union(Entity: type) {
    nothing;
    holding: Hold(Entity);
    used: Entity;
    /// Let go too early, or another one came into focus.
    cancelled: Hold(Entity);
};

/// One player's hands.
pub const Hands := struct(Entity: type) {
    holding: ?struct { entity: Entity; held_s: f32; hold_s: f32; } = .none;
    /// A hold that ended while the key stayed down begins nothing until the key comes up.
    is_waiting_release: b8 = false;
} requires Entity: Equatable;

/// Whether the hold is one `tick` could have begun, for hands read from a save.
pub const Hands.verify := fn(hands: *Hands($Entity)) -> Result(void, union { corrupt; }) {
    if let .some(hold) := hands.holding {
        if not (hold.held_s >= 0.0 and hold.hold_s > 0.0 and math.is_finite(hold.held_s) and math.is_finite(
            hold.hold_s,
        )) {
            return .error(.corrupt);
        }
    }
};

pub const Hands.tick := fn(
    hands: *mut Hands($Entity),
    focused: ?Candidate(Entity),
    input: Input,
    delta_s: f32,
) -> Event(Entity)
requires delta_s >= 0.0
{
    if let .some(hold) := hands.holding {
        // The hold belongs to what it began on, so a focus that moved ends it, even onto another one to hold.
        let is_same := if let .some(candidate) := focused { candidate.entity == hold.entity } else { false };
        if not is_same or not input.is_held {
            hands.holding = .none;
            hands.is_waiting_release = input.is_held;
            return .cancelled(.{ entity = hold.entity, share = math.min(1.0, hold.held_s / hold.hold_s) });
        }
        let held_s := hold.held_s + delta_s;
        if held_s >= hold.hold_s {
            hands.holding = .none;
            hands.is_waiting_release = true;
            return .used(hold.entity);
        }
        hands.holding = .some(.{ entity = hold.entity, held_s, hold_s = hold.hold_s });
        return .holding(.{ entity = hold.entity, share = held_s / hold.hold_s });
    }
    if hands.is_waiting_release {
        if input.is_held {
            return .nothing;
        }
        hands.is_waiting_release = false;
    }
    let .some(candidate) := focused else {
        return .nothing;
    };
    if not input.is_pressed {
        return .nothing;
    }
    let hold_s := candidate.interactable.hold_s;
    if hold_s <= 0.0 {
        return .used(candidate.entity);
    }
    hands.holding = .some(.{ entity = candidate.entity, held_s = 0.0, hold_s });
    return .holding(.{ entity = candidate.entity, share = 0.0 });
};

const HELD: u64 = 0;
/// What `context.live` shows of it, see `show`.
pub const Hands.KIND: live.Kind = .{
    name = "hands",
    numbers = .{ .{ name = "held in milliseconds", bound = .overwrites } },
    states = .{ "free", "holding", "waiting for release" },
};

/// Writes the hold into `object` for `context.live`. Whoever holds the hands opens the object with `Hands.KIND` and
/// keeps it beside the hands, never inside them, calls this on its own thread after the last change of a frame and
/// after a load, and closes the object where the hands end.
pub const Hands.show := fn(hands: *Hands($Entity), object: live.Object) {
    let (held_s, hold_s): (f32, f32) = if let .some(hold) := hands.holding {
        (hold.held_s, hold.hold_s)
    } else {
        (0.0, 0.0)
    };
    context.live.capacity_set(object, HELD, convert.saturate(u64, hold_s * 1000.0));
    context.live.set(object, HELD, convert.saturate(u64, held_s * 1000.0));
    context.live.state_set(
        object,
        if hands.holding is .some(_) { 1 } else if hands.is_waiting_release { 2 } else { 0 },
    );
};
