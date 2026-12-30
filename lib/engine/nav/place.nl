//! The named places and lines of a map as data, and what a character means to do with them.
//!
//! ```nya
//! const PLACES := serde.nc_parse(nav.Places, file.embed("village.nc"), meta.arena())!.checked()!;
//! let mut errand: nav.Errand = .{ goal = .go_to("smithy"), near = 0.5, speed = 2.0 };
//! let velocity := errand.tick(&mut route, &PLACES, ground, position)!;
//! ```
scope place;

const .{ arena, convert, error, io, math, meta, text } := scope "std";
const .{ Ground, RouteRefusal } := scope "engine/nav/ground";

/// The corners of a route a walker keeps. A longer one is cut there and planned again from its end.
pub const ROUTE_CORNERS_MAX: u64 = 32;

/// How far ahead along a line a follower aims, in world units.
const LOOKAHEAD: f32 = 1.0;

/// Within this many seconds of the end a walker slows, so it arrives and does not overshoot.
const SLOWING_SECONDS: f32 = 0.4;

pub const Place := struct {
    name: String;
    position: f32x3;
    /// On xz, the way to face on arriving. Zero for no preference.
    facing: f32x2 = .{ 0.0, 0.0 };
    /// How far around counts as there for one who stays in it.
    radius: f32 = 0.0;
};

/// A line walked by the distance along it. A closed one runs from its last point back to its first.
pub const Lane := struct {
    name: String;
    is_closed: b8 = false;
    points: Slice(*f32x3);
};

/// What a map's file holds.
pub const Places := struct {
    places: Slice(*Place) = .{};
    lanes: Slice(*Lane) = .{};
};

/// What is wrong with a map's places and where.
pub const PlacesFault := struct {
    /// "places" or "lanes", and the entry's index there.
    list: String;
    index: u64;
    name: String;
    message: String;
};

pub const PlacesFault.format := fn(
    fault: *PlacesFault,
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    out.write(f"{fault.list}[{fault.index}] {fault.name:?}: {fault.message}")!;
};

/// `source` itself once every name is there and given once, every number is finite, no radius is below 0 and every lane
/// has two points. Called on a constant it fails the build.
pub const Places.checked := fn(source: Places) -> Result(Places, union { invalid: PlacesFault; }) {
    for index in 0 .. source.places.count {
        let place := &source.places[index];
        let message := if place.name.count == 0 {
            "a place needs a name"
        } else if not math.is_finite(place.position) or not math.is_finite(place.facing) {
            "its position or its facing is no finite number"
        } else if not math.is_finite(place.radius) or place.radius < 0 {
            "its radius is below 0 or no finite number"
        } else if let .some(first) := source.place(place.name) and not meta.same(first, place) {
            "another place has the name already"
        } else {
            ""
        };
        if message.count > 0 {
            return .error(.invalid(.{ list = "places", index, name = place.name, message }));
        }
    }
    for index in 0 .. source.lanes.count {
        let lane := &source.lanes[index];
        let message := if lane.name.count == 0 {
            "a lane needs a name"
        } else if lane.points.count < 2 {
            "a lane needs two points"
        } else if not lane.is_finite() {
            "one of its points is no finite number"
        } else if let .some(first) := source.lane(lane.name) and not meta.same(first, lane) {
            "another lane has the name already"
        } else {
            ""
        };
        if message.count > 0 {
            return .error(.invalid(.{ list = "lanes", index, name = lane.name, message }));
        }
    }
    return .value(source);
};

pub const Places.place := fn(places: *Places, name: String) -> ?*Place {
    for place in places.places {
        if place.name == name {
            return .some(place);
        }
    }
    return .none;
};

pub const Places.lane := fn(places: *Places, name: String) -> ?*Lane {
    for lane in places.lanes {
        if lane.name == name {
            return .some(lane);
        }
    }
    return .none;
};

/// `place`, found where `hint` says it stood last time by one comparison of names, and by a scan only when the map
/// changed since, which sets the hint again. A map gives each name once, as `checked` asks, so both find the same one.
const Places.place_hinted := fn(places: *Places, name: String, hint: *mut u32) -> ?*Place {
    if *hint < places.places.count and places.places[*hint].name == name {
        return .some(&places.places[*hint]);
    }
    for index in 0 .. places.places.count {
        if places.places[index].name == name {
            *hint = convert.exact(u32, index);
            return .some(&places.places[index]);
        }
    }
    return .none;
};

/// As `place_hinted`, for a lane.
const Places.lane_hinted := fn(places: *Places, name: String, hint: *mut u32) -> ?*Lane {
    if *hint < places.lanes.count and places.lanes[*hint].name == name {
        return .some(&places.lanes[*hint]);
    }
    for index in 0 .. places.lanes.count {
        if places.lanes[index].name == name {
            *hint = convert.exact(u32, index);
            return .some(&places.lanes[index]);
        }
    }
    return .none;
};

