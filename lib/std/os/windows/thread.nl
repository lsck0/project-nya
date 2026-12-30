//! Threads as Windows offers them: one started and waited for, the sleep on a word of memory that every lock is built
//! on, and a thread's name, id and stack. `std/thread` is the module over it.
scope thread;

const atomic := scope "std/atomic";
const c := scope "std/c";
const code := scope "std/os/windows/code";
const convert := scope "std/convert";
const math := scope "std/math";
const threads := scope "std/thread";

/// The size given is what is reserved, not what is committed at once.
const STACK_IS_RESERVATION: u32 = 0x10000;
/// What the capture of a crash has left when the stack is spent, R-316.
const STACK_GUARANTEE_BYTES: u32 = 65536;

const WAIT_FOREVER: u32 = u32.maximum;
const WAIT_DONE: u32 = 0;
/// Up to this many waiters wake by a call each, more by one call that wakes them all.
const WAKE_SINGLES_MAX: u32 = 8;

/// `SYNCHRONIZE`.
const MAY_BE_WAITED_FOR: u32 = 0x00100000;

const NANOSECONDS_PER_MILLISECOND: u64 = 1000000;

const NAME_UNITS_MAX: u64 = 256;

@c_import(.{ library = "kernel32", symbol = "CreateThread" })
const create_thread: fn(
    security: ?*u8,
    stack_bytes: u64,
    run: c_fn(fn(begun: *mut threads.Start) -> u32),
    begun: *mut threads.Start,
    flags: u32,
    id: ?*mut u32,
) -> u64;

@c_import(.{ library = "kernel32", symbol = "WaitForSingleObject" })
const wait_for_single_object: fn(handle: u64, milliseconds: u32) -> u32;

@c_import(.{ library = "kernel32", symbol = "CloseHandle" })
const close_handle: fn(handle: u64) -> s32;

@c_import(.{ library = "kernel32", symbol = "OpenThread" })
const open_thread: fn(access: u32, is_inherited: s32, thread_id: u32) -> u64;

@c_import(.{ library = "kernel32", symbol = "SwitchToThread" })
const switch_to_thread: fn() -> s32;

@c_import(.{ library = "kernel32", symbol = "GetCurrentThread" })
const get_current_thread: fn() -> u64;

@c_import(.{ library = "kernel32", symbol = "GetCurrentThreadId" })
const get_current_thread_id: fn() -> u32;

/// The value is a pointer, which a number of that size stands for here and in the two below.
@c_import(.{ library = "kernel32", symbol = "TlsAlloc" })
const tls_alloc: fn() -> u32;

@c_import(.{ library = "kernel32", symbol = "TlsSetValue" })
const tls_set_value: fn(slot: u32, value: u64) -> s32;

@c_import(.{ library = "kernel32", symbol = "TlsGetValue" })
const tls_get_value: fn(slot: u32) -> u64;

/// `TLS_OUT_OF_INDEXES`.
const NO_SLOT: u32 = 0xFFFFFFFF;

@c_import(.{ library = "kernel32", symbol = "SetThreadDescription" })
const set_thread_description: fn(thread: u64, name: *u16) -> s32;

@c_import(.{ library = "kernel32", symbol = "SetThreadStackGuarantee" })
const set_thread_stack_guarantee: fn(bytes: *mut u32) -> s32;

@c_import(.{ library = "kernel32", symbol = "RtlCaptureStackBackTrace" })
const rtl_capture_stack_back_trace: fn(skipped: u32, count_max: u32, frames: *mut u64, hash: ?*mut u32) -> u16;

@c_import(.{ library = "synchronization", symbol = "WaitOnAddress" })
const wait_on_address: fn(word: *u32, expected: *u32, bytes: u64, milliseconds: u32) -> s32;

@c_import(.{ library = "synchronization", symbol = "WakeByAddressSingle" })
const wake_by_address_single: fn(word: *u32);

@c_import(.{ library = "synchronization", symbol = "WakeByAddressAll" })
const wake_by_address_all: fn(word: *u32);

