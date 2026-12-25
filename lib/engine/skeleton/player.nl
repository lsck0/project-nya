//! What a character plays: a clip and the change from the one before, layers over parts of the body, marks in the clips,
//! and the root's travel handed to the character.
//!
//! ```nya
//! hero.play(skeleton, clip_id("run"), .{ fade = 0.2 });
//! hero.layers[0] = .{ animator = aiming, mask = Mask.under(bone_id("spine")) };
//!
//! // once per tick
//! hero.update(skeleton, tick.seconds, .{ marks = FOOTSTEPS });
//! for signal in hero.signals.view() { ... }
//! // once per frame
//! let mut pose := hero.pose(skeleton, frame.alpha);
//! bend(skeleton, &mut pose, .{ root = shoulder, mid = elbow, end = hand }, target, pole)!;
//! ```
scope player;

const convert := scope "std/convert";
const iter := scope "std/iter";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const shown := scope "engine/shown";
const .{
    Animator,
    BONES_MAX,
    BoneId,
    Clip,
    ClipId,
    Inertializer,
    Pose,
    Skeleton,
    transform_blend,
} := scope "engine/skeleton";

pub const LAYERS_MAX: u32 = 4;

/// What one update can report. More are dropped, counted and logged.
pub const SIGNALS_MAX: u32 = 18;

const EPSILON: f32 = 1e-6;

/// Parts of the body a mask names.
pub const MASK_PARTS_MAX: u32 = 8;

/// Clips on their way out at once. The oldest of more is cut, which shows as a jump where so many changes come within the
/// time of one fade.
pub const FADES_MAX: u32 = 4;

/// How often one update goes round a clip for its marks and the root's travel. Only a step far longer than the clip goes
/// round more often, and what it passed after that is lost.
const TURNS_MAX: u32 = 64;

/// `bone` and everything below it.
pub const MaskPart := struct {
    bone: BoneId;
    weight: f32;
} requires weight >= 0.0 and weight <= 1.0;

/// How much of each bone a layer has. By name, so it stays what it was when the model is loaded again.
pub const Mask := struct {
    /// Of the bones no part holds.
    weight: f32 = 0.0;
    /// A bone goes by the part nearest above it.
    parts: list.Fixed(MaskPart, MASK_PARTS_MAX) = .{};
} requires weight >= 0.0 and weight <= 1.0;

pub const Mask.all := fn(weight: f32 = 1.0) -> Mask {
    return .{ weight };
};

/// `bone` and everything below it: `Mask.under(bone_id("spine"))`.
pub const Mask.under := fn(bone: BoneId, weight: f32 = 1.0) -> Mask {
    let mut mask: Mask = .{};
    _ = mask.parts.push(.{ bone, weight });
    return mask;
};

pub const Mask.set_under := fn(mask: *mut Mask, bone: BoneId, weight: f32) -> Result(void, union { full; }) {
    for part in mask.parts.view() {
        if part.bone == bone {
            part.weight = weight;
            return;
        }
    }
    mask.parts.push(.{ bone, weight })!;
};

pub const Mask.weights := fn(mask: *Mask, skeleton: *Skeleton) -> f32[BONES_MAX] {
    let mut weights: f32[BONES_MAX] = .{};
    mask.weights_into(skeleton, &mut weights);
    return weights;
};

/// `weights` written into `out`, for the bones of the skeleton and no others.
pub const Mask.weights_into := fn(mask: *Mask, skeleton: *Skeleton, out: *mut f32[BONES_MAX]) {
    for (index, bone) in skeleton.bones |> iter.enumerate() {
        out[index] = if let .some(parent) := bone.parent { out[parent] } else { mask.weight };
        for part in mask.parts.view() {
            if part.bone == bone.id {
                out[index] = part.weight;
            }
        }
    }
};

