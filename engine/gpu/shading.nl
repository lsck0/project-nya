//! Small functions shader functions share. They run on the CPU as well, so an effect can be checked without a GPU.
scope shading;

const math := scope "std/math";

/// Into 0 to 1.
pub const saturate := fn(value: f32) -> f32 {
    return math.clamp(value, 0.0 ..= 1.0);
};

pub const saturate := fn(color: f32x3) -> f32x3 {
    return .{ saturate(color.x), saturate(color.y), saturate(color.z) };
};

/// 0 at `start` and before, 1 at `end` and after, and level at both.
pub const smoothstep := fn(start: f32, end: f32, value: f32) -> f32 {
    let share := saturate((value - start) / (end - start));
    return share * share * (3.0 - 2.0 * share);
};

/// How bright the eye takes the color to be.
pub const brightness := fn(color: f32x3) -> f32 {
    return math.dot(color, .{ 0.2126, 0.7152, 0.0722 });
};

/// The color without its alpha multiplied in, black where nothing covers.
pub const unmultiplied := fn(color: f32x4) -> f32x3 {
    return if color.w <= 0.0 { .{ 0.0, 0.0, 0.0 } } else { .{
        color.x / color.w,
        color.y / color.w,
        color.z / color.w,
    } };
};
