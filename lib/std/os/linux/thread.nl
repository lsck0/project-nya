//! Threads as Linux offers them: one started and waited for, the sleep on a word of memory that every lock is built on,
//! and a thread's name, id and stack. `std/thread` is the module over it.
scope thread;

const atomic := scope "std/atomic";
const build := scope "std/build";
const c := scope "std/c";
const code := scope "std/os/linux/code";
const convert := scope "std/convert";
const math := scope "std/math";
const meta := scope "std/meta";
const signals := scope "std/os/linux/signal";
const threads := scope "std/thread";

const CALL_FUTEX: s64 = switch build.target.arch {
    case .x86_64: { 202 };
    case _: { 98 };
};
const FUTEX_WAIT_PRIVATE: s32 = 128;
const FUTEX_WAKE_PRIVATE: s32 = 129;

const TIMED_OUT: s32 = 110;

const NAME_SET: s32 = 15;
/// The kernel's limit, the terminator included.
const NAME_BYTES_MAX: u64 = 16;

/// Below this the C library may refuse the size, and its own data takes part of the stack.
const STACK_BYTES_MIN: u64 = 131072;
/// A multiple of every page size the targets have.
const GRANULE_BYTES: u64 = 65536;

/// Room for the capture of a crash, R-208, which runs on this stack when the thread's own is spent.
const SIGNAL_STACK_BYTES: u64 = 262144;
const SIGNAL_STACK_MAPPED_BYTES: u64 = SIGNAL_STACK_BYTES + GRANULE_BYTES;
const SIGNAL_STACK_DISABLE: s32 = 2;

const MAP_NO_ACCESS: s32 = 0;
const MAP_READ_WRITE: s32 = 3;
const MAP_PRIVATE_ANONYMOUS: s32 = 0x22;
/// The address `mmap` answers when it fails.
const MAP_FAILED: u64 = u64.maximum;

const NANOSECONDS_PER_SECOND: s64 = 1000000000;

@c_layout
const Timeout := struct {
    seconds: s64;
    nanoseconds: s64;
};

/// At least as large as the `pthread_attr_t` of glibc, musl and bionic on every 64-bit target.
@c_layout
const Attributes := struct {
    words: u64[8] = .{};
};

@c_layout
const SignalStack := struct {
    start: ?*mut u8 = .none;
    flags: s32 = 0;
    padding: s32 = 0;
    bytes: u64 = 0;
};

// C reads every argument of `syscall` as a whole `long`, so none is given as less.

@c_import(.{ library = "c", symbol = "syscall" })
const futex_wait: fn(number: s64, word: *u32, operation: s64, expected: u64, timeout: ?*Timeout) -> s64;

@c_import(.{ library = "c", symbol = "syscall" })
const futex_wake: fn(number: s64, word: *u32, operation: s64, count: s64) -> s64;

@c_import(.{ library = "c" })
const pthread_create: fn(
    handle: *mut u64,
    attributes: *Attributes,
    run: c_fn(fn(begun: *mut threads.Start) -> ?*u8),
    begun: *mut threads.Start,
) -> s32;

@c_import(.{ library = "c" })
const pthread_attr_init: fn(attributes: *mut Attributes) -> s32;

@c_import(.{ library = "c" })
const pthread_attr_destroy: fn(attributes: *mut Attributes) -> s32;

@c_import(.{ library = "c" })
const pthread_attr_setstacksize: fn(attributes: *mut Attributes, bytes: u64) -> s32;

@c_import(.{ library = "c" })
const pthread_attr_setguardsize: fn(attributes: *mut Attributes, bytes: u64) -> s32;

@c_import(.{ library = "c" })
const pthread_join: fn(handle: u64, answer: ?*mut u64) -> s32;

@c_import(.{ library = "c" })
const pthread_detach: fn(handle: u64) -> s32;

@c_import(.{ library = "c" })
const sched_yield: fn() -> s32;

/// The value is a `void *`, which a number of that size stands for here and in the two below.
@c_import(.{ library = "c" })
const pthread_key_create: fn(slot: *mut u32, destroy: u64) -> s32;

@c_import(.{ library = "c" })
const pthread_setspecific: fn(slot: u32, value: u64) -> s32;

@c_import(.{ library = "c" })
const pthread_getspecific: fn(slot: u32) -> u64;

@c_import(.{ library = "c", symbol = "syscall" })
const name_change: fn(number: s64, option: s64, name: *u8) -> s64;

const CALL_PRCTL: s64 = switch build.target.arch {
    case .x86_64: { 157 };
    case _: { 167 };
};

@c_import(.{ library = "c" })
const gettid: fn() -> s32;

const CALL_THREAD_SIGNAL: s64 = switch build.target.arch {
    case .x86_64: { 234 };
    case _: { 131 };
};

/// `tgkill`.
@c_import(.{ library = "c", symbol = "syscall" })
const thread_signal: fn(number: s64, process: s64, thread: s64, signal: s64) -> s64;

