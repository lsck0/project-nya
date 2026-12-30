//! Colours in sRGB, the values a picture file and a designer's tool write: 0.5 is the grey halfway between black and
//! white to the eye, not half the light. Every function here works on those values but
//! `contrast`, which measures light.
//!
//! ```nya
//! const .{ hex } := scope "std/color";
//! const BRAND := hex"#FF8800";
//! let hovered := BRAND.lightened(0.2);
//! ```
scope color;

const .{ convert, io, math, meta, text } := scope "std";
const error := scope "std/error";

/// Each channel is 0 to 1; one past it is brighter than a screen's white and stays so until `clamped`. The colour
/// is not multiplied by its alpha.
pub const Color := struct {
    red: f32 = 0.0;
    green: f32 = 0.0;
    blue: f32 = 0.0;
    alpha: f32 = 1.0;
};

pub const AQUA: Color = .{ red = 0.0, green = 1.0, blue = 1.0 };
pub const BEIGE: Color = .{ red = 0.961, green = 0.961, blue = 0.863 };
pub const BLACK: Color = .{ red = 0.0, green = 0.0, blue = 0.0 };
pub const BLUE: Color = .{ red = 0.0, green = 0.0, blue = 1.0 };
pub const BROWN: Color = .{ red = 0.545, green = 0.271, blue = 0.075 };
pub const CORAL: Color = .{ red = 1.0, green = 0.498, blue = 0.314 };
pub const CRIMSON: Color = .{ red = 0.863, green = 0.078, blue = 0.235 };
pub const CYAN: Color = .{ red = 0.0, green = 1.0, blue = 1.0 };
pub const DARK_GRAY: Color = .{ red = 0.25, green = 0.25, blue = 0.25 };
pub const GOLD: Color = .{ red = 1.0, green = 0.843, blue = 0.0 };
pub const GRAY: Color = .{ red = 0.5, green = 0.5, blue = 0.5 };
pub const GREEN: Color = .{ red = 0.0, green = 1.0, blue = 0.0 };
pub const INDIGO: Color = .{ red = 0.294, green = 0.0, blue = 0.510 };
pub const KHAKI: Color = .{ red = 0.941, green = 0.902, blue = 0.549 };
pub const LAVENDER: Color = .{ red = 0.902, green = 0.902, blue = 0.980 };
pub const LIGHT_GRAY: Color = .{ red = 0.75, green = 0.75, blue = 0.75 };
pub const LIME: Color = .{ red = 0.75, green = 1.0, blue = 0.0 };
pub const MAGENTA: Color = .{ red = 1.0, green = 0.0, blue = 1.0 };
pub const MAROON: Color = .{ red = 0.502, green = 0.0, blue = 0.0 };
pub const MINT: Color = .{ red = 0.596, green = 1.0, blue = 0.596 };
pub const NAVY: Color = .{ red = 0.0, green = 0.0, blue = 0.5 };
pub const OLIVE: Color = .{ red = 0.5, green = 0.5, blue = 0.0 };
pub const ORANGE: Color = .{ red = 1.0, green = 0.647, blue = 0.0 };
pub const PINK: Color = .{ red = 1.0, green = 0.412, blue = 0.706 };
pub const PURPLE: Color = .{ red = 0.5, green = 0.0, blue = 0.5 };
pub const RED: Color = .{ red = 1.0, green = 0.0, blue = 0.0 };
pub const SALMON: Color = .{ red = 0.980, green = 0.502, blue = 0.447 };
pub const SILVER: Color = .{ red = 0.75, green = 0.75, blue = 0.75 };
pub const SKY_BLUE: Color = .{ red = 0.529, green = 0.808, blue = 0.922 };
pub const TEAL: Color = .{ red = 0.0, green = 0.5, blue = 0.5 };
pub const TRANSPARENT: Color = .{ red = 0.0, green = 0.0, blue = 0.0, alpha = 0.0 };
pub const TURQUOISE: Color = .{ red = 0.251, green = 0.878, blue = 0.816 };
pub const VIOLET: Color = .{ red = 0.933, green = 0.510, blue = 0.933 };
pub const WHITE: Color = .{ red = 1.0, green = 1.0, blue = 1.0 };
pub const YELLOW: Color = .{ red = 1.0, green = 1.0, blue = 0.0 };

