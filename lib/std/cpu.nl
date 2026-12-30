//! The processor: the features it has, the instructions behind them, R-232, and its counters.
scope cpu;

const build := scope "std/build";
const convert := scope "std/convert";
const meta := scope "std/meta";

/// What two threads that write different values keep apart: `@align(cpu.CACHE_LINE_BYTES)`.
pub const CACHE_LINE_BYTES: u64 = 64;

/// The optional parts of the architectures, by LLVM's names for them.
pub const Feature := enum {
    // x86_64
    sse3;
    ssse3;
    sse4_1;
    sse4_2;
    popcnt;
    pclmul;
    movbe;
    f16c;
    fma;
    avx;
    avx2;
    bmi;
    bmi2;
    lzcnt;
    sha;
    avx512f;
    avx512bw;
    avx512cd;
    avx512dq;
    avx512vl;
    // aarch64
    neon;
    crc32;
    sha2;
    sha3;
    lse;
    dotprod;
    fullfp16;
    sve;
    sve2;
    // x86_64 and aarch64
    aes;
    // riscv64
    m;
    a;
    f;
    d;
    c;
    v;
    zba;
    zbb;
    zbs;
    // wasm64
    simd128;
    atomics;
};

/// Whether the processor the program runs on has the feature, as the program's start found it, so a simulation states
/// its own. `cpu.Feature.avx2 in build.target.features` is what the build may assume.
pub const has := fn(feature: Feature) -> b8 {
    return feature in context.environment.platform.features;
};

/// How many threads the processor runs at once, at least 1.
pub const logical_count := fn() -> u32 {
    return context.environment.platform.processor_count;
};

/// A counter that runs with time, at a rate of the processor's own.
@intrinsic("cpu.cycles", .{ effect = true }) pub const cycles: fn() -> u64;

pub const x86 := scope {
    /// How many bits are set, on a processor that has `.popcnt`.
    @intrinsic("cpu.x86.popcnt") pub const popcnt: fn(value: u64) -> u64;

    /// What one leaf of `cpuid` answers, its first subleaf where it has several.
    pub const Leaf := struct {
        eax: u32;
        ebx: u32;
        ecx: u32;
        edx: u32;
    };

    pub const cpuid := fn(leaf: u32) -> Leaf {
        let (eax, ebx, ecx, edx) := asm(.x86_64)[
            in eax = leaf,
            in ecx = 0,
            out eax: u32 = eax,
            out ebx: u32 = ebx,
            out ecx: u32 = ecx,
            out edx: u32 = edx,
        ] { "cpuid" };
        return .{ eax, ebx, ecx, edx };
    };
};

pub const arm := scope {
    /// One step of the CRC-32 over eight bytes, on a processor that has `.crc32`.
    @intrinsic("cpu.arm.crc32") pub const crc32: fn(checksum: u32, bytes: u64) -> u32;
};

// The feature detection of the program's start.

/// Which register states the system saves when it switches threads.
const states_saved := fn() -> u32 {
    let (low, _) := asm(.x86_64)[in ecx = 0, out low: u32 = eax, out high: u32 = edx] { "xgetbv" };
    return low;
};

const FEATURES_MAX: u64 = meta.values(Feature).count;

const Found := struct {
    into: Slice(*mut Feature);
    count: u64 = 0;
};

const Found.add := fn(found: *mut Found, register: u32, bit: u32, feature: Feature) {
    if ((register >> bit) & 1) != 0 {
        found.into[found.count] = feature;
        found.count += 1;
    }
};

@c_import(.{ library = "c" })
const getauxval: fn(entry: u64) -> u64;

const AUXILIARY_CAPABILITIES: u64 = 16;
const AUXILIARY_CAPABILITIES_MORE: u64 = 26;

/// Writes the features of the running processor and returns how many they are. `std/environment` asks once, before
/// `main`; a program asks `has`.
pub const features_read := fn(into: Slice(*mut Feature)) -> u64
requires into.count >= FEATURES_MAX
{
    let mut found := Found.{ into };
    switch build.target.arch {
        case .x86_64: { features_x86(&mut found); };
        case .aarch64: {
            if build.target.os == .linux or build.target.os == .android {
                features_arm(&mut found);
            } else {
                features_built(&mut found);
            }
        };
        case .riscv64, .wasm64: { features_built(&mut found); };
    }
    return found.count;
};

/// Without a way to ask, what the build assumed is what is known.
const features_built := fn(found: *mut Found) {
    for feature in build.target.features {
        found.into[found.count] = *feature;
        found.count += 1;
    }
};

