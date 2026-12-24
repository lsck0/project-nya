//! Many small images on one texture. Nothing here has an effect, so a program lays out its atlas while compiling and
//! holds the result as a constant, with the place of each image a constant too:
//!
//! ```nya
//! const Icon := enum u8 { sword; shield; potion; };
//! const ICONS := atlas.compose(
//!     .{
//!         png.decode(file.embed("sword.png"), meta.arena())!,
//!         png.decode(file.embed("shield.png"), meta.arena())!,
//!         png.decode(file.embed("potion.png"), meta.arena())!,
//!     },
//!     .{},
//!     meta.arena(),
//! )!;
//! ```
//!
//! What bounds it there is what bounds `engine/asset/png`, the steps one constant may take, R-080, and that images other
//! than PNG are read by a C library, which no constant reaches.
scope atlas;

const arena := scope "std/arena";
const convert := scope "std/convert";
const image := scope "engine/asset/image";
const iter := scope "std/iter";
const math := scope "std/math";
const png := scope "engine/asset/png";
const slice := scope "std/slice";
const storage := scope "std/memory";

pub const Options := struct {
    /// Free pixels between two images and at the edges.
    padding: u32 = 1;
    /// Repeats each image's edge into its padding, so a smooth sampler mixes in no neighbour. Wants a padding, of which
    /// each of two neighbours then has its own.
    extrudes: b8 = false;
    /// Neither side grows past it. Both are powers of two.
    side_max: u32 = 4096;
    /// Colour times alpha, as `TextureOptions.is_premultiplied`.
    is_premultiplied: b8 = true;
};

/// Where an image lies, in pixels.
pub const Place := struct {
    x: u32;
    y: u32;
    width: u32;
    height: u32;
};

pub const Layout := struct {
    width: u32;
    height: u32;
    /// In the order of the sizes given.
    places: Slice(*Place);
};

pub const Error := union {
    out_of_memory;
    /// Not within `Options.side_max`.
    too_large;
};

/// Rows of images, the tallest first, on the smallest texture that takes them. For images of like heights, as icons and
/// frames are, little is left free.
pub const lay_out := fn(sizes: Slice(*u32x2), options: Options, memory: *mut arena.Arena) -> Result(Layout, Error)
requires options.side_max > 0 and (options.side_max & (options.side_max - 1)) == 0
{
    let order := memory.push_uninitialized(u32, sizes.count)!;
    let mut width: u32 = 1;
    for (index, size) in sizes |> iter.enumerate() {
        order[index] = convert.exact(u32, index);
        if size.x > options.side_max or size.y > options.side_max {
            return .error(.too_large);
        }
        while width < size.x + 2 * options.padding limit iterations 32 {
            width *= 2;
        }
    }
    slice.sort_by(order, fn[sizes](left, right) sizes[*left].y > sizes[*right].y);
    let places := memory.push_uninitialized(Place, sizes.count)!;
    while width <= options.side_max limit iterations 32 {
        let used := rows_fill(sizes, order, width, options, places);
        let mut height: u32 = 1;
        while u64.(height) < used limit iterations 64 {
            height *= 2;
            if height > options.side_max {
                break;
            }
        }
        // Wider only as long as it is taller than wide, or a few images would lie in one long row.
        let is_last := width == options.side_max;
        if height <= options.side_max and (height <= width or is_last) {
            return .value(.{ width, height, places });
        }
        width *= 2;
    }
    return .error(.too_large);
};

/// How high the rows get at this width.
const rows_fill := fn(
    sizes: Slice(*u32x2),
    order: Slice(*u32),
    width: u32,
    options: Options,
    places: Slice(*mut Place),
) -> u64 {
    let padding := options.padding;
    let between := if options.extrudes { 2 * padding } else { padding };
    let mut x := padding;
    let mut y := u64.(padding);
    let mut row_height: u32 = 0;
    for index in order {
        let size := sizes[*index];
        if x + size.x + padding > width and x > padding {
            x = padding;
            y += u64.(row_height) + between;
            row_height = 0;
        }
        // A height past `u32` is past every texture too, and `lay_out` refuses it.
        places[*index] = .{ x, y = convert.truncate(u32, y), width = size.x, height = size.y };
        x += size.x + between;
        row_height = math.max(row_height, size.y);
    }
    return y + row_height + padding;
};

pub const Atlas := struct {
    /// `asset.Pixels` or `gpu.Copy.texture` take it.
    image: png.Image;
    places: Slice(*Place);
};

/// The images on one, what is free being transparent.
pub const compose := fn(images: Slice(*png.Image), options: Options, memory: *mut arena.Arena) -> Result(Atlas, Error)
requires (not options.extrudes or options.padding > 0)
{
    let sizes := memory.push_uninitialized(u32x2, images.count)!;
    for (index, part) in images |> iter.enumerate() {
        sizes[index] = .{ part.width, part.height };
    }
    let layout := lay_out(sizes, options, memory)!;
    let row_bytes := u64.(layout.width) * 4;
    let pixels := memory.push_slice(u8, row_bytes * layout.height)!;
    for (index, part) in images |> iter.enumerate() {
        let place := layout.places[index];
        for y in 0 .. place.height {
            let from := u64.(y) * place.width * 4;
            let onto := u64.(place.y + y) * row_bytes + u64.(place.x) * 4;
            let bytes := u64.(place.width) * 4;
            storage.copy(pixels[onto .. onto + bytes], part.pixels[from .. from + bytes]);
        }
        if options.extrudes and place.width > 0 and place.height > 0 {
            edge_repeat(pixels, layout.width, place);
        }
    }
    if options.is_premultiplied {
        image.premultiply(pixels);
    }
    return .value(.{ image = .{ width = layout.width, height = layout.height, pixels }, places = layout.places });
};

/// One pixel outward on every side, the corners among them.
const edge_repeat := fn(pixels: Slice(*mut u8), width: u32, place: Place) {
    let at := fn[width](x: u32, y: u32) (u64.(y) * width + x) * 4;
    for y in place.y .. place.y + place.height {
        pixel_copy(pixels, at(place.x, y), at(place.x - 1, y));
        pixel_copy(pixels, at(place.x + place.width - 1, y), at(place.x + place.width, y));
    }
    for x in place.x - 1 .. place.x + place.width + 1 {
        pixel_copy(pixels, at(x, place.y), at(x, place.y - 1));
        pixel_copy(pixels, at(x, place.y + place.height - 1), at(x, place.y + place.height));
    }
};

const pixel_copy := fn(pixels: Slice(*mut u8), from: u64, onto: u64) {
    for channel in u64.(0) .. 4 {
        pixels[onto + channel] = pixels[from + channel];
    }
};

/// The corners of `place` as a sampler takes them, 0 to 1: the low one, then the high one.
pub const Atlas.uv := fn(atlas: *Atlas, place: Place) -> f32x4 {
    let across := 1.0 / convert.exact(f32, atlas.image.width);
    let down := 1.0 / convert.exact(f32, atlas.image.height);
    return .{
        convert.exact(f32, place.x) * across,
        convert.exact(f32, place.y) * down,
        convert.exact(f32, place.x + place.width) * across,
        convert.exact(f32, place.y + place.height) * down,
    };
};
