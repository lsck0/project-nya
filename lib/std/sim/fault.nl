//! What goes wrong in a simulation, and when. Each crossing of an effect table asks `Faults.draw` once, so a seed fixes
//! every failure, and each one injected is a log line and an entry of `Faults.struck` with its crossing.
scope fault;

const arena := scope "std/arena";
const convert := scope "std/convert";
const log := scope "std/log";
const meta := scope "std/meta";
const net := scope "std/net";
const sources := scope "std/test/source";
const time := scope "std/time";

/// The weight of the entry without a fault, which every crossing draws among.
pub const FAULTLESS_WEIGHT: u64 = 1000;

/// A call into an effect table, as the counts and the log name it.
pub const Operation := enum u8 {
    file_open;
    file_close;
    file_read;
    file_write;
    file_seek;
    file_truncate;
    file_lock;
    file_flush;
    file_information;
    file_change;
    file_rename;
    file_remove;
    file_link;
    directory_create;
    directory_list;
    directory_flush;
    network_listen;
    network_bind;
    network_connect;
    network_accept;
    network_send;
    network_receive;
    network_send_to;
    network_receive_from;
    network_wait;
    network_watch;
    network_look_up;
    network_configure;
    clock_now;
    clock_sleep;
    entropy_fill;
    thread_start;
    thread_wait;
    process_start;
    process_wait;
    process_signal;
    process_read;
    signal_watch;
    signal_next;
    signal_raise;
    keyring_read;
    keyring_change;
    local_listen;
    local_accept;
    local_connect;
    local_send;
    local_receive;
    local_list;
    input_read;
    output_write;
    /// A push into an arena or a block of a heap, which is no call into the system.
    allocation;
};

pub const Fault := enum u8 {
    /// A read gives only the first bytes, never none.
    short_read;
    read_fails;
    write_fails;
    /// A signal cut the call short, which asks for the same call again.
    interrupted;
    /// A write reaches the disk at once, before those that came first. Only a power loss shows it.
    write_reordered;
    /// A write reports success and never reaches the disk, not by a flush either. Only a power loss shows it.
    write_dropped;
    /// The call, or on the network what it sends, takes up to a tenth of a second longer.
    delayed;
    /// One bit of what is read is turned over.
    read_corrupted;
    /// The machine goes down before any call whatever, and comes up again with what its disk has, `std/sim/durability`.
    /// The step starts again, and with it the state of the model and of the program.
    power_loss;

    /// A write takes only the first bytes, never none.
    short_write;
    /// The disk is full, which `file.Failure.is_full` tells.
    no_space;
    open_fails;
    /// What was written since the last flush may be lost in part, and a later flush does not tell of it.
    flush_fails;
    /// A close reports that what was written since the last flush is lost, and the file is closed all the same.
    close_fails;
    truncate_fails;
    rename_fails;
    remove_fails;
    /// The permissions, the owner or the time of a file may not be set.
    change_fails;
    information_fails;
    directory_create_fails;
    list_fails;
    /// Another program holds the lock of the file.
    lock_busy;

    /// A datagram is taken and never arrives.
    lost;
    duplicated;
    /// A datagram arrives after ones sent later.
    reordered;
    /// One bit of a datagram arrives turned over.
    corrupted;
    /// Nothing passes between the two hosts, until it heals.
    partitioned;
    reset;
    refused;
    unreachable;
    short_send;
    short_receive;
    blocked;
    accept_fails;
    wait_fails;
    wait_interrupted;
    unresolved;

    /// The wall clock is set back by up to an hour. The monotonic one never is.
    clock_jumps_back;
    /// The wall clock is set forward by up to a day, as after a suspend or once the time is asked of a server.
    clock_jumps_forward;
    sleeps_late;
    entropy_fails;
    thread_refused;
    /// A waiting thread goes on though nobody woke it.
    wakes_early;
    start_fails;
    signal_fails;
    keyring_fails;
    listen_fails;
    connect_fails;
    /// The other end of a local connection is gone.
    closed;
    /// The program that connects runs as another user.
    stranger;
    /// The arena or the heap is full. `std/allocation` asks for it at each allocation of the program.
    allocation_fails;
};

