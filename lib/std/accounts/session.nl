//! Sessions: what a browser or a player's client shows after signing in, and the only way from there to a `Caller`.
//!
//! ```nya
//! switch session.check(&accounts, received, memory)! {
//!     case .caller(caller): { };
//!     case .refused(_): { };
//! }
//! ```
scope session;

const sessions := scope "std/accounts/internal/sessions";

pub const ACCESS_LIFE := sessions.ACCESS_LIFE;
pub const Token := sessions.Token;
pub const Place := sessions.Place;
pub const Opened := sessions.Opened;
pub const Reason := sessions.Reason;
pub const Verdict := sessions.Verdict;
pub const check := sessions.check;
pub const rotate := sessions.rotate;
pub const end := sessions.end;
pub const end_by_token := sessions.end_by_token;
pub const id_by_token := sessions.id_by_token;
pub const end_all := sessions.end_all;
pub const is_live := sessions.is_live;
pub const over := sessions.over;
pub const over_many := sessions.over_many;
pub const list := sessions.list;
pub const access_create := sessions.access_create;
pub const access_check := sessions.access_check;
