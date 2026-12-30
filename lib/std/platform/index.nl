//! What the machine under a program offers: the capability table of every target, R-308, and the facts a crash report
//! or a settings page prints. The files beside this one are its signals, its keyring and the connections between
//! programs of one user. All of it goes through `context.platform`, so a simulation answers in the machine's place and
//! may refuse, shorten, delay or drop any of it.
//!
//! ```nya
//! let host := platform.Host.read(memory)!;
//! print(f"{host.processor} with {host.processor_count} threads on {host.distribution}");
//! ```
scope platform;

const arena := scope "std/arena";
const atomic := scope "std/atomic";
const build := scope "std/build";
const convert := scope "std/convert";
const interprocess := scope "std/platform/interprocess";
const keyring := scope "std/platform/keyring";
const linux_host := scope "std/os/linux/host";
const linux_keyring := scope "std/os/linux/keyring";
const linux_signal := scope "std/os/linux/signal";
const linux_socket := scope "std/os/linux/local_socket";
const math := scope "std/math";
const meta := scope "std/meta";
const signal := scope "std/platform/signal";
const text := scope "std/text";
const time := scope "std/time";
const windows_host := scope "std/os/windows/host";
const windows_keyring := scope "std/os/windows/keyring";
const windows_pipe := scope "std/os/windows/pipe";
const windows_security := scope "std/os/windows/security";
const windows_signal := scope "std/os/windows/signal";

// What each target can do.

pub const Target := enum u8 {
    linux;
    windows;
    android;
    none;
    web;
};

pub const Signals := enum u8 {
    none;
    system;
    vectored_handler;
    chained;
    exception_vectors;
};

pub const AddressSanitizer := enum u8 {
    none;
    software;
    /// By the hardware's ignored address bits, on `aarch64`.
    hardware_assisted;
    /// The engine that runs the module checks, not the module.
    host_engine;
};

pub const Locals := enum u8 {
    always;
    /// Through the shadow stack of a `debug` build.
    debug_only;
};

pub const Threads := enum u8 {
    none;
    system;
    web_workers;
};

/// One row of R-308's table.
pub const Capabilities := struct {
    has_guard_pages: b8;
    signals: Signals;
    address_sanitizer: AddressSanitizer;
    /// By hardware that has it.
    has_memory_tagging: b8;
    /// Whether a crash report reads the locals of its own frames.
    locals: Locals;
    can_simulate: b8;
    can_record: b8;
    threads: Threads;
};

pub const capabilities := fn(target: Target) -> Capabilities {
    return switch target {
        case .linux: {
            .{
                has_guard_pages = true,
                signals = .system,
                address_sanitizer = .software,
                has_memory_tagging = true,
                locals = .always,
                can_simulate = true,
                can_record = true,
                threads = .system,
            }
        };
        case .windows: {
            .{
                has_guard_pages = true,
                signals = .vectored_handler,
                address_sanitizer = .software,
                has_memory_tagging = false,
                locals = .always,
                can_simulate = true,
                can_record = true,
                threads = .system,
            }
        };
        case .android: {
            .{
                has_guard_pages = true,
                signals = .chained,
                address_sanitizer = .hardware_assisted,
                has_memory_tagging = true,
                locals = .always,
                can_simulate = false,
                can_record = false,
                threads = .system,
            }
        };
        case .none: {
            .{
                has_guard_pages = false,
                signals = .exception_vectors,
                address_sanitizer = .none,
                has_memory_tagging = false,
                locals = .always,
                can_simulate = false,
                can_record = false,
                threads = .none,
            }
        };
        case .web: {
            .{
                has_guard_pages = false,
                signals = .none,
                address_sanitizer = .host_engine,
                has_memory_tagging = false,
                locals = .debug_only,
                can_simulate = false,
                can_record = false,
                threads = .web_workers,
            }
        };
    };
};

/// The target this program is built for.
pub const TARGET: Target = switch build.target.os {
    case .linux: { .linux };
    case .windows: { .windows };
    case .android: { .android };
    case .none: { .none };
    case .web: { .web };
};

// The table.

/// A text the system gives of itself.
pub const Fact := enum u8 {
    processor;
    distribution;
    kernel;
    name;
};

/// A number the system gives of itself.
pub const Measure := enum u8 {
    processor_count;
    processor_idle_count;
    memory_bytes;
    graphics_memory_bytes;
};

pub const Operation := enum u8 {
    signal_watch;
    signal_raise;
    signal_suspend;
    secret_add;
    secret_read;
    secret_remove;
    directory;
    listen;
    connect;
    list;
};

/// The system refused, for a reason no caller tells apart.
pub const Failure := struct {
    operation: Operation;
    /// The system's own number for the reason, 0 where it gave only words, which are in the log.
    code: s32;
};

pub const Failure.exit_code: u8 = 71;

