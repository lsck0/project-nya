//! A wheel of a few choices around the middle of the surface, for a pad's stick above all. It shows while a binding is
//! held, lights the choice that the stick, the pointer or the focus keys point at, and takes it when the binding is let
//! go, on confirm, or on a click.
//!
//! ```nya
//! let mut wheel: radial.Wheel = .{};
//!
//! let options: radial.Options = .{ is_held = play.is_down(.wheel), aim = pad.stick(.right) };
//! if let .some(item) := interface.radial("quick", &mut wheel, &.{ "burst", "drop", "talk" }, options) {
//!     item_use(item);
//! }
//! ```
//!
//! Declare it last, so that it covers the rest. While it is up it takes the arrows, tab and cancel, confirm once
//! something is lit, and every press of the pointer, so none of them reaches the game.
scope radial;

const convert := scope "std/convert";
const math := scope "std/math";
const meta := scope "std/meta";
const ui := scope "engine/ui";
const .{ Rect } := scope "std/rect";

const Interface := ui.Interface;

/// Past eight a stick no longer hits one without looking.
pub const ITEMS_MAX: u64 = 8;

/// From the middle to the items, at scale 1.
pub const RADIUS: f32 = 120.0;

/// How far the stick must lean before it points at anything. Under it the last choice stays lit, so a stick that
/// springs back loses nothing.
pub const DEAD_ZONE: f32 = 0.5;

/// The share of the radius around the middle where the pointer points at nothing.
pub const HOLE_SHARE: f32 = 0.35;

/// A wheel that is up, or none. One for all wheels of an interface, so that two are never up at once.
pub const Wheel := struct {
    /// The id of the one that is up, 0 for none.
    open: u64 = 0;
    lit: ?u64 = .none;
    /// The id of one that was closed while its binding is still held. It stays closed until that is let go.
    spent: u64 = 0;
    /// The last pass that declared the one that is up. One that is no longer declared gives the place to another.
    pass: u64 = 0;
};

pub const Options := struct {
    is_held: b8;
    /// The stick, x to the right and y down, at most 1 long.
    aim: f32x2 = .{ 0.0, 0.0 };
    /// At scale 1. It shrinks where the surface is too small for it.
    radius: f32 = RADIUS;
};

/// Where the wheel stands, in pixels.
const Ring := struct {
    center: f32x2;
    radius: f32;
    hole: f32;
    bounds: Rect;
};

/// The angle of `direction` clockwise from straight up, in [0, tau), where y grows down. 0 for no direction.
pub const angle_of := fn(direction: f32x2) -> f32 {
    // `0.0 - y` and not `-y`: the arctangent of 0 over -0 is pi, and no direction has to read as up.
    let angle := math.atan2(direction.x, 0.0 - direction.y);
    let turned := if angle < 0.0 { angle + math.tau } else { angle };
    return if turned >= math.tau { 0.0 } else { turned };
};

/// Which of `count` equal parts of the circle `angle` lies in, the first one centred straight up and the rest
/// clockwise. Any angle is wrapped, and one between two parts belongs to the later one.
pub const slice_at := fn(angle: f32, count: u64) -> u64
requires count > 0
{
    let step := math.tau / convert.round_nearest(f32, count);
    let shifted := angle + step * 0.5;
    let wrapped := shifted - math.floor(shifted / math.tau) * math.tau;

    // Rounding can end at `count` itself, which is the first part again.
    return convert.saturate(u64, math.floor(wrapped / step)) % count;
};

/// The middle of item `index` on a ring of `radius` around `center`, in whole pixels: where a presenter writes it.
pub const spot := fn(center: f32x2, radius: f32, index: u64, count: u64) -> f32x2
requires index < count
{
    let angle := math.tau * convert.round_nearest(f32, index) / convert.round_nearest(f32, count);
    return .{ math.round(center.x + math.sin(angle) * radius), math.round(center.y - math.cos(angle) * radius) };
};

