//! Where a flat world is looked at from: a camera, how it follows, shakes and passes over into another one.
scope camera;

const convert := scope "std/convert";
const hash := scope "std/hash";
const math := scope "std/math";
const meta := scope "std/meta";
const settings := scope "engine/settings";
pub const .{ Rect } := scope "std/rect";

/// From the top left clockwise.
pub const Rect.corners := fn(area: *Rect) -> f32x2[4] {
    let near := area.near();
    let far := area.far();
    return .{ near, .{ far.x, near.y }, far, .{ near.x, far.y } };
};

/// As a draw takes it.
pub const size_in_pixels := fn(size: u32x2) -> f32x2 {
    return .{ convert.round_nearest(f32, size.x), convert.round_nearest(f32, size.y) };
};

/// Straight down at the world, y down as on the screen.
pub const TopDown := struct {
    /// The world's point in the middle of the target, not in its corner.
    position: f32x2 = .{ 0.0, 0.0 };
    /// Pixels a world unit. The middle stays where it is.
    zoom: f32 = 1.0;
    /// Radians clockwise, about the middle.
    rotation: f32 = 0.0;
};

/// The same world seen along its diagonal, so a square tile is drawn as a diamond.
pub const Isometric := struct {
    /// The tile in the middle of the target, between two where it has a fraction.
    position: f32x2 = .{ 0.0, 0.0 };
    zoom: f32 = 1.0;
    /// A whole diamond in pixels, at zoom 1.
    tile: f32x2 = .{ 64.0, 32.0 };
};

pub const Camera := union {
    @implicit top_down: TopDown;
    @implicit isometric: Isometric;
};

/// World to screen: `right` and `down` are where the world's x and y go, `offset` is added after.
pub const View := struct {
    right: f32x2 = .{ 1.0, 0.0 };
    down: f32x2 = .{ 0.0, 1.0 };
    offset: f32x2 = .{ 0.0, 0.0 };
};

/// A zoom or a tile of no size would put the whole world on one point and has no way back, so it counts as unset.
const positive_or := fn(value: f32, fallback: f32) -> f32 {
    return if math.is_finite(value) and value > 0.0 { value } else { fallback };
};

/// A place or a turn that is no number would reach every pixel, so it counts as none.
const finite_or_zero := fn(value: f32) -> f32 {
    return if math.is_finite(value) { value } else { 0.0 };
};

/// Finite places far enough apart still have no finite middle, and a follower that took one would never come back.
const finite_or := fn(value: f32x2, before: f32x2) -> f32x2 {
    return if math.is_finite(value) { value } else { before };
};

/// `size` is the target's, in pixels.
pub const Camera.view := fn(camera: *Camera, size: f32x2) -> View {
    let mut view: View = .{};
    let mut position: f32x2 = .{ 0.0, 0.0 };
    switch *camera {
        case .top_down(stated): {
            let zoom := positive_or(stated.zoom, 1.0);
            let rotation := finite_or_zero(stated.rotation);
            let cosine := math.cos(rotation) * zoom;
            let sine := math.sin(rotation) * zoom;
            view.right = .{ cosine, sine };
            view.down = .{ -sine, cosine };
            position = stated.position;
        };
        case .isometric(stated): {
            let zoom := positive_or(stated.zoom, 1.0);
            let half_width := positive_or(stated.tile.x, 64.0) * 0.5 * zoom;
            let half_height := positive_or(stated.tile.y, 32.0) * 0.5 * zoom;
            view.right = .{ half_width, half_height };
            view.down = .{ -half_width, half_height };
            position = stated.position;
        };
    }
    position = .{ finite_or_zero(position.x), finite_or_zero(position.y) };
    view.offset = size * 0.5 - view.right * position.x - view.down * position.y;
    return view;
};

pub const View.to_screen := fn(view: *View, world: f32x2) -> f32x2 {
    return view.right * world.x + view.down * world.y + view.offset;
};

pub const View.to_world := fn(view: *View, screen: f32x2) -> f32x2 {
    let determinant := view.right.x * view.down.y - view.down.x * view.right.y;
    let from := screen - view.offset;
    return .{
        (view.down.y * from.x - view.down.x * from.y) / determinant,
        (view.right.x * from.y - view.right.y * from.x) / determinant,
    };
};

/// Between two cameras, `share` 0 being `from`. The zoom passes by ratio, so it looks as fast at both ends, and the
/// rotation takes the shorter way round.
pub const blend := fn(from: *TopDown, to: *TopDown, share: f32) -> TopDown {
    let from_zoom := positive_or(from.zoom, 1.0);
    let to_zoom := positive_or(to.zoom, 1.0);
    let from_rotation := finite_or_zero(from.rotation);
    return .{
        position = math.lerp(from.position, to.position, share),
        zoom = from_zoom * math.pow(to_zoom / from_zoom, share),
        rotation = from_rotation + math.angle_wrap(finite_or_zero(to.rotation) - from_rotation) * share,
    };
};

