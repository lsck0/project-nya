//! One suite for each effect table, R-322: what every table has to do, asked of whichever stands in the context. Run on
//! the real system and on `sim.platform`, it finds where the simulation is another machine than the one it stands for.
//!
//! ```nya
//! let divergences := sim.conform(.{ directory = "out/conformance" }, memory)!;
//! assert divergences.count == 0;
//! ```
//!
//! `conform_faults` asks the other way round: whether each failure the simulated disk makes up is one a real system gives
//! for that call. `crash_prepare` and `crash_conform` stand on both sides of a power loss, of a machine that is switched
//! off as of a simulated one, and find a disk that lost what it had flushed or shows what nobody wrote.
scope conformance;

const arena := scope "std/arena";
const atomic := scope "std/atomic";
const code := scope "std/os/linux/code";
const error := scope "std/error";
const faults := scope "std/sim/fault";
const file := scope "std/file";
const interprocess := scope "std/platform/interprocess";
const log := scope "std/log";
const meta := scope "std/meta";
const net := scope "std/net";
const paths := scope "std/path";
const platforms := scope "std/sim/platform";
const process := scope "std/process";
const storage := scope "std/memory";
const terminal := scope "std/terminal";
const thread := scope "std/thread";
const time := scope "std/time";

/// How long the network and another thread get for what happens at once on an idle machine.
const PATIENCE: time.Duration = time.seconds(5);

const PAUSE: time.Duration = time.milliseconds(20);

const TEXT := "conformance";

pub const ConformOptions := struct {
    /// Where the disk suite works. It must not be there yet, and is gone afterwards.
    directory: String = "conformance";
    /// A program that prints `conformance` and exits with 3, with its arguments. Left out, no program is started.
    program: Slice(*String) = .{};
};

pub const Divergence := struct {
    /// The field of the context, `files`.
    table: String;
    /// What the table should have done and did not.
    expected: String;
};

const Suite := struct {
    table: String = "";
    divergences: Divergence[];
};

const Suite.expect := fn(suite: *mut Suite, holds: b8, expected: String) -> Result(void, arena.OutOfMemory) {
    if holds {
        return;
    }
    log.warn("a table differs", .{ table = suite.table, expected });
    suite.divergences.push(.{ table = suite.table, expected })!;
};

/// Asks every table and returns where one differs, in `memory`. An error is one of the suite's own making, as a
/// directory that cannot be made. No fault may be drawn meanwhile.
pub const conform := fn(options: ConformOptions, memory: *mut arena.Arena) -> Result(Slice(*Divergence), error.Error) {
    let mut suite: Suite = .{ divergences = .create(memory) };
    suite.table = "clock";
    clock_suite(&mut suite)!;
    suite.table = "entropy";
    entropy_suite(&mut suite)!;
    suite.table = "files";
    files_suite(&mut suite, options.directory, memory)!;
    suite.table = "threads";
    threads_suite(&mut suite, memory)!;
    suite.table = "network";
    network_suite(&mut suite)!;
    suite.table = "processes";
    if options.program.count > 0 {
        processes_suite(&mut suite, options.program, memory)!;
    }
    suite.table = "platform";
    platform_suite(&mut suite)!;
    suite.table = "output";
    output_suite(&mut suite)!;
    return suite.divergences.items;
};

const clock_suite := fn(suite: *mut Suite) -> Result(void, error.Error) {
    let table := context.clock;
    let first := table.monotonic();
    let second := table.monotonic();
    suite.expect(second >= first, "`monotonic` never goes back")!;
    table.sleep(PAUSE);
    suite.expect(table.monotonic() - second >= PAUSE, "`sleep` lasts at least as long as asked")!;
    let coarse := table.now_coarse();
    suite.expect(coarse <= table.now(), "`now_coarse` is not after `now`")!;
    let used := table.thread_processor();
    suite.expect(table.thread_processor() >= used, "`thread_processor` never goes back")!;
};

