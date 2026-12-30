//! The system's source of bytes that nobody can predict, for a key, a nonce or a seed. It cannot be seeded; what should
//! replay from a seed is `context.random`. A recorded run keeps every draw, R-224, so its replay hands out the same
//! bytes, and a simulation fails a draw with its fault `entropy_fails`.
//!
//! ```nya
//! let mut key: u8[32] = .{};
//! context.entropy.fill(key[..])!;
//! ```
scope entropy;

const build := scope "std/build";
const linux := scope "std/os/linux/random";
const log := scope "std/log";
const meta := scope "std/meta";
const windows := scope "std/os/windows/random";

/// The source gave no bytes, as on a machine whose pool never filled.
pub const Failure := struct {
    /// The system's own number for the reason.
    code: s32;
};

pub const Failure.exit_code: u8 = 74;

pub const Error := union {
    failed: Failure;
};

/// What `std/entropy` asks of a system.
@synchronizes
pub const Table := struct {
    /// Fills all of `bytes`, or zeroes them and fails, so no half-drawn key is left to be used.
    fill: fn(table: *mut Table, bytes: Slice(*mut u8)) -> Result(void, Error);
    /// The table this one wraps.
    inner: ?*mut Table = .none;
    /// What a table that stands in for the system's keeps, as a simulated one of `std/sim`.
    state: ?meta.Any = .none;
};

/// The table of the machine the program runs on, which a program starts with in `context.entropy`.
pub const system := fn() -> Table {
    return switch build.target.os {
        case .linux, .android: { .{ fill = linux_fill } };
        case .windows: { .{ fill = windows_fill } };
        case .none, .web: { unimplemented("this target has no entropy table") };
    };
};

const linux_fill := fn(_: *mut Table, bytes: Slice(*mut u8)) -> Result(void, Error) {
    if let .error(.refused(code)) := linux.fill(bytes) {
        return .error(refused(bytes.count, code));
    }
    log.count("entropy.bytes", bytes.count);
};

const windows_fill := fn(_: *mut Table, bytes: Slice(*mut u8)) -> Result(void, Error) {
    if let .error(.refused(code)) := windows.fill(bytes) {
        return .error(refused(bytes.count, code));
    }
    log.count("entropy.bytes", bytes.count);
};

const refused := fn(count: u64, code: s32) -> Error {
    log.error("the system gave no entropy", .{ count, code });
    log.count("entropy.failures", 1);
    return .failed(.{ code });
};
