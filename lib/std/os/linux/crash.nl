//! What the capture of a crash needs of Linux, R-208: the signals a fault comes as, every other thread stopped with its
//! registers, and files, stacks and modules read with system calls alone. Nothing here takes a lock or allocates, so
//! all of it but `prepare` may run in a signal handler. `std/crash` is the module over it.
scope crash;

const atomic := scope "std/atomic";
const build := scope "std/build";
const code := scope "std/os/linux/code";
const convert := scope "std/convert";
const crashes := scope "std/crash";
const linux_file := scope "std/os/linux/file";
const linux_thread := scope "std/os/linux/thread";
const linux_time := scope "std/os/linux/time";
const math := scope "std/math";
const meta := scope "std/meta";
const raw := scope "std/os/raw";

const ILLEGAL: s32 = 4;
const ABORT: s32 = 6;
const BUS: s32 = 7;
const ARITHMETIC: s32 = 8;
const SEGMENTATION: s32 = 11;
/// Written to a reader that is gone.
const PIPE: s32 = 13;
const ALARM: s32 = 14;
/// In a `SignalSet`, whose first signal has the lowest bit.
const ALARM_BIT: u64 = 1 << 13;
/// Two signals every C library leaves to programs. Android keeps those up to 41 for itself.
const STOP: s32 = 50;
const TRAP_REQUEST: s32 = 51;

const HAS_INFORMATION: s32 = 4;
const ON_SIGNAL_STACK: s32 = 0x08000000;
const RESTARTS_CALLS: s32 = 0x10000000;
/// A fault in the capture itself comes through as a second one instead of ending the program without a word.
const NESTS: s32 = 0x40000000;

const UNBLOCK: s32 = 1;
/// The address of the handler that ends the program, and of the one that does nothing.
const DEFAULT_ACTION: u64 = 0;
const IGNORE_ACTION: u64 = 1;

const CALL_DIRECTORY_READ: s64 = switch build.target.arch {
    case .x86_64: { 217 };
    case _: { 61 };
};
const CALL_THREAD_SIGNAL: s64 = switch build.target.arch {
    case .x86_64: { 234 };
    case _: { 131 };
};

const OPEN_WRITE: u32 = 1;
const OPEN_CREATE: u32 = 0o100;
const OPEN_EXCLUSIVE: u32 = 0o200;
const OPEN_CLOSE_ON_EXECUTE: u32 = 0o2000000;

const PAGE_BYTES: u64 = 4096;
const NANOSECONDS_PER_MILLISECOND: s64 = 1000000;
/// How long the other threads have to stop. One that sleeps in the kernel for longer is missing from the report.
const STOP_MILLISECONDS: s64 = 200;

/// The names `Registers.values` has its registers in.
pub const REGISTER_NAMES: Slice(*String) = switch build.target.arch {
    case .x86_64: {
        .{
            "r8",
            "r9",
            "r10",
            "r11",
            "r12",
            "r13",
            "r14",
            "r15",
            "rdi",
            "rsi",
            "rbp",
            "rbx",
            "rdx",
            "rax",
            "rcx",
            "rsp",
            "rip",
            "eflags",
        }
    };
    case .aarch64: {
        .{
            "x0",
            "x1",
            "x2",
            "x3",
            "x4",
            "x5",
            "x6",
            "x7",
            "x8",
            "x9",
            "x10",
            "x11",
            "x12",
            "x13",
            "x14",
            "x15",
            "x16",
            "x17",
            "x18",
            "x19",
            "x20",
            "x21",
            "x22",
            "x23",
            "x24",
            "x25",
            "x26",
            "x27",
            "x28",
            "x29",
            "x30",
            "sp",
            "pc",
            "pstate",
        }
    };
    case _: { .{} };
};

/// Where the registers stand in the `ucontext_t` a handler is given.
const REGISTERS_OFFSET: u64 = switch build.target.arch {
    case .x86_64: { 40 };
    case _: { 184 };
};
const STACK_POINTER: u64 = switch build.target.arch {
    case .x86_64: { 15 };
    case _: { 31 };
};
const INSTRUCTION: u64 = STACK_POINTER + 1;
const FRAME_POINTER: u64 = switch build.target.arch {
    case .x86_64: { 10 };
    case _: { 29 };
};
/// Where arm64 has the address its function returns to until that function calls another.
const LINK: u64 = 30;

// `linux_dirent64`.
const ENTRY_LENGTH: u64 = 16;
const ENTRY_NAME: u64 = 19;

