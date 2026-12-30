//! Hashes over bytes and the `Hasher` that `Hashable` values feed. A checksum (`crc*`, `xxh3`) finds accidental damage,
//! `wyhash` and `fnv1a` spread keys, and only SipHash under a secret key holds against inputs chosen to collide. None
//! is cryptographic; that is `std/crypto`.
scope hash;

const bits := scope "std/bits";
const convert := scope "std/convert";

const WYHASH_SECRET: u64[4] = .{ 0x2D358DCCAA6C78A5, 0x8BB84B93962EACC9, 0x4B33A62ED433D4A3, 0x4D5A2DA51DE1AA47 };

const FNV1A_BASIS: u64 = 14695981039346656037;
const FNV1A_PRIME: u64 = 1099511628211;

const XXH_PRIME32_1: u64 = 0x9E3779B1;
const XXH_PRIME32_2: u64 = 0x85EBCA77;
const XXH_PRIME32_3: u64 = 0xC2B2AE3D;
const XXH_PRIME64_1: u64 = 0x9E3779B185EBCA87;
const XXH_PRIME64_2: u64 = 0xC2B2AE3D27D4EB4F;
const XXH_PRIME64_3: u64 = 0x165667B19E3779F9;
const XXH_PRIME64_4: u64 = 0x85EBCA77C2B2AE63;
const XXH_PRIME64_5: u64 = 0x27D4EB2F165667C5;

const XXH3_STRIPE_BYTES: u64 = 64;
/// The secret moves on by 8 bytes with each stripe, so a block ends where a stripe's 64 would leave it.
const XXH3_BLOCK_STRIPES: u64 = 16;

/// The default secret of XXH3 as little-endian words.
const XXH3_SECRET_WORDS: u64[24] = .{
    0xBE4BA423396CFEB8,
    0x1CAD21F72C81017C,
    0xDB979083E96DD4DE,
    0x1F67B3B7A4A44072,
    0x78E5C0CC4EE679CB,
    0x2172FFCC7DD05A82,
    0x8E2443F7744608B8,
    0x4C263A81E69035E0,
    0xCB00C391BB52283C,
    0xA32E531B8B65D088,
    0x4EF90DA297486471,
    0xD8ACDEA946EF1938,
    0x3F349CE33F76FAA8,
    0x1D4F0BC7C7BBDCF9,
    0x3159B4CD4BE0518A,
    0x647378D9C97E9FC8,
    0xC3EBD33483ACC5EA,
    0xEB6313FAFFA081C5,
    0x49DAF0B751DD0D17,
    0x9E68D429265516D3,
    0xFCA1477D58BE162B,
    0xCE31D07AD1B8F88F,
    0x280416958F3ACB45,
    0x7E404BBBCAFBD7AF,
};

/// Its bytes, since a stripe reads it at any of them.
const XXH3_SECRET: u8[192] = xxh3_secret_bytes();

const CRC8_TABLE := crc8_table();
const CRC16_TABLE := crc16_table();
const CRC32_TABLE := crc32_table();
const CRC64_TABLE := crc64_table();

/// The eight tables of slicing-by-8, end to end: table `k` gives the state of a byte that is followed by `k` zero bytes.
const CRC32_SLICES: u32[2048] = crc32_slices();
const CRC64_SLICES: u64[2048] = crc64_slices();

/// The `context.hash_key` of a simulation, a test and code that runs while compiling, so that each repeats exactly.
/// Anyone can read it, so it holds against nobody.
pub const KEY_FIXED: (u64, u64) = (0x243F6A8885A308D3, 0x13198A2E03707344);

/// How the keys of a table are hashed.
pub const Hashing := enum {
    /// SipHash-1-3 under a key nobody outside knows, so a stranger cannot choose keys that all land in one place. For
    /// every key that comes from a file, the network or a user, and so the default of `std/map`.
    keyed;
    /// wyhash, for keys the program makes itself: indices, handles, numbers it counts. Whoever chooses the keys can
    /// make any number of them collide under every seed, since its constants are public: a table then searches all of
    /// them.
    ///
    /// What it saves, in C with clang -O3 on a loaded Ryzen 9 9950X3D: a hash takes 5 ns instead of 7 for a `u64`, 7
    /// instead of 9 for a text of 16 bytes and 9 instead of 16 for one of 64. Finding a key in a map of 1000 entries
    /// takes 19 ns instead of 21, 20 instead of 23 and 22 instead of 28, and among 100000 entries 48 instead of 50 for
    /// a `u64`.
    fast;
};

