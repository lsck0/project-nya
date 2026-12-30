//! Signed tokens, the HS256 JSON web token of RFC 7515 and 7519: who, what for and until when, readable by anyone and
//! made by nobody without the secret. No table stands behind one, so it is good until it expires and cannot be taken
//! back; keep its life short, or use a session of `std/accounts`.
//!
//! ```nya
//! let secrets := seal.Secrets.from_bytes(secret_from_file).or_error(.secret_too_short)!;
//! let claims := token.Claims.{ subject = "deploy", scopes = .{ .read }, issued = now, expires = now + time.hours(1) };
//! let signed := token.sign(&secrets, claims, memory)!;
//! let known := token.verify(&secrets, signed.reveal(), now, memory)!;
//! ```
//!
//! To change the secret, move it to `previous`: new tokens take `current`, and those already out still verify until
//! they expire or `previous` goes.
//!
//! `token.Signer` does the same with the headers made once, for a program that signs or verifies on every request.
scope token;

const arena := scope "std/arena";
const convert := scope "std/convert";
const encoding := scope "std/crypto/encoding";
const hash := scope "std/crypto/hash";
const log := scope "std/log";
const meta := scope "std/meta";
const moment := scope "std/accounts/internal/moment";
const proof := scope "std/accounts/internal/proof";
const seal := scope "std/crypto/seal";
const secrets := scope "std/crypto/secret";
const serde := scope "std/serde";
const text := scope "std/text";
const .{ secret } := scope "std/text";
const time := scope "std/time";

/// A token of these claims is about two hundred bytes. A longer text is refused unread.
pub const BYTES_MAX: u64 = 512;
pub const SUBJECT_BYTES_MAX: u64 = 63;

/// How far ahead of this machine's clock the one that issued a token may be.
const SKEW: time.Duration = time.seconds(60);

const KEY_ID_BYTES: u64 = 4;
const KEY_ID_DOMAIN := "nya-accounts-token-key-id-v1";

#secret
pub const Token := struct {
    text: String;
};

/// The text itself, to send it.
pub const Token.reveal := fn(token: Token) -> String {
    return token.text;
};

pub const Claims := struct {
    /// 1 to `SUBJECT_BYTES_MAX` letters, digits, `.`, `_`, `-` and `@`.
    subject: String;
    scopes: proof.Scopes;
    issued: time.Instant;
    expires: time.Instant;
};

pub const SignError := union {
    subject_malformed;
    /// It would expire before it was issued.
    life_malformed;
    out_of_memory;
};

/// For the log and never for whoever sent the token.
pub const VerifyError := union {
    malformed;
    /// Another secret, another algorithm or a changed text.
    refused;
    expired;
    not_yet_valid;
    out_of_memory;
};

/// The claims as they stand in the token.
const Payload := struct {
    sub: String;
    scp: u64;
    iat: u64;
    exp: u64;
};

pub const sign := fn(
    seal_secrets: *seal.Secrets,
    claims: Claims,
    memory: *mut arena.Arena,
) -> Result(Token, SignError) {
    return sign_with(seal_secrets, .none, claims, memory);
};

/// The two headers that tokens are written under, one for each secret, made once. `sign`, `verify` and `caller` make
/// them at every call, a hash of the secret and an encoding each; a program that calls them for each request makes a
/// `Signer` once and calls its own.
pub const Signer := struct {
    seal_secrets: *seal.Secrets;
    heads: Heads;
};

const Heads := struct {
    current: String;
    /// `.none` where there is no previous secret.
    previous: ?String;
};

/// The headers are written to `memory`, which must outlive the signer.
pub const Signer.create := fn(
    seal_secrets: *seal.Secrets,
    memory: *mut arena.Arena,
) -> Result(Signer, arena.OutOfMemory) {
    let current := header_of(seal_secrets.current(), memory)!;
    let previous: ?String = if let .some(older) := seal_secrets.previous() {
        .some(header_of(older, memory)!)
    } else {
        .none
    };
    return Signer.{ seal_secrets, heads = .{ current, previous } };
};

pub const Signer.sign := fn(signer: *Signer, claims: Claims, memory: *mut arena.Arena) -> Result(Token, SignError) {
    return sign_with(signer.seal_secrets, .some(&signer.heads), claims, memory);
};

