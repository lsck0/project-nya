//! Random numbers that a seed repeats. A `Generator` is a value with a name, a seed and a count of what it drew: print
//! it to know what a run used, `state` and `restore` it to continue a stream, and give each user of chance its own
//! `child`, so one more draw in one place moves no other place's numbers.
//!
//! ```nya
//! let mut loot := random.create(.{ seed = 1234, name = "loot" });
//! let dice := loot.range(1..=6);
//! log.debug(f"rolled {dice} with {loot}"); // ... with loot seed 0x00000000000004d2, 1 draws
//! ```
//!
//! The generator is ChaCha8Rand, the one of Go's `math/rand/v2`, and `next`, `below`, `range`, `unit` and `shuffle`
//! give the draws of Go's `Uint64`, `Uint64N`, `Float64`, `Float32` and `Shuffle` for one 256-bit seed. What a seed
//! repeats is no secret: those come from `context.entropy`. Every draw has the same bits on every target, those of the
//! distributions too, whose logarithms and cosines are `std/math`'s own, R-042.
scope random;

const .{ bits, convert, entropy, hash, io, live, math, meta, slice, text } := scope "std";
const arena := scope "std/arena";
const error := scope "std/error";
const nyangine := scope "std/random/nyangine";
const storage := scope "std/memory";

pub const Nyangine := nyangine.Nyangine;
pub const nyangine_seed_parse := nyangine.seed_parse;

const KEY_WORDS: u64 = 4;
const BLOCK_WORDS: u64 = 32;
const BLOCKS_PER_KEY: u32 = 4;

/// The last block under one key gives its last words to the next key and draws only these.
const LAST_BLOCK_WORDS: u64 = BLOCK_WORDS - KEY_WORDS;

/// Where a Poisson draw leaves Knuth's product of uniforms, which costs about lambda draws, for Hoermann's rejection.
const POISSON_REJECTION_FROM: f64 = 10.0;

/// The same for a binomial draw, by the expected count of the rarer outcome.
const BINOMIAL_REJECTION_FROM: f64 = 10.0;

/// Up to here a `Nyangine` draws once for each try of a binomial, as the C does. The C goes on so for any count.
const NYANGINE_TRIES_MAX: u64 = 65536;

/// ln(tau) / 2.
const HALF_LN_TAU: f64 = 0.91893853320467274178032973640561763986139747363778;

const CHACHA_CONSTANTS: u32[4] = .{ 0x61707865, 0x3320646E, 0x79622D32, 0x6B206574 };

const DRAWS: u64 = 0;
const RANDOM: live.Kind = .{ name = "random", numbers = .{ .{ name = "draws" } } };

/// ChaCha8Rand's position: the blocks of a key are drawn in order, and every fourth one hands on a new key.
pub const ChaCha8 := struct {
    key: u64[KEY_WORDS];
    /// Which block under the present key `words` holds.
    block_index: u32 = 0;
    /// Of the next word in `words`, or `WORDS_UNFILLED` for a generator that has drawn nothing: `words` is made by the
    /// first draw, so one that never draws, as a `child` made for its seed alone, does no block's work.
    cursor: u64 = 0;
    words: u64[BLOCK_WORDS];
} requires block_index < BLOCKS_PER_KEY and (cursor <= BLOCK_WORDS or cursor == WORDS_UNFILLED);

const WORDS_UNFILLED: u64 = BLOCK_WORDS + 1;

const Source := union {
    chacha8: ChaCha8;
    nyangine: Nyangine;
};

pub const Generator := struct {
    /// What the draws are for, shown wherever the generator prints. The text must outlive the generator.
    name: String;
    /// What the stream began with, its first word the one `create` takes as `seed`.
    seed: u64[KEY_WORDS];
    /// 64-bit words drawn since then. Stays at the last number a `u64` has.
    draws: u64 = 0;
    source: Source;
    object: live.Object = .{};
};

/// The 256 bits a stream began with, as a crash report, the log and the flag `-seed` write them.
pub const Seed := struct {
    words: u64[KEY_WORDS];
};

/// `1234`, or `0x` and 1 to 64 hexadecimal digits, the last word first, so a seed of one word reads as its number.
pub const Seed.parse := fn(written: String) -> Result(Seed, text.Unexpected) {
    let mut seed: Seed = .{ words = .{ 0, 0, 0, 0 } };
    let .some(digits) := text.strip_prefix(written, "0x") else {
        return switch u64.parse(written) {
            case .value(word): { .value(.{ words = .{ word, 0, 0, 0 } }) };
            case .error(.invalid(offset)): { .error(.{ offset, expected = "a digit" }) };
            case .error(.empty): { .error(.{ offset = 0, expected = "a number, or 0x and hexadecimal digits" }) };
            case .error(.overflow): { .error(
                .{ offset = 0, expected = "a number below 2^64, or 0x before the digits" },
            ) };
        };
    };
    if digits.count == 0 or digits.count > SEED_DIGITS_MAX {
        return .error(.{ offset = 2, expected = "1 to 64 hexadecimal digits" });
    }
    for index in 0 .. digits.count {
        let .some(value) := text.hex_digit_value(digits.bytes()[index]) else {
            return .error(.{ offset = 2 + index, expected = "a hexadecimal digit" });
        };
        let place := (digits.count - 1 - index) / WORD_DIGITS;
        seed.words[place] = (seed.words[place] << 4) | value;
    }
    return seed;
};

