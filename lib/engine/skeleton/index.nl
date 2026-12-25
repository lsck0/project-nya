//! Skeletons and the clips that move them: a pose sampled from a clip, changed by who likes, and turned into the
//! matrices a skinned mesh is drawn with.
//!
//! ```nya
//! animator.update(skeleton, tick.seconds);
//! let mut pose := animator.pose(skeleton, frame.alpha);
//! pose.local[head].rotation = look;
//! let mut palette: Palette = .{};
//! skeleton.palette(&pose, &mut palette);
//! ```
//!
//! What moves a character is plain data without a pointer, `Animator`, `Player` and `Machine`: it names clips by
//! `ClipId` and is handed the skeleton at each call, so it is saved, copied and replayed like any other value, and a
//! model that was loaded again changes nothing in it.
scope skeleton;

const convert := scope "std/convert";
const error := scope "std/error";
const hash := scope "std/hash";
const io := scope "std/io";
const iter := scope "std/iter";
const math := scope "std/math";
const shown := scope "engine/shown";

pub const .{ Blend, BlendError, Node, gradient_band } := scope "engine/skeleton/blend";
pub const .{ Inertializer } := scope "engine/skeleton/inertial";
pub const .{ Machine, MachineData, MachineTable } := scope "engine/skeleton/machine";
pub const .{
    BendError,
    Change,
    Fade,
    Layer,
    Mark,
    Mask,
    MaskPart,
    PlayOptions,
    Player,
    Root,
    RootMotion,
    Signal,
    TwoBones,
    UpdateOptions,
    across,
    bend,
} := scope "engine/skeleton/player";
pub const .{ Rig, RigData, RigError } := scope "engine/skeleton/rig";

/// A skinned vertex names its bones by a byte, and a palette goes to the GPU once per character.
pub const BONES_MAX: u32 = 64;

/// How many bones move one vertex, the strongest of what the file has.
pub const WEIGHTS_PER_VERTEX: u32 = 4;

/// A clip shorter than this is a pose, and lasts 0.
pub const CLIP_SECONDS_MIN: f32 = 0.001;

/// A bone's name as a number, as `ClipId` is a clip's: it means the same bone after a model was loaded again, which a
/// bone's place in the skeleton may not.
pub const BoneId := distinct u64;

pub const bone_id := fn(name: String) -> BoneId {
    return BoneId.(hash.wyhash(name.bytes()));
};

pub const Bone := struct {
    name: String;
    /// `bone_id` of the name.
    id: BoneId;
    /// Always a smaller number than the bone's own.
    parent: ?u32;
    /// From the model's space into the bone's as the mesh was bound to it.
    inverse_bind: f32x4x4;
    /// Relative to the parent, as every pose is.
    rest: math.Transform;
};

/// A clip's name as a number: `skeleton.clip_id("walk")` is a constant.
pub const ClipId := distinct u64;

pub const clip_id := fn(name: String) -> ClipId {
    return ClipId.(hash.wyhash(name.bytes()));
};

/// One animation, sampled at even steps when the file was read, so a moment is found by a multiplication.
pub const Clip := struct {
    name: String;
    id: ClipId;
    seconds: f32;
    frame_count: u32;
    /// Frames per second it was sampled at, which has nothing to do with the display's.
    frame_rate: f32;
    /// `frame_count` times the skeleton's bones, all bones of a frame together.
    frames: Slice(*math.Transform);
};

pub const Skeleton := struct {
    /// Parents before their children.
    bones: Slice(*Bone);
    clips: Slice(*Clip);
    /// Whether `clips` stands in order of `id`, read as a number, which lets `clip` find one by a search where otherwise it
    /// looks at each. The importer that sorts them says so.
    is_clips_sorted: b8 = false;
    /// Of the bones' names and parents. Another value than before means that numbers of bones may name others now.
    stamp: u64;
};

pub const Skeleton.stamp_of := fn(bones: Slice(*Bone)) -> u64 {
    let mut stamp: u64 = 0;
    for bone in bones {
        stamp = hash.of(.{ stamp, hash.wyhash(bone.name.bytes()), bone.parent });
    }
    return stamp;
};

/// Tells `engine/shown` what its clips and bones are called, so a player shows the name. A model does it as it is
/// uploaded; who builds a skeleton does it once.
pub const Skeleton.names_add := fn(skeleton: *Skeleton) -> Result(void, shown.NameError) {
    for clip in skeleton.clips {
        shown.name_add(u64.(clip.id), clip.name)!;
    }
    for bone in skeleton.bones {
        shown.name_add(u64.(bone.id), bone.name)!;
    }
};

