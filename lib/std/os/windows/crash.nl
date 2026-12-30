//! What the capture of a crash needs of Windows, R-208: faults as the exception handlers see them, every other thread
//! suspended with its registers, and files, stacks and modules read without the loader's lock. Nothing here takes a
//! lock or allocates but `prepare`. `std/crash` is the module over it.
scope crash;

const atomic := scope "std/atomic";
const code := scope "std/os/windows/code";
const convert := scope "std/convert";
const crashes := scope "std/crash";
const math := scope "std/math";
const meta := scope "std/meta";
const raw := scope "std/os/raw";
const windows_time := scope "std/os/windows/time";

const ACCESS_VIOLATION: u32 = 0xC0000005;
const IN_PAGE_ERROR: u32 = 0xC0000006;
const ILLEGAL_INSTRUCTION: u32 = 0xC000001D;
const INTEGER_DIVIDE: u32 = 0xC0000094;
const PRIVILEGED_INSTRUCTION: u32 = 0xC0000096;
const STACK_OVERFLOW: u32 = 0xC00000FD;
const CONTINUE_SEARCH: s32 = 0;

const NOT_SUPPORTED: s32 = 50;

const WAIT_FOREVER: u32 = u32.maximum;
const WAIT_TIMED_OUT: u32 = 258;

const SNAPSHOT_THREADS: u32 = 4;
/// To suspend a thread and read its registers.
const THREAD_ACCESS: u32 = 0x000A;
/// Control, integer and segment registers of x86_64.
const CONTEXT_REGISTERS: u32 = 0x00100007;
const INVALID_HANDLE: u64 = u64.maximum;

const GENERIC_WRITE: u32 = 0x40000000;
const CREATE_NEW: u32 = 1;
const ATTRIBUTE_NORMAL: u32 = 0x80;
const STANDARD_ERROR: u32 = 0xFFFFFFF4;

const DESCRIPTOR_REVISION: u32 = 1;
/// No rules from the directory, and everything for the owner alone. It ends in a zero byte.
const OWNER_ONLY := "D:P(A;;FA;;;OW)\0";

/// What a full stack leaves for the capture of its own crash.
const STACK_GUARANTEE_BYTES: u32 = 65536;

const MEMORY_IMAGE: u32 = 0x1000000;
const PAGE_BYTES: u64 = 4096;
const PATH_UNITS_MAX: u64 = 1024;

pub const REGISTER_NAMES: Slice(*String) = .{
    "rax",
    "rcx",
    "rdx",
    "rbx",
    "rsp",
    "rbp",
    "rsi",
    "rdi",
    "r8",
    "r9",
    "r10",
    "r11",
    "r12",
    "r13",
    "r14",
    "r15",
    "rip",
};
const REGISTERS_OFFSET: u64 = 120;
const STACK_POINTER: u64 = 4;
const INSTRUCTION: u64 = 16;

// The parts of a 64-bit PE image that lead to the id of its debug information. Those of the optional header count from
// its start.
const IMAGE_MAGIC: u16 = 0x5A4D;
const IMAGE_HEADERS: u64 = 60;
const HEADERS_OPTIONAL: u64 = 24;
const OPTIONAL_MAGIC: u16 = 0x020B;
const OPTIONAL_IMAGE_BYTES: u64 = 56;
const OPTIONAL_DEBUG: u64 = 160;
const OPTIONAL_DEBUG_BYTES: u64 = 164;
const DEBUG_KIND: u64 = 12;
const DEBUG_ADDRESS: u64 = 20;
const DEBUG_BYTES: u32 = 28;
const DEBUG_CODEVIEW: u32 = 2;
/// "RSDS", then the GUID and the age.
const CODEVIEW_MAGIC: u32 = 0x53445352;
const CODEVIEW_ID: u64 = 4;
const CODEVIEW_ID_BYTES: u64 = 20;

/// `CONTEXT` of x86_64.
@align(16)
@c_layout
const Machine := struct {
    home: u64[6] = .{};
    flags: u32 = 0;
    padding: u32 = 0;
    rest: u64[147] = .{};
};

@c_layout
const ExceptionRecord := struct {
    code: u32;
    flags: u32;
    next: ?*ExceptionRecord;
    instruction: u64;
    parameters_count: u32;
    padding: u32;
    parameters: u64[15];
};

@c_layout
const Exception := struct {
    record: *ExceptionRecord;
    machine: *mut u8;
};

