//! PNG read in the language itself, so that a program can hold an image's pixels as a constant: compile time code
//! reaches no C library, R-077. At run time SDL_image reads PNG faster, and `Texture` uses it there.
//!
//! ```nya
//! const HERO := png.decode(file.embed("hero.png"), meta.arena())!;
//! ```
//!
//! What bounds an image is the 10^9 steps one constant may take, R-080. Each byte of the decompressed rows costs a few
//! tens of steps, so an image of some thousand pixels a side is too large to decode while compiling.
//!
//! Every colour type and depth is read, sixteen bits a channel cut to eight. An interlaced file is refused.
scope png;

const arena := scope "std/arena";
const convert := scope "std/convert";
const hash := scope "std/hash";
const math := scope "std/math";
const storage := scope "std/memory";

/// Neither side of an image may be longer, as no device takes a larger texture.
pub const SIDE_MAX: u32 = 16384;

const SIGNATURE: u8[8] = .{ 0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A };

pub const Image := struct {
    width: u32;
    height: u32;
    /// RGBA, one byte each, the rows from the top without gaps.
    pixels: Slice(*mut u8);
};

pub const Error := union {
    out_of_memory;
    /// What is wrong with the file.
    malformed: String;
};

pub const Header := struct {
    width: u32;
    height: u32;
    depth: u8;
    color: Color;
    is_interlaced: b8;
} requires width > 0 and height > 0 and width <= SIDE_MAX and height <= SIDE_MAX;

/// The channels of a pixel as the file names them.
pub const Color := enum u8 {
    gray = 0;
    rgb = 2;
    palette = 3;
    gray_alpha = 4;
    rgba = 6;
};

const Color.channels := fn(color: Color) -> u32 {
    return switch color {
        case .gray, .palette: { 1 };
        case .gray_alpha: { 2 };
        case .rgb: { 3 };
        case .rgba: { 4 };
    };
};

pub const is_png := fn(bytes: Slice(*u8)) -> b8 {
    if bytes.count < SIGNATURE.count {
        return false;
    }
    for index in 0 .. SIGNATURE.count {
        if bytes[index] != SIGNATURE[index] {
            return false;
        }
    }
    return true;
};

const Chunk := struct {
    /// The four letters as one number, the first highest.
    name: u32;
    bytes: Slice(*u8);
};

const HEADER: u32 = 0x49484452;
const PALETTE: u32 = 0x504C5445;
const TRANSPARENCY: u32 = 0x74524E53;
const DATA: u32 = 0x49444154;
const END: u32 = 0x49454E44;

const big := fn(bytes: Slice(*u8), at: u64) -> u32 {
    return (u32.(bytes[at]) << 24) | (u32.(bytes[at + 1]) << 16) | (u32.(bytes[at + 2]) << 8) | u32.(bytes[at + 3]);
};

/// The chunk at `cursor`, which moves past it.
const chunk_read := fn(bytes: Slice(*u8), cursor: *mut u64) -> Result(Chunk, Error) {
    let at := *cursor;
    if bytes.count - at < 12 {
        return .error(.malformed("the PNG ends inside a chunk"));
    }
    let count := u64.(big(bytes, at));
    if bytes.count - at - 12 < count {
        return .error(.malformed("the PNG ends inside a chunk"));
    }
    if hash.crc32(bytes[at + 4 .. at + 8 + count]) != big(bytes, at + 8 + count) {
        return .error(.malformed("a chunk of the PNG does not match its checksum"));
    }
    *cursor = at + 12 + count;
    return .value(.{ name = big(bytes, at + 4), bytes = bytes[at + 8 .. at + 8 + count] });
};

