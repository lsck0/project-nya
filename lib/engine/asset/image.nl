//! Images as textures. The file is checked while compiling; its pixels are decoded by a loader thread through SDL_image,
//! or, for a PNG and where the options say so, by the compiler, so the program holds them ready.
scope image;

const arena := scope "std/arena";
const asset := scope "engine/asset";
const blocks := scope "engine/asset/blocks";
const .{ Color, WHITE } := scope "std/color";
const convert := scope "std/convert";
const gpu := scope "engine/gpu";
const job := scope "std/job";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const png := scope "engine/asset/png";
const sdl := scope "sdl";
const sdl_image := scope "sdl_image";
const storage := scope "std/memory";
const text := scope "std/text";

pub const Compression := enum u8 {
    /// Four bytes a pixel.
    none;
    /// Half a byte a pixel, without alpha.
    bc1;
    /// One byte a pixel.
    bc3;
};

/// When the pixels are worked out of the file.
pub const Moment := enum u8 {
    /// By a loader thread. The program carries the file as it is, which is small.
    loading;
    /// By the compiler, a PNG alone, `engine/asset/png`. The program carries the pixels, four bytes each or as
    /// `compression` says, and has nothing to decode.
    compiling;
};

pub const TextureOptions := struct {
    sampler: gpu.SamplerOptions = .{};
    /// Left out, with a line in the log, where the device cannot sample it or a side is no multiple of four.
    compression: Compression = .none;
    /// Smaller versions for drawing it smaller, made by the GPU. A compressed image has none.
    has_levels: b8 = false;
    /// Colour times alpha, which every blend of `engine/gpu` expects. False for what is no colour, as normals.
    is_premultiplied: b8 = true;
    decode: Moment = .loading;
    /// The size to draw a vector image within, `.none` for the size its file names. Other images ignore it.
    size: ?u32x2 = .none;
    /// What `currentColor` stands for in a vector image, without its alpha. White takes any tint.
    color: Color = WHITE;
};

/// Each pixel a square however large it is drawn: `asset.image("hero.png", asset.PIXEL_ART)`.
pub const PIXEL_ART: TextureOptions = .{ sampler = .{ filter = .nearest } };

pub const Texture := struct {
    /// `.none` in a program without a `gpu.Device`.
    texture: ?gpu.Texture = .none;
    size: u32x2;
    format: Compression;
    /// Kept only where there is no texture.
    pixels: Slice(*u8) = .{};
    /// Until `upload`.
    staged: Slice(*u8) = .{};
    options: TextureOptions;
    name: String;
};

pub const Texture.Options := TextureOptions;
pub const Texture.asset_name := "texture";

pub const Texture.Facts := struct {
    kind: FileKind;
    /// `.none` for a vector image, whose size depends on the options.
    size: ?u32x2;
    /// The rows as the GPU takes them, when the compiler decoded them.
    pixels: Slice(*u8) = .{};
    format: Compression = .none;
};

pub const FileKind := enum u8 { png; jpeg; gif; bmp; webp; qoi; svg; };

const Magic := struct {
    kind: FileKind;
    at: u64;
    bytes: String;
};

const MAGICS: Magic[_] = .{
    .{ kind = .png, at = 0, bytes = "\x89PNG\r\n\x1A\n" },
    .{ kind = .jpeg, at = 0, bytes = "\xFF\xD8\xFF" },
    .{ kind = .gif, at = 0, bytes = "GIF8" },
    .{ kind = .bmp, at = 0, bytes = "BM" },
    // Behind `RIFF` and a length, which `file_kind` looks at too.
    .{ kind = .webp, at = 8, bytes = "WEBP" },
    .{ kind = .qoi, at = 0, bytes = "qoif" },
};

