//! Assets: images, models, fonts and data files a program names by constants.
//!
//! ```nya
//! const HERO := asset.image("hero.png");
//!
//! #app.System.{ phase = .draw }
//! const hero_draw := fn(view: *mut window.Window) {
//!     render2d.image(view, HERO, .{});
//! };
//! ```
//!
//! `asset.image` reads the file while compiling, so a missing file, or one that is no image, does not build. Where the
//! bytes come from at run time is one choice of the program, written once, and nothing else changes with it:
//!
//! ```nya
//! #asset.Settings.{ from = if build.mode == .release { .embedded } else { .directory } }
//! const _ := .{};
//! ```
//!
//! A program under `app.run` has one store, `context.assets`, which systems of this module open, update and close. The
//! first use of a constant there loads it. What must be there before it is drawn is opened, and closed, by hand, and a
//! program with a loop of its own makes the store itself:
//!
//! ```nya
//! let mut assets := asset.Assets.create(.{ memory, device })!;
//! defer assets.destroy();
//! let hero := assets.open(HERO)!;
//! defer assets.close(hero);
//! let texture := assets.wait(hero)!;
//! // once per frame, before it draws
//! assets.update();
//! ```
//!
//! Loader threads read and decode; `update`, on the thread that owns the device, uploads what they finished, looks for
//! changed files and frees what nobody uses once the budget asks. When a load ends is not part of a simulation's inputs:
//! a tick reads `HERO.facts` or what `wait` returned, never whether something is there yet.
//!
//! Every asset stands in `context.live` as `asset`, and `assets.walk()` yields each with its file, state, bytes in
//! memory and on the GPU, users with the places that opened it, age, draws that came too early and last failure.
scope asset;

const .{ MachineTable, RigData } := scope "engine/skeleton";
const app := scope "engine/app";
const arena := scope "std/arena";
const atomic := scope "std/atomic";
const build := scope "std/build";
const convert := scope "std/convert";
const error := scope "std/error";
const file := scope "std/file";
const gpu := scope "engine/gpu";
const handle := scope "std/handle";
const hash := scope "std/hash";
const io := scope "std/io";
const iter := scope "std/iter";
const job := scope "std/job";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const map := scope "std/map";
const math := scope "std/math";
const meta := scope "std/meta";
const names := scope "engine/shown";
const paths := scope "std/path";
const sdl := scope "sdl";
const serde := scope "std/serde";
const slice := scope "std/slice";
const storage := scope "std/memory";
const text := scope "std/text";
const thread := scope "std/thread";
const time := scope "std/time";

pub const atlas := scope "engine/asset/atlas";
pub const blocks := scope "engine/asset/blocks";
pub const lut := scope "engine/asset/lut";
pub const pack := scope "engine/asset/pack";
pub const png := scope "engine/asset/png";
pub const .{ Font, FontOptions } := scope "engine/asset/font";
pub const .{ Compression, Moment, PIXEL_ART, Texture, TextureOptions } := scope "engine/asset/image";
pub const .{ Lut, LutOptions } := lut;
pub const .{ Bounds, Mesh, MeshOptions, Part, SkinnedVertex, Vertex, bounds_of } := scope "engine/asset/mesh";

/// What one asset may take in memory.
pub const ASSET_BYTES_MAX: u64 = 1 << 32;

/// The address space an asset gets at first, since thousands of them with the whole of `ASSET_BYTES_MAX` leave none on a
/// phone. One that does not fit is loaded a second time with all of it.
const ASSET_BYTES_FIRST: u64 = 1 << 28;
const STAGING_BYTES_FIRST: u64 = 1 << 30;

/// For the words that name a file opened by path, and the paths of the files a load read.
const WORDS_BYTES_MAX: u64 = 1 << 20;

/// How many files a second are asked for their time of change, so a program with thousands of them asks each less often.
const LOOKS_PER_SECOND: u64 = 2000;

/// The first pause before a load that failed for no fault of the file is tried again. Each failure in a row doubles it, up
/// to `RETRY_DOUBLINGS` times.
const RETRY_PAUSE: time.Duration = time.milliseconds(250);
const RETRY_DOUBLINGS: u32 = 7;

/// Loads handed to the loader threads at once. More wait their turn in `update`.
pub const LOADS_MAX: u64 = 256;

/// What the loads of one `update` send to the GPU together. The rest waits for the next, since the staging memory grows
/// to the most that was ever sent at once and stays so large. An asset that is larger goes alone. Judged by the memory a
/// load staged, so an image decoded while compiling, or a model that keeps its vertices, can pass it by one asset.
const UPLOAD_BYTES_MAX: u64 = 1 << 26;

/// The same for the list of all assets, which holds none of their contents.
const STORE_BYTES_MAX: u64 = 1 << 30;

const FAILURE_BYTES_MAX: u64 = 256;

/// What a program chooses once for all its assets: it tags one declaration with it, and what it leaves out stays.
pub const Settings := struct {
    from: Place = .embedded;
    /// Where the project's root lies at run time, for `.directory` and for files opened by path.
    root: String = ".";
    /// The file of `.pack`.
    pack: String = "assets.pack";
    /// Started with the first load they are needed for. 0 decodes in `update` itself, on one thread and in the order the
    /// assets were opened.
    loaders: u32 = 2;
    /// An embedded file no larger than this is ready in the frame that first uses it, decoded there and then. The frame
    /// waits where the loader threads hold all of `decoding_bytes_max`.
    immediate_bytes_max: u64 = 1 << 20;
    /// What all assets together should not pass, in memory and on the GPU. Over it, assets nobody uses go first; what is
    /// in use always stays, and is reported.
    memory_bytes_max: u64 = 1 << 30;
    gpu_bytes_max: u64 = 1 << 30;
    /// What decoding images may take at one time, over all loader threads. An image whose head asks for more than all of
    /// it is refused before anything is reserved, and one that asks for more than is left waits for the others. Decoded
    /// pixels that wait for their upload are not counted.
    decoding_bytes_max: u64 = 1 << 30;
    /// What assets nobody uses may keep in both, so using one again costs nothing.
    unused_bytes_max: u64 = 1 << 28;
    /// How often a file in use is asked for its time of change, and never where the assets are embedded or packed. With
    /// many files less often, `LOOKS_PER_SECOND`.
    watch_every: time.Duration = time.milliseconds(100);
};

pub const Place := enum u8 {
    /// In the executable, which then is the one file to ship.
    embedded;
    /// Read from the project's own files under `Settings.root`, and read again when they change.
    directory;
    /// Read from the one file `Settings.pack`, which `asset.pack.write` makes.
    pack;
};

/// The tag's check, R-175: two choices would leave open which one holds.
pub const Settings.check := fn(_: *Settings, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    if meta.tagged(Settings).count <= 1 {
        return .{};
    }
    return meta.refused(target.span, "a program chooses the settings of its assets once");
};

/// The choice the program made, a constant.
pub const SETTINGS: Settings = settings_read();

const settings_read := fn() -> Settings {
    for entry in meta.tagged(Settings) {
        return *entry.tag;
    }
    return .{};
};

/// What a type attaches to be loaded as an asset. A type of the program's own does so exactly as `Texture` here does.
pub const Loadable := struct {};

/// What the program may choose for each asset. Two choices for one file are two assets.
pub const Loadable.Options: type;

/// What `check` found while compiling, a constant beside the asset's name.
pub const Loadable.Facts: type;

/// What a list or a log calls the type.
pub const Loadable.asset_name: String;

/// Runs while compiling, so it reaches no C library, R-077. The error is what the build reports at the path.
pub const Loadable.check: fn(bytes: Slice(*u8), options: *Self.Options) -> Result(Self.Facts, String);

/// Runs on a loader thread, or on the caller's in `wait`: no device, no window.
/// `facts` are `check`'s where the bytes are the very ones it saw, so what it worked out need not be done again.
///
/// The result belongs in `loading.memory`, which is freed with this version of the asset, and what only the load needs in
/// `loading.staging`. `context.allocator` is `loading.memory` here, on a loader and in `update` alike. The arena is moved
/// once the asset is ready: a container in the result is only read from then on, and must not grow.
pub const Loadable.decode: fn(
    loading: *mut Loading,
    options: *Self.Options,
    facts: ?*Self.Facts,
) -> Result(Self, Failure);

/// Whether an embedded asset still needs its file at run time, or its facts already hold all of it.
pub const Loadable.needs_file := fn(_: *Self.Facts) -> b8 {
    return true;
};

/// Runs in `update`, on the device's thread, before anybody sees the asset.
pub const Loadable.upload := fn(_: *mut Self, _: *mut Uploads) -> Result(void, Failure) {};

/// Gives back what no arena holds: GPU objects and what C libraries allocated.
pub const Loadable.release := fn(_: *mut Self, _: ?*mut gpu.Device) {};

/// One file of the program, named and checked while compiling.
pub const Asset := struct(K: type) {
    source: Source;
    options: K.Options;
    /// `HERO.facts.width` is a constant.
    facts: K.Facts;
};

pub const Source := struct {
    /// From the project's root.
    path: String;
    /// Empty unless the program embeds its assets.
    bytes: Slice(*u8);
    size_bytes: u64;
    /// Of the file as it was compiled against, which tells a patched constant from the one before.
    hash: u64;
    /// The declaration that names it.
    site: meta.Location;
    /// Those it reads besides its own, `beside`. Only a program that embeds its assets needs them named.
    others: Slice(*File) = .{};
};

/// A file another asset reads, as the image of a model.
pub const File := struct {
    path: String;
    /// Empty unless the program embeds its assets.
    bytes: Slice(*u8);
};

/// Any type that is `Loadable`: `asset.named(Heightmap, "island.r16", .{ side = 512 })`. The path is relative to the
/// file that writes it.
pub const named := fn(
    $K: meta.Code,
    $path: meta.Code,
    $options: meta.Code = quote { .{} },
    $others: meta.Code = quote { .{} },
) -> meta.Code {
    return quote {
        const NAMED := declared($K, $path, file.embed($path), $options, $others);
        NAMED
    };
};

/// Names a file an asset reads besides its own, so it is embedded with it: `.{ asset.beside("wheel.png") }`.
pub const beside := fn($path: meta.Code) -> meta.Code {
    return quote { beside_declared($path, file.embed($path)) };
};

pub const beside_declared := fn($path: String, $content: Slice(*u8), site: meta.Location = meta.caller()) -> File {
    return .{ path = whole_path(path, site), bytes = if SETTINGS.from == .embedded { content } else { .{} } };
};

const whole_path := fn($path: String, site: meta.Location) -> String {
    let .value(whole) := paths.join(meta.arena(), paths.directory(site.file), path) else {
        meta.fail_at(path, 0, "the path does not fit the compiler's memory");
    };
    return whole;
};