/// `0x00000000000004d2`, and all 64 digits of a seed longer than one word.
pub const Seed.format := fn(seed: *Seed, out: *mut io.Writer, options: text.Options) -> Result(void, error.Error) {
    _ = options;
    let words := seed.words;
    if (words[1] | words[2] | words[3]) == 0 {
        out.write(f"0x{words[0]:0>16x}")!;
    } else {
        out.write(f"0x{words[3]:0>16x}{words[2]:0>16x}{words[1]:0>16x}{words[0]:0>16x}")!;
    }
};

const WORD_DIGITS: u64 = 16;
const SEED_DIGITS_MAX: u64 = KEY_WORDS * WORD_DIGITS;

/// One seed gives one stream, on every target and in every version.
pub const create := fn(options: struct { seed: u64; name: String = "random"; }) -> Generator {
    return create(.{ seed_words = .{ options.seed, 0, 0, 0 }, name = options.name });
};

/// With all 256 bits of the seed: Go's `NewChaCha8` over the same words in little-endian order.
pub const create := fn(options: struct { seed_words: u64[KEY_WORDS]; name: String = "random"; }) -> Generator {
    return .{
        name = options.name,
        seed = options.seed_words,
        source = .chacha8(
            .{ key = options.seed_words, cursor = WORDS_UNFILLED, words = meta.unwritten(u64[BLOCK_WORDS]) },
        ),
    };
};

/// With a seed from the system, for a run that need not repeat. The generator prints the seed, so it still can.
pub const create_from_entropy := fn(
    options: struct { name: String = "random"; } = .{},
) -> Result(Generator, entropy.Error) {
    let mut seed_words: u64[KEY_WORDS] = .{ 0, 0, 0, 0 };
    context.entropy.fill(meta.bytes_mut(&mut seed_words))!;
    return .value(create(.{ seed_words, name = options.name }));
};

/// The C nyangine's stream and its draws, for comparing a port with the program it came from, R-191.
/// `nyangine_seed_parse` reads the seed the C prints.
pub const create_nyangine := fn(options: struct { seed_words: u64[KEY_WORDS]; name: String = "random"; }) -> Generator {
    return .{ name = options.name, seed = options.seed_words, source = .nyangine(Nyangine.create(options.seed_words)) };
};

/// A generator of its own, fixed by this one's seed and `key`: what this one has drawn changes nothing, and nothing is
/// drawn from it. Its name is this one's unless `name` gives it one.
pub const Generator.child := fn(generator: *Generator, key: $K, name: ?String = .none) -> Generator
requires K: Hashable
{
    let words := chacha8_block(generator.seed, 0, .some(hash.of(key)));
    let seed_words: u64[KEY_WORDS] = .{ words[8], words[9], words[10], words[11] };
    let named := name.or(generator.name);
    return switch generator.source {
        case .chacha8(_): { create(.{ seed_words, name = named }) };
        case .nyangine(_): { create_nyangine(.{ seed_words, name = named }) };
    };
};

/// `child` for a key that is the user's name: `context.random.child("loot")`.
pub const Generator.child := fn(generator: *Generator, name: String) -> Generator {
    return generator.child(name, .some(name));
};

/// Everything the next draw depends on, small enough to write into a save or a log.
pub const State := struct {
    seed: u64[KEY_WORDS];
    draws: u64;
    position: union {
        chacha8: struct { key: u64[KEY_WORDS]; block_index: u32; cursor: u64; };
        nyangine: Nyangine;
    };
};

pub const Generator.state := fn(generator: *Generator) -> State {
    return .{
        seed = generator.seed,
        draws = generator.draws,
        position = switch generator.source {
            case .chacha8(source): {
                // A generator that has drawn nothing is at the start of its first block.
                let cursor := if source.cursor == WORDS_UNFILLED { 0 } else { source.cursor };
                .chacha8(.{ key = source.key, block_index = source.block_index, cursor })
            };
            case .nyangine(source): { .nyangine(source) };
        },
    };
};