const features_x86 := fn(found: *mut Found) {
    let last := x86.cpuid(0).eax;
    let basic := x86.cpuid(1);
    found.add(basic.ecx, 0, .sse3);
    found.add(basic.ecx, 1, .pclmul);
    found.add(basic.ecx, 9, .ssse3);
    found.add(basic.ecx, 19, .sse4_1);
    found.add(basic.ecx, 20, .sse4_2);
    found.add(basic.ecx, 22, .movbe);
    found.add(basic.ecx, 23, .popcnt);
    found.add(basic.ecx, 25, .aes);
    let extended: u32 = 0x80000001;
    if x86.cpuid(0x80000000).eax >= extended {
        found.add(x86.cpuid(extended).ecx, 5, .lzcnt);
    }
    // The wide registers count only where the system saves them, bits 1 and 2 for AVX and 5 to 7 more for AVX-512.
    let saved := if ((basic.ecx >> 27) & 1) != 0 { states_saved() } else { 0 };
    let saves_avx := (saved & 0x06) == 0x06;
    let saves_avx512 := (saved & 0xE6) == 0xE6;
    if saves_avx {
        found.add(basic.ecx, 12, .fma);
        found.add(basic.ecx, 28, .avx);
        found.add(basic.ecx, 29, .f16c);
    }
    if last < 7 {
        return;
    }
    let more := x86.cpuid(7);
    found.add(more.ebx, 3, .bmi);
    found.add(more.ebx, 8, .bmi2);
    found.add(more.ebx, 29, .sha);
    if saves_avx {
        found.add(more.ebx, 5, .avx2);
    }
    if saves_avx512 {
        found.add(more.ebx, 16, .avx512f);
        found.add(more.ebx, 17, .avx512dq);
        found.add(more.ebx, 28, .avx512cd);
        found.add(more.ebx, 30, .avx512bw);
        found.add(more.ebx, 31, .avx512vl);
    }
};

const features_arm := fn(found: *mut Found) {
    let basic := getauxval(AUXILIARY_CAPABILITIES);
    let low := convert.truncate(u32, basic);
    found.add(low, 1, .neon);
    found.add(low, 3, .aes);
    found.add(low, 6, .sha2);
    found.add(low, 7, .crc32);
    found.add(low, 8, .lse);
    found.add(low, 10, .fullfp16);
    found.add(low, 17, .sha3);
    found.add(low, 20, .dotprod);
    found.add(low, 22, .sve);
    found.add(convert.truncate(u32, getauxval(AUXILIARY_CAPABILITIES_MORE)), 1, .sve2);
};

// The counters.

/// What the processor counted for this thread, in the program's own code alone.
pub const Counters := struct {
    instructions: u64 = 0;
    cycles: u64 = 0;
    branch_misses: u64 = 0;
    cache_misses: u64 = 0;
};

pub const Counters.(_ + _) := fn(left: Counters, right: Counters) -> Counters {
    return .{
        instructions = left.instructions + right.instructions,
        cycles = left.cycles + right.cycles,
        branch_misses = left.branch_misses + right.branch_misses,
        cache_misses = left.cache_misses + right.cache_misses,
    };
};

pub const Counters.(_ - _) := fn(later: Counters, earlier: Counters) -> Counters {
    return .{
        instructions = later.instructions - earlier.instructions,
        cycles = later.cycles - earlier.cycles,
        branch_misses = later.branch_misses - earlier.branch_misses,
        cache_misses = later.cache_misses - earlier.cache_misses,
    };
};

const COUNTERS: u64 = meta.fields(Counters).count;

/// What a group counted, and for how much of the time. Where more events are asked for than the processor counts at
/// once, the system takes turns, and `counted` is then only what fell into this group's turns.
pub const Reading := struct {
    counted: Counters = .{};
    /// How long the group was open to count, and how long of that it did.
    open_ns: u64 = 0;
    counting_ns: u64 = 0;
};

pub const Reading.(_ + _) := fn(left: Reading, right: Reading) -> Reading {
    return .{
        counted = left.counted + right.counted,
        open_ns = left.open_ns + right.open_ns,
        counting_ns = left.counting_ns + right.counting_ns,
    };
};

pub const Reading.(_ - _) := fn(later: Reading, earlier: Reading) -> Reading {
    return .{
        counted = later.counted - earlier.counted,
        open_ns = later.open_ns - earlier.open_ns,
        counting_ns = later.counting_ns - earlier.counting_ns,
    };
};

/// The share of the time that was counted: 1 for counts that are exact, less for an estimate.
pub const Reading.share := fn(reading: Reading) -> f64 {
    if reading.counting_ns >= reading.open_ns {
        return 1.0;
    }
    return convert.round_nearest(f64, reading.counting_ns) / convert.round_nearest(f64, reading.open_ns);
};

