//! Hangs a cloth on a skeleton: pins that follow bones, a cape on two shoulders, and capsules that keep it off the
//! limbs. A rig is plain data that an `.nc` file fills through `std/serde`.
scope cloth_rig;

const cloth := scope "engine/physics/cloth";
const hitbox := scope "engine/physics/hitbox";
const iter := scope "std/iter";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";

pub const PINS_MAX: u64 = 64;

pub const Pin := struct {
    /// Of the cloth, by row.
    particle: u32;
    bone: String;
    /// In the bone's frame.
    offset: f32x3 = .{};
};

pub const Capsule := struct {
    bone: String;
    /// Its two ends in the bone's frame.
    from: f32x3;
    to: f32x3;
    radius: f32;
};

pub const Rig := struct {
    pins: Slice(*Pin) = .{};
    /// `capsules_of` makes them from a character's hitboxes.
    capsules: Slice(*Capsule) = .{};
};

pub const Capsules := list.Fixed(Capsule, cloth.CAPSULES_MAX);

/// The capsules nearest to a character's hitboxes. A box gives one along its longest side, as wide as the wider of the
/// other two and flush with its ends, so its edges stand out a little.
pub const capsules_of := fn(boxes: Slice(*hitbox.Hitbox)) -> Result(Capsules, union { too_many: u64; }) {
    let mut made: Capsules = .{};
    for box in boxes {
        let turn := math.Quaternion.from_euler(box.rotation);
        let mut axis: f32x3 = .{ 0, 1, 0 };
        let mut radius: f32 = 0.0;
        let mut half: f32 = 0.0;
        switch box.shape {
            case .capsule(capsule): {
                radius = capsule.radius;
                half = capsule.length * 0.5;
            };
            case .box(size): {
                let mut longest: u64 = 0;
                for side in u64.(1) .. 3 {
                    if size[side] > size[longest] {
                        longest = side;
                    }
                }
                axis = .{};
                axis[longest] = 1.0;
                for side in u64.(0) .. 3 {
                    if side != longest {
                        radius = math.max(radius, size[side] * 0.5);
                    }
                }
                half = math.max(size[longest] * 0.5 - radius, 0.0);
            };
        }
        let along := turn.rotate(axis) * half;
        if made.push(.{ bone = box.bone, from = box.offset - along, to = box.offset + along, radius }) is .error(_) {
            return .error(.too_many(boxes.count));
        }
    }
    return made;
};

pub const AttachError := union {
    /// More than `PINS_MAX` pins.
    too_many: u64;
    /// The pin at this place names no particle of the cloth.
    particle_missing: u64;
    /// Two pins hold this particle, which would land wherever the later one is.
    particle_twice: u32;
    /// The skeleton has no bone of this name.
    bone_missing: String;
    /// The pin or the capsule at this place holds a number that is not finite, or a radius that is none.
    number_out_of_bounds: u64;
    /// The matrix of this bone, or the model's, gives a place that is not finite.
    bone_lost: u32;
    /// The cloth has fewer capsules left than the rig wants.
    capsules_short: struct { wanted: u64; free: u64; };
};

const HeldPin := struct {
    particle: u32;
    bone: u32;
    offset: f32x3;
};

const HeldCapsule := struct {
    /// Its place in the cloth.
    capsule: u32;
    bone: u32;
    from: f32x3;
    to: f32x3;
};

/// A rig on a cloth, its bones found. A save leaves it out: after a load the program makes the cloth again and
/// attaches.
pub const Attached := struct {
    pins: list.Fixed(HeldPin, PINS_MAX) = .{};
    capsules: list.Fixed(HeldCapsule, cloth.CAPSULES_MAX) = .{};
};

/// It counts the particles and the capsules of one cloth and the bones of one skeleton.
pub const Attached.IS_OF_ONE_RUN: b8 = true;

/// Pins the cloth to the skeleton where it stands. `frames` are the bones' matrices in the model, `placement` the
/// model's in the world. A rig that is refused leaves the cloth as it was.
pub const attach := fn(
    sheet: *mut cloth.Cloth,
    rig: *Rig,
    bones: hitbox.Bones,
    frames: Slice(*f32x4x4),
    placement: f32x4x4,
) -> Result(Attached, AttachError) {
    let mut held := switch rig.resolve(sheet, bones, frames, placement) {
        case .value(held): { held };
        case .error(reason): {
            log.warn("a cloth rig was refused", .{ cloth = sheet.options.name, reason });
            return .error(reason);
        };
    };
    for (place, capsule) in held.capsules.view() |> iter.enumerate() {
        let frame := placement * frames[capsule.bone];
        let .value(index) := sheet.capsule_add(
            hitbox.point_in(frame, capsule.from),
            hitbox.point_in(frame, capsule.to),
            rig.capsules[place].radius * math.length(frame[0].xyz),
        ) else {
            unreachable("the free capsules were counted before");
        };
        capsule.capsule = index;
    }
    for pin in held.pins.view() {
        sheet.pin(pin.particle, hitbox.point_in(placement * frames[pin.bone], pin.offset));
    }
    return held;
};

