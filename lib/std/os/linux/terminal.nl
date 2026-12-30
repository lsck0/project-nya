//! The standard streams and the terminal behind them. `std/terminal` is the module over it.
scope terminal;

const code := scope "std/os/linux/code";
const convert := scope "std/convert";
const math := scope "std/math";
const screens := scope "std/terminal";

const INPUT: s32 = 0;
const OUTPUT: s32 = 1;
const ERROR: s32 = 2;

/// How long a stream that was set not to wait may take nothing.
const WRITE_STALL_MILLISECONDS: s32 = 2000;

const POLL_READABLE: s16 = 1;
const POLL_WRITABLE: s16 = 4;

/// After what was written has gone out, and with what was typed before thrown away.
const SET_AFTER_FLUSH: s32 = 2;
const SET_NOW: s32 = 0;
/// What was typed and nobody read.
const FLUSH_INPUT: s32 = 0;

/// A break as a signal, enter as a newline, parity checks, the eighth bit cleared, and Ctrl with S and Q as a halt.
const INPUT_COOKED: u32 = 0o2 | 0o400 | 0o20 | 0o40 | 0o2000;
/// Echo, whole lines, Ctrl and V, and signals from keys.
const LOCAL_COOKED: u32 = 0o10 | 0o2 | 0o100000 | 0o1;
const EIGHT_BITS: u32 = 0o60;

const CONTROL_TIME: u64 = 5;
const CONTROL_MINIMUM: u64 = 6;

const WINDOW_SIZE_GET: u64 = 0x5413;

/// `struct termios` of glibc and musl.
@c_layout
const Attributes := struct {
    input: u32 = 0;
    output: u32 = 0;
    control: u32 = 0;
    local: u32 = 0;
    line: u8 = 0;
    characters: u8[32] = .{};
    speed_in: u32 = 0;
    speed_out: u32 = 0;
};

@c_layout
const WindowSize := struct {
    rows: u16 = 0;
    columns: u16 = 0;
    width_pixels: u16 = 0;
    height_pixels: u16 = 0;
};

@c_layout
const PollEntry := struct {
    descriptor: s32;
    wanted: s16;
    ready: s16 = 0;
};

@c_import(.{ library = "c", symbol = "isatty" })
const is_a_terminal: fn(descriptor: s32) -> s32;

@c_import(.{ library = "c" })
const tcgetattr: fn(descriptor: s32, attributes: *mut Attributes) -> s32;

@c_import(.{ library = "c" })
const tcsetattr: fn(descriptor: s32, how: s32, attributes: *Attributes) -> s32;

@c_import(.{ library = "c" })
const tcflush: fn(descriptor: s32, which: s32) -> s32;

@c_import(.{ library = "c" })
const tcgetpgrp: fn(descriptor: s32) -> s32;

@c_import(.{ library = "c" })
const getpgrp: fn() -> s32;

@c_import(.{ library = "c", symbol = "ioctl" })
const window_size_get: fn(descriptor: s32, request: u64, into: *mut WindowSize) -> s32;

@c_import(.{ library = "c" })
const poll: fn(entries: *mut PollEntry, count: u64, timeout_milliseconds: s32) -> s32;

@c_import(.{ library = "c", symbol = "read" })
const read_some: fn(descriptor: s32, into: *mut u8, count: u64) -> s64;

@c_import(.{ library = "c", symbol = "write" })
const write_some: fn(descriptor: s32, from: *u8, count: u64) -> s64;

const descriptor_of := fn(stream: screens.Stream) -> s32 {
    return switch stream {
        case .output: { OUTPUT };
        case .error_output: { ERROR };
    };
};

pub const input_is_terminal := fn(_: *mut screens.Input) -> b8 {
    return is_a_terminal(INPUT) == 1;
};

pub const output_is_terminal := fn(_: *mut screens.Output, stream: screens.Stream) -> b8 {
    return is_a_terminal(descriptor_of(stream)) == 1;
};

pub const read := fn(_: *mut screens.Input, into: Slice(*mut u8)) -> Result(u64, screens.Failure) {
    if into.count == 0 {
        return 0;
    }
    loop limit none {
        let count := read_some(INPUT, into.start, into.count);
        if count >= 0 {
            return convert.exact(u64, count);
        }
        let refused := code.last();
        if refused == code.WOULD_BLOCK {
            let mut waiting: PollEntry = .{ descriptor = INPUT, wanted = POLL_READABLE };
            let _ := poll(&mut waiting, 1, -1);
        } else if refused != code.INTERRUPTED {
            return .error(.{ operation = .read, code = refused });
        }
    }
};