const entropy_suite := fn(suite: *mut Suite) -> Result(void, error.Error) {
    let mut first: u8[32] = .{};
    let mut second: u8[32] = .{};
    context.entropy.fill(first[..])!;
    context.entropy.fill(second[..])!;
    suite.expect(first != second, "two draws differ")!;
    suite.expect(context.entropy.fill(second[..0]) is .value(_), "a draw of nothing succeeds")!;
};

const files_suite := fn(suite: *mut Suite, directory: String, memory: *mut arena.Arena) -> Result(void, error.Error) {
    let table := context.files;
    table.directory_create(directory, 0o755)!;
    defer _ = table.remove_tree(directory);
    let path := arena.print(memory, f"{directory}/one")!;
    let moved := arena.print(memory, f"{directory}/two")!;

    let is_missing := if let .error(.not_found(_)) := table.open(path, .{}) { true } else { false };
    suite.expect(is_missing, "`open` of nothing is `not_found`")!;
    let again := table.directory_create(directory, 0o755);
    suite.expect(has_code(&again, code.EXISTS), "`directory_create` of one that is there fails with `EXISTS`")!;

    let mut written := table.open(path, .{ access = .read_write, is_new = true })!;
    defer _ = table.close(&mut written);
    let is_taken := has_code(&table.open(path, .{ access = .write, is_new = true }), code.EXISTS);
    suite.expect(is_taken, "`open` with `is_new` fails with `EXISTS`")!;
    let count := table.write(&mut written, TEXT.bytes())!;
    suite.expect(count > 0 and count <= TEXT.count, "`write` takes at least one byte and no more than given")!;
    let mut into: u8[32] = .{};
    suite.expect(table.read(&mut written, into[..])! == 0, "`read` at the end gives 0")!;
    _ = table.seek(&mut written, 100, .start)!;
    suite.expect(table.read(&mut written, into[..])! == 0, "`read` past the end gives 0")!;
    suite.expect(table.read_at(&mut written, into[..], 100)! == 0, "`read_at` past the end gives 0")!;
    _ = table.write_at(&mut written, into[..0], 200)!;
    let size_bytes := table.file_information(&mut written)!.size_bytes;
    suite.expect(size_bytes == TEXT.count, "a write of no bytes changes no size")!;
    _ = table.seek(&mut written, 0, .start)!;
    let given := table.read(&mut written, into[..])!;
    suite.expect(into[..given] == TEXT.bytes()[..given] and given > 0, "`read` gives what was written")!;

    _ = table.write_at(&mut written, "!".bytes(), 40)!;
    let hole := table.read_at(&mut written, into[..], 32)!;
    suite.expect(hole > 0 and into[0] == 0, "a write past the end leaves zeros before it")!;
    let place := table.seek(&mut written, 0, .current)!;
    suite.expect(place == given, "`read_at` and `write_at` leave the position")!;
    suite.expect(table.file_information(&mut written)!.size_bytes == 41, "`size_bytes` ends with the last byte")!;
    table.truncate(&mut written, 4)!;
    suite.expect(table.information(path, .{})!.size_bytes == 4, "`truncate` sets the size")!;

    // A file system without permissions may refuse them.
    if table.file_permissions_set(&mut written, 0o600) is .value(_) {
        let given_now := table.file_information(&mut written)!.permissions;
        suite.expect(table.information(path, .{})!.permissions == given_now, "a file has one set of permissions")!;
    }

    let mut other := table.open(path, .{ access = .read_write })!;
    defer _ = table.close(&mut other);
    suite.expect(table.lock(&mut written, false)!, "`lock` takes a free file")!;
    suite.expect(not table.lock(&mut other, false)!, "`lock` of a locked file is refused")!;
    table.unlock(&mut written)!;
    suite.expect(table.lock(&mut other, false)!, "`unlock` gives the file free")!;
    table.unlock(&mut other)!;
    let near: file.ByteRange = .{ start = 0, count = 2 };
    let far: file.ByteRange = .{ start = 2, count = 2 };
    let holds_near := table.range_lock(&mut written, near, .exclusive, false)!;
    suite.expect(holds_near, "`range_lock` takes a free range")!;
    suite.expect(table.range_lock(&mut other, far, .exclusive, false)!, "ranges side by side do not meet")!;
    suite.expect(not table.range_lock(&mut other, near, .shared, false)!, "an exclusive range keeps all out")!;
    table.range_unlock(&mut written, near)!;
    suite.expect(table.range_lock(&mut other, near, .shared, false)!, "`range_unlock` gives a range free")!;
    table.flush(&mut written)!;
    table.directory_flush(directory)!;

    table.rename(path, moved)!;
    let is_moved := table.information(path, .{}) is .error(_) and table.information(moved, .{}) is .value(_);
    suite.expect(is_moved, "`rename` leaves nothing under the old name")!;
    suite.expect(table.read_at(&mut written, into[..], 0) is .value(_), "an open file outlives its name")!;
    let mut again_opened := table.open(moved, .{ access = .read_write, truncates = true })!;
    suite.expect(table.close(&mut again_opened) is .value(_), "`close` of an open file succeeds")!;
    suite.expect(table.information(moved, .{})!.size_bytes == 0, "a renamed file is truncated under its new name")!;
    suite.expect(table.read_at(&mut written, into[..], 0)! == 0, "a truncation is seen through every handle")!;
    let names := table.list(directory, memory)!;
    suite.expect(names.count == 1 and names[0] == "two".bytes(), "`list` gives each name once and no `.`")!;
    let link := arena.print(memory, f"{directory}/link")!;
    table.link_create(link, "two")!;
    suite.expect(table.link_read(link, memory)! == "two", "`link_read` gives the target as written")!;
    suite.expect(table.information(link, .{ follows_links = true })!.kind == .file, "a link leads to its file")!;
    let is_full_directory := has_code(&table.remove(directory), code.NOT_EMPTY);
    suite.expect(is_full_directory, "`remove` of a directory with entries fails with `NOT_EMPTY`")!;
};