const Lane.is_finite := fn(lane: *Lane) -> b8 {
    for point in lane.points {
        if not math.is_finite(*point) {
            return false;
        }
    }
    return true;
};

/// From one point of a lane to the next, the way back to the first point included when it is closed.
const Lane.legs_count := fn(lane: *Lane) -> u64 {
    return if lane.is_closed { lane.points.count } else { lane.points.count - 1 };
};

const Lane.leg_end := fn(lane: *Lane, leg: u64) -> f32x3 {
    return lane.points[(leg + 1) % lane.points.count];
};

pub const Lane.length := fn(lane: *Lane) -> f32 {
    let mut length: f32 = 0.0;
    for leg in 0 .. lane.legs_count() {
        length += math.distance(lane.points[leg], lane.leg_end(leg));
    }
    return length;
};

/// The point `distance` along the lane, held at its ends when it is open and around again when it is closed.
pub const Lane.at := fn(lane: *Lane, distance: f32) -> f32x3 {
    return lane.point_at(distance, lane.length());
};

/// As `at`, for a caller that has the lane's `length` already.
const Lane.point_at := fn(lane: *Lane, distance: f32, length: f32) -> f32x3 {
    let mut left := lane.held(distance, length);
    for leg in 0 .. lane.legs_count() {
        let start := lane.points[leg];
        let end := lane.leg_end(leg);
        let leg_length := math.distance(start, end);
        if left < leg_length {
            return start + (end - start) * (left / leg_length);
        }
        left -= leg_length;
    }
    return lane.leg_end(lane.legs_count() - 1);
};

/// `distance` where a lane of this length has it. On a closed one it goes around, however many laps it is.
const Lane.held := fn(lane: *Lane, distance: f32, length: f32) -> f32 {
    if not lane.is_closed or length <= 0 {
        return math.clamp(distance, 0.0 ..= length);
    }
    let rest := math.fmod(distance, length);
    return if rest < 0 { math.min(rest + length, length) } else { rest };
};

/// The distance from `from` to `to` along the lane whose point lies nearest `position` on xz, the first of equally near
/// ones. On a closed lane `to` may lie up to one lap past the end.
const Lane.nearest := fn(lane: *Lane, position: f32x3, from: f32, to: f32) -> f32 {
    let legs := lane.legs_count();
    let mut nearest := from;
    let mut distance_least := f32.maximum;
    // How far along the lane the leg begins.
    let mut begin: f32 = 0.0;
    // Twice around a closed one, since the stretch may run over its start.
    let steps := if lane.is_closed { legs * 2 } else { legs };
    for step in 0 .. steps {
        if begin > to {
            break;
        }
        let start := lane.points[step % legs];
        let way := lane.leg_end(step % legs) - start;
        let length := math.length(way);
        let low := math.max(from - begin, 0.0);
        let high := math.min(to - begin, length);
        if length > 0 and low <= high {
            let flat := across(way);
            let flat_squared := math.dot(flat, flat);
            let share := if flat_squared > 0 {
                math.dot(across(position - start), flat) / flat_squared
            } else {
                0.0
            };
            let along := math.clamp(share * length, low ..= high);
            let distance := math.length(across(start + way * (along / length) - position));
            if distance < distance_least {
                nearest = begin + along;
                distance_least = distance;
            }
        }
        begin += length;
    }
    return nearest;
};

const across := fn(vector: f32x3) -> f32x2 {
    return .{ vector.x, vector.z };
};

// Errands.

/// A place or lane by its name, so a saved errand finds it as the map has it now.
pub const ErrandGoal := union {
    stand;
    go_to: String;
    /// From the lane's start to its end, around and around when it is closed.
    follow: String;
    /// Inside the place's radius, coming back only once out of it.
    stay_in: String;
};

@serialized
pub const ErrandState := enum u8 {
    moving = 0;
    /// There, or inside. No velocity until the errand changes or, staying in, the walker strayed.
    arrived = 1;
    /// The map has no such name, no ground is under the walker, or there was no memory for the way. It ends by itself
    /// once that does. A way that is shut is not this: the walker goes as near as it can, waits, and plans again when
    /// the ground changes.
    stuck = 2;
};

