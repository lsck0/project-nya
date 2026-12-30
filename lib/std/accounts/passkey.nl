//! Passkeys, WebAuthn level 3: what a server checks of the two ceremonies, enrolling a credential and signing in with
//! one. It holds no table. The caller keeps the challenges and the credentials, and hands in how a challenge is spent.
//!
//! ```nya
//! let party := passkey.Party.{ id = "example.com", origins = .{ "https://example.com" } };
//! let credential := passkey.register(&party, response, .{}, memory, fn(challenge) spend(challenge))!;
//! let proven := passkey.assert_check(&party, &credential, answer, .{}, memory, fn(challenge) spend(challenge))!;
//! ```
scope passkey;

const arena := scope "std/arena";
const cbor := scope "std/accounts/internal/cbor";
const convert := scope "std/convert";
const ecdsa := scope "std/crypto/ecdsa";
const encoding := scope "std/crypto/encoding";
const error := scope "std/error";
const hash := scope "std/crypto/hash";
const log := scope "std/log";
const secrets := scope "std/crypto/secret";
const signature := scope "std/crypto/signature";
const text := scope "std/text";
const time := scope "std/time";

/// Of each part of a response. An authenticator's own are a few hundred.
pub const INPUT_BYTES_MAX: u64 = 4096;
pub const CREDENTIAL_ID_BYTES_MAX: u64 = 256;
/// How long a person may look for their key.
pub const CHALLENGE_LIFE: time.Duration = time.minutes(5);

const CHALLENGE_BYTES: u64 = 32;
/// Of a challenge's text, unpadded base64url. One that carries its own seal is longer.
pub const CHALLENGE_CHARACTERS: u64 = 43;
const CHALLENGE_CHARACTERS_MAX: u64 = 128;

const PARTY_HASH_BYTES: u64 = 32;
const COUNTER_AT: u64 = PARTY_HASH_BYTES + 1;
const HEAD_BYTES: u64 = COUNTER_AT + 4;
pub const MODEL_BYTES: u64 = 16;

const FLAG_PRESENT: u8 = 0x01;
const FLAG_VERIFIED: u8 = 0x04;
const FLAG_COPYABLE: u8 = 0x08;
const FLAG_COPIED: u8 = 0x10;
const FLAG_ATTESTED: u8 = 0x40;
const FLAG_EXTENDED: u8 = 0x80;

const COSE_TYPE: s64 = 1;
const COSE_ALGORITHM: s64 = 3;
const COSE_CURVE: s64 = -1;
const COSE_X: s64 = -2;
const COSE_Y: s64 = -3;
const COSE_TYPE_OCTETS: s64 = 1;
const COSE_TYPE_POINT: s64 = 2;
const COSE_CURVE_P256: s64 = 1;
const COSE_CURVE_ED25519: s64 = 6;

/// The site a credential is good for.
pub const Party := struct {
    /// The host's name, or a parent domain of it, without scheme or port.
    id: String;
    /// Whole and exact, `https://example.com`. A page elsewhere cannot use the credential, which is what makes a
    /// passkey safe from a lookalike site.
    origins: Slice(*String);
    /// Authenticator models that may enrol, all when empty. An authenticator states its own model and nothing here
    /// verifies the maker's certificate, so this keeps honest people to the list and stops nobody who lies.
    models: Slice(*Model) = .{};
};

/// The AAGUID, which names a kind of authenticator and no single one.
pub const Model := distinct u8[MODEL_BYTES];

/// By its COSE number.
pub const Algorithm := enum s32 {
    es256 = -7;
    ed25519 = -8;
};

/// What an account keeps of an authenticator. None of it is secret.
pub const Credential := struct {
    id: Slice(*u8);
    algorithm: Algorithm;
    /// 32 bytes for Ed25519, `x` then `y` for ES256.
    key: Slice(*u8);
    /// How often the authenticator says it signed, 0 for the many that do not count.
    counter: u32;
    model: Model;
};

pub const Registration := struct {
    client_data: Slice(*u8);
    attestation: Slice(*u8);
};

