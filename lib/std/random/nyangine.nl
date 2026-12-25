//! The generator of the C nyangine, stream for stream and draw for draw, so a port under `with context.random` meets
//! the C program's numbers for one seed, R-191. New code wants `std/random`'s default instead.
//!
//! Four rows of four 64-bit lanes: a counter, additions, shifts and rotations of 32-bit halves across the lanes, with
//! two of the rows' halves joined into each output.
scope nyangine;

const .{ convert, math, slice, text } := scope "std";

pub const SEED_DIGITS_MAX: u64 = 64;

/// How many words a round of blocks gives.
const WORDS: u64 = 128;
const BLOCK_WORDS: u64 = 16;
const WORD_BYTES: u64 = 8;
const MIX_ROUNDS: u64 = 16;

/// Odd, so the lanes' counters repeat together only after 2^64 blocks.
const COUNTER_STEPS: u64[4] = .{ 7, 5, 3, 1 };

/// The hexadecimal digits of the golden ratio.
const PHI: u64[16] = .{
    0x9E3779B97F4A7C15,
    0xF39CC0605CEDC834,
    0x1082276BF3A27251,
    0xF86C6A11D0C18E95,
    0x2767F0B153D27B7F,
    0x0347045B5BF1827F,
    0x01886F0928403002,
    0xC1D64BA40F335E36,
    0xF06AD7AE9717877E,
    0x85839D6EFFBD7DC6,
    0x64D325D1C5371682,
    0xCADD0CCCFDFFBBE1,
    0x626E33B8D04B4331,
    0xBBF73C790D94F79D,
    0x471C4AB3ED3D82A5,
    0xFEC507705E4AE6E5,
};

const Rows := u64[4][4];

pub const Nyangine := struct {
    /// The seed's 256 bits, the first word its highest digits.
    seed: u64[4];
    state: Rows;
    output: Rows;
    counter: u64[4] = .{ 0, 0, 0, 0 };
    words: u64[WORDS] = .{};
    /// The next byte of `words`, in little-endian order: the C reads a stream of bytes, not of words.
    cursor: u64 = 0;
} requires cursor <= WORDS * WORD_BYTES;

pub const Nyangine.create := fn(seed: u64[4]) -> Nyangine {
    let mut generator: Nyangine = .{
        seed,
        // Half of the state never meets the seed, so no seed gives a state without diffusion.
        state = .{
            .{ PHI[0] ^ seed[0], PHI[1], PHI[2] ^ seed[1], PHI[3] },
            .{ PHI[4] ^ seed[2], PHI[5], PHI[6] ^ seed[3], PHI[7] },
            .{ PHI[8] ^ seed[2], PHI[9], PHI[10] ^ seed[3], PHI[11] },
            .{ PHI[12] ^ seed[0], PHI[13], PHI[14] ^ seed[1], PHI[15] },
        },
        output = .{ .{ 0, 0, 0, 0 }, .{ 0, 0, 0, 0 }, .{ 0, 0, 0, 0 }, .{ 0, 0, 0, 0 } },
    };
    for _ in 0 .. MIX_ROUNDS {
        generator.refill();
        for row in u64.(0) .. 4 {
            generator.state[row] = generator.output[3 - row];
        }
    }
    return generator;
};

/// Reads a seed as the C writes one: 1 to 64 digits of `0-9` and `A-F`, with zeros before a shorter one.
pub const seed_parse := fn(digits: String) -> Result(u64[4], text.Unexpected) {
    let bytes := digits.bytes();
    if bytes.count == 0 {
        return .error(.{ offset = 0, expected = "1 to 64 uppercase hexadecimal digits" });
    }
    if bytes.count > SEED_DIGITS_MAX {
        return .error(.{ offset = SEED_DIGITS_MAX, expected = "at most 64 digits" });
    }
    let mut seed: u64[4] = .{ 0, 0, 0, 0 };
    for index in 0 .. bytes.count {
        let digit := bytes[index];
        let value := if '0' <= digit and digit <= '9' {
            digit - '0'
        } else if 'A' <= digit and digit <= 'F' {
            digit - 'A' + 10
        } else {
            return .error(.{ offset = index, expected = "an uppercase hexadecimal digit" });
        };
        let place := SEED_DIGITS_MAX - bytes.count + index;
        seed[place / 16] = (seed[place / 16] << 4) | value;
    }
    return .value(seed);
};

/// The eight 32-bit halves of a row moved down by five places, or by three.
const rotated_by_5 := fn(row: u64[4], lane: u64) -> u64 {
    return (row[(lane + 2) % 4] >> 32) | (row[(lane + 3) % 4] << 32);
};

