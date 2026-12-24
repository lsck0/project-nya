//! A window with a coloured triangle, drawn through SDL's GPU interface by the two shaders below. Escape or closing the
//! window ends it.
scope main;

const gpu := scope "std/gpu";

// ------------------------------------------------------------------------------------------------------------ shaders

/// What the vertex shader gives for one corner. The GPU blends the colours of the corners over the triangle's pixels.
const Corner := struct {
    @gpu.position position: f32x4;
    color: f32x3;
};

/// Runs for each corner. The window reaches from -1 to 1 on both axes, 1 being right and up.
@shader(.vertex)
const triangle_vertex := fn(@gpu.vertex_index corner: u32) -> Corner {
    switch corner {
        case 0 { return Corner.{ position = .{ 0.0, 0.6, 0.0, 1.0 }, color = .{ 1.0, 0.4, 0.6 } }; }
        case 1 { return Corner.{ position = .{ 0.6, -0.6, 0.0, 1.0 }, color = .{ 0.3, 0.8, 1.0 } }; }
        case _ { return Corner.{ position = .{ -0.6, -0.6, 0.0, 1.0 }, color = .{ 1.0, 0.9, 0.4 } }; }
    }
};

/// Runs for each pixel of the triangle.
@shader(.fragment)
const triangle_fragment := fn(corner: Corner) -> @gpu.target(0) f32x4 {
    return .{ corner.color, 1.0 };
};

// ------------------------------------------------------------------------------------------------------------ program

const main := fn() {
    if not SDL_Init(SDL_INIT_VIDEO) {
        error_print();
        return;
    }
    defer { SDL_Quit(); }

    let .some(device) := SDL_CreateGPUDevice(SDL_GPU_SHADERFORMAT_SPIRV, false, .none) else {
        error_print();
        return;
    };
    defer { SDL_DestroyGPUDevice(device); }

    let .some(window) := SDL_CreateWindow("a triangle from nya", 800, 600, SDL_WINDOW_RESIZABLE) else {
        error_print();
        return;
    };
    defer { SDL_DestroyWindow(window); }

    if not SDL_ClaimWindowForGPUDevice(device, window) {
        error_print();
        return;
    }
    defer { SDL_ReleaseWindowFromGPUDevice(device, window); }

    let .some(pipeline) := pipeline_create(device, window) else {
        error_print();
        return;
    };
    defer { SDL_ReleaseGPUGraphicsPipeline(device, pipeline); }

    while events_handle() {
        if not frame_draw(device, window, pipeline) {
            error_print();
            return;
        }
    }
};

/// Prints why the last call of SDL failed.
const error_print := fn() {
    puts(SDL_GetError());
};

/// Handles the waiting events and returns whether the program goes on.
const events_handle := fn() -> b8 {
    let mut event := SDL_Event.{};
    while SDL_PollEvent(&mut event) {
        if event.type == SDL_EVENT_QUIT {
            return false;
        }
        if event.type == SDL_EVENT_KEY_DOWN and event.scancode == SDL_SCANCODE_ESCAPE {
            return false;
        }
    }
    return true;
};

const shader_create := fn(device: *mut SDL_GPUDevice, code: Slice(*u8), entry: *u8, stage: u32) -> ?*mut SDL_GPUShader {
    let info := SDL_GPUShaderCreateInfo.{
        code_size = code.count,
        code = .some(code.start),
        entrypoint = .some(entry),
        format = SDL_GPU_SHADERFORMAT_SPIRV,
        stage = stage,
    };
    return SDL_CreateGPUShader(device, &info);
};