/// The generator goes on as the one `state` came from would have; its name stays.
///
/// Fails on a position no generator reaches, which a state read from a file may hold.
pub const Generator.restore := fn(generator: *mut Generator, state: State) -> Result(void, union { invalid_state; }) {
    let source: Source = switch state.position {
        case .chacha8(position): {
            if position.block_index >= BLOCKS_PER_KEY or position.cursor > words_in(position.block_index) {
                return .error(.invalid_state);
            }
            .chacha8(
                .{
                    key = position.key,
                    block_index = position.block_index,
                    cursor = position.cursor,
                    words = chacha8_block(position.key, position.block_index),
                },
            )
        };
        case .nyangine(position): { .nyangine(position) };
    };
    generator.seed = state.seed;
    generator.draws = state.draws;
    generator.source = source;
};

/// Shows this generator in `context.live` until `unlist`, its draws counted there once a block. A copy made of it
/// meanwhile counts under the same entry.
pub const Generator.list := fn(generator: *mut Generator, site: meta.Location = meta.caller()) {
    generator.unlist();
    generator.object = context.live.open(&RANDOM, generator.name, site);
    context.live.set(generator.object, DRAWS, generator.draws);
};

pub const Generator.unlist := fn(generator: *mut Generator) {
    context.live.close(generator.object);
    generator.object = .{};
};

/// `loot seed 0x00000000000004d2, 31 draws`, and all 64 digits of a seed longer than one word, the last word first.
pub const Generator.format := fn(
    generator: *Generator,
    out: *mut io.Writer,
    options: text.Options,
) -> Result(void, error.Error) {
    _ = options;
    let seed := generator.seed;
    out.write(generator.name)!;
    switch generator.source {
        case .chacha8(_): {
            out.write(f" seed {Seed.{ words = seed }}")!;
        };
        case .nyangine(_): {
            out.write(f" nyangine seed 0x{seed[0]:0>16x}{seed[1]:0>16x}{seed[2]:0>16x}{seed[3]:0>16x}")!;
        };
    }
    out.write(f", {generator.draws} draws")!;
};

// DRAWS

/// Every value of an unsigned type, equally likely, the high bits of one word, or of two for a `u128`.
pub const Generator.next := fn(generator: *mut Generator, T: type) -> T
requires T: Unsigned
{
    if T.bits == 128 {
        let high := u128.(generator.word());
        return convert.exact(T, (high << 64) | generator.word());
    } else {
        return convert.exact(T, generator.word() >> (64 - convert.exact(u64, T.bits)));
    }
};

const Generator.count := fn(generator: *mut Generator, words: u64) {
    generator.draws = math.add_saturate(generator.draws, words);
};

const Generator.word := fn(generator: *mut Generator) -> u64 {
    generator.count(1);
    return switch &mut generator.source {
        case .chacha8(source): {
            if source.cursor >= words_in(source.block_index) {
                if source.cursor == WORDS_UNFILLED {
                    source.fill();
                } else {
                    source.advance();
                    context.live.set(generator.object, DRAWS, generator.draws);
                }
            }
            let word := source.words[source.cursor];
            source.cursor += 1;
            word
        };
        case .nyangine(source): { source.next() };
    };
};

/// Little-endian words, the last one cut where `bytes` ends.
pub const Generator.fill := fn(generator: *mut Generator, bytes: Slice(*mut u8)) {
    let word_count := bytes.count / 8;
    let whole_count := word_count * 8;
    if let .nyangine(source) := &mut generator.source {
        for index in 0 .. word_count {
            let word := source.next();
            storage.copy(bytes[index * 8 .. index * 8 + 8], meta.bytes(&word));
        }
        for index in whole_count .. bytes.count {
            bytes[index] = source.byte();
        }
        generator.count(math.div_ceil(bytes.count, 8));
        return;
    }
    // Every word is eight bytes at once, low first on every target, R-012, and only the last may be cut.
    for index in 0 .. word_count {
        let word := generator.word();
        storage.copy(bytes[index * 8 .. index * 8 + 8], meta.bytes(&word));
    }
    if whole_count < bytes.count {
        let word := generator.word();
        for index in whole_count .. bytes.count {
            bytes[index] = convert.truncate(u8, word >> ((index - whole_count) * 8));
        }
    }
};

/// Every whole number in `0 .. count`, equally likely.
pub const Generator.below := fn(generator: *mut Generator, count: $T) -> T
requires T: Integer and count > T.zero
{
    return convert.exact(T, generator.up_to(convert.exact(u128, count) - 1));
};

/// In `0 ..= last`, from one word where `last` fits it and from two past that.
const Generator.up_to := fn(generator: *mut Generator, last: u128) -> u128 {
    if last < u64.maximum {
        return generator.below_word(convert.exact(u64, last) + 1);
    }
    if last == u64.maximum {
        return generator.word();
    }
    // As many bits as `last` has, drawn again while they are past it: at worst every second time.
    let mask := u128.maximum >> bits.leading_zeros(last);
    loop limit none {
        let drawn := generator.next(u128) & mask;
        if drawn <= last {
            return drawn;
        }
    }
};

