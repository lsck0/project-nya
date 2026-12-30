//! Text: SDL_ttf shapes it, one atlas holds every letter that was drawn, and the canvas draws them with everything
//! else.
//!
//! A laid out text is kept for as long as it is asked for again, so a label costs its layout once. Measuring and
//! drawing read the same layout and cannot disagree. `context.render2d.fonts` has the faces, the open sizes and the
//! atlas pages, and `text_statistics()` what they do.
scope text;

const arena := scope "std/arena";
const asset := scope "engine/asset";
const bidi := scope "std/text/bidi";
const cameras := scope "engine/render2d/camera";
const canvases := scope "engine/render2d/canvas";
const convert := scope "std/convert";
const faces := scope "engine/render2d/faces";
const gpu := scope "engine/gpu";
const hash := scope "std/hash";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const map := scope "std/map";
const math := scope "std/math";
const meta := scope "std/meta";
const sdl := scope "sdl";
const shader := scope "engine/render2d/shader";
const strings := scope "std/text";
const ttf := scope "sdl_ttf";
const window := scope "engine/window";

const .{ Canvas } := canvases;
const .{ BUILT_IN, FACE_TEXT, Face } := faces;
const .{ Color, WHITE } := scope "std/color";

pub const FACES_MAX: u64 = 32;

/// Faces at a size that are open at once. The one longest unused gives way.
pub const SIZES_OPEN_MAX: u64 = 64;

/// Each is `PAGE_SIDE` squared, one byte a texel.
pub const PAGES_MAX: u64 = 4;
pub const PAGE_SIDE: u32 = 2048;

/// Texels around the ink of a letter that is kept as distances, FreeType's default.
const DISTANCE_SPREAD: s32 = 8;

/// Laid out texts in one half of the cache.
const RUNS_MAX: u64 = 1024;
const RUNS_BYTES_MAX: u64 = 16777216;

const HITS: u64 = 0;
const MISSES: u64 = 1;
const RUNS: u64 = 2;
const LETTERS: u64 = 3;
const PAGES: u64 = 4;
const CLEARED: u64 = 5;

const FONTS: live.Kind = .{
    name = "fonts",
    numbers = .{
        .{ name = "layouts found" },
        .{ name = "layouts made" },
        .{ name = "layouts kept" },
        .{ name = "letters" },
        .{ name = "pages" },
        .{ name = "atlas cleared" },
    },
};

/// A font file. SDL_ttf reads its bytes for as long as a size of the face is open.
pub const FaceSource := struct {
    name: String;
    /// Empty while an asset is not loaded.
    bytes: Slice(*u8) = .{};
    /// Where the bytes come from, `.none` for ones the program holds itself.
    reference: ?asset.Reference(asset.Font) = .none;
    /// The version of the asset the bytes are of.
    generation: u32 = 0;
};

/// A face as text is drawn with it.
pub const Font := struct {
    face: Face = FACE_TEXT;
    /// Points, which are pixels here.
    size: f32 = 15.0;
    /// Added after each letter, in whole pixels.
    letter_spacing: f32 = 0.0;
    /// Keeps the distance to a letter's edge instead of its picture, so a camera's zoom leaves the edges sharp.
    is_scalable: b8 = false;
};

pub const Font.(_ == _) := fn(left: *Font, right: *Font) -> b8 {
    return left.face == right.face and left.size == right.size and left.letter_spacing == right.letter_spacing
        and left.is_scalable == right.is_scalable;
};

pub const Glyph := struct {
    /// The face's own number for it.
    index: u32;
    /// 0 for the font's face, else 1 more than the fallback's place.
    face: u8;
    line: u32;
    /// In pixels from the run's top left.
    x: s32;
    y: s32;
    width: s32;
    height: s32;
    /// The part of the letter's picture that is drawn.
    source_x: s32;
    source_y: s32;
};

pub const Line := struct {
    first: u32 = 0;
    count: u32 = 0;
    x: s32 = 0;
    y: s32 = 0;
    /// Where its last letter ends, not where its ink does.
    width: s32 = 0;
    height: s32 = 0;
    /// The bytes it shows.
    offset: u32 = 0;
    length: u32 = 0;
};

/// Bytes that are drawn as one, such as a letter and its accents.
pub const Cluster := struct {
    offset: u32;
    length: u32;
    line: u32;
    x: s32;
    width: s32;
};

/// A text laid out.
pub const Run := struct {
    glyphs: Slice(*mut Glyph) = .{};
    lines: Slice(*mut Line) = .{};
    clusters: Slice(*mut Cluster) = .{};
    size: s32x2 = .{ 0, 0 };
    /// What it was made of, so two that hash alike are told apart.
    words: String = "";
    font: Font = .{};
    room: s32 = 0;
    /// Some of it runs from right to left.
    is_leftward: b8 = false;
    /// The open font it was made with. A letter names a fallback by its place there, and once the font is closed and
    /// opened again the place may be empty.
    opened: u32 = 0;
};

const RunKey := struct {
    face: u32;
    size: f32;
    letter_spacing: f32;
    is_scalable: u32;
    room: s32;
};

/// Half of the cache. One half fills while the other keeps what was used before it, and then they change places.
const RunHalf := struct {
    memory: arena.Arena;
    runs: map.Map(u64, *mut Run) = .{};
    count: u64 = 0;
};

/// A face at a size.
const Opened := struct {
    font: Font;
    raw: *mut ttf.TTF_Font;
    /// How many of the fallbacks were tried.
    fallbacks: u64 = 0;
    behind: list.Fixed(*mut ttf.TTF_Font, FACES_MAX) = .{};
    /// The number of the last use, by which the oldest is found.
    used: u64 = 0;
    /// Never given twice, so a letter in the atlas cannot be taken for another font's.
    id: u32;
    /// The ASCII characters the face itself is known to have, one bit each, so a text of them asks SDL_ttf once.
    ascii_low: u64 = 0;
    ascii_high: u64 = 0;
};

const GlyphKey := struct {
    font: u32;
    index: u32;
    face: u32;
};

const GlyphPlace := struct {
    page: u32 = 0;
    x: u32 = 0;
    y: u32 = 0;
    /// 0 for one without ink.
    width: u32 = 0;
    height: u32 = 0;
};

/// Shelves are a multiple of this high, so letters of about one height share them.
const SHELF_STEP: u32 = 8;
const SHELVES_MAX: u64 = u64.(PAGE_SIDE) / u64.(SHELF_STEP);

/// A row of a page that letters of one height class stand in, side by side.
const Shelf := struct {
    y: u32;
    height: u32;
    /// Where the next letter starts.
    x: u32 = 0;
};

/// A page is filled shelf by shelf, and a letter goes to any shelf of its height class that has room.
const Page := struct {
    texture: gpu.Texture;
    /// Where the next new shelf starts.
    y: u32 = 0;
    shelves: list.Fixed(Shelf, SHELVES_MAX) = .{};
    /// The number of the last font use that drew a letter of it, by which the oldest page is found.
    used: u64 = 0;
};