pub const image := fn($path: meta.Code, $options: meta.Code = quote { .{} }) -> meta.Code {
    return named(quote { Texture }, path, options);
};

pub const mesh := fn(
    $path: meta.Code,
    $options: meta.Code = quote { .{} },
    $others: meta.Code = quote { .{} },
) -> meta.Code {
    return named(quote { Mesh }, path, options, others);
};

/// The states of `engine/skeleton/machine`, each name in it checked.
pub const machine := fn($path: meta.Code) -> meta.Code {
    return named(quote { MachineTable }, path, quote { .{} });
};

/// The chains and aims of `engine/skeleton/rig`. Whether a skeleton has the bones is seen when they meet, `Rig.create`.
pub const rig := fn($path: meta.Code) -> meta.Code {
    return named(quote { RigData }, path, quote { .{} });
};

pub const font := fn($path: meta.Code, $options: meta.Code = quote { .{} }) -> meta.Code {
    return named(quote { Font }, path, options);
};

pub const grade := fn($path: meta.Code, $options: meta.Code = quote { .{} }) -> meta.Code {
    return named(quote { Lut }, path, options);
};

pub const bytes := fn($path: meta.Code) -> meta.Code {
    return named(quote { Bytes }, path, quote { .{} });
};

pub const words := fn($path: meta.Code) -> meta.Code {
    return named(quote { Words }, path, quote { .{} });
};

/// A `.nc` file read as a `T`, R-177: a field missing, unknown or of another type does not build.
pub const data := fn($T: meta.Code, $path: meta.Code) -> meta.Code {
    return named(quote { Data($T) }, path, quote { .{} });
};

pub const declared := fn(
    K: type,
    $path: String,
    $content: Slice(*u8),
    $options: K.Options,
    $others: Slice(*File) = .{},
    site: meta.Location = meta.caller(),
) -> Asset(K)
requires K: Loadable
{
    let facts := switch K.check(content, &options) {
        case .value(found): { found };
        case .error(reason): { meta.fail_at(path, 0, reason) };
    };
    return .{
        source = .{
            path = whole_path(path, site),
            bytes = if SETTINGS.from == .embedded and K.needs_file(&facts) { content } else { .{} },
            size_bytes = content.count,
            hash = files_hash(content, others),
            site,
            others,
        },
        options,
        facts,
    };
};

/// Of all the bytes an asset is made of, so an embedded one is loaded again also when a file beside it changed.
const files_hash := fn(content: Slice(*u8), others: Slice(*File)) -> u64 {
    let mut whole := hash.wyhash(content);
    for other in others {
        whole = hash.wyhash(other.bytes, whole);
    }
    return whole;
};

pub const Failure := union {
    out_of_memory;
    not_found: file.NotFound;
    failed: file.Failure;
    /// The bytes are no asset of the type, in the decoder's words.
    malformed: String;
    /// The bytes are whole, and this machine or this build cannot take them.
    unsupported: String;
};

pub const Failure.format := fn(failure: *Failure, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    switch *failure {
        case .out_of_memory: { out.write("out of memory")!; };
        case .not_found(missing): { out.write(f"no file {missing.path}")!; };
        case .failed(refusal): { out.write(f"reading {refusal.path} failed with code {refusal.code}")!; };
        case .malformed(reason), .unsupported(reason): { out.write(reason)!; };
    }
};

/// What a `decode` works with.
pub const Loading := struct {
    /// For messages, and for files that lie beside this one.
    path: String;
    bytes: Slice(*u8);
    /// Whether `bytes` are the executable's own, which stay as they are for the whole run: an embedded asset. A decoder
    /// keeps the slice itself then and copies it only where this is false, since the others lie in `staging`.
    is_static: b8 = false;
    /// The asset's own, freed with it.
    memory: *mut arena.Arena;
    /// Gone once the asset is ready, after its `upload`: pixels on their way to the GPU belong here.
    staging: *mut arena.Arena;
    /// Whether the device samples BC1 and BC3.
    has_blocks: b8;
    /// Reads a file beside this one from wherever this one came from, into `staging`. The path may come out of the file:
    /// one that leads out of the program's data is refused, `beside_path`.
    beside: fn(loading: *mut Loading, path: String) -> Result(Slice(*u8), Failure);
    store: *Shared;
    /// Where `beside` notes what it read, for an asset whose files are watched.
    files: ?*mut Files = .none;
    /// Of an embedded asset.
    others: Slice(*File) = .{};
    /// Workers a decoder may spread independent work over, as the block compression of a texture. `.none` runs it on the
    /// loader's own thread, and is what the compiler has.
    jobs: ?*mut job.Pool = .none;
};

/// The bytes of the asset as they are to stay: the executable's own where `is_static`, else a copy in `memory`, since
/// `staging` goes once the asset is ready.
pub const Loading.bytes_kept := fn(loading: *mut Loading) -> Result(Slice(*u8), arena.OutOfMemory) {
    if loading.is_static {
        return .value(loading.bytes);
    }
    let copied := loading.memory.copy(loading.bytes)!;
    return .value(copied);
};

/// `return .error(loading.malformed(f"a row of {count} values"));`
pub const Loading.malformed := fn(loading: *mut Loading, reason: String) -> Failure {
    let .value(kept) := arena.print(loading.staging, reason) else {
        return .out_of_memory;
    };
    return .malformed(kept);
};

pub const Loading.unsupported := fn(loading: *mut Loading, reason: String) -> Failure {
    let .value(kept) := arena.print(loading.staging, reason) else {
        return .out_of_memory;
    };
    return .unsupported(kept);
};

/// Pixels to become a texture, their rows without gaps.
pub const Pixels := struct {
    bytes: Slice(*u8);
    width: u32;
    height: u32;
    format: sdl.SDL_GPUTextureFormat = sdl.SDL_GPU_TEXTUREFORMAT_R8G8B8A8_UNORM;
};

/// The copies of one `update`, submitted together.
pub const Uploads := struct {
    device: ?*mut gpu.Device;
    /// The memory of the asset being uploaded.
    memory: *mut arena.Arena;
    copy: ?gpu.Copy = .none;
    /// What the asset being uploaded takes on the GPU so far.
    gpu_bytes: u64 = 0;
    /// What all assets of this `update` have sent.
    sent_bytes: u64 = 0;
    /// One of the submissions of this `update` failed, so what it carried is undefined.
    is_lost: b8 = false;
};

/// A texture that holds `pixels` once the copies are submitted, or `.none` where the program has no device. With
/// `has_levels` the GPU draws the smaller versions, which it cannot for compressed blocks.
pub const Uploads.texture := fn(
    uploads: *mut Uploads,
    pixels: Pixels,
    name: String,
    sampler: gpu.SamplerOptions = .{},
    has_levels: b8 = false,
) -> Result(?gpu.Texture, Failure) {
    let .some(device) := uploads.device else {
        return .value(.none);
    };
    let levels: u32 = if has_levels { levels_of(pixels.width, pixels.height) } else { 1 };
    let drawn: sdl.SDL_GPUTextureUsageFlags = if levels > 1 { sdl.SDL_GPU_TEXTUREUSAGE_COLOR_TARGET } else { 0 };
    let texture := switch device.texture_create(
        .{
            name,
            width = pixels.width,
            height = pixels.height,
            levels,
            format = pixels.format,
            usage = sdl.SDL_GPU_TEXTUREUSAGE_SAMPLER | drawn,
            sampler,
        },
    ) {
        case .value(made): { made };
        case .error(reason): { return .error(gpu_failure(uploads.memory, reason)); };
    };
    if let .error(reason) := uploads.fill(device, texture, pixels.bytes, levels > 1) {
        device.texture_release(texture);
        return .error(gpu_failure(uploads.memory, reason));
    }
    uploads.gpu_bytes += device.texture(texture).bytes;
    return .value(.some(texture));
};

const Uploads.fill := fn(
    uploads: *mut Uploads,
    device: *mut gpu.Device,
    texture: gpu.Texture,
    content: Slice(*u8),
    has_levels: b8,
) -> Result(void, gpu.Error) {
    // An asset may have more textures than one copy makes levels for.
    if has_levels and uploads.is_full() {
        _ = uploads.submit();
    }
    if uploads.copy is .none {
        uploads.copy = .some(device.copy_begin()!);
    }
    if let .some(copy) := &mut uploads.copy {
        copy.texture(texture, .{}, content)!;
        uploads.sent_bytes += content.count;
        if has_levels {
            copy.levels_make(texture);
        }
    }
};

/// Vertices or other values on the GPU, or `.none` where the program has no device.
pub const Uploads.buffer := fn(uploads: *mut Uploads, values: Slice(*$T), name: String) -> Result(?gpu.Buffer, Failure)
requires values.count > 0
{
    let .some(device) := uploads.device else {
        return .value(.none);
    };
    return switch device.buffer_from(name, values) {
        case .value(made): {
            uploads.gpu_bytes += device.buffer(made).size;
            uploads.sent_bytes += device.buffer(made).size;
            .value(.some(made))
        };
        case .error(reason): { .error(gpu_failure(uploads.memory, reason)) };
    };
};

/// Of the names an asset adds in its `upload`, `engine/shown`. Two names with one id refuse the asset.
pub const Uploads.named := fn(uploads: *mut Uploads, added: Result(void, names.NameError)) -> Result(void, Failure) {
    return switch added {
        case .value(_): { .value() };
        case .error(.out_of_memory): { .error(.out_of_memory) };
        case .error(.clash(pair)): {
            .error(
                .unsupported(
                    arena.print(
                        uploads.memory,
                        f"the names {pair.known} and {pair.added} have the same id, so one of them needs another name",
                    )!,
                ),
            )
        };
    };
};

/// Down to a single pixel.
const levels_of := fn(width: u32, height: u32) -> u32 {
    let mut side := math.max(width, height);
    let mut levels: u32 = 1;
    while side > 1 limit none {
        side /= 2;
        levels += 1;
    }
    return levels;
};

const gpu_failure := fn(memory: *mut arena.Arena, reason: gpu.Error) -> Failure {
    return switch reason {
        case .memory: { .out_of_memory };
        case .refused(refused): {
            switch arena.print(memory, refused.reason) {
                case .value(kept): { .unsupported(kept) };
                case .error(_): { .out_of_memory };
            }
        };
    };
};

/// What SDL and its libraries say of their last failure on this thread.
pub const sdl_failure := fn(memory: *mut arena.Arena) -> Failure {
    let said: String = if let .some(reason) := sdl.SDL_GetError() { text.from_c(reason).or("") } else { "" };
    let shown := if said.count > 0 { said } else { "SDL refused without a reason" };
    let .value(kept) := arena.print(memory, shown) else {
        return .out_of_memory;
    };
    return .unsupported(kept);
};