const Generator.below_word := fn(generator: *mut Generator, count: u64) -> u64
requires count > 0
{
    if let .nyangine(source) := &mut generator.source {
        generator.count(1);
        return source.below(count);
    }
    if (count & (count - 1)) == 0 {
        return generator.word() & (count - 1);
    }
    // Lemire's method: the high half of a product is the draw, and the few low halves that would favour some draw over
    // another are drawn again.
    let mut product := u128.(generator.word()) * count;
    if convert.truncate(u64, product) < count {
        let refused := (0 -% count) % count;
        while convert.truncate(u64, product) < refused limit none {
            product = u128.(generator.word()) * count;
        }
    }
    return convert.truncate(u64, product >> 64);
};

/// Every whole number from the start up to, and not including, the end, equally likely.
pub const Generator.range := fn(generator: *mut Generator, range: Range($T)) -> T
requires T: Integer and range.start < range.end
{
    // Modulo 2^128 every integer type has its distances, a signed one below zero too.
    let first := convert.truncate(u128, range.start);
    let count := convert.truncate(u128, range.end) -% first;
    return convert.truncate(T, first +% generator.up_to(count - 1));
};

/// Every whole number of the range, both ends in it.
pub const Generator.range := fn(generator: *mut Generator, range: RangeInclusive($T)) -> T
requires T: Integer and range.start <= range.end
{
    let first := convert.truncate(u128, range.start);
    let last := convert.truncate(u128, range.end) -% first;
    return convert.truncate(T, first +% generator.up_to(last));
};

/// From the start up to, and not including, the end.
pub const Generator.range := fn(generator: *mut Generator, range: Range($T)) -> T
requires T: Float and range.start < range.end and math.is_finite(range.end - range.start)
{
    // Rounding may carry a draw onto the end, at worst every second one, between neighbouring floats.
    loop limit iterations 256 {
        let value := math.lerp(range.start, range.end, generator.unit(T));
        if value < range.end {
            return value;
        }
    }
};

/// From the start to the end, which rounding may reach.
pub const Generator.range := fn(generator: *mut Generator, range: RangeInclusive($T)) -> T
requires T: Float and range.start <= range.end and math.is_finite(range.end - range.start)
{
    return math.lerp(range.start, range.end, generator.unit(T));
};

/// In [0, 1), a multiple of 2^-24 for `f32` and of 2^-53 for `f64`. A `Nyangine` draws 1 too, as the C does.
pub const Generator.unit := fn(generator: *mut Generator, T: type) -> T
requires T: Float
{
    if let .nyangine(source) := &mut generator.source {
        generator.count(1);
        return convert.round_nearest(T, source.closed());
    }
    // The bits Go keeps: 24 of the high half, or 53 of the whole word.
    if meta.size_of(T) == 4 {
        return convert.exact(T, (generator.word() >> 32) & 0xFFFFFF) * 0x1p-24;
    } else {
        return convert.exact(T, generator.word() & 0x1FFFFFFFFFFFFF) * 0x1p-53;
    }
};

/// Every order equally likely.
pub const Generator.shuffle := fn(generator: *mut Generator, items: Slice(*mut $T)) {
    if let .nyangine(source) := &mut generator.source {
        generator.count(math.subtract_saturate(items.count, 1));
        source.shuffle(items);
        return;
    }
    for done in 1 .. items.count {
        let last := items.count - done;
        slice.swap(items, last, generator.below_word(last + 1));
    }
};

/// True in `probability` of all draws.
pub const Generator.chance := fn(generator: *mut Generator, probability: f64) -> b8
requires probability >= 0.0 and probability <= 1.0
{
    return generator.unit(f64) < probability;
};

/// `base` longer or shorter by up to `share` of itself: the wait before the next try, so that many waiters part.
pub const Generator.jittered := fn(generator: *mut Generator, base: $T, share: T) -> T
requires T: Float and share >= T.zero and share <= T.one
{
    return base * (T.one + share * generator.range(-T.one ..= T.one));
};

pub const WeightError := union {
    /// No weights, or none above zero.
    empty;
    /// The first weight that is negative, infinite or a NaN.
    invalid: struct { index: u64; weight: f64; };
    /// Finite weights whose sum is not.
    overflow;
};

/// An index in proportion to its weight, from one draw of `unit(f64)` whatever `T` is, and summed as `f64`: the sum of
/// a million `f32` weights would favour some of them by several percent. A weight of zero is never drawn.
pub const Generator.pick_weighted := fn(generator: *mut Generator, weights: Slice(*$T)) -> Result(u64, WeightError)
requires T: Float
{
    let total := weights_total(weights)!;

    // The last weight above zero stands for a draw that rounding put on the total.
    let drawn := generator.unit(f64) * total;
    let mut reached: f64 = 0.0;
    let mut picked: u64 = 0;
    for index in 0 .. weights.count {
        if weights[index] > T.zero {
            picked = index;
            reached += weights[index];
            if drawn < reached {
                break;
            }
        }
    }
    return .value(picked);
};