/// What the first bytes say the file is, whatever its name ends in.
pub const file_kind := fn(content: Slice(*u8)) -> ?FileKind {
    for magic in MAGICS {
        let end := magic.at + magic.bytes.count;
        let is_found := content.count >= end and content[magic.at .. end] == magic.bytes.bytes();
        if is_found and (magic.kind != .webp or content[0 .. 4] == "RIFF".bytes()) {
            return .some(magic.kind);
        }
    }
    // An XML declaration, a doctype and comments may stand in front of it.
    let head := content[0 .. math.min(content.count, 4096)];
    return if text.contains(head, "<svg".bytes()) { .some(.svg) } else { .none };
};

const UNKNOWN := "the file is no PNG, JPEG, GIF, BMP, WebP, QOI or SVG image";

/// What the head of the file says, before anything is decoded, since a small file can name a picture that fills the
/// memory: `decode` asks `Loading.decoding_begin` for room by it. For a vector image the size it is drawn at.
const size_read := fn(kind: FileKind, content: Slice(*u8), options: *TextureOptions) -> Result(u32x2, String) {
    let found: ?u32x2 = switch kind {
        case .png: {
            switch png.header(content) {
                case .value(header): { .some(.{ header.width, header.height }) };
                case .error(reason): { return .error(png_words(reason)); };
            }
        };
        case .jpeg: { jpeg_size(content) };
        case .gif: { gif_size(content) };
        case .bmp: { bmp_size(content) };
        case .webp: { webp_size(content) };
        case .qoi: { size_of(big(content, 4, 4), big(content, 8, 4)) };
        case .svg: { if options.size is .some { options.size } else { svg_size(content) } };
    };
    let .some(size) := found else {
        return .error("the image names no size");
    };
    if size.x == 0 or size.y == 0 or math.max(size.x, size.y) > png.SIDE_MAX {
        return .error(f"the image is {size.x} by {size.y} pixels, and a side holds 1 to {png.SIDE_MAX}");
    }
    return .value(size);
};

const size_of := fn(width: u32, height: u32) -> ?u32x2 {
    return if width > 0 and height > 0 { .some(.{ width, height }) } else { .none };
};

/// Up to four bytes as a number, the lowest first, and 0 past the end of the file.
const little := fn(content: Slice(*u8), at: u64, count: u64) -> u32 {
    let mut value: u32 = 0;
    if content.count >= count and at <= content.count - count {
        for index in 0 .. count {
            value |= u32.(content[at + index]) << convert.exact(u32, index * 8);
        }
    }
    return value;
};

/// The same with the highest first.
const big := fn(content: Slice(*u8), at: u64, count: u64) -> u32 {
    let mut value: u32 = 0;
    if content.count >= count and at <= content.count - count {
        for index in 0 .. count {
            value = (value << 8) | content[at + index];
        }
    }
    return value;
};

/// The canvas, or the first frame where that is larger, since both are taken from memory.
const gif_size := fn(content: Slice(*u8)) -> ?u32x2 {
    let mut width := little(content, 6, 2);
    let mut height := little(content, 8, 2);
    let form := little(content, 10, 1);
    // Behind the canvas and its colours, of which there are 2 to 256.
    let colors: u64 = if (form & 0x80) != 0 { u64.(3) << ((form & 7) + 1) } else { 0 };
    let mut at := 13 + colors;
    // Extensions in front of the frame, each a run of blocks that ends with an empty one.
    while little(content, at, 1) == 0x21 limit none {
        at += 2;
        while little(content, at, 1) != 0 limit none {
            at += little(content, at, 1) + 1;
        }
        at += 1;
    }
    if little(content, at, 1) != 0x2C {
        return .none;
    }
    width = math.max(width, little(content, at + 5, 2));
    height = math.max(height, little(content, at + 7, 2));
    return size_of(width, height);
};

const bmp_size := fn(content: Slice(*u8)) -> ?u32x2 {
    // The oldest header counts in two bytes.
    if little(content, 14, 4) == 12 {
        return size_of(little(content, 18, 2), little(content, 20, 2));
    }
    let height := little(content, 22, 4);
    // Below zero where the rows run from the top.
    return size_of(little(content, 18, 4), if height >= 0x80000000 { ~height + 1 } else { height });
};

