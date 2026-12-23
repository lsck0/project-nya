//! Conversations: graphs of lines and choices over the game's own state, checked while compiling, saved by name, and
//! walked down every branch by a test.
scope dialogue;

pub const .{ Blip, Reveal, Voice } := scope "engine/speaker";
pub const .{
    Choice,
    Dialogue,
    DialogueFault,
    DialogueProblem,
    Line,
    NODES_MAX,
    Node,
    NodeKind,
    Offer,
    Answer,
    Stand,
    TIMEOUT_MAX,
    Talk,
    TalkError,
    TalkExplored,
    TalkMove,
    TalkFindings,
    TalkPlace,
    Timeout,
} := scope "engine/dialogue/talk";