/// How long the file is that every fault is tried on.
const PROBE_BYTES: u64 = 11;

/// What a call into the disk may fail with, by the manual of Linux and by what its file systems give besides.
const possible_codes := fn(operation: faults.Operation) -> Slice(*s32) {
    return switch operation {
        case .file_open: { .{ code.DENIED, code.INTERRUPTED, code.NO_SPACE, code.INPUT_OUTPUT } };
        case .file_read: { .{ code.INTERRUPTED, code.INPUT_OUTPUT } };
        case .file_write: { .{ code.INTERRUPTED, code.INPUT_OUTPUT, code.NO_SPACE } };
        case .file_flush: { .{ code.INTERRUPTED, code.INPUT_OUTPUT, code.NO_SPACE } };
        case .file_close: { .{ code.INTERRUPTED, code.INPUT_OUTPUT, code.NO_SPACE } };
        case .file_truncate: { .{ code.INTERRUPTED, code.INPUT_OUTPUT, code.DENIED } };
        case .file_rename, .file_remove: { .{ code.DENIED, code.INPUT_OUTPUT, code.NO_SPACE } };
        case .file_information: { .{ code.DENIED, code.INPUT_OUTPUT } };
        case .directory_create: { .{ code.DENIED, code.INPUT_OUTPUT, code.NO_SPACE } };
        case .directory_list: { .{ code.DENIED, code.INPUT_OUTPUT } };
        case .directory_flush: { .{ code.INPUT_OUTPUT } };
        case _: { .{} };
    };
};

/// The simulated disk under each of its faults, one at a time: a call either fails as a real one can or gives what a real
/// one may. Returns each fault that does something else. Both listings are of the simulated disk alone.
pub const conform_faults := fn(memory: *mut arena.Arena) -> Result(Slice(*Divergence), error.Error) {
    let mut suite: Suite = .{ table = "files", divergences = .create(memory) };
    for operation in meta.values(faults.Operation) {
        if possible_codes(*operation).count == 0 {
            continue;
        }
        for fault in meta.values(faults.Fault) {
            if *fault != .power_loss and fault.strikes(*operation) {
                fault_try(&mut suite, *operation, *fault, memory)!;
            }
        }
    }
    return suite.divergences.items;
};