/// The size and form of the image, from its first bytes alone.
pub const header := fn(bytes: Slice(*u8)) -> Result(Header, Error) {
    if not is_png(bytes) {
        return .error(.malformed("the file is no PNG"));
    }
    let mut cursor := SIGNATURE.count;
    let first := chunk_read(bytes, &mut cursor)!;
    if first.name != HEADER or first.bytes.count != 13 {
        return .error(.malformed("the PNG does not begin with its header"));
    }
    let width := big(first.bytes, 0);
    let height := big(first.bytes, 4);
    if width == 0 or height == 0 or width > SIDE_MAX or height > SIDE_MAX {
        return .error(.malformed(f"the PNG is {width} by {height} pixels, and a side holds 1 to {SIDE_MAX}"));
    }
    let depth := first.bytes[8];
    let .some(color) := Color.from_value(first.bytes[9]) else {
        return .error(.malformed("the PNG names an unknown colour type"));
    };
    let is_allowed := switch color {
        case .gray: { depth == 1 or depth == 2 or depth == 4 or depth == 8 or depth == 16 };
        case .palette: { depth == 1 or depth == 2 or depth == 4 or depth == 8 };
        case .rgb, .gray_alpha, .rgba: { depth == 8 or depth == 16 };
    };
    if not is_allowed {
        return .error(.malformed(f"the PNG has {depth} bits a channel, which its colour type does not allow"));
    }
    if first.bytes[10] != 0 or first.bytes[11] != 0 or first.bytes[12] > 1 {
        return .error(.malformed("the PNG uses a method no standard defines"));
    }
    return .value(.{ width, height, depth, color, is_interlaced = first.bytes[12] == 1 });
};

pub const decode := fn(bytes: Slice(*u8), memory: *mut arena.Arena) -> Result(Image, Error) {
    let form := header(bytes)!;
    if form.is_interlaced {
        return .error(.malformed("the PNG is interlaced; save it without"));
    }
    let mut palette: Slice(*u8) = .{};
    let mut transparency: Slice(*u8) = .{};
    // The chunks' data in one run. The file's own length bounds it.
    let packed := memory.push_uninitialized(u8, bytes.count)!;
    let mut packed_count: u64 = 0;
    let mut cursor := SIGNATURE.count;
    loop limit none {
        let chunk := chunk_read(bytes, &mut cursor)!;
        if chunk.name == END {
            break;
        } else if chunk.name == PALETTE {
            palette = chunk.bytes;
        } else if chunk.name == TRANSPARENCY {
            transparency = chunk.bytes;
        } else if chunk.name == DATA {
            storage.copy(packed[packed_count .. packed_count + chunk.bytes.count], chunk.bytes);
            packed_count += chunk.bytes.count;
        }
    }
    if form.color == .palette and (palette.count == 0 or palette.count % 3 != 0 or palette.count > 768) {
        return .error(.malformed("the PNG's palette is missing or no list of colours"));
    }

    let bits := form.color.channels() * form.depth;
    let row_bytes := (u64.(form.width) * bits + 7) / 8;
    let rows := memory.push_uninitialized(u8, (row_bytes + 1) * form.height)!;
    let written := inflate(packed[..packed_count], rows)!;
    if written != rows.count {
        return .error(.malformed("the PNG holds fewer rows than its header says"));
    }
    unfilter(rows, row_bytes, math.max(u64.(bits) / 8, 1))!;

    let pixels := memory.push_uninitialized(u8, u64.(form.width) * form.height * 4)!;
    for y in 0 .. u64.(form.height) {
        let start := y * (row_bytes + 1) + 1;
        let target := pixels[y * form.width * 4 .. (y + 1) * form.width * 4];
        row_expand(&form, rows[start .. start + row_bytes], palette, transparency, target)!;
    }
    return .value(.{ width = form.width, height = form.height, pixels });
};

/// Undoes the filter of each row in place. A row reads the one above it, already undone.
const unfilter := fn(rows: Slice(*mut u8), row_bytes: u64, pixel_bytes: u64) -> Result(void, Error) {
    let stride := row_bytes + 1;
    for y in 0 .. rows.count / stride {
        let start := y * stride + 1;
        let filter := rows[start - 1];
        if filter > 4 {
            return .error(.malformed("a row of the PNG names an unknown filter"));
        }
        // One loop for each filter, so the filter is no question asked of every byte.
        switch filter {
            case 0: {};
            case 1: {
                for x in pixel_bytes .. row_bytes {
                    rows[start + x] = rows[start + x] +% rows[start + x - pixel_bytes];
                }
            };
            case 2: {
                if y > 0 {
                    for x in 0 .. row_bytes {
                        rows[start + x] = rows[start + x] +% rows[start + x - stride];
                    }
                }
            };
            case _: {
                unfilter_neighbours(rows, start, stride, row_bytes, pixel_bytes, filter, y > 0);
            };
        }
    }
};