/// The fault of `std/net` this one is.
pub const Fault.network := fn(fault: Fault) -> ?net.Fault {
    return switch fault {
        case .lost: { .some(.lost) };
        case .duplicated: { .some(.duplicated) };
        case .delayed: { .some(.delayed) };
        case .reordered: { .some(.reordered) };
        case .corrupted: { .some(.corrupted) };
        case .partitioned: { .some(.partitioned) };
        case .reset: { .some(.reset) };
        case .refused: { .some(.refused) };
        case .unreachable: { .some(.unreachable) };
        case .short_send: { .some(.short_send) };
        case .short_receive: { .some(.short_receive) };
        case .blocked: { .some(.blocked) };
        case .accept_fails: { .some(.accept_failed) };
        case .wait_fails: { .some(.wait_failed) };
        case .wait_interrupted: { .some(.wait_interrupted) };
        case .unresolved: { .some(.unresolved) };
        case _: { .none };
    };
};

/// Whether a delay of `operation` is one of what it sends and not of the call.
pub const is_network := fn(operation: Operation) -> b8 {
    return network_operation(operation) is .some(_);
};

const network_operation := fn(operation: Operation) -> ?(net.Operation, b8) {
    return switch operation {
        case .network_listen: { .some((.listen, false)) };
        case .network_bind: { .some((.bind, true)) };
        case .network_connect: { .some((.connect, false)) };
        case .network_accept: { .some((.accept, false)) };
        case .network_send: { .some((.send, false)) };
        case .network_receive: { .some((.receive, false)) };
        case .network_send_to: { .some((.send, true)) };
        case .network_receive_from: { .some((.receive, true)) };
        case .network_wait: { .some((.wait, false)) };
        case .network_watch: { .some((.watch, false)) };
        case .network_look_up: { .some((.look_up, false)) };
        case .network_configure: { .some((.configure, false)) };
        case _: { .none };
    };
};

/// Whether `fault` can strike a call of `operation`, which is what the real system can do to it too, R-322.
pub const Fault.strikes := fn(fault: Fault, operation: Operation) -> b8 {
    if fault == .power_loss {
        return operation != .allocation;
    }
    if let .some((called, is_datagram)) := network_operation(operation) {
        return if let .some(wire) := fault.network() { wire.strikes(called, is_datagram) } else { false };
    }
    return switch fault {
        case .short_read: { operation == .file_read or operation == .input_read };
        case .read_fails: { operation == .file_read or operation == .input_read or operation == .process_wait };
        case .write_fails: { operation == .file_write or operation == .output_write };
        case .short_write: { operation == .file_write or operation == .output_write };
        case .interrupted: { operation == .file_open or operation == .file_read or operation == .file_write
            or operation == .file_lock or operation == .file_flush };
        case .write_reordered, .write_dropped: { operation == .file_write };
        case .delayed: { operation == .file_open or operation == .file_read or operation == .file_write
            or operation == .file_flush or operation == .process_wait or operation == .output_write };
        case .read_corrupted: { operation == .file_read };
        case .no_space: { operation == .file_open or operation == .file_write or operation == .file_flush
            or operation == .directory_create or operation == .file_link };
        case .open_fails: { operation == .file_open };
        case .flush_fails: { operation == .file_flush or operation == .directory_flush };
        case .close_fails: { operation == .file_close };
        case .truncate_fails: { operation == .file_truncate };
        case .rename_fails: { operation == .file_rename };
        case .remove_fails: { operation == .file_remove };
        case .change_fails: { operation == .file_change };
        case .information_fails: { operation == .file_information };
        case .directory_create_fails: { operation == .directory_create };
        case .list_fails: { operation == .directory_list or operation == .local_list or operation == .process_read };
        case .lock_busy: { operation == .file_lock };
        case .clock_jumps_back, .clock_jumps_forward: { operation == .clock_now };
        case .sleeps_late: { operation == .clock_sleep };
        case .entropy_fails: { operation == .entropy_fill };
        case .thread_refused: { operation == .thread_start };
        case .wakes_early: { operation == .thread_wait };
        case .start_fails: { operation == .process_start };
        case .signal_fails: { operation == .process_signal or operation == .signal_watch
            or operation == .signal_raise };
        case .keyring_fails: { operation == .keyring_read or operation == .keyring_change };
        case .listen_fails: { operation == .local_listen };
        case .connect_fails: { operation == .local_connect };
        case .accept_fails, .stranger: { operation == .local_accept };
        case .closed: { operation == .local_send or operation == .local_receive };
        case .blocked: { operation == .local_send or operation == .local_receive };
        case .short_send: { operation == .local_send };
        case .short_receive: { operation == .local_receive };
        case .allocation_fails: { operation == .allocation };
        case _: { false };
    };
};

