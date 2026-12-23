//! Bytes nobody may see: how they are held, compared, drawn and destroyed.
//!
//! A secret is filled where it stands and never returned: `let mut key: Secret(32) = .{}; key.draw("key")!;`. A value
//! that is returned is copied, and nobody wipes the copy the callee leaves on the stack, which a crash report holds.
scope secret;

const live := scope "std/live";
const log := scope "std/log";
const meta := scope "std/meta";
const monocypher := scope "monocypher";
const .{ secret } := scope "std/text";
const .{ Serializable } := scope "std/serde";

/// The system gave no randomness. Nothing falls back to a weaker source.
pub const Unavailable := union {
    entropy_unavailable;
};

const HELD: u64 = 0;
const SECRET: live.Kind = .{ name = "secret", numbers = .{ .{ name = "held", unit = .bytes } } };

/// Secret bytes someone else holds: a password, a plaintext, a key read from a file. A slice converts by itself, so the
/// only effect is that no trace, crash report or log shows it from here on. What the caller's own slice shows is the
/// caller's, so mark the type it stands in `#secret` too.
#secret
@not(Equatable)
@not(Hashable)
@not(Formattable)
@not(Serializable)
pub const Sensitive := struct {
    bytes: Slice(*u8);
};

@implicit
pub const sensitive := fn(bytes: Slice(*u8)) -> Sensitive {
    return .{ bytes };
};

@implicit
pub const sensitive := fn(text: String) -> Sensitive {
    return .{ bytes = text.bytes() };
};

/// `COUNT` secret bytes held in place, none until `draw` or `set` fills them. From then on it stands in `context.live`
/// as `secret <name>` with its size and the site that filled it, so one never destroyed is a leak a test reports, R-318.
#secret
@not(Equatable)
@not(Hashable)
@not(Formattable)
@not(Serializable)
pub const Secret := struct(COUNT: u64) {
    bytes: u8[COUNT] = .{};
    is_set: b8 = false;
    object: live.Object = .{};
};

/// Fills it from the operating system, never from `context.random`, whose seed a log prints.
pub const Secret.draw := fn(
    held: *mut Secret($COUNT),
    name: String,
    site: meta.Location = meta.caller(),
) -> Result(void, Unavailable) {
    held.unfilled_check();
    entropy_fill(held.bytes[..])!;
    held.list(name, site);
};

/// Fills it with bytes that came from elsewhere. The source stays the caller's to wipe.
pub const Secret.set := fn(
    held: *mut Secret($COUNT),
    name: String,
    source: Sensitive,
    site: meta.Location = meta.caller(),
) {
    held.unfilled_check();
    if source.bytes.count != COUNT {
        meta.trap(.bounds, f"a secret of {COUNT} bytes was set from {source.bytes.count}");
    }
    for index in 0 .. COUNT {
        held.bytes[index] = source.bytes[index];
    }
    held.list(name, site);
};

/// The bytes themselves, to store or to pass on. Reading them out is the one way they reach a log.
/// One that was never filled would be a key of zeroes, so it traps in every build.
pub const Secret.view := fn(held: *Secret($COUNT)) -> Sensitive {
    if not held.is_set {
        meta.trap(.handle, "a secret was read before it was filled, or after its destroy");
    }
    return .{ bytes = held.bytes[..] };
};

/// Wipes the bytes, and does nothing to one that is not filled. A copy of the struct holds its own, which this does not
/// reach.
#resource.Release
pub const Secret.destroy := fn(held: *mut Secret($COUNT), site: meta.Location = meta.caller()) {
    if not held.is_set {
        return;
    }
    wipe(held.bytes[..]);
    context.live.close(held.object, site);
    held.object = .{};
    held.is_set = false;
};

/// A second fill would leave the first secret's place in `context.live` open for good.
const Secret.unfilled_check := fn(held: *Secret($COUNT)) {
    if held.is_set {
        meta.trap(.handle, "a secret was filled twice");
    }
};

const Secret.list := fn(held: *mut Secret($COUNT), name: String, site: meta.Location) {
    held.object = context.live.open(&SECRET, name, site);
    context.live.set(held.object, HELD, COUNT);
    held.is_set = true;
};

