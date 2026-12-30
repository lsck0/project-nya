//! QR codes, ISO/IEC 18004: text or bytes in, a square of dark and light modules out, drawn however a program draws
//! squares.
//!
//! A code takes the smallest version that holds the data at the asked correction and the mask the standard's penalty
//! rules pick, so one input always gives one code. Everything is written in byte mode, since what codes carry here is a
//! link or a key, which the numeric and alphanumeric modes cannot hold.
scope qr;

const convert := scope "std/convert";
const math := scope "std/math";

pub const VERSION_MAX := 40;

/// Modules on a side of the largest code.
pub const SIZE_MAX := 17 + 4 * VERSION_MAX;

/// Light modules a reader needs around the code on every side. They are the drawer's to leave.
pub const QUIET_ZONE := 4;

/// The most bytes one code carries, at `.low` correction.
pub const DATA_BYTES_MAX := 2953;

const MODULES_MAX := SIZE_MAX * SIZE_MAX;
const CODEWORDS_MAX := 3706;
const BLOCK_CORRECTION_MAX := 30;
const ALIGNMENTS_MAX := 7;

const MODE_BYTE: u32 = 0x4;
const PADDING: u8[2] = .{ 0xEC, 0x11 };

// The generator polynomials of GF(256) and of the format and the version code.
const FIELD_POLYNOMIAL: u32 = 0x11D;
const FORMAT_POLYNOMIAL: u32 = 0x537;
const FORMAT_MASK: u32 = 0x5412;
const VERSION_POLYNOMIAL: u32 = 0x1F25;

// The weights of the mask's penalty: runs, two by two blocks, finder lookalikes and the balance of dark and light.
const PENALTY_RUN: u32 = 3;
const PENALTY_BLOCK: u32 = 3;
const PENALTY_FINDER: u32 = 40;
const PENALTY_BALANCE: u32 = 10;

/// How much of a code may be lost while it still reads, about 7, 15, 25 and 30 percent.
pub const Correction := enum u8 {
    low;
    medium;
    quartile;
    high;
};

// The correction codewords of one block and the number of blocks, by correction, then for versions 1 to 20 and 21 to
// 40.
const BLOCK_CORRECTION: u8[4][2][20] = .{
    .{
        .{ 7, 10, 15, 20, 26, 18, 20, 24, 30, 18, 20, 24, 26, 30, 22, 24, 28, 30, 28, 28 },
        .{ 28, 28, 30, 30, 26, 28, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30 },
    },
    .{
        .{ 10, 16, 26, 18, 24, 16, 18, 22, 22, 26, 30, 22, 22, 24, 24, 28, 28, 26, 26, 26 },
        .{ 26, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28 },
    },
    .{
        .{ 13, 22, 18, 26, 18, 24, 18, 22, 20, 24, 28, 26, 24, 20, 30, 24, 28, 28, 26, 30 },
        .{ 28, 30, 30, 30, 30, 28, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30 },
    },
    .{
        .{ 17, 28, 22, 16, 22, 28, 26, 26, 24, 28, 24, 28, 22, 24, 24, 30, 28, 28, 26, 28 },
        .{ 30, 24, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30 },
    },
};

const BLOCK_COUNT: u8[4][2][20] = .{
    .{
        .{ 1, 1, 1, 1, 1, 2, 2, 2, 2, 4, 4, 4, 4, 4, 6, 6, 6, 6, 7, 8 },
        .{ 8, 9, 9, 10, 12, 12, 12, 13, 14, 15, 16, 17, 18, 19, 19, 20, 21, 22, 24, 25 },
    },
    .{
        .{ 1, 1, 1, 2, 2, 4, 4, 4, 5, 5, 5, 8, 9, 9, 10, 10, 11, 13, 14, 16 },
        .{ 17, 17, 18, 20, 21, 23, 25, 26, 28, 29, 31, 33, 35, 37, 38, 40, 43, 45, 47, 49 },
    },
    .{
        .{ 1, 1, 2, 2, 4, 4, 6, 6, 8, 8, 8, 10, 12, 16, 12, 17, 16, 18, 21, 20 },
        .{ 23, 23, 25, 27, 29, 34, 34, 35, 38, 40, 43, 45, 48, 51, 53, 56, 59, 62, 65, 68 },
    },
    .{
        .{ 1, 1, 2, 4, 4, 4, 5, 6, 8, 8, 11, 11, 16, 16, 18, 16, 19, 21, 25, 25 },
        .{ 25, 34, 30, 32, 35, 37, 40, 42, 45, 48, 51, 54, 57, 60, 63, 66, 70, 74, 77, 81 },
    },
};