/// What one character means to do, saved with it.
pub const Errand := struct {
    goal: ErrandGoal = .stand;
    /// How close counts as there, on xz. Staying in, how far inside the edge it stops, at most half the way in.
    near: f32 = 0.5;
    speed: f32 = 1.0;
    state: ErrandState = .moving;
    /// How far along its lane it has come. It only grows, but by a whole lap on a closed one, and is held to the lane.
    progress: f32 = 0.0;
} requires math.is_finite(near) and near >= 0 and math.is_finite(speed) and speed >= 0 and math.is_finite(progress)
    and progress >= 0;

/// The way an errand is on. A document holds nothing of it, and the first tick after a load works it out again. A rewind
/// has to keep it, since a way worked out later, from farther on, may be another.
pub const ErrandRoute := struct {
    corners: f32x3[ROUTE_CORNERS_MAX] = meta.zero(f32x3[ROUTE_CORNERS_MAX]);
    corners_count: u32 = 0;
    next: u32 = 0;
    is_planned: b8 = false;
    /// Where it leads, so it is not walked for another errand.
    goal: f32x3 = .{ 0.0, 0.0, 0.0 };
    /// The revision of the ground it was planned on.
    revision: u64 = 0;
    /// Whether it stops short of the goal, because the way is shut.
    is_partial: b8 = false;
    /// Whether it had more corners than it keeps.
    is_cut: b8 = false;
    /// Why the errand is stuck.
    refusal: ?RouteRefusal = .none;
    /// Where its goal's place or lane stood in the map last time, so the tick finds it by one comparison of names.
    name_index: u32 = 0;
} requires corners_count <= ROUTE_CORNERS_MAX;

/// What a document holds of a route, so none that is damaged ever leads a walker.
pub const RouteWritten := struct {};

pub const ErrandRoute.written_as := fn() -> type {
    return RouteWritten;
};

pub const ErrandRoute.written := fn(_: *ErrandRoute) -> RouteWritten {
    return .{};
};

pub const ErrandRoute.from_written := fn(_: RouteWritten) -> ?ErrandRoute {
    return .some(.{});
};

pub const ErrandError := union {
    unknown_place: String;
    unknown_lane: String;
};

/// Moves the errand on for a walker at `position` and returns the velocity it asks for, on xz with y 0, since the
/// character's controller owns the height. It goes across `ground`, or straight there without one. A name the map does
/// not have is an error once, and stuck for as long as the map has none.
pub const Errand.tick := fn(
    errand: *mut Errand,
    route: *mut ErrandRoute,
    places: *Places,
    ground: ?*mut Ground,
    position: f32x3,
) -> Result(f32x3, ErrandError) {
    let still: f32x3 = .{ 0.0, 0.0, 0.0 };
    switch errand.goal {
        case .stand: {
            return still;
        };
        case .go_to(name): {
            if errand.state == .arrived {
                return still;
            }
            let .some(place) := places.place_hinted(name, &mut route.name_index) else {
                return if errand.stop() { .error(.unknown_place(name)) } else { .value(still) };
            };
            return errand.go_to(route, place, ground, position);
        };
        case .follow(name): {
            if errand.state == .arrived {
                return still;
            }
            let .some(lane) := places.lane_hinted(name, &mut route.name_index) else {
                return if errand.stop() { .error(.unknown_lane(name)) } else { .value(still) };
            };
            errand.state = .moving;
            return errand.follow(lane, position);
        };
        case .stay_in(name): {
            let .some(place) := places.place_hinted(name, &mut route.name_index) else {
                return if errand.stop() { .error(.unknown_place(name)) } else { .value(still) };
            };
            return errand.stay_in(place, position);
        };
    }
};

/// Whether it was not stuck before.
const Errand.stop := fn(errand: *mut Errand) -> b8 {
    let is_new := errand.state != .stuck;
    errand.state = .stuck;
    return is_new;
};

const Errand.go_to := fn(
    errand: *mut Errand,
    route: *mut ErrandRoute,
    place: *Place,
    ground: ?*mut Ground,
    position: f32x3,
) -> f32x3 {
    // Judged by where the place is now and not by the route's end, so one that moved is still arrived at.
    if math.length(across(place.position - position)) <= errand.near {
        errand.state = .arrived;
        return .{ 0.0, 0.0, 0.0 };
    }
    if not route.holds_for(ground, place.position) {
        route.plan(ground, position, place.position, errand.near);
    }
    if route.refusal is .some(_) {
        errand.state = .stuck;
        return .{ 0.0, 0.0, 0.0 };
    }
    errand.state = .moving;

    let last := route.corners_count - 1;
    while route.next < last
        and math.length(across(route.corners[route.next] - position)) <= errand.near limit iterations ROUTE_CORNERS_MAX
        {
            route.next += 1;
        }
    let is_last := route.next == last;
    let ends_short := route.is_partial or route.is_cut;
    let corner := if is_last and not ends_short { place.position } else { route.corners[route.next] };
    if is_last and ends_short and math.length(across(corner - position)) <= errand.near {
        // At the end of a cut route it plans on; at a shut way it waits for the ground to change.
        route.is_planned = not route.is_cut;
        return .{ 0.0, 0.0, 0.0 };
    }
    return errand.toward(position, corner, is_last);
};