/// Everything text needs, in `context.render2d.fonts`.
pub const Fonts := struct {
    memory: ?arena.Arena = .none;
    sources: list.Fixed(FaceSource, FACES_MAX) = .{};
    /// Faces asked in turn for a character the font's own does not have.
    fallbacks: list.Fixed(Face, FACES_MAX) = .{};
    chosen: Face = FACE_TEXT;
    opened: list.Fixed(Opened, SIZES_OPEN_MAX) = .{};
    uses: u64 = 0;
    ids: u32 = 0;
    halves: ?RunHalf[2] = .none;
    /// Where in `opened` the last font that was asked for stood, which a text asks for again several times.
    recent: u64 = 0;
    /// The half new layouts go into.
    young: u64 = 0;
    glyphs: map.Map(GlyphKey, GlyphPlace) = .{};
    pages: list.Fixed(Page, PAGES_MAX) = .{};
    /// The canvas' white texel.
    blank: ?gpu.Texture = .none;
    statistics: TextStatistics = .{};
    /// The start failed and is not tried again before `close`.
    is_refused: b8 = false;
    object: live.Object = .{};
};

pub const TextStatistics := struct {
    /// Texts whose layout was kept.
    found: u64 = 0;
    made: u64 = 0;
    kept: u64 = 0;
    letters: u64 = 0;
    pages: u64 = 0;
    /// How often every page was full and the one longest unused began anew. More than now and then means too many sizes.
    cleared: u64 = 0;
    sizes_open: u64 = 0;
};

pub const text_statistics := fn() -> TextStatistics {
    return context.render2d.fonts.statistics;
};

const FONTS_BYTES_MAX: u64 = 67108864;

/// Starts SDL_ttf and the memory at the first use. `.none`, with a line in the log, where that fails.
const fonts_ready := fn() -> ?*mut Fonts {
    let fonts := &mut context.render2d.fonts;
    if fonts.halves is .some(_) {
        return .some(fonts);
    }
    if fonts.is_refused {
        return .none;
    }
    if let .error(failure) := fonts_start(fonts) {
        // Once: every text of every frame comes by here.
        fonts.is_refused = true;
        log.error("text cannot be drawn", .{ failure = f"{failure}" });
        return .none;
    }
    return .some(fonts);
};

const fonts_start := fn(fonts: *mut Fonts) -> Result(void, gpu.Error) {
    if not ttf.TTF_Init() {
        return .error(gpu.refused(.text_shape));
    }
    defer(.error) {
        fonts_memory_drop(fonts);
        ttf.TTF_Quit();
    }
    fonts.memory = .some(arena.Arena.create(.{ name = "fonts", capacity_bytes = FONTS_BYTES_MAX })!);
    if let .some(memory) := &mut fonts.memory {
        fonts.glyphs = map.Map(GlyphKey, GlyphPlace).create(.{ memory = .some(memory), hashing = .fast });
    }
    let mut first := arena.Arena.create(.{ name = "text layouts", capacity_bytes = RUNS_BYTES_MAX })!;
    defer(.error) first.destroy();
    let second := arena.Arena.create(.{ name = "text layouts", capacity_bytes = RUNS_BYTES_MAX })!;
    fonts.halves = .some(.{ .{ memory = first }, .{ memory = second } });
    if fonts.sources.count == 0 {
        for source in BUILT_IN {
            // It has room for these and more.
            _ = fonts.sources.push(*source);
        }
    }
    fonts.object = context.live.open(&FONTS, "text");
};

const fonts_memory_drop := fn(fonts: *mut Fonts) {
    fonts.glyphs = .{};
    if let .some(memory) := &mut fonts.memory {
        memory.destroy();
    }
    fonts.memory = .none;
};

/// Closes everything but the registration of the faces. The next use starts it again. A face of an asset keeps its
/// place and gives the asset back, so it draws nothing until it is registered again.
pub const close := fn(fonts: *mut Fonts) {
    if let .some(device) := context.gpu.device {
        for index in 0 .. fonts.pages.count {
            device.texture_release(fonts.pages[index].texture);
        }
        if let .some(blank) := fonts.blank {
            device.texture_release(blank);
        }
    }
    fonts.blank = .none;
    fonts.pages.clear();
    fonts.is_refused = false;
    if fonts.halves is .none {
        return;
    }
    while fonts.opened.count > 0 limit iterations SIZES_OPEN_MAX {
        opened_close(fonts, fonts.opened.count - 1);
    }
    for index in 0 .. fonts.sources.count {
        source_drop(&mut fonts.sources[index]);
    }
    if let .some(halves) := &mut fonts.halves {
        halves[0].memory.destroy();
        halves[1].memory.destroy();
    }
    fonts.halves = .none;
    fonts_memory_drop(fonts);
    fonts.statistics = .{};
    context.live.close(fonts.object);
    ttf.TTF_Quit();
};

// Faces.

/// Adds a face, whose `bytes` live until the program ends, as an embedded file's do. A name that was added before names
/// the new one from then on, in every font that uses it.
pub const face_register := fn(name: String, bytes: Slice(*u8)) -> Result(Face, FaceError) {
    return source_register(.{ name, bytes });
};

/// Adds a face out of a file of the store, `context.assets.store`, which it is given back to when the face is replaced
/// or text ends. It draws nothing until the file is loaded, and takes up each version that is loaded after.
pub const face_register := fn(name: String, reference: asset.Reference(asset.Font)) -> Result(Face, FaceError) {
    let registered := source_register(.{ name, reference = .some(reference) });
    // One that is loaded draws from this frame on.
    faces_update();
    return registered;
};

pub const FaceError := union {
    full;
    unavailable;
};

const source_register := fn(source: FaceSource) -> Result(Face, FaceError) {
    let .some(fonts) := fonts_ready() else {
        return .error(.unavailable);
    };
    if let .some(known) := face(source.name) {
        sizes_close(fonts, known);
        source_drop(&mut fonts.sources[known.index]);
        fonts.sources[known.index] = source;
        return .value(known);
    }
    if fonts.sources.push(source) is .error(_) {
        return .error(.full);
    }
    return .value(.{ index = convert.exact(u32, fonts.sources.count - 1) });
};

/// Gives an asset back. No size of the face is open any more.
const source_drop := fn(source: *mut FaceSource) {
    let .some(reference) := source.reference else {
        return;
    };
    if let .some(store) := context.assets.store {
        store.close(reference);
    }
    source.reference = .none;
    source.generation = 0;
    source.bytes = .{};
};

/// Lets go of every file that was loaded anew and takes the new one. The store keeps the old bytes for one more update,
/// so with `engine/app` this runs right after each, whether or not anything is written with the face.
pub const faces_update := fn() {
    let fonts := &mut context.render2d.fonts;
    let .some(store) := context.assets.store else {
        return;
    };
    for index in 0 .. fonts.sources.count {
        let source := &mut fonts.sources[index];
        let .some(reference) := source.reference else {
            continue;
        };
        let generation := store.generation(reference);
        let .some(loaded) := store.get(reference) else {
            continue;
        };
        if generation == source.generation and source.bytes.count > 0 {
            continue;
        }
        sizes_close(fonts, .{ index = convert.exact(u32, index) });
        source.bytes = loaded.bytes;
        source.generation = generation;
        log.debug("a face has a new file", .{ face = source.name, generation });
    }
};

pub const face := fn(name: String) -> ?Face {
    let .some(fonts) := fonts_ready() else {
        return .none;
    };
    for index in 0 .. fonts.sources.count {
        if fonts.sources[index].name == name {
            return .some(.{ index = convert.exact(u32, index) });
        }
    }
    return .none;
};

