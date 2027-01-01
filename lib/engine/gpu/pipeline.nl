//! What a pipeline is made of. `shaders` reads it all from the two functions while compiling, R-093 and R-096: their
//! SPIR-V, what they bind, which type each uniform slot takes, and the vertex layout, which is the vertex function's
//! first parameter. A fragment function that does not take what the vertex function gives does not compile, and neither
//! does `uniform_of` with a value of another type than the slot's.
scope pipeline;

const graphics := scope "std/gpu";
const convert := scope "std/convert";
const hash := scope "std/hash";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const meta := scope "std/meta";
const sdl := scope "sdl";
const text := scope "std/text";
const .{ Label, REFUSED_FRAMES, Refused } := scope "engine/gpu/table";

/// SDL's own limits, R-406.
pub const UNIFORM_SLOTS: u64 = 4;
pub const COLOR_TARGETS_MAX: u64 = 4;
pub const ATTRIBUTES_MAX: u64 = 16;

/// The kinds of target one pipeline stays made for: the screen, the program's render textures, and each at another
/// sample count. Far more than a program has; past it, pipelines are made over and over.
pub const VARIANTS_MAX: u64 = 32;

pub const StageKind := enum u8 {
    vertex;
    fragment;
    compute;
};

/// One function on the GPU.
pub const Stage := struct {
    /// SPIR-V.
    code: Slice(*u8) = .{};
    entry: String = "";
    samplers: u32 = 0;
    storage_textures: u32 = 0;
    storage_buffers: u32 = 0;
    uniform_buffers: u32 = 0;
    /// The name of the type each uniform slot takes, empty for a slot there is not.
    uniforms: String[UNIFORM_SLOTS] = .{ "", "", "", "" };
};

/// One field of the vertex function's type.
pub const Attribute := struct {
    location: u32 = 0;
    /// 0 for the buffer that steps once a vertex, 1 for the one that steps once an instance.
    buffer: u32 = 0;
    format: sdl.SDL_GPUVertexElementFormat = sdl.SDL_GPU_VERTEXELEMENTFORMAT_INVALID;
    /// In the buffer's own element.
    offset: u32 = 0;
};

/// A vertex and a fragment function joined, a constant of the module that owns them.
pub const Shaders := struct {
    /// `picture_vertex + picture_fragment`
    name: String;
    vertex: Stage;
    fragment: Stage;
    attributes: Slice(*Attribute);
    /// From one element of the first buffer to the next.
    vertex_pitch: u32;
    /// What the first buffer holds, empty where the vertex function takes no vertex.
    vertex_type: String;
    /// The same of the second buffer, 0 and empty where there is none.
    instance_pitch: u32 = 0;
    instance_type: String = "";
    /// How many color targets the fragment function writes.
    targets: u32;
    /// Of both codes. Another one after a patch says that the shader changed.
    key: u64;
};

pub const TrapRead := fn(bytes: Slice(*u8)) -> ?graphics.Trap;

pub const ComputeShader := struct {
    stage: Stage;
    written_textures: u32;
    written_buffers: u32;
    workgroup: u32[3];
    /// How to read what the shader reports of a trap, R-091, `.none` for one that cannot trap. The buffer for it counts
    /// in `written_buffers` as the last one, and the device brings it.
    trap_read: ?TrapRead = .none;
    key: u64;
};

/// `const PICTURE := gpu.shaders(picture_vertex, picture_fragment);`
pub const shaders := fn($vertex: $V, $fragment: $F) -> Shaders {
    let joined := graphics.pipeline(.{ vertex, fragment });
    let mut attributes := Attribute[ATTRIBUTES_MAX].{};
    let mut count: u64 = 0;
    for attribute in joined.vertex_attributes {
        attributes[count] = .{
            location = attribute.location,
            format = attribute_format(attribute.format),
            offset = convert.exact(u32, attribute.offset),
        };
        count += 1;
    }
    let vertex_stage := stage_of(vertex);
    let fragment_stage := stage_of(fragment);
    return .{
        name = built(f"{vertex_stage.entry} + {fragment_stage.entry}".copy(meta.arena())),
        vertex = vertex_stage,
        fragment = fragment_stage,
        attributes = built(meta.arena().copy(attributes[..count])),
        vertex_pitch = convert.exact(u32, joined.vertex_pitch),
        vertex_type = if vertex_type_of(vertex) == void { "" } else { meta.type_info(vertex_type_of(vertex)).name },
        targets = joined.color_target_count,
        key = hash.fnv1a(fragment_stage.code, hash.fnv1a(vertex_stage.code)),
    };
};

