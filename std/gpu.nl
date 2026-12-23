//! What a shader says to the GPU, and what a program reads of one while compiling, R-090 to R-096, R-406.
//!
//! The marks are the compiler's own, R-092: `@gpu.position`, `@gpu.target(n)`, `@gpu.uniform(n)`, `@gpu.storage(n)`,
//! `@gpu.sampler(n)`, `@gpu.texture(n)`, `@gpu.texture(n, .rgba16_float)`, `@gpu.workgroup(n)`, `@gpu.invocation`,
//! `@gpu.local_invocation`, `@gpu.shared`, `@gpu.layout(.std140)`, `@gpu.layout(.std430)`, and on a `u32` parameter of
//! a vertex entry `@gpu.vertex_index` and `@gpu.instance_index`, both counted from the draw's `first_vertex` and
//! `first_instance`. The marks are public names of this scope, which another module takes and hands on as it does the
//! declarations below.
//!
//! ```nya
//! @shader(.fragment)
//! const tinted := fn(input: Varying, @gpu.sampler(0) picture: gpu.Texture2D(f32x4)) -> @gpu.target(0) f32x4 {
//!     return picture.sample(input.uv) * input.tint;
//! };
//! const TINTED_SPIRV := gpu.spirv(tinted);
//! ```
//!
//! Every function a shader calls runs on the CPU too, R-095, so a shader is tested as any other function is.
//!
//! A plain `counts[place] += 1` from many invocations compiles and loses counts, since two of them read the same value:
//! `atomic_add` counts them all. In a compute entry `@gpu.local_invocation cell: u32x3` is the invocation's place in
//! its workgroup, and `@gpu.shared cells: *mut u32[64]` memory that one workgroup shares, whose contents are undefined
//! until it writes them.
scope gpu;

const convert := scope "std/convert";
const math := scope "std/math";
const meta := scope "std/meta";

// TEXTURES

/// `Texel` is `f32`, a depth texture's depth among them, or `f32x4`, and for `load` and `store` alone also
/// `u32`, `s32` or four lanes of either. In a shader it is the bound texture; on the CPU `width * height` texels, row
/// by row from the top.
pub const Texture2D := struct(Texel: type) {
    texels: Slice(*mut Texel);
    width: u32;
    height: u32;
} requires is_texel(Texel);

/// `width * height * depth` texels, layer by layer.
pub const Texture3D := struct(Texel: type) {
    texels: Slice(*mut Texel);
    width: u32;
    height: u32;
    depth: u32;
} requires is_texel(Texel);

const is_texel := fn(T: type) -> b8 {
    return is_sampled(T) or T == u32 or T == u32x4 or T == s32 or T == s32x4;
};

/// What a sampler mixes: integers are loaded.
const is_sampled := fn(T: type) -> b8 {
    return T == f32 or T == f32x4;
};

/// The texture at `at`, 0 to 1 across and down, through the bound sampler, at the level picked by how fast `at` changes
/// from pixel to pixel: fragment entries only. In a branch neighbouring pixels may take differently, and after one of
/// them was discarded, that level is undefined and a browser refuses the shader: `sample_level` is the form there. On
/// the CPU linear between the nearest texels, clamped to the edge, and a coordinate that is no number is a trap.
pub const Texture2D.sample := fn(texture: Texture2D($Texel), at: f32x2) -> Texel
requires is_sampled(Texel)
{
    return if meta.in_shader() { shader_sample(texture, at) } else { linear(texture, at) };
};

/// The same in every stage, at a level the caller names, 0 the largest and the only one on the CPU.
pub const Texture2D.sample_level := fn(texture: Texture2D($Texel), at: f32x2, level: f32) -> Texel
requires is_sampled(Texel)
{
    return if meta.in_shader() { shader_sample_level(texture, at, level) } else { linear(texture, at) };
};

/// The four texels a linear sample at `at` mixes, unmixed: x bottom left, y bottom right, z top right, w top left.
pub const Texture2D.gather := fn(texture: Texture2D(f32), at: f32x2) -> f32x4 {
    if meta.in_shader() {
        return shader_gather(texture, at);
    } else {
        let across := between(at.x, texture.width);
        let down := between(at.y, texture.height);
        return .{
            texture.load(.{ across.low, down.high }),
            texture.load(.{ across.high, down.high }),
            texture.load(.{ across.high, down.low }),
            texture.load(.{ across.low, down.low }),
        };
    }
};

