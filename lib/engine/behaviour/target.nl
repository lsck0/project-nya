//! Whom to aim at: picking a target, holding on to it, stepping to the next one on a side, and helping a stick's aim.
scope target;

const .{ convert, handle, live, log, math } := scope "std";
const shown := scope "engine/shown";

pub const Targeting := struct {
    /// Past it nothing is a target, not even a held one.
    range: f32;
    /// Half the cone around the facing in radians, pi for all around.
    cone_half_angle: f32;
    /// What being near, being straight ahead and a candidate's own threat each add to a score.
    distance_weight: f32 = 1.0;
    angle_weight: f32 = 1.0;
    threat_weight: f32 = 0.0;
    /// How much more a challenger must score to take a soft lock, so it does not flicker.
    hysteresis: f32 = 0.1;
    /// How near the aim's line to a target a stick's aim is helped, in radians. The help fades toward its edge.
    assist_angle: f32 = 0.15;
    /// The share of the aim's speed taken away right on the target.
    assist_slowdown: f32 = 0.0;
    /// How hard the aim is pulled over, as a share of the gap a second.
    assist_pull: f32 = 0.0;
} requires range > 0 and cone_half_angle > 0 and cone_half_angle <= math.pi and distance_weight >= 0
    and angle_weight >= 0 and threat_weight >= 0 and hysteresis >= 0 and assist_angle > 0 and assist_angle <= math.pi
    and assist_slowdown >= 0 and assist_slowdown <= 1 and assist_pull >= 0;

pub const Viewer := struct {
    position: f32x3;
    facing: f32x3;
    /// The axis sides turn around, left being counterclockwise seen from its tip. A 2D world with y down passes
    /// `.{ 0.0, 0.0, -1.0 }`.
    up: f32x3 = .{ 0.0, 1.0, 0.0 };
} requires math.dot(facing, facing) > 0 and math.dot(up, up) > 0;

pub const Candidate := struct(E: type) {
    entity: handle.Handle(E);
    position: f32x3;
    threat: f32 = 0.0;
};

pub const Hold := enum u8 {
    /// Picks again each tick inside the cone, and changes only for one better by `Targeting.hysteresis`.
    soft;
    /// Keeps its target anywhere within range, and picks again once it is gone.
    hard;
};

const CANDIDATES: u64 = 0;
const FAR: u64 = 1;
const ASIDE: u64 = 2;
const CHANGES: u64 = 3;
const SCORE: u64 = 4;
const FREE: u64 = 0;
const LOCKED: u64 = 1;

pub const Lock.KIND: live.Kind = .{
    name = "behaviour lock",
    numbers = .{
        .{ name = "candidates" },
        .{ name = "out of range" },
        .{ name = "outside the cone" },
        .{ name = "target changes" },
        .{ name = "score in thousandths" },
    },
    states = .{ "free", "locked" },
};

/// One viewer's lock. A handle is this run's, so a program saves only `hold`.
pub const Lock := struct(E: type) {
    hold: Hold = .soft;
    target: ?handle.Handle(E) = .none;
    /// What the target scored when last looked at.
    score: f32 = 0.0;
    /// What the last pick chose from, and how many of those were no target and why.
    candidates: u32 = 0;
    out_of_range: u32 = 0;
    outside_cone: u32 = 0;
    /// How often the target changed.
    changes: u32 = 0;
};

pub const Lock.show := fn(lock: *Lock($E), object: live.Object) {
    context.live.state_set(object, if lock.target is .none { FREE } else { LOCKED });
    context.live.set(object, CANDIDATES, lock.candidates);
    context.live.set(object, FAR, lock.out_of_range);
    context.live.set(object, ASIDE, lock.outside_cone);
    context.live.set(object, CHANGES, lock.changes);
    // One of little worth can score below zero, which reads as 0.
    context.live.set(object, SCORE, shown.thousandths(lock.score));
};