/// How often a fault is injected, against 1000 for none.
pub const FaultWeight := struct {
    kind: Fault;
    weight: u32;
};

/// A failure at one call, whatever the weights say: `.{ fault = .no_space, operation = .file_write, call = 2 }` is a full
/// disk at the third write. A test that raises `call` until nothing is struck tries every failure there is.
pub const Script := struct {
    fault: Fault;
    /// `.none` counts the calls this fault can strike, of whatever operation.
    operation: ?Operation = .none;
    /// From 0.
    call: u64;
} requires fault.can_be_scripted(operation);

pub const Fault.can_be_scripted := fn(fault: Fault, operation: ?Operation) -> b8 {
    return if let .some(named) := operation { fault.strikes(named) } else { true };
};

/// A fault that was injected.
pub const Struck := struct {
    fault: Fault;
    operation: Operation;
    /// Which crossing of all, from 0.
    crossing: u64;
    /// Which call of its operation, from 0.
    call: u64;
    thread: u32;
    /// The simulated time since the run began.
    at: time.Duration;
    /// The file, address or program it struck.
    subject: String;
};

pub const Tally := struct {
    calls: u64 = 0;
    faults: u64 = 0;
};

const OPERATIONS: u64 = meta.values(Operation).count;

pub const Faults := struct {
    weights: Slice(*FaultWeight);
    scripts: Slice(*Script);
    source: *mut sources.Source;
    memory: *mut arena.Arena;
    /// Weighted faults have stopped, R-264. Scripts still run.
    is_healed: b8 = false;
    /// A check runs, whose calls are not the program's: none is counted and none struck.
    is_paused: b8 = false;
    /// What the last call drew, of how many, `.none` where nothing could strike it.
    choice: ?(u64, u64) = .none;
    crossing: u64 = 0;
    tallies: Tally[OPERATIONS] = .{};
    /// How many calls each script could have struck.
    met: Slice(*mut u64);
    struck: Struck[];
    /// Which scripts and which weights can strike each operation, found once: the indices of all operations stand one
    /// after the other in `scripts_for` and `weights_for`, and those of operation `n` from `first[n]` to `first[n + 1]`.
    scripts_first: u32[OPERATIONS + 1] = .{};
    scripts_for: Slice(*mut u32) = .{};
    weights_first: u32[OPERATIONS + 1] = .{};
    weights_for: Slice(*mut u32) = .{};
    /// The weights that can strike each operation, added up.
    weight_totals: u64[OPERATIONS] = .{};
};

pub const Faults.create := fn(
    weights: Slice(*FaultWeight),
    scripts: Slice(*Script),
    source: *mut sources.Source,
    memory: *mut arena.Arena,
) -> Result(Faults, arena.OutOfMemory) {
    let mut faults: Faults = .{
        weights,
        scripts,
        source,
        memory,
        met = memory.push_slice(u64, scripts.count)!,
        struck = .create(memory),
    };
    faults.tables_make()!;
    return faults;
};

/// Finds for each operation the scripts and the weights that can strike it, so that a crossing looks at those alone.
const Faults.tables_make := fn(faults: *mut Faults) -> Result(void, arena.OutOfMemory) {
    let mut scripts_total: u64 = 0;
    let mut weights_total: u64 = 0;
    for place in 0 .. OPERATIONS {
        let operation := operation_at(place);
        for script in faults.scripts {
            scripts_total += if script.strikes(operation) { 1 } else { 0 };
        }
        for entry in faults.weights {
            weights_total += if entry.kind.strikes(operation) { 1 } else { 0 };
        }
    }
    faults.scripts_for = faults.memory.push_uninitialized(u32, scripts_total)!;
    faults.weights_for = faults.memory.push_uninitialized(u32, weights_total)!;
    let mut scripts_next: u64 = 0;
    let mut weights_next: u64 = 0;
    for place in 0 .. OPERATIONS {
        let operation := operation_at(place);
        faults.scripts_first[place] = convert.exact(u32, scripts_next);
        faults.weights_first[place] = convert.exact(u32, weights_next);
        for index in 0 .. faults.scripts.count {
            if faults.scripts[index].strikes(operation) {
                faults.scripts_for[scripts_next] = convert.exact(u32, index);
                scripts_next += 1;
            }
        }
        for index in 0 .. faults.weights.count {
            if faults.weights[index].kind.strikes(operation) {
                faults.weights_for[weights_next] = convert.exact(u32, index);
                weights_next += 1;
                faults.weight_totals[place] += faults.weights[index].weight;
            }
        }
    }
    faults.scripts_first[OPERATIONS] = convert.exact(u32, scripts_next);
    faults.weights_first[OPERATIONS] = convert.exact(u32, weights_next);
};

