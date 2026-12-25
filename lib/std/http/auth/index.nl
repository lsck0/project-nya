//! Who is calling: the requirement that a route is called by someone known, and the caller it gives the handler.
//!
//! ```nya
//! const auth := scope "std/http/auth";
//!
//! #http.Route.{ method = .get, path = "/profile", response = Profile, statuses = .{ .ok } }
//! #auth.SignedIn.{}
//! const profile_show := fn(exchange: *mut http.Exchange, caller: auth.Caller) -> Result(http.Status, error.Error) { }
//! ```
//!
//! What changes the ways into an account asks for more, `#auth.Confirmed.{}`.
//!
//! With accounts, a websocket or a resumable stream ends with the session that opened it, whatever ended that:
//! `std/http/auth/session_sockets` says how soon. What a permission taken away does to one that is open stands at
//! `std/http/sockets`.
//!
//! A `Caller` is made by a check and by nothing else, so a handler that takes one cannot be reached without it.
//!
//! This much needs no account and no table: `context.auth.verifier = .some(auth.token_verifier(&secrets, memory)!)` knows
//! callers by a signed token alone. Accounts are `std/accounts`, and these scopes put them on routes, each by itself:
//! `std/http/auth/routes`, `passkeys`, `mail_routes`, `provider_routes`, `admin_routes` and `files`. A signed statement
//! of what a site serves is `std/http/auth/attestation`. What their tests have to show is listed at `std/accounts`.
scope auth;

const callers := scope "std/accounts/caller";
const signed_in := scope "std/http/auth/signed_in";

/// Signed tokens: `token.sign` makes one.
pub const token := scope "std/accounts/token";

pub const AccountId := callers.AccountId;
pub const Caller := callers.Caller;
pub const Facts := callers.Facts;
pub const Proof := callers.Proof;
pub const Scope := callers.Scope;
pub const Scopes := callers.Scopes;
pub const SessionId := callers.SessionId;

pub const Confirmed := signed_in.Confirmed;
pub const ContextAuth := signed_in.ContextAuth;
pub const Credential := signed_in.Credential;
pub const FRESH := signed_in.FRESH;
pub const lack_of := signed_in.lack_of;
pub const SESSION_COOKIE := signed_in.SESSION_COOKIE;
pub const SignedIn := signed_in.SignedIn;
pub const Verdict := signed_in.Verdict;
pub const Verifier := signed_in.Verifier;
pub const credential_of := signed_in.credential_of;
pub const token_verifier := signed_in.token_verifier;