/// `const COPIES := gpu.instanced_shaders(copy_vertex, copy_fragment, Vertex, u32);`
///
/// The vertex function takes one struct, whose fields are those of `Vertex` and after them those of `Instance`, or one
/// field of the type `Instance` where that is no struct. A draw brings them in two buffers: `Draw.vertices` holds one
/// `Vertex` a vertex and `Draw.instances` one `Instance` an instance. Types that do not fit the function do not build.
pub const instanced_shaders := fn($vertex: $V, $fragment: $F, Vertex: type, Instance: type) -> Shaders
requires joins(vertex_type_of(vertex), Vertex, Instance)
{
    let mut made := shaders(vertex, fragment);
    let vertex_information := meta.type_info(Vertex);
    let instance_information := meta.type_info(Instance);
    let first_count := vertex_information.fields.count;
    let attributes := built(meta.arena().copy(made.attributes));
    assert attributes.count == meta.fields(vertex_type_of(vertex)).count;
    for index in 0 .. attributes.count {
        // Each buffer is an array of its own type, whose fields need not lie as they do in the joined struct.
        let is_instance := index >= first_count;
        let offset: u64 = if not is_instance {
            vertex_information.fields[index].offset
        } else if instance_information.fields.count > 0 {
            instance_information.fields[index - first_count].offset
        } else {
            0
        };
        attributes[index].buffer = if is_instance { 1 } else { 0 };
        attributes[index].offset = convert.exact(u32, offset);
    }
    made.attributes = attributes;
    made.vertex_pitch = convert.exact(u32, meta.size_of(Vertex));
    made.vertex_type = vertex_information.name;
    made.instance_pitch = convert.exact(u32, meta.size_of(Instance));
    made.instance_type = instance_information.name;
    return made;
};

/// Whether the fields of `Joined` are those of `Vertex` and then `Instance`, by name, type and order.
const joins := fn(Joined: type, Vertex: type, Instance: type) -> b8 {
    let joined := meta.fields(Joined);
    let first := meta.fields(Vertex);
    if joined.count <= first.count or not are_same(joined[..first.count], first) {
        return false;
    }
    let rest := joined[first.count..];
    if meta.kind(Instance) == .struct {
        return are_same(rest, meta.fields(Instance));
    }
    return rest.count == 1 and rest[0].type == Instance;
};

/// What the memory of compile time code gave.
const built := fn(result: Result($T, $E)) -> T {
    let .value(value) := result else {
        unreachable("the memory of compile time code ended");
    };
    return value;
};

const are_same := fn(left: Slice(*meta.FieldInfo), right: Slice(*meta.FieldInfo)) -> b8 {
    if left.count != right.count {
        return false;
    }
    for index in 0 .. left.count {
        if left[index].name != right[index].name or left[index].type != right[index].type {
            return false;
        }
    }
    return true;
};

/// `const BLUR := gpu.compute_shader(blur);`
pub const compute_shader := fn($entry: $F) -> ComputeShader {
    let information := graphics.shader_info(entry);
    let stage := stage_of(entry);
    let mut has_trap := false;
    for binding in information.bindings {
        has_trap = has_trap or binding.kind == .trap;
    }
    return .{
        stage,
        written_textures = information.readwrite_storage_texture_count,
        written_buffers = information.readwrite_storage_buffer_count,
        workgroup = information.workgroup,
        trap_read = if has_trap {
            .some(fn(bytes: Slice(*u8)) -> ?graphics.Trap { return graphics.trap_read(entry, bytes); })
        } else {
            .none
        },
        key = hash.fnv1a(stage.code),
    };
};