/// A camera's shake as trauma, after Eiserloh, "Juicing Your Cameras With Math", GDC 2016: a hit adds trauma, time
/// takes it away, and the camera moves by its square, so a nudge hardly shows and a run of hits jolts. The noise is
/// smooth.
///
/// ```nya
/// shake.add(0.3); // on a hit
/// shake.update(tick.seconds); // every tick
/// let jolt := shake.sample();
/// camera.position += jolt.xy;
/// camera.rotation += jolt.z;
/// ```
pub const Shake := struct {
    /// 0 to 1.
    trauma: f32 = 0.0;
    /// Trauma lost a second.
    decay: f32 = 1.0;
    /// At full trauma, in world units and in radians.
    offset_max: f32 = 16.0;
    roll_max: f32 = 0.05;
    /// How often the noise turns a second. A few tens rattle, a few sway.
    frequency: f32 = 20.0;
    seconds: f32 = 0.0;
    /// Two cameras of different seeds do not shake in step.
    seed: u32 = 0;
};

pub const Shake.add := fn(shake: *mut Shake, trauma: f32)
requires trauma >= 0.0
{
    shake.trauma = math.min(1.0, shake.trauma + trauma);
};

pub const Shake.update := fn(shake: *mut Shake, seconds: f32) {
    shake.seconds += seconds;
    shake.trauma = math.max(0.0, shake.trauma - shake.decay * seconds);
    if shake.trauma == 0.0 {
        // At rest nothing shows, and a time that grew for hours would make the next shake jerk.
        shake.seconds = 0.0;
    }
};

/// What to add to the camera: x, y and a roll. Nothing for a player who asked for less motion.
pub const Shake.sample := fn(shake: *Shake) -> f32x3 {
    if shake.trauma <= 0.0 or settings.accessibility().reduced_motion {
        return .{ 0.0, 0.0, 0.0 };
    }
    let amount := shake.trauma * shake.trauma;
    let moment := shake.seconds * shake.frequency;
    return .{
        shake_noise(moment, 0, shake.seed) * shake.offset_max * amount,
        shake_noise(moment, 1, shake.seed) * shake.offset_max * amount,
        shake_noise(moment, 2, shake.seed) * shake.roll_max * amount,
    };
};

/// -1 to 1: hashed values at whole moments, eased between.
const shake_noise := fn(moment: f32, lane: u32, seed: u32) -> f32 {
    let step := math.floor(moment);
    let into := moment - step;
    let eased := into * into * (3.0 - 2.0 * into);
    let index := convert.truncate(u32, convert.saturate(u64, step));
    return math.lerp(shake_value(index, lane, seed), shake_value(index +% 1, lane, seed), eased);
};

const shake_value := fn(index: u32, lane: u32, seed: u32) -> f32 {
    let key: u32[2] = .{ index, lane };
    let bits := convert.truncate(u32, hash.wyhash(meta.bytes(&key), seed));
    return convert.round_nearest(f32, bits) / 2147483648.0 - 1.0;
};

/// How a camera follows what it is pointed at: a zone the targets move in without moving it, a lead along their
/// velocity, several framed at once, and an area the view stays inside of.
///
/// ```nya
/// let mut follower := render2d.Follower.create(camera); // once, and again on a cut
/// camera = follower.update(&FOLLOW, targets, velocities, view_size, tick.seconds);
/// ```
pub const Follow := struct {
    /// Half the zone about the focus, in world units.
    dead_zone: f32x2 = .{ 0.0, 0.0 };
    /// How fast the focus closes in once the targets left the zone, a `math.damp_share` rate.
    rate: f32 = 8.0;
    /// The view leads by the targets' mean velocity times this many seconds.
    look_ahead_seconds: f32 = 0.0;
    /// In world units.
    look_ahead_max: f32 = 0.0;
    look_ahead_rate: f32 = 4.0;
    /// Several targets are framed within these. One alone keeps the zoom there is.
    zoom_min: f32 = 0.25;
    zoom_max: f32 = 4.0;
    zoom_rate: f32 = 4.0;
    /// World units kept free around framed targets.
    padding: f32 = 0.0;
    /// The view stays inside, or centered where it is wider than the area.
    bounds: ?Rect = .none;
} requires rate > 0.0 and look_ahead_rate > 0.0 and zoom_rate > 0.0 and zoom_min > 0.0 and zoom_min <= zoom_max;