pub const Signer.verify := fn(
    signer: *Signer,
    token: secrets.Sensitive,
    now: time.Instant,
    memory: *mut arena.Arena,
) -> Result(Claims, VerifyError) {
    return verify_with(signer.seal_secrets, .some(&signer.heads), token, now, memory);
};

pub const Signer.caller := fn(
    signer: *Signer,
    token: secrets.Sensitive,
    now: time.Instant,
    memory: *mut arena.Arena,
) -> Result(proof.Caller, VerifyError) {
    return caller_with(signer.seal_secrets, .some(&signer.heads), token, now, memory);
};

/// `heads` is `.none` where the header is made for the call.
const sign_with := fn(
    seal_secrets: *seal.Secrets,
    heads: ?*Heads,
    claims: Claims,
    memory: *mut arena.Arena,
) -> Result(Token, SignError) {
    if not subject_is_valid(claims.subject) {
        return .error(.subject_malformed);
    }
    let issued := moment.seconds(claims.issued);
    let expires := moment.seconds(claims.expires);
    if expires <= issued {
        return .error(.life_malformed);
    }
    let scratch := arena.scratch(memory);
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    let head := if let .some(made) := heads { made.current } else { header_of(seal_secrets.current(), scratch)! };
    // Nothing is escaped, since a subject cannot hold what JSON escapes.
    let written := arena.print(
        scratch,
        f"{{\"sub\":\"{claims.subject}\",\"scp\":{bits_of(claims.scopes)},\"iat\":{issued},\"exp\":{expires}}}",
    )!;
    let payload := encoding.base64url_encode(written, scratch)!;
    let signed := text.join_array(scratch, .{ head, payload }, ".")!;
    let mut code := hash.hmac_sha256(seal_secrets.current(), signed.bytes());
    defer secrets.wipe(code.bytes[..]);
    let signature := encoding.base64url_encode(code.bytes[..], scratch)!;
    log.count("accounts.token.sign", 1);
    return Token.{ text = text.join_array(memory, .{ signed, signature }, ".")! };
};

/// The claims of `token`, in `memory`. The order is what makes it safe: the length, the three parts, a header that is
/// one of the two this program writes, the signature in constant time, and only then is a claim read. So the token
/// never chooses the algorithm, and no forged byte reaches the JSON reader.
pub const verify := fn(
    seal_secrets: *seal.Secrets,
    token: secrets.Sensitive,
    now: time.Instant,
    memory: *mut arena.Arena,
) -> Result(Claims, VerifyError) {
    return verify_with(seal_secrets, .none, token, now, memory);
};

/// `heads` is `.none` where the headers are made for the call.
const verify_with := fn(
    seal_secrets: *seal.Secrets,
    heads: ?*Heads,
    token: secrets.Sensitive,
    now: time.Instant,
    memory: *mut arena.Arena,
) -> Result(Claims, VerifyError) {
    if token.bytes.count == 0 or token.bytes.count > BYTES_MAX {
        return .error(.malformed);
    }
    let scratch := arena.scratch(memory);
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);

    let (head, payload, signature) := parts_of(token.bytes).or_error(.malformed)!;
    let chosen := (secret_named(seal_secrets, heads, head, scratch)!).or_error(.refused)!;
    let received := decoded(signature, scratch)!;
    let mut code := hash.hmac_sha256(chosen, token.bytes[0 .. head.count + 1 + payload.count]);
    defer secrets.wipe(code.bytes[..]);
    if received.count != hash.SHA256_BYTES or not code.is(received) {
        log.count("accounts.token.refused", 1);
        return .error(.refused);
    }

    let claimed := decoded(payload, memory)!;
    let .value(read) := serde.json_parse(Payload, claimed, memory) else {
        return .error(.malformed);
    };
    if not subject_is_valid(read.sub) {
        return .error(.malformed);
    }
    let issued := moment.instant(read.iat).or_error(.malformed)!;
    let expires := moment.instant(read.exp).or_error(.malformed)!;
    if now >= expires {
        return .error(.expired);
    }
    if issued > now + SKEW {
        return .error(.not_yet_valid);
    }
    log.count("accounts.token.verify", 1);
    return Claims.{ subject = read.sub, scopes = scopes_of(read.scp), issued, expires };
};

/// `verify` for whoever wants the holder and not the text's claims.
pub const caller := fn(
    seal_secrets: *seal.Secrets,
    token: secrets.Sensitive,
    now: time.Instant,
    memory: *mut arena.Arena,
) -> Result(proof.Caller, VerifyError) {
    return caller_with(seal_secrets, .none, token, now, memory);
};