const fault_try := fn(
    suite: *mut Suite,
    operation: faults.Operation,
    fault: faults.Fault,
    memory: *mut arena.Arena,
) -> Result(void, error.Error) {
    let mut simulated := platforms.create(
        .{
            files = .{ .{ path = "/one", bytes = TEXT } },
            scripts = .{ .{ fault, operation = .some(operation), call = 0 } },
        },
    );
    defer simulated.destroy();
    let mut failed: ?s32 = .none;
    let mut is_sound := true;
    let ending := simulated.bounded(
        fn[operation, mut failed, mut is_sound]() {
            let (given, sound) := fault_probe(operation);
            failed = given;
            is_sound = sound;
        },
    );
    suite.expect(ending is .returned, arena.print(memory, f"{fault} at {operation} ends no program")!)!;
    suite.expect(is_sound, arena.print(memory, f"{fault} at {operation} gives a count the call can give")!)!;
    if let .some(number) := failed {
        let mut is_known := false;
        for known in possible_codes(operation) {
            is_known = is_known or *known == number;
        }
        suite.expect(is_known, arena.print(memory, f"{operation} can fail with {number}, as {fault} makes it")!)!;
    }
};

/// Makes the one call, and gives the number it failed with and whether its answer is in range.
const fault_probe := fn(operation: faults.Operation) -> (?s32, b8) {
    let table := context.files;
    let mut into: u8[32] = .{};
    if operation == .file_open {
        return (code_of(&table.open("/new", .{ access = .write, creates = true })), true);
    }
    let .value(found) := table.open("/one", .{ access = .read_write }) else {
        return (.none, false);
    };
    let mut opened := found;
    return switch operation {
        case .file_read: {
            let read := table.read(&mut opened, into[..]);
            (code_of(&read), read.or(1) > 0 and read.or(1) <= PROBE_BYTES)
        };
        case .file_write: {
            let written := table.write(&mut opened, TEXT.bytes());
            (code_of(&written), written.or(1) > 0 and written.or(1) <= PROBE_BYTES)
        };
        case .file_flush: { (code_of(&table.flush(&mut opened)), true) };
        case .file_close: {
            let closed := table.close(&mut opened);
            (code_of(&closed), true)
        };
        case .file_truncate: { (code_of(&table.truncate(&mut opened, 1)), true) };
        case .file_rename: { (code_of(&table.rename("/one", "/two")), true) };
        case .file_remove: { (code_of(&table.remove("/one")), true) };
        case .file_information: { (code_of(&table.information("/one", .{})), true) };
        case .directory_create: { (code_of(&table.directory_create("/made", 0o755)), true) };
        case .directory_list: { (code_of(&table.list("/", context.temporary)), true) };
        case .directory_flush: { (code_of(&table.directory_flush("/")), true) };
        case _: { unreachable("no code is listed for the call") };
    };
};

const code_of := fn(result: *Result($T, file.Error)) -> ?s32 {
    return switch result {
        case .error(.failed(failure)): { .some(failure.code) };
        case .error(.not_found(missing)): { .some(missing.code) };
        case .value(_): { .none };
    };
};

/// Several sectors, so that a write can be cut.
const CRASH_BYTES: u64 = 4096;
const OLD: u8 = 1;
const NEW: u8 = 2;

/// Leaves in a new directory files that `crash_conform` knows how to judge, and then the power may go at any moment: one
/// flushed with its name, one overwritten after its flush, and one that never was flushed.
pub const crash_prepare := fn(directory: String) -> Result(void, error.Error) {
    let table := context.files;
    let mut old: u8[CRASH_BYTES] = .{};
    storage.fill(old[..], OLD);
    let mut new: u8[CRASH_BYTES] = .{};
    storage.fill(new[..], NEW);
    file.Directory.create(directory, .{})!;
    file_fill(f"{directory}/kept", old[..], true)!;
    file_fill(f"{directory}/overwritten", old[..], true)!;
    table.directory_flush(directory)!;
    table.directory_flush(paths.directory(directory))!;
    let mut overwritten := file.File.open(f"{directory}/overwritten", .{ access = .read_write })!;
    defer overwritten.close();
    overwritten.write(new[..])!;
    file_fill(f"{directory}/unflushed", new[..], false)!;
};