/// Every registered face, by its place, for a list to pick from.
pub const face_names := fn(memory: *mut arena.Arena) -> Result(Slice(*mut String), arena.OutOfMemory) {
    let .some(fonts) := fonts_ready() else {
        return .value(.{});
    };
    let names := memory.push_slice(String, fonts.sources.count)!;
    for index in 0 .. names.count {
        names[index] = fonts.sources[index].name;
    }
    return .value(names);
};

/// What a program without a wish draws with.
pub const face_default := fn() -> Face {
    return context.render2d.fonts.chosen;
};

pub const face_default_set := fn(chosen: Face) {
    context.render2d.fonts.chosen = chosen;
};

/// A face to ask for characters the one in use does not have, after those added before: Hebrew, Chinese. Fonts ask it
/// from their next new text on.
pub const face_fallback_add := fn(behind: Face) -> Result(void, union { full; }) {
    context.render2d.fonts.fallbacks.push(behind)!;
};

/// Closes the sizes of a face whose file changed, and every font it may stand behind as a fallback.
const sizes_close := fn(fonts: *mut Fonts, changed: Face) {
    let mut is_fallback := false;
    for behind in fonts.fallbacks.view() {
        is_fallback = is_fallback or *behind == changed;
    }
    let mut index: u64 = 0;
    while index < fonts.opened.count limit iterations SIZES_OPEN_MAX {
        if is_fallback or fonts.opened[index].font.face == changed {
            opened_close(fonts, index);
        } else {
            index += 1;
        }
    }
    if let .some(halves) := &mut fonts.halves {
        for place in 0 .. 2 {
            halves[place].runs = .{};
            halves[place].memory.reset();
            halves[place].count = 0;
        }
    }
};

const opened_close := fn(fonts: *mut Fonts, index: u64) {
    let opened := &mut fonts.opened[index];
    ttf.TTF_CloseFont(opened.raw);
    for behind in opened.behind.view() {
        ttf.TTF_CloseFont(*behind);
    }
    _ = fonts.opened.remove_swap(index);
    fonts.statistics.sizes_open = fonts.opened.count;
};

const face_open := fn(source: *FaceSource, font: Font) -> ?*mut ttf.TTF_Font {
    if source.bytes.count == 0 {
        // Its asset is still loading, or was refused, which the store logs.
        return .none;
    }
    let .some(stream) := sdl.SDL_IOFromConstMem(source.bytes.start, source.bytes.count) else {
        return .none;
    };
    // It closes the stream with the face.
    let .some(raw) := ttf.TTF_OpenFontIO(stream, true, font.size) else {
        log.error("a face did not open", .{ face = source.name, failure = f"{gpu.refused(.text_shape)}" });
        return .none;
    };
    if font.is_scalable and not ttf.TTF_SetFontSDF(raw, true) {
        log.warn("a face has no distances, so it is not sharp at a zoom", .{ face = source.name });
    }
    return .some(raw);
};

/// The font, opened at its first use.
const font_open := fn(font: Font) -> ?*mut Opened {
    // What is no number equals no font that is open, so each use would open another, and an endless size is refused.
    if not (font.size > 0.0 and math.is_finite(font.size)) or math.is_nan(font.letter_spacing) {
        return .none;
    }
    let .some(fonts) := fonts_ready() else {
        return .none;
    };
    fonts.uses += 1;
    if fonts.recent < fonts.opened.count and fonts.opened[fonts.recent].font == font {
        let opened := &mut fonts.opened[fonts.recent];
        opened.used = fonts.uses;
        return .some(opened);
    }
    for index in 0 .. fonts.opened.count {
        let opened := &mut fonts.opened[index];
        if opened.font == font {
            opened.used = fonts.uses;
            fonts.recent = index;
            return .some(opened);
        }
    }
    if font.face.index >= fonts.sources.count {
        return .none;
    }
    let source := &fonts.sources[font.face.index];
    let .some(raw) := face_open(source, font) else {
        return .none;
    };
    let spacing := convert.saturate(s32, math.round(font.letter_spacing));
    if spacing != 0 and not ttf.TTF_SetFontCharSpacing(raw, spacing) {
        log.warn("a face takes no letter spacing", .{ face = source.name });
    }
    if fonts.opened.count == SIZES_OPEN_MAX {
        let mut oldest: u64 = 0;
        for index in 0 .. fonts.opened.count {
            oldest = if fonts.opened[index].used < fonts.opened[oldest].used { index } else { oldest };
        }
        opened_close(fonts, oldest);
    }
    fonts.ids += 1;
    // The oldest made room.
    _ = fonts.opened.push(.{ font, raw, used = fonts.uses, id = fonts.ids });
    fonts.recent = fonts.opened.count - 1;
    fonts.statistics.sizes_open = fonts.opened.count;
    return .some(&mut fonts.opened[fonts.opened.count - 1]);
};

/// Whether the font's own face has the character. An ASCII one that it has is asked of SDL_ttf once.
const Opened.has_glyph := fn(opened: *mut Opened, code: u32) -> b8 {
    if code >= 128 {
        return ttf.TTF_FontHasGlyph(opened.raw, code);
    }
    let bit := u64.(1) << (code % 64);
    let known := if code < 64 { opened.ascii_low } else { opened.ascii_high };
    if (known & bit) != 0 {
        return true;
    }
    if not ttf.TTF_FontHasGlyph(opened.raw, code) {
        return false;
    }
    if code < 64 {
        opened.ascii_low = opened.ascii_low | bit;
    } else {
        opened.ascii_high = opened.ascii_high | bit;
    }
    return true;
};

/// Puts the fallbacks behind the font once `words` has a character it lacks. A font that never meets one never opens
/// them, and they are the largest files.
const fallbacks_cover := fn(opened: *mut Opened, words: String) {
    let fonts := &mut context.render2d.fonts;
    if opened.fallbacks >= fonts.fallbacks.count {
        return;
    }
    let mut is_missing := false;
    for character in words {
        // A line break or a tab is laid out and has no letter.
        let code := u32.(character);
        if code >= 0x20 and code != 0x7F and not opened.has_glyph(code) {
            is_missing = true;
            break;
        }
    }
    if not is_missing {
        return;
    }
    while opened.fallbacks < fonts.fallbacks.count limit iterations FACES_MAX {
        let behind := fonts.fallbacks[opened.fallbacks];
        opened.fallbacks += 1;
        if behind == opened.font.face {
            continue;
        }
        let source := &fonts.sources[behind.index];
        let .some(raw) := face_open(source, opened.font) else {
            continue;
        };
        if ttf.TTF_AddFallbackFont(opened.raw, raw) {
            // As many places as fallbacks.
            _ = opened.behind.push(raw);
        } else {
            log.warn("a face was not taken as a fallback", .{ face = source.name });
            ttf.TTF_CloseFont(raw);
        }
    }
};

// Laying out.