const stage_of := fn($entry: $F) -> Stage {
    let information := graphics.shader_info(entry);
    let mut stage := Stage.{
        code = graphics.spirv(entry),
        entry = information.entry_name,
        samplers = information.sampler_count,
        storage_textures = information.storage_texture_count,
        storage_buffers = information.storage_buffer_count,
        uniform_buffers = information.uniform_buffer_count,
    };
    if stage.storage_textures > 0 {
        meta.trap(
            .unimplemented,
            f"{stage.entry}: a draw or a dispatch has no place for a `@gpu.texture` it only reads",
        );
    }
    // The bindings and the parameters marked for them stand in one order.
    let mut binding: u64 = 0;
    unroll for parameter in meta.parameters(entry) {
        if is_uniform(parameter) {
            while information.bindings[binding].kind != .uniform_buffer limit none {
                binding += 1;
            }
            let slot := information.bindings[binding].index;
            stage.uniforms[slot] = meta.type_info(meta.element_of(parameter.type)).name;
            binding += 1;
        }
    }
    // A slot nobody found a type for would refuse every value a draw brings.
    for slot in 0 .. stage.uniform_buffers {
        if stage.uniforms[slot] == "" {
            meta.trap(.unreachable, f"{stage.entry}: uniform slot {slot} has no parameter marked `@gpu.uniform`");
        }
    }
    return stage;
};

const is_uniform := fn($parameter: $P) -> b8 {
    for mark in parameter.marks {
        if mark.name == "gpu.uniform" {
            return true;
        }
    }
    return false;
};

/// The vertex is the parameter that carries no mark, `void` where there is none.
const vertex_type_of := fn($vertex: $V) -> type {
    for parameter in meta.parameters(vertex) {
        if parameter.marks.count == 0 {
            return parameter.type;
        }
    }
    return void;
};

/// `std/gpu` names a format as SDL does, in nya's spelling.
const attribute_format := fn(format: $E) -> sdl.SDL_GPUVertexElementFormat {
    return switch format {
        case .int: { sdl.SDL_GPU_VERTEXELEMENTFORMAT_INT };
        case .int2: { sdl.SDL_GPU_VERTEXELEMENTFORMAT_INT2 };
        case .int3: { sdl.SDL_GPU_VERTEXELEMENTFORMAT_INT3 };
        case .int4: { sdl.SDL_GPU_VERTEXELEMENTFORMAT_INT4 };
        case .uint: { sdl.SDL_GPU_VERTEXELEMENTFORMAT_UINT };
        case .uint2: { sdl.SDL_GPU_VERTEXELEMENTFORMAT_UINT2 };
        case .uint3: { sdl.SDL_GPU_VERTEXELEMENTFORMAT_UINT3 };
        case .uint4: { sdl.SDL_GPU_VERTEXELEMENTFORMAT_UINT4 };
        case .float: { sdl.SDL_GPU_VERTEXELEMENTFORMAT_FLOAT };
        case .float2: { sdl.SDL_GPU_VERTEXELEMENTFORMAT_FLOAT2 };
        case .float3: { sdl.SDL_GPU_VERTEXELEMENTFORMAT_FLOAT3 };
        case .float4: { sdl.SDL_GPU_VERTEXELEMENTFORMAT_FLOAT4 };
        case .byte2: { sdl.SDL_GPU_VERTEXELEMENTFORMAT_BYTE2 };
        case .byte4: { sdl.SDL_GPU_VERTEXELEMENTFORMAT_BYTE4 };
        case .ubyte2: { sdl.SDL_GPU_VERTEXELEMENTFORMAT_UBYTE2 };
        case .ubyte4: { sdl.SDL_GPU_VERTEXELEMENTFORMAT_UBYTE4 };
        case .short2: { sdl.SDL_GPU_VERTEXELEMENTFORMAT_SHORT2 };
        case .short4: { sdl.SDL_GPU_VERTEXELEMENTFORMAT_SHORT4 };
        case .ushort2: { sdl.SDL_GPU_VERTEXELEMENTFORMAT_USHORT2 };
        case .ushort4: { sdl.SDL_GPU_VERTEXELEMENTFORMAT_USHORT4 };
        case .half2: { sdl.SDL_GPU_VERTEXELEMENTFORMAT_HALF2 };
        case .half4: { sdl.SDL_GPU_VERTEXELEMENTFORMAT_HALF4 };
        case _: { meta.trap(.unimplemented, f"a vertex field of format {format}") };
    };
};

