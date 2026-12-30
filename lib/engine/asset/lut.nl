//! Colour grades: a table of what each colour becomes, read from the `.cube` files that grading tools export.
//!
//! What helps a viewer who does not see a colour is written into the same table. The grade looks each pixel up in any
//! case, so the correction costs a frame nothing.
scope lut;

const arena := scope "std/arena";
const asset := scope "engine/asset";
const convert := scope "std/convert";
const gpu := scope "engine/gpu";
const iter := scope "std/iter";
const job := scope "std/job";
const math := scope "std/math";
const meta := scope "std/meta";
const storage := scope "std/memory";
const text := scope "std/text";

/// Entries a side. 64 is a megabyte of texels, and a grade is smooth far below that.
pub const SIDE_MAX: u32 = 64;

/// The fewest `compose` writes. The correction bends through the sRGB curve, which mixing neighbours follows only as
/// finely as the grid: measured over 20000 colours the mean error is 17 steps of 255 at two entries, 0.43 at 17 and
/// 0.24 at 33, and 33 holds every entry of a table of 17.
pub const COMPOSED_SIDE_MIN: u32 = 33;

pub const Table := struct {
    side: u32;
    /// RGBA, one byte each, red running fastest and blue slowest.
    texels: Slice(*u8);
} requires side >= 2 and side <= SIDE_MAX and texels.count == u64.(side) * side * side * 4;

/// A colour a viewer's eyes miss.
pub const Vision := enum u8 { full; protanopia; deuteranopia; tritanopia; };

pub const ParseError := union {
    out_of_memory;
    /// Which line, from 1, and what is wrong with it. 0 is the file as a whole.
    malformed: struct { line: u64; reason: String; };
};

const wrong := fn(line: u64, reason: String) -> ParseError {
    return .malformed(.{ line, reason });
};

/// Only tables over the unit cube are taken. Values outside 0 to 1 are clamped into it.
pub const parse := fn(content: Slice(*u8), memory: *mut arena.Arena) -> Result(Table, ParseError) {
    let .value(words) := text.from_utf8(content) else {
        return .error(wrong(0, "the file is no UTF-8"));
    };
    let mut side: u32 = 0;
    let mut texels: Slice(*mut u8) = .{};
    let mut written: u64 = 0;
    for (index, row) in text.lines(words) |> iter.enumerate() {
        let line := index + 1;
        // Four, so a row with a fourth value is seen as one.
        let mut fields: String[4] = .{};
        let mut count: u64 = 0;
        for field in text.fields(row) {
            if count < fields.count {
                fields[count] = field;
            }
            count += 1;
        }
        // The title is free text, wherever it stands.
        if count == 0 or text.starts_with(fields[0], "#") or fields[0] == "TITLE" {
            continue;
        }
        if text.is_letter(fields[0].bytes()[0]) {
            if written > 0 {
                return .error(wrong(line, "a keyword after the table's rows"));
            }
            if fields[0] == "LUT_3D_SIZE" {
                let named: u32 = if count == 2 and side == 0 { u32.parse(fields[1]).or(0) } else { 0 };
                if named < 2 or named > SIDE_MAX {
                    return .error(wrong(line, f"LUT_3D_SIZE needs one size from 2 to {SIDE_MAX}, once"));
                }
                side = named;
                texels = memory.push_uninitialized(u8, u64.(side) * side * side * 4)!;
            } else if fields[0] == "DOMAIN_MIN" or fields[0] == "DOMAIN_MAX" {
                let bound: f32 = if fields[0] == "DOMAIN_MAX" { 1.0 } else { 0.0 };
                let mut is_unit := count == 4;
                for field in fields[1 .. 4] {
                    is_unit = is_unit and f32.parse(*field).or(-1.0) == bound;
                }
                if not is_unit {
                    return .error(wrong(line, "only a domain from 0 to 1 is taken"));
                }
            } else if fields[0] == "LUT_3D_INPUT_RANGE" {
                // The same said by other tools, for all three channels at once.
                let is_unit := count == 3 and f32.parse(fields[1]).or(-1.0) == 0.0
                    and f32.parse(fields[2]).or(-1.0) == 1.0;
                if not is_unit {
                    return .error(wrong(line, "only a domain from 0 to 1 is taken"));
                }
            } else {
                return .error(wrong(line, f"{fields[0]} is not taken; only 3D tables are"));
            }
            continue;
        }
        if side == 0 {
            return .error(wrong(line, "a row before LUT_3D_SIZE"));
        }
        if count != 3 {
            return .error(wrong(line, f"a row needs three values and has {count}"));
        }
        if written == texels.count {
            return .error(wrong(line, f"more rows than LUT_3D_SIZE {side} allows"));
        }
        for channel in u64.(0) .. 3 {
            let value := f32.parse(fields[channel]).or(f32.nan);
            if math.is_nan(value) {
                return .error(wrong(line, f"{fields[channel]} is no number"));
            }
            texels[written + channel] = to_byte(value);
        }
        texels[written + 3] = 255;
        written += 4;
    }
    if side == 0 {
        return .error(wrong(0, "no LUT_3D_SIZE"));
    }
    if written != texels.count {
        return .error(wrong(0, f"{written / 4} rows where LUT_3D_SIZE {side} needs {texels.count / 4}"));
    }
    return .value(.{ side, texels });
};