const Lock.take := fn(lock: *mut Lock($E), hold: Hold, target: ?handle.Handle(E), score: f32) {
    if target != lock.target {
        lock.changes = math.add_saturate(lock.changes, 1);
        log.debug("a lock changed its target", .{ from = lock.target, to = target, score });
    }
    lock.hold = hold;
    lock.target = target;
    lock.score = score;
};

pub const Miss := enum u8 {
    out_of_range;
    outside_cone;
};

/// How good a target `candidate` is, the higher the better, or why it is none.
pub const Targeting.score := fn(targeting: *Targeting, viewer: Viewer, candidate: *Candidate($E)) -> Result(f32, Miss) {
    let offset := candidate.position - viewer.position;
    let distance := math.length(offset);
    if distance > targeting.range {
        return .error(.out_of_range);
    }
    let angle := angle_between(viewer.facing, offset);
    if angle > targeting.cone_half_angle {
        return .error(.outside_cone);
    }
    return .value(targeting.score_at(distance, angle, candidate));
};

/// Behind the viewer the angle adds nothing, and takes nothing away.
const Targeting.score_anywhere := fn(
    targeting: *Targeting,
    viewer: Viewer,
    candidate: *Candidate($E),
) -> Result(f32, Miss) {
    let offset := candidate.position - viewer.position;
    let distance := math.length(offset);
    if distance > targeting.range {
        return .error(.out_of_range);
    }
    return .value(targeting.score_at(distance, angle_between(viewer.facing, offset), candidate));
};

/// The score of a candidate in range, from its distance and its angle off the facing, each found once.
const Targeting.score_at := fn(targeting: *Targeting, distance: f32, angle: f32, candidate: *Candidate($E)) -> f32 {
    let near := 1.0 - distance / targeting.range;
    let ahead := math.max(1.0 - angle / targeting.cone_half_angle, 0.0);
    return targeting.distance_weight * near + targeting.angle_weight * ahead + targeting.threat_weight * candidate.threat;
};

/// Brings `lock` up to this tick's candidates and returns its target. Of equal ones the one in the lower slot wins.
pub const Targeting.pick := fn(
    targeting: *Targeting,
    viewer: Viewer,
    candidates: Slice(*Candidate($E)),
    lock: *mut Lock(E),
) -> ?handle.Handle(E) {
    let current := find(candidates, lock.target);
    if lock.hold == .hard and let .some(held) := current
        and let .value(score) := targeting.score_anywhere(viewer, held)
        {
            lock.take(.hard, lock.target, score);
            return lock.target;
        }

    lock.candidates = convert.exact(u32, candidates.count);
    lock.out_of_range = 0;
    lock.outside_cone = 0;
    let mut best: ?*Candidate(E) = .none;
    let mut best_score: f32 = 0.0;
    for candidate in candidates {
        let score := switch targeting.score(viewer, candidate) {
            case .value(found): { found };
            case .error(miss): {
                switch miss {
                    case .out_of_range: { lock.out_of_range += 1; };
                    case .outside_cone: { lock.outside_cone += 1; };
                }
                continue;
            };
        };
        let is_better := if let .some(other) := best {
            score > best_score or (score == best_score and is_before(candidate.entity, other.entity))
        } else {
            true
        };
        if is_better {
            best = .some(candidate);
            best_score = score;
        }
    }

    if lock.hold == .soft and let .some(held) := current and let .value(score) := targeting.score(viewer, held)
        and best_score <= score + targeting.hysteresis
        {
            lock.take(.soft, lock.target, score);
            return lock.target;
        }
    lock.take(lock.hold, if let .some(found) := best { .some(found.entity) } else { .none }, best_score);
    return lock.target;
};

/// As the viewer sees it.
pub const Side := enum u8 {
    left;
    right;
};