@c_layout
const ThreadEntry := struct {
    bytes: u32 = 28;
    uses: u32 = 0;
    thread: u32 = 0;
    process: u32 = 0;
    base_priority: s32 = 0;
    priority_change: s32 = 0;
    flags: u32 = 0;
};

/// `UNICODE_STRING` with room for what it points at, which the system writes right behind it.
@c_layout
const MappedName := struct {
    bytes: u16 = 0;
    bytes_max: u16 = 0;
    padding: u32 = 0;
    start: u64 = 0;
    units: u16[PATH_UNITS_MAX] = .{};
};

/// `MemoryMappedFilenameInformation`.
const MAPPED_NAME: s32 = 2;

@c_layout
const SecurityAttributes := struct {
    bytes: u32 = 24;
    descriptor: u64;
    is_inherited: s32 = 0;
};

@c_layout
const Region := struct {
    start: u64 = 0;
    allocation: u64 = 0;
    allocation_access: u32 = 0;
    partition: u16 = 0;
    padding: u16 = 0;
    bytes: u64 = 0;
    state: u32 = 0;
    access: u32 = 0;
    kind: u32 = 0;
    padding_end: u32 = 0;
};

@c_import(.{ library = "kernel32", symbol = "AddVectoredExceptionHandler" })
const add_handler: fn(is_first: u32, handler: c_fn(fn(exception: *Exception) -> s32)) -> ?*mut u8;

/// Returns the filter there was before.
@c_import(.{ library = "kernel32", symbol = "SetUnhandledExceptionFilter" })
const set_filter: fn(filter: c_fn(fn(exception: *Exception) -> s32)) -> ?*mut u8;

/// Without a name it is the program's own image.
@c_import(.{ library = "kernel32", symbol = "GetModuleHandleW" })
const get_module: fn(name: ?*u16) -> u64;

@c_import(.{ library = "kernel32", symbol = "SetThreadStackGuarantee" })
const set_stack_guarantee: fn(bytes: *mut u32) -> s32;

@c_import(.{ library = "advapi32", symbol = "ConvertStringSecurityDescriptorToSecurityDescriptorA" })
const descriptor_parse: fn(source: *u8, revision: u32, out: *mut u64, bytes: ?*mut u32) -> s32;

@c_import(.{ library = "kernel32", symbol = "CreateToolhelp32Snapshot" })
const create_snapshot: fn(flags: u32, process: u32) -> u64;

@c_import(.{ library = "kernel32", symbol = "Thread32First" })
const thread_first: fn(snapshot: u64, entry: *mut ThreadEntry) -> s32;

@c_import(.{ library = "kernel32", symbol = "Thread32Next" })
const thread_next: fn(snapshot: u64, entry: *mut ThreadEntry) -> s32;

@c_import(.{ library = "kernel32", symbol = "OpenThread" })
const open_thread: fn(access: u32, inherits: s32, thread: u32) -> u64;

@c_import(.{ library = "kernel32", symbol = "SuspendThread" })
const suspend_thread: fn(thread: u64) -> u32;

@c_import(.{ library = "kernel32", symbol = "GetThreadContext" })
const get_thread_context: fn(thread: u64, machine: *mut Machine) -> s32;

@c_import(.{ library = "kernel32", symbol = "RtlCaptureContext" })
const capture_context: fn(machine: *mut Machine);

@c_import(.{ library = "kernel32", symbol = "GetCurrentThreadId" })
const get_current_thread_id: fn() -> u32;

@c_import(.{ library = "kernel32", symbol = "GetCurrentProcessId" })
const get_current_process_id: fn() -> u32;

@c_import(.{ library = "kernel32", symbol = "GetCurrentProcess" })
const get_current_process: fn() -> u64;

@c_import(.{ library = "kernel32", symbol = "CreateFileW" })
const create_file: fn(
    path: *u16,
    access: u32,
    sharing: u32,
    security: *SecurityAttributes,
    creation: u32,
    attributes: u32,
    template: u64,
) -> u64;

@c_import(.{ library = "kernel32", symbol = "WriteFile" })
const write_file: fn(opened: u64, address: u64, count: u32, written: *mut u32, overlapped: ?*u8) -> s32;

@c_import(.{ library = "kernel32", symbol = "CloseHandle" })
const close_handle: fn(handle: u64) -> s32;

@c_import(.{ library = "kernel32", symbol = "GetStdHandle" })
const get_standard_handle: fn(which: u32) -> u64;

@c_import(.{ library = "kernel32", symbol = "VirtualQuery" })
const virtual_query: fn(address: u64, region: *mut Region, bytes: u64) -> u64;