/// The filters that read both the left and the above neighbour, the average and Paeth.
const unfilter_neighbours := fn(
    rows: Slice(*mut u8),
    start: u64,
    stride: u64,
    row_bytes: u64,
    pixel_bytes: u64,
    filter: u8,
    has_above: b8,
) {
    for x in 0 .. row_bytes {
        let left: u8 = if x >= pixel_bytes { rows[start + x - pixel_bytes] } else { 0 };
        let above: u8 = if has_above { rows[start + x - stride] } else { 0 };
        let corner: u8 = if has_above and x >= pixel_bytes { rows[start + x - stride - pixel_bytes] } else { 0 };
        let guess: u8 = if filter == 3 { convert.truncate(u8, (u32.(left) + above) / 2) } else { paeth(
            left,
            above,
            corner,
        ) };
        rows[start + x] = rows[start + x] +% guess;
    }
};

/// Whichever of the three neighbours is nearest to `left + above - corner`, in that order where two are.
const paeth := fn(left: u8, above: u8, corner: u8) -> u8 {
    let whole := s32.(left) + above - corner;
    let from_left := math.abs(whole - left);
    let from_above := math.abs(whole - above);
    let from_corner := math.abs(whole - corner);
    return if from_left <= from_above and from_left <= from_corner {
        left
    } else if from_above <= from_corner {
        above
    } else {
        corner
    };
};

/// One row as the file packs it into RGBA.
const row_expand := fn(
    form: *Header,
    row: Slice(*u8),
    palette: Slice(*u8),
    transparency: Slice(*u8),
    target: Slice(*mut u8),
) -> Result(void, Error) {
    let depth := u64.(form.depth);
    let channels := u64.(form.color.channels());
    let largest := (u32.(1) << form.depth) - 1;
    // Eight bits a channel is the common case, which needs no unpacking of samples.
    if depth == 8 and form.color == .rgba {
        storage.copy(target, row[0 .. target.count]);
        return;
    }
    if depth == 8 and form.color == .rgb and transparency.count < 6 {
        for x in 0 .. u64.(form.width) {
            target[x * 4] = row[x * 3];
            target[x * 4 + 1] = row[x * 3 + 1];
            target[x * 4 + 2] = row[x * 3 + 2];
            target[x * 4 + 3] = 255;
        }
        return;
    }
    for x in 0 .. u64.(form.width) {
        let mut samples: u32[4] = .{};
        for channel in 0 .. channels {
            let place := x * channels + channel;
            samples[channel] = if depth == 16 {
                (u32.(row[place * 2]) << 8) | row[place * 2 + 1]
            } else if depth == 8 {
                u32.(row[place])
            } else {
                // The leftmost pixel stands in the highest bits.
                (u32.(row[place * depth / 8]) >> (8 - depth - place * depth % 8)) & largest
            };
        }
        let mut pixel: u8[4] = .{ 0, 0, 0, 255 };
        switch form.color {
            case .palette: {
                let entry := u64.(samples[0]);
                if entry * 3 >= palette.count {
                    return .error(.malformed("a pixel of the PNG names a colour its palette lacks"));
                }
                for channel in u64.(0) .. 3 {
                    pixel[channel] = palette[entry * 3 + channel];
                }
                if entry < transparency.count {
                    pixel[3] = transparency[entry];
                }
            };
            case .gray, .gray_alpha: {
                let gray := sample_byte(samples[0], largest, form.depth);
                pixel = .{ gray, gray, gray, 255 };
                if form.color == .gray_alpha {
                    pixel[3] = sample_byte(samples[1], largest, form.depth);
                } else if transparency.count >= 2 and samples[0] == short(transparency, 0) {
                    pixel[3] = 0;
                }
            };
            case .rgb, .rgba: {
                for channel in 0 .. channels {
                    pixel[channel] = sample_byte(samples[channel], largest, form.depth);
                }
                let is_key := form.color == .rgb and transparency.count >= 6
                    and samples[0] == short(transparency, 0)
                    and samples[1] == short(transparency, 2)
                    and samples[2] == short(transparency, 4);
                if is_key {
                    pixel[3] = 0;
                }
            };
        }
        storage.copy(target[x * 4 .. x * 4 + 4], pixel[..]);
    }
};

const short := fn(bytes: Slice(*u8), at: u64) -> u32 {
    return (u32.(bytes[at]) << 8) | bytes[at + 1];
};

/// A sample on the scale of eight bits: a shallow one spread over it, a deep one cut.
const sample_byte := fn(sample: u32, largest: u32, depth: u8) -> u8 {
    return convert.truncate(u8, if depth == 16 { sample >> 8 } else { sample * 255 / largest });
};

// Decompression, RFC 1950 around RFC 1951.