// The parts of an ELF image's header, of its program headers and of a note that lead to the build id.
const ELF_MAGIC: u32 = 0x464C457F;
const ELF_HEADERS: u64 = 32;
const ELF_HEADER_BYTES: u64 = 54;
const ELF_HEADER_COUNT: u64 = 56;
const PART_OFFSET: u64 = 8;
const PART_ADDRESS: u64 = 16;
const PART_MEMORY_BYTES: u64 = 40;
const PART_BYTES: u64 = 56;
const PART_LOADED: u32 = 1;
const PART_NOTE: u32 = 4;
const NOTE_ID_BYTES: u64 = 4;
const NOTE_KIND: u64 = 8;
const NOTE_NAME: u64 = 12;
const NOTE_BUILD_ID: u32 = 3;
/// "GNU" and its zero byte.
const NOTE_GNU: u32 = 0x00554E47;

const LOAD_LAZILY: s32 = 1;

@c_layout
const Information := struct {
    number: s32;
    error_number: s32;
    code: s32;
    padding: s32;
    /// Of a fault only.
    address: u64;
};

@c_layout
const SignalSet := struct {
    words: u64[16] = .{};
};

const Handler := c_fn(fn(number: s32, information: *Information, machine: *mut u8));

@c_layout
const Action := struct {
    handler: Handler;
    blocked: SignalSet = .{};
    flags: s32;
    padding: s32 = 0;
    restorer: ?*u8 = .none;
};

/// Android's has the fields in another order and room for 64 signals only.
@c_layout
const ActionBionic := struct {
    flags: s32;
    padding: s32 = 0;
    handler: Handler;
    blocked: u64 = 0;
    restorer: ?*u8 = .none;
};

@c_import(.{ library = "c" })
const sigaction: fn(number: s32, action: *Action, previous: ?*mut Action) -> s32;

@c_import(.{ library = "c", symbol = "sigaction" })
const sigaction_bionic: fn(number: s32, action: *ActionBionic, previous: ?*mut ActionBionic) -> s32;

@c_import(.{ library = "c", symbol = "signal" })
const action_set: fn(number: s32, action: u64) -> u64;

@c_import(.{ library = "c" })
const pthread_sigmask: fn(how: s32, signals: *SignalSet, previous: ?*mut SignalSet) -> s32;

// C reads every argument of `syscall` as a whole `long`, so none is given as less.

@c_import(.{ library = "c", symbol = "syscall" })
const directory_read: fn(number: s64, directory: s64, into: *mut u8, count: u64) -> s64;

@c_import(.{ library = "c", symbol = "syscall" })
const thread_signal: fn(number: s64, process: s64, thread: s64, signal: s64) -> s64;

@c_import(.{ library = "c" })
const getpid: fn() -> s32;

@c_import(.{ library = "c" })
const gettid: fn() -> s32;

/// Runs nothing that was registered for the end.
@c_import(.{ library = "c", symbol = "_exit" })
const c_exit_now: fn(status: s32) -> noreturn;

@c_import(.{ library = "c", symbol = "alarm" })
const c_alarm: fn(seconds: u32) -> u32;

@c_import(.{ library = "c", symbol = "write" })
const memory_write: fn(file: s32, address: u64, count: u64) -> s64;

@c_import(.{ library = "c" })
const execve: fn(path: *u8, arguments: *?*u8, variables: *?*u8) -> s32;

@c_import(.{ library = "c" })
const dlopen: fn(name: *u8, flags: s32) -> ?*mut u8;

@c_import(.{ library = "c" })
const dlclose: fn(library: *mut u8) -> s32;

@c_import(.{ library = "clang_rt.asan" })
const __asan_set_error_report_callback: fn(told: c_fn(fn(words: *u8)));

/// Sends every fault to `crashes.faulted` and lets threads be stopped. Called once, on the main thread, before others
/// start.
pub const prepare := fn() -> Result(void, code.Refused) {
    // The main thread's, as every other is given one, or its own full stack would end the program with no word. It is
    // never given back. Refused, it costs only that report.
    _ = linux_thread.signal_stack_begin();
    for number in .{ ILLEGAL, ABORT, BUS, ARITHMETIC, SEGMENTATION, TRAP_REQUEST } {
        // AddressSanitizer reports these itself, through `sanitizer_told`.
        let is_taken := raw.IS_SANITIZED and (number == SEGMENTATION or number == BUS or number == ARITHMETIC);
        if not is_taken {
            handle(number, fault_entry)!;
        }
    }
    handle(STOP, stop_entry)!;
    if raw.IS_SANITIZED {
        __asan_set_error_report_callback(sanitizer_told);
    }
};

