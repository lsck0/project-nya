//! Vectors and matrices, R-045: every way to build, read, write and combine lanes, run natively, and their traps.

use super::source_run;

const VECTORS: &str = r#"scope main;

const io := scope "std/io";

const Holder := struct {
    lanes: f32x3;
    scale: f32x4;
};

const show := fn(holds: b8, name: String) {
    if holds { io.println(name); }
    if not holds { io.println("WRONG"); io.println(name); }
};

const lane := fn(lanes: f32x4, index: s32) -> f32 {
    return lanes[index];
};

const column := fn(matrix: f32x2x2, index: u64) -> f32x2 {
    return matrix[index];
};

const scaled := fn(value: *f32x3, by: f32) -> f32x3 {
    return value * by;
};

const divided := fn(values: u32x4, divisors: u32x4) -> u32x4 {
    return values / divisors;
};

const main := fn() {
    let velocity: f32x3 = .{ 3, 4, 0 };
    let ground: f32x2 = velocity.xy;
    let flipped: f32x3 = .{ ground.yx, velocity.z };
    show(flipped == .{ 4, 3, 0 }, "flipped");
    show(.{ 4, 3, 0 } == flipped, "literal first");
    show(velocity * 2 == .{ 6, 8, 0 }, "scaled");
    show(2 * velocity == velocity + velocity, "scalar first");
    show(scaled(&velocity, 0.5) == .{ 1.5, 2, 0 }, "through a pointer");
    show(-velocity == .{ -3, -4, 0 } and 1 / (-velocity).z < 0, "negated");
    let mut position: f32x4 = .{ 1, 2, 3, 4 };
    position.xy = ground;
    position[3] += 1;
    position.z -= 1;
    show(position == .{ 3, 4, 2, 5 }, "written lanes");
    position.xy *= 2;
    show(position == .{ 6, 8, 2, 5 }, "written swizzle");
    position.xy = position.yx;
    show(position == .{ 8, 6, 2, 5 }, "swapped");
    show(position.wzyx.xy == .{ 5, 2 }, "swizzle of a swizzle");
    show(position.wzyx[3] == 8 and (position + position).y == 12, "lanes of values");
    show(position.xxx == .{ 8, 8, 8 }, "repeated");
    let numerators: u32x4 = .{ 7, 9, 10, 31 };
    let denominators: u32x4 = .{ 2, 3, 4, 5 };
    show(numerators / denominators == .{ 3, 3, 2, 6 } and numerators % denominators == .{ 1, 0, 2, 1 }, "divided");
    show((numerators & denominators) == .{ 2, 1, 0, 5 }, "masked");
    let halves: f64x2 = .{ 1, 3 };
    show(halves / 2 == .{ 0.5, 1.5 } and halves != .{ 1, 2 }, "halves");
    let bytes: u8x16 = .{ 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15 };
    show(bytes[12] == 12 and (bytes + bytes)[15] == 30, "wide");
    let mut holder: Holder = .{ lanes = position.xyz, scale = position };
    holder.lanes.z = 7;
    holder.lanes[1] += 1;
    show(holder.lanes == .{ 8, 7, 7 } and holder.scale.w == 5, "a field's lanes");
    let m: f32x2x2 = .{ .{ 1, 2 }, .{ 3, 4 } };
    let flat: f32x2x2 = .{ 1, 2, 3, 4 };
    show(m == flat, "columns and elements");
    let v: f32x2 = .{ 5, 7 };
    show(m * v == .{ 26, 38 } and v * m == .{ 19, 43 }, "matrix and vector");
    let swap: f32x2x2 = .{ .{ 0, 1 }, .{ 1, 0 } };
    show(m * swap == .{ .{ 3, 4 }, .{ 1, 2 } }, "matrix product");
    show(m + m - swap == .{ .{ 2, 3 }, .{ 5, 8 } } and m * 2 == .{ .{ 2, 4 }, .{ 6, 8 } }, "matrix elements");
    let mut moved := m;
    moved[1][0] = 9;
    moved[0].y += 1;
    show(moved[1] == .{ 9, 4 } and moved[0] == .{ 1, 3 } and moved != m and column(m, 1) == .{ 3, 4 }, "matrix lanes");
    let mut wide: f32x3x3 = .{ 1, 2, 3, 4, 5, 6, 7, 8, 9 };
    wide[1] = position.wwz;
    show(wide[1] == .{ 5, 5, 2 } and wide[2][2] == 9, "three columns");
    show(lane(position, 3) == 5, "indexed");
    show(lane(position, -1) == 5, "not reached");
};
"#;

#[test]
fn vectors_and_matrices_compute_lane_by_lane_and_an_index_past_them_traps() {
    let lines = concat!(
        "flipped\n",
        "literal first\n",
        "scaled\n",
        "scalar first\n",
        "through a pointer\n",
        "negated\n",
        "written lanes\n",
        "written swizzle\n",
        "swapped\n",
        "swizzle of a swizzle\n",
        "lanes of values\n",
        "repeated\n",
        "divided\n",
        "masked\n",
        "halves\n",
        "wide\n",
        "a field's lanes\n",
        "columns and elements\n",
        "matrix and vector\n",
        "matrix product\n",
        "matrix elements\n",
        "matrix lanes\n",
        "three columns\n",
        "indexed\n",
    );
    let run = source_run("vector_operators", VECTORS.as_bytes());
    assert_eq!((run.code, run.stdout.as_str()), (101, lines), "{}", run.stderr);
    assert!(run.stderr.starts_with("trap: bounds at "), "{}", run.stderr);
    assert!(
        run.stderr.lines().next().is_some_and(|line| line.ends_with(":16:17")),
        "at the index's `[`: {}",
        run.stderr
    );
}

/// Writes the 16 bytes of a three-lane vector, stored each way a program stores one.
const PADDING: &str = r#"scope main;

@c_import(.{ symbol = "write" })
const lanes_write: fn(descriptor: s32, lanes: *u32x3, count: u64) -> s64;

const Holder := struct {
    lanes: u32x3;
};

const main := fn() {
    let wide: u32x4 = .{ 0x41414141, 0x42424242, 0x43434343, 0x44444444 };
    let mut holder: Holder = .{ lanes = wide.xyz };
    let built := lanes_write(1, &holder.lanes, 16);
    holder.lanes = wide.wzy;
    let assigned := lanes_write(1, &holder.lanes, 16);
    holder.lanes.x = wide.x;
    holder.lanes.yz = wide.xx;
    let lane := lanes_write(1, &holder.lanes, 16);
};
"#;

#[test]
fn the_fourth_lane_of_a_three_lane_vector_stores_zero() {
    let run = source_run("vector_padding", PADDING.as_bytes());
    let stored = "AAAABBBBCCCC\0\0\0\0DDDDCCCCBBBB\0\0\0\0AAAAAAAAAAAA\0\0\0\0";
    assert_eq!((run.code, run.stdout.as_str()), (0, stored), "{}", run.stderr);
}