/// The index of the item that was taken in this pass.
pub const Interface.radial := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    wheel: *mut Wheel,
    items: Slice(*String),
    options: Options,
    site: meta.Location = meta.caller(),
) -> ?u64
requires items.count > 0 and items.count <= ITEMS_MAX and options.radius >= 0.0
{
    let key := interface.id(id, site);
    let ring := ring_of(interface, options.radius);
    if interface.is_input() {
        return input_read(interface, wheel, key, items.count, &options, &ring);
    }
    if wheel.open != key {
        return .none;
    }
    wheel.pass = interface.pass();
    if not interface.is_drawn(ring.bounds) {
        return .none;
    }
    let lit := if let .some(index) := wheel.lit and index < items.count { .some(index) } else { .none };
    interface.draw(
        .{
            content = .radial(.{ items, lit, radius = ring.radius, hole = ring.hole }),
            bounds = ring.bounds,
            label = if let .some(index) := lit { items[index] } else { "" },
        },
    );
    return .none;
};

const ring_of := fn(interface: *Interface($State, $presenter), radius: f32) -> Ring {
    let surface := interface.surface();
    let middle := surface.center();
    let center: f32x2 = .{ math.round(middle.x), math.round(middle.y) };
    let item := interface.item_height();

    // An item's height beyond the ring and the margin beyond that, so the outermost item stays on a small surface.
    let room := math.min(surface.width, surface.height) * 0.5 - item - interface.look().margin;
    let ring := math.round(math.max(math.min(interface.pixels(radius), room), item));
    let reach := ring + item;
    return .{
        center,
        radius = ring,
        hole = math.round(ring * HOLE_SHARE),
        bounds = .{ x = center.x - reach, y = center.y - reach, width = reach * 2.0, height = reach * 2.0 },
    };
};

const input_read := fn(
    interface: *mut Interface($State, $presenter),
    wheel: *mut Wheel,
    key: u64,
    count: u64,
    options: *Options,
    ring: *Ring,
) -> ?u64 {
    let is_seen := wheel.pass + 2 >= interface.pass();
    if wheel.open == key and not is_seen {
        // It was not declared for a while, so what it pointed at then is no choice of now.
        *wheel = .{ spent = wheel.spent };
    }
    let is_open := wheel.open == key;
    if not options.is_held {
        if wheel.spent == key {
            wheel.spent = 0;
        }
        if not is_open {
            return .none;
        }
        let lit := wheel.lit;
        *wheel = .{ spent = wheel.spent };

        // The item it pointed at may have gone since the last pass.
        return if let .some(index) := lit and index < count { .some(index) } else { .none };
    }
    if not is_open {
        let is_taken := wheel.open != 0 and is_seen;
        if wheel.spent == key or is_taken {
            return .none;
        }
        wheel.open = key;
        wheel.lit = .none;
    }
    wheel.pass = interface.pass();
    if let .some(index) := wheel.lit and index >= count {
        wheel.lit = .some(count - 1);
    }

    // A click anywhere is meant for the wheel and never for the world behind it.
    interface.claim(interface.surface());
    if interface.press_take(.cancel) {
        *wheel = .{ spent = key };
        return .none;
    }
    if math.length(options.aim) >= DEAD_ZONE {
        // The stick means the screen, on which the wheel of a mirrored window is turned round.
        let across := if interface.is_mirrored() { -options.aim.x } else { options.aim.x };
        wheel.lit = .some(slice_at(angle_of(.{ across, options.aim.y }), count));
    }

    // A mouse points by moving, a finger by touching down.
    let pointer := interface.pointer_events();
    let mut is_outside := false;
    if let .some(place) := interface.pointer() {
        let offset := place - ring.center;
        is_outside = math.length(offset) >= ring.hole;
        if is_outside and (pointer.has_moved or pointer.is_pressed) {
            wheel.lit = .some(slice_at(angle_of(offset), count));
        }
    }

    // Each is taken, whether or not another one already was. The first step lands on the end it comes from.
    let is_right := interface.press_take(.right);
    let is_down := interface.press_take(.down);
    let is_tab := interface.press_take(.tab);
    let is_left := interface.press_take(.left);
    let is_up := interface.press_take(.up);
    if is_right or is_down or is_tab {
        wheel.lit = .some(if let .some(index) := wheel.lit { (index + 1) % count } else { 0 });
    }
    if is_left or is_up {
        wheel.lit = .some(if let .some(index) := wheel.lit { (index + count - 1) % count } else { count - 1 });
    }

    let .some(taken) := wheel.lit else {
        return .none;
    };
    let is_confirmed := interface.press_take(.confirm);
    if not is_confirmed and not (pointer.is_released and is_outside) {
        return .none;
    }
    *wheel = .{ spent = key };
    return .some(taken);
};
