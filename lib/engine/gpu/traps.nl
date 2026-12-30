//! Where compute shaders say that they trapped, R-091. Each dispatch of a shader that can trap gets a small buffer of
//! the device's. Those that wait for a dispatch are zeroed together in one copy pass, each is copied after its
//! dispatch to where the program can read it, and read once the fence of its frame came: a trap in it ends the program
//! as one in its own code does.
scope traps;

const convert := scope "std/convert";
const devices := scope "engine/gpu/device";
const graphics := scope "std/gpu";
const log := scope "std/log";
const meta := scope "std/meta";
const pipelines := scope "engine/gpu/pipeline";
const screens := scope "engine/gpu/screen";
const sdl := scope "sdl";
const tables := scope "engine/gpu/table";

const .{ Device } := devices;
const .{ Error, Label } := tables;

/// The buffer a shader reports in, and the one the program reads it from.
pub const Place := struct {
    buffer: ?*mut sdl.SDL_GPUBuffer = .none;
    download: ?*mut sdl.SDL_GPUTransferBuffer = .none;
};

/// A dispatch whose shader is not known to have run through yet.
pub const Report := struct {
    place: Place;
    read: pipelines.TrapRead;
    pipeline: Label;
    /// Who asked for the dispatch.
    site: meta.Location;
    /// Whose open frame it stands in, until that is submitted.
    screen: *mut screens.Screen;
    /// The submission whose fence it waits for, 0 for none yet.
    submission: u64 = 0;
};

pub const Submission := struct {
    number: u64;
    fence: *mut sdl.SDL_GPUFence;
};

/// `TRAP_SIZE` as SDL counts bytes.
const REPORT_BYTES: u32 = convert.exact(u32, graphics.TRAP_SIZE);
const EMPTY: u8[graphics.TRAP_SIZE] = .{};

/// A zeroed place for one dispatch in the screen's open frame. No pass may be open. Places wait zeroed, so that the
/// dispatches of a frame share one copy pass for it.
pub const open := fn(
    device: *mut Device,
    screen: *mut screens.Screen,
    commands: ?*mut sdl.SDL_GPUCommandBuffer,
    pipeline: Label,
    read: pipelines.TrapRead,
    site: meta.Location,
) -> Result(Place, Error) {
    let place := if let .some(ready) := device.trap_ready.pop() { ready } else { place_ready(device, commands)! };
    if let .error(full) := device.trap_reports.push(.{ place, read, pipeline, site, screen }) {
        // Nothing was written to it, so it is zero still.
        if device.trap_ready.push(place) is .error(_) {
            place_release(device, place);
        }
        return .error(full);
    }
    return .value(place);
};

/// Zeroes every place that was given back, and one made new where there is none, in one copy pass, and returns one of
/// them. The others wait in `trap_ready` for the dispatches that follow.
const place_ready := fn(device: *mut Device, commands: ?*mut sdl.SDL_GPUCommandBuffer) -> Result(Place, Error) {
    if device.trap_places.items.count == 0 {
        let made := place_create(device)!;
        if let .error(full) := device.trap_places.push(made) {
            place_release(device, made);
            return .error(full);
        }
    }
    zero_places(device, commands)!;
    for index in 0 .. device.trap_places.items.count {
        let place := device.trap_places[index];
        if device.trap_ready.push(place) is .error(_) {
            place_release(device, place);
        }
    }
    device.trap_places.clear();
    let .some(ready) := device.trap_ready.pop() else {
        return .error(.{ operation = .buffer_create, reason = "no memory to hold a place for traps" });
    };
    return .value(ready);
};