pub const Hsv := struct {
    /// In degrees, any turn of it: red at 0, green at 120, blue at 240.
    hue: f32 = 0.0;
    saturation: f32 = 0.0;
    value: f32 = 0.0;
    alpha: f32 = 1.0;
};

pub const Hsl := struct {
    hue: f32 = 0.0;
    saturation: f32 = 0.0;
    lightness: f32 = 0.0;
    alpha: f32 = 1.0;
};

/// `hex"#FF8800"`, or with an alpha `hex"FF880080"`, read while compiling.
pub const hex := fn($digits: String) -> Color {
    return switch Color.from_hex(digits) {
        case .value(color): { color };
        case .error(found): { meta.fail_at(digits, found.offset, f"expected {found.expected}") };
    };
};

/// Reads what `format` writes, which makes a colour one text in a settings file: `#F80`, `#FF8800` or `#FF880080` with
/// the alpha last, or the four numbers of a colour that such digits cannot hold, `(1.5, 0.2, 0, 1)`. Both forms are in
/// sRGB, as in CSS and in a picture program, so 0x80 is the grey halfway to the eye.
pub const Color.parse := fn(source: String) -> Result(Color, text.Unexpected) {
    if text.starts_with(source, "#") {
        return Color.from_hex(source);
    }
    if not text.starts_with(source, "(") or not text.ends_with(source, ")") {
        return .error(.{ offset = 0, expected = "`#` and hexadecimal digits, or four numbers in parentheses" });
    }
    let mut numbers: f32[4] = .{ 0.0, 0.0, 0.0, 0.0 };
    let mut count: u64 = 0;
    let mut offset: u64 = 1;
    for part in text.split(source[1 .. source.count - 1], ',') {
        if count == numbers.count {
            return .error(.{ offset, expected = "four numbers and no more" });
        }
        let mut leading: u64 = 0;
        while leading < part.count and text.is_space(part.bytes()[leading]) limit iterations part.count {
            leading += 1;
        }
        let .value(number) := f32.parse(text.trim(part)) else {
            return .error(.{ offset = offset + leading, expected = "a number" });
        };
        if not math.is_finite(number) {
            return .error(.{ offset = offset + leading, expected = "a finite number" });
        }
        numbers[count] = number;
        count += 1;
        offset += part.count + 1;
    }
    if count < numbers.count {
        return .error(.{ offset = source.count - 1, expected = "four numbers" });
    }
    return .value(.{ red = numbers[0], green = numbers[1], blue = numbers[2], alpha = numbers[3] });
};

/// The digits alone: three, each standing for two of its own, six, or eight with the alpha last, in either case and
/// after a `#` or not.
pub const Color.from_hex := fn(source: String) -> Result(Color, text.Unexpected) {
    let characters := source.bytes();
    let start: u64 = if text.starts_with(source, "#") { 1 } else { 0 };
    let count := characters.count - start;
    if count != 3 and count != 6 and count != 8 {
        return .error(.{ offset = characters.count, expected = "3, 6 or 8 hexadecimal digits" });
    }
    let mut packed: u32 = 0;
    for offset in start .. characters.count {
        let .some(value) := text.hex_digit_value(characters[offset]) else {
            return .error(.{ offset, expected = "a hexadecimal digit" });
        };
        packed = if count == 3 { (packed << 8) | (value * 0x11) } else { (packed << 4) | value };
    }
    return .value(Color.from_u32(if count == 8 { packed } else { (packed << 8) | 0xFF }));
};

pub const Color.from_bytes := fn(red: u8, green: u8, blue: u8, alpha: u8 = 255) -> Color {
    return .{
        red = f32.(red) / 255.0,
        green = f32.(green) / 255.0,
        blue = f32.(blue) / 255.0,
        alpha = f32.(alpha) / 255.0,
    };
};

/// `0xRRGGBBAA`.
pub const Color.from_u32 := fn(packed: u32) -> Color {
    return Color.from_bytes(
        convert.truncate(u8, packed >> 24),
        convert.truncate(u8, packed >> 16),
        convert.truncate(u8, packed >> 8),
        convert.truncate(u8, packed),
    );
};