/// The bytes of one uniform buffer on their way to a draw. They are copied when the draw is recorded.
pub const Uniform := struct {
    slot: u32;
    bytes: Slice(*u8);
    /// The value's type, held against what the shader takes in the builds that measure.
    type_name: String = "";
};

pub const Shaders.takes := fn($joined: Shaders, $stage: StageKind, $slot: u32, T: type) -> b8 {
    let taken := switch stage {
        case .vertex: { joined.vertex.uniforms };
        case .fragment: { joined.fragment.uniforms };
        case .compute: { return false; };
    };
    return slot < UNIFORM_SLOTS and taken[slot] == meta.type_info(T).name;
};

/// `gpu.uniform_of(PICTURE, .fragment, 0, &tint)`
pub const uniform_of := fn($joined: Shaders, $stage: StageKind, $slot: u32, value: *$T) -> Uniform
requires joined.takes(stage, slot, T)
{
    return .{ slot, bytes = meta.bytes(value), type_name = meta.type_info(T).name };
};

/// `uniform_of` for a shader the running program picks: the slot and the value are all it takes. The builds that
/// measure hold the value's type against the shader's slot when the draw is recorded.
pub const uniform_bytes := fn(slot: u32, value: *$T) -> Uniform {
    return .{ slot, bytes = meta.bytes(value), type_name = meta.type_info(T).name };
};

/// How a draw's color joins what the target holds. Colors are premultiplied everywhere: a color's red, green and blue
/// are already multiplied by its alpha, which is what a filter between a covered and an empty pixel needs to give the
/// covered pixel's own hue.
pub const Blend := union {
    /// What was there is replaced.
    none;
    alpha;
    additive;
    /// Darkens what is there by the drawn color, as far as that covers it, and leaves its alpha.
    multiply;
    /// Writes alpha alone.
    alpha_replace;
    custom: sdl.SDL_GPUColorTargetBlendState;
};

const blend_state := fn(blend: *Blend) -> sdl.SDL_GPUColorTargetBlendState {
    let mut state := meta.zero(sdl.SDL_GPUColorTargetBlendState);
    state.enable_blend = true;
    state.color_blend_op = sdl.SDL_GPU_BLENDOP_ADD;
    state.alpha_blend_op = sdl.SDL_GPU_BLENDOP_ADD;
    switch *blend {
        case .none: { return meta.zero(sdl.SDL_GPUColorTargetBlendState); };
        case .alpha: {
            state.src_color_blendfactor = sdl.SDL_GPU_BLENDFACTOR_ONE;
            state.dst_color_blendfactor = sdl.SDL_GPU_BLENDFACTOR_ONE_MINUS_SRC_ALPHA;
            state.src_alpha_blendfactor = sdl.SDL_GPU_BLENDFACTOR_ONE;
            state.dst_alpha_blendfactor = sdl.SDL_GPU_BLENDFACTOR_ONE_MINUS_SRC_ALPHA;
        };
        case .additive: {
            state.src_color_blendfactor = sdl.SDL_GPU_BLENDFACTOR_ONE;
            state.dst_color_blendfactor = sdl.SDL_GPU_BLENDFACTOR_ONE;
            state.src_alpha_blendfactor = sdl.SDL_GPU_BLENDFACTOR_ONE;
            state.dst_alpha_blendfactor = sdl.SDL_GPU_BLENDFACTOR_ONE;
        };
        case .multiply: {
            // A premultiplied color is black where it covers nothing, which leaves what is there. The C engine's factor
            // for the destination is 0, so its picture has black there instead.
            state.src_color_blendfactor = sdl.SDL_GPU_BLENDFACTOR_DST_COLOR;
            state.dst_color_blendfactor = sdl.SDL_GPU_BLENDFACTOR_ONE_MINUS_SRC_ALPHA;
            state.src_alpha_blendfactor = sdl.SDL_GPU_BLENDFACTOR_ZERO;
            state.dst_alpha_blendfactor = sdl.SDL_GPU_BLENDFACTOR_ONE;
        };
        case .alpha_replace: {
            state.src_color_blendfactor = sdl.SDL_GPU_BLENDFACTOR_ZERO;
            state.dst_color_blendfactor = sdl.SDL_GPU_BLENDFACTOR_ONE;
            state.src_alpha_blendfactor = sdl.SDL_GPU_BLENDFACTOR_ONE;
            state.dst_alpha_blendfactor = sdl.SDL_GPU_BLENDFACTOR_ZERO;
        };
        case .custom(stated): { return stated; };
    }
    return state;
};