/// The counts for all of the time, as if the rest of it was like the counted part. `.none` where no part was.
pub const Reading.scaled := fn(reading: Reading) -> ?Counters {
    if reading.counting_ns >= reading.open_ns {
        return .some(reading.counted);
    }
    if reading.counting_ns == 0 {
        return .none;
    }
    let whole := fn[reading](count: u64) -> u64 {
        return convert.saturate(u64, u128.(count) * reading.open_ns / reading.counting_ns);
    };
    return .some(
        .{
            instructions = whole(reading.counted.instructions),
            cycles = whole(reading.counted.cycles),
            branch_misses = whole(reading.counted.branch_misses),
            cache_misses = whole(reading.counted.cache_misses),
        },
    );
};

/// The calling thread's counters, which start and stop together, so one can be held against another.
@opaque
pub const CounterGroup := struct {
    /// In the order of `Counters`' fields. The first leads the group.
    descriptors: s32[COUNTERS];
};

/// Linux's `perf_event_attr` in its first published size with a second configuration word.
@c_layout
const EventAttributes := struct {
    type: u32 = 0;
    size: u32 = 72;
    config: u64;
    sample_period: u64 = 0;
    sample_type: u64 = 0;
    read_format: u64 = READS_OPEN_TIME | READS_COUNTING_TIME | READS_GROUP;
    flags: u64 = EXCLUDES_KERNEL | EXCLUDES_HYPERVISOR;
    wakeup_events: u32 = 0;
    breakpoint_type: u32 = 0;
    config_1: u64 = 0;
    config_2: u64 = 0;
};

const READS_OPEN_TIME: u64 = 1 << 0;
const READS_COUNTING_TIME: u64 = 1 << 1;
const READS_GROUP: u64 = 1 << 3;
const EXCLUDES_KERNEL: u64 = 1 << 5;
const EXCLUDES_HYPERVISOR: u64 = 1 << 6;
const CLOSES_ON_EXECUTE: u64 = 1 << 3;

/// Of the hardware events: instructions, cycles, branch misses, cache misses.
const EVENTS: u64[COUNTERS] = .{ 1, 0, 5, 3 };

const CALL_PERF_EVENT_OPEN: s64 = switch build.target.arch {
    case .x86_64: { 298 };
    case _: { 241 };
};

@c_import(.{ library = "c", symbol = "syscall" })
const perf_event_open: fn(
    number: s64,
    attributes: *EventAttributes,
    process: s32,
    processor: s32,
    group: s32,
    flags: u64,
) -> s64;

@c_import(.{ library = "c", symbol = "read" })
const counters_read: fn(descriptor: s32, into: *mut u64, bytes: u64) -> s64;

@c_import(.{ library = "c", symbol = "close" })
const descriptor_close: fn(descriptor: s32) -> s32;

/// `.none` where the system counts nothing for a program: outside of Linux, in most virtual machines and where
/// `perf_event_paranoid` forbids it, and in a replay, whose recording holds no counts.
pub const CounterGroup.open := fn() -> ?CounterGroup {
    let is_counted := build.target.os == .linux and not context.crashing.is_replayed.load(.acquire);
    return if is_counted { group_open() } else { .none };
};

const group_open := fn() -> ?CounterGroup {
    let mut group := CounterGroup.{ descriptors = .{ -1, -1, -1, -1 } };
    for index in 0 .. COUNTERS {
        let attributes := EventAttributes.{ config = EVENTS[index] };
        let opened := perf_event_open(
            CALL_PERF_EVENT_OPEN,
            &attributes,
            0,
            -1,
            group.descriptors[0],
            CLOSES_ON_EXECUTE,
        );
        if opened < 0 {
            group.close();
            return .none;
        }
        group.descriptors[index] = convert.exact(s32, opened);
    }
    return group;
};

/// How many counters follow, the time open, the time counting, then each one's count.
const READING_WORDS: u64 = COUNTERS + 3;

/// The counts since `open`.
pub const CounterGroup.read := fn(group: *CounterGroup) -> Reading {
    let mut words: u64[READING_WORDS] = .{};
    let wanted := READING_WORDS * 8;
    // Elsewhere no group is ever open, and the system's C library has no such function to link.
    let got: s64 = if build.target.os == .linux {
        counters_read(group.descriptors[0], &mut words[0], wanted)
    } else {
        -1
    };
    if got != convert.exact(s64, wanted) {
        meta.trap(.assert, "the system stopped counting for an open counter group");
    }
    return .{
        counted = .{ instructions = words[3], cycles = words[4], branch_misses = words[5], cache_misses = words[6] },
        open_ns = words[1],
        counting_ns = words[2],
    };
};

#resource.Release
pub const CounterGroup.close := fn(group: *mut CounterGroup) {
    for descriptor in &mut group.descriptors {
        if *descriptor >= 0 {
            if build.target.os == .linux {
                descriptor_close(*descriptor);
            }
            *descriptor = -1;
        }
    }
};