const file_fill := fn(path: String, bytes: Slice(*u8), is_flushed: b8) -> Result(void, error.Error) {
    let mut out := file.File.create(path)!;
    defer out.close();
    out.write(bytes)!;
    if is_flushed {
        out.flush()!;
    }
};

/// Judges what a power loss left of `crash_prepare`'s files. What was flushed is there whole; of the rest, each byte is
/// one that was written there or a zero past what was flushed.
pub const crash_conform := fn(directory: String, memory: *mut arena.Arena) -> Result(Slice(*Divergence), error.Error) {
    let mut suite: Suite = .{ table = "files", divergences = .create(memory) };
    let kept := file.read_all(f"{directory}/kept", memory);
    let is_kept := if let .value(bytes) := kept { bytes.count == CRASH_BYTES and all_of(
        bytes,
        .{ OLD },
    ) } else { false };
    suite.expect(is_kept, "a file that was flushed with its name is there whole")!;
    let overwritten := file.read_all(f"{directory}/overwritten", memory);
    let is_mixed := if let .value(bytes) := overwritten {
        bytes.count == CRASH_BYTES and all_of(bytes, .{ OLD, NEW })
    } else {
        false
    };
    suite.expect(is_mixed, "a file that was overwritten holds old and new bytes and no others")!;
    if let .value(bytes) := file.read_all(f"{directory}/unflushed", memory) {
        let is_possible := bytes.count <= CRASH_BYTES and all_of(bytes, .{ NEW, 0 });
        suite.expect(is_possible, "a file that was not flushed holds its bytes or zeros")!;
    }
    return suite.divergences.items;
};

const all_of := fn(bytes: Slice(*u8), allowed: Slice(*u8)) -> b8 {
    for byte in bytes {
        let mut is_allowed := false;
        for known in allowed {
            is_allowed = is_allowed or *known == *byte;
        }
        if not is_allowed {
            return false;
        }
    }
    return true;
};

const has_code := fn(result: *Result($T, file.Error), number: s32) -> b8 {
    return switch result {
        case .error(.failed(failure)): { failure.code == number };
        case .error(.not_found(missing)): { missing.code == number };
        case .value(_): { false };
    };
};

const threads_suite := fn(suite: *mut Suite, memory: *mut arena.Arena) -> Result(void, error.Error) {
    let table := context.threads;
    let word := memory.push(atomic.Atomic(u32))!;
    suite.expect(table.wait(word, 1, .none), "`wait` returns at once when the word holds something else")!;
    let before := context.clock.monotonic();
    // It may come back early, so only a false one has to have waited.
    if not table.wait(word, 0, .some(1000000)) {
        let waited := context.clock.monotonic() - before;
        suite.expect(waited >= time.milliseconds(1), "`wait` is false only once its time is over")!;
    }
    let worker := thread.start(
        .{ name = "conformance", context = context.for_thread(.{}) },
        fn[word]() {
            word.store(1, .release);
            context.threads.wake(word, 1);
        },
    )!;
    defer(.error) worker.join();
    let deadline := context.clock.monotonic() + PATIENCE;
    while word.load(.acquire) == 0 and context.clock.monotonic() < deadline limit none {
        _ = table.wait(word, 0, .some(1000000));
    }
    suite.expect(word.load(.acquire) == 1, "a store and a `wake` reach the thread that waits")!;
    worker.join();
};

/// Waits until `socket` is ready for `interest`, and returns whether it was.
const became_ready := fn(socket: net.Socket, interest: net.Interest) -> Result(b8, error.Error) {
    let mut watches: net.Watch[1] = .{ .{ socket, interest } };
    return .value(context.network.wait(watches[..], .some(PATIENCE))! > 0);
};

