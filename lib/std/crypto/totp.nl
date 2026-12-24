//! The six digits an authenticator application shows, RFC 6238 over HMAC-SHA1, a new code every 30 seconds. Those three
//! are what every such application computes, so none is a choice.
//!
//! ```nya
//! // One transaction around the read, the check and the write, or two logins at once spend one code.
//! let shared_at := &shared;
//! let verdict := connection.transaction(
//!     fn[connection, account, shared_at, typed]() -> Result(totp.Verdict, error.Error) {
//!         let mut last_step := last_step_read(connection, account)!;
//!         let answer := totp.verify(shared_at, typed, context.clock.now(), &mut last_step);
//!         last_step_write(connection, account, last_step)!;
//!         return answer;
//!     },
//! )!;
//! ```
//!
//! Three codes of a million are good at any moment, so limit the guesses, as `std/accounts/second_factor` does.
scope totp;

const arena := scope "std/arena";
const convert := scope "std/convert";
const encoding := scope "std/crypto/encoding";
const hash := scope "std/crypto/hash";
const log := scope "std/log";
const meta := scope "std/meta";
const secrets := scope "std/crypto/secret";
const time := scope "std/time";
const .{ secret } := scope "std/text";

/// As long as the hash it keys, which RFC 4226 section 4 asks for.
pub const SECRET_BYTES: u64 = 20;
pub const STEP_SECONDS: u64 = 30;
pub const DIGITS: u64 = 6;
/// Each step taken besides the current one is one more code a guess may hit.
const STEPS_AROUND_MAX: u64 = 10;
const CODES_COUNT: u32 = 1000000;
const NANOSECONDS_PER_SECOND: u64 = 1000000000;

/// What one account shares with one authenticator, none until `draw` or `set` fills it where it stands.
pub const Shared := struct {
    secret: secrets.Secret(SECRET_BYTES) = .{};
};

pub const Shared.draw := fn(
    shared: *mut Shared,
    site: meta.Location = meta.caller(),
) -> Result(void, secrets.Unavailable) {
    shared.secret.draw("totp secret", site)!;
};

pub const Shared.set := fn(shared: *mut Shared, bytes: secrets.Sensitive, site: meta.Location = meta.caller()) {
    shared.secret.set("totp secret", bytes, site);
};

pub const Shared.view := fn(shared: *Shared) -> secrets.Sensitive {
    return shared.secret.view();
};

/// As a person types it into the application, or as the `secret` of its `otpauth` link.
pub const Shared.base32 := fn(shared: *Shared, memory: *mut arena.Arena) -> Result(secrets.Text, arena.OutOfMemory) {
    return secrets.Text.{ text = encoding.base32_encode(shared.secret.view(), memory)! };
};

#resource.Release
pub const Shared.destroy := fn(shared: *mut Shared, site: meta.Location = meta.caller()) {
    shared.secret.destroy(site);
};

/// A code, which opens the account until it is spent, so it neither prints nor compares by itself.
#secret
@not(Equatable)
@not(Hashable)
@not(Formattable)
pub const Code := struct {
    digits: u8[DIGITS] = .{};
};

/// The number of the 30 second step a time falls in, 0 before 1970.
pub const step_at := fn(now: time.Instant) -> u64 {
    if now < time.EPOCH {
        return 0;
    }
    return convert.exact(u64, (now - time.EPOCH).nanoseconds()) / NANOSECONDS_PER_SECOND / STEP_SECONDS;
};

/// Writes the code of one step into `code`, which the caller wipes. `key` may have any length, for RFC 6238's
/// own test vectors; an account's comes from `Shared`.
pub const code_at := fn(key: secrets.Sensitive, step: u64, code: *mut Code) {
    let mut message: u8[8] = .{};
    for index in u64.(0) .. 8 {
        message[index] = convert.truncate(u8, step >> (56 - 8 * index));
    }
    let mut tag := hash.totp_hmac_sha1(key, message[..]);
    defer secrets.wipe(tag.bytes[..]);

    // RFC 4226 section 5.3: the last byte says which four hold the number, whose top bit is left out.
    let offset := u64.(tag.bytes[hash.SHA1_BYTES - 1] & 15);
    let mut number: u32 = u32.(tag.bytes[offset] & 0x7F);
    for index in u64.(1) .. 4 {
        number = (number << 8) | u32.(tag.bytes[offset + index]);
    }
    let mut left := number % CODES_COUNT;
    for index in 0 .. DIGITS {
        code.digits[DIGITS - 1 - index] = convert.truncate(u8, '0' + left % 10);
        left = left / 10;
    }
};

pub const Verdict := enum u8 {
    right;
    /// Right once: a code of the last accepted step or one before it.
    used;
    wrong;
};

/// Whether `typed` is the code of the current step, or of `steps_around` before and after for clocks that differ, and
/// was not used yet. `last_step` is the account's, 0 at first: an accepted code moves it on, which spends the code. Two
/// steps may have one code, so it moves to the last of them that matches. Read it, call this and store it in one
/// transaction, or two logins at once both get in.
///
/// Every code is worked out and compared whichever matches, so the time taken says nothing.
@must_use
pub const verify := fn(
    shared: *Shared,
    typed: secrets.Sensitive,
    now: time.Instant,
    last_step: *mut u64,
    steps_around: u64 = 1,
) -> Verdict {
    if steps_around > STEPS_AROUND_MAX {
        meta.trap(.bounds, f"{steps_around} steps around are more than {STEPS_AROUND_MAX}");
    }
    let current := step_at(now);
    let first := if current > steps_around { current - steps_around } else { 0 };
    let mut accepted: ?u64 = .none;
    let mut is_used := false;
    for step in first ..= current + steps_around {
        let mut code: Code = .{};
        defer secrets.wipe(code.digits[..]);
        code_at(shared.secret.view(), step, &mut code);
        if secrets.equal(code.digits[..], typed) {
            if step <= *last_step {
                is_used = true;
            } else {
                accepted = .some(step);
            }
        }
    }
    if let .some(step) := accepted {
        *last_step = step;
        log.count("crypto.totp.verify", 1);
        return .right;
    }
    log.count("crypto.totp.refused", 1);
    if is_used {
        log.warn("a one time code was used again", .{ step = current, last_step = *last_step });
        return .used;
    }
    log.debug("a one time code was refused", .{ step = current, steps_around });
    return .wrong;
};