const table_read := fn(table: *u8[4][2][20], version: u32, correction: Correction) -> u32 {
    return table[correction.index()][(version - 1) / 20][(version - 1) % 20];
};

const Correction.index := fn(correction: Correction) -> u64 {
    return switch correction {
        case .low: { 0 };
        case .medium: { 1 };
        case .quartile: { 2 };
        case .high: { 3 };
    };
};

/// The two bits the format code names a correction with, which are not in its order.
const Correction.format_bits := fn(correction: Correction) -> u32 {
    return switch correction {
        case .low: { 1 };
        case .medium: { 0 };
        case .quartile: { 3 };
        case .high: { 2 };
    };
};

pub const Code := struct {
    /// 1 to `VERSION_MAX`.
    version: u32;
    /// Modules on a side.
    size: u32;
    correction: Correction;
    mask: u32;
    /// Row by row, `size` to a row, `true` for dark.
    modules: b1[MODULES_MAX];
};

/// Whether the module at column `x` of row `y` is dark.
pub const Code.is_dark := fn(code: *Code, x: u32, y: u32) -> b8
requires x < code.size and y < code.size
{
    return code.modules[y * code.size + x];
};

pub const EncodeError := union {
    /// The data's size and the most a code holds at the asked correction.
    too_long: struct { bytes: u64; bytes_max: u64; };
};

pub const encode := fn(data: Slice(*u8), correction: Correction) -> Result(Code, EncodeError) {
    for version in u32.(1) ..= VERSION_MAX {
        // The mode takes four bits.
        let needed_bits := 4 + count_bits(version) + data.count * 8;
        if needed_bits <= u64.(data_codewords(version, correction)) * 8 {
            return build(data, version, correction);
        }
    }
    let bits_max := u64.(data_codewords(VERSION_MAX, correction)) * 8 - 4 - count_bits(VERSION_MAX);
    return .error(.too_long(.{ bytes = data.count, bytes_max = bits_max / 8 }));
};

pub const encode := fn(data: String, correction: Correction) -> Result(Code, EncodeError) {
    return encode(data.bytes(), correction);
};

/// The bits a version writes the byte count in.
const count_bits := fn(version: u32) -> u32 {
    return if version < 10 { 8 } else { 16 };
};

/// The codewords a version holds, data and correction together: every module no fixed pattern takes.
const raw_codewords := fn(version: u32) -> u32 {
    let mut modules := (16 * version + 128) * version + 64;
    if version >= 2 {
        let alignments := version / 7 + 2;
        modules -= (25 * alignments - 10) * alignments - 55;
    }
    if version >= 7 {
        modules -= 36;
    }
    return modules / 8;
};

const data_codewords := fn(version: u32, correction: Correction) -> u32 {
    let block_correction := table_read(&BLOCK_CORRECTION, version, correction);
    return raw_codewords(version) - block_correction * table_read(&BLOCK_COUNT, version, correction);
};

/// The powers of 2 in GF(256) and the logarithms to base 2, so a product is two lookups and a sum.
const FieldTables := struct {
    /// `exponent[i]` is 2^i, for `i` below 510: the sum of two logarithms needs no reduction.
    exponent: u8[510];
    /// `logarithm[x]` for `x` from 1 to 255, and 0 for the 0 that has none.
    logarithm: u8[256];
};

const FIELD := field_tables_make();

