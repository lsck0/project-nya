//! Whoever a check has proven a request or a player to be. Every way to prove it is a function below `std/accounts`,
//! and nothing else can make a `Caller`, so a function that takes one cannot be reached without a check.
scope caller;

const proof := scope "std/accounts/internal/proof";

pub const AccountId := proof.AccountId;
pub const SessionId := proof.SessionId;
pub const Scope := proof.Scope;
pub const Scopes := proof.Scopes;
pub const Proof := proof.Proof;
pub const Facts := proof.Facts;
pub const Caller := proof.Caller;
