//! Cryptography with the choices made. The primitives are Monocypher's and LibTomCrypt's; what stands here is the part
//! a caller could get wrong: which algorithm, where randomness comes from, how two secrets compare, when they are
//! wiped.
//!
//! What can be seen of it: every operation is a span, R-134, and a count, `crypto.<algorithm>.<operation>`, a refusal
//! is a count and a log line with its reason and sizes, and every secret not yet destroyed stands in `context.live`
//! with the place that made it. The bytes of a key or a plaintext are never among them: those are `Secret` and
//! `Sensitive`, which `#secret` keeps out of every rendered value, R-208, and which have no `format`.
//!
//! The tests it has to pass, from the review of 2026-12:
//!
//! 1. Known answers through these functions: RFC 8032 section 7.1, RFC 7748 sections 5.2 and 6.1, RFC 9106 section 5.3
//!    through `stretch`, draft-irtf-cfrg-xchacha A.3.1 through `open_in_place`, RFC 7693 and BLAKE2's keyed vectors,
//!    FIPS 180-4, RFC 4231 but case 2, RFC 2202, RFC 6238 appendix B, RFC 4648 section 10, RFC 7515 A.1 to A.3.
//!    Case 2 has a key of 4 bytes, which `hmac_sha256` traps on in every build: that trap is the test.
//! 2. Wycheproof for Ed25519, X25519, ECDSA P-256 in both forms, RSA PKCS#1 v1.5 of 2048 to 4096 bits and
//!    XChaCha20-Poly1305, and the public keys of small order as a list of their own.
//! 3. No trap by input: `Uuid.created` over all 48-bit times, `Secrets.from_bytes` with a `previous` of 31 bytes and
//!    `token_open` with an unknown id, HMAC while C's `malloc` fails.
//! 4. No key and nonce come twice: two channels between two stored pairs, a channel between equal pairs refused, copies
//!    of a channel on one count, a copied `Opening` good for one channel, and each of the two trapping once its arena
//!    was put back by `Arena.restore`, a build with `checks = .off` included.
//!    A proof of `Party.sign` from another session, for another name or purpose, or a side's own sent back: refused.
//! 5. The mode of a recording, and of a `host.key` written over an empty file of mode 0644.
//! 6. No key bytes in the crash report or the heap after a trap behind a handshake, an HMAC and a password check.
//! 7. Every bit of a token, a box, a minisign file and a JWT flipped, and each cut at every length: refused, and never
//!    a trap.
//! 8. A file the real `minisign` signed, and a hash of the reference `argon2` with a `keyid`.
//! 9. dudect over `equal`, `Code.is` and both encoders, on the release build.
//! 10. 10,000 keys made to collide under wyhash's public constants, in one `Map`.
scope crypto;

/// XChaCha20-Poly1305: a message only the key's holders read, and nobody changes unnoticed.
pub const aead := scope "std/crypto/aead";
/// Digests and message authentication: SHA-256, HMAC, BLAKE2b.
pub const hash := scope "std/crypto/hash";
/// Argon2id: a password turned into something safe to store.
pub const password := scope "std/crypto/password";
/// X25519: one key two parties compute without sending it.
pub const exchange := scope "std/crypto/exchange";
/// Ed25519 signatures.
pub const signature := scope "std/crypto/signature";
/// Ed25519 signatures as the files minisign reads and writes.
pub const minisign := scope "std/crypto/minisign";
/// Verifying others' `ES256` signatures.
pub const ecdsa := scope "std/crypto/ecdsa";
/// Verifying others' `RS256` signatures.
pub const rsa := scope "std/crypto/rsa";
/// Sealed text for a cookie, a link or a database column, with an expiry inside.
pub const seal := scope "std/crypto/seal";
/// The six digits of an authenticator application.
pub const totp := scope "std/crypto/totp";
/// Base32 and base64url for secrets, without a branch or a table that depends on one.
pub const encoding := scope "std/crypto/encoding";

const secrets := scope "std/crypto/secret";

pub const Secret := secrets.Secret;
pub const Sensitive := secrets.Sensitive;
pub const Opened := secrets.Opened;
pub const Text := secrets.Text;
pub const Unavailable := secrets.Unavailable;
pub const equal := secrets.equal;
pub const wipe := secrets.wipe;
