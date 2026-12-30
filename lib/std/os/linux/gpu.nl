//! What the graphics driver counts against this process, from the DRM files of `/proc/self/fdinfo`. `std/process` is the
//! module over it.
scope gpu;

const code := scope "std/os/linux/code";
const file := scope "std/os/linux/file";
const math := scope "std/math";
const meta := scope "std/meta";
const process := scope "std/os/linux/process";
const text := scope "std/text";
const time := scope "std/os/linux/time";

/// How many clients of the driver are followed, one for each device a process opened.
pub const CLIENTS_MAX: u64 = 8;

/// A client's file is about 1 KiB, a line for each engine and each region of memory.
const CLIENT_BYTES_MAX: u64 = 4096;

/// How long a search that found no client counts for: until then a sample answers `NO_DEVICE` without listing
/// `/proc/self/fd` again.
const SEARCH_RETRY_NANOSECONDS: s64 = 5000000000;

const KIBIBYTE: u64 = 1024;

/// The names amdgpu and i915 give one thing, the first of a list winning over the later ones. xe counts its engines in
/// cycles, which is no time, so its clients are not followed.
const MEMORY_KEYS: String[_] = .{ "drm-memory-vram:", "drm-resident-vram:", "drm-resident-local0:" };
const ENGINE_KEYS: String[_] = .{ "drm-engine-gfx:", "drm-engine-render:" };

pub const Client := struct {
    file: s32 = -1;
    id: u64 = 0;
};

pub const Usage := struct {
    memory_bytes: u64 = 0;
    /// How long the graphics engine worked for this process.
    busy_nanoseconds: u64 = 0;
    client_count: u32 = 0;
    /// Moves when other clients are summed than before. Only two samples of one generation have a difference that
    /// means anything.
    generation: u32 = 0;
};

/// The files of this process's clients, kept open so a sample costs one read each.
pub const Monitor := struct {
    clients: Client[CLIENTS_MAX] = .{};
    client_count: u64 = 0;
    generation: u32 = 0;
    /// When the last search for clients found none, which is the answer for a driver that tells nothing, and one that
    /// does not change until a device is opened.
    searched_empty_at: ?s64 = .none;
};

/// Fails with `NO_DEVICE` where no driver tells, as NVIDIA's own or a software device.
pub const Monitor.sample := fn(monitor: *mut Monitor) -> Result(Usage, code.Refused) {
    // Looked for again when a device was closed or opened anew since the last time.
    for attempt in 0 .. 2 {
        if attempt == 1 or monitor.client_count == 0 {
            if attempt == 0 and not monitor.is_search_due() {
                break;
            }
            monitor.clients_find()!;
            monitor.searched_empty_at = if monitor.client_count == 0 { .some(time.monotonic()) } else { .none };
        }
        if monitor.client_count == 0 {
            break;
        }
        if let .some(usage) := monitor.sum() {
            return usage;
        }
    }
    return .error(.refused(code.NO_DEVICE));
};

#resource.Release
pub const Monitor.close := fn(monitor: *mut Monitor) {
    for index in 0 .. monitor.client_count {
        file.close(monitor.clients[index].file);
    }
    monitor.client_count = 0;
};

/// Whether a search is due: there was none that found nothing, or it was `SEARCH_RETRY_NANOSECONDS` ago.
const Monitor.is_search_due := fn(monitor: *Monitor) -> b8 {
    let .some(searched) := monitor.searched_empty_at else {
        return true;
    };
    return time.monotonic() - searched >= SEARCH_RETRY_NANOSECONDS;
};

/// `.none` when a kept file ended or tells of another client now.
const Monitor.sum := fn(monitor: *Monitor) -> ?Usage {
    let mut sum: Usage = .{ generation = monitor.generation };
    for index in 0 .. monitor.client_count {
        let client := monitor.clients[index];
        let .some((id, usage)) := client_read(client.file) else {
            return .none;
        };
        if id != client.id {
            return .none;
        }
        sum.memory_bytes = math.add_saturate(sum.memory_bytes, usage.memory_bytes);
        sum.busy_nanoseconds = math.add_saturate(sum.busy_nanoseconds, usage.busy_nanoseconds);
        sum.client_count += 1;
    }
    return .some(sum);
};

