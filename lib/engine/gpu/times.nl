//! How long each section of a frame takes on the GPU. SDL has no timestamp queries, but a command buffer has a fence,
//! so while this measures, a frame is submitted section by section and a thread notes when each fence comes. The GPU
//! runs them in order, so a section took from the end of the one before it, or from its own submission where the GPU
//! was idle by then.
scope times;

const convert := scope "std/convert";
const devices := scope "engine/gpu/device";
const error := scope "std/error";
const list := scope "std/list";
const log := scope "std/log";
const sdl := scope "sdl";
const tables := scope "engine/gpu/table";
const thread := scope "std/thread";
const time := scope "std/time";

const .{ Device } := devices;
const .{ Label } := tables;

/// Submissions that may wait for their fence at once. One past it goes out untimed.
const WAITING_MAX: u64 = 64;

/// Distinct names of sections. What comes past it is counted under the last.
pub const SECTIONS_MAX: u64 = 64;

pub const SectionTime := struct {
    name: Label = .{};
    last: time.Duration = .{};
    most: time.Duration = .{};
    total: time.Duration = .{};
    count: u64 = 0;
};

const Pending := struct {
    fence: *mut sdl.SDL_GPUFence;
    section: u32 = 0;
    submitted: time.Duration = .{};
};

const Finished := struct {
    section: u32 = 0;
    submitted: time.Duration = .{};
    done: time.Duration = .{};
    is_lost: b8 = false;
};

/// What the waiting thread shares with the one that draws.
const Lines := struct {
    pending: thread.Channel(Pending);
    finished: thread.Channel(Finished);
    thread: thread.Thread;
};

pub const Times := struct {
    lines: ?Lines = .none;
    sections: list.Fixed(SectionTime, SECTIONS_MAX) = .{};
    /// Sent and not read back.
    waiting: u64 = 0;
    /// Submissions no fence was left for.
    untimed: u64 = 0;
    /// When the GPU finished the last one read.
    previous: time.Duration = .{};
};

pub const Times.is_running := fn(times: *Times) -> b8 {
    return times.lines is .some(_);
};

pub const begin := fn(device: *mut Device) -> Result(void, error.Error) {
    let times := &mut device.times;
    if times.is_running() {
        return;
    }
    with context.allocator = device.memory {
        let pending := thread.Channel(Pending).create(WAITING_MAX, .{ name = "gpu fences" })!;
        defer(.error) pending.destroy();
        let finished := thread.Channel(Finished).create(WAITING_MAX, .{ name = "gpu times" })!;
        defer(.error) finished.destroy();
        let raw := device.raw;
        let waiter := thread.start(
            .{ name = "gpu times", context = context.for_thread(.{}) },
            fn[pending, finished, raw]() {
                fences_wait(pending, finished, raw);
            },
        )!;
        times.sections.clear();
        times.waiting = 0;
        times.untimed = 0;
        times.lines = .some(.{ pending, finished, thread = waiter });
    }
};

/// The waiting thread, until `pending` closes. `finished` has room for everything that can wait, so it never blocks.
const fences_wait := fn(
    pending: thread.Channel(Pending),
    finished: thread.Channel(Finished),
    device: ?*mut sdl.SDL_GPUDevice,
) {
    let table := &mut context.gpu.table;
    let mut is_lost := false;
    while let .some(next) := pending.receive() limit none {
        // On a lost device no fence comes any more.
        if not is_lost and let .error(refusal) := table.fence_wait(device, .some(next.fence)) {
            is_lost = refusal.is_lost;
            // `take` tells of a loss.
            if not is_lost {
                log.warn("a GPU time is wrong, since its fence could not be waited for", .{ reason = refusal.reason });
            }
        }
        if let .some(gpu) := device {
            sdl.SDL_ReleaseGPUFence(gpu, next.fence);
        }
        let done := context.clock.elapsed();
        if finished.send(.{ section = next.section, submitted = next.submitted, done, is_lost }) is .error(_) {
            return;
        }
    }
};

pub const end := fn(device: *mut Device) {
    let times := &mut device.times;
    let .some(lines) := times.lines else {
        return;
    };
    lines.pending.close();
    lines.thread.join();
    take(device);
    lines.finished.close();
    lines.pending.destroy();
    lines.finished.destroy();
    times.lines = .none;
};

/// Submits `commands` as what `section` drew.
pub const submit := fn(
    device: *mut Device,
    commands: ?*mut sdl.SDL_GPUCommandBuffer,
    section: Label,
) -> Result(void, tables.Refused) {
    let times := &mut device.times;
    let submitted := context.clock.elapsed();
    let is_timed := times.is_running() and times.waiting < WAITING_MAX;
    let fence := device.submit(commands, is_timed)!;
    let .some(lines) := times.lines else {
        return;
    };
    let is_followed := if not is_timed {
        false
    } else if let .some(raw) := fence {
        let is_sent := lines.pending.send(.{ fence = raw, section = section_index(times, section), submitted });
        if is_sent is .error(_) and let .some(gpu) := device.raw {
            sdl.SDL_ReleaseGPUFence(gpu, raw);
        }
        is_sent is .value(_)
    } else {
        // Without a device there is nothing to wait for. The simulation is asked on this thread, so that its faults
        // come in the order of the calls and not in that of two threads.
        let waited := device.fence_wait(.none);
        if let .error(refusal) := waited and not device.is_lost {
            log.warn("a GPU time is wrong, since its fence could not be waited for", .{ reason = refusal.reason });
        }
        let done := context.clock.elapsed();
        lines.finished.send(.{ section = section_index(times, section), submitted, done }) is .value(_)
    };
    if is_followed {
        times.waiting += 1;
    } else {
        if times.untimed == 0 {
            log.warn("a submission is not timed, since too many wait for the GPU", .{ section = section.text() });
        }
        times.untimed += 1;
        context.live.set(device.object, devices.UNTIMED, times.untimed);
    }
};

const section_index := fn(times: *mut Times, name: Label) -> u32 {
    for index in 0 .. times.sections.count {
        if times.sections[index].name.text() == name.text() {
            return convert.exact(u32, index);
        }
    }
    if times.sections.push(.{ name }) is .error(_) {
        return convert.exact(u32, SECTIONS_MAX - 1);
    }
    return convert.exact(u32, times.sections.count - 1);
};

/// Takes in what finished since. Each frame begins with it, so what is waited for never piles up.
pub const take := fn(device: *mut Device) {
    let times := &mut device.times;
    let .some(lines) := times.lines else {
        return;
    };
    for _ in 0 .. lines.finished.statistics().queued_count {
        let .some(done) := lines.finished.receive() else {
            break;
        };
        times.waiting -= 1;
        if done.is_lost {
            _ = device.refused(.{ operation = .fence_wait, reason = "a section's fence failed", is_lost = true });
        }
        let started := if done.submitted > times.previous { done.submitted } else { times.previous };
        let took := done.done - started;
        times.previous = done.done;
        let section := &mut times.sections[done.section];
        section.last = took;
        section.most = if took > section.most { took } else { section.most };
        section.total = section.total + took;
        section.count += 1;
    }
};
