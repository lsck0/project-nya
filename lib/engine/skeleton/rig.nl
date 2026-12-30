//! What bends toward what after the clips: feet to the ground, a hand to a handle, a head toward who speaks. A model file
//! keeps none of it, so it is written in a `.nc` file beside the model:
//!
//! ```nya
//! const chains: Slice(*ChainData) = .{
//!     .{ name = "leg", root = "thigh.L", mid = "shin.L", end = "foot.L", target = "foot_target.L", pole = "knee.L" },
//!     .{ name = "tail", root = "cloth1", mid = "cloth2", end = "cloth3", pole_offset = .{ 0.0, -1.0, 0.0 } },
//! };
//! const aims: Slice(*AimData) = .{
//!     .{
//!         name = "look",
//!         bones = .{ "spine", "neck", "head" },
//!         weights = .{ 0.2, 0.3, 0.5 },
//!         forward = .{ 0.0, 0.0, 1.0 },
//!         angle_max = 1.2,
//!     },
//! };
//! ```
//!
//! `asset.rig("hero_rig.nc")` reads it, and what it can be wrong about without a skeleton does not build.
//!
//! ```nya
//! let mut rig := Rig.create(data, skeleton)!;
//! rig.chain_point_set("tail", .some(grab))!;
//! let mut pose := hero.pose(skeleton, frame.alpha);
//! _ = rig.solve(skeleton, &mut pose);
//! ```
scope rig;

const arena := scope "std/arena";
const asset := scope "engine/asset";
const hash := scope "std/hash";
const iter := scope "std/iter";
const list := scope "std/list";
const math := scope "std/math";
const meta := scope "std/meta";
const serde := scope "std/serde";
const shown := scope "engine/shown";
const .{ Pose, Skeleton, TwoBones, across, bend } := scope "engine/skeleton";

pub const CHAINS_MAX: u32 = 8;
pub const AIMS_MAX: u32 = 4;
/// A head, a neck and two of a spine. More shares of one turn do not show.
pub const AIM_BONES_MAX: u32 = 4;

/// How far past 1 an aim's weights may sum, so three thirds written by hand are taken.
const WEIGHT_SLACK: f32 = 1e-4;

const EPSILON: f32 = 1e-6;

// The file.

pub const RigData := struct {
    chains: Slice(*ChainData) = .{};
    aims: Slice(*AimData) = .{};
};

/// Bones by name: `mid` a child of `root`, and `end` of `mid`.
pub const ChainData := struct {
    name: String;
    root: String;
    mid: String;
    end: String;
    /// The bone `end` reaches for, where the clips left it. `.none` for a point the game sets.
    target: ?String = .none;
    /// The bone the middle bends toward, `.none` for `mid` itself.
    pole: ?String = .none;
    /// Added to it, in the model's space.
    pole_offset: f32[3] = .{ 0.0, 0.0, 0.0 };
};

pub const AimData := struct {
    name: String;
    /// Each above the next. The last one looks at the goal.
    bones: Slice(*String);
    /// Each bone's share of the turn. A sum under 1 leaves the last short of the goal.
    weights: Slice(*f32);
    /// Where the last bone looks, in its own frame.
    forward: f32[3];
    /// The most the last bone turns, in radians, up to pi.
    angle_max: f32;
    target: ?String = .none;
};

/// Everything that can be wrong without a skeleton, so a file is checked while compiling. `.none` when nothing is.
pub const RigData.fault := fn(data: *RigData) -> ?String {
    if data.chains.count > CHAINS_MAX or data.aims.count > AIMS_MAX {
        return .some(f"more than {CHAINS_MAX} chains or {AIMS_MAX} aims");
    }
    for (index, chain) in data.chains |> iter.enumerate() {
        for other in data.chains[0 .. index] {
            if other.name == chain.name {
                return .some(f"two chains called {chain.name}");
            }
        }
        if chain.name.count == 0 or not math.is_finite(f32x3.{ chain.pole_offset }) {
            return .some(f"chains[{index}] needs a name and a finite pole_offset");
        }
    }
    for (index, aim) in data.aims |> iter.enumerate() {
        for other in data.aims[0 .. index] {
            if other.name == aim.name {
                return .some(f"two aims called {aim.name}");
            }
        }
        if let .some(reason) := aim.fault() {
            return .some(f"aims[{index}] {reason}");
        }
    }
    return .none;
};