/// Moves the lock to the next target on `side` of the current one, or of the facing without one, and holds it hard, as
/// the player chose it. `.none`, the lock as it was, when nothing is there.
pub const Targeting.next := fn(
    targeting: *Targeting,
    viewer: Viewer,
    candidates: Slice(*Candidate($E)),
    side: Side,
    lock: *mut Lock(E),
) -> ?handle.Handle(E) {
    let frame := viewer.frame();
    let from := if let .some(current) := find(candidates, lock.target) { frame.bearing(current.position) } else { 0.0 };
    let mut nearest: ?*Candidate(E) = .none;
    let mut turn_least: f32 = 0.0;
    let mut nearest_score: f32 = 0.0;
    for candidate in candidates {
        let .value(score) := targeting.score(viewer, candidate) else {
            continue;
        };
        // The short way around, also across the line behind the viewer.
        let turned := math.angle_wrap(frame.bearing(candidate.position) - from);
        let turn := if side == .left { turned } else { -turned };
        // In line with the current one is on neither side.
        if .some(candidate.entity) == lock.target or turn <= 0 {
            continue;
        }
        let is_nearer := if let .some(other) := nearest {
            turn < turn_least or (turn == turn_least and is_before(candidate.entity, other.entity))
        } else {
            true
        };
        if is_nearer {
            nearest = .some(candidate);
            turn_least = turn;
            nearest_score = score;
        }
    }
    let .some(found) := nearest else {
        return .none;
    };
    lock.take(.hard, .some(found.entity), nearest_score);
    return lock.target;
};

/// What `Frame.bearing` asks of the viewer alone, found once for all the candidates of a pick.
const Frame := struct {
    position: f32x3;
    up: f32x3;
    /// The facing with its height taken out, and whether nothing of it is left.
    facing: f32x3;
    has_no_facing: b8;
};

const Viewer.frame := fn(viewer: Viewer) -> Frame {
    let up := math.normalize(viewer.up);
    let facing := viewer.facing - up * math.dot(viewer.facing, up);
    return .{ position = viewer.position, up, facing, has_no_facing = math.length(facing) <= 0 };
};

/// The angle from the facing to `point` around `up`, positive to the left. Flat, so height does not tilt it.
const Frame.bearing := fn(frame: Frame, point: f32x3) -> f32 {
    let offset := point - frame.position;
    let toward := offset - frame.up * math.dot(offset, frame.up);
    if math.length(toward) <= 0 or frame.has_no_facing {
        return 0.0;
    }
    return math.atan2(math.dot(math.cross(frame.facing, toward), frame.up), math.dot(frame.facing, toward));
};

const angle_between := fn(facing: f32x3, offset: f32x3) -> f32 {
    if math.length(offset) <= 0 {
        return 0.0;
    }
    return math.acos(math.clamp(math.dot(math.normalize(facing), math.normalize(offset)), -1.0 ..= 1.0));
};

const find := fn(candidates: Slice(*Candidate($E)), entity: ?handle.Handle(E)) -> ?*Candidate(E) {
    for candidate in candidates {
        if .some(candidate.entity) == entity {
            return .some(candidate);
        }
    }
    return .none;
};

const is_before := fn(left: handle.Handle($E), right: handle.Handle(E)) -> b8 {
    return left.slot < right.slot or (left.slot == right.slot and left.generation < right.generation);
};

/// What the help does to one tick's aim. Its default is no help.
pub const Assist := struct {
    /// The share of the aim's speed to take away.
    slowdown: f32 = 0.0;
    /// Added to the aim's direction a second, across it.
    pull: f32x3 = .{ 0.0, 0.0, 0.0 };
};

/// The help for a stick that aims along `aim` past a target. A mouse or a finger points where the player means, so do
/// not ask this for them.
pub const Targeting.assist := fn(targeting: *Targeting, viewer: f32x3, aim: f32x3, target: f32x3) -> Assist {
    let offset := target - viewer;
    let distance := math.length(offset);
    if distance <= 0 or distance > targeting.range or math.length(aim) <= 0 {
        return .{};
    }
    let along := math.normalize(aim);
    let angle := angle_between(along, offset);
    if angle >= targeting.assist_angle {
        return .{};
    }
    let strength := 1.0 - angle / targeting.assist_angle;
    // Only the part across the aim turns it.
    let toward := offset / distance;
    return .{
        slowdown = targeting.assist_slowdown * strength,
        pull = (toward - along * math.dot(toward, along)) * (targeting.assist_pull * strength),
    };
};