/// How busy all processors were, in units only their ratio counts of.
pub const ProcessorTimes := struct {
    idle: u64 = 0;
    total: u64 = 0;
};

/// What `std/platform` asks of a system.
@synchronizes
pub const Table := struct {
    /// Writes a fact as UTF-8 and returns its length, cut to whole characters; `.none` where the system does not say.
    fact: fn(table: *mut Table, fact: Fact, into: Slice(*mut u8)) -> ?u64;
    measure: fn(table: *mut Table, measure: Measure) -> ?u64;

    signal_watch: fn(table: *mut Table, signals: signal.Set) -> Result(u64, Failure);
    /// Waits up to `timeout`, without end for `.none`.
    signal_next: fn(table: *mut Table, watch: u64, timeout: ?time.Duration) -> ?signal.Signal;
    /// `released` goes back to the system's default.
    signal_unwatch: fn(table: *mut Table, watch: u64, released: signal.Set);
    signal_raise: fn(table: *mut Table, signal: signal.Signal) -> Result(void, Failure);
    /// Stops the program's process group until it is continued.
    signal_suspend: fn(table: *mut Table) -> Result(void, Failure);

    /// Whether a keyring answers. It may ask the desktop, so the answer is kept by its caller.
    keyring_probe: fn(table: *mut Table) -> b8;
    secret_add: fn(table: *mut Table, key: keyring.Key, secret: String) -> Result(void, Failure);
    /// Its length, `.none` when there is none. A secret longer than `into` is not written, and its length says so.
    secret_read: fn(table: *mut Table, key: keyring.Key, into: Slice(*mut u8)) -> Result(?u64, Failure);
    secret_remove: fn(table: *mut Table, key: keyring.Key) -> Result(void, Failure);

    /// The path or pipe name a listener called `name` has, its directory made and found to be this user's alone.
    endpoint: fn(table: *mut Table, name: interprocess.Name) -> Result(interprocess.Endpoint, interprocess.Error);
    listen: fn(table: *mut Table, endpoint: *interprocess.Endpoint) -> Result(interprocess.Handle, interprocess.Error);
    /// `listener` may change, since Windows hands out the very pipe that waited.
    accept: fn(
        table: *mut Table,
        endpoint: *interprocess.Endpoint,
        listener: *mut interprocess.Handle,
    ) -> interprocess.Accepted;
    unlisten: fn(table: *mut Table, endpoint: *interprocess.Endpoint, listener: interprocess.Handle);
    /// It does not wait: `.busy` where too many others do.
    connect: fn(
        table: *mut Table,
        endpoint: *interprocess.Endpoint,
    ) -> Result(interprocess.Connected, interprocess.Error);
    /// 0 when nothing waits, `.none` when the other end is gone and all it sent was read.
    receive: fn(table: *mut Table, connection: interprocess.Handle, into: Slice(*mut u8)) -> ?u64;
    /// 0 when nothing fits, `.none` when the other end is gone.
    send: fn(table: *mut Table, connection: interprocess.Handle, bytes: Slice(*u8)) -> ?u64;
    /// The other end still reads what was sent.
    close: fn(table: *mut Table, connection: interprocess.Handle);
    /// The names something listens on, in no order, and how many there are, which may be more than fit.
    names: fn(table: *mut Table, into: Slice(*mut interprocess.Name)) -> Result(u64, interprocess.Error);

    /// How many watches take each signal, and how many of them `Watch.create` made.
    signals_watched: signal.Counts = .{};
    signals_owned: signal.Counts = .{};
    /// What the console handler of Windows put down until a watch reads it, and how often it did, on which a watch
    /// sleeps.
    signals_pending: signal.Counts = .{};
    signals_arrived: atomic.Atomic(u32) = .{};
    /// The handler is installed, which it stays.
    signals_are_handled: atomic.Atomic(b8) = .{};
    keyring_state: atomic.Atomic(u32) = .{};
    /// Who the program runs as on Windows, and the descriptors made from it, asked once.
    user: windows_security.Known = .{};
    times_started: ProcessorTimes = .{};
    /// Sleeps until `connection` has bytes to receive or has lost its other side, or `timeout_milliseconds` pass; a
    /// signal ends it early. It reads nothing, and the next `receive` tells what ended it. `.none` where the platform has
    /// no such wait and a caller looks again after a short sleep of its own, as a simulated table does.
    receive_wait: ?fn(table: *mut Table, connection: interprocess.Handle, timeout_milliseconds: s32) = .none;
    /// The table this one wraps.
    inner: ?*mut Table = .none;
    /// What a table that stands in for the system's keeps, as a simulated one of `std/sim`.
    state: ?meta.Any = .none;
};