/// Compile time: the tables of GF(256) under `FIELD_POLYNOMIAL`.
const field_tables_make := fn() -> FieldTables {
    let mut exponent: u8[510] = .{};
    let mut logarithm: u8[256] = .{};
    let mut power: u32 = 1;
    for index in u64.(0) .. 255 {
        let slot: u64 = power;
        exponent[index] = convert.truncate(u8, power);
        exponent[index + 255] = convert.truncate(u8, power);
        logarithm[slot] = convert.truncate(u8, index);
        power <<= 1;
        if power >= 256 {
            power ^= FIELD_POLYNOMIAL;
        }
    }
    return .{ exponent, logarithm };
};

const field_multiply := fn(left: u8, right: u8) -> u8 {
    if left == 0 or right == 0 {
        return 0;
    }
    let left_at: u64 = left;
    let right_at: u64 = right;
    let sum: u64 = u64.(FIELD.logarithm[left_at]) + u64.(FIELD.logarithm[right_at]);
    return FIELD.exponent[sum];
};

/// The product of `x - 2^i` for every `i` below the slice's count, highest coefficient first, the leading 1 left out.
const generator_fill := fn(generator: Slice(*mut u8)) {
    for index in 0 .. generator.count {
        generator[index] = 0;
    }
    generator[generator.count - 1] = 1;
    let mut root: u8 = 1;
    for _ in 0 .. generator.count {
        for index in 0 .. generator.count {
            generator[index] = field_multiply(generator[index], root);
            if index + 1 < generator.count {
                generator[index] ^= generator[index + 1];
            }
        }
        root = field_multiply(root, 2);
    }
};

/// The remainder of `data` divided by `generator`, a block's correction codewords.
const remainder_fill := fn(remainder: Slice(*mut u8), data: Slice(*u8), generator: Slice(*u8))
requires remainder.count == generator.count
{
    for index in 0 .. remainder.count {
        remainder[index] = 0;
    }
    for at in 0 .. data.count {
        let factor := data[at] ^ remainder[0];
        for index in 0 .. remainder.count {
            let following: u8 = if index + 1 < remainder.count { remainder[index + 1] } else { 0 };
            remainder[index] = following ^ field_multiply(generator[index], factor);
        }
    }
};

/// The mode, the count and the data, padded to the version's data codewords.
const message_fill := fn(message: Slice(*mut u8), data: Slice(*u8), version: u32) {
    // The mode and the count end half a byte in, so every data byte stands across two codewords.
    let header := ((MODE_BYTE << count_bits(version)) | convert.truncate(u32, data.count)) << 4;
    let header_count: u64 = (count_bits(version) + 8) / 8;
    for index in 0 .. header_count {
        message[index] = convert.truncate(u8, header >> (8 * (header_count - 1 - index)));
    }
    let used := header_count + data.count;
    for index in 0 .. data.count {
        let at := header_count - 1 + index;
        message[at] |= data[index] >> 4;
        message[at + 1] = data[index] << 4;
    }
    // The four zero bits that end the message are the low half of its last byte.
    for index in used .. message.count {
        message[index] = PADDING[(index - used) % 2];
    }
};

/// The codewords in the order they are laid into the code: the message cut into blocks and written column by column,
/// then each block's correction the same way. The first blocks are one codeword shorter than the rest.
const codewords_fill := fn(codewords: Slice(*mut u8), data: Slice(*u8), version: u32, correction: Correction) {
    let data_count: u64 = data_codewords(version, correction);
    let mut message: u8[CODEWORDS_MAX] = .{};
    message_fill(message[..data_count], data, version);

    let block_count: u64 = table_read(&BLOCK_COUNT, version, correction);
    let correction_count: u64 = table_read(&BLOCK_CORRECTION, version, correction);
    let short_blocks := block_count - codewords.count % block_count;
    let short_count := codewords.count / block_count - correction_count;

    let mut generator: u8[BLOCK_CORRECTION_MAX] = .{};
    generator_fill(generator[..correction_count]);

    let mut remainder: u8[BLOCK_CORRECTION_MAX] = .{};
    let mut start: u64 = 0;
    for index in 0 .. block_count {
        let is_long := index >= short_blocks;
        let end := if is_long { start + short_count + 1 } else { start + short_count };
        for column in 0 .. short_count {
            codewords[column * block_count + index] = message[start + column];
        }
        if is_long {
            codewords[short_count * block_count + index - short_blocks] = message[end - 1];
        }
        remainder_fill(remainder[..correction_count], message[start .. end], generator[..correction_count]);
        for column in 0 .. correction_count {
            codewords[data_count + column * block_count + index] = remainder[column];
        }
        start = end;
    }
};