/// Whether the copy at hand makes levels for no further texture.
const Uploads.is_full := fn(uploads: *Uploads) -> b8 {
    return if let .some(copy) := &uploads.copy { copy.levels.count >= copy.levels.capacity } else { false };
};

/// Whether what a load of so many bytes sends goes out in the same `update` as the loads before it.
const Uploads.has_room := fn(uploads: *Uploads, size: u64) -> b8 {
    let fits := uploads.sent_bytes == 0 or uploads.sent_bytes + size <= UPLOAD_BYTES_MAX;
    return fits and not uploads.is_full();
};

/// False when a submission of this `update` failed, so its textures are undefined.
const Uploads.submit := fn(uploads: *mut Uploads) -> b8 {
    if let .some(copy) := &mut uploads.copy {
        if let .error(reason) := copy.end() {
            log.error("the uploads of assets were not submitted", .{ reason });
            uploads.is_lost = true;
        }
        uploads.copy = .none;
    }
    return not uploads.is_lost;
};

pub const Options := struct {
    memory: *mut arena.Arena;
    /// `.none` in a program without a GPU: textures then keep their pixels.
    device: ?*mut gpu.Device = .none;
    /// `from` is what the program was compiled with and never another.
    settings: Settings = SETTINGS;
};

pub const State := enum u8 {
    /// Named, and not in memory: never asked for, or freed for the budget.
    unloaded;
    loading;
    ready;
    /// The last good version stands while a newer one loads.
    reloading;
    /// The last good version stands, and the file as it is now was refused.
    outdated;
    failed;
};

/// One use of an asset, from `open` to `close`.
pub const Reference := struct(K: type) {
    entry: u32;
    user: handle.Handle(User);
};

pub const User := struct {
    entry: u32;
    site: meta.Location;
    since: time.Duration;
};

const MEMORY: u64 = 0;
const GPU: u64 = 1;
const USERS: u64 = 2;
const LOADS: u64 = 3;
const FILE: u64 = 4;
const LOAD_TIME: u64 = 5;
const EARLY: u64 = 6;

const ASSET := live.Kind.{
    name = "asset",
    numbers = .{
        .{ name = "memory", unit = .bytes },
        .{ name = "gpu", unit = .bytes },
        .{ name = "users" },
        .{ name = "loads" },
        .{ name = "file", unit = .bytes },
        .{ name = "last load", unit = .nanoseconds },
        .{ name = "early draws" },
    },
    states = .{ "unloaded", "loading", "ready", "reloading", "outdated", "failed" },
};

const STORE_READY: u64 = 2;
const STORE_LOADING: u64 = 3;
const STORE_WAITING: u64 = 4;
const STORE_EVICTED: u64 = 5;

const STORE := live.Kind.{
    name = "assets",
    numbers = .{
        .{ name = "memory", unit = .bytes, bound = .evicts },
        .{ name = "gpu", unit = .bytes, bound = .evicts },
        .{ name = "ready" },
        .{ name = "loading" },
        .{ name = "waiting" },
        .{ name = "evicted" },
    },
};

/// A `Loadable` type with its name gone: one constant per type, made where the type is first used.
const Kind := struct {
    name: String;
    decode: fn(loading: *mut Loading, options: *u8, facts: ?*u8) -> Result(*mut u8, Failure);
    upload: fn(value: *mut u8, uploads: *mut Uploads) -> Result(void, Failure);
    release: fn(value: *mut u8, device: ?*mut gpu.Device);
};

const Kind.of := fn(K: type) -> Kind
requires K: Loadable
{
    return .{
        name = K.asset_name,
        decode = fn(loading, options, facts) {
            let known: ?*K.Facts = if let .some(checked) := facts { .some(
                meta.cast(*K.Facts, checked),
            ) } else { .none };
            let value := loading.memory.push(K)!;
            *value = K.decode(loading, meta.cast(*K.Options, options), known)!;
            return .value(meta.cast(*mut u8, value));
        },
        upload = fn(value, uploads) K.upload(meta.cast(*mut K, value), uploads),
        release = fn(value, device) K.release(meta.cast(*mut K, value), device),
    };
};

/// A load as the thread that runs it sees it. The store writes it before it is queued and reads it once `is_done`.
const Task := struct {
    is_done: atomic.Atomic(b8) = .{};
    memory: arena.Arena;
    staging: arena.Arena;
    files: ?Files = .none;
    value: ?*mut u8 = .none;
    failure: ?Failure = .none;
    size_bytes: u64 = 0;
    source_hash: u64 = 0;
    took: time.Duration = .{};
};

const Watch := struct {
    next: time.Duration = .{};
    /// Another state of the files than was loaded, kept until two looks in a row agree: before that somebody is still
    /// writing them.
    seen: ?u64 = .none;
};

/// The files one load read from the directory, whatever came of it, and when each was last changed.
const Files := struct {
    memory: arena.Arena;
    /// The asset's own is the first one noted, at the end of the chain.
    last: ?*Noted = .none;
    /// `Files.look` as it was at the load.
    loaded: u64 = 0;
};

const Noted := struct {
    path: String;
    before: ?*Noted;
};

const Files.create := fn(name: String) -> Result(Files, arena.OutOfMemory) {
    return .value(.{ memory = arena.Arena.create(.{ name, capacity_bytes = WORDS_BYTES_MAX })! });
};

/// `path` seen from the working directory. Before it is read: a write in between then shows as a change, and never goes
/// unseen.
const Files.note := fn(files: *mut Files, path: String) -> Result(void, arena.OutOfMemory) {
    let mut at := files.last;
    while let .some(noted) := at limit none {
        if noted.path == path {
            return;
        }
        at = noted.before;
    }
    let kept := files.memory.push(Noted)!;
    *kept = .{ path = arena.print(&mut files.memory, path)!, before = files.last };
    files.last = .some(kept);
    files.loaded ^= file_stamp(path, file_modified(path));
};

/// One number for a file as it is on the disk, also for one that is missing.
const file_stamp := fn(path: String, modified: ?time.Instant) -> u64 {
    return hash.of(.{ path, modified });
};

const file_modified := fn(path: String) -> ?time.Instant {
    return if let .value(found) := file.information(path) { .some(found.modified) } else { .none };
};

/// The state of all of them now. `.none` while the asset's own file is gone, as while an editor swaps it for its new
/// version.
const Files.look := fn(files: *Files) -> ?u64 {
    let mut whole: u64 = 0;
    let mut at := files.last;
    while let .some(noted) := at limit none {
        let modified := file_modified(noted.path);
        if noted.before is .none and modified is .none {
            return .none;
        }
        whole ^= file_stamp(noted.path, modified);
        at = noted.before;
    }
    return .some(whole);
};

/// The constant behind an entry as it stands now.
const Named := struct {
    source: Source;
    facts: *u8;
};

/// One asset under one choice of options. Its address stays until the store goes; one opened by path gives its place to
/// another once nobody uses it.
const Entry := struct {
    kind: *Kind;
    /// `asset.Texture ui/hero.png .{ filter = .linear, ... }`, one for each choice. The type stands in it as the program
    /// knows it, so one path asked for as two types is two assets.
    name: String;
    path: String;
    options: *u8;
    /// Reads the constant again, which a patch may have changed. `.none` for a file opened by path.
    named: ?fn() -> Named;
    /// The name, path and options of a file opened by path.
    words: ?arena.Arena = .none;
    /// A place nobody has, on `Assets.vacant`.
    is_vacant: b8 = false;
    place: Place;
    state: State = .unloaded;
    task: ?Task = .none;
    memory: ?arena.Arena = .none;
    value: ?*mut u8 = .none;
    memory_bytes: u64 = 0;
    gpu_bytes: u64 = 0;
    file_bytes: u64 = 0;
    source_hash: u64 = 0;
    users: u32 = 0;
    /// Rises with every version that becomes ready, so who keeps something derived sees that it is old.
    generation: u32 = 0;
    ready_at: time.Duration = .{};
    used_at: u64 = 0;
    took: time.Duration = .{};
    watch: Watch = .{};
    /// Of the last load, in a program that reads its assets from the directory.
    files: ?Files = .none;
    failure: ?Failure = .none;
    failure_bytes: u8[FAILURE_BYTES_MAX] = .{};
    failures: u32 = 0;
    /// Since the last version that became ready.
    failures_in_a_row: u32 = 0;
    /// When to try again by itself, where the file is not at fault.
    retry_at: ?time.Duration = .none;
    /// `reload` came while a load ran, which may have read the file before it changed.
    is_asked_again: b8 = false;
    object: live.Object = .{};
    first_site: meta.Location;
    /// Calls of `shown` that came before the asset was there.
    early: u64 = 0;
};

/// What loader threads have of the store. Nothing here changes after `create` but the count, which is atomic.
const Shared := struct {
    decoding_bytes_max: u64;
    decoding_bytes: atomic.Atomic(u64) = .{};
    /// Posted when a decoding gives its room back, for the loaders that wait for room. Set before any loader starts.
    decoding_room: ?thread.Semaphore = .none;
    /// How many loaders wait on `decoding_room`, so an end posts only where one does.
    decoding_waiters: atomic.Atomic(u32) = .{};
    /// Posted when a load ends, for `Assets.wait`. Set before any loader starts.
    loads_ended: ?thread.Semaphore = .none;
    /// How many callers wait on `loads_ended`, so an end posts only where one does.
    loads_waiters: atomic.Atomic(u32) = .{};
    root: String;
    pack: ?*mut pack.Pack = .none;
    has_blocks: b8 = false;
};

/// The hand over of an entry to one loader thread, until its task is done.
@synchronizes
const Work := struct {
    entry: *mut Entry;
    shared: *Shared;
};

/// A version another one replaced.
const Retired := struct {
    /// Its place may have gone to another asset since.
    entry: *mut Entry;
    kind: *Kind;
    value: *mut u8;
    memory: arena.Arena;
    memory_bytes: u64;
    gpu_bytes: u64;
    generation: u32;
    /// `Assets.updates` at that moment.
    at: u64;
};

pub const Assets := struct {
    memory: *mut arena.Arena;
    device: ?*mut gpu.Device;
    settings: Settings;
    shared: *mut Shared;
    entries: list.DynamicArray(*mut Entry);
    /// The places among them to give out again.
    vacant: list.DynamicArray(u32);
    by_name: map.Map(String, u32);
    /// The address of a constant's name to its entry, which `entry_of` checks: what lets a draw find its asset with no
    /// string hashed.
    by_address: map.Map(u64, u32);
    /// How many entries were opened by path and are not given up yet.
    by_path_count: u64 = 0;
    /// In the order they were replaced.
    retired: list.DynamicArray(Retired);
    users: handle.Pool(User);
    queue: ?thread.Channel(Work) = .none;
    loaders: Slice(*mut thread.Thread) = .{};
    has_started: b8 = false;
    site: meta.Location;
    /// Entries whose task runs, and those whose load waits for a place, both in the order they were asked for.
    running: list.DynamicArray(u32);
    waiting: list.DynamicArray(u32);
    updates: u64 = 0;
    totals: Totals = .{};
    object: live.Object = .{};
};