/// Joins the two shaders to what the GPU runs for a triangle in this window.
const pipeline_create := fn(device: *mut SDL_GPUDevice, window: *mut SDL_Window) -> ?*mut SDL_GPUGraphicsPipeline {
    // The pipeline keeps what it needs of the shaders, so they go at the end of this function.
    let .some(vertex) := shader_create(
        device,
        gpu.spirv(triangle_vertex),
        "triangle_vertex",
        SDL_GPU_SHADERSTAGE_VERTEX,
    ) else { return .none; };
    defer { SDL_ReleaseGPUShader(device, vertex); }
    let .some(fragment) := shader_create(
        device,
        gpu.spirv(triangle_fragment),
        "triangle_fragment",
        SDL_GPU_SHADERSTAGE_FRAGMENT,
    ) else { return .none; };
    defer { SDL_ReleaseGPUShader(device, fragment); }

    let target := SDL_GPUColorTargetDescription.{ format = SDL_GetGPUSwapchainTextureFormat(device, window) };
    let info := SDL_GPUGraphicsPipelineCreateInfo.{
        vertex_shader = .some(vertex),
        fragment_shader = .some(fragment),
        target_info = .{ color_target_descriptions = .some(&target), num_color_targets = 1 },
    };
    return SDL_CreateGPUGraphicsPipeline(device, &info);
};

/// Draws the triangle over a dark background and shows it, or returns false where SDL failed.
const frame_draw := fn(
    device: *mut SDL_GPUDevice,
    window: *mut SDL_Window,
    pipeline: *mut SDL_GPUGraphicsPipeline,
) -> b8 {
    let .some(commands) := SDL_AcquireGPUCommandBuffer(device) else { return false; };
    let mut texture: ?*mut SDL_GPUTexture = .none;
    if not SDL_WaitAndAcquireGPUSwapchainTexture(commands, window, &mut texture, .none, .none) {
        SDL_CancelGPUCommandBuffer(commands);
        return false;
    }
    // A minimized window has no texture to draw into.
    if let .some(_) := texture {
        let target := SDL_GPUColorTargetInfo.{
            texture = texture,
            clear_color = .{ r = 0.08, g = 0.07, b = 0.12, a = 1.0 },
            load_op = SDL_GPU_LOADOP_CLEAR,
        };
        let pass := SDL_BeginGPURenderPass(commands, &target, 1, .none);
        SDL_BindGPUGraphicsPipeline(pass, pipeline);
        SDL_DrawGPUPrimitives(pass, 3, 1, 0, 0);
        SDL_EndGPURenderPass(pass);
    }
    return SDL_SubmitGPUCommandBuffer(commands);
};

// ---------------------------------------------------------------------------------------------------------------- SDL
// What the program uses of SDL, by the names of its C headers. A `u32` stands for each enum of C.

const SDL_INIT_VIDEO: u32 = 0x20;
const SDL_WINDOW_RESIZABLE: u64 = 0x20;
const SDL_EVENT_QUIT: u32 = 0x100;
const SDL_EVENT_KEY_DOWN: u32 = 0x300;
const SDL_SCANCODE_ESCAPE: u32 = 41;
const SDL_GPU_SHADERFORMAT_SPIRV: u32 = 2;
const SDL_GPU_SHADERSTAGE_VERTEX: u32 = 0;
const SDL_GPU_SHADERSTAGE_FRAGMENT: u32 = 1;
const SDL_GPU_LOADOP_CLEAR: u32 = 1;

// Only SDL knows what is in these.
const SDL_Window := struct {};
const SDL_GPUDevice := struct {};
const SDL_GPUShader := struct {};
const SDL_GPUGraphicsPipeline := struct {};
const SDL_GPUCommandBuffer := struct {};
const SDL_GPUTexture := struct {};
const SDL_GPURenderPass := struct {};

/// SDL's event, 128 bytes for every kind. The fields are those of a key event, which any other shares up to its time.
const SDL_Event := struct {
    type: u32 = 0;
    reserved: u32 = 0;
    timestamp: u64 = 0;
    windowID: u32 = 0;
    which: u32 = 0;
    scancode: u32 = 0;
    rest: u32[25] = .{};
};

const SDL_FColor := struct {
    r: f32 = 0.0;
    g: f32 = 0.0;
    b: f32 = 0.0;
    a: f32 = 0.0;
};

const SDL_GPUShaderCreateInfo := struct {
    code_size: u64 = 0;
    code: ?*u8 = .none;
    entrypoint: ?*u8 = .none;
    format: u32 = 0;
    stage: u32 = 0;
    num_samplers: u32 = 0;
    num_storage_textures: u32 = 0;
    num_storage_buffers: u32 = 0;
    num_uniform_buffers: u32 = 0;
    props: u32 = 0;
};