/// The code being drawn. `fixed` marks the modules of the patterns, which carry no codeword and which no mask touches.
const Canvas := struct {
    size: u32;
    modules: b1[MODULES_MAX] = .{};
    fixed: b1[MODULES_MAX] = .{};
};

const Canvas.is_dark := fn(canvas: *Canvas, x: u32, y: u32) -> b8 {
    return canvas.modules[y * canvas.size + x];
};

const Canvas.fix := fn(canvas: *mut Canvas, x: u32, y: u32, dark: b8) {
    canvas.modules[y * canvas.size + x] = dark;
    canvas.fixed[y * canvas.size + x] = true;
};

/// A filled square of `2 * radius + 1` modules, without what lies outside the code.
const Canvas.square_fix := fn(canvas: *mut Canvas, center_x: u32, center_y: u32, radius: u32, dark: b8) {
    for y in math.subtract_saturate(center_y, radius) .. math.min(canvas.size, center_y + radius + 1) {
        for x in math.subtract_saturate(center_x, radius) .. math.min(canvas.size, center_x + radius + 1) {
            canvas.fix(x, y, dark);
        }
    }
};

/// One of the three corner patterns and the light border around it.
const Canvas.finder_fix := fn(canvas: *mut Canvas, center_x: u32, center_y: u32) {
    canvas.square_fix(center_x, center_y, 4, false);
    canvas.square_fix(center_x, center_y, 3, true);
    canvas.square_fix(center_x, center_y, 2, false);
    canvas.square_fix(center_x, center_y, 1, true);
};

const Canvas.alignment_fix := fn(canvas: *mut Canvas, center_x: u32, center_y: u32) {
    canvas.square_fix(center_x, center_y, 2, true);
    canvas.square_fix(center_x, center_y, 1, false);
    canvas.fix(center_x, center_y, true);
};

const bit_is_set := fn(bits: u32, index: u32) -> b8 {
    return ((bits >> index) & 1) != 0;
};

/// `value` followed by the `bit_count` bits of its remainder by `polynomial`, itself of `bit_count + 1` bits.
const check_bits_append := fn(value: u32, bit_count: u32, polynomial: u32) -> u32 {
    let mut remainder := value;
    for _ in 0 .. bit_count {
        remainder = (remainder << 1) ^ ((remainder >> (bit_count - 1)) * polynomial);
    }
    return (value << bit_count) | remainder;
};

/// The correction and the mask, written twice.
const Canvas.format_fix := fn(canvas: *mut Canvas, correction: Correction, mask: u32) {
    let bits := check_bits_append((correction.format_bits() << 3) | mask, 10, FORMAT_POLYNOMIAL) ^ FORMAT_MASK;
    let size := canvas.size;

    // Around the top left finder, stepping over the timing patterns in row and column 6.
    for index in u32.(0) .. 6 {
        canvas.fix(8, index, bit_is_set(bits, index));
    }
    canvas.fix(8, 7, bit_is_set(bits, 6));
    canvas.fix(8, 8, bit_is_set(bits, 7));
    canvas.fix(7, 8, bit_is_set(bits, 8));
    for index in u32.(9) .. 15 {
        canvas.fix(14 - index, 8, bit_is_set(bits, index));
    }

    // Split between the other two finders, beside the one module that is always dark.
    for index in u32.(0) .. 8 {
        canvas.fix(size - 1 - index, 8, bit_is_set(bits, index));
    }
    for index in u32.(8) .. 15 {
        canvas.fix(8, size - 15 + index, bit_is_set(bits, index));
    }
    canvas.fix(8, size - 8, true);
};