const SYMBOLS_MAX: u64 = 288;
const CODE_BITS_MAX: u64 = 15;
/// The codes this long and shorter, which nearly every symbol has, are found by one look at the next bits.
const FAST_BITS: u32 = 9;
const FAST_SIZE: u64 = 1 << FAST_BITS;
const FAST_MASK: u32 = (1 << FAST_BITS) - 1;

/// A canonical Huffman code: how many codes each length has, and the symbols in the order of their codes.
const Code := struct {
    counts: u16[CODE_BITS_MAX + 1] = .{};
    symbols: u16[SYMBOLS_MAX] = .{};
    /// By the next `FAST_BITS` bits of the stream: the length of the code that begins them in the bits above the symbol,
    /// 0 for none, a longer code or no code at all.
    fast: u16[FAST_SIZE] = .{};
};

const Bits := struct {
    bytes: Slice(*u8);
    position: u64 = 0;
    held: u32 = 0;
    held_count: u32 = 0;
};

const CUT := "the PNG's data ends too early";
const WRONG := "the PNG's data is no deflate stream";

const Bits.take := fn(bits: *mut Bits, count: u32) -> Result(u32, Error)
requires count <= 16
{
    while bits.held_count < count limit none {
        if bits.position == bits.bytes.count {
            return .error(.malformed(CUT));
        }
        bits.held |= u32.(bits.bytes[bits.position]) << bits.held_count;
        bits.position += 1;
        bits.held_count += 8;
    }
    let taken := bits.held & ((u32.(1) << count) - 1);
    bits.held >>= count;
    bits.held_count -= count;
    return .value(taken);
};

/// Holds up to four bytes, as many as the stream has.
const Bits.refill := fn(bits: *mut Bits) {
    while bits.held_count <= 24 and bits.position < bits.bytes.count limit none {
        bits.held |= u32.(bits.bytes[bits.position]) << bits.held_count;
        bits.position += 1;
        bits.held_count += 8;
    }
};

const Bits.symbol := fn(bits: *mut Bits, code: *Code) -> Result(u64, Error) {
    bits.refill();
    let entry := u32.(code.fast[bits.held & FAST_MASK]);
    let found := entry >> FAST_BITS;
    if found != 0 and found <= bits.held_count {
        bits.held >>= found;
        bits.held_count -= found;
        return .value(u64.(entry & FAST_MASK));
    }
    // A longer code, or a stream that ends within one.
    let mut value: u32 = 0;
    let mut first: u32 = 0;
    let mut start: u32 = 0;
    for length in 1 ..= CODE_BITS_MAX {
        value |= bits.take(1)!;
        let count := u32.(code.counts[length]);
        if value - first < count {
            return .value(u64.(code.symbols[start + (value - first)]));
        }
        start += count;
        first = (first + count) << 1;
        value <<= 1;
    }
    return .error(.malformed(WRONG));
};

/// Fails on lengths that no code has, more codes of a length than there is room for. One that leaves room is let
/// through, since a lone distance is written that way, and a use of a missing code fails when it is read.
const Code.create := fn(lengths: Slice(*u8)) -> Result(Code, Error) {
    let mut code: Code = .{};
    for length in lengths {
        code.counts[*length] += 1;
    }
    code.counts[0] = 0;
    let mut room: u32 = 1;
    let mut starts: u16[CODE_BITS_MAX + 1] = .{};
    for length in 1 ..= CODE_BITS_MAX {
        room *= 2;
        if room < code.counts[length] {
            return .error(.malformed(WRONG));
        }
        room -= code.counts[length];
        if length < CODE_BITS_MAX {
            starts[length + 1] = starts[length] + code.counts[length];
        }
    }
    for symbol in 0 .. lengths.count {
        let length := lengths[symbol];
        if length > 0 {
            code.symbols[starts[length]] = convert.truncate(u16, symbol);
            starts[length] += 1;
        }
    }
    code.fast_fill(lengths);
    return .value(code);
};

/// The first code of each length, as canonical codes count up, then every short code into `fast`.
const Code.fast_fill := fn(code: *mut Code, lengths: Slice(*u8)) {
    let mut next: u32[CODE_BITS_MAX + 1] = .{};
    let mut first: u32 = 0;
    for length in 1 ..= CODE_BITS_MAX {
        first = (first + u32.(code.counts[length - 1])) << 1;
        next[length] = first;
    }
    for symbol in 0 .. lengths.count {
        let length := u32.(lengths[symbol]);
        if length == 0 {
            continue;
        }
        let value := next[length];
        next[length] += 1;
        if length > FAST_BITS {
            continue;
        }
        // The stream holds a code from its first bit, which is the lowest.
        let entry := convert.truncate(u16, (length << FAST_BITS) | convert.truncate(u32, symbol));
        let step := u64.(1) << length;
        let mut slot := u64.(bits_reverse(value, length));
        while slot < FAST_SIZE limit iterations FAST_SIZE {
            code.fast[slot] = entry;
            slot += step;
        }
    }
};