const webp_size := fn(content: Slice(*u8)) -> ?u32x2 {
    if content.count < 30 {
        return .none;
    }
    let form := content[12 .. 16];
    if form == "VP8X".bytes() {
        return size_of(little(content, 24, 3) + 1, little(content, 27, 3) + 1);
    }
    if form == "VP8L".bytes() {
        let bits := little(content, 21, 4);
        return size_of((bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1);
    }
    return size_of(little(content, 26, 2) & 0x3FFF, little(content, 28, 2) & 0x3FFF);
};

/// The value of one attribute in the first tag of `tag`.
const attribute := fn(tag: String, name: String) -> ?String {
    let mut rest := tag;
    while let .some((before, after)) := text.cut(rest, '=') limit none {
        let value := text.trim(after);
        let mark := if text.starts_with(value, "'") { "'" } else { "\"" };
        if not text.starts_with(value, mark) {
            return .none;
        }
        let .some((held, behind)) := text.cut(value[1..], mark) else {
            return .none;
        };
        let mut key: String = "";
        for word in text.fields(before) {
            key = word;
        }
        if key == name {
            return .some(held);
        }
        rest = behind;
    }
    return .none;
};

/// In pixels, of which 96 are an inch. `.none` for a share of something else, as `100%` is.
const svg_length := fn(value: String) -> ?f32 {
    let .value((number, unit)) := f32.parse_prefix(text.trim(value)) else {
        return .none;
    };
    let scale: f32 = switch text.trim(unit) {
        case "", "px": { 1.0 };
        case "in": { 96.0 };
        case "cm": { 96.0 / 2.54 };
        case "mm": { 96.0 / 25.4 };
        case "pt": { 96.0 / 72.0 };
        case "pc": { 16.0 };
        case _: { return .none; };
    };
    return if number > 0.0 { .some(number * scale) } else { .none };
};

/// By the width and height of the outermost element, and by its `viewBox` where one is missing.
const svg_size := fn(content: Slice(*u8)) -> ?u32x2 {
    let .value(words) := text.from_utf8(content) else {
        return .none;
    };
    let .some((_, behind)) := text.cut(words, "<svg") else {
        return .none;
    };
    let .some((tag, _)) := text.cut(behind, '>') else {
        return .none;
    };
    let mut box: (?f32)[4] = .{};
    if let .some(view) := attribute(tag, "viewBox") {
        let mut count: u64 = 0;
        for part in text.split(view, ',') {
            for word in text.fields(part) {
                if count < box.count {
                    box[count] = svg_length(word);
                }
                count += 1;
            }
        }
    }
    let width := if let .some(named) := attribute(tag, "width") { svg_length(named) } else { .none };
    let height := if let .some(named) := attribute(tag, "height") { svg_length(named) } else { .none };
    if let .some(across) := (if width is .some { width } else { box[2] })
        and let .some(down) := (if height is .some { height } else { box[3] })
        {
            return size_of(convert.saturate(u32, math.ceil(across)), convert.saturate(u32, math.ceil(down)));
        }
    return .none;
};

pub const Texture.check := fn(content: Slice(*u8), options: *TextureOptions) -> Result(Texture.Facts, String) {
    let .some(kind) := file_kind(content) else {
        return .error(UNKNOWN);
    };
    let size := size_read(kind, content, options)!;
    let mut facts: Texture.Facts = .{ kind, size = if kind == .svg { .none } else { .some(size) } };
    if options.decode == .loading {
        return .value(facts);
    }
    if kind != .png {
        return .error("only a PNG can be decoded while compiling, as no C library runs there");
    }
    let found := switch png.decode(content, meta.arena()) {
        case .value(found): { found };
        case .error(reason): { return .error(png_words(reason)); };
    };
    let mut decoded: Decoded = .{ pixels = found.pixels, size = .{ found.width, found.height } };
    let .value(prepared) := prepare(&mut decoded, options, true, meta.arena()) else {
        return .error("the pixels do not fit the compiler's memory");
    };
    facts.pixels = prepared.pixels;
    facts.format = prepared.format;
    return .value(facts);
};

const png_words := fn(reason: png.Error) -> String {
    return switch reason {
        case .out_of_memory: { "the image does not fit the memory it is decoded in" };
        case .malformed(words): { words };
    };
};

/// Out of the first frame header, any of the thirteen kinds.
const jpeg_size := fn(content: Slice(*u8)) -> ?u32x2 {
    let mut at: u64 = 2;
    while content.count - at >= 9 limit none {
        if content[at] != 0xFF {
            return .none;
        }
        let marker := content[at + 1];
        // Fill bytes before a marker.
        if marker == 0xFF {
            at += 1;
            continue;
        }
        let is_table := marker == 0xC4 or marker == 0xC8 or marker == 0xCC;
        if marker >= 0xC0 and marker <= 0xCF and not is_table {
            let height := (u32.(content[at + 5]) << 8) | content[at + 6];
            let width := (u32.(content[at + 7]) << 8) | content[at + 8];
            return if width > 0 and height > 0 { .some(.{ width, height }) } else { .none };
        }
        let length := (u64.(content[at + 2]) << 8) | content[at + 3];
        if length < 2 or content.count - at - 2 < length {
            return .none;
        }
        at += 2 + length;
    }
    return .none;
};

/// RGBA, one byte each, the rows without gaps.
pub const Decoded := struct {
    pixels: Slice(*mut u8);
    size: u32x2;
} requires size.x <= png.SIDE_MAX and size.y <= png.SIDE_MAX and pixels.count == u64.(size.x) * size.y * 4;

/// Pixels in the form the GPU takes.
pub const Prepared := struct {
    pixels: Slice(*u8);
    format: Compression;
};

/// Multiplies and compresses as `options` say. Shared by the compiler, the loaders and the meshes' textures.
pub const prepare := fn(
    decoded: *mut Decoded,
    options: *TextureOptions,
    has_blocks: b8,
    memory: *mut arena.Arena,
    jobs: ?*mut job.Pool = .none,
) -> Result(Prepared, arena.OutOfMemory) {
    let width := decoded.size.x;
    let height := decoded.size.y;
    let is_fitting := has_blocks and blocks.is_fitting(width, height);
    let format := if is_fitting { options.compression } else { .none };
    // BC1 drops alpha, so its colour stays as it is.
    if options.is_premultiplied and format != .bc1 {
        premultiply(decoded.pixels);
    }
    let .some(kind) := block_format(format) else {
        return .value(.{ pixels = decoded.pixels, format });
    };
    let packed := memory.push_uninitialized(u8, blocks.size_bytes(kind, width, height))!;
    blocks.encode(kind, decoded.pixels, width, height, packed, jobs);
    return .value(.{ pixels = packed, format });
};

pub const premultiply := fn(pixels: Slice(*mut u8))
requires pixels.count % 4 == 0
{
    for pixel in 0 .. pixels.count / 4 {
        let at := pixel * 4;
        let alpha := u32.(pixels[at + 3]);
        // Opaque colour stays as it is, which most of a texture is.
        if alpha == 255 {
            continue;
        }
        if alpha == 0 {
            pixels[at] = 0;
            pixels[at + 1] = 0;
            pixels[at + 2] = 0;
            continue;
        }
        pixels[at] = channel_scale(pixels[at], alpha);
        pixels[at + 1] = channel_scale(pixels[at + 1], alpha);
        pixels[at + 2] = channel_scale(pixels[at + 2], alpha);
    }
};

/// `channel * alpha / 255` rounded to nearest, without a division: exact for every channel and alpha of a byte, which
/// `(channel * alpha + 127) / 255` also is.
const channel_scale := fn(channel: u8, alpha: u32) -> u8 {
    let scaled := u32.(channel) * alpha + 128;
    return convert.truncate(u8, (scaled + (scaled >> 8)) >> 8);
};

const block_format := fn(format: Compression) -> ?blocks.Format {
    return switch format {
        case .none: { .none };
        case .bc1: { .some(.bc1) };
        case .bc3: { .some(.bc3) };
    };
};

pub const gpu_format := fn(format: Compression) -> sdl.SDL_GPUTextureFormat {
    return switch format {
        case .none: { sdl.SDL_GPU_TEXTUREFORMAT_R8G8B8A8_UNORM };
        case .bc1: { sdl.SDL_GPU_TEXTUREFORMAT_BC1_RGBA_UNORM };
        case .bc3: { sdl.SDL_GPU_TEXTUREFORMAT_BC3_RGBA_UNORM };
    };
};

/// An image of any `FileKind`, into `loading.staging`.
pub const decode := fn(
    loading: *mut asset.Loading,
    content: Slice(*u8),
    options: *TextureOptions,
) -> Result(Decoded, asset.Failure) {
    let .some(kind) := file_kind(content) else {
        return .error(loading.malformed(UNKNOWN));
    };
    let wanted := switch size_read(kind, content, options) {
        case .value(size): { size };
        case .error(reason): { return .error(loading.malformed(reason)); };
    };
    let room := loading.decoding_begin(wanted)!;
    defer loading.decoding_end(room);
    let opened := if kind == .svg {
        vector_draw(loading, content, wanted, options.color)!
    } else {
        sdl_image.IMG_Load_IO(sdl.SDL_IOFromConstMem(content.start, content.count), true)
    };
    let .some(surface) := opened else {
        return .error(refused(loading));
    };
    defer sdl.SDL_DestroySurface(surface);
    return surface_pack(loading, surface, wanted);
};

/// The surface's pixels as RGBA, its rows without gaps, in `loading.staging`. SDL_image gives RGBA32 for the PNG and QOI
/// that most textures are, so those rows are read as they are; another form is converted by SDL first.
const surface_pack := fn(
    loading: *mut asset.Loading,
    surface: *mut sdl.SDL_Surface,
    wanted: u32x2,
) -> Result(Decoded, asset.Failure) {
    if surface.format == sdl.SDL_PIXELFORMAT_RGBA32 {
        return surface_rows_copy(loading, surface, wanted);
    }
    let .some(plain) := sdl.SDL_ConvertSurface(surface, sdl.SDL_PIXELFORMAT_RGBA32) else {
        return .error(refused(loading));
    };
    defer sdl.SDL_DestroySurface(plain);
    return surface_rows_copy(loading, plain, wanted);
};

const surface_rows_copy := fn(
    loading: *mut asset.Loading,
    plain: *mut sdl.SDL_Surface,
    wanted: u32x2,
) -> Result(Decoded, asset.Failure) {
    let .some(first) := plain.pixels else {
        return .error(loading.malformed("the image has no pixels"));
    };
    let size: u32x2 = .{ convert.exact(u32, plain.w), convert.exact(u32, plain.h) };
    if size.x > wanted.x or size.y > wanted.y {
        return .error(loading.malformed("the image is larger than its head says"));
    }
    // A surface may leave a gap after each row.
    let row_bytes := u64.(size.x) * 4;
    let pitch := convert.exact(u64, plain.pitch);
    let source: Slice(*u8) = .{ start = meta.cast(*u8, first), count = pitch * size.y };
    let pixels := loading.staging.push_uninitialized(u8, row_bytes * size.y)!;
    for row in 0 .. u64.(size.y) {
        storage.copy(pixels[row * row_bytes .. (row + 1) * row_bytes], source[row * pitch .. row * pitch + row_bytes]);
    }
    return .value(.{ pixels, size });
};

const refused := fn(loading: *mut asset.Loading) -> asset.Failure {
    return switch asset.sdl_failure(loading.staging) {
        case .unsupported(words): { .malformed(words) };
        case _(other): { other };
    };
};

/// Within `size`, whatever the file says of its own. `.none` where SDL_image does not take it.
const vector_draw := fn(
    loading: *mut asset.Loading,
    content: Slice(*u8),
    size: u32x2,
    color: Color,
) -> Result(?*mut sdl.SDL_Surface, asset.Failure) {
    // Before it is drawn: afterwards the colour is black, which no tint changes.
    let digits := color.to_u32() >> 8;
    let words := text.from_utf8_lossy(loading.staging, content)!;
    let mut colored := text.Buffer.create(loading.staging);
    let mut is_first := true;
    for part in text.split(words, "currentColor") {
        if not is_first {
            colored.write(f"#{digits:0>6x}")!;
        }
        is_first = false;
        colored.write(part)!;
    }
    let drawn := colored.view().bytes();
    let .some(stream) := sdl.SDL_IOFromConstMem(drawn.start, drawn.count) else {
        return .value(.none);
    };
    // Unlike `IMG_Load_IO` this call leaves the stream open.
    defer _ = sdl.SDL_CloseIO(stream);
    return .value(sdl_image.IMG_LoadSizedSVG_IO(stream, convert.exact(c_int, size.x), convert.exact(c_int, size.y)));
};

pub const Texture.decode := fn(
    loading: *mut asset.Loading,
    options: *TextureOptions,
    facts: ?*Texture.Facts,
) -> Result(Texture, asset.Failure) {
    let name := loading.path;
    if let .some(known) := facts and known.pixels.count > 0 and let .some(size) := known.size {
        let mut prepared: Prepared = .{ pixels = known.pixels, format = known.format };
        if let .some(kind) := block_format(known.format) and not loading.has_blocks {
            let pixels := loading.staging.push_uninitialized(u8, u64.(size.x) * size.y * 4)!;
            blocks.decode(kind, known.pixels, size.x, size.y, pixels);
            prepared = .{ pixels, format = .none };
        }
        return .value(.{ size, format = prepared.format, staged = prepared.pixels, options = *options, name });
    }
    return read(loading, name, loading.bytes, options);
};

/// A texture out of any image, for types that hold several, as a mesh does. `name` stays as long as the asset.
pub const read := fn(
    loading: *mut asset.Loading,
    name: String,
    content: Slice(*u8),
    options: *TextureOptions,
) -> Result(Texture, asset.Failure) {
    let mut decoded := decode(loading, content, options)!;
    let prepared := prepare(&mut decoded, options, loading.has_blocks, loading.staging, loading.jobs)!;
    if prepared.format != options.compression {
        log.info(
            "an image stays uncompressed",
            .{
                image = name,
                width = decoded.size.x,
                height = decoded.size.y,
                device_has_blocks = loading.has_blocks,
                wanted = options.compression,
            },
        );
    }
    return .value(
        .{ size = decoded.size, format = prepared.format, staged = prepared.pixels, options = *options, name },
    );
};

pub const Texture.needs_file := fn(facts: *Texture.Facts) -> b8 {
    return facts.pixels.count == 0;
};

pub const Texture.upload := fn(picture: *mut Texture, uploads: *mut asset.Uploads) -> Result(void, asset.Failure) {
    picture.texture = uploads.texture(
        .{
            bytes = picture.staged,
            width = picture.size.x,
            height = picture.size.y,
            format = gpu_format(picture.format),
        },
        picture.name,
        picture.options.sampler,
        picture.options.has_levels and picture.format == .none,
    )!;
    if picture.texture is .none {
        picture.pixels = uploads.memory.copy(picture.staged)!;
    }
    picture.staged = .{};
};

pub const Texture.release := fn(picture: *mut Texture, device: ?*mut gpu.Device) {
    if let .some(owner) := device and let .some(texture) := picture.texture {
        owner.texture_release(texture);
        picture.texture = .none;
    }
};
