//! What the device asks of the machine, R-224: `context.gpu.table`, one function for each step that can fail, wait or
//! answer. Recording a command into a pass does none of the three, so it is no entry here: `engine/gpu` records
//! straight into SDL where there is a pass, and only counts where there is none.
//!
//! A program starts with SDL's own functions. `headless` answers without a window or a device, and `simulated` answers
//! the same way but fails as its seed says:
//!
//! ```nya
//! let mut simulation := gpu.Simulation.create(7, .{ .{ kind = .device_lost, weight = 5 } });
//! with context.gpu = .{ table = gpu.simulated(&mut simulation) } {
//!     game_run()!;
//! }
//! ```
scope table;

const arena := scope "std/arena";
const convert := scope "std/convert";
const devices := scope "engine/gpu/device";
const log := scope "std/log";
const meta := scope "std/meta";
const random := scope "std/random";
const screens := scope "engine/gpu/screen";
const sdl := scope "sdl";
const text := scope "std/text";

pub const Operation := enum u8 {
    device_open;
    window_claim;
    window_change;
    texture_create;
    buffer_create;
    transfer_create;
    sampler_create;
    shader_create;
    pipeline_create;
    compute_pipeline_create;
    commands_acquire;
    swapchain_acquire;
    pass_begin;
    submit;
    fence_wait;
    idle_wait;
    transfer_map;
    image_decode;
    image_write;
    text_shape;
};

/// How many frames go by before SDL is asked again for what it refused, since a passing want of memory refuses too.
pub const REFUSED_FRAMES: u64 = 120;

/// The bytes a `Label` holds.
pub const LABEL_BYTES_MAX: u64 = 63;

/// A name kept by value, for what outlives the words it was made of: a texture's name, a section of the frame. A longer
/// one is cut at a character.
pub const Label := struct {
    /// One byte past what a label may hold, which is the zero that `Label.of` ends it with for C.
    words: text.Fixed(LABEL_BYTES_MAX + 1) = .{};
};

pub const Label.of := fn(name: String) -> Label {
    let mut label: Label = .{};
    label.words.set(text.truncate(name, LABEL_BYTES_MAX));
    label.words.bytes[label.words.count] = 0;
    return label;
};

pub const Label.text := fn(label: *Label) -> String {
    return label.words.view();
};

/// The words of a label made by `Label.of`, as C reads them, ended by a zero. They hold until the label is made again.
pub const Label.c_text := fn(label: *Label) -> *u8 {
    return &label.words.bytes[0];
};

/// SDL said no, in its own words. `reason` lies in `context.temporary`.
pub const Refused := struct {
    operation: Operation;
    reason: String;
    /// The device is gone, and nothing made on it works any more. Any call that waits for the GPU or gives it work can
    /// be the first to say so.
    is_lost: b8 = false;
};

pub const Error := union {
    @implicit refused: Refused;
    @implicit memory: arena.OutOfMemory;
};

/// The answer to `swapchain_acquire`: `is_visible` is false for a minimized window, which has nothing to draw into.
pub const Swapchain := struct {
    texture: ?*mut sdl.SDL_GPUTexture = .none;
    width: u32 = 0;
    height: u32 = 0;
    is_visible: b8 = false;
};

pub const DeviceRequest := struct {
    validates: b8;
    prefers_low_power: b8;
    frames_in_flight: u32;
};

/// The answer to `window_claim`: what the window's textures are made of.
pub const Claim := struct {
    format: sdl.SDL_GPUTextureFormat;
    composition: sdl.SDL_GPUSwapchainComposition;
    present: sdl.SDL_GPUPresentMode;
};

/// `context.gpu`: the functions of `Table` and the one device a program has, which `Device.open` puts here.
#context.Field.{ name = "gpu" }
pub const Gpu := struct {
    table: Table = .{};
    device: ?*mut devices.Device = .none;
    /// What `engine/app` opens the device and each window's screen with. Set them before `app.run`;
    /// `Screen.options_set` changes a screen that is open.
    options: devices.DeviceOptions = .{};
    screen: screens.ScreenOptions = .{};
};