pub const Follower := struct {
    focus: f32x2 = .{ 0.0, 0.0 };
    look_ahead: f32x2 = .{ 0.0, 0.0 };
    zoom: f32 = 1.0;
};

pub const Follower.create := fn(camera: TopDown) -> Follower {
    let position := camera.position;
    return .{
        focus = .{ finite_or_zero(position.x), finite_or_zero(position.y) },
        zoom = positive_or(camera.zoom, 1.0),
    };
};

/// Where the focus goes along one axis: it stays while `center` is within `half` of it.
const zone_goal := fn(focus: f32, center: f32, half: f32) -> f32 {
    return if center > focus + half {
        center - half
    } else if center < focus - half {
        center + half
    } else {
        focus
    };
};

const bound := fn(position: f32, start: f32, extent: f32, half: f32) -> f32 {
    return if extent <= 2.0 * half {
        start + 0.5 * extent
    } else {
        let low := start + half;
        // Rounding can put the far end before the near one where the view is all but as wide as the area.
        math.clamp(position, low ..= math.max(low, start + extent - half))
    };
};

const bound_to := fn(area: ?Rect, position: f32x2, half: f32x2) -> f32x2 {
    let .some(inside) := area else {
        return position;
    };
    let is_area := math.is_finite(f32x4.{ inside.x, inside.y, inside.width, inside.height });
    if not is_area {
        return position;
    }
    return .{ bound(position.x, inside.x, inside.width, half.x), bound(position.y, inside.y, inside.height, half.y) };
};

/// `velocities` is empty or as long as `targets`; `size` is the view's in pixels. Without targets it stays, and one
/// whose place or velocity is no finite number is passed over.
pub const Follower.update := fn(
    follower: *mut Follower,
    follow: *Follow,
    targets: Slice(*f32x2),
    velocities: Slice(*f32x2),
    size: f32x2,
    seconds: f32,
) -> TopDown
requires (velocities.count == 0 or velocities.count == targets.count)
    and size.x > 0.0 and size.y > 0.0 and seconds >= 0.0
{
    let mut framed: u64 = 0;
    let mut low: f32x2 = .{ f32.infinity, f32.infinity };
    let mut high: f32x2 = .{ -f32.infinity, -f32.infinity };
    let mut velocity: f32x2 = .{ 0.0, 0.0 };
    for index in 0 .. targets.count {
        let moving: f32x2 = if velocities.count > 0 { velocities[index] } else { .{ 0.0, 0.0 } };
        if not (math.is_finite(targets[index]) and math.is_finite(moving)) {
            continue;
        }
        framed += 1;
        low = math.min(low, targets[index]);
        high = math.max(high, targets[index]);
        velocity += moving;
    }
    if framed > 0 {
        velocity = velocity / convert.round_nearest(f32, framed);
        // The box's middle and not the mean, so a crowd on one side does not push the one on the other out of view.
        let center := (low + high) * 0.5;
        let goal: f32x2 = .{
            zone_goal(follower.focus.x, center.x, follow.dead_zone.x),
            zone_goal(follower.focus.y, center.y, follow.dead_zone.y),
        };
        let focus := math.lerp(follower.focus, goal, math.damp_share(follow.rate, seconds));
        follower.focus = finite_or(focus, follower.focus);
        // A view that swings ahead is the motion some players ask to be spared.
        let mut lead := velocity * follow.look_ahead_seconds;
        if settings.accessibility().reduced_motion {
            lead = .{ 0.0, 0.0 };
        }
        let distance := math.length(lead);
        if distance > follow.look_ahead_max {
            lead = lead * (follow.look_ahead_max / distance);
        }
        let look_ahead := math.lerp(follower.look_ahead, lead, math.damp_share(follow.look_ahead_rate, seconds));
        follower.look_ahead = finite_or(look_ahead, follower.look_ahead);
        if framed > 1 {
            let padding := 2.0 * follow.padding;
            let span := high - low + f32x2.{ padding, padding };
            let fit_x := if span.x > 0.0 { size.x / span.x } else { follow.zoom_max };
            let fit_y := if span.y > 0.0 { size.y / span.y } else { follow.zoom_max };
            let zoom := math.clamp(math.min(fit_x, fit_y), follow.zoom_min ..= follow.zoom_max);
            follower.zoom = math.lerp(follower.zoom, zoom, math.damp_share(follow.zoom_rate, seconds));
        }
    }
    let half := size / (2.0 * follower.zoom);
    // The focus as well as the view, so a target that turns back at an edge moves the view at once.
    follower.focus = bound_to(follow.bounds, follower.focus, half);
    return .{ position = bound_to(follow.bounds, follower.focus + follower.look_ahead, half), zoom = follower.zoom };
};