/// The state a value's `hash` writes its parts into. Equal parts written in an equal order from an equal start finish
/// equal, on every target.
pub const Hasher := struct {
    /// SipHash's four. The fast hash has the first alone.
    lanes: u64[4];
    /// How many words SipHash took.
    words_count: u64 = 0;
    hashing: Hashing = .fast;
};

/// The fast hash, whose results may be stored.
pub const Hasher.create := fn(seed: u64) -> Hasher {
    return .{ lanes = .{ seed ^ fold(seed ^ WYHASH_SECRET[0], WYHASH_SECRET[1]), 0, 0, 0 } };
};

/// SipHash-1-3 over the words written, each as its 8 little-endian bytes.
pub const Hasher.create_keyed := fn(key: (u64, u64)) -> Hasher {
    return .{ lanes = siphash_lanes(key), hashing = .keyed };
};

pub const Hasher.write_word := fn(hasher: *mut Hasher, word: u64) {
    switch hasher.hashing {
        case .keyed: {
            hasher.words_count = hasher.words_count +% 1;
            hasher.lanes[3] ^= word;
            siphash_round(&mut hasher.lanes);
            hasher.lanes[0] ^= word;
        };
        case .fast: { hasher.lanes[0] = fold(hasher.lanes[0] ^ word, WYHASH_SECRET[1]); };
    }
};

/// The count is part of what is hashed, so two neighbouring texts never run into each other.
pub const Hasher.write := fn(hasher: *mut Hasher, bytes: Slice(*u8)) {
    switch hasher.hashing {
        case .keyed: {
            hasher.write_word(bytes.count);
            let mut offset: u64 = 0;
            while bytes.count - offset >= 8 limit none {
                hasher.write_word(word_read(bytes, offset, 8));
                offset += 8;
            }
            if offset < bytes.count {
                hasher.write_word(word_read(bytes, offset, bytes.count - offset));
            }
        };
        case .fast: { hasher.lanes[0] = wyhash_from(bytes, hasher.lanes[0]); };
    }
};

pub const Hasher.finish := fn(hasher: *Hasher) -> u64 {
    switch hasher.hashing {
        case .keyed: {
            let mut lanes := hasher.lanes;
            // SipHash's last block holds the count of bytes, modulo 256, in its highest byte.
            let last := hasher.words_count << 59;
            lanes[3] ^= last;
            siphash_round(&mut lanes);
            lanes[0] ^= last;
            lanes[2] ^= 0xFF;
            for _ in 0 .. 3 {
                siphash_round(&mut lanes);
            }
            return lanes[0] ^ lanes[1] ^ lanes[2] ^ lanes[3];
        };
        case .fast: { return fold(hasher.lanes[0] ^ WYHASH_SECRET[2], WYHASH_SECRET[3]); };
    }
};

/// The value's hash under the fixed seed 0, so it is stable across runs and may be stored. No seed makes it hold
/// against values chosen to collide; `of_keyed` does.
pub const of := fn(value: $T) -> u64
requires T: Hashable
{
    return of_seeded(value, 0);
};

/// A secret seed does not help against chosen values either: some words make every seed the same, see `wyhash`.
pub const of_seeded := fn(value: $T, seed: u64) -> u64
requires T: Hashable
{
    let mut hasher := Hasher.create(seed);
    value.hash(&mut hasher);
    return hasher.finish();
};

/// For values a stranger may have chosen, under a key nobody outside knows, as `context.hash_key`.
pub const of_keyed := fn(value: $T, key: (u64, u64)) -> u64
requires T: Hashable
{
    let mut hasher := Hasher.create_keyed(key);
    value.hash(&mut hasher);
    return hasher.finish();
};

