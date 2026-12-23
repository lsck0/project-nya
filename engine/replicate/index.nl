//! One world for many players. The host runs it and tells each player what they may know of it; a player's machine runs
//! that player's own commands ahead and draws the rest a little late. What is told stands on the fields of the entity:
//!
//! ```nya
//! const Monster := struct {
//!     #replicate.Sent.{ step = 1.0 / 64.0, is_blended = true }
//!     position: f32x3 = .{ 0, 0, 0 };
//!     #replicate.Sent.{ step = 1.0, is_blended = true }
//!     rotation: math.Quaternion = math.Quaternion.identity;
//!     #replicate.Sent.{ step = 1.0 / 64.0 }
//!     velocity: f32x3 = .{ 0, 0, 0 };
//!     #replicate.Sent.{ every = 4 }
//!     health: s16 = 10;
//!     #replicate.Sent.{ to = .owner }
//!     ammunition: u16 = 0;
//!     #replicate.Owner
//!     owner: ?replicate.Player = .none;
//!     /// Not tagged, so it never leaves the host.
//!     plan: Plan = .wait;
//!     status: world.StatusSet = .{};
//! };
//! ```
//!
//! | module | what |
//! |---|---|
//! | `server` | players, commands, snapshots, interest, budget, shots |
//! | `client` | prediction, correction, the view between snapshots |
//! | `frame` | the tags, and a snapshot as bytes |
//! | `ledger` | a match somebody else can check |
//! | `manifest` | what a player must share with a host |
//! | `chat` | what players write |
//!
//! Host and players are plain values with no state beside them, so a test holds one host and many players in one
//! process over `std/net/conditions` or the simulated network and runs a bad evening again from its seed.
//!
//! What to prove once this runs, by the review of its first form; `std/net/transport` lists one to six:
//!
//! 7. Fuzz `serde.plain_read` over types with predicates, clauses, lists, texts and enums: no trap, and no more memory
//!    than its `memory_max`.
//! 8. Fuzz `frame.read` with `Client.receive`, every number of the head hostile, and then go on playing: no trap.
//! 9. Property: what `frame.read` makes of `frame.write` under loss, another order, changing relations and slots used
//!    again is the host's own view, and never holds a field its reader is not in the audience of.
//! 10. Simulate `Server` with hostile and honest players: the honest ones break no rule, and no arrival and no
//!     departure is lost.
//! 11. Simulate `engine/coedit` with hostile paths, other spellings, locks and sizes: no trap, no way past a lock, and
//!     all copies equal once it is quiet.
//! 12. Simulate a host that stands still for a second among honest players: nobody is let go, no rule counts as broken,
//!     and the delay of their commands is back where it was within two seconds.
//! 13. Simulate joining a large world over a slow way that loses packets: the first snapshot is there within its bytes'
//!     time and a bound, and so is each after it, with much of the world moving. Where nothing is lost there are as
//!     many as the budget allows.
//! 14. Property: `coedit.Session.person_remove` over every small table of locks leaves exactly those of the others.
//! 15. Simulate a player that floods events beside one that edits: every edit is answered, and all copies end equal.
//! 16. Fuzz `rewind` recordings and `ledger.load` on files that were changed, and play what loads: no trap, and bounded
//!     time and memory.
scope replicate;

const client := scope "engine/replicate/client";
const frame := scope "engine/replicate/frame";
const message := scope "engine/replicate/message";
const server := scope "engine/replicate/server";

pub const .{ Player, Audience, Sent, Owner, Team, Relation, Reference } := frame;
pub const .{ Server, Interest, Near, Viewer, Violation, Why, PlayerRow, Cost, Room } := server;
pub const ServerOptions := server.Options;
pub const ServerHappened := server.Happened;
/// Whom `Server.tell` tells.
pub const Listeners := server.Audience;
pub const .{ Client, State, Correction } := client;
pub const ClientOptions := client.Options;
pub const ClientHappened := client.Happened;
pub const Refusal := message.Refusal;

pub const chat := scope "engine/replicate/chat";
pub const ledger := scope "engine/replicate/ledger";
pub const manifest := scope "engine/replicate/manifest";