/// Every pointer SDL gives back is optional, since a headless table has none to give: `.none` is no failure.
@synchronizes
pub const Table := struct {
    device_open: fn(
        table: *mut Table,
        request: DeviceRequest,
    ) -> Result(?*mut sdl.SDL_GPUDevice, Refused) = sdl_device_open;
    /// Once a window: SDL counts the claims, and a window goes back only after as many releases.
    window_claim: fn(
        table: *mut Table,
        device: ?*mut sdl.SDL_GPUDevice,
        window: ?*mut sdl.SDL_Window,
        wanted: Claim,
    ) -> Result(Claim, Refused) = sdl_window_claim;
    /// Another output for a window that is claimed. SDL makes the window's textures anew, so no frame may hold one.
    window_change: fn(
        table: *mut Table,
        device: ?*mut sdl.SDL_GPUDevice,
        window: ?*mut sdl.SDL_Window,
        wanted: Claim,
    ) -> Result(Claim, Refused) = sdl_window_change;
    texture_create: fn(
        table: *mut Table,
        device: ?*mut sdl.SDL_GPUDevice,
        information: *sdl.SDL_GPUTextureCreateInfo,
    ) -> Result(?*mut sdl.SDL_GPUTexture, Refused) = sdl_texture_create;
    buffer_create: fn(
        table: *mut Table,
        device: ?*mut sdl.SDL_GPUDevice,
        information: *sdl.SDL_GPUBufferCreateInfo,
    ) -> Result(?*mut sdl.SDL_GPUBuffer, Refused) = sdl_buffer_create;
    transfer_create: fn(
        table: *mut Table,
        device: ?*mut sdl.SDL_GPUDevice,
        information: *sdl.SDL_GPUTransferBufferCreateInfo,
    ) -> Result(?*mut sdl.SDL_GPUTransferBuffer, Refused) = sdl_transfer_create;
    sampler_create: fn(
        table: *mut Table,
        device: ?*mut sdl.SDL_GPUDevice,
        information: *sdl.SDL_GPUSamplerCreateInfo,
    ) -> Result(?*mut sdl.SDL_GPUSampler, Refused) = sdl_sampler_create;
    shader_create: fn(
        table: *mut Table,
        device: ?*mut sdl.SDL_GPUDevice,
        information: *sdl.SDL_GPUShaderCreateInfo,
    ) -> Result(?*mut sdl.SDL_GPUShader, Refused) = sdl_shader_create;
    pipeline_create: fn(
        table: *mut Table,
        device: ?*mut sdl.SDL_GPUDevice,
        information: *sdl.SDL_GPUGraphicsPipelineCreateInfo,
    ) -> Result(?*mut sdl.SDL_GPUGraphicsPipeline, Refused) = sdl_pipeline_create;
    compute_pipeline_create: fn(
        table: *mut Table,
        device: ?*mut sdl.SDL_GPUDevice,
        information: *sdl.SDL_GPUComputePipelineCreateInfo,
    ) -> Result(?*mut sdl.SDL_GPUComputePipeline, Refused) = sdl_compute_pipeline_create;
    commands_acquire: fn(
        table: *mut Table,
        device: ?*mut sdl.SDL_GPUDevice,
    ) -> Result(?*mut sdl.SDL_GPUCommandBuffer, Refused) = sdl_commands_acquire;
    /// Waits until the window takes another frame.
    swapchain_acquire: fn(
        table: *mut Table,
        commands: ?*mut sdl.SDL_GPUCommandBuffer,
        window: ?*mut sdl.SDL_Window,
    ) -> Result(Swapchain, Refused) = sdl_swapchain_acquire;
    /// `fenced` asks for a fence, which the caller releases.
    submit: fn(
        table: *mut Table,
        commands: ?*mut sdl.SDL_GPUCommandBuffer,
        fenced: b8,
    ) -> Result(?*mut sdl.SDL_GPUFence, Refused) = sdl_submit;
    fence_wait: fn(
        table: *mut Table,
        device: ?*mut sdl.SDL_GPUDevice,
        fence: ?*mut sdl.SDL_GPUFence,
    ) -> Result(void, Refused) = sdl_fence_wait;
    idle_wait: fn(table: *mut Table, device: ?*mut sdl.SDL_GPUDevice) -> Result(void, Refused) = sdl_idle_wait;
    /// `.none` where there is no device: nothing reads what would be written.
    transfer_map: fn(
        table: *mut Table,
        device: ?*mut sdl.SDL_GPUDevice,
        transfer: ?*mut sdl.SDL_GPUTransferBuffer,
        cycles: b8,
    ) -> Result(?*mut u8, Refused) = sdl_transfer_map;
    simulation: ?*mut Simulation = .none;
};