const caller_with := fn(
    seal_secrets: *seal.Secrets,
    heads: ?*Heads,
    token: secrets.Sensitive,
    now: time.Instant,
    memory: *mut arena.Arena,
) -> Result(proof.Caller, VerifyError) {
    let claims := verify_with(seal_secrets, heads, token, now, memory)!;
    return proof.caller_of(
        .{
            subject = claims.subject,
            scopes = claims.scopes,
            proof = .token,
            proven = claims.issued,
            expires = claims.expires,
        },
    );
};

/// The three parts between exactly two dots, none of them empty.
const parts_of := fn(token: Slice(*u8)) -> ?(Slice(*u8), Slice(*u8), Slice(*u8)) {
    let first := text.find(token, ".".bytes())?;
    let rest := token[first + 1..];
    let second := text.find(rest, ".".bytes())?;
    let last := rest[second + 1..];
    if first == 0 or second == 0 or last.count == 0 or text.contains(last, ".".bytes()) {
        return .none;
    }
    return .some((token[0 .. first], rest[0 .. second], last));
};

const secret_named := fn(
    seal_secrets: *seal.Secrets,
    heads: ?*Heads,
    head: Slice(*u8),
    memory: *mut arena.Arena,
) -> Result(?secrets.Sensitive, arena.OutOfMemory) {
    let current_head := if let .some(made) := heads { made.current } else { header_of(
        seal_secrets.current(),
        memory,
    )! };
    if secrets.equal(head, current_head) {
        return .value(.some(seal_secrets.current()));
    }
    if let .some(previous) := seal_secrets.previous() {
        let previous_head := if let .some(made) := heads {
            made.previous.or(current_head)
        } else {
            header_of(previous, memory)!
        };
        if secrets.equal(head, previous_head) {
            return .value(.some(previous));
        }
    }
    return .value(.none);
};

const decoded := fn(
    part: Slice(*u8),
    memory: *mut arena.Arena,
) -> Result(Slice(*u8), union { malformed; out_of_memory; }) {
    switch encoding.base64url_decode(part, memory) {
        case .value(bytes): {
            return bytes;
        };
        case .error(.malformed(_)): {
            return .error(.malformed);
        };
        case .error(.out_of_memory): {
            return .error(.out_of_memory);
        };
    }
};

/// The one header a token under `source` has. Its `kid` names the secret and says nothing about it.
const header_of := fn(source: secrets.Sensitive, memory: *mut arena.Arena) -> Result(String, arena.OutOfMemory) {
    let mut key: secrets.Scratch(hash.BLAKE2B_KEY_BYTES_MAX) = .{};
    defer secrets.wipe(key.bytes[..]);
    let count := hash.blake2b_key(source, &mut key);
    let id := hash.blake2b_code(KEY_ID_BYTES, key.bytes[0 .. count], KEY_ID_DOMAIN.bytes());
    let mut number: u32 = 0;
    for byte in id.bytes {
        number = (number << 8) | u32.(*byte);
    }
    let written := arena.print(memory, f"{{\"alg\":\"HS256\",\"typ\":\"JWT\",\"kid\":\"{number:08x}\"}}")!;
    return encoding.base64url_encode(written, memory)!;
};

pub const subject_is_valid := fn(subject: String) -> b8 {
    if subject.count == 0 or subject.count > SUBJECT_BYTES_MAX {
        return false;
    }
    for byte in subject.bytes() {
        let is_known := text.is_letter_or_digit(*byte) or *byte == '.' or *byte == '_' or *byte == '-' or *byte == '@';
        if not is_known {
            return false;
        }
    }
    return true;
};

const bits_of := fn(scopes: proof.Scopes) -> u64 {
    let mut bits: u64 = 0;
    for scope_held in scopes {
        bits |= u64.(1) << convert.exact(u64, meta.enum_value(scope_held));
    }
    return bits;
};

/// A bit that names no scope of this build is left out, so a token never holds more than it says.
const scopes_of := fn(bits: u64) -> proof.Scopes {
    let mut scopes: proof.Scopes = .{};
    for known in meta.values(proof.Scope) {
        if ((bits >> convert.exact(u64, meta.enum_value(*known))) & 1) == 1 {
            scopes = scopes.with(*known);
        }
    }
    return scopes;
};