/// The table of the machine the program runs on, which a program starts with in `context.platform`.
pub const system := fn() -> Table {
    return switch build.target.os {
        case .linux, .android: {
            .{
                fact = linux_host.fact,
                measure = linux_host.measure,
                signal_watch = linux_signal.watch,
                signal_next = linux_signal.next,
                signal_unwatch = linux_signal.unwatch,
                signal_raise = linux_signal.raise,
                signal_suspend = linux_signal.suspend,
                keyring_probe = linux_keyring.probe,
                secret_add = linux_keyring.add,
                secret_read = linux_keyring.read,
                secret_remove = linux_keyring.remove,
                endpoint = linux_socket.endpoint,
                listen = linux_socket.listen,
                accept = linux_socket.accept,
                unlisten = linux_socket.unlisten,
                connect = linux_socket.connect,
                receive = linux_socket.receive,
                receive_wait = .some(linux_socket.receive_wait),
                send = linux_socket.send,
                close = linux_socket.close,
                names = linux_socket.names,
            }
        };
        case .windows: {
            .{
                fact = windows_host.fact,
                measure = windows_host.measure,
                signal_watch = windows_signal.watch,
                signal_next = windows_signal.next,
                signal_unwatch = windows_signal.unwatch,
                signal_raise = windows_signal.raise,
                signal_suspend = windows_signal.suspend,
                keyring_probe = windows_keyring.probe,
                secret_add = windows_keyring.add,
                secret_read = windows_keyring.read,
                secret_remove = windows_keyring.remove,
                endpoint = windows_pipe.endpoint,
                listen = windows_pipe.listen,
                accept = windows_pipe.accept,
                unlisten = windows_pipe.unlisten,
                connect = windows_pipe.connect,
                receive = windows_pipe.receive,
                send = windows_pipe.send,
                close = windows_pipe.close,
                names = windows_pipe.names,
                times_started = windows_host.processor_times().or(.{}),
            }
        };
        case .none, .web: { unimplemented("this target has no platform table") };
    };
};

// The host.

/// Longer than a `PRETTY_NAME`, a kernel's name and release, and the 255 bytes of a host name.
const FACT_BYTES_MAX: u64 = 256;

pub const Host := struct {
    /// Its marketing name, else its architecture.
    processor: String;
    /// Hardware threads running now.
    processor_count: u32;
    memory_bytes: ?u64;
    /// Of the graphics card with the most. On Linux only `amdgpu` tells it, on Windows nobody but DXGI.
    graphics_memory_bytes: ?u64;
    /// Which system this is, as "Arch Linux" or "Windows 11 Pro (build 26100)".
    distribution: String;
    /// As a bug of a driver is reported against, "Linux 6.2.6-arch2-1".
    kernel: String;
    /// The machine's name on its network, "" where the system does not say. It names a person's machine, so a report
    /// that leaves it takes this out.
    name: String;
};

pub const Host.read := fn(
    memory: *mut arena.Arena,
    site: meta.Location = meta.caller(),
) -> Result(Host, arena.OutOfMemory) {
    return .{
        processor = fact_read(.processor, "unknown", memory, site)!,
        processor_count = processor_count(),
        memory_bytes = context.platform.measure(.memory_bytes),
        graphics_memory_bytes = context.platform.measure(.graphics_memory_bytes),
        distribution = fact_read(.distribution, "unknown", memory, site)!,
        kernel = fact_read(.kernel, "unknown", memory, site)!,
        name = fact_read(.name, "", memory, site)!,
    };
};

const fact_read := fn(
    fact: Fact,
    fallback: String,
    memory: *mut arena.Arena,
    site: meta.Location,
) -> Result(String, arena.OutOfMemory) {
    let mut bytes: u8[FACT_BYTES_MAX] = .{};
    let count := context.platform.fact(fact, bytes[..]).or(0);
    // Firmware pads a processor's name with spaces, on either side.
    let found := text.trim(text.from_utf8(bytes[..count]).or(""));
    return (if found.count > 0 { found } else { fallback }).copy(memory, site);
};

/// Hardware threads running now, never fewer than one.
pub const processor_count := fn() -> u32 {
    return math.max(convert.saturate(u32, context.platform.measure(.processor_count).or(1)), 1);
};

/// Of the hardware threads this process may run on, those the machine leaves idle, for a budget that grows with free
/// ones: by the load of the last minute on Linux, by the time busy since the program started on Windows. `.none` where
/// the system does not say.
pub const processor_idle_count := fn() -> ?u32 {
    return convert.saturate(u32, context.platform.measure(.processor_idle_count)?);
};

/// Of `allowed` threads on a machine of `machine`, those left when `load_hundredths` hundredths of a thread are busy on
/// the whole machine. A part of a thread busy is a thread taken.
pub const idle_count := fn(allowed: u64, machine: u64, load_hundredths: u64) -> u64
requires allowed > 0 and machine > 0
{
    let set := math.min(allowed, machine);
    let busy := math.div_ceil(math.multiply_saturate(load_hundredths, set), 100 * machine);
    return math.subtract_saturate(set, busy);
};