pub const Totals := struct {
    memory_bytes: u64 = 0;
    gpu_bytes: u64 = 0;
    /// The part of both that nobody uses.
    unused_bytes: u64 = 0;
    ready: u32 = 0;
    failed: u32 = 0;
    evicted: u64 = 0;
    /// Rises whenever any asset gets a new version.
    generation: u64 = 0;
    is_over_budget: b8 = false;
};

pub const Assets.create := fn(options: Options, site: meta.Location = meta.caller()) -> Result(Assets, error.Error)
requires options.settings.from == SETTINGS.from
{
    let memory := options.memory;
    let settings := options.settings;
    let shared := memory.push_slice(Shared, 1)!.start;
    *shared = .{ decoding_bytes_max = settings.decoding_bytes_max, root = settings.root };
    shared.decoding_room = .some(thread.Semaphore.create(.{ name = "asset decoding room", memory = .some(memory) })!);
    shared.loads_ended = .some(thread.Semaphore.create(.{ name = "asset loads ended", memory = .some(memory) })!);
    if settings.from == .pack {
        let opened := memory.push_uninitialized(pack.Pack, 1)!.start;
        *opened = pack.Pack.open(settings.pack, memory)!;
        shared.pack = .some(opened);
    }
    if let .some(device) := options.device {
        shared.has_blocks = blocks_supported(device);
    }
    let mut assets := Assets.{
        memory,
        device = options.device,
        settings,
        shared,
        entries = .create(memory, site),
        vacant = .create(memory, site),
        by_name = .create(memory, site),
        by_address = .create(memory, site),
        retired = .create(memory, site),
        users = .create(.{ memory = .some(memory), name = "asset users" }, site),
        site,
        running = .create(memory, site),
        waiting = .create(memory, site),
    };
    assets.object = context.live.open(&STORE, settings.root, site);
    context.live.capacity_set(assets.object, MEMORY, settings.memory_bytes_max);
    context.live.capacity_set(assets.object, GPU, settings.gpu_bytes_max);
    return .value(assets);
};

/// Starts the loader threads, once and at the first load, so a program whose assets load at once has none.
const Assets.loaders_start := fn(assets: *mut Assets) -> Result(void, error.Error) {
    assets.has_started = true;
    let queue := thread.Channel.create(Work, LOADS_MAX, .{ name = "asset loads" }, assets.site)!;
    let mut started: u64 = 0;
    defer(.error) queue.destroy();
    let loaders := assets.memory.push_slice(thread.Thread, u64.(assets.settings.loaders))!;
    for index in 0 .. loaders.count {
        let begun := thread.start(
            .{ name = "asset loader", context = context.for_thread(.{}) },
            fn[queue]() {
                while let .some(work) := queue.receive() limit none {
                    entry_load(work.entry, work.shared);
                    context.temporary.reset();
                }
            },
        );
        switch begun {
            case .value(loader): {
                loaders[index] = loader;
                started += 1;
            };
            case .error(refusal): {
                // One thread fewer is slower and nothing else; with none, `update` decodes.
                log.warn("an asset loader did not start", .{ started, reason = refusal.message });
                break;
            };
        }
    }
    assets.loaders = loaders[..started];
    if started > 0 {
        assets.queue = .some(queue);
    } else {
        queue.destroy();
    }
};

const blocks_supported := fn(device: *gpu.Device) -> b8 {
    let bc1 := device.supports(sdl.SDL_GPU_TEXTUREFORMAT_BC1_RGBA_UNORM, sdl.SDL_GPU_TEXTUREUSAGE_SAMPLER);
    return bc1 and device.supports(sdl.SDL_GPU_TEXTUREFORMAT_BC3_RGBA_UNORM, sdl.SDL_GPU_TEXTUREUSAGE_SAMPLER);
};

/// Waits for the loads that run, frees every asset and logs each reference nobody closed with the place that opened it.
#resource.Release
pub const Assets.destroy := fn(assets: *mut Assets) {
    if let .some(queue) := assets.queue {
        queue.close();
        for loader in assets.loaders {
            loader.join();
        }
        queue.destroy();
        assets.queue = .none;
    }
    if let .some(room) := assets.shared.decoding_room {
        room.destroy();
        assets.shared.decoding_room = .none;
    }
    if let .some(ended) := assets.shared.loads_ended {
        ended.destroy();
        assets.shared.loads_ended = .none;
    }
    for (_, user) in assets.users {
        log.warn(
            "an asset was never closed",
            .{ asset = assets.entries[user.entry].name, file = user.site.file, line = user.site.line },
        );
    }
    for retired in &mut assets.retired {
        retired_drop(retired, assets.device);
    }
    for held in assets.entries {
        let entry := *held;
        if entry.is_vacant {
            continue;
        }
        entry_task_drop(entry, assets.device);
        entry_value_drop(entry, assets.device);
        entry_words_drop(entry);
        context.live.close(entry.object);
    }
    if let .some(opened) := assets.shared.pack {
        opened.close();
    }
    assets.users.destroy();
    context.live.close(assets.object);
};

/// Asks for an asset and returns at once. Opened twice it is loaded once and has two users.
pub const Assets.open := fn(
    assets: *mut Assets,
    $asset: Asset($K),
    site: meta.Location = meta.caller(),
) -> Result(Reference(K), arena.OutOfMemory) {
    return assets.use(K, assets.entry_of(asset, site)!, site);
};

const Assets.entry_of := fn(
    assets: *mut Assets,
    $asset: Asset($K),
    site: meta.Location,
) -> Result(u32, arena.OutOfMemory) {
    // Constants, so they stand as long as the program does and a repeated use formats nothing.
    const KIND := Kind.of(K);
    const NAME := f"{meta.type_info(K).name} {asset.source.path} {asset.options:?}";
    const OPTIONS := asset.options;
    const FACTS := asset.facts;
    // The constant's own address names it for as long as it is the name of an entry, so a repeated use of it hashes
    // no string.
    let address := meta.address(NAME.bytes().start);
    if let .some(found) := assets.by_address.get(address) {
        let entry := assets.entries[found];
        if not entry.is_vacant and meta.address(entry.name.bytes().start) == address {
            return .value(found);
        }
    }
    let index := assets.entry_named(
        NAME,
        .{
            kind = &KIND,
            name = NAME,
            path = asset.source.path,
            options = meta.cast(*u8, &OPTIONS),
            named = .some(fn() Named.{ source = asset.source, facts = meta.cast(*u8, &FACTS) }),
            place = SETTINGS.from,
            first_site = site,
        },
    )!;
    // Only where the entry holds this very constant: another constant of the same words finds it by name.
    if meta.address(assets.entries[index].name.bytes().start) == address {
        _ = assets.by_address.put(address, index);
    }
    return .value(index);
};

/// The entry of `name`, which `made` makes where there is none.
const Assets.entry_named := fn(assets: *mut Assets, name: String, made: Entry) -> Result(u32, arena.OutOfMemory) {
    if let .some(found) := assets.by_name.get(name) {
        return .value(found);
    }
    return assets.entry_add(made);
};

/// What `shown` has of an asset at this moment.
pub const Shown := union(K: type) {
    /// Holds until the next `update`.
    ready: *K;
    loading;
    /// It never was ready; the reason stands until the next try.
    failed: Failure;
};

/// The asset for this frame alone, opened by its first use and kept while it is used in every frame: what drawing a
/// constant does. A small embedded one is ready at once, `Settings.immediate_bytes_max`; a call too early is counted.
/// Called between two `update`s on the device's thread.
pub const Assets.shown := fn(assets: *mut Assets, $asset: Asset($K), site: meta.Location = meta.caller()) -> Shown(K) {
    let .value(index) := assets.entry_of(asset, site) else {
        return .failed(.out_of_memory);
    };
    let entry := assets.entries[index];
    entry.used_at = assets.updates;
    if entry.state == .unloaded {
        if assets.load_again(index) is .error {
            return .failed(.out_of_memory);
        }
        if entry.place == .embedded and asset.source.size_bytes <= assets.settings.immediate_bytes_max {
            assets.load_now(index);
        }
    }
    if let .some(value) := entry.value {
        return .ready(meta.cast(*K, value));
    }
    entry.early += 1;
    context.live.add(entry.object, EARLY);
    log.count("asset.early", 1);
    return if let .some(reason) := entry.failure and entry.state == .failed { .failed(reason) } else { .loading };
};

/// A file known only at run time, as one dropped on the window. It is read from the disk whatever the program's
/// `Settings` say, `path` from `Settings.root` unless it is absolute, and that it is missing is an ordinary failure.
pub const Assets.open_file := fn(
    assets: *mut Assets,
    K: type,
    path: String,
    options: K.Options = .{},
    site: meta.Location = meta.caller(),
) -> Result(Reference(K), arena.OutOfMemory)
requires K: Loadable
{
    const KIND := Kind.of(K);
    let name := f"{meta.type_info(K).name} {path} {options:?} from disk";
    if let .some(found) := assets.by_name.get(name) {
        return assets.use(K, found, site);
    }
    let entry := assets.entry_by_path(&KIND, name, path, options, site)!;
    return assets.use(K, entry, site);
};

/// The words and options of the entry in memory of its own, which goes with it.
const Assets.entry_by_path := fn(
    assets: *mut Assets,
    kind: *Kind,
    name: String,
    path: String,
    options: $O,
    site: meta.Location,
) -> Result(u32, arena.OutOfMemory) {
    let mut own := arena.Arena.create(.{ name = "asset opened by path", capacity_bytes = WORDS_BYTES_MAX }, site)!;
    defer(.error) own.destroy();
    let options_kept := own.push(O)!;
    *options_kept = options;
    let name_kept := arena.print(&mut own, name)!;
    let path_kept := arena.print(&mut own, path)!;
    let index := assets.entry_add(
        .{
            kind,
            name = name_kept,
            path = path_kept,
            options = meta.cast(*u8, options_kept),
            named = .none,
            words = .some(own),
            place = .directory,
            first_site = site,
        },
    )!;
    assets.by_path_count += 1;
    return .value(index);
};