/// Every check there is, before the cloth is touched.
const Rig.resolve := fn(
    rig: *Rig,
    sheet: *cloth.Cloth,
    bones: hitbox.Bones,
    frames: Slice(*f32x4x4),
    placement: f32x4x4,
) -> Result(Attached, AttachError) {
    let mut held: Attached = .{};
    if rig.pins.count > PINS_MAX {
        return .error(.too_many(rig.pins.count));
    }
    let free := sheet.capsules_free();
    if rig.capsules.count > free {
        return .error(.capsules_short(.{ wanted = rig.capsules.count, free }));
    }
    for (place, pin) in rig.pins |> iter.enumerate() {
        if u64.(pin.particle) >= sheet.positions.count {
            return .error(.particle_missing(place));
        }
        if not math.is_finite(pin.offset) {
            return .error(.number_out_of_bounds(place));
        }
        for other in held.pins.view() {
            if other.particle == pin.particle {
                return .error(.particle_twice(pin.particle));
            }
        }
        let bone := bones.find(pin.bone).or_error(.bone_missing(pin.bone))!;
        if not math.is_finite(hitbox.point_in(placement * frames[bone], pin.offset)) {
            return .error(.bone_lost(bone));
        }
        _ = held.pins.push(.{ particle = pin.particle, bone, offset = pin.offset });
    }
    for (place, capsule) in rig.capsules |> iter.enumerate() {
        let is_whole := math.is_finite(capsule.from) and math.is_finite(capsule.to) and math.is_finite(capsule.radius);
        if not is_whole or capsule.radius <= 0.0 {
            return .error(.number_out_of_bounds(place));
        }
        let bone := bones.find(capsule.bone).or_error(.bone_missing(capsule.bone))!;
        let frame := placement * frames[bone];
        let is_there := math.is_finite(hitbox.point_in(frame, capsule.from))
            and math.is_finite(hitbox.point_in(frame, capsule.to))
            and math.is_finite(capsule.radius * math.length(frame[0].xyz));
        if not is_there {
            return .error(.bone_lost(bone));
        }
        _ = held.capsules.push(.{ capsule = 0, bone, from = capsule.from, to = capsule.to });
    }
    return held;
};

/// Moves every pin and capsule to where its bone is, before the cloth's step, which sweeps them there. The pins and
/// the capsules of one bone, which come together, share its frame.
pub const Attached.follow := fn(held: *Attached, sheet: *mut cloth.Cloth, frames: Slice(*f32x4x4), placement: f32x4x4) {
    let mut frame_bone: ?u32 = .none;
    let mut frame := placement;
    for pin in held.pins.view() {
        if frame_bone != .some(pin.bone) {
            frame = placement * frames[pin.bone];
            frame_bone = .some(pin.bone);
        }
        sheet.pin(pin.particle, hitbox.point_in(frame, pin.offset));
    }
    for capsule in held.capsules.view() {
        if frame_bone != .some(capsule.bone) {
            frame = placement * frames[capsule.bone];
            frame_bone = .some(capsule.bone);
        }
        let from := hitbox.point_in(frame, capsule.from);
        sheet.capsule_move(capsule.capsule, from, hitbox.point_in(frame, capsule.to));
    }
};

/// Lets the cloth go, with the speed it has. Again does nothing.
pub const Attached.detach := fn(held: *mut Attached, sheet: *mut cloth.Cloth) {
    for pin in held.pins.view() {
        sheet.unpin(pin.particle);
    }
    for capsule in held.capsules.view() {
        sheet.capsule_remove(capsule.capsule);
    }
    held.pins.clear();
    held.capsules.clear();
};

/// What a rig on a cloth is in `context.live`: `context.live.open(&cloth_rig.Attached.KIND, "cape")`.
pub const Attached.KIND: live.Kind = .{ name = "cloth rig", numbers = .{ .{ name = "pins" }, .{ name = "capsules" } } };
const PINS: u64 = 0;
const CAPSULES: u64 = 1;

/// Writes the rig into `object`, after `attach` and `detach`: `follow` changes nothing
/// here. Whoever holds the rig opens the object beside it, never in it, and closes it on the same thread where it ends.
pub const Attached.show := fn(held: *Attached, object: live.Object) {
    context.live.capacity_set(object, PINS, PINS_MAX);
    context.live.set(object, PINS, held.pins.view().count);
    context.live.capacity_set(object, CAPSULES, cloth.CAPSULES_MAX);
    context.live.set(object, CAPSULES, held.capsules.view().count);
};