/// Zeroes the places that were given back, all in one copy pass over one upload of zeros.
const zero_places := fn(device: *mut Device, commands: ?*mut sdl.SDL_GPUCommandBuffer) -> Result(void, Error) {
    let staged := device.stage(EMPTY[..])!;
    let .some(raw) := commands else {
        return;
    };
    let .some(pass) := sdl.SDL_BeginGPUCopyPass(raw) else {
        return .error(device.refused(tables.refused(.pass_begin)));
    };
    let source: sdl.SDL_GPUTransferBufferLocation = .{ transfer_buffer = staged.transfer, offset = staged.offset };
    for index in 0 .. device.trap_places.items.count {
        let destination: sdl.SDL_GPUBufferRegion = .{
            buffer = device.trap_places[index].buffer,
            offset = 0,
            size = REPORT_BYTES,
        };
        sdl.SDL_UploadToGPUBuffer(pass, &source, &destination, false);
    }
    sdl.SDL_EndGPUCopyPass(pass);
};

const place_create := fn(device: *mut Device) -> Result(Place, Error) {
    let table := &mut context.gpu.table;
    let mut buffer_information := meta.zero(sdl.SDL_GPUBufferCreateInfo);
    buffer_information.usage = sdl.SDL_GPU_BUFFERUSAGE_COMPUTE_STORAGE_WRITE;
    buffer_information.size = REPORT_BYTES;
    let buffer := table.buffer_create(device.raw, &buffer_information)!;
    let mut download_information := meta.zero(sdl.SDL_GPUTransferBufferCreateInfo);
    download_information.usage = sdl.SDL_GPU_TRANSFERBUFFERUSAGE_DOWNLOAD;
    download_information.size = REPORT_BYTES;
    return switch table.transfer_create(device.raw, &download_information) {
        case .value(download): {
            device.numbers.transfer_bytes += if download is .some(_) { REPORT_BYTES } else { 0 };
            .value(.{ buffer, download })
        };
        case .error(refusal): {
            place_release(device, .{ buffer });
            .error(refusal)
        };
    };
};

const place_keep := fn(device: *mut Device, place: Place) {
    if device.trap_places.push(place) is .error(_) {
        place_release(device, place);
    }
};

const place_release := fn(device: *mut Device, place: Place) {
    let .some(gpu) := device.raw else {
        return;
    };
    if let .some(buffer) := place.buffer {
        sdl.SDL_ReleaseGPUBuffer(gpu, buffer);
    }
    if let .some(download) := place.download {
        sdl.SDL_ReleaseGPUTransferBuffer(gpu, download);
        device.numbers.transfer_bytes -= REPORT_BYTES;
    }
};

/// Takes back the report `open` made last, whose place nothing was written to: read later, it would tell of a trap that
/// never was.
pub const withdraw := fn(device: *mut Device) {
    if let .some(report) := device.trap_reports.pop() {
        place_keep(device, report.place);
    }
};

/// After the dispatch that was opened last, and its pass: what the shader wrote goes where the program can read it.
pub const collect := fn(device: *mut Device, commands: *mut sdl.SDL_GPUCommandBuffer, place: Place) {
    let .some(pass) := sdl.SDL_BeginGPUCopyPass(commands) else {
        let refusal := device.refused(tables.refused(.pass_begin));
        if not device.is_lost {
            log.error(
                "what a compute shader reports is not copied, so its traps are not seen",
                .{ reason = refusal.reason },
            );
        }
        withdraw(device);
        return;
    };
    let source: sdl.SDL_GPUBufferRegion = .{ buffer = place.buffer, offset = 0, size = REPORT_BYTES };
    let destination: sdl.SDL_GPUTransferBufferLocation = .{ transfer_buffer = place.download, offset = 0 };
    sdl.SDL_DownloadFromGPUBuffer(pass, &source, &destination);
    sdl.SDL_EndGPUCopyPass(pass);
};

/// Whether the screen's open frame needs a fence.
pub const is_awaited := fn(device: *Device, screen: *screens.Screen) -> b8 {
    for report in &device.trap_reports {
        if report.submission == 0 and meta.same(report.screen, screen) {
            return true;
        }
    }
    return false;
};