/// `amount` of the way to `onto`, times the mask, bone by bone. A bone the mask leaves out costs nothing.
pub const Pose.blend_masked := fn(from: *Pose, onto: *Pose, amount: f32, skeleton: *Skeleton, mask: *Mask) -> Pose {
    let weights := mask.weights(skeleton);
    let mut mixed: Pose = .{ bone_count = math.min(from.bone_count, onto.bone_count) };
    for bone in 0 .. mixed.bone_count {
        mixed.local[bone] = transform_blend(from.local[bone], onto.local[bone], amount * weights[bone]);
    }
    return mixed;
};

/// `blend_masked` into `pose` itself. A mask of no parts has one weight for every bone, which needs no table.
pub const Pose.blend_masked_onto := fn(pose: *mut Pose, onto: *Pose, amount: f32, skeleton: *Skeleton, mask: *Mask) {
    pose.bone_count = math.min(pose.bone_count, onto.bone_count);
    // A bone the skeleton lacks has no weight, so it stays as it is.
    let count := math.min(u64.(pose.bone_count), skeleton.bones.count);
    if mask.parts.count == 0 {
        let share := amount * mask.weight;
        for bone in 0 .. count {
            pose.local[bone] = transform_blend(pose.local[bone], onto.local[bone], share);
        }
        return;
    }
    let mut weights := meta.unwritten(f32[BONES_MAX]);
    mask.weights_into(skeleton, &mut weights);
    for bone in 0 .. count {
        pose.local[bone] = transform_blend(pose.local[bone], onto.local[bone], amount * weights[bone]);
    }
};

/// A clip over the base, where the mask lets it.
pub const Layer := struct {
    animator: Animator = .{};
    mask: Mask = Mask.all();
    /// For the layer as a whole, which a fade moves. At 0 its clock stands still.
    weight: f32 = 1.0;
} requires weight >= 0.0 and weight <= 1.0;

/// A moment in a clip: a footstep, the frame a blow lands.
pub const Mark := struct {
    clip: ClipId;
    seconds: f32;
    /// The game's own.
    id: u32;
};

pub const Signal := union {
    mark: struct { clip: ClipId; id: u32; };
    /// Went round so many times in one update, which is more than once only where a step is longer than the clip.
    looped: struct { clip: ClipId; turns: u32; };
    finished: ClipId;
};

/// How far the root went in an update, as seen by the character at its start, so a turning walk goes forward and a
/// little to the left.
pub const RootMotion := struct {
    position: f32x3 = .{ 0, 0, 0 };
    rotation: math.Quaternion = math.Quaternion.identity;
};

/// First `first`, and then `second` from wherever that left the character.
const RootMotion.then := fn(first: RootMotion, second: RootMotion) -> RootMotion {
    return .{
        position = first.position + first.rotation.rotate(second.position),
        rotation = first.rotation * second.rotation,
    };
};

const RootMotion.mixed := fn(from: RootMotion, onto: RootMotion, share: f32) -> RootMotion {
    return .{
        position = math.lerp(from.position, onto.position, share),
        rotation = from.rotation.slerp(onto.rotation, share),
    };
};

/// Which bone carries the travel, and how much of it goes to the character instead of the pose.
pub const Root := struct {
    bone: BoneId;
    /// By axis, normally `.{ 1, 0, 1 }`: the feet's height stays in the clip.
    axes: f32x3 = .{ 1, 0, 1 };
    /// Without it the root turns in the pose alone, and the travel is the clip's as it is.
    takes_rotation: b8 = false;
};

pub const Change := enum u8 {
    /// Both clips play and are mixed.
    crossfade;
    /// Through `UpdateOptions.inertializer`, `engine/skeleton/inertial`. An update that is given none fades across.
    inertial;
};

pub const PlayOptions := struct {
    is_looping: b8 = true;
    /// Seconds from what plays now. 0 cuts, as for a blow.
    fade: f32 = 0.0;
    change: Change = .crossfade;
    /// Below 0 from the clip's end backward.
    speed: f32 = 1.0;
    /// Also when the clip is the one that plays. Without it `play` may be called every tick.
    restarts: b8 = false;
} requires math.is_finite(speed) and math.is_finite(fade);