/// What SDL said last on this thread, for whoever calls SDL itself.
pub const refused := fn(operation: Operation) -> Refused {
    let .some(said) := sdl.SDL_GetError() else {
        return .{ operation, reason = "SDL gave no reason", is_lost = false };
    };
    let reason := switch text.from_c(said) {
        case .value(words): { words.copy(context.temporary).or("no memory for SDL's reason") };
        case .error(_): { "SDL's reason is not UTF-8" };
    };
    // SDL has no other way to tell a lost device than Vulkan's name for it in the words.
    return .{ operation, reason, is_lost = text.contains(reason, "VK_ERROR_DEVICE_LOST") };
};

/// `value` as a `T`, for a number that a file, a font, SDL or the program's data brings. `what` names it in the reason.
pub const number := fn(T: type, value: $S, operation: Operation, what: String) -> Result(T, Refused) {
    let .some(taken) := convert.checked(T, value) else {
        return .error(.{ operation, reason = f"{what} is {value}, which is out of range" });
    };
    return .value(taken);
};

const answer := fn(pointer: ?*mut $T, operation: Operation) -> Result(?*mut T, Refused) {
    return if pointer is .some(_) { .value(pointer) } else { .error(refused(operation)) };
};

// SDL.

const sdl_device_open := fn(_: *mut Table, request: DeviceRequest) -> Result(?*mut sdl.SDL_GPUDevice, Refused) {
    let properties := sdl.SDL_CreateProperties();
    defer sdl.SDL_DestroyProperties(properties);
    // SPIR-V alone, so SDL can only choose Vulkan. Whoever offers another form here says in `refused` how the driver
    // that takes it words a lost device.
    _ = sdl.SDL_SetBooleanProperty(properties, sdl.SDL_PROP_GPU_DEVICE_CREATE_SHADERS_SPIRV_BOOLEAN, true);
    _ = sdl.SDL_SetBooleanProperty(properties, sdl.SDL_PROP_GPU_DEVICE_CREATE_DEBUGMODE_BOOLEAN, request.validates);
    _ = sdl.SDL_SetBooleanProperty(
        properties,
        sdl.SDL_PROP_GPU_DEVICE_CREATE_PREFERLOWPOWER_BOOLEAN,
        request.prefers_low_power,
    );
    let .some(device) := sdl.SDL_CreateGPUDeviceWithProperties(properties) else {
        return .error(refused(.device_open));
    };
    if not sdl.SDL_SetGPUAllowedFramesInFlight(device, request.frames_in_flight) {
        log.warn(
            "SDL kept its own number of frames in flight",
            .{ wanted = request.frames_in_flight, reason = refused(.device_open).reason },
        );
    }
    return .value(.some(device));
};

const sdl_window_claim := fn(
    table: *mut Table,
    device: ?*mut sdl.SDL_GPUDevice,
    window: ?*mut sdl.SDL_Window,
    wanted: Claim,
) -> Result(Claim, Refused) {
    let .some(gpu) := device else {
        return .value(wanted);
    };
    let .some(shown) := window else {
        return .value(wanted);
    };
    if not sdl.SDL_ClaimWindowForGPUDevice(gpu, shown) {
        return .error(refused(.window_claim));
    }
    let changed := sdl_window_change(table, device, window, wanted);
    if changed is .error(_) {
        sdl.SDL_ReleaseWindowFromGPUDevice(gpu, shown);
    }
    return changed;
};

const sdl_window_change := fn(
    _: *mut Table,
    device: ?*mut sdl.SDL_GPUDevice,
    window: ?*mut sdl.SDL_Window,
    wanted: Claim,
) -> Result(Claim, Refused) {
    let .some(gpu) := device else {
        return .value(wanted);
    };
    let .some(shown) := window else {
        return .value(wanted);
    };
    let mut taken := wanted;
    if not sdl.SDL_WindowSupportsGPUSwapchainComposition(gpu, shown, taken.composition) {
        taken.composition = sdl.SDL_GPU_SWAPCHAINCOMPOSITION_SDR;
    }
    if not sdl.SDL_WindowSupportsGPUPresentMode(gpu, shown, taken.present) {
        log.warn("the window does not support the present mode, so it takes vertical sync", .{});
        taken.present = sdl.SDL_GPU_PRESENTMODE_VSYNC;
    }
    if not sdl.SDL_SetGPUSwapchainParameters(gpu, shown, taken.composition, taken.present) {
        return .error(refused(.window_change));
    }
    taken.format = sdl.SDL_GetGPUSwapchainTextureFormat(gpu, shown);
    return .value(taken);
};