/// One texel, without the sampler, of `u32` and `s32` lanes too. A column, row or level the texture has not is a trap
/// of kind `bounds`, R-091; on the CPU a texture has one level.
pub const Texture2D.load := fn(texture: Texture2D($Texel), at: u32x2, level: u32 = 0) -> Texel {
    if meta.in_shader() {
        meta.check(level < shader_level_count(texture), .bounds, "a level its texture has not");
        texel_check(shader_size(texture, level), at);
        return shader_load(texture, at, level);
    } else {
        meta.check(level < 1, .bounds, "a level its texture has not");
        texel_check(texture.size(), at);
        return texture.texels[texel_index(texture.width, at)];
    }
};

/// The same of a read-write texture, which has one level and names none. Only one of `.r32_float`, `.r32_uint` or
/// `.r32_int` is read as well as written, its `SDL_GPUTexture` made with `COMPUTE_STORAGE_SIMULTANEOUS_READ_WRITE`.
pub const Texture2D.load := fn(texture: *mut Texture2D($Texel), at: u32x2) -> Texel {
    texel_check(texture.size(), at);
    if meta.in_shader() {
        return shader_load(texture, at);
    } else {
        return texture.texels[texel_index(texture.width, at)];
    }
};

/// Writes one texel of a read-write texture, compute entries only. Outside the texture it is a trap of kind `bounds`.
pub const Texture2D.store := fn(texture: *mut Texture2D($Texel), at: u32x2, texel: Texel) {
    texel_check(texture.size(), at);
    if meta.in_shader() {
        shader_store(texture, at, texel);
    } else {
        texture.texels[texel_index(texture.width, at)] = texel;
    }
};

/// The largest level's width and height.
pub const Texture2D.size := fn(texture: Texture2D($Texel)) -> u32x2 {
    return if meta.in_shader() { shader_size(texture, 0) } else { .{ texture.width, texture.height } };
};

pub const Texture2D.size := fn(texture: *mut Texture2D($Texel)) -> u32x2 {
    return if meta.in_shader() { shader_size(texture) } else { .{ texture.width, texture.height } };
};

pub const Texture3D.sample := fn(texture: Texture3D($Texel), at: f32x3) -> Texel
requires is_sampled(Texel)
{
    return if meta.in_shader() { shader_sample(texture, at) } else { linear(texture, at) };
};

pub const Texture3D.sample_level := fn(texture: Texture3D($Texel), at: f32x3, level: f32) -> Texel
requires is_sampled(Texel)
{
    return if meta.in_shader() { shader_sample_level(texture, at, level) } else { linear(texture, at) };
};

@intrinsic("gpu.sample") const shader_sample: fn(texture: $T, at: $V) -> T.Texel;
@intrinsic("gpu.sample_level") const shader_sample_level: fn(texture: $T, at: $V, level: f32) -> T.Texel;
@intrinsic("gpu.gather") const shader_gather: fn(texture: Texture2D(f32), at: f32x2) -> f32x4;
@intrinsic("gpu.load") const shader_load: fn(texture: Texture2D($Texel), at: u32x2, level: u32) -> Texel;
@intrinsic("gpu.load") const shader_load: fn(texture: *mut Texture2D($Texel), at: u32x2) -> Texel;
@intrinsic("gpu.store", .{ effect = true })
const shader_store: fn(texture: *mut Texture2D($Texel), at: u32x2, texel: Texel);
@intrinsic("gpu.size") const shader_size: fn(texture: Texture2D($Texel), level: u32) -> u32x2;
@intrinsic("gpu.size") const shader_size: fn(texture: *mut Texture2D($Texel)) -> u32x2;
@intrinsic("gpu.level_count") const shader_level_count: fn(texture: Texture2D($Texel)) -> u32;

const texel_check := fn(size: u32x2, at: u32x2) {
    meta.check(at.x < size.x, .bounds, "a column outside its texture");
    meta.check(at.y < size.y, .bounds, "a row outside its texture");
};

const texel_index := fn(width: u32, at: u32x2) -> u64 {
    return convert.exact(u64, at.y) * convert.exact(u64, width) + convert.exact(u64, at.x);
};