pub const Assertion := struct {
    client_data: Slice(*u8);
    authenticator_data: Slice(*u8);
    signature: Slice(*u8);
};

pub const Needs := struct {
    /// Whether the authenticator must have checked its holder, by a fingerprint or a PIN. Without it a found key opens
    /// the account, so only a passkey asked for after a password may leave it out.
    verification: b8 = true;
};

/// For the log. A client hears one answer for all of them.
pub const Reason := enum u8 {
    malformed;
    other_ceremony;
    other_origin;
    /// Never given out, spent or too old.
    challenge_unknown;
    other_party;
    nobody_present;
    nobody_verified;
    signature_wrong;
    /// The counter did not climb, so a second authenticator holds the same key.
    counter_stale;
    algorithm_unknown;
    model_not_listed;
};

pub const Error := union {
    refused: Reason;
    /// The challenge could not be looked up, which refuses too.
    unavailable: error.Error;
    out_of_memory;
};

/// Proof that the credential's holder signed this moment's challenge. Only `assert_check` makes one.
@opaque
pub const Proven := struct {
    counter: u32;
    verified: b8;
};

/// To store with the credential before the caller is let in.
pub const Proven.counter_next := fn(proven: *Proven) -> u32 {
    return proven.counter;
};

pub const Proven.was_verified := fn(proven: *Proven) -> b8 {
    return proven.verified;
};

/// 32 fresh bytes as the text a browser is given and sends back.
pub const challenge_create := fn(
    memory: *mut arena.Arena,
) -> Result(String, union { entropy_unavailable; out_of_memory; }) {
    let mut drawn: u8[CHALLENGE_BYTES] = .{};
    secrets.entropy_fill(drawn[..])!;
    return encoding.base64url_encode(drawn[..], memory)!;
};

/// Checks a new credential and gives what to store. `spend` answers whether the challenge was out and unused, and ends
/// it in the same step; it is called once the ceremony and the origin are right and before anything else is, so a
/// response is looked at once whatever comes of it.
pub const register := fn(
    party: *Party,
    response: Registration,
    needs: Needs,
    memory: *mut arena.Arena,
    $spend: fn(challenge: String) -> Result(b8, error.Error),
) -> Result(Credential, Error) {
    if not is_bounded(response.client_data) or not is_bounded(response.attestation) {
        return .error(refuse(.malformed));
    }
    let challenge := client_data_read(party, response.client_data, "webauthn.create")!;
    challenge_spend(spend(challenge))!;

    let data := attestation_read(response.attestation)!;
    let head := head_read(party, data, needs)!;
    if (head.flags & FLAG_ATTESTED) == 0 {
        return .error(refuse(.malformed));
    }
    let mut rest := data[HEAD_BYTES..];
    if rest.count < MODEL_BYTES + 2 {
        return .error(refuse(.malformed));
    }
    let mut model: u8[MODEL_BYTES] = .{};
    for index in 0 .. MODEL_BYTES {
        model[index] = rest[index];
    }
    if party.models.count > 0 and not party.lists(Model.(model)) {
        return .error(refuse(.model_not_listed));
    }
    let id_count := (u64.(rest[MODEL_BYTES]) << 8) | rest[MODEL_BYTES + 1];
    rest = rest[MODEL_BYTES + 2..];
    if id_count == 0 or id_count > CREDENTIAL_ID_BYTES_MAX or id_count > rest.count {
        return .error(refuse(.malformed));
    }
    let id := rest[0 .. id_count];
    let mut reader := cbor.Reader.{ rest = rest[id_count..] };
    let (algorithm, key) := key_read(&mut reader, memory)!;
    // Extensions may follow and nothing else may, since what is not understood is not enrolled.
    if (head.flags & FLAG_EXTENDED) != 0 {
        reader.skip().or_error(.refused(.malformed))!;
    }
    if not reader.is_done() {
        return .error(refuse(.malformed));
    }
    log.count("accounts.passkey.register", 1);
    return Credential.{ id = memory.copy(id)!, algorithm, key, counter = head.counter, model = Model.(model) };
};