const Monitor.clients_find := fn(monitor: *mut Monitor) -> Result(void, code.Refused) {
    monitor.close();
    monitor.generation += 1;
    let mut listing := file.Listing.open("/proc/self/fd")!;
    defer listing.close();
    let mut room := meta.unwritten(file.PathRoom);
    while monitor.client_count < CLIENTS_MAX limit none {
        let .some(name) := listing.next()! else {
            break;
        };
        // The system names each by its number.
        let .value(number) := text.from_utf8(name) else {
            continue;
        };
        // One look at the link rules out every file that is no graphics device before its own file is read.
        let .value(target) := file.link_read_room(f"/proc/self/fd/{number}", &mut room) else {
            continue;
        };
        if not text.starts_with(target, "/dev/dri/".bytes()) {
            continue;
        }
        let .value(opened) := file.open(f"/proc/self/fdinfo/{number}", file.READ, 0) else {
            continue;
        };
        if let .some((id, _)) := client_read(opened) {
            if not monitor.follows(id) {
                monitor.clients[monitor.client_count] = .{ file = opened, id };
                monitor.client_count += 1;
                continue;
            }
        }
        file.close(opened);
    }
};

const Monitor.follows := fn(monitor: *Monitor, id: u64) -> b8 {
    for index in 0 .. monitor.client_count {
        if monitor.clients[index].id == id {
            return true;
        }
    }
    return false;
};

const client_read := fn(opened: s32) -> ?(u64, Usage) {
    let mut room := meta.unwritten(ClientRoom);
    let bytes := client_room_whole(&mut room);
    let .value(count) := client_bytes_read(opened, bytes) else {
        return .none;
    };
    return client_parse(bytes[..count]);
};

/// Room for one client's file that is not filled before it is read into.
const ClientRoom := meta.storage(u8, CLIENT_BYTES_MAX);

const client_room_whole := fn(room: *mut ClientRoom) -> Slice(*mut u8) {
    return .{ meta.storage_start(room), count = CLIENT_BYTES_MAX };
};

/// Fills `into` from the start of the file, less at its end, and leaves where the file stands alone: one call of the
/// system for each read, where a seek back to the start would be one more.
const client_bytes_read := fn(opened: s32, into: Slice(*mut u8)) -> Result(u64, code.Refused) {
    let mut filled: u64 = 0;
    // `/proc` gives a page at a time at most, so one read is not always the whole.
    while filled < into.count limit none {
        switch file.read_at(opened, into[filled..], filled) {
            case .value(count): {
                if count == 0 {
                    break;
                }
                filled += count;
            };
            case .error(.refused(number)): {
                if number != code.INTERRUPTED {
                    return .error(.refused(number));
                }
            };
        }
    }
    return filled;
};

/// One client's id and usage from the text of its file, whatever machine it was read on. `.none` when it is no client's
/// or names no engine time: that client cannot be measured, which is not the same as never busy.
pub const client_parse := fn(information: Slice(*u8)) -> ?(u64, Usage) {
    if process.field_find(information, "drm-driver:") is .none {
        return .none;
    }
    let .some(id) := process.field_number(information, "drm-client-id:") else {
        return .none;
    };
    for index in 0 .. ENGINE_KEYS.count {
        if let .some(busy) := process.field_number(information, ENGINE_KEYS[index]) {
            return .some(
                (id, .{ memory_bytes = memory_parse(information), busy_nanoseconds = busy, client_count = 1 }),
            );
        }
    }
    return .none;
};

const memory_parse := fn(information: Slice(*u8)) -> u64 {
    for index in 0 .. MEMORY_KEYS.count {
        let .some(position) := process.field_find(information, MEMORY_KEYS[index]) else {
            continue;
        };
        if let .some((value, end)) := process.number_read(information, position) {
            let unit := information[process.spaces_skip(information, end)..];
            let factor := if text.starts_with(unit, "K".bytes()) {
                KIBIBYTE
            } else if text.starts_with(unit, "M".bytes()) {
                KIBIBYTE * KIBIBYTE
            } else {
                1
            };
            return math.multiply_saturate(value, factor);
        }
    }
    return 0;
};