pub const Depth := struct {
    tests: b8 = true;
    writes: b8 = true;
    compare: sdl.SDL_GPUCompareOp = sdl.SDL_GPU_COMPAREOP_LESS;
};

pub const PipelineOptions := struct {
    /// What lists, RenderDoc and messages call it, empty for the two functions' names.
    name: String = "";
    blend: Blend = .alpha;
    /// `.none` for one that takes no part in depth. It still draws into a target that has a depth texture.
    depth: ?Depth = .none;
    cull: sdl.SDL_GPUCullMode = sdl.SDL_GPU_CULLMODE_NONE;
    front: sdl.SDL_GPUFrontFace = sdl.SDL_GPU_FRONTFACE_COUNTER_CLOCKWISE;
    fill: sdl.SDL_GPUFillMode = sdl.SDL_GPU_FILLMODE_FILL;
    primitive: sdl.SDL_GPUPrimitiveType = sdl.SDL_GPU_PRIMITIVETYPE_TRIANGLELIST;
    depth_bias: f32 = 0.0;
    depth_bias_slope: f32 = 0.0;
    /// Without it a triangle in front of the near plane is flattened onto it, which a shadow map wants.
    clips_depth: b8 = false;
    /// Whether the targets after the first are written. Off, what stands in them stays.
    writes_further_targets: b8 = true;
};

/// What of a target a pipeline is made for. SDL refuses a draw whose pipeline and pass differ in any of it, so a draw
/// makes the pipeline for the target it meets.
///
/// A shader and a target need not agree on their number of colors: an output the target has no color for is dropped,
/// and a color the shader has no output for keeps what stands in it. One pair of functions that writes a color and a
/// normal draws into a target of just a color too.
pub const TargetShape := struct {
    colors: list.Fixed(sdl.SDL_GPUTextureFormat, COLOR_TARGETS_MAX) = .{};
    depth: ?sdl.SDL_GPUTextureFormat = .none;
    samples: u32 = 1;
};

pub const TargetShape.(_ == _) := fn(left: *TargetShape, right: *TargetShape) -> b8 {
    if left.samples != right.samples or left.colors.count != right.colors.count {
        return false;
    }
    for index in 0 .. left.colors.count {
        if left.colors[index] != right.colors[index] {
            return false;
        }
    }
    return switch left.depth {
        case .some(format): { if let .some(other) := right.depth { format == other } else { false } };
        case .none: { right.depth is .none };
    };
};

/// SDL's pipeline for one shape of target.
pub const Variant := struct {
    shape: TargetShape = .{};
    /// `.none` without a device, and where SDL refused it.
    raw: ?*mut sdl.SDL_GPUGraphicsPipeline = .none;
    is_refused: b8 = false;
    /// Why.
    failure: Label = .{};
    /// `Device.frames` as SDL was asked for it last.
    asked_at: u64 = 0;
};

pub const PipelineEntry := struct {
    name: Label;
    shaders: *Shaders;
    /// The last key it was asked for with.
    key: u64;
    /// The shaders as its variants were made from them, which a refused patch leaves behind `shaders`.
    made: Shaders;
    options: PipelineOptions;
    vertex: ?*mut sdl.SDL_GPUShader = .none;
    fragment: ?*mut sdl.SDL_GPUShader = .none;
    variants: list.Fixed(Variant, VARIANTS_MAX) = .{};
    /// The variant the next new shape takes the place of once all are used.
    oldest: u64 = 0;
    draws: u64 = 0;
    object: live.Object = .{};
};