pub const UpdateOptions := struct {
    /// Of any clips; those of the one playing are reported as the clock passes them.
    marks: Slice(*Mark) = .{};
    /// Whether `marks` stands in order of `clip`, read as a number. Each update then finds the marks of its clip by a
    /// search and visits those alone, where otherwise it visits every mark of every clip, once for each character.
    is_marks_sorted: b8 = false;
    /// The character's own, in every update or in none.
    inertializer: ?*mut Inertializer = .none;
};

/// A clip on its way out, and how far the change is to the one that came after it.
pub const Fade := struct {
    animator: Animator;
    seconds: f32;
    elapsed: f32 = 0.0;
    /// Before the last update, for a frame between two ticks.
    elapsed_before: f32 = 0.0;
} requires seconds > 0.0;

pub const Player := struct {
    current: Animator = .{};
    /// The oldest first. Each fades to the next and the last to `current`, so a change during a change goes on from what
    /// is on screen.
    fades: list.Fixed(Fade, FADES_MAX) = .{};
    /// Until the first update after `play`, whose starting moment counts for the marks.
    is_fresh: b8 = false;
    /// What the last `play` asks of an inertializer, 0 to let go of a change that still runs. The next update takes it.
    inertial_seconds: ?f32 = .none;
    /// Later ones over earlier ones.
    layers: (?Layer)[LAYERS_MAX] = .{};
    /// `.none` for clips that stay in place.
    root: ?Root = .none;
    /// Of the last update.
    root_motion: RootMotion = .{};
    /// Of the last update.
    signals: list.Fixed(Signal, SIGNALS_MAX) = .{};
    signals_dropped: u64 = 0;
    /// `Skeleton.stamp` of the one whose bones `root` and the masks were last looked for in.
    stamp: ?u64 = .none;
};

/// `clip` from its start, from whatever plays now.
pub const Player.play := fn(player: *mut Player, skeleton: *Skeleton, clip: ClipId, options: PlayOptions = .{}) {
    if player.current.clip == .some(clip) and not options.restarts {
        return;
    }
    let .some(found) := skeleton.clip(clip) else {
        log.warn("a skeleton lacks the clip to play", .{ clip, clips = skeleton.clips.count });
        return;
    };
    player.fades_settle();
    // Two plays before one update: the first was never on screen, so what it came from goes to the second. A cut came
    // from nothing, so the second cuts too.
    let is_unseen := player.is_fresh;
    if player.current.clip is .none or options.fade <= 0.0 or (is_unseen and player.fades.count == 0) {
        player.fades.clear();
        player.inertial_seconds = .some(0.0);
    } else {
        // It plays on through the fade: mixed with a pose that stands still, the change would stutter. An inertial change
        // begins like this too, since only the update knows whether there is an inertializer.
        if is_unseen {
            player.fades[player.fades.count - 1].seconds = options.fade;
        } else {
            if player.fades.count == FADES_MAX {
                _ = player.fades.remove(0);
            }
            _ = player.fades.push(.{ animator = player.current, seconds = options.fade });
        }
        player.inertial_seconds = if options.change == .inertial { .some(options.fade) } else { .none };
    }
    player.current.play(clip, options.is_looping);
    player.current.speed = options.speed;
    player.is_fresh = true;
    if options.speed < 0.0 {
        player.current.seconds = found.seconds;
        player.current.seconds_before = found.seconds;
    }
};

pub const Player.is_changing := fn(player: *Player, inertializer: ?*Inertializer = .none) -> b8 {
    let is_settling := if let .some(settling) := inertializer { settling.is_active() } else { false };
    return player.is_fading() or is_settling;
};

const Player.is_fading := fn(player: *Player) -> b8 {
    if player.fades.count == 0 {
        return false;
    }
    let newest := &player.fades[player.fades.count - 1];
    return newest.elapsed < newest.seconds;
};

