//! BC1 and BC3, the block compression every desktop GPU samples: four by four pixels in 8 bytes, or in 16 with a smooth
//! alpha. The code is plain arithmetic, so it runs on a loader thread and while compiling alike.
scope blocks;

const convert := scope "std/convert";
const job := scope "std/job";
const math := scope "std/math";
const meta := scope "std/meta";
const storage := scope "std/memory";

/// Pixels along each side of a block.
pub const SIDE: u32 = 4;

const TEXELS: u64 = 16;

/// How often the covariance of a block's colours is squared to find their principal axis: to the eighth power.
const AXIS_SQUARINGS: u32 = 3;

/// How far each end is pulled in along the axis, as a share of their distance, since the extremes sit on the line's ends.
const INSET: f32 = 0.0625;

const EPSILON: f32 = 1e-6;

pub const Format := enum u8 {
    /// 8 bytes a block, eight times smaller than RGBA. Alpha is dropped.
    bc1;
    /// 16 bytes a block, with alpha.
    bc3;
};

pub const Format.block_bytes := fn(format: Format) -> u64 {
    return switch format {
        case .bc1: { 8 };
        case .bc3: { 16 };
    };
};

/// Whether an image is made of whole blocks.
pub const is_fitting := fn(width: u32, height: u32) -> b8 {
    return width > 0 and height > 0 and width % SIDE == 0 and height % SIDE == 0;
};

pub const size_bytes := fn(format: Format, width: u32, height: u32) -> u64
requires is_fitting(width, height)
{
    return u64.(width / SIDE) * (height / SIDE) * format.block_bytes();
};

const Colors := f32x3[TEXELS];
const Indices := u8[TEXELS];

/// Block rows a worker takes at once: 16 rows of a 4096 wide texture are about 16 thousand blocks.
const ROWS_GRAIN: u64 = 16;

/// `pixels` is RGBA without gaps between its rows. With `jobs` the block rows are encoded on its workers: every block
/// has its own bytes of `out`, so the bytes come out the same as without.
pub const encode := fn(
    format: Format,
    pixels: Slice(*u8),
    width: u32,
    height: u32,
    out: Slice(*mut u8),
    jobs: ?*mut job.Pool = .none,
)
requires is_fitting(width, height) and pixels.count == u64.(width) * height * 4
    and out.count == size_bytes(format, width, height)
{
    let block_rows := u64.(height / SIDE);
    let .some(pool) := jobs else {
        encode_rows(format, pixels, width, out, .{ index = 0, first = 0, end = block_rows });
        return;
    };
    pool.for_chunks(
        block_rows,
        fn[format, pixels, width, out](rows) { encode_rows(format, pixels, width, out, rows); },
        .{ grain = ROWS_GRAIN },
    );
};

/// The blocks of the block rows `rows.first` to before `rows.end`, into their own bytes of `out`.
const encode_rows := fn(format: Format, pixels: Slice(*u8), width: u32, out: Slice(*mut u8), rows: job.Chunk) {
    let stride := u64.(width) * 4;
    let columns := u64.(width / SIDE);
    let mut written := rows.first * columns * format.block_bytes();
    for row in rows.first .. rows.end {
        for column in 0 .. columns {
            // Every texel of both is written before it is read.
            let mut colors := meta.unwritten(Colors);
            let mut alphas := meta.unwritten(Indices);
            for texel in 0 .. TEXELS {
                let at := (row * 4 + texel / 4) * stride + (column * 4 + texel % 4) * 4;
                colors[texel] = .{ f32.(pixels[at]), f32.(pixels[at + 1]), f32.(pixels[at + 2]) };
                alphas[texel] = pixels[at + 3];
            }
            if format == .bc3 {
                alpha_encode(&alphas, out[written .. written + 8]);
                written += 8;
            }
            color_encode(&colors, out[written .. written + 8]);
            written += 8;
        }
    }
};

/// The pixels a GPU reads, for comparing and for a backend without a sampler.
pub const decode := fn(format: Format, source: Slice(*u8), width: u32, height: u32, out: Slice(*mut u8))
requires is_fitting(width, height) and out.count == u64.(width) * height * 4
    and source.count == size_bytes(format, width, height)
{
    let stride := u64.(width) * 4;
    let mut at: u64 = 0;
    for row in 0 .. u64.(height / SIDE) {
        for column in 0 .. u64.(width / SIDE) {
            let mut texels: u8[TEXELS * 4] = .{};
            if format == .bc3 {
                color_decode(source[at + 8 .. at + 16], false, &mut texels);
                alpha_decode(source[at .. at + 8], &mut texels);
            } else {
                color_decode(source[at .. at + 8], true, &mut texels);
            }
            at += format.block_bytes();
            for y in 0 .. u64.(SIDE) {
                let start := (row * 4 + y) * stride + column * 16;
                storage.copy(out[start .. start + 16], texels[y * 16 .. y * 16 + 16]);
            }
        }
    }
};