const Assets.entry_add := fn(assets: *mut Assets, made: Entry) -> Result(u32, arena.OutOfMemory) {
    let index := assets.place_take()!;
    // First the name, so a refusal leaves the place as it was.
    assets.by_name.put(made.name, index)!;
    _ = assets.vacant.pop();
    let entry := assets.entries[index];
    *entry = made;
    entry.object = context.live.open(&ASSET, entry.path, entry.first_site);
    // Each file is looked at in another update than its neighbours.
    let spread := math.rem_euclid(convert.truncate(s64, hash.of(entry.name) >> 1), 1000);
    let every := assets.settings.watch_every.nanoseconds();
    entry.watch.next = context.clock.elapsed() + time.nanoseconds(every + math.div_truncate(every, 1000) * spread);
    return .value(index);
};

/// A vacant place, the last of `vacant`, where the caller takes it from.
const Assets.place_take := fn(assets: *mut Assets) -> Result(u32, arena.OutOfMemory) {
    if assets.vacant.items.count > 0 {
        return .value(assets.vacant[assets.vacant.items.count - 1]);
    }
    let index := convert.exact(u32, assets.entries.items.count);
    // Room for every place at once, so giving one back never fails.
    assets.vacant.reserve(assets.entries.items.count + 1)!;
    let entry := assets.memory.push_uninitialized(Entry, 1)!.start;
    entry.is_vacant = true;
    assets.entries.push(entry)!;
    assets.vacant.push(index)!;
    return .value(index);
};

/// Gives up an asset opened by path that nobody uses and that has nothing in memory.
const Assets.entry_vacate := fn(assets: *mut Assets, index: u32) {
    let entry := assets.entries[index];
    _ = assets.by_name.remove(entry.name);
    assets.by_path_count -= 1;
    context.live.close(entry.object);
    entry_words_drop(entry);
    entry.is_vacant = true;
    // `place_take` made the room.
    _ = assets.vacant.push(index);
};

const entry_words_drop := fn(entry: *mut Entry) {
    if let .some(files) := &mut entry.files {
        files.memory.destroy();
        entry.files = .none;
    }
    if let .some(own) := &mut entry.words {
        own.destroy();
        entry.words = .none;
    }
};

const Assets.use := fn(
    assets: *mut Assets,
    K: type,
    index: u32,
    site: meta.Location,
) -> Result(Reference(K), arena.OutOfMemory) {
    let entry := assets.entries[index];
    let user := assets.users.insert(.{ entry = index, site, since = context.clock.elapsed() }, site)!;
    defer(.error) assets.users.free(user);
    if entry.state == .unloaded {
        assets.load_again(index)!;
    }
    entry.users += 1;
    entry.used_at = assets.updates;
    context.live.set(entry.object, USERS, entry.users);
    return .value(.{ entry = index, user });
};

/// Closing a reference twice traps, naming both places in the builds that measure.
#resource.Release
pub const Assets.close := fn(assets: *mut Assets, reference: Reference($K), site: meta.Location = meta.caller()) {
    assets.users.free(reference.user, site);
    let entry := assets.entries[reference.entry];
    entry.users -= 1;
    entry.used_at = assets.updates;
    context.live.set(entry.object, USERS, entry.users);
};

/// The asset, or `.none` until a version of it is ready. The pointer holds until the next `update`.
///
/// Who keeps something that reads the asset's memory for longer, as an open face does a font's, looks at `generation`
/// once a frame and lets go of the older version when it changed: that one is freed two updates after it was replaced,
/// and never while it is the newest one of an open reference.
pub const Assets.get := fn(assets: *Assets, reference: Reference($K)) -> ?*K {
    _ = assets.users.get(reference.user);
    let .some(value) := assets.entries[reference.entry].value else {
        return .none;
    };
    return .some(meta.cast(*K, value));
};

/// `get`, for who would draw or play something else meanwhile.
pub const Assets.get_or := fn(assets: *Assets, reference: Reference($K), fallback: *K) -> *K {
    return assets.get(reference).or(fallback);
};

/// How long `Assets.wait` sleeps at most before it looks at the loads again.
const LOADS_WAIT_MS: s64 = 2;

/// Waits until the asset is ready or refused, so a run with one seed goes on at the same point every time.
pub const Assets.wait := fn(assets: *mut Assets, reference: Reference($K)) -> Result(*K, Failure) {
    _ = assets.users.get(reference.user);
    let entry := assets.entries[reference.entry];
    @trace("asset.wait") {
        // A load that ends posts, so the wait is no polling; the timeout is a safety for a post that came before it.
        _ = assets.shared.loads_waiters.add(1, .acquire_release);
        defer _ = assets.shared.loads_waiters.subtract(1, .acquire_release);
        while entry.value is .none and entry.state == .loading limit none {
            assets.loads_begin();
            if not assets.loads_finish() and entry.state == .loading {
                if let .some(ended) := assets.shared.loads_ended {
                    _ = ended.wait_for(time.milliseconds(LOADS_WAIT_MS));
                } else {
                    context.clock.sleep(time.microseconds(100));
                }
            }
        }
    }
    if let .some(value) := entry.value {
        return .value(meta.cast(*K, value));
    }
    return .error(entry.failure.or(.unsupported("the asset is not loaded")));
};

pub const Assets.state := fn(assets: *Assets, reference: Reference($K)) -> State {
    _ = assets.users.get(reference.user);
    return assets.entries[reference.entry].state;
};

/// Another number than before says that `get` returns another version.
pub const Assets.generation := fn(assets: *Assets, reference: Reference($K)) -> u32 {
    _ = assets.users.get(reference.user);
    return assets.entries[reference.entry].generation;
};

/// Why the last load was refused, also while an older version stands.
pub const Assets.failure := fn(assets: *Assets, reference: Reference($K)) -> ?Failure {
    _ = assets.users.get(reference.user);
    return assets.entries[reference.entry].failure;
};

/// Loads the asset again whatever its file's time says. The version it has stays until the new one is ready. During a
/// load it is done after that one.
pub const Assets.reload := fn(assets: *mut Assets, reference: Reference($K)) -> Result(void, arena.OutOfMemory) {
    _ = assets.users.get(reference.user);
    assets.load_again(reference.entry)!;
};

const Assets.load_again := fn(assets: *mut Assets, index: u32) -> Result(void, arena.OutOfMemory) {
    let entry := assets.entries[index];
    if is_loading(entry) {
        // One that still waits reads the file as it is then.
        entry.is_asked_again = entry.task is .some(_);
        return;
    }
    assets.waiting.push(index)!;
    entry.retry_at = .none;
    entry_state_set(entry, if entry.value is .none { .loading } else { .reloading });
};

/// From its place among the waiting to the end of its task. Nothing may free or vacate it meanwhile, so an entry has one
/// task at most.
const is_loading := fn(entry: *Entry) -> b8 {
    return entry.state == .loading or entry.state == .reloading;
};

/// After its load ended, for a `reload` that came during it.
const Assets.load_asked_again := fn(assets: *mut Assets, index: u32) {
    let entry := assets.entries[index];
    if not entry.is_asked_again {
        return;
    }
    entry.is_asked_again = false;
    if assets.load_again(index) is .error {
        log.warn("no memory to load an asset again", .{ asset = entry.name });
    }
};

/// Once per frame, on the thread that owns the device: hands out waiting loads, makes finished ones ready, looks for
/// changed files and keeps to the budgets.
pub const Assets.update := fn(assets: *mut Assets) {
    assets.updates += 1;
    assets.retired_free();
    @trace("asset.watch") {
        assets.watch();
    }
    assets.loads_begin();
    _ = assets.loads_finish();
    assets.budget_keep();
};

const Assets.retired_free := fn(assets: *mut Assets) {
    let mut freed: u64 = 0;
    for retired in &mut assets.retired {
        if assets.updates - retired.at < 2 {
            break;
        }
        retired_drop(retired, assets.device);
        freed += 1;
    }
    assets.retired.remove_range(0 .. freed);
};

const retired_drop := fn(retired: *mut Retired, device: ?*mut gpu.Device) {
    retired.kind.release(retired.value, device);
    retired.memory.destroy();
};

/// Takes the version the entry has out of it, for those who still read it.
const Assets.entry_retire := fn(assets: *mut Assets, entry: *mut Entry) -> Result(void, arena.OutOfMemory) {
    if let .some(value) := entry.value and let .some(memory) := entry.memory {
        assets.retired.push(
            .{
                entry,
                kind = entry.kind,
                value,
                memory,
                memory_bytes = entry.memory_bytes,
                gpu_bytes = entry.gpu_bytes,
                generation = entry.generation,
                at = assets.updates,
            },
        )!;
        entry.value = .none;
        entry.memory = .none;
    }
};

/// Puts back what the last load replaced, whose own version did not arrive.
const Assets.entry_restore := fn(assets: *mut Assets, entry: *mut Entry) {
    for index in 0 .. assets.retired.items.count {
        let retired := &assets.retired[index];
        if retired.entry == entry and retired.generation + 1 == entry.generation {
            entry.value = .some(retired.value);
            entry.memory = .some(retired.memory);
            entry.memory_bytes = retired.memory_bytes;
            entry.gpu_bytes = retired.gpu_bytes;
            entry.generation = retired.generation;
            entry_numbers_set(entry);
            _ = assets.retired.remove(index);
            return;
        }
    }
};

const Assets.loads_begin := fn(assets: *mut Assets) {
    if assets.waiting.items.count > 0 and assets.settings.loaders > 0 and not assets.has_started {
        if let .error(reason) := assets.loaders_start() {
            log.warn("assets load without loader threads", .{ reason = reason.message });
        }
    }
    let mut begun: u64 = 0;
    for index in assets.waiting {
        if assets.running.items.count >= LOADS_MAX {
            break;
        }
        let entry := assets.entries[*index];
        begun += 1;
        if not assets.load_begin(*index) {
            continue;
        }
        if let .some(queue) := assets.queue {
            // The queue has a place for every running load and closes only in `destroy`.
            _ = queue.send(.{ entry, shared = assets.shared });
        } else {
            entry_load(entry, assets.shared);
        }
    }
    assets.waiting.remove_range(0 .. begun);
    context.live.set(assets.object, STORE_LOADING, assets.running.items.count);
    context.live.set(assets.object, STORE_WAITING, assets.waiting.items.count);
};

/// Gives a waiting entry its task and its place among the running ones.
const Assets.load_begin := fn(assets: *mut Assets, index: u32) -> b8 {
    let entry := assets.entries[index];
    assert entry.task is .none;
    // Without a device the pixels stay in memory, and come there after the load that could still ask for more.
    let capacity := if assets.device is .none { ASSET_BYTES_MAX } else { ASSET_BYTES_FIRST };
    let is_begun := switch task_create(entry, capacity, STAGING_BYTES_FIRST) {
        case .value(task): {
            entry.task = .some(task);
            assets.running.push(index) is .value
        };
        case .error(_): { false };
    };
    if not is_begun {
        entry_task_drop(entry, .none);
        entry_refuse(entry, .out_of_memory, true);
    }
    return is_begun;
};

