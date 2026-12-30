//! Standard input from a text and standard output into memory, so a test reads what a program printed.
//!
//! ```nya
//! let mut terminal := sim.terminal(.{ memory, input = "yes\n" });
//! with context.output = &mut terminal.output {
//!     greet();
//! }
//! assert terminal.output_text() == "hello\n";
//! ```
scope terminal;

const arena := scope "std/arena";
const code := scope "std/os/linux/code";
const faults := scope "std/sim/fault";
const math := scope "std/math";
const meta := scope "std/meta";
const storage := scope "std/memory";
const terminals := scope "std/terminal";
const text := scope "std/text";
const thread := scope "std/thread";
const worlds := scope "std/sim/world";

/// Linux's number for a call only a terminal answers.
const NOT_TERMINAL: s32 = 25;

pub const TerminalOptions := struct {
    /// Where the output is kept, `context.allocator` when `.none`.
    memory: ?*mut arena.Arena = .none;
    input: String = "";
    /// Its size makes it a terminal and `.none` a pipe, for all three streams.
    size: ?terminals.Size = .none;
    /// Sends each line as it ends, as a terminal does, so that `Terminal.parts` has both streams in the order the
    /// program printed them. A pipe gets the output in larger parts.
    is_lined: b8 = false;
};

/// What one stream got before the other got something again.
pub const Part := struct {
    stream: terminals.Stream;
    text: String;
};

const Turn := struct {
    stream: terminals.Stream;
    count: u64;
};

pub const State := struct {
    /// What `sim.platform` puts here. A terminal alone fails at nothing.
    world: ?*mut worlds.World = .none;
    memory: *mut arena.Arena;
    /// What the program reads, `position` bytes of it read.
    input: u8[];
    position: u64 = 0;
    size: ?terminals.Size;
    is_raw: b8 = false;
    output: u8[];
    error_output: u8[];
    turns: Turn[];
    /// Real threads may share a terminal that stands alone.
    lock: thread.SpinLock = .{};
};

pub const Terminal := struct {
    input: terminals.Input;
    output: terminals.Output;
    state: *mut State;
};

pub const create := fn(options: TerminalOptions = .{}, world: ?*mut worlds.World = .none) -> Terminal {
    let memory := options.memory.or(context.allocator);
    let state := worlds.kept(memory.push_uninitialized(State, 1)).start;
    *state = .{
        world,
        memory,
        input = .create(memory),
        size = options.size,
        output = .create(memory),
        error_output = .create(memory),
        turns = .create(memory),
    };
    worlds.kept(state.input.append(options.input.bytes()));
    let mut made: Terminal = .{
        input = .{
            read = input_read,
            read_waiting = input_read_waiting,
            is_terminal = input_is_terminal,
            raw_begin = input_raw_begin,
            raw_end = input_raw_end,
            state = .some(meta.any(state)),
        },
        output = .{
            write = output_write,
            is_terminal = output_is_terminal,
            size = output_size,
            state = .some(meta.any(state)),
        },
        state,
    };
    if options.is_lined {
        made.output.streams.output.is_lined = .some(true);
    }
    return made;
};

/// What both streams got, in its true order.
pub const Terminal.parts := fn(
    terminal: *Terminal,
    memory: *mut arena.Arena,
) -> Result(Slice(*Part), arena.OutOfMemory) {
    let state := terminal.state;
    let mut parts: Part[] = .create(memory);
    let mut starts: u64[2] = .{};
    state.lock.acquire();
    defer state.lock.release();
    for turn in state.turns.items {
        let (kept, start) := switch turn.stream {
            case .output: { (state.output.items, &mut starts[0]) };
            case .error_output: { (state.error_output.items, &mut starts[1]) };
        };
        let words := text.from_utf8_lossy(memory, kept[*start .. *start + turn.count])!;
        parts.push(.{ stream = turn.stream, text = words })!;
        *start += turn.count;
    }
    return parts.items;
};

/// A byte that is no UTF-8 is replaced by U+FFFD. Output that is valid is shown where it stands, and only the rest is
/// copied. The text stays as it is when more is written, which only adds behind it.
pub const Terminal.output_text := fn(terminal: *Terminal) -> String {
    return text_of(terminal.state.memory, terminal.state.output.items);
};

pub const Terminal.error_text := fn(terminal: *Terminal) -> String {
    return text_of(terminal.state.memory, terminal.state.error_output.items);
};