/// The two texels around a coordinate, and how far it lies from the first to the second.
const Between := struct {
    low: u32;
    high: u32;
    share: f32;
};

const between := fn(at: f32, count: u32) -> Between {
    meta.check(at == at, .assert, "a texture is sampled at a coordinate that is no number");
    let last := convert.round_nearest(f32, count - 1);
    // A texel's value stands at its middle. Each of the two is clamped by itself, so past the edge both are its texel.
    let place := at * convert.round_nearest(f32, count) - 0.5;
    let floor := math.floor(place);
    let low := math.clamp(floor, 0.0 ..= last);
    let high := math.clamp(floor + 1.0, 0.0 ..= last);
    return .{
        low = convert.exact(u32, low),
        high = convert.exact(u32, high),
        share = if low == high { 0.0 } else { place - floor },
    };
};

const linear := fn(texture: Texture2D($Texel), at: f32x2) -> Texel {
    let across := between(at.x, texture.width);
    let down := between(at.y, texture.height);
    let above := math.lerp(
        texture.load(.{ across.low, down.low }),
        texture.load(.{ across.high, down.low }),
        across.share,
    );
    let below := math.lerp(
        texture.load(.{ across.low, down.high }),
        texture.load(.{ across.high, down.high }),
        across.share,
    );
    return math.lerp(above, below, down.share);
};

const linear := fn(texture: Texture3D($Texel), at: f32x3) -> Texel {
    let inward := between(at.z, texture.depth);
    let near := linear(layer(texture, inward.low), at.xy);
    let far := linear(layer(texture, inward.high), at.xy);
    return math.lerp(near, far, inward.share);
};

const layer := fn(texture: Texture3D($Texel), index: u32) -> Texture2D(Texel) {
    let count := convert.exact(u64, texture.width) * convert.exact(u64, texture.height);
    let start := convert.exact(u64, index) * count;
    return .{ texels = texture.texels[start .. start + count], width = texture.width, height = texture.height };
};

// BYTES IN A WORD

/// The four bytes of a word, the lowest first, each as its share of 255: what `ubyte4_norm` says of a vertex field, for
/// a buffer a shader reads, which holds no field below 32 bits, R-092.
pub const ubyte4_norm_unpack := fn(word: u32) -> f32x4 {
    let byte := fn[word](shift: u32) convert.round_nearest(f32, (word >> shift) & 0xFF);
    return f32x4.{ byte(0), byte(8), byte(16), byte(24) } / 255.0;
};

/// The way back: each share is clamped to 0 to 1, times 255 as an `f32`, and rounded to the nearest byte, a half to the
/// even one, as `packUnorm4x8` does. A share that is NaN gives 0
/// on the CPU and any byte in a shader, whose compiler may take it that there is none.
pub const ubyte4_norm_pack := fn(shares: f32x4) -> u32 {
    let byte := fn(share: f32) convert.saturate(u32, math.round_even(math.clamp(share, 0.0 ..= 1.0) * 255.0));
    return byte(shares.x) | (byte(shares.y) << 8) | (byte(shares.z) << 16) | (byte(shares.w) << 24);
};

// PIXELS

/// How much a value changes to the next pixel across, `ddy` down, and `fwidth` the sum of both without their signs.
/// Fragment entries only, and outside every branch, where alone a GPU defines them. On the CPU a pixel has no
/// neighbour, so each is 0.
pub const ddx := fn(value: $V) -> V
requires is_float32(V)
{
    return if meta.in_shader() { shader_ddx(value) } else { meta.zero(V) };
};

pub const ddy := fn(value: $V) -> V
requires is_float32(V)
{
    return if meta.in_shader() { shader_ddy(value) } else { meta.zero(V) };
};

pub const fwidth := fn(value: $V) -> V
requires is_float32(V)
{
    return if meta.in_shader() { shader_fwidth(value) } else { meta.zero(V) };
};

const is_float32 := fn(T: type) -> b8 {
    return T == f32 or T == f32x2 or T == f32x3 or T == f32x4;
};

/// Ends this pixel, which is not drawn. Fragment entries only; on the CPU a trap of kind `unreachable` whose message is
/// `DISCARDED`, by which a test tells it from another.
pub const discard := fn() -> noreturn {
    if meta.in_shader() {
        shader_discard();
    } else {
        meta.trap(.unreachable, DISCARDED);
    }
};