const AimData.fault := fn(aim: *AimData) -> ?String {
    if aim.name.count == 0 {
        return .some("has no name");
    }
    if aim.bones.count == 0 or aim.bones.count > AIM_BONES_MAX or aim.weights.count != aim.bones.count {
        return .some(f"needs 1 to {AIM_BONES_MAX} bones and a weight for each");
    }
    let mut total: f32 = 0.0;
    for weight in aim.weights {
        if not (*weight >= 0.0 and *weight <= 1.0) {
            return .some(f"has the weight {*weight}, which is not from 0 to 1");
        }
        total += *weight;
    }
    if total > 1.0 + WEIGHT_SLACK {
        return .some(f"has weights that sum to {total}, which turns past the goal");
    }
    let forward: f32x3 = .{ aim.forward };
    if not math.is_finite(forward) or math.length(forward) <= EPSILON {
        return .some("has a forward without a direction");
    }
    // Pi written by hand is let through.
    if not (aim.angle_max > 0.0 and aim.angle_max <= math.pi + 0.001) {
        return .some("needs an angle_max above 0 and up to pi");
    }
    return .none;
};

// The file as an asset, `asset.rig`.

pub const RigData.Options := struct {};
pub const RigData.asset_name := "rig";

pub const RigData.Facts := struct {
    /// Read while compiling.
    data: RigData;
};

const data_read := fn(content: Slice(*u8), memory: *mut arena.Arena) -> Result(RigData, String) {
    let data := switch serde.nc_parse(RigData, content, memory) {
        case .value(data): { data };
        case .error(reason): { return .error(f"{reason}"); };
    };
    return if let .some(reason) := data.fault() { .error(reason) } else { .value(data) };
};

pub const RigData.check := fn(content: Slice(*u8), _: *RigData.Options) -> Result(RigData.Facts, String) {
    return .value(.{ data = data_read(content, meta.arena())! });
};

pub const RigData.decode := fn(
    loading: *mut asset.Loading,
    _: *RigData.Options,
    facts: ?*RigData.Facts,
) -> Result(RigData, asset.Failure) {
    if let .some(known) := facts {
        return .value(known.data);
    }
    return switch data_read(loading.bytes, loading.memory) {
        case .value(data): { .value(data) };
        case .error(reason): { .error(loading.malformed(reason)) };
    };
};

pub const RigData.needs_file := fn(_: *RigData.Facts) -> b8 {
    return false;
};

/// Tells `engine/shown` what the chains and aims are called, for a debug view of a `Rig`.
pub const RigData.names_add := fn(data: *RigData) -> Result(void, shown.NameError) {
    for chain in data.chains {
        shown.name_add(u64.(part_id(chain.name)), chain.name)!;
    }
    for aim in data.aims {
        shown.name_add(u64.(part_id(aim.name)), aim.name)!;
    }
};

pub const RigData.upload := fn(data: *mut RigData, uploads: *mut asset.Uploads) -> Result(void, asset.Failure) {
    return uploads.named(data.names_add());
};

// The rig of one skeleton.

pub const Goal := union {
    /// Of the pose as the clips made it.
    bone: u32;
    /// In the model's space.
    point: f32x3;
    /// Nothing asked: the clips' pose stays.
    none;
};

/// The name of a chain or an aim as a number. A rig is saved and wound back, and outlives the file its names are in.
pub const PartId := distinct u64;

pub const part_id := fn(name: String) -> PartId {
    return PartId.(hash.wyhash(name.bytes()));
};

pub const Chain := struct {
    id: PartId;
    bones: TwoBones;
    goal: Goal;
    pole: u32;
    pole_offset: f32x3;
};

pub const Aim := struct {
    id: PartId;
    bones: list.Fixed(u32, AIM_BONES_MAX) = .{};
    weights: list.Fixed(f32, AIM_BONES_MAX) = .{};
    forward: f32x3;
    angle_max: f32;
    goal: Goal;
};

/// One character's, since the points in it are the character's.
pub const Rig := struct {
    chains: list.Fixed(Chain, CHAINS_MAX) = .{};
    aims: list.Fixed(Aim, AIMS_MAX) = .{};
    /// `Skeleton.stamp` of the one its bones were found in.
    stamp: u64;
};

pub const RigError := union {
    /// The file itself, `RigData.fault`.
    wrong: String;
    bone_missing: struct { entry: String; bone: String; };
    /// The three are no parent, child and grandchild.
    not_a_row: String;
    /// A bone of an aim does not stand below the one before it.
    out_of_order: struct { entry: String; bone: String; };
};

