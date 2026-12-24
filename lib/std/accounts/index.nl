//! Accounts for anything that has people in it, a game server, a tool or a web service: who they are, how they prove
//! it, and what was done to them. It speaks no HTTP; `std/http/auth` puts it on routes.
//!
//! ```nya
//! const accounts := scope "std/accounts";
//!
//! let mut shared := accounts.Shared.create(.{ secrets, issuer = "Rooms", registration = .open })!;
//! let mut people := accounts.Accounts.open(&shared, connection)!;                 // one for each thread
//! let made := accounts.account.create(&people, .none, .{ name, password }, memory)!;
//! let answer := accounts.login.with_password(&people, .{ name, password }, memory)!;
//! ```
//!
//! What ends in a `Caller` is `login`, `keys`, `identity` and `session`, and nothing else makes one. What opens an
//! account is never stored: see `std/accounts/model`. The parts that need no table, `token`, `password`, `throttle`,
//! `second_factor`, `one_time`, `passkey`, `risk` and `work`, are imported by themselves from below this name, and
//! bring neither the tables nor a database along.
//!
//! What a test of accounts has to show, here and through the routes of `std/http/auth`, in the order of its worth:
//!
//! 1. Each received credential, header, cookie, refresh token, code and sealed token, fuzzed with UTF-8 of several
//!    bytes a character at every length, stops nothing.
//! 2. After 1024 invented names at the recovery, 20 other people sign in without a wait.
//! 3. After 10 wrong passwords from 5 addresses, the right one on a known device opens a session.
//! 4. 5000 accounts that sign in within one simulated day are all let in.
//! 5. In seeded schedules of proving again and refreshing against ending all sessions, disabling and a new password, a
//!    revoked session stays revoked, and nothing begun before opens one after.
//! 6. A proof by password alone does not take the second factor off, and a session from before the factor enrols no
//!    passkey.
//! 7. Of many threads that redeem one single-use secret, with a crash or a database fault at each statement, at most
//!    one succeeds, and no fault lets anyone in.
//! 8. Of two providers, one hostile, the honest one's code never reaches the other's `finish`.
//! 9. Every route against no credential, a token that may only read, an access token, a stale proof, a session without
//!    the factor, and a form of another site.
//! 10. Marked secrets in every credential turn up in no log, trace, live object, error or crash report. In the same run
//!     the times of answers for known and unknown names are alike, idle and with every slot of the password hash taken.
//! 11. While an old session and an access token ask on and on to end the others and send wrong proofs, its owner signs
//!     in, opens a reset link and finishes a second step.
//! 12. Texts of no code's form, five a minute with the right password, do not keep the owner's code from being taken.
//! 13. 300 new passwords at once from one session leave a slot for another person's login.
//! 14. With the login's throttle full, the work for each guess at one name still climbs to its bound, and a puzzle
//!     solved on the way stays good.
//! 15. Answers for a name with 100000 failed attempts and for one nobody has take the same time.
//! 16. A websocket of each of two sessions and one of an access token: signing out, ending one session, ending the
//!     others, a new password, a passkey removed, an account disabled or deleted, a session pushed out by one too many,
//!     ten wrong proofs, a replaced token shown again and an expiry each end exactly those of the sessions that are
//!     over, one log line for each. The same with the end written by a second process, after one interval at most.
//! 17. A session that ends at every step of its upgrade leaves no websocket behind, and neither does a database that is
//!     away for longer than `session_sockets.UNCONFIRMED_MAX`. While it is away for hours the watch's memory does not
//!     grow, and with handlers allocating beside it nothing is overwritten.
//! 18. A websocket opened with a copy of the cookie ends after a new password or second factor, and stays through a
//!     token refresh. A page that comes back as soon as it is cut off is let in with the new cookie.
//! 19. A flood at one name leaves two of four slots for hashes to logins at other names. Its owner hears of it once in
//!     a day, and a name nobody has gets the same answers.
scope accounts;

const base := scope "std/accounts/base";
const callers := scope "std/accounts/caller";
const model := scope "std/accounts/model";

pub const account := scope "std/accounts/account";
pub const factor := scope "std/accounts/factor";
pub const identity := scope "std/accounts/identity";
pub const keys := scope "std/accounts/keys";
pub const link := scope "std/accounts/link";
pub const login := scope "std/accounts/login";
pub const session := scope "std/accounts/session";

pub const Account := model.Account;
pub const MODELS := model.MODELS;

pub const Accounts := base.Accounts;
pub const Actor := base.Actor;
pub const Notice := base.Notice;
pub const NoticeKind := base.NoticeKind;
pub const Options := base.Options;
pub const Registration := base.Registration;
pub const SessionOptions := base.SessionOptions;
pub const Shared := base.Shared;
pub const Swept := base.Swept;
pub const sweep := base.sweep;

pub const AccountId := callers.AccountId;
pub const Caller := callers.Caller;
pub const Facts := callers.Facts;
pub const Proof := callers.Proof;
pub const Scope := callers.Scope;
pub const Scopes := callers.Scopes;
pub const SessionId := callers.SessionId;