/// The layout of `words`, kept or made. It holds while the next one is laid out, and no longer for sure: the layouts
/// lie in two halves, and one that fills up empties the other.
pub const run_of := fn(font: Font, words: String, room: f32 = 0.0) -> ?*Run {
    let .some(opened) := font_open(font) else {
        return .none;
    };
    let fonts := &mut context.render2d.fonts;
    let wrap := math.max(convert.saturate(s32, room), 0);
    let shape: RunKey = .{
        face = font.face.index,
        size = font.size,
        letter_spacing = font.letter_spacing,
        is_scalable = if font.is_scalable { 1 } else { 0 },
        room = wrap,
    };
    let key := hash.wyhash(words.bytes(), hash.wyhash(meta.bytes(&shape), 0));
    let .some(halves) := &mut fonts.halves else {
        return .none;
    };
    for step in u64.(0) .. 2 {
        let place := (fonts.young + step) % 2;
        if let .some(kept) := halves[place].runs.get(key) and kept.opened == opened.id and kept.font == font
            and kept.room == wrap and kept.words == words
            {
                fonts.statistics.found += 1;
                context.live.add(fonts.object, HITS);
                // From the older half it moves over, before that is emptied.
                return if step == 0 { .some(kept) } else { run_keep(fonts, key, kept) };
            }
    }
    fonts.statistics.made += 1;
    context.live.add(fonts.object, MISSES);
    @trace("text layout") {
        return switch run_make(opened, words, wrap) {
            case .value(made): { run_keep(fonts, key, &made) };
            case .error(failure): {
                log.error("a text was not laid out", .{ words, failure = f"{failure}" });
                .none
            };
        };
    }
};

const run_keep := fn(fonts: *mut Fonts, key: u64, run: *Run) -> ?*Run {
    let .some(halves) := &mut fonts.halves else {
        return .none;
    };
    let mut source := *run;
    if halves[fonts.young].count >= RUNS_MAX {
        // The half that is emptied may hold the run itself.
        let .value(saved) := run_copy(context.temporary, run) else {
            return .none;
        };
        source = *saved;
        fonts.young = 1 - fonts.young;
        halves[fonts.young].runs = .{};
        halves[fonts.young].memory.reset();
        halves[fonts.young].count = 0;
    }
    let half := &mut halves[fonts.young];
    if half.count == 0 {
        half.runs = map.Map(u64, *mut Run).create(.{ memory = .some(&mut half.memory), hashing = .fast });
    }
    let .value(kept) := run_copy(&mut half.memory, &source) else {
        // Long texts filled the half before its count did. This one is not kept and the next starts the other half.
        half.count = RUNS_MAX;
        let .value(passing) := run_copy(context.temporary, &source) else {
            return .none;
        };
        return .some(passing);
    };
    if half.runs.put(key, kept) is .value(_) {
        half.count += 1;
    }
    fonts.statistics.kept = halves[0].count + halves[1].count;
    context.live.set(fonts.object, RUNS, fonts.statistics.kept);
    return .some(kept);
};

const run_copy := fn(memory: *mut arena.Arena, run: *Run) -> Result(*mut Run, arena.OutOfMemory) {
    let kept := memory.push_uninitialized(Run, 1)!.start;
    *kept = *run;
    kept.glyphs = memory.copy(run.glyphs)!;
    kept.lines = memory.copy(run.lines)!;
    kept.clusters = memory.copy(run.clusters)!;
    kept.words = run.words.copy(memory)!;
    return .value(kept);
};

/// In `context.temporary`.
const run_make := fn(opened: *mut Opened, words: String, wrap: s32) -> Result(Run, gpu.Error) {
    // Every offset into the text fits as well then.
    let length := gpu.number(u32, words.count, .text_shape, "a text's length")!;
    let mut run: Run = .{ words, font = opened.font, room = wrap, opened = opened.id };
    if words.count == 0 {
        // A line of no width, which whoever stacks rows needs.
        let height := ttf.TTF_GetFontLineSkip(opened.raw);
        run.size = .{ 0, height };
        run.lines = context.temporary.push_slice(Line, 1)!;
        run.lines[0].height = height;
        return .value(run);
    }
    run.is_leftward = bidi.has_right_to_left(words);
    let mut glyphs := list.DynamicArray(Glyph).create(context.temporary);
    let mut lines := list.DynamicArray(Line).create(context.temporary);
    let mut clusters := list.DynamicArray(Cluster).create(context.temporary);
    // A letter and a cluster each take at least a byte of the text. Breaks give the lines, and wrapping adds more, which
    // grow the list.
    glyphs.reserve(words.count)!;
    clusters.reserve(words.count)!;
    lines.reserve(1 + strings.count_of(words, "\n"))!;
    // Where lines are broken the shaper sets the directions itself, since only it knows the lines.
    if run.is_leftward and wrap == 0 and strings.find(words, "\n") is .none {
        run.size = runs_shape(opened, words, &mut glyphs, &mut clusters)!;
        lines.push(.{ width = run.size.x, height = run.size.y, length })!;
    } else {
        run.size = part_shape(opened, words, .{ wrap }, &mut glyphs, &mut lines, &mut clusters)!;
    }
    for index in 0 .. glyphs.items.count {
        let line := &mut lines[glyphs[index].line];
        if line.count == 0 {
            line.first = convert.exact(u32, index);
        }
        line.count += 1;
    }
    run.glyphs = glyphs.items;
    run.lines = lines.items;
    run.clusters = clusters.items;
    return .value(run);
};

const PartOptions := struct {
    wrap: s32 = 0;
    is_leftward: b8 = false;
    /// The text's bytes before the part, and its pixels.
    offset: u32 = 0;
    x: s32 = 0;
};

/// Lays `words` out with SDL_ttf and adds what came of it. Returns its size.
const part_shape := fn(
    opened: *mut Opened,
    words: String,
    options: PartOptions,
    glyphs: *mut list.DynamicArray(Glyph),
    lines: *mut list.DynamicArray(Line),
    clusters: *mut list.DynamicArray(Cluster),
) -> Result(s32x2, gpu.Error) {
    fallbacks_cover(opened, words);
    // Without an engine, so nothing of it needs a device.
    let .some(shaped) := ttf.TTF_CreateText(.none, opened.raw, words.start, words.count) else {
        return .error(gpu.refused(.text_shape));
    };
    defer ttf.TTF_DestroyText(shaped);
    // Before the layout is read, since either makes it anew.
    if options.wrap > 0 and not ttf.TTF_SetTextWrapWidth(shaped, options.wrap) {
        log.warn("a text is not broken into lines", .{ room = options.wrap });
    }
    if options.is_leftward and not ttf.TTF_SetTextDirection(shaped, ttf.TTF_DIRECTION_RTL) {
        log.warn("a text is not set from right to left", .{ words });
    }
    if not ttf.TTF_UpdateText(shaped) {
        return .error(gpu.refused(.text_shape));
    }
    let first_line := lines.items.count;
    for index in 0 .. math.max(shaped.num_lines, 1) {
        // Zero where it fails, so a letter's line is there in any case.
        let mut span := meta.zero(ttf.TTF_SubString);
        _ = ttf.TTF_GetTextSubStringForLine(shaped, index, &mut span);
        lines.push(
            .{
                x = span.rect.x + options.x,
                y = span.rect.y,
                width = span.rect.w,
                height = span.rect.h,
                offset = options.offset + convert.exact(u32, math.max(span.offset, 0)),
                length = convert.exact(u32, math.max(span.length, 0)),
            },
        )!;
    }
    let mut width: s32 = 0;
    let mut height: s32 = 0;
    _ = ttf.TTF_GetTextSize(shaped, &mut width, &mut height);
    let .some(data) := shaped.internal else {
        return .value(.{ width, height });
    };
    let copies := copies_of(data)!;
    let mut line: u32 = 0;
    for copy in copies {
        let y := copy.dst.y + baseline_shift(opened, copy.glyph_font);
        line = line_of(lines.items[first_line..], y, copy.dst.h, line);
        glyphs.push(
            .{
                index = copy.glyph_index,
                face = face_place(opened, copy.glyph_font),
                line = convert.exact(u32, first_line) + line,
                x = copy.dst.x + options.x,
                y,
                width = copy.dst.w,
                height = copy.dst.h,
                source_x = copy.src.x,
                source_y = copy.src.y,
            },
        )!;
    }
    if let .some(start) := data.clusters {
        let count := gpu.number(u64, data.num_clusters, .text_shape, "the number of a text's clusters")!;
        let spans: Slice(*ttf.TTF_SubString) = .{ start, count };
        for span in spans {
            // Those of no bytes mark the ends of lines.
            if span.length <= 0 {
                continue;
            }
            let offset := gpu.number(u32, span.offset, .text_shape, "a cluster's offset")!;
            clusters.push(
                .{
                    offset = options.offset + offset,
                    length = convert.exact(u32, span.length),
                    line = convert.exact(u32, first_line) + convert.exact(u32, math.max(span.line_index, 0)),
                    x = span.rect.x + options.x,
                    width = span.rect.w,
                },
            )!;
        }
    }
    if opened.font.is_scalable {
        width = distance_width(opened, words, copies, width);
    }
    return .value(.{ width, height });
};