/// wyhash final version 4, `wyhash(key, len, seed, _wyp)` of its reference.
///
/// It does not hold against chosen keys, under no seed, not even a secret one: a key with the public word
/// 0x8BB84B93962EACC9 in the right place makes a product zero, and all such keys then have one hash. A `String` cannot
/// hold that word, since its bytes are never UTF-8; any other key can. What a stranger chooses is hashed by `of_keyed`
/// or `siphash`, as `std/map` does unless it is told that its keys are the program's own.
pub const wyhash := fn(bytes: Slice(*u8), seed: u64 = 0) -> u64 {
    return wyhash_from(bytes, seed ^ fold(seed ^ WYHASH_SECRET[0], WYHASH_SECRET[1]));
};

/// XXH3-64 with seed 0 and its default secret, the checksum of an `.ns` file, R-408. It finds damage, never an
/// attacker.
pub const xxh3 := fn(bytes: Slice(*u8)) -> u64 {
    let count := bytes.count;
    if count <= 16 {
        return xxh3_short(bytes);
    }
    if count > 240 {
        return xxh3_long(bytes);
    }
    let mut sum := count *% XXH_PRIME64_1;
    if count <= 128 {
        for index in 0 .. (count - 1) / 32 + 1 {
            sum = sum +% xxh3_mix(bytes, 16 * index, 32 * index);
            sum = sum +% xxh3_mix(bytes, count - 16 * (index + 1), 32 * index + 16);
        }
        return xxh3_avalanche(sum);
    }
    for index in u64.(0) .. 8 {
        sum = sum +% xxh3_mix(bytes, 16 * index, 16 * index);
    }
    sum = xxh3_avalanche(sum) +% xxh3_mix(bytes, count - 16, 119);
    for index in 8 .. count / 16 {
        sum = sum +% xxh3_mix(bytes, 16 * index, 16 * (index - 8) + 3);
    }
    return xxh3_avalanche(sum);
};

/// FNV-1a over 64 bits. The hash of a first part passed as `start` continues it over the next.
pub const fnv1a := fn(bytes: Slice(*u8), start: u64 = FNV1A_BASIS) -> u64 {
    let mut state := start;
    for byte in bytes {
        state = (state ^ *byte) *% FNV1A_PRIME;
    }
    return state;
};

/// CRC-8/SMBUS: polynomial 0x07, starting at 0.
pub const crc8 := fn(bytes: Slice(*u8)) -> u8 {
    let mut state: u8 = 0;
    for byte in bytes {
        state = CRC8_TABLE[state ^ *byte];
    }
    return state;
};

/// CRC-16/CCITT-FALSE: polynomial 0x1021, starting at 0xffff.
pub const crc16 := fn(bytes: Slice(*u8)) -> u16 {
    let mut state: u16 = 0xFFFF;
    for byte in bytes {
        state = (state << 8) ^ CRC16_TABLE[(state >> 8) ^ *byte];
    }
    return state;
};

/// Where table `table_number` of `CRC32_SLICES` or `CRC64_SLICES` holds the entry of `byte`.
const slices_index := fn(table_number: u64, byte: u64) -> u64 {
    return table_number * 256 + byte;
};

/// CRC-32/ISO-HDLC, the one of gzip, PNG and Ethernet: eight bytes per step through eight tables, the tail bytewise.
pub const crc32 := fn(bytes: Slice(*u8)) -> u32 {
    let mut state: u32 = 0xFFFFFFFF;
    let mut offset: u64 = 0;
    while bytes.count - offset >= 8 limit none {
        let word := word_read(bytes, offset, 8);
        let low := u64.(state) ^ (word & 0xFFFFFFFF);
        let high := word >> 32;
        state = CRC32_SLICES[slices_index(7, low & 0xFF)]
            ^ CRC32_SLICES[slices_index(6, (low >> 8) & 0xFF)]
            ^ CRC32_SLICES[slices_index(5, (low >> 16) & 0xFF)]
            ^ CRC32_SLICES[slices_index(4, low >> 24)]
            ^ CRC32_SLICES[slices_index(3, high & 0xFF)]
            ^ CRC32_SLICES[slices_index(2, (high >> 8) & 0xFF)]
            ^ CRC32_SLICES[slices_index(1, (high >> 16) & 0xFF)]
            ^ CRC32_SLICES[high >> 24];
        offset += 8;
    }
    for byte in bytes[offset .. bytes.count] {
        state = (state >> 8) ^ CRC32_TABLE[(state ^ *byte) & 0xFF];
    }
    return ~state;
};