const CALL_MEMORY_READ: s64 = switch build.target.arch {
    case .x86_64: { 310 };
    case _: { 270 };
};

/// `struct iovec`.
@c_layout
const Room := struct {
    address: u64;
    bytes: u64;
};

/// `process_vm_readv`, which answers an error where a load would end the program.
@c_import(.{ library = "c", symbol = "syscall" })
const memory_read: fn(
    number: s64,
    process: s64,
    into: *Room,
    into_count: s64,
    from: *Room,
    from_count: s64,
    flags: s64,
) -> s64;

@c_import(.{ library = "c" })
const getpid: fn() -> s32;

@c_import(.{ library = "c" })
const sigaltstack: fn(stack: *SignalStack, previous: ?*mut SignalStack) -> s32;

@c_import(.{ library = "c" })
const mmap: fn(at: ?*u8, bytes: u64, access: s32, flags: s32, descriptor: s32, offset: s64) -> *mut u8;

@c_import(.{ library = "c" })
const mprotect: fn(first: *mut u8, bytes: u64, access: s32) -> s32;

@c_import(.{ library = "c" })
const munmap: fn(first: *mut u8, bytes: u64) -> s32;

/// Starts a thread that calls `begun.run()` with the context `begun` carries. `join` or `detach` takes the handle.
pub const start := fn(begun: *mut threads.Start) -> Result(u64, code.Refused) {
    let mut attributes: Attributes = .{};
    answered(pthread_attr_init(&mut attributes))!;
    defer pthread_attr_destroy(&mut attributes);
    if begun.stack_bytes != 0 {
        let wanted := math.max(begun.stack_bytes, STACK_BYTES_MIN);
        let bytes := math.div_ceil(wanted, GRANULE_BYTES) * GRANULE_BYTES;
        answered(pthread_attr_setstacksize(&mut attributes, bytes))!;
    }
    // Below the stack, R-316. The C library's default is one page, which a large frame steps over.
    answered(pthread_attr_setguardsize(&mut attributes, GRANULE_BYTES))!;

    let mut handle: u64 = 0;
    answered(pthread_create(&mut handle, &attributes, c.callback(entry, begun.context), begun))!;
    return handle;
};

@c_export("nya_thread_entry")
const entry := fn(begun: *mut threads.Start) -> ?*u8 {
    signals.main_thread_keep();
    name_set(begun.name);
    let signal_stack := signal_stack_begin();
    begun.run();
    signal_stack_end(signal_stack);
    return .none;
};

/// The stack a guard page hit is handled on, with a guard of its own below. A thread that gets none still runs, and
/// loses only the report of its own stack overflow. Returned is the whole mapping.
pub const signal_stack_begin := fn() -> ?*mut u8 {
    let mapped := mmap(.none, SIGNAL_STACK_MAPPED_BYTES, MAP_NO_ACCESS, MAP_PRIVATE_ANONYMOUS, -1, 0);
    if meta.address(mapped) == MAP_FAILED {
        return .none;
    }
    let base := meta.element(mapped, GRANULE_BYTES);
    let stack: SignalStack = .{ start = .some(base), bytes = SIGNAL_STACK_BYTES };
    if mprotect(base, SIGNAL_STACK_BYTES, MAP_READ_WRITE) != 0 or sigaltstack(&stack, .none) != 0 {
        munmap(mapped, SIGNAL_STACK_MAPPED_BYTES);
        return .none;
    }
    return .some(mapped);
};

const signal_stack_end := fn(mapped: ?*mut u8) {
    let .some(whole) := mapped else {
        return;
    };
    let disabled: SignalStack = .{ flags = SIGNAL_STACK_DISABLE };
    if sigaltstack(&disabled, .none) == 0 {
        munmap(whole, SIGNAL_STACK_MAPPED_BYTES);
    }
};

/// Waits until the thread has ended and gives its handle back.
pub const join := fn(handle: u64) -> Result(void, code.Refused) {
    return answered(pthread_join(handle, .none));
};

/// Lets the thread end by itself, its handle no longer valid.
pub const detach := fn(handle: u64) -> Result(void, code.Refused) {
    return answered(pthread_detach(handle));
};

/// Sleeps while `word` holds `expected`, until a `wake`, a signal or `timeout_nanoseconds`; false only when the time
/// ran out. It may return early for no reason, so the caller looks at the word again.
pub const wait := fn(word: *atomic.Atomic(u32), expected: u32, timeout_nanoseconds: ?u64) -> b8 {
    let mut moment: Timeout = .{ seconds = 0, nanoseconds = 0 };
    let mut timeout: ?*Timeout = .none;
    if let .some(nanoseconds) := timeout_nanoseconds {
        let signed := convert.saturate(s64, nanoseconds);
        moment = .{ seconds = signed / NANOSECONDS_PER_SECOND, nanoseconds = signed % NANOSECONDS_PER_SECOND };
        timeout = .some(&moment);
    }
    if futex_wait(CALL_FUTEX, &word.value, FUTEX_WAIT_PRIVATE, expected, timeout) == 0 {
        return true;
    }
    let number := code.last();
    // The word had changed already, or a signal came.
    assert number == code.WOULD_BLOCK or number == code.INTERRUPTED or number == TIMED_OUT;
    return number != TIMED_OUT;
};