/// The version, written twice from version 7 on.
const Canvas.version_fix := fn(canvas: *mut Canvas, version: u32) {
    if version < 7 {
        return;
    }
    let bits := check_bits_append(version, 12, VERSION_POLYNOMIAL);
    for index in u32.(0) .. 18 {
        let far := canvas.size - 11 + index % 3;
        let near := index / 3;
        canvas.fix(far, near, bit_is_set(bits, index));
        canvas.fix(near, far, bit_is_set(bits, index));
    }
};

const Canvas.patterns_fix := fn(canvas: *mut Canvas, version: u32, correction: Correction) {
    let size := canvas.size;
    for index in 0 .. size {
        canvas.fix(6, index, index % 2 == 0);
        canvas.fix(index, 6, index % 2 == 0);
    }
    canvas.finder_fix(3, 3);
    canvas.finder_fix(size - 4, 3);
    canvas.finder_fix(3, size - 4);

    // A grid on row and column 6 and then evenly spaced back from the far edge, without the finders' corners.
    if version >= 2 {
        let count := version / 7 + 2;
        let step := (version * 8 + count * 3 + 5) / (count * 4 - 4) * 2;
        let mut centers: u32[ALIGNMENTS_MAX] = .{};
        centers[0] = 6;
        for index in 1 .. count {
            centers[index] = size - 7 - (count - 1 - index) * step;
        }
        for row in 0 .. count {
            for column in 0 .. count {
                let is_finder := (row == 0 and (column == 0 or column == count - 1))
                    or (row == count - 1 and column == 0);
                if not is_finder {
                    canvas.alignment_fix(centers[column], centers[row]);
                }
            }
        }
    }

    // Any mask holds the format's place until the real one is chosen.
    canvas.format_fix(correction, 0);
    canvas.version_fix(version);
};

/// Lays the codewords, most significant bit first, two columns at a time from the right, up and down in turn. Modules
/// left over stay light.
const Canvas.codewords_draw := fn(canvas: *mut Canvas, codewords: Slice(*u8)) {
    let size := canvas.size;
    let mut bit: u64 = 0;
    for pair in 0 .. (size - 1) / 2 {
        let beside := size - 1 - 2 * pair;
        // The vertical timing pattern in column 6 is stepped over.
        let right := if beside <= 6 { beside - 1 } else { beside };
        let is_upward := ((right + 1) & 2) == 0;
        for step in 0 .. size {
            let y := if is_upward { size - 1 - step } else { step };
            for x_back in u32.(0) .. 2 {
                let at := y * size + right - x_back;
                if not canvas.fixed[at] and bit < codewords.count * 8 {
                    canvas.modules[at] = ((codewords[bit / 8] >> (7 - bit % 8)) & 1) != 0;
                    bit += 1;
                }
            }
        }
    }
    assert bit == codewords.count * 8;
};

const mask_is_dark := fn(mask: u32, x: u32, y: u32) -> b8
requires mask < 8
{
    return switch mask {
        case 0: { (x + y) % 2 == 0 };
        case 1: { y % 2 == 0 };
        case 2: { x % 3 == 0 };
        case 3: { (x + y) % 3 == 0 };
        case 4: { (x / 3 + y / 2) % 2 == 0 };
        case 5: { x * y % 2 + x * y % 3 == 0 };
        case 6: { (x * y % 2 + x * y % 3) % 2 == 0 };
        case 7: { ((x + y) % 2 + x * y % 3) % 2 == 0 };
        case _: { unreachable("a mask is below 8") };
    };
};

/// Applied twice, a mask undoes itself.
const Canvas.mask_apply := fn(canvas: *mut Canvas, mask: u32) {
    for y in 0 .. canvas.size {
        for x in 0 .. canvas.size {
            let at := y * canvas.size + x;
            if not canvas.fixed[at] and mask_is_dark(mask, x, y) {
                canvas.modules[at] = not canvas.modules[at];
            }
        }
    }
};

/// The last seven runs of one colour along a line, the newest first, the light border counted into the line's first.
const RunHistory := struct {
    size: u32;
    runs: u32[7] = .{};
};

const RunHistory.push := fn(history: *mut RunHistory, run: u32) {
    let bordered := if history.runs[0] == 0 { run + history.size } else { run };
    for back in 0 .. u64.(6) {
        history.runs[6 - back] = history.runs[5 - back];
    }
    history.runs[0] = bordered;
};