/// The load that was asked for last, done here and now before those in front of it.
const Assets.load_now := fn(assets: *mut Assets, index: u32) {
    _ = assets.waiting.pop();
    if not assets.load_begin(index) {
        return;
    }
    _ = assets.running.pop();
    let entry := assets.entries[index];
    entry_load(entry, assets.shared);
    let mut uploads := Uploads.{ device = assets.device, memory = assets.memory };
    assets.entry_finish(entry, &mut uploads);
    if not uploads.submit() {
        assets.entry_uploads_lost(entry);
    }
    assets.load_asked_again(index);
};

const task_create := fn(entry: *Entry, memory_bytes: u64, staging_bytes: u64) -> Result(Task, arena.OutOfMemory) {
    let mut memory := arena.Arena.create(.{ name = entry.path, capacity_bytes = memory_bytes }, entry.first_site)!;
    defer(.error) memory.destroy();
    let staging := arena.Arena.create(.{ name = "asset staging", capacity_bytes = staging_bytes }, entry.first_site)!;
    return .value(.{ memory, staging });
};

/// Empties the task and gives it all the address space an asset may have. False where it had that, or there is none.
const task_grow := fn(entry: *Entry, task: *mut Task) -> b8 {
    if task.memory.capacity_bytes >= ASSET_BYTES_MAX and task.staging.capacity_bytes >= ASSET_BYTES_MAX {
        return false;
    }
    let .value(grown) := task_create(entry, ASSET_BYTES_MAX, ASSET_BYTES_MAX) else {
        return false;
    };
    task_arenas_drop(task);
    *task = grown;
    return true;
};

const task_arenas_drop := fn(task: *mut Task) {
    task.memory.destroy();
    task.staging.destroy();
    if let .some(files) := &mut task.files {
        files.memory.destroy();
        task.files = .none;
    }
};

/// Runs on a loader thread, or in `update` without one.
const entry_load := fn(entry: *mut Entry, shared: *Shared) {
    let .some(task) := &mut entry.task else {
        unreachable("an entry is queued with its task");
    };
    let started := context.clock.elapsed();
    @trace("asset.load") {
        // A thread's own would keep what a decoder leaves in it until the thread ends, long after the asset is gone.
        with context.allocator = &mut task.memory {
            let mut loaded := task_load(entry, task, shared);
            if loaded is .error(.out_of_memory) and task_grow(entry, task) {
                loaded = task_load(entry, task, shared);
            }
            let capacity := math.min(task.staging.capacity_bytes, task.memory.capacity_bytes);
            if loaded is .error(.out_of_memory) and capacity >= ASSET_BYTES_MAX {
                // It would ask for as much the next time.
                task.staging.reset();
                loaded = .error(too_large(&mut task.staging, task.size_bytes));
            }
            switch loaded {
                case .value(value): { task.value = .some(value); };
                case .error(reason): { task.failure = .some(reason); };
            }
        }
    }
    task.took = context.clock.elapsed() - started;
    task.is_done.store(true, .release);
    if let .some(ended) := shared.loads_ended and shared.loads_waiters.load(.acquire) > 0 {
        ended.post();
    }
};

const too_large := fn(memory: *mut arena.Arena, size_bytes: u64) -> Failure {
    let said := f"a file of {size_bytes} bytes takes more than the {ASSET_BYTES_MAX} an asset may have";
    let .value(kept) := arena.print(memory, said) else {
        return .unsupported("the file takes more than an asset may have");
    };
    return .unsupported(kept);
};

const task_load := fn(entry: *Entry, task: *mut Task, shared: *Shared) -> Result(*mut u8, Failure) {
    let mut content := Slice(*u8).{};
    let mut facts: ?*u8 = .none;
    let mut others := Slice(*File).{};
    if entry.place == .embedded {
        let constant := entry_named(entry);
        content = constant.source.bytes;
        task.source_hash = constant.source.hash;
        facts = .some(constant.facts);
        others = constant.source.others;
    } else if entry.place == .pack {
        if let .some(opened) := shared.pack and let .some(packed) := opened.find(entry.path) {
            task.size_bytes = packed.size_bytes;
        }
        content = packed_read(shared, entry.path, &mut task.staging)!;
    } else {
        let whole := paths.join(&mut task.staging, shared.root, entry.path)!;
        task.files = .some(Files.create(entry.path)!);
        if let .some(files) := &mut task.files {
            files.note(whole)!;
        }
        task.size_bytes = file.information(whole)!.size_bytes;
        if task.size_bytes > ASSET_BYTES_MAX {
            return .error(too_large(&mut task.staging, task.size_bytes));
        }
        if entry.named is .some(_) {
            link_check(&mut task.staging, shared.root, shared.root, whole)!;
        }
        content = file.read_all(whole, &mut task.staging)!;
    }
    task.size_bytes = content.count;
    let mut loading := Loading.{
        path = entry.path,
        bytes = content,
        is_static = entry.place == .embedded,
        memory = &mut task.memory,
        staging = &mut task.staging,
        has_blocks = shared.has_blocks,
        beside = switch entry.place {
            case .embedded: { beside_embedded };
            case .directory: { beside_file };
            case .pack: { beside_packed };
        },
        store = shared,
        files = if let .some(files) := &mut task.files { .some(files) } else { .none },
        others,
    };
    return @trace("asset.decode") { entry.kind.decode(&mut loading, entry.options, facts) };
};

const entry_named := fn(entry: *Entry) -> Named {
    let .some(described) := entry.named else {
        unreachable("an embedded asset has a constant");
    };
    return described();
};

const packed_read := fn(shared: *Shared, path: String, memory: *mut arena.Arena) -> Result(Slice(*u8), Failure) {
    let .some(opened) := shared.pack else {
        unreachable("a packed asset has a pack");
    };
    return opened.read(path, memory);
};

/// Where a file beside this one lies, seen from the project's root. Its name mostly comes out of a file somebody else
/// made, so it names nothing but what is below that root, or below the directory of an asset that lies elsewhere: no
/// absolute path, no drive, no other machine, and no way up out of there. `link_check` is for the links among them.
const beside_path := fn(loading: *mut Loading, path: String) -> Result(String, Failure) {
    // Windows writes the other slash.
    let mut plain := text.Buffer.create(loading.staging);
    for (index, part) in text.split(path, '\\') |> iter.enumerate() {
        if index > 0 {
            plain.write("/")!;
        }
        plain.write(part)!;
    }
    let relative := plain.view();
    // On every system, since a file made on one is read on all.
    if text.starts_with(relative, "/") or text.contains(relative, ":") {
        return .error(loading.unsupported(f"{path} is no path beside the file, but one of a machine"));
    }
    let directory := paths.normalize(loading.staging, paths.directory(loading.path))!;
    let whole := paths.join(loading.staging, directory, relative)!;
    let is_below := not paths.is_absolute(whole) and whole != ".." and not text.starts_with(whole, "../");
    if not is_below and not paths.contains(directory, whole) {
        return .error(loading.unsupported(f"{path} leads out of the program's files"));
    }
    return .value(whole);
};

/// Whether a file lies below the project's root, or below `directory`, once every link is followed, which its name does
/// not tell. A link that leads out is refused in a release. While working on the program it is how files that several
/// projects share come in, so there it is a line in the log.
const link_check := fn(
    memory: *mut arena.Arena,
    root: String,
    directory: String,
    whole: String,
) -> Result(void, Failure) {
    let found := file.absolute(whole, memory)!;
    if paths.contains(file.absolute(root, memory)!, found) or paths.contains(file.absolute(directory, memory)!, found) {
        return;
    }
    if build.mode == .release {
        return .error(.unsupported(arena.print(memory, f"{whole} is a link out of the program's files, to {found}")!));
    }
    log.info("an asset is a link out of the program's files, which a release refuses", .{ path = whole, found });
};

/// How long a loader waits for room before it looks again, when no decoding has ended.
const DECODING_WAIT_MS: s64 = 10;

/// Room for an image of `size` while it is decoded: the decoder's pixels, those of the form the GPU takes, and the ones
/// that stay. Waits for the images of other threads, none of which waits while it holds room itself.
pub const Loading.decoding_begin := fn(loading: *mut Loading, size: u32x2) -> Result(u64, Failure) {
    let store := loading.store;
    let room := u64.(size.x) * size.y * 4 * 3;
    let most := store.decoding_bytes_max;
    if room > most {
        let asked := f"the image is {size.x} by {size.y} pixels, which take {room} bytes to decode";
        return .error(loading.unsupported(f"{asked}, and Settings.decoding_bytes_max is {most}"));
    }
    // Taken by compare and swap, so a thread that finds no room changes nothing for the others, and waits for an end.
    loop limit none {
        let used := store.decoding_bytes.load(.acquire);
        if used + room <= most {
            if store.decoding_bytes.compare_exchange(used, used + room, .acquire_release) is .value(_) {
                return .value(room);
            }
            continue;
        }
        let .some(ended) := store.decoding_room else {
            context.clock.sleep(time.milliseconds(DECODING_WAIT_MS));
            continue;
        };
        _ = store.decoding_waiters.add(1, .acquire_release);
        // A decoding that ends posts for one waiter, which may still find too little: the others come back by themselves.
        _ = ended.wait_for(time.milliseconds(DECODING_WAIT_MS));
        _ = store.decoding_waiters.subtract(1, .acquire_release);
    }
};

/// Gives back what `decoding_begin` returned.
pub const Loading.decoding_end := fn(loading: *mut Loading, room: u64) {
    let store := loading.store;
    _ = store.decoding_bytes.subtract(room, .acquire_release);
    if let .some(ended) := store.decoding_room and store.decoding_waiters.load(.acquire) > 0 {
        ended.post();
    }
};

/// Never from the disk: a program that is one file would work only where it was built.
const beside_embedded := fn(loading: *mut Loading, path: String) -> Result(Slice(*u8), Failure) {
    let whole := beside_path(loading, path)!;
    for other in loading.others {
        if other.path == whole {
            return .value(other.bytes);
        }
    }
    return .error(loading.unsupported(f"{path} is not embedded; name it with `asset.beside`"));
};

const beside_file := fn(loading: *mut Loading, path: String) -> Result(Slice(*u8), Failure) {
    let whole := paths.join(loading.staging, loading.store.root, beside_path(loading, path)!)!;
    if let .some(files) := loading.files {
        files.note(whole)!;
    }
    let directory := paths.join(loading.staging, loading.store.root, paths.directory(loading.path))!;
    link_check(loading.staging, loading.store.root, directory, whole)!;
    return .value(file.read_all(whole, loading.staging)!);
};