/// Checks that `credential`'s holder signed. The key is the stored one and never one the response names. Whoever signs
/// in without a user name must have their user handle compared with the credential's account by the caller.
pub const assert_check := fn(
    party: *Party,
    credential: *Credential,
    response: Assertion,
    needs: Needs,
    memory: *mut arena.Arena,
    $spend: fn(challenge: String) -> Result(b8, error.Error),
) -> Result(Proven, Error) {
    let is_whole := is_bounded(response.client_data) and is_bounded(response.authenticator_data) and
        is_bounded(response.signature);
    if not is_whole {
        return .error(refuse(.malformed));
    }
    let challenge := client_data_read(party, response.client_data, "webauthn.get")!;
    challenge_spend(spend(challenge))!;
    let head := head_read(party, response.authenticator_data, needs)!;

    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    let client_hash := hash.sha256(response.client_data);
    let signed := memory.push_uninitialized(u8, response.authenticator_data.count + client_hash.bytes.count)!;
    put(signed[0 .. response.authenticator_data.count], response.authenticator_data);
    put(signed[response.authenticator_data.count..], client_hash.bytes[..]);
    if not signature_holds(credential, signed, response.signature)! {
        return .error(refuse(.signature_wrong));
    }
    let counts := head.counter != 0 or credential.counter != 0;
    if counts and head.counter <= credential.counter {
        log.warn(
            "a passkey's counter did not climb: it may have been copied",
            .{ stored = credential.counter, received = head.counter },
        );
        return .error(refuse(.counter_stale));
    }
    log.count("accounts.passkey.assert", 1);
    return Proven.{ counter = head.counter, verified = (head.flags & FLAG_VERIFIED) != 0 };
};

/// `.none` for an entry that is not the canonical `08987058-cadc-4b81-b6e1-30de50dcbe96`, so a typo in a list is found.
pub const Model.parse := fn(source: String) -> ?Model {
    let bytes := source.bytes();
    if bytes.count != MODEL_CHARACTERS {
        return .none;
    }
    let mut model: u8[MODEL_BYTES] = .{};
    let mut digits: u64 = 0;
    for index in 0 .. bytes.count {
        let byte := bytes[index];
        if index == 8 or index == 13 or index == 18 or index == 23 {
            if byte != '-' {
                return .none;
            }
            continue;
        }
        if byte >= 'A' and byte <= 'F' {
            return .none;
        }
        let digit := text.hex_digit_value(byte)?;
        model[digits / 2] = (model[digits / 2] << 4) | convert.exact(u8, digit);
        digits += 1;
    }
    return .some(Model.(model));
};

const MODEL_CHARACTERS: u64 = 36;

const Party.lists := fn(party: *Party, model: Model) -> b8 {
    for listed in party.models {
        if *listed == model {
            return true;
        }
    }
    return false;
};

const put := fn(into: Slice(*mut u8), bytes: Slice(*u8))
requires into.count == bytes.count
{
    for index in 0 .. bytes.count {
        into[index] = bytes[index];
    }
};

const refuse := fn(reason: Reason) -> union { refused: Reason; } {
    log.count("accounts.passkey.refused", 1);
    log.info("a passkey was refused", .{ reason });
    return .refused(reason);
};

const is_bounded := fn(part: Slice(*u8)) -> b8 {
    return part.count > 0 and part.count <= INPUT_BYTES_MAX;
};

const challenge_spend := fn(
    spent: Result(b8, error.Error),
) -> Result(void, union { refused: Reason; unavailable: error.Error; }) {
    switch spent {
        case .value(was_out): {
            if not was_out {
                return .error(refuse(.challenge_unknown));
            }
        };
        case .error(failure): {
            log.error("a passkey's challenge could not be looked up", .{ failure });
            return .error(.unavailable(failure));
        };
    }
};