pub const DISCARDED: String = "the pixel is discarded";

@intrinsic("gpu.ddx") const shader_ddx: fn(value: $V) -> V;
@intrinsic("gpu.ddy") const shader_ddy: fn(value: $V) -> V;
@intrinsic("gpu.fwidth") const shader_fwidth: fn(value: $V) -> V;
@intrinsic("gpu.discard", .{ effect = true }) const shader_discard: fn() -> noreturn;

// COUNTING TOGETHER

/// Adds as one step among all invocations and returns what `target` held before, as each of these does. It wraps.
/// `target` lies in a read-write storage buffer or in shared memory. Compute entries only; on the CPU, where one
/// invocation runs alone, the plain step.
pub const atomic_add := fn(target: *mut $T, value: T) -> T
requires is_atomic(T)
{
    if meta.in_shader() {
        return shader_atomic_add(target, value);
    } else {
        return replaced(target, *target +% value);
    }
};

pub const atomic_max := fn(target: *mut $T, value: T) -> T
requires is_atomic(T)
{
    if meta.in_shader() {
        return shader_atomic_max(target, value);
    } else {
        return replaced(target, math.max(*target, value));
    }
};

pub const atomic_min := fn(target: *mut $T, value: T) -> T
requires is_atomic(T)
{
    if meta.in_shader() {
        return shader_atomic_min(target, value);
    } else {
        return replaced(target, math.min(*target, value));
    }
};

pub const atomic_exchange := fn(target: *mut $T, value: T) -> T
requires is_atomic(T)
{
    return if meta.in_shader() { shader_atomic_exchange(target, value) } else { replaced(target, value) };
};

/// Stores `value` exactly where what it returns equals `expected`. An entry that reaches it has no WGSL, whose own form
/// may leave an equal value unchanged.
pub const atomic_compare_exchange := fn(target: *mut $T, expected: T, value: T) -> T
requires is_atomic(T)
{
    if meta.in_shader() {
        return shader_atomic_compare_exchange(target, expected, value);
    } else {
        return replaced(target, if *target == expected { value } else { *target });
    }
};

/// Waits until every invocation of the workgroup has reached it, and lets each see what the others wrote to shared
/// memory. Undefined where only some of them reach it. Compute entries only; on the CPU a trap of kind `unreachable`,
/// since one invocation runs alone there and no other could reach it.
pub const workgroup_barrier := fn() {
    if meta.in_shader() {
        shader_workgroup_barrier();
    } else {
        meta.trap(.unreachable, ALONE_AT_BARRIER);
    }
};

/// The same for what they wrote to storage buffers.
pub const storage_barrier := fn() {
    if meta.in_shader() {
        shader_storage_barrier();
    } else {
        meta.trap(.unreachable, ALONE_AT_BARRIER);
    }
};

const ALONE_AT_BARRIER: String = "a barrier on the CPU, where one invocation runs alone";

const is_atomic := fn(T: type) -> b8 {
    return T == u32 or T == s32;
};

const replaced := fn(target: *mut $T, value: T) -> T {
    let before := *target;
    *target = value;
    return before;
};

@intrinsic("gpu.atomic_add", .{ effect = true }) const shader_atomic_add: fn(target: *mut $T, value: T) -> T;
@intrinsic("gpu.atomic_max", .{ effect = true }) const shader_atomic_max: fn(target: *mut $T, value: T) -> T;
@intrinsic("gpu.atomic_min", .{ effect = true }) const shader_atomic_min: fn(target: *mut $T, value: T) -> T;
@intrinsic("gpu.atomic_exchange", .{ effect = true })
const shader_atomic_exchange: fn(target: *mut $T, value: T) -> T;
@intrinsic("gpu.atomic_compare_exchange", .{ effect = true })
const shader_atomic_compare_exchange: fn(target: *mut $T, expected: T, value: T) -> T;
@intrinsic("gpu.workgroup_barrier", .{ effect = true }) const shader_workgroup_barrier: fn();
@intrinsic("gpu.storage_barrier", .{ effect = true }) const shader_storage_barrier: fn();

// ENTRIES, READ WHILE COMPILING

pub const Stage := enum u8 {
    vertex;
    fragment;
    compute;
};