/// What `GetMappedFileNameW` asks, which may take memory from a heap whose lock a suspended thread holds.
@c_import(.{ library = "ntdll", symbol = "NtQueryVirtualMemory" })
const query_memory: fn(
    process: u64,
    address: u64,
    asked: s32,
    into: *mut MappedName,
    bytes: u64,
    written: ?*mut u64,
) -> s32;

@c_import(.{ library = "kernel32", symbol = "CreateThread" })
const create_thread: fn(
    security: ?*u8,
    stack_bytes: u64,
    run: c_fn(fn(watch: *mut Watch) -> u32),
    watch: *mut Watch,
    flags: u32,
    id: *mut u32,
) -> u64;

/// Without a name; it goes back by itself once a wait has seen it, when `is_manual` is 0.
@c_import(.{ library = "kernel32", symbol = "CreateEventW" })
const create_event: fn(security: ?*u8, is_manual: s32, is_set: s32, name: ?*u16) -> u64;

@c_import(.{ library = "kernel32", symbol = "SetEvent" })
const set_event: fn(event: u64) -> s32;

@c_import(.{ library = "kernel32", symbol = "WaitForSingleObject" })
const wait_for_single_object: fn(handle: u64, milliseconds: u32) -> u32;

/// It runs nothing and waits for nobody, as `ExitProcess` would.
@c_import(.{ library = "kernel32", symbol = "TerminateProcess" })
const terminate_process: fn(process: u64, status: u32) -> s32;

@c_import(.{ library = "kernel32", symbol = "LoadLibraryA" })
const load_library: fn(name: *u8) -> u64;

@c_import(.{ library = "kernel32", symbol = "FreeLibrary" })
const free_library: fn(library: u64) -> s32;

/// Sends every fault to `crashes.faulted`. Called once, on the main thread, whose stack keeps room for its own overflow
/// as `std/os/windows/thread` sees to for the others. A fault in the program's own code is taken at once, before a
/// broken stack can keep the system from asking; one in a library only when nobody there handles it, since graphics
/// drivers raise and catch faults of their own. `security` gets the rule that keeps a report to its owner, and
/// `watches` the threads of the watchdog.
pub const prepare := fn(security: *mut u64, watches: *mut Watches) -> Result(void, code.Refused) {
    let mut guarantee := STACK_GUARANTEE_BYTES;
    // Refused, it costs only the report of a full stack.
    set_stack_guarantee(&mut guarantee);
    set_filter(fault_entry);
    if add_handler(1, own_fault_entry) is .none {
        return .error(.refused(code.last()));
    }
    for index in 0 .. watches.count {
        let watch := &mut watches[index];
        watch.is_last = index > 0;
        watch.event = create_event(.none, 0, 0, .none);
        if watch.event == 0 or create_thread(.none, 0, watch_entry, watch, 0, &mut watch.thread) == 0 {
            return .error(.refused(code.last()));
        }
    }
    code.done(descriptor_parse(OWNER_ONLY.bytes().start, DESCRIPTOR_REVISION, security, .none))!;
};

@c_export("nya_crash_own_fault")
const own_fault_entry := fn(exception: *Exception) -> s32 {
    let start := get_module(.none);
    let instruction := exception.record.instruction;
    if instruction < start or instruction >= start + word(u32, optional_header(start) + OPTIONAL_IMAGE_BYTES) {
        return CONTINUE_SEARCH;
    }
    return fault_entry(exception);
};

const optional_header := fn(image: u64) -> u64 {
    return image + word(u32, image + IMAGE_HEADERS) + HEADERS_OPTIONAL;
};

const registers_read := fn(machine: u64) -> crashes.Registers {
    let mut registers: crashes.Registers = .{};
    for index in 0 .. REGISTER_NAMES.count {
        registers.values[index] = *raw.typed(u64, raw.at(machine + REGISTERS_OFFSET + index * 8));
    }
    registers.stack_pointer = registers.values[STACK_POINTER];
    registers.instruction = registers.values[INSTRUCTION];
    return registers;
};