const beside_packed := fn(loading: *mut Loading, path: String) -> Result(Slice(*u8), Failure) {
    return packed_read(loading.store, beside_path(loading, path)!, loading.staging);
};

/// Makes the finished loads ready, in the order they were asked for, and says whether there was one. An unfinished load
/// holds up those behind it, so which assets are ready first depends on nothing but that order.
const Assets.loads_finish := fn(assets: *mut Assets) -> b8 {
    let mut finished: u64 = 0;
    let mut uploads := Uploads.{ device = assets.device, memory = assets.memory };
    for index in assets.running {
        let entry := assets.entries[*index];
        let .some(task) := &entry.task else {
            unreachable("a running entry has its task");
        };
        if not task.is_done.load(.acquire) or not uploads.has_room(task.staging.statistics().committed_bytes) {
            break;
        }
        finished += 1;
        assets.entry_finish(entry, &mut uploads);
    }
    if not uploads.submit() {
        for index in assets.running[0 .. finished] {
            assets.entry_uploads_lost(assets.entries[*index]);
        }
    }
    for index in assets.running[0 .. finished] {
        assets.load_asked_again(*index);
    }
    assets.running.remove_range(0 .. finished);
    return finished > 0;
};

/// Uploads what a load decoded and puts it in the place of the version before.
const Assets.entry_finish := fn(assets: *mut Assets, entry: *mut Entry, uploads: *mut Uploads) {
    let .some(task) := &mut entry.task else {
        unreachable("a running entry has its task");
    };
    if let .some(value) := task.value {
        uploads.memory = &mut task.memory;
        uploads.gpu_bytes = 0;
        let purpose: String = if let .some(device) := uploads.device { device.purpose_set("assets") } else { "" };
        let uploaded := @trace("asset.upload") { entry.kind.upload(value, uploads) };
        if let .some(device) := uploads.device {
            _ = device.purpose_set(purpose);
        }
        if let .error(reason) := uploaded {
            task.failure = .some(reason);
        } else if assets.entry_retire(entry) is .error {
            task.failure = .some(.out_of_memory);
        }
    }
    entry_files_take(entry, task);
    entry.source_hash = task.source_hash;
    if let .some(reason) := task.failure {
        let is_passing := reason is .out_of_memory or reason is .failed(_);
        entry_refuse(entry, reason, is_passing);
        // The copy names the textures that were uploaded before the refusal, and is done with them once it is submitted.
        _ = uploads.submit();
        entry_task_drop(entry, assets.device);
        return;
    }
    entry.value = task.value;
    entry.memory = .some(task.memory);
    entry.memory_bytes = task.memory.statistics().committed_bytes;
    entry.gpu_bytes = uploads.gpu_bytes;
    entry.file_bytes = task.size_bytes;
    entry.took = task.took;
    entry.failure = .none;
    entry.failures_in_a_row = 0;
    task.staging.destroy();
    entry.task = .none;
    entry.generation += 1;
    entry.ready_at = context.clock.elapsed();
    assets.totals.generation += 1;
    entry_state_set(entry, .ready);
    entry_numbers_set(entry);
    context.live.add(entry.object, LOADS);
    log.debug(
        "asset ready",
        .{ asset = entry.name, took = entry.took, memory = entry.memory_bytes, gpu = entry.gpu_bytes },
    );
    log.histogram("asset.load.nanoseconds", convert.round_nearest(f64, entry.took.nanoseconds()));
};

/// What a load read is what is watched from then on, also after one that was refused.
const entry_files_take := fn(entry: *mut Entry, task: *mut Task) {
    if let .some(files) := &mut entry.files {
        files.memory.destroy();
    }
    entry.files = task.files;
    task.files = .none;
    entry.watch.seen = .none;
};

/// After a submission that failed: the pixels never arrived, and the version before them is the last good one.
const Assets.entry_uploads_lost := fn(assets: *mut Assets, entry: *mut Entry) {
    // One that was refused in this pass still has its older version, which arrived long ago.
    if entry.gpu_bytes > 0 and entry.failure is .none {
        entry_value_drop(entry, assets.device);
        assets.entry_restore(entry);
        entry_refuse(entry, .unsupported("the upload was not submitted"), true);
    }
};

/// The older version, where there is one, stays what `get` returns. A failure that `is_passing`, as memory that ran out or
/// a file another program holds, is tried again by itself.
const entry_refuse := fn(entry: *mut Entry, reason: Failure, is_passing: b8) {
    if is_passing {
        let doublings := math.min(entry.failures_in_a_row, RETRY_DOUBLINGS);
        entry.retry_at = .some(context.clock.elapsed() + time.nanoseconds(RETRY_PAUSE.nanoseconds() << doublings));
    }
    entry.failure = .some(failure_keep(entry, reason));
    entry.failures += 1;
    entry.failures_in_a_row += 1;
    entry_state_set(entry, if entry.value is .none { .failed } else { .outdated });
    context.live.failed(entry.object, f"{reason}");
    log.count("asset.refused", 1);
    if is_passing and entry.failures_in_a_row > 1 {
        // Told once, and the list has the count.
        return;
    }
    log.error(
        "an asset was refused",
        .{
            asset = entry.name,
            reason,
            keeps_older = entry.value is .some,
            tries_again = is_passing,
            file = entry.first_site.file,
            line = entry.first_site.line,
        },
    );
};

/// The reason with its words copied out of the load's memory, which goes.
const failure_keep := fn(entry: *mut Entry, reason: Failure) -> Failure {
    return switch reason {
        case .out_of_memory: { .out_of_memory };
        // The path is the refusal's own: it may be that of a file beside the asset.
        case .not_found(missing): { .not_found(
            .{ path = words_keep(entry, missing.path), operation = missing.operation, code = missing.code },
        ) };
        case .failed(refusal): { .failed(
            .{ path = words_keep(entry, refusal.path), operation = refusal.operation, code = refusal.code },
        ) };
        case .malformed(said): { .malformed(words_keep(entry, said)) };
        case .unsupported(said): { .unsupported(words_keep(entry, said)) };
    };
};

const words_keep := fn(entry: *mut Entry, said: String) -> String {
    let cut := text.truncate(said, FAILURE_BYTES_MAX);
    storage.copy(entry.failure_bytes[0 .. cut.count], cut.bytes());
    return .{ start = &entry.failure_bytes[0], count = cut.count };
};

const entry_state_set := fn(entry: *mut Entry, state: State) {
    entry.state = state;
    context.live.state_set(entry.object, meta.enum_value(state));
};

const entry_numbers_set := fn(entry: *Entry) {
    context.live.set(entry.object, MEMORY, entry.memory_bytes);
    context.live.set(entry.object, GPU, entry.gpu_bytes);
    context.live.set(entry.object, FILE, entry.file_bytes);
    context.live.set(entry.object, LOAD_TIME, convert.exact(u64, entry.took.nanoseconds()));
};

const entry_value_drop := fn(entry: *mut Entry, device: ?*mut gpu.Device) {
    if let .some(value) := entry.value {
        entry.kind.release(value, device);
        entry.value = .none;
    }
    if let .some(memory) := &mut entry.memory {
        memory.destroy();
        entry.memory = .none;
    }
    entry.memory_bytes = 0;
    entry.gpu_bytes = 0;
    entry_numbers_set(entry);
};

const entry_task_drop := fn(entry: *mut Entry, device: ?*mut gpu.Device) {
    if let .some(task) := &mut entry.task {
        if let .some(value) := task.value {
            entry.kind.release(value, device);
        }
        task_arenas_drop(task);
        entry.task = .none;
    }
};

/// Loads again what changed, a file of the directory or, under `nya watch`, the constant that holds the bytes, and what
/// failed for no fault of the file.
const Assets.watch := fn(assets: *mut Assets) {
    let now := context.clock.elapsed();
    let spaced := time.nanoseconds(convert.exact(s64, assets.entries.items.count * (1_000_000_000 / LOOKS_PER_SECOND)));
    let every := if spaced > assets.settings.watch_every { spaced } else { assets.settings.watch_every };
    for (position, held) in assets.entries |> iter.enumerate() {
        let entry := *held;
        // What nobody uses is looked at once somebody does.
        if entry.is_vacant or assets.is_unused(entry) {
            continue;
        }
        if entry.state != .ready and entry.state != .outdated and entry.state != .failed {
            continue;
        }
        let is_due := if let .some(due) := entry.retry_at { due <= now } else { false };
        if not is_due {
            if entry.watch.next > now {
                continue;
            }
            entry.watch.next = now + every;
            let is_changed := switch entry.place {
                case .embedded: { entry_named(entry).source.hash != entry.source_hash };
                case .directory: { files_changed(entry) };
                case .pack: { false };
            };
            if not is_changed {
                continue;
            }
            log.info("an asset changed", .{ asset = entry.name });
        }
        if assets.load_again(convert.exact(u32, position)) is .error {
            log.warn("no memory to load an asset again", .{ asset = entry.name });
        }
    }
};

const files_changed := fn(entry: *mut Entry) -> b8 {
    let .some(files) := &entry.files else {
        return false;
    };
    let .some(found) := files.look() else {
        return false;
    };
    if found == files.loaded {
        entry.watch.seen = .none;
        return false;
    }
    if entry.watch.seen == .some(found) {
        entry.watch.seen = .none;
        return true;
    }
    entry.watch.seen = .some(found);
    return false;
};

/// Frees what nobody uses, least recently closed first, until the store is back in its budgets.
const Assets.budget_keep := fn(assets: *mut Assets) {
    let settings := &assets.settings;
    let mut totals := assets.totals_read();
    // With nothing unused that holds bytes, what is over is all in use, and a list of the unused would free nothing.
    if assets.is_excessive(&totals) and totals.unused_bytes > 0 {
        let mut unused := list.DynamicArray(*mut Entry).create(context.temporary);
        for held in assets.entries {
            let entry := *held;
            let is_free := not entry.is_vacant and assets.is_unused(entry) and entry.value is .some;
            // One the list has no memory for waits for the next update.
            if is_free and not is_loading(entry) and unused.push(entry) is .error {
                break;
            }
        }
        slice.sort_by(
            unused.items,
            fn(left, right) (*left).used_at < (*right).used_at,
            .some(arena.scratch(context.temporary)),
        );
        for held in unused {
            if not assets.is_excessive(&totals) {
                break;
            }
            let entry := *held;
            log.debug(
                "an unused asset was freed",
                .{ asset = entry.name, bytes = entry.memory_bytes + entry.gpu_bytes },
            );
            totals.memory_bytes -= entry.memory_bytes;
            totals.gpu_bytes -= entry.gpu_bytes;
            totals.unused_bytes -= entry.memory_bytes + entry.gpu_bytes;
            totals.ready -= 1;
            totals.evicted += 1;
            entry_value_drop(entry, assets.device);
            entry_state_set(entry, .unloaded);
        }
    }
    // Only an asset opened by path is given up, so there is nothing to look for where none was.
    if assets.by_path_count > 0 {
        assets.unused_paths_vacate();
    }
    let is_over := totals.memory_bytes > settings.memory_bytes_max or totals.gpu_bytes > settings.gpu_bytes_max;
    if is_over and not totals.is_over_budget {
        log.warn(
            "the assets in use pass their budget",
            .{
                memory = totals.memory_bytes,
                memory_max = settings.memory_bytes_max,
                gpu = totals.gpu_bytes,
                gpu_max = settings.gpu_bytes_max,
            },
        );
    }
    totals.is_over_budget = is_over;
    assets.totals = totals;
    context.live.set(assets.object, MEMORY, totals.memory_bytes);
    context.live.set(assets.object, GPU, totals.gpu_bytes);
    context.live.set(assets.object, STORE_READY, u64.(totals.ready));
    context.live.set(assets.object, STORE_EVICTED, totals.evicted);
};