/// The sum of `weights`, floats, as `f64`, each of them checked.
const weights_total := fn(weights: Slice(*$T)) -> Result(f64, WeightError) {
    let mut total: f64 = 0.0;
    for index in 0 .. weights.count {
        let weight := weights[index];
        if not (weight >= T.zero and math.is_finite(weight)) {
            return .error(.invalid(.{ index, weight }));
        }
        total += weight;
    }
    if total <= 0.0 {
        return .error(.empty);
    }
    if not math.is_finite(total) {
        return .error(.overflow);
    }
    return .value(total);
};

pub const WeightedTableError := union {
    weights: WeightError;
    out_of_memory;
};

/// Weights that were checked once, with the sum up to each, for a table that is drawn from many times: a draw is one
/// `unit(f64)` and a search in the sums, as `pick_weighted` makes of the same weights, and it gives the same index.
pub const WeightedTable := struct {
    /// For each index, the sum of its weight and every weight before it.
    sums: Slice(*f64);
    total: f64;
    /// The last weight above zero, for a draw that rounding put on the total.
    last: u64;
};

/// The table holds `weights.count` numbers in `memory`; `weights` itself is not kept.
pub const WeightedTable.create := fn(
    memory: *mut arena.Arena,
    weights: Slice(*$T),
    site: meta.Location = meta.caller(),
) -> Result(WeightedTable, WeightedTableError)
requires T: Float
{
    let total := switch weights_total(weights) {
        case .value(summed): { summed };
        case .error(invalid): { return .error(.weights(invalid)); };
    };
    let sums := switch memory.push_uninitialized(f64, weights.count, site) {
        case .value(pushed): { pushed };
        case .error(.out_of_memory): { return .error(.out_of_memory); };
    };
    let mut reached: f64 = 0.0;
    let mut last: u64 = 0;
    for index in 0 .. weights.count {
        if weights[index] > T.zero {
            last = index;
            reached += weights[index];
        }
        sums[index] = reached;
    }
    return .value(.{ sums, total, last });
};