/// The nearest colour of five, six and five bits.
const packed_565 := fn(color: f32x3) -> u16 {
    let inside := math.clamp(color, f32x3.{ 0, 0, 0 } ..= f32x3.{ 255, 255, 255 });
    let red := convert.truncate(u16, inside.x * (31.0 / 255.0) + 0.5);
    let green := convert.truncate(u16, inside.y * (63.0 / 255.0) + 0.5);
    let blue := convert.truncate(u16, inside.z * (31.0 / 255.0) + 0.5);
    return (red << 11) | (green << 5) | blue;
};

/// Eight bits a channel again, the top bits repeated into the bottom ones.
const unpacked_565 := fn(color: u16) -> f32x3 {
    let red := (color >> 11) & 0x1F;
    let green := (color >> 5) & 0x3F;
    let blue := color & 0x1F;
    return .{ f32.((red << 3) | (red >> 2)), f32.((green << 2) | (green >> 4)), f32.((blue << 3) | (blue >> 2)) };
};

/// The four colours a block between two ends reads, the thirds rounded down as the specification's decoder does. With
/// three, the last is black, which BC1 reads as transparent.
const palette_of := fn(first: u16, second: u16, has_four: b8) -> f32x3[4] {
    let start := unpacked_565(first);
    let end := unpacked_565(second);
    if not has_four {
        return .{ start, end, floored((start + end) / 2.0), .{ 0, 0, 0 } };
    }
    return .{ start, end, floored((start * 2.0 + end) / 3.0), floored((start + end * 2.0) / 3.0) };
};

const floored := fn(color: f32x3) -> f32x3 {
    return math.lanes_map(color, fn(lane) math.floor(lane));
};

const Fit := struct {
    indices: Indices;
    /// The squared distances of all texels, summed.
    error: f32;
};

const fit := fn(texels: *Colors, first: u16, second: u16) -> Fit {
    let palette := palette_of(first, second, true);
    let mut found: Fit = .{ indices = .{}, error = 0.0 };
    for texel in 0 .. TEXELS {
        let mut nearest: f32 = f32.maximum;
        for entry in 0 .. palette.count {
            let delta := texels[texel] - palette[entry];
            let distance := math.dot(delta, delta);
            if distance < nearest {
                nearest = distance;
                found.indices[texel] = convert.exact(u8, entry);
            }
        }
        found.error += nearest;
    }
    return found;
};

/// How much of the first end each index takes: the ends, then the thirds between them.
const FIRST_SHARE: f32[4] = .{ 1.0, 0.0, 2.0 / 3.0, 1.0 / 3.0 };

/// The ends that err least for the indices as they are, by least squares. `.none` when the indices pin no line.
const ends_solve := fn(texels: *Colors, indices: *Indices) -> ?struct { first: f32x3; second: f32x3; } {
    let mut first_first: f32 = 0.0;
    let mut first_second: f32 = 0.0;
    let mut second_second: f32 = 0.0;
    let mut first_sum: f32x3 = .{ 0, 0, 0 };
    let mut second_sum: f32x3 = .{ 0, 0, 0 };
    for texel in 0 .. TEXELS {
        let a := FIRST_SHARE[indices[texel]];
        let b := 1.0 - a;
        first_first += a * a;
        first_second += a * b;
        second_second += b * b;
        first_sum += texels[texel] * a;
        second_sum += texels[texel] * b;
    }
    let determinant := first_first * second_second - first_second * first_second;
    if math.abs(determinant) < EPSILON {
        return .none;
    }
    let inverse := 1.0 / determinant;
    return .some(
        .{
            first = (first_sum * second_second - second_sum * first_second) * inverse,
            second = (second_sum * first_first - first_sum * first_second) * inverse,
        },
    );
};

/// The direction the block's colours spread along most. The covariance is raised to a power, where that direction
/// outgrows the others, and the longest column is it. No start has to be guessed: the diagonal of the colours' box, for
/// one, lies across the axis of a block half red and half green, and leads nowhere.
const axis_of := fn(texels: *Colors, mean: f32x3) -> f32x3 {
    // A symmetric matrix by its columns, and so are its powers.
    let mut columns: f32x3[3] = .{ .{ 0, 0, 0 }, .{ 0, 0, 0 }, .{ 0, 0, 0 } };
    for texel in 0 .. TEXELS {
        let away := texels[texel] - mean;
        columns[0] += away * away.x;
        columns[1] += away * away.y;
        columns[2] += away * away.z;
    }
    for _ in 0 .. AXIS_SQUARINGS {
        // No entry is larger than the largest of the diagonal.
        let largest := math.max(columns[0].x, math.max(columns[1].y, columns[2].z));
        if largest < EPSILON {
            break;
        }
        let scale := 1.0 / largest;
        let scaled: f32x3[3] = .{ columns[0] * scale, columns[1] * scale, columns[2] * scale };
        for column in 0 .. 3 {
            let by := scaled[column];
            columns[column] = scaled[0] * by.x + scaled[1] * by.y + scaled[2] * by.z;
        }
    }
    if columns[0].x >= columns[1].y and columns[0].x >= columns[2].z {
        return columns[0];
    }
    return if columns[1].y >= columns[2].z { columns[1] } else { columns[2] };
};