pub const ComputePipelineEntry := struct {
    name: Label;
    shader: *ComputeShader;
    key: u64;
    /// The shader as `raw` was made from it.
    made: ComputeShader;
    raw: ?*mut sdl.SDL_GPUComputePipeline = .none;
    dispatches: u64 = 0;
    object: live.Object = .{};
};

/// SDL's enumeration counts in powers of two.
pub const sample_count_raw := fn(samples: u32) -> sdl.SDL_GPUSampleCount {
    return switch samples {
        case 8: { sdl.SDL_GPU_SAMPLECOUNT_8 };
        case 4: { sdl.SDL_GPU_SAMPLECOUNT_4 };
        case 2: { sdl.SDL_GPU_SAMPLECOUNT_2 };
        case _: { sdl.SDL_GPU_SAMPLECOUNT_1 };
    };
};

pub const shader_make := fn(
    device: ?*mut sdl.SDL_GPUDevice,
    stage: *Stage,
    kind: StageKind,
) -> Result(?*mut sdl.SDL_GPUShader, Refused) {
    let mut information := meta.zero(sdl.SDL_GPUShaderCreateInfo);
    let entry := text.c_string(context.temporary, stage.entry) else {
        return .error(.{ operation = .shader_create, reason = "no memory for the entry's name" });
    };
    information.code_size = stage.code.count;
    information.code = .some(stage.code.start);
    information.entrypoint = .some(entry);
    information.format = sdl.SDL_GPU_SHADERFORMAT_SPIRV;
    information.stage = if kind == .vertex { sdl.SDL_GPU_SHADERSTAGE_VERTEX } else { sdl.SDL_GPU_SHADERSTAGE_FRAGMENT };
    information.num_samplers = stage.samplers;
    information.num_storage_textures = stage.storage_textures;
    information.num_storage_buffers = stage.storage_buffers;
    information.num_uniform_buffers = stage.uniform_buffers;
    let table := &mut context.gpu.table;
    return table.shader_create(device, &information);
};

pub const compute_make := fn(
    device: ?*mut sdl.SDL_GPUDevice,
    shader: *ComputeShader,
) -> Result(?*mut sdl.SDL_GPUComputePipeline, Refused) {
    let mut information := meta.zero(sdl.SDL_GPUComputePipelineCreateInfo);
    let entry := text.c_string(context.temporary, shader.stage.entry) else {
        return .error(.{ operation = .compute_pipeline_create, reason = "no memory for the entry's name" });
    };
    information.code_size = shader.stage.code.count;
    information.code = .some(shader.stage.code.start);
    information.entrypoint = .some(entry);
    information.format = sdl.SDL_GPU_SHADERFORMAT_SPIRV;
    information.num_samplers = shader.stage.samplers;
    information.num_readonly_storage_textures = shader.stage.storage_textures;
    information.num_readonly_storage_buffers = shader.stage.storage_buffers;
    information.num_readwrite_storage_textures = shader.written_textures;
    information.num_readwrite_storage_buffers = shader.written_buffers;
    information.num_uniform_buffers = shader.stage.uniform_buffers;
    information.threadcount_x = shader.workgroup[0];
    information.threadcount_y = shader.workgroup[1];
    information.threadcount_z = shader.workgroup[2];
    let table := &mut context.gpu.table;
    return table.compute_pipeline_create(device, &information);
};