/// CRC-64/XZ: the ECMA-182 polynomial, reflected; eight bytes per step as `crc32`.
pub const crc64 := fn(bytes: Slice(*u8)) -> u64 {
    let mut state: u64 = 0xFFFFFFFFFFFFFFFF;
    let mut offset: u64 = 0;
    while bytes.count - offset >= 8 limit none {
        let word := word_read(bytes, offset, 8) ^ state;
        state = CRC64_SLICES[slices_index(7, word & 0xFF)]
            ^ CRC64_SLICES[slices_index(6, (word >> 8) & 0xFF)]
            ^ CRC64_SLICES[slices_index(5, (word >> 16) & 0xFF)]
            ^ CRC64_SLICES[slices_index(4, (word >> 24) & 0xFF)]
            ^ CRC64_SLICES[slices_index(3, (word >> 32) & 0xFF)]
            ^ CRC64_SLICES[slices_index(2, (word >> 40) & 0xFF)]
            ^ CRC64_SLICES[slices_index(1, (word >> 48) & 0xFF)]
            ^ CRC64_SLICES[word >> 56];
        offset += 8;
    }
    for byte in bytes[offset .. bytes.count] {
        state = (state >> 8) ^ CRC64_TABLE[(state ^ *byte) & 0xFF];
    }
    return ~state;
};

/// SipHash-2-4 under a 128-bit key, its lower half first.
pub const siphash := fn(bytes: Slice(*u8), key: (u64, u64)) -> u64 {
    let mut hasher := SipHasher.create(key);
    hasher.write(bytes);
    return hasher.finish();
};

/// SipHash-2-4 over an input that arrives in pieces: the pieces hash as their concatenation.
pub const SipHasher := struct {
    lanes: u64[4];
    pending: u8[8] = .{};
    pending_count: u64 = 0;
    count: u64 = 0;
} requires pending_count < 8;

pub const SipHasher.create := fn(key: (u64, u64)) -> SipHasher {
    return .{ lanes = siphash_lanes(key) };
};

pub const SipHasher.write := fn(hasher: *mut SipHasher, bytes: Slice(*u8)) {
    hasher.count = hasher.count +% bytes.count;
    let mut rest := bytes;
    // Fills a block the last piece left part way.
    while hasher.pending_count > 0 and rest.count > 0 limit iterations 8 {
        let slot := hasher.pending_count;
        hasher.pending[slot] = rest[0];
        rest = rest[1 .. rest.count];
        hasher.pending_count = (slot + 1) % 8;
        if slot == 7 {
            siphash_block(&mut hasher.lanes, word_read(hasher.pending[..], 0, 8));
        }
    }
    while rest.count >= 8 limit none {
        siphash_block(&mut hasher.lanes, word_read(rest, 0, 8));
        rest = rest[8 .. rest.count];
    }
    for byte in rest {
        hasher.pending[hasher.pending_count] = *byte;
        hasher.pending_count += 1;
    }
};

/// Leaves the hasher as it was, so more pieces may follow.
pub const SipHasher.finish := fn(hasher: *SipHasher) -> u64 {
    let mut lanes := hasher.lanes;
    let count_byte := (hasher.count & 0xFF) << 56;
    siphash_block(&mut lanes, count_byte | word_read(hasher.pending[..], 0, hasher.pending_count));
    lanes[2] ^= 0xFF;
    for _ in 0 .. 4 {
        siphash_round(&mut lanes);
    }
    return lanes[0] ^ lanes[1] ^ lanes[2] ^ lanes[3];
};