/// The challenge in the client data, once its ceremony and origin are right. A browser writes these members first and
/// in this order, by WebAuthn's section 5.8.1.1, so that a server may compare bytes instead of parsing JSON a stranger
/// sent. A page in a frame of another site says `"crossOrigin":true` and is refused.
const client_data_read := fn(
    party: *Party,
    client_data: Slice(*u8),
    ceremony: String,
) -> Result(String, union { refused: Reason; }) {
    let .value(source) := text.from_utf8(client_data) else {
        return .error(refuse(.malformed));
    };
    let .some(typed) := text.strip_prefix(source, "{\"type\":\"") else {
        return .error(refuse(.malformed));
    };
    let .some(named) := text.strip_prefix(typed, ceremony) else {
        return .error(refuse(.other_ceremony));
    };
    let .some(quoted) := text.strip_prefix(named, "\",\"challenge\":\"") else {
        return .error(refuse(.malformed));
    };
    let .some((challenge, rest)) := text.cut(quoted, "\",\"origin\":\"") else {
        return .error(refuse(.malformed));
    };
    // One that was drawn, or one that carries its own seal.
    if challenge.count < CHALLENGE_CHARACTERS or challenge.count > CHALLENGE_CHARACTERS_MAX {
        return .error(refuse(.malformed));
    }
    for origin in party.origins {
        let .some(after) := text.strip_prefix(rest, *origin) else {
            continue;
        };
        let is_same_origin := after == "\"}" or text.starts_with(after, "\",\"crossOrigin\":false}") or
            text.starts_with(after, "\",\"crossOrigin\":false,");
        if is_same_origin {
            return challenge;
        }
    }
    return .error(refuse(.other_origin));
};

/// The authenticator data inside the attestation object. Its statement, a maker's certificate, is stepped over: whom to
/// trust to make authenticators is a list no program should carry for its users.
const attestation_read := fn(attestation: Slice(*u8)) -> Result(Slice(*u8), union { refused: Reason; }) {
    let mut reader := cbor.Reader.{ rest = attestation };
    let mut found: ?Slice(*u8) = .none;
    let entries := reader.map().or_error(.refused(.malformed))!;
    for _ in 0 .. entries {
        let name := reader.string().or_error(.refused(.malformed))!;
        if name != "authData" {
            reader.skip().or_error(.refused(.malformed))!;
            continue;
        }
        if found is .some(_) {
            return .error(refuse(.malformed));
        }
        found = .some(reader.bytes().or_error(.refused(.malformed))!);
    }
    let .some(data) := found else {
        return .error(refuse(.malformed));
    };
    return if reader.is_done() { data } else { .error(refuse(.malformed)) };
};

const Head := struct {
    flags: u8;
    counter: u32;
};

const head_read := fn(party: *Party, data: Slice(*u8), needs: Needs) -> Result(Head, union { refused: Reason; }) {
    if data.count < HEAD_BYTES {
        return .error(refuse(.malformed));
    }
    if not secrets.equal(data[0 .. PARTY_HASH_BYTES], hash.sha256(party.id.bytes()).bytes[..]) {
        return .error(refuse(.other_party));
    }
    let flags := data[PARTY_HASH_BYTES];
    if (flags & FLAG_PRESENT) == 0 {
        return .error(refuse(.nobody_present));
    }
    if needs.verification and (flags & FLAG_VERIFIED) == 0 {
        return .error(refuse(.nobody_verified));
    }
    // A key that was copied and cannot be is a contradiction, WebAuthn section 6.1.3.
    if (flags & FLAG_COPIED) != 0 and (flags & FLAG_COPYABLE) == 0 {
        return .error(refuse(.malformed));
    }
    let mut counter: u32 = 0;
    for byte in data[COUNTER_AT .. HEAD_BYTES] {
        counter = (counter << 8) | *byte;
    }
    return Head.{ flags, counter };
};

