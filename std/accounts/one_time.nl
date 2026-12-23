//! Secrets that open something once: the codes a person writes down, `K7Q2M4XA-9TBC3WZE`, and the tokens a link
//! carries. The database holds their hash and never the code, and whoever deletes the row with that hash has spent it.
//!
//! ```nya
//! let code := one_time.Code.create(memory)!;
//! rows.insert(.{ account, hash = one_time.hash_of(code.reveal()).or_error(.malformed)! })!;
//! ```
scope one_time;

const arena := scope "std/arena";
const encoding := scope "std/crypto/encoding";
const hash := scope "std/crypto/hash";
const secrets := scope "std/crypto/secret";
const text := scope "std/text";
const .{ secret } := scope "std/text";

/// 80 bits, so guessing one is hopeless and a plain hash of it is as good as a slow one.
const CODE_BYTES: u64 = 10;
const CODE_CHARACTERS: u64 = 16;
const GROUP_CHARACTERS: u64 = 8;

/// Of a typed code, dashes and spaces included.
const TYPED_BYTES_MAX: u64 = 32;

const TOKEN_BYTES: u64 = 32;
/// Of a token's text, unpadded base64url.
pub const TOKEN_CHARACTERS: u64 = 43;

/// What a row holds of a secret.
pub const Hash := hash.Digest(hash.SHA256_BYTES);

#secret
@not(Formattable)
pub const Code := struct {
    text: String;
};

pub const Code.create := fn(memory: *mut arena.Arena) -> Result(Code, union { entropy_unavailable; out_of_memory; }) {
    let mut drawn: secrets.Scratch(CODE_BYTES) = .{};
    defer secrets.wipe(drawn.bytes[..]);
    secrets.entropy_fill(drawn.bytes[..])!;
    let encoded := encoding.base32_encode(drawn.bytes[..], memory)!;
    assert encoded.count == CODE_CHARACTERS;
    return Code.{
        text = text.join_array(memory, .{ encoded[0 .. GROUP_CHARACTERS], encoded[GROUP_CHARACTERS..] }, "-")!,
    };
};

/// To show it, once.
pub const Code.reveal := fn(code: Code) -> String {
    return code.text;
};

/// The hash of a code as typed, however it was grouped and in whatever case; `.none` for what no code looks like.
pub const hash_of := fn(typed: String) -> ?Hash {
    if typed.count > TYPED_BYTES_MAX {
        return .none;
    }
    let mut plain: secrets.Scratch(CODE_CHARACTERS) = .{};
    defer secrets.wipe(plain.bytes[..]);
    let mut count: u64 = 0;
    for byte in typed.bytes() {
        if *byte == '-' or *byte == ' ' {
            continue;
        }
        let upper := text.to_ascii_upper(*byte);
        let is_base32 := (upper >= 'A' and upper <= 'Z') or (upper >= '2' and upper <= '7');
        if not is_base32 or count == CODE_CHARACTERS {
            return .none;
        }
        plain.bytes[count] = upper;
        count += 1;
    }
    if count != CODE_CHARACTERS {
        return .none;
    }
    return hash.sha256(plain.bytes[..]);
};

/// 256 bits for a link or a header, longer than anyone types.
#secret
@not(Formattable)
pub const Token := struct {
    text: String;
};

pub const Token.create := fn(memory: *mut arena.Arena) -> Result(Token, union { entropy_unavailable; out_of_memory; }) {
    let mut drawn: secrets.Scratch(TOKEN_BYTES) = .{};
    defer secrets.wipe(drawn.bytes[..]);
    secrets.entropy_fill(drawn.bytes[..])!;
    return Token.{ text = encoding.base64url_encode(drawn.bytes[..], memory)! };
};

pub const Token.reveal := fn(token: Token) -> String {
    return token.text;
};

/// `.none` for a text of another length, which is refused before any row is looked at. Looking a row up by this hash
/// gives nothing away by its time: the hash of a guess says nothing about the hash of the token.
pub const token_hash := fn(received: String) -> ?Hash {
    if received.count != TOKEN_CHARACTERS {
        return .none;
    }
    return hash.sha256(received.bytes());
};