const text_of := fn(memory: *mut arena.Arena, bytes: Slice(*u8)) -> String {
    if let .value(valid) := text.from_utf8(bytes) {
        return valid;
    }
    return worlds.kept(text.from_utf8_lossy(memory, bytes));
};

/// More for the program to read, as when somebody types on. What was read is dropped once it is half of the bytes.
pub const Terminal.type_in := fn(terminal: *mut Terminal, typed: String) {
    let state := terminal.state;
    if state.position > 0 and state.position * 2 >= state.input.items.count {
        state.input.remove_range(0 .. state.position);
        state.position = 0;
    }
    worlds.kept(state.input.append(typed.bytes()));
};

const State.cross := fn(state: *mut State, operation: faults.Operation, subject: String) -> ?faults.Fault {
    return if let .some(world) := state.world { world.cross(operation, subject) } else { .none };
};

const State.part := fn(state: *mut State, count: u64, is_short: b8) -> u64 {
    if is_short and let .some(world) := state.world {
        return world.part_draw(count);
    }
    return count;
};

const State.take := fn(state: *mut State, into: Slice(*mut u8), is_short: b8) -> u64 {
    let unread := state.input.items[state.position..];
    let count := state.part(math.min(into.count, unread.count), is_short);
    storage.copy(into[..count], unread[..count]);
    state.position += count;
    return count;
};

const input_state := fn(table: *mut terminals.Input) -> *mut State {
    return worlds.state_of(State, table.state);
};

const output_state := fn(table: *mut terminals.Output) -> *mut State {
    return worlds.state_of(State, table.state);
};

const input_read := fn(table: *mut terminals.Input, into: Slice(*mut u8)) -> Result(u64, terminals.Failure) {
    let state := input_state(table);
    let fault := state.cross(.input_read, "standard input");
    if fault == .some(.read_fails) {
        return .error(.{ operation = .read, code = code.INPUT_OUTPUT });
    }
    return state.take(into, fault == .some(.short_read));
};

const input_read_waiting := fn(table: *mut terminals.Input, into: Slice(*mut u8)) -> u64 {
    let state := input_state(table);
    return state.take(into, state.cross(.input_read, "standard input") == .some(.short_read));
};

const input_is_terminal := fn(table: *mut terminals.Input) -> b8 {
    return input_state(table).size is .some(_);
};

const input_raw_begin := fn(table: *mut terminals.Input) -> Result(terminals.Saved, terminals.Failure) {
    let state := input_state(table);
    if state.size is .none {
        return .error(.{ operation = .raw_mode, code = NOT_TERMINAL });
    }
    state.is_raw = true;
    return .{};
};

const input_raw_end := fn(table: *mut terminals.Input, _: *terminals.Saved) {
    input_state(table).is_raw = false;
};

const output_write := fn(
    table: *mut terminals.Output,
    stream: terminals.Stream,
    bytes: Slice(*u8),
) -> Result(u64, terminals.Failure) {
    let state := output_state(table);
    let fault := state.cross(
        .output_write,
        switch stream {
            case .output: { "standard output" };
            case .error_output: { "standard error" };
        },
    );
    if fault == .some(.write_fails) {
        return .error(.{ operation = .write, code = code.INPUT_OUTPUT });
    }
    let part := bytes[..state.part(bytes.count, fault == .some(.short_write))];
    if let .some(world) := state.world {
        world.quietly(fn[state, stream, part]() { state.keep(stream, part); });
    } else {
        state.lock.acquire();
        defer state.lock.release();
        state.keep(stream, part);
    }
    return part.count;
};

/// Adds to what was written, past every fault.
pub const State.keep := fn(state: *mut State, stream: terminals.Stream, bytes: Slice(*u8)) {
    let kept := switch stream {
        case .output: { &mut state.output };
        case .error_output: { &mut state.error_output };
    };
    worlds.kept(kept.append(bytes));
    let last := state.turns.items.count;
    if last > 0 and state.turns[last - 1].stream == stream {
        state.turns[last - 1].count += bytes.count;
    } else if bytes.count > 0 {
        worlds.kept(state.turns.push(.{ stream, count = bytes.count }));
    }
};

const output_is_terminal := fn(table: *mut terminals.Output, _: terminals.Stream) -> b8 {
    return output_state(table).size is .some(_);
};

const output_size := fn(table: *mut terminals.Output) -> ?terminals.Size {
    return output_state(table).size;
};