/// What must hold for every function here, `.none` when it does. The importer asserts it.
pub const Skeleton.fault := fn(skeleton: *Skeleton) -> ?String {
    if skeleton.bones.count == 0 or skeleton.bones.count > BONES_MAX {
        return .some(f"{skeleton.bones.count} bones where a skeleton has 1 to {BONES_MAX}");
    }
    for (index, bone) in skeleton.bones |> iter.enumerate() {
        if let .some(parent) := bone.parent and parent >= index {
            return .some(f"bone {bone.name} stands before its parent");
        }
        if not bone.rest.rotation.is_unit() {
            return .some(f"bone {bone.name} rests at a rotation of length {bone.rest.rotation.length()}");
        }
        if not is_placed(&bone.rest) {
            return .some(f"bone {bone.name} rests at no finite place");
        }
        for column in 0 .. 4 {
            if not math.is_finite(bone.inverse_bind[column]) {
                return .some(f"bone {bone.name} was bound at no finite place");
            }
        }
    }
    for (index, clip) in skeleton.clips |> iter.enumerate() {
        for other in skeleton.clips[0 .. index] {
            if other.id == clip.id {
                return .some(f"two clips with one id, {other.name} and {clip.name}");
            }
        }
        if skeleton.is_clips_sorted and index > 0 and u64.(skeleton.clips[index - 1].id) > u64.(clip.id) {
            return .some(
                f"clip {clip.name} stands before one with a smaller id, in clips that are said to be in order",
            );
        }
        let is_pose := clip.seconds == 0.0;
        if not math.is_finite(clip.seconds) or not (is_pose or clip.seconds >= CLIP_SECONDS_MIN) {
            return .some(f"clip {clip.name} lasts {clip.seconds} seconds");
        }
        if not (math.is_finite(clip.frame_rate) and clip.frame_rate > 0.0) {
            return .some(f"clip {clip.name} has {clip.frame_rate} frames a second");
        }
        if clip.frame_count == 0 or clip.frames.count != u64.(clip.frame_count) * skeleton.bones.count {
            return .some(f"clip {clip.name} has {clip.frames.count} transforms in {clip.frame_count} frames");
        }
        for frame in clip.frames {
            if not is_placed(frame) or not frame.rotation.is_unit() {
                return .some(f"clip {clip.name} moves a bone to no finite place, or turns it by no rotation");
            }
        }
    }
    return .none;
};

const is_placed := fn(placed: *math.Transform) -> b8 {
    return math.is_finite(placed.position) and math.is_finite(placed.scale);
};

pub const Skeleton.clip := fn(skeleton: *Skeleton, id: ClipId) -> ?*Clip {
    if skeleton.is_clips_sorted {
        return skeleton.clip_search(id);
    }
    for clip in skeleton.clips {
        if clip.id == id {
            return .some(clip);
        }
    }
    return .none;
};