const operation_at := fn(place: u64) -> Operation {
    let operation := meta.values(Operation)[place];
    meta.check(meta.enum_value(operation) == place, .assert, "the operations are numbered from 0 without a gap");
    return operation;
};

/// Whether the script counts a call of `operation` and may strike it.
const Script.strikes := fn(script: *Script, operation: Operation) -> b8 {
    return operation == script.operation.or(operation) and script.fault.strikes(operation);
};

pub const Faults.tally := fn(faults: *Faults, operation: Operation) -> Tally {
    return faults.tallies[meta.enum_value(operation)];
};

/// Whether every script struck. One that did not names a call the run never made.
pub const Faults.all_scripts_struck := fn(faults: *Faults) -> b8 {
    for index in 0 .. faults.scripts.count {
        if faults.met[index] <= faults.scripts[index].call {
            return false;
        }
    }
    return true;
};

const Faults.scripted := fn(faults: *mut Faults, operation: Operation) -> ?Fault {
    let place := meta.enum_value(operation);
    let mut found: ?Fault = .none;
    for slot in faults.scripts_first[place] .. faults.scripts_first[place + 1] {
        let index := faults.scripts_for[slot];
        let script := &faults.scripts[index];
        if faults.met[index] == script.call and found is .none {
            found = .some(script.fault);
        }
        faults.met[index] += 1;
    }
    return found;
};

/// Counts a call and says what goes wrong with it. A call no weighted fault can strike draws nothing.
pub const Faults.draw := fn(
    faults: *mut Faults,
    operation: Operation,
    subject: String,
    at: time.Duration,
) -> Result(?Fault, arena.OutOfMemory) {
    faults.choice = .none;
    if faults.is_paused {
        return .value(.none);
    }
    let crossing := faults.crossing;
    let tally := &mut faults.tallies[meta.enum_value(operation)];
    let call := tally.calls;
    faults.crossing += 1;
    tally.calls += 1;

    let fault := if let .some(scripted) := faults.scripted(operation) {
        scripted
    } else if let .some(weighted) := faults.weighted(operation) {
        weighted
    } else {
        return .value(.none);
    };
    tally.faults += 1;
    let kept := subject.copy(faults.memory)!;
    faults.struck.push(.{ fault, operation, crossing, call, thread = context.thread.index, at, subject = kept })!;
    return .value(.some(fault));
};

const Faults.weighted := fn(faults: *mut Faults, operation: Operation) -> ?Fault {
    if faults.is_healed {
        return .none;
    }
    let place := meta.enum_value(operation);
    let total := faults.weight_totals[place];
    if total == 0 {
        return .none;
    }
    // The faultless entry comes first, so the simplest choice is that nothing goes wrong.
    let mut drawn := faults.source.within(0 .. FAULTLESS_WEIGHT + total);
    faults.choice = .some((drawn, FAULTLESS_WEIGHT + total));
    if drawn < FAULTLESS_WEIGHT {
        return .none;
    }
    drawn -= FAULTLESS_WEIGHT;
    for slot in faults.weights_first[place] .. faults.weights_first[place + 1] {
        let entry := &faults.weights[faults.weights_for[slot]];
        if drawn < entry.weight {
            return .some(entry.kind);
        }
        drawn -= entry.weight;
    }
    unreachable("the weights add up to their total");
};

pub const Faults.weight_of := fn(faults: *Faults, fault: Fault) -> u32 {
    let mut weight: u32 = 0;
    for entry in faults.weights {
        if entry.kind == fault {
            weight += entry.weight;
        }
    }
    return weight;
};

/// Writes the log line of the last fault injected. Its caller holds nothing the logger may need.
pub const Struck.tell := fn(struck: *Struck) {
    log.count("simulation.faults", 1);
    log.info(
        "fault injected",
        .{
            fault = struck.fault,
            operation = struck.operation,
            crossing = struck.crossing,
            call = struck.call,
            thread = struck.thread,
            at = struck.at,
            subject = struck.subject,
        },
    );
};