const network_suite := fn(suite: *mut Suite) -> Result(void, error.Error) {
    let table := context.network;
    let listener := table.listen(.{ name = "conformance", host = .some(net.Host.loopback_v4) })!;
    defer table.close(listener);
    let address := table.address(listener)!;
    suite.expect(address.port != 0, "`listen` on port 0 picks one")!;
    let is_taken := table.listen(.{ host = .some(address.host), port = address.port }) is .error(.in_use);
    suite.expect(is_taken, "`listen` on a port that is taken is `in_use`")!;
    suite.expect(table.accept(listener)! is .none, "`accept` with nobody there is `.none`")!;

    let client := table.connect(address, .{ name = "conformance" })!;
    defer table.close(client);
    suite.expect(became_ready(listener, .{ readable = true })!, "a connection makes its listener readable")!;
    let .some((server, _)) := table.accept(listener)! else {
        suite.expect(false, "`accept` gives the connection that waits")!;
        return;
    };
    let mut is_server_open := true;
    defer(.error) {
        if is_server_open {
            table.close(server);
        }
    }
    suite.expect(became_ready(client, .{ writable = true })!, "a connection becomes writable")!;
    suite.expect(table.pending_error(client) is .value(_), "a connection that stands has no error")!;
    let mut into: u8[32] = .{};
    suite.expect(table.receive(server, into[..])! is .none, "`receive` with nothing there is `.none`")!;
    let sent := table.send(client, TEXT.bytes())!.or(0);
    suite.expect(sent > 0 and sent <= TEXT.count, "`send` takes at least one byte and no more than given")!;
    suite.expect(became_ready(server, .{ readable = true })!, "what is sent arrives")!;
    let got := table.receive(server, into[..])!.or(0);
    suite.expect(got > 0 and into[..got] == TEXT.bytes()[..got], "`receive` gives what was sent")!;

    table.close_send(client);
    let deadline := context.clock.monotonic() + PATIENCE;
    let mut has_ended := false;
    while not has_ended and context.clock.monotonic() < deadline limit none {
        _ = became_ready(server, .{ readable = true })!;
        has_ended = table.receive(server, into[..]) is .error(.closed);
    }
    suite.expect(has_ended, "`close_send` ends what the other side reads")!;
    table.close(server);
    is_server_open = false;

    let from := table.bind(.{ name = "conformance", host = .some(net.Host.loopback_v4) })!;
    defer table.close(from);
    let to := table.bind(.{ name = "conformance", host = .some(net.Host.loopback_v4) })!;
    defer table.close(to);
    suite.expect(table.send_to(from, table.address(to)!, TEXT.bytes())!, "`send_to` has room at first")!;
    suite.expect(became_ready(to, .{ readable = true })!, "a datagram arrives on one machine")!;
    let whole := if let .some((count, sender)) := table.receive_from(to, into[..])! {
        count == TEXT.count and sender == table.address(from)!
    } else {
        false
    };
    suite.expect(whole, "a datagram comes whole and with its sender")!;
};

const processes_suite := fn(
    suite: *mut Suite,
    program: Slice(*String),
    memory: *mut arena.Arena,
) -> Result(void, error.Error) {
    let missing := process.start(.{ "conformance-that-is-no-program" }, .{});
    suite.expect(missing is .error(.not_found(_)), "`start` of nothing is `not_found`")!;
    let mut started := process.start(program, .{ streams = .captured, memory = .some(memory) })!;
    // Nothing happens to one that ended.
    defer started.abandon();
    let end := started.wait()!;
    suite.expect(end.exit_code == 3, "`wait` gives the exit code")!;
    suite.expect(started.output() == TEXT.bytes(), "a captured program's output is kept")!;
    let mut stopped := process.start(program, .{ streams = .discarded })!;
    stopped.abandon();
    suite.expect(stopped.end is .some(_), "`abandon` waits for the end")!;
};