const to_byte := fn(value: f32) -> u8 {
    return convert.truncate(u8, math.round(math.clamp(value, 0.0 ..= 1.0) * 255.0));
};

/// What each viewer sees, linear light to linear light, by column. From Machado, Oliveira and Fernandes, "A
/// Physiologically-based Model for Simulation of Color Vision Deficiency", 2009, at full severity. Every row sums to
/// one, so a gray stays as it is.
const seen_by := fn(vision: Vision) -> f32x3x3 {
    return switch vision {
        case .full: { math.identity(f32x3x3) };
        case .protanopia: {
            .{
                .{ 0.152286, 0.114503, -0.003882 },
                .{ 1.052583, 0.786281, -0.048116 },
                .{ -0.204868, 0.099216, 1.051998 },
            }
        };
        case .deuteranopia: {
            .{
                .{ 0.367322, 0.280085, -0.011820 },
                .{ 0.860646, 0.672501, 0.042940 },
                .{ -0.227968, 0.047413, 0.968881 },
            }
        };
        case .tritanopia: {
            .{
                .{ 1.255528, -0.078411, 0.004733 },
                .{ -0.076749, 0.930809, 0.691367 },
                .{ -0.178779, 0.147602, 0.303900 },
            }
        };
    };
};

/// Where the part of a colour goes that is not seen, by column. From Fidaner, Lin and Ozguven, "Analysis of Color
/// Blindness", 2005, which moves red's error into green and blue. For tritanopia it is mirrored onto blue's error, since
/// moving into blue would add what the viewer cannot see.
const moved_for := fn(vision: Vision) -> f32x3x3 {
    return switch vision {
        case .full: { .{} };
        case .protanopia, .deuteranopia: { .{ .{ 0.0, 0.7, 0.7 }, .{ 0.0, 1.0, 0.0 }, .{ 0.0, 0.0, 1.0 } } };
        case .tritanopia: { .{ .{ 1.0, 0.0, 0.0 }, .{ 0.0, 1.0, 0.0 }, .{ 0.7, 0.7, 0.0 } } };
    };
};

/// Blue slices a worker takes at once: each is `side * side` entries of six `pow` calls.
const SLICES_GRAIN: u64 = 1;