const siphash_lanes := fn(key: (u64, u64)) -> u64[4] {
    let (low, high) := key;
    return .{
        0x736F6D6570736575 ^ low,
        0x646F72616E646F6D ^ high,
        0x6C7967656E657261 ^ low,
        0x7465646279746573 ^ high,
    };
};

const siphash_block := fn(lanes: *mut u64[4], word: u64) {
    lanes[3] ^= word;
    siphash_round(lanes);
    siphash_round(lanes);
    lanes[0] ^= word;
};

const siphash_round := fn(lanes: *mut u64[4]) {
    lanes[0] = lanes[0] +% lanes[1];
    lanes[1] = rotate_left(lanes[1], 13) ^ lanes[0];
    lanes[0] = rotate_left(lanes[0], 32);
    lanes[2] = lanes[2] +% lanes[3];
    lanes[3] = rotate_left(lanes[3], 16) ^ lanes[2];
    lanes[0] = lanes[0] +% lanes[3];
    lanes[3] = rotate_left(lanes[3], 21) ^ lanes[0];
    lanes[2] = lanes[2] +% lanes[1];
    lanes[1] = rotate_left(lanes[1], 17) ^ lanes[2];
    lanes[2] = rotate_left(lanes[2], 32);
};

const wyhash_from := fn(bytes: Slice(*u8), seed: u64) -> u64 {
    let count := bytes.count;
    let mut state := seed;
    let mut first: u64 = 0;
    let mut second: u64 = 0;
    if count > 16 {
        let mut offset: u64 = 0;
        if count >= 48 {
            let mut state_second := seed;
            let mut state_third := seed;
            while count - offset >= 48 limit none {
                state = wyhash_step(bytes, offset, WYHASH_SECRET[1], state);
                state_second = wyhash_step(bytes, offset + 16, WYHASH_SECRET[2], state_second);
                state_third = wyhash_step(bytes, offset + 32, WYHASH_SECRET[3], state_third);
                offset += 48;
            }
            state ^= state_second ^ state_third;
        }
        while count - offset > 16 limit iterations 3 {
            state = wyhash_step(bytes, offset, WYHASH_SECRET[1], state);
            offset += 16;
        }
        // The last 16 bytes, which overlap what the loops took unless the count is a multiple of 16.
        first = word_read(bytes, count - 16, 8);
        second = word_read(bytes, count - 8, 8);
    } else if count >= 4 {
        // Two overlapping reads of 4 bytes from each end cover every count from 4 to 16.
        let middle := (count >> 3) << 2;
        first = (word_read(bytes, 0, 4) << 32) | word_read(bytes, middle, 4);
        second = (word_read(bytes, count - 4, 4) << 32) | word_read(bytes, count - 4 - middle, 4);
    } else if count > 0 {
        first = (u64.(bytes[0]) << 16) | (u64.(bytes[count >> 1]) << 8) | u64.(bytes[count - 1]);
    }
    let (low, high) := multiply(first ^ WYHASH_SECRET[1], second ^ state);
    return fold(low ^ WYHASH_SECRET[0] ^ count, high ^ WYHASH_SECRET[1]);
};

const wyhash_step := fn(bytes: Slice(*u8), offset: u64, secret: u64, state: u64) -> u64 {
    return fold(word_read(bytes, offset, 8) ^ secret, word_read(bytes, offset + 8, 8) ^ state);
};

const xxh3_secret_bytes := fn() -> u8[192] {
    let mut bytes: u8[192] = .{};
    for at in u64.(0) .. 192 {
        bytes[at] = convert.truncate(u8, XXH3_SECRET_WORDS[at / 8] >> (8 * (at % 8)));
    }
    return bytes;
};