/// `0xRRGGBBAA`, each channel clamped and to the nearest of its 256 steps, a NaN to 0.
pub const Color.to_u32 := fn(color: Color) -> u32 {
    let mut packed: u32 = 0;
    for channel in color.clamped().channels() {
        packed = (packed << 8) | convert.saturate(u32, *channel * 255.0 + 0.5);
    }
    return packed;
};

/// Red, green, blue and alpha as `x` to `w`: what a shader takes.
pub const Color.to_vector := fn(color: Color) -> f32x4 {
    return .{ color.red, color.green, color.blue, color.alpha };
};

pub const Color.from_vector := fn(channels: f32x4) -> Color {
    return .{ red = channels.x, green = channels.y, blue = channels.z, alpha = channels.w };
};

const Color.channels := fn(color: Color) -> f32[4] {
    return .{ color.red, color.green, color.blue, color.alpha };
};

/// `#FF8800`, or `#FF880080` where the alpha is not full, for a colour of 8-bit channels, and else its numbers,
/// `(1.5, 0.2, 0, 1)`, so none is shown as another.
pub const Color.format := fn(color: *Color, out: *mut io.Writer, options: text.Options) -> Result(void, error.Error) {
    _ = options;
    let packed := color.to_u32();
    if Color.from_u32(packed).channels() ~= color.channels() {
        if (packed & 0xFF) == 0xFF {
            out.write(f"#{packed >> 8:0>6X}")!;
        } else {
            out.write(f"#{packed:0>8X}")!;
        }
    } else {
        out.write(f"({color.red}, {color.green}, {color.blue}, {color.alpha})")!;
    }
};

pub const Color.from_hsv := fn(hsv: Hsv) -> Color {
    let chroma := hsv.value * hsv.saturation;
    let least := hsv.value - chroma;
    // Of six stretches of 60 degrees, in each one channel is full, one is empty and one runs between them.
    let place := turn_wrap(hsv.hue) / 60.0;
    let between := chroma * (1.0 - math.abs(math.fmod(place, 2.0) - 1.0));
    let tint: f32x3 = if place < 1.0 {
        .{ chroma, between, 0.0 }
    } else if place < 2.0 {
        .{ between, chroma, 0.0 }
    } else if place < 3.0 {
        .{ 0.0, chroma, between }
    } else if place < 4.0 {
        .{ 0.0, between, chroma }
    } else if place < 5.0 {
        .{ between, 0.0, chroma }
    } else {
        .{ chroma, 0.0, between }
    };
    return Color.from_vector(.{ tint + least, hsv.alpha });
};

pub const Color.to_hsv := fn(color: Color) -> Hsv {
    let most := math.max(math.max(color.red, color.green), color.blue);
    let least := math.min(math.min(color.red, color.green), color.blue);
    return .{
        hue = hue_of(color, most, most - least),
        saturation = if most > 0.0 { (most - least) / most } else { 0.0 },
        value = most,
        alpha = color.alpha,
    };
};

pub const Color.from_hsl := fn(hsl: Hsl) -> Color {
    // The same six stretches, around the lightness instead of below the value.
    let chroma := hsl.saturation * (1.0 - math.abs(2.0 * hsl.lightness - 1.0));
    let value := hsl.lightness + chroma * 0.5;
    return Color.from_hsv(
        .{ hue = hsl.hue, saturation = if value > 0.0 { chroma / value } else { 0.0 }, value, alpha = hsl.alpha },
    );
};

pub const Color.to_hsl := fn(color: Color) -> Hsl {
    let most := math.max(math.max(color.red, color.green), color.blue);
    let least := math.min(math.min(color.red, color.green), color.blue);
    let lightness := (most + least) * 0.5;
    let room := 1.0 - math.abs(2.0 * lightness - 1.0);
    let saturation := if most <= least {
        0.0
    } else if room > 0.0 {
        (most - least) / room
    } else {
        1.0
    };
    return .{ hue = hue_of(color, most, most - least), saturation, lightness, alpha = color.alpha };
};

/// 0 for a grey, which has none.
const hue_of := fn(color: Color, most: f32, spread: f32) -> f32 {
    if not (spread > 0.0) {
        return 0.0;
    }
    let place := if most == color.red {
        (color.green - color.blue) / spread
    } else if most == color.green {
        (color.blue - color.red) / spread + 2.0
    } else {
        (color.red - color.green) / spread + 4.0
    };
    return turn_wrap(place * 60.0);
};