/// It asks first whether a byte is there, since standard input stays as it is: it and standard output are one open file
/// on a terminal, and set not to wait it would cut every frame short.
pub const read_waiting := fn(_: *mut screens.Input, into: Slice(*mut u8)) -> u64 {
    let mut waiting: PollEntry = .{ descriptor = INPUT, wanted = POLL_READABLE };
    if into.count == 0 or poll(&mut waiting, 1, 0) <= 0 or (waiting.ready & POLL_READABLE) == 0 {
        return 0;
    }
    return convert.exact(u64, math.max(read_some(INPUT, into.start, into.count), 0));
};

pub const raw_begin := fn(_: *mut screens.Input) -> Result(screens.Saved, screens.Failure) {
    let mut attributes: Attributes = .{};
    if tcgetattr(INPUT, &mut attributes) != 0 {
        return .error(.{ operation = .raw_mode, code = code.last() });
    }
    let saved := saved_from(&attributes);

    // Output stays as it was, unlike with C's `cfmakeraw`, so that a newline still starts a line.
    attributes.input &= ~INPUT_COOKED;
    attributes.local &= ~LOCAL_COOKED;
    attributes.control |= EIGHT_BITS;
    // A read gives what is there, which may be nothing.
    attributes.characters[CONTROL_MINIMUM] = 0;
    attributes.characters[CONTROL_TIME] = 0;
    if tcsetattr(INPUT, SET_AFTER_FLUSH, &attributes) != 0 {
        return .error(.{ operation = .raw_mode, code = code.last() });
    }
    return saved;
};

/// A signal handler may call it. It waits for no output to drain, which a stopped terminal never does.
pub const raw_end := fn(_: *mut screens.Input, saved: *screens.Saved) {
    // Setting it from the background would stop the program, and the shell in front has its own by then.
    if tcgetpgrp(INPUT) != getpgrp() {
        return;
    }
    let attributes := attributes_from(saved);
    // The terminal may be gone, and then nobody is left to tell.
    let _ := tcsetattr(INPUT, SET_NOW, &attributes);
    let _ := tcflush(INPUT, FLUSH_INPUT);
};

const saved_from := fn(attributes: *Attributes) -> screens.Saved {
    let mut saved: screens.Saved = .{};
    saved.words[0] = attributes.input;
    saved.words[1] = attributes.output;
    saved.words[2] = attributes.control;
    saved.words[3] = attributes.local;
    saved.words[4] = attributes.line;
    saved.words[5] = attributes.speed_in;
    saved.words[6] = attributes.speed_out;
    for index in 0 .. attributes.characters.count {
        saved.words[7 + index / 4] |= u32.(attributes.characters[index]) << (8 * (index % 4));
    }
    return saved;
};

const attributes_from := fn(saved: *screens.Saved) -> Attributes {
    let mut attributes: Attributes = .{
        input = saved.words[0],
        output = saved.words[1],
        control = saved.words[2],
        local = saved.words[3],
        line = convert.exact(u8, saved.words[4]),
        speed_in = saved.words[5],
        speed_out = saved.words[6],
    };
    for index in 0 .. attributes.characters.count {
        attributes.characters[index] = convert.truncate(u8, saved.words[7 + index / 4] >> (8 * (index % 4)));
    }
    return attributes;
};

pub const size := fn(_: *mut screens.Output) -> ?screens.Size {
    let mut found: WindowSize = .{};
    // A terminal nobody gave a size yet says 0.
    if window_size_get(OUTPUT, WINDOW_SIZE_GET, &mut found) != 0 or found.columns == 0 or found.rows == 0 {
        return .none;
    }
    return .some(.{ columns = found.columns, rows = found.rows });
};

pub const write := fn(
    _: *mut screens.Output,
    stream: screens.Stream,
    bytes: Slice(*u8),
) -> Result(u64, screens.Failure) {
    if bytes.count == 0 {
        return 0;
    }
    let descriptor := descriptor_of(stream);
    loop limit none {
        let count := write_some(descriptor, bytes.start, bytes.count);
        if count > 0 {
            return convert.exact(u64, count);
        }
        let refused := if count == 0 { code.WOULD_BLOCK } else { code.last() };
        if refused == code.INTERRUPTED {
            continue;
        }
        let mut waiting: PollEntry = .{ descriptor, wanted = POLL_WRITABLE };
        if refused != code.WOULD_BLOCK or poll(&mut waiting, 1, WRITE_STALL_MILLISECONDS) == 0 {
            return .error(.{ operation = .write, code = refused });
        }
    }
};