const bone_find := fn(skeleton: *Skeleton, entry: String, bone: String) -> Result(u32, RigError) {
    let .some(found) := skeleton.bone(bone) else {
        return .error(.bone_missing(.{ entry, bone }));
    };
    return .value(found);
};

const goal_find := fn(skeleton: *Skeleton, entry: String, target: ?String) -> Result(Goal, RigError) {
    let .some(bone) := target else {
        return .value(.none);
    };
    return .value(.bone(bone_find(skeleton, entry, bone)!));
};

/// Nothing of `data` is kept but numbers. The names in an error are the file's.
pub const Rig.create := fn(data: *RigData, skeleton: *Skeleton) -> Result(Rig, RigError) {
    if let .some(reason) := data.fault() {
        return .error(.wrong(reason));
    }
    let mut rig: Rig = .{ stamp = skeleton.stamp };
    for chain in data.chains {
        let bones: TwoBones = .{
            root = bone_find(skeleton, chain.name, chain.root)!,
            mid = bone_find(skeleton, chain.name, chain.mid)!,
            end = bone_find(skeleton, chain.name, chain.end)!,
        };
        // Said here and once, and not in every frame that would refuse to bend it.
        if not bones.is_row(skeleton) {
            return .error(.not_a_row(chain.name));
        }
        _ = rig.chains.push(
            .{
                id = part_id(chain.name),
                bones,
                goal = goal_find(skeleton, chain.name, chain.target)!,
                pole = if let .some(pole) := chain.pole {
                    bone_find(skeleton, chain.name, pole)!
                } else {
                    bones.mid
                },
                pole_offset = .{ chain.pole_offset },
            },
        );
    }
    for aim in data.aims {
        let mut found: Aim = .{
            id = part_id(aim.name),
            forward = math.normalize(f32x3.{ aim.forward }),
            angle_max = math.min(aim.angle_max, math.pi),
            goal = goal_find(skeleton, aim.name, aim.target)!,
        };
        for (index, name) in aim.bones |> iter.enumerate() {
            let bone := bone_find(skeleton, aim.name, *name)!;
            // From the root to the tip, so each turn carries the bones below and the shares add up there.
            if index > 0 {
                let above := found.bones.items[index - 1];
                if bone == above or not skeleton.is_under(bone, above) {
                    return .error(.out_of_order(.{ entry = aim.name, bone = *name }));
                }
            }
            _ = found.bones.push(bone);
            _ = found.weights.push(aim.weights[index]);
        }
        _ = rig.aims.push(found);
    }
    return .value(rig);
};

/// The rig made again for a file or a model that changed, each point kept under its name. On an error it is as it was.
pub const Rig.adopt := fn(rig: *mut Rig, data: *RigData, skeleton: *Skeleton) -> Result(void, RigError) {
    let mut made := Rig.create(data, skeleton)!;
    for chain in made.chains.items[0 .. made.chains.count] {
        if let .some(before) := rig.chain(chain.id) and before.goal is .point(_) and chain.goal is .none {
            chain.goal = before.goal;
        }
    }
    for aim in made.aims.items[0 .. made.aims.count] {
        if let .some(before) := rig.aim(aim.id) and before.goal is .point(_) and aim.goal is .none {
            aim.goal = before.goal;
        }
    }
    *rig = made;
};

const Rig.chain := fn(rig: *mut Rig, id: PartId) -> ?*mut Chain {
    for chain in rig.chains.items[0 .. rig.chains.count] {
        if chain.id == id {
            return .some(chain);
        }
    }
    return .none;
};

const Rig.aim := fn(rig: *mut Rig, id: PartId) -> ?*mut Aim {
    for aim in rig.aims.items[0 .. rig.aims.count] {
        if aim.id == id {
            return .some(aim);
        }
    }
    return .none;
};

pub const PointError := union {
    unknown_name;
    /// The file gives it a bone to follow.
    follows_bone;
};

const goal_set := fn(goal: *mut Goal, point: ?f32x3) -> Result(void, PointError) {
    if *goal is .bone(_) {
        return .error(.follows_bone);
    }
    *goal = if let .some(at) := point { .point(at) } else { .none };
};

