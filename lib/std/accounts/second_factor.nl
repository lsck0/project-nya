//! The codes of an authenticator application as a second factor: each is good once, and only a few guesses a minute and
//! a few wrong ones a day are looked at.
//!
//! ```nya
//! switch second_factor.check(&mut account.guard, &shared, typed, now) {
//!     case .accepted: { };
//!     case .refused: { };
//!     case .limited: { };
//! }
//! rows.update(account)!;   // whatever the verdict was
//! ```
scope second_factor;

const arena := scope "std/arena";
const log := scope "std/log";
const meta := scope "std/meta";
const moment := scope "std/accounts/internal/moment";
const secrets := scope "std/crypto/secret";
const text := scope "std/text";
const .{ secret } := scope "std/text";
const time := scope "std/time";
const totp := scope "std/crypto/totp";
const url := scope "std/url";

const ATTEMPTS_MAX: u32 = 5;
const WINDOW_SECONDS: u64 = 60;

/// Wrong codes a day has room for. Of a million codes three are good at any moment, so an even chance takes thirty
/// years.
pub const FAILURES_MAX: u32 = 20;
/// On a device the account knows, so that a thief of the password who uses up the day does not lock its owner out.
pub const FAILURES_KNOWN_MAX: u32 = 100;
const DAY_SECONDS: u64 = 86400;

/// Steps of 30 seconds a phone's clock may be off by, either way.
const STEPS_AROUND: u64 = 1;

pub const LABEL_BYTES_MAX: u64 = 63;

/// Six digits as a person typed them.
#secret
@not(Equatable)
@not(Hashable)
@not(Formattable)
pub const Typed := distinct String;

/// What an account keeps so that no code works twice and nobody guesses for long.
pub const Guard := struct {
    /// The step of the last code that was accepted.
    last_step: u64 = 0;
    attempts: u32 = 0;
    window_started: u64 = 0;
    /// Wrong codes since `day_started`. A right one does not take them back, or its owner's logins would renew a
    /// thief's guesses.
    failures: u32 = 0;
    day_started: u64 = 0;
};

pub const Verdict := enum u8 {
    accepted;
    /// A wrong code, or one used already. Which, only the log says.
    refused;
    /// Not looked at.
    limited;
};

/// Spends one of the few attempts a minute has, or says there is none left.
const admit := fn(guard: *mut Guard, now: time.Instant) -> b8 {
    let seconds := moment.seconds(now);
    // A clock that went back starts a window too, or it would lock the account out until it caught up.
    if seconds < guard.window_started or seconds - guard.window_started >= WINDOW_SECONDS {
        guard.window_started = seconds;
        guard.attempts = 0;
    }
    if guard.attempts >= ATTEMPTS_MAX {
        log.count("accounts.second_factor.limited", 1);
        return false;
    }
    guard.attempts += 1;
    return true;
};

/// Spends an attempt, then reads the code. The caller stores `guard` whatever comes back, in one transaction with
/// having read it, and treats a row it could not store as a refusal.
pub const check := fn(
    guard: *mut Guard,
    shared: *totp.Shared,
    typed: Typed,
    now: time.Instant,
    failures_max: u32 = FAILURES_MAX,
) -> Verdict {
    let seconds := moment.seconds(now);
    if seconds < guard.day_started or seconds - guard.day_started >= DAY_SECONDS {
        guard.day_started = seconds;
        guard.failures = 0;
    }
    // Before an attempt is spent, so whoever is past the day takes no minute from the owner.
    if guard.failures >= failures_max {
        log.count("accounts.second_factor.limited", 1);
        log.warn("too many wrong codes for one day", .{ failures = guard.failures });
        return .limited;
    }
    if not admit(guard, now) {
        return .limited;
    }
    switch totp.verify(shared, String.(typed), now, &mut guard.last_step, STEPS_AROUND) {
        case .right: {
            guard.attempts = 0;
            return .accepted;
        };
        // A right code once, so no guess, and it does not count as one.
        case .used: {
            log.warn("a second factor's code was used again");
        };
        case .wrong: {
            guard.failures += 1;
            log.info("a second factor was wrong", .{ attempts = guard.attempts, failures = guard.failures });
        };
    }
    return .refused;
};

/// The link a QR code carries into the application. It holds the shared secret.
#secret
pub const Link := struct {
    text: String;
};

pub const Link.reveal := fn(of: Link) -> String {
    return of.text;
};

/// `issuer` is the service and `account` the person, each 1 to `LABEL_BYTES_MAX` bytes without a colon, which would
/// divide the label anew, or a control character.
pub const link := fn(
    shared: *totp.Shared,
    issuer: String,
    account: String,
    memory: *mut arena.Arena,
) -> Result(Link, union { label_malformed; out_of_memory; }) {
    if not label_is_valid(issuer) or not label_is_valid(account) {
        return .error(.label_malformed);
    }
    let issuer_text := url.percent_encode(memory, issuer)!;
    let account_text := url.percent_encode(memory, account)!;
    let key := shared.base32(memory)!;
    defer text_wipe(key.reveal());
    return Link.{
        text = arena.print(
            memory,
            f"otpauth://totp/{issuer_text}:{account_text}?secret={key.reveal()}&issuer={issuer_text}&algorithm=SHA1&digits={totp.DIGITS}&period={totp.STEP_SECONDS}",
        )!,
    };
};

/// Zeroes a text that `memory` was given for and that holds the shared secret.
pub const text_wipe := fn(shown: String) {
    let bytes := shown.bytes();
    secrets.wipe(.{ start = meta.cast(*mut u8, bytes.start), count = bytes.count });
};

const label_is_valid := fn(label: String) -> b8 {
    if label.count == 0 or label.count > LABEL_BYTES_MAX {
        return false;
    }
    for byte in label.bytes() {
        if *byte == ':' or text.is_control(*byte) {
            return false;
        }
    }
    return true;
};