const xxh3_short := fn(bytes: Slice(*u8)) -> u64 {
    let count := bytes.count;
    if count == 0 {
        return xxh64_avalanche(word_read(XXH3_SECRET[..], 56, 8) ^ word_read(XXH3_SECRET[..], 64, 8));
    }
    if count < 4 {
        let first: u64 = bytes[0];
        let middle: u64 = bytes[count / 2];
        let last: u64 = bytes[count - 1];
        let combined := (first << 16) | (middle << 24) | last | (count << 8);
        return xxh64_avalanche(combined ^ word_read(XXH3_SECRET[..], 0, 4) ^ word_read(XXH3_SECRET[..], 4, 4));
    }
    if count <= 8 {
        let joined := word_read(bytes, count - 4, 4) + (word_read(bytes, 0, 4) << 32);
        let mut mixed := joined ^ word_read(XXH3_SECRET[..], 8, 8) ^ word_read(XXH3_SECRET[..], 16, 8);
        mixed = (mixed ^ rotate_left(mixed, 49) ^ rotate_left(mixed, 24)) *% 0x9FB21C651E98DF25;
        mixed = (mixed ^ ((mixed >> 35) + count)) *% 0x9FB21C651E98DF25;
        return mixed ^ (mixed >> 28);
    }
    let low := word_read(bytes, 0, 8) ^ word_read(XXH3_SECRET[..], 24, 8) ^ word_read(XXH3_SECRET[..], 32, 8);
    let high := word_read(bytes, count - 8, 8) ^ word_read(XXH3_SECRET[..], 40, 8) ^ word_read(XXH3_SECRET[..], 48, 8);
    return xxh3_avalanche(count +% bytes_reversed(low) +% high +% fold(low, high));
};

const xxh3_long := fn(bytes: Slice(*u8)) -> u64 {
    let mut lanes: u64[8] = .{
        XXH_PRIME32_3,
        XXH_PRIME64_1,
        XXH_PRIME64_2,
        XXH_PRIME64_3,
        XXH_PRIME64_4,
        XXH_PRIME32_2,
        XXH_PRIME64_5,
        XXH_PRIME32_1,
    };
    for stripe in 0 .. (bytes.count - 1) / XXH3_STRIPE_BYTES {
        let in_block := stripe % XXH3_BLOCK_STRIPES;
        xxh3_accumulate(&mut lanes, bytes, stripe * XXH3_STRIPE_BYTES, 8 * in_block);
        if in_block == XXH3_BLOCK_STRIPES - 1 {
            for lane in u64.(0) .. 8 {
                let shifted := lanes[lane] ^ (lanes[lane] >> 47);
                lanes[lane] = (shifted ^ word_read(XXH3_SECRET[..], 128 + 8 * lane, 8)) *% XXH_PRIME32_1;
            }
        }
    }
    xxh3_accumulate(&mut lanes, bytes, bytes.count - XXH3_STRIPE_BYTES, 121);

    let mut sum := bytes.count *% XXH_PRIME64_1;
    for pair in u64.(0) .. 4 {
        let left := lanes[2 * pair] ^ word_read(XXH3_SECRET[..], 11 + 16 * pair, 8);
        let right := lanes[2 * pair + 1] ^ word_read(XXH3_SECRET[..], 19 + 16 * pair, 8);
        sum = sum +% fold(left, right);
    }
    return xxh3_avalanche(sum);
};

const xxh3_accumulate := fn(lanes: *mut u64[8], bytes: Slice(*u8), at: u64, secret_at: u64) {
    for lane in u64.(0) .. 8 {
        let data := word_read(bytes, at + 8 * lane, 8);
        let keyed := data ^ word_read(XXH3_SECRET[..], secret_at + 8 * lane, 8);
        lanes[lane ^ 1] = lanes[lane ^ 1] +% data;
        lanes[lane] = lanes[lane] +% (keyed & 0xFFFF_FFFF) * (keyed >> 32);
    }
};

const xxh3_mix := fn(bytes: Slice(*u8), at: u64, secret_at: u64) -> u64 {
    let low := word_read(bytes, at, 8) ^ word_read(XXH3_SECRET[..], secret_at, 8);
    let high := word_read(bytes, at + 8, 8) ^ word_read(XXH3_SECRET[..], secret_at + 8, 8);
    return fold(low, high);
};