const bits_reverse := fn(value: u32, count: u32) -> u32 {
    let mut reversed: u32 = 0;
    let mut rest := value;
    for _ in 0 .. count {
        reversed = (reversed << 1) | (rest & 1);
        rest >>= 1;
    }
    return reversed;
};

const LENGTH_BASE: u16[29] = .{
    3,
    4,
    5,
    6,
    7,
    8,
    9,
    10,
    11,
    13,
    15,
    17,
    19,
    23,
    27,
    31,
    35,
    43,
    51,
    59,
    67,
    83,
    99,
    115,
    131,
    163,
    195,
    227,
    258,
};
const LENGTH_EXTRA: u8[29] = .{ 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0 };
const DISTANCE_BASE: u16[30] = .{
    1,
    2,
    3,
    4,
    5,
    7,
    9,
    13,
    17,
    25,
    33,
    49,
    65,
    97,
    129,
    193,
    257,
    385,
    513,
    769,
    1025,
    1537,
    2049,
    3073,
    4097,
    6145,
    8193,
    12289,
    16385,
    24577,
};
const DISTANCE_EXTRA: u8[30] = .{
    0,
    0,
    0,
    0,
    1,
    1,
    2,
    2,
    3,
    3,
    4,
    4,
    5,
    5,
    6,
    6,
    7,
    7,
    8,
    8,
    9,
    9,
    10,
    10,
    11,
    11,
    12,
    12,
    13,
    13,
};
const LENGTH_ORDER: u8[19] = .{ 16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15 };

const Codes := struct {
    literals: Code;
    distances: Code;
};

const FIXED: Codes = codes_fixed();

const codes_fixed := fn() -> Codes {
    let mut literals: u8[SYMBOLS_MAX] = .{};
    storage.fill(literals[0 .. 144], 8);
    storage.fill(literals[144 .. 256], 9);
    storage.fill(literals[256 .. 280], 7);
    storage.fill(literals[280 .. 288], 8);
    let mut distances: u8[30] = .{};
    storage.fill(distances[..], 5);
    let .value(literal_code) := Code.create(literals[..]) else {
        unreachable("the fixed code is a code");
    };
    let .value(distance_code) := Code.create(distances[..]) else {
        unreachable("the fixed code is a code");
    };
    return .{ literals = literal_code, distances = distance_code };
};

const codes_read := fn(bits: *mut Bits) -> Result(Codes, Error) {
    let literal_count := u64.(bits.take(5)!) + 257;
    let distance_count := u64.(bits.take(5)!) + 1;
    let length_count := u64.(bits.take(4)!) + 4;
    if literal_count > 286 or distance_count > 30 {
        return .error(.malformed(WRONG));
    }
    let mut lengths: u8[320] = .{};
    for index in 0 .. length_count {
        lengths[LENGTH_ORDER[index]] = convert.truncate(u8, bits.take(3)!);
    }
    let length_code := Code.create(lengths[0 .. 19])!;
    storage.fill(lengths[..], 0);
    let total := literal_count + distance_count;
    let mut index: u64 = 0;
    while index < total limit none {
        let symbol := bits.symbol(&length_code)!;
        if symbol < 16 {
            lengths[index] = convert.truncate(u8, symbol);
            index += 1;
            continue;
        }
        if symbol == 16 and index == 0 {
            return .error(.malformed(WRONG));
        }
        let repeated: u8 = if symbol == 16 { lengths[index - 1] } else { 0 };
        let count: u64 = switch symbol {
            case 16: { bits.take(2)! + 3 };
            case 17: { bits.take(3)! + 3 };
            case _: { bits.take(7)! + 11 };
        };
        if count > total - index {
            return .error(.malformed(WRONG));
        }
        storage.fill(lengths[index .. index + count], repeated);
        index += count;
    }
    if lengths[256] == 0 {
        return .error(.malformed(WRONG));
    }
    return .value(
        .{
            literals = Code.create(lengths[0 .. literal_count])!,
            distances = Code.create(lengths[literal_count .. total])!,
        },
    );
};

