//! How agents decide: behaviour trees over whole crowds, state machines, choices by score, senses that fade, targets,
//! the pacing of a fight, and who is whose friend.
//!
//! Every decision depends on its inputs and the seed only, budgets count nodes and never time, and each keeps its
//! reasons: `Crowd.reasons`, `Machine.refusals`, `Brain.weigh`, `Senses.unseen`, `Targeting.score`, `Director.held_by`.
scope behaviour;

pub const .{
    Director,
    DirectorResumed,
    GROUPS_MAX,
    Group,
    Held,
    Pacing,
    Phase,
    Pressure,
    SPAWNS_MAX,
    Script,
    Spawn,
    Wave,
} := scope "engine/behaviour/director";
pub const .{
    Attitude,
    Factions,
    FactionsProblem,
    Relation,
    Reputation,
    StandingChange,
} := scope "engine/behaviour/faction";
pub const .{ Change, Changed, Machine, MachineProblem, Place, Refusal, Transition, places_show } :=
    scope "engine/behaviour/machine";
pub const .{ Memory, Noise, REMEMBERED_MAX, Remembered, Sense, Senses, Unseen } := scope "engine/behaviour/perception";
pub const .{ Became, Item, Restored, Restoring, Saved } := scope "engine/behaviour/restored";
pub const .{ Assist, Candidate, Hold, Lock, Miss, Side, Targeting, Viewer } := scope "engine/behaviour/target";
pub const .{
    Crowd,
    CrowdCopy,
    CrowdOptions,
    CrowdReport,
    CrowdSaved,
    CrowdTick,
    CrowdChange,
    Fit,
    DEPTH_MAX,
    Kind,
    Leaf,
    Mind,
    NODES_MAX,
    Node,
    Outcome,
    Reasons,
    Status,
    Step,
    Tree,
    TreeFault,
    TreeProblem,
} := scope "engine/behaviour/tree";
pub const .{ Brain, BrainProblem, Choice, Consideration, Curve, Pick, Weighed } :=
    scope "engine/behaviour/utility";
