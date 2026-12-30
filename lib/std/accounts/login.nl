//! Signing in with a password: what is checked, in which order, and what each step may tell.
//!
//! ```nya
//! switch login.with_password(&accounts, .{ name, password = typed, place }, memory)! {
//!     case .opened(opened): { };          // `opened.caller`, `opened.token`
//!     case .second_factor(pending): { };  // ask for a code, then `login.with_code`
//!     case .mailed_code(pending): { };    // likewise, for the code that went to the owner's address
//!     case .work_needed(bits): { };       // a puzzle first, `std/accounts/work`
//!     case .wait(left): { };
//!     case .busy: { };
//!     case .refused: { };                 // which of the reasons, only the log says
//! }
//! ```
//!
//! No answer tells a wrong name from a wrong password: the same hash is computed, a row is written, and the name is
//! slowed down alike. A few reads of the database differ, which `std/http/auth` hides by answering no sooner than a set
//! time. After the cost of a hash was raised, a password stored at the older one takes another time until its account's
//! next login, which stores it anew.
scope login;

const logins := scope "std/accounts/internal/logins";

pub const PENDING_LIFE := logins.PENDING_LIFE;
pub const From := logins.From;
pub const Request := logins.Request;
pub const Pending := logins.Pending;
pub const Answer := logins.Answer;
pub const Given := logins.Given;
pub const Recovered := logins.Recovered;
pub const work_bits := logins.work_bits;
pub const with_password := logins.with_password;
pub const with_code := logins.with_code;
pub const prove_again := logins.prove_again;
pub const recover := logins.recover;
pub const attempts := logins.attempts;
pub const clear := logins.clear;