/// Starts a thread that calls `begun.run()` with the context `begun` carries. `join` or `detach` takes the handle.
pub const start := fn(begun: *mut threads.Start) -> Result(u64, code.Refused) {
    let handle := create_thread(
        .none,
        begun.stack_bytes,
        c.callback(entry, begun.context),
        begun,
        STACK_IS_RESERVATION,
        .none,
    );
    if handle == 0 {
        return .error(.refused(code.last()));
    }
    return handle;
};

@c_export("nya_thread_entry")
const entry := fn(begun: *mut threads.Start) -> u32 {
    name_set(begun.name);
    // A thread without the guarantee still runs, and loses only the report of its own stack overflow.
    let mut guarantee := STACK_GUARANTEE_BYTES;
    set_thread_stack_guarantee(&mut guarantee);
    begun.run();
    return 0;
};

/// Waits until the thread has ended and gives its handle back.
pub const join := fn(handle: u64) -> Result(void, code.Refused) {
    if wait_for_single_object(handle, WAIT_FOREVER) != WAIT_DONE {
        return .error(.refused(code.last()));
    }
    return code.done(close_handle(handle));
};

/// Lets the thread end by itself, its handle no longer valid.
pub const detach := fn(handle: u64) -> Result(void, code.Refused) {
    return code.done(close_handle(handle));
};

/// Sleeps while `word` holds `expected`, until a `wake` or `timeout_nanoseconds`; false only when the time ran out. It
/// may return early for no reason, so the caller looks at the word again.
pub const wait := fn(word: *atomic.Atomic(u32), expected: u32, timeout_nanoseconds: ?u64) -> b8 {
    let milliseconds := switch timeout_nanoseconds {
        case .none: { WAIT_FOREVER };
        case .some(nanoseconds): {
            let rounded := math.div_ceil(nanoseconds, NANOSECONDS_PER_MILLISECOND);
            convert.exact(u32, math.min(rounded, WAIT_FOREVER - 1))
        };
    };
    if wait_on_address(&word.value, &expected, 4, milliseconds) != 0 {
        return true;
    }
    let number := code.last();
    assert number == code.TIMED_OUT;
    return false;
};

/// Without a span, since the handler of the console calls it on a thread of the system's own. `count` waiters wake, or
/// all of them where it is more than the few that a call each is cheaper than the herd for.
@trace(false)
pub const wake := fn(word: *atomic.Atomic(u32), count: u32) {
    if count > WAKE_SINGLES_MAX {
        wake_by_address_all(&word.value);
        return;
    }
    for _ in 0 .. count {
        wake_by_address_single(&word.value);
    }
};

/// Lets another thread that is ready have the processor.
pub const yield := fn() {
    switch_to_thread();
};

/// Names the calling thread for debuggers and profilers. A name too long for them is left out.
pub const name_set := fn(name: String) {
    let mut wide: u16[NAME_UNITS_MAX] = .{};
    if code.wide_write(name, wide[..]) is .some(_) {
        set_thread_description(get_current_thread(), &wide[0]);
    }
};

/// The number the system and its tools know the calling thread by.
pub const id := fn() -> u64 {
    return get_current_thread_id();
};

/// A slot that holds a number for each thread, 0 until it is set, or `.none` when the system has none left.
pub const slot_create := fn() -> ?u32 {
    let slot := tls_alloc();
    return if slot != NO_SLOT { .some(slot) } else { .none };
};

/// Whether the slot of the calling thread now holds `value`.
pub const slot_set := fn(slot: u32, value: u64) -> b8 {
    return tls_set_value(slot, value) != 0;
};

/// What the slot of the calling thread holds. It clears the system's last error, so nobody may still want that.
pub const slot_read := fn(slot: u32) -> u64 {
    return tls_get_value(slot);
};

/// Whether a thread with that id has not ended yet.
pub const is_running := fn(thread_id: u64) -> b8 {
    let handle := open_thread(MAY_BE_WAITED_FOR, 0, convert.exact(u32, thread_id));
    if handle == 0 {
        return false;
    }
    defer close_handle(handle);
    return wait_for_single_object(handle, 0) != WAIT_DONE;
};

/// The return addresses of the calling thread's frames, innermost first, and how many there are.
pub const stack_read := fn(into: Slice(*mut u64)) -> u64 {
    if into.count == 0 {
        return 0;
    }
    return rtl_capture_stack_back_trace(0, convert.saturate(u32, into.count), into.start, .none);
};
