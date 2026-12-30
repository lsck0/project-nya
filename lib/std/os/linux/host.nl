//! What Linux and Android tell of the machine they run on. `std/platform` is the module over it.
scope host;

const bits := scope "std/bits";
const build := scope "std/build";
const convert := scope "std/convert";
const file := scope "std/os/linux/file";
const math := scope "std/math";
const meta := scope "std/meta";
const platform := scope "std/platform";
const process := scope "std/os/linux/process";
const processor := scope "std/os/processor";
const slice := scope "std/slice";
const text := scope "std/text";

/// Only `amdgpu` keeps this file. A card built into the processor is often the first, so every one is asked.
const CARDS_MAX: u64 = 8;

/// 1024 processors, the most the kernel is built for by default.
const AFFINITY_WORDS: u64 = 16;

const FILE_BYTES_MAX: u64 = 4096;

/// `sysconf` numbers, which bionic counts anew.
const PAGE_BYTES: s32 = if build.target.os == .android { 0x27 } else { 30 };
const PAGE_COUNT: s32 = if build.target.os == .android { 0x62 } else { 85 };

/// Room for a value of Android's property list, its terminator included.
const PROPERTY_BYTES_MAX: u64 = 92;

const NEWLINE: u8 = 10;
const QUOTE: u8 = 34;
const POINT: u8 = 46;
const DIGIT_FIRST: u8 = 48;
const DIGIT_LAST: u8 = 57;

const KERNEL_FIELD_BYTES: u64 = 65;

@c_layout
const KernelNames := struct {
    system: u8[KERNEL_FIELD_BYTES] = .{};
    node: u8[KERNEL_FIELD_BYTES] = .{};
    release: u8[KERNEL_FIELD_BYTES] = .{};
    version: u8[KERNEL_FIELD_BYTES] = .{};
    machine: u8[KERNEL_FIELD_BYTES] = .{};
    domain: u8[KERNEL_FIELD_BYTES] = .{};
};

@c_import(.{ library = "c" })
const uname: fn(names: *mut KernelNames) -> s32;

@c_import(.{ library = "c" })
const gethostname: fn(name: *mut u8, count: u64) -> s32;

@c_import(.{ library = "c" })
const sysconf: fn(name: s32) -> s64;

@c_import(.{ library = "c" })
const sched_getaffinity: fn(process: s32, bytes: u64, mask: *mut u64) -> s32;

@c_import(.{ library = "c", symbol = "__system_property_get" })
const property_get: fn(name: *u8, value: *mut u8) -> s32;

pub const fact := fn(_: *mut platform.Table, asked: platform.Fact, into: Slice(*mut u8)) -> ?u64 {
    return switch asked {
        case .processor: { .some(processor_name(into)) };
        case .distribution: { .some(distribution_name(into)) };
        case .kernel: { kernel_name(into) };
        case .name: { host_name(into) };
    };
};

pub const measure := fn(_: *mut platform.Table, asked: platform.Measure) -> ?u64 {
    return switch asked {
        case .processor_count: { .some(process.processor_count()) };
        case .processor_idle_count: { processor_idle_count() };
        case .memory_bytes: { memory_bytes() };
        case .graphics_memory_bytes: { graphics_memory_bytes() };
    };
};

const processor_name := fn(into: Slice(*mut u8)) -> u64 {
    if build.target.os == .android {
        // Names the chip since Android 12; an older system leaves it empty.
        let count := property_read("ro.soc.model\0", into);
        if count > 0 {
            return count;
        }
    }
    return processor.name(into);
};

const property_read := fn(name: String, into: Slice(*mut u8)) -> u64 {
    let mut value: u8[PROPERTY_BYTES_MAX] = .{};
    property_get(name.start, &mut value[0]);
    return processor.text_write(until_zero(value[..]), into);
};

const until_zero := fn(bytes: Slice(*u8)) -> Slice(*u8) {
    let zero: u8 = 0;
    return bytes[..text.find(bytes, slice.of_one(&zero)).or(bytes.count)];
};