const sdl_texture_create := fn(
    _: *mut Table,
    device: ?*mut sdl.SDL_GPUDevice,
    information: *sdl.SDL_GPUTextureCreateInfo,
) -> Result(?*mut sdl.SDL_GPUTexture, Refused) {
    let .some(gpu) := device else {
        return .value(.none);
    };
    return answer(sdl.SDL_CreateGPUTexture(gpu, information), .texture_create);
};

const sdl_buffer_create := fn(
    _: *mut Table,
    device: ?*mut sdl.SDL_GPUDevice,
    information: *sdl.SDL_GPUBufferCreateInfo,
) -> Result(?*mut sdl.SDL_GPUBuffer, Refused) {
    let .some(gpu) := device else {
        return .value(.none);
    };
    return answer(sdl.SDL_CreateGPUBuffer(gpu, information), .buffer_create);
};

const sdl_transfer_create := fn(
    _: *mut Table,
    device: ?*mut sdl.SDL_GPUDevice,
    information: *sdl.SDL_GPUTransferBufferCreateInfo,
) -> Result(?*mut sdl.SDL_GPUTransferBuffer, Refused) {
    let .some(gpu) := device else {
        return .value(.none);
    };
    return answer(sdl.SDL_CreateGPUTransferBuffer(gpu, information), .transfer_create);
};

const sdl_sampler_create := fn(
    _: *mut Table,
    device: ?*mut sdl.SDL_GPUDevice,
    information: *sdl.SDL_GPUSamplerCreateInfo,
) -> Result(?*mut sdl.SDL_GPUSampler, Refused) {
    let .some(gpu) := device else {
        return .value(.none);
    };
    return answer(sdl.SDL_CreateGPUSampler(gpu, information), .sampler_create);
};

const sdl_shader_create := fn(
    _: *mut Table,
    device: ?*mut sdl.SDL_GPUDevice,
    information: *sdl.SDL_GPUShaderCreateInfo,
) -> Result(?*mut sdl.SDL_GPUShader, Refused) {
    let .some(gpu) := device else {
        return .value(.none);
    };
    return answer(sdl.SDL_CreateGPUShader(gpu, information), .shader_create);
};

const sdl_pipeline_create := fn(
    _: *mut Table,
    device: ?*mut sdl.SDL_GPUDevice,
    information: *sdl.SDL_GPUGraphicsPipelineCreateInfo,
) -> Result(?*mut sdl.SDL_GPUGraphicsPipeline, Refused) {
    let .some(gpu) := device else {
        return .value(.none);
    };
    return answer(sdl.SDL_CreateGPUGraphicsPipeline(gpu, information), .pipeline_create);
};

const sdl_compute_pipeline_create := fn(
    _: *mut Table,
    device: ?*mut sdl.SDL_GPUDevice,
    information: *sdl.SDL_GPUComputePipelineCreateInfo,
) -> Result(?*mut sdl.SDL_GPUComputePipeline, Refused) {
    let .some(gpu) := device else {
        return .value(.none);
    };
    return answer(sdl.SDL_CreateGPUComputePipeline(gpu, information), .compute_pipeline_create);
};

const sdl_commands_acquire := fn(
    _: *mut Table,
    device: ?*mut sdl.SDL_GPUDevice,
) -> Result(?*mut sdl.SDL_GPUCommandBuffer, Refused) {
    let .some(gpu) := device else {
        return .value(.none);
    };
    return answer(sdl.SDL_AcquireGPUCommandBuffer(gpu), .commands_acquire);
};

const sdl_swapchain_acquire := fn(
    _: *mut Table,
    commands: ?*mut sdl.SDL_GPUCommandBuffer,
    window: ?*mut sdl.SDL_Window,
) -> Result(Swapchain, Refused) {
    let .some(buffer) := commands else {
        return .value(.{});
    };
    let .some(shown) := window else {
        return .value(.{});
    };
    let mut taken: Swapchain = .{};
    if not sdl.SDL_WaitAndAcquireGPUSwapchainTexture(
        buffer,
        shown,
        &mut taken.texture,
        &mut taken.width,
        &mut taken.height,
    ) {
        return .error(refused(.swapchain_acquire));
    }
    taken.is_visible = taken.texture is .some(_);
    return .value(taken);
};