/// The bytes SDL takes as `code`, a constant, R-093.
@intrinsic("gpu.spirv") pub const spirv: fn($entry: meta.Function) -> Slice(*u8);
/// The same entry as WGSL, for WebGPU in the browser, R-094.
@intrinsic("gpu.wgsl") pub const wgsl: fn($entry: meta.Function) -> String;
@intrinsic("gpu.shader_info") pub const shader_info: fn($entry: meta.Function) -> ShaderInfo;
/// What the types of two entries say of their pipeline, R-093. The vertex entry's result and the fragment entry's input
/// agree field by field, or the call does not compile.
@intrinsic("gpu.pipeline") pub const pipeline: fn($entries: Stages) -> Pipeline;

/// Everything SDL's shader and compute pipeline create info ask of an entry, R-096. The three last are 0 outside
/// compute.
pub const ShaderInfo := struct {
    stage: Stage;
    /// A zero byte follows it that `count` leaves out, so `entry_name.start` is the C string SDL wants.
    entry_name: String;
    sampler_count: u32;
    storage_texture_count: u32;
    storage_buffer_count: u32;
    uniform_buffer_count: u32;
    bindings: Slice(*Binding);
    readwrite_storage_texture_count: u32;
    readwrite_storage_buffer_count: u32;
    workgroup: u32[3];
};

pub const Binding := struct {
    kind: BindingKind;
    /// The slot SDL's bind call for the kind takes.
    index: u32;
};

pub const BindingKind := enum u8 {
    sampler;
    storage_texture;
    storage_buffer;
    readwrite_storage_texture;
    readwrite_storage_buffer;
    uniform_buffer;
    /// The buffer `trap_read` reads, `TRAP_SIZE` bytes long, the last read-write storage buffer, R-091.
    trap;
};

pub const Stages := struct {
    vertex: meta.Function;
    fragment: meta.Function;
};

pub const Pipeline := struct {
    vertex_attributes: Slice(*VertexAttribute);
    vertex_pitch: u32;
    color_target_count: u32;
};

pub const VertexAttribute := struct {
    location: u32;
    format: VertexFormat;
    offset: u32;
};

/// Named as `SDL_GPUVertexElementFormat` names them, without the normalized ones, which no type says.
pub const VertexFormat := enum u8 {
    int;
    int2;
    int3;
    int4;
    uint;
    uint2;
    uint3;
    uint4;
    float;
    float2;
    float3;
    float4;
    /// Of `f16x2` and `f16x4`, which a shader reads and widens to `f32`.
    half2;
    half4;
    byte2;
    byte4;
    ubyte2;
    ubyte4;
    short2;
    short4;
    ushort2;
    ushort4;
};

// TRAPS

/// A check in an entry or in what it calls.
pub const TrapSite := struct {
    kind: meta.TrapKind;
    site: meta.Location;
    /// The function that holds the check.
    function: String;
    /// What an `assert`, a `requires` or a `meta.trap` says, empty for the compiler's own checks.
    message: String;
    /// Whether a report of this check has an index and a length.
    is_indexed: b8;
};

/// The checks of an entry of any stage and of all it calls, by the number a report names. In a vertex or fragment entry
/// a failed one drops the vertex or the pixel and reports nothing, R-091, so this list is where to look for what is
/// missing from a picture.
@intrinsic("gpu.trap_sites") pub const trap_sites: fn($entry: meta.Function) -> Slice(*TrapSite);

/// The size of the buffer an entry with a binding of kind `trap` reports in. The program binds it zeroed: SDL promises
/// no new buffer is.
pub const TRAP_SIZE: u64 = 32;

/// The first trap of a submission, R-091.
pub const Trap := struct {
    kind: meta.TrapKind;
    site: meta.Location;
    function: String;
    message: String;
    /// The invocation that trapped, as `@gpu.invocation` counts it.
    lane: u32x3;
    /// Of a `bounds` check, the index that failed and the length it failed against.
    index: ?u32;
    length: ?u32;
    /// How many invocations trapped.
    count: u32;
};

