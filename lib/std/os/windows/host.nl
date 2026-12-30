//! What Windows tells of the machine it runs on. `std/platform` is the module over it.
scope host;

const bits := scope "std/bits";
const convert := scope "std/convert";
const math := scope "std/math";
const platform := scope "std/platform";
const processor := scope "std/os/processor";
const start := scope "std/os/windows/start";

const LOCAL_MACHINE: u64 = 0xFFFFFFFF80000002;
/// Takes only a text, terminated.
const REGISTRY_TEXT: u32 = 2;
const VERSION_KEY := "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\0";
const VALUE_BYTES_MAX: u64 = 128;

@c_layout
const MemoryStatus := struct {
    bytes: u32 = 64;
    load: u32 = 0;
    physical_bytes: u64 = 0;
    others: u64[6] = .{};
};

@c_import(.{ library = "kernel32", symbol = "GlobalMemoryStatusEx" })
const memory_status: fn(out: *mut MemoryStatus) -> s32;

@c_import(.{ library = "kernel32", symbol = "GetSystemTimes" })
const system_times: fn(idle: *mut u64, kernel: *mut u64, user: *mut u64) -> s32;

@c_import(.{ library = "kernel32", symbol = "GetCurrentProcess" })
const current_process: fn() -> u64;

@c_import(.{ library = "kernel32", symbol = "GetProcessAffinityMask" })
const affinity_mask: fn(process: u64, process_mask: *mut u64, system_mask: *mut u64) -> s32;

@c_import(.{ library = "kernel32", symbol = "GetComputerNameA" })
const computer_name: fn(name: *mut u8, count: *mut u32) -> s32;

@c_import(.{ library = "advapi32", symbol = "RegGetValueA" })
const registry_value: fn(
    root: u64,
    key: *u8,
    name: *u8,
    flags: u32,
    kind: ?*mut u32,
    value: *mut u8,
    bytes: *mut u32,
) -> s32;

pub const fact := fn(_: *mut platform.Table, asked: platform.Fact, into: Slice(*mut u8)) -> ?u64 {
    return switch asked {
        case .processor: { .some(processor.name(into)) };
        case .distribution: { .some(distribution_name(into)) };
        // The build number of the distribution is the only version a kernel here has.
        case .kernel: { .some(processor.text_write("Windows NT".bytes(), into)) };
        case .name: {
            let mut count := convert.saturate(u32, into.count);
            if computer_name(into.start, &mut count) != 0 { .some(count) } else { .none }
        };
    };
};

pub const measure := fn(table: *mut platform.Table, asked: platform.Measure) -> ?u64 {
    return switch asked {
        case .processor_count: { .some(start.processor_count()) };
        case .processor_idle_count: { processor_idle_count(table.times_started) };
        case .memory_bytes: {
            let mut status: MemoryStatus = .{};
            if memory_status(&mut status) != 0 and status.physical_bytes > 0 {
                .some(status.physical_bytes)
            } else {
                .none
            }
        };
        // DXGI alone knows it, which is a library more for one line of a report.
        case .graphics_memory_bytes: { .none };
    };
};

/// By the registry, since the version calls answer with the version the program's manifest asks for.
const distribution_name := fn(into: Slice(*mut u8)) -> u64 {
    let mut count := registry_read("ProductName\0", into);
    if count == 0 {
        return processor.text_write("Windows".bytes(), into);
    }
    let mut build: u8[VALUE_BYTES_MAX] = .{};
    let build_count := registry_read("CurrentBuild\0", build[..]);
    if build_count > 0 {
        count += processor.text_write(" (build ".bytes(), into[count..]);
        count += processor.text_write(build[..build_count], into[count..]);
        count += processor.text_write(")".bytes(), into[count..]);
    }
    return count;
};

const registry_read := fn(name: String, into: Slice(*mut u8)) -> u64 {
    let mut value: u8[VALUE_BYTES_MAX] = .{};
    let mut count := convert.exact(u32, VALUE_BYTES_MAX);
    let status := registry_value(
        LOCAL_MACHINE,
        VERSION_KEY.start,
        name.start,
        REGISTRY_TEXT,
        .none,
        &mut value[0],
        &mut count,
    );
    if status != 0 or count == 0 {
        return 0;
    }
    // The count takes in the zero at the end.
    return processor.text_write(value[..count - 1], into);
};

/// The time every processor was idle and the whole, since the machine started.
pub const processor_times := fn() -> ?platform.ProcessorTimes {
    let mut idle: u64 = 0;
    let mut kernel: u64 = 0;
    let mut user: u64 = 0;
    if system_times(&mut idle, &mut kernel, &mut user) == 0 {
        return .none;
    }
    // The kernel's time holds the idle time.
    return .some(.{ idle, total = kernel + user });
};

const processor_idle_count := fn(started: platform.ProcessorTimes) -> ?u64 {
    let mut mask: u64 = 0;
    let mut system_mask: u64 = 0;
    if affinity_mask(current_process(), &mut mask, &mut system_mask) == 0 or mask == 0 {
        return .none;
    }
    let mut times := processor_times()?;
    // Right after the start nothing has passed, so the whole time since the machine started answers.
    if started.total > 0 and times.total > started.total {
        times = .{ idle = math.subtract_saturate(times.idle, started.idle), total = times.total - started.total };
    }
    if times.total == 0 {
        return .none;
    }
    let allowed: u64 = bits.count_ones(mask);
    let busy := times.total - math.min(times.idle, times.total);
    // Hundredths of the threads this process may use, rounded up as the count itself is.
    let busy_wide: u128 = busy;
    let load := (busy_wide * allowed * 100 + times.total - 1) / times.total;
    return platform.idle_count(allowed, allowed, convert.exact(u64, load));
};