/// The table drawn `fade` of the way back to no change and then corrected for `vision`. Neither of both returns
/// `table` itself. With `jobs` the blue slices are drawn on its workers: each has its own bytes, so the table comes out
/// the same as without.
pub const compose := fn(
    table: Table,
    fade: f32,
    vision: Vision,
    memory: *mut arena.Arena,
    jobs: ?*mut job.Pool = .none,
) -> Result(Table, arena.OutOfMemory)
requires table.side >= 2 and table.side <= SIDE_MAX and fade >= 0.0 and fade <= 1.0
{
    if fade == 0.0 and vision == .full {
        return .value(table);
    }
    // What the viewer loses of a colour, added back where they see it.
    let seen := seen_by(vision);
    let moved := moved_for(vision);
    let mut correction := math.identity(f32x3x3);
    for column in 0 .. 3 {
        correction[column] = correction[column] + moved * (correction[column] - seen[column]);
    }
    let side := math.max(table.side, COMPOSED_SIDE_MIN);
    let texels := memory.push_uninitialized(u8, u64.(side) * side * side * 4)!;
    let graded := &table;
    let .some(pool) := jobs else {
        compose_slices(graded, fade, correction, side, texels, .{ index = 0, first = 0, end = u64.(side) });
        return .value(.{ side, texels });
    };
    pool.for_chunks(
        u64.(side),
        fn[graded, fade, correction, side, texels](slices) { compose_slices(
            graded,
            fade,
            correction,
            side,
            texels,
            slices,
        ); },
        .{ grain = SLICES_GRAIN },
    );
    return .value(.{ side, texels });
};

/// The blue slices `slices.first` to before `slices.end` of the composed table, into their own bytes of `texels`.
const compose_slices := fn(
    table: *Table,
    fade: f32,
    correction: f32x3x3,
    side: u32,
    texels: Slice(*mut u8),
    slices: job.Chunk,
) {
    let side_wide := u64.(side);
    let mut at := slices.first * side_wide * side_wide * 4;
    for blue in slices.first .. slices.end {
        for green in 0 .. side {
            for red in 0 .. side {
                let color := f32x3.{
                    convert.round_nearest(f32, red),
                    convert.round_nearest(f32, green),
                    convert.round_nearest(f32, blue),
                } / convert.round_nearest(f32, side - 1);
                let graded := table.sample(color);
                let light := math.lanes_map(graded + (color - graded) * fade, linear_of);
                let corrected := correction * light;
                for channel in u64.(0) .. 3 {
                    texels[at + channel] = to_byte(encoded_of(math.clamp(corrected[channel], 0.0 ..= 1.0)));
                }
                texels[at + 3] = 255;
                at += 4;
            }
        }
    }
};

// The curve of sRGB, IEC 61966-2-1: a table holds what the screen is sent, and the matrices act on light.

const linear_of := fn(value: f32) -> f32 {
    return if value <= 0.04045 { value / 12.92 } else { math.pow((value + 0.055) / 1.055, 2.4) };
};

const encoded_of := fn(value: f32) -> f32 {
    return if value <= 0.0031308 { value * 12.92 } else { 1.055 * math.pow(value, 1.0 / 2.4) - 0.055 };
};

/// What `color`, each channel from 0 to 1, becomes: the eight entries around it, mixed.
pub const Table.sample := fn(table: *Table, color: f32x3) -> f32x3
requires math.min(color.x, math.min(color.y, color.z)) >= 0.0 and math.max(color.x, math.max(color.y, color.z)) <= 1.0
{
    let scaled := color * convert.round_nearest(f32, table.side - 1);
    let mut base: u64[3] = .{};
    let mut weights: f32[3] = .{};
    for axis in 0 .. 3 {
        // The last cell reaches to the table's edge, so nothing is read past it.
        base[axis] = math.min(convert.truncate(u64, scaled[axis]), u64.(table.side - 2));
        weights[axis] = scaled[axis] - convert.exact(f32, base[axis]);
    }
    let mut mixed: f32x3 = .{ 0, 0, 0 };
    for corner in u64.(0) .. 8 {
        let mut weight: f32 = 1.0;
        let mut offset: u64 = 0;
        // Blue runs slowest, so it is the outermost.
        for step in u64.(0) .. 3 {
            let axis := 2 - step;
            let is_far := (corner >> axis) & 1;
            weight *= if is_far == 1 { weights[axis] } else { 1.0 - weights[axis] };
            offset = offset * table.side + base[axis] + is_far;
        }
        let texel := table.texels[offset * 4 .. offset * 4 + 4];
        mixed += f32x3.{ f32.(texel[0]), f32.(texel[1]), f32.(texel[2]) } * (weight / 255.0);
    }
    return mixed;
};