/// Gives up the assets opened by path that nobody uses and that have nothing in memory.
const Assets.unused_paths_vacate := fn(assets: *mut Assets) {
    for index in 0 .. assets.entries.items.count {
        let entry := assets.entries[index];
        if entry.is_vacant or entry.named is .some or not assets.is_unused(entry) {
            continue;
        }
        if entry.state == .unloaded or entry.state == .failed {
            assets.entry_vacate(convert.exact(u32, index));
        }
    }
};

/// Whether something unused has to go.
const Assets.is_excessive := fn(assets: *Assets, totals: *Totals) -> b8 {
    let settings := &assets.settings;
    return totals.memory_bytes > settings.memory_bytes_max or totals.gpu_bytes > settings.gpu_bytes_max
        or totals.unused_bytes > settings.unused_bytes_max;
};

/// Nobody holds a reference, and nothing showed it since the update before this one.
const Assets.is_unused := fn(assets: *Assets, entry: *Entry) -> b8 {
    return entry.users == 0 and assets.updates - entry.used_at > 1;
};

const Assets.totals_read := fn(assets: *Assets) -> Totals {
    let mut totals := Totals.{
        evicted = assets.totals.evicted,
        generation = assets.totals.generation,
        is_over_budget = assets.totals.is_over_budget,
    };
    for held in assets.entries {
        let entry := *held;
        if entry.is_vacant {
            continue;
        }
        totals.memory_bytes += entry.memory_bytes;
        totals.gpu_bytes += entry.gpu_bytes;
        if assets.is_unused(entry) {
            totals.unused_bytes += entry.memory_bytes + entry.gpu_bytes;
        }
        totals.ready += if entry.value is .some { 1 } else { 0 };
        totals.failed += if entry.state == .failed { 1 } else { 0 };
    }
    return totals;
};

/// As of the last `update`.
pub const Assets.statistics := fn(assets: *Assets) -> Totals {
    return assets.totals;
};

/// Whether nothing loads or waits to, so a loading screen may end.
pub const Assets.is_settled := fn(assets: *Assets) -> b8 {
    return assets.running.items.count == 0 and assets.waiting.items.count == 0;
};

/// One asset as it is.
pub const Report := struct {
    kind: String;
    /// The type, the path and the options in one line.
    name: String;
    path: String;
    place: Place;
    state: State;
    memory_bytes: u64;
    gpu_bytes: u64;
    /// What its file has, encoded.
    file_bytes: u64;
    users: u32;
    generation: u32;
    /// Since the version it has became ready.
    age: ?time.Duration;
    /// How long that version took to read and decode.
    took: time.Duration;
    failure: ?Failure;
    failures: u32;
    /// Uses in a frame that came before it was there.
    early: u64;
    /// Who used it first.
    site: meta.Location;
};

pub const Report.format := fn(report: *Report, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(f"{report.name}: {report.state} from {report.place}, {report.memory_bytes} bytes in memory, ")!;
    out.write(f"{report.gpu_bytes} on the GPU, {report.file_bytes} in its file, {report.users} users, ")!;
    out.write(f"version {report.generation}, loaded in {report.took}")!;
    if let .some(age) := report.age {
        out.write(f", {age} old")!;
    }
    if let .some(failure) := report.failure {
        out.write(f"; refused {report.failures} times, last: {failure}")!;
    }
};

pub const Walk := struct {
    entries: Slice(*(*mut Entry));
    position: u64 = 0;
};

pub const Walk.Item := Report;

pub const Walk.walk := fn(reports: Walk) -> Walk {
    return reports;
};

pub const Walk.next := fn(reports: *mut Walk) -> ?Report {
    while reports.position < reports.entries.count and reports.entries[reports.position].is_vacant limit none {
        reports.position += 1;
    }
    if reports.position >= reports.entries.count {
        return .none;
    }
    let entry := reports.entries[reports.position];
    reports.position += 1;
    return .some(
        .{
            kind = entry.kind.name,
            name = entry.name,
            path = entry.path,
            place = entry.place,
            state = entry.state,
            memory_bytes = entry.memory_bytes,
            gpu_bytes = entry.gpu_bytes,
            file_bytes = entry.file_bytes,
            users = entry.users,
            generation = entry.generation,
            age = if entry.value is .some { .some(context.clock.elapsed() - entry.ready_at) } else { .none },
            took = entry.took,
            failure = entry.failure,
            failures = entry.failures,
            early = entry.early,
            site = entry.first_site,
        },
    );
};

/// Every asset the program asked for, but those opened by path that nobody uses any more.
pub const Assets.walk := fn(assets: *Assets) -> Walk {
    return .{ entries = assets.entries.items };
};

/// Who uses the asset, each with the place and time of its `open`.
pub const Assets.users_of := fn(
    assets: *mut Assets,
    reference: Reference($K),
    out: Slice(*mut User),
) -> Slice(*mut User) {
    let mut count: u64 = 0;
    for (_, user) in assets.users {
        if user.entry == reference.entry and count < out.count {
            out[count] = *user;
            count += 1;
        }
    }
    return out[..count];
};

/// The store of a program under `app.run`, which every module that takes an `Asset` reads: `context.assets`.
#context.Field.{ name = "assets" }
pub const Program := struct {
    memory: ?arena.Arena = .none;
    /// There from the phase `asset_open` to `asset_close`. A program with a loop of its own puts its own store here.
    store: ?*mut Assets = .none;
};

/// `Assets.shown` of the program's store.
pub const Program.shown := fn(assets: *mut Program, $asset: Asset($K), site: meta.Location = meta.caller()) -> Shown(K)
    {
        let .some(store) := assets.store else {
            return .failed(.unsupported("the program has no store of assets, `context.assets.store`"));
        };
        return store.shown(asset, site);
    };

#app.System.{ phase = .asset_open }
pub const program_open := fn() -> Result(void, error.Error) {
    // Still there when `nya watch` begins the program again. Its entries may be of types that changed.
    program_close();
    let assets := &mut context.assets;
    assets.memory = .some(arena.Arena.create(.{ name = "assets", capacity_bytes = STORE_BYTES_MAX })!);
    defer(.error) program_close();
    if let .some(memory) := &mut assets.memory {
        let store := memory.push_uninitialized(Assets, 1)!.start;
        *store = Assets.create(.{ memory, device = context.gpu.device })!;
        assets.store = .some(store);
    }
};

/// Before the GPU module takes the frame, so what it uploads is there for the frame's first draw.
#app.System.{ phase = .draw_begin, before = .{ "gpu.frames_begin" } }
pub const program_update := fn() {
    if let .some(store) := context.assets.store {
        store.update();
    }
};

#app.System.{ phase = .asset_close }
pub const program_close := fn() {
    let assets := &mut context.assets;
    if let .some(store) := assets.store {
        store.destroy();
        assets.store = .none;
    }
    if let .some(memory) := &mut assets.memory {
        memory.destroy();
        assets.memory = .none;
    }
};

/// The bytes as they are, for formats the program reads itself.
pub const Bytes := struct {
    bytes: Slice(*u8);
};

pub const Bytes.Options := struct {};
pub const Bytes.Facts := struct {};
pub const Bytes.asset_name := "bytes";

pub const Bytes.check := fn(_: Slice(*u8), _: *Bytes.Options) -> Result(Bytes.Facts, String) {
    return .value(.{});
};

pub const Bytes.decode := fn(loading: *mut Loading, _: *Bytes.Options, _: ?*Bytes.Facts) -> Result(Bytes, Failure) {
    return .value(.{ bytes = loading.bytes_kept()! });
};

/// A file of text, which is UTF-8 or does not build.
pub const Words := struct {
    words: String;
};

pub const Words.Options := struct {};
pub const Words.Facts := struct {};
pub const Words.asset_name := "text";

pub const Words.check := fn(content: Slice(*u8), _: *Words.Options) -> Result(Words.Facts, String) {
    return if text.from_utf8(content) is .value { .value(.{}) } else { .error("the file is no UTF-8") };
};

pub const Words.decode := fn(loading: *mut Loading, _: *Words.Options, _: ?*Words.Facts) -> Result(Words, Failure) {
    let kept := loading.bytes_kept()!;
    return switch text.from_utf8(kept) {
        case .value(read): { .value(.{ words = read }) };
        case .error(.invalid_utf8(at)): { .error(loading.malformed(f"no UTF-8 from byte {at} on")) };
    };
};

/// A `.nc` file as a `T`.
pub const Data := struct(T: type) {
    value: T;
};

pub const Data.Options := struct {};
/// The file read while compiling, for who does not need it to change at run time.
pub const Data.Facts := struct { value: T; };
pub const Data.asset_name := "data";

pub const Data.check := fn(content: Slice(*u8), _: *Data($T).Options) -> Result(Data(T).Facts, String) {
    return switch serde.nc_parse(T, content, meta.arena()) {
        case .value(value): { .value(.{ value }) };
        case .error(reason): { .error(f"{reason}") };
    };
};

pub const Data.needs_file := fn(_: *Data($T).Facts) -> b8 {
    return false;
};

pub const Data.decode := fn(
    loading: *mut Loading,
    _: *Data($T).Options,
    facts: ?*Data(T).Facts,
) -> Result(Data(T), Failure) {
    if let .some(known) := facts {
        return .value(.{ value = known.value });
    }
    return switch serde.nc_parse(T, loading.bytes, loading.memory) {
        case .value(value): { .value(.{ value }) };
        case .error(reason): { .error(loading.malformed(f"{reason}")) };
    };
};