/// Into 0 to 360, the end not in it.
const turn_wrap := fn(degrees: f32) -> f32 {
    let rest := math.fmod(degrees, 360.0);
    let wrapped := if rest < 0.0 { rest + 360.0 } else { rest };
    // A rest a hair below zero rounds up onto the whole turn.
    return if wrapped >= 360.0 { 0.0 } else { wrapped };
};

pub const Color.clamped := fn(color: Color) -> Color {
    return Color.from_vector(
        math.clamp(color.to_vector(), f32x4.{ 0.0, 0.0, 0.0, 0.0 } ..= f32x4.{ 1.0, 1.0, 1.0, 1.0 }),
    );
};

/// This colour laid over `below`, each seen through as its alpha says.
pub const Color.over := fn(color: Color, below: Color) -> Color {
    let below_share := below.alpha * (1.0 - color.alpha);
    let alpha := color.alpha + below_share;
    if alpha <= 0.0 {
        return TRANSPARENT;
    }
    let mixed := (color.to_vector().xyz * color.alpha + below.to_vector().xyz * below_share) / alpha;
    return Color.from_vector(.{ mixed, alpha });
};

/// From this one at a `share` of 0 to `other` at 1, which is as far as it goes. The alpha is mixed too.
pub const Color.mixed := fn(color: Color, other: Color, share: f32) -> Color {
    let held := math.clamp(share, 0.0 ..= 1.0);
    return Color.from_vector(color.to_vector() * (1.0 - held) + other.to_vector() * held);
};

/// Toward black, which it is at an `amount` of 1.
pub const Color.darkened := fn(color: Color, amount: f32) -> Color {
    return color.mixed(.{ alpha = color.alpha }, amount);
};

/// Toward white, which it is at an `amount` of 1.
pub const Color.lightened := fn(color: Color, amount: f32) -> Color {
    return color.mixed(.{ red = 1.0, green = 1.0, blue = 1.0, alpha = color.alpha }, amount);
};

/// Its alpha times `opacity`: how the colour looks in something that fades.
pub const Color.faded := fn(color: Color, opacity: f32) -> Color
requires opacity >= 0.0 and opacity <= 1.0
{
    let mut result := color;
    result.alpha *= opacity;
    return result;
};

pub const Color.inverted := fn(color: Color) -> Color {
    return .{ red = 1.0 - color.red, green = 1.0 - color.green, blue = 1.0 - color.blue, alpha = color.alpha };
};

pub const Color.hue_turned := fn(color: Color, degrees: f32) -> Color {
    let mut hsv := color.to_hsv();
    hsv.hue += degrees;
    return Color.from_hsv(hsv);
};

/// Its saturation times `factor`: 0 takes the colour out, above 1 it glows.
pub const Color.saturated := fn(color: Color, factor: f32) -> Color {
    let mut hsv := color.to_hsv();
    hsv.saturation = math.clamp(hsv.saturation * factor, 0.0 ..= 1.0);
    return Color.from_hsv(hsv);
};

/// How bright it looks, weighing green most, by the stored values: quick, and good for a grey picture. `contrast`
/// weighs the light itself.
pub const Color.luminance := fn(color: Color) -> f32 {
    return weighed(color.to_vector().xyz);
};

pub const Color.greyed := fn(color: Color) -> Color {
    let grey := color.luminance();
    return .{ red = grey, green = grey, blue = grey, alpha = color.alpha };
};

/// WCAG 2.2's contrast ratio, from 1 to 21, whichever is the lighter: small text needs 4.5. The alphas are not
/// looked at.
pub const Color.contrast := fn(color: Color, other: Color) -> f32 {
    let first := weighed(light_of(color));
    let second := weighed(light_of(other));
    return (math.max(first, second) + 0.05) / (math.min(first, second) + 0.05);
};

const weighed := fn(channels: f32x3) -> f32 {
    return math.dot(channels, f32x3.{ 0.2126, 0.7152, 0.0722 });
};

const light_of := fn(color: Color) -> f32x3 {
    return math.lanes_map(
        color.clamped().to_vector().xyz,
        fn(channel) if channel <= 0.04045 { channel / 12.92 } else { math.pow((channel + 0.055) / 1.055, 2.4) },
    );
};