/// The letters among the shaper's drawing steps. The others fill the rules of an underline, which nothing here asks
/// for.
const copies_of := fn(data: *ttf.TTF_TextData) -> Result(Slice(*mut ttf.TTF_CopyOperation), gpu.Error) {
    let .some(start) := data.ops else {
        return .value(.{});
    };
    let count := gpu.number(u64, data.num_ops, .text_shape, "the number of a text's drawing steps")!;
    let operations: Slice(*ttf.TTF_DrawOperation) = .{ start, count };
    let mut copies := list.DynamicArray(ttf.TTF_CopyOperation).create(context.temporary);
    copies.reserve(operations.count)!;
    for operation in operations {
        if meta.c_union_read(ttf.TTF_DrawCommand, *operation) == ttf.TTF_DRAW_COMMAND_COPY {
            copies.push(meta.c_union_read(ttf.TTF_CopyOperation, *operation))!;
        }
    }
    return .value(copies.items);
};

/// SDL_ttf puts a fallback's letter at the top of the line, where its own ascent would put the baseline elsewhere.
const baseline_shift := fn(opened: *Opened, used: ?*mut ttf.TTF_Font) -> s32 {
    let .some(raw) := used else {
        return 0;
    };
    if meta.same(raw, opened.raw) {
        return 0;
    }
    return ttf.TTF_GetFontAscent(opened.raw) - ttf.TTF_GetFontAscent(raw);
};

const face_place := fn(opened: *Opened, used: ?*mut ttf.TTF_Font) -> u8 {
    if let .some(raw) := used {
        for index in 0 .. opened.behind.count {
            if meta.same(opened.behind[index], raw) {
                return convert.exact(u8, index + 1);
            }
        }
    }
    return 0;
};

/// The line whose box the middle of the letter lies in, else the nearest. By its top a bracket, which rises above its
/// line, would count to another. Letters come line by line, so the line of the one before, `last`, and the next are
/// asked first.
const line_of := fn(lines: Slice(*Line), y: s32, height: s32, last: u32) -> u32 {
    let middle := y + height / 2;
    for index in u64.(last) .. math.min(u64.(last) + 2, lines.count) {
        if middle >= lines[index].y and middle < lines[index].y + lines[index].height {
            return convert.exact(u32, index);
        }
    }
    let mut nearest: u32 = 0;
    let mut least := s32.maximum;
    for index in 0 .. lines.count {
        let line := &lines[index];
        if middle >= line.y and middle < line.y + line.height {
            return convert.exact(u32, index);
        }
        let distance := if middle < line.y { line.y - middle } else { middle - line.y - line.height + 1 };
        if distance < least {
            least = distance;
            nearest = convert.exact(u32, index);
        }
    }
    return nearest;
};

/// SDL_ttf measures a text of distances up to the edge of its last picture, which reaches the spread past the ink. The
/// text ends where the last letter of its longest line does.
const distance_width := fn(
    opened: *Opened,
    words: String,
    copies: Slice(*ttf.TTF_CopyOperation),
    measured: s32,
) -> s32 {
    let mut pictures_end: s32 = 0;
    let mut width: s32 = 0;
    for index in 0 .. copies.count {
        let copy := &copies[index];
        let end := copy.dst.x + copy.dst.w;
        pictures_end = math.max(pictures_end, end);
        width = math.max(width, end - 2 * DISTANCE_SPREAD);
        if index + 1 < copies.count and copies[index + 1].dst.x > copy.dst.x {
            continue;
        }
        let .some(from) := convert.checked(u64, copy.text_offset) else {
            return measured;
        };
        if from > words.count {
            return measured;
        }
        for character in words[from..] {
            let mut ink_start: s32 = 0;
            let mut advance: s32 = 0;
            let code := u32.(character);
            if not ttf.TTF_GetGlyphMetrics(opened.raw, code, &mut ink_start, .none, .none, .none, &mut advance) {
                return measured;
            }
            width = math.max(width, copy.dst.x + DISTANCE_SPREAD - ink_start + advance);
            break;
        }
    }
    // Past every picture it is where the advance ends, which is right already.
    return if measured > pictures_end { measured } else { width };
};

/// One line of text that runs both ways: each run is shaped in its own direction and they are set from left to right.
/// Returns the line's size.
const runs_shape := fn(
    opened: *mut Opened,
    words: String,
    glyphs: *mut list.DynamicArray(Glyph),
    clusters: *mut list.DynamicArray(Cluster),
) -> Result(s32x2, gpu.Error) {
    let mut pen: s32 = 0;
    let mut height := ttf.TTF_GetFontLineSkip(opened.raw);
    let mut lines := list.DynamicArray(Line).create(context.temporary);
    let runs := bidi.runs_of(words);
    for part in runs.view() {
        let content := words[part.offset .. part.end()];
        // Spaces at a run's ends are added by hand: SDL_ttf drops those that end a line, and in a run from right to
        // left that is the side the next run stands on.
        let core := strings.trim(content);
        if core.count == 0 {
            pen += spaces_width(opened, content);
            continue;
        }
        let before := strings.find(content, core).or(0);
        let lead := spaces_width(opened, content[..before]);
        let trail := spaces_width(opened, content[before + core.count..]);
        let is_leftward := part.is_leftward();
        pen += if is_leftward { trail } else { lead };
        let size := part_shape(
            opened,
            core,
            .{ is_leftward, offset = convert.exact(u32, part.offset + before), x = pen },
            glyphs,
            &mut lines,
            clusters,
        )!;
        height = math.max(height, size.y);
        pen += size.x + (if is_leftward { lead } else { trail });
    }
    // Each run counted as a line of its own.
    for index in 0 .. glyphs.items.count {
        glyphs[index].line = 0;
    }
    for index in 0 .. clusters.items.count {
        clusters[index].line = 0;
    }
    return .value(.{ pen, height });
};