const sdl_submit := fn(
    _: *mut Table,
    commands: ?*mut sdl.SDL_GPUCommandBuffer,
    fenced: b8,
) -> Result(?*mut sdl.SDL_GPUFence, Refused) {
    let .some(buffer) := commands else {
        return .value(.none);
    };
    if fenced {
        return answer(sdl.SDL_SubmitGPUCommandBufferAndAcquireFence(buffer), .submit);
    }
    return if sdl.SDL_SubmitGPUCommandBuffer(buffer) { .value(.none) } else { .error(refused(.submit)) };
};

const sdl_fence_wait := fn(
    _: *mut Table,
    device: ?*mut sdl.SDL_GPUDevice,
    fence: ?*mut sdl.SDL_GPUFence,
) -> Result(void, Refused) {
    let .some(gpu) := device else {
        return;
    };
    let .some(waited) := fence else {
        return;
    };
    if not sdl.SDL_WaitForGPUFences(gpu, true, &waited, 1) {
        return .error(refused(.fence_wait));
    }
};

const sdl_idle_wait := fn(_: *mut Table, device: ?*mut sdl.SDL_GPUDevice) -> Result(void, Refused) {
    let .some(gpu) := device else {
        return;
    };
    if not sdl.SDL_WaitForGPUIdle(gpu) {
        return .error(refused(.idle_wait));
    }
};

const sdl_transfer_map := fn(
    _: *mut Table,
    device: ?*mut sdl.SDL_GPUDevice,
    transfer: ?*mut sdl.SDL_GPUTransferBuffer,
    cycles: b8,
) -> Result(?*mut u8, Refused) {
    let .some(gpu) := device else {
        return .value(.none);
    };
    let .some(mapped) := transfer else {
        return .value(.none);
    };
    return answer(sdl.SDL_MapGPUTransferBuffer(gpu, mapped, cycles), .transfer_map);
};

// Headless and simulated.

/// No window and no device: every raw pointer is `.none`, and everything is still counted, sized and checked. SDL's own
/// functions already answer `.none` for no device, so only opening one and showing a frame differ.
pub const headless := fn() -> Table {
    return .{ device_open = headless_device_open, swapchain_acquire = headless_swapchain_acquire };
};

const headless_device_open := fn(_: *mut Table, _: DeviceRequest) -> Result(?*mut sdl.SDL_GPUDevice, Refused) {
    return .value(.none);
};

/// Visible and of no size, which the screen reads as the size its options name.
const headless_swapchain_acquire := fn(
    _: *mut Table,
    _: ?*mut sdl.SDL_GPUCommandBuffer,
    _: ?*mut sdl.SDL_Window,
) -> Result(Swapchain, Refused) {
    return .value(.{ is_visible = true });
};

pub const FaultKind := enum u8 {
    device_refused;
    window_refused;
    /// A texture, buffer, transfer buffer or sampler is not made.
    memory_full;
    shader_refused;
    pipeline_refused;
    /// From this call on, everything that waits for the GPU or gives it work says that the device is lost.
    device_lost;
    commands_refused;
    window_minimized;
    /// The window gives no texture this frame and says it failed.
    swapchain_failed;
    submit_failed;
    fence_failed;
    map_failed;
};

/// `weight` of a thousand calls that could fail this way do.
pub const Fault := struct {
    kind: FaultKind;
    weight: u32;
    /// Only in this call, `.none` for every one that can fail so.
    at: ?Operation = .none;
};

const WEIGHT_WHOLE: u32 = 1000;

/// The state of a simulated device. Equal seeds and equal calls fail at equal places, so only the thread that draws may
/// ask it.
pub const Simulation := struct {
    generator: random.Generator;
    faults: Slice(*Fault);
    is_lost: b8 = false;
    /// How often each fault struck.
    struck: u32[FAULT_KINDS] = .{};
};

const FAULT_KINDS: u64 = meta.values(FaultKind).count;

pub const Simulation.create := fn(seed: u64, faults: Slice(*Fault)) -> Simulation {
    return .{ generator = random.create(.{ seed, name = "gpu" }), faults };
};