/// Reads a COSE key, RFC 9053. A label given twice is refused, since two readers could take different ones.
const key_read := fn(
    reader: *mut cbor.Reader,
    memory: *mut arena.Arena,
) -> Result((Algorithm, Slice(*u8)), union { refused: Reason; out_of_memory; }) {
    let mut kind: ?s64 = .none;
    let mut number: ?s64 = .none;
    let mut curve: ?s64 = .none;
    let mut x: ?Slice(*u8) = .none;
    let mut y: ?Slice(*u8) = .none;
    let entries := reader.map().or_error(.refused(.malformed))!;
    for _ in 0 .. entries {
        let label := reader.integer().or_error(.refused(.malformed))!;
        let is_repeated := (label == COSE_TYPE and kind is .some(_)) or (label == COSE_ALGORITHM and number is .some(
            _,
        )) or
            (label == COSE_CURVE and curve is .some(_)) or (label == COSE_X and x is .some(_)) or
            (label == COSE_Y and y is .some(_));
        if is_repeated {
            return .error(refuse(.malformed));
        }
        switch label {
            case COSE_TYPE: { kind = .some(reader.integer().or_error(.refused(.malformed))!); };
            case COSE_ALGORITHM: { number = .some(reader.integer().or_error(.refused(.malformed))!); };
            case COSE_CURVE: { curve = .some(reader.integer().or_error(.refused(.malformed))!); };
            case COSE_X: { x = .some(reader.bytes().or_error(.refused(.malformed))!); };
            // A compressed point has a truth value here and fails: WebAuthn sends points whole.
            case COSE_Y: { y = .some(reader.bytes().or_error(.refused(.malformed))!); };
            case _: { reader.skip().or_error(.refused(.malformed))!; };
        }
    }
    let .some(algorithm) := Algorithm.from_value(convert.checked(s32, number.or(0)).or(0)) else {
        return .error(refuse(.algorithm_unknown));
    };
    let across := x.or(.{});
    switch algorithm {
        case .ed25519: {
            let is_right := kind.or(0) == COSE_TYPE_OCTETS and curve.or(
                0,
            ) == COSE_CURVE_ED25519 and across.count == 32 and
                y is .none;
            if not is_right {
                return .error(refuse(.malformed));
            }
            return (algorithm, memory.copy(across)!);
        };
        case .es256: {
            let down := y.or(.{});
            if kind.or(0) != COSE_TYPE_POINT or curve.or(0) != COSE_CURVE_P256 {
                return .error(refuse(.malformed));
            }
            // On the curve now, so a key that can never verify is never stored.
            switch ecdsa.PublicKey.from_coordinates(across, down) {
                case .value(_): {};
                case .error(.refused): {
                    return .error(refuse(.malformed));
                };
                case .error(.out_of_memory): {
                    return .error(.out_of_memory);
                };
            }
            let key := memory.push_uninitialized(u8, across.count + down.count)!;
            put(key[0 .. across.count], across);
            put(key[across.count..], down);
            return (algorithm, key);
        };
    }
};

const signature_holds := fn(
    credential: *Credential,
    message: Slice(*u8),
    received: Slice(*u8),
) -> Result(b8, arena.OutOfMemory) {
    switch credential.algorithm {
        case .ed25519: {
            if credential.key.count != 32 or received.count != 64 {
                return false;
            }
            let mut key: signature.PublicKey = .{ bytes = .{} };
            let mut signed: signature.Signature = .{ bytes = .{} };
            put(key.bytes[..], credential.key);
            put(signed.bytes[..], received);
            return key.verify(message, &signed) is .value(_);
        };
        case .es256: {
            if credential.key.count != 2 * ecdsa.COORDINATE_BYTES {
                return false;
            }
            let .value(signed) := ecdsa.Signature.from_der(received) else {
                return false;
            };
            let across := credential.key[0 .. ecdsa.COORDINATE_BYTES];
            let key := switch ecdsa.PublicKey.from_coordinates(across, credential.key[ecdsa.COORDINATE_BYTES..]) {
                case .value(loaded): { loaded };
                case .error(.refused): {
                    return false;
                };
                case .error(.out_of_memory): {
                    return .error(.out_of_memory);
                };
            };
            return switch key.verify(message, &signed) {
                case .value(_): { true };
                case .error(.refused): { false };
                case .error(.out_of_memory): { .error(.out_of_memory) };
            };
        };
    }
};