pub const wake := fn(word: *atomic.Atomic(u32), count: u32) {
    let woken := futex_wake(CALL_FUTEX, &word.value, FUTEX_WAKE_PRIVATE, convert.saturate(s32, count));
    assert woken >= 0;
};

/// Lets another thread that is ready have the processor.
pub const yield := fn() {
    sched_yield();
};

/// Names the calling thread for debuggers, `top` and `perf`, cut to 15 bytes at a character.
pub const name_set := fn(name: String) {
    let bytes := name.bytes();
    let mut count := math.min(bytes.count, NAME_BYTES_MAX - 1);
    while count > 0 and count < bytes.count and (bytes[count] & 0xC0) == 0x80 limit iterations 4 {
        count -= 1;
    }
    let mut terminated: u8[NAME_BYTES_MAX] = .{};
    for index in 0 .. count {
        terminated[index] = bytes[index];
    }
    name_change(CALL_PRCTL, NAME_SET, &terminated[0]);
};

/// The number the kernel and its tools know the calling thread by.
pub const id := fn() -> u64 {
    return convert.exact(u64, gettid());
};

/// A slot that holds a number for each thread, 0 until it is set, or `.none` when the C library has none left.
pub const slot_create := fn() -> ?u32 {
    let mut slot: u32 = 0;
    return if pthread_key_create(&mut slot, 0) == 0 { .some(slot) } else { .none };
};

/// Whether the slot of the calling thread now holds `value`.
pub const slot_set := fn(slot: u32, value: u64) -> b8 {
    return pthread_setspecific(slot, value) == 0;
};

/// What the slot of the calling thread holds. No system call.
pub const slot_read := fn(slot: u32) -> u64 {
    return pthread_getspecific(slot);
};

/// Whether this process has a thread with that id.
pub const is_running := fn(thread_id: u64) -> b8 {
    // The signal 0 is never sent, only whether it could be.
    let answer := thread_signal(CALL_THREAD_SIGNAL, getpid(), convert.exact(s64, thread_id), 0);
    return answer == 0 or code.last() != code.NO_PROCESS;
};

/// What a function puts at its frame pointer, on x86-64 and on arm64 alike.
@c_layout
pub const FrameLink := struct {
    before: u64 = 0;
    return_address: u64 = 0;
};

/// Without the signature that arm64 may keep in the upper bits of a return address.
pub const ADDRESS_BITS: u64 = 0xFFFFFFFFFFFF;

/// The return addresses of the calling thread's frames, innermost first, and how many there are.
pub const stack_read := fn(into: Slice(*mut u64)) -> u64 {
    let frame: u64 = switch build.target.arch {
        case .x86_64: { asm(.x86_64)[out pointer: u64 = rax] { "mov rax, rbp" } };
        case .aarch64: { asm(.aarch64)[out pointer: u64 = x0] { "mov x0, x29" } };
        case _: { 0 };
    };
    return frames_follow(frame, into);
};

/// The return address of each frame from the one at `innermost` out. It follows the frame pointers, since musl has no
/// `backtrace`, and takes no lock and allocates nothing, so a signal handler calls it too. It ends at the first function
/// compiled without a frame pointer, whose caller may be missing or wrong.
pub const frames_follow := fn(innermost: u64, into: Slice(*mut u64)) -> u64 {
    // The process id is read once, since each frame asks the system and C does not keep it.
    let process := getpid();
    let mut frame := innermost;
    let mut count: u64 = 0;
    while count < into.count and frame != 0 and frame % 8 == 0 limit iterations into.count {
        let .some(link) := link_read_in(process, frame) else {
            break;
        };
        if link.return_address == 0 {
            break;
        }
        into[count] = link.return_address & ADDRESS_BITS;
        count += 1;
        // The stack grows down, so a caller's frame stands higher, and one that does not is garbage or a circle.
        if link.before <= frame {
            break;
        }
        frame = link.before;
    }
    return count;
};

/// The two words at an address, `.none` where nothing can be read.
pub const link_read := fn(address: u64) -> ?FrameLink {
    return link_read_in(getpid(), address);
};

/// `link_read` in the process `process`, which a caller that reads many has asked for once.
const link_read_in := fn(process: s32, address: u64) -> ?FrameLink {
    let mut link: FrameLink = .{};
    let room: Room = .{ address = meta.address(&mut link), bytes = meta.size_of(FrameLink) };
    let source: Room = .{ address, bytes = room.bytes };
    if memory_read(CALL_MEMORY_READ, process, &room, 1, &source, 1, 0) != convert.exact(s64, meta.size_of(FrameLink)) {
        return .none;
    }
    return .some(link);
};

/// The thread calls answer the number itself.
const answered := fn(number: s32) -> Result(void, code.Refused) {
    if number != 0 {
        return .error(.refused(number));
    }
};