const spaces_width := fn(opened: *Opened, spaces: String) -> s32 {
    let mut width: s32 = 0;
    for character in spaces {
        let mut advance: s32 = 0;
        if ttf.TTF_GetGlyphMetrics(opened.raw, u32.(character), .none, .none, .none, .none, &mut advance) {
            width += advance;
        }
    }
    return width;
};

// Measuring.

/// Two of the shaper's whole pixels, as a draw takes them.
const real := fn(x: s32, y: s32) -> f32x2 {
    return .{ convert.round_nearest(f32, x), convert.round_nearest(f32, y) };
};

/// From one baseline to the next, 0 for a font that does not open.
pub const Font.line_height := fn(font: Font) -> f32 {
    let .some(opened) := font_open(font) else {
        return 0.0;
    };
    return convert.round_nearest(f32, ttf.TTF_GetFontLineSkip(opened.raw));
};

/// From the top of a line to its baseline.
pub const Font.ascent := fn(font: Font) -> f32 {
    let .some(opened) := font_open(font) else {
        return 0.0;
    };
    return convert.round_nearest(f32, ttf.TTF_GetFontAscent(opened.raw));
};

/// From the baseline down to the deepest letter, not negative.
pub const Font.descent := fn(font: Font) -> f32 {
    let .some(opened) := font_open(font) else {
        return 0.0;
    };
    return -convert.round_nearest(f32, ttf.TTF_GetFontDescent(opened.raw));
};

pub const Font.width := fn(font: Font, words: String) -> f32 {
    return font.measure(words).x;
};

/// The size `words` take, broken into lines of `room` unless that is 0.
pub const Font.measure := fn(font: Font, words: String, room: f32 = 0.0) -> f32x2 {
    let .some(run) := run_of(font, words, room) else {
        return .{ 0.0, 0.0 };
    };
    return real(run.size.x, run.size.y);
};

/// How far the first `bytes` of one line reach, laid out as part of the whole line.
pub const Font.advance := fn(font: Font, words: String, bytes: u64) -> f32 {
    if bytes >= words.count {
        return font.width(words);
    }
    let .some(run) := run_of(font, words) else {
        return 0.0;
    };
    let mut reach: s32 = 0;
    for cluster in run.clusters {
        if u64.(cluster.offset) + cluster.length <= bytes {
            reach = math.max(reach, cluster.x + cluster.width);
        }
    }
    return convert.round_nearest(f32, reach);
};

/// The bytes of the longest beginning of one line that fits `room`, never a part of a letter. `.none` for a text that
/// runs from right to left anywhere, whose beginning is not its left end.
pub const Font.fit := fn(font: Font, words: String, room: f32) -> ?u64 {
    if words.count == 0 or room <= 0.0 {
        return .some(0);
    }
    let .some(run) := run_of(font, words) else {
        return .none;
    };
    if run.is_leftward {
        return .none;
    }
    let mut kept: u64 = 0;
    for cluster in run.clusters {
        if cluster.line != 0 or convert.round_nearest(f32, cluster.x + cluster.width) > room {
            break;
        }
        kept = u64.(cluster.offset) + cluster.length;
    }
    return .some(kept);
};

// The atlas.

/// Every one of these letters that is not in the atlas yet, drawn into it in one copy. The copy goes to the GPU before
/// any frame that is open does, so a second window finds the letters too. Where it fails, the letters it was to bring
/// count as not there, and the next text that needs them tries again. `places` gets where each letter stands, which a
/// draw then reads without asking the atlas again; after a page was cleared in the call it is not up to date.
const letters_bake := fn(
    device: *mut gpu.Device,
    opened: *mut Opened,
    glyphs: Slice(*Glyph),
    places: Slice(*mut GlyphPlace),
) -> Result(void, gpu.Error) {
    let mut copy: ?gpu.Copy = .none;
    let mut entered := list.DynamicArray(GlyphKey).create(context.temporary);
    defer(.error) {
        if let .some(open) := &mut copy {
            open.close();
        }
        for key in &entered {
            _ = context.render2d.fonts.glyphs.remove(*key);
        }
    }
    letters_upload(device, opened, glyphs, places, &mut copy, &mut entered)!;
};

const letters_upload := fn(
    device: *mut gpu.Device,
    opened: *mut Opened,
    glyphs: Slice(*Glyph),
    places: Slice(*mut GlyphPlace),
    copy: *mut ?gpu.Copy,
    entered: *mut list.DynamicArray(GlyphKey),
) -> Result(void, gpu.Error) {
    let fonts := &mut context.render2d.fonts;
    for index in 0 .. glyphs.count {
        let glyph := &glyphs[index];
        let key: GlyphKey = .{ font = opened.id, index = glyph.index, face = glyph.face };
        if let .some(known) := fonts.glyphs.get(key) {
            places[index] = known;
            if known.width > 0 {
                fonts.pages[known.page].used = fonts.uses;
            }
            continue;
        }
        let raw := if glyph.face == 0 { opened.raw } else { opened.behind[u64.(glyph.face) - 1] };
        let picture := glyph_draw(raw, glyph.index)!;
        let mut place: GlyphPlace = .{};
        if picture.size.x > 0 and picture.size.y > 0 {
            place = place_find(device, copy, picture.size)!;
        }
        if place.width > 0 {
            if *copy is .none {
                *copy = .some(device.copy_begin()!);
            }
            if let .some(open) := &mut *copy {
                let region: gpu.Region = .{ x = place.x, y = place.y, width = place.width, height = place.height };
                open.texture(fonts.pages[place.page].texture, region, picture.coverage)!;
            }
        }
        entered.push(key)!;
        fonts.glyphs.put(key, place)!;
        places[index] = place;
        fonts.statistics.letters += 1;
    }
    if let .some(open) := &mut *copy {
        open.end()!;
        context.live.set(fonts.object, LETTERS, fonts.statistics.letters);
    }
};

const GlyphPicture := struct {
    coverage: Slice(*mut u8) = .{};
    size: u32x2 = .{ 0, 0 };
};

/// The letter's coverage, or its distances, a byte a texel in `context.temporary`. By its number in the face, since a
/// ligature has no character of its own. One without ink is empty.
const glyph_draw := fn(raw: *mut ttf.TTF_Font, index: u32) -> Result(GlyphPicture, gpu.Error) {
    let mut kind := ttf.TTF_IMAGE_INVALID;
    let .some(drawn) := ttf.TTF_GetGlyphImageForIndex(raw, index, &mut kind) else {
        return .value(.{});
    };
    defer sdl.SDL_DestroySurface(drawn);
    // Only this format has alpha at a known byte on every machine.
    let .some(surface) := sdl.SDL_ConvertSurface(drawn, sdl.SDL_PIXELFORMAT_RGBA32) else {
        return .value(.{});
    };
    defer sdl.SDL_DestroySurface(surface);
    let .some(start) := meta.cast(u8, surface.pixels) else {
        return .value(.{});
    };
    let width := gpu.number(u64, surface.w, .text_shape, "a letter's width")!;
    let height := gpu.number(u64, surface.h, .text_shape, "a letter's height")!;
    let pitch := gpu.number(u64, surface.pitch, .text_shape, "the bytes of a letter's row")!;
    let texels: Slice(*u8) = .{ start, count = pitch * height };
    let coverage := context.temporary.push_uninitialized(u8, width * height)!;
    for row in 0 .. height {
        for column in 0 .. width {
            coverage[row * width + column] = texels[row * pitch + column * 4 + 3];
        }
    }
    return .value(.{ coverage, size = .{ convert.exact(u32, width), convert.exact(u32, height) } });
};