/// The blue slices side by side, red across and green down: `side * side` wide and `side` high. SDL's Vulkan backend
/// marks a 3D texture with one layer too few, which the validation layer reports, so the shader mixes two slices of a
/// flat one instead.
pub const Table.strip := fn(table: *Table, memory: *mut arena.Arena) -> Result(Slice(*u8), arena.OutOfMemory) {
    let side := u64.(table.side);
    let strip := memory.push_uninitialized(u8, table.texels.count)!;
    for blue in 0 .. side {
        for green in 0 .. side {
            let target := (green * side + blue) * side * 4;
            let source := (blue * side + green) * side * 4;
            storage.copy(strip[target .. target + side * 4], table.texels[source .. source + side * 4]);
        }
    }
    return .value(strip);
};

pub const LutOptions := struct {
    /// How far back to no change, 0 to 1.
    fade: f32 = 0.0;
    vision: Vision = .full;
} requires fade >= 0.0 and fade <= 1.0;

/// A grade as an asset.
pub const Lut := struct {
    /// The strip, `.none` in a program without a `gpu.Device`.
    texture: ?gpu.Texture = .none;
    /// After `compose`. It stays, so a program can bake another `fade` or `vision` from it.
    table: Table;
    name: String;
};

pub const Lut.Options := LutOptions;
pub const Lut.asset_name := "grade";

pub const Lut.Facts := struct {
    /// What the file says, read by the compiler and free for its constants.
    table: Table;
};

/// The table is in the facts, so an embedded grade carries no text and parses nothing.
pub const Lut.needs_file := fn(_: *Lut.Facts) -> b8 {
    return false;
};

const parse_words := fn(reason: ParseError) -> String {
    return switch reason {
        case .out_of_memory: { "the table does not fit its memory" };
        case .malformed(fault): {
            if fault.line == 0 { fault.reason } else { f"line {fault.line}: {fault.reason}" }
        };
    };
};

pub const Lut.check := fn(content: Slice(*u8), _: *LutOptions) -> Result(Lut.Facts, String) {
    return switch parse(content, meta.arena()) {
        case .value(table): { .value(.{ table }) };
        case .error(reason): { .error(parse_words(reason)) };
    };
};

pub const Lut.decode := fn(
    loading: *mut asset.Loading,
    options: *LutOptions,
    facts: ?*Lut.Facts,
) -> Result(Lut, asset.Failure) {
    let table := if let .some(known) := facts {
        known.table
    } else {
        switch parse(loading.bytes, loading.memory) {
            case .value(read): { read };
            case .error(reason): { return .error(loading.malformed(parse_words(reason))); };
        }
    };
    let composed := compose(table, options.fade, options.vision, loading.memory, loading.jobs)!;
    return .value(.{ table = composed, name = loading.path });
};

pub const Lut.upload := fn(grade: *mut Lut, uploads: *mut asset.Uploads) -> Result(void, asset.Failure) {
    if uploads.device is .none {
        return;
    }
    let strip := grade.table.strip(context.temporary)!;
    grade.texture = uploads.texture(
        .{ bytes = strip, width = grade.table.side * grade.table.side, height = grade.table.side },
        grade.name,
    )!;
};

pub const Lut.release := fn(grade: *mut Lut, device: ?*mut gpu.Device) {
    if let .some(owner) := device and let .some(texture) := grade.texture {
        owner.texture_release(texture);
        grade.texture = .none;
    }
};