@c_export("nya_crash_fault")
const fault_entry := fn(exception: *Exception) -> s32 {
    let record := exception.record;
    let name := switch record.code {
        case ACCESS_VIOLATION: { "access violation" };
        case IN_PAGE_ERROR: { "a page cannot be read from its file" };
        case ILLEGAL_INSTRUCTION: { "illegal instruction" };
        case PRIVILEGED_INSTRUCTION: { "privileged instruction" };
        case INTEGER_DIVIDE: { "integer division" };
        case STACK_OVERFLOW: { "stack overflow" };
        // Anything else belongs to C++ or to the system itself.
        case _: { return CONTINUE_SEARCH; };
    };
    // The second parameter of an access violation is the address; elsewhere the instruction is.
    let address := if record.parameters_count >= 2 { record.parameters[1] } else { record.instruction };
    crashes.faulted(
        .{
            name,
            number = record.code,
            code = 0,
            address,
            is_stack = record.code == STACK_OVERFLOW,
            registers = registers_read(meta.address(exception.machine)),
        },
    );
};

/// Suspends every other thread but those of the watchdog, tells `crashes.stopped_keep` of each and returns how many
/// there are.
pub const threads_stop := fn(watches: *Watches) -> u64 {
    let snapshot := create_snapshot(SNAPSHOT_THREADS, 0);
    if snapshot == INVALID_HANDLE {
        return 0;
    }
    defer close_handle(snapshot);
    let mut asked: u64 = 0;
    let mut entry: ThreadEntry = .{};
    let mut has_entry := thread_first(snapshot, &mut entry) != 0;
    while has_entry limit none {
        let mut is_wanted := entry.process == get_current_process_id() and entry.thread != get_current_thread_id();
        for watch in *watches {
            is_wanted = is_wanted and entry.thread != watch.thread;
        }
        if is_wanted {
            let handle := open_thread(THREAD_ACCESS, 0, entry.thread);
            // It stays suspended for good, and so does its handle.
            if handle != 0 and suspend_thread(handle) != u32.maximum {
                asked += 1;
                let mut machine: Machine = .{ flags = CONTEXT_REGISTERS };
                let is_read := get_thread_context(handle, &mut machine) != 0;
                crashes.stopped_keep(
                    entry.thread,
                    if is_read { .some(registers_read(meta.address(&machine))) } else { .none },
                );
            }
        }
        entry.bytes = 28;
        has_entry = thread_next(snapshot, &mut entry) != 0;
    }
    return asked;
};

pub const own_registers_read := fn() {
    let mut machine: Machine = .{ flags = CONTEXT_REGISTERS };
    capture_context(&mut machine);
    crashes.stopped_keep(get_current_thread_id(), .some(registers_read(meta.address(&machine))));
};

/// Windows suspends a thread from outside, so none ever holds itself but one that crashes second.
pub const hold := fn() -> noreturn {
    loop limit none {
        windows_time.sleep(1000000000);
    }
};

/// Windows has no signal that makes another thread run something.
pub const thread_trap := fn(_: u64) -> Result(void, code.Refused) {
    return .error(.refused(NOT_SUPPORTED));
};

/// One thread of the watchdog. The first says what hangs, and the last ends the program a second later, since those
/// words may hang as well.
pub const Watch := struct {
    /// Wakes it to read `milliseconds` again. 0 where there is none.
    event: u64 = 0;
    thread: u32 = 0;
    is_last: b8 = false;
    /// 0 while nothing is watched.
    milliseconds: atomic.Atomic(u32) = .{};
};

pub const Watches := Watch[2];

@c_export("nya_crash_watch")
const watch_entry := fn(watch: *mut Watch) -> u32 {
    let mut wanted: u32 = 0;
    loop limit none {
        let answer := wait_for_single_object(watch.event, if wanted == 0 { WAIT_FOREVER } else { wanted });
        if answer == WAIT_TIMED_OUT {
            if watch.is_last {
                exit_now(EXIT_WATCHED);
            }
            crashes.watchdog_ended();
        }
        wanted = watch.milliseconds.load(.acquire);
    }
};

/// The status of a program that trapped, R-121.
const EXIT_WATCHED: u8 = 101;

/// Calls `crashes.watchdog_ended` after some seconds unless called again with 0.
pub const watchdog_set := fn(watches: *mut Watches, seconds: u32) {
    for watch in &mut *watches {
        let extra: u32 = if watch.is_last { 1000 } else { 0 };
        let milliseconds := if seconds == 0 { 0 } else { math.min(seconds, SECONDS_WATCHED_MAX) * 1000 + extra };
        watch.milliseconds.store(milliseconds, .release);
        if watch.event != 0 {
            set_event(watch.event);
        }
    }
};

/// Some forty days, below what the system takes for no end.
const SECONDS_WATCHED_MAX: u32 = 3600000;

pub const exit_now := fn(status: u8) -> noreturn {
    terminate_process(get_current_process(), status);
    hold();
};