/// A zlib stream into `target`, and how many bytes it held. One that holds more than fits is an error.
pub const inflate := fn(source: Slice(*u8), target: Slice(*mut u8)) -> Result(u64, Error) {
    if source.count < 6 or (source[0] & 0x0F) != 8 or ((u32.(source[0]) << 8) | source[1]) % 31 != 0
        or (source[1] & 0x20) != 0
        {
            return .error(.malformed(WRONG));
        }
    let mut bits: Bits = .{ bytes = source[2 .. source.count - 4] };
    let mut count: u64 = 0;
    let mut is_last := false;
    while not is_last limit none {
        is_last = bits.take(1)! == 1;
        switch bits.take(2)! {
            case 0: { count = stored_copy(&mut bits, target, count)!; };
            case 1: { count = block_inflate(&mut bits, &FIXED, target, count)!; };
            case 2: {
                let codes := codes_read(&mut bits)!;
                count = block_inflate(&mut bits, &codes, target, count)!;
            };
            case _: {
                return .error(.malformed(WRONG));
            };
        }
    }
    if adler32(target[0 .. count]) != big(source, source.count - 4) {
        return .error(.malformed("the PNG's data does not match its checksum"));
    }
    return .value(count);
};

const stored_copy := fn(bits: *mut Bits, target: Slice(*mut u8), start: u64) -> Result(u64, Error) {
    // The rest of the byte is padding, and `refill` may hold whole bytes beyond it, which are the stored bytes' own.
    bits.position -= u64.(bits.held_count / 8);
    bits.held = 0;
    bits.held_count = 0;
    let at := bits.position;
    if bits.bytes.count - at < 4 {
        return .error(.malformed(CUT));
    }
    let count := u64.(bits.bytes[at]) | (u64.(bits.bytes[at + 1]) << 8);
    let inverted := u64.(bits.bytes[at + 2]) | (u64.(bits.bytes[at + 3]) << 8);
    if count + inverted != 0xFFFF {
        return .error(.malformed(WRONG));
    }
    if bits.bytes.count - at - 4 < count or target.count - start < count {
        return .error(.malformed(CUT));
    }
    storage.copy(target[start .. start + count], bits.bytes[at + 4 .. at + 4 + count]);
    bits.position = at + 4 + count;
    return .value(start + count);
};

const block_inflate := fn(bits: *mut Bits, codes: *Codes, target: Slice(*mut u8), start: u64) -> Result(u64, Error) {
    let mut count := start;
    loop limit none {
        let symbol := bits.symbol(&codes.literals)!;
        if symbol == 256 {
            return .value(count);
        }
        if symbol < 256 {
            if count == target.count {
                return .error(.malformed("the PNG holds more rows than its header says"));
            }
            target[count] = convert.truncate(u8, symbol);
            count += 1;
            continue;
        }
        let length_index := symbol - 257;
        if length_index >= LENGTH_BASE.count {
            return .error(.malformed(WRONG));
        }
        let length := u64.(LENGTH_BASE[length_index]) + bits.take(LENGTH_EXTRA[length_index])!;
        let distance_index := bits.symbol(&codes.distances)!;
        if distance_index >= DISTANCE_BASE.count {
            return .error(.malformed(WRONG));
        }
        let distance := u64.(DISTANCE_BASE[distance_index]) + bits.take(DISTANCE_EXTRA[distance_index])!;
        if distance > count {
            return .error(.malformed(WRONG));
        }
        if length > target.count - count {
            return .error(.malformed("the PNG holds more rows than its header says"));
        }
        // A run that lies wholly behind what it copies is one copy; a longer one reads what it has just written, so it
        // goes byte by byte.
        if distance >= length {
            storage.move(target, count - distance .. count - distance + length, count);
            count += length;
            continue;
        }
        for _ in 0 .. length {
            target[count] = target[count - distance];
            count += 1;
        }
    }
};

/// Both sums stay under 2^32 for this many bytes, so they are reduced once for all of them.
const ADLER_RUN: u64 = 5552;

const adler32 := fn(bytes: Slice(*u8)) -> u32 {
    let mut low: u32 = 1;
    let mut high: u32 = 0;
    let mut done: u64 = 0;
    while done < bytes.count limit iterations bytes.count + 1 {
        let run := math.min(bytes.count - done, ADLER_RUN);
        for byte in bytes[done .. done + run] {
            low += *byte;
            high += low;
        }
        low %= 65521;
        high %= 65521;
        done += run;
    }
    return (high << 16) | low;
};