const SDL_GPUVertexInputState := struct {
    vertex_buffer_descriptions: ?*u8 = .none;
    num_vertex_buffers: u32 = 0;
    vertex_attributes: ?*u8 = .none;
    num_vertex_attributes: u32 = 0;
};

const SDL_GPURasterizerState := struct {
    fill_mode: u32 = 0;
    cull_mode: u32 = 0;
    front_face: u32 = 0;
    depth_bias_constant_factor: f32 = 0.0;
    depth_bias_clamp: f32 = 0.0;
    depth_bias_slope_factor: f32 = 0.0;
    enable_depth_bias: b8 = false;
    enable_depth_clip: b8 = false;
};

const SDL_GPUMultisampleState := struct {
    sample_count: u32 = 0;
    sample_mask: u32 = 0;
    enable_mask: b8 = false;
    enable_alpha_to_coverage: b8 = false;
};

const SDL_GPUStencilOpState := struct {
    fail_op: u32 = 0;
    pass_op: u32 = 0;
    depth_fail_op: u32 = 0;
    compare_op: u32 = 0;
};

const SDL_GPUDepthStencilState := struct {
    compare_op: u32 = 0;
    back_stencil_state: SDL_GPUStencilOpState = .{};
    front_stencil_state: SDL_GPUStencilOpState = .{};
    compare_mask: u8 = 0;
    write_mask: u8 = 0;
    enable_depth_test: b8 = false;
    enable_depth_write: b8 = false;
    enable_stencil_test: b8 = false;
};

const SDL_GPUColorTargetBlendState := struct {
    src_color_blendfactor: u32 = 0;
    dst_color_blendfactor: u32 = 0;
    color_blend_op: u32 = 0;
    src_alpha_blendfactor: u32 = 0;
    dst_alpha_blendfactor: u32 = 0;
    alpha_blend_op: u32 = 0;
    color_write_mask: u8 = 0;
    enable_blend: b8 = false;
    enable_color_write_mask: b8 = false;
    padding1: u8 = 0;
    padding2: u8 = 0;
};

const SDL_GPUColorTargetDescription := struct {
    format: u32 = 0;
    blend_state: SDL_GPUColorTargetBlendState = .{};
};

const SDL_GPUGraphicsPipelineTargetInfo := struct {
    color_target_descriptions: ?*SDL_GPUColorTargetDescription = .none;
    num_color_targets: u32 = 0;
    depth_stencil_format: u32 = 0;
    has_depth_stencil_target: b8 = false;
};

const SDL_GPUGraphicsPipelineCreateInfo := struct {
    vertex_shader: ?*mut SDL_GPUShader = .none;
    fragment_shader: ?*mut SDL_GPUShader = .none;
    vertex_input_state: SDL_GPUVertexInputState = .{};
    primitive_type: u32 = 0;
    rasterizer_state: SDL_GPURasterizerState = .{};
    multisample_state: SDL_GPUMultisampleState = .{};
    depth_stencil_state: SDL_GPUDepthStencilState = .{};
    target_info: SDL_GPUGraphicsPipelineTargetInfo = .{};
    props: u32 = 0;
};

const SDL_GPUColorTargetInfo := struct {
    texture: ?*mut SDL_GPUTexture = .none;
    mip_level: u32 = 0;
    layer_or_depth_plane: u32 = 0;
    clear_color: SDL_FColor = .{};
    load_op: u32 = 0;
    store_op: u32 = 0;
    resolve_texture: ?*mut SDL_GPUTexture = .none;
    resolve_mip_level: u32 = 0;
    resolve_layer: u32 = 0;
    cycle: b8 = false;
    cycle_resolve_texture: b8 = false;
};

