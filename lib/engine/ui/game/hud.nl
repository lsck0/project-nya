//! What a game shows over its world: numbers that rise from where something was hit or picked up and fade, and a bar
//! over an entity. The interface knows no camera, so the game says where a point of its world stands on the screen, and
//! a world of two or of three dimensions is the same here.
//!
//! ```nya
//! let mut overlay: hud.Hud = .{};
//!
//! // Where the hit lands, and once a tick on the game's clock.
//! overlay.floater_add(target.position, "-12", .{ role = .danger, lifetime_seconds = 0.9, rise = 40.0, spread = 12.0 });
//! overlay.tick(tick_seconds);
//!
//! // In the interface, the bars before the numbers, which rise clear of them.
//! interface.hud_bar("keeper health", &mut overlay, above_head, health / health_max, .{ role = .danger });
//! interface.hud_floaters(&mut overlay, fn[camera](world) camera.world_to_screen(world));
//! ```
//!
//! A `Hud` is a value of the game, so a world that is unloaded takes its numbers with it, and one that is saved and
//! loaded or replayed shows the same.
scope hud;

const list := scope "std/list";
const live := scope "std/live";
const math := scope "std/math";
const meta := scope "std/meta";
const readout := scope "engine/ui/game/readout";
const text := scope "std/text";
const ui := scope "engine/ui";
const .{ Color } := scope "std/color";
const .{ Rect } := scope "std/rect";

const Interface := ui.Interface;

/// One more drops the oldest, so a flood shows the newest.
pub const FLOATERS_MAX: u64 = 64;

/// A number and its sign, or a short word. A longer text is cut.
pub const FLOATER_BYTES_MAX: u64 = 24;

/// The part of its life a floater spends fading, at the end.
pub const FADE_SHARE: f32 = 0.4;

/// The bars of one pass that floaters keep clear of. One more is drawn and may be covered.
pub const BARS_AVOIDED_MAX: u64 = 64;

const PLACED_MAX: u64 = FLOATERS_MAX + BARS_AVOIDED_MAX;

const NUMBER_FLOATERS: u64 = 0;
const NUMBER_DROPPED: u64 = 1;

/// What `context.live` shows of it, opened by whoever holds it, `engine/shown`.
pub const Hud.KIND: live.Kind = .{
    name = "ui hud",
    numbers = .{ .{ name = "floaters", bound = .overwrites }, .{ name = "dropped floaters" } },
};

/// Which colour of the style it takes, so it follows the theme.
pub const Role := enum u8 {
    /// A pickup, a resource.
    accent;
    /// Damage, and health.
    danger;
    text;
};

pub const FloaterOptions := struct {
    role: Role;
    lifetime_seconds: f32;
    /// How far it climbs in its life, at scale 1, fast at first.
    rise: f32;
    /// How far it drifts to a side, at scale 1. One goes left, the next straight and the next right, so a burst fans out.
    spread: f32;
};

pub const Floater := struct {
    /// In the world, and placed on the screen afresh each pass, so it stays there while the camera moves.
    anchor: f32x3;
    label: text.Fixed(FLOATER_BYTES_MAX);
    role: Role;
    age_seconds: f32 = 0.0;
    lifetime_seconds: f32;
    rise: f32;
    /// To the right, negative to the left.
    drift: f32;
    /// How many were added before it. It names its panel.
    serial: u64;
    /// What `label` measures at the line height `width_line`, kept since the label never changes.
    width: f32 = 0.0;
    width_line: f32 = 0.0;
};

pub const BarOptions := struct {
    /// At scale 1.
    width: f32 = 48.0;
    height: f32 = 6.0;
    role: Role = .accent;
    /// Nothing shows at a share of 1, so a crowd in full health has no bars.
    hides_full: b8 = false;
};

pub const Hud := struct {
    /// The oldest first.
    floaters: list.Fixed(Floater, FLOATERS_MAX) = .{};
    floaters_added: u64 = 0;
    /// What bars and floaters took of the pass `placed_pass`, for the next floater to rise clear of. The lowest on the
    /// screen, the largest `y`, first.
    placed: list.Fixed(Rect, PLACED_MAX) = .{};
    placed_pass: u64 = 0;
    bars: u64 = 0;
    /// Those that a flood pushed out before their time.
    floaters_dropped: u64 = 0;
};

pub const Hud.show := fn(hud: *Hud, object: live.Object) {
    context.live.capacity_set(object, NUMBER_FLOATERS, FLOATERS_MAX);
    context.live.set(object, NUMBER_FLOATERS, hud.floaters.count);
    context.live.set(object, NUMBER_DROPPED, hud.floaters_dropped);
};

/// Shows `label` over the point `anchor` of the world.
pub const Hud.floater_add := fn(hud: *mut Hud, anchor: f32x3, label: String, options: FloaterOptions)
requires options.lifetime_seconds > 0.0 and options.rise >= 0.0 and options.spread >= 0.0
{
    if hud.floaters.count == FLOATERS_MAX {
        _ = hud.floaters.remove(0);
        hud.floaters_dropped += 1;
    }

    // In turn and not at random, so a replay floats its numbers where the recording did.
    let side: f32 = switch hud.floaters_added % 3 {
        case 0: { -1.0 };
        case 1: { 0.0 };
        case _: { 1.0 };
    };
    let mut kept: text.Fixed(FLOATER_BYTES_MAX) = .{};
    kept.set(label);
    _ = hud.floaters.push(
        .{
            anchor,
            label = kept,
            role = options.role,
            lifetime_seconds = options.lifetime_seconds,
            rise = options.rise,
            drift = options.spread * side,
            serial = hud.floaters_added,
        },
    );
    hud.floaters_added += 1;
};