/// The screen's frame was submitted with `fence`, which is released here. `.none` where nothing will come: there is no
/// device, or the frame was refused or thrown away.
pub const submitted := fn(device: *mut Device, screen: *screens.Screen, fence: ?*mut sdl.SDL_GPUFence) {
    let mut number: u64 = 0;
    if let .some(raw) := fence {
        device.trap_submission += 1;
        number = device.trap_submission;
        if device.trap_submissions.push(.{ number, fence = raw }) is .error(_) {
            log.error("no memory to wait for what a compute shader reports, so its traps are not seen", .{});
            if let .some(gpu) := device.raw {
                sdl.SDL_ReleaseGPUFence(gpu, raw);
            }
            number = 0;
        }
    }
    let mut index: u64 = 0;
    while index < device.trap_reports.items.count limit none {
        let report := &mut device.trap_reports[index];
        if report.submission != 0 or not meta.same(report.screen, screen) {
            index += 1;
        } else if number != 0 {
            report.submission = number;
            index += 1;
        } else {
            place_keep(device, report.place);
            _ = device.trap_reports.remove_swap(index);
        }
    }
};

/// Reads the reports whose fence came. Each frame begins with it.
pub const take := fn(device: *mut Device) {
    let .some(gpu) := device.raw else {
        return;
    };
    // On a lost device no fence comes, and `close` gives everything back.
    while not device.is_lost and device.trap_submissions.items.count > 0 limit none {
        // The GPU finishes them in order.
        let first := device.trap_submissions[0];
        if not sdl.SDL_QueryGPUFence(gpu, first.fence) {
            return;
        }
        _ = device.trap_submissions.remove(0);
        sdl.SDL_ReleaseGPUFence(gpu, first.fence);
        reports_read(device, first.number);
    }
};

const reports_read := fn(device: *mut Device, submission: u64) {
    let mut index: u64 = 0;
    while index < device.trap_reports.items.count limit none {
        let report := device.trap_reports[index];
        if report.submission != submission {
            index += 1;
            continue;
        }
        _ = device.trap_reports.remove_swap(index);
        let found := report_read(device, &report);
        place_keep(device, report.place);
        if let .some(trapped) := found {
            log.error(
                "a compute shader trapped",
                .{
                    pipeline = report.pipeline.text(),
                    kind = f"{trapped.kind}",
                    shader = f"{trapped.site}",
                    invocation = trapped.lane,
                    count = trapped.count,
                    dispatch = f"{report.site}",
                },
            );
            // As a trap in the program's own code, which it is.
            meta.trap(
                trapped.kind,
                f"{trapped.message}: the compute shader {report.pipeline.text()} at {trapped.site}, "
                    ++ f"invocation {trapped.lane}, "
                    ++ f"dispatched at {report.site}",
            );
        }
    }
};

const report_read := fn(device: *mut Device, report: *Report) -> ?graphics.Trap {
    let table := &mut context.gpu.table;
    let mapped := switch table.transfer_map(device.raw, report.place.download, false) {
        case .value(start): { start };
        case .error(refusal): {
            log.error(
                "what a compute shader reports cannot be read",
                .{ pipeline = report.pipeline.text(), reason = refusal.reason },
            );
            return .none;
        };
    };
    let .some(start) := mapped else {
        return .none;
    };
    defer {
        if let .some(gpu) := device.raw and let .some(download) := report.place.download {
            sdl.SDL_UnmapGPUTransferBuffer(gpu, download);
        }
    }
    let read := report.read;
    return read(.{ start, count = REPORT_BYTES });
};

/// For the end of the device, which came to rest or is lost.
pub const close := fn(device: *mut Device) {
    take(device);
    if let .some(gpu) := device.raw {
        for submission in &device.trap_submissions {
            sdl.SDL_ReleaseGPUFence(gpu, submission.fence);
        }
    }
    device.trap_submissions.clear();
    for report in &device.trap_reports {
        place_release(device, report.place);
    }
    device.trap_reports.clear();
    for place in &device.trap_places {
        place_release(device, *place);
    }
    device.trap_places.clear();
    for place in &device.trap_ready {
        place_release(device, *place);
    }
    device.trap_ready.clear();
};