/// How many finder lookalikes, runs of 1, 1, 3, 1, 1 with four light modules on one side, end in the light run just
/// pushed.
const RunHistory.finders := fn(history: *RunHistory) -> u32 {
    let runs := history.runs;
    let unit := runs[1];
    let is_core := unit > 0 and runs[2] == unit and runs[3] == unit * 3 and runs[4] == unit and runs[5] == unit;
    if not is_core {
        return 0;
    }
    let after: u32 = if runs[0] >= unit * 4 and runs[6] >= unit { 1 } else { 0 };
    let before: u32 = if runs[6] >= unit * 4 and runs[0] >= unit { 1 } else { 0 };
    return after + before;
};

/// The penalty of one row or column for its runs and finder lookalikes.
const Canvas.line_penalty := fn(canvas: *Canvas, line: u32, is_row: b8) -> u32 {
    let size := canvas.size;
    let mut penalty: u32 = 0;
    let mut history: RunHistory = .{ size };
    let mut run_is_dark: b8 = false;
    let mut run: u32 = 0;
    for along in 0 .. size {
        let is_dark := if is_row { canvas.is_dark(along, line) } else { canvas.is_dark(line, along) };
        if is_dark == run_is_dark {
            run += 1;
            if run == 5 {
                penalty += PENALTY_RUN;
            } else if run > 5 {
                penalty += 1;
            }
            continue;
        }
        history.push(run);
        if not run_is_dark {
            penalty += history.finders() * PENALTY_FINDER;
        }
        run_is_dark = is_dark;
        run = 1;
    }
    // The light border ends the line.
    if run_is_dark {
        history.push(run);
        run = 0;
    }
    history.push(run + size);
    return penalty + history.finders() * PENALTY_FINDER;
};

const Canvas.penalty := fn(canvas: *Canvas) -> u32 {
    let size := canvas.size;
    let mut penalty: u32 = 0;
    for line in 0 .. size {
        penalty += canvas.line_penalty(line, true) + canvas.line_penalty(line, false);
    }

    let mut dark_count: u32 = 0;
    for y in 0 .. size {
        for x in 0 .. size {
            if canvas.is_dark(x, y) {
                dark_count += 1;
            }
        }
    }
    for y in 1 .. size {
        for x in 1 .. size {
            let is_dark := canvas.is_dark(x, y);
            let is_row_even := canvas.is_dark(x - 1, y) == is_dark;
            let is_above_even := canvas.is_dark(x - 1, y - 1) == is_dark and canvas.is_dark(x, y - 1) == is_dark;
            if is_row_even and is_above_even {
                penalty += PENALTY_BLOCK;
            }
        }
    }

    // Ten points for every five percent the dark share strays from half, the first five free.
    let total := size * size;
    let deviation := math.max(dark_count * 20, total * 10) - math.min(dark_count * 20, total * 10);
    let steps := math.div_ceil(deviation, total);
    return penalty + math.subtract_saturate(steps, 1) * PENALTY_BALANCE;
};

const build := fn(data: Slice(*u8), version: u32, correction: Correction) -> Code {
    let mut codewords: u8[CODEWORDS_MAX] = .{};
    let codeword_count := raw_codewords(version);
    codewords_fill(codewords[..codeword_count], data, version, correction);

    let mut canvas: Canvas = .{ size = 17 + 4 * version };
    canvas.patterns_fix(version, correction);
    canvas.codewords_draw(codewords[..codeword_count]);

    let mut mask: u32 = 0;
    let mut penalty_least := u32.maximum;
    for candidate in u32.(0) .. 8 {
        canvas.mask_apply(candidate);
        canvas.format_fix(correction, candidate);
        let penalty := canvas.penalty();
        if penalty < penalty_least {
            penalty_least = penalty;
            mask = candidate;
        }
        canvas.mask_apply(candidate);
    }
    canvas.mask_apply(mask);
    canvas.format_fix(correction, mask);
    return .{ version, size = canvas.size, correction, mask, modules = canvas.modules };
};
