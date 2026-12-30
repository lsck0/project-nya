//! A window with a rainbow triangle, drawn through SDL's GPU interface by the two shaders below. The window's icon is
//! part of the executable. Escape or closing the window ends it.
scope main;

const error := scope "std/error";
const file := scope "std/file";
const gpu := scope "std/gpu";
const io := scope "std/io";
const meta := scope "std/meta";
const process := scope "std/process";
const sdl := scope "sdl";
const text := scope "std/text";

/// Read when the program is compiled, so the executable needs no file beside it. The path starts at this file.
const ICON_BYTES := file.embed("../../assets/icons/nya.png");

// ------------------------------------------------------------------------------------------------------------ shaders

/// What the vertex shader gives for one corner. The GPU blends the colours of the corners over the triangle's pixels,
/// which makes the rainbow.
const Corner := struct {
    @gpu.position position: f32x4;
    color: f32x3;
};

/// Runs for each corner. The window reaches from -1 to 1 on both axes, 1 being right and up.
@shader(.vertex)
const triangle_vertex := fn(@gpu.vertex_index corner: u32) -> Corner {
    switch corner {
        case 0: { return Corner.{ position = .{ 0.0, 0.6, 0.0, 1.0 }, color = .{ 1.0, 0.0, 0.0 } }; };
        case 1: { return Corner.{ position = .{ 0.6, -0.6, 0.0, 1.0 }, color = .{ 0.0, 0.0, 1.0 } }; };
        case _: { return Corner.{ position = .{ -0.6, -0.6, 0.0, 1.0 }, color = .{ 0.0, 1.0, 0.0 } }; };
    }
};

/// Runs for each pixel of the triangle.
@shader(.fragment)
const triangle_fragment := fn(corner: Corner) -> @gpu.target(0) f32x4 {
    return .{ corner.color, 1.0 };
};

// ------------------------------------------------------------------------------------------------------------ program

const main := fn() -> Result(process.Exit, error.Error) {
    check(sdl.SDL_Init(sdl.SDL_INIT_VIDEO))!;
    defer sdl.SDL_Quit();

    let device := found(sdl.SDL_CreateGPUDevice(sdl.SDL_GPU_SHADERFORMAT_SPIRV, false, .none))!;
    defer sdl.SDL_DestroyGPUDevice(device);

    let window := found(sdl.SDL_CreateWindow("hello from nya", 800, 600, sdl.SDL_WINDOW_RESIZABLE))!;
    defer sdl.SDL_DestroyWindow(window);
    icon_set(window);

    check(sdl.SDL_ClaimWindowForGPUDevice(device, window))!;
    defer sdl.SDL_ReleaseWindowFromGPUDevice(device, window);

    let pipeline := found(pipeline_create(device, window))!;
    defer sdl.SDL_ReleaseGPUGraphicsPipeline(device, pipeline);

    while events_handle() limit none {
        frame_draw(device, window, pipeline)!;
    }
    return process.Exit.(0);
};

/// Turns the `false` of a call of SDL that failed into an error with SDL's reason.
const check := fn(succeeded: b8, site: meta.Location = meta.caller()) -> Result(void, error.Error) {
    if not succeeded {
        return .error(sdl_error(site));
    }
};

/// The value a call of SDL gave, or an error with SDL's reason where it gave none.
const found := fn(option: ?$T, site: meta.Location = meta.caller()) -> Result(T, error.Error) {
    let .some(value) := option else { return .error(sdl_error(site)); };
    return value;
};

/// Why the last call of SDL failed. The error names `site` as the place it comes from.
const sdl_error := fn(site: meta.Location = meta.caller()) -> error.Error {
    let .some(message) := sdl.SDL_GetError() else { return error.create(.sdl_failed, "SDL gave no reason", site); };
    return error.create(.sdl_failed, text.from_c(message).or("SDL gave a reason that is not UTF-8"), site);
};

/// Gives the window the embedded icon. Without one the program goes on: a picture that does not load is reported, and a
/// desktop that knows no icon of a window is not.
const icon_set := fn(window: *mut sdl.SDL_Window) {
    let stream := sdl.SDL_IOFromConstMem(ICON_BYTES.start, ICON_BYTES.count);
    // `true` has SDL close the stream, also where it reads no picture from it.
    let .some(icon) := sdl.SDL_LoadPNG_IO(stream, true) else {
        io.eprintln(sdl_error().message);
        return;
    };
    // The window keeps a copy.
    defer sdl.SDL_DestroySurface(icon);
    sdl.SDL_SetWindowIcon(window, icon);
};

/// Handles the waiting events and returns whether the program goes on.
const events_handle := fn() -> b8 {
    let mut event := meta.zero(sdl.SDL_Event);
    while sdl.SDL_PollEvent(&mut event) limit none {
        // An event is a union of C, whose kinds all begin with the type. The rest is read as the kind it says.
        switch meta.c_union_read(sdl.SDL_QuitEvent, event).type {
            case .SDL_EVENT_QUIT: { return false; };
            case .SDL_EVENT_KEY_DOWN: {
                if meta.c_union_read(sdl.SDL_KeyboardEvent, event).scancode == .SDL_SCANCODE_ESCAPE {
                    return false;
                }
            };
            case _: {};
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
        code = code.start,
        entrypoint = entry,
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
    let vertex := shader_create(device, gpu.spirv(triangle_vertex), "triangle_vertex", .SDL_GPU_SHADERSTAGE_VERTEX)?;
    defer sdl.SDL_ReleaseGPUShader(device, vertex);
    let fragment := shader_create(
        device,
        gpu.spirv(triangle_fragment),
        "triangle_fragment",
        .SDL_GPU_SHADERSTAGE_FRAGMENT,
    )?;
    defer sdl.SDL_ReleaseGPUShader(device, fragment);

    let target := sdl.SDL_GPUColorTargetDescription.{ format = sdl.SDL_GetGPUSwapchainTextureFormat(device, window) };
    let info := sdl.SDL_GPUGraphicsPipelineCreateInfo.{
        vertex_shader = vertex,
        fragment_shader = fragment,
        target_info = .{ color_target_descriptions = &target, num_color_targets = 1 },
    };
    return sdl.SDL_CreateGPUGraphicsPipeline(device, &info);
};

/// Draws the triangle over a dark background and shows it.
const frame_draw := fn(
    device: *mut sdl.SDL_GPUDevice,
    window: *mut sdl.SDL_Window,
    pipeline: *mut sdl.SDL_GPUGraphicsPipeline,
) -> Result(void, error.Error) {
    let commands := found(sdl.SDL_AcquireGPUCommandBuffer(device))!;
    let mut texture: ?*mut sdl.SDL_GPUTexture = .none;
    if not sdl.SDL_WaitAndAcquireGPUSwapchainTexture(commands, window, &mut texture, .none, .none) {
        // Read before the next call of SDL, which may fail with a reason of its own.
        let failure := sdl_error();
        sdl.SDL_CancelGPUCommandBuffer(commands);
        return .error(failure);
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
    check(sdl.SDL_SubmitGPUCommandBuffer(commands))!;
};