/// Where the end of the chain reaches, in the model's space, or `.none` to let go.
pub const Rig.chain_point_set := fn(rig: *mut Rig, name: String, point: ?f32x3) -> Result(void, PointError)
requires math.is_finite(point.or(.{ 0, 0, 0 }))
{
    let .some(chain) := rig.chain(part_id(name)) else {
        return .error(.unknown_name);
    };
    goal_set(&mut chain.goal, point)!;
};

/// Where the aim looks.
pub const Rig.aim_point_set := fn(rig: *mut Rig, name: String, point: ?f32x3) -> Result(void, PointError)
requires math.is_finite(point.or(.{ 0, 0, 0 }))
{
    let .some(aim) := rig.aim(part_id(name)) else {
        return .error(.unknown_name);
    };
    goal_set(&mut aim.goal, point)!;
};

/// Where the goal is, read from `pose` by the bones above it alone, which is cheaper than a matrix for every bone.
const goal_point := fn(goal: Goal, skeleton: *Skeleton, pose: *Pose) -> ?f32x3 {
    return switch goal {
        case .bone(bone): { .some(skeleton.position(pose, bone)) };
        case .point(point): { .some(point) };
        case .none: { .none };
    };
};

/// What `solve` did, for a debug view: how many moved, and how many had a goal they could not take.
pub const Solved := struct {
    moved: u32 = 0;
    refused: u32 = 0;
};

/// Bends the chains and then turns the aims, so a head looks from where the legs left the body. Every goal is read from
/// the pose as it came, so no chain moves the target of a later one.
pub const Rig.solve := fn(rig: *Rig, skeleton: *Skeleton, pose: *mut Pose) -> Solved
requires rig.stamp == skeleton.stamp
{
    let mut solved: Solved = .{};
    if rig.chains.count == 0 and rig.aims.count == 0 {
        return solved;
    }
    @trace("skeleton.rig") {
        // First, all of them, since the bends change the pose the goals stand in.
        let mut targets: (?f32x3)[CHAINS_MAX] = .{};
        let mut poles: f32x3[CHAINS_MAX] = .{};
        for (index, chain) in rig.chains.view() |> iter.enumerate() {
            targets[index] = goal_point(chain.goal, skeleton, pose);
            if targets[index] is .some(_) {
                poles[index] = skeleton.position(pose, chain.pole) + chain.pole_offset;
            }
        }
        let mut goals: (?f32x3)[AIMS_MAX] = .{};
        for (index, aim) in rig.aims.view() |> iter.enumerate() {
            goals[index] = goal_point(aim.goal, skeleton, pose);
        }
        for (index, chain) in rig.chains.view() |> iter.enumerate() {
            if let .some(target) := targets[index] {
                let is_bent := bend(skeleton, pose, chain.bones, target, poles[index]) is .value;
                solved.moved += if is_bent { 1 } else { 0 };
                solved.refused += if is_bent { 0 } else { 1 };
            }
        }
        for (index, aim) in rig.aims.view() |> iter.enumerate() {
            if let .some(goal) := goals[index] {
                let is_turned := aim_turn(skeleton, aim, goal, pose);
                solved.moved += if is_turned { 1 } else { 0 };
                solved.refused += if is_turned { 0 } else { 1 };
            }
        }
    }
    return solved;
};

/// False for a goal on the last bone, which says nothing about a direction.
const aim_turn := fn(skeleton: *Skeleton, aim: *Aim, goal: f32x3, pose: *mut Pose) -> b8 {
    let tip := aim.bones.items[aim.bones.count - 1];
    let away := goal - skeleton.position(pose, tip);
    let reach := math.length(away);
    if reach <= EPSILON {
        return false;
    }
    let turned := (skeleton.frame(pose, tip) * pose.local[tip].rotation).normalize();
    let facing := math.normalize(turned.rotate(aim.forward));
    let wanted := away / reach;
    let angle := math.min(math.acos(math.clamp(math.dot(facing, wanted), -1.0 ..= 1.0)), aim.angle_max);
    // One axis for every bone, so the shares add up about it. Straight behind, any axis is as good.
    let turning := math.cross(facing, wanted);
    let axis := if math.length(turning) > EPSILON { math.normalize(turning) } else { across(facing) };
    for index in 0 .. aim.bones.count {
        let bone := aim.bones.items[index];
        let share := math.Quaternion.about(axis, angle * aim.weights.items[index]);
        // The frame anew for each, since it holds the turns above.
        pose.turn(bone, skeleton.frame(pose, bone), share);
    }
    return true;
};