/// `clip` in clips that stand in order of id, by halving.
const Skeleton.clip_search := fn(skeleton: *Skeleton, id: ClipId) -> ?*Clip {
    let wanted := u64.(id);
    let mut low: u64 = 0;
    let mut high := skeleton.clips.count;
    while low < high limit iterations 64 {
        let middle := low + (high - low) / 2;
        let found := u64.(skeleton.clips[middle].id);
        if found == wanted {
            return .some(&skeleton.clips[middle]);
        }
        if found < wanted {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    return .none;
};

/// `clip` for an id that may be missing, so that who holds an optional one finds it once and hands it on.
pub const Skeleton.clip_asked := fn(skeleton: *Skeleton, id: ?ClipId) -> ?*Clip {
    let .some(asked) := id else {
        return .none;
    };
    return skeleton.clip(asked);
};

pub const Skeleton.bone := fn(skeleton: *Skeleton, name: String) -> ?u32 {
    for index in 0 .. skeleton.bones.count {
        if skeleton.bones[index].name == name {
            return .some(convert.exact(u32, index));
        }
    }
    return .none;
};

pub const Skeleton.bone := fn(skeleton: *Skeleton, id: BoneId) -> ?u32 {
    for index in 0 .. skeleton.bones.count {
        if skeleton.bones[index].id == id {
            return .some(convert.exact(u32, index));
        }
    }
    return .none;
};

/// Whether `ancestor` stands above `bone`, or is it.
pub const Skeleton.is_under := fn(skeleton: *Skeleton, bone: u32, ancestor: u32) -> b8 {
    let mut at: ?u32 = .some(bone);
    while let .some(index) := at limit iterations BONES_MAX {
        if index == ancestor {
            return true;
        }
        at = skeleton.bones[index].parent;
    }
    return false;
};

/// Every bone relative to its parent. Written to freely: a pose is where a game's own hand comes in. Whatever the bone
/// count, it holds the transforms of `BONES_MAX`; the functions that fill one touch the first `bone_count` of them alone.
pub const Pose := struct {
    local: math.Transform[BONES_MAX] = .{};
    bone_count: u32 = 0;
};

pub const Skeleton.rest := fn(skeleton: *Skeleton) -> Pose {
    let mut pose: Pose = .{};
    skeleton.rest_into(&mut pose);
    return pose;
};

/// `rest` written into `out`, the bones of the skeleton and no others.
pub const Skeleton.rest_into := fn(skeleton: *Skeleton, out: *mut Pose) {
    out.bone_count = convert.exact(u32, skeleton.bones.count);
    for index in 0 .. skeleton.bones.count {
        out.local[index] = skeleton.bones[index].rest;
    }
};

/// The two frames around a moment and how far it is from the first to the second.
const Moment := struct {
    frame: u64;
    next: u64;
    share: f32;
};

const Clip.moment := fn(clip: *Clip, seconds: f32) -> Moment {
    // Clamped: going round is the matter of who keeps the clock.
    let position := math.clamp(seconds, 0.0 ..= clip.seconds) * clip.frame_rate;
    let last := clip.frame_count - 1;
    let mut frame := convert.truncate(u32, position);
    if frame >= last {
        frame = if last > 0 { last - 1 } else { 0 };
    }
    return .{
        frame = u64.(frame),
        next = u64.(math.min(frame + 1, last)),
        share = math.clamp(position - convert.round_nearest(f32, frame), 0.0 ..= 1.0),
    };
};

/// `clip` at `seconds`, or the rest pose without one, so a character whose animation is missing still stands.
pub const Skeleton.sample := fn(skeleton: *Skeleton, clip: ?*Clip, seconds: f32) -> Pose {
    let mut pose: Pose = .{};
    skeleton.sample_into(clip, seconds, &mut pose);
    return pose;
};

/// `sample` written into `out`, the bones of the skeleton and no others: what a caller that samples every frame keeps one
/// pose for.
pub const Skeleton.sample_into := fn(skeleton: *Skeleton, clip: ?*Clip, seconds: f32, out: *mut Pose) {
    let .some(playing) := clip else {
        skeleton.rest_into(out);
        return;
    };
    let count := skeleton.bones.count;
    let moment := playing.moment(seconds);
    let current := playing.frames[moment.frame * count .. (moment.frame + 1) * count];
    let upcoming := playing.frames[moment.next * count .. (moment.next + 1) * count];
    out.bone_count = convert.exact(u32, count);
    for index in 0 .. count {
        out.local[index] = transform_blend(current[index], upcoming[index], moment.share);
    }
};

/// One bone of `sample`, without the others.
pub const Skeleton.sample_bone := fn(skeleton: *Skeleton, clip: ?*Clip, bone: u32, seconds: f32) -> math.Transform {
    let .some(playing) := clip else {
        return skeleton.bones[bone].rest;
    };
    let count := skeleton.bones.count;
    let moment := playing.moment(seconds);
    return transform_blend(
        playing.frames[moment.frame * count + bone],
        playing.frames[moment.next * count + bone],
        moment.share,
    );
};

/// Turned along the arc: blended lane by lane, two rotations pass through the inside of the sphere and a swinging limb
/// is shorter in the middle.
pub const transform_blend := fn(from: math.Transform, onto: math.Transform, share: f32) -> math.Transform {
    if share <= 0.0 {
        return from;
    }
    if share >= 1.0 {
        return onto;
    }
    return .{
        position = from.position + (onto.position - from.position) * share,
        rotation = from.rotation.slerp(onto.rotation, share),
        scale = from.scale + (onto.scale - from.scale) * share,
    };
};

/// `share` of the way to `onto`, over the bones both have.
pub const Pose.blend := fn(from: *Pose, onto: *Pose, share: f32) -> Pose {
    let mut mixed: Pose = .{ bone_count = math.min(from.bone_count, onto.bone_count) };
    for index in 0 .. mixed.bone_count {
        mixed.local[index] = transform_blend(from.local[index], onto.local[index], share);
    }
    return mixed;
};

/// `blend` into `pose` itself: `share` of the way to `onto`, over the bones both have.
pub const Pose.blend_onto := fn(pose: *mut Pose, onto: *Pose, share: f32) {
    pose.bone_count = math.min(pose.bone_count, onto.bone_count);
    for index in 0 .. pose.bone_count {
        pose.local[index] = transform_blend(pose.local[index], onto.local[index], share);
    }
};

/// A matrix for each bone, as many as the skeleton has.
pub const Palette := f32x4x4[BONES_MAX];

/// Where each bone is in the model's space: what holds a hat or a sword.
///
/// ```nya
/// skeleton.models(&pose, &mut models);
/// let hat := character * models[head];
/// ```
pub const Skeleton.models := fn(skeleton: *Skeleton, pose: *Pose, out: *mut Palette) {
    for index in 0 .. skeleton.bones.count {
        let local := pose.local[index].to_matrix();
        // One pass, as a parent always stands before its children.
        out[index] = if let .some(parent) := skeleton.bones[index].parent { out[parent] * local } else { local };
    }
};

/// What the skinned mesh is drawn with: `models` with the bind undone, so a bone at its bind moves no vertex.
pub const Skeleton.palette := fn(skeleton: *Skeleton, pose: *Pose, out: *mut Palette) {
    @trace("skeleton.palette") {
        skeleton.models(pose, out);
        for index in 0 .. skeleton.bones.count {
            out[index] = out[index] * skeleton.bones[index].inverse_bind;
        }
    }
};

/// One bone of `models`, by its own chain alone.
pub const Skeleton.model := fn(skeleton: *Skeleton, pose: *Pose, bone: u32) -> f32x4x4 {
    let mut model := pose.local[bone].to_matrix();
    let mut at := skeleton.bones[bone].parent;
    while let .some(index) := at limit iterations BONES_MAX {
        model = pose.local[index].to_matrix() * model;
        at = skeleton.bones[index].parent;
    }
    return model;
};

/// The product of all rotations above `bone` under `pose`: the frame its own is written in.
pub const Skeleton.frame := fn(skeleton: *Skeleton, pose: *Pose, bone: u32) -> math.Quaternion {
    let mut rotation := math.Quaternion.identity;
    let mut at := skeleton.bones[bone].parent;
    while let .some(index) := at limit iterations BONES_MAX {
        rotation = pose.local[index].rotation * rotation;
        at = skeleton.bones[index].parent;
    }
    return rotation.normalize();
};

/// Where `bone` is in the model's space.
pub const Skeleton.position := fn(skeleton: *Skeleton, pose: *Pose, bone: u32) -> f32x3 {
    let mut position := pose.local[bone].position;
    let mut at := skeleton.bones[bone].parent;
    while let .some(index) := at limit iterations BONES_MAX {
        position = pose.local[index].point(position);
        at = skeleton.bones[index].parent;
    }
    return position;
};

/// The rotation of everything above `bone` at rest, which is the frame its own rest stands in.
pub const Skeleton.rest_frame := fn(skeleton: *Skeleton, bone: u32) -> math.Quaternion {
    let mut rotation := math.Quaternion.identity;
    let mut at := skeleton.bones[bone].parent;
    while let .some(index) := at limit iterations BONES_MAX {
        rotation = skeleton.bones[index].rest.rotation * rotation;
        at = skeleton.bones[index].parent;
    }
    return rotation.normalize();
};

/// Turns `bone` as seen from the model rather than from its parent, however the skeleton rests: a head toward a point, a
/// hand along an axis. `rest_frame` is that of the bone; who turns many bones each frame keeps them.
pub const Pose.turn := fn(pose: *mut Pose, bone: u32, rest_frame: math.Quaternion, rotation: math.Quaternion)
requires bone < pose.bone_count
{
    let local := rest_frame.conjugate() * (rotation * rest_frame);
    let turned := &mut pose.local[bone];
    // Under what the pose already does.
    turned.rotation = (local * turned.rotation).normalize();
};

/// The pose as text, a line a bone, indented by depth.
pub const Skeleton.pose_print := fn(
    skeleton: *Skeleton,
    pose: *Pose,
    out: *mut io.Writer,
) -> Result(void, error.Error) {
    let mut depths: u32[BONES_MAX] = .{};
    for (index, bone) in skeleton.bones |> iter.enumerate() {
        depths[index] = if let .some(parent) := bone.parent { depths[parent] + 1 } else { 0 };
        for _ in 0 .. depths[index] {
            out.write("  ")!;
        }
        let local := &pose.local[index];
        out.write(f"{index} {bone.name} at {local.position} turned {local.rotation} scaled {local.scale}\n")!;
    }
};

/// One clip and its clock.
pub const Animator := struct {
    clip: ?ClipId = .none;
    seconds: f32 = 0.0;
    /// The clock before the last update, where a frame between two ticks starts from.
    seconds_before: f32 = 0.0;
    /// Below zero it plays backward, which goes round as well.
    speed: f32 = 1.0;
    is_playing: b8 = false;
    is_looping: b8 = true;
    /// Set once a clip that does not loop arrives, and until the next `play`.
    is_finished: b8 = false;
} requires math.is_finite(seconds) and math.is_finite(speed);

/// From the start and at normal speed.
pub const Animator.play := fn(animator: *mut Animator, clip: ClipId, is_looping: b8 = true) {
    *animator = .{ clip = .some(clip), is_playing = true, is_looping };
};

/// Moves the clock by `seconds` times the speed. A step of 0, as in a hit stop, changes nothing. A clip of no length that
/// does not loop is finished by the first update.
pub const Animator.update := fn(animator: *mut Animator, skeleton: *Skeleton, seconds: f32)
requires math.is_finite(seconds)
{
    animator.update_clip(skeleton.clip_asked(animator.clip), seconds);
};

/// `update` with the animator's clip found by the caller, who has use for it too. `clip` is `.none` for one the skeleton
/// lacks.
pub const Animator.update_clip := fn(animator: *mut Animator, clip: ?*Clip, seconds: f32)
requires math.is_finite(seconds)
{
    // Also without the clip, as after its model was loaded again without it, or a frame would go on between the two.
    animator.seconds_before = animator.seconds;
    let .some(playing) := clip else {
        return;
    };
    if not animator.is_playing {
        return;
    }
    if playing.seconds <= 0.0 {
        animator.seconds = 0.0;
        animator.seconds_before = 0.0;
        animator.is_playing = animator.is_looping;
        animator.is_finished = not animator.is_looping;
        return;
    }
    let step := seconds * animator.speed;
    if step == 0.0 {
        return;
    }
    let moved := animator.seconds + step;
    if animator.is_looping {
        animator.seconds = wrap(moved, playing.seconds);
        return;
    }
    animator.seconds = math.clamp(moved, 0.0 ..= playing.seconds);
    // By the way it plays: one that goes backward starts at the end.
    if (step > 0.0 and moved >= playing.seconds) or (step < 0.0 and moved <= 0.0) {
        animator.is_playing = false;
        animator.is_finished = true;
    }
};

/// Into `0 .. length`, also from below, so a long pause or playing backward goes round.
pub const wrap := fn(seconds: f32, length: f32) -> f32 {
    let rest := math.fmod(seconds, length);
    return if rest < 0.0 { rest + length } else { rest };
};

/// The clock `alpha` of the way from before the last update to now. One that went round moved a little and not back
/// through the clip.
pub const clock_between := fn(before: f32, now: f32, length: f32, is_looping: b8, alpha: f32) -> f32 {
    let goes_round := is_looping and length > 0.0;
    let mut step := now - before;
    if goes_round and step > length * 0.5 {
        step -= length;
    } else if goes_round and step < -length * 0.5 {
        step += length;
    }
    // Back from now, so an alpha of 1 is exactly the update's own moment.
    let seconds := now - step * (1.0 - alpha);
    return if goes_round { wrap(seconds, length) } else { seconds };
};

/// The pose to draw at `app.Frame.alpha`; 1 is that of the last update.
pub const Animator.pose := fn(animator: *Animator, skeleton: *Skeleton, alpha: f32 = 1.0) -> Pose {
    let mut pose: Pose = .{};
    animator.pose_into(skeleton, alpha, &mut pose);
    return pose;
};

/// `pose` written into `out`, the bones of the skeleton and no others.
pub const Animator.pose_into := fn(animator: *Animator, skeleton: *Skeleton, alpha: f32, out: *mut Pose) {
    let clip := skeleton.clip_asked(animator.clip);
    let length: f32 = if let .some(playing) := clip { playing.seconds } else { 0.0 };
    skeleton.sample_into(
        clip,
        clock_between(animator.seconds_before, animator.seconds, length, animator.is_looping, alpha),
        out,
    );
};