/// Lets go of what a fade that is over covers: its own clip and all older ones.
const Player.fades_settle := fn(player: *mut Player) {
    let mut over: u64 = 0;
    for index in 0 .. player.fades.count {
        if player.fades[index].elapsed >= player.fades[index].seconds {
            over = index + 1;
        }
    }
    player.fades.remove_range(0 .. over);
};

/// Says which bones `root` and the masks name and the skeleton lacks, once for each version of it.
const Player.bones_check := fn(player: *mut Player, skeleton: *Skeleton) {
    if player.stamp == .some(skeleton.stamp) {
        return;
    }
    player.stamp = .some(skeleton.stamp);
    if let .some(root) := player.root and skeleton.bone(root.bone) is .none {
        bone_missing(root.bone, "root");
    }
    for slot in &player.layers {
        if let .some(layer) := slot {
            for part in layer.mask.parts.view() {
                if skeleton.bone(part.bone) is .none {
                    bone_missing(part.bone, "mask");
                }
            }
        }
    }
};

const bone_missing := fn(bone: BoneId, used_by: String) {
    let name := shown.name_of(u64.(bone)).or("one nobody named");
    log.warn("a skeleton lacks a bone its player names", .{ bone = name, id = u64.(bone), used_by });
};

/// The way a clock went in one update.
const Course := struct {
    from: f32;
    to: f32;
    is_forward: b8;
    /// How often it went over the clip's end, or backward over its start.
    turns: u32;
};

/// One stretch of it inside the clip.
const Stretch := struct {
    from: f32;
    to: f32;
};

const Course.stretch_count := fn(course: *Course) -> u32 {
    return math.min(course.turns, TURNS_MAX) + 1;
};

const Course.stretch := fn(course: *Course, clip: *Clip, index: u32) -> Stretch {
    let leaves: f32 = if course.is_forward { clip.seconds } else { 0.0 };
    let arrives: f32 = if course.is_forward { 0.0 } else { clip.seconds };
    return .{
        from = if index == 0 { course.from } else { arrives },
        to = if index + 1 == course.stretch_count() { course.to } else { leaves },
    };
};

const animator_advance := fn(animator: *mut Animator, clip: ?*Clip, seconds: f32) -> Course {
    let from := animator.seconds;
    let moved := if animator.is_playing { seconds * animator.speed } else { 0.0 };
    animator.update_clip(clip, seconds);
    let length: f32 = if let .some(found) := clip { found.seconds } else { 0.0 };
    let goes_round := animator.is_looping and length > 0.0 and moved != 0.0;
    // What the clock lacks of the whole way, in clips.
    let missing := if goes_round { math.abs(from + moved - animator.seconds) / length } else { 0.0 };
    return .{
        from,
        to = animator.seconds,
        is_forward = animator.speed >= 0.0,
        turns = convert.saturate(u32, math.round(missing)),
    };
};

const Player.signal := fn(player: *mut Player, signal: Signal) {
    if player.signals.push(signal) is .error {
        player.signals_dropped += 1;
    }
};

const is_later := fn(mark: *Mark, other: *Mark, is_forward: b8) -> b8 {
    return if is_forward { mark.seconds > other.seconds } else { mark.seconds < other.seconds };
};

/// The marks of `clip` in a table that stands in order of clip, found by two searches.
const marks_of_clip := fn(marks: Slice(*Mark), clip: ClipId) -> Slice(*Mark) {
    let first := marks_before(marks, u64.(clip), false);
    let past := marks_before(marks, u64.(clip), true);
    return marks[first .. past];
};

