//! What Windows tells a program as it starts. `std/start` is the module over it.
scope start;

const arena := scope "std/arena";
const code := scope "std/os/windows/code";
const environment := scope "std/environment";
const math := scope "std/math";
const meta := scope "std/meta";
const processor := scope "std/os/processor";
const storage := scope "std/memory";
const text := scope "std/text";

/// The longest path the wide calls take, its terminator included, and what `std/start` keeps of one.
const PATH_UNITS_MAX: u32 = 32768;
const PATH_BYTES_MAX: u64 = 4096;

/// A UTF-16 unit takes at most three bytes of UTF-8.
const UNIT_BYTES_MAX: u64 = 3;

@c_layout
const SystemInformation := struct {
    architecture: u32 = 0;
    page_bytes: u32 = 0;
    address_first: u64 = 0;
    address_last: u64 = 0;
    processor_mask: u64 = 0;
    processor_count: u32 = 0;
    others: u32[3] = .{};
};

@c_import(.{ library = "kernel32", symbol = "GetSystemInfo" })
const system_information: fn(out: *mut SystemInformation);

@c_import(.{ library = "kernel32", symbol = "GetActiveProcessorCount" })
const processors_active: fn(group: u16) -> u32;

const EVERY_GROUP: u16 = 0xFFFF;

@c_import(.{ library = "kernel32", symbol = "GetCommandLineW" })
const command_line: fn() -> *u16;

@c_import(.{ library = "shell32", symbol = "CommandLineToArgvW" })
const command_split: fn(line: *u16, count: *mut s32) -> ?**u16;

@c_import(.{ library = "kernel32", symbol = "GetEnvironmentStringsW" })
const environment_strings: fn() -> ?*u16;

/// The block `environment_strings` gave goes back to the system.
@c_import(.{ library = "kernel32", symbol = "FreeEnvironmentStringsW" })
const environment_strings_release: fn(strings: *u16) -> s32;

/// The list `command_split` gave is one allocation of the system's, which `LocalFree` takes back.
@c_import(.{ library = "kernel32", symbol = "LocalFree" })
const split_release: fn(split: **u16) -> u64;

@c_import(.{ library = "kernel32", symbol = "GetModuleFileNameW" })
const module_path: fn(module: ?*u8, into: *mut u16, count: u32) -> u32;

@c_import(.{ library = "kernel32", symbol = "GetCurrentDirectoryW" })
const current_directory: fn(count: u32, into: *mut u16) -> u32;

@c_import(.{ library = "kernel32", symbol = "GetCurrentProcessId" })
pub const process_id: fn() -> u32;

/// The arguments with the program's own name first, split as C splits them. C's own are in the code page of the machine
/// and lose what it lacks, so they are read again here. Half a pair becomes U+FFFD. The split stays for as long as the
/// program runs.
pub const arguments := fn(memory: *mut arena.Arena) -> Result(Slice(*String), arena.OutOfMemory) {
    let mut count: s32 = 0;
    let .some(split) := command_split(command_line(), &mut count) else {
        return .error(.out_of_memory);
    };
    defer split_release(split);
    let read := memory.push_uninitialized(String, math.max(count, 0))!;
    for index in 0 .. read.count {
        read[index] = wide_copy(memory, units_of(*meta.element(split, index)))!;
    }
    return .value(read);
};

/// An entry whose name starts with `=` is the shell's own and left out.
pub const variables := fn(memory: *mut arena.Arena) -> Result(Slice(*environment.Variable), arena.OutOfMemory) {
    let .some(strings) := environment_strings() else {
        return .error(.out_of_memory);
    };
    defer environment_strings_release(strings);
    let mut entry_count: u64 = 0;
    let mut at := strings;
    while *at != 0 limit none {
        at = meta.element(at, units_of(at).count + 1);
        entry_count += 1;
    }
    let read := memory.push_uninitialized(environment.Variable, entry_count)!;
    let mut count: u64 = 0;
    at = strings;
    for _ in 0 .. entry_count {
        let units := units_of(at);
        let whole := wide_copy(memory, units)!;
        if let .some((name, value)) := text.cut(whole, "=") and name.count > 0 {
            read[count] = .{ name, value };
            count += 1;
        }
        at = meta.element(at, units.count + 1);
    }
    return .value(read[..count]);
};

/// The path of the running file; the length of what it wrote, 0 where the system does not say.
pub const executable := fn(into: *mut u8[PATH_BYTES_MAX]) -> u64 {
    let mut units: u16[PATH_UNITS_MAX] = .{};
    let count := module_path(.none, &mut units[0], PATH_UNITS_MAX);
    // A path that was cut fills the whole room.
    return if count < PATH_UNITS_MAX { path_read(units[..count], into) } else { 0 };
};

pub const working_directory := fn(into: *mut u8[PATH_BYTES_MAX]) -> u64 {
    let mut units: u16[PATH_UNITS_MAX] = .{};
    let count := current_directory(PATH_UNITS_MAX, &mut units[0]);
    // Where the room is too small it answers the room it needs.
    return if count < PATH_UNITS_MAX { path_read(units[..count], into) } else { 0 };
};

/// 0 for a path that does not fit, since half a path is worse than none.
const path_read := fn(units: Slice(*u16), into: *mut u8[PATH_BYTES_MAX]) -> u64 {
    // Room for one character past the longest path that counts, so a full room says that something was cut.
    let mut bytes: u8[PATH_BYTES_MAX + 4] = .{};
    let count := code.wide_read(units, bytes[..]);
    return if count <= PATH_BYTES_MAX { processor.text_write(bytes[..count], into[..]) } else { 0 };
};

pub const page_bytes := fn() -> u64 {
    let mut information: SystemInformation = .{};
    system_information(&mut information);
    return information.page_bytes;
};

/// Of all groups, of which each holds at most 64.
pub const processor_count := fn() -> u32 {
    return math.max(processors_active(EVERY_GROUP), 1);
};

/// Up to the zero that ends it.
const units_of := fn(start: *u16) -> Slice(*u16) {
    let mut count: u64 = 0;
    while *meta.element(start, count) != 0 limit none {
        count += 1;
    }
    return .{ start, count };
};

const wide_copy := fn(memory: *mut arena.Arena, units: Slice(*u16)) -> Result(String, arena.OutOfMemory) {
    // The room for the longest it could be is scratch, and only the bytes it came to are kept.
    let scratch := arena.scratch(memory);
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    let wide := scratch.push_uninitialized(u8, units.count * UNIT_BYTES_MAX)!;
    let count := code.wide_read(units, wide);
    let bytes := memory.push_uninitialized(u8, count)!;
    storage.copy(bytes, wide[..count]);
    return .value(.{ start = bytes.start, count });
};
