//! A game's story over its own state: quests, cutscenes, achievements and hints as checked data, saved by name, and a
//! walk of every branch for the tests.
//!
//! Flags are a `Keyed(Flag, s32)` of the game's own enum, in its `Tale`.
scope story;

pub const .{
    Achievement,
    Achievements,
    AchievementsProblem,
    Earned,
    Goal,
    Record,
    Store,
    merge,
} := scope "engine/story/achievement";
pub const .{ ExploreOptions, Explored, Visit, explore } := scope "engine/story/explore";
pub const .{
    Hint,
    HintProgress,
    HintState,
    Hints,
    HintsProblem,
    HintHeld,
    HintReasons,
    HintsSaved,
} := scope "engine/story/hint";
pub const .{
    Book,
    BookExplored,
    BookProblem,
    ChangeKind,
    Definition,
    Leaving,
    Outline,
    Progress,
    QuestChange,
    QuestCheck,
    QuestError,
    QuestKind,
    QuestMove,
    QuestOutline,
    QuestProgress,
    QuestFindings,
    QuestsSeen,
    QuestState,
    STAGES_MAX,
    Situation,
    SituationMove,
    Stage,
    StageProgress,
    StageState,
} := scope "engine/story/quest";
pub const .{ Counting, Tale } := scope "engine/story/tale";
pub const .{
    Awaited,
    Does,
    Placed,
    Reel,
    ReelMark,
    ReelMisfit,
    ReelResumed,
    SECONDS_MAX,
    Score,
    Timed,
    Timeline,
    TimelineProblem,
    Track,
} := scope "engine/story/timeline";
pub const .{ Moment, MomentMove, WholeExplored, WholeOptions, explore_all } := scope "engine/story/whole";