/// Room in the atlas, none for a letter larger than a page. Where every page is full, the one longest unused is cleared.
const place_find := fn(device: *mut gpu.Device, copy: *mut ?gpu.Copy, size: u32x2) -> Result(GlyphPlace, gpu.Error) {
    let fonts := &mut context.render2d.fonts;
    if size.x + 2 > PAGE_SIDE or size.y + 2 > PAGE_SIDE {
        log.warn("a letter is larger than a page of the atlas and is left out", .{ width = size.x, height = size.y });
        return .value(.{});
    }
    for index in 0 .. fonts.pages.count {
        if let .some(place) := page_take(&mut fonts.pages[index], convert.exact(u32, index), size) {
            fonts.pages[index].used = fonts.uses;
            return .value(place);
        }
    }
    if fonts.pages.count == PAGES_MAX {
        let oldest := page_oldest(fonts);
        page_clear(device, copy, oldest)!;
        let place := page_take(&mut fonts.pages[oldest], convert.exact(u32, oldest), size).or(.{});
        return .value(place);
    }
    let texture := page_create(device)!;
    _ = fonts.pages.push(.{ texture, used = fonts.uses });
    fonts.statistics.pages = fonts.pages.count;
    context.live.set(fonts.object, PAGES, fonts.pages.count);
    let last := fonts.pages.count - 1;
    return .value(page_take(&mut fonts.pages[last], convert.exact(u32, last), size).or(.{}));
};

/// The page whose letters were drawn longest ago.
const page_oldest := fn(fonts: *Fonts) -> u64 {
    let mut oldest: u64 = 0;
    for index in 0 .. fonts.pages.count {
        oldest = if fonts.pages[index].used < fonts.pages[oldest].used { index } else { oldest };
    }
    return oldest;
};

/// Empties a page: its letters leave the atlas and it starts anew on a fresh texture. What was gathered still shows
/// letters of the old page, so it is drawn before they go. The new texture takes its place, since a frame that is not
/// submitted yet reads the old one.
const page_clear := fn(device: *mut gpu.Device, copy: *mut ?gpu.Copy, index: u64) -> Result(void, gpu.Error) {
    let fonts := &mut context.render2d.fonts;
    if let .some(open) := &mut *copy {
        open.end()!;
    }
    *copy = .none;
    for canvas in 0 .. context.render2d.canvases.count {
        context.render2d.canvases[canvas].flush(.full);
    }
    // The keys of the letters that go, with room for all of them, and the new texture are made first, so a refusal
    // leaves the page as it was.
    let scratch := context.temporary;
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    let mut gone := list.DynamicArray(GlyphKey).create(scratch);
    gone.reserve(fonts.glyphs.count)!;
    let texture := page_create(device)!;
    device.texture_release(fonts.pages[index].texture);
    fonts.pages[index] = .{ texture, used = fonts.uses };
    letters_forget(fonts, convert.exact(u32, index), &mut gone);
    fonts.statistics.cleared += 1;
    context.live.add(fonts.object, CLEARED);
    log.info(
        "every page of letters was full, so the one longest unused starts anew",
        .{ cleared = fonts.statistics.cleared },
    );
};

/// Takes the letters that stand on the page out of the atlas. Those without ink stay, since no page holds them. `gone`
/// has room for every letter of the atlas.
const letters_forget := fn(fonts: *mut Fonts, page: u32, gone: *mut list.DynamicArray(GlyphKey)) {
    for (key, place) in &fonts.glyphs {
        if place.width > 0 and place.page == page and gone.push(*key) is .error(_) {
            unreachable;
        }
    }
    for index in 0 .. gone.items.count {
        _ = fonts.glyphs.remove(gone.items[index]);
    }
    fonts.statistics.letters = fonts.glyphs.count;
};

const page_create := fn(device: *mut gpu.Device) -> Result(gpu.Texture, gpu.Error) {
    let before := device.purpose_set(gpu.Label.of("text"));
    defer _ = device.purpose_set(before);
    let texture := device.texture_create(
        .{ name = "letters", width = PAGE_SIDE, height = PAGE_SIDE, format = sdl.SDL_GPU_TEXTUREFORMAT_R8_UNORM },
    )!;
    defer(.error) device.texture_release(texture);
    // The texels between letters have to be empty, and fresh memory is not. The zeros are given back once the copy has
    // staged them.
    let scratch := context.temporary;
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    let empty := scratch.push_slice(u8, u64.(PAGE_SIDE) * PAGE_SIDE)!;
    let mut copy := device.copy_begin()!;
    defer copy.close();
    copy.texture(texture, .{ width = PAGE_SIDE, height = PAGE_SIDE }, empty)!;
    copy.end()!;
    return .value(texture);
};

/// With an empty texel around it, so a filter finds nothing of its neighbour.
const page_take := fn(page: *mut Page, index: u32, size: u32x2) -> ?GlyphPlace {
    let height := (size.y + 1 + SHELF_STEP - 1) / SHELF_STEP * SHELF_STEP;
    let .some(shelf) := shelf_find(page, size, height) else {
        return .none;
    };
    let place: GlyphPlace = .{ page = index, x = shelf.x + 1, y = shelf.y + 1, width = size.x, height = size.y };
    shelf.x += size.x + 1;
    return .some(place);
};

/// The shelf a letter stands on: one of its height class with room, else a new one, else the lowest taller one with room.
const shelf_find := fn(page: *mut Page, size: u32x2, height: u32) -> ?*mut Shelf {
    let mut taller: ?u64 = .none;
    for index in 0 .. page.shelves.count {
        let shelf := &page.shelves[index];
        if shelf.x + size.x + 2 > PAGE_SIDE or shelf.height < height {
            continue;
        }
        if shelf.height == height {
            return .some(&mut page.shelves[index]);
        }
        if let .some(held) := taller {
            if shelf.height >= page.shelves[held].height {
                continue;
            }
        }
        taller = .some(index);
    }
    // Room below the last shelf for the letter and the empty texel under it.
    if page.y + size.y + 2 <= PAGE_SIDE {
        let new_height := math.min(height, PAGE_SIDE - page.y);
        if page.shelves.push(.{ y = page.y, height = new_height }) is .value(_) {
            page.y += new_height;
            return .some(&mut page.shelves[page.shelves.count - 1]);
        }
    }
    let .some(index) := taller else {
        return .none;
    };
    return .some(&mut page.shelves[index]);
};

// Drawing.

pub const Align := enum u8 {
    start;
    center;
    end;
};

pub const TextOptions := struct {
    color: Color = WHITE;
    /// Lines are broken to fit it, 0 for lines as they come.
    room: f32 = 0.0;
    /// Within `room`, or about the position without one.
    align: Align = .start;
    /// Times the font's own distance between lines.
    line_spacing: f32 = 1.0;
    /// 0 for all.
    lines_max: u32 = 0;
    /// Three dots after the last line where some were left out. They may stand past `room`.
    has_ellipsis: b8 = false;
};

