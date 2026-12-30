//! A proof of work a browser solves before a login from a busy address is looked at: nothing a person notices, and the
//! price of every guess for whoever tries a list.
//!
//! ```nya
//! let puzzle := work.create(&secrets, &.{ address, name, bits }, now, memory)!;  // to the browser, with `bits`
//! if work.is_solved(&secrets, puzzle, solution, address, name, now, memory)! { } // then spend the puzzle
//! ```
scope work;

const arena := scope "std/arena";
const convert := scope "std/convert";
const hash := scope "std/crypto/hash";
const log := scope "std/log";
const math := scope "std/math";
const seal := scope "std/crypto/seal";
const secrets := scope "std/crypto/secret";
const text := scope "std/text";
const time := scope "std/time";

const LABEL := "accounts-work";
pub const LIFE: time.Duration = time.minutes(2);
const ADDRESS_BYTES: u64 = 16;
const NAME_BYTES: u64 = 16;
const NONCE_BYTES: u64 = 16;
/// The bits, the address, the name and the nonce, in this order.
const NONCE_START: u64 = 1 + ADDRESS_BYTES + NAME_BYTES;
const CONTENT_BYTES: u64 = NONCE_START + NONCE_BYTES;
const SOLUTION_BYTES_MAX: u64 = 31;
const NAME_FOLDED_BYTES_MAX: u64 = 64;

/// 2^32 hashes take a phone minutes, past any honest wait.
pub const BITS_MAX: u32 = 32;
/// 2^18 hashes, a tenth of a second on a desktop and under one on an old phone.
pub const BITS_DEFAULT: u32 = 18;
/// Where the work stops growing. `passkey.js` makes 4.4 million hashes a second in V8 on a Ryzen 9950X, and an old
/// phone is taken for 12 times slower: 2^20 are 3 seconds there on average, and under 9 for 19 puzzles of 20.
pub const BITS_GROWN_MAX: u32 = 20;

/// What a puzzle is good for. It carries its own bits, so a solution stays good while the count behind them climbs.
pub const Bound := struct {
    /// What counts as one client, `From.counted`.
    address: String;
    /// Of the account, whether or not somebody has it. ASCII case does not matter.
    name: String;
    bits: u32;
};

/// A puzzle only this address can hand in, for this name alone and for two minutes.
pub const create := fn(
    seal_secrets: *seal.Secrets,
    bound: *Bound,
    now: time.Instant,
    memory: *mut arena.Arena,
) -> Result(String, union { entropy_unavailable; out_of_memory; })
requires bound.bits > 0 and bound.bits <= BITS_MAX
{
    let mut content: u8[CONTENT_BYTES] = .{};
    content[0] = convert.exact(u8, bound.bits);
    holder_write(content[1 .. NONCE_START], bound.address, bound.name);
    secrets.entropy_fill(content[NONCE_START..])!;
    switch seal.token_seal(seal_secrets, LABEL, content[..], LIFE, now, memory) {
        case .value(puzzle): {
            return puzzle;
        };
        case .error(.entropy_unavailable): {
            return .error(.entropy_unavailable);
        };
        case .error(.out_of_memory): {
            return .error(.out_of_memory);
        };
        case .error(.too_long): {
            unreachable("the content has a fixed size below the bound");
        };
    }
};

const holder_write := fn(out: Slice(*mut u8), address: String, name: String) {
    let of_address := hash.blake2b(ADDRESS_BYTES, address.bytes());
    for index in 0 .. ADDRESS_BYTES {
        out[index] = of_address.bytes[index];
    }
    // Names past the longest an account can have name nobody, so the first bytes do.
    let mut folded: u8[NAME_FOLDED_BYTES_MAX] = .{};
    let count := math.min(name.count, NAME_FOLDED_BYTES_MAX);
    for index in 0 .. count {
        folded[index] = text.to_ascii_lower(name.bytes()[index]);
    }
    let of_name := hash.blake2b(NAME_BYTES, folded[0 .. count]);
    for index in 0 .. NAME_BYTES {
        out[ADDRESS_BYTES + index] = of_name.bytes[index];
    }
};

/// Whether SHA-256 of `puzzle` and `solution` starts with the puzzle's zero bits, and it is one of this address and
/// name, not expired. The caller spends the puzzle, or one solution would pay for a whole list.
pub const is_solved := fn(
    seal_secrets: *seal.Secrets,
    puzzle: String,
    solution: String,
    address: String,
    name: String,
    now: time.Instant,
    memory: *mut arena.Arena,
) -> Result(b8, arena.OutOfMemory) {
    if solution.count == 0 or solution.count > SOLUTION_BYTES_MAX {
        return false;
    }
    let opened := switch seal.token_open(seal_secrets, LABEL, puzzle, now, memory) {
        case .value(plain): { plain };
        case .error(.out_of_memory): {
            return .error(.out_of_memory);
        };
        case .error(.refused), .error(.expired): {
            log.count("accounts.work.refused", 1);
            return false;
        };
    };
    defer opened.wipe();
    let content := opened.reveal();
    if content.count != CONTENT_BYTES {
        return false;
    }
    let mut holder: u8[ADDRESS_BYTES + NAME_BYTES] = .{};
    holder_write(holder[..], address, name);
    if not secrets.equal(content[1 .. NONCE_START], holder[..]) {
        return false;
    }
    let bits := u32.(content[0]);
    let mut running := hash.Sha256.create();
    running.write(puzzle.bytes());
    running.write(solution.bytes());
    let digest := running.finish();
    let mut head: u32 = 0;
    for index in u64.(0) .. 4 {
        head = (head << 8) | digest.bytes[index];
    }
    return (bits == BITS_MAX and head == 0) or (bits < BITS_MAX and head >> (32 - bits) == 0);
};
