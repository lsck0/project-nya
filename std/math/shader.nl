//! What `std/math` computes over `f32` inside a shader: the GPU's own instruction where it has one, and `f32`
//! arithmetic around them where it has none, since a shader has no `f64`, R-091. Their last bits differ from the CPU's
//! and from one GPU to the next.
scope shader;

@intrinsic("shader.absolute") pub const absolute: fn(x: f32) -> f32;
@intrinsic("shader.square_root") pub const square_root: fn(x: f32) -> f32;
@intrinsic("shader.sine") pub const sine: fn(x: f32) -> f32;
@intrinsic("shader.cosine") pub const cosine: fn(x: f32) -> f32;
@intrinsic("shader.tangent") pub const tangent: fn(x: f32) -> f32;
@intrinsic("shader.arcsine") pub const arcsine: fn(x: f32) -> f32;
@intrinsic("shader.arccosine") pub const arccosine: fn(x: f32) -> f32;
@intrinsic("shader.arctangent") pub const arctangent: fn(x: f32) -> f32;
@intrinsic("shader.sine_hyperbolic") pub const sine_hyperbolic: fn(x: f32) -> f32;
@intrinsic("shader.cosine_hyperbolic") pub const cosine_hyperbolic: fn(x: f32) -> f32;
@intrinsic("shader.tangent_hyperbolic") pub const tangent_hyperbolic: fn(x: f32) -> f32;
@intrinsic("shader.exponential") pub const exponential: fn(x: f32) -> f32;
@intrinsic("shader.exponential_2") pub const exponential_2: fn(x: f32) -> f32;
@intrinsic("shader.logarithm") pub const logarithm: fn(x: f32) -> f32;
@intrinsic("shader.logarithm_2") pub const logarithm_2: fn(x: f32) -> f32;
@intrinsic("shader.floor") pub const floor: fn(x: f32) -> f32;
@intrinsic("shader.ceil") pub const ceil: fn(x: f32) -> f32;
@intrinsic("shader.truncate") pub const truncate: fn(x: f32) -> f32;
@intrinsic("shader.round_even") pub const round_even: fn(x: f32) -> f32;
@intrinsic("shader.power") pub const power: fn(base: f32, exponent: f32) -> f32;
@intrinsic("shader.arctangent_2") pub const arctangent_2: fn(y: f32, x: f32) -> f32;

const LOG_10_OF_2: f32 = 0.30102999566398119521;
const TURN: f32 = 6.28318530717958647693;
/// Half of the logarithm of one turn.
const LN_TURN_HALF: f32 = 0.91893853320467274178;
/// From here on the first two terms of Stirling's series are enough for an `f32`.
const STIRLING_FROM: f32 = 8.0;

/// A GPU may lose the sign of a zero, and then `sign` counts as positive.
pub const copy_sign := fn(x: f32, sign: f32) -> f32 {
    return if sign < 0.0 { -absolute(x) } else { absolute(x) };
};

pub const round := fn(x: f32) -> f32 {
    let whole := truncate(x);
    return if absolute(x - whole) >= 0.5 { whole + copy_sign(1.0, x) } else { whole };
};

/// Off by the error of `x / divisor`, so by a whole `divisor` where that is close to a whole number.
pub const remainder := fn(x: f32, divisor: f32) -> f32 {
    return x - divisor * truncate(x / divisor);
};

pub const hypotenuse := fn(x: f32, y: f32) -> f32 {
    let longer := if absolute(x) > absolute(y) { absolute(x) } else { absolute(y) };
    let shorter := if absolute(x) > absolute(y) { absolute(y) } else { absolute(x) };
    if longer == 0.0 {
        return 0.0;
    }
    let share := shorter / longer;
    return longer * square_root(1.0 + share * share);
};

/// The power, made better by one step of Newton's method.
pub const cube_root := fn(x: f32) -> f32 {
    let size := absolute(x);
    if size == 0.0 {
        return x;
    }
    let root := power(size, 1.0 / 3.0);
    return copy_sign(root - (root * root * root - size) / (3.0 * root * root), x);
};

pub const exponential_minus_1 := fn(x: f32) -> f32 {
    if absolute(x) >= 0.5 {
        return exponential(x) - 1.0;
    }
    // The series up to the seventh power; what is left out is below the last bit here.
    let inner := 1.0 + x / 5.0 * (1.0 + x / 6.0 * (1.0 + x / 7.0));
    return x * (1.0 + x / 2.0 * (1.0 + x / 3.0 * (1.0 + x / 4.0 * inner)));
};

/// Near zero twice the inverse hyperbolic tangent of `x / (2 + x)`, whose series cancels nothing: a GPU may rearrange a
/// sum, so what `1 + x` rounds away cannot be measured and made up for.
pub const logarithm_plus_1 := fn(x: f32) -> f32 {
    if absolute(x) >= 0.25 {
        return logarithm(1.0 + x);
    }
    // The series up to the seventh power; what is left out is below the last bit here.
    let ratio := x / (2.0 + x);
    let square := ratio * ratio;
    return 2.0 * ratio * (1.0 + square * (1.0 / 3.0 + square * (1.0 / 5.0 + square * (1.0 / 7.0))));
};

/// Off by about the angle's own last bit for each turn in it.
pub const angle_wrap := fn(angle: f32) -> f32 {
    return angle - TURN * floor(angle / TURN + 0.5);
};

pub const logarithm_10 := fn(x: f32) -> f32 {
    return logarithm_2(x) * LOG_10_OF_2;
};

/// Of an `x` above zero. Stirling's series, after steps up to where it holds.
pub const logarithm_gamma := fn(x: f32) -> f32 {
    let mut above := x;
    let mut product: f32 = 1.0;
    while above < STIRLING_FROM limit iterations 8 {
        product *= above;
        above += 1.0;
    }
    let series := 1.0 / (12.0 * above) - 1.0 / (360.0 * above * above * above);
    return (above - 0.5) * logarithm(above) - above + LN_TURN_HALF + series - logarithm(product);
};
