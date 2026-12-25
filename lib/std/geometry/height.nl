//! Ground as a height over every point of the xz plane, y being up: which way it faces and how steep it is.
//!
//! ```nya
//! let normal := height.normal(fn[&dunes](x, z) dunes.height(x, z), .{ x, z }, 0.1);
//! ```
//!
//! Where the heights are no numbers, or further apart than an `f32` counts, the ground is taken for level.
scope height;

const .{ math } := scope "std";

const UP: f32x3 = .{ 0.0, 1.0, 0.0 };

/// The unit normal at `ground`, its x and z, from the heights `probe` to either side on both axes.
pub const normal := fn($height: fn(x: f32, z: f32) -> f32, ground: f32x2, probe: f32) -> f32x3 {
    let along_x := height(ground.x + probe, ground.y) - height(ground.x - probe, ground.y);
    let along_z := height(ground.x, ground.y + probe) - height(ground.x, ground.y - probe);
    return math.normalize_or(f32x3.{ -along_x, 2.0 * math.abs(probe), -along_z }, UP);
};

/// In radians, positive uphill, at `ground` going in `direction`, both x and z. Level for a direction of zero.
pub const slope := fn($height: fn(x: f32, z: f32) -> f32, ground: f32x2, direction: f32x2, probe: f32) -> f32 {
    let step := math.normalize_or(direction, .{ 0.0, 0.0 }) * probe;
    let ahead := ground + step;
    let behind := ground - step;
    let rise := (height(ahead.x, ahead.y) - height(behind.x, behind.y)) / (2.0 * probe);
    return if math.is_finite(rise) { math.atan(rise) } else { 0.0 };
};

/// Heights sampled row by row: rows a fixed step apart along x, columns at any rising `z`.
pub const Samples := struct {
    heights: Slice(*f32);
    /// Where each column is.
    z: Slice(*f32);
    step_x: f32;
    /// Rows before the first and after the last that have heights and get no answer: the neighbours of the edge rows.
    /// At least one.
    border_rows: u64 = 1;
};

/// Why samples have no surface.
pub const SamplesError := union {
    /// Zero, below, or not finite.
    step_invalid;
    /// Fewer than two columns, or no border.
    too_few;
    /// Normals or curvatures not one for each sample without the border's, or a row that is not whole.
    counts_differ;
    /// This one's `z` is not finite or not past that of the one before.
    column_not_rising: u64;
};

const Samples.check := fn(samples: Samples, normals: u64, curvatures: u64) -> Result(void, SamplesError) {
    let columns := samples.z.count;
    if not (samples.step_x > 0.0 and samples.step_x < f32.infinity) {
        return .error(.step_invalid);
    }
    if columns < 2 or samples.border_rows == 0 {
        return .error(.too_few);
    }
    // Saturating, since a border from outside may be any number.
    let border := math.multiply_saturate(math.multiply_saturate(samples.border_rows, 2), columns);
    let heights := math.add_saturate(normals, border);
    if normals != curvatures or normals % columns != 0 or samples.heights.count != heights {
        return .error(.counts_differ);
    }
    for column in 0 .. columns {
        let here := samples.z[column];
        if not math.is_finite(here) or (column > 0 and here <= samples.z[column - 1]) {
            return .error(.column_not_rising(column));
        }
    }
};

/// The unit normal and the curvature of every sample but the border's: positive in a hollow, negative on a crest. The
/// first and the last column, with a neighbour on one side, take the slope toward it and no bend along z. Writes
/// nothing where it fails.
pub const surface := fn(
    samples: Samples,
    normals: Slice(*mut f32x3),
    curvatures: Slice(*mut f32),
) -> Result(void, SamplesError) {
    samples.check(normals.count, curvatures.count)!;
    let .{ heights, z, step_x, border_rows } := samples;
    let columns := z.count;
    let two_steps := 2.0 * step_x;
    let step_square := step_x * step_x;
    for row in 0 .. normals.count / columns {
        for column in 0 .. columns {
            let index := row * columns + column;
            let place := index + border_rows * columns;
            let here := heights[place];
            let before := heights[place - columns];
            let after := heights[place + columns];
            let is_first := column == 0;
            let is_last := column + 1 == columns;
            let left: u64 = if is_first { 0 } else { 1 };
            let right: u64 = if is_last { 0 } else { 1 };
            let left_height := heights[place - left];
            let right_height := heights[place + right];
            let left_z := z[column - left];
            let right_z := z[column + right];
            let slope_x := (after - before) / two_steps;
            let slope_z := (right_height - left_height) / (right_z - left_z);
            let mut bend := (after - 2.0 * here + before) / step_square;
            if not is_first and not is_last {
                let rise := (right_height - here) / (right_z - z[column]);
                let rise_before := (here - left_height) / (z[column] - left_z);
                bend += 2.0 * (rise - rise_before) / (right_z - left_z);
            }
            normals[index] = math.normalize_or(f32x3.{ -slope_x, 1.0, -slope_z }, UP);
            curvatures[index] = if math.is_finite(bend) { bend } else { 0.0 };
        }
    }
};