/// Working memory that holds a secret for the length of one call. It is not listed, since it never outlives its block:
/// `let mut block: Scratch(64) = .{}; defer wipe(block.bytes[..]);`.
#secret
@not(Equatable)
@not(Hashable)
@not(Formattable)
@not(Serializable)
pub const Scratch := struct(COUNT: u64) {
    bytes: u8[COUNT] = .{};
};

/// Plaintext that was sealed, in the memory it was opened into. A log line, a trace and a crash report leave it out;
/// `reveal` gives the bytes to the code that needs them.
#secret
@not(Equatable)
@not(Hashable)
@not(Formattable)
@not(Serializable)
pub const Opened := struct {
    bytes: Slice(*mut u8);
};

pub const Opened.reveal := fn(opened: Opened) -> Slice(*u8) {
    return opened.bytes;
};

pub const Opened.wipe := fn(opened: Opened) {
    wipe(opened.bytes);
};

@implicit
pub const sensitive := fn(opened: Opened) -> Sensitive {
    return .{ bytes = opened.bytes };
};

/// Text no log, span, live entry, error or crash report shows: a password, a token, a key written out.
#secret
@not(Equatable)
@not(Hashable)
@not(Formattable)
@not(Serializable)
pub const Text := struct {
    text: String;
};

/// The text itself, for the code that checks, sends or shows it.
pub const Text.reveal := fn(shown: Text) -> String {
    return shown.text;
};

/// `crypto.equal(token, expected)` compares two of them in a time that tells nothing.
@implicit
pub const sensitive := fn(shown: Text) -> Sensitive {
    return .{ bytes = shown.text.bytes() };
};

/// Zeroes bytes in a way no optimizer removes.
pub const wipe := fn(bytes: Slice(*mut u8)) {
    if bytes.count > 0 {
        monocypher.crypto_wipe(bytes.start, bytes.count);
    }
};

/// Wipes a value of any layout, for a C library's state, whose padding and unions `meta.bytes_mut` does not take.
pub const wipe_value := fn(value: *mut $T) {
    monocypher.crypto_wipe(meta.cast(*mut u8, value), meta.size_of(T));
};

/// Whether two values are the same, in a time that depends on their lengths alone. A length is no secret.
@must_use
pub const equal := fn(left: Sensitive, right: Sensitive) -> b8 {
    let count := left.bytes.count;
    if count != right.bytes.count {
        return false;
    }
    let mut differs: s32 = 0;
    let mut offset: u64 = 0;
    while count - offset >= 16 limit none {
        differs = either(
            differs,
            monocypher.crypto_verify16(meta.element(left.bytes.start, offset), meta.element(right.bytes.start, offset)),
        );
        offset += 16;
    }
    // The rest stands in two blocks filled with zeroes, so it is compared by the same function.
    let mut left_rest: Scratch(16) = .{};
    let mut right_rest: Scratch(16) = .{};
    defer wipe(left_rest.bytes[..]);
    defer wipe(right_rest.bytes[..]);
    for index in offset .. count {
        left_rest.bytes[index - offset] = left.bytes[index];
        right_rest.bytes[index - offset] = right.bytes[index];
    }
    differs = either(differs, monocypher.crypto_verify16(&left_rest.bytes[0], &right_rest.bytes[0]));
    return differs == 0;
};

/// Either of two answers of `crypto_verify16`, each 0 or -1, without a branch.
const either := fn(left: s32, right: s32) -> s32 {
    return left + right + left * right;
};

/// Fills all of `bytes` from the operating system or, when it has none, leaves them zero and fails.
pub const entropy_fill := fn(bytes: Slice(*mut u8)) -> Result(void, Unavailable) {
    if context.entropy.fill(bytes) is .error(_) {
        wipe(bytes);
        log.error("the system gave no entropy", .{ bytes = bytes.count });
        return .error(.entropy_unavailable);
    }
};

/// Whether every byte is zero, reading all of them whatever they hold.
pub const is_zero := fn(value: Sensitive) -> b8 {
    let mut any: u8 = 0;
    for byte in value.bytes {
        any |= *byte;
    }
    return any == 0;
};
