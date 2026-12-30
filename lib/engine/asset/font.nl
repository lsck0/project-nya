//! Fonts as files. A face is opened at a size by who draws text with it, `engine/render2d`, out of the bytes held here.
scope font;

const asset := scope "engine/asset";

pub const FontOptions := struct {};

pub const Font := struct {
    /// The whole file. A face reads its glyphs as they are first drawn, so it closes before the font does.
    bytes: Slice(*u8);
    name: String;
};

pub const Font.Options := FontOptions;
pub const Font.asset_name := "font";

pub const Font.Facts := struct {
    kind: FontKind;
};

pub const FontKind := enum u8 {
    true_type;
    open_type;
    /// Several faces, of which the first is taken.
    collection;
};

const font_kind := fn(content: Slice(*u8)) -> ?FontKind {
    if content.count < 12 {
        return .none;
    }
    let signature := (u32.(content[0]) << 24) | (u32.(content[1]) << 16) | (u32.(content[2]) << 8) | content[3];
    return switch signature {
        // Version 1.0, and "true" as Apple writes it.
        case 0x00010000, 0x74727565: { .some(.true_type) };
        // "OTTO" and "ttcf".
        case 0x4F54544F: { .some(.open_type) };
        case 0x74746366: { .some(.collection) };
        case _: { .none };
    };
};

pub const Font.check := fn(content: Slice(*u8), _: *FontOptions) -> Result(Font.Facts, String) {
    let .some(kind) := font_kind(content) else {
        return .error("the file is no TrueType or OpenType font");
    };
    return .value(.{ kind });
};

pub const Font.decode := fn(
    loading: *mut asset.Loading,
    _: *FontOptions,
    _: ?*Font.Facts,
) -> Result(Font, asset.Failure) {
    if font_kind(loading.bytes) is .none {
        return .error(loading.malformed("the file is no TrueType or OpenType font"));
    }
    // An embedded font is the executable's own read-only data, which stays: no second, anonymous copy of it.
    return .value(.{ bytes = loading.bytes_kept()!, name = loading.path });
};
