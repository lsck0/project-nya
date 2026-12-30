//! The game's state as its story reads and changes it. One type of the game answers the checks and takes the changes of
//! its dialogues, quests, achievements and hints, and since it is a plain value a test can copy it and walk every
//! branch.
//!
//! ```nya
//! const Flag := enum { met_smith; };
//! const Tale := struct { flags: Keyed(Flag, s32) = .{}; gold: u32 = 0; };
//! const Tale.Check := union { is_set: Flag; gold_at_least: u32; };
//! const Tale.holds := fn(tale: *Tale, check: *Tale.Check) -> b8 {
//!     return switch *check {
//!         case .is_set(flag): { *tale.flags[flag] != 0 };
//!         case .gold_at_least(count): { tale.gold >= count };
//!     };
//! };
//! const Tale.Change := union { set: Flag; pay: u32; };
//! const Tale.apply := fn(tale: *mut Tale, change: *Tale.Change) {
//!     switch *change {
//!         case .set(flag): { *tale.flags[flag] = 1; };
//!         case .pay(count): { tale.gold = math.subtract_saturate(tale.gold, count); };
//!     }
//! };
//! ```
scope tale;

const .{ Subject } := scope "engine/rules/subject";

/// What a story runs on.
pub const Tale := struct {} requires Self: Subject;
pub const Tale.Change: type;
/// Depends on the state and the change only, so a story plays the same way twice.
pub const Tale.apply: fn(tale: *mut Self, change: *Self.Change);

/// A state that also counts, what an achievement's progress reads.
pub const Counting := struct {} requires Self: Subject;
pub const Counting.Count: type;
pub const Counting.count: fn(tale: *Self, count: *Self.Count) -> u64;