const handle := fn(number: s32, handler: Handler) -> Result(void, code.Refused) {
    let flags := HAS_INFORMATION | ON_SIGNAL_STACK | RESTARTS_CALLS | NESTS;
    if build.target.os == .android {
        return code.done(sigaction_bionic(number, &ActionBionic.{ flags, handler }, .none));
    }
    return code.done(sigaction(number, &Action.{ handler, flags }, .none));
};

const registers_read := fn(machine: *mut u8) -> crashes.Registers {
    let mut registers: crashes.Registers = .{};
    let start := meta.address(machine) + REGISTERS_OFFSET;
    for index in 0 .. REGISTER_NAMES.count {
        registers.values[index] = *raw.typed(u64, raw.at(start + index * 8));
    }
    registers.stack_pointer = registers.values[STACK_POINTER];
    registers.instruction = registers.values[INSTRUCTION];
    return registers;
};

@c_export("nya_crash_fault")
const fault_entry := fn(number: s32, information: *Information, machine: *mut u8) {
    let registers := registers_read(machine);
    let (name, has_address) := switch number {
        case SEGMENTATION: { ("segmentation fault", true) };
        case BUS: { ("bus error", true) };
        case ILLEGAL: { ("illegal instruction", true) };
        case ARITHMETIC: { ("arithmetic fault", true) };
        case ABORT: { ("abort called from C", false) };
        case _: { ("asked to crash by a watchdog", false) };
    };
    let address := if has_address { information.address } else { 0 };
    // A guard page lies right below the stack it guards, so what hit it stands near the stack pointer. Both may be any
    // number, those at either end included.
    let is_near := address >= math.subtract_saturate(registers.stack_pointer, 65536)
        and address < math.add_saturate(registers.stack_pointer, PAGE_BYTES);
    let is_stack := number == SEGMENTATION and is_near;
    crashes.faulted(
        .{ name, number = convert.exact(u32, number), code = information.code, address, is_stack, registers },
    );
};

@c_export("nya_crash_stop")
const stop_entry := fn(_: s32, _: *Information, machine: *mut u8) {
    crashes.stopped(convert.exact(u64, gettid()), registers_read(machine));
};

@c_export("nya_crash_sanitizer")
const sanitizer_told := fn(words: *u8) {
    let mut count: u64 = 0;
    while *meta.element(words, count) != 0 limit iterations 65536 {
        count += 1;
    }
    crashes.sanitizer_told(.{ start = words, count });
};

/// Asks every other thread to call `crashes.stopped` and returns how many were asked. `arrived` says how many did.
pub const threads_stop := fn(arrived: *atomic.Atomic(u64)) -> u64 {
    let .value(directory) := linux_file.open("/proc/self/task", 0, 0) else {
        return 0;
    };
    defer linux_file.close(directory);
    // The calling thread may have arrived already.
    let before := arrived.load(.acquire);
    let mut entries: u8[4096] = .{};
    let mut asked: u64 = 0;
    loop limit none {
        let got := directory_read(CALL_DIRECTORY_READ, directory, &mut entries[0], entries.count);
        if got <= 0 {
            break;
        }
        let end := convert.exact(u64, got);
        let mut at: u64 = 0;
        // Each is an inode, an offset, its own length in two bytes, a type and a name.
        while at < end limit iterations entries.count {
            let entry_bytes: u64 = u64.(entries[at + ENTRY_LENGTH]) | (u64.(entries[at + ENTRY_LENGTH + 1]) << 8);
            let mut id: s32 = 0;
            let mut digit := at + ENTRY_NAME;
            while entries[digit] >= '0' and entries[digit] <= '9' limit iterations 10 {
                id = id * 10 + s32.(entries[digit] - '0');
                digit += 1;
            }
            if id > 0 and id != gettid() and thread_signal(CALL_THREAD_SIGNAL, getpid(), id, STOP) == 0 {
                asked += 1;
            }
            at += entry_bytes;
        }
    }
    let started := linux_time.monotonic();
    while arrived.load(.acquire) < before + asked limit none {
        if linux_time.monotonic() - started > STOP_MILLISECONDS * NANOSECONDS_PER_MILLISECOND {
            break;
        }
        linux_time.sleep(1000000);
    }
    return asked;
};