/// The entry's pipeline for `shape`, made at its first draw into such a target. A refused one is remembered, so it is
/// logged once, and asked for again at the first draw after `REFUSED_FRAMES` frames. `frame` is `Device.frames`.
pub const PipelineEntry.variant := fn(
    entry: *mut PipelineEntry,
    device: ?*mut sdl.SDL_GPUDevice,
    shape: *TargetShape,
    frame: u64,
) -> *Variant {
    for index in 0 .. entry.variants.count {
        let kept := &mut entry.variants[index];
        if not (&kept.shape == shape) {
            continue;
        }
        if kept.is_refused and frame - kept.asked_at >= REFUSED_FRAMES {
            kept.asked_at = frame;
            if let .value(raw) := entry.variant_make(device, shape) {
                *kept = .{ shape = *shape, raw, asked_at = frame };
                log.info("a pipeline that was refused is made now", .{ pipeline = entry.name.text() });
            }
        }
        return kept;
    }
    let mut made := Variant.{ shape = *shape, asked_at = frame };
    switch entry.variant_make(device, shape) {
        case .value(raw): { made.raw = raw; };
        case .error(refusal): {
            made.is_refused = true;
            made.failure = Label.of(refusal.reason);
            context.live.failed(entry.object, refusal.reason);
            log.error(
                "a pipeline was refused",
                .{ pipeline = entry.name.text(), reason = refusal.reason, samples = shape.samples },
            );
        };
    }
    let place := if entry.variants.push(made) is .value(_) {
        entry.variants.count - 1
    } else {
        let taken := entry.oldest;
        log.warn(
            "a pipeline is drawn into more kinds of target than it stays made for",
            .{ pipeline = entry.name.text(), kinds = VARIANTS_MAX },
        );
        variant_release(device, &entry.variants[taken]);
        entry.variants[taken] = made;
        entry.oldest = (taken + 1) % VARIANTS_MAX;
        taken
    };
    context.live.set(entry.object, 0, entry.variants.count);
    return &entry.variants[place];
};

const variant_release := fn(device: ?*mut sdl.SDL_GPUDevice, variant: *Variant) {
    if let .some(gpu) := device and let .some(raw) := variant.raw {
        sdl.SDL_ReleaseGPUGraphicsPipeline(gpu, raw);
    }
};

const PipelineEntry.variant_make := fn(
    entry: *PipelineEntry,
    device: ?*mut sdl.SDL_GPUDevice,
    shape: *TargetShape,
) -> Result(?*mut sdl.SDL_GPUGraphicsPipeline, Refused) {
    let options := &entry.options;
    let shaders_made := &entry.made;

    let mut attributes: sdl.SDL_GPUVertexAttribute[ATTRIBUTES_MAX] = meta.zero(
        sdl.SDL_GPUVertexAttribute[ATTRIBUTES_MAX],
    );
    for index in 0 .. shaders_made.attributes.count {
        let attribute := &shaders_made.attributes[index];
        attributes[index] = .{
            location = attribute.location,
            buffer_slot = attribute.buffer,
            format = attribute.format,
            offset = attribute.offset,
        };
    }
    let mut buffers := meta.zero(sdl.SDL_GPUVertexBufferDescription[2]);
    buffers[0] = .{
        slot = 0,
        pitch = shaders_made.vertex_pitch,
        input_rate = sdl.SDL_GPU_VERTEXINPUTRATE_VERTEX,
        instance_step_rate = 0,
    };
    buffers[1] = .{
        slot = 1,
        pitch = shaders_made.instance_pitch,
        input_rate = sdl.SDL_GPU_VERTEXINPUTRATE_INSTANCE,
        instance_step_rate = 0,
    };

    let mut targets := meta.zero(sdl.SDL_GPUColorTargetDescription[COLOR_TARGETS_MAX]);
    for index in 0 .. shape.colors.count {
        targets[index].format = shape.colors[index];
        if index == 0 {
            targets[index].blend_state = blend_state(&options.blend);
        } else {
            // Never blended, since half a normal is no normal. A mask that writes nothing keeps what stands there.
            targets[index].blend_state.enable_color_write_mask = not options.writes_further_targets;
        }
        if index >= shaders_made.targets {
            // What a shader does not write would be written undefined.
            targets[index].blend_state.enable_color_write_mask = true;
        }
    }

    let mut information := meta.zero(sdl.SDL_GPUGraphicsPipelineCreateInfo);
    information.vertex_shader = entry.vertex;
    information.fragment_shader = entry.fragment;
    information.primitive_type = options.primitive;
    information.vertex_input_state.vertex_buffer_descriptions = .some(&buffers[0]);
    information.vertex_input_state.num_vertex_buffers = if shaders_made.attributes.count == 0 {
        0
    } else if shaders_made.instance_pitch > 0 {
        2
    } else {
        1
    };
    information.vertex_input_state.vertex_attributes = .some(&attributes[0]);
    information.vertex_input_state.num_vertex_attributes = convert.exact(u32, shaders_made.attributes.count);
    information.rasterizer_state.fill_mode = options.fill;
    information.rasterizer_state.cull_mode = options.cull;
    information.rasterizer_state.front_face = options.front;
    information.rasterizer_state.enable_depth_bias = options.depth_bias != 0.0 or options.depth_bias_slope != 0.0;
    information.rasterizer_state.depth_bias_constant_factor = c_float.(options.depth_bias);
    information.rasterizer_state.depth_bias_slope_factor = c_float.(options.depth_bias_slope);
    information.rasterizer_state.enable_depth_clip = options.clips_depth;
    information.multisample_state.sample_count = sample_count_raw(shape.samples);
    // SDL reads the comparison even with the test off.
    information.depth_stencil_state.compare_op = sdl.SDL_GPU_COMPAREOP_LESS;
    if let .some(depth) := options.depth {
        information.depth_stencil_state.compare_op = depth.compare;
        information.depth_stencil_state.enable_depth_test = depth.tests;
        information.depth_stencil_state.enable_depth_write = depth.writes;
    }
    information.target_info.color_target_descriptions = .some(&targets[0]);
    information.target_info.num_color_targets = convert.exact(u32, shape.colors.count);
    if let .some(format) := shape.depth {
        information.target_info.has_depth_stencil_target = true;
        information.target_info.depth_stencil_format = format;
    }
    let table := &mut context.gpu.table;
    return table.pipeline_create(device, &information);
};