/// A new file for its owner alone, by the rule `prepare` made; one that is there already is refused, and so is every
/// file while there is no such rule.
pub const file_create := fn(path: String, security: u64) -> ?u64 {
    if security == 0 {
        return .none;
    }
    let mut wide: u16[PATH_UNITS_MAX] = .{};
    if code.wide_write(path, wide[..]) is .none {
        return .none;
    }
    let rules: SecurityAttributes = .{ descriptor = security };
    let opened := create_file(&wide[0], GENERIC_WRITE, 0, &rules, CREATE_NEW, ATTRIBUTE_NORMAL, 0);
    return if opened == INVALID_HANDLE { .none } else { .some(opened) };
};

pub const file_close := fn(opened: u64) {
    close_handle(opened);
};

/// Writes `count` bytes from an address on, and says how many could be read there and written.
pub const file_write := fn(opened: u64, address: u64, count: u64) -> u64 {
    let file := if opened == ERROR_OUTPUT { get_standard_handle(STANDARD_ERROR) } else { opened };
    let mut done: u64 = 0;
    while done < count limit none {
        // Page by page: the system refuses a part it cannot read, and what stands before it is still wanted.
        let at := address + done;
        let part := math.min(count - done, PAGE_BYTES - at % PAGE_BYTES);
        let mut written: u32 = 0;
        if write_file(file, at, convert.exact(u32, part), &mut written, .none) == 0 or written == 0 {
            break;
        }
        done += written;
    }
    return done;
};

/// Stands for standard error, whose handle the system is asked for. No file has an odd handle.
pub const ERROR_OUTPUT: u64 = 1;

/// Fills in the modules mapped now, by address, and returns how many there are. It asks the memory manager alone, since
/// a stopped thread may hold the loader's lock.
pub const modules_read := fn(into: Slice(*mut crashes.Module), room: Slice(*mut u8)) -> u64 {
    let mut found: u64 = 0;
    let mut address: u64 = 0;
    let mut region: Region = .{};
    while virtual_query(address, &mut region, meta.size_of(Region)) != 0 limit none {
        address = region.start + region.bytes;
        if region.kind != MEMORY_IMAGE {
            continue;
        }
        if found > 0 and into[found - 1].start == region.allocation {
            into[found - 1].end = address;
            continue;
        }
        if found == into.count {
            break;
        }
        let mut name: MappedName = .{};
        let bytes := meta.size_of(MappedName);
        let is_named := query_memory(get_current_process(), region.start, MAPPED_NAME, &mut name, bytes, .none) >= 0;
        let units := if is_named { u64.(name.bytes) / 2 } else { 0 };
        let count := code.wide_read(name.units[..units], room);
        into[found] = crashes.Module.create(room[..count], region.allocation, address);
        build_id_read(&mut into[found]);
        found += 1;
    }
    return found;
};

const word := fn(T: type, address: u64) -> T {
    return *raw.typed(T, raw.at(address));
};

/// The GUID and age by which a symbol server knows the module's PDB, from the image's debug directory.
const build_id_read := fn(module: *mut crashes.Module) {
    let start := module.start;
    if word(u16, start) != IMAGE_MAGIC {
        return;
    }
    let optional := optional_header(start);
    if word(u16, optional) != OPTIONAL_MAGIC {
        return;
    }
    let (directory, bytes) := (word(u32, optional + OPTIONAL_DEBUG), word(u32, optional + OPTIONAL_DEBUG_BYTES));
    for index in 0 .. bytes / DEBUG_BYTES {
        let entry := start + directory + index * DEBUG_BYTES;
        let record := start + word(u32, entry + DEBUG_ADDRESS);
        if word(u32, entry + DEBUG_KIND) == DEBUG_CODEVIEW and word(u32, record) == CODEVIEW_MAGIC {
            module.build_id_count = CODEVIEW_ID_BYTES;
            for at in 0 .. module.build_id_count {
                module.build_id[at] = word(u8, record + CODEVIEW_ID + at);
            }
            return;
        }
    }
};

/// Windows cannot put another program in this one's place; whoever watches the process starts it again.
pub const execute := fn(_: *u8, _: Slice(*?*u8), _: Slice(*?*u8)) {};

/// Whether the system finds and loads a shared library. `name` ends in a zero byte.
pub const library_present := fn(name: *u8) -> b8 {
    let library := load_library(name);
    if library == 0 {
        return false;
    }
    free_library(library);
    return true;
};
