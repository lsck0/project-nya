//! A window with a coloured triangle, drawn through SDL's GPU interface by the two shaders below. Escape or closing the
//! window ends it.
scope main;

const gpu := scope "std/gpu";
const meta := scope "std/meta";
const sdl := scope "sdl";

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
    if not sdl.SDL_Init(sdl.SDL_INIT_VIDEO) {
        error_print();
        return;
    }
    defer sdl.SDL_Quit();

    let .some(device) := sdl.SDL_CreateGPUDevice(sdl.SDL_GPU_SHADERFORMAT_SPIRV, false, .none) else {
        error_print();
        return;
    };
    defer sdl.SDL_DestroyGPUDevice(device);

    let .some(window) := sdl.SDL_CreateWindow("a triangle from nya", 800, 600, sdl.SDL_WINDOW_RESIZABLE) else {
        error_print();
        return;
    };
    defer sdl.SDL_DestroyWindow(window);

    if not sdl.SDL_ClaimWindowForGPUDevice(device, window) {
        error_print();
        return;
    }
    defer sdl.SDL_ReleaseWindowFromGPUDevice(device, window);

    let .some(pipeline) := pipeline_create(device, window) else {
        error_print();
        return;
    };
    defer sdl.SDL_ReleaseGPUGraphicsPipeline(device, pipeline);

    while events_handle() {
        if not frame_draw(device, window, pipeline) {
            error_print();
            return;
        }
    }
};

/// Has SDL write why its last call failed to the standard error.
const error_print := fn() {
    sdl.SDL_Log("%s", sdl.SDL_GetError());
};

/// Handles the waiting events and returns whether the program goes on.
const events_handle := fn() -> b8 {
    let mut event := meta.zero(sdl.SDL_Event);
    while sdl.SDL_PollEvent(&mut event) {
        // An event is a union of C, whose kinds all begin with the type. The rest is read as the kind it says.
        switch meta.c_union_read(sdl.SDL_QuitEvent, event).type {
            case .SDL_EVENT_QUIT { return false; }
            case .SDL_EVENT_KEY_DOWN {
                if meta.c_union_read(sdl.SDL_KeyboardEvent, event).scancode == .SDL_SCANCODE_ESCAPE {
                    return false;
                }
            }
            case _ {}
        }
    }
    return true;
};

const shader_create := fn(
    device: *mut sdl.SDL_GPUDevice,
    code: Slice(*u8),
    entry: *u8,
    stage: sdl.SDL_GPUShaderStage,
) -> ?*mut sdl.SDL_GPUShader {
    let info := sdl.SDL_GPUShaderCreateInfo.{
        code_size = code.count,
        code = .some(code.start),
        entrypoint = .some(entry),
        format = sdl.SDL_GPU_SHADERFORMAT_SPIRV,
        stage = stage,
    };
    return sdl.SDL_CreateGPUShader(device, &info);
};

/// Joins the two shaders to what the GPU runs for a triangle in this window.
const pipeline_create := fn(
    device: *mut sdl.SDL_GPUDevice,
    window: *mut sdl.SDL_Window,
) -> ?*mut sdl.SDL_GPUGraphicsPipeline {
    // The pipeline keeps what it needs of the shaders, so they go at the end of this function.
    let .some(vertex) := shader_create(
        device,
        gpu.spirv(triangle_vertex),
        "triangle_vertex",
        .SDL_GPU_SHADERSTAGE_VERTEX,
    ) else { return .none; };
    defer sdl.SDL_ReleaseGPUShader(device, vertex);
    let .some(fragment) := shader_create(
        device,
        gpu.spirv(triangle_fragment),
        "triangle_fragment",
        .SDL_GPU_SHADERSTAGE_FRAGMENT,
    ) else { return .none; };
    defer sdl.SDL_ReleaseGPUShader(device, fragment);

    let target := sdl.SDL_GPUColorTargetDescription.{ format = sdl.SDL_GetGPUSwapchainTextureFormat(device, window) };
    let info := sdl.SDL_GPUGraphicsPipelineCreateInfo.{
        vertex_shader = .some(vertex),
        fragment_shader = .some(fragment),
        target_info = .{ color_target_descriptions = .some(&target), num_color_targets = 1 },
    };
    return sdl.SDL_CreateGPUGraphicsPipeline(device, &info);
};

/// Draws the triangle over a dark background and shows it, or returns false where SDL failed.
const frame_draw := fn(
    device: *mut sdl.SDL_GPUDevice,
    window: *mut sdl.SDL_Window,
    pipeline: *mut sdl.SDL_GPUGraphicsPipeline,
) -> b8 {
    let .some(commands) := sdl.SDL_AcquireGPUCommandBuffer(device) else { return false; };
    let mut texture: ?*mut sdl.SDL_GPUTexture = .none;
    if not sdl.SDL_WaitAndAcquireGPUSwapchainTexture(commands, window, &mut texture, .none, .none) {
        sdl.SDL_CancelGPUCommandBuffer(commands);
        return false;
    }
    // A minimized window has no texture to draw into.
    if let .some(_) := texture {
        let target := sdl.SDL_GPUColorTargetInfo.{
            texture = texture,
            clear_color = .{ r = 0.08, g = 0.07, b = 0.12, a = 1.0 },
            load_op = .SDL_GPU_LOADOP_CLEAR,
        };
        let pass := sdl.SDL_BeginGPURenderPass(commands, &target, 1, .none);
        sdl.SDL_BindGPUGraphicsPipeline(pass, pipeline);
        sdl.SDL_DrawGPUPrimitives(pass, 3, 1, 0, 0);
        sdl.SDL_EndGPURenderPass(pass);
    }
    return sdl.SDL_SubmitGPUCommandBuffer(commands);
};