@c_import const puts: fn(text: ?*u8) -> s32;
@c_import(.{ library = "sdl" }) const SDL_Init: fn(flags: u32) -> b8;
@c_import(.{ library = "sdl" }) const SDL_Quit: fn();
@c_import(.{ library = "sdl" }) const SDL_GetError: fn() -> ?*u8;
@c_import(.{ library = "sdl" }) const SDL_PollEvent: fn(event: *mut SDL_Event) -> b8;
@c_import(.{ library = "sdl" })
const SDL_CreateWindow: fn(title: *u8, width: s32, height: s32, flags: u64) -> ?*mut SDL_Window;
@c_import(.{ library = "sdl" }) const SDL_DestroyWindow: fn(window: *mut SDL_Window);
@c_import(.{ library = "sdl" })
const SDL_CreateGPUDevice: fn(shader_formats: u32, debug: b8, driver: ?*u8) -> ?*mut SDL_GPUDevice;
@c_import(.{ library = "sdl" }) const SDL_DestroyGPUDevice: fn(device: *mut SDL_GPUDevice);
@c_import(.{ library = "sdl" })
const SDL_ClaimWindowForGPUDevice: fn(device: *mut SDL_GPUDevice, window: *mut SDL_Window) -> b8;
@c_import(.{ library = "sdl" })
const SDL_ReleaseWindowFromGPUDevice: fn(device: *mut SDL_GPUDevice, window: *mut SDL_Window);
@c_import(.{ library = "sdl" })
const SDL_GetGPUSwapchainTextureFormat: fn(device: *mut SDL_GPUDevice, window: *mut SDL_Window) -> u32;
@c_import(.{ library = "sdl" })
const SDL_CreateGPUShader: fn(device: *mut SDL_GPUDevice, info: *SDL_GPUShaderCreateInfo) -> ?*mut SDL_GPUShader;
@c_import(.{ library = "sdl" })
const SDL_ReleaseGPUShader: fn(device: *mut SDL_GPUDevice, shader: *mut SDL_GPUShader);
@c_import(.{ library = "sdl" })
const SDL_CreateGPUGraphicsPipeline: fn(
    device: *mut SDL_GPUDevice,
    info: *SDL_GPUGraphicsPipelineCreateInfo,
) -> ?*mut SDL_GPUGraphicsPipeline;
@c_import(.{ library = "sdl" })
const SDL_ReleaseGPUGraphicsPipeline: fn(device: *mut SDL_GPUDevice, pipeline: *mut SDL_GPUGraphicsPipeline);
@c_import(.{ library = "sdl" })
const SDL_AcquireGPUCommandBuffer: fn(device: *mut SDL_GPUDevice) -> ?*mut SDL_GPUCommandBuffer;
@c_import(.{ library = "sdl" }) const SDL_CancelGPUCommandBuffer: fn(commands: *mut SDL_GPUCommandBuffer) -> b8;
@c_import(.{ library = "sdl" }) const SDL_SubmitGPUCommandBuffer: fn(commands: *mut SDL_GPUCommandBuffer) -> b8;
@c_import(.{ library = "sdl" })
const SDL_WaitAndAcquireGPUSwapchainTexture: fn(
    commands: *mut SDL_GPUCommandBuffer,
    window: *mut SDL_Window,
    texture: *mut ?*mut SDL_GPUTexture,
    width: ?*mut u32,
    height: ?*mut u32,
) -> b8;
@c_import(.{ library = "sdl" })
const SDL_BeginGPURenderPass: fn(
    commands: *mut SDL_GPUCommandBuffer,
    color_targets: *SDL_GPUColorTargetInfo,
    color_target_count: u32,
    depth_target: ?*u8,
) -> ?*mut SDL_GPURenderPass;
@c_import(.{ library = "sdl" })
const SDL_BindGPUGraphicsPipeline: fn(pass: ?*mut SDL_GPURenderPass, pipeline: *mut SDL_GPUGraphicsPipeline);
@c_import(.{ library = "sdl" })
const SDL_DrawGPUPrimitives: fn(
    pass: ?*mut SDL_GPURenderPass,
    vertices: u32,
    instances: u32,
    first_vertex: u32,
    first_instance: u32,
);
@c_import(.{ library = "sdl" }) const SDL_EndGPURenderPass: fn(pass: ?*mut SDL_GPURenderPass);