/// The calling thread's registers, by a signal to itself, which `stop_entry` answers before this returns.
pub const own_registers_read := fn() {
    thread_signal(CALL_THREAD_SIGNAL, getpid(), gettid(), STOP);
};

/// Holds a stopped thread for good.
pub const hold := fn() -> noreturn {
    loop limit none {
        linux_time.sleep(1000000000);
    }
};

/// Makes the thread with this system id crash where it stands.
pub const thread_trap := fn(id: u64) -> Result(void, code.Refused) {
    if thread_signal(CALL_THREAD_SIGNAL, getpid(), convert.exact(s32, id), TRAP_REQUEST) != 0 {
        return .error(.refused(code.last()));
    }
};

/// Calls `crashes.watchdog_ended` after some seconds unless called again with 0. The program may have taken the alarm
/// for itself or blocked it, which no longer counts, and a reader of its output that is gone no longer ends it.
pub const watchdog_set := fn(seconds: u32) {
    if seconds > 0 {
        action_set(PIPE, IGNORE_ACTION);
        if handle(ALARM, alarm_entry) is .error(_) {
            action_set(ALARM, DEFAULT_ACTION);
        }
        let mut only: SignalSet = .{};
        only.words[0] = ALARM_BIT;
        pthread_sigmask(UNBLOCK, &only, .none);
    }
    c_alarm(seconds);
};

@c_export("nya_crash_alarm")
const alarm_entry := fn(_: s32, _: *Information, _: *mut u8) {
    // Its last words may hang as well, and then the system ends the program.
    action_set(ALARM, DEFAULT_ACTION);
    c_alarm(1);
    crashes.watchdog_ended();
};

pub const exit_now := fn(status: u8) -> noreturn {
    c_exit_now(status);
};

/// The addresses a thread with these registers stands at, innermost first, and how many there are: its instruction,
/// then the return address of every frame. It follows the frame pointers and ends at the first function without one.
pub const frames_read := fn(registers: *crashes.Registers, into: Slice(*mut u64)) -> u64 {
    if into.count < 2 {
        return 0;
    }
    into[0] = registers.instruction;
    let mut count: u64 = 1;
    if linux_thread.link_read(registers.instruction) is .none {
        // A call through a bad address: no frame was made yet, and only the call itself says where it came from.
        let caller := switch build.target.arch {
            case .x86_64: { linux_thread.link_read(registers.stack_pointer).or(.{}).before };
            case _: { registers.values[LINK] & linux_thread.ADDRESS_BITS };
        };
        if caller != 0 {
            into[count] = caller;
            count += 1;
        }
    }
    return count + linux_thread.frames_follow(registers.values[FRAME_POINTER], into[count..]);
};

/// A new file for the user alone; one that is there already is refused.
pub const file_create := fn(path: String) -> ?u64 {
    let flags := OPEN_WRITE | OPEN_CREATE | OPEN_EXCLUSIVE | OPEN_CLOSE_ON_EXECUTE;
    return switch linux_file.open(path, flags, 0o600) {
        case .value(opened): { .some(convert.exact(u64, opened)) };
        case .error(_): { .none };
    };
};

pub const file_close := fn(opened: u64) {
    linux_file.close(convert.exact(s32, opened));
};

/// Writes `count` bytes from an address on, and says how many could be read there and written.
pub const file_write := fn(opened: u64, address: u64, count: u64) -> u64 {
    let mut done: u64 = 0;
    while done < count limit none {
        // Page by page: the kernel refuses a part it cannot read, and what stands before it is still wanted.
        let at := address + done;
        let part := math.min(count - done, PAGE_BYTES - at % PAGE_BYTES);
        let written := memory_write(convert.exact(s32, opened), at, part);
        if written < 0 and code.last() == code.INTERRUPTED {
            continue;
        }
        if written <= 0 {
            break;
        }
        done += convert.exact(u64, written);
    }
    return done;
};

pub const ERROR_OUTPUT: u64 = 2;

/// Fills in the modules mapped now, the program's own first, and returns how many there are.
pub const modules_read := fn(into: Slice(*mut crashes.Module), room: Slice(*mut u8)) -> u64 {
    let .value(maps) := linux_file.open("/proc/self/maps", 0, 0) else {
        return 0;
    };
    defer linux_file.close(maps);
    let mut found: u64 = 0;
    let mut held: u64 = 0;
    loop limit none {
        let got := linux_file.read(maps, room[held..]).or(0);
        let end := held + got;
        let mut start: u64 = 0;
        for index in 0 .. end {
            if room[index] == '\n' {
                found = line_add(into, found, room[start .. index]);
                start = index + 1;
            }
        }
        // What is left of a line goes to the front, and one that fills the room is dropped.
        held = if end - start == room.count { 0 } else { end - start };
        for index in 0 .. held {
            room[index] = room[start + index];
        }
        if got == 0 {
            break;
        }
    }
    return found;
};