const color_encode := fn(texels: *Colors, out: Slice(*mut u8)) {
    let mut mean: f32x3 = .{ 0, 0, 0 };
    for texel in 0 .. TEXELS {
        mean += texels[texel];
    }
    mean = mean * (1.0 / 16.0);
    let axis := axis_of(texels, mean);
    let length_squared := math.dot(axis, axis);
    let mut first := packed_565(mean);
    let mut second := first;
    if length_squared > EPSILON {
        let mut nearest: f32 = f32.maximum;
        let mut farthest: f32 = -f32.maximum;
        for texel in 0 .. TEXELS {
            let along := math.dot(texels[texel] - mean, axis) / length_squared;
            nearest = math.min(nearest, along);
            farthest = math.max(farthest, along);
        }
        let inset := (farthest - nearest) * INSET;
        first = packed_565(mean + axis * (farthest - inset));
        second = packed_565(mean + axis * (nearest + inset));
    }
    let mut found := fit(texels, first, second);
    // Once more over the indices the axis chose, and kept only where it errs less.
    if found.error > 0.0 {
        if let .some(ends) := ends_solve(texels, &found.indices) {
            let refined_first := packed_565(ends.first);
            let refined_second := packed_565(ends.second);
            let refined := fit(texels, refined_first, refined_second);
            if refined.error < found.error {
                first = refined_first;
                second = refined_second;
                found = refined;
            }
        }
    }
    // A BC1 block reads three colours unless its first end is the larger, so the larger goes first and the indices
    // follow: an end becomes the other end and a third the other third.
    let is_swapped := first < second;
    let mut bits: u32 = 0;
    if first != second {
        for texel in 0 .. TEXELS {
            let index := if is_swapped { found.indices[texel] ^ 1 } else { found.indices[texel] };
            bits |= u32.(index) << (texel * 2);
        }
    }
    // Equal ends leave every index 0, the first colour: index 3 would be transparent.
    word_write(out[0 .. 2], if is_swapped { second } else { first });
    word_write(out[2 .. 4], if is_swapped { first } else { second });
    word_write(out[4 .. 8], bits);
};

/// The lowest byte first, as many as `out` holds.
const word_write := fn(out: Slice(*mut u8), word: u64) {
    for index in 0 .. out.count {
        out[index] = convert.truncate(u8, word >> (index * 8));
    }
};

const word_read := fn(bytes: Slice(*u8)) -> u64 {
    let mut word: u64 = 0;
    for index in 0 .. bytes.count {
        word |= u64.(bytes[index]) << (index * 8);
    }
    return word;
};

/// The eight alphas a block between two reads: eight steps when the first is the larger, else six and the two extremes.
const alphas_of := fn(first: u8, second: u8) -> u8[8] {
    let mut palette: u8[8] = .{ first, second, 0, 0, 0, 0, 0, 255 };
    let steps: u32 = if first > second { 7 } else { 5 };
    for step in 1 .. steps {
        palette[step + 1] = convert.truncate(u8, ((steps - step) * first + step * second) / steps);
    }
    return palette;
};

const alpha_encode := fn(alphas: *Indices, out: Slice(*mut u8)) {
    let mut low := alphas[0];
    let mut high := alphas[0];
    for texel in 1 .. TEXELS {
        low = math.min(low, alphas[texel]);
        high = math.max(high, alphas[texel]);
    }
    let mut bits: u64 = 0;
    // A flat block is the first alpha everywhere.
    if high > low {
        let palette := alphas_of(high, low);
        for texel in 0 .. TEXELS {
            let mut best: u64 = 0;
            let mut nearest: u32 = u32.maximum;
            for entry in 0 .. palette.count {
                let distance := u32.(math.max(alphas[texel], palette[entry]) - math.min(alphas[texel], palette[entry]));
                if distance < nearest {
                    best = entry;
                    nearest = distance;
                }
            }
            bits |= best << (texel * 3);
        }
    }
    out[0] = high;
    out[1] = low;
    word_write(out[2 .. 8], bits);
};

const color_decode := fn(source: Slice(*u8), is_bc1: b8, texels: *mut u8[TEXELS * 4]) {
    let first := convert.truncate(u16, word_read(source[0 .. 2]));
    let second := convert.truncate(u16, word_read(source[2 .. 4]));
    let bits := word_read(source[4 .. 8]);
    let has_four := not is_bc1 or first > second;
    let palette := palette_of(first, second, has_four);
    for texel in 0 .. TEXELS {
        let entry := (bits >> (texel * 2)) & 3;
        let color := palette[entry];
        texels[texel * 4] = convert.truncate(u8, color.x);
        texels[texel * 4 + 1] = convert.truncate(u8, color.y);
        texels[texel * 4 + 2] = convert.truncate(u8, color.z);
        texels[texel * 4 + 3] = if not has_four and entry == 3 { 0 } else { 255 };
    }
};

const alpha_decode := fn(source: Slice(*u8), texels: *mut u8[TEXELS * 4]) {
    let palette := alphas_of(source[0], source[1]);
    let bits := word_read(source[2 .. 8]);
    for texel in 0 .. TEXELS {
        texels[texel * 4 + 3] = palette[(bits >> (texel * 3)) & 7];
    }
};
