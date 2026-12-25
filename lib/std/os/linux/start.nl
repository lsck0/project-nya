//! What Linux and Android tell a program as it starts. `std/start` is the module over it.
scope start;

const build := scope "std/build";
const convert := scope "std/convert";
const file := scope "std/os/linux/file";
const process := scope "std/os/linux/process";
const text := scope "std/text";

const PAGE_BYTES: s32 = if build.target.os == .android { 0x27 } else { 30 };

/// The longest path the kernel takes, its terminator included.
const PATH_BYTES_MAX: u64 = 4096;

@c_import(.{ library = "c" })
const environ: *?*u8;

@c_import(.{ library = "c" })
const getcwd: fn(into: *mut u8, count: u64) -> ?*mut u8;

@c_import(.{ library = "c" })
const getpid: fn() -> s32;

@c_import(.{ library = "c" })
const sysconf: fn(name: s32) -> s64;

@c_import(.{ library = "c" })
const strlen: fn(text: *u8) -> u64;

/// The variables, `.none` after the last.
pub const variables := fn() -> *?*u8 {
    return environ;
};

/// What the kernel puts behind the path of a file that is gone, as when an update replaced it.
const GONE := " (deleted)";

/// The path the running file was started from; the length of what it wrote, 0 where `/proc` is not there.
pub const executable := fn(into: *mut u8[PATH_BYTES_MAX]) -> u64 {
    let count := file.link_read("/proc/self/exe", into).or(0);
    let found := into[..count];
    if not text.ends_with(found, GONE.bytes()) {
        return count;
    }
    // A file may be called so, and is there then.
    let is_name := if let .value(path) := text.from_utf8(found) { file.status(path, true) is .value(_) } else { false };
    return if is_name { count } else { count - GONE.count };
};

/// 0 where the directory was removed under the program.
pub const working_directory := fn(into: *mut u8[PATH_BYTES_MAX]) -> u64 {
    let .some(found) := getcwd(&mut into[0], PATH_BYTES_MAX) else {
        return 0;
    };
    return strlen(found);
};

pub const signals_prepare := fn() {
    process.signals_prepare();
};

pub const process_id := fn() -> u32 {
    return convert.exact(u32, getpid());
};

/// The user the process acts as, for `Environment.user_id`.
pub const user_id := fn() -> u32 {
    return file.user_effective();
};

pub const page_bytes := fn() -> u64 {
    return convert.checked(u64, sysconf(PAGE_BYTES)).or(4096);
};

pub const processor_count := fn() -> u32 {
    return process.processor_count();
};