/// Whether it still is what planning it again would give, for a walker on its way. A walker without ground may have
/// been carried to some, and memory may be free again, so those two refusals never last. A change of the ground makes
/// it plan again only while the ground has plans left for the tick, `GroundOptions.plans_per_tick`.
const ErrandRoute.holds_for := fn(route: *ErrandRoute, ground: ?*mut Ground, goal: f32x3) -> b8 {
    if not route.is_planned or math.distance(route.goal, goal) > 0 {
        return false;
    }
    if let .some(land) := ground and route.revision != land.grid.revision {
        // Over the tick's budget of plans, it keeps its way one more tick and asks again.
        return not land.plan_take();
    }
    let .some(refusal) := route.refusal else {
        return true;
    };
    return switch refusal {
        case .start_off_ground(_), .out_of_memory: { false };
        case .refused(why): { not (why is .out_of_memory) };
        case .goal_off_ground(_), .islands_apart(_): { true };
    };
};

const ErrandRoute.plan := fn(route: *mut ErrandRoute, ground: ?*mut Ground, from: f32x3, to: f32x3, near: f32) {
    let name_index := route.name_index;
    *route = .{ next = 1, is_planned = true, goal = to, name_index };
    let .some(land) := ground else {
        let straight: f32x3[2] = .{ from, to };
        corners_keep(route, straight[..]);
        return;
    };
    route.revision = land.grid.revision;
    let scratch := arena.scratch(context.allocator);
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    switch land.path_toward(scratch, from, to) {
        case .value(found): {
            corners_keep(route, found.corners);
            let end := found.corners[found.corners.count - 1];
            route.is_partial = math.length(across(end - to)) > near;
        };
        case .error(refusal): { route.refusal = .some(refusal); };
    }
};

const corners_keep := fn(route: *mut ErrandRoute, corners: Slice(*f32x3)) {
    for corner in corners[0 .. math.min(corners.count, ROUTE_CORNERS_MAX)] {
        route.corners[route.corners_count] = *corner;
        route.corners_count += 1;
    }
    route.is_cut = route.corners_count < corners.count;
};

const Errand.follow := fn(errand: *mut Errand, lane: *Lane, position: f32x3) -> f32x3 {
    let length := lane.length();
    // A save, or an edit of the lane, may have it past the end. Without its laps a walker that goes around for hours
    // keeps the precision of the first.
    errand.progress = lane.held(errand.progress, length);
    // Looked for only ahead of where it was, so it never walks the lane backwards.
    let reach := errand.progress + LOOKAHEAD * 2.0;
    let ahead := math.min(reach, if lane.is_closed { errand.progress + length } else { length });
    errand.progress = math.max(errand.progress, lane.nearest(position, errand.progress, ahead));
    let aim := errand.progress + LOOKAHEAD;
    let is_last := not lane.is_closed and aim >= length;
    if is_last and math.length(across(lane.point_at(length, length) - position)) <= errand.near {
        errand.progress = length;
        errand.state = .arrived;
        return .{ 0.0, 0.0, 0.0 };
    }
    return errand.toward(position, lane.point_at(aim, length), is_last);
};

const Errand.stay_in := fn(errand: *mut Errand, place: *Place, position: f32x3) -> f32x3 {
    let away := math.length(across(place.position - position));
    // A place without a radius counts as there as near as an errand to it does.
    let radius := math.max(place.radius, errand.near);
    // It stops some way inside, so it does not hover on the edge, and before the middle, which it would step over.
    let inner := math.max(radius - errand.near, radius * 0.5);
    if away > radius {
        errand.state = .moving;
    } else if errand.state != .moving or away <= inner {
        errand.state = .arrived;
    }
    if errand.state == .arrived {
        return .{ 0.0, 0.0, 0.0 };
    }
    return errand.toward(position, place.position, true);
};

const Errand.toward := fn(errand: *Errand, position: f32x3, target: f32x3, is_last: b8) -> f32x3 {
    let offset := across(target - position);
    let away := math.length(offset);
    if away <= 0 {
        return .{ 0.0, 0.0, 0.0 };
    }
    let slowing := errand.speed * SLOWING_SECONDS;
    let pace := if is_last and away < slowing { errand.speed * (away / slowing) } else { errand.speed };
    let velocity := offset * (pace / away);
    return .{ velocity.x, 0.0, velocity.y };
};