/// How many marks stand before the first whose clip is `wanted` or, with `has_wanted`, past it.
const marks_before := fn(marks: Slice(*Mark), wanted: u64, has_wanted: b8) -> u64 {
    let mut low: u64 = 0;
    let mut high := marks.count;
    while low < high limit iterations 64 {
        let middle := low + (high - low) / 2;
        let clip := u64.(marks[middle].clip);
        if clip < wanted or (has_wanted and clip == wanted) {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    return low;
};

/// Reports what `current` passed, in the order it passed it.
const Player.course_report := fn(player: *mut Player, clip: *Clip, course: *Course, marks: Slice(*Mark), is_fresh: b8) {
    // Two places stay free for what follows.
    let mut room := SIGNALS_MAX - 2;
    for index in 0 .. course.stretch_count() {
        let stretch := course.stretch(clip, index);
        let mut passed: list.Fixed(Mark, SIGNALS_MAX) = .{};
        let low := math.min(stretch.from, stretch.to);
        let high := math.max(stretch.from, stretch.to);
        for mark in marks {
            // The moment an update starts from was reported by the one before, unless there was none.
            let is_reported := index == 0 and not is_fresh and mark.seconds == stretch.from;
            if mark.clip != clip.id or is_reported or mark.seconds < low or mark.seconds > high {
                continue;
            }
            if passed.count == room {
                player.signals_dropped += 1;
                continue;
            }
            // Behind those the clock came to earlier or at the same moment.
            let mut place := passed.count;
            while place > 0 and is_later(&passed[place - 1], mark, course.is_forward) limit iterations SIGNALS_MAX {
                place -= 1;
            }
            _ = passed.insert(place, *mark);
        }
        room -= convert.exact(u32, passed.count);
        for mark in passed.view() {
            player.signal(.mark(.{ clip = clip.id, id = mark.id }));
        }
    }
    if course.turns > 0 {
        player.signal(.looped(.{ clip = clip.id, turns = course.turns }));
    }
};

/// From one transform of the root to another, in the frame it had at the first. An exported root is often turned at
/// rest, which `rest` undoes.
const root_step := fn(rest: math.Quaternion, from: math.Transform, onto: math.Transform) -> RootMotion {
    let back := from.rotation.inverse();
    return .{
        position = (rest * back).normalize().rotate(onto.position - from.position),
        rotation = (rest * back * onto.rotation * rest.inverse()).normalize(),
    };
};

/// Nothing for a clip or a bone the skeleton lacks, which is `.none` here.
const root_travel := fn(
    skeleton: *Skeleton,
    clip: ?*Clip,
    root_bone: ?u32,
    root: *Root,
    course: *Course,
) -> RootMotion {
    let mut travel: RootMotion = .{};
    if let .some(playing) := clip and let .some(bone) := root_bone {
        let rest := skeleton.bones[bone].rest.rotation;
        for index in 0 .. course.stretch_count() {
            let stretch := course.stretch(playing, index);
            let from := skeleton.sample_bone(.some(playing), bone, stretch.from);
            let onto := skeleton.sample_bone(.some(playing), bone, stretch.to);
            if root.takes_rotation {
                travel = travel.then(root_step(rest, from, onto));
            } else {
                // The character does not turn, so nothing of the clip's turn is taken out of the way it went.
                travel.position += onto.position - from.position;
            }
        }
    }
    return travel;
};

/// How far the change is, `alpha` of the way through the last update. Eased, since a straight change has a jump of speed
/// at both ends, which shows where the clips disagree about a limb.
const Fade.share := fn(fade: *Fade, alpha: f32) -> f32 {
    let elapsed := fade.elapsed - (fade.elapsed - fade.elapsed_before) * (1.0 - alpha);
    let share := math.clamp(elapsed / fade.seconds, 0.0 ..= 1.0);
    return share * share * (3.0 - 2.0 * share);
};

/// The clips and layers together. A tick and a frame both come here, so they cannot disagree.
const Player.compose := fn(player: *Player, skeleton: *Skeleton, alpha: f32) -> Pose {
    let mut pose: Pose = .{};
    if player.is_fade_shown(alpha) {
        player.fades_mix(skeleton, alpha, &mut pose);
    } else {
        player.current.pose_into(skeleton, alpha, &mut pose);
    }
    // Only the bones of the skeleton are written, so a pose that is a scratch has no use for the rest.
    let mut over := meta.unwritten(Pose);
    for slot in &player.layers {
        if let .some(layer) := slot and layer.animator.clip is .some and layer.weight > 0.0 {
            layer.animator.pose_into(skeleton, alpha, &mut over);
            pose.blend_masked_onto(&over, layer.weight, skeleton, &layer.mask);
        }
    }
    return pose;
};

/// Whether a clip on its way out still shows at `alpha`. One that has gone all the way has no share left, and is not
/// sampled.
const Player.is_fade_shown := fn(player: *Player, alpha: f32) -> b8 {
    if player.fades.count == 0 {
        return false;
    }
    return player.fades.count > 1 or player.fades[0].share(alpha) < 1.0;
};

/// The clips on their way out, each faded to the next and the last to `current`, into `pose`.
const Player.fades_mix := fn(player: *Player, skeleton: *Skeleton, alpha: f32, pose: *mut Pose) {
    let mut next := meta.unwritten(Pose);
    player.fades[0].animator.pose_into(skeleton, alpha, pose);
    for index in 1 .. player.fades.count {
        player.fades[index].animator.pose_into(skeleton, alpha, &mut next);
        pose.blend_onto(&next, player.fades[index - 1].share(alpha));
    }
    player.current.pose_into(skeleton, alpha, &mut next);
    pose.blend_onto(&next, player.fades[player.fades.count - 1].share(alpha));
};

/// What went to the character goes back to the rest pose, or it would be there twice.
const Player.root_pin := fn(player: *Player, skeleton: *Skeleton, pose: *mut Pose) {
    if let .some(root) := &player.root and let .some(bone) := skeleton.bone(root.bone) {
        root.pin(&skeleton.bones[bone].rest, &mut pose.local[bone]);
    }
};

const Root.pin := fn(root: *Root, rest: *math.Transform, local: *mut math.Transform) {
    local.position += (rest.position - local.position) * root.axes;
    if root.takes_rotation {
        local.rotation = rest.rotation;
    }
};

/// Moves every clock by `seconds`, fills `signals` and `root_motion`.
pub const Player.update := fn(player: *mut Player, skeleton: *Skeleton, seconds: f32, options: UpdateOptions = .{})
requires math.is_finite(seconds) and seconds >= 0.0
{
    @trace("skeleton.update") {
        player.signals.clear();
        // Cleared also when nothing plays, or the last clip would push the character on.
        player.root_motion = .{};
        player.bones_check(skeleton);
        // Not as it ends, since the frames until this update still draw its last part.
        player.fades_settle();
        let dropped := player.signals_dropped;
        // An update of no time, as in a hit stop, has no speed for the change to go on at. The change waits, and the fade
        // that has not begun shows the clip before. A cut needs no speed.
        let is_held := seconds == 0.0 and player.inertial_seconds.or(0.0) > 0.0;
        let change: ?f32 = if is_held { .none } else { player.inertial_seconds };
        if not is_held {
            player.inertial_seconds = .none;
        }
        if change is .some and options.inertializer is .some {
            // The clip before is gone here and now, which is what this saves.
            player.fades.clear();
        }
        player.clocks_move(skeleton, seconds, &options);
        if let .some(inertializer) := options.inertializer {
            player.inertia_move(skeleton, inertializer, change, seconds);
        }
        if player.signals_dropped > dropped {
            log.warn(
                "a skeleton's update reports more than it holds",
                .{ held = SIGNALS_MAX, dropped = player.signals_dropped - dropped, clip = player.current.clip },
            );
        }
    }
};

/// Every clock, also where the skeleton lacks the current clip, as one that was loaded again may: the layers and the fades
/// go on.
const Player.clocks_move := fn(player: *mut Player, skeleton: *Skeleton, seconds: f32, options: *UpdateOptions) {
    let was_finished := player.current.is_finished;
    // Each clip and the root's bone are found once, for the clock, the marks and the travel.
    let current_clip := skeleton.clip_asked(player.current.clip);
    let root_bone: ?u32 = if let .some(root) := &player.root { skeleton.bone(root.bone) } else { .none };
    let course := animator_advance(&mut player.current, current_clip, seconds);
    if let .some(clip) := current_clip {
        let marks := if options.is_marks_sorted { marks_of_clip(options.marks, clip.id) } else { options.marks };
        player.course_report(clip, &course, marks, player.is_fresh);
        player.is_fresh = false;
        if player.current.is_finished and not was_finished {
            player.signal(.finished(clip.id));
        }
    }
    let mut travel: RootMotion = .{};
    // By the curve that mixes the poses.
    let mut share: f32 = 1.0;
    for fade in player.fades.view() {
        let outgoing_clip := skeleton.clip_asked(fade.animator.clip);
        let outgoing := animator_advance(&mut fade.animator, outgoing_clip, seconds);
        fade.elapsed_before = fade.elapsed;
        fade.elapsed += seconds;
        if let .some(root) := &player.root {
            travel = travel.mixed(root_travel(skeleton, outgoing_clip, root_bone, root, &outgoing), share);
        }
        share = fade.share(1.0);
    }
    if let .some(root) := &player.root {
        travel = travel.mixed(root_travel(skeleton, current_clip, root_bone, root, &course), share);
        player.root_motion = .{ position = travel.position * root.axes, rotation = travel.rotation };
    }
    for slot in &mut player.layers {
        if let .some(layer) := slot and layer.weight > 0.0 {
            layer.animator.update(skeleton, seconds);
        }
    }
};

/// After the layers, so the distance is measured to what is shown, and before the root is pinned, or it would bring the
/// root's travel back.
const Player.inertia_move := fn(
    player: *mut Player,
    skeleton: *Skeleton,
    inertializer: *mut Inertializer,
    change: ?f32,
    seconds: f32,
) {
    let mut pose := player.compose(skeleton, 1.0);
    if let .some(length) := change {
        // The whole of it a tick earlier too: two clips that swing a limb alike differ in no speed, and a layer over
        // both is no movement.
        let before := player.compose(skeleton, 0.0);
        inertializer.transition(&pose, .some(.{ pose = &before, seconds }), length);
    }
    inertializer.update(&mut pose, seconds);
};

/// The pose to draw at `app.Frame.alpha`; 1 is that of the last update. The root's travel is not in it.
pub const Player.pose := fn(
    player: *Player,
    skeleton: *Skeleton,
    alpha: f32 = 1.0,
    inertializer: ?*Inertializer = .none,
) -> Pose {
    let mut pose := @trace("skeleton.pose") { player.compose(skeleton, alpha) };
    if let .some(settling) := inertializer {
        settling.apply(&mut pose, alpha);
    }
    player.root_pin(skeleton, &mut pose);
    return pose;
};

const EMPTY: u64 = 0;
const PLAYING: u64 = 1;
const FADING: u64 = 2;
const FINISHED: u64 = 3;

/// What `Player.show` writes to.
pub const Player.KIND: live.Kind = .{
    name = "skeleton player",
    numbers = .{
        .{ name = "time", unit = .nanoseconds, has_peak = false },
        // How much of the new clip shows, 1000 where nothing fades.
        .{ name = "fade per mille", has_peak = false },
        .{ name = "layers" },
        .{ name = "signals dropped" },
    },
    states = .{ "empty", "playing", "fading", "finished" },
    texts = .{ "clip" },
};

/// Writes the player into `context.live`, for a character somebody watches; a crowd would fill the list. A save copies
/// the player, so it does not hold `object`. Whoever holds the player does: opens it, calls this on its own thread after
/// the frame's last change, and closes it where the player ends.
///
/// ```nya
/// let object := context.live.open(&skeleton.Player.KIND, "hero");
/// hero.player.show(object);
/// context.live.close(object);
/// ```
pub const Player.show := fn(player: *Player, object: live.Object) {
    let clip: ?u64 = if let .some(id) := player.current.clip { .some(u64.(id)) } else { .none };
    let mut layers: u64 = 0;
    for slot in &player.layers {
        if let .some(layer) := slot and layer.animator.clip is .some and layer.weight > 0.0 {
            layers += 1;
        }
    }
    let share: f32 = if player.is_fading() { player.fades[player.fades.count - 1].share(1.0) } else { 1.0 };
    let state := if player.current.clip is .none {
        EMPTY
    } else if player.is_fading() {
        FADING
    } else if player.current.is_finished {
        FINISHED
    } else {
        PLAYING
    };
    shown.name_show(object, 0, clip);
    let numbers: u64[4] = .{
        shown.nanoseconds(f64.(player.current.seconds)),
        convert.saturate(u64, share * 1000.0),
        layers,
        player.signals_dropped,
    };
    context.live.set_all(object, numbers[..]);
    context.live.state_set(object, state);
};

/// Three bones in a row: a shoulder, an elbow and a hand.
pub const TwoBones := struct {
    root: u32;
    mid: u32;
    end: u32;
};

pub const TwoBones.is_row := fn(bones: *TwoBones, skeleton: *Skeleton) -> b8 {
    return math.max(bones.root, math.max(bones.mid, bones.end)) < skeleton.bones.count
        and skeleton.bones[bones.mid].parent == .some(bones.root)
        and skeleton.bones[bones.end].parent == .some(bones.mid);
};

pub const BendError := union {
    not_a_row;
    /// The target or the pole is no finite place.
    not_finite;
    /// Two of the bones stand in one place.
    no_length;
    /// The target stands on the root, which says nothing about a direction.
    target_on_root;
};

/// Any direction across `along`, a unit vector.
pub const across := fn(along: f32x3) -> f32x3 {
    let near: f32x3 = if math.abs(along.y) < 0.9 { .{ 0, 1, 0 } } else { .{ 1, 0, 0 } };
    return math.normalize(near - along * math.dot(near, along));
};

/// Bends the row so that its end reaches `target`, the middle toward `pole`, both in the model's space. One out of reach
/// is pointed at. On an error the pose is as it was.
pub const bend := fn(
    skeleton: *Skeleton,
    pose: *mut Pose,
    bones: TwoBones,
    target: f32x3,
    pole: f32x3,
) -> Result(void, BendError) {
    if not bones.is_row(skeleton) {
        return .error(.not_a_row);
    }
    if not math.is_finite(target) or not math.is_finite(pole) {
        return .error(.not_finite);
    }
    let root := skeleton.position(pose, bones.root);
    let mid := skeleton.position(pose, bones.mid);
    let end := skeleton.position(pose, bones.end);
    let upper := math.length(mid - root);
    let lower := math.length(end - mid);
    if upper <= EPSILON or lower <= EPSILON {
        return .error(.no_length);
    }
    let reach := math.length(target - root);
    if reach <= EPSILON {
        return .error(.target_on_root);
    }
    let direction := (target - root) / reach;
    // Just short of straight, where the bend would have no side to go to.
    let distance := math.min(reach, (upper + lower) * 0.999);
    let cosine := (upper * upper + distance * distance - lower * lower) / (2.0 * upper * distance);
    let angle := math.acos(math.clamp(cosine, -1.0 ..= 1.0));
    let toward := pole - root;
    let aside := toward - direction * math.dot(toward, direction);
    let side := if math.length(aside) > EPSILON { math.normalize(aside) } else { across(direction) };
    // Where the joint has to be for the triangle to close.
    let joint := root + direction * (math.cos(angle) * upper) + side * (math.sin(angle) * upper);
    let root_frame := skeleton.frame(pose, bones.root);
    pose.turn(bones.root, root_frame, math.Quaternion.between(mid - root, joint - root));
    // From where the joint is now.
    let mid_now := skeleton.position(pose, bones.mid);
    let end_now := skeleton.position(pose, bones.end);
    if math.length(target - mid_now) > EPSILON {
        let swing := math.Quaternion.between(end_now - mid_now, target - mid_now);
        // The frame of the middle is the root's with the root's own turn, which the pose holds now.
        let mid_frame := (root_frame * pose.local[bones.root].rotation).normalize();
        pose.turn(bones.mid, mid_frame, swing);
    }
};