/// `7f00-7f10 r--p 00000000 08:01 1234    /usr/lib/libc.so.6`: a module's first mapping starts at its file's beginning,
/// the ones after it make it longer.
const line_add := fn(into: Slice(*mut crashes.Module), found: u64, line: Slice(*u8)) -> u64 {
    let mut at: u64 = 0;
    let start := hexadecimal_read(line, &mut at);
    at += 1;
    let end := hexadecimal_read(line, &mut at);
    at += 1;
    if at + 5 > line.count {
        return found;
    }
    let is_readable := line[at] == 'r';
    at += 5;
    let offset := hexadecimal_read(line, &mut at);
    let mut name := at;
    while name < line.count and line[name] != '/' limit iterations line.count {
        name += 1;
    }
    if name == line.count {
        return found;
    }
    let path := line[name..];
    if found > 0 and into[found - 1].path_is(path) {
        into[found - 1].end = end;
        return found;
    }
    if offset != 0 or not is_readable or found == into.count {
        return found;
    }
    into[found] = crashes.Module.create(path, start, end);
    build_id_read(&mut into[found]);
    return found + 1;
};

const hexadecimal_read := fn(line: Slice(*u8), at: *mut u64) -> u64 {
    let mut number: u64 = 0;
    while *at < line.count limit iterations 17 {
        let byte := line[*at];
        let digit: u8 = switch byte {
            case '0' ..= '9': { byte - '0' };
            case 'a' ..= 'f': { byte - 'a' + 10 };
            case _: { break; };
        };
        number = (number << 4) | digit;
        *at += 1;
    }
    return number;
};

const word := fn(T: type, address: u64) -> T {
    return *raw.typed(T, raw.at(address));
};

/// The id the linker left in a note of the ELF image, which the kernel mapped with its headers.
const build_id_read := fn(module: *mut crashes.Module) {
    if word(u32, module.start) != ELF_MAGIC {
        return;
    }
    let headers := module.start + word(u64, module.start + ELF_HEADERS);
    let header_bytes := u64.(word(u16, module.start + ELF_HEADER_BYTES));
    let mut bias := module.start;
    for index in 0 .. u64.(word(u16, module.start + ELF_HEADER_COUNT)) {
        let header := headers + index * header_bytes;
        if header + PART_BYTES > module.end {
            return;
        }
        let kind := word(u32, header);
        let (address, bytes) := (word(u64, header + PART_ADDRESS), word(u64, header + PART_MEMORY_BYTES));
        // The first loaded part says by how much the image was moved.
        if kind == PART_LOADED and word(u64, header + PART_OFFSET) == 0 {
            bias = module.start - address;
        }
        if kind != PART_NOTE {
            continue;
        }
        let mut note := bias + address;
        let end := note + bytes;
        while note + 16 <= end and end <= module.end limit iterations 64 {
            let (name_bytes, id_bytes) := (u64.(word(u32, note)), u64.(word(u32, note + NOTE_ID_BYTES)));
            let id := note + NOTE_NAME + (name_bytes + 3) / 4 * 4;
            if word(u32, note + NOTE_KIND) == NOTE_BUILD_ID and word(u32, note + NOTE_NAME) == NOTE_GNU {
                module.build_id_count = math.min(id_bytes, module.build_id.count);
                for at in 0 .. module.build_id_count {
                    module.build_id[at] = word(u8, id + at);
                }
                return;
            }
            note = id + (id_bytes + 3) / 4 * 4;
        }
    }
};

/// Starts the file at `path` in place of this program. It returns only when the system refuses. Each text ends in a
/// zero byte and each list in `.none`.
pub const execute := fn(path: *u8, arguments: Slice(*?*u8), variables: Slice(*?*u8)) {
    // What is ignored stays so in the next program.
    action_set(PIPE, DEFAULT_ACTION);
    execve(path, arguments.start, variables.start);
};

/// Whether the system finds and loads a shared library. `name` ends in a zero byte.
pub const library_present := fn(name: *u8) -> b8 {
    let .some(library) := dlopen(name, LOAD_LAZILY) else {
        return false;
    };
    dlclose(library);
    return true;
};