/// Draws `words` with the top left corner at `position` and returns the size they take.
pub const text := fn(
    view: *mut window.Window,
    font: Font,
    words: String,
    position: f32x2,
    options: TextOptions = .{},
    site: meta.Location = meta.caller(),
) -> f32x2 {
    record(font, words, position, &options);
    let .some(run) := run_of(font, words, options.room) else {
        if let .some(canvas) := canvases.canvas_of(view) {
            canvas.drop("text", .font_missing, site);
        }
        return .{ 0.0, 0.0 };
    };
    let line_height := font.line_height() * (if options.line_spacing > 0.0 { options.line_spacing } else { 1.0 });
    let count := if options.lines_max > 0 {
        math.min(run.lines.count, u64.(options.lines_max))
    } else {
        run.lines.count
    };
    let mut widest: f32 = 0.0;
    for index in 0 .. count {
        widest = math.max(widest, convert.round_nearest(f32, run.lines[index].width));
    }
    let size: f32x2 = .{ widest, line_height * convert.round_nearest(f32, count) };
    let .some(canvas) := canvases.canvas_of(view) else {
        return size;
    };
    if canvas.frame is .none {
        canvas.drop("text", .no_frame, site);
        return size;
    }
    if options.color.alpha <= 0.0 or run.glyphs.count == 0 {
        canvas.drop("text", .invisible, site);
        return size;
    }
    let ellipsis: ?*Run = if options.has_ellipsis and count < run.lines.count { run_of(font, "...") } else { .none };
    for index in 0 .. count {
        let line := &run.lines[index];
        let free := options.room - convert.round_nearest(f32, line.width);
        let shift: f32 = switch options.align {
            case .start: { 0.0 };
            case .center: { free * 0.5 };
            case .end: { free };
        };
        // Letters stand relative to the run, and the lines are placed here.
        let down := convert.round_nearest(f32, index) * line_height - convert.round_nearest(f32, line.y);
        let origin := position + f32x2.{ shift, down };
        glyphs_draw(
            canvas,
            font,
            run.glyphs[u64.(line.first) .. u64.(line.first) + line.count],
            origin,
            &options,
            site,
        );
        if let .some(dots) := ellipsis and index + 1 == count {
            let after := origin + real(line.width, line.y);
            glyphs_draw(canvas, font, dots.glyphs, after, &options, site);
        }
    }
    return size;
};

/// Some of a run's letters, one call for each page of the atlas they lie on, which is mostly one.
const glyphs_draw := fn(
    canvas: *mut Canvas,
    font: Font,
    glyphs: Slice(*Glyph),
    origin: f32x2,
    options: *TextOptions,
    site: meta.Location,
) {
    let fonts := &mut context.render2d.fonts;
    let .some(opened) := font_open(font) else {
        canvas.drop("text", .font_missing, site);
        return;
    };
    let .some(frame) := canvas.frame else {
        return;
    };
    // The places of the letters, made once here and read below for each page. They are given back at the end, and so is
    // what the bake drew into the temporary arena.
    let scratch := context.temporary;
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    let .value(places) := scratch.push_uninitialized(GlyphPlace, glyphs.count) else {
        canvas.drop("text", .out_of_memory, site);
        return;
    };
    let mut is_baked := false;
    // A second time where the first cleared a page under its own letters.
    for _ in 0 .. 2 {
        if is_baked {
            break;
        }
        let cleared := fonts.statistics.cleared;
        if let .error(failure) := letters_bake(frame.device, opened, glyphs, places) {
            log.error("letters were not drawn into the atlas", .{ failure = f"{failure}" });
            canvas.drop("text", .out_of_memory, site);
            return;
        }
        is_baked = fonts.statistics.cleared == cleared;
    }
    if not is_baked {
        log.warn("a text has more letters than the atlas holds", .{ letters = glyphs.count });
        canvas.drop("text", .too_large, site);
        return;
    }
    let packed := shader.color_pack(options.color.to_vector());
    let side := convert.round_nearest(f32, PAGE_SIDE);
    let kind: shader.Kind = if font.is_scalable { .distance } else { .coverage };
    // Half of what one pixel crosses of the distances, whose range is twice the spread. A magnified letter crosses less
    // a pixel, which keeps its edge one pixel wide, and never nothing, which the shader would divide by.
    let smoothing := 0.25 / (convert.round_nearest(f32, DISTANCE_SPREAD) * math.clamp(canvas.zoom(), 0.001 ..= 512.0));
    let filter: gpu.Filter = if font.is_scalable { .linear } else { .nearest };
    // The letters of each page, counted in one pass.
    let mut counts := meta.zero(u32[PAGES_MAX]);
    for index in 0 .. places.count {
        if places[index].width > 0 {
            counts[places[index].page] += 1;
        }
    }
    for page in 0 .. fonts.pages.count {
        let on_page := counts[page];
        if on_page == 0 {
            continue;
        }
        fonts.pages[page].used = fonts.uses;
        let texture: gpu.Binding = .{ texture = fonts.pages[page].texture, sampler = .some(.{ filter }) };
        let need: canvases.Need = .{ texture = .some(texture), vertices = on_page * 4, indices = on_page * 6 };
        let .some(room) := canvas.room("text", &need, site) else {
            return;
        };
        let shape := shader.kind_pack(kind, room.slot, smoothing);
        let mut quad: u32 = 0;
        for index in 0 .. glyphs.count {
            let place := places[index];
            if not place.is_on(page) {
                continue;
            }
            let glyph := &glyphs[index];
            let mut low := origin + real(glyph.x, glyph.y);
            if not font.is_scalable {
                // On whole pixels, as the letter's picture was made.
                low = .{ math.round(low.x), math.round(low.y) };
            }
            let size := real(glyph.width, glyph.height);
            let source := cameras.size_in_pixels(.{ place.x, place.y }) + real(glyph.source_x, glyph.source_y);
            room.quad(
                quad,
                .{ low, .{ low.x + size.x, low.y }, low + size, .{ low.x, low.y + size.y } },
                source / side,
                (source + size) / side,
                packed,
                shape,
            );
            quad += 1;
        }
        canvas.room_close(&room);
    }
};

const GlyphPlace.is_on := fn(place: GlyphPlace, page: u64) -> b8 {
    return place.width > 0 and place.page == page;
};

/// As the C engine writes its two calls down.
const record := fn(font: Font, words: String, position: f32x2, options: *TextOptions) {
    let .some(written) := canvases.recording() else {
        return;
    };
    let fonts := &context.render2d.fonts;
    let index := u64.(font.face.index);
    let name := if index < fonts.sources.count {
        fonts.sources[index].name
    } else if index < BUILT_IN.count {
        BUILT_IN[index].name
    } else {
        ""
    };
    if options.room == 0.0 and options.align == .start and options.lines_max == 0 and options.line_spacing == 1.0 {
        written.call("text_with_font");
        written.write(name);
        written.write(font.size);
        written.write(words);
        written.write(position);
        written.write(options.color);
        return;
    }
    written.call("text_box");
    written.write(words);
    written.write(position);
    written.write(options.room);
    // Its callers leave 0 for the font's own.
    let line_spacing: f32 = if options.line_spacing == 1.0 { 0.0 } else { options.line_spacing };
    written.write(line_spacing);
    written.write(font.size);
    written.write(s32.(meta.enum_value(options.align)));
    written.write(options.lines_max);
    written.write(options.has_ellipsis);
    written.write(options.color);
    written.write(name);
};