const xxh3_avalanche := fn(value: u64) -> u64 {
    let mixed := (value ^ (value >> 37)) *% 0x165667919E3779F9;
    return mixed ^ (mixed >> 32);
};

const xxh64_avalanche := fn(value: u64) -> u64 {
    let mut mixed := (value ^ (value >> 33)) *% XXH_PRIME64_2;
    mixed = (mixed ^ (mixed >> 29)) *% XXH_PRIME64_3;
    return mixed ^ (mixed >> 32);
};

const bytes_reversed := fn(value: u64) -> u64 {
    return bits.swap_bytes(value);
};

/// The 128-bit product as its low and its high word.
const multiply := fn(left: u64, right: u64) -> (u64, u64) {
    let product := u128.(left) * u128.(right);
    return (convert.truncate(u64, product), convert.truncate(u64, product >> 64));
};

const fold := fn(left: u64, right: u64) -> u64 {
    let (low, high) := multiply(left, right);
    return low ^ high;
};

const rotate_left := fn(word: u64, count: u64) -> u64 {
    return (word << count) | (word >> (64 - count));
};

/// `count` bytes from `offset` as a little-endian word, the missing high ones 0, put together one by one. One copy into
/// the word's bytes waits for `memory.copy` to reach `memcpy`, which needs `meta.in_shader` in the compiler, R-095.
const word_read := fn(bytes: Slice(*u8), offset: u64, count: u64) -> u64
requires count <= 8
{
    let mut word: u64 = 0;
    for position in 0 .. count {
        word |= u64.(bytes[offset + position]) << (position * 8);
    }
    return word;
};

const crc8_table := fn() -> u8[256] {
    let mut table: u8[256] = .{};
    for value in 0 .. table.count {
        let mut state := convert.truncate(u8, value);
        for _ in 0 .. 8 {
            state = if state >= 0x80 { (state << 1) ^ 0x07 } else { state << 1 };
        }
        table[value] = state;
    }
    return table;
};

const crc16_table := fn() -> u16[256] {
    let mut table: u16[256] = .{};
    for value in 0 .. table.count {
        let mut state := convert.truncate(u16, value << 8);
        for _ in 0 .. 8 {
            state = if state >= 0x8000 { (state << 1) ^ 0x1021 } else { state << 1 };
        }
        table[value] = state;
    }
    return table;
};

const crc32_table := fn() -> u32[256] {
    let mut table: u32[256] = .{};
    for value in 0 .. table.count {
        let mut state := convert.truncate(u32, value);
        for _ in 0 .. 8 {
            state = if (state & 1) == 1 { (state >> 1) ^ 0xEDB88320 } else { state >> 1 };
        }
        table[value] = state;
    }
    return table;
};

const crc64_table := fn() -> u64[256] {
    let mut table: u64[256] = .{};
    for value in 0 .. table.count {
        let mut state := value;
        for _ in 0 .. 8 {
            state = if (state & 1) == 1 { (state >> 1) ^ 0xC96C5795D7870F42 } else { state >> 1 };
        }
        table[value] = state;
    }
    return table;
};

/// Table `k` of the eight is table `k - 1` with one more zero byte shifted through the CRC.
const crc32_slices := fn() -> u32[2048] {
    let base := crc32_table();
    let mut slices: u32[2048] = .{};
    for value in 0 .. base.count {
        slices[value] = base[value];
    }
    for table_number in u64.(1) .. 8 {
        for value in 0 .. base.count {
            let previous := slices[slices_index(table_number - 1, value)];
            slices[slices_index(table_number, value)] = (previous >> 8) ^ base[previous & 0xFF];
        }
    }
    return slices;
};

const crc64_slices := fn() -> u64[2048] {
    let base := crc64_table();
    let mut slices: u64[2048] = .{};
    for value in 0 .. base.count {
        slices[value] = base[value];
    }
    for table_number in u64.(1) .. 8 {
        for value in 0 .. base.count {
            let previous := slices[slices_index(table_number - 1, value)];
            slices[slices_index(table_number, value)] = (previous >> 8) ^ base[previous & 0xFF];
        }
    }
    return slices;
};
