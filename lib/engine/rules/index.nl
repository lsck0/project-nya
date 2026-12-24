//! The rules under a game's numbers: dice, loot, stats, conditions, levels, ratings, money. Each is a module of its
//! own, used alone, over the program's own enums and unions, and none needs a world, a window or a clock: a step is a
//! number passed in and chance is a generator passed in, so all of it runs headless and replays from its seed.
//!
//! What a rule works out it also explains: `Stat.explain`, `Roll`, `Loot.picks`, `Condition.explain` and a ledger's
//! entries are the reasons as data, `explain` the forms they share.
scope rules;

pub const explain := scope "engine/rules/explain";
pub const .{ Subject } := scope "engine/rules/subject";
pub const .{ dice, Dice, Roll } := scope "engine/rules/dice";
pub const loot := scope "engine/rules/loot";
pub const stat := scope "engine/rules/stat";
pub const condition := scope "engine/rules/condition";
pub const tagging := scope "engine/rules/tag";
pub const fair := scope "engine/rules/fair";
pub const .{ Cooldown, Timer } := scope "engine/rules/cooldown";
pub const progression := scope "engine/rules/progression";
pub const rating := scope "engine/rules/rating";
pub const wallet := scope "engine/rules/wallet";