/// `PRETTY_NAME`, the one field of the file every distribution sets and a person recognises.
const distribution_name := fn(into: Slice(*mut u8)) -> u64 {
    if build.target.os == .android {
        let mut count := processor.text_write("Android ".bytes(), into);
        count += property_read("ro.build.version.release\0", into[count..]);
        count += processor.text_write(" (".bytes(), into[count..]);
        count += property_read("ro.product.model\0", into[count..]);
        return count + processor.text_write(")".bytes(), into[count..]);
    }
    let mut room := meta.unwritten(meta.storage(u8, FILE_BYTES_MAX));
    let bytes: Slice(*mut u8) = .{ meta.storage_start(&mut room), count = FILE_BYTES_MAX };
    let read := bytes[..file_read("/etc/os-release", bytes)];
    if let .some(position) := process.field_find(read, "PRETTY_NAME=") {
        // The format asks for quotes and not every file has them.
        let start := if position < read.count and read[position] == QUOTE { position + 1 } else { position };
        let mut end := start;
        while end < read.count and read[end] != NEWLINE and read[end] != QUOTE limit iterations read.count {
            end += 1;
        }
        if end > start {
            return processor.text_write(read[start .. end], into);
        }
    }
    return processor.text_write("Linux".bytes(), into);
};

/// The release and not the version, which is the banner of the build and its date.
const kernel_name := fn(into: Slice(*mut u8)) -> ?u64 {
    let mut names: KernelNames = .{};
    if uname(&mut names) != 0 {
        return .none;
    }
    let mut count := processor.text_write(until_zero(names.system[..]), into);
    count += processor.text_write(" ".bytes(), into[count..]);
    return count + processor.text_write(until_zero(names.release[..]), into[count..]);
};

const host_name := fn(into: Slice(*mut u8)) -> ?u64 {
    if into.count == 0 or gethostname(into.start, into.count) != 0 {
        return .none;
    }
    return until_zero(into).count;
};

const memory_bytes := fn() -> ?u64 {
    let pages := sysconf(PAGE_COUNT);
    let page_bytes := sysconf(PAGE_BYTES);
    if pages < 1 or page_bytes < 1 {
        return .none;
    }
    return convert.exact(u64, pages) * convert.exact(u64, page_bytes);
};

const graphics_memory_bytes := fn() -> ?u64 {
    let mut largest: u64 = 0;
    for card in 0 .. CARDS_MAX {
        let mut bytes: u8[32] = .{};
        let count := file_read(f"/sys/class/drm/card{card}/device/mem_info_vram_total", bytes[..]);
        if let .some((size, _)) := process.number_read(bytes[..count], 0) {
            largest = math.max(largest, size);
        }
    }
    return if largest > 0 { .some(largest) } else { .none };
};

const processor_idle_count := fn() -> ?u64 {
    let mut mask: u64[AFFINITY_WORDS] = .{};
    if sched_getaffinity(0, AFFINITY_WORDS * 8, &mut mask[0]) < 0 {
        return .none;
    }
    let mut allowed: u64 = 0;
    for index in 0 .. AFFINITY_WORDS {
        allowed += bits.count_ones(mask[index]);
    }
    if allowed == 0 {
        return .none;
    }
    let mut bytes: u8[128] = .{};
    let count := file_read("/proc/loadavg", bytes[..]);
    let load := load_parse(bytes[..count])?;
    return platform.idle_count(allowed, process.processor_count(), load);
};

/// Hundredths of the load of the last minute, the first field of `/proc/loadavg`, "12.34 11.02 9.87 3/1234 56789".
pub const load_parse := fn(bytes: Slice(*u8)) -> ?u64 {
    let (whole, position) := process.number_read(bytes, 0)?;
    if position + 2 >= bytes.count or bytes[position] != POINT {
        return .none;
    }
    let mut hundredths := math.multiply_saturate(whole, 100);
    for index in u64.(0) .. 2 {
        let digit := bytes[position + 1 + index];
        if digit < DIGIT_FIRST or digit > DIGIT_LAST {
            return .none;
        }
        let part := u64.(digit - DIGIT_FIRST) * (if index == 0 { 10 } else { 1 });
        hundredths = math.add_saturate(hundredths, part);
    }
    return .some(hundredths);
};

/// The start of a file, 0 bytes of one that cannot be read.
const file_read := fn(path: String, into: Slice(*mut u8)) -> u64 {
    let .value(opened) := file.open(path, file.READ, 0) else {
        return 0;
    };
    defer file.close(opened);
    return process.descriptor_read(opened, into).or(0);
};