/// What a compute entry's trap buffer says after its submission, `.none` when no invocation trapped. An entry of
/// another stage has no such buffer and is an error at the call, `trap_sites` naming its checks. Fewer than `TRAP_SIZE`
/// bytes are a trap of kind `bounds`, and bytes the entry cannot have written one of kind `assert`.
pub const trap_read := fn($entry: meta.Function, bytes: Slice(*u8)) -> ?Trap
requires shader_info(entry).stage == .compute
{
    let report := bytes[0 .. TRAP_SIZE];
    let count := trap_word(report, 0);
    if count == 0 {
        return .none;
    }
    let sites := trap_sites(entry);
    let number := convert.exact(u64, trap_word(report, 2));
    let is_known := number < sites.count
        and trap_word(report, 1) == convert.exact(u32, meta.enum_value(sites[number].kind));
    meta.check(is_known, .assert, "a trap buffer that was not zeroed, or that another entry wrote");
    let found := sites[number];
    return .some(
        .{
            kind = found.kind,
            site = found.site,
            function = found.function,
            message = found.message,
            lane = .{ trap_word(report, 3), trap_word(report, 4), trap_word(report, 5) },
            index = if found.is_indexed { .some(trap_word(report, 6)) } else { .none },
            length = if found.is_indexed { .some(trap_word(report, 7)) } else { .none },
            count = count,
        },
    );
};

/// Little-endian, as every target of the first version is.
const trap_word := fn(bytes: Slice(*u8), index: u64) -> u32 {
    let mut word: u32 = 0;
    for byte in u64.(0) .. 4 {
        word |= convert.exact(u32, bytes[4 * index + byte]) << convert.exact(u32, 8 * byte);
    }
    return word;
};

// LAYOUTS

/// What `@gpu.layout` takes, named as GLSL names the rules.
pub const Packing := enum u8 {
    /// Of a uniform buffer.
    std140;
    /// Of a storage buffer.
    std430;
};

/// The layout `@gpu.layout(packing)` gives a struct of `fields`, which the compiler hands to `meta.struct_make`, R-092.
/// The diagnostic stands at a field whose elements the rules spread apart, which no CPU type does.
const layout_make := fn(fields: Slice(*meta.FieldInfo), packing: Packing) -> Result(meta.Layout, meta.Diagnostic) {
    let mut offsets: u64[] = .create(meta.arena());
    let mut end: u64 = 0;
    let mut alignment: u64 = if packing == .std140 { 16 } else { 4 };
    for field in fields {
        let .some(part) := placed(field.type, packing) else {
            return .error(
                meta.Diagnostic.error(
                    field.span,
                    f"`{field.name}` has elements std140 puts 16 bytes apart: make them `f32x4`, `u32x4` or `s32x4`",
                ),
            );
        };
        let offset := round_up(end, part.alignment);
        if offsets.push(offset) is .error(_) {
            meta.trap(.out_of_memory, "no memory is left for a struct's layout");
        }
        end = offset + part.size;
        alignment = math.max(alignment, part.alignment);
    }
    let layout: meta.Layout = .{ offsets = offsets.items, size = round_up(end, alignment), alignment = alignment };
    return layout;
};

const Placed := struct {
    size: u64;
    alignment: u64;
};

/// `.none` where the rules put elements further apart than the CPU does.
const placed := fn(T: type, packing: Packing) -> ?Placed {
    let size := meta.size_of(T);
    if meta.kind(T) is .distinct {
        return placed(meta.part_types(T)[0], packing);
    } else if T == f32x3 or T == u32x3 or T == s32x3 {
        // The fourth lane's bytes are the next field's.
        return .some(.{ size = 12, alignment = 16 });
    } else if meta.kind(T) is .array {
        return elements_placed(meta.part_types(T)[0], size, packing);
    } else if T == f32x2x2 {
        return elements_placed(f32x2, size, packing);
    } else if T == f32x3x3 or T == f32x4x4 {
        return elements_placed(f32x4, size, packing);
    } else {
        // A struct has the same mark, so its own layout is the rules' already.
        return .some(.{ size = size, alignment = meta.type_info(T).alignment });
    }
};

const elements_placed := fn(Element: type, size: u64, packing: Packing) -> ?Placed {
    let element := placed(Element, packing)?;
    let alignment := if packing == .std140 { round_up(element.alignment, 16) } else { element.alignment };
    let is_kept := round_up(element.size, alignment) == meta.size_of(Element);
    return if is_kept { .some(.{ size = size, alignment = alignment }) } else { .none };
};

const round_up := fn(value: u64, multiple: u64) -> u64 {
    return (value + multiple - 1) / multiple * multiple;
};