const platform_suite := fn(suite: *mut Suite) -> Result(void, error.Error) {
    let table := context.platform;
    let count := table.measure(.processor_count);
    suite.expect(count.or(1) > 0, "there is a processor")!;
    let .value(name) := interprocess.Name.parse("conformance") else {
        unreachable("the name is a good one");
    };
    let endpoint := table.endpoint(name)!;
    suite.expect(table.connect(&endpoint) is .error(.not_listening), "nobody listens at first")!;
    let mut listener := table.listen(&endpoint)!;
    defer table.unlisten(&endpoint, listener);
    suite.expect(table.accept(&endpoint, &mut listener) is .nobody, "nobody connected yet")!;
    suite.expect(table.listen(&endpoint) is .error(.name_taken), "a name has one listener")!;
    let client := table.connect(&endpoint)!.handle;
    let mut is_client_open := true;
    defer(.error) {
        if is_client_open {
            table.close(client);
        }
    }
    let .connection(accepted) := table.accept(&endpoint, &mut listener) else {
        suite.expect(false, "`accept` gives the connection that waits")!;
        return;
    };
    let server := accepted.handle;
    let mut is_server_open := true;
    defer(.error) {
        if is_server_open {
            table.close(server);
        }
    }
    let mut into: u8[32] = .{};
    suite.expect(table.receive(server, into[..]) == .some(0), "`receive` with nothing there gives 0")!;
    let sent := table.send(client, TEXT.bytes()).or(0);
    let got := table.receive(server, into[..]).or(0);
    let is_whole := sent == TEXT.count and got == sent and into[..got] == TEXT.bytes();
    suite.expect(is_whole, "a local connection carries what is sent")!;
    let was_sent := table.send(client, TEXT.bytes()) == .some(TEXT.count);
    let was_answered := table.send(server, TEXT.bytes()) == .some(TEXT.count);
    table.close(client);
    is_client_open = false;
    suite.expect(table.send(server, TEXT.bytes()) is .none, "`send` is `.none` once the other end is gone")!;
    let last := table.receive(server, into[..]).or(0);
    let is_kept := was_sent and was_answered and into[..last] == TEXT.bytes();
    suite.expect(is_kept, "what was sent before a close is read after it")!;
    suite.expect(table.receive(server, into[..]) is .none, "`receive` is `.none` once all of that was read")!;
    table.close(server);
    is_server_open = false;
    let early := table.connect(&endpoint)!.handle;
    let mut is_early_open := true;
    defer(.error) {
        if is_early_open {
            table.close(early);
        }
    }
    let was_left := table.send(early, TEXT.bytes()) == .some(TEXT.count);
    table.close(early);
    is_early_open = false;
    let .connection(accepted_late) := table.accept(&endpoint, &mut listener) else {
        suite.expect(false, "`accept` gives a connection whose other end is gone already")!;
        return;
    };
    let late := accepted_late.handle;
    let mut is_late_open := true;
    defer(.error) {
        if is_late_open {
            table.close(late);
        }
    }
    let left := table.receive(late, into[..]).or(0);
    suite.expect(was_left and into[..left] == TEXT.bytes(), "and what that one sent is read")!;
    table.close(late);
    is_late_open = false;
    let mut full: ?interprocess.Error = .none;
    let mut waiting: interprocess.Handle[16] = .{};
    let mut waiting_count: u64 = 0;
    defer(.error) {
        for index in 0 .. waiting_count {
            table.close(waiting[index]);
        }
    }
    while waiting_count < waiting.count and full is .none limit iterations 16 {
        switch table.connect(&endpoint) {
            case .value(connected): {
                waiting[waiting_count] = connected.handle;
                waiting_count += 1;
            };
            case .error(failure): { full = .some(failure); };
        }
    }
    suite.expect(full is .some(.busy), "a listener that does not look is `busy` in the end")!;
    for index in 0 .. waiting_count {
        table.close(waiting[index]);
    }
};

const output_suite := fn(suite: *mut Suite) -> Result(void, error.Error) {
    let table := context.output;
    let count := table.write(terminal.Stream.output, "\n".bytes())!;
    suite.expect(count == 1, "`write` takes at least one byte")!;
};
