//! The store the desktop keeps a user's secrets in, encrypted under the login, so another user's program cannot read
//! them: the Secret Service on Linux, the Credential Manager on Windows. There is no fallback to a file, so without a
//! keyring a secret lives as long as the program. A locked keyring waits for the desktop's own prompt.
//!
//! ```nya
//! let key: keyring.Key = .{ service = "my_app", account = "ada" };
//! keyring.add(key, token)!;
//! let kept := keyring.read(key, memory)!;
//! ```
scope keyring;

const arena := scope "std/arena";
const environment := scope "std/environment";
const log := scope "std/log";
const meta := scope "std/meta";
const platform := scope "std/platform";
const secrets := scope "std/crypto/secret";
const text := scope "std/text";

/// The most a credential of Windows held at first, and more than any token.
pub const SECRET_BYTES_MAX: u64 = 511;

/// Of a service and of an account.
pub const NAME_BYTES_MAX: u64 = 127;

/// What a secret is filed under. One key has one secret.
pub const Key := struct {
    service: String;
    account: String;
};

pub const Error := union {
    /// This machine has no keyring that answers.
    unavailable;
    /// The service or the account is empty, longer than `NAME_BYTES_MAX` or holds a zero byte.
    invalid_key;
    /// It is longer than `SECRET_BYTES_MAX` or holds a zero byte. Its length, never its text.
    invalid_secret: u64;
    not_found;
    /// Another program put it there.
    not_utf8;
    out_of_memory;
    failed: platform.Failure;
};

const UNKNOWN: u32 = 0;
const AVAILABLE: u32 = 1;
const MISSING: u32 = 2;

/// Whether a keyring answers. It is asked once, since that is a round trip to the desktop, so a service that starts
/// later is found by the next start of the program.
pub const is_available := fn() -> b8 {
    let table := context.platform;
    let mut state := table.keyring_state.load(.acquire);
    if state == UNKNOWN {
        @trace("keyring.probe") {
            state = if table.keyring_probe() { AVAILABLE } else { MISSING };
        }
        table.keyring_state.store(state, .release);
        if state == MISSING {
            log.info("no keyring answers, so secrets are kept for this run only");
        }
    }
    return state == AVAILABLE;
};

const holds_zero := fn(value: String) -> b8 {
    return text.contains(value, "\0");
};

const is_name := fn(name: String) -> b8 {
    return name.count > 0 and name.count <= NAME_BYTES_MAX and not holds_zero(name);
};

const check := fn(key: Key) -> Result(void, Error) {
    if not is_name(key.service) or not is_name(key.account) {
        return .error(.invalid_key);
    }
    if not is_available() {
        return .error(.unavailable);
    }
};

const refused := fn(key: Key, failure: platform.Failure) -> Error {
    log.warn(
        "the keyring refused",
        .{ operation = failure.operation, service = key.service, account = key.account, code = failure.code },
    );
    log.count("keyring.failures", 1);
    return .failed(failure);
};

/// Keeps `value` under `key` in the place of the one there.
pub const add := fn(key: Key, value: String) -> Result(void, Error) {
    if value.count > SECRET_BYTES_MAX or holds_zero(value) {
        return .error(.invalid_secret(value.count));
    }
    check(key)!;
    @trace("keyring.add") {
        if let .error(failure) := context.platform.secret_add(key, value) {
            return .error(refused(key, failure));
        }
    }
    log.debug("value kept in the keyring", .{ service = key.service, account = key.account });
};

/// The secret under `key`, in `memory`, which then holds its only copy in this program.
pub const read := fn(
    key: Key,
    memory: *mut arena.Arena,
    site: meta.Location = meta.caller(),
) -> Result(environment.Secret, Error) {
    check(key)!;
    // A key that is not there, or whose secret does not hold, leaves nothing of the room in the caller's arena.
    let mark := memory.scope_begin();
    defer(.error) memory.scope_end(mark);
    let bytes := memory.push_slice(u8, SECRET_BYTES_MAX, site)!;
    let mut found: Result(?u64, platform.Failure) = .value(.none);
    @trace("keyring.read") {
        found = context.platform.secret_read(key, bytes);
    }
    return switch found {
        case .error(failure): { .error(refused(key, failure)) };
        case .value(.none): { .error(.not_found) };
        case .value(.some(count)): {
            if count > SECRET_BYTES_MAX {
                return .error(.invalid_secret(count));
            }
            switch text.from_utf8(bytes[..count]) {
                case .value(whole): { .value(.{ text = whole }) };
                case .error(_): {
                    // Nobody will take it out of the caller's memory.
                    secrets.wipe(bytes);
                    .error(.not_utf8)
                };
            }
        };
    };
};

/// Forgets the secret under `key`. One that is not there is already forgotten.
pub const remove := fn(key: Key) -> Result(void, Error) {
    check(key)!;
    @trace("keyring.remove") {
        if let .error(failure) := context.platform.secret_remove(key) {
            return .error(refused(key, failure));
        }
    }
    log.debug("secret removed from the keyring", .{ service = key.service, account = key.account });
};