/// Takes the floater at `index` of `floaters` away before its time.
pub const Hud.floater_remove := fn(hud: *mut Hud, index: u64) {
    _ = hud.floaters.remove(index);
};

pub const Hud.floaters_clear := fn(hud: *mut Hud) {
    hud.floaters.clear();
};

/// Ages every floater. On the game's clock, so a paused game holds its numbers in the air.
pub const Hud.tick := fn(hud: *mut Hud, seconds: f32)
requires seconds >= 0.0
{
    for floater in hud.floaters.view() {
        floater.age_seconds += seconds;
    }
    hud.floaters.retain(fn(floater) floater.age_seconds < floater.lifetime_seconds);
};

/// Draws every floater with the middle of its bottom where `project` puts its anchor in pixels, plus how far it has
/// climbed. `project` gives `.none` for a point the camera cannot see at all, as one behind it. They take no input, so a
/// number over a button never takes its click. For a player who asked for less motion they fade where they are, and one
/// that stopped never moves again.
pub const Interface.hud_floaters := fn(
    interface: *mut Interface($State, $presenter),
    hud: *mut Hud,
    $project: fn(world: f32x3) -> ?f32x2,
    site: meta.Location = meta.caller(),
) {
    if interface.is_input() {
        return;
    }
    let line := interface.look().line_height(.body);
    let is_still := interface.state.given.preferences.has_reduced_motion;
    let around := interface.identity();
    for floater in hud.floaters.view() {
        if is_still {
            floater.rise = 0.0;
            floater.drift = 0.0;
        }
        let .some(point) := project(floater.anchor) else {
            continue;
        };
        let share := math.min(floater.age_seconds / floater.lifetime_seconds, 1.0);
        let rest := 1.0 - share;
        let eased := 1.0 - rest * rest;
        let climbed: f32x2 = .{ interface.pixels(floater.drift * eased), -interface.pixels(floater.rise * eased) };
        // The world is not mirrored with the interface.
        let foot := interface.state.unmirrored(point + climbed);

        // A panel beyond the surface would be pushed back onto its edge.
        if not interface.surface().contains(foot) {
            continue;
        }
        let label := floater.label.view();
        if floater.width_line != line {
            floater.width = math.ceil(interface.text_width(.body, label));
            floater.width_line = line;
        }
        let width := floater.width;
        let wanted: Rect = .{ x = foot.x - width * 0.5, y = foot.y - line, width, height = line };
        hud.pass_note(interface.pass());
        let bounds := hud.clear_of_placed(wanted);
        hud.placed_add(bounds);
        interface.opacity_begin(math.min(rest / FADE_SHARE, 1.0));
        // Named by its serial, which no string is made of.
        interface.identity_set(ui.id_ordinal(around, floater.serial));
        if interface.float_begin("floater", FLOAT, bounds, site) {
            interface.label(label, role_color(interface, floater.role));
            interface.panel_end();
        }
        interface.identity_set(around);
        interface.opacity_end();
    }
};

/// A bar `share` full with the middle of its bottom at `point`, in pixels. `id` is the entity's. Nothing shows for a
/// point beyond the surface, and it takes no input.
pub const Interface.hud_bar := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    hud: *mut Hud,
    point: f32x2,
    share: f32,
    options: BarOptions = .{},
    site: meta.Location = meta.caller(),
)
requires options.width > 0.0 and options.height > 0.0
{
    if interface.is_input() or (options.hides_full and share >= 1.0) or not interface.surface().contains(point) {
        return;
    }
    let size: f32x2 = .{ interface.pixels(options.width), interface.pixels(options.height) };
    // The world is not mirrored with the interface.
    let foot := interface.state.unmirrored(point);
    let wanted: Rect = .{ x = foot.x - size.x * 0.5, y = foot.y - size.y, width = size.x, height = size.y };
    hud.pass_note(interface.pass());
    if hud.bars < BARS_AVOIDED_MAX {
        hud.bars += 1;
        hud.placed_add(wanted);
    }
    if not interface.float_begin(id, FLOAT, wanted, site) {
        return;
    }
    let bounds := interface.place(size, false);
    if interface.is_drawn(bounds) {
        interface.track_draw(bounds, share, role_color(interface, options.role));
    }
    interface.panel_end();
};

const FLOAT: ui.Panel = .{ is_frameless = true, role = .body, align = .center, gap = 0.0 };

const role_color := fn(interface: *Interface($State, $presenter), role: Role) -> Color {
    let style := &interface.look().style;
    return switch role {
        case .accent: { style.accent };
        case .danger: { style.danger };
        case .text: { style.text.normal };
    };
};

/// Forgets what an earlier pass placed.
const Hud.pass_note := fn(hud: *mut Hud, pass: u64) {
    if hud.placed_pass != pass {
        hud.placed_pass = pass;
        hud.placed.clear();
        hud.bars = 0;
    }
};

/// Takes `rect` in at its place by `y`, the largest first.
const Hud.placed_add := fn(hud: *mut Hud, rect: Rect) {
    let mut place := hud.placed.count;
    while place > 0 and hud.placed[place - 1].y < rect.y limit iterations PLACED_MAX {
        place -= 1;
    }
    _ = hud.placed.insert(place, rect);
};

/// `wanted`, moved up until it covers nothing that this pass has placed. The rects come from the lowest on the screen
/// up. A move puts the floater just over the rect it covers, so every place it skips is covered by that one, and it
/// never lands on a rect that was before it in the order: one pass over them finds the lowest place that is clear.
const Hud.clear_of_placed := fn(hud: *Hud, wanted: Rect) -> Rect {
    let mut free := wanted;
    for other in hud.placed.view() {
        let shared := free.intersection(*other);
        if shared.width > 0.0 and shared.height > 0.0 {
            free.y = other.y - free.height;
        }
    }
    return free;
};