const strikes := fn(table: *mut Table, kind: FaultKind, operation: Operation) -> b8 {
    let .some(simulation) := table.simulation else {
        return false;
    };
    for fault in simulation.faults {
        let is_here := if let .some(place) := fault.at { place == operation } else { true };
        if fault.kind == kind and is_here and simulation.generator.below(WEIGHT_WHOLE) < fault.weight {
            simulation.struck[meta.enum_value(kind)] += 1;
            log.debug("simulated GPU fault", .{ kind = f"{kind}", operation = f"{operation}" });
            return true;
        }
    }
    return false;
};

const simulated_refusal := fn(operation: Operation) -> Refused {
    return .{ operation, reason = "simulated fault" };
};

/// Whether the device is lost at this call, or was before it.
const loses := fn(table: *mut Table, operation: Operation) -> b8 {
    let .some(simulation) := table.simulation else {
        return false;
    };
    simulation.is_lost = simulation.is_lost or strikes(table, .device_lost, operation);
    return simulation.is_lost;
};

const simulated_loss := fn(operation: Operation) -> Refused {
    return .{ operation, reason = "simulated loss of the device", is_lost = true };
};

/// Headless, and failing as `simulation` says. It outlives the block that uses the table.
pub const simulated := fn(simulation: *mut Simulation) -> Table {
    return .{
        device_open = simulated_device_open,
        window_claim = simulated_window_claim,
        window_change = simulated_window_change,
        texture_create = simulated_texture_create,
        buffer_create = simulated_buffer_create,
        transfer_create = simulated_transfer_create,
        sampler_create = simulated_sampler_create,
        shader_create = simulated_shader_create,
        pipeline_create = simulated_pipeline_create,
        compute_pipeline_create = simulated_compute_pipeline_create,
        commands_acquire = simulated_commands_acquire,
        swapchain_acquire = simulated_swapchain_acquire,
        submit = simulated_submit,
        fence_wait = simulated_fence_wait,
        idle_wait = simulated_idle_wait,
        transfer_map = simulated_transfer_map,
        simulation = .some(simulation),
    };
};

const simulated_device_open := fn(table: *mut Table, _: DeviceRequest) -> Result(?*mut sdl.SDL_GPUDevice, Refused) {
    if strikes(table, .device_refused, .device_open) {
        return .error(simulated_refusal(.device_open));
    }
    if let .some(simulation) := table.simulation {
        simulation.is_lost = false;
    }
    return .value(.none);
};

const simulated_window_claim := fn(
    table: *mut Table,
    _: ?*mut sdl.SDL_GPUDevice,
    _: ?*mut sdl.SDL_Window,
    wanted: Claim,
) -> Result(Claim, Refused) {
    return if strikes(table, .window_refused, .window_claim) {
        .error(simulated_refusal(.window_claim))
    } else {
        .value(wanted)
    };
};

const simulated_window_change := fn(
    table: *mut Table,
    _: ?*mut sdl.SDL_GPUDevice,
    _: ?*mut sdl.SDL_Window,
    wanted: Claim,
) -> Result(Claim, Refused) {
    return if strikes(table, .window_refused, .window_change) {
        .error(simulated_refusal(.window_change))
    } else {
        .value(wanted)
    };
};

const simulated_texture_create := fn(
    table: *mut Table,
    _: ?*mut sdl.SDL_GPUDevice,
    _: *sdl.SDL_GPUTextureCreateInfo,
) -> Result(?*mut sdl.SDL_GPUTexture, Refused) {
    return if strikes(table, .memory_full, .texture_create) { .error(
        simulated_refusal(.texture_create),
    ) } else { .value(.none) };
};

const simulated_buffer_create := fn(
    table: *mut Table,
    _: ?*mut sdl.SDL_GPUDevice,
    _: *sdl.SDL_GPUBufferCreateInfo,
) -> Result(?*mut sdl.SDL_GPUBuffer, Refused) {
    return if strikes(table, .memory_full, .buffer_create) { .error(simulated_refusal(.buffer_create)) } else { .value(
        .none,
    ) };
};

const simulated_transfer_create := fn(
    table: *mut Table,
    _: ?*mut sdl.SDL_GPUDevice,
    _: *sdl.SDL_GPUTransferBufferCreateInfo,
) -> Result(?*mut sdl.SDL_GPUTransferBuffer, Refused) {
    return if strikes(table, .memory_full, .transfer_create) { .error(
        simulated_refusal(.transfer_create),
    ) } else { .value(.none) };
};

