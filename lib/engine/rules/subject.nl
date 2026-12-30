//! What machines, dialogues and stories ask their conditions of, so one type of the game answers for all of them.
//!
//! ```nya
//! const Guard := struct { health: f32; sees_player: b8; };
//! const Guard.Check := union { sees_player; health_below: f32; };
//! const Guard.holds := fn(guard: *Guard, check: *Guard.Check) -> b8 {
//!     return switch *check {
//!         case .sees_player: { guard.sees_player };
//!         case .health_below(share): { guard.health < share };
//!     };
//! };
//! ```
scope subject;

const .{ arena } := scope "std";
const condition := scope "engine/rules/condition";

/// A type that answers its own checks. Answering changes nothing, and asks no other condition of the same checks: its
/// levels would add to those of the one that asks, and together they may pass `condition.DEPTH_MAX`.
pub const Subject := struct {};
pub const Subject.Check: type;
pub const Subject.holds: fn(subject: *Self, check: *Self.Check) -> b8;

/// Whether `wanted` holds for `subject`.
pub const holds := fn(wanted: *condition.Condition(S.Check), subject: *$S) -> b8
requires S: Subject
{
    return wanted.holds(fn[subject](check) subject.holds(check));
};

/// Each part of `wanted` with its answer, what a debug window shows for a decision that was refused.
pub const explain := fn(
    memory: *mut arena.Arena,
    wanted: *condition.Condition(S.Check),
    subject: *$S,
) -> Result(Slice(*condition.Line(S.Check)), arena.OutOfMemory)
requires S: Subject
{
    return wanted.explain(fn[subject](check) subject.holds(check), memory);
};