const rotated_by_3 := fn(row: u64[4], lane: u64) -> u64 {
    return (row[(lane + 1) % 4] >> 32) | (row[(lane + 2) % 4] << 32);
};

const Nyangine.refill := fn(generator: *mut Nyangine) {
    for round in 0 .. WORDS / BLOCK_WORDS {
        for row in u64.(0) .. 4 {
            for lane in u64.(0) .. 4 {
                generator.words[round * BLOCK_WORDS + row * 4 + lane] = generator.output[row][lane];
            }
        }
        for lane in u64.(0) .. 4 {
            generator.state[1][lane] = generator.state[1][lane] +% generator.counter[lane];
            generator.state[3][lane] = generator.state[3][lane] +% generator.counter[lane];
            generator.counter[lane] = generator.counter[lane] +% COUNTER_STEPS[lane];
        }
        let before := generator.state;
        for lane in u64.(0) .. 4 {
            let shifted: u64[4] = .{
                before[0][lane] >> 1,
                before[1][lane] >> 3,
                before[2][lane] >> 1,
                before[3][lane] >> 3,
            };
            let turned: u64[4] = .{
                rotated_by_5(before[0], lane),
                rotated_by_3(before[1], lane),
                rotated_by_5(before[2], lane),
                rotated_by_3(before[3], lane),
            };
            for row in u64.(0) .. 4 {
                generator.state[row][lane] = turned[row] +% shifted[row];
            }
            generator.output[0][lane] = shifted[0] ^ turned[1];
            generator.output[1][lane] = shifted[2] ^ turned[3];
            generator.output[2][lane] = generator.state[0][lane] ^ generator.state[3][lane];
            generator.output[3][lane] = generator.state[2][lane] ^ generator.state[1][lane];
        }
    }
};

pub const Nyangine.byte := fn(generator: *mut Nyangine) -> u8 {
    if generator.cursor == WORDS * WORD_BYTES {
        generator.refill();
        generator.cursor = 0;
    }
    let word := generator.words[generator.cursor / WORD_BYTES];
    let shift := generator.cursor % WORD_BYTES * 8;
    generator.cursor += 1;
    return convert.truncate(u8, word >> shift);
};

/// The next eight bytes, the first the lowest, wherever the cursor stands.
pub const Nyangine.next := fn(generator: *mut Nyangine) -> u64 {
    // Where a word begins, as it does for every caller that draws words only, it is the word of `words` as it stands.
    if generator.cursor % WORD_BYTES == 0 {
        if generator.cursor == WORDS * WORD_BYTES {
            generator.refill();
            generator.cursor = 0;
        }
        let word := generator.words[generator.cursor / WORD_BYTES];
        generator.cursor += WORD_BYTES;
        return word;
    }
    let mut word: u64 = 0;
    for index in 0 .. WORD_BYTES {
        word |= u64.(generator.byte()) << (index * 8);
    }
    return word;
};

/// In [0, 1], both ends drawn.
pub const Nyangine.closed := fn(generator: *mut Nyangine) -> f64 {
    return convert.round_nearest(f64, generator.next()) * 0x1p-64;
};

/// Never 0, but 1 once in about 2^54 draws, as in the C.
pub const Nyangine.open := fn(generator: *mut Nyangine) -> f64 {
    return (convert.round_nearest(f64, generator.next()) + 0.5) * 0x1p-64;
};

/// In `0 .. count`, as `nya_rng_range_u32` draws it: through an `f32`, so past 2^24 not every number is reached.
pub const Nyangine.below := fn(generator: *mut Nyangine, count: u64) -> u64
requires count > 0
{
    if count > u32.maximum {
        return generator.up_to(count - 1);
    }
    let unit := convert.round_nearest(f32, generator.closed());
    return math.min(convert.truncate(u64, unit * convert.round_nearest(f32, count)), count - 1);
};

/// In `0 ..= last`, as `nya_rng_sample_u64` draws it: the nearest whole number, so each end comes half as often.
pub const Nyangine.up_to := fn(generator: *mut Nyangine, last: u64) -> u64 {
    return convert.saturate(u64, math.round(generator.closed() * convert.round_nearest(f64, last)));
};

/// As `nya_noise_create` shuffles its table.
pub const Nyangine.shuffle := fn(generator: *mut Nyangine, items: Slice(*mut $T)) {
    for done in 1 .. items.count {
        let last := items.count - done;
        slice.swap(items, last, generator.up_to(last));
    }
};