const simulated_sampler_create := fn(
    table: *mut Table,
    _: ?*mut sdl.SDL_GPUDevice,
    _: *sdl.SDL_GPUSamplerCreateInfo,
) -> Result(?*mut sdl.SDL_GPUSampler, Refused) {
    return if strikes(table, .memory_full, .sampler_create) { .error(
        simulated_refusal(.sampler_create),
    ) } else { .value(.none) };
};

const simulated_shader_create := fn(
    table: *mut Table,
    _: ?*mut sdl.SDL_GPUDevice,
    _: *sdl.SDL_GPUShaderCreateInfo,
) -> Result(?*mut sdl.SDL_GPUShader, Refused) {
    return if strikes(table, .shader_refused, .shader_create) { .error(
        simulated_refusal(.shader_create),
    ) } else { .value(.none) };
};

const simulated_pipeline_create := fn(
    table: *mut Table,
    _: ?*mut sdl.SDL_GPUDevice,
    _: *sdl.SDL_GPUGraphicsPipelineCreateInfo,
) -> Result(?*mut sdl.SDL_GPUGraphicsPipeline, Refused) {
    return if strikes(table, .pipeline_refused, .pipeline_create) {
        .error(simulated_refusal(.pipeline_create))
    } else {
        .value(.none)
    };
};

const simulated_compute_pipeline_create := fn(
    table: *mut Table,
    _: ?*mut sdl.SDL_GPUDevice,
    _: *sdl.SDL_GPUComputePipelineCreateInfo,
) -> Result(?*mut sdl.SDL_GPUComputePipeline, Refused) {
    return if strikes(table, .pipeline_refused, .compute_pipeline_create) {
        .error(simulated_refusal(.compute_pipeline_create))
    } else {
        .value(.none)
    };
};

const simulated_commands_acquire := fn(
    table: *mut Table,
    _: ?*mut sdl.SDL_GPUDevice,
) -> Result(?*mut sdl.SDL_GPUCommandBuffer, Refused) {
    return if strikes(table, .commands_refused, .commands_acquire) {
        .error(simulated_refusal(.commands_acquire))
    } else {
        .value(.none)
    };
};

const simulated_swapchain_acquire := fn(
    table: *mut Table,
    _: ?*mut sdl.SDL_GPUCommandBuffer,
    _: ?*mut sdl.SDL_Window,
) -> Result(Swapchain, Refused) {
    if loses(table, .swapchain_acquire) {
        return .error(simulated_loss(.swapchain_acquire));
    }
    if strikes(table, .swapchain_failed, .swapchain_acquire) {
        return .error(simulated_refusal(.swapchain_acquire));
    }
    return .value(.{ is_visible = not strikes(table, .window_minimized, .swapchain_acquire) });
};

const simulated_submit := fn(
    table: *mut Table,
    _: ?*mut sdl.SDL_GPUCommandBuffer,
    _: b8,
) -> Result(?*mut sdl.SDL_GPUFence, Refused) {
    if loses(table, .submit) {
        return .error(simulated_loss(.submit));
    }
    return if strikes(table, .submit_failed, .submit) { .error(simulated_refusal(.submit)) } else { .value(.none) };
};

const simulated_fence_wait := fn(
    table: *mut Table,
    _: ?*mut sdl.SDL_GPUDevice,
    _: ?*mut sdl.SDL_GPUFence,
) -> Result(void, Refused) {
    if loses(table, .fence_wait) {
        return .error(simulated_loss(.fence_wait));
    }
    if strikes(table, .fence_failed, .fence_wait) {
        return .error(simulated_refusal(.fence_wait));
    }
};

const simulated_idle_wait := fn(table: *mut Table, _: ?*mut sdl.SDL_GPUDevice) -> Result(void, Refused) {
    if loses(table, .idle_wait) {
        return .error(simulated_loss(.idle_wait));
    }
};

const simulated_transfer_map := fn(
    table: *mut Table,
    _: ?*mut sdl.SDL_GPUDevice,
    _: ?*mut sdl.SDL_GPUTransferBuffer,
    _: b8,
) -> Result(?*mut u8, Refused) {
    return if strikes(table, .map_failed, .transfer_map) { .error(simulated_refusal(.transfer_map)) } else { .value(
        .none,
    ) };
};