/// The two shaders and every variant, made anew from `entry.shaders`. On a refusal of any of them the entry keeps all
/// it has, R-097.
pub const PipelineEntry.shaders_make := fn(
    entry: *mut PipelineEntry,
    device: ?*mut sdl.SDL_GPUDevice,
) -> Result(void, Refused) {
    let vertex := shader_make(device, &entry.shaders.vertex, .vertex)!;
    let fragment := switch shader_make(device, &entry.shaders.fragment, .fragment) {
        case .value(made): { made };
        case .error(refusal): {
            shader_release(device, vertex);
            return .error(refusal);
        };
    };
    let mut before := *entry;
    entry.vertex = vertex;
    entry.fragment = fragment;
    entry.made = *entry.shaders;
    entry.variants.clear();
    entry.oldest = 0;
    for index in 0 .. before.variants.count {
        let old := &before.variants[index];
        let mut variant := Variant.{ shape = old.shape, asked_at = old.asked_at };
        switch entry.variant_make(device, &old.shape) {
            case .value(raw): { variant.raw = raw; };
            case .error(refusal): {
                if not old.is_refused {
                    entry.raw_release(device);
                    *entry = before;
                    return .error(refusal);
                }
                variant.is_refused = true;
                variant.failure = Label.of(refusal.reason);
            };
        }
        // As many as there were.
        _ = entry.variants.push(variant);
    }
    before.raw_release(device);
    entry.key = entry.shaders.key;
};

const shader_release := fn(device: ?*mut sdl.SDL_GPUDevice, shader: ?*mut sdl.SDL_GPUShader) {
    if let .some(gpu) := device and let .some(raw) := shader {
        sdl.SDL_ReleaseGPUShader(gpu, raw);
    }
};

/// Everything SDL made for the entry. SDL itself waits until no frame uses it.
pub const PipelineEntry.raw_release := fn(entry: *mut PipelineEntry, device: ?*mut sdl.SDL_GPUDevice) {
    for index in 0 .. entry.variants.count {
        variant_release(device, &entry.variants[index]);
    }
    entry.variants.clear();
    entry.oldest = 0;
    shader_release(device, entry.vertex);
    shader_release(device, entry.fragment);
    entry.vertex = .none;
    entry.fragment = .none;
};