/// An index in proportion to its weight, as `pick_weighted` draws it, in the time of a binary search.
pub const Generator.pick := fn(generator: *mut Generator, table: *WeightedTable) -> u64 {
    let drawn := generator.unit(f64) * table.total;
    // The first index whose sum is past the draw: a weight of zero repeats the sum before it, so it is never that one.
    let mut low: u64 = 0;
    let mut high := table.sums.count;
    while low < high limit iterations 64 {
        let middle := low + (high - low) / 2;
        if table.sums[middle] > drawn {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    return if low < table.sums.count { low } else { table.last };
};

// DISTRIBUTIONS

pub const Distribution := union {
    uniform: struct { minimum: f64; maximum: f64; };
    normal: struct { mean: f64; deviation: f64; };
    /// The wait between events that come `1 / mean` times per unit.
    exponential: struct { mean: f64; };
    /// How many events come in a unit where `mean` come on average.
    poisson: struct { mean: f64; };
    /// How many of `count` tries succeed.
    binomial: struct { count: u64; probability: f64; };
    /// How many tries it takes to succeed once.
    geometric: struct { probability: f64; };
};

pub const DistributionError := union {
    not_finite;
    /// A uniform one whose minimum is above its maximum.
    inverted;
    /// A deviation or a mean that is zero or below.
    not_positive;
    /// A probability outside [0, 1], or of 0 where success must come.
    not_a_probability;
};

/// Whether `sample` can draw from it. One read from a file is checked with this first; `sample` traps on the rest.
pub const Distribution.check := fn(distribution: Distribution) -> Result(void, DistributionError) {
    switch distribution {
        case .uniform(range): {
            if not math.is_finite(range.maximum - range.minimum) {
                return .error(.not_finite);
            }
            if range.minimum > range.maximum {
                return .error(.inverted);
            }
        };
        case .normal(bell): {
            if not math.is_finite(bell.mean) or not math.is_finite(bell.deviation) {
                return .error(.not_finite);
            }
            if bell.deviation <= 0.0 {
                return .error(.not_positive);
            }
        };
        case .exponential(waiting): { mean_check(waiting.mean)!; };
        case .poisson(events): { mean_check(events.mean)!; };
        case .binomial(tries): {
            if not (tries.probability >= 0.0 and tries.probability <= 1.0) {
                return .error(.not_a_probability);
            }
        };
        case .geometric(tries): {
            if not (tries.probability > 0.0 and tries.probability <= 1.0) {
                return .error(.not_a_probability);
            }
        };
    }
};

const mean_check := fn(mean: f64) -> Result(void, DistributionError) {
    if not math.is_finite(mean) {
        return .error(.not_finite);
    }
    if mean <= 0.0 {
        return .error(.not_positive);
    }
};

/// One draw, of as many words as the distribution takes: a few on average, however large its counts are. Only a
/// `Nyangine` takes one for each try of a binomial, as the C does, up to 65,536 of them. Counts come as whole numbers.
pub const Generator.sample := fn(generator: *mut Generator, distribution: Distribution) -> f64
requires distribution.check() is .value
{
    return switch distribution {
        case .uniform(range): { range.minimum + generator.closed() * (range.maximum - range.minimum) };
        // Box and Muller's, whose second draw is not kept: a kept one would be state no seed shows.
        case .normal(bell): {
            let radius := math.sqrt(-2.0 * math.ln(generator.open()));
            radius * math.cos(math.tau * generator.closed()) * bell.deviation + bell.mean
        };
        case .exponential(waiting): {
            let wait := -math.ln(1.0 - generator.open());
            let rate := 1.0 / waiting.mean;
            // The rate is the C's way, and infinite for a mean next to zero.
            if math.is_finite(rate) { wait / rate } else { wait * waiting.mean }
        };
        case .poisson(events): { generator.poisson(events.mean) };
        case .binomial(tries): { generator.binomial(tries.count, tries.probability) };
        case .geometric(tries): { generator.tries_until(tries.probability) };
    };
};

/// In [0, 1].
const Generator.closed := fn(generator: *mut Generator) -> f64 {
    if let .nyangine(source) := &mut generator.source {
        generator.count(1);
        return source.closed();
    }
    return convert.round_nearest(f64, generator.word()) * 0x1p-64;
};

/// In (0, 1), for a logarithm.
const Generator.open := fn(generator: *mut Generator) -> f64 {
    if let .nyangine(source) := &mut generator.source {
        generator.count(1);
        return source.open();
    }
    return (convert.exact(f64, generator.word() >> 12) + 0.5) * 0x1p-52;
};

const Generator.poisson := fn(generator: *mut Generator, mean: f64) -> f64 {
    if mean >= POISSON_REJECTION_FROM {
        return generator.poisson_rejected(mean);
    }
    let threshold := math.exp(-mean);
    let mut product := generator.closed();
    let mut events: u64 = 0;
    while product > threshold limit none {
        events += 1;
        product *= generator.closed();
    }
    return convert.round_nearest(f64, events);
};

/// Hoermann's PTRS and its constants, "The transformed rejection method for generating Poisson random variables", 1993.
const Generator.poisson_rejected := fn(generator: *mut Generator, mean: f64) -> f64 {
    let b := 0.931 + 2.53 * math.sqrt(mean);
    let a := -0.059 + 0.02483 * b;
    let alpha_inverse := 1.1239 + 1.1328 / (b - 3.4);
    let quick_below := 0.9277 - 3.6224 / (b - 2.0);
    loop limit none {
        let u := generator.open() - 0.5;
        let v := generator.open();
        let edge := 0.5 - math.abs(u);
        let events := math.floor((2.0 * a / edge + b) * u + mean + 0.43);
        if edge >= 0.07 and v <= quick_below {
            return events;
        }
        if events < 0.0 or (edge < 0.013 and v > edge) {
            continue;
        }
        let drawn := math.ln(v) + math.ln(alpha_inverse) - math.ln(a / (edge * edge) + b);
        if drawn <= poisson_ln(events, mean) {
            return events;
        }
    }
};

/// How many tries, each a success with `probability`, it takes to succeed once.
const Generator.tries_until := fn(generator: *mut Generator, probability: f64) -> f64 {
    let failures_ln := math.ln(1.0 - generator.open());
    if probability >= 1.0 {
        return 1.0;
    }
    // Finite even for a probability whose inverse is not.
    return math.min(math.floor(failures_ln / math.log1p(-probability)) + 1.0, f64.maximum);
};

const Generator.binomial := fn(generator: *mut Generator, count: u64, probability: f64) -> f64 {
    if count <= NYANGINE_TRIES_MAX and generator.source is .nyangine(_) {
        let mut successes: u64 = 0;
        for _ in 0 .. count {
            successes += if generator.closed() < probability { 1 } else { 0 };
        }
        return convert.round_nearest(f64, successes);
    }
    // Both methods want the rarer outcome.
    let is_success_rarer := probability <= 0.5;
    let rarer := if is_success_rarer { probability } else { 1.0 - probability };
    // The largest `f64` that is not past the count, so that no draw is.
    let nearest := convert.round_nearest(f64, count);
    let is_past := convert.exact(u128, nearest) > u128.(count);
    let tries := if is_past { convert.from_bits(f64, convert.bits(nearest) - 1) } else { nearest };
    let drawn := if tries * rarer < BINOMIAL_REJECTION_FROM {
        generator.binomial_waited(tries, rarer)
    } else {
        generator.binomial_rejected(tries, rarer)
    };
    return if is_success_rarer { drawn } else { tries - drawn };
};

/// From one success to the next until the tries are used up: one draw more than there are successes.
const Generator.binomial_waited := fn(generator: *mut Generator, tries: f64, probability: f64) -> f64 {
    let mut successes: f64 = 0.0;
    let mut reached := generator.tries_until(probability);
    while reached <= tries limit none {
        successes += 1.0;
        reached += generator.tries_until(probability);
    }
    return successes;
};

/// Hoermann's BTRS and its constants, "The generation of binomial random variates", 1993, for a probability up to 1/2.
const Generator.binomial_rejected := fn(generator: *mut Generator, tries: f64, probability: f64) -> f64 {
    let deviation := math.sqrt(tries * probability * (1.0 - probability));
    let b := 1.15 + 2.53 * deviation;
    let a := -0.0873 + 0.0248 * b + 0.01 * probability;
    let center := tries * probability + 0.5;
    let alpha := (2.83 + 5.1 / b) * deviation;
    let quick_below := 0.92 - 4.2 / b;
    let mode_ln := binomial_ln(math.floor((tries + 1.0) * probability), tries, probability);
    loop limit none {
        let u := generator.open() - 0.5;
        let v := generator.open();
        let edge := 0.5 - math.abs(u);
        let successes := math.floor((2.0 * a / edge + b) * u + center);
        if edge >= 0.07 and v <= quick_below {
            return successes;
        }
        // Asked for what holds: on the very edge the count is no number.
        if not (successes >= 0.0 and successes <= tries) {
            continue;
        }
        let drawn := math.ln(v) + math.ln(alpha) - math.ln(a / (edge * edge) + b);
        if drawn <= binomial_ln(successes, tries, probability) - mode_ln {
            return successes;
        }
    }
};

// The logarithm of a chance, by Loader's "Fast and accurate computation of binomial probabilities", 2000. Written out
// with `ln_gamma` its terms grow with the count and leave nothing but rounding from about 1e16 on; these stay small.

const poisson_ln := fn(events: f64, mean: f64) -> f64 {
    if events == 0.0 {
        return -mean;
    }
    return -stirling_error(events) - deviance(events, mean) - HALF_LN_TAU - 0.5 * math.ln(events);
};

const binomial_ln := fn(successes: f64, tries: f64, probability: f64) -> f64 {
    let failures := tries - successes;
    if successes == 0.0 {
        return tries * math.log1p(-probability);
    }
    if failures == 0.0 {
        return tries * math.ln(probability);
    }
    return stirling_error(tries)
        - stirling_error(successes)
        - stirling_error(failures)
        - deviance(successes, tries * probability)
        - deviance(failures, tries * (1.0 - probability))
        - HALF_LN_TAU
        - 0.5 * math.ln(successes * (failures / tries));
};

/// What Stirling's formula leaves out of `ln(count!)`, for a count from 1 on.
const stirling_error := fn(count: f64) -> f64 {
    if count < 16.0 {
        return math.ln_gamma(count + 1.0) - (count + 0.5) * math.ln(count) + count - HALF_LN_TAU;
    }
    let square := count * count;
    return (1.0 / 12.0 - (1.0 / 360.0 - (1.0 / 1260.0 - 1.0 / 1680.0 / square) / square) / square) / count;
};

/// `count * ln(count / mean) + mean - count`, by a series near the mean, where those cancel.
const deviance := fn(count: f64, mean: f64) -> f64 {
    let apart := count - mean;
    if math.abs(apart) >= 0.1 * (count + mean) {
        return count * math.ln(count / mean) + mean - count;
    }
    let share := apart / (count + mean);
    let mut total := apart * share;
    let mut power := 2.0 * share * count;
    // Each term is under a hundredth of the last.
    for order in 1 .. 16 {
        power *= share * share;
        total += power / convert.round_nearest(f64, 2 * order + 1);
    }
    return total;
};

// WITHOUT A GENERATOR IN HAND

/// `context.random`'s draw from a range, `random.within(4..=12)`.
pub const within := fn(range: Range($T)) -> T
requires T: Integer
{
    return context.random.range(range);
};

pub const within := fn(range: Range($T)) -> T
requires T: Float
{
    return context.random.range(range);
};

pub const within := fn(range: RangeInclusive($T)) -> T
requires T: Integer
{
    return context.random.range(range);
};

pub const within := fn(range: RangeInclusive($T)) -> T
requires T: Float
{
    return context.random.range(range);
};

/// The draw number `index` of `seed`, without a generator: each depends on its index alone, so one more draw moves no
/// other. For a fixture, a fault table, a value per entity. splitmix64, with Steele, Lea and Flood's constants.
pub const draw := fn(seed: u64, index: u64) -> u64 {
    let mut word := seed +% (index +% 1) *% 0x9E3779B97F4A7C15;
    word = (word ^ (word >> 30)) *% 0xBF58476D1CE4E5B9;
    word = (word ^ (word >> 27)) *% 0x94D049BB133111EB;
    return word ^ (word >> 31);
};

// CHACHA8

const words_in := fn(block_index: u32) -> u64 {
    return if block_index == BLOCKS_PER_KEY - 1 { LAST_BLOCK_WORDS } else { BLOCK_WORDS };
};

/// Makes the block that `words` is to hold, for a generator that has drawn nothing.
const ChaCha8.fill := fn(source: *mut ChaCha8) {
    source.words = chacha8_block(source.key, source.block_index);
    source.cursor = 0;
};

const ChaCha8.advance := fn(source: *mut ChaCha8) {
    let is_key_spent := source.block_index + 1 == BLOCKS_PER_KEY;
    let block_index: u32 = if is_key_spent { 0 } else { source.block_index + 1 };
    let mut key := source.key;
    if is_key_spent {
        for index in 0 .. KEY_WORDS {
            key[index] = source.words[LAST_BLOCK_WORDS + index];
        }
    }
    // One statement, since the clause is checked after each and an index past the last block breaks it.
    *source = .{ key, block_index, words = chacha8_block(key, block_index) };
};

/// Four ChaCha8 blocks side by side, a lane each, with the counters `4 * block` to `4 * block + 3`. As the reference
/// has it, only the rows that held the key are added to it at the end; the others hold nothing secret.
///
/// The last three rows are the nonce, zero in every block that is drawn from. The block a child's seed comes from holds
/// a mark and the child's key there, so no draw ever shows it.
const chacha8_block := fn(key: u64[KEY_WORDS], index: u32, child: ?u64 = .none) -> u64[BLOCK_WORDS] {
    let first := u32x4.{ 0, 1, 2, 3 };
    // Every row is written below, so none is cleared first.
    let mut rows := meta.unwritten(u32x4[16]);
    for word in u64.(0) .. 4 {
        rows[word] = lanes_of(CHACHA_CONSTANTS[word]);
        rows[4 + 2 * word] = lanes_of(convert.truncate(u32, key[word]));
        rows[5 + 2 * word] = lanes_of(convert.truncate(u32, key[word] >> 32));
    }
    rows[12] = first + index * 4;
    if let .some(child_key) := child {
        rows[13] = lanes_of(1);
        rows[14] = lanes_of(convert.truncate(u32, child_key));
        rows[15] = lanes_of(convert.truncate(u32, child_key >> 32));
    } else {
        rows[13] = lanes_of(0);
        rows[14] = lanes_of(0);
        rows[15] = lanes_of(0);
    }
    let start := rows;

    // The rows of each quarter round are constants, so that every one stays in a register.
    for _ in 0 .. 4 {
        quarter_round(&mut rows, 0, 4, 8, 12);
        quarter_round(&mut rows, 1, 5, 9, 13);
        quarter_round(&mut rows, 2, 6, 10, 14);
        quarter_round(&mut rows, 3, 7, 11, 15);
        quarter_round(&mut rows, 0, 5, 10, 15);
        quarter_round(&mut rows, 1, 6, 11, 12);
        quarter_round(&mut rows, 2, 7, 8, 13);
        quarter_round(&mut rows, 3, 4, 9, 14);
    }

    let mut words := meta.unwritten(u64[BLOCK_WORDS]);
    for place in u64.(0) .. 16 {
        let row := if 4 <= place and place < 12 { rows[place] +% start[place] } else { rows[place] };
        words[2 * place] = u64.(row.x) | (u64.(row.y) << 32);
        words[2 * place + 1] = u64.(row.z) | (u64.(row.w) << 32);
    }
    return words;
};

const lanes_of := fn(value: u32) -> u32x4 {
    return .{ value, value, value, value };
};

const quarter_round := fn(rows: *mut u32x4[16], $a: u64, $b: u64, $c: u64, $d: u64) {
    rows[a] = rows[a] +% rows[b];
    rows[d] = rotated_left(rows[d] ^ rows[a], 16);
    rows[c] = rows[c] +% rows[d];
    rows[b] = rotated_left(rows[b] ^ rows[c], 12);
    rows[a] = rows[a] +% rows[b];
    rows[d] = rotated_left(rows[d] ^ rows[a], 8);
    rows[c] = rows[c] +% rows[d];
    rows[b] = rotated_left(rows[b] ^ rows[c], 7);
};

const rotated_left := fn(lanes: u32x4, count: u32) -> u32x4 {
    return (lanes << count) | (lanes >> (32 - count));
};
